//! SQLite-backed dispatch boundary tests. The fixture stands in for a trusted
//! local chunk adapter; it does not claim native inference/exit verification.
use async_trait::async_trait;
use futures::executor::block_on;
use linewise_app::{executor, AppError};
use linewise_core::{
    asr_chunks::FreshLocalDispatchProof,
    cachekey::content_hash,
    dispatch_audit::{DispatchAuditEntry, DispatchAuditEvent},
    execution::Checkpoint,
    ports::{CheckpointRepo, StoreBundle},
    DispatchStep,
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    ProviderError,
};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};

const REQUEST: &[u8] = b"exact-original-request";
const TASK: &str = "original-local-task";
const RAW: &[u8] = br#"{"answer":42}"#;

struct Local {
    journal: Arc<dyn CheckpointRepo>,
    capability: DispatchCapability,
    fail_continuation: bool,
    invalid_decode: bool,
    send: AtomicUsize,
    fresh: AtomicUsize,
    continuation: AtomicUsize,
    preflight: AtomicUsize,
    environment_missing: AtomicBool,
}
impl Local {
    fn new(stores: &StoreBundle) -> Self {
        Self {
            journal: stores.checkpoints.clone(),
            capability: DispatchCapability::LocalReadOnly,
            fail_continuation: false,
            invalid_decode: false,
            send: AtomicUsize::new(0),
            fresh: AtomicUsize::new(0),
            continuation: AtomicUsize::new(0),
            preflight: AtomicUsize::new(0),
            environment_missing: AtomicBool::new(false),
        }
    }
    fn assert_intent(&self, task: &str, request: &[u8]) {
        let cp = self.journal.latest(task).unwrap().unwrap();
        assert_eq!(cp.step, DispatchStep::Sent);
        assert_eq!(cp.request_hash, content_hash(request));
        let audit = self.journal.dispatch_audit(task).unwrap();
        assert_eq!(audit[0].attempt, 1);
        assert_eq!(audit[0].event, DispatchAuditEvent::Intent);
    }
}
#[async_trait]
impl RawProvider for Local {
    fn identity(&self) -> &str {
        "trusted-local-chunk-fixture"
    }
    fn capability(&self) -> DispatchCapability {
        self.capability
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.send.fetch_add(1, Ordering::SeqCst);
        Ok(RAW.to_vec())
    }
    async fn preflight_fresh_local(&self, _: &[u8]) -> Result<(), ProviderError> {
        self.preflight.fetch_add(1, Ordering::SeqCst);
        assert!(self.journal.latest(TASK).unwrap().is_none());
        assert!(self.journal.dispatch_audit(TASK).unwrap().is_empty());
        if self.environment_missing.load(Ordering::SeqCst) {
            return Err(ProviderError::NotSent {
                cause: linewise_providers::NotSentCause::InvalidInput {
                    detail: "install explicit local environment".into(),
                },
            });
        }
        Ok(())
    }
    async fn send_fresh_local(
        &self,
        task: &str,
        request: &[u8],
        fresh: &FreshLocalDispatchProof,
    ) -> Result<Vec<u8>, ProviderError> {
        self.assert_intent(task, request);
        assert_eq!(fresh.task_id(), task);
        assert_eq!(fresh.request_hash(), content_hash(request));
        self.fresh.fetch_add(1, Ordering::SeqCst);
        Err(ProviderError::Ambiguous {
            task_ref: task.into(),
        })
    }
    async fn continue_local_chunks(
        &self,
        task: &str,
        request: &[u8],
    ) -> Option<Result<Vec<u8>, ProviderError>> {
        self.assert_intent(task, request);
        self.continuation.fetch_add(1, Ordering::SeqCst);
        Some(if self.fail_continuation {
            Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            })
        } else {
            Ok(RAW.to_vec())
        })
    }
    fn decode_response_for(&self, _: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        assert_eq!(
            self.journal.raw_response(TASK).unwrap().as_deref(),
            Some(raw)
        );
        if self.invalid_decode {
            Err("new decoder rejects saved envelope".into())
        } else {
            Ok(raw.to_vec())
        }
    }
}
fn run(
    stores: &StoreBundle,
    provider: &Local,
    request: &[u8],
) -> Result<serde_json::Value, AppError> {
    block_on(executor::execute(
        &*stores.checkpoints,
        provider,
        TASK,
        request,
    ))
}
fn sent(stores: &StoreBundle, outcome: Option<DispatchAuditEvent>) {
    let mut cp = Checkpoint {
        task_id: TASK.into(),
        request_hash: content_hash(REQUEST),
        step: DispatchStep::Dispatched,
        response_hash: None,
    };
    stores.checkpoints.save(&cp).unwrap();
    cp.step = DispatchStep::Sent;
    stores.checkpoints.save(&cp).unwrap();
    let entry = |event| DispatchAuditEntry {
        task_id: TASK.into(),
        request_hash: cp.request_hash.clone(),
        attempt: 1,
        event,
    };
    stores
        .checkpoints
        .append_dispatch_audit(&entry(DispatchAuditEvent::Intent))
        .unwrap();
    if let Some(outcome) = outcome {
        stores
            .checkpoints
            .append_dispatch_audit(&entry(outcome))
            .unwrap();
    }
}

#[test]
fn fresh_proof_only_after_first_durable_intent_and_continuation_preserves_unknown_audit() {
    let stores = linewise_storage::SqliteStores::memory().unwrap();
    let provider = Local::new(&stores);
    assert!(matches!(
        run(&stores, &provider, REQUEST),
        Err(AppError::Provider(ProviderError::Ambiguous { .. }))
    ));
    let audit = stores.checkpoints.dispatch_audit(TASK).unwrap();
    assert_eq!(audit.len(), 2);
    assert_eq!(audit[1].event, DispatchAuditEvent::Ambiguous);
    assert_eq!(run(&stores, &provider, REQUEST).unwrap()["answer"], 42);
    assert_eq!(stores.checkpoints.dispatch_audit(TASK).unwrap(), audit);
    assert_eq!(provider.fresh.load(Ordering::SeqCst), 1);
    assert_eq!(provider.continuation.load(Ordering::SeqCst), 1);
    assert_eq!(provider.send.load(Ordering::SeqCst), 0);
    run(&stores, &provider, REQUEST).unwrap();
    assert_eq!(provider.continuation.load(Ordering::SeqCst), 1);
}

#[test]
fn orphaned_intent_continues_without_another_intent_and_records_real_response() {
    let stores = linewise_storage::SqliteStores::memory().unwrap();
    sent(&stores, None);
    let provider = Local::new(&stores);
    assert_eq!(run(&stores, &provider, REQUEST).unwrap()["answer"], 42);
    let audit = stores.checkpoints.dispatch_audit(TASK).unwrap();
    assert_eq!(audit.len(), 2);
    assert!(matches!(
        audit[1].event,
        DispatchAuditEvent::ResponsePersisted { .. }
    ));
    assert_eq!(provider.fresh.load(Ordering::SeqCst), 0);
    assert_eq!(provider.send.load(Ordering::SeqCst), 0);
}

#[test]
fn continuation_failure_cannot_fall_back_to_whole_task_even_after_local_cancel() {
    for outcome in [
        DispatchAuditEvent::Ambiguous,
        DispatchAuditEvent::LocalCancelled,
    ] {
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        sent(&stores, Some(outcome));
        let original = stores.checkpoints.dispatch_audit(TASK).unwrap();
        let mut provider = Local::new(&stores);
        provider.fail_continuation = true;
        assert!(run(&stores, &provider, REQUEST).is_err());
        assert_eq!(stores.checkpoints.dispatch_audit(TASK).unwrap(), original);
        assert_eq!(provider.continuation.load(Ordering::SeqCst), 1);
        assert_eq!(provider.fresh.load(Ordering::SeqCst), 0);
        assert_eq!(provider.send.load(Ordering::SeqCst), 0);
        assert!(stores.checkpoints.raw_response(TASK).unwrap().is_none());
    }
}

#[test]
fn external_adapter_cannot_use_either_local_entry_or_resend_unknown() {
    let stores = linewise_storage::SqliteStores::memory().unwrap();
    sent(&stores, Some(DispatchAuditEvent::Ambiguous));
    let mut provider = Local::new(&stores);
    provider.capability = DispatchCapability::External;
    assert!(matches!(
        run(&stores, &provider, REQUEST),
        Err(AppError::Ambiguous(_))
    ));
    assert_eq!(provider.continuation.load(Ordering::SeqCst), 0);
    assert_eq!(provider.fresh.load(Ordering::SeqCst), 0);
    assert_eq!(provider.send.load(Ordering::SeqCst), 0);
}

#[test]
fn changed_request_rejected_before_any_continuation_or_new_proof() {
    let stores = linewise_storage::SqliteStores::memory().unwrap();
    sent(&stores, None);
    let provider = Local::new(&stores);
    assert!(matches!(
        run(&stores, &provider, b"changed-input"),
        Err(AppError::Invalid(_))
    ));
    assert_eq!(provider.continuation.load(Ordering::SeqCst), 0);
    assert_eq!(provider.fresh.load(Ordering::SeqCst), 0);
    assert_eq!(provider.send.load(Ordering::SeqCst), 0);
}

#[test]
fn actual_sqlite_reopen_preserves_unknown_and_does_not_create_a_fresh_proof() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/local-chunk-dispatch");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join(format!(
        "{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    {
        let stores = linewise_storage::SqliteStores::open(&path).unwrap();
        let provider = Local::new(&stores);
        assert!(run(&stores, &provider, REQUEST).is_err());
        assert_eq!(provider.fresh.load(Ordering::SeqCst), 1);
    }
    let stores = linewise_storage::SqliteStores::open(&path).unwrap();
    let provider = Local::new(&stores);
    run(&stores, &provider, REQUEST).unwrap();
    assert_eq!(provider.fresh.load(Ordering::SeqCst), 0);
    assert_eq!(provider.send.load(Ordering::SeqCst), 0);
    assert_eq!(provider.continuation.load(Ordering::SeqCst), 1);
    assert_eq!(stores.checkpoints.dispatch_audit(TASK).unwrap().len(), 2);
}

#[test]
fn continuation_raw_is_durable_before_decode_and_decode_failure_does_not_rerun_it() {
    let stores = linewise_storage::SqliteStores::memory().unwrap();
    sent(&stores, Some(DispatchAuditEvent::Ambiguous));
    let mut provider = Local::new(&stores);
    provider.invalid_decode = true;
    assert!(matches!(
        run(&stores, &provider, REQUEST),
        Err(AppError::ResponseFormat(_))
    ));
    assert_eq!(
        stores.checkpoints.raw_response(TASK).unwrap().as_deref(),
        Some(RAW)
    );
    assert_eq!(
        stores.checkpoints.latest(TASK).unwrap().unwrap().step,
        DispatchStep::ResponsePersisted
    );
    provider.invalid_decode = false;
    run(&stores, &provider, REQUEST).unwrap();
    assert_eq!(provider.continuation.load(Ordering::SeqCst), 1);
    assert_eq!(provider.send.load(Ordering::SeqCst), 0);
}

#[test]
fn missing_local_environment_has_no_send_intent_and_same_task_can_be_fixed_then_started_once() {
    let stores = linewise_storage::SqliteStores::memory().unwrap();
    let provider = Local::new(&stores);
    provider.environment_missing.store(true, Ordering::SeqCst);
    assert!(matches!(
        run(&stores, &provider, REQUEST),
        Err(AppError::Provider(ProviderError::NotSent { .. }))
    ));
    assert!(stores.checkpoints.latest(TASK).unwrap().is_none());
    assert!(stores.checkpoints.dispatch_audit(TASK).unwrap().is_empty());
    assert_eq!(provider.fresh.load(Ordering::SeqCst), 0);
    provider.environment_missing.store(false, Ordering::SeqCst);
    assert!(run(&stores, &provider, REQUEST).is_err()); // one real fresh intent, fixture loses reply
    assert_eq!(provider.fresh.load(Ordering::SeqCst), 1);
    provider.environment_missing.store(true, Ordering::SeqCst);
    run(&stores, &provider, REQUEST).unwrap(); // continuation skips environment preparation
    run(&stores, &provider, REQUEST).unwrap(); // saved raw skips it too
    assert_eq!(provider.preflight.load(Ordering::SeqCst), 2);
    assert_eq!(provider.fresh.load(Ordering::SeqCst), 1);
    assert_eq!(provider.send.load(Ordering::SeqCst), 0);
}
