//! Real local journal/cache controls; no models, native dispatch, ASR or HTTP.
#![cfg(feature = "factory-media")]
use async_trait::async_trait;
use linewise_app::{executor, local_request_identity_candidates, App};
use linewise_bootstrap::native_alignment::{
    semantic_provider, semantic_provider_identity, NativeCtcConfig, NativeVadConfig,
};
use linewise_core::{
    cachekey::content_hash,
    processing_queue::{NewProcessingJob, ProcessingJob, ProcessingOperation, WorkerLease},
    TaskLifecycle,
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    ProviderError,
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

struct NoIo;
#[async_trait]
impl RawProvider for NoIo {
    fn identity(&self) -> &str {
        "configuration-only-no-io-control"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("configuration must not dispatch")
    }
}
fn job(id: &str, envelope: &str) -> ProcessingJob {
    let payload = b"{}".to_vec();
    ProcessingJob {
        command: NewProcessingJob {
            request_id: id.into(),
            operation: ProcessingOperation::AudioSource,
            payload_hash: content_hash(&payload),
            payload,
            service_identity: "unchanged-frozen-service".into(),
            file_envelope: Some(envelope.into()),
            created_at_ms: 1,
        },
        enqueue_seq: 1,
        state: TaskLifecycle::Active,
        stage: None,
        revision: 1,
        generation: 1,
        worker: Some(WorkerLease {
            owner_id: "original-owner".into(),
            term: 1,
        }),
        cancel_requested: false,
        result: None,
        failure: None,
    }
}
fn config() -> NativeCtcConfig {
    NativeCtcConfig {
        model_path: "not-opened-ctc.onnx".into(),
        job_root: "not-created-native-jobs".into(),
        decode: None,
        acoustic: Some(NativeVadConfig {
            model_path: "not-opened-silero.onnx".into(),
            policy: Default::default(),
        }),
        evaluation: None,
    }
}
struct DeclaredLocal {
    identity: String,
    calls: Arc<AtomicUsize>,
}
#[async_trait]
impl RawProvider for DeclaredLocal {
    fn identity(&self) -> &str {
        &self.identity
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::to_vec(&json!({"admitted_recording": self.identity})).unwrap())
    }
    fn decode_response_for(&self, _: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        let value: Value = serde_json::from_slice(raw).map_err(|_| "invalid fixture original")?;
        if value["admitted_recording"] != self.identity {
            return Err("foreign admitted original consumed".into());
        }
        Ok(raw.to_vec())
    }
}
fn recording_identity(app: &App, job: &ProcessingJob) -> String {
    semantic_provider(app, job, &config(), None)
        .unwrap()
        .identity()
        .to_owned()
}
#[test]
fn semantic_native_recording_scope_is_stable_for_same_admission_and_separate_from_plan() {
    let app = App::new(
        linewise_storage::SqliteStores::memory().unwrap(),
        Arc::new(NoIo),
    );
    let first = job(
        "019a0000-0000-7000-8000-000000009981",
        &content_hash(b"envelope-a"),
    );
    let identity = recording_identity(&app, &first);
    let pure = semantic_provider_identity(&config()).unwrap();
    assert!(identity.starts_with(&format!("{pure}:admission-recording-v1:")));
    assert_ne!(identity, pure);
    let mut resumed = first.clone();
    resumed.generation += 1;
    resumed.revision += 1;
    resumed.worker = Some(WorkerLease {
        owner_id: "resumed-owner".into(),
        term: 2,
    });
    assert_eq!(recording_identity(&app, &resumed), identity);
    let changed_uuid = job(
        "019a0000-0000-7000-8000-000000009982",
        &content_hash(b"envelope-a"),
    );
    assert_ne!(recording_identity(&app, &changed_uuid), identity);
    let changed_envelope = job(&first.command.request_id, &content_hash(b"envelope-b"));
    assert_ne!(recording_identity(&app, &changed_envelope), identity);
    assert_eq!(semantic_provider_identity(&config()).unwrap(), pure);
}
#[test]
fn ctc_and_acoustic_only_cache_do_not_consume_another_jobs_original() {
    futures::executor::block_on(async {
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let journal = stores.checkpoints.clone();
        let app = App::new(stores, Arc::new(NoIo));
        let first = job(
            "019a0000-0000-7000-8000-000000009983",
            &content_hash(b"shared-file-envelope"),
        );
        let second = job(
            "019a0000-0000-7000-8000-000000009984",
            &content_hash(b"shared-file-envelope"),
        );
        let calls = Arc::new(AtomicUsize::new(0));
        for operation in ["align_semantic_window_v5", "refine_semantic_audio_v1"] {
            let execution = json!({"operation":operation,"audio_path":"same-source.wav","source_hash":"a".repeat(64),"sentences":["Same original."]});
            let bytes = serde_json::to_vec(&execution).unwrap();
            let mut logical = execution.clone();
            logical["audio_path"] = format!("linewise-local-v1:sha256:{}", "a".repeat(64)).into();
            let logical = serde_json::to_vec(&logical).unwrap();
            let first_provider = DeclaredLocal {
                identity: recording_identity(&app, &first),
                calls: calls.clone(),
            };
            let second_provider = DeclaredLocal {
                identity: recording_identity(&app, &second),
                calls: calls.clone(),
            };
            let first_id = local_request_identity_candidates(first_provider.identity(), &bytes)
                .unwrap()
                .last()
                .unwrap()
                .0
                .clone();
            let second_id = local_request_identity_candidates(second_provider.identity(), &bytes)
                .unwrap()
                .last()
                .unwrap()
                .0
                .clone();
            assert_ne!(first_id, second_id);
            let before = calls.load(Ordering::SeqCst);
            let first_raw: Value =
                executor::execute(&*journal, &first_provider, &first_id, &logical)
                    .await
                    .unwrap();
            let replay: Value = executor::execute(&*journal, &first_provider, &first_id, &logical)
                .await
                .unwrap();
            assert_eq!(first_raw, replay);
            assert_eq!(
                calls.load(Ordering::SeqCst),
                before + 1,
                "same admission must reuse its recorded result"
            );
            let second_raw: Value =
                executor::execute(&*journal, &second_provider, &second_id, &logical)
                    .await
                    .unwrap();
            assert_eq!(
                calls.load(Ordering::SeqCst),
                before + 2,
                "new admission cannot consume the first job's permit-bound original"
            );
            assert_ne!(first_raw, second_raw);
        }
    });
}
