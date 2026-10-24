#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
//! Real SQLite + controlled synchronous session IO, not a model/platform claim.
#[path = "common/asr_fixture.rs"]
mod fixture;
use fixture::{encode, Fixture};
use linewise_bootstrap::{
    asr_chunk_stage::{ChunkSessionError, ChunkSessionIo, ChunkStagePort},
    asr_chunks::chunk_final_path,
    native_stage::{NativeOutcome, NativeStagePort},
};
use linewise_core::{
    asr_chunks::{AsrChunkPlan, AsrChunkWindow},
    native_stage::{
        NativeExecutionProcesses, NativeProcessPlatform, NativeStageKey, NativeStageRecord,
        NativeStopProof, ProcessIncarnation,
    },
};
use std::{
    io::Write,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    time::Duration,
};

#[derive(Clone, Copy)]
enum Mode {
    Normal,
    CancelSecond,
    LateSecond,
    UnknownClose,
    LostManifestAck,
}
struct Session {
    stages: Arc<dyn linewise_core::ports::NativeStageRepo>,
    queue: Arc<dyn linewise_core::ports::ProcessingQueueRepo>,
    chunks: Arc<dyn linewise_core::ports::AsrChunkRepo>,
    mode: Mode,
    record: Mutex<Option<NativeStageRecord>>,
    plan: Mutex<Option<AsrChunkPlan>>,
    pending: Mutex<Option<AsrChunkWindow>>,
    prepared: AtomicUsize,
    loaded: AtomicUsize,
    closed: AtomicUsize,
    published: AtomicUsize,
    calls: Mutex<Vec<u64>>,
    wait_entered: Sender<()>,
    wait_gate: Mutex<Receiver<()>>,
}
fn publish(path: &Path, raw: &[u8]) {
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .unwrap();
    file.write_all(raw).unwrap();
    file.sync_all().unwrap();
}
impl Session {
    fn new(f: &Fixture, mode: Mode) -> (Arc<Self>, Receiver<()>, Sender<()>) {
        let (wait_entered, entered) = mpsc::channel();
        let (gate, wait_gate) = mpsc::channel();
        (
            Arc::new(Self {
                stages: f.stores.native_stages.clone(),
                queue: f.stores.queue.clone(),
                chunks: f.stores.asr_chunks.clone(),
                mode,
                record: Mutex::new(None),
                plan: Mutex::new(None),
                pending: Mutex::new(None),
                prepared: AtomicUsize::new(0),
                loaded: AtomicUsize::new(0),
                closed: AtomicUsize::new(0),
                published: AtomicUsize::new(0),
                calls: Mutex::new(Vec::new()),
                wait_entered,
                wait_gate: Mutex::new(wait_gate),
            }),
            entered,
            gate,
        )
    }
    fn write_chunk(&self, window: &AsrChunkWindow, path: &Path) {
        let record = self.record.lock().unwrap();
        let plan = self.plan.lock().unwrap();
        let raw = encode(
            serde_json::json!({"version":2,"execution":record.as_ref().unwrap().key,"plan_id":plan.as_ref().unwrap().id().unwrap(),
            "window":window,"complete":true,"response":{"language":"en","segments":[{"start":0.0,"end":0.5,"text":"a","words":[]}]}}),
        );
        publish(path, &raw);
    }
    fn cancel_job(&self, key: &NativeStageKey) {
        let job = self.queue.get(&key.request_id).unwrap().unwrap();
        self.queue.cancel(&key.request_id, job.revision).unwrap();
        let stage = self.stages.get(key).unwrap().unwrap();
        self.stages.request_cancel(key, stage.revision).unwrap();
    }
    fn finish_pending(&self) {
        if let Some(window) = self.pending.lock().unwrap().take() {
            let record = self.record.lock().unwrap().clone().unwrap();
            self.write_chunk(&window, &chunk_final_path(&record, window.index).unwrap());
        }
    }
}
impl ChunkSessionIo for Session {
    fn prepare(
        &self,
        record: &NativeStageRecord,
        plan: &AsrChunkPlan,
        resume: u64,
    ) -> Result<NativeExecutionProcesses, ChunkSessionError> {
        assert!(self
            .stages
            .execution_process(&record.key)
            .unwrap()
            .is_none());
        assert_eq!(
            resume,
            self.chunks
                .journal(&plan.id().unwrap())
                .unwrap()
                .unwrap()
                .cursor
                .next_frame
        );
        self.prepared.fetch_add(1, Ordering::SeqCst);
        *self.record.lock().unwrap() = Some(record.clone());
        *self.plan.lock().unwrap() = Some(plan.clone());
        let coordinator = ProcessIncarnation {
            platform: NativeProcessPlatform::Windows,
            boot_identity: "fixture-boot".into(),
            pid: 111,
            start_token: "fixture-owner".into(),
        };
        Ok(NativeExecutionProcesses {
            coordinator: coordinator.clone(),
            runner: ProcessIncarnation {
                pid: 222,
                start_token: "fixture-python".into(),
                ..coordinator
            },
        })
    }
    fn load(&self, key: &NativeStageKey) -> Result<(), ChunkSessionError> {
        let binding = self.stages.execution_process(key).unwrap().unwrap();
        assert_eq!(binding.runner.pid, 222);
        self.loaded.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn next(
        &self,
        key: &NativeStageKey,
        window: &AsrChunkWindow,
        path: &Path,
    ) -> Result<(), ChunkSessionError> {
        let plan = self.plan.lock().unwrap().clone().unwrap();
        let saved = self.chunks.journal(&plan.id().unwrap()).unwrap().unwrap();
        assert_eq!(
            saved.cursor.next_index, window.index,
            "next requires previous DB cursor ACK"
        );
        for index in 0..window.index {
            assert!(self
                .chunks
                .raw_chunk(&plan.id().unwrap(), index)
                .unwrap()
                .is_some());
        }
        self.calls.lock().unwrap().push(window.index);
        if window.index == 1 {
            match self.mode {
                Mode::CancelSecond => {
                    self.cancel_job(key);
                    return Err(ChunkSessionError::Cancelled);
                }
                Mode::LateSecond => {
                    self.cancel_job(key);
                    *self.pending.lock().unwrap() = Some(window.clone());
                    return Err(ChunkSessionError::Cancelled);
                }
                Mode::UnknownClose => {
                    *self.pending.lock().unwrap() = Some(window.clone());
                    return Err(ChunkSessionError::Uncertain);
                }
                _ => {}
            }
        }
        self.write_chunk(window, path);
        Ok(())
    }
    fn publish_manifest(
        &self,
        record: &NativeStageRecord,
        bytes: &[u8],
    ) -> Result<(), ChunkSessionError> {
        assert_eq!(
            self.closed.load(Ordering::SeqCst),
            1,
            "manifest after actual session close"
        );
        self.published.fetch_add(1, Ordering::SeqCst);
        publish(Path::new(&record.output_path), bytes);
        if matches!(self.mode, Mode::LostManifestAck) {
            Err(ChunkSessionError::Failed)
        } else {
            Ok(())
        }
    }
    fn request_cancel(&self, _: &NativeStageKey) {}
    fn close(&self, key: &NativeStageKey) -> Option<NativeStopProof> {
        self.closed.fetch_add(1, Ordering::SeqCst);
        if matches!(self.mode, Mode::UnknownClose) {
            None
        } else {
            self.finish_pending();
            Some(NativeStopProof::after_actual_exit(key.clone()))
        }
    }
    fn wait_for_exit(&self, key: &NativeStageKey) -> NativeStopProof {
        self.wait_entered.send(()).unwrap();
        self.wait_gate
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        self.finish_pending();
        NativeStopProof::after_actual_exit(key.clone())
    }
    fn release(&self, _: &NativeStageKey) {}
}
fn fresh_attempt(mut fixture: Fixture) -> Fixture {
    let old = fixture
        .stores
        .native_stages
        .get(&fixture.key)
        .unwrap()
        .unwrap();
    if old.stop.is_none() {
        fixture
            .stores
            .native_stages
            .acknowledge_stop(
                &fixture.key,
                old.revision,
                &NativeStopProof::after_actual_exit(fixture.key.clone()),
            )
            .unwrap();
    }
    let directory = fixture
        .path
        .with_extension("files")
        .join(format!("attempt-{}", old.key.attempt + 1));
    std::fs::create_dir(&directory).unwrap();
    let directory = std::fs::canonicalize(directory).unwrap();
    let next = fixture
        .stores
        .native_stages
        .permit(
            &fixture.key.worker,
            &fixture.key.request_id,
            fixture.key.generation,
            &old.request,
            "session-next",
            directory.join("result.json").to_str().unwrap(),
        )
        .unwrap();
    fixture
        .stores
        .native_stages
        .mark_running(&next.key, next.revision)
        .unwrap();
    fixture.key = next.key;
    fixture
}
fn port(f: &Fixture, session: Arc<Session>) -> Arc<ChunkStagePort> {
    Arc::new(ChunkStagePort::new(
        f.stores.native_stages.clone(),
        f.stores.asr_chunks.clone(),
        f.stores.queue.clone(),
        session,
        f.plan.id().unwrap(),
    ))
}

#[test]
fn one_load_and_durable_cursor_before_each_next_even_when_manifest_ack_is_lost() {
    for mode in [Mode::Normal, Mode::LostManifestAck] {
        let f = fresh_attempt(Fixture::new());
        let (session, _, _) = Session::new(&f, mode);
        let port = port(&f, session.clone());
        let record = f.stores.native_stages.get(&f.key).unwrap().unwrap();
        let call = port.execute(&record);
        assert_eq!(call.outcome, NativeOutcome::Artifact);
        assert!(call.exit.is_some());
        assert!(call.artifact.is_some());
        assert_eq!(*session.calls.lock().unwrap(), vec![0, 1, 2]);
        assert_eq!(session.prepared.load(Ordering::SeqCst), 1);
        assert_eq!(session.loaded.load(Ordering::SeqCst), 1);
        assert_eq!(session.closed.load(Ordering::SeqCst), 1);
        assert_eq!(
            f.coordinator()
                .restore(&f.plan.id().unwrap())
                .unwrap()
                .cursor()
                .next_index,
            3
        );
    }
}

#[test]
fn cancel_mid_second_chunk_keeps_first_and_does_not_start_third() {
    let f = fresh_attempt(Fixture::new());
    let (session, _, _) = Session::new(&f, Mode::CancelSecond);
    let port = port(&f, session.clone());
    let call = port.execute(&f.stores.native_stages.get(&f.key).unwrap().unwrap());
    assert_eq!(call.outcome, NativeOutcome::Cancelled);
    assert!(call.exit.is_some());
    assert!(call.artifact.is_none());
    assert_eq!(*session.calls.lock().unwrap(), vec![0, 1]);
    assert_eq!(session.published.load(Ordering::SeqCst), 0);
    let saved = f
        .stores
        .asr_chunks
        .journal(&f.plan.id().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(saved.cursor.next_index, 1);
    assert!(f
        .stores
        .asr_chunks
        .raw_chunk(&f.plan.id().unwrap(), 0)
        .unwrap()
        .is_some());
}

#[test]
fn a_chunk_published_only_during_close_survives_late_cancel() {
    let f = fresh_attempt(Fixture::new());
    let (session, _, _) = Session::new(&f, Mode::LateSecond);
    let port = port(&f, session.clone());
    let call = port.execute(&f.stores.native_stages.get(&f.key).unwrap().unwrap());
    assert_eq!(call.outcome, NativeOutcome::Cancelled);
    assert!(call.exit.is_some());
    assert_eq!(
        f.stores
            .asr_chunks
            .journal(&f.plan.id().unwrap())
            .unwrap()
            .unwrap()
            .cursor
            .next_index,
        2
    );
    assert_eq!(*session.calls.lock().unwrap(), vec![0, 1]);
}

#[test]
fn uncertain_close_holds_the_call_and_collects_late_final_only_after_real_exit() {
    let f = fresh_attempt(Fixture::new());
    let (session, entered, gate) = Session::new(&f, Mode::UnknownClose);
    let port = port(&f, session.clone());
    let record = f.stores.native_stages.get(&f.key).unwrap().unwrap();
    let owned = port.clone();
    let call = std::thread::spawn(move || owned.execute(&record));
    entered.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!call.is_finished());
    assert_eq!(
        f.stores
            .asr_chunks
            .journal(&f.plan.id().unwrap())
            .unwrap()
            .unwrap()
            .cursor
            .next_index,
        1
    );
    gate.send(()).unwrap();
    let result = call.join().unwrap();
    assert!(result.exit.is_some());
    assert_eq!(
        f.stores
            .asr_chunks
            .journal(&f.plan.id().unwrap())
            .unwrap()
            .unwrap()
            .cursor
            .next_index,
        2
    );
    assert_eq!(*session.calls.lock().unwrap(), vec![0, 1]);
}

#[test]
fn completed_prefix_is_reused_without_loading_any_model_and_mismatched_input_cannot_publish_it() {
    let old = Fixture::new();
    let coordinator = old.coordinator();
    let mut state = coordinator.restore(&old.plan.id().unwrap()).unwrap();
    for index in 0..3 {
        let raw = encode(old.wire(index));
        coordinator
            .preserve_and_accept(&old.key, &mut state, &old.plan.window(index).unwrap(), &raw)
            .unwrap();
    }
    let f = fresh_attempt(old);
    let (session, _, _) = Session::new(&f, Mode::Normal);
    let port = port(&f, session.clone());
    let record = f.stores.native_stages.get(&f.key).unwrap().unwrap();
    let call = port.execute(&record);
    assert_eq!(call.outcome, NativeOutcome::Artifact);
    assert_eq!(session.loaded.load(Ordering::SeqCst), 0);
    assert_eq!(session.prepared.load(Ordering::SeqCst), 0);
    let mut wrong = record;
    let linewise_core::native_stage::NativeStageOperation::Transcribe { language, .. } =
        &mut wrong.request.operation
    else {
        unreachable!()
    };
    *language = "zh".into();
    let call = port.execute(&wrong);
    assert_eq!(call.outcome, NativeOutcome::Failed);
    assert!(call.artifact.is_none());
    assert_eq!(session.published.load(Ordering::SeqCst), 1);
}

#[test]
fn old_atomic_file_gap_resumes_at_next_frame_and_does_not_infer_that_chunk_again() {
    let old = Fixture::new();
    let record = old.stores.native_stages.get(&old.key).unwrap().unwrap();
    publish(&chunk_final_path(&record, 0).unwrap(), &encode(old.wire(0)));
    let old_key = old.key.clone();
    let f = fresh_attempt(old);
    let (session, _, _) = Session::new(&f, Mode::Normal);
    let port = port(&f, session.clone());
    let call = port.execute(&f.stores.native_stages.get(&f.key).unwrap().unwrap());
    assert_eq!(call.outcome, NativeOutcome::Artifact);
    assert_eq!(*session.calls.lock().unwrap(), vec![1, 2]);
    assert_eq!(
        f.stores
            .asr_chunks
            .raw_chunk(&f.plan.id().unwrap(), 0)
            .unwrap()
            .unwrap()
            .0
            .execution,
        old_key
    );
}

#[test]
fn cursor_transaction_failure_blocks_next_and_retries_only_local_persistence() {
    let f = fresh_attempt(Fixture::new());
    let (session, _, _) = Session::new(&f, Mode::Normal);
    let port = port(&f, session.clone());
    rusqlite::Connection::open(&f.path).unwrap().execute_batch("CREATE TRIGGER cursor_unavailable BEFORE UPDATE ON asr_plans WHEN NEW.next_index=1 BEGIN SELECT RAISE(ABORT,'controlled local IO'); END;").unwrap();
    let record = f.stores.native_stages.get(&f.key).unwrap().unwrap();
    let owned = port.clone();
    let run = std::thread::spawn(move || owned.execute(&record));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while f
        .stores
        .asr_chunks
        .raw_chunk(&f.plan.id().unwrap(), 0)
        .unwrap()
        .is_none()
    {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!run.is_finished());
    assert_eq!(*session.calls.lock().unwrap(), vec![0]);
    rusqlite::Connection::open(&f.path)
        .unwrap()
        .execute_batch("DROP TRIGGER cursor_unavailable;")
        .unwrap();
    assert_eq!(run.join().unwrap().outcome, NativeOutcome::Artifact);
    assert_eq!(*session.calls.lock().unwrap(), vec![0, 1, 2]);
}

#[test]
fn cancellation_before_prepare_does_not_open_or_load_a_session() {
    let f = fresh_attempt(Fixture::new());
    let (session, _, _) = Session::new(&f, Mode::Normal);
    let port = port(&f, session.clone());
    session.cancel_job(&f.key);
    let call = port.execute(&f.stores.native_stages.get(&f.key).unwrap().unwrap());
    assert_eq!(call.outcome, NativeOutcome::Cancelled);
    assert!(call.exit.is_some());
    assert_eq!(session.prepared.load(Ordering::SeqCst), 0);
    assert_eq!(session.loaded.load(Ordering::SeqCst), 0);
    assert!(session.calls.lock().unwrap().is_empty());
}

#[test]
fn never_delivered_admission_attempt_without_a_domain_does_not_block_new_chunks() {
    let mut f = Fixture::new();
    let first = f.stores.native_stages.get(&f.key).unwrap().unwrap();
    f.stores
        .native_stages
        .acknowledge_stop(
            &f.key,
            first.revision,
            &NativeStopProof::after_actual_exit(f.key.clone()),
        )
        .unwrap();
    let directory = f.path.with_extension("files").join("attempt-2");
    std::fs::create_dir(&directory).unwrap();
    let directory = std::fs::canonicalize(directory).unwrap();
    let never_sent = f
        .stores
        .native_stages
        .permit(
            &f.key.worker,
            &f.key.request_id,
            f.key.generation,
            &first.request,
            "failed-admission",
            directory.join("result.json").to_str().unwrap(),
        )
        .unwrap();
    f.stores.native_stages.reclaim_unstarted(&never_sent.key,never_sent.revision,
        &linewise_core::native_stage::NativePermitReclaimProof::after_dispatch_gate_closed_before_delivery(never_sent.key.clone())).unwrap();
    f.key = never_sent.key;
    let f = fresh_attempt(f);
    let (session, _, _) = Session::new(&f, Mode::Normal);
    let port = port(&f, session.clone());
    assert_eq!(
        port.execute(&f.stores.native_stages.get(&f.key).unwrap().unwrap())
            .outcome,
        NativeOutcome::Artifact
    );
    assert_eq!(*session.calls.lock().unwrap(), vec![0, 1, 2]);
}

struct ProgressObserver {
    chunks: Arc<dyn linewise_core::ports::AsrChunkRepo>,
    plan: AsrChunkPlan,
    seen: Mutex<Vec<linewise_core::course_batches::MeasuredStageProgress>>,
}
impl linewise_core::course_batches::StageProgressSink for ProgressObserver {
    fn report(&self, value: linewise_core::course_batches::MeasuredStageProgress) {
        use linewise_core::course_batches::*;
        assert_eq!(value.stage, CourseBatchStage::Asr);
        assert_eq!(value.unit, ProgressUnit::AudioMs);
        assert_eq!(value.basis, ProgressBasis::WholeSource);
        let saved = self
            .chunks
            .journal(&self.plan.id().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(
            value.completed,
            (u128::from(saved.cursor.next_frame) * 1000 / u128::from(self.plan.sample_rate)) as u64
        );
        if saved.cursor.next_index > 0 {
            assert!(self
                .chunks
                .raw_chunk(&self.plan.id().unwrap(), saved.cursor.next_index - 1)
                .unwrap()
                .is_some());
        }
        if value.status == StageActivity::Completed {
            assert!(saved.manifest.is_some());
        }
        self.seen.lock().unwrap().push(value);
    }
}
fn observed_port(f: &Fixture, session: Arc<Session>) -> (ChunkStagePort, Arc<ProgressObserver>) {
    let sink = Arc::new(ProgressObserver {
        chunks: f.stores.asr_chunks.clone(),
        plan: f.plan.clone(),
        seen: Mutex::new(vec![]),
    });
    (
        ChunkStagePort::new(
            f.stores.native_stages.clone(),
            f.stores.asr_chunks.clone(),
            f.stores.queue.clone(),
            session,
            f.plan.id().unwrap(),
        )
        .with_progress(Some(sink.clone())),
        sink,
    )
}
#[test]
fn checkpoint_audio_progress_is_durable_and_resumed_prefix_is_reported_before_new_inference() {
    for recovered in [false, true] {
        let old = Fixture::new();
        if recovered {
            let record = old.stores.native_stages.get(&old.key).unwrap().unwrap();
            publish(&chunk_final_path(&record, 0).unwrap(), &encode(old.wire(0)));
        }
        let f = fresh_attempt(old);
        let (session, _, _) = Session::new(&f, Mode::Normal);
        let (port, sink) = observed_port(&f, session.clone());
        assert_eq!(
            port.execute(&f.stores.native_stages.get(&f.key).unwrap().unwrap())
                .outcome,
            NativeOutcome::Artifact
        );
        let seen = sink.seen.lock().unwrap();
        assert_eq!(seen[0].completed, if recovered { 30000 } else { 0 });
        assert!(seen.iter().any(|p| p.completed == 30000));
        assert!(seen.iter().any(|p| p.completed == 60000));
        let last = seen.last().unwrap();
        assert_eq!(
            last.status,
            linewise_core::course_batches::StageActivity::Completed
        );
        assert_eq!(last.completed, last.total.unwrap());
        assert_eq!(
            *session.calls.lock().unwrap(),
            if recovered { vec![1, 2] } else { vec![0, 1, 2] }
        );
    }
}
#[test]
fn cancelled_chunk_progress_retains_actual_prefix_without_reporting_complete() {
    for mode in [Mode::CancelSecond, Mode::LateSecond] {
        let f = fresh_attempt(Fixture::new());
        let (session, _, _) = Session::new(&f, mode);
        let (port, sink) = observed_port(&f, session);
        assert_eq!(
            port.execute(&f.stores.native_stages.get(&f.key).unwrap().unwrap())
                .outcome,
            NativeOutcome::Cancelled
        );
        let seen = sink.seen.lock().unwrap();
        assert!(seen.iter().any(|p| p.completed == 30000));
        assert!(seen.iter().all(|p| p.completed < p.total.unwrap()));
        assert!(seen
            .iter()
            .all(|p| p.status != linewise_core::course_batches::StageActivity::Completed));
        assert_eq!(
            seen.last().unwrap().completed,
            if matches!(mode, Mode::LateSecond) {
                60000
            } else {
                30000
            }
        );
    }
}
