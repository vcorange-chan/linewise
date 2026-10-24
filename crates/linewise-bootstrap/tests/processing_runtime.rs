#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
use async_trait::async_trait;
use linewise_app::{contract::ProcessSubtitleRequest, App};
use linewise_bootstrap::{
    assemble, defaults,
    processing_queue::ProcessingCommand,
    processing_runtime::{ProcessingHandle, ProcessingRuntime},
};
use linewise_core::{processing_queue::ProcessingJob, SubtitleFormat, TaskLifecycle};
use linewise_media::process::ProcessControl;
use linewise_providers::{transport::RawProvider, NotSentCause, ProviderError};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Duration,
};

struct Provider {
    id: &'static str,
    calls: AtomicUsize,
    entered: Option<mpsc::Sender<()>>,
    release: Mutex<Option<futures::channel::oneshot::Receiver<Vec<u8>>>>,
    fail_once: bool,
}
#[async_trait]
impl RawProvider for Provider {
    fn identity(&self) -> &str {
        self.id
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(entered) = &self.entered {
            let _ = entered.send(());
        }
        let receiver = self.release.lock().unwrap().take();
        if let Some(receiver) = receiver {
            return Ok(receiver.await.unwrap());
        }
        if self.fail_once && call == 0 {
            return Err(ProviderError::NotSent {
                cause: NotSentCause::TransportBeforeSend {
                    detail: "fixture before-send rejection".into(),
                },
            });
        }
        Ok(br#"{"groups":[[0]]}"#.to_vec())
    }
}
fn provider(id: &'static str) -> Arc<Provider> {
    Arc::new(Provider {
        id,
        calls: AtomicUsize::new(0),
        entered: None,
        release: Mutex::new(None),
        fail_once: false,
    })
}
fn gated() -> (
    Arc<Provider>,
    mpsc::Receiver<()>,
    futures::channel::oneshot::Sender<Vec<u8>>,
) {
    let (entered, receive) = mpsc::channel();
    let (send, release) = futures::channel::oneshot::channel();
    (
        Arc::new(Provider {
            id: "runtime-fixture",
            calls: AtomicUsize::new(0),
            entered: Some(entered),
            release: Mutex::new(Some(release)),
            fail_once: false,
        }),
        receive,
        send,
    )
}
fn root() -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "linewise-runtime-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}
fn app(path: &Path, provider: Arc<dyn RawProvider>) -> App {
    assemble(defaults::sqlite(path, provider).unwrap())
}
fn command(n: u32) -> ProcessingCommand {
    ProcessingCommand::Subtitle {
        request: ProcessSubtitleRequest {
            idempotency_key: format!("019a0000-0000-7000-8000-{n:012}"),
            source: format!("1\n00:00:00,000 --> 00:00:01,000\nSentence number {n}.\n")
                .into_bytes(),
            format: SubtitleFormat::Srt,
            language: "en".into(),
            media_duration_ms: None,
        },
    }
}
fn enqueue(handle: &ProcessingHandle, n: u32) -> ProcessingJob {
    handle
        .enqueue(command(n), 100, &ProcessControl::default())
        .unwrap()
}
fn wait(handle: &ProcessingHandle, key: &str) -> ProcessingJob {
    let handle = handle.clone();
    let key = key.to_owned();
    let (send, read) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(futures::executor::block_on(handle.wait(&key)));
    });
    read.recv_timeout(Duration::from_secs(10))
        .expect("result wait timed out")
        .unwrap()
}

#[test]
fn busy_worker_accepts_second_job_and_queued_cancel_does_not_touch_active_work() {
    let path = root().join("state.sqlite");
    let (provider, entered, release) = gated();
    let mut runtime = ProcessingRuntime::start(app(&path, provider.clone()), "one".into()).unwrap();
    let handle = runtime.handle();
    let first = enqueue(&handle, 901);
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    let second = enqueue(&handle, 902);
    assert_eq!(handle.overview().unwrap().queue_depth, 1);
    let cancelled = handle
        .cancel(&second.command.request_id, second.revision)
        .unwrap();
    assert_eq!(cancelled.state, TaskLifecycle::Cancelled);
    assert_eq!(
        wait(&handle, &second.command.request_id).state,
        TaskLifecycle::Cancelled
    );
    release.send(br#"{"groups":[[0]]}"#.to_vec()).unwrap();
    assert_eq!(
        wait(&handle, &first.command.request_id).state,
        TaskLifecycle::Completed
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    runtime.shutdown().unwrap();
}

#[test]
fn cancelling_active_job_preserves_raw_and_later_job_has_a_fresh_cancel_scope() {
    let path = root().join("state.sqlite");
    let (provider, entered, release) = gated();
    let mut runtime = ProcessingRuntime::start(app(&path, provider.clone()), "one".into()).unwrap();
    let handle = runtime.handle();
    let first = enqueue(&handle, 903);
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    let second = enqueue(&handle, 904);
    let current = handle.get(&first.command.request_id).unwrap().unwrap();
    handle
        .cancel(&current.command.request_id, current.revision)
        .unwrap();
    release.send(br#"{"groups":[[0]]}"#.to_vec()).unwrap();
    assert_eq!(
        wait(&handle, &first.command.request_id).state,
        TaskLifecycle::Cancelled
    );
    assert_eq!(
        wait(&handle, &second.command.request_id).state,
        TaskLifecycle::Completed
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
    runtime.shutdown().unwrap();
}

#[test]
fn resume_ack_is_persisted_before_wake_and_never_leaps_over_a_paused_head() {
    let path = root().join("state.sqlite");
    let provider = Arc::new(Provider {
        id: "runtime-fixture",
        calls: AtomicUsize::new(0),
        entered: None,
        release: Mutex::new(None),
        fail_once: true,
    });
    let mut runtime = ProcessingRuntime::start(app(&path, provider.clone()), "one".into()).unwrap();
    let handle = runtime.handle();
    let first = enqueue(&handle, 905);
    let paused = wait(&handle, &first.command.request_id);
    assert_eq!(paused.state, TaskLifecycle::AwaitingRetry);
    let second = enqueue(&handle, 906);
    assert_eq!(second.state, TaskLifecycle::Queued);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    let app = handle.app();
    let guard = futures::executor::block_on(app.lock());
    let receipt = handle
        .resume(&first.command.request_id, paused.revision)
        .unwrap();
    assert_eq!(receipt.state, TaskLifecycle::Active);
    let observer = defaults::sqlite(&path, provider.clone()).unwrap();
    let persisted = observer
        .stores
        .queue
        .get(&first.command.request_id)
        .unwrap()
        .unwrap();
    // The worker no longer owns the UI App lock while running. It may already
    // finish after the durable resume acknowledgement, even with this unrelated
    // UI guard retained; ownership and the acknowledged generation must agree.
    assert_eq!(persisted.command, receipt.command);
    assert_eq!(persisted.generation, receipt.generation);
    assert_eq!(persisted.worker, receipt.worker);
    assert!(persisted.revision >= receipt.revision);
    assert!(matches!(
        persisted.state,
        TaskLifecycle::Active | TaskLifecycle::Completed
    ));
    drop(guard);
    assert_eq!(
        wait(&handle, &first.command.request_id).state,
        TaskLifecycle::Completed
    );
    assert_eq!(
        wait(&handle, &second.command.request_id).state,
        TaskLifecycle::Completed
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 3);
    runtime.shutdown().unwrap();
}

#[test]
fn ambiguous_is_manual_and_restart_resume_never_redispatches_the_unknown_task() {
    use linewise_core::processing_queue::FailureKind;
    struct Unknown(AtomicUsize);
    #[async_trait]
    impl RawProvider for Unknown {
        fn identity(&self) -> &str {
            "runtime-unknown-fixture"
        }
        async fn send(&self, task: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            })
        }
    }
    let path = root().join("state.sqlite");
    let fixture = Arc::new(Unknown(AtomicUsize::new(0)));
    let mut runtime = ProcessingRuntime::start(app(&path, fixture.clone()), "one".into()).unwrap();
    let handle = runtime.handle();
    let first = enqueue(&handle, 940);
    let paused = wait(&handle, &first.command.request_id);
    assert_eq!(paused.state, TaskLifecycle::NeedsManual);
    let failure = paused.failure.clone().unwrap();
    assert_eq!(failure.kind, FailureKind::Ambiguous);
    assert_eq!(failure.code, "semantic_grouping.dispatch_ambiguous");
    let task = failure.task_id.clone().unwrap();
    let observer = defaults::sqlite(&path, fixture.clone()).unwrap();
    let before = observer.stores.checkpoints.dispatch_audit(&task).unwrap();
    assert_eq!(fixture.0.load(Ordering::SeqCst), 1);
    runtime.shutdown().unwrap();

    let mut reopened = ProcessingRuntime::start(app(&path, fixture.clone()), "two".into()).unwrap();
    let handle = reopened.handle();
    let saved = handle.get(&first.command.request_id).unwrap().unwrap();
    assert_eq!(saved.state, TaskLifecycle::NeedsManual);
    assert_eq!(saved.failure, Some(failure.clone()));
    handle
        .resume(&saved.command.request_id, saved.revision)
        .unwrap();
    let again = wait(&handle, &saved.command.request_id);
    assert_eq!(again.state, TaskLifecycle::NeedsManual);
    assert_eq!(again.failure, Some(failure));
    assert_eq!(fixture.0.load(Ordering::SeqCst), 1);
    assert_eq!(
        observer.stores.checkpoints.dispatch_audit(&task).unwrap(),
        before
    );
    reopened.shutdown().unwrap();
}

#[test]
fn cancel_queued_follower_then_manual_head_keeps_worker_live_without_redispatch() {
    struct Unknown(AtomicUsize);
    #[async_trait]
    impl RawProvider for Unknown {
        fn identity(&self) -> &str {
            "cancel-manual-head-fixture"
        }
        async fn send(&self, task: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            })
        }
    }
    let path = root().join("state.sqlite");
    let fixture = Arc::new(Unknown(AtomicUsize::new(0)));
    let mut runtime = ProcessingRuntime::start(app(&path, fixture.clone()), "one".into()).unwrap();
    let handle = runtime.handle();
    let first = enqueue(&handle, 961);
    let paused = wait(&handle, &first.command.request_id);
    assert_eq!(paused.state, TaskLifecycle::NeedsManual);
    let failure = paused.failure.clone();
    let follower = enqueue(&handle, 962);
    assert_eq!(follower.state, TaskLifecycle::Queued);
    assert_eq!(handle.overview().unwrap().queue_depth, 1);
    assert_eq!(fixture.0.load(Ordering::SeqCst), 1);

    // Exact desktop sequence: stop the queued long task before unblocking its head.
    assert_eq!(
        handle
            .cancel(&follower.command.request_id, follower.revision)
            .unwrap()
            .state,
        TaskLifecycle::Cancelled
    );
    let cancelled = handle
        .cancel(&paused.command.request_id, paused.revision)
        .unwrap();
    assert_eq!(cancelled.state, TaskLifecycle::Cancelled);
    assert_eq!(cancelled.failure, failure);
    assert_eq!(handle.overview().unwrap().queue_depth, 0);

    // A third operation actually reaches the provider: the same worker survived
    // both cancellations. The original unknown request must never be replayed.
    let third = enqueue(&handle, 963);
    assert_eq!(
        wait(&handle, &third.command.request_id).state,
        TaskLifecycle::NeedsManual
    );
    assert_eq!(fixture.0.load(Ordering::SeqCst), 2);
    assert!(handle.runtime_notice().is_none());
    assert!(handle.runtime_failure().is_none());
    runtime.shutdown().unwrap();
    assert!(runtime.shutdown_completed());

    let mut reopened = ProcessingRuntime::start(app(&path, fixture.clone()), "two".into()).unwrap();
    let handle = reopened.handle();
    assert_eq!(
        handle
            .get(&first.command.request_id)
            .unwrap()
            .unwrap()
            .state,
        TaskLifecycle::Cancelled
    );
    assert_eq!(
        handle
            .get(&follower.command.request_id)
            .unwrap()
            .unwrap()
            .state,
        TaskLifecycle::Cancelled
    );
    assert_eq!(
        handle
            .get(&third.command.request_id)
            .unwrap()
            .unwrap()
            .state,
        TaskLifecycle::NeedsManual
    );
    assert_eq!(fixture.0.load(Ordering::SeqCst), 2);
    reopened.shutdown().unwrap();
}

#[test]
fn provider_publication_refreshes_ingress_but_old_paused_identity_cannot_dispatch_to_new_service() {
    let path = root().join("state.sqlite");
    let old = Arc::new(Provider {
        id: "old",
        calls: AtomicUsize::new(0),
        entered: None,
        release: Mutex::new(None),
        fail_once: true,
    });
    let mut runtime = ProcessingRuntime::start(app(&path, old.clone()), "one".into()).unwrap();
    let handle = runtime.handle();
    let first = enqueue(&handle, 907);
    let paused = wait(&handle, &first.command.request_id);
    let new = provider("new");
    futures::executor::block_on(handle.replace_provider(new.clone())).unwrap();
    let second = enqueue(&handle, 908);
    assert_eq!(second.command.service_identity, "new");
    handle
        .resume(&first.command.request_id, paused.revision)
        .unwrap();
    let stopped = wait(&handle, &first.command.request_id);
    assert_eq!(stopped.state, TaskLifecycle::NeedsManual);
    assert_eq!(new.calls.load(Ordering::SeqCst), 0);
    handle
        .cancel(&first.command.request_id, stopped.revision)
        .unwrap();
    assert_eq!(
        wait(&handle, &second.command.request_id).state,
        TaskLifecycle::Completed
    );
    assert_eq!(new.calls.load(Ordering::SeqCst), 1);
    runtime.shutdown().unwrap();
}

#[test]
fn shutdown_keeps_os_lock_until_received_raw_is_saved_then_reopen_reuses_that_raw() {
    let path = root().join("state.sqlite");
    let (provider, entered, release) = gated();
    let runtime = ProcessingRuntime::start(app(&path, provider.clone()), "one".into()).unwrap();
    let handle = runtime.handle();
    let first = enqueue(&handle, 909);
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    let second = enqueue(&handle, 910);
    let closing = std::thread::spawn(move || {
        let mut runtime = runtime;
        runtime.shutdown()
    });
    let waiting = handle.clone();
    let key = second.command.request_id.clone();
    let (stop_send, stop_read) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = stop_send.send(futures::executor::block_on(waiting.wait(&key)));
    });
    assert!(stop_read
        .recv_timeout(Duration::from_secs(10))
        .unwrap()
        .is_err());
    // The fixture has not returned: the original worker must still own the lock.
    assert!(ProcessingRuntime::start(app(&path, provider.clone()), "too-early".into()).is_err());
    release.send(br#"{"groups":[[0]]}"#.to_vec()).unwrap();
    closing.join().unwrap().unwrap();
    let paused = handle.get(&first.command.request_id).unwrap().unwrap();
    assert!(matches!(
        paused.state,
        TaskLifecycle::NeedsManual | TaskLifecycle::Completed
    ));
    assert_eq!(
        handle
            .get(&second.command.request_id)
            .unwrap()
            .unwrap()
            .state,
        TaskLifecycle::Queued
    );
    assert!(handle
        .resume(&first.command.request_id, paused.revision)
        .is_err());
    assert!(handle
        .enqueue(command(911), 100, &ProcessControl::default())
        .is_err());
    let mut reopened =
        ProcessingRuntime::start(app(&path, provider.clone()), "reopened".into()).unwrap();
    let fresh = reopened.handle();
    if paused.state != TaskLifecycle::Completed {
        fresh
            .resume(&first.command.request_id, paused.revision)
            .unwrap();
    }
    assert_eq!(
        wait(&fresh, &first.command.request_id).state,
        TaskLifecycle::Completed
    );
    assert_eq!(
        wait(&fresh, &second.command.request_id).state,
        TaskLifecycle::Completed
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
    reopened.shutdown().unwrap();
}

#[test]
fn many_async_waiters_observe_completion_without_lost_notifications() {
    let path = root().join("state.sqlite");
    let provider = provider("runtime-fixture");
    let mut runtime = ProcessingRuntime::start(app(&path, provider.clone()), "one".into()).unwrap();
    let handle = runtime.handle();
    for n in 920..928 {
        let job = enqueue(&handle, n);
        let answers = futures::executor::block_on(futures::future::join_all(
            (0..12).map(|_| handle.wait(&job.command.request_id)),
        ));
        assert!(answers
            .into_iter()
            .all(|r| r.unwrap().state == TaskLifecycle::Completed));
    }
    assert_eq!(provider.calls.load(Ordering::SeqCst), 8);
    runtime.shutdown().unwrap();
}

#[test]
fn owner_drop_releases_lock_even_while_old_handles_remain_and_pending_app_lock_is_interruptible() {
    let path = root().join("state.sqlite");
    let provider = provider("runtime-fixture");
    let runtime = ProcessingRuntime::start(app(&path, provider.clone()), "one".into()).unwrap();
    let handle = runtime.handle();
    let app_lock = handle.app();
    let guard = futures::executor::block_on(app_lock.lock());
    let job = enqueue(&handle, 929);
    let (send, read) = mpsc::channel();
    std::thread::spawn(move || {
        drop(runtime);
        let _ = send.send(());
    });
    read.recv_timeout(Duration::from_secs(10))
        .expect("shutdown waited for an unrelated App guard");
    assert_eq!(
        handle.get(&job.command.request_id).unwrap().unwrap().state,
        TaskLifecycle::Queued
    );
    drop(guard);
    let mut next = ProcessingRuntime::start(app(&path, provider.clone()), "two".into()).unwrap();
    assert_eq!(
        wait(&next.handle(), &job.command.request_id).state,
        TaskLifecycle::Completed
    );
    next.shutdown().unwrap();
}

#[test]
fn cancelled_admission_uses_its_own_token_and_does_not_cancel_current_job() {
    let root = root();
    let path = root.join("state.sqlite");
    let (provider, entered, release) = gated();
    let mut runtime = ProcessingRuntime::start(app(&path, provider.clone()), "one".into()).unwrap();
    let handle = runtime.handle();
    let first = enqueue(&handle, 930);
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    let source = root.join("cancelled.txt");
    std::fs::write(&source, "Cancelled admission.").unwrap();
    let control = ProcessControl::default();
    control.cancel();
    let text = ProcessingCommand::TextFile {
        request: linewise_bootstrap::alignment::TextFileRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000931".into(),
            source_path: source,
            language: "en".into(),
            audio_path: None,
        },
        config: None,
    };
    assert!(handle.enqueue(text, 100, &control).is_err());
    release.send(br#"{"groups":[[0]]}"#.to_vec()).unwrap();
    assert_eq!(
        wait(&handle, &first.command.request_id).state,
        TaskLifecycle::Completed
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    runtime.shutdown().unwrap();
}

struct PausedAcceptance {
    inner: Arc<dyn linewise_core::ports::IdempotencyStore>,
    entered: Mutex<Option<mpsc::Sender<()>>>,
    release: Arc<std::sync::Barrier>,
}

#[test]
fn request_cancel_during_file_acceptance_cannot_be_lost_or_cancel_other_active_job() {
    let root = root();
    let path = root.join("state.sqlite");
    let source = root.join("input.txt");
    std::fs::write(&source, "Do not enqueue after cancellation.").unwrap();
    let (provider, entered_first, finish_first) = gated();
    let mut spec = defaults::sqlite(&path, provider.clone()).unwrap();
    let (entered_copy, read_copy) = mpsc::channel();
    let release_copy = Arc::new(std::sync::Barrier::new(2));
    spec.stores.idempotency = Arc::new(PausedAcceptance {
        inner: spec.stores.idempotency.clone(),
        entered: Mutex::new(Some(entered_copy)),
        release: release_copy.clone(),
    });
    let mut runtime = ProcessingRuntime::start(assemble(spec), "admission-cancel".into()).unwrap();
    let handle = runtime.handle();
    let first = enqueue(&handle, 935);
    entered_first.recv_timeout(Duration::from_secs(10)).unwrap();
    let key = "019a0000-0000-7000-8000-000000000936";
    let command = ProcessingCommand::TextFile {
        request: linewise_bootstrap::alignment::TextFileRequest {
            idempotency_key: key.into(),
            source_path: source,
            language: "en".into(),
            audio_path: None,
        },
        config: None,
    };
    let control = ProcessControl::default();
    let admission_control = control.clone();
    let admission = handle.clone();
    let copy = std::thread::spawn(move || admission.enqueue(command, 100, &admission_control));
    read_copy.recv_timeout(Duration::from_secs(10)).unwrap();
    control.cancel();
    assert!(handle.cancel_request(key).unwrap().is_none());
    release_copy.wait();
    assert!(copy.join().unwrap().is_err());
    assert!(handle.get(key).unwrap().is_none());
    let queued = enqueue(&handle, 937);
    assert_eq!(
        handle
            .cancel_request(&queued.command.request_id)
            .unwrap()
            .unwrap()
            .state,
        TaskLifecycle::Cancelled
    );
    finish_first.send(br#"{"groups":[[0]]}"#.to_vec()).unwrap();
    assert_eq!(
        wait(&handle, &first.command.request_id).state,
        TaskLifecycle::Completed
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    runtime.shutdown().unwrap();
}
impl linewise_core::ports::IdempotencyStore for PausedAcceptance {
    fn begin_processing(
        &self,
        key: &str,
        fp: &str,
        identity: &str,
        envelope: Option<&str>,
        now: i64,
    ) -> Result<linewise_core::ports::IdemBegin, linewise_core::ports::StorageError> {
        self.inner
            .begin_processing(key, fp, identity, envelope, now)
    }
    fn begin_file_command(
        &self,
        key: &str,
        envelope: &str,
        now: i64,
    ) -> Result<linewise_core::file_command::FileCommandReceipt, linewise_core::ports::StorageError>
    {
        let result = self.inner.begin_file_command(key, envelope, now)?;
        let entered = self.entered.lock().unwrap().take();
        if let Some(entered) = entered {
            entered.send(()).unwrap();
            self.release.wait();
        }
        Ok(result)
    }
    fn save_file_inputs(
        &self,
        key: &str,
        envelope: &str,
        old: Option<&linewise_core::file_command::FileInputManifest>,
        next: &linewise_core::file_command::FileInputManifest,
    ) -> Result<(), linewise_core::ports::StorageError> {
        self.inner.save_file_inputs(key, envelope, old, next)
    }
    fn begin_file_business(
        &self,
        key: &str,
        envelope: &str,
        fp: &str,
        now: i64,
    ) -> Result<linewise_core::ports::IdemBegin, linewise_core::ports::StorageError> {
        self.inner.begin_file_business(key, envelope, fp, now)
    }
    fn begin(
        &self,
        key: &str,
        fp: &str,
        now: i64,
    ) -> Result<linewise_core::ports::IdemBegin, linewise_core::ports::StorageError> {
        self.inner.begin(key, fp, now)
    }
    fn finish(
        &self,
        key: &str,
        fp: &str,
        bytes: &[u8],
    ) -> Result<(), linewise_core::ports::StorageError> {
        self.inner.finish(key, fp, bytes)
    }
}

#[test]
fn service_publication_during_capture_conflicts_without_rebinding_original_file_receipt() {
    let root = root();
    let path = root.join("state.sqlite");
    let source = root.join("original.txt");
    std::fs::write(&source, "Exact original text.").unwrap();
    let old = provider("old");
    let mut spec = defaults::sqlite(&path, old.clone()).unwrap();
    let (entered, read) = mpsc::channel();
    let release = Arc::new(std::sync::Barrier::new(2));
    spec.stores.idempotency = Arc::new(PausedAcceptance {
        inner: spec.stores.idempotency.clone(),
        entered: Mutex::new(Some(entered)),
        release: release.clone(),
    });
    let mut runtime = ProcessingRuntime::start(assemble(spec), "one".into()).unwrap();
    let handle = runtime.handle();
    let command = ProcessingCommand::TextFile {
        request: linewise_bootstrap::alignment::TextFileRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000932".into(),
            source_path: source,
            language: "en".into(),
            audio_path: None,
        },
        config: None,
    };
    let admission = handle.clone();
    let capture =
        std::thread::spawn(move || admission.enqueue(command, 100, &ProcessControl::default()));
    read.recv_timeout(Duration::from_secs(10)).unwrap();
    let new = provider("new");
    // Replacement can finish while capture is blocked: no App/control lock is
    // held over file acceptance. The final publication generation must differ.
    futures::executor::block_on(handle.replace_provider(new.clone())).unwrap();
    release.wait();
    assert!(capture
        .join()
        .unwrap()
        .unwrap_err()
        .contains("configuration changed"));
    assert!(handle.overview().unwrap().jobs.is_empty());
    assert_eq!(old.calls.load(Ordering::SeqCst), 0);
    assert_eq!(new.calls.load(Ordering::SeqCst), 0);
    let sql = rusqlite::Connection::open(path).unwrap();
    let count: u64 = sql
        .query_row("SELECT COUNT(*) FROM file_commands", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
    runtime.shutdown().unwrap();
}

#[test]
fn shutdown_cancels_and_joins_in_progress_admission_without_publishing_it() {
    let root = root();
    let path = root.join("state.sqlite");
    let source = root.join("original.txt");
    std::fs::write(&source, "Exact original text.").unwrap();
    let mut spec = defaults::sqlite(&path, provider("runtime-fixture")).unwrap();
    let (entered, read) = mpsc::channel();
    let release = Arc::new(std::sync::Barrier::new(2));
    spec.stores.idempotency = Arc::new(PausedAcceptance {
        inner: spec.stores.idempotency.clone(),
        entered: Mutex::new(Some(entered)),
        release: release.clone(),
    });
    let application = assemble(spec);
    let stop_token = application.cancellation_token();
    let runtime = ProcessingRuntime::start(application, "one".into()).unwrap();
    let handle = runtime.handle();
    let command = ProcessingCommand::TextFile {
        request: linewise_bootstrap::alignment::TextFileRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000933".into(),
            source_path: source,
            language: "en".into(),
            audio_path: None,
        },
        config: None,
    };
    let admission = handle.clone();
    let capture =
        std::thread::spawn(move || admission.enqueue(command, 100, &ProcessControl::default()));
    read.recv_timeout(Duration::from_secs(10)).unwrap();
    let (done, closed) = mpsc::channel();
    let closing = std::thread::spawn(move || {
        let mut runtime = runtime;
        let result = runtime.shutdown();
        done.send(result).unwrap();
    });
    let start = std::time::Instant::now();
    while !stop_token.is_cancelled() {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(matches!(closed.try_recv(), Err(mpsc::TryRecvError::Empty)));
    release.wait();
    assert!(capture.join().unwrap().is_err());
    closed
        .recv_timeout(Duration::from_secs(10))
        .unwrap()
        .unwrap();
    closing.join().unwrap();
    assert!(handle.overview().unwrap().jobs.is_empty());
}

#[test]
fn suspended_start_does_not_consume_old_jobs_until_provider_initialization_publishes() {
    let path = root().join("state.sqlite");
    let provider = provider("configured-P1");
    let initial = app(&path, provider.clone());
    let ingress = linewise_bootstrap::processing_queue::QueueIngress::from_app(&initial);
    let old = ingress
        .enqueue(command(934), 100, &ProcessControl::default())
        .unwrap();
    drop(initial);
    let unconfigured = app(
        &path,
        Arc::new(linewise_providers::transport::UnconfiguredProvider),
    );
    let mut runtime = ProcessingRuntime::start_suspended(unconfigured, "one".into()).unwrap();
    let handle = runtime.handle();
    assert_eq!(
        handle.get(&old.command.request_id).unwrap().unwrap().state,
        TaskLifecycle::Queued
    );
    assert!(handle
        .enqueue(command(935), 100, &ProcessControl::default())
        .unwrap_err()
        .contains("initialization incomplete"));
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    futures::executor::block_on(handle.replace_provider(provider.clone())).unwrap();
    assert_eq!(
        wait(&handle, &old.command.request_id).state,
        TaskLifecycle::Completed
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    runtime.shutdown().unwrap();
}

#[test]
fn storage_ack_failure_stops_consumption_and_reopen_replays_the_committed_business_result() {
    let path = root().join("state.sqlite");
    let provider = provider("runtime-fixture");
    let mut runtime = ProcessingRuntime::start(app(&path, provider.clone()), "one".into()).unwrap();
    let handle = runtime.handle();
    let app_lock = handle.app();
    let guard = futures::executor::block_on(app_lock.lock());
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch("CREATE TRIGGER fail_queue_ack BEFORE UPDATE OF result ON processing_jobs WHEN NEW.state='completed' BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    let first = enqueue(&handle, 936);
    let second = enqueue(&handle, 937);
    drop(guard);
    let waiting = handle.clone();
    let key = first.command.request_id.clone();
    let (send, read) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(futures::executor::block_on(waiting.wait(&key)));
    });
    let failure = read
        .recv_timeout(Duration::from_secs(10))
        .unwrap()
        .unwrap_err();
    assert!(failure.contains("queue settlement could not be saved"));
    let diagnostic = handle.runtime_failure().unwrap();
    assert_eq!(diagnostic.code, "processing.queue_settlement_failed");
    assert_eq!(
        diagnostic.message,
        "无法保存任务结算状态，原任务与已保存结果保留。"
    );
    let public = linewise_bootstrap::processing_api::command(&handle, r#"{"queue_snapshot":{}}"#)
        .unwrap()
        .unwrap();
    let snapshot: serde_json::Value = serde_json::from_str(&public).unwrap();
    assert_eq!(
        snapshot["runtime_failure"],
        serde_json::to_value(diagnostic).unwrap()
    );
    assert!(!public.contains("injected"));
    assert!(!public.contains(path.to_string_lossy().as_ref()));
    assert!(!failure.contains("injected")); // No raw SQLite message.
    assert!(!failure.contains(path.to_string_lossy().as_ref()));
    assert_eq!(
        handle.runtime_notice(),
        Some("处理引擎已停止，原任务保留；请关闭并重新打开应用。")
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    assert!(handle
        .overview()
        .unwrap()
        .jobs
        .iter()
        .all(|job| job.allowed_actions.is_empty()));
    assert!(handle.actions_for(&second).unwrap().is_empty());
    assert_eq!(
        handle
            .get(&second.command.request_id)
            .unwrap()
            .unwrap()
            .state,
        TaskLifecycle::Queued
    );
    assert_eq!(runtime.shutdown().unwrap_err(), failure);
    assert_eq!(runtime.shutdown().unwrap_err(), failure);
    assert!(runtime.shutdown_completed());
    assert_eq!(handle.runtime_failure(), Some(diagnostic));
    sql.execute_batch("DROP TRIGGER fail_queue_ack").unwrap();
    let mut next = ProcessingRuntime::start(app(&path, provider.clone()), "two".into()).unwrap();
    let handle = next.handle();
    let interrupted = handle.get(&first.command.request_id).unwrap().unwrap();
    assert_eq!(interrupted.state, TaskLifecycle::Interrupted);
    handle
        .resume(&first.command.request_id, interrupted.revision)
        .unwrap();
    assert_eq!(
        wait(&handle, &first.command.request_id).state,
        TaskLifecycle::Completed
    );
    assert_eq!(
        wait(&handle, &second.command.request_id).state,
        TaskLifecycle::Completed
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
    next.shutdown().unwrap();
}

#[test]
fn action_projection_respects_ready_shutdown_and_stale_revision_without_failure_code_guessing() {
    use linewise_core::processing_queue::ProcessingAction as A;
    let path = root().join("state.sqlite");
    let fixture = Arc::new(Provider {
        id: "actions-fixture",
        calls: AtomicUsize::new(0),
        entered: None,
        release: Mutex::new(None),
        fail_once: true,
    });
    let mut runtime = ProcessingRuntime::start(app(&path, fixture.clone()), "one".into()).unwrap();
    let handle = runtime.handle();
    let first = enqueue(&handle, 938);
    let paused = wait(&handle, &first.command.request_id);
    assert!(matches!(
        paused.state,
        TaskLifecycle::AwaitingRetry | TaskLifecycle::NeedsManual
    ));
    assert_eq!(
        handle.actions_for(&paused).unwrap(),
        vec![A::Cancel, A::Resume, A::Rename]
    );
    let queued = enqueue(&handle, 939);
    assert_eq!(
        handle.actions_for(&queued).unwrap(),
        vec![A::Cancel, A::Rename]
    );
    runtime.shutdown().unwrap();
    assert!(handle.actions_for(&paused).unwrap().is_empty());
    assert!(handle
        .overview()
        .unwrap()
        .jobs
        .iter()
        .all(|job| job.allowed_actions.is_empty()));
    let mut runtime =
        ProcessingRuntime::start_suspended(app(&path, fixture.clone()), "two".into()).unwrap();
    let handle = runtime.handle();
    assert_eq!(
        handle.actions_for(&paused).unwrap(),
        vec![A::Cancel, A::Rename]
    );
    assert_eq!(
        handle.overview().unwrap().jobs[0].allowed_actions,
        vec![A::Cancel, A::Rename]
    );
    futures::executor::block_on(handle.replace_provider(fixture.clone())).unwrap();
    assert_eq!(
        handle.actions_for(&paused).unwrap(),
        vec![A::Cancel, A::Resume, A::Rename]
    );
    let app = handle.app();
    let held = futures::executor::block_on(app.lock());
    let resumed = handle
        .resume(&paused.command.request_id, paused.revision)
        .unwrap();
    assert_eq!(
        handle.actions_for(&resumed).unwrap(),
        vec![A::Cancel, A::Rename]
    );
    assert!(handle.actions_for(&paused).unwrap().is_empty());
    let cancelled = handle
        .cancel(&resumed.command.request_id, resumed.revision)
        .unwrap();
    assert_eq!(cancelled.state, TaskLifecycle::Cancelling);
    assert_eq!(handle.actions_for(&cancelled).unwrap(), vec![A::Rename]);
    handle
        .cancel(&queued.command.request_id, queued.revision)
        .unwrap();
    drop(held);
    assert_eq!(
        wait(&handle, &paused.command.request_id).state,
        TaskLifecycle::Cancelled
    );
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 1);
    runtime.shutdown().unwrap();
}

#[test]
fn scoped_app_waiter_stops_without_acquiring_old_app_and_cannot_write_after_reopen() {
    use futures::FutureExt;
    let path = root().join("state.sqlite");
    let provider = provider("scoped-app-close");
    let runtime = ProcessingRuntime::start(app(&path, provider.clone()), "one".into()).unwrap();
    let handle = runtime.handle();
    let naked_app = handle.app();
    let held = futures::executor::block_on(naked_app.lock());
    let stop = held.cancellation_token();
    let mut waiting = Box::pin(handle.lock_app());
    assert!(waiting.as_mut().now_or_never().is_none());
    let (send, read) = mpsc::channel();
    let closing = std::thread::spawn(move || {
        let mut runtime = runtime;
        send.send(runtime.shutdown()).unwrap();
    });
    let start = std::time::Instant::now();
    while !stop.is_cancelled() {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::yield_now();
    }
    assert!(futures::executor::block_on(waiting).is_err());
    read.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    closing.join().unwrap();
    // Keeping the old naked inspection guard alive must not hold a processing
    // owner forever; all admitted transport waiters have already been rejected.
    let mut next = ProcessingRuntime::start(app(&path, provider), "two".into()).unwrap();
    assert!(futures::executor::block_on(handle.lock_app()).is_err());
    {
        let fresh = futures::executor::block_on(next.handle().lock_app()).unwrap();
        let value: serde_json::Value = serde_json::from_str(
            &fresh
                .workspace_command(r#"{"learning_settings":{}}"#)
                .unwrap(),
        )
        .unwrap();
        assert!((value["desired_retention"].as_f64().unwrap() - 0.9).abs() < 0.00001);
    }
    drop(held);
    next.shutdown().unwrap();
}

#[test]
fn shutdown_signals_promptly_but_retains_worker_lock_until_granted_app_write_returns() {
    let path = root().join("state.sqlite");
    let provider = provider("scoped-app-close");
    let runtime = ProcessingRuntime::start(app(&path, provider.clone()), "one".into()).unwrap();
    let handle = runtime.handle();
    let granted = futures::executor::block_on(handle.lock_app()).unwrap();
    let stop = granted.cancellation_token();
    let (permit, release) = mpsc::channel();
    let writing = std::thread::spawn(move || {
        // A granted synchronous call deliberately stays in flight across stop.
        release.recv_timeout(Duration::from_secs(10)).unwrap();
        granted.workspace_command(r#"{"set_learning_settings":{"request_id":"019a0000-0000-7000-8000-000000000951","desired_retention":0.8,"now_ms":100}}"#).unwrap();
    });
    let (send, read) = mpsc::channel();
    let closing = std::thread::spawn(move || {
        let mut runtime = runtime;
        send.send(runtime.shutdown()).unwrap();
    });
    let start = std::time::Instant::now();
    while !stop.is_cancelled() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "App call held the stop gate"
        );
        std::thread::yield_now();
    }
    assert!(matches!(read.try_recv(), Err(mpsc::TryRecvError::Empty)));
    assert!(ProcessingRuntime::start(app(&path, provider.clone()), "too-early".into()).is_err());
    permit.send(()).unwrap();
    writing.join().unwrap();
    read.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
    closing.join().unwrap();
    let mut next = ProcessingRuntime::start(app(&path, provider), "two".into()).unwrap();
    {
        let guard = futures::executor::block_on(next.handle().lock_app()).unwrap();
        let value: serde_json::Value = serde_json::from_str(
            &guard
                .workspace_command(r#"{"learning_settings":{}}"#)
                .unwrap(),
        )
        .unwrap();
        assert!((value["desired_retention"].as_f64().unwrap() - 0.8).abs() < 0.00001);
    }
    next.shutdown().unwrap();
}

#[test]
fn processing_wait_does_not_hold_the_learning_app_lock() {
    let path = root().join("state.sqlite");
    let (provider, entered, release) = gated();
    let mut runtime =
        ProcessingRuntime::start(app(&path, provider), "ui-independent".into()).unwrap();
    let handle = runtime.handle();
    let first = enqueue(&handle, 998);
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    let observer = handle.clone();
    let (send, receive) = mpsc::channel();
    let query = std::thread::spawn(move || {
        let result = futures::executor::block_on(async {
            let app = observer.lock_app().await?;
            app.material("absent")
                .map(|value| value.is_none())
                .map_err(|error| error.to_string())
        });
        let _ = send.send(result);
    });
    let observed = receive.recv_timeout(Duration::from_secs(2));
    // Always release the fixture before asserting, including the old-lock
    // regression path, so a failed assertion does not strand the worker.
    release.send(br#"{"groups":[[0]]}"#.to_vec()).unwrap();
    assert_eq!(
        wait(&handle, &first.command.request_id).state,
        TaskLifecycle::Completed
    );
    query.join().unwrap();
    runtime.shutdown().unwrap();
    assert!(observed.unwrap().unwrap());
}
