//! Local-course deletion in private SQLite fixtures; no formal user database.
use linewise_core::{
    cachekey::content_hash,
    course_deletion::{CourseRemovalJob, CourseRemovalMutation, RemoveMyCourseRequest},
    execution::{
        Material, MediaAssets, ReadingDraft, ReadingReason, SentenceAnalysis, SentenceChoice,
    },
    mute::{MuteSpans, ProcessedAudioContract},
    ports::{IdemBegin, LearningMutation, StoreBundle},
    practice::PracticeEvent,
    processing_queue::{JobCleanupFile, NewProcessingJob, ProcessingOperation},
    Subtitle, SubtitleCue,
};
use linewise_storage::SqliteStores;
use rusqlite::{params, types::Value, Connection};
use std::path::{Path, PathBuf};
fn path() -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let root =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/course-removal-storage");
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
fn uuid(n: u64) -> String {
    format!("019a0000-0000-7000-8000-{n:012x}")
}
fn material(label: &str) -> Material {
    let raw = Subtitle {
        lang: "en".into(),
        cues: vec![SubtitleCue {
            id: 0,
            start_ms: 100,
            end_ms: 900,
            end_estimated: false,
            text: format!("{label} retained sentence."),
            words: vec![],
        }],
    };
    Material {
        material_id: content_hash(label.as_bytes()),
        source_hash: content_hash(label.as_bytes()),
        processing_fingerprint: content_hash(b"recipe"),
        sentences: linewise_core::segment_cues(&raw.cues, &[vec![0]]).unwrap(),
        raw: raw.clone(),
        linear: raw,
    }
}
fn request(n: u64, id: &str) -> RemoveMyCourseRequest {
    RemoveMyCourseRequest {
        request_id: uuid(n),
        material_id: id.into(),
        now_ms: 100,
    }
}
fn mutation(n: u64, id: &str) -> CourseRemovalMutation {
    CourseRemovalMutation {
        request: request(n, id),
        related_jobs: vec![],
        owned_files: vec![],
    }
}
fn media(stores: &StoreBundle, m: &Material, file: &Path) -> MediaAssets {
    let media = MediaAssets {
        acoustic_media_identity: None,
        acoustic_boundaries: None,
        source_media_path: None,
        material_id: m.material_id.clone(),
        raw_audio_path: file.to_string_lossy().into(),
        clean_audio_path: file.to_string_lossy().into(),
        rendered_sha256: content_hash(b"pcm"),
        contract: ProcessedAudioContract {
            source_pcm_samples: 16_000,
            rendered_pcm_samples: 16_000,
            sample_rate_hz: 16_000,
            mute_spans: MuteSpans::default(),
        },
    };
    stores.materials.save_media_assets(&media).unwrap();
    media
}
fn accepted_media(stores: &StoreBundle, m: &Material, n: u64) -> MediaAssets {
    let accepted = stores
        .idempotency
        .begin_file_command(&uuid(n), &content_hash(b"paired input envelope"), 100)
        .unwrap();
    let directory = PathBuf::from(accepted.directory)
        .join("media")
        .join("rendered-course");
    std::fs::create_dir_all(&directory).unwrap();
    let raw = directory.join("raw.wav");
    let clean = directory.join("clean.wav");
    std::fs::write(&raw, b"retained raw PCM fixture").unwrap();
    std::fs::write(&clean, b"retained clean PCM fixture").unwrap();
    let mut assets = media(stores, m, &raw);
    assets.clean_audio_path = clean.to_string_lossy().into_owned();
    stores.materials.save_media_assets(&assets).unwrap();
    assets
}
fn reading(stores: &StoreBundle, id: &str) {
    stores
        .materials
        .put_reading(&ReadingDraft {
            material_id: id.into(),
            source_hash: content_hash(b"original text"),
            processing_fingerprint: content_hash(b"old alignment"),
            language: "en".into(),
            raw_text: "Original text.".into(),
            sentences: vec!["Original text.".into()],
            reason: ReadingReason::AlignmentFailed,
        })
        .unwrap();
}
fn result(stores: &StoreBundle, n: u64, id: &str) {
    assert_eq!(
        stores
            .idempotency
            .begin_processing(&uuid(n), "fp", "provider", None, 100)
            .unwrap(),
        IdemBegin::Fresh
    );
    stores
        .idempotency
        .finish(
            &uuid(n),
            "fp",
            &serde_json::to_vec(&serde_json::json!({"material_id":id,"sentence_count":1})).unwrap(),
        )
        .unwrap();
}
fn job(stores: &StoreBundle, n: u64, id: Option<&str>, terminal: bool) -> (NewProcessingJob, u64) {
    let payload = b"{}".to_vec();
    let command = NewProcessingJob {
        request_id: uuid(n),
        operation: ProcessingOperation::Prepare,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "fixture-provider".into(),
        file_envelope: None,
        created_at_ms: 100,
    };
    stores
        .queue
        .enqueue_named(&command, None, Some("Independent task"), id)
        .unwrap();
    let revision = if terminal {
        stores
            .queue
            .cancel(&command.request_id, 0)
            .unwrap()
            .revision
    } else {
        0
    };
    (command, revision)
}
fn event(m: &Material, n: u64) -> PracticeEvent {
    PracticeEvent {
        event_id: uuid(n),
        device_id: "fixture".into(),
        local_seq: 1,
        material_id: m.material_id.clone(),
        sentence_id: m.sentence_ids()[0].clone(),
        kind: "dictation".into(),
        payload: "private answer".into(),
        client_ts: 100,
        server_seq: None,
    }
}
fn add_learning(sql: &Connection, m: &Material, n: u64) -> PracticeEvent {
    let event = event(m, n);
    let id = &event.sentence_id;
    sql.execute(
        "INSERT INTO practice_events VALUES(?1,?2,?3,?4)",
        params![
            event.event_id,
            m.material_id,
            id,
            serde_json::to_string(&event).unwrap()
        ],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO learning_results VALUES(?1,'learning-fp',?2)",
        params![event.event_id, b"private score".as_slice()],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO srs_records VALUES(?1,1,1,0,1,100,1000,100)",
        [id],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO wrong_words VALUES(?1,'private-word','{\"private\":\"wrong answer\"}')",
        [id],
    )
    .unwrap();
    sql.execute("INSERT INTO study_daily_usage VALUES(1,?1,'new')", [id])
        .unwrap();
    event
}
fn rows(sql: &Connection, table: &str) -> Vec<Vec<Value>> {
    let mut query = sql
        .prepare(&format!("SELECT * FROM {table} ORDER BY 1"))
        .unwrap();
    let count = query.column_count();
    query
        .query_map([], |row| (0..count).map(|i| row.get(i)).collect())
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}
fn count(sql: &Connection, table: &str) -> u64 {
    sql.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn delete_course_learning_and_owned_receipts_but_keep_independent_revision_and_shared_files() {
    let path = path();
    let stores = SqliteStores::open(&path).unwrap();
    let main = material("main");
    let child = material("child");
    stores.materials.put(&main).unwrap();
    stores.materials.put(&child).unwrap();
    reading(&stores, &main.material_id);
    let file = path.with_extension("shared.wav");
    std::fs::write(&file, b"shared sound").unwrap();
    media(&stores, &main, &file);
    media(&stores, &child, &file);
    let sid = main.sentence_ids()[0].clone();
    stores
        .materials
        .save_analysis(&SentenceAnalysis {
            word_timing_policy: None,
            translation_source_hash: None,
            sentence_id: sid.clone(),
            script: None,
            target_language: "zh".into(),
            translation: "private translation".into(),
            fallback_reason: None,
        })
        .unwrap();
    stores
        .materials
        .save_sentence_choice(&SentenceChoice {
            playback_bounds: None,
            sentence_id: sid.clone(),
            restored: true,
            adopted_ungrounded: false,
        })
        .unwrap();
    stores
        .materials
        .rename_course(&main.material_id, "Private title")
        .unwrap();
    let sql = Connection::open(&path).unwrap();
    let learned = add_learning(&sql, &main, 1);
    let other = add_learning(&sql, &child, 2);
    sql.execute(
        "INSERT INTO playback_bookmarks VALUES(?1,'{\"private\":\"position\"}')",
        [&main.material_id],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO course_revisions VALUES(?1,?2,?3,100)",
        params![child.material_id, main.material_id, uuid(3)],
    )
    .unwrap();
    result(&stores, 3, &child.material_id);
    result(&stores, 4, &main.material_id);
    result(&stores, 5, &main.material_id);
    let (task, _) = job(&stores, 6, Some(&main.material_id), true);
    sql.execute(
        "INSERT INTO tasks VALUES('unknown-shared-provider','request')",
        [],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO raw_responses VALUES('unknown-shared-provider',?1,?2)",
        params![
            content_hash(b"shared provider raw"),
            b"shared provider raw".as_slice()
        ],
    )
    .unwrap();
    let cache = rows(&sql, "raw_responses");
    let child_before = stores.materials.get(&child.material_id).unwrap();
    let mut remove = mutation(10, &main.material_id);
    remove.owned_files.push(JobCleanupFile {
        path: file.to_string_lossy().into(),
        owned_root: file.parent().unwrap().to_string_lossy().into(),
    });
    let outcome = stores.materials.remove_my_course(&remove).unwrap();
    assert!(!outcome.replayed);
    assert_eq!(
        outcome.receipt.retired_request_ids,
        vec![
            learned.event_id.clone(),
            uuid(4),
            uuid(5),
            task.request_id.clone()
        ]
    );
    assert!(outcome.receipt.retained_shared_evidence);
    assert_eq!(outcome.receipt.retained_unowned_files, 0);
    assert!(stores.materials.get(&main.material_id).unwrap().is_none());
    assert!(stores
        .materials
        .get_reading(&main.material_id)
        .unwrap()
        .is_none());
    assert_eq!(
        stores.materials.get(&child.material_id).unwrap(),
        child_before
    );
    assert_eq!(stores.learning.cards().unwrap().len(), 1);
    assert!(stores.learning.card(&other.sentence_id).unwrap().is_some());
    for table in [
        "sentence_analysis",
        "sentence_choices",
        "wrong_words",
        "study_daily_usage",
        "course_revisions",
        "playback_bookmarks",
    ] {
        let expected = if matches!(table, "wrong_words" | "study_daily_usage") {
            1
        } else {
            0
        };
        assert_eq!(count(&sql, table), expected, "{table}");
    }
    assert_eq!(count(&sql, "practice_events"), 1);
    assert_eq!(count(&sql, "learning_results"), 1);
    assert_eq!(rows(&sql, "raw_responses"), cache);
    assert!(stores
        .idempotency
        .begin_processing(&uuid(3), "fp", "provider", None, 100)
        .is_ok());
    assert!(stores.queue.get(&task.request_id).unwrap().is_none());
    assert!(stores
        .queue
        .cleanup_protected_paths()
        .unwrap()
        .contains(&file.to_string_lossy().into_owned()));
    assert_eq!(outcome.cleanup.cleanup_files.len(), 1);
    assert!(file.is_file());
    assert!(rows(&sql, "pragma_foreign_key_check").is_empty());
}

#[test]
fn permanent_delete_replay_never_removes_reimport_and_old_learning_cannot_revive() {
    let path = path();
    let stores = SqliteStores::open(&path).unwrap();
    let original = material("reimport");
    stores.materials.put(&original).unwrap();
    result(&stores, 20, &original.material_id);
    let sql = Connection::open(&path).unwrap();
    let event = add_learning(&sql, &original, 21);
    let remove = mutation(22, &original.material_id);
    let first = stores.materials.remove_my_course(&remove).unwrap();
    assert_eq!(
        stores
            .idempotency
            .begin_processing(&uuid(23), "new-import", "provider", None, 200)
            .unwrap(),
        IdemBegin::Fresh
    );
    stores.materials.put(&original).unwrap();
    drop(stores);
    let stores = SqliteStores::open(&path).unwrap();
    let read = stores
        .materials
        .course_removal(&remove.request)
        .unwrap()
        .unwrap();
    assert!(read.replayed);
    assert_eq!(read.receipt, first.receipt);
    let mut stale = remove.clone();
    stale.related_jobs.push(CourseRemovalJob {
        request_id: uuid(999),
        revision: 999,
    });
    stale.owned_files.push(JobCleanupFile {
        path: "not even a valid current path".into(),
        owned_root: "not inspected".into(),
    });
    assert!(stores.materials.remove_my_course(&stale).unwrap().replayed);
    assert_eq!(
        stores.materials.get(&original.material_id).unwrap(),
        Some(original.clone())
    );
    assert!(stores
        .idempotency
        .begin_processing(&uuid(20), "fp", "provider", None, 200)
        .is_err());
    assert!(stores
        .learning
        .result(&event.event_id, "learning-fp")
        .is_err());
    assert!(stores
        .learning
        .commit(
            &LearningMutation {
                study: None,
                event: event.clone(),
                result: b"old answer".to_vec(),
                expected_card: None,
                next_card: None,
                wrong_words: vec![]
            },
            "learning-fp"
        )
        .is_err());
    assert_eq!(count(&sql, "practice_events"), 0);
    let remaining: Vec<_> = first
        .cleanup
        .cleanup_files
        .iter()
        .map(|file| file.path.clone())
        .collect();
    stores
        .queue
        .finish_purge_cleanup(&remove.request.request_id, &remaining)
        .unwrap();
    assert!(stores
        .materials
        .course_removal(&remove.request)
        .unwrap()
        .unwrap()
        .cleanup
        .cleanup_files
        .is_empty());
}

#[test]
fn related_jobs_are_checked_for_busy_revision_and_stopped_native_before_course_deletion() {
    use linewise_core::native_stage::{
        NativeFileRef, NativeStageKey, NativeStageOperation, NativeStageRecord, NativeStageRequest,
        NativeStageState,
    };
    use linewise_core::processing_queue::WorkerLease;
    let path = path();
    let stores = SqliteStores::open(&path).unwrap();
    let original = material("busy");
    stores.materials.put(&original).unwrap();
    let (task, _) = job(&stores, 30, Some(&original.material_id), false);
    let remove = mutation(31, &original.material_id);
    assert!(format!(
        "{:?}",
        stores.materials.remove_my_course(&remove).unwrap_err()
    )
    .contains("course_busy"));
    let cancelled = stores.queue.cancel(&task.request_id, 0).unwrap();
    let mut stale = remove.clone();
    stale.related_jobs.push(CourseRemovalJob {
        request_id: task.request_id.clone(),
        revision: 0,
    });
    assert!(stores.materials.remove_my_course(&stale).is_err());
    let sql = Connection::open(&path).unwrap();
    let source = NativeFileRef {
        path: "fixture-source.wav".into(),
        sha256: content_hash(b"source"),
        byte_len: 6,
    };
    let request = NativeStageRequest::new(
        content_hash(b"decode"),
        NativeStageOperation::Decode { source },
    )
    .unwrap();
    let key = NativeStageKey {
        request_id: task.request_id.clone(),
        worker: WorkerLease {
            owner_id: "controlled".into(),
            term: 1,
        },
        generation: 1,
        stage_id: request.stage_id.clone(),
        attempt: 1,
        request_hash: request.request_hash.clone(),
        broker_session: "controlled".into(),
    };
    let stage = NativeStageRecord {
        key,
        request,
        output_path: "fixture-output.wav".into(),
        state: NativeStageState::Permitted,
        revision: 0,
        cancel_requested: false,
        artifact: None,
        stop: None,
    };
    stage.validate().unwrap();
    let bytes = serde_json::to_vec(&stage).unwrap();
    sql.execute("INSERT INTO native_stages(request_id,stage_id,attempt,generation,owner_id,owner_term,state,revision,record,record_hash,output_path) VALUES(?1,?2,1,1,'controlled',1,'permitted',0,?3,?4,'fixture-output.wav')",params![task.request_id,stage.key.stage_id,bytes,content_hash(&bytes)]).unwrap();
    assert!(stores.materials.remove_my_course(&remove).is_err());
    assert!(stores
        .materials
        .get(&original.material_id)
        .unwrap()
        .is_some());
    assert!(!stores.queue.is_deleted(&remove.request.request_id).unwrap());
    assert_eq!(
        stores
            .queue
            .get(&task.request_id)
            .unwrap()
            .unwrap()
            .revision,
        cancelled.revision
    );
    sql.execute("DELETE FROM native_stages", []).unwrap();
    stores
        .queue
        .purge(&task.request_id, cancelled.revision)
        .unwrap();
    // An unlinked typed command is supplied by bootstrap, never parsed by storage.
    let (unlinked, _) = job(&stores, 32, None, false);
    let mut typed = remove;
    typed.related_jobs.push(CourseRemovalJob {
        request_id: unlinked.request_id,
        revision: 0,
    });
    assert!(format!(
        "{:?}",
        stores.materials.remove_my_course(&typed).unwrap_err()
    )
    .contains("course_busy"));
}

#[test]
fn reading_only_courses_are_removed_and_unowned_media_are_retained_explicitly() {
    let stores = SqliteStores::memory().unwrap();
    reading(&stores, "legacy-reading-id");
    reading(&stores, "another-reading");
    let removed = stores
        .materials
        .remove_my_course(&mutation(40, "legacy-reading-id"))
        .unwrap();
    assert!(!removed.replayed);
    assert!(stores
        .materials
        .get_reading("legacy-reading-id")
        .unwrap()
        .is_none());
    assert!(stores
        .materials
        .get_reading("another-reading")
        .unwrap()
        .is_some());
    let original = material("borrowed");
    stores.materials.put(&original).unwrap();
    media(&stores, &original, Path::new("borrowed-original.wav"));
    let removed = stores
        .materials
        .remove_my_course(&mutation(41, &original.material_id))
        .unwrap();
    assert_eq!(removed.receipt.retained_unowned_files, 1);
    assert!(removed.cleanup.cleanup_files.is_empty());
}

#[test]
fn transaction_failure_restores_course_learning_jobs_receipts_and_uuid_identities() {
    let path = path();
    let stores = SqliteStores::open(&path).unwrap();
    let original = material("rollback");
    stores.materials.put(&original).unwrap();
    let sql = Connection::open(&path).unwrap();
    add_learning(&sql, &original, 50);
    let (task, _) = job(&stores, 51, Some(&original.material_id), true);
    result(&stores, 52, &original.material_id);
    let tables = [
        "materials",
        "sentences",
        "processing_jobs",
        "processing_job_metadata",
        "processing_commands",
        "idempotency_keys",
        "processing_request_identities",
        "practice_events",
        "learning_results",
        "srs_records",
        "wrong_words",
        "study_daily_usage",
        "job_purge_cleanup",
    ];
    let before: Vec<_> = tables.iter().map(|table| rows(&sql, table)).collect();
    sql.execute_batch("CREATE TRIGGER abort_course_delete BEFORE DELETE ON materials BEGIN SELECT RAISE(ABORT,'controlled final rollback'); END;").unwrap();
    let remove = mutation(53, &original.material_id);
    assert!(stores.materials.remove_my_course(&remove).is_err());
    assert_eq!(
        tables
            .iter()
            .map(|table| rows(&sql, table))
            .collect::<Vec<_>>(),
        before
    );
    assert!(stores
        .materials
        .course_removal(&remove.request)
        .unwrap()
        .is_none());
    assert!(!stores.queue.is_deleted(&task.request_id).unwrap());
    sql.execute_batch("DROP TRIGGER abort_course_delete;")
        .unwrap();
    assert!(!stores.materials.remove_my_course(&remove).unwrap().replayed);
}

#[test]
fn changed_delete_uuid_cross_operation_and_unrelated_file_assertions_are_rejected() {
    let path = path();
    let stores = SqliteStores::open(&path).unwrap();
    let original = material("identity");
    let other = material("other");
    stores.materials.put(&original).unwrap();
    stores.materials.put(&other).unwrap();
    let owned = path.with_extension("owned.wav");
    media(&stores, &original, &owned);
    let remove = mutation(60, &original.material_id);
    let mut wrong = remove.clone();
    wrong.owned_files.push(JobCleanupFile {
        path: path
            .with_extension("unrelated.txt")
            .to_string_lossy()
            .into(),
        owned_root: path.parent().unwrap().to_string_lossy().into(),
    });
    assert!(stores.materials.remove_my_course(&wrong).is_err());
    assert!(stores
        .materials
        .get(&original.material_id)
        .unwrap()
        .is_some());
    stores
        .idempotency
        .begin(&uuid(61), "unrelated-global-settings", 100)
        .unwrap();
    assert!(stores
        .materials
        .remove_my_course(&mutation(61, &original.material_id))
        .is_err());
    let mut accepted = remove.clone();
    accepted.owned_files.push(JobCleanupFile {
        path: owned.to_string_lossy().into(),
        owned_root: owned.parent().unwrap().to_string_lossy().into(),
    });
    let removed = stores.materials.remove_my_course(&accepted).unwrap();
    assert_eq!(removed.cleanup.cleanup_files.len(), 1);
    assert_eq!(removed.receipt.retained_unowned_files, 0);
    let mut changed = remove.clone();
    changed.request.material_id = other.material_id.clone();
    assert!(stores.materials.remove_my_course(&changed).is_err());
    changed = remove;
    changed.request.now_ms += 1;
    assert!(stores.materials.course_removal(&changed.request).is_err());
    assert!(stores.materials.get(&other.material_id).unwrap().is_some());
}

#[test]
fn accepted_input_media_are_exact_cleanup_candidates_and_external_video_survives_reopen() {
    let path = path();
    let stores = SqliteStores::open(&path).unwrap();
    let original = material("paired-rendered-media");
    stores.materials.put(&original).unwrap();
    let mut assets = accepted_media(&stores, &original, 70);
    let external = path.with_extension("original.mp4");
    std::fs::write(&external, b"external original video").unwrap();
    assets.source_media_path = Some(external.to_string_lossy().into_owned());
    stores.materials.save_media_assets(&assets).unwrap();
    let remove = mutation(71, &original.material_id);
    let outcome = stores.materials.remove_my_course(&remove).unwrap();
    assert_eq!(outcome.receipt.retained_unowned_files, 1);
    let candidates: Vec<_> = outcome
        .cleanup
        .cleanup_files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    let expected: std::collections::BTreeSet<_> = [
        assets.raw_audio_path.as_str(),
        assets.clean_audio_path.as_str(),
    ]
    .into_iter()
    .collect();
    assert_eq!(
        candidates
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>(),
        expected
    );
    for file in &outcome.cleanup.cleanup_files {
        assert!(Path::new(&file.path).starts_with(&file.owned_root));
        assert!(file.owned_root.ends_with(".sqlite.inputs"));
        assert!(Path::new(&file.path).is_file());
    }
    assert_eq!(
        std::fs::read(&external).unwrap(),
        b"external original video"
    );
    let sql = Connection::open(&path).unwrap();
    let receipt = rows(&sql, "processing_commands");
    drop(sql);
    drop(stores);
    let reopened = SqliteStores::open(&path).unwrap();
    let replay = reopened
        .materials
        .course_removal(&remove.request)
        .unwrap()
        .unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.receipt, outcome.receipt);
    assert_eq!(replay.cleanup.cleanup_files, outcome.cleanup.cleanup_files);
    assert_eq!(
        rows(&Connection::open(&path).unwrap(), "processing_commands"),
        receipt
    );
    assert_eq!(
        std::fs::read(&external).unwrap(),
        b"external original video"
    );
}

#[test]
fn shared_accepted_media_remain_protected_until_the_last_course_is_removed() {
    let path = path();
    let stores = SqliteStores::open(&path).unwrap();
    let first = material("first-shared-owner");
    let other = material("other-shared-owner");
    stores.materials.put(&first).unwrap();
    stores.materials.put(&other).unwrap();
    let assets = accepted_media(&stores, &first, 72);
    let shared = MediaAssets {
        material_id: other.material_id.clone(),
        ..assets.clone()
    };
    stores.materials.save_media_assets(&shared).unwrap();
    let outcome = stores
        .materials
        .remove_my_course(&mutation(73, &first.material_id))
        .unwrap();
    assert_eq!(outcome.cleanup.cleanup_files.len(), 2);
    assert_eq!(outcome.receipt.retained_unowned_files, 0);
    assert_eq!(
        stores.materials.media_assets(&other.material_id).unwrap(),
        Some(shared)
    );
    let protected = stores.queue.cleanup_protected_paths().unwrap();
    for file in &outcome.cleanup.cleanup_files {
        assert!(protected.contains(&file.path));
        assert!(Path::new(&file.path).is_file());
    }
    let last = stores
        .materials
        .remove_my_course(&mutation(74, &other.material_id))
        .unwrap();
    assert_eq!(last.cleanup.cleanup_files, outcome.cleanup.cleanup_files);
    let protected = stores.queue.cleanup_protected_paths().unwrap();
    assert!(last
        .cleanup
        .cleanup_files
        .iter()
        .all(|file| !protected.contains(&file.path)));
}

#[test]
fn input_media_ownership_rejects_external_prefix_root_relative_and_traversal_paths() {
    let path = path();
    let stores = SqliteStores::open(&path).unwrap();
    let accepted = stores
        .idempotency
        .begin_file_command(&uuid(75), &content_hash(b"input ownership"), 100)
        .unwrap();
    let input_root = Path::new(&accepted.directory).parent().unwrap();
    let sibling_prefix =
        PathBuf::from(format!("{}-external", input_root.display())).join("original.wav");
    let outside = path.with_extension("external-original.wav");
    std::fs::create_dir_all(sibling_prefix.parent().unwrap()).unwrap();
    std::fs::write(&sibling_prefix, b"sibling source").unwrap();
    std::fs::write(&outside, b"external source").unwrap();
    for (index, rejected) in [
        sibling_prefix.clone(),
        outside.clone(),
        input_root.to_path_buf(),
        PathBuf::from("relative-original.wav"),
        input_root.join("..").join(outside.file_name().unwrap()),
        input_root.join("invalid\0-original.wav"),
    ]
    .into_iter()
    .enumerate()
    {
        let original = material(&format!("rejected-owned-path-{index}"));
        stores.materials.put(&original).unwrap();
        media(&stores, &original, &rejected);
        let outcome = stores
            .materials
            .remove_my_course(&mutation(80 + index as u64, &original.material_id))
            .unwrap();
        assert!(outcome.cleanup.cleanup_files.is_empty(), "{rejected:?}");
        assert_eq!(outcome.receipt.retained_unowned_files, 1);
    }
    assert_eq!(std::fs::read(&sibling_prefix).unwrap(), b"sibling source");
    assert_eq!(std::fs::read(&outside).unwrap(), b"external source");
}
