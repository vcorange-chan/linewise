//! Real isolated SQLite admission/cancellation tests; no provider or model runs.
use linewise_core::{
    cachekey::content_hash,
    dispatch_audit::{retry_decision, DispatchAuditEntry, DispatchAuditEvent, RetryDecision},
    execution::Checkpoint,
    native_stage::{NativeFileRef, NativeStageOperation, NativeStageRequest, NativeStopProof},
    ports::{IdemBegin, StoreBundle},
    processing_queue::{
        ExclusiveWorkerProof, FailureKind, JobFailure, NewProcessingJob, ProcessingJob,
        ProcessingOperation, WorkerLease,
    },
    DispatchStep, TaskLifecycle,
};
use linewise_storage::SqliteStores;

fn database() -> std::path::PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root = std::env::var_os("LINEWISE_STORAGE_TEST_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("linewise-cancelled-admission-tests"));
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
fn command(n: u64) -> NewProcessingJob {
    let payload = br#"{"source":"same immutable source"}"#.to_vec();
    NewProcessingJob {
        request_id: format!("019a0000-0000-7000-8000-{n:012x}"),
        operation: ProcessingOperation::Subtitle,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "same-frozen-service".into(),
        file_envelope: None,
        created_at_ms: 100,
    }
}
fn worker(stores: &StoreBundle) -> WorkerLease {
    // Repository fixture only: this does not claim a real OS worker was killed.
    stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "fixture-worker".into(),
        ))
        .unwrap()
}
fn begin(
    stores: &StoreBundle,
    job: &NewProcessingJob,
) -> Result<IdemBegin, linewise_core::ports::StorageError> {
    stores.idempotency.begin_processing(
        &job.request_id,
        "same-fingerprint",
        &job.service_identity,
        None,
        100,
    )
}
fn active(stores: &StoreBundle, lease: &WorkerLease, n: u64) -> ProcessingJob {
    let job = command(n);
    stores.queue.enqueue(&job, None).unwrap();
    assert_eq!(begin(stores, &job).unwrap(), IdemBegin::Fresh);
    stores.queue.claim_next(lease).unwrap().unwrap()
}
fn cancel(stores: &StoreBundle, lease: &WorkerLease, job: &ProcessingJob) -> ProcessingJob {
    let cancelling = stores
        .queue
        .cancel(&job.command.request_id, job.revision)
        .unwrap();
    assert_eq!(cancelling.state, TaskLifecycle::Cancelling);
    let stopped = stores
        .queue
        .settle_cancel(
            lease,
            &job.command.request_id,
            job.generation,
            cancelling.revision,
        )
        .unwrap();
    assert_eq!(stopped.state, TaskLifecycle::Cancelled);
    stopped
}

#[test]
fn cancelled_empty_owner_allows_new_uuid_resume_without_deleting_old_identity_or_raw() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let lease = worker(&stores);
    let old = active(&stores, &lease, 1);
    cancel(&stores, &lease, &old);
    let hash = content_hash(b"saved ASR request");
    let mut cp = Checkpoint {
        task_id: "saved-asr".into(),
        request_hash: hash,
        step: DispatchStep::Dispatched,
        response_hash: None,
    };
    stores.checkpoints.save(&cp).unwrap();
    cp.step = DispatchStep::Sent;
    stores.checkpoints.save(&cp).unwrap();
    cp.step = DispatchStep::ResponsePersisted;
    cp.response_hash = Some(content_hash(b"complete ASR raw"));
    stores
        .checkpoints
        .save_response(&cp, b"complete ASR raw")
        .unwrap();
    let trace = stores.checkpoints.trace("saved-asr").unwrap();
    // Reproduce the third UUID: it was admitted to the queue, then paused after
    // the old false conflict; a normal queue resume must use this same UUID.
    let next = command(2);
    stores.queue.enqueue(&next, None).unwrap();
    let next_active = stores.queue.claim_next(&lease).unwrap().unwrap();
    let paused = stores
        .queue
        .fail(
            &lease,
            &next.request_id,
            next_active.generation,
            next_active.revision,
            &JobFailure {
                kind: FailureKind::Manual,
                code: "processing_requires_review".into(),
                task_id: None,
                details: None,
            },
        )
        .unwrap();
    stores
        .queue
        .resume(&lease, &next.request_id, paused.revision)
        .unwrap();
    assert_eq!(begin(&stores, &next).unwrap(), IdemBegin::Fresh);
    let sql = rusqlite::Connection::open(&path).unwrap();
    let old_pending: u64 = sql.query_row("SELECT count(*) FROM idempotency_keys WHERE key=?1 AND fingerprint='same-fingerprint' AND result IS NULL", [&old.command.request_id], |r| r.get(0)).unwrap();
    assert_eq!(old_pending, 1);
    assert_eq!(
        stores
            .queue
            .get(&old.command.request_id)
            .unwrap()
            .unwrap()
            .state,
        TaskLifecycle::Cancelled
    );
    assert_eq!(stores.checkpoints.trace("saved-asr").unwrap(), trace);
    assert_eq!(
        stores.checkpoints.raw_response("saved-asr").unwrap(),
        Some(b"complete ASR raw".to_vec())
    );
    assert!(stores
        .idempotency
        .begin_processing(
            &old.command.request_id,
            "different-input",
            &old.command.service_identity,
            None,
            101
        )
        .is_err());
    stores
        .idempotency
        .finish(&next.request_id, "same-fingerprint", b"completed result")
        .unwrap();
    assert_eq!(
        begin(&stores, &next).unwrap(),
        IdemBegin::Replayed(b"completed result".to_vec())
    );
}

#[test]
fn active_manual_ambiguous_and_retryable_pending_owners_still_block() {
    for kind in [
        None,
        Some(FailureKind::Manual),
        Some(FailureKind::Ambiguous),
        Some(FailureKind::Retryable),
    ] {
        let stores = SqliteStores::open(database()).unwrap();
        let lease = worker(&stores);
        let old = active(&stores, &lease, 10);
        if let Some(kind) = kind {
            stores
                .queue
                .fail(
                    &lease,
                    &old.command.request_id,
                    old.generation,
                    old.revision,
                    &JobFailure {
                        kind,
                        code: "unresolved".into(),
                        task_id: None,
                        details: None,
                    },
                )
                .unwrap();
        }
        let error = begin(&stores, &command(11)).unwrap_err();
        assert!(error
            .to_string()
            .contains("the same input is still in progress"));
    }
}

#[test]
fn every_matching_pending_row_is_checked_after_multiple_cancelled_rows() {
    let stores = SqliteStores::open(database()).unwrap();
    let lease = worker(&stores);
    let one = active(&stores, &lease, 20);
    cancel(&stores, &lease, &one);
    let two = active(&stores, &lease, 21);
    cancel(&stores, &lease, &two);
    let real_active = active(&stores, &lease, 22);
    assert!(begin(&stores, &command(23)).is_err());
    assert_eq!(
        stores
            .queue
            .get(&real_active.command.request_id)
            .unwrap()
            .unwrap()
            .state,
        TaskLifecycle::Active
    );
    // Generic legacy commands do not acquire this processing-only exception.
    assert!(stores
        .idempotency
        .begin(&command(24).request_id, "same-fingerprint", 101)
        .is_err());
}

#[test]
fn native_execution_must_stop_before_cancelled_owner_is_ignored() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let lease = worker(&stores);
    let old = active(&stores, &lease, 30);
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
    let stage = stores
        .native_stages
        .permit(
            &lease,
            &old.command.request_id,
            old.generation,
            &request,
            "fixture-session",
            "owned/output",
        )
        .unwrap();
    let running = stores
        .native_stages
        .mark_running(&stage.key, stage.revision)
        .unwrap();
    let cancelling = stores
        .queue
        .cancel(&old.command.request_id, old.revision)
        .unwrap();
    assert!(begin(&stores, &command(31)).is_err());
    assert!(stores
        .queue
        .settle_cancel(
            &lease,
            &old.command.request_id,
            old.generation,
            cancelling.revision
        )
        .is_err());
    let key = stage.key.clone();
    let exited = std::thread::spawn(move || key).join().unwrap();
    stores
        .native_stages
        .acknowledge_stop(
            &stage.key,
            running.revision,
            &NativeStopProof::after_actual_exit(exited),
        )
        .unwrap();
    stores
        .queue
        .settle_cancel(
            &lease,
            &old.command.request_id,
            old.generation,
            cancelling.revision,
        )
        .unwrap();
    // A forged SQL stopped marker without the corresponding validated record
    // must never count as local exit proof for another fresh UUID.
    let sql = rusqlite::Connection::open(path).unwrap();
    let mut record = stores.native_stages.get(&stage.key).unwrap().unwrap();
    let valid_bytes = serde_json::to_vec(&record).unwrap();
    record.stop = None;
    let bytes = serde_json::to_vec(&record).unwrap();
    sql.execute(
        "UPDATE native_stages SET record=?1,record_hash=?2 WHERE request_id=?3",
        rusqlite::params![bytes, content_hash(&bytes), old.command.request_id],
    )
    .unwrap();
    assert!(begin(&stores, &command(31)).is_err());
    sql.execute(
        "UPDATE native_stages SET record=?1,record_hash=?2 WHERE request_id=?3",
        rusqlite::params![
            valid_bytes,
            content_hash(&valid_bytes),
            old.command.request_id
        ],
    )
    .unwrap();
    assert_eq!(begin(&stores, &command(31)).unwrap(), IdemBegin::Fresh);
}

#[test]
fn cancelled_partial_publication_never_releases_the_business_slot() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let lease = worker(&stores);
    let old = active(&stores, &lease, 40);
    cancel(&stores, &lease, &old);
    let sql = rusqlite::Connection::open(path).unwrap();
    // A publication sentinel is enough to block; admission must not adopt or
    // repair another producer's course/receipt while accepting a new UUID.
    sql.execute(
        "INSERT INTO materials(material_id,source_hash,json) VALUES('partial','source','{}')",
        [],
    )
    .unwrap();
    sql.execute("INSERT INTO course_batch_production(material_id,parent_request_id,plan_id,plan_json,next_index,published_until_ms,sentence_count,prefix_hash) VALUES('partial',?1,'plan','{}',1,1,1,'prefix')", [&old.command.request_id]).unwrap();
    assert!(begin(&stores, &command(41)).is_err());
}

#[test]
fn accepting_after_cancel_does_not_erase_or_authorize_retry_of_unknown_dispatch() {
    let stores = SqliteStores::open(database()).unwrap();
    let lease = worker(&stores);
    let old = active(&stores, &lease, 50);
    let hash = content_hash(b"uncertain provider request");
    let mut cp = Checkpoint {
        task_id: "unknown-provider-task".into(),
        request_hash: hash.clone(),
        step: DispatchStep::Dispatched,
        response_hash: None,
    };
    stores.checkpoints.save(&cp).unwrap();
    cp.step = DispatchStep::Sent;
    stores.checkpoints.save(&cp).unwrap();
    let intent = DispatchAuditEntry {
        task_id: cp.task_id.clone(),
        request_hash: hash,
        attempt: 1,
        event: DispatchAuditEvent::Intent,
    };
    stores.checkpoints.append_dispatch_audit(&intent).unwrap();
    cancel(&stores, &lease, &old);
    assert_eq!(begin(&stores, &command(51)).unwrap(), IdemBegin::Fresh);
    assert_eq!(
        stores.checkpoints.latest(&cp.task_id).unwrap(),
        Some(cp.clone())
    );
    let audit = stores.checkpoints.dispatch_audit(&cp.task_id).unwrap();
    assert_eq!(audit, vec![intent]);
    assert_eq!(retry_decision(&audit, 100), RetryDecision::Ambiguous);
    assert_eq!(stores.checkpoints.raw_response(&cp.task_id).unwrap(), None);
}
