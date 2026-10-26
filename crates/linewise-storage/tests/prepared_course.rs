//! Atomic prepared publication against real SQLite; no model, network or media IO.
use linewise_core::{
    cachekey::content_hash,
    course_batch_publication::{CourseBatchAppendMutation, CourseBatchRawEvidence},
    course_batches::CourseBatchPlan,
    course_deletion::{CourseRemovalJob, CourseRemovalMutation, RemoveMyCourseRequest},
    execution::{Checkpoint, Material, MediaAssets, PreparedCourseMutation, SentenceAnalysis},
    mute::{MuteSpans, ProcessedAudioContract},
    ports::StoreBundle,
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
    DispatchStep, Subtitle, SubtitleCue,
};
use linewise_storage::SqliteStores;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
fn uuid(n: u64) -> String {
    format!("019a0000-0000-7000-8000-{n:012x}")
}
fn path() -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "linewise-prepared-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}
fn job(n: u64, operation: ProcessingOperation, payload: Value) -> NewProcessingJob {
    let payload = serde_json::to_vec(&payload).unwrap();
    NewProcessingJob {
        request_id: uuid(n),
        operation,
        payload_hash: content_hash(&payload),
        payload,
        service_identity: "prepared-fixture".into(),
        file_envelope: None,
        created_at_ms: 100,
    }
}
fn prepare_payload(n: u64, id: &str) -> Value {
    json!({"version":1,"command":{"prepare":{"request":{"request_id":uuid(n),"material_id":id,
        "target_language":"zh","batch_review":{"mode":"disabled"}},"translation_recipe":"neighbor_context_v1"}}})
}
fn fixture(
    media: bool,
    operation: ProcessingOperation,
    transform: impl FnOnce(&mut Value),
) -> (std::path::PathBuf, StoreBundle, PreparedCourseMutation) {
    let p = path();
    let stores = SqliteStores::open(&p).unwrap();
    let plan =
        CourseBatchPlan::new(content_hash(b"source"), "prepared-fixture".into(), 600_000).unwrap();
    let raw = Subtitle {
        lang: "en".into(),
        cues: vec![SubtitleCue {
            id: 0,
            start_ms: 0,
            end_ms: 1000,
            end_estimated: false,
            text: "Hello.".into(),
            words: vec![],
        }],
    };
    let material = Material {
        material_id: plan.course_id().unwrap(),
        source_hash: plan.source_hash.clone(),
        processing_fingerprint: plan.id().unwrap(),
        sentences: linewise_core::segment_cues(&raw.cues, &[vec![0]]).unwrap(),
        raw: raw.clone(),
        linear: raw,
    };
    let analysis = SentenceAnalysis {
        word_timing_policy: None,
        sentence_id: material.sentence_ids()[0].clone(),
        script: None,
        target_language: String::new(),
        translation: String::new(),
        translation_source_hash: None,
        fallback_reason: None,
    };
    let assets = MediaAssets {
        material_id: material.material_id.clone(),
        source_media_path: None,
        raw_audio_path: "original.wav".into(),
        clean_audio_path: "original.wav".into(),
        rendered_sha256: content_hash(b"pcm"),
        contract: ProcessedAudioContract {
            source_pcm_samples: 9_600_000,
            rendered_pcm_samples: 9_600_000,
            sample_rate_hz: 16_000,
            mute_spans: MuteSpans::default(),
        },
        acoustic_media_identity: None,
        acoustic_boundaries: None,
    };
    let original = job(1, ProcessingOperation::AudioSource, json!({}));
    stores.queue.enqueue(&original, None).unwrap();
    let worker = stores
        .queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "prepared-worker".into(),
        ))
        .unwrap();
    let active = stores.queue.claim_next(&worker).unwrap().unwrap();
    if media {
        let request_hash = content_hash(b"asr-request");
        let response_hash = content_hash(b"asr-response");
        for step in [DispatchStep::Dispatched, DispatchStep::Sent] {
            stores
                .checkpoints
                .save(&Checkpoint {
                    task_id: "fixture-asr".into(),
                    request_hash: request_hash.clone(),
                    step,
                    response_hash: None,
                })
                .unwrap();
        }
        stores
            .checkpoints
            .save_response(
                &Checkpoint {
                    task_id: "fixture-asr".into(),
                    request_hash: request_hash.clone(),
                    step: DispatchStep::ResponsePersisted,
                    response_hash: Some(response_hash.clone()),
                },
                b"asr-response",
            )
            .unwrap();
        stores
            .materials
            .append_course_batch(&CourseBatchAppendMutation {
                parent_request_id: original.request_id.clone(),
                worker: worker.clone(),
                generation: active.generation,
                plan,
                batch_index: 0,
                expected_next_index: 0,
                next_material: material.clone(),
                new_analyses: vec![analysis],
                initial_media: Some(assets),
                raw_evidence: vec![CourseBatchRawEvidence {
                    task_id: "fixture-asr".into(),
                    request_hash,
                    response_hash,
                }],
                local_chunk_evidence: None,
                prepared_media: None,
            })
            .unwrap();
    } else {
        stores.materials.put(&material).unwrap();
        stores.materials.save_analysis(&analysis).unwrap();
    }
    let result = serde_json::to_vec(&json!({"material_id":material.material_id})).unwrap();
    stores
        .idempotency
        .begin_processing(
            &original.request_id,
            "source-business",
            &original.service_identity,
            None,
            100,
        )
        .unwrap();
    stores
        .idempotency
        .finish(&original.request_id, "source-business", &result)
        .unwrap();
    stores
        .queue
        .complete(
            &worker,
            &original.request_id,
            active.generation,
            active.revision,
            &result,
        )
        .unwrap();
    let mut payload = prepare_payload(2, &material.material_id);
    transform(&mut payload);
    let next = job(2, operation, payload);
    stores.queue.enqueue(&next, None).unwrap();
    let active = stores.queue.claim_next(&worker).unwrap().unwrap();
    let expected = stores
        .materials
        .review_snapshot(&material.material_id)
        .unwrap()
        .unwrap();
    let expected_media = stores
        .materials
        .media_assets(&material.material_id)
        .unwrap();
    let mut analysis = expected.analyses[0].clone().unwrap();
    analysis.target_language = "zh".into();
    analysis.translation = "你好。".into();
    analysis.translation_source_hash = Some(content_hash(b"Hello."));
    let m = PreparedCourseMutation {
        parent_request_id: next.request_id,
        worker,
        generation: active.generation,
        expected,
        next_media: expected_media.clone(),
        expected_media,
        analyses: vec![analysis],
    };
    (p, stores, m)
}
fn rows(sql: &Connection, table: &str) -> Vec<Vec<rusqlite::types::Value>> {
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
fn admitted_prepare_with_new_uuid_can_publish_existing_audio_parent_and_preserve_learning() {
    let (p, s, m) = fixture(true, ProcessingOperation::Prepare, |_| {});
    assert_ne!(
        s.materials
            .course_batch_cursor(&m.expected.material.material_id)
            .unwrap()
            .unwrap()
            .parent_request_id,
        m.parent_request_id
    );
    let sql = Connection::open(&p).unwrap();
    sql.execute(
        "INSERT INTO practice_events VALUES('event',?1,?2,'{}')",
        params![m.expected.material.material_id, m.analyses[0].sentence_id],
    )
    .unwrap();
    sql.execute(
        "INSERT INTO srs_records VALUES(?1,1.0,2.0,0,1,1,2,3)",
        [&m.analyses[0].sentence_id],
    )
    .unwrap();
    let tables = [
        "practice_events",
        "srs_records",
        "course_batch_production",
        "processing_jobs",
    ];
    let before = tables.iter().map(|t| rows(&sql, t)).collect::<Vec<_>>();
    s.materials.publish_prepared_course(&m).unwrap();
    s.materials.publish_prepared_course(&m).unwrap();
    assert_eq!(
        s.materials.analysis(&m.analyses[0].sentence_id).unwrap(),
        Some(m.analyses[0].clone())
    );
    for (t, b) in tables.iter().zip(before) {
        assert_eq!(rows(&sql, t), b, "{t}");
    }
}
#[test]
fn true_text_only_prepare_commits_without_creating_a_media_record_and_replays() {
    let (p, s, m) = fixture(false, ProcessingOperation::Prepare, |_| {});
    assert!(m.expected_media.is_none() && m.next_media.is_none());
    let sql = Connection::open(&p).unwrap();
    s.materials.publish_prepared_course(&m).unwrap();
    s.materials.publish_prepared_course(&m).unwrap();
    assert!(rows(&sql, "material_media").is_empty());
    assert_eq!(
        s.materials.analysis(&m.analyses[0].sentence_id).unwrap(),
        Some(m.analyses[0].clone())
    );
    drop(s);
    let cold = SqliteStores::open(&p).unwrap();
    assert!(cold
        .materials
        .media_assets(&m.expected.material.material_id)
        .unwrap()
        .is_none());
    assert_eq!(
        cold.materials.analysis(&m.analyses[0].sentence_id).unwrap(),
        Some(m.analyses[0].clone())
    );
}
#[test]
fn media_none_cannot_remove_actual_audio_and_mixed_pairs_never_write() {
    let (p, s, m) = fixture(true, ProcessingOperation::Prepare, |_| {});
    let sql = Connection::open(&p).unwrap();
    let before = (
        rows(&sql, "material_media"),
        rows(&sql, "sentence_analysis"),
    );
    for mode in [0, 1, 2] {
        let mut bad = m.clone();
        if mode != 1 {
            bad.expected_media = None;
        }
        if mode != 2 {
            bad.next_media = None;
        }
        assert!(s.materials.publish_prepared_course(&bad).is_err());
    }
    assert_eq!(
        before,
        (
            rows(&sql, "material_media"),
            rows(&sql, "sentence_analysis")
        )
    );
}
#[test]
fn prepare_authorization_requires_exact_operation_target_request_recipe_and_command_shape() {
    for scenario in 0..9 {
        let (p, s, m) = fixture(
            false,
            if scenario == 0 {
                ProcessingOperation::TextMemory
            } else {
                ProcessingOperation::Prepare
            },
            |v| match scenario {
                1 => v["command"]["prepare"]["request"]["material_id"] = "other".into(),
                2 => v["command"]["prepare"]["request"]["request_id"] = uuid(99).into(),
                3 => {
                    v["command"]["prepare"]["request"]
                        .as_object_mut()
                        .unwrap()
                        .remove("batch_review");
                }
                4 => {
                    v["command"]["prepare"]["request"]["batch_review"] =
                        json!({"mode":"configured"})
                }
                5 => v["command"]["text"] = json!({}),
                6 => v["version"] = 2.into(),
                7 => v["command"]["prepare"]["request"]["unknown"] = true.into(),
                8 => v["command"]["prepare"]["translation_recipe"] = "future".into(),
                _ => {}
            },
        );
        let sql = Connection::open(&p).unwrap();
        let before = rows(&sql, "sentence_analysis");
        assert!(
            s.materials.publish_prepared_course(&m).is_err(),
            "scenario {scenario}"
        );
        assert_eq!(rows(&sql, "sentence_analysis"), before);
    }
}
#[test]
fn new_prepare_keeps_generation_owner_cancel_snapshot_media_and_deleted_fences() {
    for scenario in 0..7 {
        let (p, s, mut m) = fixture(true, ProcessingOperation::Prepare, |_| {});
        let sql = Connection::open(&p).unwrap();
        match scenario {
            0 => m.generation += 1,
            1 => m.worker.term += 1,
            2 => {
                let active = s.queue.get(&m.parent_request_id).unwrap().unwrap();
                s.queue
                    .cancel(&m.parent_request_id, active.revision)
                    .unwrap();
            }
            3 => {
                let mut a = m.expected.analyses[0].clone().unwrap();
                a.fallback_reason = Some("user changed".into());
                s.materials.save_analysis(&a).unwrap();
            }
            4 => {
                let mut a = m.expected_media.clone().unwrap();
                a.clean_audio_path = "user.wav".into();
                s.materials.save_media_assets(&a).unwrap();
            }
            5 => {
                let active = s.queue.get(&m.parent_request_id).unwrap().unwrap();
                let stopping = s
                    .queue
                    .cancel(&m.parent_request_id, active.revision)
                    .unwrap();
                let stopped = s
                    .queue
                    .settle_cancel(
                        &m.worker,
                        &m.parent_request_id,
                        m.generation,
                        stopping.revision,
                    )
                    .unwrap();
                s.materials
                    .remove_my_course(&CourseRemovalMutation {
                        request: RemoveMyCourseRequest {
                            request_id: uuid(30),
                            material_id: m.expected.material.material_id.clone(),
                            now_ms: 100,
                        },
                        related_jobs: vec![CourseRemovalJob {
                            request_id: m.parent_request_id.clone(),
                            revision: stopped.revision,
                        }],
                        owned_files: vec![],
                    })
                    .unwrap();
            }
            6 => {
                let mut command = s.queue.get(&m.parent_request_id).unwrap().unwrap().command;
                command.payload_hash = content_hash(b"tampered");
                sql.execute(
                    "UPDATE processing_jobs SET command=?2 WHERE request_id=?1",
                    params![m.parent_request_id, serde_json::to_vec(&command).unwrap()],
                )
                .unwrap();
            }
            _ => unreachable!(),
        }
        let before = rows(&sql, "sentence_analysis");
        assert!(
            s.materials.publish_prepared_course(&m).is_err(),
            "scenario {scenario}"
        );
        assert_eq!(rows(&sql, "sentence_analysis"), before);
    }
}
#[test]
fn paired_some_media_preserves_legacy_json_bytes_and_content_hash() {
    let (_, _, m) = fixture(true, ProcessingOperation::Prepare, |_| {});
    let legacy = json!({"parent_request_id":m.parent_request_id,"worker":m.worker,"generation":m.generation,
        "expected":m.expected,"expected_media":m.expected_media.as_ref().unwrap(),"analyses":m.analyses,
        "next_media":m.next_media.as_ref().unwrap()});
    let encoded = serde_json::to_value(&m).unwrap();
    assert_eq!(encoded, legacy);
    let bytes = serde_json::to_vec(&m).unwrap();
    // Struct field order is the historical declaration order, not Value's sorted map order.
    let old=format!("{{\"parent_request_id\":{},\"worker\":{},\"generation\":{},\"expected\":{},\"expected_media\":{},\"analyses\":{},\"next_media\":{}}}",
        serde_json::to_string(&m.parent_request_id).unwrap(),serde_json::to_string(&m.worker).unwrap(),m.generation,
        serde_json::to_string(&m.expected).unwrap(),serde_json::to_string(m.expected_media.as_ref().unwrap()).unwrap(),
        serde_json::to_string(&m.analyses).unwrap(),serde_json::to_string(m.next_media.as_ref().unwrap()).unwrap());
    assert_eq!(bytes, old.as_bytes());
    assert_eq!(content_hash(&bytes), content_hash(old.as_bytes()));
}

#[test]
fn batched_text_recipe_alone_authorizes_exact_prepare_with_existing_protections() {
    for media in [true, false] {
        let (_, s, m) = fixture(media, ProcessingOperation::Prepare, |payload| {
            let request = payload["command"]["prepare"]["request"]
                .as_object_mut()
                .unwrap();
            request.remove("batch_review");
            request.insert("text_batch_recipe".into(), json!("cue_groups_and_text_v1"));
        });
        s.materials.publish_prepared_course(&m).unwrap();
        assert_eq!(
            s.materials.analysis(&m.analyses[0].sentence_id).unwrap(),
            Some(m.analyses[0].clone())
        );
    }
}
#[test]
fn invalid_batched_text_recipe_cannot_authorize_prepared_publication() {
    let (_, s, m) = fixture(false, ProcessingOperation::Prepare, |payload| {
        let request = payload["command"]["prepare"]["request"]
            .as_object_mut()
            .unwrap();
        request.remove("batch_review");
        request.insert(
            "text_batch_recipe".into(),
            json!("future_unsupported_recipe"),
        );
    });
    assert!(s.materials.publish_prepared_course(&m).is_err());
    assert_eq!(
        s.materials
            .review_snapshot(&m.expected.material.material_id)
            .unwrap(),
        Some(m.expected)
    );
}
