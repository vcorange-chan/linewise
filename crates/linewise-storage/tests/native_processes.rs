//! Repository boundary + controlled child kill/wait, not a production Android
//! /proc probe or Windows creation-time/JobObject implementation.
use linewise_core::{
    cachekey::content_hash,
    native_stage::{
        NativeExecutionProcesses, NativeFileRef, NativeProcessDeathProof, NativeProcessPlatform,
        NativeStageKey, NativeStageOperation, NativeStageRecord, NativeStageRequest,
        NativeStageState, ProcessIncarnation,
    },
    ports::StoreBundle,
    processing_queue::{
        ExclusiveWorkerProof, NewProcessingJob, ProcessingJob, ProcessingOperation, WorkerLease,
    },
    TaskLifecycle,
};
use linewise_storage::SqliteStores;
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

fn path() -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/native-process-tests");
    std::fs::create_dir_all(&root).unwrap();
    root.join(format!(
        "{}-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}
fn worker(stores: &StoreBundle, name: &str) -> WorkerLease {
    stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            name.into(),
        ))
        .unwrap()
}
struct Fixture {
    path: PathBuf,
    stores: StoreBundle,
    job: ProcessingJob,
    stage: NativeStageRecord,
}
impl Fixture {
    fn new() -> Self {
        let path = path();
        let stores = SqliteStores::open(&path).unwrap();
        let lease = worker(&stores, "old");
        let payload = b"{}".to_vec();
        stores
            .queue
            .enqueue(
                &NewProcessingJob {
                    request_id: "019a0000-0000-7000-8000-000000000199".into(),
                    operation: ProcessingOperation::AudioPcm,
                    payload_hash: content_hash(&payload),
                    payload,
                    service_identity: "process-fixture".into(),
                    file_envelope: None,
                    created_at_ms: 1,
                },
                None,
            )
            .unwrap();
        let job = stores.queue.claim_next(&lease).unwrap().unwrap();
        let file = |name: &str, bytes: &[u8]| NativeFileRef {
            path: name.into(),
            sha256: content_hash(bytes),
            byte_len: bytes.len() as u64,
        };
        let request = NativeStageRequest::new(
            content_hash(b"asr"),
            NativeStageOperation::Transcribe {
                pcm: file("owned/pcm.wav", b"pcm"),
                model: file("model.bin", b"model"),
                language: "en".into(),
            },
        )
        .unwrap();
        let stage = stores
            .native_stages
            .permit(
                &lease,
                &job.command.request_id,
                job.generation,
                &request,
                "fixture-session",
                "attempt-1/output",
            )
            .unwrap();
        Self {
            path,
            stores,
            job,
            stage,
        }
    }
    fn bind(&mut self, domain: &NativeExecutionProcesses) {
        self.stage = self
            .stores
            .native_stages
            .bind_execution_process(&self.stage.key, self.stage.revision, domain)
            .unwrap();
    }
    fn recover(&mut self) -> WorkerLease {
        let next = worker(&self.stores, "new");
        let jobs = self.stores.queue.recover(&next).unwrap();
        assert_eq!(jobs[0].state, TaskLifecycle::Interrupted);
        self.stage = self.stores.native_stages.recover(&next).unwrap().remove(0);
        next
    }
}
fn domain(pid: u32, token: &str) -> NativeExecutionProcesses {
    let process = ProcessIncarnation {
        platform: NativeProcessPlatform::Windows,
        boot_identity: "controlled-fixture-boot".into(),
        pid,
        start_token: token.into(),
    };
    NativeExecutionProcesses {
        coordinator: process.clone(),
        runner: process,
    }
}
struct ChildDomain {
    child: Child,
    domain: NativeExecutionProcesses,
}
impl ChildDomain {
    fn spawn() -> Self {
        let marker = path().with_extension("started");
        let token = marker.file_name().unwrap().to_str().unwrap().to_owned();
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "native_process_child", "--nocapture"])
            .env("LINEWISE_PROCESS_FIXTURE_MARKER", &marker)
            .env("LINEWISE_PROCESS_FIXTURE_TOKEN", &token)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let mut value = Self {
            domain: domain(child.id(), &token),
            child,
        };
        let start = Instant::now();
        while !marker.exists() {
            assert!(value.child.try_wait().unwrap().is_none());
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(std::fs::read_to_string(marker).unwrap(), token);
        value
    }
    fn kill_wait(&mut self, key: &NativeStageKey) -> NativeProcessDeathProof {
        assert!(self.child.try_wait().unwrap().is_none());
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        // This owned child is the ENTIRE controlled fixture domain. The OS
        // process handle + handshake token is not a production birth-time probe.
        NativeProcessDeathProof::after_verifying_entire_execution_domain_dead(
            key.clone(),
            self.domain.clone(),
        )
    }
}
impl Drop for ChildDomain {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
#[test]
fn native_process_child() {
    let Some(marker) = std::env::var_os("LINEWISE_PROCESS_FIXTURE_MARKER") else {
        return;
    };
    std::fs::write(
        marker,
        std::env::var("LINEWISE_PROCESS_FIXTURE_TOKEN").unwrap(),
    )
    .unwrap();
    loop {
        std::thread::park();
    }
}

#[test]
fn process_domain_is_immutable_revision_checked_and_idle_running_can_bind() {
    let mut fixture = Fixture::new();
    let first = domain(100, "birth-1");
    assert!(fixture
        .stores
        .native_stages
        .bind_execution_process(&fixture.stage.key, 1, &first)
        .is_err());
    fixture.stage = fixture
        .stores
        .native_stages
        .mark_running(&fixture.stage.key, fixture.stage.revision)
        .unwrap();
    fixture.bind(&first);
    assert_eq!(fixture.stage.state, NativeStageState::Running);
    assert_eq!(
        fixture
            .stores
            .native_stages
            .execution_process(&fixture.stage.key)
            .unwrap(),
        Some(first.clone())
    );
    assert!(fixture
        .stores
        .native_stages
        .bind_execution_process(
            &fixture.stage.key,
            fixture.stage.revision,
            &domain(100, "pid-reused")
        )
        .is_err());
    let unchanged = fixture
        .stores
        .native_stages
        .bind_execution_process(&fixture.stage.key, fixture.stage.revision, &first)
        .unwrap();
    assert_eq!(unchanged, fixture.stage);
    let mut forged = fixture.stage.key.clone();
    forged.generation += 1;
    assert!(fixture
        .stores
        .native_stages
        .execution_process(&forged)
        .is_err());
    let sql = rusqlite::Connection::open(&fixture.path).unwrap();
    assert!(sql
        .execute(
            "UPDATE native_execution_processes SET binding_hash='wrong'",
            []
        )
        .is_err());
}

#[test]
fn actual_child_death_and_exact_domain_allow_only_old_interrupted_generation_to_settle() {
    let mut fixture = Fixture::new();
    let mut child = ChildDomain::spawn();
    fixture.bind(&child.domain);
    fixture.stage = fixture
        .stores
        .native_stages
        .mark_running(&fixture.stage.key, fixture.stage.revision)
        .unwrap();
    let proof = child.kill_wait(&fixture.stage.key);
    // Actual death alone cannot mutate the live queue/lease state.
    assert!(fixture
        .stores
        .native_stages
        .reconcile_process_death(
            &fixture.stage.key,
            fixture.stage.revision,
            &fixture.stage.key.worker,
            &proof
        )
        .is_err());
    let next = fixture.recover();
    assert!(fixture
        .stores
        .queue
        .resume(
            &next,
            &fixture.job.command.request_id,
            fixture
                .stores
                .queue
                .get(&fixture.job.command.request_id)
                .unwrap()
                .unwrap()
                .revision
        )
        .is_err());
    let mut wrong = child.domain.clone();
    wrong.runner.start_token = "another-runner-birth".into();
    let forged = NativeProcessDeathProof::after_verifying_entire_execution_domain_dead(
        fixture.stage.key.clone(),
        wrong,
    );
    assert!(fixture
        .stores
        .native_stages
        .reconcile_process_death(&fixture.stage.key, fixture.stage.revision, &next, &forged)
        .is_err());
    assert!(fixture
        .stores
        .native_stages
        .reconcile_process_death(
            &fixture.stage.key,
            fixture.stage.revision + 1,
            &next,
            &proof
        )
        .is_err());
    let stopped = fixture
        .stores
        .native_stages
        .reconcile_process_death(&fixture.stage.key, fixture.stage.revision, &next, &proof)
        .unwrap();
    assert_eq!(stopped.state, NativeStageState::Stopped);
    assert_eq!(
        fixture
            .stores
            .native_stages
            .reconcile_process_death(&fixture.stage.key, fixture.stage.revision, &next, &proof)
            .unwrap(),
        stopped
    );
    let job = fixture
        .stores
        .queue
        .get(&fixture.job.command.request_id)
        .unwrap()
        .unwrap();
    let resumed = fixture
        .stores
        .queue
        .resume(&next, &job.command.request_id, job.revision)
        .unwrap();
    assert!(resumed.generation > fixture.job.generation);
    let new = fixture
        .stores
        .native_stages
        .permit(
            &next,
            &job.command.request_id,
            resumed.generation,
            &fixture.stage.request,
            "new-session",
            "attempt-2/output",
        )
        .unwrap();
    assert!(fixture
        .stores
        .native_stages
        .reconcile_process_death(&new.key, new.revision, &next, &proof)
        .is_err());
    assert!(fixture
        .stores
        .native_stages
        .mark_running(&fixture.stage.key, stopped.revision)
        .is_err());
    let sql = rusqlite::Connection::open(&fixture.path).unwrap();
    assert_eq!(
        sql.query_row("SELECT COUNT(*) FROM native_process_deaths", [], |r| r
            .get::<_, u64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn death_audit_and_stopped_commit_atomically_before_releasing_global_slot() {
    let mut fixture = Fixture::new();
    let mut child = ChildDomain::spawn();
    fixture.bind(&child.domain);
    fixture.stage = fixture
        .stores
        .native_stages
        .mark_running(&fixture.stage.key, fixture.stage.revision)
        .unwrap();
    let proof = child.kill_wait(&fixture.stage.key);
    let next = fixture.recover();
    let sql = rusqlite::Connection::open(&fixture.path).unwrap();
    sql.execute_batch("CREATE TRIGGER fail_death_stop BEFORE UPDATE OF state ON native_stages WHEN NEW.state='stopped' BEGIN SELECT RAISE(ABORT,'controlled local write failure'); END;").unwrap();
    assert!(fixture
        .stores
        .native_stages
        .reconcile_process_death(&fixture.stage.key, fixture.stage.revision, &next, &proof)
        .is_err());
    assert_eq!(
        fixture
            .stores
            .native_stages
            .get(&fixture.stage.key)
            .unwrap()
            .unwrap()
            .state,
        NativeStageState::Interrupted
    );
    assert_eq!(
        sql.query_row("SELECT COUNT(*) FROM native_process_deaths", [], |r| r
            .get::<_, u64>(0))
            .unwrap(),
        0
    );
    assert!(fixture.stores.queue.claim_next(&next).unwrap().is_none());
    sql.execute_batch("DROP TRIGGER fail_death_stop").unwrap();
    fixture
        .stores
        .native_stages
        .reconcile_process_death(&fixture.stage.key, fixture.stage.revision, &next, &proof)
        .unwrap();
}

#[test]
fn old_execution_without_binding_cannot_be_reconstructed_from_new_owner_or_pid_guess() {
    let mut fixture = Fixture::new();
    let next = fixture.recover();
    let proof = NativeProcessDeathProof::after_verifying_entire_execution_domain_dead(
        fixture.stage.key.clone(),
        domain(99, "guessed-old-birth"),
    );
    assert!(fixture
        .stores
        .native_stages
        .reconcile_process_death(&fixture.stage.key, fixture.stage.revision, &next, &proof)
        .is_err());
    assert_eq!(
        fixture
            .stores
            .native_stages
            .get(&fixture.stage.key)
            .unwrap()
            .unwrap()
            .state,
        NativeStageState::Interrupted
    );
    assert!(fixture
        .stores
        .native_stages
        .bind_execution_process(
            &fixture.stage.key,
            fixture.stage.revision,
            proof.processes()
        )
        .is_err());
}

#[test]
fn strict_domain_json_and_android_single_process_constraint_reject_fake_fields() {
    let mut value = serde_json::to_value(domain(123, "birth")).unwrap();
    value["stopped"] = true.into();
    assert!(serde_json::from_value::<NativeExecutionProcesses>(value).is_err());
    let mut android = domain(123, "birth");
    android.coordinator.platform = NativeProcessPlatform::Android;
    android.runner.platform = NativeProcessPlatform::Android;
    assert!(android.validate().is_ok());
    android.runner.pid = 124;
    assert!(android.validate().is_err());
    let mut invalid = domain(123, "birth");
    invalid.runner.boot_identity = "different-boot".into();
    assert!(invalid.validate().is_err());
}
