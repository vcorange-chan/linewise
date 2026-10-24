#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
use async_trait::async_trait;
use linewise_app::{contract::ProcessSubtitleRequest, App};
use linewise_bootstrap::{
    alignment::TextFileRequest,
    assemble, defaults,
    processing_queue::{ProcessingCommand, ProcessingWorker, QueueIngress},
};
use linewise_core::{SubtitleFormat, TaskLifecycle};
use linewise_media::process::ProcessControl;
use linewise_providers::{transport::RawProvider, ProviderError};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
struct Groups {
    id: &'static str,
    calls: AtomicUsize,
    entered: Option<std::sync::mpsc::Sender<()>>,
    release: Option<Arc<std::sync::Barrier>>,
}
#[async_trait]
impl RawProvider for Groups {
    fn identity(&self) -> &str {
        self.id
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(entered) = &self.entered {
            entered.send(()).unwrap();
        }
        if let Some(release) = &self.release {
            release.wait();
        }
        Ok(br#"{"groups":[[0]]}"#.to_vec())
    }
}
fn provider(id: &'static str) -> Arc<Groups> {
    Arc::new(Groups {
        id,
        calls: AtomicUsize::new(0),
        entered: None,
        release: None,
    })
}
fn root() -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "linewise-worker-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&path).unwrap();
    path
}
fn app(path: &std::path::Path, p: Arc<dyn RawProvider>) -> App {
    assemble(defaults::sqlite(path, p).unwrap())
}
fn subtitle(n: u32, text: &str) -> ProcessingCommand {
    ProcessingCommand::Subtitle {
        request: ProcessSubtitleRequest {
            idempotency_key: format!("019a0000-0000-7000-8000-{n:012}"),
            source: format!("1\n00:00:00,000 --> 00:00:01,000\n{text}\n").into_bytes(),
            format: SubtitleFormat::Srt,
            language: "en".into(),
            media_duration_ms: None,
        },
    }
}
#[test]
fn second_command_is_durably_queued_while_first_provider_owns_app() {
    let path = root().join("state.sqlite");
    let (tx, rx) = std::sync::mpsc::channel();
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let p = Arc::new(Groups {
        id: "groups",
        calls: AtomicUsize::new(0),
        entered: Some(tx),
        release: Some(barrier.clone()),
    });
    let mut app = app(&path, p.clone());
    let ingress = QueueIngress::from_app(&app);
    let first = ingress
        .enqueue(
            subtitle(801, "First sentence."),
            100,
            &ProcessControl::default(),
        )
        .unwrap();
    let mut worker = ProcessingWorker::open(&ingress, "worker-a".into()).unwrap();
    let running = std::thread::spawn(move || {
        let result = worker.run_next(&mut app);
        (result, worker, app)
    });
    rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
    let second = ingress
        .enqueue(
            subtitle(802, "Second sentence."),
            101,
            &ProcessControl::default(),
        )
        .unwrap();
    assert_eq!(second.state, TaskLifecycle::Queued);
    assert_eq!(ingress.snapshot().unwrap().queue_depth, 1);
    assert_eq!(
        ingress
            .get(&first.command.request_id)
            .unwrap()
            .unwrap()
            .state,
        TaskLifecycle::Active
    );
    assert!(ProcessingWorker::open(&ingress, "worker-b".into()).is_err());
    assert_eq!(p.calls.load(Ordering::SeqCst), 1);
    // Queued cancellation cannot touch the first operation's cancellation flag.
    assert_eq!(
        ingress
            .cancel(&second.command.request_id, second.revision)
            .unwrap()
            .state,
        TaskLifecycle::Cancelled
    );
    barrier.wait();
    let (done, mut worker, mut app) = running.join().unwrap();
    assert_eq!(done.unwrap().unwrap().state, TaskLifecycle::Completed);
    assert!(worker.run_next(&mut app).unwrap().is_none());
    assert_eq!(p.calls.load(Ordering::SeqCst), 1);
}
#[test]
fn accepted_text_survives_source_delete_reopen_and_replays_without_io() {
    let root = root();
    let path = root.join("state.sqlite");
    let source = root.join("reading.txt");
    std::fs::write(&source, "Exact reading text.").unwrap();
    let command = ProcessingCommand::TextFile {
        request: TextFileRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000803".into(),
            source_path: source.clone(),
            language: "en".into(),
            audio_path: None,
        },
        config: None,
    };
    let p = provider("groups");
    let initial = app(&path, p.clone());
    let ingress = QueueIngress::from_app(&initial);
    let queued = ingress
        .enqueue(command.clone(), 100, &ProcessControl::default())
        .unwrap();
    assert!(queued.command.file_envelope.is_some());
    std::fs::remove_file(source).unwrap();
    drop(initial);
    drop(ingress);
    let mut reopened = app(&path, p.clone());
    let ingress = QueueIngress::from_app(&reopened);
    let mut worker = ProcessingWorker::open(&ingress, "restarted".into()).unwrap();
    let done = worker.run_next(&mut reopened).unwrap().unwrap();
    assert_eq!(done.state, TaskLifecycle::Completed);
    let replay = ingress
        .enqueue(command, 500, &ProcessControl::default())
        .unwrap();
    assert_eq!(replay, done);
    assert_eq!(replay.command.created_at_ms, 100);
    assert_eq!(p.calls.load(Ordering::SeqCst), 0);
}
#[test]
fn changed_service_stops_original_job_and_blocks_fifo_until_cancelled() {
    let root = root();
    let path = root.join("state.sqlite");
    let old = provider("old-service");
    let mut app = app(&path, old.clone());
    let ingress = QueueIngress::from_app(&app);
    let original = ingress
        .enqueue(
            subtitle(804, "Original sentence."),
            100,
            &ProcessControl::default(),
        )
        .unwrap();
    ingress
        .enqueue(
            subtitle(805, "Later sentence."),
            101,
            &ProcessControl::default(),
        )
        .unwrap();
    let new = provider("new-service");
    app.replace_provider(new.clone());
    let mut worker = ProcessingWorker::open(&ingress, "worker".into()).unwrap();
    let stopped = worker.run_next(&mut app).unwrap().unwrap();
    assert_eq!(stopped.state, TaskLifecycle::NeedsManual);
    assert_eq!(stopped.failure.unwrap().code, "service_context_changed");
    assert!(worker.run_next(&mut app).unwrap().is_none());
    assert_eq!(new.calls.load(Ordering::SeqCst), 0);
    assert_eq!(old.calls.load(Ordering::SeqCst), 0);
    let current = ingress.get(&original.command.request_id).unwrap().unwrap();
    ingress
        .cancel(&original.command.request_id, current.revision)
        .unwrap();
    app.replace_provider(old.clone());
    assert_eq!(
        worker.run_next(&mut app).unwrap().unwrap().state,
        TaskLifecycle::Completed
    );
}
#[test]
fn worker_cannot_run_another_database_and_lock_releases_on_drop() {
    let root = root();
    let one = app(&root.join("one.sqlite"), provider("groups"));
    let mut two = app(&root.join("two.sqlite"), provider("groups"));
    let ingress = QueueIngress::from_app(&one);
    ingress
        .enqueue(
            subtitle(806, "Must stay queued."),
            100,
            &ProcessControl::default(),
        )
        .unwrap();
    let mut worker = ProcessingWorker::open(&ingress, "worker-one".into()).unwrap();
    assert!(worker
        .run_next(&mut two)
        .unwrap_err()
        .contains("different databases"));
    assert_eq!(
        ingress.snapshot().unwrap().jobs[0].state,
        TaskLifecycle::Queued
    );
    drop(worker);
    assert!(ProcessingWorker::open(&ingress, "worker-two".into()).is_ok());
}

struct KilledDispatch {
    marker: Option<PathBuf>,
    calls: Arc<AtomicUsize>,
}
#[async_trait]
impl RawProvider for KilledDispatch {
    fn identity(&self) -> &str {
        "queue-kill-fixture"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(marker) = &self.marker {
            std::fs::write(marker, b"dispatch entered without response").unwrap();
            loop {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        panic!("an unknown dispatch must never be sent again")
    }
}
#[test]
fn queue_worker_child() {
    let Some(directory) = std::env::var_os("LINEWISE_QUEUE_WORKER_CHILD") else {
        return;
    };
    let root = PathBuf::from(directory);
    let mut app = app(
        &root.join("state.sqlite"),
        Arc::new(KilledDispatch {
            marker: Some(root.join("sent.marker")),
            calls: Arc::new(AtomicUsize::new(0)),
        }),
    );
    let ingress = QueueIngress::from_app(&app);
    let mut worker = ProcessingWorker::open(&ingress, "child-worker".into()).unwrap();
    let _ = worker.run_next(&mut app);
}
#[test]
fn killed_worker_recovers_original_job_without_resending_unknown_dispatch() {
    let root = root();
    let path = root.join("state.sqlite");
    let calls = Arc::new(AtomicUsize::new(0));
    let mut app = app(
        &path,
        Arc::new(KilledDispatch {
            marker: None,
            calls: calls.clone(),
        }),
    );
    let ingress = QueueIngress::from_app(&app);
    let first = ingress
        .enqueue(
            subtitle(807, "Dispatched original sentence."),
            100,
            &ProcessControl::default(),
        )
        .unwrap();
    ingress
        .enqueue(
            subtitle(808, "Must wait behind unknown result."),
            101,
            &ProcessControl::default(),
        )
        .unwrap();
    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut child = Child(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "queue_worker_child", "--nocapture"])
            .env("LINEWISE_QUEUE_WORKER_CHILD", &root)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let start = std::time::Instant::now();
    while !root.join("sent.marker").exists() {
        assert!(
            child.0.try_wait().unwrap().is_none(),
            "child exited before sending"
        );
        assert!(
            start.elapsed() < std::time::Duration::from_secs(15),
            "child did not reach dispatch"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(ProcessingWorker::open(&ingress, "cannot-steal-live-worker".into()).is_err());
    child.0.kill().unwrap();
    child.0.wait().unwrap();
    let mut worker = ProcessingWorker::open(&ingress, "recovered-worker".into()).unwrap();
    let interrupted = ingress.get(&first.command.request_id).unwrap().unwrap();
    assert_eq!(interrupted.state, TaskLifecycle::Interrupted);
    assert!(worker.run_next(&mut app).unwrap().is_none());
    let awaiting = worker
        .resume(&mut app, &first.command.request_id, interrupted.revision)
        .unwrap();
    assert_eq!(awaiting.state, TaskLifecycle::NeedsManual);
    assert_eq!(
        awaiting.failure.unwrap().kind,
        linewise_core::processing_queue::FailureKind::Ambiguous
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(worker.run_next(&mut app).unwrap().is_none());
}

#[test]
fn direct_ingress_default_names_are_allocated_from_original_typed_file_path() {
    let directory = root();
    let source = directory.join("Natural lecture.txt");
    std::fs::write(&source, "A retained reading lesson.").unwrap();
    let app = app(&directory.join("names.sqlite"), provider("names"));
    let ingress = QueueIngress::from_app(&app);
    for (number, expected) in [(991, "Natural lecture.txt"), (992, "Natural lecture1.txt")] {
        let command = ProcessingCommand::TextFile {
            request: TextFileRequest {
                idempotency_key: format!("019a0000-0000-7000-8000-{number:012}"),
                source_path: source.clone(),
                language: "en".into(),
                audio_path: None,
            },
            config: None,
        };
        let accepted = ingress
            .enqueue(command, 100, &ProcessControl::default())
            .unwrap();
        let display = app
            .processing_queue_repo()
            .display(&accepted.command.request_id)
            .unwrap()
            .unwrap();
        assert_eq!(display.display_name, expected);
    }
}
