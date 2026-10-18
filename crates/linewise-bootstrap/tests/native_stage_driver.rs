#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
use linewise_app::cancellation::CancellationToken;
use linewise_bootstrap::native_stage::{
    NativeCall, NativeDriverError, NativeOutcome, NativeStageDriver, NativeStagePort,
};
use linewise_core::{
    cachekey::content_hash,
    native_stage::{
        NativeFileRef, NativeStageArtifact, NativeStageKey, NativeStageOperation,
        NativeStageRecord, NativeStageRequest, NativeStageState, NativeStopProof,
    },
    ports::{NativeStageRepo, StorageError, StoreBundle},
    processing_queue::{
        ExclusiveWorkerProof, NewProcessingJob, ProcessingJob, ProcessingOperation,
    },
    TaskLifecycle,
};
use std::{
    fs::File,
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    time::Duration,
};

const RAW: &[u8] = "{\"text\":\"完整原件 👩‍💻\",\"segments\":[]}".as_bytes();
#[derive(Clone, Copy)]
enum Mode {
    Known,
    LostAck,
    LatePublish,
    Cancelled,
    Oversize,
    InvalidArtifact,
    ForeignArtifact,
}
struct NativeFixture {
    mode: Mode,
    calls: AtomicUsize,
    cancels: AtomicUsize,
    late_cancels: AtomicUsize,
    releases: AtomicUsize,
    entered: Sender<NativeStageRecord>,
    gate: Mutex<Receiver<()>>,
    drain_entered: Sender<()>,
    drain_gate: Mutex<Receiver<()>>,
    current: Mutex<Option<NativeStageRecord>>,
}
impl NativeFixture {
    fn publish(record: &NativeStageRecord) -> NativeStageArtifact {
        Self::publish_bytes(record, RAW)
    }
    fn publish_bytes(record: &NativeStageRecord, bytes: &[u8]) -> NativeStageArtifact {
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&record.output_path)
            .unwrap();
        file.write_all(bytes).unwrap();
        file.sync_all().unwrap();
        NativeStageArtifact {
            file: NativeFileRef {
                path: record.output_path.clone(),
                sha256: content_hash(bytes),
                byte_len: bytes.len() as u64,
            },
        }
    }
}
impl NativeStagePort for NativeFixture {
    fn execute(&self, record: &NativeStageRecord) -> NativeCall {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.current.lock().unwrap() = Some(record.clone());
        self.entered.send(record.clone()).unwrap();
        self.gate
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        match self.mode {
            Mode::ForeignArtifact => {
                let NativeStageOperation::Transcribe { pcm, .. } = &record.request.operation else {
                    unreachable!()
                };
                NativeCall {
                    artifact: Some(NativeStageArtifact { file: pcm.clone() }),
                    outcome: NativeOutcome::Artifact,
                    exit: Some(NativeStopProof::after_actual_exit(record.key.clone())),
                }
            }
            Mode::Oversize => NativeCall {
                artifact: Some(Self::publish_bytes(
                    record,
                    &vec![b'x'; 16 * 1024 * 1024 + 1],
                )),
                outcome: NativeOutcome::Failed,
                exit: Some(NativeStopProof::after_actual_exit(record.key.clone())),
            },
            Mode::InvalidArtifact => {
                let mut artifact = Self::publish(record);
                artifact.file.sha256 = "0".repeat(64);
                NativeCall {
                    artifact: Some(artifact),
                    outcome: NativeOutcome::Failed,
                    exit: Some(NativeStopProof::after_actual_exit(record.key.clone())),
                }
            }
            Mode::Known => NativeCall {
                artifact: Some(Self::publish(record)),
                outcome: NativeOutcome::Artifact,
                exit: Some(NativeStopProof::after_actual_exit(record.key.clone())),
            },
            Mode::LostAck => {
                Self::publish(record);
                NativeCall {
                    artifact: None,
                    outcome: NativeOutcome::Artifact,
                    exit: Some(NativeStopProof::after_actual_exit(record.key.clone())),
                }
            }
            Mode::LatePublish => NativeCall {
                artifact: None,
                outcome: NativeOutcome::Artifact,
                exit: None,
            },
            Mode::Cancelled => NativeCall {
                artifact: None,
                outcome: NativeOutcome::Cancelled,
                exit: Some(NativeStopProof::after_actual_exit(record.key.clone())),
            },
        }
    }
    fn request_cancel(&self, _: &NativeStageKey) {
        if self.releases.load(Ordering::SeqCst) != 0 {
            self.late_cancels.fetch_add(1, Ordering::SeqCst);
        }
        self.cancels.fetch_add(1, Ordering::SeqCst);
    }
    fn wait_for_exit(&self, key: &NativeStageKey) -> NativeStopProof {
        self.drain_entered.send(()).unwrap();
        self.drain_gate
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        let current = self.current.lock().unwrap();
        Self::publish(current.as_ref().unwrap());
        NativeStopProof::after_actual_exit(key.clone())
    }
    fn release(&self, _: &NativeStageKey) {
        self.releases.fetch_add(1, Ordering::SeqCst);
    }
}
struct Fixture {
    root: PathBuf,
    db: PathBuf,
    stores: StoreBundle,
    job: ProcessingJob,
    driver: Arc<NativeStageDriver>,
    port: Arc<NativeFixture>,
    entered: Receiver<NativeStageRecord>,
    gate: Sender<()>,
    drain_entered: Receiver<()>,
    drain_gate: Sender<()>,
    worker_lock: Mutex<Option<File>>,
}
impl Fixture {
    fn new(mode: Mode) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "linewise-native-driver-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        let db = root.join("state.sqlite");
        let stores = linewise_storage::SqliteStores::open(&db).unwrap();
        let lock_path = stores.queue.worker_lock_path().unwrap();
        let worker_lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .read(true)
            .open(lock_path)
            .unwrap();
        worker_lock.try_lock().unwrap();
        let worker = stores
            .queue
            .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
                "native-fixture".into(),
            ))
            .unwrap();
        let payload = br#"{"fixture":"native"}"#.to_vec();
        stores
            .queue
            .enqueue(
                &NewProcessingJob {
                    request_id: "019a0000-0000-7000-8000-000000009701".into(),
                    operation: ProcessingOperation::AudioSource,
                    payload_hash: content_hash(&payload),
                    payload,
                    service_identity: "offline-fixture".into(),
                    file_envelope: None,
                    created_at_ms: 100,
                },
                None,
            )
            .unwrap();
        let job = stores.queue.claim_next(&worker).unwrap().unwrap();
        let (entered_tx, entered) = mpsc::channel();
        let (gate, gate_rx) = mpsc::channel();
        let (drain_tx, drain_entered) = mpsc::channel();
        let (drain_gate, drain_rx) = mpsc::channel();
        let port = Arc::new(NativeFixture {
            mode,
            calls: AtomicUsize::new(0),
            cancels: AtomicUsize::new(0),
            late_cancels: AtomicUsize::new(0),
            releases: AtomicUsize::new(0),
            entered: entered_tx,
            gate: Mutex::new(gate_rx),
            drain_entered: drain_tx,
            drain_gate: Mutex::new(drain_rx),
            current: Mutex::new(None),
        });
        let driver = Arc::new(
            NativeStageDriver::new(
                stores.native_stages.clone(),
                stores.queue.clone(),
                port.clone(),
                &root.join("native"),
                "fixture-session".into(),
            )
            .unwrap(),
        );
        Self {
            root,
            db,
            stores,
            job,
            driver,
            port,
            entered,
            gate,
            drain_entered,
            drain_gate,
            worker_lock: Mutex::new(Some(worker_lock)),
        }
    }
    fn request(&self) -> NativeStageRequest {
        let pcm = self.root.join("input.wav");
        let model = self.root.join("model.bin");
        std::fs::write(&pcm, b"fixture-input").unwrap();
        std::fs::write(&model, b"fixture-model").unwrap();
        let reference = |path: PathBuf| {
            let bytes = std::fs::read(&path).unwrap();
            NativeFileRef {
                path: path.to_str().unwrap().into(),
                sha256: content_hash(&bytes),
                byte_len: bytes.len() as u64,
            }
        };
        NativeStageRequest::new(
            content_hash(b"transcribe-stage"),
            NativeStageOperation::Transcribe {
                pcm: reference(pcm),
                model: reference(model),
                language: "en".into(),
            },
        )
        .unwrap()
    }
    fn stopped_without_receipt(
        &self,
        request: &NativeStageRequest,
        bind: bool,
    ) -> NativeStageRecord {
        use linewise_core::native_stage::{
            NativeExecutionProcesses, NativeProcessPlatform, ProcessIncarnation,
        };
        let mut record = self
            .stores
            .native_stages
            .permit(
                self.job.worker.as_ref().unwrap(),
                &self.job.command.request_id,
                self.job.generation,
                request,
                "old-native-session",
                self.root
                    .join("native")
                    .join("response.json")
                    .to_str()
                    .unwrap(),
            )
            .unwrap();
        if bind {
            let p = ProcessIncarnation {
                platform: NativeProcessPlatform::Android,
                boot_identity: "controlled-boot".into(),
                pid: 42,
                start_token: "controlled-start".into(),
            };
            record = self
                .stores
                .native_stages
                .bind_execution_process(
                    &record.key,
                    record.revision,
                    &NativeExecutionProcesses {
                        coordinator: p.clone(),
                        runner: p,
                    },
                )
                .unwrap();
        }
        record = self
            .stores
            .native_stages
            .mark_running(&record.key, record.revision)
            .unwrap();
        let key = record.key.clone();
        let joined = std::thread::spawn(move || key).join().unwrap();
        self.stores
            .native_stages
            .acknowledge_stop(
                &record.key,
                record.revision,
                &NativeStopProof::after_actual_exit(joined),
            )
            .unwrap()
    }
    fn run(
        &self,
        request: NativeStageRequest,
    ) -> std::thread::JoinHandle<
        Result<linewise_bootstrap::native_stage::NativeStageResult, NativeDriverError>,
    > {
        let driver = self.driver.clone();
        let job = self.job.clone();
        let worker_lock = self.worker_lock.lock().unwrap().take().unwrap();
        std::thread::spawn(move || {
            let _owner = worker_lock;
            driver.run(&job, request, CancellationToken::default())
        })
    }
    fn tripwire(&self, name: &str, predicate: &str) {
        rusqlite::Connection::open(&self.db).unwrap().execute_batch(&format!("CREATE TRIGGER {name} BEFORE UPDATE ON native_stages WHEN {predicate} BEGIN SELECT RAISE(ABORT,'fixture local persistence unavailable'); END;")).unwrap();
    }
    fn drop_tripwire(&self, name: &str) {
        rusqlite::Connection::open(&self.db)
            .unwrap()
            .execute_batch(&format!("DROP TRIGGER {name};"))
            .unwrap();
    }
}
#[test]
fn stopped_atomic_final_is_recovered_under_old_key_without_reentering_native() {
    let fixture = Fixture::new(Mode::Known);
    let request = fixture.request();
    let old = fixture.stopped_without_receipt(&request, true);
    NativeFixture::publish(&old);
    // Replaying proven output does not require either original model or PCM.
    std::fs::remove_file(fixture.root.join("model.bin")).unwrap();
    std::fs::remove_file(fixture.root.join("input.wav")).unwrap();
    let replayed = fixture
        .driver
        .run(&fixture.job, request, CancellationToken::default())
        .unwrap();
    assert_eq!(replayed.record.key, old.key);
    assert_eq!(replayed.record.stop, old.stop);
    assert_eq!(replayed.raw.as_deref(), Some(RAW));
    assert_eq!(
        fixture
            .stores
            .native_stages
            .raw(&old.key)
            .unwrap()
            .as_deref(),
        Some(RAW)
    );
    assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 0);
    let reopened = linewise_storage::SqliteStores::open(&fixture.db).unwrap();
    assert_eq!(
        reopened.native_stages.get(&old.key).unwrap().unwrap(),
        replayed.record
    );
}
#[test]
fn stopped_unbound_final_remains_unresolved_without_reentering_native() {
    let fixture = Fixture::new(Mode::Known);
    let request = fixture.request();
    let old = fixture.stopped_without_receipt(&request, false);
    NativeFixture::publish(&old);
    assert!(matches!(
        fixture
            .driver
            .run(&fixture.job, request, CancellationToken::default()),
        Err(NativeDriverError::PublishedArtifactNeedsRecovery)
    ));
    assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 0);
    assert!(fixture
        .stores
        .native_stages
        .raw(&old.key)
        .unwrap()
        .is_none());
    assert!(std::path::Path::new(&old.output_path).is_file());
}

#[cfg(windows)]
#[test]
#[ignore = "helper entered only by the parent process-kill regression"]
fn atomic_publisher_child() {
    let Some(marker) = std::env::var_os("LINEWISE_NATIVE_PUBLISHER_MARKER") else {
        return;
    };
    let fixture = Fixture::new(Mode::Known);
    let request = fixture.request();
    let mut record = fixture
        .stores
        .native_stages
        .permit(
            fixture.job.worker.as_ref().unwrap(),
            &fixture.job.command.request_id,
            fixture.job.generation,
            &request,
            "child-native-session",
            fixture
                .root
                .join("native")
                .join("response.json")
                .to_str()
                .unwrap(),
        )
        .unwrap();
    let process = linewise_windows_process::capture_current_identity().unwrap();
    record = fixture
        .stores
        .native_stages
        .bind_execution_process(
            &record.key,
            record.revision,
            &linewise_core::native_stage::NativeExecutionProcesses {
                coordinator: process.clone(),
                runner: process,
            },
        )
        .unwrap();
    record = fixture
        .stores
        .native_stages
        .mark_running(&record.key, record.revision)
        .unwrap();
    // Real no-replace final publication, deliberately before its DB receipt.
    let partial = PathBuf::from(&record.output_path).with_extension("part");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&partial)
        .unwrap();
    file.write_all(RAW).unwrap();
    file.sync_all().unwrap();
    drop(file);
    std::fs::hard_link(&partial, &record.output_path).unwrap();
    let bytes = serde_json::to_vec(&serde_json::json!({
        "root":fixture.root,"db":fixture.db,"job":fixture.job,"request":request,"key":record.key,
    }))
    .unwrap();
    let mut marker = std::fs::File::create(marker).unwrap();
    marker.write_all(&bytes).unwrap();
    marker.sync_all().unwrap();
    // Keep the real worker OS lock until the parent kills this process.
    loop {
        std::thread::park_timeout(Duration::from_secs(1));
    }
}

#[cfg(windows)]
#[test]
fn real_process_kill_after_atomic_publish_recovers_old_final_without_native_replay() {
    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/native-publisher-kill");
    std::fs::create_dir_all(&root).unwrap();
    let marker = root.join(format!(
        "{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut child = Child(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "atomic_publisher_child",
                "--ignored",
                "--nocapture",
            ])
            .env("LINEWISE_NATIVE_PUBLISHER_MARKER", &marker)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::inherit())
            .spawn()
            .unwrap(),
    );
    until(|| {
        std::fs::read(&marker)
            .ok()
            .is_some_and(|b| serde_json::from_slice::<serde_json::Value>(&b).is_ok())
    });
    let published: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
    let old_job: ProcessingJob = serde_json::from_value(published["job"].clone()).unwrap();
    let key: NativeStageKey = serde_json::from_value(published["key"].clone()).unwrap();
    let request: NativeStageRequest = serde_json::from_value(published["request"].clone()).unwrap();
    child.0.kill().unwrap();
    child.0.wait().unwrap();
    let stores = linewise_storage::SqliteStores::open(published["db"].as_str().unwrap()).unwrap();
    let worker_lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(stores.queue.worker_lock_path().unwrap())
        .unwrap();
    worker_lock.try_lock().unwrap();
    let lease = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "publisher-recovery".into(),
        ))
        .unwrap();
    stores.queue.recover(&lease).unwrap();
    let recovered = stores.native_stages.recover(&lease).unwrap();
    assert_eq!(recovered.len(), 1);
    let old = stores.native_stages.get(&key).unwrap().unwrap();
    assert!(old.artifact.is_none());
    assert!(stores.native_stages.raw(&key).unwrap().is_none());
    let processes = stores
        .native_stages
        .execution_process(&key)
        .unwrap()
        .unwrap();
    let linewise_windows_process::DomainDeathCheck::Proven(proof) =
        linewise_windows_process::verify_execution_domain_dead(&key, &processes, false)
    else {
        panic!("actual killed publisher domain must be proven dead")
    };
    stores
        .native_stages
        .reconcile_process_death(&key, old.revision, &lease, &proof)
        .unwrap();
    let pending = stores
        .queue
        .get(&old_job.command.request_id)
        .unwrap()
        .unwrap();
    let job = stores
        .queue
        .resume(&lease, &pending.command.request_id, pending.revision)
        .unwrap();
    struct NeverExecute;
    impl NativeStagePort for NeverExecute {
        fn execute(&self, _: &NativeStageRecord) -> NativeCall {
            panic!("published work must not repeat")
        }
        fn request_cancel(&self, _: &NativeStageKey) {
            panic!("replay must not start a cancel watcher")
        }
        fn wait_for_exit(&self, _: &NativeStageKey) -> NativeStopProof {
            panic!("old death already proven")
        }
        fn release(&self, _: &NativeStageKey) {
            panic!("old publisher is already gone")
        }
    }
    let driver = NativeStageDriver::new(
        stores.native_stages.clone(),
        stores.queue.clone(),
        Arc::new(NeverExecute),
        &PathBuf::from(published["root"].as_str().unwrap()).join("native"),
        "recovery-session".into(),
    )
    .unwrap();
    let result = driver
        .run(&job, request, CancellationToken::default())
        .unwrap();
    assert_eq!(result.record.key, key);
    assert_eq!(result.raw.as_deref(), Some(RAW));
    assert_eq!(
        stores.native_stages.raw(&key).unwrap().as_deref(),
        Some(RAW)
    );
    assert!(result.record.key.generation < job.generation);
    assert!(PathBuf::from(&result.record.output_path)
        .with_extension("part")
        .is_file());
    // The abandoned .part remains evidence; recovery used only the exact final.
    drop(worker_lock);
}
fn until(mut predicate: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !predicate() {
        assert!(std::time::Instant::now() < deadline, "condition timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn late_cancel_keeps_complete_raw_and_only_releases_after_join_and_stop_commit() {
    let fixture = Fixture::new(Mode::Known);
    let request = fixture.request();
    let run = fixture.run(request);
    let entered = fixture
        .entered
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    let current = fixture
        .stores
        .queue
        .get(&fixture.job.command.request_id)
        .unwrap()
        .unwrap();
    let cancelling = fixture
        .stores
        .queue
        .cancel(&current.command.request_id, current.revision)
        .unwrap();
    assert_eq!(cancelling.state, TaskLifecycle::Cancelling);
    until(|| fixture.port.cancels.load(Ordering::SeqCst) > 0);
    assert!(!run.is_finished());
    assert!(fixture
        .stores
        .queue
        .settle_cancel(
            cancelling.worker.as_ref().unwrap(),
            &cancelling.command.request_id,
            cancelling.generation,
            cancelling.revision
        )
        .is_err());
    fixture.gate.send(()).unwrap();
    let result = run.join().unwrap().unwrap();
    assert_eq!(result.record.state, NativeStageState::Stopped);
    assert_eq!(result.raw.as_deref(), Some(RAW));
    assert_eq!(
        fixture
            .stores
            .native_stages
            .raw(&entered.key)
            .unwrap()
            .as_deref(),
        Some(RAW)
    );
    assert_eq!(fixture.port.releases.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.port.late_cancels.load(Ordering::SeqCst), 0);
    fixture
        .stores
        .queue
        .settle_cancel(
            cancelling.worker.as_ref().unwrap(),
            &cancelling.command.request_id,
            cancelling.generation,
            cancelling.revision,
        )
        .unwrap();
}

#[test]
fn unknown_call_retains_owner_until_real_exit_and_collects_artifact_published_during_drain() {
    let fixture = Fixture::new(Mode::LatePublish);
    let run = fixture.run(fixture.request());
    let entered = fixture
        .entered
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    fixture.gate.send(()).unwrap();
    fixture
        .drain_entered
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert!(!run.is_finished());
    assert_eq!(fixture.port.releases.load(Ordering::SeqCst), 0);
    let other = File::options()
        .read(true)
        .write(true)
        .open(fixture.stores.queue.worker_lock_path().unwrap())
        .unwrap();
    assert!(other.try_lock().is_err());
    assert!(fixture
        .stores
        .native_stages
        .get(&entered.key)
        .unwrap()
        .unwrap()
        .stop
        .is_none());
    fixture.drain_gate.send(()).unwrap();
    let result = run.join().unwrap().unwrap();
    other.try_lock().unwrap();
    assert_eq!(result.raw.as_deref(), Some(RAW));
    assert_eq!(
        fixture
            .stores
            .native_stages
            .raw(&entered.key)
            .unwrap()
            .as_deref(),
        Some(RAW)
    );
    assert_eq!(result.record.state, NativeStageState::Stopped);
    assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn missing_artifact_ack_reuses_exact_final_file_without_second_native_call() {
    let fixture = Fixture::new(Mode::LostAck);
    let request = fixture.request();
    let run = fixture.run(request.clone());
    fixture
        .entered
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    fixture.gate.send(()).unwrap();
    let first = run.join().unwrap().unwrap();
    let replay = fixture
        .driver
        .run(&fixture.job, request, CancellationToken::default())
        .unwrap();
    assert_eq!(first.record.key, replay.record.key);
    assert_eq!(replay.raw.as_deref(), Some(RAW));
    assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn raw_transaction_failure_retains_same_owner_and_retries_only_local_persistence() {
    let fixture = Fixture::new(Mode::Known);
    fixture.tripwire("raw_unavailable", "NEW.raw IS NOT NULL");
    let run = fixture.run(fixture.request());
    let entered = fixture
        .entered
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    fixture.gate.send(()).unwrap();
    until(|| std::path::Path::new(&entered.output_path).is_file());
    std::thread::sleep(Duration::from_millis(150));
    assert!(!run.is_finished());
    assert_eq!(fixture.port.releases.load(Ordering::SeqCst), 0);
    let record = fixture
        .stores
        .native_stages
        .get(&entered.key)
        .unwrap()
        .unwrap();
    assert!(record.stop.is_none() && record.artifact.is_none());
    fixture.drop_tripwire("raw_unavailable");
    let result = run.join().unwrap().unwrap();
    assert_eq!(result.raw.as_deref(), Some(RAW));
    assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.port.releases.load(Ordering::SeqCst), 1);
}

#[test]
fn stop_commit_failure_keeps_raw_and_broker_until_same_proof_is_committed() {
    let fixture = Fixture::new(Mode::Known);
    fixture.tripwire("stop_unavailable", "NEW.state='stopped'");
    let run = fixture.run(fixture.request());
    let entered = fixture
        .entered
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    fixture.gate.send(()).unwrap();
    until(|| {
        fixture
            .stores
            .native_stages
            .get(&entered.key)
            .unwrap()
            .unwrap()
            .state
            == NativeStageState::ArtifactPersisted
    });
    assert!(!run.is_finished());
    assert_eq!(fixture.port.releases.load(Ordering::SeqCst), 0);
    assert_eq!(
        fixture
            .stores
            .native_stages
            .raw(&entered.key)
            .unwrap()
            .as_deref(),
        Some(RAW)
    );
    fixture.drop_tripwire("stop_unavailable");
    let result = run.join().unwrap().unwrap();
    assert_eq!(result.record.state, NativeStageState::Stopped);
    assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.port.releases.load(Ordering::SeqCst), 1);
}

#[test]
fn cancellation_before_admission_does_not_start_native_or_create_a_permit() {
    let fixture = Fixture::new(Mode::Known);
    let token = CancellationToken::default();
    token.cancel();
    assert!(matches!(
        fixture.driver.run(&fixture.job, fixture.request(), token),
        Err(NativeDriverError::Cancelled)
    ));
    assert!(fixture
        .stores
        .native_stages
        .list_for_job(&fixture.job.command.request_id)
        .unwrap()
        .is_empty());
    assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn no_response_after_real_exit_is_stopped_without_inventing_raw() {
    let fixture = Fixture::new(Mode::Cancelled);
    let run = fixture.run(fixture.request());
    fixture
        .entered
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    fixture.gate.send(()).unwrap();
    let result = run.join().unwrap().unwrap();
    assert_eq!(result.record.state, NativeStageState::Stopped);
    assert!(result.raw.is_none() && result.record.artifact.is_none());
    assert_eq!(result.outcome, NativeOutcome::Cancelled);
}

#[test]
fn rejected_complete_files_are_retained_and_quiescent_without_blocking_the_next_job() {
    for (mode, reason) in [
        (Mode::Oversize, NativeDriverError::RawTooLarge),
        (Mode::InvalidArtifact, NativeDriverError::ArtifactInvalid),
        (Mode::ForeignArtifact, NativeDriverError::ArtifactInvalid),
    ] {
        let fixture = Fixture::new(mode);
        let request = fixture.request();
        let mut next = fixture.job.command.clone();
        next.request_id = "019a0000-0000-7000-8000-000000009702".into();
        next.created_at_ms += 1;
        fixture.stores.queue.enqueue(&next, None).unwrap();
        let run = fixture.run(request.clone());
        let entered = fixture
            .entered
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        fixture.gate.send(()).unwrap();
        assert!(matches!(run.join().unwrap(),Err(error) if error==reason));
        let record = fixture
            .stores
            .native_stages
            .get(&entered.key)
            .unwrap()
            .unwrap();
        assert_eq!(record.state, NativeStageState::Stopped);
        assert!(record.stop.is_some() && record.artifact.is_none());
        assert!(fixture
            .stores
            .native_stages
            .raw(&entered.key)
            .unwrap()
            .is_none());
        assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.port.releases.load(Ordering::SeqCst), 1);
        let sidecar = std::path::Path::new(&entered.output_path)
            .parent()
            .unwrap()
            .join("rejected.json");
        let evidence: serde_json::Value =
            serde_json::from_slice(&std::fs::read(sidecar).unwrap()).unwrap();
        assert_eq!(evidence["version"], 1);
        assert_eq!(evidence["key"], serde_json::to_value(&entered.key).unwrap());
        match mode {
            Mode::Oversize => assert_eq!(
                std::fs::metadata(&entered.output_path).unwrap().len(),
                16 * 1024 * 1024 + 1
            ),
            Mode::InvalidArtifact => assert_eq!(std::fs::read(&entered.output_path).unwrap(), RAW),
            Mode::ForeignArtifact => {
                let NativeStageOperation::Transcribe { pcm, .. } = &request.operation else {
                    unreachable!()
                };
                assert_eq!(std::fs::read(&pcm.path).unwrap(), b"fixture-input");
                assert!(evidence["retained"].is_null());
            }
            _ => unreachable!(),
        }
        assert!(
            matches!(fixture.driver.run(&fixture.job,request,CancellationToken::default()),Err(error) if error==reason)
        );
        assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 1);
        let worker_lock = File::options()
            .read(true)
            .write(true)
            .open(fixture.stores.queue.worker_lock_path().unwrap())
            .unwrap();
        worker_lock.try_lock().unwrap();
        let job = fixture
            .stores
            .queue
            .get(&fixture.job.command.request_id)
            .unwrap()
            .unwrap();
        let failed = fixture
            .stores
            .queue
            .fail(
                job.worker.as_ref().unwrap(),
                &job.command.request_id,
                job.generation,
                job.revision,
                &linewise_core::processing_queue::JobFailure {
                    kind: linewise_core::processing_queue::FailureKind::Manual,
                    code: "native_artifact_rejected".into(),
                    task_id: None,
                    details: None,
                },
            )
            .unwrap();
        // Failed FIFO heads remain explicit user decisions. This is a normal
        // cancel after proven native exit, not an unsafe force-next operation.
        fixture
            .stores
            .queue
            .cancel(&failed.command.request_id, failed.revision)
            .unwrap();
        assert_eq!(
            fixture
                .stores
                .queue
                .claim_next(job.worker.as_ref().unwrap())
                .unwrap()
                .unwrap()
                .command
                .request_id,
            next.request_id
        );
    }
}

#[test]
fn rejected_sidecar_is_not_exit_proof_and_corrupt_receipts_cannot_restart_native() {
    let fixture = Fixture::new(Mode::InvalidArtifact);
    let request = fixture.request();
    fixture.tripwire("stop_unavailable", "NEW.state='stopped'");
    let run = fixture.run(request.clone());
    let entered = fixture
        .entered
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    fixture.gate.send(()).unwrap();
    let sidecar = std::path::Path::new(&entered.output_path)
        .parent()
        .unwrap()
        .join("rejected.json");
    until(|| sidecar.is_file());
    assert!(!run.is_finished());
    assert_eq!(fixture.port.releases.load(Ordering::SeqCst), 0);
    let independent = NativeStageDriver::new(
        fixture.stores.native_stages.clone(),
        fixture.stores.queue.clone(),
        fixture.port.clone(),
        &fixture.root.join("native"),
        "different-session".into(),
    )
    .unwrap();
    assert!(matches!(
        independent.run(&fixture.job, request.clone(), CancellationToken::default()),
        Err(NativeDriverError::PreviousStageUnresolved)
    ));
    fixture.drop_tripwire("stop_unavailable");
    assert!(matches!(
        run.join().unwrap(),
        Err(NativeDriverError::ArtifactInvalid)
    ));
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&sidecar).unwrap()).unwrap();
    value["key"]["generation"] = serde_json::json!(999);
    std::fs::write(&sidecar, serde_json::to_vec(&value).unwrap()).unwrap();
    assert!(matches!(
        fixture
            .driver
            .run(&fixture.job, request.clone(), CancellationToken::default()),
        Err(NativeDriverError::ArtifactInvalid)
    ));
    std::fs::write(sidecar, b"{broken receipt").unwrap();
    assert!(matches!(
        fixture
            .driver
            .run(&fixture.job, request, CancellationToken::default()),
        Err(NativeDriverError::ArtifactInvalid)
    ));
    assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn changed_input_is_rejected_before_a_permit_or_native_call() {
    let fixture = Fixture::new(Mode::Known);
    let request = fixture.request();
    let NativeStageOperation::Transcribe { model, .. } = &request.operation else {
        unreachable!()
    };
    std::fs::write(&model.path, b"replaced-model").unwrap();
    assert!(matches!(
        fixture
            .driver
            .run(&fixture.job, request, CancellationToken::default()),
        Err(NativeDriverError::InputChanged)
    ));
    assert!(fixture
        .stores
        .native_stages
        .list_for_job(&fixture.job.command.request_id)
        .unwrap()
        .is_empty());
    assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn admission_rejection_reclaims_the_never_delivered_permit_and_keeps_original_error() {
    let fixture = Fixture::new(Mode::Known);
    let result = fixture.driver.run_with_admission(
        &fixture.job,
        fixture.request(),
        CancellationToken::default(),
        |permit| {
            assert_eq!(permit.state, NativeStageState::Permitted);
            assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 0);
            assert_eq!(
                fixture
                    .stores
                    .native_stages
                    .get(&permit.key)
                    .unwrap()
                    .unwrap()
                    .state,
                NativeStageState::Permitted
            );
            Err(NativeDriverError::InvalidRequest)
        },
    );
    assert!(matches!(result, Err(NativeDriverError::InvalidRequest)));
    let records = fixture
        .stores
        .native_stages
        .list_for_job(&fixture.job.command.request_id)
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].state, NativeStageState::Stopped);
    assert!(records[0].artifact.is_none());
    assert!(records[0].stop.is_some());
    assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.port.releases.load(Ordering::SeqCst), 1);
}

#[test]
fn cancel_during_admission_cannot_dispatch_even_when_local_plan_save_succeeds() {
    let fixture = Fixture::new(Mode::Known);
    let token = CancellationToken::default();
    let result =
        fixture
            .driver
            .run_with_admission(&fixture.job, fixture.request(), token.clone(), |_| {
                token.cancel();
                Ok(())
            });
    assert!(matches!(result, Err(NativeDriverError::Cancelled)));
    let records = fixture
        .stores
        .native_stages
        .list_for_job(&fixture.job.command.request_id)
        .unwrap();
    assert_eq!(records[0].state, NativeStageState::Stopped);
    assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn completed_artifact_replay_never_reconstructs_fresh_admission_authority() {
    let fixture = Fixture::new(Mode::Known);
    let request = fixture.request();
    let driver = fixture.driver.clone();
    let job = fixture.job.clone();
    let sent = request.clone();
    let admissions = Arc::new(AtomicUsize::new(0));
    let invoked = admissions.clone();
    let run = std::thread::spawn(move || {
        driver.run_with_admission(&job, sent, CancellationToken::default(), |permit| {
            assert_eq!(permit.state, NativeStageState::Permitted);
            invoked.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
    });
    fixture
        .entered
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    fixture.gate.send(()).unwrap();
    run.join().unwrap().unwrap();
    let replay = fixture
        .driver
        .run_with_admission(&fixture.job, request, CancellationToken::default(), |_| {
            panic!("a saved artifact cannot recreate a fresh dispatch capability")
        })
        .unwrap();
    assert_eq!(replay.raw.as_deref(), Some(RAW));
    assert_eq!(admissions.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 1);
}

struct PermitGate {
    inner: Arc<dyn NativeStageRepo>,
    entered: Sender<NativeStageRecord>,
    gate: Mutex<Receiver<()>>,
    failed_gets_remaining: AtomicUsize,
}
impl NativeStageRepo for PermitGate {
    fn bind_execution_process(
        &self,
        key: &NativeStageKey,
        revision: u64,
        processes: &linewise_core::native_stage::NativeExecutionProcesses,
    ) -> Result<NativeStageRecord, StorageError> {
        self.inner.bind_execution_process(key, revision, processes)
    }
    fn execution_process(
        &self,
        key: &NativeStageKey,
    ) -> Result<Option<linewise_core::native_stage::NativeExecutionProcesses>, StorageError> {
        self.inner.execution_process(key)
    }
    fn reconcile_process_death(
        &self,
        key: &NativeStageKey,
        revision: u64,
        worker: &linewise_core::processing_queue::WorkerLease,
        proof: &linewise_core::native_stage::NativeProcessDeathProof,
    ) -> Result<NativeStageRecord, StorageError> {
        self.inner
            .reconcile_process_death(key, revision, worker, proof)
    }
    fn permit(
        &self,
        worker: &linewise_core::processing_queue::WorkerLease,
        id: &str,
        generation: u64,
        request: &NativeStageRequest,
        session: &str,
        output: &str,
    ) -> Result<NativeStageRecord, StorageError> {
        let value = self
            .inner
            .permit(worker, id, generation, request, session, output)?;
        self.entered.send(value.clone()).unwrap();
        self.gate
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        Ok(value)
    }
    fn get(&self, k: &NativeStageKey) -> Result<Option<NativeStageRecord>, StorageError> {
        if self
            .failed_gets_remaining
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
                count.checked_sub(1)
            })
            .is_ok()
        {
            return Err(StorageError::Io("controlled temporary read failure".into()));
        }
        self.inner.get(k)
    }
    fn list_for_job(&self, id: &str) -> Result<Vec<NativeStageRecord>, StorageError> {
        self.inner.list_for_job(id)
    }
    fn mark_running(&self, k: &NativeStageKey, r: u64) -> Result<NativeStageRecord, StorageError> {
        self.inner.mark_running(k, r)
    }
    fn request_cancel(
        &self,
        k: &NativeStageKey,
        r: u64,
    ) -> Result<NativeStageRecord, StorageError> {
        self.inner.request_cancel(k, r)
    }
    fn persist_artifact(
        &self,
        k: &NativeStageKey,
        r: u64,
        a: &NativeStageArtifact,
        raw: Option<&[u8]>,
    ) -> Result<NativeStageRecord, StorageError> {
        self.inner.persist_artifact(k, r, a, raw)
    }
    fn acknowledge_stop(
        &self,
        k: &NativeStageKey,
        r: u64,
        p: &NativeStopProof,
    ) -> Result<NativeStageRecord, StorageError> {
        self.inner.acknowledge_stop(k, r, p)
    }
    fn reclaim_unstarted(
        &self,
        k: &NativeStageKey,
        r: u64,
        p: &linewise_core::native_stage::NativePermitReclaimProof,
    ) -> Result<NativeStageRecord, StorageError> {
        self.inner.reclaim_unstarted(k, r, p)
    }
    fn recover(
        &self,
        w: &linewise_core::processing_queue::WorkerLease,
    ) -> Result<Vec<NativeStageRecord>, StorageError> {
        self.inner.recover(w)
    }
    fn raw(&self, k: &NativeStageKey) -> Result<Option<Vec<u8>>, StorageError> {
        self.inner.raw(k)
    }
}

#[test]
fn cancel_after_permit_before_running_reclaims_without_ever_delivering_native() {
    let mut fixture = Fixture::new(Mode::Known);
    let request = fixture.request();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (gate, gate_rx) = mpsc::channel();
    let stages = Arc::new(PermitGate {
        inner: fixture.stores.native_stages.clone(),
        entered: entered_tx,
        gate: Mutex::new(gate_rx),
        failed_gets_remaining: AtomicUsize::new(0),
    });
    fixture.driver = Arc::new(
        NativeStageDriver::new(
            stages,
            fixture.stores.queue.clone(),
            fixture.port.clone(),
            &fixture.root.join("native"),
            "fixture-session".into(),
        )
        .unwrap(),
    );
    let run = fixture.run(request);
    let permit = entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let current = fixture
        .stores
        .queue
        .get(&fixture.job.command.request_id)
        .unwrap()
        .unwrap();
    fixture
        .stores
        .queue
        .cancel(&current.command.request_id, current.revision)
        .unwrap();
    fixture.tripwire("reclaim_unavailable", "NEW.state='stopped'");
    gate.send(()).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    assert!(!run.is_finished());
    assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.port.releases.load(Ordering::SeqCst), 0);
    assert!(fixture
        .stores
        .native_stages
        .get(&permit.key)
        .unwrap()
        .unwrap()
        .stop
        .is_none());
    fixture.drop_tripwire("reclaim_unavailable");
    assert!(matches!(
        run.join().unwrap(),
        Err(NativeDriverError::Cancelled)
    ));
    let reclaimed = fixture
        .stores
        .native_stages
        .get(&permit.key)
        .unwrap()
        .unwrap();
    assert_eq!(reclaimed.state, NativeStageState::Stopped);
    assert!(reclaimed.cancel_requested);
    assert!(reclaimed.artifact.is_none());
    assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn temporary_permit_read_error_keeps_ownership_and_never_repeats_delivery() {
    let mut fixture = Fixture::new(Mode::Known);
    let request = fixture.request();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (gate, gate_rx) = mpsc::channel();
    let stages = Arc::new(PermitGate {
        inner: fixture.stores.native_stages.clone(),
        entered: entered_tx,
        gate: Mutex::new(gate_rx),
        failed_gets_remaining: AtomicUsize::new(1),
    });
    fixture.driver = Arc::new(
        NativeStageDriver::new(
            stages.clone(),
            fixture.stores.queue.clone(),
            fixture.port.clone(),
            &fixture.root.join("native"),
            "fixture-session".into(),
        )
        .unwrap(),
    );
    let run = fixture.run(request);
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    gate.send(()).unwrap();
    fixture
        .entered
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    fixture.gate.send(()).unwrap();
    let result = run.join().unwrap().unwrap();
    assert_eq!(result.record.state, NativeStageState::Stopped);
    assert_eq!(result.raw.as_deref(), Some(RAW));
    assert_eq!(stages.failed_gets_remaining.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.port.calls.load(Ordering::SeqCst), 1);
}
