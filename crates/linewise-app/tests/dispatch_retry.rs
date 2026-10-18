use async_trait::async_trait;
use futures::executor::block_on;
use linewise_app::{AppError, executor};
use linewise_core::{
    dispatch_audit::{DispatchAuditEntry, DispatchAuditEvent},
    ports::{CheckpointRepo, StorageError},
};
use linewise_providers::{NotSentCause, ProviderError, transport::RawProvider};
use linewise_storage::SqliteStores;
use std::{
    collections::VecDeque,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

struct Provider {
    calls: AtomicUsize,
    responses: Mutex<VecDeque<Result<Vec<u8>, ProviderError>>>,
}
impl Provider {
    fn new(error: ProviderError) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            responses: Mutex::new(VecDeque::from([
                Err(error),
                Ok(br#"{"answer":42}"#.to_vec()),
            ])),
        }
    }
}
#[async_trait]
impl RawProvider for Provider {
    fn identity(&self) -> &str {
        "retry-contract"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.responses.lock().unwrap().pop_front().unwrap()
    }
}
fn run(
    journal: &dyn CheckpointRepo,
    provider: &dyn RawProvider,
) -> Result<serde_json::Value, AppError> {
    block_on(executor::execute(
        journal,
        provider,
        "task-retry",
        b"same-request",
    ))
}
#[test]
fn user_retry_requires_durable_safe_error_and_keeps_one_checkpoint_chain() {
    for error in [
        ProviderError::NotSent {
            cause: NotSentCause::TransportBeforeSend {
                detail: "transport failure".into(),
            },
        },
        ProviderError::RateLimited {
            retry_after: Some(0),
        },
    ] {
        let stores = SqliteStores::memory().unwrap();
        let provider = Provider::new(error);
        assert!(run(&*stores.checkpoints, &provider).is_err());
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1); // 没有后台自动重试。
        assert!(
            stores
                .checkpoints
                .raw_response("task-retry")
                .unwrap()
                .is_none()
        );
        assert_eq!(
            stores
                .checkpoints
                .dispatch_audit("task-retry")
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            run(&*stores.checkpoints, &provider).unwrap(),
            serde_json::json!({"answer":42})
        );
        assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
        let audit = stores.checkpoints.dispatch_audit("task-retry").unwrap();
        assert_eq!(
            audit.iter().map(|e| e.attempt).collect::<Vec<_>>(),
            [1, 1, 2, 2]
        );
        assert!(matches!(
            audit.last().unwrap().event,
            DispatchAuditEvent::ResponsePersisted { .. }
        ));
        assert_eq!(stores.checkpoints.trace("task-retry").unwrap().len(), 3);
        assert_eq!(
            run(&*stores.checkpoints, &provider).unwrap(),
            serde_json::json!({"answer":42})
        );
        assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
    }
}
#[test]
fn retry_after_and_unknown_or_cancelled_outcomes_never_dispatch_again() {
    for error in [
        ProviderError::RateLimited {
            retry_after: Some(60_000),
        },
        ProviderError::Ambiguous {
            task_ref: "task-retry".into(),
        },
        ProviderError::Cancelled,
        ProviderError::RejectedPermanent {
            code: 401,
            detail: "open settings".into(),
        },
    ] {
        let stores = SqliteStores::memory().unwrap();
        let provider = Provider::new(error);
        assert!(run(&*stores.checkpoints, &provider).is_err());
        assert!(run(&*stores.checkpoints, &provider).is_err());
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            stores
                .checkpoints
                .dispatch_audit("task-retry")
                .unwrap()
                .len(),
            2
        );
    }
}
#[test]
fn proven_unavailable_retries_only_on_explicit_call_after_durable_backoff() {
    let stores = SqliteStores::memory().unwrap();
    let provider = Provider::new(ProviderError::Unavailable {
        source_detail: "WS upgrade 503 before any inference frame".into(),
    });
    assert!(run(&*stores.checkpoints, &provider).is_err());
    let audit = stores.checkpoints.dispatch_audit("task-retry").unwrap();
    let DispatchAuditEvent::Unavailable {
        retry_at_ms: Some(deadline),
    } = audit[1].event
    else {
        panic!("unavailable must persist its backoff deadline")
    };
    // No hidden retry; an early user call only returns the remaining wait.
    assert!(matches!(
        run(&*stores.checkpoints, &provider),
        Err(AppError::Provider(ProviderError::RateLimited { .. }))
    ));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    std::thread::sleep(std::time::Duration::from_millis(
        deadline.saturating_sub(now).max(0) as u64 + 1,
    ));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        run(&*stores.checkpoints, &provider).unwrap(),
        serde_json::json!({"answer":42})
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        stores
            .checkpoints
            .dispatch_audit("task-retry")
            .unwrap()
            .iter()
            .map(|entry| entry.attempt)
            .collect::<Vec<_>>(),
        [1, 1, 2, 2]
    );
}
struct LostOutcome(std::sync::Arc<dyn CheckpointRepo>);
impl CheckpointRepo for LostOutcome {
    fn latest(
        &self,
        id: &str,
    ) -> Result<Option<linewise_core::execution::Checkpoint>, StorageError> {
        self.0.latest(id)
    }
    fn save(&self, cp: &linewise_core::execution::Checkpoint) -> Result<(), StorageError> {
        self.0.save(cp)
    }
    fn save_response(
        &self,
        cp: &linewise_core::execution::Checkpoint,
        b: &[u8],
    ) -> Result<(), StorageError> {
        self.0.save_response(cp, b)
    }
    fn raw_response(&self, id: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.0.raw_response(id)
    }
    fn trace(&self, id: &str) -> Result<Vec<linewise_core::execution::Checkpoint>, StorageError> {
        self.0.trace(id)
    }
    fn dispatch_audit(&self, id: &str) -> Result<Vec<DispatchAuditEntry>, StorageError> {
        self.0.dispatch_audit(id)
    }
    fn append_dispatch_audit(&self, entry: &DispatchAuditEntry) -> Result<(), StorageError> {
        if entry.event != DispatchAuditEvent::Intent {
            return Err(StorageError::Io("audit outcome write interrupted".into()));
        }
        self.0.append_dispatch_audit(entry)
    }
}
#[test]
fn missing_failure_receipt_or_changed_request_cannot_unlock_retry() {
    let stores = SqliteStores::memory().unwrap();
    let provider = Provider::new(ProviderError::NotSent {
        cause: NotSentCause::InvalidInput {
            detail: "private input".into(),
        },
    });
    let journal = LostOutcome(stores.checkpoints.clone());
    assert!(matches!(
        run(&journal, &provider),
        Err(AppError::Storage(_))
    ));
    assert!(matches!(
        run(&journal, &provider),
        Err(AppError::Ambiguous(_))
    ));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    let result: Result<serde_json::Value, _> = block_on(executor::execute(
        &*stores.checkpoints,
        &provider,
        "task-retry",
        b"changed-request",
    ));
    assert!(matches!(result, Err(AppError::Invalid(_))));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
}
