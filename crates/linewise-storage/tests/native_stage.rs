//! Repository/controlled local-thread evidence only; never JNI/model acceptance.
use linewise_core::{
    cachekey::content_hash,
    native_stage::{
        NativeFileRef, NativePermitReclaimProof, NativeStageArtifact, NativeStageKey,
        NativeStageOperation, NativeStageRecord, NativeStageRequest, NativeStageState,
        NativeStopProof,
    },
    ports::{IdemBegin, StoreBundle},
    processing_queue::{
        ExclusiveWorkerProof, FailureKind, JobFailure, NewProcessingJob, ProcessingJob,
        ProcessingOperation, WorkerLease,
    },
    TaskLifecycle,
};
use linewise_storage::SqliteStores;
use std::sync::{Arc, Barrier};

fn database() -> std::path::PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let directory =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/native-stage-storage");
    std::fs::create_dir_all(&directory).unwrap();
    directory.join(format!(
        "{}-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}
fn command(n: u64) -> NewProcessingJob {
    let payload = serde_json::to_vec(&serde_json::json!({"request":n})).unwrap();
    NewProcessingJob {
        request_id: format!("019a0000-0000-7000-8000-{n:012x}"),
        operation: ProcessingOperation::AudioSource,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "fixture-only".into(),
        file_envelope: None,
        created_at_ms: 100,
    }
}
// Repository ownership fixtures are not OS-lock or native process-exit proofs.
fn worker(stores: &StoreBundle, name: &str) -> WorkerLease {
    stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            name.into(),
        ))
        .unwrap()
}
fn start(stores: &StoreBundle, n: u64) -> (WorkerLease, ProcessingJob) {
    let lease = worker(stores, "one");
    stores.queue.enqueue(&command(n), None).unwrap();
    let job = stores.queue.claim_next(&lease).unwrap().unwrap();
    (lease, job)
}
fn file(name: &str, bytes: &[u8]) -> NativeFileRef {
    NativeFileRef {
        path: name.into(),
        sha256: content_hash(bytes),
        byte_len: bytes.len() as u64,
    }
}
fn request(transcribe: bool) -> NativeStageRequest {
    let operation = if transcribe {
        NativeStageOperation::Transcribe {
            pcm: file("owned/pcm.wav", b"pcm"),
            model: file("models/local.bin", b"model"),
            language: "en".into(),
        }
    } else {
        NativeStageOperation::Decode {
            source: file("owned/original.mp3", b"source"),
        }
    };
    NativeStageRequest::new(
        content_hash(if transcribe { b"asr" } else { b"decode" }),
        operation,
    )
    .unwrap()
}
fn permit(
    stores: &StoreBundle,
    lease: &WorkerLease,
    job: &ProcessingJob,
    transcribe: bool,
) -> NativeStageRecord {
    stores
        .native_stages
        .permit(
            lease,
            &job.command.request_id,
            job.generation,
            &request(transcribe),
            "broker-session-1",
            "attempt/one/output",
        )
        .unwrap()
}
fn artifact(stage: &NativeStageRecord, bytes: &[u8]) -> NativeStageArtifact {
    NativeStageArtifact {
        file: file(&stage.output_path, bytes),
    }
}
// A controlled trusted adapter actually joins its local runnable before issuing
// the proof. This does not stand in for the still-unimplemented Android broker.
fn fixture_exit(key: &NativeStageKey) -> NativeStopProof {
    let key = key.clone();
    let exited_key = std::thread::spawn(move || key).join().unwrap();
    NativeStopProof::after_actual_exit(exited_key)
}

/// Controlled trusted adapter fixture: the same mutex closes dispatch and
/// checks handoff, so a delayed sender cannot execute after proof construction.
struct DispatchGate {
    key: NativeStageKey,
    closed: bool,
    delivered: bool,
}
impl DispatchGate {
    fn new(key: NativeStageKey) -> Self {
        Self {
            key,
            closed: false,
            delivered: false,
        }
    }
    fn deliver(&mut self) -> bool {
        if self.closed || self.delivered {
            return false;
        }
        self.delivered = true;
        true
    }
    fn close_before_delivery(&mut self) -> Option<NativePermitReclaimProof> {
        self.closed = true;
        if self.delivered {
            return None;
        }
        Some(NativePermitReclaimProof::after_dispatch_gate_closed_before_delivery(self.key.clone()))
    }
}

#[test]
fn predispatch_cancel_keeps_permitted_and_closed_gate_reclaim_blocks_late_delivery() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let (lease, job) = start(&stores, 20);
    let stage = permit(&stores, &lease, &job, true);
    let gate = Arc::new(std::sync::Mutex::new(DispatchGate::new(stage.key.clone())));
    let barrier = Arc::new(Barrier::new(2));
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let delayed = {
        let gate = gate.clone();
        let barrier = barrier.clone();
        let calls = calls.clone();
        std::thread::spawn(move || {
            barrier.wait();
            if gate.lock().unwrap().deliver() {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        })
    };
    let cancelled = stores
        .queue
        .cancel(&job.command.request_id, job.revision)
        .unwrap();
    let permit_cancelled = stores
        .native_stages
        .request_cancel(&stage.key, stage.revision)
        .unwrap();
    assert_eq!(permit_cancelled.state, NativeStageState::Permitted);
    assert!(permit_cancelled.cancel_requested);
    assert!(stores
        .native_stages
        .mark_running(&stage.key, permit_cancelled.revision)
        .is_err());
    assert!(stores
        .queue
        .settle_cancel(
            &lease,
            &job.command.request_id,
            job.generation,
            cancelled.revision
        )
        .is_err());
    let proof = gate.lock().unwrap().close_before_delivery().unwrap();
    assert!(stores
        .native_stages
        .reclaim_unstarted(&stage.key, stage.revision, &proof)
        .is_err());
    let reclaimed = stores
        .native_stages
        .reclaim_unstarted(&stage.key, permit_cancelled.revision, &proof)
        .unwrap();
    assert_eq!(reclaimed.state, NativeStageState::Stopped);
    assert!(reclaimed.cancel_requested);
    assert!(reclaimed.stop.is_some());
    assert!(reclaimed.artifact.is_none());
    barrier.wait();
    delayed.join().unwrap();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(stores
        .native_stages
        .reclaim_unstarted(&stage.key, reclaimed.revision, &proof)
        .is_err());
    stores
        .queue
        .settle_cancel(
            &lease,
            &job.command.request_id,
            job.generation,
            cancelled.revision,
        )
        .unwrap();
    drop(stores);
    let reopened = SqliteStores::open(&path).unwrap();
    assert_eq!(
        reopened.native_stages.get(&stage.key).unwrap(),
        Some(reclaimed)
    );
    assert_eq!(reopened.native_stages.raw(&stage.key).unwrap(), None);
}

#[test]
fn reclaim_proof_does_not_release_started_raw_stopped_or_interrupted_work() {
    for phase in 0..5 {
        let stores = SqliteStores::memory().unwrap();
        let (lease, job) = start(&stores, 21 + phase);
        let stage = permit(&stores, &lease, &job, true);
        let mut gate = DispatchGate::new(stage.key.clone());
        let proof = gate.close_before_delivery().unwrap();
        // A real adapter must not mark running after closing its gate. Even if
        // an internal caller races that write, storage refuses to reclassify
        // the Started phase using a never-delivered proof.
        let running = stores
            .native_stages
            .mark_running(&stage.key, stage.revision)
            .unwrap();
        let record = match phase {
            0 => running,
            1 => {
                stores
                    .queue
                    .cancel(&job.command.request_id, job.revision)
                    .unwrap();
                stores
                    .native_stages
                    .request_cancel(&stage.key, running.revision)
                    .unwrap()
            }
            2 => stores
                .native_stages
                .persist_artifact(
                    &stage.key,
                    running.revision,
                    &artifact(&stage, b"complete raw"),
                    Some(b"complete raw"),
                )
                .unwrap(),
            3 => stores
                .native_stages
                .acknowledge_stop(&stage.key, running.revision, &fixture_exit(&stage.key))
                .unwrap(),
            _ => {
                let next = worker(&stores, "new-owner");
                stores.queue.recover(&next).unwrap();
                stores.native_stages.recover(&next).unwrap().remove(0)
            }
        };
        assert!(stores
            .native_stages
            .reclaim_unstarted(&stage.key, record.revision, &proof)
            .is_err());
        assert_eq!(stores.native_stages.get(&stage.key).unwrap(), Some(record));
        assert_eq!(
            stores.native_stages.raw(&stage.key).unwrap(),
            if phase == 2 {
                Some(b"complete raw".to_vec())
            } else {
                None
            }
        );
    }
    let stores = SqliteStores::memory().unwrap();
    let (lease, job) = start(&stores, 27);
    let stage = permit(&stores, &lease, &job, false);
    let mut gate = DispatchGate::new(stage.key.clone());
    assert!(gate.deliver());
    assert!(gate.close_before_delivery().is_none());
}

#[test]
fn reclaim_is_fenced_by_full_key_and_old_permit_cannot_release_new_attempt() {
    let stores = SqliteStores::memory().unwrap();
    let (lease, job) = start(&stores, 28);
    let stage = permit(&stores, &lease, &job, true);
    let mut gate = DispatchGate::new(stage.key.clone());
    let proof = gate.close_before_delivery().unwrap();
    for changed in [
        NativeStageKey {
            broker_session: "other".into(),
            ..stage.key.clone()
        },
        NativeStageKey {
            generation: stage.key.generation + 1,
            ..stage.key.clone()
        },
        NativeStageKey {
            request_hash: content_hash(b"changed"),
            ..stage.key.clone()
        },
        NativeStageKey {
            attempt: stage.key.attempt + 1,
            ..stage.key.clone()
        },
    ] {
        assert!(stores
            .native_stages
            .reclaim_unstarted(&changed, stage.revision, &proof)
            .is_err());
        let forged =
            NativePermitReclaimProof::after_dispatch_gate_closed_before_delivery(changed.clone());
        assert!(stores
            .native_stages
            .reclaim_unstarted(&changed, stage.revision, &forged)
            .is_err());
    }
    let reclaimed = stores
        .native_stages
        .reclaim_unstarted(&stage.key, stage.revision, &proof)
        .unwrap();
    let second = stores
        .native_stages
        .permit(
            &lease,
            &job.command.request_id,
            job.generation,
            &request(true),
            "next-session",
            "attempt/two/output",
        )
        .unwrap();
    assert_eq!(second.key.attempt, 2);
    assert!(stores
        .native_stages
        .reclaim_unstarted(&stage.key, reclaimed.revision, &proof)
        .is_err());
    assert_eq!(stores.native_stages.get(&second.key).unwrap(), Some(second));
}

#[test]
fn start_reclaim_cas_race_only_one_path_can_commit() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let (lease, job) = start(&stores, 29);
    let stage = permit(&stores, &lease, &job, false);
    let mut gate = DispatchGate::new(stage.key.clone());
    let proof = gate.close_before_delivery().unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let started = {
        let path = path.clone();
        let stage = stage.clone();
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            let stores = SqliteStores::open(path).unwrap();
            barrier.wait();
            stores
                .native_stages
                .mark_running(&stage.key, stage.revision)
        })
    };
    barrier.wait();
    let reclaimed = stores
        .native_stages
        .reclaim_unstarted(&stage.key, stage.revision, &proof);
    let started = started.join().unwrap();
    assert_ne!(started.is_ok(), reclaimed.is_ok());
    let saved = stores.native_stages.get(&stage.key).unwrap().unwrap();
    assert_eq!(saved.revision, stage.revision + 1);
    assert_eq!(
        saved.state,
        if started.is_ok() {
            NativeStageState::Running
        } else {
            NativeStageState::Stopped
        }
    );
}

#[test]
fn a_live_controlled_native_runnable_holds_the_slot_until_join() {
    let stores = SqliteStores::memory().unwrap();
    let (lease, job) = start(&stores, 10);
    let stage = permit(&stores, &lease, &job, true);
    let running = stores.native_stages.mark_running(&stage.key, 0).unwrap();
    let (stop_tx, stop_rx) = std::sync::mpsc::channel();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let key = stage.key.clone();
    let native = std::thread::spawn(move || {
        entered_tx.send(()).unwrap();
        stop_rx.recv().unwrap();
        // In the production adapter, decoder cleanup and watcher.join belong
        // here, before the outer executor may return this key to its owner.
        key
    });
    entered_rx.recv().unwrap();
    let cancelled = stores
        .queue
        .cancel(&job.command.request_id, job.revision)
        .unwrap();
    let cancelling = stores
        .native_stages
        .request_cancel(&stage.key, running.revision)
        .unwrap();
    let next = stores.queue.enqueue(&command(11), None).unwrap();
    assert!(!native.is_finished());
    assert!(stores
        .queue
        .settle_cancel(
            &lease,
            &job.command.request_id,
            job.generation,
            cancelled.revision
        )
        .is_err());
    assert!(stores.queue.claim_next(&lease).unwrap().is_none());
    assert_eq!(
        stores.native_stages.get(&stage.key).unwrap().unwrap().state,
        NativeStageState::Cancelling
    );
    stop_tx.send(()).unwrap();
    let proof = NativeStopProof::after_actual_exit(native.join().unwrap());
    stores
        .native_stages
        .acknowledge_stop(&stage.key, cancelling.revision, &proof)
        .unwrap();
    stores
        .queue
        .settle_cancel(
            &lease,
            &job.command.request_id,
            job.generation,
            cancelled.revision,
        )
        .unwrap();
    assert_eq!(
        stores
            .queue
            .claim_next(&lease)
            .unwrap()
            .unwrap()
            .command
            .request_id,
        next.command.request_id
    );
}

#[test]
fn schema_15_upgrade_preserves_commands_and_only_adds_native_tables() {
    let path = database();
    let connection = rusqlite::Connection::open(&path).unwrap();
    for sql in [
        include_str!("../migrations/0001.sql"),
        include_str!("../migrations/0002.sql"),
        include_str!("../migrations/0003.sql"),
        include_str!("../migrations/0004.sql"),
        include_str!("../migrations/0005.sql"),
        include_str!("../migrations/0006.sql"),
        include_str!("../migrations/0007.sql"),
        include_str!("../migrations/0008.sql"),
        include_str!("../migrations/0009.sql"),
        include_str!("../migrations/0010.sql"),
        include_str!("../migrations/0011.sql"),
        include_str!("../migrations/0012.sql"),
        include_str!("../migrations/0013.sql"),
        include_str!("../migrations/0014.sql"),
        include_str!("../migrations/0015.sql"),
    ] {
        connection.execute_batch(sql).unwrap();
    }
    let command = command(12);
    let bytes = serde_json::to_vec(&command).unwrap();
    connection.execute("INSERT INTO processing_jobs(request_id,command,state,operation,created_at_ms) VALUES(?1,?2,'queued','audio_source',100)",
        rusqlite::params![command.request_id,bytes]).unwrap();
    connection.pragma_update(None, "user_version", 15).unwrap();
    let stores = SqliteStores::open(&path).unwrap();
    assert_eq!(
        connection
            .pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        18
    );
    assert_eq!(
        stores
            .queue
            .get(&command.request_id)
            .unwrap()
            .unwrap()
            .command,
        command
    );
    let retained: Vec<u8> = connection
        .query_row(
            "SELECT command FROM processing_jobs WHERE request_id=?1",
            [&command.request_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(retained, bytes);
    assert!(stores
        .native_stages
        .list_for_job(&command.request_id)
        .unwrap()
        .is_empty());
    let lease = worker(&stores, "upgrade");
    let active = stores.queue.claim_next(&lease).unwrap().unwrap();
    let stage = permit(&stores, &lease, &active, false);
    drop(stores);
    let reopened = SqliteStores::open(&path).unwrap();
    assert_eq!(reopened.native_stages.get(&stage.key).unwrap(), Some(stage));
}
fn finish_business(stores: &StoreBundle, job: &ProcessingJob) {
    assert_eq!(
        stores
            .idempotency
            .begin_processing(
                &job.command.request_id,
                "fp",
                &job.command.service_identity,
                None,
                100
            )
            .unwrap(),
        IdemBegin::Fresh
    );
    stores
        .idempotency
        .finish(&job.command.request_id, "fp", b"{}")
        .unwrap();
}

#[test]
fn permit_replay_identity_fences_and_exact_cas() {
    let stores = SqliteStores::memory().unwrap();
    let (lease, job) = start(&stores, 1);
    let stage = permit(&stores, &lease, &job, true);
    assert_eq!(permit(&stores, &lease, &job, true), stage);
    let mut changed = request(true);
    if let NativeStageOperation::Transcribe { language, .. } = &mut changed.operation {
        *language = "zh".into();
    }
    changed = NativeStageRequest::new(changed.stage_id, changed.operation).unwrap();
    assert!(stores
        .native_stages
        .permit(
            &lease,
            &job.command.request_id,
            job.generation,
            &changed,
            "broker-session-1",
            "attempt/one/output"
        )
        .is_err());
    for key in [
        NativeStageKey {
            broker_session: "another-session".into(),
            ..stage.key.clone()
        },
        NativeStageKey {
            generation: job.generation + 1,
            ..stage.key.clone()
        },
        NativeStageKey {
            request_hash: content_hash(b"other"),
            ..stage.key.clone()
        },
    ] {
        assert!(stores.native_stages.mark_running(&key, 0).is_err());
        assert!(stores.native_stages.get(&key).is_err());
    }
    let running = stores.native_stages.mark_running(&stage.key, 0).unwrap();
    assert_eq!(running.revision, 1);
    assert_eq!(
        stores.native_stages.mark_running(&stage.key, 0).unwrap(),
        running
    );
    assert!(stores
        .native_stages
        .persist_artifact(&stage.key, 0, &artifact(&stage, b"raw"), Some(b"raw"))
        .is_err());
    assert_eq!(stores.native_stages.raw(&stage.key).unwrap(), None);
    assert!(stores.native_stages.request_cancel(&stage.key, 1).is_err());
    assert!(stores
        .native_stages
        .acknowledge_stop(
            &stage.key,
            1,
            &fixture_exit(&NativeStageKey {
                broker_session: "wrong".into(),
                ..stage.key.clone()
            })
        )
        .is_err());
}

#[test]
fn cancel_keeps_complete_raw_and_blocks_slot_until_actual_exit() {
    let stores = SqliteStores::memory().unwrap();
    let (lease, job) = start(&stores, 2);
    let stage = permit(&stores, &lease, &job, true);
    let running = stores.native_stages.mark_running(&stage.key, 0).unwrap();
    let queued = stores.queue.enqueue(&command(3), None).unwrap();
    let cancelling = stores
        .queue
        .cancel(&job.command.request_id, job.revision)
        .unwrap();
    let cancelled = stores
        .native_stages
        .request_cancel(&stage.key, running.revision)
        .unwrap();
    assert_eq!(cancelled.state, NativeStageState::Cancelling);
    assert!(stores
        .native_stages
        .mark_running(&stage.key, cancelled.revision)
        .is_err());
    // Raw semantics are deliberately not parsed in storage. Even malformed
    // provider JSON must be durably saved before a later parser can reject it.
    let raw = b"complete bytes that the parser may reject";
    let persisted = stores
        .native_stages
        .persist_artifact(
            &stage.key,
            cancelled.revision,
            &artifact(&stage, raw),
            Some(raw),
        )
        .unwrap();
    assert_eq!(persisted.state, NativeStageState::ArtifactPersisted);
    assert!(persisted.cancel_requested);
    assert!(persisted.stop.is_none());
    assert_eq!(stores.native_stages.raw(&stage.key).unwrap().unwrap(), raw);
    assert!(stores
        .queue
        .settle_cancel(
            &lease,
            &job.command.request_id,
            job.generation,
            cancelling.revision
        )
        .is_err());
    assert!(stores.queue.claim_next(&lease).unwrap().is_none());
    let stopped = stores
        .native_stages
        .acknowledge_stop(&stage.key, persisted.revision, &fixture_exit(&stage.key))
        .unwrap();
    assert_eq!(stopped.state, NativeStageState::Stopped);
    assert!(stopped.artifact.is_some());
    assert_eq!(
        stores
            .native_stages
            .acknowledge_stop(&stage.key, persisted.revision, &fixture_exit(&stage.key))
            .unwrap(),
        stopped
    );
    let done = stores
        .queue
        .settle_cancel(
            &lease,
            &job.command.request_id,
            job.generation,
            cancelling.revision,
        )
        .unwrap();
    assert_eq!(done.state, TaskLifecycle::Cancelled);
    assert_eq!(
        stores
            .queue
            .claim_next(&lease)
            .unwrap()
            .unwrap()
            .command
            .request_id,
        queued.command.request_id
    );
    assert_eq!(stores.native_stages.raw(&stage.key).unwrap().unwrap(), raw);
    assert_eq!(
        stores
            .native_stages
            .persist_artifact(
                &stage.key,
                persisted.revision,
                &artifact(&stage, raw),
                Some(raw)
            )
            .unwrap(),
        stopped
    );
}

#[test]
fn all_queue_release_paths_require_stop_even_when_business_completed() {
    let stores = SqliteStores::memory().unwrap();
    let (lease, job) = start(&stores, 4);
    let stage = permit(&stores, &lease, &job, false);
    let running = stores.native_stages.mark_running(&stage.key, 0).unwrap();
    for kind in [
        FailureKind::Retryable,
        FailureKind::Manual,
        FailureKind::Ambiguous,
    ] {
        assert!(stores
            .queue
            .fail(
                &lease,
                &job.command.request_id,
                job.generation,
                job.revision,
                &JobFailure {
                    kind,
                    code: "FIXTURE".into(),
                    task_id: None,
                    details: None,
                }
            )
            .is_err());
    }
    finish_business(&stores, &job);
    assert!(stores
        .queue
        .complete(
            &lease,
            &job.command.request_id,
            job.generation,
            job.revision,
            b"{}"
        )
        .is_err());
    assert_eq!(
        stores.queue.get(&job.command.request_id).unwrap().unwrap(),
        job
    );
    // Persisted business facts must not let a cancel race release native work.
    assert!(stores
        .queue
        .cancel(&job.command.request_id, job.revision)
        .is_err());
    let stopped = stores
        .native_stages
        .acknowledge_stop(&stage.key, running.revision, &fixture_exit(&stage.key))
        .unwrap();
    assert!(stopped.artifact.is_none());
    assert_eq!(
        stores
            .queue
            .complete(
                &lease,
                &job.command.request_id,
                job.generation,
                job.revision,
                b"{}"
            )
            .unwrap()
            .state,
        TaskLifecycle::Completed
    );
}

#[test]
fn crash_recovery_is_not_stop_evidence_or_retry_authority() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let (lease, job) = start(&stores, 5);
    let stage = permit(&stores, &lease, &job, true);
    let running = stores.native_stages.mark_running(&stage.key, 0).unwrap();
    let saved = stores
        .native_stages
        .persist_artifact(
            &stage.key,
            running.revision,
            &artifact(&stage, b"raw"),
            Some(b"raw"),
        )
        .unwrap();
    assert!(stores.native_stages.recover(&lease).is_err());
    drop(stores);
    let reopened = SqliteStores::open(&path).unwrap();
    let next = worker(&reopened, "two");
    let recovered = reopened.queue.recover(&next).unwrap();
    assert_eq!(recovered[0].state, TaskLifecycle::Interrupted);
    let native = reopened.native_stages.recover(&next).unwrap();
    assert_eq!(native[0].state, NativeStageState::Interrupted);
    assert!(native[0].stop.is_none());
    assert_eq!(native[0].artifact, saved.artifact);
    assert_eq!(
        reopened.native_stages.raw(&stage.key).unwrap(),
        Some(b"raw".to_vec())
    );
    assert!(reopened
        .queue
        .resume(&next, &job.command.request_id, recovered[0].revision)
        .is_err());
    assert!(reopened
        .queue
        .cancel(&job.command.request_id, recovered[0].revision)
        .is_err());
    assert!(reopened
        .native_stages
        .permit(
            &next,
            &job.command.request_id,
            job.generation + 1,
            &request(true),
            "new-session",
            "attempt/two"
        )
        .is_err());
    assert!(reopened
        .native_stages
        .acknowledge_stop(&stage.key, native[0].revision, &fixture_exit(&stage.key))
        .is_err());
    assert_eq!(reopened.native_stages.recover(&next).unwrap(), native);
}

#[test]
fn stopped_no_response_can_retry_without_reusing_output_or_old_callbacks() {
    let stores = SqliteStores::memory().unwrap();
    let (lease, job) = start(&stores, 6);
    let first = permit(&stores, &lease, &job, true);
    let first = stores.native_stages.mark_running(&first.key, 0).unwrap();
    stores
        .native_stages
        .acknowledge_stop(&first.key, first.revision, &fixture_exit(&first.key))
        .unwrap();
    assert!(stores
        .native_stages
        .permit(
            &lease,
            &job.command.request_id,
            job.generation,
            &request(true),
            "new-session",
            &first.output_path
        )
        .is_err());
    let second = stores
        .native_stages
        .permit(
            &lease,
            &job.command.request_id,
            job.generation,
            &request(true),
            "new-session",
            "attempt/two/output",
        )
        .unwrap();
    assert_eq!(second.key.attempt, 2);
    assert!(stores
        .native_stages
        .persist_artifact(
            &first.key,
            first.revision,
            &artifact(&first, b"late"),
            Some(b"late")
        )
        .is_err());
    assert!(stores
        .native_stages
        .mark_running(&first.key, first.revision)
        .is_err());
    assert_eq!(stores.native_stages.get(&second.key).unwrap(), Some(second));
}

#[test]
fn raw_transaction_failure_rolls_back_artifact_and_checksum_tampering_is_rejected() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let (lease, job) = start(&stores, 7);
    let stage = permit(&stores, &lease, &job, true);
    let running = stores.native_stages.mark_running(&stage.key, 0).unwrap();
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute_batch("CREATE TRIGGER inject_native_failure BEFORE UPDATE ON native_stages WHEN NEW.raw IS NOT NULL BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    assert!(stores
        .native_stages
        .persist_artifact(
            &stage.key,
            running.revision,
            &artifact(&stage, b"raw"),
            Some(b"raw")
        )
        .is_err());
    assert_eq!(
        stores.native_stages.get(&stage.key).unwrap(),
        Some(running.clone())
    );
    assert_eq!(stores.native_stages.raw(&stage.key).unwrap(), None);
    connection
        .execute_batch("DROP TRIGGER inject_native_failure")
        .unwrap();
    let mut wrong = artifact(&stage, b"raw");
    wrong.file.path = "outside/output".into();
    assert!(stores
        .native_stages
        .persist_artifact(&stage.key, running.revision, &wrong, Some(b"raw"))
        .is_err());
    assert!(stores
        .native_stages
        .persist_artifact(
            &stage.key,
            running.revision,
            &artifact(&stage, b"raw"),
            Some(b"different")
        )
        .is_err());
    let persisted = stores
        .native_stages
        .persist_artifact(
            &stage.key,
            running.revision,
            &artifact(&stage, b"raw"),
            Some(b"raw"),
        )
        .unwrap();
    assert!(stores
        .native_stages
        .persist_artifact(
            &stage.key,
            persisted.revision,
            &artifact(&stage, b"new"),
            Some(b"new")
        )
        .is_err());
    connection
        .execute(
            "UPDATE native_stages SET raw=?1 WHERE request_id=?2",
            rusqlite::params![b"tampered".as_slice(), job.command.request_id],
        )
        .unwrap();
    assert!(stores.native_stages.raw(&stage.key).is_err());
    assert!(stores.native_stages.get(&stage.key).is_err());
}

#[test]
fn concurrent_conflicting_complete_artifacts_only_commit_one_and_require_matching_stop() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let (lease, job) = start(&stores, 8);
    let stage = permit(&stores, &lease, &job, true);
    let running = stores.native_stages.mark_running(&stage.key, 0).unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let handles = [b"first".as_slice(), b"second".as_slice()].map(|raw| {
        let path = path.clone();
        let stage = stage.clone();
        let barrier = barrier.clone();
        let revision = running.revision;
        let raw = raw.to_vec();
        std::thread::spawn(move || {
            let stores = SqliteStores::open(path).unwrap();
            barrier.wait();
            stores.native_stages.persist_artifact(
                &stage.key,
                revision,
                &artifact(&stage, &raw),
                Some(&raw),
            )
        })
    });
    let results = handles.map(|h| h.join().unwrap());
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    let saved = stores.native_stages.get(&stage.key).unwrap().unwrap();
    assert_eq!(saved.state, NativeStageState::ArtifactPersisted);
    assert!(saved.stop.is_none());
    assert_eq!(
        stores.native_stages.raw(&stage.key).unwrap().unwrap().len() as u64,
        saved.artifact.unwrap().file.byte_len
    );
}

#[test]
fn strict_requests_reject_unknown_fields_hash_changes_and_input_overwrite() {
    let value = serde_json::to_value(request(false)).unwrap();
    let mut changed = value.clone();
    changed["operation"]["stopped"] = true.into();
    assert!(serde_json::from_value::<NativeStageRequest>(changed).is_err());
    let mut changed = value;
    changed["stopped"] = true.into();
    assert!(serde_json::from_value::<NativeStageRequest>(changed).is_err());
    let mut invalid = request(false);
    invalid.request_hash = content_hash(b"wrong");
    assert!(invalid.validate().is_err());
    let mut changed = serde_json::to_value(request(true)).unwrap();
    changed["operation"]["unexpected"] = true.into();
    assert!(serde_json::from_value::<NativeStageRequest>(changed).is_err());
    let mut changed = serde_json::to_value(request(true)).unwrap();
    changed["operation"]["pcm"]["unexpected"] = true.into();
    assert!(serde_json::from_value::<NativeStageRequest>(changed).is_err());
    let stores = SqliteStores::memory().unwrap();
    let (lease, job) = start(&stores, 9);
    assert!(stores
        .native_stages
        .permit(
            &lease,
            &job.command.request_id,
            job.generation,
            &request(false),
            "broker",
            "owned/original.mp3"
        )
        .is_err());
    let stage = permit(&stores, &lease, &job, false);
    let mut changed = serde_json::to_value(&stage).unwrap();
    changed["stop"] = true.into();
    assert!(serde_json::from_value::<NativeStageRecord>(changed).is_err());
    let mut changed = stage.clone();
    changed.key.request_hash = content_hash(b"other");
    assert!(changed.validate().is_err());
    let mut changed = serde_json::to_value(&stage.key).unwrap();
    changed["stopped"] = true.into();
    assert!(serde_json::from_value::<NativeStageKey>(changed).is_err());
}
