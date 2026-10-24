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

fn observed_scope() -> (
    std::path::PathBuf,
    App,
    Arc<dyn linewise_core::ports::ProcessingQueueRepo>,
    linewise_core::processing_queue::ProcessingJob,
) {
    use linewise_core::{
        cachekey::content_hash,
        processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
    };
    let path = std::env::temp_dir().join(format!(
        "linewise-observed-scope-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let app = assemble(
        defaults::sqlite(
            &path,
            Arc::new(linewise_providers::transport::UnconfiguredProvider),
        )
        .unwrap(),
    );
    let repo = app.processing_queue_repo();
    let payload = br#"{"fixture":"observational-scope-only"}"#.to_vec();
    let request = NewProcessingJob {
        request_id: "019a0000-0000-7000-8000-000000007991".into(),
        operation: ProcessingOperation::AudioSource,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "fixture".into(),
        file_envelope: None,
        created_at_ms: 100,
    };
    repo.enqueue(&request, None).unwrap();
    // Repository-only scope test: this fixture never runs a dispatcher and
    // does not claim that this assertion proves native/network process exit.
    let owner = repo
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "observed-scope-fixture".into(),
        ))
        .unwrap();
    let job = repo.claim_next(&owner).unwrap().unwrap();
    (path, app, repo, job)
}
fn observation(done: u64, total: u64) -> linewise_core::course_batches::MeasuredStageProgress {
    use linewise_core::course_batches::*;
    MeasuredStageProgress {
        stage: CourseBatchStage::Upload,
        status: StageActivity::Running,
        basis: ProgressBasis::WholeSource,
        unit: ProgressUnit::AudioMs,
        completed: done,
        total: Some(total),
        batch: None,
    }
}
#[test]
fn measured_sink_does_not_take_app_lock_and_closed_scope_cannot_publish_late_counts() {
    let (_, app, repo, job) = observed_scope();
    let scope = app.enter_processing_progress(&job).unwrap();
    let sink = app.processing_progress_sink().unwrap();
    let app = Arc::new(std::sync::Mutex::new(app));
    let held = app.lock().unwrap();
    let callback = sink.clone();
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        callback.report(observation(10_000, 100_000));
        done.send(()).unwrap();
    });
    wait.recv_timeout(std::time::Duration::from_secs(1))
        .expect("progress callback must not wait for the App lock");
    assert_eq!(
        repo.stage_progress(&job.command.request_id).unwrap()[0].percent,
        Some(10)
    );
    drop(held);
    drop(scope);
    sink.report(observation(100_000, 100_000));
    assert_eq!(
        repo.stage_progress(&job.command.request_id).unwrap()[0].percent,
        Some(10)
    );
    assert_eq!(sink.persistence_failure_count(), 0);
}
#[test]
fn failed_measured_progress_write_is_separate_from_business_and_can_recover() {
    let (path, app, repo, job) = observed_scope();
    let _scope = app.enter_processing_progress(&job).unwrap();
    let sink = app.processing_progress_sink().unwrap();
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch("CREATE TRIGGER reject_observed_progress BEFORE UPDATE OF progress_json ON processing_job_metadata BEGIN SELECT RAISE(ABORT,'fixture metadata failure'); END;").unwrap();
    sink.report(observation(1, 10));
    assert_eq!(sink.persistence_failure_count(), 1);
    assert_eq!(
        repo.get(&job.command.request_id).unwrap(),
        Some(job.clone())
    );
    assert!(app.check_cancelled().is_ok());
    sql.execute_batch("DROP TRIGGER reject_observed_progress;")
        .unwrap();
    sink.report(observation(10, 10));
    assert_eq!(
        repo.stage_progress(&job.command.request_id).unwrap()[0].percent,
        Some(100)
    );
    assert_eq!(sink.persistence_failure_count(), 1);
}

#[test]
fn a_new_batch_observation_is_not_throttled_when_counts_and_status_match() {
    use linewise_core::course_batches::{
        BatchPosition, CourseBatchStage, ProgressBasis, ProgressUnit,
    };
    let (_path, app, repo, job) = observed_scope();
    let _scope = app.enter_processing_progress(&job).unwrap();
    let sink = app.processing_progress_sink().unwrap();
    let mut measured = observation(10, 100);
    measured.stage = CourseBatchStage::Text;
    measured.unit = ProgressUnit::Items;
    measured.basis = ProgressBasis::ReceivedInput;
    measured.batch = Some(BatchPosition { index: 0, total: 2 });
    sink.report(measured.clone());
    measured.batch = Some(BatchPosition { index: 1, total: 2 });
    sink.report(measured.clone());
    assert_eq!(
        repo.stage_progress(&job.command.request_id).unwrap()[0].measurement,
        measured
    );
    assert_eq!(sink.persistence_failure_count(), 0);
}
