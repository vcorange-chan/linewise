use linewise_core::{
    cachekey::content_hash,
    execution::Checkpoint,
    ports::{StorageError, StoreBundle},
    processing_queue::{
        ExclusiveWorkerProof, FailureKind, JobFailure, NewProcessingJob, ProcessingJob,
        ProcessingOperation, WorkerLease,
    },
    text_failure_resolution::*,
    DispatchStep, Stage, TaskLifecycle,
};
use linewise_storage::SqliteStores;
fn id(n: u64) -> String {
    format!("019a0000-0000-7000-8000-{n:012x}")
}
struct Fixture {
    stores: StoreBundle,
    lease: WorkerLease,
    job: ProcessingJob,
    path: std::path::PathBuf,
}
fn fail(
    stores: &StoreBundle,
    lease: &WorkerLease,
    job: &ProcessingJob,
    task: &str,
) -> ProcessingJob {
    stores
        .checkpoints
        .save(&Checkpoint {
            task_id: task.into(),
            request_hash: content_hash(task.as_bytes()),
            step: DispatchStep::Dispatched,
            response_hash: None,
        })
        .unwrap();
    let active = stores
        .queue
        .progress(
            lease,
            &job.command.request_id,
            job.generation,
            job.revision,
            Stage::Segment,
        )
        .unwrap();
    stores
        .queue
        .fail(
            lease,
            &job.command.request_id,
            active.generation,
            active.revision,
            &JobFailure {
                kind: FailureKind::Ambiguous,
                code: "dispatch_ambiguous".into(),
                task_id: Some(task.into()),
                details: None,
            },
        )
        .unwrap()
}
fn fixture() -> Fixture {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "linewise-text-control-{}-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let stores = SqliteStores::open(&path).unwrap();
    let lease = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "test-owner".into(),
        ))
        .unwrap();
    let payload=serde_json::to_vec(&serde_json::json!({"version":1,"command":{"audio_source":{"fixture":true}},"file_speech":{"kind":"cloud","identity":"speech-original"}})).unwrap();
    let command = NewProcessingJob {
        request_id: id(1),
        operation: ProcessingOperation::AudioSource,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "speech-original+text-A".into(),
        file_envelope: None,
        created_at_ms: 100,
    };
    stores.queue.enqueue(&command, None).unwrap();
    let active = stores.queue.claim_next(&lease).unwrap().unwrap();
    let job = fail(&stores, &lease, &active, "old-text-request");
    Fixture {
        stores,
        lease,
        job,
        path,
    }
}
fn request(job: &ProcessingJob, n: u64, action: TextFailureAction) -> TextFailureResolutionRequest {
    TextFailureResolutionRequest {
        control_request_id: id(n),
        request_id: job.command.request_id.clone(),
        expected_revision: job.revision,
        failed_task_id: job.failure.as_ref().unwrap().task_id.clone().unwrap(),
        action,
        now_ms: 200,
    }
}
fn resolve(
    f: &Fixture,
    request: &TextFailureResolutionRequest,
    current: &str,
) -> Result<TextFailureResolution, StorageError> {
    f.stores
        .queue
        .resolve_text_failure(&f.lease, request, "text-A", current)
}
fn counts(f: &Fixture) -> Vec<i64> {
    let db = rusqlite::Connection::open(&f.path).unwrap();
    ["tasks", "checkpoints", "raw_responses", "ledger"]
        .iter()
        .map(|table| {
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        })
        .collect()
}
#[test]
fn explicit_retry_and_control_replay_are_atomic_without_mutating_sent_evidence() {
    let f = fixture();
    let before = counts(&f);
    let req = request(&f.job, 100, TextFailureAction::RetryOnce {});
    let resolved = resolve(&f, &req, "text-A").unwrap();
    assert_eq!(resolved.job.state, TaskLifecycle::Active);
    assert_eq!(resolved.job.generation, f.job.generation + 1);
    assert_eq!(resolved.job.command, f.job.command);
    assert_eq!(
        resolved.record.original_speech_identity.as_deref(),
        Some("speech-original")
    );
    assert_eq!(
        resolved.record.failed_request_hash,
        content_hash(b"old-text-request")
    );
    assert_eq!(resolved.record.selected_text_identity, "text-A");
    assert!(resolved.record.retry_used);
    let replay = resolve(&f, &req, "different-live-registry").unwrap();
    assert_eq!(replay, resolved);
    assert_eq!(counts(&f), before);
    assert_eq!(
        f.stores.queue.text_failure_resolutions(&id(1)).unwrap(),
        vec![resolved.record]
    );
}
#[test]
fn stale_revision_wrong_task_and_control_uuid_reuse_are_rejected() {
    let f = fixture();
    let mut req = request(&f.job, 100, TextFailureAction::RetryOnce {});
    req.expected_revision -= 1;
    assert!(resolve(&f, &req, "text-A").is_err());
    req.expected_revision = f.job.revision;
    req.failed_task_id = "another-provider-task".into();
    assert!(resolve(&f, &req, "text-A").is_err());
    req.failed_task_id = "old-text-request".into();
    resolve(&f, &req, "text-A").unwrap();
    req.action = TextFailureAction::KeepOriginal {};
    assert!(
        matches!(resolve(&f,&req,"text-A"),Err(StorageError::Conflict(code)) if code=="text_failure.control_uuid_conflict")
    );
}
#[test]
fn first_failure_never_auto_degrades_and_second_failed_window_can_keep_original() {
    let f = fixture();
    let initial = capabilities(&f.job, &[]);
    assert!(initial.can_retry_once);
    assert!(!initial.can_keep_original);
    assert!(resolve(
        &f,
        &request(&f.job, 99, TextFailureAction::KeepOriginal {}),
        "text-A"
    )
    .is_err());
    let first = resolve(
        &f,
        &request(&f.job, 100, TextFailureAction::RetryOnce {}),
        "text-A",
    )
    .unwrap();
    // A controlled ten-minute retry may produce a new task, not just an alias.
    let second = fail(&f.stores, &f.lease, &first.job, "new-short-window-task");
    let history = f.stores.queue.text_failure_resolutions(&id(1)).unwrap();
    let caps = capabilities(&second, &history);
    assert!(!caps.can_retry_once);
    assert!(caps.can_keep_original);
    assert!(caps.can_change_service);
    assert!(resolve(
        &f,
        &request(&second, 101, TextFailureAction::RetryOnce {}),
        "text-A"
    )
    .is_err());
    let kept = resolve(
        &f,
        &request(&second, 102, TextFailureAction::KeepOriginal {}),
        "text-A",
    )
    .unwrap();
    assert_eq!(kept.record.attempt_task_id, None);
    assert_eq!(kept.record.ordinal, 2);
    assert_eq!(kept.job.command, f.job.command);
}
#[test]
fn explicit_service_change_remains_available_after_retry_without_resetting_budget() {
    let f = fixture();
    let first = resolve(
        &f,
        &request(&f.job, 100, TextFailureAction::RetryOnce {}),
        "text-A",
    )
    .unwrap();
    let second = fail(&f.stores, &f.lease, &first.job, "failed-short-window");
    let unchanged = request(
        &second,
        101,
        TextFailureAction::ChangeService {
            text_service_identity: "text-A".into(),
        },
    );
    assert!(resolve(&f, &unchanged, "text-A").is_err());
    let mismatch = request(
        &second,
        102,
        TextFailureAction::ChangeService {
            text_service_identity: "text-B".into(),
        },
    );
    assert!(resolve(&f, &mismatch, "text-C").is_err());
    let changed = resolve(&f, &mismatch, "text-B").unwrap();
    assert!(changed.record.retry_used);
    assert_eq!(changed.record.selected_text_identity, "text-B");
    let third = fail(&f.stores, &f.lease, &changed.job, "failed-new-provider");
    assert!(resolve(
        &f,
        &request(&third, 103, TextFailureAction::RetryOnce {}),
        "text-B"
    )
    .is_err());
    let again = request(
        &third,
        104,
        TextFailureAction::ChangeService {
            text_service_identity: "text-C".into(),
        },
    );
    let outcome = resolve(&f, &again, "text-C").unwrap();
    assert_eq!(outcome.record.ordinal, 3);
    assert_eq!(outcome.record.selected_text_identity, "text-C");
}
#[test]
fn cancellation_and_deleted_parent_block_controls_including_old_receipt_replay() {
    let f = fixture();
    let req = request(&f.job, 100, TextFailureAction::RetryOnce {});
    let stopped = f.stores.queue.cancel(&id(1), f.job.revision).unwrap();
    assert_eq!(stopped.state, TaskLifecycle::Cancelled);
    assert!(resolve(&f, &req, "text-A").is_err());
    assert!(resolve(&f, &req, "text-A").is_err());
    f.stores.queue.purge(&id(1), stopped.revision).unwrap();
    assert!(resolve(&f, &req, "text-A").is_err());
    let f = fixture();
    let req = request(&f.job, 100, TextFailureAction::RetryOnce {});
    let first = resolve(&f, &req, "text-A").unwrap();
    let failure = fail(&f.stores, &f.lease, &first.job, "next-failed-task");
    let stopped = f.stores.queue.cancel(&id(1), failure.revision).unwrap();
    assert!(resolve(&f, &req, "text-A").is_err());
    f.stores.queue.purge(&id(1), stopped.revision).unwrap();
    assert!(resolve(&f, &req, "text-A").is_err());
}
#[test]
fn speech_stage_and_missing_provider_checkpoint_are_not_text_retry_authority() {
    let f = fixture();
    let req = request(&f.job, 100, TextFailureAction::RetryOnce {});
    let db = rusqlite::Connection::open(&f.path).unwrap();
    db.execute(
        "UPDATE processing_jobs SET stage='asr' WHERE request_id=?1",
        [id(1)],
    )
    .unwrap();
    assert!(resolve(&f, &req, "text-A").is_err());
    db.execute(
        "UPDATE processing_jobs SET stage='segment' WHERE request_id=?1",
        [id(1)],
    )
    .unwrap();
    db.execute(
        "DELETE FROM checkpoints WHERE task_id='old-text-request'",
        [],
    )
    .unwrap();
    assert!(resolve(&f, &req, "text-A").is_err());
}
#[test]
fn cold_reopen_retains_control_receipt_and_original_payload() {
    let f = fixture();
    let req = request(&f.job, 100, TextFailureAction::RetryOnce {});
    let first = resolve(&f, &req, "text-A").unwrap();
    let reopened = SqliteStores::open(&f.path).unwrap();
    assert_eq!(
        reopened.queue.text_failure_resolutions(&id(1)).unwrap(),
        vec![first.record.clone()]
    );
    assert_eq!(
        reopened
            .queue
            .resolve_text_failure(&f.lease, &req, "text-A", "text-A")
            .unwrap(),
        first
    );
}

#[test]
fn authoritative_batch_binding_inherits_legacy_zero_but_does_not_lock_the_next_batch() {
    let f = fixture();
    let first = resolve(
        &f,
        &request(&f.job, 200, TextFailureAction::RetryOnce {}),
        "text-A",
    )
    .unwrap();
    f.stores
        .queue
        .bind_text_failure_batch(&f.lease, &id(1), first.job.generation, 0)
        .unwrap();
    let failed_zero = fail(&f.stores, &f.lease, &first.job, "batch-zero-failed");
    let scope = f
        .stores
        .queue
        .text_failure_batch(&id(1), failed_zero.generation)
        .unwrap();
    assert_eq!(scope, Some(0));
    let history = f.stores.queue.text_failure_resolutions(&id(1)).unwrap();
    assert!(!capabilities_for_batch(&failed_zero, &history, scope).can_retry_once);
    let kept_zero = resolve(
        &f,
        &request(&failed_zero, 201, TextFailureAction::KeepOriginal {}),
        "text-A",
    )
    .unwrap();
    assert_eq!(kept_zero.record.batch_index, Some(0));
    f.stores
        .queue
        .bind_text_failure_batch(&f.lease, &id(1), kept_zero.job.generation, 0)
        .unwrap();
    f.stores
        .queue
        .bind_text_failure_batch(&f.lease, &id(1), kept_zero.job.generation, 1)
        .unwrap();
    assert!(f
        .stores
        .queue
        .bind_text_failure_batch(&f.lease, &id(1), kept_zero.job.generation, 0)
        .is_err());
    let failed_one = fail(
        &f.stores,
        &f.lease,
        &kept_zero.job,
        "batch-one-first-failure",
    );
    let history = f.stores.queue.text_failure_resolutions(&id(1)).unwrap();
    let caps = capabilities_for_batch(&failed_one, &history, Some(1));
    assert!(caps.can_retry_once);
    assert!(!caps.can_keep_original);
    let retried_one = resolve(
        &f,
        &request(&failed_one, 202, TextFailureAction::RetryOnce {}),
        "text-A",
    )
    .unwrap();
    assert_eq!(retried_one.record.batch_index, Some(1));
    f.stores
        .queue
        .bind_text_failure_batch(&f.lease, &id(1), retried_one.job.generation, 1)
        .unwrap();
    let second_one = fail(
        &f.stores,
        &f.lease,
        &retried_one.job,
        "batch-one-second-failure",
    );
    assert!(resolve(
        &f,
        &request(&second_one, 203, TextFailureAction::RetryOnce {}),
        "text-A"
    )
    .is_err());
    assert!(resolve(
        &f,
        &request(&second_one, 204, TextFailureAction::KeepOriginal {}),
        "text-A"
    )
    .is_ok());
}
#[test]
fn batch_scope_is_owned_and_control_metadata_is_purged_with_parent() {
    let f = fixture();
    assert!(f
        .stores
        .queue
        .bind_text_failure_batch(&f.lease, &id(1), f.job.generation, 0)
        .is_err());
    let r = resolve(
        &f,
        &request(&f.job, 200, TextFailureAction::RetryOnce {}),
        "text-A",
    )
    .unwrap();
    assert!(f
        .stores
        .queue
        .bind_text_failure_batch(&f.lease, &id(1), r.job.generation + 1, 0)
        .is_err());
    f.stores
        .queue
        .bind_text_failure_batch(&f.lease, &id(1), r.job.generation, 0)
        .unwrap();
    let db = rusqlite::Connection::open(&f.path).unwrap();
    let before: i64 = db
        .query_row("SELECT count(*) FROM idempotency_keys", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(before, 2);
    let cancelled = f.stores.queue.cancel(&id(1), r.job.revision).unwrap();
    assert!(f
        .stores
        .queue
        .bind_text_failure_batch(&f.lease, &id(1), cancelled.generation, 1)
        .is_err());
    let stopped = f
        .stores
        .queue
        .settle_cancel(&f.lease, &id(1), cancelled.generation, cancelled.revision)
        .unwrap();
    f.stores.queue.purge(&id(1), stopped.revision).unwrap();
    let after: i64 = db
        .query_row("SELECT count(*) FROM idempotency_keys", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(after, 0);
    assert!(f
        .stores
        .queue
        .text_failure_batch(&id(1), r.job.generation)
        .is_err());
}

#[test]
fn explicit_group_source_marker_overrides_translate_high_water_without_resetting_retry() {
    let f = fixture();
    let db = rusqlite::Connection::open(&f.path).unwrap();
    let mut failure = f.job.failure.clone().unwrap();
    failure.code = "semantic_grouping.dispatch_ambiguous".into();
    db.execute(
        "UPDATE processing_jobs SET stage='translate',failure=?2 WHERE request_id=?1",
        rusqlite::params![id(1), serde_json::to_vec(&failure).unwrap()],
    )
    .unwrap();
    let high = f.stores.queue.get(&id(1)).unwrap().unwrap();
    assert_eq!(high.stage, Some(Stage::Translate));
    assert_eq!(effective_failure_stage(&high), Some(Stage::Segment));
    let first = resolve(
        &f,
        &request(&high, 200, TextFailureAction::RetryOnce {}),
        "text-A",
    )
    .unwrap();
    assert_eq!(first.record.stage, Stage::Segment);
    let failed = fail(&f.stores, &f.lease, &first.job, "next-window-failed");
    let mut failure = failed.failure.clone().unwrap();
    failure.code = "semantic_grouping.dispatch_ambiguous".into();
    db.execute(
        "UPDATE processing_jobs SET stage='translate',failure=?2 WHERE request_id=?1",
        rusqlite::params![id(1), serde_json::to_vec(&failure).unwrap()],
    )
    .unwrap();
    let next = f.stores.queue.get(&id(1)).unwrap().unwrap();
    assert!(resolve(
        &f,
        &request(&next, 201, TextFailureAction::RetryOnce {}),
        "text-A"
    )
    .is_err());
    assert!(resolve(
        &f,
        &request(&next, 202, TextFailureAction::KeepOriginal {}),
        "text-A"
    )
    .is_ok());
}

#[test]
fn existing_control_receipt_never_upgrades_its_frozen_cue_recipe() {
    let f = fixture();
    let req = request(&f.job, 300, TextFailureAction::RetryOnce {});
    let old = resolve(&f, &req, "text-A").unwrap();
    assert_eq!(old.record.cue_grouping_version, None);
    let replay = f
        .stores
        .queue
        .resolve_text_failure_with_cue_recipe(&f.lease, &req, "text-A", "text-A", 2)
        .unwrap();
    assert_eq!(replay, old);
}
#[test]
fn new_explicit_attempt_freezes_supported_cue_recipe_and_replays_it_after_reopen() {
    let f = fixture();
    let req = request(&f.job, 300, TextFailureAction::RetryOnce {});
    assert!(f
        .stores
        .queue
        .resolve_text_failure_with_cue_recipe(&f.lease, &req, "text-A", "text-A", 3)
        .is_err());
    let saved = f
        .stores
        .queue
        .resolve_text_failure_with_cue_recipe(&f.lease, &req, "text-A", "text-A", 2)
        .unwrap();
    assert_eq!(saved.record.cue_grouping_version, Some(2));
    assert_eq!(saved.job.command, f.job.command);
    let reopened = SqliteStores::open(&f.path).unwrap();
    let replay = reopened
        .queue
        .resolve_text_failure_with_cue_recipe(&f.lease, &req, "text-A", "text-A", 1)
        .unwrap();
    assert_eq!(replay, saved);
}

#[test]
fn explicit_same_service_recipe_upgrade_does_not_reset_retry_or_mutate_old_evidence() {
    let f = fixture();
    let first = f
        .stores
        .queue
        .resolve_text_failure_with_cue_recipe(
            &f.lease,
            &request(&f.job, 980, TextFailureAction::RetryOnce {}),
            "text-A",
            "text-A",
            1,
        )
        .unwrap();
    let second = fail(&f.stores, &f.lease, &first.job, "failed-v1-alias");
    let req = request(
        &second,
        981,
        TextFailureAction::ChangeService {
            text_service_identity: "text-A".into(),
        },
    );
    assert!(f
        .stores
        .queue
        .resolve_text_failure_with_cue_recipe(&f.lease, &req, "text-A", "text-A", 1)
        .is_err());
    let trace = f.stores.checkpoints.trace("failed-v1-alias").unwrap();
    let upgraded = f
        .stores
        .queue
        .resolve_text_failure_with_cue_recipe(&f.lease, &req, "text-A", "text-A", 2)
        .unwrap();
    assert_eq!(upgraded.record.cue_grouping_version, Some(2));
    assert!(upgraded.record.retry_used);
    assert_eq!(upgraded.job.command, f.job.command);
    assert_eq!(
        f.stores.checkpoints.trace("failed-v1-alias").unwrap(),
        trace
    );
    assert_eq!(
        f.stores
            .queue
            .text_failure_resolutions(&f.job.command.request_id)
            .unwrap()[0]
            .cue_grouping_version,
        Some(1)
    );
    let third = fail(&f.stores, &f.lease, &upgraded.job, "failed-v2-alias");
    assert!(f
        .stores
        .queue
        .resolve_text_failure_with_cue_recipe(
            &f.lease,
            &request(&third, 982, TextFailureAction::RetryOnce {}),
            "text-A",
            "text-A",
            2
        )
        .is_err());
    assert!(f
        .stores
        .queue
        .resolve_text_failure_with_cue_recipe(
            &f.lease,
            &request(
                &third,
                983,
                TextFailureAction::ChangeService {
                    text_service_identity: "text-A".into()
                }
            ),
            "text-A",
            "text-A",
            2
        )
        .is_err());
    let replay = f
        .stores
        .queue
        .resolve_text_failure_with_cue_recipe(&f.lease, &req, "text-A", "text-A", 1)
        .unwrap();
    assert_eq!(replay.record, upgraded.record);
}

#[test]
fn first_v2_grouping_failure_cannot_claim_a_same_recipe_upgrade() {
    let f = fixture();
    let db = rusqlite::Connection::open(&f.path).unwrap();
    let row = f
        .stores
        .queue
        .get(&f.job.command.request_id)
        .unwrap()
        .unwrap();
    let mut failure = row.failure.unwrap();
    failure.code = "semantic_grouping.v2.semantic_invalid_response".into();
    db.execute(
        "UPDATE processing_jobs SET failure=?1 WHERE request_id=?2",
        rusqlite::params![
            serde_json::to_vec(&failure).unwrap(),
            f.job.command.request_id
        ],
    )
    .unwrap();
    let job = f
        .stores
        .queue
        .get(&f.job.command.request_id)
        .unwrap()
        .unwrap();
    let req = request(
        &job,
        984,
        TextFailureAction::ChangeService {
            text_service_identity: "text-A".into(),
        },
    );
    assert!(f
        .stores
        .queue
        .resolve_text_failure_with_cue_recipe(&f.lease, &req, "text-A", "text-A", 2)
        .is_err());
    assert!(f
        .stores
        .queue
        .text_failure_resolutions(&job.command.request_id)
        .unwrap()
        .is_empty());
}
