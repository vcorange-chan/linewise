#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
use async_trait::async_trait;
use linewise_bootstrap::{
    assemble, defaults,
    processing_queue::ProcessingCommand,
    processing_runtime::ProcessingRuntime,
    speech::{AudioFileRequest, WhisperConfig},
};
use linewise_core::{
    dispatch_audit::DispatchAuditEvent,
    processing_queue::{FailureKind, ProviderFailureDetails},
    TaskLifecycle,
};
use linewise_media::process::ProcessControl;
use linewise_providers::{
    transport::{ProviderFailure, RawProvider, UnconfiguredProvider},
    ProviderError,
};
use std::{
    io::Write,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

struct Limited(AtomicUsize, std::sync::Mutex<Option<String>>);
#[async_trait]
impl RawProvider for Limited {
    fn identity(&self) -> &str {
        "detailed-rate-limit-fixture"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("must preserve detailed send through both wrappers")
    }
    async fn send_detailed(&self, task: &str, request: &[u8]) -> Result<Vec<u8>, ProviderFailure> {
        self.0.fetch_add(1, Ordering::SeqCst);
        *self.1.lock().unwrap() = Some(task.into());
        let request: serde_json::Value = serde_json::from_slice(request).unwrap();
        assert!(std::path::Path::new(request["audio_path"].as_str().unwrap()).is_file());
        Err(ProviderFailure {
            error: ProviderError::RateLimited {
                retry_after: Some(2000),
            },
            details: Some(Box::new(ProviderFailureDetails {
                http_status: Some(429),
                ws_message_type: None,
                vendor_code: Some("quota_exceeded".into()),
                message: "余额不足，请检查服务账户。".into(),
                request_id: Some("vendor-request-1".into()),
            })),
        })
    }
}

#[test]
fn audio_queue_persists_detailed_failure_across_guard_path_executor_and_sqlite_reopen() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/provider-failure-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let pcm = root.join("input.wav");
    let mut file = std::fs::File::create(&pcm).unwrap();
    file.write_all(b"RIFF").unwrap();
    file.write_all(&32036u32.to_le_bytes()).unwrap();
    file.write_all(b"WAVEfmt ").unwrap();
    file.write_all(&16u32.to_le_bytes()).unwrap();
    file.write_all(&1u16.to_le_bytes()).unwrap();
    file.write_all(&1u16.to_le_bytes()).unwrap();
    file.write_all(&16000u32.to_le_bytes()).unwrap();
    file.write_all(&32000u32.to_le_bytes()).unwrap();
    file.write_all(&2u16.to_le_bytes()).unwrap();
    file.write_all(&16u16.to_le_bytes()).unwrap();
    file.write_all(b"data").unwrap();
    file.write_all(&32000u32.to_le_bytes()).unwrap();
    file.write_all(&vec![0; 32000]).unwrap();
    drop(file);
    let db = root.join("workspace.sqlite");
    let limited = Arc::new(Limited(AtomicUsize::new(0), std::sync::Mutex::new(None)));
    let spec = defaults::sqlite(&db, Arc::new(UnconfiguredProvider)).unwrap();
    let checkpoints = spec.stores.checkpoints.clone();
    let mut app = assemble(spec);
    app.replace_services(Arc::new(UnconfiguredProvider), Some(limited.clone()));
    let mut runtime = ProcessingRuntime::start(app, "details-owner".into()).unwrap();
    let handle = runtime.handle();
    let id = "019a0000-0000-7000-8000-000000009901";
    handle
        .enqueue(
            ProcessingCommand::AudioPcm {
                request: AudioFileRequest {
                    sentence_policy: None,
                    preparation: None,
                    idempotency_key: id.into(),
                    pcm_path: pcm,
                    language: "en".into(),
                },
                config: WhisperConfig {
                    offline_alignment: None,
                    runtime: None,
                    executable: "unused".into(),
                    ffmpeg: "unused".into(),
                    ffprobe_path: None,
                    model_dir: "unused".into(),
                    model: "unused".into(),
                    job_root: root.join("jobs"),
                },
            },
            100,
            &ProcessControl::default(),
        )
        .unwrap();
    let (send, read) = std::sync::mpsc::channel();
    let waiter = handle.clone();
    let reader = std::thread::spawn(move || {
        send.send(futures::executor::block_on(waiter.wait(id)))
            .unwrap();
    });
    let job = read.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    reader.join().unwrap();
    assert_eq!(job.state, TaskLifecycle::AwaitingRetry);
    let failure = job.failure.unwrap();
    assert_eq!(failure.kind, FailureKind::Retryable);
    assert_eq!(failure.code, "provider_rate_limited");
    assert_eq!(failure.details.as_ref().unwrap().http_status, Some(429));
    assert_eq!(
        failure.details.as_ref().unwrap().vendor_code.as_deref(),
        Some("quota_exceeded")
    );
    assert_eq!(
        handle.overview().unwrap().jobs[0].failure.as_ref(),
        Some(&failure)
    );
    assert_eq!(limited.0.load(Ordering::SeqCst), 1);
    // Dispatch auditing still classifies the original rate-limit outcome, not
    // a forged permanent rejection or a JSON task id.
    let task = limited.1.lock().unwrap().clone().unwrap();
    assert!(checkpoints
        .dispatch_audit(&task)
        .unwrap()
        .iter()
        .any(|entry| matches!(entry.event, DispatchAuditEvent::RateLimited { .. })));
    runtime.shutdown().unwrap();
    drop(runtime);
    drop(handle);
    drop(checkpoints);
    let stores = linewise_storage::SqliteStores::open(&db).unwrap();
    assert_eq!(
        stores.queue.get(id).unwrap().unwrap().failure.as_ref(),
        Some(&failure)
    );
}
