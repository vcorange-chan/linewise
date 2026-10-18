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
            vec![A::Cancel]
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
        assert_eq!(actions.allowed_actions, vec![A::Cancel, A::Resume]);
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
        assert_eq!(overview.jobs[0].allowed_actions, vec![A::Cancel, A::Resume]);
        assert_eq!(overview.jobs[1].allowed_actions, vec![A::Cancel]);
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
            vec![A::Cancel]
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
        vec![A::Cancel]
    );
    finish_business(&stores, &command, b"{}");
    assert!(stores
        .queue
        .actions(&command.request_id)
        .unwrap()
        .unwrap()
        .allowed_actions
        .is_empty());
    let next = worker(&stores, "two");
    let interrupted = stores.queue.recover(&next).unwrap();
    stores.native_stages.recover(&next).unwrap();
    assert_eq!(interrupted[0].state, TaskLifecycle::Interrupted);
    assert!(stores
        .queue
        .actions(&command.request_id)
        .unwrap()
        .unwrap()
        .allowed_actions
        .is_empty());
    assert!(stores.queue.overview().unwrap().jobs[0]
        .allowed_actions
        .is_empty());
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
            assert!(actions.allowed_actions.is_empty());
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
            assert_eq!(actions.allowed_actions, vec![A::Cancel, A::Resume]);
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
