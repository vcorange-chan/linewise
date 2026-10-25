use linewise_core::{
    cachekey::content_hash,
    execution::Checkpoint,
    file_command::{CapturedFile, FileInputManifest},
    ports::{IdemBegin, StoreBundle},
    processing_queue::{
        ExclusiveWorkerProof, FailureKind, JobFailure, NewProcessingJob, ProcessingOperation,
        WorkerLease,
    },
    DispatchStep, Stage, TaskLifecycle,
};
use linewise_storage::SqliteStores;
use std::sync::{Arc, Barrier};

fn database() -> std::path::PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/processing-queue-storage");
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
        operation: ProcessingOperation::Subtitle,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "fixture-P1".into(),
        file_envelope: None,
        created_at_ms: 100,
    }
}
// These fixtures exercise repository fencing only; the production bootstrap
// must actually own the OS lock before making this explicit assertion.
fn worker(stores: &StoreBundle, name: &str) -> WorkerLease {
    stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            name.into(),
        ))
        .unwrap()
}
fn finish_business(stores: &StoreBundle, job: &NewProcessingJob, result: &[u8]) {
    assert_eq!(
        stores
            .idempotency
            .begin_processing(
                &job.request_id,
                "business",
                &job.service_identity,
                job.file_envelope.as_deref(),
                100
            )
            .unwrap(),
        IdemBegin::Fresh
    );
    stores
        .idempotency
        .finish(&job.request_id, "business", result)
        .unwrap();
}
fn failure(kind: FailureKind) -> JobFailure {
    JobFailure {
        kind,
        code: "FIXTURE-ERROR".into(),
        task_id: Some("unchanged-provider-task".into()),
        details: None,
    }
}

#[test]
fn action_metadata_is_fifo_and_transition_based_not_error_code_or_payload() {
    use linewise_core::processing_queue::ProcessingAction as A;
    for kind in [
        FailureKind::Ambiguous,
        FailureKind::Manual,
        FailureKind::Retryable,
    ] {
        let path = database();
        let stores = SqliteStores::open(&path).unwrap();
        let lease = worker(&stores, "one");
        let first = command(100);
        let second = command(101);
        stores.queue.enqueue(&first, None).unwrap();
        stores.queue.enqueue(&second, None).unwrap();
        assert_eq!(
            stores
                .queue
                .actions(&first.request_id)
                .unwrap()
                .unwrap()
                .allowed_actions,
            vec![A::Cancel, A::Rename]
        );
        assert!(stores.queue.actions("missing").unwrap().is_none());
        let active = stores.queue.claim_next(&lease).unwrap().unwrap();
        let paused = stores
            .queue
            .fail(
                &lease,
                &first.request_id,
                active.generation,
                active.revision,
                &failure(kind),
            )
            .unwrap();
        let actions = stores.queue.actions(&first.request_id).unwrap().unwrap();
        assert_eq!(actions.revision, paused.revision);
        assert_eq!(
            actions.allowed_actions,
            vec![A::Cancel, A::Resume, A::Rename]
        );
        let sql = rusqlite::Connection::open(&path).unwrap();
        // Only metadata is read: a corrupted command cannot be executed/get,
        // but UI capabilities remain cheap and do not parse/echo its bytes.
        sql.execute(
            "UPDATE processing_jobs SET command=?1 WHERE request_id=?2",
            rusqlite::params![b"not-a-command".as_slice(), first.request_id],
        )
        .unwrap();
        assert!(stores.queue.get(&first.request_id).is_err());
        assert_eq!(
            stores.queue.actions(&first.request_id).unwrap().unwrap(),
            actions
        );
        let overview = stores.queue.overview().unwrap();
        assert_eq!(
            overview.jobs[0].allowed_actions,
            vec![A::Cancel, A::Resume, A::Rename]
        );
        assert_eq!(overview.jobs[1].allowed_actions, vec![A::Cancel, A::Rename]);
        assert_eq!(overview.jobs[0].failure.as_ref().unwrap().kind, kind);
        // Even a paused non-head job can only be cancelled, never resumed.
        sql.execute(
            "UPDATE processing_jobs SET state='interrupted' WHERE request_id=?1",
            [&second.request_id],
        )
        .unwrap();
        assert_eq!(
            stores
                .queue
                .actions(&second.request_id)
                .unwrap()
                .unwrap()
                .allowed_actions,
            vec![A::Cancel, A::Rename]
        );
    }
}

#[test]
fn native_unknown_removes_release_actions_but_active_cancel_intent_is_available() {
    use linewise_core::{
        native_stage::{NativeFileRef, NativeStageOperation, NativeStageRequest},
        processing_queue::ProcessingAction as A,
    };
    let stores = SqliteStores::memory().unwrap();
    let lease = worker(&stores, "one");
    let command = command(102);
    stores.queue.enqueue(&command, None).unwrap();
    let active = stores.queue.claim_next(&lease).unwrap().unwrap();
    let request = NativeStageRequest::new(
        content_hash(b"decode"),
        NativeStageOperation::Decode {
            source: NativeFileRef {
                path: "owned/source".into(),
                sha256: content_hash(b"source"),
                byte_len: 6,
            },
        },
    )
    .unwrap();
    stores
        .native_stages
        .permit(
            &lease,
            &command.request_id,
            active.generation,
            &request,
            "broker",
            "attempt/output",
        )
        .unwrap();
    assert_eq!(
        stores
            .queue
            .actions(&command.request_id)
            .unwrap()
            .unwrap()
            .allowed_actions,
        vec![A::Cancel, A::Rename]
    );
    finish_business(&stores, &command, b"{}");
    assert!(
        stores
            .queue
            .actions(&command.request_id)
            .unwrap()
            .unwrap()
            .allowed_actions
            .as_slice()
            == [A::Rename]
    );
    let next = worker(&stores, "two");
    let interrupted = stores.queue.recover(&next).unwrap();
    stores.native_stages.recover(&next).unwrap();
    assert_eq!(interrupted[0].state, TaskLifecycle::Interrupted);
    assert!(
        stores
            .queue
            .actions(&command.request_id)
            .unwrap()
            .unwrap()
            .allowed_actions
            .as_slice()
            == [A::Rename]
    );
    assert!(
        stores.queue.overview().unwrap().jobs[0]
            .allowed_actions
            .as_slice()
            == [A::Rename]
    );
    assert!(stores
        .queue
        .cancel(&command.request_id, interrupted[0].revision)
        .is_err());
    assert!(stores
        .queue
        .resume(&next, &command.request_id, interrupted[0].revision)
        .is_err());
}

#[test]
fn accepted_cancel_after_reopen_can_finish_without_resume_but_unknown_native_still_blocks() {
    use linewise_core::{
        native_stage::{NativeFileRef, NativeStageOperation, NativeStageRequest},
        processing_queue::ProcessingAction as A,
    };
    for native_busy in [false, true] {
        let path = database();
        let stores = SqliteStores::open(&path).unwrap();
        let first = command(103);
        let second = command(104);
        stores.queue.enqueue(&first, None).unwrap();
        stores.queue.enqueue(&second, None).unwrap();
        let old_worker = worker(&stores, "old-cancelling");
        let active = stores.queue.claim_next(&old_worker).unwrap().unwrap();
        if native_busy {
            let request = NativeStageRequest::new(
                content_hash(b"cancel-recovery-decode"),
                NativeStageOperation::Decode {
                    source: NativeFileRef {
                        path: "owned/source".into(),
                        sha256: content_hash(b"source"),
                        byte_len: 6,
                    },
                },
            )
            .unwrap();
            stores
                .native_stages
                .permit(
                    &old_worker,
                    &first.request_id,
                    active.generation,
                    &request,
                    "broker",
                    "cancel-recovery/output",
                )
                .unwrap();
        }
        let cancelling = stores
            .queue
            .cancel(&first.request_id, active.revision)
            .unwrap();
        assert_eq!(cancelling.state, TaskLifecycle::Cancelling);
        assert!(cancelling.cancel_requested);
        assert!(stores.queue.claim_next(&old_worker).unwrap().is_none());
        drop(stores);

        let reopened = SqliteStores::open(&path).unwrap();
        let current_worker = worker(&reopened, "new-cancelling");
        let interrupted = reopened
            .queue
            .recover(&current_worker)
            .unwrap()
            .pop()
            .unwrap();
        reopened.native_stages.recover(&current_worker).unwrap();
        assert_eq!(interrupted.state, TaskLifecycle::Interrupted);
        assert!(interrupted.cancel_requested);
        assert_eq!(interrupted.command, first);
        assert_eq!(interrupted.generation, active.generation);
        // Startup does not silently finish intent or advance the next job.
        assert!(reopened
            .queue
            .claim_next(&current_worker)
            .unwrap()
            .is_none());
        let actions = reopened.queue.actions(&first.request_id).unwrap().unwrap();
        let overview = reopened.queue.overview().unwrap();
        assert_eq!(overview.jobs[0].allowed_actions, actions.allowed_actions);
        if native_busy {
            assert_eq!(actions.allowed_actions, vec![A::Rename]);
            assert!(reopened
                .queue
                .cancel(&first.request_id, interrupted.revision)
                .is_err());
            assert!(reopened
                .queue
                .claim_next(&current_worker)
                .unwrap()
                .is_none());
            assert_eq!(
                reopened.queue.get(&first.request_id).unwrap().unwrap(),
                interrupted
            );
        } else {
            assert_eq!(
                actions.allowed_actions,
                vec![A::Cancel, A::Resume, A::Rename]
            );
            assert!(reopened
                .queue
                .cancel(&first.request_id, cancelling.revision)
                .is_err());
            let cancelled = reopened
                .queue
                .cancel(&first.request_id, interrupted.revision)
                .unwrap();
            assert_eq!(cancelled.state, TaskLifecycle::Cancelled);
            assert!(cancelled.cancel_requested);
            assert_eq!(cancelled.command, first);
            assert_eq!(cancelled.generation, active.generation);
            assert_eq!(
                reopened.queue.cancel(&first.request_id, 0).unwrap(),
                cancelled
            );
            let next = reopened.queue.claim_next(&current_worker).unwrap().unwrap();
            assert_eq!(next.command, second);
            assert_eq!(next.state, TaskLifecycle::Active);
        }
    }
}

#[test]
fn stable_fifo_single_active_depth_capacity_and_completed_replay() {
    let stores = SqliteStores::memory().unwrap();
    let lease = worker(&stores, "one");
    let a = command(1);
    let b = command(2);
    let c = command(3);
    let first = stores.queue.enqueue(&a, Some(1)).unwrap();
    let active = stores.queue.claim_next(&lease).unwrap().unwrap();
    let second = stores.queue.enqueue(&b, Some(1)).unwrap();
    assert!(first.enqueue_seq < second.enqueue_seq);
    assert_eq!(stores.queue.snapshot().unwrap().queue_depth, 1);
    assert!(stores.queue.enqueue(&c, Some(1)).is_err());
    assert_eq!(stores.queue.enqueue(&b, Some(0)).unwrap(), second);
    assert!(stores.queue.claim_next(&lease).unwrap().is_none());
    assert!(stores
        .queue
        .complete(
            &lease,
            &a.request_id,
            active.generation,
            active.revision,
            b"unproven"
        )
        .is_err());
    finish_business(&stores, &a, b"real-business-result");
    let completed = stores
        .queue
        .complete(
            &lease,
            &a.request_id,
            active.generation,
            active.revision,
            b"real-business-result",
        )
        .unwrap();
    assert_eq!(completed.state, TaskLifecycle::Completed);
    assert_eq!(
        stores
            .queue
            .complete(
                &lease,
                &a.request_id,
                active.generation,
                active.revision,
                b"real-business-result"
            )
            .unwrap(),
        completed
    );
    assert!(stores
        .queue
        .complete(
            &lease,
            &a.request_id,
            active.generation,
            completed.revision,
            b"replacement"
        )
        .is_err());
    assert_eq!(stores.queue.enqueue(&a, None).unwrap(), completed);
    assert_eq!(stores.queue.cancel(&a.request_id, 0).unwrap(), completed);
    assert_eq!(stores.queue.claim_next(&lease).unwrap().unwrap().command, b);
}

#[test]
fn queued_cancel_is_durable_and_does_not_create_dispatch_evidence() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let a = command(1);
    let queued = stores.queue.enqueue(&a, None).unwrap();
    let cancelled = stores.queue.cancel(&a.request_id, queued.revision).unwrap();
    assert_eq!(cancelled.state, TaskLifecycle::Cancelled);
    assert_eq!(
        stores.queue.cancel(&a.request_id, queued.revision).unwrap(),
        cancelled
    );
    assert_eq!(stores.queue.snapshot().unwrap().queue_depth, 0);
    let sql = rusqlite::Connection::open(&path).unwrap();
    for table in [
        "tasks",
        "checkpoints",
        "processing_commands",
        "task_dispatch",
    ] {
        let count: u64 = sql
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }
    drop(stores);
    let reopened = SqliteStores::open(path).unwrap();
    assert_eq!(reopened.queue.enqueue(&a, None).unwrap(), cancelled);
    let lease = worker(&reopened, "restart");
    assert!(reopened.queue.claim_next(&lease).unwrap().is_none());
}

#[test]
fn identity_and_payload_cannot_change_before_or_after_terminal_completion() {
    let stores = SqliteStores::memory().unwrap();
    let a = command(1);
    let queued = stores.queue.enqueue(&a, None).unwrap();
    for mutation in 0..4 {
        let mut changed = a.clone();
        match mutation {
            0 => changed.service_identity = "P2".into(),
            1 => {
                changed.payload = b"{}".to_vec();
                changed.payload_hash = content_hash(&changed.payload);
            }
            2 => changed.operation = ProcessingOperation::Prepare,
            _ => changed.created_at_ms += 1,
        }
        assert!(stores.queue.enqueue(&changed, None).is_err());
    }
    stores.queue.cancel(&a.request_id, queued.revision).unwrap();
    let mut changed = a;
    changed.service_identity = "P2".into();
    assert!(stores.queue.enqueue(&changed, None).is_err());
}

#[test]
fn paused_head_blocks_fifo_and_resume_requires_cas_and_new_generation() {
    for kind in [
        FailureKind::Ambiguous,
        FailureKind::Retryable,
        FailureKind::Manual,
    ] {
        let stores = SqliteStores::memory().unwrap();
        let lease = worker(&stores, "one");
        let a = command(1);
        let b = command(2);
        stores.queue.enqueue(&a, None).unwrap();
        stores.queue.enqueue(&b, None).unwrap();
        let active = stores.queue.claim_next(&lease).unwrap().unwrap();
        let paused = stores
            .queue
            .fail(
                &lease,
                &a.request_id,
                active.generation,
                active.revision,
                &failure(kind),
            )
            .unwrap();
        assert_eq!(
            paused.state,
            match kind {
                FailureKind::Retryable => TaskLifecycle::AwaitingRetry,
                FailureKind::Manual | FailureKind::Ambiguous => TaskLifecycle::NeedsManual,
            }
        );
        assert_eq!(paused.failure.as_ref(), Some(&failure(kind)));
        assert!(stores.queue.claim_next(&lease).unwrap().is_none());
        assert!(stores.queue.resume(&lease, &b.request_id, 0).is_err());
        assert!(stores
            .queue
            .resume(&lease, &a.request_id, active.revision)
            .is_err());
        let resumed = stores
            .queue
            .resume(&lease, &a.request_id, paused.revision)
            .unwrap();
        assert!(resumed.generation > active.generation);
        assert!(stores
            .queue
            .progress(
                &lease,
                &a.request_id,
                active.generation,
                resumed.revision,
                Stage::Segment
            )
            .is_err());
        let progressed = stores
            .queue
            .progress(
                &lease,
                &a.request_id,
                resumed.generation,
                resumed.revision,
                Stage::Segment,
            )
            .unwrap();
        assert!(stores
            .queue
            .progress(
                &lease,
                &a.request_id,
                resumed.generation,
                progressed.revision,
                Stage::Asr
            )
            .is_err());
        let cancelled = stores
            .queue
            .cancel(&a.request_id, progressed.revision)
            .unwrap();
        assert_eq!(cancelled.state, TaskLifecycle::Cancelling);
        assert!(stores.queue.claim_next(&lease).unwrap().is_none());
        stores
            .queue
            .settle_cancel(
                &lease,
                &a.request_id,
                resumed.generation,
                cancelled.revision,
            )
            .unwrap();
        assert_eq!(stores.queue.claim_next(&lease).unwrap().unwrap().command, b);
    }
}

#[test]
fn crash_recovery_fences_old_worker_preserves_cancel_and_never_modifies_unknown_dispatch() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let a = command(1);
    stores.queue.enqueue(&a, None).unwrap();
    let old = worker(&stores, "old");
    let active = stores.queue.claim_next(&old).unwrap().unwrap();
    let mut cp = Checkpoint {
        task_id: "original-task".into(),
        request_hash: content_hash(b"original-request"),
        step: DispatchStep::Dispatched,
        response_hash: None,
    };
    stores.checkpoints.save(&cp).unwrap();
    cp.step = DispatchStep::Sent;
    stores.checkpoints.save(&cp).unwrap();
    let original_trace = stores.checkpoints.trace("original-task").unwrap();
    let cancelling = stores.queue.cancel(&a.request_id, active.revision).unwrap();
    drop(stores);
    let stores = SqliteStores::open(&path).unwrap();
    let new = worker(&stores, "new");
    assert!(new.term > old.term);
    assert!(stores
        .queue
        .settle_cancel(&old, &a.request_id, active.generation, cancelling.revision)
        .is_err());
    let recovered = stores.queue.recover(&new).unwrap();
    assert_eq!(recovered.len(), 1);
    assert!(recovered[0].cancel_requested);
    assert_eq!(recovered[0].state, TaskLifecycle::Interrupted);
    assert!(stores.queue.claim_next(&new).unwrap().is_none());
    let resumed = stores
        .queue
        .resume(&new, &a.request_id, recovered[0].revision)
        .unwrap();
    assert_eq!(resumed.state, TaskLifecycle::Cancelling);
    assert!(stores
        .queue
        .progress(
            &new,
            &a.request_id,
            resumed.generation,
            resumed.revision,
            Stage::Segment
        )
        .is_err());
    stores
        .queue
        .settle_cancel(&new, &a.request_id, resumed.generation, resumed.revision)
        .unwrap();
    assert_eq!(
        stores.checkpoints.trace("original-task").unwrap(),
        original_trace
    );
    assert!(stores
        .checkpoints
        .raw_response("original-task")
        .unwrap()
        .is_none());
}

#[test]
fn interrupted_work_restores_original_command_but_current_live_term_cannot_be_recovered() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let a = command(1);
    stores.queue.enqueue(&a, None).unwrap();
    let first = worker(&stores, "first");
    let active = stores.queue.claim_next(&first).unwrap().unwrap();
    assert!(stores.queue.recover(&first).is_err());
    let second = worker(&stores, "second");
    let interrupted = stores.queue.recover(&second).unwrap().pop().unwrap();
    let restored = stores
        .queue
        .resume(&second, &a.request_id, interrupted.revision)
        .unwrap();
    assert_eq!(restored.state, TaskLifecycle::Restoring);
    assert_eq!(restored.command, a);
    assert!(restored.generation > active.generation);
    assert_eq!(
        stores
            .queue
            .snapshot()
            .unwrap()
            .jobs
            .iter()
            .filter(|j| matches!(
                j.state,
                TaskLifecycle::Active | TaskLifecycle::Cancelling | TaskLifecycle::Restoring
            ))
            .count(),
        1
    );
}

#[test]
fn two_connections_racing_claim_have_exactly_one_active_job() {
    let path = database();
    let a = Arc::new(SqliteStores::open(&path).unwrap());
    let b = Arc::new(SqliteStores::open(&path).unwrap());
    a.queue.enqueue(&command(1), None).unwrap();
    a.queue.enqueue(&command(2), None).unwrap();
    let lease = worker(&a, "shared-worker");
    let barrier = Arc::new(Barrier::new(2));
    let handles = [a.clone(), b]
        .into_iter()
        .map(|stores| {
            let barrier = barrier.clone();
            let lease = lease.clone();
            std::thread::spawn(move || {
                barrier.wait();
                stores.queue.claim_next(&lease).unwrap()
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(
        handles
            .into_iter()
            .filter_map(|h| h.join().unwrap())
            .count(),
        1
    );
    let snapshot = a.queue.snapshot().unwrap();
    assert_eq!(snapshot.queue_depth, 1);
    assert_eq!(
        snapshot
            .jobs
            .iter()
            .filter(|j| j.state == TaskLifecycle::Active)
            .count(),
        1
    );
}

#[test]
fn direct_sql_cannot_create_two_execution_slots_and_enqueue_failure_rolls_back() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let lease = worker(&stores, "one");
    stores.queue.enqueue(&command(1), None).unwrap();
    stores.queue.claim_next(&lease).unwrap();
    stores.queue.enqueue(&command(2), None).unwrap();
    let sql = rusqlite::Connection::open(&path).unwrap();
    assert!(sql.execute("UPDATE processing_jobs SET state='active',owner_id='forged',owner_term=1 WHERE request_id=?1",[command(2).request_id]).is_err());
    sql.execute_batch("CREATE TRIGGER fail_queue_insert BEFORE INSERT ON processing_jobs BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    assert!(stores.queue.enqueue(&command(3), None).is_err());
    assert!(stores.queue.get(&command(3).request_id).unwrap().is_none());
}

#[test]
fn sealed_file_envelope_is_verified_and_never_replaced_by_queue_metadata() {
    let stores = SqliteStores::memory().unwrap();
    let mut a = command(1);
    let envelope = content_hash(b"file-envelope");
    a.file_envelope = Some(envelope.clone());
    assert!(stores.queue.enqueue(&a, None).is_err());
    stores
        .idempotency
        .begin_file_command(&a.request_id, &envelope, 100)
        .unwrap();
    let mut manifest = FileInputManifest::default();
    manifest.inputs.insert(
        "source".into(),
        Some(CapturedFile {
            path: "owned/source".into(),
            sha256: content_hash(b"source"),
            size: 6,
        }),
    );
    stores
        .idempotency
        .save_file_inputs(&a.request_id, &envelope, None, &manifest)
        .unwrap();
    assert!(stores.queue.enqueue(&a, None).is_err());
    let mut sealed = manifest.clone();
    sealed.sealed = true;
    stores
        .idempotency
        .save_file_inputs(&a.request_id, &envelope, Some(&manifest), &sealed)
        .unwrap();
    let mut missing = a.clone();
    missing.file_envelope = None;
    assert!(stores.queue.enqueue(&missing, None).is_err());
    assert_eq!(stores.queue.enqueue(&a, None).unwrap().command, a);
    // Admission cannot substitute for the existing envelope/business protocol.
    assert!(stores
        .idempotency
        .begin_processing(&a.request_id, "fp", &a.service_identity, None, 100)
        .is_err());
}

#[test]
fn old_pending_service_guard_and_legacy_unknown_are_not_rebound_by_enqueue() {
    let stores = SqliteStores::memory().unwrap();
    let a = command(1);
    stores
        .idempotency
        .begin_processing(&a.request_id, "business", "P1", None, 100)
        .unwrap();
    assert!(stores.queue.enqueue(&a, None).is_err());
    let legacy = command(2);
    stores
        .idempotency
        .begin(&legacy.request_id, "old-fp", 100)
        .unwrap();
    stores.queue.enqueue(&legacy, None).unwrap();
    assert!(stores
        .idempotency
        .begin_processing(
            &legacy.request_id,
            "old-fp",
            &legacy.service_identity,
            None,
            100
        )
        .is_err());
}

#[test]
fn committed_business_result_survives_queue_completion_crash_window_and_cannot_be_forged() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let a = command(1);
    let worker = worker(&stores, "one");
    stores.queue.enqueue(&a, None).unwrap();
    let active = stores.queue.claim_next(&worker).unwrap().unwrap();
    finish_business(&stores, &a, b"result");
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch("CREATE TRIGGER fail_queue_complete BEFORE UPDATE OF result ON processing_jobs BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    assert!(stores
        .queue
        .complete(
            &worker,
            &a.request_id,
            active.generation,
            active.revision,
            b"result"
        )
        .is_err());
    assert_eq!(stores.queue.get(&a.request_id).unwrap().unwrap(), active);
    assert_eq!(
        stores
            .idempotency
            .begin_processing(&a.request_id, "business", &a.service_identity, None, 100)
            .unwrap(),
        IdemBegin::Replayed(b"result".to_vec())
    );
    sql.execute_batch("DROP TRIGGER fail_queue_complete")
        .unwrap();
    assert!(stores
        .queue
        .complete(
            &worker,
            &a.request_id,
            active.generation,
            active.revision,
            b"forged"
        )
        .is_err());
    stores
        .queue
        .complete(
            &worker,
            &a.request_id,
            active.generation,
            active.revision,
            b"result",
        )
        .unwrap();
}

#[test]
fn corrupt_payload_hash_and_non_secret_failure_code_are_rejected() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let mut a = command(1);
    a.payload.push(b' ');
    assert!(stores.queue.enqueue(&a, None).is_err());
    a.payload_hash = content_hash(&a.payload);
    stores.queue.enqueue(&a, None).unwrap();
    let lease = worker(&stores, "one");
    let active = stores.queue.claim_next(&lease).unwrap().unwrap();
    let mut unsafe_error = failure(FailureKind::Manual);
    unsafe_error.code = "raw provider exception secret text".into();
    assert!(stores
        .queue
        .fail(
            &lease,
            &a.request_id,
            active.generation,
            active.revision,
            &unsafe_error
        )
        .is_err());
    a.payload_hash = content_hash(b"different");
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute(
        "UPDATE processing_jobs SET command=?1",
        [serde_json::to_vec(&a).unwrap()],
    )
    .unwrap();
    assert!(stores.queue.snapshot().is_err());
}

#[test]
fn committed_business_wins_a_later_cancel_and_legacy_completion_never_acquires_context() {
    for legacy in [false, true] {
        let path = database();
        let stores = SqliteStores::open(&path).unwrap();
        let job = command(1);
        let lease = worker(&stores, "one");
        stores.queue.enqueue(&job, None).unwrap();
        let active = stores.queue.claim_next(&lease).unwrap().unwrap();
        if legacy {
            stores
                .idempotency
                .begin(&job.request_id, "business", 100)
                .unwrap();
            stores
                .idempotency
                .finish(&job.request_id, "business", b"done")
                .unwrap();
            assert_eq!(
                stores
                    .idempotency
                    .begin_processing(
                        &job.request_id,
                        "business",
                        &job.service_identity,
                        None,
                        100
                    )
                    .unwrap(),
                IdemBegin::Replayed(b"done".to_vec())
            );
        } else {
            finish_business(&stores, &job, b"done");
        }
        let completed = stores
            .queue
            .cancel(&job.request_id, active.revision)
            .unwrap();
        assert_eq!(completed.state, TaskLifecycle::Completed);
        assert!(completed.cancel_requested);
        assert_eq!(completed.result.as_deref(), Some(b"done".as_slice()));
        assert_eq!(
            stores
                .queue
                .cancel(&job.request_id, active.revision)
                .unwrap(),
            completed
        );
        if legacy {
            let sql = rusqlite::Connection::open(&path).unwrap();
            let context: Option<String> = sql
                .query_row(
                    "SELECT context_hash FROM processing_commands WHERE request_id=?1",
                    [&job.request_id],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(context.is_none());
        }
    }
}

#[test]
fn completion_committing_after_cancel_intent_wins_all_reconciliation_paths() {
    for path in 0..3 {
        let stores = SqliteStores::memory().unwrap();
        let job = command(1);
        let lease = worker(&stores, "one");
        stores.queue.enqueue(&job, None).unwrap();
        let active = stores.queue.claim_next(&lease).unwrap().unwrap();
        let cancelling = stores
            .queue
            .cancel(&job.request_id, active.revision)
            .unwrap();
        assert_eq!(cancelling.state, TaskLifecycle::Cancelling);
        finish_business(&stores, &job, b"done");
        let completed = match path {
            0 => stores
                .queue
                .complete(
                    &lease,
                    &job.request_id,
                    active.generation,
                    cancelling.revision,
                    b"done",
                )
                .unwrap(),
            1 => stores
                .queue
                .cancel(&job.request_id, active.revision)
                .unwrap(),
            _ => stores
                .queue
                .settle_cancel(
                    &lease,
                    &job.request_id,
                    active.generation,
                    cancelling.revision,
                )
                .unwrap(),
        };
        assert_eq!(completed.state, TaskLifecycle::Completed);
        assert!(completed.cancel_requested);
        assert_eq!(completed.result.as_deref(), Some(b"done".as_slice()));
    }
}

#[test]
fn a_different_services_business_result_cannot_complete_the_queue_job() {
    let stores = SqliteStores::memory().unwrap();
    let job = command(1);
    let lease = worker(&stores, "one");
    stores.queue.enqueue(&job, None).unwrap();
    let active = stores.queue.claim_next(&lease).unwrap().unwrap();
    stores
        .idempotency
        .begin_processing(&job.request_id, "business", "other-service", None, 100)
        .unwrap();
    stores
        .idempotency
        .finish(&job.request_id, "business", b"done")
        .unwrap();
    assert!(stores
        .queue
        .complete(
            &lease,
            &job.request_id,
            active.generation,
            active.revision,
            b"done"
        )
        .is_err());
    assert!(stores
        .queue
        .cancel(&job.request_id, active.revision)
        .is_err());
    assert_eq!(stores.queue.get(&job.request_id).unwrap().unwrap(), active);
}

#[test]
fn worker_lock_path_is_bound_to_canonical_database_not_a_caller_supplied_alias() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let alias = path
        .parent()
        .unwrap()
        .join(".")
        .join(path.file_name().unwrap());
    let aliased = SqliteStores::open(alias).unwrap();
    let lock = stores.queue.worker_lock_path().unwrap();
    assert_eq!(lock, aliased.queue.worker_lock_path().unwrap());
    assert!(lock.is_absolute());
    assert!(!lock.exists());
    let different = SqliteStores::open(database()).unwrap();
    assert_ne!(lock, different.queue.worker_lock_path().unwrap());
}

#[test]
fn display_rename_does_not_change_worker_cas_or_frozen_command() {
    let stores = SqliteStores::memory().unwrap();
    let lease = worker(&stores, "metadata");
    let command = command(900);
    stores
        .queue
        .enqueue_named(&command, None, Some("原名.mp4"), None)
        .unwrap();
    let active = stores.queue.claim_next(&lease).unwrap().unwrap();
    assert!(stores
        .queue
        .hide(&command.request_id, active.revision)
        .is_err());
    let renamed = stores
        .queue
        .rename(&command.request_id, "  听力第一课 🎧  ")
        .unwrap();
    assert_eq!(renamed.display_name, "听力第一课 🎧");
    assert_eq!(
        stores.queue.get(&command.request_id).unwrap().unwrap(),
        active
    );
    let progressed = stores
        .queue
        .progress(
            &lease,
            &command.request_id,
            active.generation,
            active.revision,
            Stage::Segment,
        )
        .unwrap();
    assert_eq!(progressed.command, command);
    assert_eq!(progressed.revision, active.revision + 1);
    // Admission replay cannot overwrite a user edit, even with a new UI label.
    assert_eq!(
        stores
            .queue
            .enqueue_named(&command, None, Some("另一个名字.mp3"), None)
            .unwrap(),
        progressed
    );
    assert_eq!(
        stores.queue.display(&command.request_id).unwrap().unwrap(),
        renamed
    );
    for invalid in [" ".to_owned(), "a\0b".to_owned(), "x".repeat(256)] {
        assert!(stores.queue.rename(&command.request_id, &invalid).is_err());
    }
    assert_eq!(
        stores.queue.display(&command.request_id).unwrap().unwrap(),
        renamed
    );
}

#[test]
fn hidden_completed_job_keeps_business_receipt_course_and_original_uuid_after_restart() {
    use linewise_core::execution::{ReadingDraft, ReadingReason};
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let lease = worker(&stores, "metadata");
    let command = command(901);
    stores
        .queue
        .enqueue_named(&command, None, Some("第一课.mp3"), None)
        .unwrap();
    let active = stores.queue.claim_next(&lease).unwrap().unwrap();
    let draft = ReadingDraft {
        material_id: content_hash(b"reading"),
        source_hash: content_hash(b"source"),
        processing_fingerprint: content_hash(b"process"),
        language: "en".into(),
        raw_text: "Evidence remains.".into(),
        sentences: vec!["Evidence remains.".into()],
        reason: ReadingReason::MissingAudio,
    };
    stores.materials.put_reading(&draft).unwrap();
    let result = serde_json::to_vec(
        &serde_json::json!({"material_id":draft.material_id,"sentence_count":1}),
    )
    .unwrap();
    finish_business(&stores, &command, &result);
    let mut raw_checkpoint = Checkpoint {
        task_id: "retained-original".into(),
        request_hash: content_hash(b"original-request"),
        step: DispatchStep::Dispatched,
        response_hash: None,
    };
    stores.checkpoints.save(&raw_checkpoint).unwrap();
    raw_checkpoint.step = DispatchStep::Sent;
    stores.checkpoints.save(&raw_checkpoint).unwrap();
    raw_checkpoint.step = DispatchStep::ResponsePersisted;
    raw_checkpoint.response_hash = Some(content_hash(b"retained-response"));
    stores
        .checkpoints
        .save_response(&raw_checkpoint, b"retained-response")
        .unwrap();
    let completed = stores
        .queue
        .complete(
            &lease,
            &command.request_id,
            active.generation,
            active.revision,
            &result,
        )
        .unwrap();
    assert_eq!(
        stores
            .materials
            .display_name(&draft.material_id)
            .unwrap()
            .as_deref(),
        Some("第一课.mp3")
    );
    stores
        .materials
        .rename_course(&draft.material_id, "课程改名")
        .unwrap();
    assert_eq!(
        stores.queue.overview().unwrap().jobs[0].display_name,
        "第一课.mp3"
    );
    stores
        .queue
        .rename(&command.request_id, "任务改名")
        .unwrap();
    assert_eq!(
        stores
            .materials
            .display_name(&draft.material_id)
            .unwrap()
            .as_deref(),
        Some("任务改名")
    );
    let mut prepare = self::command(990);
    prepare.operation = ProcessingOperation::Prepare;
    let prepared = stores
        .queue
        .enqueue_named(&prepare, None, None, Some(&draft.material_id))
        .unwrap();
    assert_eq!(
        stores
            .queue
            .display(&prepare.request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "任务改名"
    );
    let dismissed = stores
        .queue
        .cancel(&prepare.request_id, prepared.revision)
        .unwrap();
    stores
        .queue
        .hide(&prepare.request_id, dismissed.revision)
        .unwrap();
    assert!(stores
        .queue
        .hide(&command.request_id, completed.revision + 1)
        .is_err());
    stores
        .queue
        .hide(&command.request_id, completed.revision)
        .unwrap();
    // Repeating an already successful hide is harmless, without restoring it.
    stores
        .queue
        .hide(&command.request_id, completed.revision + 1)
        .unwrap();
    let next = self::command(902);
    stores.queue.enqueue(&next, None).unwrap();
    assert_eq!(
        stores.queue.claim_next(&lease).unwrap().unwrap().command,
        next
    );
    drop(stores);
    let reopened = SqliteStores::open(&path).unwrap();
    assert_eq!(
        reopened
            .queue
            .enqueue_named(&command, None, Some("不能复显.mp4"), None)
            .unwrap(),
        completed
    );
    assert!(
        reopened
            .queue
            .display(&command.request_id)
            .unwrap()
            .unwrap()
            .hidden
    );
    assert!(!reopened
        .queue
        .overview()
        .unwrap()
        .jobs
        .iter()
        .any(|j| j.request_id == command.request_id));
    assert_eq!(
        reopened
            .queue
            .get(&command.request_id)
            .unwrap()
            .unwrap()
            .result,
        Some(result)
    );
    assert_eq!(
        reopened
            .checkpoints
            .raw_response("retained-original")
            .unwrap(),
        Some(b"retained-response".to_vec())
    );
    assert_eq!(
        reopened.materials.get_reading(&draft.material_id).unwrap(),
        Some(draft.clone())
    );
    assert_eq!(
        reopened
            .materials
            .display_name(&draft.material_id)
            .unwrap()
            .as_deref(),
        Some("任务改名")
    );
}

#[test]
fn dismissal_never_hides_an_unfinished_fifo_head_or_a_live_native_domain() {
    use linewise_core::processing_queue::ProcessingAction as A;
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let lease = worker(&stores, "metadata");
    let first = command(903);
    let second = command(904);
    stores.queue.enqueue(&first, None).unwrap();
    stores.queue.enqueue(&second, None).unwrap();
    let active = stores.queue.claim_next(&lease).unwrap().unwrap();
    let cancelling = stores
        .queue
        .cancel(&first.request_id, active.revision)
        .unwrap();
    assert!(stores
        .queue
        .hide(&first.request_id, cancelling.revision)
        .is_err());
    let next_worker = worker(&stores, "recovered");
    let interrupted = stores.queue.recover(&next_worker).unwrap().pop().unwrap();
    assert!(stores
        .queue
        .hide(&first.request_id, interrupted.revision)
        .is_err());
    assert!(stores.queue.claim_next(&next_worker).unwrap().is_none());
    assert_eq!(stores.queue.overview().unwrap().jobs.len(), 2);
    let cancelled = stores
        .queue
        .cancel(&first.request_id, interrupted.revision)
        .unwrap();
    let sql = rusqlite::Connection::open(&path).unwrap();
    // Simulate a retained native-domain fact on a terminal row; hide must
    // check its own stage evidence even if a stale terminal label was present.
    sql.execute("INSERT INTO native_stages(request_id,stage_id,attempt,generation,owner_id,owner_term,state,revision,record,record_hash,output_path) VALUES(?1,'fixture',1,1,'metadata',1,'interrupted',0,x'7b7d','fixture','fixture-output')",[&first.request_id]).unwrap();
    assert!(!stores
        .queue
        .actions(&first.request_id)
        .unwrap()
        .unwrap()
        .allowed_actions
        .contains(&A::Delete));
    assert!(stores
        .queue
        .hide(&first.request_id, cancelled.revision)
        .is_err());
    sql.execute(
        "UPDATE native_stages SET state='stopped' WHERE request_id=?1",
        [&first.request_id],
    )
    .unwrap();
    stores
        .queue
        .hide(&first.request_id, cancelled.revision)
        .unwrap();
    assert_eq!(
        stores
            .queue
            .claim_next(&next_worker)
            .unwrap()
            .unwrap()
            .command,
        second
    );
}

#[test]
fn schema18_upgrade_preserves_job_and_receipt_and_initializes_display_only_metadata() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let original = command(905);
    stores.queue.enqueue(&original, None).unwrap();
    let cancelled = stores.queue.cancel(&original.request_id, 0).unwrap();
    drop(stores);
    let sql = rusqlite::Connection::open(&path).unwrap();
    // Remove the later schema19/21/22/23 tables to reconstruct the previous schema.
    sql.execute_batch(
        "DROP TABLE manual_structure_revisions; DROP TABLE processing_text_stream_parts; DROP TABLE course_batch_publications; DROP TABLE course_batch_production; DROP TRIGGER processing_job_reject_deleted; DROP TRIGGER processing_job_register_identity; DROP TRIGGER file_command_reject_deleted; DROP TRIGGER processing_command_reject_deleted; DROP TRIGGER idempotency_reject_deleted; DROP TRIGGER deleted_request_identity_no_revive; DROP TRIGGER deleted_request_identity_no_delete; DROP TABLE job_purge_cleanup; DROP TABLE processing_request_identities; DROP TABLE sentence_timing_confirmations; DROP TABLE processing_job_metadata; DROP TABLE course_metadata; DROP TABLE course_provenance; PRAGMA user_version=18;",
    )
    .unwrap();
    let before: Vec<u8> = sql
        .query_row(
            "SELECT command FROM processing_jobs WHERE request_id=?1",
            [&original.request_id],
            |r| r.get(0),
        )
        .unwrap();
    let upgraded = SqliteStores::open(&path).unwrap();
    assert_eq!(
        sql.pragma_query_value::<u32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        27
    );
    assert_eq!(
        upgraded.queue.get(&original.request_id).unwrap(),
        Some(cancelled.clone())
    );
    let name = upgraded
        .queue
        .display(&original.request_id)
        .unwrap()
        .unwrap();
    assert_eq!(name.display_name, "课程1");
    assert!(!name.hidden);
    assert_eq!(
        sql.query_row::<Vec<u8>, _, _>(
            "SELECT command FROM processing_jobs WHERE request_id=?1",
            [&original.request_id],
            |r| r.get(0)
        )
        .unwrap(),
        before
    );
    upgraded
        .queue
        .hide(&original.request_id, cancelled.revision)
        .unwrap();
    drop(upgraded);
    let reopened = SqliteStores::open(&path).unwrap();
    assert!(reopened.queue.overview().unwrap().jobs.is_empty());
    assert_eq!(reopened.queue.enqueue(&original, None).unwrap(), cancelled);
    assert!(
        reopened
            .queue
            .display(&original.request_id)
            .unwrap()
            .unwrap()
            .hidden
    );
}

#[test]
fn explicit_pending_rename_survives_dedup_and_prepare_never_republishes_an_old_name() {
    use linewise_core::execution::{ReadingDraft, ReadingReason};
    let stores = SqliteStores::memory().unwrap();
    let lease = worker(&stores, "metadata");
    let draft = ReadingDraft {
        material_id: content_hash(b"same-course"),
        source_hash: content_hash(b"source"),
        processing_fingerprint: content_hash(b"process"),
        language: "en".into(),
        raw_text: "Same lesson.".into(),
        sentences: vec!["Same lesson.".into()],
        reason: ReadingReason::MissingAudio,
    };
    stores.materials.put_reading(&draft).unwrap();
    stores
        .materials
        .rename_course(&draft.material_id, "已有课程")
        .unwrap();
    let command = command(906);
    stores
        .queue
        .enqueue_named(&command, None, Some("原文件.mp4"), None)
        .unwrap();
    let active = stores.queue.claim_next(&lease).unwrap().unwrap();
    stores
        .queue
        .rename(&command.request_id, "处理中用户改名")
        .unwrap();
    let result = serde_json::to_vec(
        &serde_json::json!({"material_id":draft.material_id,"sentence_count":1}),
    )
    .unwrap();
    finish_business(&stores, &command, &result);
    stores
        .queue
        .complete(
            &lease,
            &command.request_id,
            active.generation,
            active.revision,
            &result,
        )
        .unwrap();
    assert_eq!(
        stores
            .materials
            .display_name(&draft.material_id)
            .unwrap()
            .as_deref(),
        Some("处理中用户改名")
    );
    let mut prepare = self::command(907);
    prepare.operation = ProcessingOperation::Prepare;
    stores
        .queue
        .enqueue_named(&prepare, None, None, Some(&draft.material_id))
        .unwrap();
    let active = stores.queue.claim_next(&lease).unwrap().unwrap();
    stores
        .queue
        .rename(&prepare.request_id, "整理中改名")
        .unwrap();
    stores
        .materials
        .rename_course(&draft.material_id, "后来的课程改名")
        .unwrap();
    finish_business(&stores, &prepare, &result);
    stores
        .queue
        .complete(
            &lease,
            &prepare.request_id,
            active.generation,
            active.revision,
            &result,
        )
        .unwrap();
    assert_eq!(
        stores
            .queue
            .display(&prepare.request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "整理中改名"
    );
    assert_eq!(
        stores
            .queue
            .display(&command.request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "处理中用户改名"
    );
}

#[test]
fn default_names_allocate_around_custom_labels_and_replays_preserve_previous_names() {
    let stores = SqliteStores::memory().unwrap();
    stores
        .queue
        .enqueue_named(&command(980), None, Some("file1.mp4"), None)
        .unwrap();
    let first = command(981);
    let second = command(982);
    stores
        .queue
        .enqueue_default_named(&first, None, "file.mp4", None)
        .unwrap();
    let accepted = stores
        .queue
        .enqueue_default_named(&second, None, "file.mp4", None)
        .unwrap();
    assert_eq!(
        stores
            .queue
            .display(&first.request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "file.mp4"
    );
    assert_eq!(
        stores
            .queue
            .display(&second.request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "file2.mp4"
    );
    assert_eq!(
        stores
            .queue
            .display(&command(980).request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "file1.mp4"
    );
    assert_eq!(
        stores
            .queue
            .enqueue_default_named(&second, None, "different.wav", None)
            .unwrap(),
        accepted
    );
    stores
        .queue
        .rename(&second.request_id, "用户新名 🎧")
        .unwrap();
    assert_eq!(
        stores
            .queue
            .enqueue_default_named(&second, None, "file.mp4", None)
            .unwrap(),
        accepted
    );
    assert_eq!(
        stores
            .queue
            .display(&second.request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "用户新名 🎧"
    );
    assert_eq!(
        stores
            .queue
            .get(&second.request_id)
            .unwrap()
            .unwrap()
            .command,
        second
    );
    stores
        .queue
        .enqueue_named(&command(983), None, Some("file.mp4"), None)
        .unwrap();
    assert_eq!(
        stores
            .queue
            .display(&command(983).request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "file.mp4"
    );
}
#[test]
fn default_names_use_visible_effective_labels_and_hidden_jobs_do_not_reserve_names() {
    let stores = SqliteStores::memory().unwrap();
    let original = command(984);
    let admitted = stores
        .queue
        .enqueue_default_named(&original, None, "lesson.wav", None)
        .unwrap();
    let cancelled = stores
        .queue
        .cancel(&original.request_id, admitted.revision)
        .unwrap();
    stores
        .queue
        .hide(&original.request_id, cancelled.revision)
        .unwrap();
    let next = command(985);
    stores
        .queue
        .enqueue_default_named(&next, None, "lesson.wav", None)
        .unwrap();
    assert_eq!(
        stores
            .queue
            .display(&next.request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "lesson.wav"
    );
    assert_eq!(
        stores
            .queue
            .display(&original.request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "lesson.wav"
    );
    assert_eq!(stores.queue.overview().unwrap().jobs.len(), 1);
}
#[test]
fn default_names_remain_assigned_after_cold_reopen() {
    let path = database();
    let first = command(986);
    let second = command(987);
    {
        let stores = SqliteStores::open(&path).unwrap();
        stores
            .queue
            .enqueue_default_named(&first, None, "record.mp3", None)
            .unwrap();
        stores
            .queue
            .enqueue_default_named(&second, None, "record.mp3", None)
            .unwrap();
    }
    let stores = SqliteStores::open(&path).unwrap();
    stores
        .queue
        .enqueue_default_named(&first, None, "renamed-input.mp3", None)
        .unwrap();
    assert_eq!(
        stores
            .queue
            .display(&first.request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "record.mp3"
    );
    assert_eq!(
        stores
            .queue
            .display(&second.request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "record1.mp3"
    );
    let third = command(988);
    stores
        .queue
        .enqueue_default_named(&third, None, "record.mp3", None)
        .unwrap();
    assert_eq!(
        stores
            .queue
            .display(&third.request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "record2.mp3"
    );
}
#[test]
fn default_names_are_serialized_across_connections_in_the_admission_transaction() {
    let path = database();
    let left = SqliteStores::open(&path).unwrap();
    let right = SqliteStores::open(&path).unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let start = barrier.clone();
    let first = std::thread::spawn(move || {
        start.wait();
        let input = command(989);
        left.queue
            .enqueue_default_named(&input, None, "parallel.wav", None)
            .unwrap();
        left.queue
            .display(&input.request_id)
            .unwrap()
            .unwrap()
            .display_name
    });
    let second = std::thread::spawn(move || {
        barrier.wait();
        let input = command(990);
        right
            .queue
            .enqueue_default_named(&input, None, "parallel.wav", None)
            .unwrap();
        right
            .queue
            .display(&input.request_id)
            .unwrap()
            .unwrap()
            .display_name
    });
    let mut names = vec![first.join().unwrap(), second.join().unwrap()];
    names.sort();
    assert_eq!(names, ["parallel.wav", "parallel1.wav"]);
}

#[test]
fn default_names_stay_distinct_after_completed_jobs_link_to_the_same_business_course() {
    use linewise_core::execution::{ReadingDraft, ReadingReason};
    let stores = SqliteStores::memory().unwrap();
    let lease = worker(&stores, "default-names");
    let draft = ReadingDraft {
        material_id: content_hash(b"same-named-course"),
        source_hash: content_hash(b"source"),
        processing_fingerprint: content_hash(b"same-processing"),
        language: "en".into(),
        raw_text: "Retained sentence.".into(),
        sentences: vec!["Retained sentence.".into()],
        reason: ReadingReason::MissingAudio,
    };
    stores.materials.put_reading(&draft).unwrap();
    let result = serde_json::to_vec(
        &serde_json::json!({"material_id":draft.material_id,"sentence_count":1}),
    )
    .unwrap();
    let first = command(993);
    let second = command(994);
    for input in [&first, &second] {
        stores
            .queue
            .enqueue_default_named(input, None, "same.mp4", None)
            .unwrap();
    }
    for input in [&first, &second] {
        let active = stores.queue.claim_next(&lease).unwrap().unwrap();
        assert_eq!(active.command.request_id, input.request_id);
        finish_business(&stores, input, &result);
        stores
            .queue
            .complete(
                &lease,
                &input.request_id,
                active.generation,
                active.revision,
                &result,
            )
            .unwrap();
    }
    let names = stores
        .queue
        .overview()
        .unwrap()
        .jobs
        .into_iter()
        .map(|job| job.display_name)
        .collect::<Vec<_>>();
    assert_eq!(names, ["same.mp4", "same1.mp4"]);
    stores
        .materials
        .rename_course(&draft.material_id, "重命名课程")
        .unwrap();
    assert_eq!(
        stores
            .queue
            .display(&first.request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "same.mp4"
    );
    assert_eq!(
        stores
            .queue
            .display(&second.request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "same1.mp4"
    );
    stores
        .queue
        .enqueue_default_named(&second, None, "new-input.mp4", None)
        .unwrap();
    assert_eq!(
        stores
            .queue
            .display(&second.request_id)
            .unwrap()
            .unwrap()
            .display_name,
        "same1.mp4"
    );
}
