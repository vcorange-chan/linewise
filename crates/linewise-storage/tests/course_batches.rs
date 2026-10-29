//! Private SQLite publication fixtures. No API, model or user database.
use linewise_core::{
    cachekey::content_hash,
    course_batch_publication::*,
    course_batches::CourseBatchPlan,
    course_deletion::{CourseRemovalJob, CourseRemovalMutation, RemoveMyCourseRequest},
    execution::{Checkpoint, Material, MediaAssets, SentenceAnalysis, SentenceChoice},
    mute::{MuteSpans, ProcessedAudioContract},
    ports::{StorageError, StoreBundle},
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
    DispatchStep, Subtitle, SubtitleCue,
};
use linewise_storage::SqliteStores;
use rusqlite::{types::Value, Connection};
fn uuid(n: u64) -> String {
    format!("019a0000-0000-7000-8000-{n:012x}")
}
fn path() -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "linewise-batch-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}
fn material(plan: &CourseBatchPlan, count: usize) -> Material {
    let raw = Subtitle {
        lang: "en".into(),
        cues: (0..count)
            .map(|i| SubtitleCue {
                id: i as u64,
                start_ms: i as u64 * 600_000 + 100,
                end_ms: i as u64 * 600_000 + 900,
                end_estimated: false,
                text: format!("Retained sentence {i}."),
                words: vec![],
            })
            .collect(),
    };
    Material {
        material_id: plan.course_id().unwrap(),
        source_hash: plan.source_hash.clone(),
        processing_fingerprint: plan.id().unwrap(),
        sentences: linewise_core::segment_cues(
            &raw.cues,
            &(0..count).map(|i| vec![i]).collect::<Vec<_>>(),
        )
        .unwrap(),
        raw: raw.clone(),
        linear: raw,
    }
}
fn analyses(m: &Material, start: usize) -> Vec<SentenceAnalysis> {
    m.sentence_ids()
        .into_iter()
        .skip(start)
        .map(|sentence_id| SentenceAnalysis {
            word_timing_policy: None,
            sentence_id,
            translation_source_hash: None,
            script: None,
            target_language: "zh".into(),
            translation: "Retained translation".into(),
            fallback_reason: None,
        })
        .collect()
}
fn evidence(stores: &StoreBundle) -> CourseBatchRawEvidence {
    let task_id = "durable-asr-batch".to_owned();
    let request_hash = content_hash(b"immutable-asr");
    let response_hash = content_hash(b"original-wire");
    if let Some(raw) = stores.checkpoints.raw_response(&task_id).unwrap() {
        assert_eq!(raw, b"original-wire");
        return CourseBatchRawEvidence {
            task_id,
            request_hash,
            response_hash,
        };
    }
    for step in [DispatchStep::Dispatched, DispatchStep::Sent] {
        stores
            .checkpoints
            .save(&Checkpoint {
                task_id: task_id.clone(),
                request_hash: request_hash.clone(),
                step,
                response_hash: None,
            })
            .unwrap()
    }
    stores
        .checkpoints
        .save_response(
            &Checkpoint {
                task_id: task_id.clone(),
                request_hash: request_hash.clone(),
                step: DispatchStep::ResponsePersisted,
                response_hash: Some(response_hash.clone()),
            },
            b"original-wire",
        )
        .unwrap();
    CourseBatchRawEvidence {
        task_id,
        request_hash,
        response_hash,
    }
}
fn seed(stores: &StoreBundle, n: u64) -> CourseBatchAppendMutation {
    seed_with_payload(stores, n, b"{}".to_vec())
}
fn seed_with_payload(stores: &StoreBundle, n: u64, payload: Vec<u8>) -> CourseBatchAppendMutation {
    seed_with_audio_operation(stores, n, payload, ProcessingOperation::AudioSource)
}
fn seed_with_audio_operation(
    stores: &StoreBundle,
    n: u64,
    payload: Vec<u8>,
    operation: ProcessingOperation,
) -> CourseBatchAppendMutation {
    let plan = CourseBatchPlan::new(
        content_hash(b"whole-sealed-media"),
        "batch-fixture-provider".into(),
        1_200_000,
    )
    .unwrap();

    let parent = NewProcessingJob {
        request_id: uuid(n),
        operation,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: plan.processing_identity.clone(),
        file_envelope: None,
        created_at_ms: 100,
    };
    stores
        .queue
        .enqueue_named(&parent, None, Some("My full lecture.mp4"), None)
        .unwrap();
    let worker = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            format!("batch-worker-{n}"),
        ))
        .unwrap();
    let active = stores.queue.claim_next(&worker).unwrap().unwrap();
    let next_material = material(&plan, 1);
    let initial_media = MediaAssets {
        acoustic_media_identity: None,
        acoustic_boundaries: None,
        source_media_path: Some("sealed-source.mp4".into()),
        material_id: next_material.material_id.clone(),
        raw_audio_path: "sealed-original.wav".into(),
        clean_audio_path: "sealed-original.wav".into(),
        rendered_sha256: content_hash(b"pcm"),
        contract: ProcessedAudioContract {
            source_pcm_samples: 19_200_000,
            rendered_pcm_samples: 19_200_000,
            sample_rate_hz: 16_000,
            mute_spans: MuteSpans::default(),
        },
    };
    CourseBatchAppendMutation {
        parent_request_id: parent.request_id,
        worker,
        generation: active.generation,
        plan,
        batch_index: 0,
        expected_next_index: 0,
        new_analyses: analyses(&next_material, 0),
        next_material,
        initial_media: Some(initial_media),
        raw_evidence: vec![evidence(stores)],
        local_chunk_evidence: None,
        prepared_media: None,
    }
}
fn next(first: &CourseBatchAppendMutation) -> CourseBatchAppendMutation {
    let mut m = first.clone();
    m.batch_index = 1;
    m.expected_next_index = 1;
    m.next_material = material(&m.plan, 2);
    m.new_analyses = analyses(&m.next_material, 1);
    m.initial_media = None;
    m
}
fn rows(sql: &Connection, table: &str) -> Vec<Vec<Value>> {
    let mut q = sql
        .prepare(&format!("SELECT * FROM {table} ORDER BY 1"))
        .unwrap();
    let count = q.column_count();
    q.query_map([], |r| (0..count).map(|i| r.get(i)).collect())
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}
#[test]
fn first_batch_is_visible_and_append_keeps_old_learning_choices_media_and_analysis() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let a = seed(&s, 9101);
    let first = s.materials.append_course_batch(&a).unwrap();
    assert!(!first.replayed);
    assert_eq!(s.materials.list().unwrap(), vec![a.next_material.clone()]);
    let running = s.queue.overview().unwrap();
    assert_eq!(
        running.jobs[0].material_id.as_deref(),
        Some(a.next_material.material_id.as_str())
    );
    assert_eq!(running.jobs[0].state, linewise_core::TaskLifecycle::Active);
    assert_eq!(
        s.materials
            .display_name(&a.next_material.material_id)
            .unwrap()
            .as_deref(),
        Some("My full lecture.mp4")
    );
    assert_eq!(
        s.queue
            .display(&a.parent_request_id)
            .unwrap()
            .unwrap()
            .material_id
            .as_deref(),
        Some(a.next_material.material_id.as_str())
    );
    let sql = Connection::open(&p).unwrap();
    let id = &a.next_material.sentence_ids()[0];
    s.materials
        .save_sentence_choice(&SentenceChoice {
            playback_bounds: None,
            sentence_id: id.clone(),
            restored: true,
            adopted_ungrounded: false,
        })
        .unwrap();
    sql.execute(
        "INSERT INTO srs_records VALUES(?1,1,1,0,1,100,1000,100)",
        [id],
    )
    .unwrap();
    sql.execute("INSERT INTO wrong_words VALUES(?1,'word','{}')", [id])
        .unwrap();
    sql.execute(
        "INSERT INTO playback_bookmarks VALUES(?1,'{\"position_ms\":555}')",
        [&a.next_material.material_id],
    )
    .unwrap();
    let tables = [
        "srs_records",
        "wrong_words",
        "playback_bookmarks",
        "sentence_choices",
        "material_media",
    ];
    let before: Vec<_> = tables.iter().map(|t| rows(&sql, t)).collect();
    let old_analysis = rows(&sql, "sentence_analysis");
    let old_sentences = rows(&sql, "sentences");
    let b = next(&a);
    let result = s.materials.append_course_batch(&b).unwrap();
    assert_eq!(result.receipt.published_batches, 2);
    assert_eq!(result.receipt.sentence_count, 2);
    for (table, before) in tables.iter().zip(before) {
        assert_eq!(rows(&sql, table), before, "{table}")
    }
    assert!(rows(&sql, "sentence_analysis").contains(&old_analysis[0]));
    assert!(rows(&sql, "sentences").contains(&old_sentences[0]));
    assert_eq!(
        s.materials.get(&a.next_material.material_id).unwrap(),
        Some(b.next_material)
    );
    assert_eq!(
        s.queue
            .get(&a.parent_request_id)
            .unwrap()
            .unwrap()
            .generation,
        a.generation
    );
    drop(s);
    let cold = SqliteStores::open(&p).unwrap();
    assert_eq!(
        cold.materials
            .course_batch_cursor(&a.next_material.material_id)
            .unwrap()
            .unwrap()
            .next_index,
        2
    );
}
#[test]
fn replay_of_old_batch_does_not_replace_new_prefix_and_changed_replay_conflicts() {
    let s = SqliteStores::memory().unwrap();
    let a = seed(&s, 9102);
    let original = s.materials.append_course_batch(&a).unwrap();
    let b = next(&a);
    s.materials.append_course_batch(&b).unwrap();
    let replay = s.materials.append_course_batch(&a).unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.receipt, original.receipt);
    assert_eq!(
        s.materials.get(&b.next_material.material_id).unwrap(),
        Some(b.next_material)
    );
    let mut changed = a;
    changed.new_analyses[0].translation = "changed".into();
    assert!(matches!(
        s.materials.append_course_batch(&changed),
        Err(StorageError::Conflict(_))
    ));
}
#[test]
fn active_scope_plan_cursor_and_published_prefix_are_fenced() {
    let s = SqliteStores::memory().unwrap();
    let a = seed(&s, 9103);
    s.materials.append_course_batch(&a).unwrap();
    let b = next(&a);
    let mut variants = vec![];
    let mut m = b.clone();
    m.generation += 1;
    variants.push(m);
    let mut m = b.clone();
    m.worker.owner_id = "stale".into();
    variants.push(m);
    let mut m = b.clone();
    m.expected_next_index = 0;
    variants.push(m);
    let mut m = b.clone();
    m.next_material.raw.cues[0].text = "replaced original".into();
    variants.push(m);
    let mut m = b.clone();
    m.plan.processing_identity = "different-provider".into();
    variants.push(m);
    for m in variants {
        assert!(s.materials.append_course_batch(&m).is_err())
    }
    assert_eq!(
        s.materials
            .course_batch_cursor(&a.next_material.material_id)
            .unwrap()
            .unwrap()
            .next_index,
        1
    );
}
#[test]
fn cancellation_keeps_published_prefix_and_refuses_late_new_batch() {
    let s = SqliteStores::memory().unwrap();
    let a = seed(&s, 9104);
    s.materials.append_course_batch(&a).unwrap();
    let active = s.queue.get(&a.parent_request_id).unwrap().unwrap();
    let stopping = s
        .queue
        .cancel(&a.parent_request_id, active.revision)
        .unwrap();
    assert!(s.materials.append_course_batch(&next(&a)).is_err());
    s.queue
        .settle_cancel(
            &a.worker,
            &a.parent_request_id,
            a.generation,
            stopping.revision,
        )
        .unwrap();
    assert_eq!(
        s.materials.get(&a.next_material.material_id).unwrap(),
        Some(a.next_material.clone())
    );
    assert!(s.materials.append_course_batch(&a).unwrap().replayed);
}
#[test]
fn missing_or_tampered_original_evidence_cannot_publish() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let mut a = seed(&s, 9105);
    a.raw_evidence[0].task_id = "missing".into();
    assert!(s.materials.append_course_batch(&a).is_err());
    a.raw_evidence[0].task_id = "durable-asr-batch".into();
    let sql = Connection::open(&p).unwrap();
    sql.execute(
        "UPDATE raw_responses SET bytes=?1",
        [b"tampered".as_slice()],
    )
    .unwrap();
    assert!(s.materials.append_course_batch(&a).is_err());
    assert!(s.materials.list().unwrap().is_empty());
}
#[test]
fn late_receipt_write_failure_rolls_back_material_sentences_metadata_and_cursor() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let a = seed(&s, 9106);
    let sql = Connection::open(&p).unwrap();
    let metadata = rows(&sql, "processing_job_metadata");
    sql.execute_batch("CREATE TRIGGER reject_batch BEFORE INSERT ON course_batch_publications BEGIN SELECT RAISE(ABORT,'fixture publication failure'); END;").unwrap();
    assert!(s.materials.append_course_batch(&a).is_err());
    for t in [
        "materials",
        "sentences",
        "sentence_analysis",
        "material_media",
        "course_metadata",
        "course_batch_production",
        "course_batch_publications",
    ] {
        assert!(rows(&sql, t).is_empty(), "{t}")
    }
    assert_eq!(rows(&sql, "processing_job_metadata"), metadata);
    sql.execute_batch("DROP TRIGGER reject_batch;").unwrap();
    assert!(!s.materials.append_course_batch(&a).unwrap().replayed);
}
#[test]
fn deleted_course_rejects_old_append_and_old_deletion_replay_preserves_explicit_reimport() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let a = seed(&s, 9107);
    s.materials.append_course_batch(&a).unwrap();
    let active = s.queue.get(&a.parent_request_id).unwrap().unwrap();
    let stopping = s
        .queue
        .cancel(&a.parent_request_id, active.revision)
        .unwrap();
    let stopped = s
        .queue
        .settle_cancel(
            &a.worker,
            &a.parent_request_id,
            a.generation,
            stopping.revision,
        )
        .unwrap();
    let removal = CourseRemovalMutation {
        request: RemoveMyCourseRequest {
            request_id: uuid(9110),
            material_id: a.next_material.material_id.clone(),
            now_ms: 100,
        },
        related_jobs: vec![CourseRemovalJob {
            request_id: a.parent_request_id.clone(),
            revision: stopped.revision,
        }],
        owned_files: vec![],
    };
    s.materials.remove_my_course(&removal).unwrap();
    assert!(s
        .materials
        .course_batch_cursor(&a.next_material.material_id)
        .unwrap()
        .is_none());
    assert!(s.materials.append_course_batch(&a).is_err());
    // The provider original is shared and still durable after local course deletion.
    let mut b = a.clone();

    let payload = b"{}".to_vec();
    let command = NewProcessingJob {
        request_id: uuid(9108),
        operation: ProcessingOperation::AudioSource,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: b.plan.processing_identity.clone(),
        file_envelope: None,
        created_at_ms: 100,
    };
    s.queue.enqueue(&command, None).unwrap();
    let active = s.queue.claim_next(&b.worker).unwrap().unwrap();
    b.parent_request_id = command.request_id;
    b.generation = active.generation;
    s.materials.append_course_batch(&b).unwrap();
    assert!(s.materials.remove_my_course(&removal).unwrap().replayed);
    assert_eq!(
        s.materials.get(&b.next_material.material_id).unwrap(),
        Some(b.next_material)
    );
    assert!(s.materials.append_course_batch(&a).is_err());
}
#[test]
fn task_purge_keeps_course_but_fences_old_batch_callbacks() {
    let s = SqliteStores::memory().unwrap();
    let a = seed(&s, 9109);
    s.materials.append_course_batch(&a).unwrap();
    let active = s.queue.get(&a.parent_request_id).unwrap().unwrap();
    let stopping = s
        .queue
        .cancel(&a.parent_request_id, active.revision)
        .unwrap();
    let stopped = s
        .queue
        .settle_cancel(
            &a.worker,
            &a.parent_request_id,
            a.generation,
            stopping.revision,
        )
        .unwrap();
    s.queue
        .purge(&a.parent_request_id, stopped.revision)
        .unwrap();
    assert_eq!(
        s.materials.get(&a.next_material.material_id).unwrap(),
        Some(a.next_material.clone())
    );
    assert_eq!(
        s.materials
            .course_batch_cursor(&a.next_material.material_id)
            .unwrap()
            .unwrap()
            .next_index,
        1
    );
    assert!(s.materials.append_course_batch(&a).is_err());
}
#[test]
fn schema24_upgrade_retains_stage_progress_and_command_bytes() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let a = seed(&s, 9111);
    let sql = Connection::open(&p).unwrap();
    sql.execute("UPDATE processing_job_metadata SET progress_json='historical diagnostic' WHERE request_id=?1",[&a.parent_request_id]).unwrap();
    let command: Vec<u8> = sql
        .query_row(
            "SELECT command FROM processing_jobs WHERE request_id=?1",
            [&a.parent_request_id],
            |r| r.get(0),
        )
        .unwrap();
    drop(s);
    sql.execute_batch("DROP TABLE manual_structure_revisions; DROP TABLE processing_text_stream_parts; DROP TABLE course_batch_publications; DROP TABLE course_batch_production; PRAGMA user_version=24;").unwrap();
    let upgraded = SqliteStores::open(&p).unwrap();
    assert_eq!(
        sql.pragma_query_value::<u32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        27
    );
    let after:(Vec<u8>,String)=sql.query_row("SELECT command,progress_json FROM processing_jobs JOIN processing_job_metadata USING(request_id) WHERE request_id=?1",[&a.parent_request_id],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
    assert_eq!(after, (command, "historical diagnostic".into()));
    assert!(upgraded
        .materials
        .course_batch_cursor(&a.next_material.material_id)
        .unwrap()
        .is_none());
    drop(upgraded);
    sql.pragma_update(None, "user_version", 28).unwrap();
    assert!(SqliteStores::open(&p).is_err());
}
#[test]
fn a_replaced_global_worker_cannot_append_even_before_recovery_rewrites_job_state() {
    let s = SqliteStores::memory().unwrap();
    let a = seed(&s, 9112);
    s.materials.append_course_batch(&a).unwrap();
    s.queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "replacement-owner".into(),
        ))
        .unwrap();
    assert!(s.materials.append_course_batch(&next(&a)).is_err());
    assert_eq!(
        s.materials
            .course_batch_cursor(&a.next_material.material_id)
            .unwrap()
            .unwrap()
            .next_index,
        1
    );
    assert!(s.materials.append_course_batch(&a).unwrap().replayed);
}
#[test]
fn initial_media_must_be_full_original_and_later_batches_cannot_replace_it() {
    let s = SqliteStores::memory().unwrap();
    let a = seed(&s, 9113);
    let mut wrong = a.clone();
    wrong.initial_media.as_mut().unwrap().clean_audio_path = "rewritten.wav".into();
    assert!(s.materials.append_course_batch(&wrong).is_err());
    let mut wrong = a.clone();
    wrong
        .initial_media
        .as_mut()
        .unwrap()
        .contract
        .source_pcm_samples = 16000;
    wrong
        .initial_media
        .as_mut()
        .unwrap()
        .contract
        .rendered_pcm_samples = 16000;
    assert!(s.materials.append_course_batch(&wrong).is_err());
    assert!(s.materials.list().unwrap().is_empty());
    s.materials.append_course_batch(&a).unwrap();
    let mut later = next(&a);
    later.initial_media = a.initial_media.clone();
    later.initial_media.as_mut().unwrap().source_media_path = Some("changed.mp4".into());
    assert!(s.materials.append_course_batch(&later).is_err());
    assert_eq!(
        s.materials
            .course_batch_cursor(&a.next_material.material_id)
            .unwrap()
            .unwrap()
            .next_index,
        1
    );
}

fn analysis_update(
    stores: &StoreBundle,
    parent: &CourseBatchAppendMutation,
) -> CourseBatchAnalysisMutation {
    let material = stores
        .materials
        .get(&parent.next_material.material_id)
        .unwrap()
        .unwrap();
    let cursor = stores
        .materials
        .course_batch_cursor(&material.material_id)
        .unwrap()
        .unwrap();
    let updates = material
        .sentence_ids()
        .iter()
        .zip(&material.sentences)
        .map(|(id, sentence)| {
            let expected = stores.materials.analysis(id).unwrap().unwrap();
            let mut next = expected.clone();
            next.target_language = "zh".into();
            next.translation = format!("Translated original: {}", sentence.raw_text);
            next.translation_source_hash = Some(content_hash(sentence.raw_text.as_bytes()));
            next.fallback_reason =
                Some("Optional cleanup not adopted; original text and audio retained".into());
            CourseBatchAnalysisUpdate { expected, next }
        })
        .collect();
    CourseBatchAnalysisMutation {
        parent_request_id: parent.parent_request_id.clone(),
        worker: parent.worker.clone(),
        generation: parent.generation,
        material_id: material.material_id,
        expected_prefix_hash: cursor.prefix_hash,
        updates,
    }
}
#[test]
fn prefix_analysis_cas_preserves_original_media_cursor_learning_and_same_value_replay() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let a = seed(&s, 9201);
    s.materials.append_course_batch(&a).unwrap();
    let update = analysis_update(&s, &a);
    let id = &update.updates[0].expected.sentence_id;
    let sql = Connection::open(&p).unwrap();
    sql.execute(
        "INSERT INTO practice_events VALUES('kept-practice',?1,?2,'{}')",
        rusqlite::params![a.next_material.material_id, id],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO srs_records VALUES(?1,1,1,0,1,100,1000,100)",
        [id],
    )
    .unwrap();
    sql.execute("INSERT INTO wrong_words VALUES(?1,'kept','{}')", [id])
        .unwrap();
    sql.execute(
        "INSERT INTO playback_bookmarks VALUES(?1,'{\"position_ms\":555}')",
        [&a.next_material.material_id],
    )
    .unwrap();
    let tables = [
        "materials",
        "sentences",
        "material_media",
        "course_batch_production",
        "course_batch_publications",
        "practice_events",
        "srs_records",
        "wrong_words",
        "playback_bookmarks",
        "sentence_choices",
        "processing_jobs",
        "processing_job_metadata",
        "raw_responses",
        "tasks",
        "checkpoints",
    ];
    let before = tables
        .iter()
        .map(|table| rows(&sql, table))
        .collect::<Vec<_>>();
    let result = s.materials.publish_course_batch_analyses(&update).unwrap();
    assert_eq!(result.updated_sentence_ids, vec![id.clone()]);
    assert!(result.conflicted_sentence_ids.is_empty());
    for (table, before) in tables.iter().zip(before) {
        assert_eq!(rows(&sql, table), before, "{table}");
    }
    assert_eq!(
        s.materials.analysis(id).unwrap(),
        Some(update.updates[0].next.clone())
    );
    sql.execute_batch("CREATE TRIGGER reject_analysis_rewrite BEFORE UPDATE ON sentence_analysis BEGIN SELECT RAISE(ABORT,'unexpected duplicate write'); END;").unwrap();
    assert_eq!(
        s.materials.publish_course_batch_analyses(&update).unwrap(),
        result
    );
    drop(s);
    let cold = SqliteStores::open(&p).unwrap();
    assert_eq!(
        cold.materials.analysis(id).unwrap(),
        Some(update.updates[0].next.clone())
    );
    assert_eq!(
        cold.materials
            .course_batch_cursor(&a.next_material.material_id)
            .unwrap()
            .unwrap()
            .next_index,
        1
    );
}
#[test]
fn prefix_analysis_cas_skips_user_analysis_and_still_updates_uncontested_sentence() {
    let s = SqliteStores::memory().unwrap();
    let a = seed(&s, 9202);
    s.materials.append_course_batch(&a).unwrap();
    s.materials.append_course_batch(&next(&a)).unwrap();
    let update = analysis_update(&s, &a);
    let mut user = update.updates[0].expected.clone();
    user.translation = "User's own translation".into();
    s.materials.save_analysis(&user).unwrap();
    let result = s.materials.publish_course_batch_analyses(&update).unwrap();
    assert_eq!(
        result.conflicted_sentence_ids,
        vec![user.sentence_id.clone()]
    );
    assert_eq!(
        result.updated_sentence_ids,
        vec![update.updates[1].next.sentence_id.clone()]
    );
    assert_eq!(s.materials.analysis(&user.sentence_id).unwrap(), Some(user));
    assert_eq!(
        s.materials
            .analysis(&update.updates[1].next.sentence_id)
            .unwrap(),
        Some(update.updates[1].next.clone())
    );
}
#[test]
fn prefix_analysis_cas_preserves_explicit_user_choices() {
    for restored in [true, false] {
        let s = SqliteStores::memory().unwrap();
        let a = seed(&s, 9203);
        s.materials.append_course_batch(&a).unwrap();
        let update = analysis_update(&s, &a);
        let id = &update.updates[0].expected.sentence_id;
        let choice = SentenceChoice {
            playback_bounds: None,
            sentence_id: id.clone(),
            restored,
            adopted_ungrounded: !restored,
        };
        s.materials.save_sentence_choice(&choice).unwrap();
        let result = s.materials.publish_course_batch_analyses(&update).unwrap();
        assert!(result.updated_sentence_ids.is_empty());
        assert_eq!(result.conflicted_sentence_ids, vec![id.clone()]);
        assert_eq!(
            s.materials.analysis(id).unwrap(),
            Some(update.updates[0].expected.clone())
        );
        assert_eq!(s.materials.sentence_choice(id).unwrap(), Some(choice));
    }
}
#[test]
fn prefix_analysis_cas_fences_stale_prefix_owner_generation_and_worker_term() {
    let s = SqliteStores::memory().unwrap();
    let a = seed(&s, 9204);
    s.materials.append_course_batch(&a).unwrap();
    let update = analysis_update(&s, &a);
    let mut variants = vec![];
    let mut v = update.clone();
    v.parent_request_id = uuid(9299);
    variants.push(v);
    let mut v = update.clone();
    v.worker.owner_id = "other".into();
    variants.push(v);
    let mut v = update.clone();
    v.generation += 1;
    variants.push(v);
    let mut v = update.clone();
    v.expected_prefix_hash = content_hash(b"stale");
    variants.push(v);
    for v in variants {
        assert!(s.materials.publish_course_batch_analyses(&v).is_err());
    }
    s.materials.append_course_batch(&next(&a)).unwrap();
    assert!(s.materials.publish_course_batch_analyses(&update).is_err());
    let refreshed = analysis_update(&s, &a);
    s.queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "replacement-analysis-owner".into(),
        ))
        .unwrap();
    assert!(s
        .materials
        .publish_course_batch_analyses(&refreshed)
        .is_err());
    assert_eq!(
        s.materials
            .analysis(&update.updates[0].expected.sentence_id)
            .unwrap(),
        Some(update.updates[0].expected.clone())
    );
}
#[test]
fn prefix_analysis_cas_cannot_write_after_cancel_purge_or_course_delete() {
    let s = SqliteStores::memory().unwrap();
    let a = seed(&s, 9205);
    s.materials.append_course_batch(&a).unwrap();
    let update = analysis_update(&s, &a);
    let active = s.queue.get(&a.parent_request_id).unwrap().unwrap();
    let stopping = s
        .queue
        .cancel(&a.parent_request_id, active.revision)
        .unwrap();
    assert!(s.materials.publish_course_batch_analyses(&update).is_err());
    let stopped = s
        .queue
        .settle_cancel(
            &a.worker,
            &a.parent_request_id,
            a.generation,
            stopping.revision,
        )
        .unwrap();
    assert!(s.materials.publish_course_batch_analyses(&update).is_err());
    s.queue
        .purge(&a.parent_request_id, stopped.revision)
        .unwrap();
    assert!(s.materials.publish_course_batch_analyses(&update).is_err());
    s.materials
        .remove_my_course(&CourseRemovalMutation {
            request: RemoveMyCourseRequest {
                request_id: uuid(9298),
                material_id: a.next_material.material_id.clone(),
                now_ms: 100,
            },
            related_jobs: vec![],
            owned_files: vec![],
        })
        .unwrap();
    assert!(s.materials.publish_course_batch_analyses(&update).is_err());
}
#[test]
fn prefix_analysis_cas_rejects_changed_script_wrong_text_hash_and_foreign_sentence_atomically() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let a = seed(&s, 9206);
    s.materials.append_course_batch(&a).unwrap();
    s.materials.append_course_batch(&next(&a)).unwrap();
    let update = analysis_update(&s, &a);
    let sql = Connection::open(&p).unwrap();
    let before = rows(&sql, "sentence_analysis");
    let mut invalid = update.clone();
    invalid.updates[0].next.script = Some(linewise_core::edit_script::EditScript::default());
    assert!(s.materials.publish_course_batch_analyses(&invalid).is_err());
    let mut invalid = update.clone();
    invalid.updates[1].next.translation_source_hash =
        Some(content_hash(b"different source sentence"));
    assert!(s.materials.publish_course_batch_analyses(&invalid).is_err());
    assert_eq!(rows(&sql, "sentence_analysis"), before);
    let mut invalid = update.clone();
    let foreign = "another-course:0-0:0".to_owned();
    invalid.updates[1].expected.sentence_id = foreign.clone();
    invalid.updates[1].next.sentence_id = foreign;
    assert!(s.materials.publish_course_batch_analyses(&invalid).is_err());
    assert_eq!(rows(&sql, "sentence_analysis"), before);
    let mut invalid = update.clone();
    invalid.updates.push(invalid.updates[0].clone());
    assert!(s.materials.publish_course_batch_analyses(&invalid).is_err());
    let mut invalid = update.clone();
    invalid.updates[0].next.translation.clear();
    assert!(s.materials.publish_course_batch_analyses(&invalid).is_err());
    assert_eq!(rows(&sql, "sentence_analysis"), before);
}
#[test]
fn prefix_analysis_cas_rolls_back_every_update_on_sql_failure() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let a = seed(&s, 9207);
    s.materials.append_course_batch(&a).unwrap();
    s.materials.append_course_batch(&next(&a)).unwrap();
    let update = analysis_update(&s, &a);
    let sql = Connection::open(&p).unwrap();
    let before = rows(&sql, "sentence_analysis");
    sql.execute_batch(&format!("CREATE TRIGGER reject_second_analysis BEFORE UPDATE ON sentence_analysis WHEN NEW.sentence_id='{}' BEGIN SELECT RAISE(ABORT,'fixture analysis failure'); END;",update.updates[1].next.sentence_id)).unwrap();
    assert!(s.materials.publish_course_batch_analyses(&update).is_err());
    assert_eq!(rows(&sql, "sentence_analysis"), before);
    sql.execute_batch("DROP TRIGGER reject_second_analysis;")
        .unwrap();
    assert_eq!(
        s.materials
            .publish_course_batch_analyses(&update)
            .unwrap()
            .updated_sentence_ids
            .len(),
        2
    );
}
#[test]
fn prefix_analysis_cas_does_not_recreate_a_removed_analysis_row() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let a = seed(&s, 9208);
    s.materials.append_course_batch(&a).unwrap();
    let update = analysis_update(&s, &a);
    let sql = Connection::open(&p).unwrap();
    let id = &update.updates[0].expected.sentence_id;
    sql.execute("DELETE FROM sentence_analysis WHERE sentence_id=?1", [id])
        .unwrap();
    let result = s.materials.publish_course_batch_analyses(&update).unwrap();
    assert!(result.updated_sentence_ids.is_empty());
    assert_eq!(result.conflicted_sentence_ids, vec![id.clone()]);
    assert!(s.materials.analysis(id).unwrap().is_none());
}

#[test]
fn prefix_analysis_cas_keeps_frozen_translation_target_and_rolls_back_mixed_targets() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let mut a = seed(&s, 9209);
    a.plan.preparation = Some(linewise_core::course_batches::CoursePreparationSpec {
        text_batch_recipe: None,
        batch_review: None,
        target_language: "zh".into(),
        translation_recipe:
            linewise_core::course_batches::PreparationTranslationRecipe::NeighborContextV1,
    });
    a.next_material = material(&a.plan, 1);
    a.new_analyses = analyses(&a.next_material, 0);
    a.initial_media.as_mut().unwrap().material_id = a.next_material.material_id.clone();
    s.materials.append_course_batch(&a).unwrap();
    s.materials.append_course_batch(&next(&a)).unwrap();
    let valid = analysis_update(&s, &a);
    let mut mixed = valid.clone();
    mixed.updates[1].next.target_language = "fr".into();
    let sql = Connection::open(&p).unwrap();
    let before = rows(&sql, "sentence_analysis");
    assert!(s.materials.publish_course_batch_analyses(&mixed).is_err());
    assert_eq!(rows(&sql, "sentence_analysis"), before);
    assert_eq!(
        s.materials
            .publish_course_batch_analyses(&valid)
            .unwrap()
            .updated_sentence_ids
            .len(),
        2
    );
}

fn prepared_mutation(
    stores: &StoreBundle,
    parent: &CourseBatchAppendMutation,
) -> linewise_core::execution::PreparedCourseMutation {
    let expected = stores
        .materials
        .review_snapshot(&parent.next_material.material_id)
        .unwrap()
        .unwrap();
    let expected_media = stores
        .materials
        .media_assets(&expected.material.material_id)
        .unwrap()
        .unwrap();
    let analyses = expected
        .material
        .sentence_ids()
        .iter()
        .zip(&expected.material.sentences)
        .zip(&expected.analyses)
        .map(|((id, sentence), old)| {
            let mut analysis = old.clone().unwrap();
            analysis.sentence_id = id.clone();
            analysis.target_language = "zh".into();
            analysis.translation = "Prepared translation".into();
            analysis.translation_source_hash = Some(content_hash(sentence.raw_text.as_bytes()));
            analysis
        })
        .collect();
    let mut next_media = expected_media.clone();
    next_media.clean_audio_path = "sealed-prepared-version.wav".into();
    next_media.rendered_sha256 = content_hash(b"prepared wav");
    linewise_core::execution::PreparedCourseMutation {
        parent_request_id: parent.parent_request_id.clone(),
        worker: parent.worker.clone(),
        generation: parent.generation,
        expected,
        expected_media: Some(expected_media),
        analyses,
        next_media: Some(next_media),
    }
}
fn spoken_parent(stores: &StoreBundle, n: u64) -> CourseBatchAppendMutation {
    let mut a = seed(stores, n);
    a.next_material.raw.cues[0].text = "Um hello.".into();
    a.next_material.raw.cues[0].words = vec![
        linewise_core::WordSpan {
            start_ms: 100,
            end_ms: 250,
            text: "Um".into(),
            confidence: None,
        },
        linewise_core::WordSpan {
            start_ms: 300,
            end_ms: 800,
            text: "hello".into(),
            confidence: None,
        },
    ];
    a.next_material.linear = a.next_material.raw.clone();
    a.next_material.sentences =
        linewise_core::segment_cues(&a.next_material.linear.cues, &[vec![0]]).unwrap();
    stores.materials.append_course_batch(&a).unwrap();
    let mut b = next(&a);
    b.next_material.raw.cues[0] = a.next_material.raw.cues[0].clone();
    b.next_material.linear.cues[0] = a.next_material.linear.cues[0].clone();
    b.next_material.sentences[0] = a.next_material.sentences[0].clone();
    stores.materials.append_course_batch(&b).unwrap();
    a
}
fn deleting_prepared(
    stores: &StoreBundle,
    parent: &CourseBatchAppendMutation,
) -> linewise_core::execution::PreparedCourseMutation {
    use linewise_core::edit_script::{EditOp, EditOpKind, EditScript, Reason, Span};
    let mut m = prepared_mutation(stores, parent);
    let script = EditScript {
        schema_version: 2,
        ops: vec![
            EditOp {
                op: EditOpKind::Delete,
                src_span: Span { start: 0, end: 3 },
                new_text: None,
                ts: Some(linewise_core::WordSpanRange {
                    from_word: 0,
                    to_word: 1,
                }),
                grounded: Some(true),
                reason: Some(Reason::Filler),
            },
            EditOp {
                op: EditOpKind::Keep,
                src_span: Span { start: 3, end: 9 },
                new_text: None,
                ts: None,
                grounded: None,
                reason: None,
            },
        ],
    };
    m.next_media.as_mut().unwrap().contract.mute_spans =
        linewise_core::mute::plan_mute(&m.expected.material.sentences[0], &script, 50)
            .unwrap()
            .mute_spans;
    m.analyses[0].script = Some(script);
    m.analyses[0].translation = "你好。".into();
    m.analyses[0].translation_source_hash = Some(content_hash(b"hello."));
    m
}
#[test]
fn prepared_publish_commits_text_audio_atomically_without_touching_source_choices_or_cursor() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let a = spoken_parent(&s, 9301);
    let m = deleting_prepared(&s, &a);
    let sql = Connection::open(&p).unwrap();
    let tables = [
        "materials",
        "sentences",
        "sentence_choices",
        "course_batch_production",
        "course_batch_publications",
        "processing_jobs",
        "processing_job_metadata",
        "raw_responses",
        "tasks",
        "checkpoints",
    ];
    let before = tables
        .iter()
        .map(|table| rows(&sql, table))
        .collect::<Vec<_>>();
    s.materials.publish_prepared_course(&m).unwrap();
    for (table, old) in tables.iter().zip(before) {
        assert_eq!(rows(&sql, table), old, "{table}");
    }
    assert_eq!(
        s.materials
            .media_assets(&m.next_media.as_ref().unwrap().material_id)
            .unwrap(),
        m.next_media.clone()
    );
    let snapshot = s
        .materials
        .review_snapshot(&m.next_media.as_ref().unwrap().material_id)
        .unwrap()
        .unwrap();
    assert_eq!(snapshot.material, m.expected.material);
    assert_eq!(snapshot.choices, m.expected.choices);
    assert_eq!(
        snapshot.analyses,
        m.analyses.iter().cloned().map(Some).collect::<Vec<_>>()
    );
    sql.execute_batch("CREATE TRIGGER reject_prepared_replay BEFORE UPDATE ON material_media BEGIN SELECT RAISE(ABORT,'unexpected duplicate'); END;").unwrap();
    s.materials.publish_prepared_course(&m).unwrap();
    drop(s);
    let cold = SqliteStores::open(&p).unwrap();
    assert_eq!(
        cold.materials
            .media_assets(&m.next_media.as_ref().unwrap().material_id)
            .unwrap(),
        m.next_media
    );
}
#[test]
fn prepared_publish_rolls_back_text_when_media_commit_fails() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let a = spoken_parent(&s, 9302);
    let m = deleting_prepared(&s, &a);
    let sql = Connection::open(&p).unwrap();
    let before = rows(&sql, "sentence_analysis");
    sql.execute_batch("CREATE TRIGGER reject_prepared_media BEFORE UPDATE ON material_media BEGIN SELECT RAISE(ABORT,'fixture media failure'); END;").unwrap();
    assert!(s.materials.publish_prepared_course(&m).is_err());
    assert_eq!(rows(&sql, "sentence_analysis"), before);
    assert_eq!(
        s.materials
            .media_assets(&m.expected_media.as_ref().unwrap().material_id)
            .unwrap(),
        m.expected_media
    );
}
#[test]
fn prepared_publish_snapshot_media_and_real_learning_conflicts_preserve_current_version() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let a = spoken_parent(&s, 9303);
    let m = deleting_prepared(&s, &a);
    let sql = Connection::open(&p).unwrap();
    let mut user = m.expected.analyses[0].clone().unwrap();
    user.translation = "User translation".into();
    s.materials.save_analysis(&user).unwrap();
    assert_eq!(
        s.materials.publish_prepared_course(&m).unwrap_err(),
        StorageError::Conflict("prepared_course.snapshot_changed".into())
    );
    s.materials
        .save_analysis(m.expected.analyses[0].as_ref().unwrap())
        .unwrap();
    let mut media = m.expected_media.as_ref().unwrap().clone();
    media.clean_audio_path = "user-selected.wav".into();
    s.materials.save_media_assets(&media).unwrap();
    assert_eq!(
        s.materials.publish_prepared_course(&m).unwrap_err(),
        StorageError::Conflict("prepared_course.media_changed".into())
    );
    s.materials
        .save_media_assets(m.expected_media.as_ref().unwrap())
        .unwrap();
    sql.execute(
        "INSERT INTO practice_events VALUES('arrived-practice',?1,?2,'{}')",
        rusqlite::params![m.expected.material.material_id, m.analyses[0].sentence_id],
    )
    .unwrap();
    assert_eq!(
        s.materials.publish_prepared_course(&m).unwrap_err(),
        StorageError::Conflict("prepared_course.learning_changed".into())
    );
    assert_eq!(
        s.materials
            .media_assets(&m.expected_media.as_ref().unwrap().material_id)
            .unwrap(),
        m.expected_media
    );
}
#[test]
fn prepared_publish_all_keep_script_does_not_change_learned_scoring_baseline() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let a = seed(&s, 9304);
    s.materials.append_course_batch(&a).unwrap();
    s.materials.append_course_batch(&next(&a)).unwrap();
    let mut m = prepared_mutation(&s, &a);
    m.analyses[0].script = Some(linewise_core::edit_script::EditScript::default());
    let sql = Connection::open(&p).unwrap();
    sql.execute(
        "INSERT INTO practice_events VALUES('kept-practice',?1,?2,'{}')",
        rusqlite::params![m.expected.material.material_id, m.analyses[0].sentence_id],
    )
    .unwrap();
    let before = rows(&sql, "practice_events");
    s.materials.publish_prepared_course(&m).unwrap();
    assert_eq!(rows(&sql, "practice_events"), before);
    assert_eq!(
        s.materials.analysis(&m.analyses[0].sentence_id).unwrap(),
        Some(m.analyses[0].clone())
    );
}
#[test]
fn prepared_publish_requires_final_batch_and_rejects_stale_owner_cancel_or_foreign_parent() {
    let s = SqliteStores::memory().unwrap();
    let a = seed(&s, 9305);
    s.materials.append_course_batch(&a).unwrap();
    let early = prepared_mutation(&s, &a);
    assert!(s.materials.publish_prepared_course(&early).is_err());
    s.materials.append_course_batch(&next(&a)).unwrap();
    let m = prepared_mutation(&s, &a);
    let mut bad = m.clone();
    bad.generation += 1;
    assert!(s.materials.publish_prepared_course(&bad).is_err());
    let mut bad = m.clone();
    bad.worker.owner_id = "other".into();
    assert!(s.materials.publish_prepared_course(&bad).is_err());
    let mut bad = m.clone();
    bad.parent_request_id = uuid(9399);
    assert!(s.materials.publish_prepared_course(&bad).is_err());
    let active = s.queue.get(&a.parent_request_id).unwrap().unwrap();
    s.queue
        .cancel(&a.parent_request_id, active.revision)
        .unwrap();
    assert!(s.materials.publish_prepared_course(&m).is_err());
    assert_eq!(
        s.materials
            .media_assets(&m.expected_media.as_ref().unwrap().material_id)
            .unwrap(),
        m.expected_media
    );
}
#[test]
fn prepared_publish_accepts_nonbatch_parent_business_receipt_before_queue_completion() {
    let s = SqliteStores::memory().unwrap();
    let a = seed(&s, 9306);
    s.materials.put(&a.next_material).unwrap();
    for analysis in &a.new_analyses {
        s.materials.save_analysis(analysis).unwrap();
    }
    s.materials
        .save_media_assets(a.initial_media.as_ref().unwrap())
        .unwrap();
    let m = prepared_mutation(&s, &a);
    assert!(s.materials.publish_prepared_course(&m).is_err());
    let fingerprint = content_hash(b"original source operation");
    s.idempotency
        .begin(&a.parent_request_id, &fingerprint, 100)
        .unwrap();
    s.idempotency
        .finish(
            &a.parent_request_id,
            &fingerprint,
            &serde_json::to_vec(
                &serde_json::json!({"material_id":a.next_material.material_id,"sentence_count":1}),
            )
            .unwrap(),
        )
        .unwrap();
    assert!(s
        .queue
        .get(&a.parent_request_id)
        .unwrap()
        .unwrap()
        .result
        .is_none());
    s.materials.publish_prepared_course(&m).unwrap();
    assert_eq!(
        s.materials
            .media_assets(&m.next_media.as_ref().unwrap().material_id)
            .unwrap(),
        m.next_media
    );
}
#[test]
fn prepared_publish_rejects_mismatched_text_audio_or_changed_timeline_without_writes() {
    let s = SqliteStores::memory().unwrap();
    let a = spoken_parent(&s, 9307);
    let m = deleting_prepared(&s, &a);
    let mut bad = m.clone();
    bad.next_media
        .as_mut()
        .unwrap()
        .contract
        .mute_spans
        .spans
        .clear();
    assert!(s.materials.publish_prepared_course(&bad).is_err());
    let mut bad = m.clone();
    bad.next_media.as_mut().unwrap().contract.sample_rate_hz = 8000;
    assert!(s.materials.publish_prepared_course(&bad).is_err());
    let mut bad = m.clone();
    bad.analyses[0].translation_source_hash = Some(content_hash(b"wrong text version"));
    assert!(s.materials.publish_prepared_course(&bad).is_err());
    assert_eq!(
        s.materials
            .media_assets(&m.expected_media.as_ref().unwrap().material_id)
            .unwrap(),
        m.expected_media
    );
}

#[test]
fn recorded_plan_requires_frozen_recipe_or_exact_explicit_decision_and_keeps_owner_fences() {
    use linewise_core::{
        processing_queue::{FailureKind, JobFailure},
        text_failure_resolution::*,
        Stage,
    };
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let mut m = seed(&s, 9901);
    let original = s.queue.get(&m.parent_request_id).unwrap().unwrap();
    m.plan.processing_identity = format!(
        "{TEXT_FAILURE_RECIPE}:{}",
        original.command.service_identity
    );
    m.next_material = material(&m.plan, 1);
    m.new_analyses = analyses(&m.next_material, 0);
    m.initial_media.as_mut().unwrap().material_id = m.next_material.material_id.clone();
    assert!(s.materials.append_course_batch(&m).is_err());
    let task = "original-text-group-failed";
    s.checkpoints
        .save(&Checkpoint {
            task_id: task.into(),
            request_hash: content_hash(task.as_bytes()),
            step: DispatchStep::Dispatched,
            response_hash: None,
        })
        .unwrap();
    let active = s
        .queue
        .progress(
            &m.worker,
            &m.parent_request_id,
            m.generation,
            original.revision,
            Stage::Segment,
        )
        .unwrap();
    let failed = s
        .queue
        .fail(
            &m.worker,
            &m.parent_request_id,
            m.generation,
            active.revision,
            &JobFailure {
                kind: FailureKind::Ambiguous,
                code: "dispatch_ambiguous".into(),
                task_id: Some(task.into()),
                details: None,
            },
        )
        .unwrap();
    let resolved = s
        .queue
        .resolve_text_failure(
            &m.worker,
            &TextFailureResolutionRequest {
                control_request_id: uuid(9999),
                request_id: m.parent_request_id.clone(),
                expected_revision: failed.revision,
                failed_task_id: task.into(),
                action: TextFailureAction::RetryOnce {},
                now_ms: 200,
            },
            "original-text",
            "original-text",
        )
        .unwrap();
    assert_eq!(resolved.job.command, original.command);
    m.generation = resolved.job.generation;
    assert!(!s.materials.append_course_batch(&m).unwrap().replayed);
    let mut later = next(&m);
    later.generation -= 1;
    assert!(s.materials.append_course_batch(&later).is_err());
    later.generation = m.generation;
    let current = s.queue.get(&m.parent_request_id).unwrap().unwrap();
    s.queue
        .cancel(&m.parent_request_id, current.revision)
        .unwrap();
    assert!(s.materials.append_course_batch(&later).is_err());
}

#[test]
fn newly_frozen_recorded_recipe_does_not_need_a_failure_decision_to_publish() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let payload=serde_json::to_vec(&serde_json::json!({"version":1,"recorded_text_batch_recipe":linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE})).unwrap();
    let mut m = seed_with_payload(&s, 9902, payload);
    m.plan.processing_identity = format!(
        "{}:{}",
        linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE,
        m.plan.processing_identity
    );
    m.next_material = material(&m.plan, 1);
    m.new_analyses = analyses(&m.next_material, 0);
    m.initial_media.as_mut().unwrap().material_id = m.next_material.material_id.clone();
    s.queue
        .bind_text_failure_batch(&m.worker, &m.parent_request_id, m.generation, 0)
        .unwrap();
    assert!(!s.materials.append_course_batch(&m).unwrap().replayed);
    assert!(s
        .queue
        .text_failure_resolutions(&m.parent_request_id)
        .unwrap()
        .is_empty());
}

fn local_chunk_publication(stores: &StoreBundle, n: u64) -> CourseBatchAppendMutation {
    use linewise_core::{
        asr_chunks::{
            AsrChunkPlan, AsrContextPolicy, FreshLocalDispatchProof, ValidatedChunkProof,
        },
        dispatch_audit::{DispatchAuditEntry, DispatchAuditEvent},
        native_stage::{
            NativeExecutionProcesses, NativeFileRef, NativeProcessPlatform, NativeStageOperation,
            NativeStageRequest, ProcessIncarnation,
        },
    };
    let mut m = seed(stores, n);
    let file = |path: &str, bytes: &[u8]| NativeFileRef {
        path: path.into(),
        sha256: content_hash(bytes),
        byte_len: bytes.len() as u64,
    };
    let native = NativeStageRequest::new(
        content_hash(b"prefix-native"),
        NativeStageOperation::Transcribe {
            pcm: file("owned/input.wav", b"pcm"),
            model: file("model.bin", b"model"),
            language: "en".into(),
        },
    )
    .unwrap();
    let stage = stores
        .native_stages
        .permit(
            &m.worker,
            &m.parent_request_id,
            m.generation,
            &native,
            "prefix-session",
            "prefix-attempt/result.json",
        )
        .unwrap();
    let plan = AsrChunkPlan {
        version: 1,
        request_id: m.parent_request_id.clone(),
        parent_task_id: content_hash(b"prefix-parent-task"),
        parent_request_hash: content_hash(b"prefix-parent-request"),
        source_pcm_hash: content_hash(b"pcm"),
        model_hash: content_hash(b"model"),
        engine_recipe_hash: content_hash(b"engine"),
        language: "en".into(),
        sample_rate: 16000,
        channels: 1,
        total_frames: 16000 * 1200,
        chunk_frames: 16000 * 30,
        context_policy: AsrContextPolicy::Independent,
    };
    let mut checkpoint = Checkpoint {
        task_id: plan.parent_task_id.clone(),
        request_hash: plan.parent_request_hash.clone(),
        step: DispatchStep::Dispatched,
        response_hash: None,
    };
    stores.checkpoints.save(&checkpoint).unwrap();
    checkpoint.step = DispatchStep::Sent;
    stores.checkpoints.save(&checkpoint).unwrap();
    stores
        .checkpoints
        .append_dispatch_audit(&DispatchAuditEntry {
            task_id: checkpoint.task_id.clone(),
            request_hash: checkpoint.request_hash.clone(),
            attempt: 1,
            event: DispatchAuditEvent::Intent,
        })
        .unwrap();
    let mut journal = stores
        .asr_chunks
        .begin_plan(
            &stage.key,
            &plan,
            &FreshLocalDispatchProof::after_first_local_intent(
                checkpoint.task_id,
                checkpoint.request_hash,
            ),
        )
        .unwrap();
    let process = ProcessIncarnation {
        platform: NativeProcessPlatform::Windows,
        boot_identity: "fixture".into(),
        pid: 83,
        start_token: "fixture-start".into(),
    };
    let bound = stores
        .native_stages
        .bind_execution_process(
            &stage.key,
            stage.revision,
            &NativeExecutionProcesses {
                coordinator: process.clone(),
                runner: process,
            },
        )
        .unwrap();
    stores
        .native_stages
        .mark_running(&stage.key, bound.revision)
        .unwrap();
    for index in 0..20 {
        let raw = serde_json::to_vec(&serde_json::json!({"complete":true,"chunk":index})).unwrap();
        let receipt = stores
            .asr_chunks
            .preserve_raw(
                &stage.key,
                &plan.id().unwrap(),
                journal.cursor.revision,
                &plan.window(index).unwrap(),
                &raw,
            )
            .unwrap();
        journal.cursor = stores
            .asr_chunks
            .accept_chunk(
                &stage.key,
                journal.cursor.revision,
                &ValidatedChunkProof::after_validating_persisted_raw(receipt),
            )
            .unwrap();
    }
    m.raw_evidence.clear();
    m.local_chunk_evidence = Some(CourseBatchLocalChunkEvidence {
        plan_id: plan.id().unwrap(),
        parent_task_id: plan.parent_task_id,
        parent_request_hash: plan.parent_request_hash,
        next_index: journal.cursor.next_index,
        next_frame: journal.cursor.next_frame,
        chain_hash: journal.cursor.chain_hash,
    });
    m
}
#[test]
fn local_chunks_publish_an_accepted_prefix_before_whole_asr_response_exists() {
    let stores = SqliteStores::memory().unwrap();
    let m = local_chunk_publication(&stores, 9751);
    let e = m.local_chunk_evidence.as_ref().unwrap();
    assert!(stores
        .checkpoints
        .raw_response(&e.parent_task_id)
        .unwrap()
        .is_none());
    assert!(stores
        .asr_chunks
        .journal(&e.plan_id)
        .unwrap()
        .unwrap()
        .manifest
        .is_none());
    let result = stores.materials.append_course_batch(&m).unwrap();
    assert!(!result.replayed);
    assert_eq!(
        stores.materials.get(&m.next_material.material_id).unwrap(),
        Some(m.next_material.clone())
    );
    assert!(stores.materials.append_course_batch(&m).unwrap().replayed);
}
#[test]
fn local_chunks_reject_forged_chain_unaccepted_raw_and_unobserved_window() {
    let p = path();
    let stores = SqliteStores::open(&p).unwrap();
    let m = local_chunk_publication(&stores, 9752);
    for changed in [0, 1, 2, 3] {
        let mut bad = m.clone();
        let e = bad.local_chunk_evidence.as_mut().unwrap();
        match changed {
            0 => e.chain_hash = "0".repeat(64),
            1 => e.next_index += 1,
            2 => e.parent_request_hash = "1".repeat(64),
            _ => {
                let (receipt, _) = stores
                    .asr_chunks
                    .raw_chunk(&e.plan_id, 18)
                    .unwrap()
                    .unwrap();
                e.next_index = 19;
                e.next_frame = receipt.window.end_frame;
                e.chain_hash = receipt.chain_hash;
            }
        }
        assert!(stores.materials.append_course_batch(&bad).is_err());
        assert!(stores
            .materials
            .get(&m.next_material.material_id)
            .unwrap()
            .is_none());
    }
    let sql = Connection::open(p).unwrap();
    sql.execute(
        "UPDATE asr_chunks SET accepted=0 WHERE plan_id=?1 AND chunk_index=19",
        [&m.local_chunk_evidence.as_ref().unwrap().plan_id],
    )
    .unwrap();
    assert!(stores.materials.append_course_batch(&m).is_err());
    assert!(stores
        .materials
        .get(&m.next_material.material_id)
        .unwrap()
        .is_none());
}
#[test]
fn absent_local_evidence_preserves_historical_publication_fingerprint() {
    let stores = SqliteStores::memory().unwrap();
    let m = seed(&stores, 9753);
    let historical = content_hash(
        &serde_json::to_vec(&(
            "course-batch-append-v1",
            &m.parent_request_id,
            m.plan.id().unwrap(),
            m.batch_index,
            &m.next_material,
            &m.new_analyses,
            &m.initial_media,
            &m.raw_evidence,
        ))
        .unwrap(),
    );
    assert_eq!(m.fingerprint().unwrap(), historical);
    assert!(serde_json::to_value(&m)
        .unwrap()
        .get("local_chunk_evidence")
        .is_none());
}

fn prepared_batch(stores: &StoreBundle, n: u64) -> CourseBatchAppendMutation {
    let mut m = seed(stores, n);
    bind_prepared_suffix(&mut m);
    let expected_media = m.initial_media.clone().unwrap();
    let mut next_media = expected_media.clone();
    next_media.clean_audio_path = "prepared-first.wav".into();
    next_media.rendered_sha256 = content_hash(b"prepared-first-pcm");
    m.prepared_media = Some(CourseBatchPreparedMedia {
        expected_prefix: None,
        expected_media,
        next_media,
    });
    m
}
fn bind_prepared_suffix(m: &mut CourseBatchAppendMutation) {
    for analysis in &mut m.new_analyses {
        let ids = m.next_material.sentence_ids();
        let index = ids
            .iter()
            .position(|id| id == &analysis.sentence_id)
            .unwrap();
        analysis.translation_source_hash = Some(content_hash(
            m.next_material.sentences[index].raw_text.as_bytes(),
        ));
    }
}
fn next_prepared_batch(
    stores: &StoreBundle,
    first: &CourseBatchAppendMutation,
) -> CourseBatchAppendMutation {
    let mut m = next(first);
    bind_prepared_suffix(&mut m);
    let id = &m.next_material.material_id;
    let expected_prefix = stores.materials.review_snapshot(id).unwrap();
    let expected_media = stores.materials.media_assets(id).unwrap().unwrap();
    let mut next_media = expected_media.clone();
    next_media.clean_audio_path = "prepared-second.wav".into();
    next_media.rendered_sha256 = content_hash(b"prepared-second-pcm");
    m.prepared_media = Some(CourseBatchPreparedMedia {
        expected_prefix,
        expected_media,
        next_media,
    });
    m
}
fn partial_word_prepared_second(
    stores: &StoreBundle,
    first: &CourseBatchAppendMutation,
) -> CourseBatchAppendMutation {
    use linewise_core::{EditOp, EditOpKind, EditScript, Reason, Span, WordSpan, WordSpanRange};
    let mut second = next_prepared_batch(stores, first);
    let text = "Um hello uh world.";
    let words = vec![
        WordSpan {
            text: "Um".into(),
            start_ms: 600100,
            end_ms: 600400,
            confidence: None,
        },
        WordSpan {
            text: "hello".into(),
            start_ms: 600450,
            end_ms: 600900,
            confidence: None,
        },
        WordSpan {
            text: "world".into(),
            start_ms: 601300,
            end_ms: 601800,
            confidence: None,
        },
    ];
    let cue = &mut second.next_material.raw.cues[1];
    cue.text = text.into();
    cue.end_ms = 602000;
    cue.words = words;
    second.next_material.linear = second.next_material.raw.clone();
    second.next_material.sentences =
        linewise_core::segment_cues(&second.next_material.raw.cues, &[vec![0], vec![1]]).unwrap();
    // Production materialization retains independently source-mapped words;
    // the legacy cue segmenter deliberately drops incomplete word coverage.
    second.next_material.sentences[1].words = second.next_material.raw.cues[1].words.clone();
    second.new_analyses = analyses(&second.next_material, 1);
    let analysis = &mut second.new_analyses[0];
    analysis.script = Some(EditScript {
        schema_version: 2,
        ops: vec![
            EditOp {
                op: EditOpKind::Delete,
                src_span: Span { start: 0, end: 2 },
                new_text: None,
                ts: Some(WordSpanRange {
                    from_word: 0,
                    to_word: 1,
                }),
                grounded: Some(true),
                reason: Some(Reason::Filler),
            },
            EditOp {
                op: EditOpKind::Keep,
                src_span: Span { start: 2, end: 18 },
                new_text: None,
                ts: None,
                grounded: None,
                reason: None,
            },
        ],
    });
    analysis.word_timing_policy = Some(
        linewise_core::mute::WordTimingPolicy::SourceMappedPartialV2 {
            source_text_sha256: content_hash(text.as_bytes()),
            word_source_bytes: vec![0..2, 3..8, 12..17],
        },
    );
    analysis.translation_source_hash = Some(content_hash(b" hello uh world."));
    let sentence = &second.next_material.sentences[1];
    let script = analysis.script.as_ref().unwrap();
    assert!(linewise_core::mute::plan_mute(sentence, script, 50)
        .unwrap()
        .mute_spans
        .spans
        .is_empty());
    let plan = linewise_core::mute::plan_mute_with_policy(
        sentence,
        script,
        50,
        analysis.word_timing_policy.as_ref(),
    )
    .unwrap();
    assert_eq!(plan.mute_spans.spans.len(), 1);
    second
        .prepared_media
        .as_mut()
        .unwrap()
        .next_media
        .contract
        .mute_spans = plan.mute_spans;
    second
}
#[test]
fn prepared_second_batch_uses_its_persisted_partial_word_policy_without_replacing_prefix() {
    let stores = SqliteStores::memory().unwrap();
    let first = prepared_batch(&stores, 9651);
    stores.materials.append_course_batch(&first).unwrap();
    let id = &first.next_material.material_id;
    let before = stores.materials.review_snapshot(id).unwrap().unwrap();
    let second = partial_word_prepared_second(&stores, &first);
    let outcome = stores.materials.append_course_batch(&second).unwrap();
    assert!(!outcome.replayed);
    let after = stores.materials.review_snapshot(id).unwrap().unwrap();
    assert_eq!(after.analyses[0], before.analyses[0]);
    assert_eq!(after.choices[0], before.choices[0]);
    assert!(after
        .material
        .sentences
        .starts_with(&before.material.sentences));
    assert_eq!(
        stores
            .materials
            .course_batch_cursor(id)
            .unwrap()
            .unwrap()
            .next_index,
        2
    );
    assert!(
        stores
            .materials
            .append_course_batch(&second)
            .unwrap()
            .replayed
    );
}
#[test]
fn prepared_second_batch_partial_policy_does_not_relax_media_or_prefix_guards() {
    for variant in 0..5 {
        let stores = SqliteStores::memory().unwrap();
        let first = prepared_batch(&stores, 9652 + variant);
        stores.materials.append_course_batch(&first).unwrap();
        let id = &first.next_material.material_id;
        let before = stores.materials.review_snapshot(id).unwrap();
        let media = stores.materials.media_assets(id).unwrap();
        let mut second = partial_word_prepared_second(&stores, &first);
        match variant {
            0 => second.new_analyses[0].word_timing_policy = None,
            1 => {
                let Some(linewise_core::mute::WordTimingPolicy::SourceMappedPartialV2 {
                    source_text_sha256,
                    ..
                }) = &mut second.new_analyses[0].word_timing_policy
                else {
                    panic!("fixture policy")
                };
                *source_text_sha256 = content_hash(b"different source");
            }
            2 => second
                .prepared_media
                .as_mut()
                .unwrap()
                .next_media
                .contract
                .mute_spans
                .spans
                .clear(),
            3 => {
                second
                    .prepared_media
                    .as_mut()
                    .unwrap()
                    .next_media
                    .contract
                    .rendered_pcm_samples -= 1
            }
            _ => second.next_material.sentences[0]
                .raw_text
                .push_str("changed"),
        }
        assert!(
            stores.materials.append_course_batch(&second).is_err(),
            "variant {variant}"
        );
        assert_eq!(stores.materials.review_snapshot(id).unwrap(), before);
        assert_eq!(stores.materials.media_assets(id).unwrap(), media);
        assert_eq!(
            stores
                .materials
                .course_batch_cursor(id)
                .unwrap()
                .unwrap()
                .next_index,
            1
        );
    }
}
#[test]
fn prepared_second_batch_policy_keeps_unbound_deletions_text_only() {
    let stores = SqliteStores::memory().unwrap();
    let first = prepared_batch(&stores, 9659);
    stores.materials.append_course_batch(&first).unwrap();
    let mut second = partial_word_prepared_second(&stores, &first);
    let sentence = &mut second.next_material.sentences[1];
    sentence.words.insert(
        2,
        linewise_core::WordSpan {
            text: "uh".into(),
            start_ms: 601000,
            end_ms: 601100,
            confidence: None,
        },
    );
    let analysis = &mut second.new_analyses[0];
    let Some(linewise_core::mute::WordTimingPolicy::SourceMappedPartialV2 {
        word_source_bytes,
        ..
    }) = &mut analysis.word_timing_policy
    else {
        panic!("fixture policy")
    };
    word_source_bytes.insert(2, 9..11);
    let script = analysis.script.as_mut().unwrap();
    script.ops[0].ts = None;
    script.ops[0].grounded = None;
    assert_eq!(
        linewise_core::mute::plan_mute(sentence, script, 50)
            .unwrap()
            .mute_spans
            .spans
            .len(),
        1
    );
    assert!(linewise_core::mute::plan_mute_with_policy(
        sentence,
        script,
        50,
        analysis.word_timing_policy.as_ref()
    )
    .unwrap()
    .mute_spans
    .spans
    .is_empty());
    second
        .prepared_media
        .as_mut()
        .unwrap()
        .next_media
        .contract
        .mute_spans
        .spans
        .clear();
    stores.materials.append_course_batch(&second).unwrap();
}
#[test]
fn prepared_batch_append_adopts_text_and_media_together_preserving_old_choices_and_learning() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let first = prepared_batch(&s, 9601);
    let receipt = s.materials.append_course_batch(&first).unwrap();
    let id = &first.next_material.material_id;
    assert_eq!(
        s.materials.media_assets(id).unwrap().as_ref(),
        Some(&first.prepared_media.as_ref().unwrap().next_media)
    );
    assert_eq!(
        s.materials.review_snapshot(id).unwrap().unwrap().analyses,
        first
            .new_analyses
            .iter()
            .cloned()
            .map(Some)
            .collect::<Vec<_>>()
    );
    let sid = first.next_material.sentence_ids()[0].clone();
    s.materials
        .save_sentence_choice(&SentenceChoice {
            playback_bounds: None,
            sentence_id: sid.clone(),
            restored: true,
            adopted_ungrounded: false,
        })
        .unwrap();
    let sql = Connection::open(&p).unwrap();
    sql.execute(
        "INSERT INTO srs_records VALUES(?1,1,1,0,1,100,1000,100)",
        [&sid],
    )
    .unwrap();
    let old_learning = rows(&sql, "srs_records");
    let old_choices = rows(&sql, "sentence_choices");
    let second = next_prepared_batch(&s, &first);
    s.materials.append_course_batch(&second).unwrap();
    assert_eq!(rows(&sql, "srs_records"), old_learning);
    assert!(rows(&sql, "sentence_choices").contains(&old_choices[0]));
    let before = s.materials.review_snapshot(id).unwrap().unwrap();
    assert_eq!(before.analyses[0], Some(first.new_analyses[0].clone()));
    assert_eq!(before.analyses[1], Some(second.new_analyses[0].clone()));
    let replay = s.materials.append_course_batch(&first).unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.receipt, receipt.receipt);
    assert_eq!(s.materials.review_snapshot(id).unwrap().unwrap(), before);
    assert_eq!(
        s.materials.media_assets(id).unwrap().as_ref(),
        Some(&second.prepared_media.as_ref().unwrap().next_media)
    );
}
#[test]
fn prepared_batch_rejects_changed_prefix_choice_or_media_without_partial_append() {
    for media_changed in [false, true] {
        let s = SqliteStores::memory().unwrap();
        let first = prepared_batch(&s, 9602);
        s.materials.append_course_batch(&first).unwrap();
        let second = next_prepared_batch(&s, &first);
        let id = &first.next_material.material_id;
        if media_changed {
            let mut media = s.materials.media_assets(id).unwrap().unwrap();
            media.clean_audio_path = "user-selected-version.wav".into();
            s.materials.save_media_assets(&media).unwrap();
        } else {
            s.materials
                .save_sentence_choice(&SentenceChoice {
                    playback_bounds: None,
                    sentence_id: first.next_material.sentence_ids()[0].clone(),
                    restored: true,
                    adopted_ungrounded: false,
                })
                .unwrap();
        }
        let before = s.materials.review_snapshot(id).unwrap();
        let media = s.materials.media_assets(id).unwrap();
        assert!(matches!(
            s.materials.append_course_batch(&second),
            Err(StorageError::Conflict(_))
        ));
        assert_eq!(s.materials.review_snapshot(id).unwrap(), before);
        assert_eq!(s.materials.media_assets(id).unwrap(), media);
        assert_eq!(
            s.materials
                .course_batch_cursor(id)
                .unwrap()
                .unwrap()
                .next_index,
            1
        );
    }
}
#[test]
fn prepared_batch_rejects_mismatched_translation_and_timeline_before_any_publication() {
    for variant in 0..3 {
        let s = SqliteStores::memory().unwrap();
        let mut m = prepared_batch(&s, 9603);
        match variant {
            0 => m.new_analyses[0].translation_source_hash = Some(content_hash(b"another body")),
            1 => {
                m.prepared_media.as_mut().unwrap().next_media.raw_audio_path =
                    "another-source.wav".into()
            }
            _ => {
                m.prepared_media
                    .as_mut()
                    .unwrap()
                    .next_media
                    .contract
                    .rendered_pcm_samples -= 1
            }
        }
        assert!(s.materials.append_course_batch(&m).is_err());
        assert!(s.materials.list().unwrap().is_empty());
        assert!(s
            .materials
            .media_assets(&m.next_material.material_id)
            .unwrap()
            .is_none());
    }
}
#[test]
fn prepared_batch_late_receipt_failure_rolls_back_media_text_and_course() {
    let p = path();
    let s = SqliteStores::open(&p).unwrap();
    let m = prepared_batch(&s, 9604);
    let sql = Connection::open(&p).unwrap();
    sql.execute_batch("CREATE TRIGGER reject_prepared_batch BEFORE INSERT ON course_batch_publications BEGIN SELECT RAISE(ABORT,'fixture publication failure'); END;").unwrap();
    assert!(s.materials.append_course_batch(&m).is_err());
    for table in [
        "materials",
        "sentences",
        "sentence_analysis",
        "material_media",
        "course_batch_publications",
    ] {
        assert!(rows(&sql, table).is_empty(), "{table}");
    }
    assert!(s
        .materials
        .course_batch_cursor(&m.next_material.material_id)
        .unwrap()
        .is_none());
}

// V5 authorization fixture: actual typed audio envelope, independently sized
// immutable raw and semantic linear tracks, and real prepared publication port.
fn v5_prepared_publication(
    stores: &StoreBundle,
    n: u64,
    recorded: bool,
    alignment: bool,
    operation: ProcessingOperation,
    recipe: &str,
) -> CourseBatchAppendMutation {
    v5_publication_with_fallback(stores, n, recorded, alignment, operation, recipe, None).0
}
fn v5_publication_with_fallback(
    stores: &StoreBundle,
    n: u64,
    recorded: bool,
    alignment: bool,
    operation: ProcessingOperation,
    recipe: &str,
    fallback: Option<(serde_json::Value, bool)>,
) -> (CourseBatchAppendMutation, String) {
    v5_publication_with_policy_options(
        stores,
        n,
        recorded,
        alignment,
        operation,
        recipe,
        fallback.map(|(fallback, tail)| FrozenPublicationPolicies {
            fallback: Some(fallback),
            tail,
            ..Default::default()
        }),
    )
}
#[derive(Clone, Default)]
struct FrozenPublicationPolicies {
    instance: Option<serde_json::Value>,
    acoustic: Option<serde_json::Value>,
    native: bool,
    native_cloud: bool,
    tail: bool,
    fallback: Option<serde_json::Value>,
    business: Option<serde_json::Value>,
    budget: Option<serde_json::Value>,
}
fn v5_publication_with_policy_options(
    stores: &StoreBundle,
    n: u64,
    recorded: bool,
    alignment: bool,
    operation: ProcessingOperation,
    recipe: &str,
    policies: Option<FrozenPublicationPolicies>,
) -> (CourseBatchAppendMutation, String) {
    use linewise_core::semantic_audio_identity::{
        semantic_audio_processing_identity, semantic_ctc_provider_identity,
    };
    let native = policies.as_ref().is_some_and(|p| p.native);
    let tag = if native {
        "native_audio_source"
    } else if operation == ProcessingOperation::AudioPcm {
        "audio_pcm"
    } else {
        "audio_source"
    };
    let spec = serde_json::json!({
        "target_language":"zh", "translation_recipe":"neighbor_context_v1",
        "batch_review":{"mode":"disabled"}, "text_batch_recipe":recipe,
    });
    let mut config = serde_json::json!({
        "runtime":"whisper_cpp_cuda_v1", "executable":"worker.exe",
        "ffmpeg":"ffmpeg.exe", "model_dir":"models", "model":"whisper.bin",
        "job_root":"jobs", "ffprobe_path":"ffprobe.exe",
    });
    if native {
        config = serde_json::json!({"model_path":"native-whisper.bin","job_root":"native-jobs"});
    }
    let native_cloud = policies.as_ref().is_some_and(|p| p.native_cloud);
    if native_cloud {
        config["model_path"] = "".into();
    }
    if alignment {
        config["offline_alignment"] = serde_json::json!({
            "model_path":"models/english.onnx", "job_root":"private/alignment",
        });
    }
    if let Some(acoustic) = policies
        .as_ref()
        .and_then(|policy| policy.acoustic.as_ref())
    {
        config["offline_alignment"]["acoustic"] = acoustic.clone();
    }
    let mut payload = serde_json::json!({
        "version":1,
        "command":{tag:{
            "request":{"idempotency_key":uuid(n), "source_path":"source.mp4",
                "language":"en", "preparation":spec}, "config":config,
        }},
    });
    if native_cloud {
        payload["file_speech"] = serde_json::json!({"kind":"cloud","identity":"frozen-cloud-asr"});
    }
    if let Some(p) = &policies {
        if let Some(value) = &p.instance {
            payload["course_instance_recipe"] = value.clone();
        }
        if let Some(value) = &p.fallback {
            payload["semantic_alignment_fallback_recipe"] = value.clone();
        }
        if p.tail {
            payload["semantic_tail_recipe"] = serde_json::json!(
                linewise_core::semantic_audio_identity::SemanticTailRecipe::HoldLastGroupV1
            );
        }
        if let Some(value) = &p.business {
            payload["business_batch_window_recipe"] = value.clone();
        }
        if let Some(value) = &p.budget {
            payload["source_text_budget_recipe"] = value.clone();
        }
    }
    if recorded {
        payload["recorded_text_batch_recipe"] =
            linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE.into();
    }
    let mut m =
        seed_with_audio_operation(stores, n, serde_json::to_vec(&payload).unwrap(), operation);
    m.plan.preparation = Some(serde_json::from_value(spec).unwrap());
    let base = if recorded {
        format!(
            "{}:{}",
            linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE,
            m.plan.processing_identity
        )
    } else {
        m.plan.processing_identity.clone()
    };
    let provider = alignment.then(|| {
        if let Some(acoustic) = policies
            .as_ref()
            .and_then(|policy| policy.acoustic.as_ref())
        {
            return linewise_core::semantic_audio_identity::semantic_ctc_silero_provider_identity(
                "models/english.onnx",
                "private/alignment",
                acoustic["model_path"].as_str().unwrap(),
                acoustic
                    .get("policy")
                    .map(|policy| serde_json::from_value(policy.clone()).unwrap())
                    .unwrap_or_default(),
            )
            .unwrap();
        }
        semantic_ctc_provider_identity("models/english.onnx", "private/alignment").unwrap()
    });
    m.plan.processing_identity = if native && !alignment {
        base
    } else {
        semantic_audio_processing_identity(&base, provider.as_deref()).unwrap()
    };
    let mut previous_identity = m.plan.processing_identity.clone();
    if let Some(p) = &policies {
        use linewise_core::{
            course_batches::BusinessBatchWindowRecipe, semantic_audio_identity::*,
            source_text_batch::SourceTextBudgetRecipe,
        };
        if p.tail {
            previous_identity = semantic_tail_processing_identity(
                &previous_identity,
                Some(SemanticTailRecipe::HoldLastGroupV1),
            )
            .unwrap();
        }
        m.plan.processing_identity = semantic_alignment_fallback_processing_identity(
            &previous_identity,
            p.fallback
                .as_ref()
                .map(|_| SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsV1),
        )
        .unwrap();
        m.plan.processing_identity = business_batch_window_processing_identity(
            &m.plan.processing_identity,
            p.business.as_ref().map(|v| {
                serde_json::from_value::<BusinessBatchWindowRecipe>(v.clone())
                    .unwrap_or(BusinessBatchWindowRecipe::ThirtyMinutesV1)
            }),
        )
        .unwrap();
        m.plan.processing_identity = semantic_source_budget_processing_identity(
            &m.plan.processing_identity,
            p.budget.as_ref().map(|v| {
                serde_json::from_value::<SourceTextBudgetRecipe>(v.clone())
                    .unwrap_or(SourceTextBudgetRecipe::ThirtyMinuteJointV1)
            }),
        )
        .unwrap();
        m.plan.processing_identity = course_instance_processing_identity(
            &m.plan.processing_identity,
            p.instance
                .as_ref()
                .map(|_| CourseInstanceRecipe::RequestScopedV1),
            &m.parent_request_id,
        )
        .unwrap();
        if p.business.is_some() {
            m.plan.target_window_ms = linewise_core::course_batches::business_batch_window_ms(
                p.business.as_ref().map(|v| {
                    serde_json::from_value::<BusinessBatchWindowRecipe>(v.clone())
                        .unwrap_or(BusinessBatchWindowRecipe::ThirtyMinutesV1)
                }),
            );
        }
    }
    let raw = Subtitle {
        lang: "en".into(),
        cues: (0..179)
            .map(|i| SubtitleCue {
                id: i,
                start_ms: i * 100,
                end_ms: (i + 1) * 100,
                end_estimated: false,
                text: format!("word{i}"),
                words: vec![],
            })
            .collect(),
    };
    let mut at = 0;
    let linear = Subtitle {
        lang: "en".into(),
        cues: (0..97)
            .map(|i| {
                let count = if i < 82 { 2 } else { 1 };
                let first = at;
                at += count;
                SubtitleCue {
                    id: i as u64,
                    start_ms: raw.cues[first].start_ms,
                    end_ms: raw.cues[at - 1].end_ms,
                    end_estimated: false,
                    text: raw.cues[first..at]
                        .iter()
                        .map(|c| c.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                    words: vec![],
                }
            })
            .collect(),
    };
    m.next_material = Material {
        material_id: m.plan.course_id().unwrap(),
        source_hash: m.plan.source_hash.clone(),
        processing_fingerprint: m.plan.id().unwrap(),
        raw,
        sentences: linewise_core::segment_cues(
            &linear.cues,
            &(0..97).map(|i| vec![i]).collect::<Vec<_>>(),
        )
        .unwrap(),
        linear,
    };
    m.new_analyses = analyses(&m.next_material, 0);
    bind_prepared_suffix(&mut m);
    let media = m.initial_media.as_mut().unwrap();
    media.material_id = m.next_material.material_id.clone();
    m.prepared_media = Some(CourseBatchPreparedMedia {
        expected_prefix: None,
        expected_media: media.clone(),
        next_media: media.clone(),
    });
    (m, previous_identity)
}
fn rebind_v5_plan(m: &mut CourseBatchAppendMutation, identity: String) {
    m.plan.processing_identity = identity;
    m.next_material.material_id = m.plan.course_id().unwrap();
    m.next_material.processing_fingerprint = m.plan.id().unwrap();
    m.new_analyses = analyses(&m.next_material, 0);
    bind_prepared_suffix(m);
    let id = &m.next_material.material_id;
    m.initial_media.as_mut().unwrap().material_id = id.clone();
    let media = m.prepared_media.as_mut().unwrap();
    media.expected_media.material_id = id.clone();
    media.next_media.material_id = id.clone();
}
#[test]
fn v5_first_publication_authorizes_exact_audio_source_and_pcm_with_or_without_ctc() {
    for (i, operation, alignment, recorded) in [
        (1, ProcessingOperation::AudioSource, true, false),
        (2, ProcessingOperation::AudioPcm, false, false),
        (3, ProcessingOperation::AudioSource, true, true),
        (4, ProcessingOperation::AudioPcm, false, true),
    ] {
        let s = SqliteStores::memory().unwrap();
        let m = v5_prepared_publication(
            &s,
            10000 + i,
            recorded,
            alignment,
            operation,
            "semantic_text_first_v5",
        );
        assert_eq!(m.next_material.raw.cues.len(), 179);
        assert_eq!(m.next_material.linear.cues.len(), 97);
        assert!(!s.materials.append_course_batch(&m).unwrap().replayed);
        assert_eq!(s.materials.list().unwrap(), vec![m.next_material.clone()]);
    }
}
#[test]
fn v5_publication_rejects_changed_ctc_base_recipe_or_unapproved_recorded_identity() {
    use linewise_core::semantic_audio_identity::{
        semantic_audio_processing_identity, semantic_ctc_provider_identity,
    };
    for mode in 0..4 {
        let s = SqliteStores::memory().unwrap();
        let mut m = v5_prepared_publication(
            &s,
            10100 + mode,
            false,
            true,
            ProcessingOperation::AudioSource,
            if mode == 2 {
                "cue_groups_and_text_v4"
            } else {
                "semantic_text_first_v5"
            },
        );
        let provider = semantic_ctc_provider_identity(
            if mode == 0 {
                "other.onnx"
            } else {
                "models/english.onnx"
            },
            "private/alignment",
        )
        .unwrap();
        let base = match mode {
            1 => "other-service".into(),
            3 => format!(
                "{}:batch-fixture-provider",
                linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE
            ),
            _ => "batch-fixture-provider".into(),
        };
        rebind_v5_plan(
            &mut m,
            semantic_audio_processing_identity(&base, Some(&provider)).unwrap(),
        );
        assert!(s.materials.append_course_batch(&m).is_err(), "mode {mode}");
        assert!(s.materials.list().unwrap().is_empty());
    }
}
#[test]
fn v5_publication_keeps_owner_generation_cancel_and_operation_fences() {
    for mode in 0..4 {
        let s = SqliteStores::memory().unwrap();
        let mut m = v5_prepared_publication(
            &s,
            10200 + mode,
            true,
            true,
            ProcessingOperation::AudioSource,
            "semantic_text_first_v5",
        );
        match mode {
            0 => m.generation += 1,
            1 => m.worker.term += 1,
            2 => {
                let job = s.queue.get(&m.parent_request_id).unwrap().unwrap();
                s.queue.cancel(&m.parent_request_id, job.revision).unwrap();
            }
            3 => {
                // The frozen audio_source envelope cannot authorize an AudioPcm parent.
                let p = path();
                let disk = SqliteStores::open(&p).unwrap();
                let m = v5_prepared_publication(
                    &disk,
                    10300,
                    false,
                    true,
                    ProcessingOperation::AudioSource,
                    "semantic_text_first_v5",
                );
                let sql = Connection::open(&p).unwrap();
                let bytes: Vec<u8> = sql
                    .query_row(
                        "SELECT command FROM processing_jobs WHERE request_id=?1",
                        [&m.parent_request_id],
                        |r| r.get(0),
                    )
                    .unwrap();
                let mut command: NewProcessingJob = serde_json::from_slice(&bytes).unwrap();
                command.operation = ProcessingOperation::AudioPcm;
                sql.execute(
                    "UPDATE processing_jobs SET command=?2 WHERE request_id=?1",
                    rusqlite::params![m.parent_request_id, serde_json::to_vec(&command).unwrap()],
                )
                .unwrap();
                assert!(disk.materials.append_course_batch(&m).is_err());
                assert!(disk.materials.list().unwrap().is_empty());
                continue;
            }
            _ => unreachable!(),
        }
        assert!(s.materials.append_course_batch(&m).is_err());
        assert!(s.materials.list().unwrap().is_empty());
    }
}

// New tail policy is a frozen envelope version, not a rewrite of recipe V5.
fn tail_publication(
    stores: &StoreBundle,
    n: u64,
    tag: &str,
    policy: Option<serde_json::Value>,
    recipe: &str,
    recorded: bool,
) -> (CourseBatchAppendMutation, String) {
    use linewise_core::semantic_audio_identity::{
        semantic_audio_processing_identity, semantic_ctc_provider_identity,
        semantic_tail_processing_identity, SemanticTailRecipe,
    };
    let native = tag.starts_with("native_");
    let operation = if tag.ends_with("audio_pcm") {
        ProcessingOperation::AudioPcm
    } else {
        ProcessingOperation::AudioSource
    };
    let spec = serde_json::json!({
        "target_language":"zh", "translation_recipe":"neighbor_context_v1",
        "batch_review":{"mode":"disabled"}, "text_batch_recipe":recipe,
    });
    let config = if native {
        serde_json::json!({"model_path":"native-whisper.bin","job_root":"native-jobs"})
    } else {
        serde_json::json!({
            "runtime":"whisper_cpp_cuda_v1","executable":"worker.exe",
            "ffmpeg":"ffmpeg.exe","model_dir":"models","model":"whisper.bin","job_root":"jobs",
            "offline_alignment":{"model_path":"models/english.onnx","job_root":"private/alignment"},
        })
    };
    let mut payload = serde_json::json!({"version":1,"command":{tag:{
        "request":{"idempotency_key":uuid(n),"source_path":"source.mp4","language":"en","preparation":spec},
        "config":config,
    }}});
    let selected_tail = policy
        .as_ref()
        .and_then(|value| serde_json::from_value::<SemanticTailRecipe>(value.clone()).ok())
        .unwrap_or(SemanticTailRecipe::HoldLastGroupV1);
    if let Some(policy) = policy {
        payload["semantic_tail_recipe"] = policy;
    }
    if recorded {
        payload["recorded_text_batch_recipe"] =
            linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE.into();
    }
    let mut m =
        seed_with_audio_operation(stores, n, serde_json::to_vec(&payload).unwrap(), operation);
    m.plan.preparation = Some(serde_json::from_value(spec).unwrap());
    let base = if recorded {
        format!(
            "{}:{}",
            linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE,
            m.plan.processing_identity
        )
    } else {
        m.plan.processing_identity.clone()
    };
    let legacy = if native {
        base
    } else {
        let provider =
            semantic_ctc_provider_identity("models/english.onnx", "private/alignment").unwrap();
        semantic_audio_processing_identity(&base, Some(&provider)).unwrap()
    };
    m.plan.processing_identity =
        semantic_tail_processing_identity(&legacy, Some(selected_tail)).unwrap();
    m.next_material = material(&m.plan, 1);
    m.next_material.raw.cues[0].text = "Retained".into();
    m.next_material.raw.cues[0].end_ms = 400;
    let mut last = m.next_material.raw.cues[0].clone();
    last.id = 1;
    last.start_ms = 400;
    last.end_ms = 900;
    last.text = "sentence 0.".into();
    m.next_material.raw.cues.push(last);
    m.new_analyses = analyses(&m.next_material, 0);
    bind_prepared_suffix(&mut m);
    m.initial_media.as_mut().unwrap().material_id = m.next_material.material_id.clone();
    let media = m.initial_media.clone().unwrap();
    m.prepared_media = Some(CourseBatchPreparedMedia {
        expected_prefix: None,
        expected_media: media.clone(),
        next_media: media,
    });
    (m, legacy)
}
#[test]
fn semantic_tail_authorizes_three_real_audio_tags_and_recorded_variants() {
    use linewise_core::semantic_audio_identity::SemanticTailRecipe;
    for (index, tag) in ["audio_source", "audio_pcm", "native_audio_source"]
        .iter()
        .enumerate()
    {
        for recorded in [false, true] {
            let s = SqliteStores::memory().unwrap();
            let (m, _) = tail_publication(
                &s,
                11000 + index as u64 * 2 + u64::from(recorded),
                tag,
                Some(serde_json::json!(SemanticTailRecipe::HoldLastGroupV1)),
                "semantic_text_first_v5",
                recorded,
            );
            assert_ne!(
                m.next_material.raw.cues.len(),
                m.next_material.linear.cues.len()
            );
            if recorded {
                s.queue
                    .bind_text_failure_batch(&m.worker, &m.parent_request_id, m.generation, 0)
                    .unwrap();
            }
            assert!(
                !s.materials.append_course_batch(&m).unwrap().replayed,
                "{tag}, recorded={recorded}"
            );
        }
    }
}
#[test]
fn prefix_tail_v2_publication_accepts_only_v6_for_three_shared_audio_tags() {
    use linewise_core::semantic_audio_identity::SemanticTailRecipe;
    for (i, tag) in ["audio_source", "audio_pcm", "native_audio_source"]
        .iter()
        .enumerate()
    {
        for recorded in [false, true] {
            let stores = SqliteStores::memory().unwrap();
            let (m, _) = tail_publication(
                &stores,
                11500 + i as u64 * 2 + u64::from(recorded),
                tag,
                Some(serde_json::json!(SemanticTailRecipe::HoldUnclaimedSuffixV2)),
                "referenced_processed_text_v6",
                recorded,
            );
            if recorded {
                stores
                    .queue
                    .bind_text_failure_batch(&m.worker, &m.parent_request_id, m.generation, 0)
                    .unwrap();
            }
            assert!(!stores.materials.append_course_batch(&m).unwrap().replayed);
        }
    }
    let stores = SqliteStores::memory().unwrap();
    let (m, _) = tail_publication(
        &stores,
        11520,
        "audio_source",
        Some(serde_json::json!(SemanticTailRecipe::HoldUnclaimedSuffixV2)),
        "semantic_text_first_v5",
        false,
    );
    assert!(stores.materials.append_course_batch(&m).is_err());
}

#[test]
fn endpoint_v7_publication_replays_frozen_v2_source_authority_for_all_audio_tags() {
    use linewise_core::semantic_audio_identity::SemanticTailRecipe;
    for (index, tag) in ["audio_source", "audio_pcm", "native_audio_source"]
        .iter()
        .enumerate()
    {
        for recorded in [false, true] {
            let stores = SqliteStores::memory().unwrap();
            let (mutation, _) = tail_publication(
                &stores,
                11700 + index as u64 * 2 + u64::from(recorded),
                tag,
                Some(serde_json::json!(SemanticTailRecipe::HoldUnclaimedSuffixV2)),
                "endpoint_processed_text_v7",
                recorded,
            );
            if recorded {
                stores
                    .queue
                    .bind_text_failure_batch(
                        &mutation.worker,
                        &mutation.parent_request_id,
                        mutation.generation,
                        0,
                    )
                    .unwrap();
            }
            assert!(
                !stores
                    .materials
                    .append_course_batch(&mutation)
                    .unwrap()
                    .replayed
            );
            assert!(
                stores
                    .materials
                    .append_course_batch(&mutation)
                    .unwrap()
                    .replayed
            );
            let mut changed = mutation.clone();
            changed.plan.processing_identity.push_str("-wrong");
            assert!(stores.materials.append_course_batch(&changed).is_err());
        }
    }
}
#[test]
fn endpoint_v8_publication_replays_frozen_v2_source_authority_for_all_audio_tags() {
    use linewise_core::semantic_audio_identity::SemanticTailRecipe;
    for (index, tag) in ["audio_source", "audio_pcm", "native_audio_source"]
        .iter()
        .enumerate()
    {
        for recorded in [false, true] {
            let stores = SqliteStores::memory().unwrap();
            let (mutation, _) = tail_publication(
                &stores,
                11800 + index as u64 * 2 + u64::from(recorded),
                tag,
                Some(serde_json::json!(SemanticTailRecipe::HoldUnclaimedSuffixV2)),
                "endpoint_processed_text_v8",
                recorded,
            );
            if recorded {
                stores
                    .queue
                    .bind_text_failure_batch(
                        &mutation.worker,
                        &mutation.parent_request_id,
                        mutation.generation,
                        0,
                    )
                    .unwrap();
            }
            assert!(
                !stores
                    .materials
                    .append_course_batch(&mutation)
                    .unwrap()
                    .replayed
            );
            assert!(
                stores
                    .materials
                    .append_course_batch(&mutation)
                    .unwrap()
                    .replayed
            );
            let mut changed = mutation.clone();
            changed.plan.processing_identity.push_str("-wrong");
            assert!(stores.materials.append_course_batch(&changed).is_err());
        }
    }
}
#[test]
fn semantic_tail_rejects_bare_old_identities_unknown_missing_policy_and_old_recipe() {
    use linewise_core::semantic_audio_identity::SemanticTailRecipe;
    for mode in 0..7 {
        let s = SqliteStores::memory().unwrap();
        let policy = match mode {
            2 => Some(serde_json::json!("future_rule_v9")),
            5 => None,
            _ => Some(serde_json::json!(SemanticTailRecipe::HoldLastGroupV1)),
        };
        let (mut m, legacy) = tail_publication(
            &s,
            11100 + mode,
            if mode == 6 {
                "native_audio_pcm"
            } else {
                "audio_source"
            },
            policy,
            if mode == 3 {
                "cue_groups_and_text_v4"
            } else {
                "semantic_text_first_v5"
            },
            true,
        );
        match mode {
            0 => rebind_v5_plan(&mut m, legacy),
            1 | 2 => rebind_v5_plan(
                &mut m,
                format!(
                    "{}:batch-fixture-provider",
                    linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE
                ),
            ),
            4 => rebind_v5_plan(&mut m, "batch-fixture-provider".into()),
            _ => {}
        }
        assert!(s.materials.append_course_batch(&m).is_err(), "mode {mode}");
        assert!(s.materials.list().unwrap().is_empty());
    }
}
#[test]
fn semantic_tail_rejects_changed_desktop_ctc_configuration() {
    use linewise_core::semantic_audio_identity::{
        semantic_audio_processing_identity, semantic_ctc_provider_identity,
        semantic_tail_processing_identity, SemanticTailRecipe,
    };
    let s = SqliteStores::memory().unwrap();
    let (mut m, _) = tail_publication(
        &s,
        11200,
        "audio_source",
        Some(serde_json::json!(SemanticTailRecipe::HoldLastGroupV1)),
        "semantic_text_first_v5",
        false,
    );
    let changed =
        semantic_ctc_provider_identity("changed-model.onnx", "private/alignment").unwrap();
    let legacy =
        semantic_audio_processing_identity("batch-fixture-provider", Some(&changed)).unwrap();
    rebind_v5_plan(
        &mut m,
        semantic_tail_processing_identity(&legacy, Some(SemanticTailRecipe::HoldLastGroupV1))
            .unwrap(),
    );
    assert!(s.materials.append_course_batch(&m).is_err());
    assert!(s.materials.list().unwrap().is_empty());
}
#[test]
fn semantic_tail_retains_owner_generation_cancel_and_deleted_parent_fences() {
    use linewise_core::semantic_audio_identity::SemanticTailRecipe;
    for mode in 0..4 {
        let s = SqliteStores::memory().unwrap();
        let (mut m, _) = tail_publication(
            &s,
            11300 + mode,
            "native_audio_source",
            Some(serde_json::json!(SemanticTailRecipe::HoldLastGroupV1)),
            "semantic_text_first_v5",
            true,
        );
        match mode {
            0 => m.generation += 1,
            1 => m.worker.term += 1,
            2 | 3 => {
                let job = s.queue.get(&m.parent_request_id).unwrap().unwrap();
                let stopping = s.queue.cancel(&m.parent_request_id, job.revision).unwrap();
                if mode == 3 {
                    let stopped = s
                        .queue
                        .settle_cancel(
                            &m.worker,
                            &m.parent_request_id,
                            m.generation,
                            stopping.revision,
                        )
                        .unwrap();
                    s.queue
                        .purge(&m.parent_request_id, stopped.revision)
                        .unwrap();
                }
            }
            _ => unreachable!(),
        }
        assert!(
            s.queue
                .bind_text_failure_batch(&m.worker, &m.parent_request_id, m.generation, 0)
                .is_err(),
            "bind mode {mode}"
        );
        assert!(s.materials.append_course_batch(&m).is_err(), "mode {mode}");
        assert!(s.materials.list().unwrap().is_empty());
    }
}
#[test]
fn semantic_tail_none_keeps_native_bare_and_authorized_recorded_base() {
    for recorded in [false, true] {
        let s = SqliteStores::memory().unwrap();
        let (mut m, legacy) = tail_publication(
            &s,
            11400 + u64::from(recorded),
            "native_audio_source",
            None,
            "semantic_text_first_v5",
            recorded,
        );
        rebind_v5_plan(&mut m, legacy);
        assert!(!s.materials.append_course_batch(&m).unwrap().replayed);
    }
}

#[test]
fn semantic_tail_internal_prepared_actor_uses_frozen_identity() {
    use linewise_core::{
        execution::PreparedCourseMutation, semantic_audio_identity::SemanticTailRecipe,
    };
    let s = SqliteStores::memory().unwrap();
    let (mut m, _) = tail_publication(
        &s,
        11500,
        "audio_source",
        Some(serde_json::json!(SemanticTailRecipe::HoldLastGroupV1)),
        "semantic_text_first_v5",
        false,
    );
    m.plan.duration_ms = 600_000;
    let identity = m.plan.processing_identity.clone();
    rebind_v5_plan(&mut m, identity);
    let set_duration = |media: &mut MediaAssets| {
        media.contract.source_pcm_samples = 9_600_000;
        media.contract.rendered_pcm_samples = 9_600_000;
    };
    set_duration(m.initial_media.as_mut().unwrap());
    set_duration(&mut m.prepared_media.as_mut().unwrap().expected_media);
    set_duration(&mut m.prepared_media.as_mut().unwrap().next_media);
    s.materials.append_course_batch(&m).unwrap();
    let expected = s
        .materials
        .review_snapshot(&m.next_material.material_id)
        .unwrap()
        .unwrap();
    let media = s
        .materials
        .media_assets(&m.next_material.material_id)
        .unwrap();
    let mutation = PreparedCourseMutation {
        parent_request_id: m.parent_request_id.clone(),
        worker: m.worker.clone(),
        generation: m.generation,
        analyses: expected
            .analyses
            .iter()
            .cloned()
            .map(Option::unwrap)
            .collect(),
        expected,
        expected_media: media.clone(),
        next_media: media,
    };
    s.materials.publish_prepared_course(&mutation).unwrap();
}

#[test]
fn alignment_fallback_publication_authorizes_ctc_with_and_without_tail() {
    use linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe;
    for (i, operation) in [
        ProcessingOperation::AudioSource,
        ProcessingOperation::AudioPcm,
    ]
    .into_iter()
    .enumerate()
    {
        for tail in [false, true] {
            let s = SqliteStores::memory().unwrap();
            let recorded = operation == ProcessingOperation::AudioPcm;
            let (m, _) = v5_publication_with_fallback(
                &s,
                12000 + i as u64 * 2 + u64::from(tail),
                recorded,
                true,
                operation,
                "semantic_text_first_v5",
                Some((
                    serde_json::json!(SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsV1),
                    tail,
                )),
            );
            if recorded {
                s.queue
                    .bind_text_failure_batch(&m.worker, &m.parent_request_id, m.generation, 0)
                    .unwrap();
            }
            assert!(!s.materials.append_course_batch(&m).unwrap().replayed);
        }
    }
}
#[test]
fn alignment_fallback_publication_rejects_old_ids_unknown_policy_missing_ctc_and_wrong_order() {
    use linewise_core::semantic_audio_identity::{
        semantic_alignment_fallback_processing_identity, semantic_tail_processing_identity,
        SemanticAlignmentFallbackRecipe, SemanticTailRecipe,
    };
    for mode in 0..6 {
        let s = SqliteStores::memory().unwrap();
        let policy = if mode == 2 {
            serde_json::json!("unknown_fallback")
        } else {
            serde_json::json!(SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsV1)
        };
        let (mut m, previous) = v5_publication_with_fallback(
            &s,
            12100 + mode,
            true,
            mode != 0,
            ProcessingOperation::AudioSource,
            if mode == 1 {
                "cue_groups_and_text_v4"
            } else {
                "semantic_text_first_v5"
            },
            Some((policy, true)),
        );
        match mode {
            3 => rebind_v5_plan(&mut m, previous),
            4 => rebind_v5_plan(
                &mut m,
                format!(
                    "{}:batch-fixture-provider",
                    linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE
                ),
            ),
            5 => {
                let wrong_first = semantic_alignment_fallback_processing_identity(
                    "batch-fixture-provider",
                    Some(SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsV1),
                )
                .unwrap();
                rebind_v5_plan(
                    &mut m,
                    semantic_tail_processing_identity(
                        &wrong_first,
                        Some(SemanticTailRecipe::HoldLastGroupV1),
                    )
                    .unwrap(),
                );
            }
            _ => {}
        }
        assert!(s.materials.append_course_batch(&m).is_err(), "mode {mode}");
        assert!(s.materials.list().unwrap().is_empty());
    }
}
#[test]
fn alignment_fallback_internal_actor_keeps_cancel_generation_and_deleted_fences() {
    use linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe;
    for mode in 0..4 {
        let s = SqliteStores::memory().unwrap();
        let (mut m, _) = v5_publication_with_fallback(
            &s,
            12200 + mode,
            true,
            true,
            ProcessingOperation::AudioSource,
            "semantic_text_first_v5",
            Some((
                serde_json::json!(SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsV1),
                true,
            )),
        );
        match mode {
            0 => m.generation += 1,
            1 => m.worker.term += 1,
            2 | 3 => {
                let job = s.queue.get(&m.parent_request_id).unwrap().unwrap();
                let stopping = s.queue.cancel(&m.parent_request_id, job.revision).unwrap();
                if mode == 3 {
                    let stopped = s
                        .queue
                        .settle_cancel(
                            &m.worker,
                            &m.parent_request_id,
                            m.generation,
                            stopping.revision,
                        )
                        .unwrap();
                    s.queue
                        .purge(&m.parent_request_id, stopped.revision)
                        .unwrap();
                }
            }
            _ => unreachable!(),
        }
        assert!(s
            .queue
            .bind_text_failure_batch(&m.worker, &m.parent_request_id, m.generation, 0)
            .is_err());
        assert!(s.materials.append_course_batch(&m).is_err());
        assert!(s.materials.list().unwrap().is_empty());
    }
}

#[test]
fn alignment_fallback_native_without_ctc_is_rejected() {
    use linewise_core::semantic_audio_identity::{
        semantic_alignment_fallback_processing_identity, SemanticAlignmentFallbackRecipe,
    };
    let s = SqliteStores::memory().unwrap();
    let payload = serde_json::json!({"version":1,"semantic_alignment_fallback_recipe":"anchored_three_rounds_v1","command":{"native_audio_source":{
        "request":{"idempotency_key":uuid(12300),"source_path":"native.mp4","language":"en","preparation":{"target_language":"zh","translation_recipe":"neighbor_context_v1","batch_review":{"mode":"disabled"},"text_batch_recipe":"semantic_text_first_v5"}},
        "config":{"model_path":"native-whisper.bin","job_root":"native-jobs"}
    }}});
    let mut m = seed_with_payload(&s, 12300, serde_json::to_vec(&payload).unwrap());
    let media = m.initial_media.clone().unwrap();
    m.prepared_media = Some(CourseBatchPreparedMedia {
        expected_prefix: None,
        expected_media: media.clone(),
        next_media: media,
    });
    let identity = semantic_alignment_fallback_processing_identity(
        &m.plan.processing_identity,
        Some(SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsV1),
    )
    .unwrap();
    rebind_v5_plan(&mut m, identity);
    assert!(s.materials.append_course_batch(&m).is_err());
    assert!(s.materials.list().unwrap().is_empty());
}

fn thirty_policies(native: bool) -> FrozenPublicationPolicies {
    FrozenPublicationPolicies {
        native,
        tail: true,
        business: Some(serde_json::json!("thirty_minutes_v1")),
        budget: Some(serde_json::json!("thirty_minute_joint_v1")),
        ..Default::default()
    }
}
#[test]
fn business_window_thirty_budget_publication_accepts_desktop_pcm_and_native() {
    for (i, operation, native) in [
        (0, ProcessingOperation::AudioSource, false),
        (1, ProcessingOperation::AudioPcm, false),
        (2, ProcessingOperation::AudioSource, true),
    ] {
        let s = SqliteStores::memory().unwrap();
        let (m, _) = v5_publication_with_policy_options(
            &s,
            13000 + i,
            true,
            false,
            operation,
            "semantic_text_first_v5",
            Some(thirty_policies(native)),
        );
        assert_eq!(m.plan.target_window_ms, 1_800_000);
        s.queue
            .bind_text_failure_batch(&m.worker, &m.parent_request_id, m.generation, 0)
            .unwrap();
        assert!(!s.materials.append_course_batch(&m).unwrap().replayed);
    }
}
#[test]
fn business_window_twenty_stream_publication_accepts_desktop_pcm_and_native() {
    for (i, operation, native) in [
        (0, ProcessingOperation::AudioSource, false),
        (1, ProcessingOperation::AudioPcm, false),
        (2, ProcessingOperation::AudioSource, true),
    ] {
        let s = SqliteStores::memory().unwrap();
        let mut policies = thirty_policies(native);
        policies.business = Some(serde_json::json!("twenty_minutes_v1"));
        policies.budget = Some(serde_json::json!("twenty_minute_joint_stream_v1"));
        let (m, _) = v5_publication_with_policy_options(
            &s,
            13300 + i,
            true,
            false,
            operation,
            "semantic_text_first_v5",
            Some(policies),
        );
        assert_eq!(m.plan.target_window_ms, 1_200_000);
        s.queue
            .bind_text_failure_batch(&m.worker, &m.parent_request_id, m.generation, 0)
            .unwrap();
        assert!(!s.materials.append_course_batch(&m).unwrap().replayed);
    }
}
#[test]
fn business_window_rejects_wrong_target_bare_identity_and_unknown_or_wrong_scope_policies() {
    for mode in 0..7 {
        let s = SqliteStores::memory().unwrap();
        let mut policies = thirty_policies(false);
        match mode {
            2 => policies.business = Some(serde_json::json!("future_window")),
            3 => policies.budget = Some(serde_json::json!("future_budget")),
            4 => policies.business = None,
            _ => {}
        }
        let (mut m, previous) = v5_publication_with_policy_options(
            &s,
            13100 + mode,
            true,
            true,
            ProcessingOperation::AudioSource,
            if mode == 5 {
                "cue_groups_and_text_v4"
            } else {
                "semantic_text_first_v5"
            },
            Some(policies),
        );
        if mode == 0 {
            m.plan.target_window_ms = 600_000;
            let id = m.plan.processing_identity.clone();
            rebind_v5_plan(&mut m, id);
        } else if mode == 1 {
            rebind_v5_plan(&mut m, previous);
        } else if mode == 6 {
            rebind_v5_plan(
                &mut m,
                format!(
                    "{}:batch-fixture-provider",
                    linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE
                ),
            );
        }
        assert!(s.materials.append_course_batch(&m).is_err(), "mode {mode}");
        assert!(s.materials.list().unwrap().is_empty());
    }
}
#[test]
fn business_window_old_uuid_cannot_change_frozen_window_and_budget() {
    let s = SqliteStores::memory().unwrap();
    let old = v5_prepared_publication(
        &s,
        13200,
        false,
        false,
        ProcessingOperation::AudioSource,
        "semantic_text_first_v5",
    );
    let mut command = s
        .queue
        .get(&old.parent_request_id)
        .unwrap()
        .unwrap()
        .command;
    let mut payload: serde_json::Value = serde_json::from_slice(&command.payload).unwrap();
    payload["business_batch_window_recipe"] = serde_json::json!("thirty_minutes_v1");
    payload["source_text_budget_recipe"] = serde_json::json!("thirty_minute_joint_v1");
    command.payload = serde_json::to_vec(&payload).unwrap();
    command.payload_hash = content_hash(&command.payload);
    assert!(s
        .queue
        .enqueue_named(&command, None, Some("My full lecture.mp4"), None)
        .is_err());
    assert_eq!(old.plan.target_window_ms, 600_000);
}
#[test]
fn business_window_policy_keeps_owner_cancel_generation_and_deleted_fences() {
    for mode in 0..4 {
        let s = SqliteStores::memory().unwrap();
        let (mut m, _) = v5_publication_with_policy_options(
            &s,
            13300 + mode,
            true,
            false,
            ProcessingOperation::AudioSource,
            "semantic_text_first_v5",
            Some(thirty_policies(true)),
        );
        match mode {
            0 => m.generation += 1,
            1 => m.worker.term += 1,
            2 | 3 => {
                let job = s.queue.get(&m.parent_request_id).unwrap().unwrap();
                let stopping = s.queue.cancel(&m.parent_request_id, job.revision).unwrap();
                if mode == 3 {
                    let stopped = s
                        .queue
                        .settle_cancel(
                            &m.worker,
                            &m.parent_request_id,
                            m.generation,
                            stopping.revision,
                        )
                        .unwrap();
                    s.queue
                        .purge(&m.parent_request_id, stopped.revision)
                        .unwrap();
                }
            }
            _ => unreachable!(),
        }
        assert!(s
            .queue
            .bind_text_failure_batch(&m.worker, &m.parent_request_id, m.generation, 0)
            .is_err());
        assert!(s.materials.append_course_batch(&m).is_err());
        assert!(s.materials.list().unwrap().is_empty());
    }
}

#[test]
fn native_ctc_v5_publication_accepts_direct_recorded_and_all_frozen_wrappers() {
    for (index, recorded, wrapped) in [
        (0, false, false),
        (1, true, false),
        (2, false, true),
        (3, true, true),
    ] {
        let stores = SqliteStores::memory().unwrap();
        let mut policies = if wrapped {
            thirty_policies(true)
        } else {
            FrozenPublicationPolicies {
                native: true,
                ..Default::default()
            }
        };
        if wrapped {
            policies.fallback = Some(serde_json::json!("anchored_three_rounds_v1"));
        }
        let (m, _) = v5_publication_with_policy_options(
            &stores,
            14000 + index,
            recorded,
            true,
            ProcessingOperation::AudioSource,
            "semantic_text_first_v5",
            Some(policies),
        );
        if recorded {
            stores
                .queue
                .bind_text_failure_batch(&m.worker, &m.parent_request_id, m.generation, 0)
                .unwrap();
        }
        assert!(!stores.materials.append_course_batch(&m).unwrap().replayed);
        assert!(stores.materials.append_course_batch(&m).unwrap().replayed);
    }
}

#[test]
fn native_ctc_v5_publication_rejects_bare_wrong_model_old_recipe_and_owner_fences() {
    use linewise_core::semantic_audio_identity::{
        semantic_audio_processing_identity, semantic_ctc_provider_identity,
    };
    for mode in 0..8 {
        let stores = SqliteStores::memory().unwrap();
        let (mut m, _) = v5_publication_with_policy_options(
            &stores,
            14100 + mode,
            false,
            true,
            ProcessingOperation::AudioSource,
            if mode == 3 {
                "cue_groups_and_text_v4"
            } else {
                "semantic_text_first_v5"
            },
            Some(FrozenPublicationPolicies {
                native: true,
                ..Default::default()
            }),
        );
        match mode {
            0 => rebind_v5_plan(&mut m, "batch-fixture-provider".into()),
            1 | 2 => {
                let provider = semantic_ctc_provider_identity(
                    if mode == 1 {
                        "other.onnx"
                    } else {
                        "models/english.onnx"
                    },
                    if mode == 2 {
                        "other-root"
                    } else {
                        "private/alignment"
                    },
                )
                .unwrap();
                rebind_v5_plan(
                    &mut m,
                    semantic_audio_processing_identity("batch-fixture-provider", Some(&provider))
                        .unwrap(),
                );
            }
            3 => {}
            4 => m.generation += 1,
            5 => m.worker.term += 1,
            6 => {
                let job = stores.queue.get(&m.parent_request_id).unwrap().unwrap();
                stores
                    .queue
                    .cancel(&m.parent_request_id, job.revision)
                    .unwrap();
            }
            7 => {
                let job = stores.queue.get(&m.parent_request_id).unwrap().unwrap();
                let stopping = stores
                    .queue
                    .cancel(&m.parent_request_id, job.revision)
                    .unwrap();
                let stopped = stores
                    .queue
                    .settle_cancel(
                        &m.worker,
                        &m.parent_request_id,
                        m.generation,
                        stopping.revision,
                    )
                    .unwrap();
                stores
                    .queue
                    .purge(&m.parent_request_id, stopped.revision)
                    .unwrap();
            }
            _ => unreachable!(),
        }
        assert!(
            stores.materials.append_course_batch(&m).is_err(),
            "mode {mode}"
        );
        assert!(stores.materials.list().unwrap().is_empty());
    }
}

#[test]
fn native_ctc_cloud_source_uses_frozen_cloud_binding_without_whisper_model() {
    let stores = SqliteStores::memory().unwrap();
    let (m, _) = v5_publication_with_policy_options(
        &stores,
        14200,
        false,
        true,
        ProcessingOperation::AudioSource,
        "semantic_text_first_v5",
        Some(FrozenPublicationPolicies {
            native: true,
            native_cloud: true,
            ..Default::default()
        }),
    );
    assert!(!stores.materials.append_course_batch(&m).unwrap().replayed);
    // An empty local model is not authority by itself: only a frozen nonempty
    // Cloud binding plus new CTC config may authorize this existing ASR route.
    for mode in 0..3 {
        let p = path();
        let stores = SqliteStores::open(&p).unwrap();
        let (m, _) = v5_publication_with_policy_options(
            &stores,
            14201 + mode,
            false,
            true,
            ProcessingOperation::AudioSource,
            "semantic_text_first_v5",
            Some(FrozenPublicationPolicies {
                native: true,
                native_cloud: true,
                ..Default::default()
            }),
        );
        let sql = Connection::open(p).unwrap();
        let bytes: Vec<u8> = sql
            .query_row(
                "SELECT command FROM processing_jobs WHERE request_id=?1",
                [&m.parent_request_id],
                |r| r.get(0),
            )
            .unwrap();
        let mut command: NewProcessingJob = serde_json::from_slice(&bytes).unwrap();
        let mut payload: serde_json::Value = serde_json::from_slice(&command.payload).unwrap();
        match mode {
            0 => {
                payload.as_object_mut().unwrap().remove("file_speech");
            }
            1 => payload["file_speech"]["kind"] = "local_whisper".into(),
            2 => payload["file_speech"]["identity"] = "".into(),
            _ => unreachable!(),
        }
        command.payload = serde_json::to_vec(&payload).unwrap();
        command.payload_hash = content_hash(&command.payload);
        sql.execute(
            "UPDATE processing_jobs SET command=?2 WHERE request_id=?1",
            rusqlite::params![m.parent_request_id, serde_json::to_vec(&command).unwrap()],
        )
        .unwrap();
        assert!(
            stores.materials.append_course_batch(&m).is_err(),
            "mode {mode}"
        );
    }
}

#[test]
fn native_unused_ctc_preserves_non_v5_base_without_granting_v5_identity() {
    for derived in [false, true] {
        let stores = SqliteStores::memory().unwrap();
        let (mut m, _) = v5_publication_with_policy_options(
            &stores,
            14300 + u64::from(derived),
            false,
            true,
            ProcessingOperation::AudioSource,
            "cue_groups_and_text_v4",
            Some(FrozenPublicationPolicies {
                native: true,
                ..Default::default()
            }),
        );
        if !derived {
            rebind_v5_plan(&mut m, "batch-fixture-provider".into());
        }
        let result = stores.materials.append_course_batch(&m);
        if derived {
            assert!(
                result.is_err(),
                "non-V5 does not authorize a semantic CTC identity"
            );
        } else {
            assert!(
                !result.unwrap().replayed,
                "configured but unused CTC cannot upgrade or block legacy native processing"
            );
        }
    }
}

#[test]
fn v6_prepared_publication_and_replay_keep_exact_frozen_identity_for_desktop_and_native_ctc() {
    for (i, recipe, native) in [
        (1, "semantic_text_first_v5", false),
        (2, "semantic_text_first_v5", true),
        (3, "referenced_processed_text_v6", false),
        (4, "referenced_processed_text_v6", true),
    ] {
        let stores = SqliteStores::memory().unwrap();
        let (m, _) = v5_publication_with_policy_options(
            &stores,
            14000 + i,
            false,
            true,
            ProcessingOperation::AudioSource,
            recipe,
            Some(FrozenPublicationPolicies {
                native,
                tail: true,
                ..Default::default()
            }),
        );
        let identity = m.plan.processing_identity.clone();
        assert!(!stores.materials.append_course_batch(&m).unwrap().replayed);
        assert!(stores.materials.append_course_batch(&m).unwrap().replayed);
        let cursor = stores
            .materials
            .course_batch_cursor(&m.next_material.material_id)
            .unwrap()
            .unwrap();
        assert_eq!(cursor.plan_id, m.plan.id().unwrap());
        assert_eq!(m.plan.processing_identity, identity);
        let mut changed = m.clone();
        changed.plan.processing_identity.push_str("-changed");
        assert!(stores.materials.append_course_batch(&changed).is_err());
    }
}

#[test]
fn v6_ctc_silero_parent_scope_accepts_frozen_acoustic_identity_for_all_audio_entries() {
    for (i, operation, native, native_cloud, recorded) in [
        (0, ProcessingOperation::AudioSource, false, false, false),
        (1, ProcessingOperation::AudioSource, false, false, true),
        (2, ProcessingOperation::AudioPcm, false, false, false),
        (3, ProcessingOperation::AudioSource, true, false, false),
        (4, ProcessingOperation::AudioSource, true, true, false),
    ] {
        let stores = SqliteStores::memory().unwrap();
        let (m, _) = v5_publication_with_policy_options(
            &stores,
            15000 + i,
            recorded,
            true,
            operation,
            "referenced_processed_text_v6",
            Some(FrozenPublicationPolicies {
                instance: None,
                native,
                native_cloud,
                tail: true,
                acoustic: Some(serde_json::json!({"model_path":"models/silero.onnx"})),
                fallback: Some(serde_json::json!("anchored_three_rounds_v1")),
                business: Some(serde_json::json!("twenty_minutes_v1")),
                budget: Some(serde_json::json!("twenty_minute_joint_stream_v1")),
            }),
        );
        if recorded {
            stores
                .queue
                .bind_text_failure_batch(&m.worker, &m.parent_request_id, m.generation, 0)
                .unwrap();
        }
        assert!(!stores.materials.append_course_batch(&m).unwrap().replayed);
    }
}
#[test]
fn v6_ctc_silero_parent_scope_still_rejects_wrong_acoustic_identity_and_owner_generation_cancel() {
    for mode in 0..6 {
        let stores = SqliteStores::memory().unwrap();
        let policies = FrozenPublicationPolicies {
            acoustic: Some(serde_json::json!({"model_path":"models/silero.onnx"})),
            tail: true,
            fallback: Some(serde_json::json!("anchored_three_rounds_v1")),
            business: Some(serde_json::json!("twenty_minutes_v1")),
            budget: Some(serde_json::json!("twenty_minute_joint_stream_v1")),
            ..Default::default()
        };
        let (mut m, _) = v5_publication_with_policy_options(
            &stores,
            15100 + mode,
            false,
            true,
            ProcessingOperation::AudioSource,
            "referenced_processed_text_v6",
            Some(policies.clone()),
        );
        match mode {
            0..=2 => {
                let mut wrong = policies;
                wrong.acoustic = match mode {
                    0 => None,
                    1 => Some(serde_json::json!({"model_path":"models/another-silero.onnx"})),
                    _ => {
                        let mut policy =
                            linewise_core::acoustic_boundary::BoundaryPolicy::default();
                        policy.preferred_padding_ms += 1;
                        Some(serde_json::json!({"model_path":"models/silero.onnx","policy":policy}))
                    }
                };
                let other = SqliteStores::memory().unwrap();
                let (different, _) = v5_publication_with_policy_options(
                    &other,
                    15100 + mode,
                    false,
                    true,
                    ProcessingOperation::AudioSource,
                    "referenced_processed_text_v6",
                    Some(wrong),
                );
                rebind_v5_plan(&mut m, different.plan.processing_identity);
            }
            3 => m.worker.term += 1,
            4 => m.generation += 1,
            5 => {
                let job = stores.queue.get(&m.parent_request_id).unwrap().unwrap();
                stores
                    .queue
                    .cancel(&m.parent_request_id, job.revision)
                    .unwrap();
            }
            _ => unreachable!(),
        }
        assert!(
            stores.materials.append_course_batch(&m).is_err(),
            "mode {mode}"
        );
        assert!(stores.materials.list().unwrap().is_empty());
    }
}

#[test]
fn bounded_tail_publication_keeps_original_overshooting_asr_bytes_and_hash() {
    let stores = SqliteStores::open(path()).unwrap();
    let mut mutation = seed(&stores, 99126);
    let original = br#"{"audio_info":{"duration":600000},"result":{"utterances":[{"start_time":591450,"end_time":600050,"text":"Retained sentence 0.","words":[{"start_time":599930,"end_time":600050,"text":"0."}]}]}}"#;
    let task_id = "overshooting-tail-original".to_owned();
    let request_hash = content_hash(b"unchanged captured ASR request");
    for step in [DispatchStep::Dispatched, DispatchStep::Sent] {
        stores
            .checkpoints
            .save(&Checkpoint {
                task_id: task_id.clone(),
                request_hash: request_hash.clone(),
                step,
                response_hash: None,
            })
            .unwrap();
    }
    let response_hash = content_hash(original);
    stores
        .checkpoints
        .save_response(
            &Checkpoint {
                task_id: task_id.clone(),
                request_hash: request_hash.clone(),
                step: DispatchStep::ResponsePersisted,
                response_hash: Some(response_hash.clone()),
            },
            original,
        )
        .unwrap();
    mutation.raw_evidence = vec![CourseBatchRawEvidence {
        task_id: task_id.clone(),
        request_hash,
        response_hash: response_hash.clone(),
    }];
    let cue = &mut mutation.next_material.raw.cues[0];
    cue.start_ms = 591450;
    cue.end_ms = 600000;
    cue.end_estimated = true;
    cue.words.clear();
    mutation.next_material.linear = mutation.next_material.raw.clone();
    mutation.next_material.sentences =
        linewise_core::segment_cues(&mutation.next_material.raw.cues, &[vec![0]]).unwrap();
    mutation.new_analyses = analyses(&mutation.next_material, 0);
    assert!(
        !stores
            .materials
            .append_course_batch(&mutation)
            .unwrap()
            .replayed
    );
    let saved = stores
        .materials
        .get(&mutation.next_material.material_id)
        .unwrap()
        .unwrap();
    assert_eq!(saved.raw.cues[0].end_ms, 600000);
    assert!(saved.raw.cues[0].end_estimated);
    assert!(saved.raw.cues[0].words.is_empty());
    assert_eq!(
        stores.checkpoints.raw_response(&task_id).unwrap(),
        Some(original.to_vec())
    );
    assert_eq!(
        stores
            .checkpoints
            .latest(&task_id)
            .unwrap()
            .unwrap()
            .response_hash,
        Some(response_hash)
    );
    assert!(
        stores
            .materials
            .append_course_batch(&mutation)
            .unwrap()
            .replayed
    );
}

#[test]
fn new_course_instance_can_publish_beside_retained_course_after_old_task_is_purged() {
    let stores = SqliteStores::memory().unwrap();
    let policies = FrozenPublicationPolicies {
        tail: true,
        ..Default::default()
    };
    let (old, _) = v5_publication_with_policy_options(
        &stores,
        19001,
        false,
        false,
        ProcessingOperation::AudioSource,
        "endpoint_processed_text_v8",
        Some(policies.clone()),
    );
    stores.materials.append_course_batch(&old).unwrap();
    let old_id = old.next_material.material_id.clone();
    let original = stores.materials.get(&old_id).unwrap().unwrap();
    let job = stores.queue.get(&old.parent_request_id).unwrap().unwrap();
    let cancelling = stores
        .queue
        .cancel(&old.parent_request_id, job.revision)
        .unwrap();
    let stopped = stores
        .queue
        .settle_cancel(
            &old.worker,
            &old.parent_request_id,
            old.generation,
            cancelling.revision,
        )
        .unwrap();
    stores
        .queue
        .purge(&old.parent_request_id, stopped.revision)
        .unwrap();
    assert!(stores.queue.get(&old.parent_request_id).unwrap().is_none());
    assert!(stores.materials.get(&old_id).unwrap().is_some());
    let cursor = stores
        .materials
        .course_batch_cursor(&old_id)
        .unwrap()
        .unwrap();
    assert_eq!((cursor.next_index, cursor.total_batches), (1, 2));
    let mut policies = policies;
    policies.instance = Some(serde_json::json!("request_scoped_v1"));
    let (fresh, _) = v5_publication_with_policy_options(
        &stores,
        19002,
        false,
        false,
        ProcessingOperation::AudioSource,
        "endpoint_processed_text_v8",
        Some(policies),
    );
    assert_ne!(fresh.next_material.material_id, old_id);
    assert!(
        !stores
            .materials
            .append_course_batch(&fresh)
            .unwrap()
            .replayed
    );
    assert!(
        stores
            .materials
            .append_course_batch(&fresh)
            .unwrap()
            .replayed
    );
    assert_eq!(stores.materials.get(&old_id).unwrap().unwrap(), original);
    assert_eq!(stores.materials.list().unwrap().len(), 2);
}

// Reproduce 0922: the preceding acoustic tail crosses the next source onset.
fn seam_batches(
    stores: &StoreBundle,
    n: u64,
) -> (CourseBatchAppendMutation, CourseBatchAppendMutation) {
    let mut first = seed(stores, n);
    first.next_material.linear.cues[0].end_ms = 1000;
    first.next_material.sentences[0].end_ms = 1000;
    stores.materials.append_course_batch(&first).unwrap();
    let mut suffix = material(&first.plan, 1);
    suffix.raw.cues[0].start_ms = 900;
    suffix.raw.cues[0].end_ms = 1700;
    suffix.linear = suffix.raw.clone();
    suffix.sentences = linewise_core::segment_cues(&suffix.linear.cues, &[vec![0]]).unwrap();
    suffix.linear.cues[0].start_ms = 800;
    suffix.sentences[0].start_ms = 800;
    let mut second = next(&first);
    second.next_material =
        linewise_core::text_batch::compose_prefix(first.next_material.clone(), suffix, false);
    second.new_analyses = analyses(&second.next_material, 1);
    (first, second)
}
#[test]
fn seam_margin_is_committed_with_suffix_and_historical_replay_never_restores_overlap() {
    let p = path();
    let stores = SqliteStores::open(&p).unwrap();
    let (first, second) = seam_batches(&stores, 9291);
    let sql = Connection::open(&p).unwrap();
    let id = &first.next_material.sentence_ids()[0];
    sql.execute(
        "INSERT INTO srs_records VALUES(?1,1,1,0,1,100,1000,100)",
        [id],
    )
    .unwrap();
    let learning = rows(&sql, "srs_records");
    let analysis = rows(&sql, "sentence_analysis");
    stores.materials.append_course_batch(&second).unwrap();
    let saved = stores
        .materials
        .get(&first.next_material.material_id)
        .unwrap()
        .unwrap();
    assert_eq!(saved.sentences[0].end_ms, 900);
    assert_eq!(saved.sentences[1].start_ms, 900);
    assert_eq!(saved.raw.cues[0], first.next_material.raw.cues[0]);
    let sentence: String = sql
        .query_row(
            "SELECT json FROM sentences WHERE sentence_id=?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<linewise_core::segmentation::Sentence>(&sentence).unwrap(),
        saved.sentences[0]
    );
    assert_eq!(rows(&sql, "srs_records"), learning);
    assert!(rows(&sql, "sentence_analysis").contains(&analysis[0]));
    assert!(
        stores
            .materials
            .append_course_batch(&first)
            .unwrap()
            .replayed
    );
    assert_eq!(
        stores.materials.get(&saved.material_id).unwrap().unwrap(),
        saved
    );
    assert_eq!(
        stores
            .materials
            .course_batch_cursor(&saved.material_id)
            .unwrap()
            .unwrap()
            .next_index,
        2
    );
}
#[test]
fn seam_margin_and_new_suffix_roll_back_together_on_publication_failure() {
    let p = path();
    let stores = SqliteStores::open(&p).unwrap();
    let (first, second) = seam_batches(&stores, 9292);
    let sql = Connection::open(&p).unwrap();
    let tables = [
        "materials",
        "sentences",
        "sentence_analysis",
        "course_batch_production",
        "course_batch_publications",
    ];
    let before: Vec<_> = tables.iter().map(|t| rows(&sql, t)).collect();
    sql.execute_batch("CREATE TRIGGER reject_seam_suffix BEFORE INSERT ON course_batch_publications BEGIN SELECT RAISE(ABORT,'fixture seam failure'); END;").unwrap();
    assert!(stores.materials.append_course_batch(&second).is_err());
    for (table, prior) in tables.iter().zip(before) {
        assert_eq!(rows(&sql, table), prior, "{table}");
    }
    assert_eq!(
        stores
            .materials
            .get(&first.next_material.material_id)
            .unwrap()
            .unwrap(),
        first.next_material
    );
    sql.execute_batch("DROP TRIGGER reject_seam_suffix;")
        .unwrap();
    assert!(
        !stores
            .materials
            .append_course_batch(&second)
            .unwrap()
            .replayed
    );
}
#[test]
fn seam_exception_cannot_hide_a_clipped_source_tail() {
    let stores = SqliteStores::memory().unwrap();
    let (first, mut second) = seam_batches(&stores, 9293);
    second.next_material.sentences[0].end_ms = 850;
    second.next_material.linear.cues[0].end_ms = 850;
    assert!(stores.materials.append_course_batch(&second).is_err());
    assert_eq!(
        stores
            .materials
            .get(&first.next_material.material_id)
            .unwrap()
            .unwrap(),
        first.next_material
    );
}

#[test]
fn prepared_media_append_accepts_evidence_bound_seam_and_keeps_translation_bindings() {
    let stores=SqliteStores::memory().unwrap();
    let mut first=prepared_batch(&stores,9294);
    first.next_material.linear.cues[0].end_ms=1000;
    first.next_material.sentences[0].end_ms=1000;
    stores.materials.append_course_batch(&first).unwrap();
    let old_snapshot=stores.materials.review_snapshot(&first.next_material.material_id).unwrap().unwrap();
    let mut second=next_prepared_batch(&stores,&first);
    let mut suffix=material(&first.plan,1);
    suffix.raw.cues[0].start_ms=900;
    suffix.raw.cues[0].end_ms=1700;
    suffix.linear=suffix.raw.clone();
    suffix.sentences=linewise_core::segment_cues(&suffix.linear.cues,&[vec![0]]).unwrap();
    suffix.linear.cues[0].start_ms=800;
    suffix.sentences[0].start_ms=800;
    second.next_material=linewise_core::text_batch::compose_prefix(first.next_material.clone(),suffix,false);
    second.new_analyses=analyses(&second.next_material,1);
    bind_prepared_suffix(&mut second);
    stores.materials.append_course_batch(&second).unwrap();
    let saved=stores.materials.review_snapshot(&first.next_material.material_id).unwrap().unwrap();
    assert_eq!(saved.material.sentences[0].end_ms,900);
    assert_eq!(saved.analyses[0],old_snapshot.analyses[0]);
    assert_eq!(saved.choices[0],old_snapshot.choices[0]);
    assert_eq!(saved.analyses[1],Some(second.new_analyses[0].clone()));
    assert_eq!(stores.materials.media_assets(&first.next_material.material_id).unwrap().unwrap().clean_audio_path,"prepared-second.wav");
}
