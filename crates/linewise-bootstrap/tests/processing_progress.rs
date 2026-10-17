#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
use async_trait::async_trait;
use linewise_app::{contract::ProcessSubtitleRequest, App};
use linewise_bootstrap::{
    assemble, defaults,
    processing_queue::{ProcessingCommand, ProcessingWorker, QueueIngress},
};
use linewise_core::{Stage, SubtitleFormat, TaskLifecycle};
use linewise_media::process::ProcessControl;
use linewise_providers::{transport::RawProvider, NotSentCause, ProviderError};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
struct Groups {
    calls: AtomicUsize,
    fail_first: bool,
    entered: Option<std::sync::mpsc::Sender<()>>,
    gate: Option<Arc<std::sync::Barrier>>,
}
#[async_trait]
impl RawProvider for Groups {
    fn identity(&self) -> &str {
        "progress-test"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let count = self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(tx) = &self.entered {
            tx.send(()).unwrap();
        }
        if let Some(gate) = &self.gate {
            gate.wait();
        }
        if self.fail_first && count == 0 {
            return Err(ProviderError::NotSent {
                cause: NotSentCause::TransportBeforeSend {
                    detail: "controlled before-send failure".into(),
                },
            });
        }
        Ok(br#"{"groups":[[0]]}"#.to_vec())
    }
}
fn setup(
    provider: Arc<dyn RawProvider>,
) -> (std::path::PathBuf, App, QueueIngress, ProcessingWorker) {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/progress-tests")
        .join(format!(
            "{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("state.sqlite");
    let app = assemble(defaults::sqlite(&path, provider).unwrap());
    let ingress = QueueIngress::from_app(&app);
    let worker = ProcessingWorker::open(&ingress, "progress-owner".into()).unwrap();
    (path, app, ingress, worker)
}
fn command(n: u32) -> ProcessingCommand {
    ProcessingCommand::Subtitle {
        request: ProcessSubtitleRequest {
            idempotency_key: format!("019a0000-0000-7000-8000-{n:012}"),
            source: format!("1\n00:00:00,000 --> 00:00:01,000\nSentence {n}.\n").into_bytes(),
            format: SubtitleFormat::Srt,
            language: "en".into(),
            media_duration_ms: None,
        },
    }
}
#[test]
fn phase_is_durable_before_provider_io_and_never_projected_onto_the_next_job() {
    let (tx, rx) = std::sync::mpsc::channel();
    let gate = Arc::new(std::sync::Barrier::new(2));
    let provider = Arc::new(Groups {
        calls: AtomicUsize::new(0),
        fail_first: false,
        entered: Some(tx),
        gate: Some(gate.clone()),
    });
    let (path, mut app, ingress, mut worker) = setup(provider);
    let first = ingress
        .enqueue(command(1), 0, &ProcessControl::default())
        .unwrap();
    let second = ingress
        .enqueue(command(2), 0, &ProcessControl::default())
        .unwrap();
    let thread = std::thread::spawn(move || {
        let result = worker.run_next(&mut app);
        (app, worker, result)
    });
    rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
    let reader = linewise_storage::SqliteStores::open(&path).unwrap();
    assert_eq!(
        reader
            .queue
            .get(&first.command.request_id)
            .unwrap()
            .unwrap()
            .stage,
        Some(Stage::Segment)
    );
    assert_eq!(
        reader
            .queue
            .get(&second.command.request_id)
            .unwrap()
            .unwrap()
            .stage,
        None
    );
    gate.wait();
    let (app, _worker, result) = thread.join().unwrap();
    assert_eq!(result.unwrap().unwrap().stage, Some(Stage::Resegment));
    drop(app);
    let reopened = linewise_storage::SqliteStores::open(path).unwrap();
    assert_eq!(
        reopened
            .queue
            .get(&first.command.request_id)
            .unwrap()
            .unwrap()
            .stage,
        Some(Stage::Resegment)
    );
}
#[test]
fn failed_phase_transaction_prevents_provider_dispatch() {
    let provider = Arc::new(Groups {
        calls: AtomicUsize::new(0),
        fail_first: false,
        entered: None,
        gate: None,
    });
    let (path, mut app, ingress, mut worker) = setup(provider.clone());
    ingress
        .enqueue(command(3), 0, &ProcessControl::default())
        .unwrap();
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute_batch("CREATE TRIGGER reject_progress BEFORE UPDATE ON processing_jobs WHEN NEW.stage IS NOT NULL BEGIN SELECT RAISE(ABORT,'controlled stage failure'); END;").unwrap();
    let failed = worker.run_next(&mut app).unwrap().unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    assert_eq!(failed.state, TaskLifecycle::NeedsManual);
    assert_eq!(failed.stage, None);
}
#[test]
fn new_generation_clears_previous_phase_and_scope_is_removed_after_failure() {
    let provider = Arc::new(Groups {
        calls: AtomicUsize::new(0),
        fail_first: true,
        entered: None,
        gate: None,
    });
    let (_, mut app, ingress, mut worker) = setup(provider.clone());
    ingress
        .enqueue(command(4), 0, &ProcessControl::default())
        .unwrap();
    let failed = worker.run_next(&mut app).unwrap().unwrap();
    assert_eq!(failed.stage, Some(Stage::Segment));
    let result = worker
        .resume(&mut app, &failed.command.request_id, failed.revision)
        .unwrap();
    assert_eq!(result.state, TaskLifecycle::Completed);
    assert_eq!(result.generation, failed.generation + 1);
    assert_eq!(result.stage, Some(Stage::Resegment));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
}
