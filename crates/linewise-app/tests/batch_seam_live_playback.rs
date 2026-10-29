//! Private SQLite publication fixtures. No API, model or user database.
use linewise_core::{
    cachekey::content_hash,
    course_batch_publication::*,
    course_batches::CourseBatchPlan,
    execution::{Checkpoint, Material, MediaAssets, SentenceAnalysis, SentenceChoice},
    mute::{MuteSpans, ProcessedAudioContract},
    ports::StoreBundle,
    processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
    DispatchStep, Subtitle, SubtitleCue,
};
use linewise_storage::SqliteStores;
fn uuid(n: u64) -> String {
    format!("019a0000-0000-7000-8000-{n:012x}")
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
use linewise_app::{playback::PlaybackIntent, App};
use linewise_providers::transport::UnconfiguredProvider;
use std::sync::Arc;
fn audit_second(first: &CourseBatchAppendMutation) -> CourseBatchAppendMutation {
    let mut tail = material(&first.plan, 1);
    tail.raw.cues[0].start_ms = 900;
    tail.raw.cues[0].end_ms = 1700;
    tail.linear = tail.raw.clone();
    tail.sentences = linewise_core::segment_cues(&tail.linear.cues, &[vec![0]]).unwrap();
    let mut second = next(first);
    second.next_material =
        linewise_core::text_batch::compose_prefix(first.next_material.clone(), tail, false);
    second.new_analyses = analyses(&second.next_material, 1);
    second
}
fn audit_first(stores: &StoreBundle, n: u64, prepared: bool) -> CourseBatchAppendMutation {
    let mut first = seed(stores, n);
    first.next_material.sentences[0].end_ms = 1000;
    first.next_material.linear.cues[0].end_ms = 1000;
    if prepared {
        first.new_analyses[0].translation_source_hash = Some(content_hash(
            first.next_material.sentences[0].raw_text.as_bytes(),
        ));
        let media = first.initial_media.clone().unwrap();
        first.prepared_media = Some(CourseBatchPreparedMedia {
            expected_prefix: None,
            expected_media: media.clone(),
            next_media: media,
        });
    }
    first
}
#[test]
fn published_seam_refreshes_live_playback_and_fences_previous_generation() {
    for prepared in [false, true] {
        let stores = SqliteStores::memory().unwrap();
        let first = audit_first(&stores, 9401, prepared);
        let app = App::new(stores, Arc::new(UnconfiguredProvider));
        app.append_course_batch(&first).unwrap();
        let before = app
            .playback(
                &first.next_material.material_id,
                PlaybackIntent::Snapshot {},
            )
            .unwrap();
        assert_eq!(before.end_ms, 1000);
        let mut second = audit_second(&first);
        if prepared {
            second.new_analyses[0].translation_source_hash = Some(content_hash(
                second.next_material.sentences[1].raw_text.as_bytes(),
            ));
            let media = app
                .media_assets(&first.next_material.material_id)
                .unwrap()
                .unwrap();
            second.prepared_media = Some(CourseBatchPreparedMedia {
                expected_prefix: app
                    .course_batch_snapshot(&first.next_material.material_id)
                    .unwrap(),
                expected_media: media.clone(),
                next_media: media,
            });
        }
        app.append_course_batch(&second).unwrap();
        let stored = app
            .material(&first.next_material.material_id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.sentences.len(), 2);
        assert_eq!(stored.sentences[0].end_ms, 900);
        let cached = app
            .playback(
                &first.next_material.material_id,
                PlaybackIntent::Snapshot {},
            )
            .unwrap();
        assert_eq!(cached.end_ms, 900);
        assert_ne!(cached.generation, before.generation);
        assert!(cached.can_next_sentence);
        let after_stale = app
            .playback(
                &first.next_material.material_id,
                PlaybackIntent::Ended {
                    generation: before.generation,
                    play_until_ms: 1000,
                },
            )
            .unwrap();
        assert_eq!(after_stale.end_ms, 900);
        assert_eq!(after_stale.position_ms, cached.position_ms);
        assert_eq!(after_stale.playing, cached.playing);

        assert!(app
            .playback(
                &first.next_material.material_id,
                PlaybackIntent::Select {
                    sentence_id: stored.sentence_ids()[1].clone()
                }
            )
            .is_ok());
        let replay = app.append_course_batch(&first).unwrap();
        assert!(replay.replayed);
        let after_replay = app
            .playback(
                &first.next_material.material_id,
                PlaybackIntent::Snapshot {},
            )
            .unwrap();
        assert_eq!(after_replay.sentence_index, 1);
    }
}
#[test]
fn margin_reclaim_preserves_explicit_user_range_in_storage_and_projection() {
    use linewise_core::{
        acoustic_boundary::TimeRange, sentence_playback_bounds::UserPlaybackBounds,
    };
    for prepared in [false, true] {
        let stores = SqliteStores::memory().unwrap();
        let first = audit_first(&stores, 9402, prepared);
        let materials = stores.materials.clone();
        let app = App::new(stores, Arc::new(UnconfiguredProvider));
        app.append_course_batch(&first).unwrap();
        let mut choice = SentenceChoice {
            sentence_id: first.next_material.sentence_ids()[0].clone(),
            ..Default::default()
        };
        choice.playback_bounds = Some(UserPlaybackBounds {
            source_hash: first.next_material.source_hash.clone(),
            source_text_hash: content_hash(first.next_material.sentences[0].raw_text.as_bytes()),
            evidence: TimeRange {
                start_ms: 100,
                end_ms: 1000,
            },
            playback: TimeRange {
                start_ms: 0,
                end_ms: 1300,
            },
        });
        materials.save_sentence_choice(&choice).unwrap();
        assert!(app
            .course(&first.next_material.material_id)
            .unwrap()
            .sentences[0]
            .playback_bounds
            .is_some());
        let mut second = audit_second(&first);
        if prepared {
            second.new_analyses[0].translation_source_hash = Some(content_hash(
                second.next_material.sentences[1].raw_text.as_bytes(),
            ));
            let media = app
                .media_assets(&first.next_material.material_id)
                .unwrap()
                .unwrap();
            second.prepared_media = Some(CourseBatchPreparedMedia {
                expected_prefix: app
                    .course_batch_snapshot(&first.next_material.material_id)
                    .unwrap(),
                expected_media: media.clone(),
                next_media: media,
            });
        }
        app.append_course_batch(&second).unwrap();
        let course = app.course(&first.next_material.material_id).unwrap();
        assert_eq!(
            course.sentences[0].playback_bounds,
            choice.playback_bounds.as_ref().map(|b| b.playback)
        );
        let saved = materials
            .review_snapshot(&first.next_material.material_id)
            .unwrap()
            .unwrap()
            .choices[0]
            .clone();
        assert_eq!(
            saved.playback_bounds.as_ref().unwrap().playback,
            choice.playback_bounds.as_ref().unwrap().playback
        );
        assert_eq!(saved.playback_bounds.as_ref().unwrap().evidence.end_ms, 900);
        assert!(saved.playback_bounds.as_ref().unwrap().matches(
            &first.next_material.source_hash,
            &app.material(&first.next_material.material_id)
                .unwrap()
                .unwrap()
                .sentences[0]
        ));
    }
}
