use linewise_core::{
    cachekey::content_hash,
    execution::{Checkpoint, ReadingDraft, ReadingReason},
    ports::{IdemBegin, StorageError, StoreBundle},
    processing_queue::{NewProcessingJob, ProcessingOperation},
    sentence_timing_confirmation::{
        ConfirmSentenceTimingRequest, SentenceTimingConfirmation, TimingConfirmationMutation,
        TimingDecision, TimingReviewBinding, CONFIRMATION_RECIPE,
    },
    sentence_timing_review::REVIEW_RECIPE,
    DispatchStep,
};
use linewise_storage::SqliteStores;
use rusqlite::Connection;
use std::path::PathBuf;

fn database() -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/sentence-timing-confirmation-storage");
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
fn uuid(index: u64) -> String {
    format!("019a0000-0000-7000-8000-{index:012}")
}
fn mutation(index: u64, decision: TimingDecision, now_ms: i64) -> TimingConfirmationMutation {
    // Controlled user declarations only; this fixture does not simulate hearing.
    let confirmation = SentenceTimingConfirmation {
        request: ConfirmSentenceTimingRequest {
            request_id: uuid(index),
            binding: TimingReviewBinding {
                source_request_id: uuid(9_001),
                report_sha256: content_hash(b"saved immutable evaluation report"),
                pcm_sha256: content_hash(b"source WAV container"),
                sentences_sha256: content_hash(br#"["Hello world."]"#),
                review_recipe: REVIEW_RECIPE.into(),
            },
            sentence_index: 0,
            start_ms: 100,
            end_ms: 600,
            decision,
            listened: decision == TimingDecision::Accept,
            now_ms,
        },
        confirmation_recipe: CONFIRMATION_RECIPE.into(),
        word_timing_verified: false,
    };
    envelope(confirmation)
}
fn envelope(confirmation: SentenceTimingConfirmation) -> TimingConfirmationMutation {
    TimingConfirmationMutation {
        fingerprint: confirmation.request.fingerprint().unwrap(),
        result: serde_json::to_vec(&confirmation).unwrap(),
        confirmation,
    }
}
fn counts(sql: &Connection) -> (i64, i64) {
    sql.query_row(
        "SELECT (SELECT COUNT(*) FROM sentence_timing_confirmations),(SELECT COUNT(*) FROM idempotency_keys)",
        [], |row| Ok((row.get(0)?, row.get(1)?)),
    ).unwrap()
}
fn confirmation_bytes(sql: &Connection) -> Vec<(String, Vec<u8>, String)> {
    let mut query = sql
        .prepare(
            "SELECT fingerprint,record,record_hash FROM sentence_timing_confirmations ORDER BY seq",
        )
        .unwrap();
    let rows = query
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap();
    rows.map(Result::unwrap).collect()
}

#[test]
fn decisions_append_in_commit_order_and_survive_cold_reopen_without_a_course() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let accepted = mutation(9_002, TimingDecision::Accept, 500);
    let rejected = mutation(9_003, TimingDecision::Reject, 100);
    let source = &accepted.confirmation.request.binding.source_request_id;
    assert_eq!(
        stores
            .materials
            .commit_sentence_timing_confirmation(&accepted)
            .unwrap(),
        accepted.result
    );
    assert_eq!(
        stores
            .materials
            .commit_sentence_timing_confirmation(&rejected)
            .unwrap(),
        rejected.result
    );
    let expected = vec![accepted.confirmation.clone(), rejected.confirmation.clone()];
    assert_eq!(
        stores
            .materials
            .sentence_timing_confirmations(source)
            .unwrap(),
        expected
    );
    let sql = Connection::open(&path).unwrap();
    let original = confirmation_bytes(&sql);
    assert_eq!(counts(&sql), (2, 2));
    assert!(stores.materials.list().unwrap().is_empty());
    assert!(stores.materials.list_reading().unwrap().is_empty());
    assert!(stores.queue.overview().unwrap().jobs.is_empty());
    assert!(stores
        .materials
        .sentence_timing_confirmations(&uuid(9_009))
        .unwrap()
        .is_empty());
    assert!(stores
        .materials
        .sentence_timing_confirmations("invalid-source")
        .is_err());
    drop(stores);
    let reopened = SqliteStores::open(&path).unwrap();
    assert_eq!(
        reopened
            .materials
            .sentence_timing_confirmations(source)
            .unwrap(),
        expected
    );
    assert_eq!(confirmation_bytes(&sql), original);
    let current = linewise_core::sentence_timing_confirmation::current_confirmations(
        &expected,
        &accepted.confirmation.request.binding,
    );
    assert_eq!(current, vec![rejected.confirmation]);
}

#[test]
fn permanent_uuid_replay_and_cross_operation_conflicts_survive_the_generic_ttl() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let saved = mutation(9_011, TimingDecision::Accept, 100);
    let key = &saved.confirmation.request.request_id;
    // Also support the established App convention of reserving before commit.
    assert_eq!(
        stores
            .idempotency
            .begin(key, &saved.fingerprint, 100)
            .unwrap(),
        IdemBegin::Fresh
    );
    assert_eq!(
        stores
            .materials
            .commit_sentence_timing_confirmation(&saved)
            .unwrap(),
        saved.result
    );
    let sql = Connection::open(&path).unwrap();
    let before = confirmation_bytes(&sql);
    for at in [101, 200_000_000] {
        assert_eq!(
            stores
                .idempotency
                .begin(key, &saved.fingerprint, at)
                .unwrap(),
            IdemBegin::Replayed(saved.result.clone())
        );
        assert_eq!(
            stores
                .materials
                .commit_sentence_timing_confirmation(&saved)
                .unwrap(),
            saved.result
        );
        assert!(matches!(
            stores.idempotency.begin(key, "different-input", at),
            Err(StorageError::Conflict(_))
        ));
        assert!(matches!(
            stores.idempotency.begin_processing(
                key,
                &saved.fingerprint,
                "another-service",
                None,
                at
            ),
            Err(StorageError::Conflict(_))
        ));
        assert!(matches!(
            stores
                .idempotency
                .begin_file_command(key, &content_hash(b"file envelope"), at),
            Err(StorageError::Conflict(_))
        ));
    }
    let mut changed = saved.confirmation.clone();
    changed.request.decision = TimingDecision::Reject;
    let changed = envelope(changed);
    assert!(matches!(
        stores
            .materials
            .commit_sentence_timing_confirmation(&changed),
        Err(StorageError::Conflict(_))
    ));
    assert_eq!(confirmation_bytes(&sql), before);
    assert_eq!(counts(&sql), (1, 1));
    let original_envelope: (String, Vec<u8>) = sql
        .query_row(
            "SELECT fingerprint,result FROM idempotency_keys WHERE key=?1",
            [key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        original_envelope,
        (saved.fingerprint.clone(), saved.result.clone())
    );

    for mode in ["generic", "file", "processing"] {
        let index = match mode {
            "generic" => 9_012,
            "file" => 9_013,
            _ => 9_014,
        };
        let other = mutation(index, TimingDecision::Reject, 200_000_001);
        let key = &other.confirmation.request.request_id;
        match mode {
            "generic" => {
                stores.idempotency.begin(key, "foreign-command", 0).unwrap();
                stores
                    .idempotency
                    .finish(key, "foreign-command", b"old completed action")
                    .unwrap();
            }
            "file" => {
                stores
                    .idempotency
                    .begin_file_command(key, &content_hash(b"old file"), 0)
                    .unwrap();
            }
            _ => {
                stores
                    .idempotency
                    .begin_processing(key, &other.fingerprint, "old text service", None, 0)
                    .unwrap();
            }
        }
        assert!(matches!(
            stores.materials.commit_sentence_timing_confirmation(&other),
            Err(StorageError::Conflict(_))
        ));
        assert_eq!(confirmation_bytes(&sql), before);
    }
}

#[test]
fn confirmation_and_global_completion_roll_back_as_one_transaction() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let sql = Connection::open(&path).unwrap();
    let first = mutation(9_021, TimingDecision::Accept, 100);
    sql.execute_batch("CREATE TRIGGER fail_confirmation_envelope BEFORE INSERT ON idempotency_keys BEGIN SELECT RAISE(ABORT,'controlled completion failure'); END;").unwrap();
    assert!(stores
        .materials
        .commit_sentence_timing_confirmation(&first)
        .is_err());
    assert_eq!(counts(&sql), (0, 0));
    sql.execute_batch("DROP TRIGGER fail_confirmation_envelope")
        .unwrap();
    stores
        .idempotency
        .begin(
            &first.confirmation.request.request_id,
            &first.fingerprint,
            100,
        )
        .unwrap();
    sql.execute_batch("CREATE TRIGGER fail_confirmation_completion BEFORE UPDATE OF result ON idempotency_keys BEGIN SELECT RAISE(ABORT,'controlled completion update failure'); END;").unwrap();
    assert!(stores
        .materials
        .commit_sentence_timing_confirmation(&first)
        .is_err());
    assert_eq!(counts(&sql), (0, 1));
    assert_eq!(
        stores
            .idempotency
            .begin(
                &first.confirmation.request.request_id,
                &first.fingerprint,
                101
            )
            .unwrap(),
        IdemBegin::InProgress
    );
    sql.execute_batch("DROP TRIGGER fail_confirmation_completion")
        .unwrap();
    assert_eq!(
        stores
            .materials
            .commit_sentence_timing_confirmation(&first)
            .unwrap(),
        first.result
    );
    assert_eq!(counts(&sql), (1, 1));
}

#[test]
fn invalid_or_corrupt_confirmation_evidence_is_not_saved_replayed_or_healed() {
    let path = database();
    let stores = SqliteStores::open(&path).unwrap();
    let sql = Connection::open(&path).unwrap();
    let valid = mutation(9_031, TimingDecision::Accept, 100);
    let mut invalid = valid.clone();
    invalid.result = b"different result".to_vec();
    assert!(stores
        .materials
        .commit_sentence_timing_confirmation(&invalid)
        .is_err());
    let mut invalid = valid.clone();
    invalid.fingerprint = content_hash(b"different input");
    assert!(stores
        .materials
        .commit_sentence_timing_confirmation(&invalid)
        .is_err());
    let mut invalid = valid.confirmation.clone();
    invalid.word_timing_verified = true;
    assert!(stores
        .materials
        .commit_sentence_timing_confirmation(&envelope(invalid))
        .is_err());
    let mut invalid = valid.confirmation.clone();
    invalid.request.listened = false;
    assert!(stores
        .materials
        .commit_sentence_timing_confirmation(&envelope(invalid))
        .is_err());
    assert_eq!(counts(&sql), (0, 0));
    stores
        .materials
        .commit_sentence_timing_confirmation(&valid)
        .unwrap();
    let original = confirmation_bytes(&sql);
    sql.execute(
        "UPDATE sentence_timing_confirmations SET record_hash=?1",
        [content_hash(b"controlled corrupt hash")],
    )
    .unwrap();
    assert!(stores
        .materials
        .sentence_timing_confirmations(&valid.confirmation.request.binding.source_request_id)
        .is_err());
    assert!(stores
        .materials
        .commit_sentence_timing_confirmation(&valid)
        .is_err());
    assert!(stores
        .idempotency
        .begin(
            &valid.confirmation.request.request_id,
            &valid.fingerprint,
            200_000_000
        )
        .is_err());
    let after = confirmation_bytes(&sql);
    assert_eq!(after[0].0, original[0].0);
    assert_eq!(after[0].1, original[0].1);
    assert_eq!(after[0].2, content_hash(b"controlled corrupt hash"));
}

fn preserved_bytes(sql: &Connection) -> Vec<Vec<Vec<u8>>> {
    [
        "SELECT bytes FROM raw_responses ORDER BY task_id",
        "SELECT CAST(json AS BLOB) FROM checkpoints ORDER BY task_id,ordinal",
        "SELECT CAST(json AS BLOB) FROM reading_drafts ORDER BY material_id",
        "SELECT command FROM processing_jobs ORDER BY enqueue_seq",
        "SELECT result FROM processing_commands ORDER BY request_id",
        "SELECT result FROM idempotency_keys ORDER BY key",
    ]
    .into_iter()
    .map(|text| {
        let mut query = sql.prepare(text).unwrap();
        let rows = query.query_map([], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    })
    .collect()
}

#[test]
fn schema20_upgrade_only_adds_confirmation_storage_and_future_schema_is_preserved() {
    let path = database();
    let stores: StoreBundle = SqliteStores::open(&path).unwrap();
    let draft = ReadingDraft {
        material_id: content_hash(b"original reading course"),
        source_hash: content_hash(b"Hello world."),
        processing_fingerprint: content_hash(b"original strict recipe"),
        language: "en".into(),
        raw_text: "Hello world.".into(),
        sentences: vec!["Hello world.".into()],
        reason: ReadingReason::AlignmentFailed,
    };
    stores.materials.put_reading(&draft).unwrap();
    let mut checkpoint = Checkpoint {
        task_id: "original-task".into(),
        request_hash: content_hash(b"original request"),
        step: DispatchStep::Dispatched,
        response_hash: None,
    };
    stores.checkpoints.save(&checkpoint).unwrap();
    checkpoint.step = DispatchStep::Sent;
    stores.checkpoints.save(&checkpoint).unwrap();
    checkpoint.step = DispatchStep::ResponsePersisted;
    checkpoint.response_hash = Some(content_hash(b"original raw response"));
    stores
        .checkpoints
        .save_response(&checkpoint, b"original raw response")
        .unwrap();
    let payload = br#"{"version":1,"source":"unchanged legacy queue input"}"#.to_vec();
    let job = NewProcessingJob {
        request_id: uuid(9_041),
        operation: ProcessingOperation::TextMemory,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "original-service".into(),
        file_envelope: None,
        created_at_ms: 100,
    };
    stores.queue.enqueue(&job, None).unwrap();
    stores
        .idempotency
        .begin_processing(
            &uuid(9_042),
            "original-fingerprint",
            "original-service",
            None,
            100,
        )
        .unwrap();
    stores
        .idempotency
        .finish(
            &uuid(9_042),
            "original-fingerprint",
            b"original immutable receipt",
        )
        .unwrap();
    drop(stores);
    let sql = Connection::open(&path).unwrap();
    sql.execute_batch("DROP TABLE manual_structure_revisions; DROP TABLE processing_text_stream_parts; DROP TABLE course_batch_publications; DROP TABLE course_batch_production; ALTER TABLE processing_job_metadata DROP COLUMN progress_json; DROP TRIGGER processing_job_reject_deleted; DROP TRIGGER processing_job_register_identity; DROP TRIGGER file_command_reject_deleted; DROP TRIGGER processing_command_reject_deleted; DROP TRIGGER idempotency_reject_deleted; DROP TRIGGER deleted_request_identity_no_revive; DROP TRIGGER deleted_request_identity_no_delete; DROP TABLE job_purge_cleanup; DROP TABLE processing_request_identities; DROP TABLE course_provenance; DROP TABLE sentence_timing_confirmations; PRAGMA user_version=20;")
        .unwrap();
    let before = preserved_bytes(&sql);
    let upgraded = SqliteStores::open(&path).unwrap();
    assert_eq!(
        sql.pragma_query_value::<u32, _>(None, "user_version", |row| row.get(0))
            .unwrap(),
        27
    );
    assert_eq!(preserved_bytes(&sql), before);
    assert_eq!(
        upgraded.materials.get_reading(&draft.material_id).unwrap(),
        Some(draft)
    );
    assert_eq!(
        upgraded
            .queue
            .get(&job.request_id)
            .unwrap()
            .unwrap()
            .command,
        job
    );
    assert_eq!(counts(&sql).0, 0);
    drop(upgraded);
    sql.pragma_update(None, "user_version", 28).unwrap();
    assert!(SqliteStores::open(&path).is_err());
    assert_eq!(
        sql.pragma_query_value::<u32, _>(None, "user_version", |row| row.get(0))
            .unwrap(),
        28
    );
    assert_eq!(preserved_bytes(&sql), before);
}
