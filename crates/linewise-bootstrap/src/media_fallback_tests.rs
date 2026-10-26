//! Actual owned PCM and SQLite; only the clean-output destination is faulted.
use super::*;
use linewise_app::{preparation::PrepareCourseRequest, AppError};
use linewise_core::{
    execution::{Material, SentenceAnalysis},
    guard::apply_edit_script,
    ports::StorageError,
    timing::WordSpanRange,
    EditOp, EditOpKind, EditScript, Reason, Span, Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::transport::UnconfiguredProvider;
use linewise_storage::SqliteStores;
use std::sync::Arc;

struct Fixture {
    root: PathBuf,
    app: App,
    materials: Arc<dyn linewise_core::ports::MaterialRepo>,
    original: MediaAssets,
}
impl Fixture {
    fn new() -> Self {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/media-fallback")
            .join(format!(
                "{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&root).unwrap();
        let pcm = root.join("input.wav");
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&96036_u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&16000_u32.to_le_bytes());
        bytes.extend_from_slice(&32000_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&96000_u32.to_le_bytes());
        for _ in 0..48000 {
            bytes.extend_from_slice(&1200_i16.to_le_bytes());
        }
        std::fs::write(&pcm, bytes).unwrap();
        let stores = SqliteStores::open(root.join("state.sqlite")).unwrap();
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![
                SubtitleCue {
                    id: 0,
                    start_ms: 100,
                    end_ms: 900,
                    end_estimated: false,
                    text: "Um hello.".into(),
                    words: vec![
                        WordSpan {
                            text: "Um".into(),
                            start_ms: 100,
                            end_ms: 400,
                            confidence: None,
                        },
                        WordSpan {
                            text: "hello.".into(),
                            start_ms: 500,
                            end_ms: 900,
                            confidence: None,
                        },
                    ],
                },
                SubtitleCue {
                    id: 1,
                    start_ms: 1500,
                    end_ms: 2200,
                    end_estimated: false,
                    text: "Goodbye.".into(),
                    words: vec![],
                },
            ],
        };
        let material = Material {
            material_id: "course".into(),
            source_hash: content_hash(b"owned fixture"),
            processing_fingerprint: content_hash(b"declared fixture v1"),
            sentences: linewise_core::segment_cues(&raw.cues, &[vec![0], vec![1]]).unwrap(),
            raw: raw.clone(),
            linear: raw,
        };
        stores.materials.put(&material).unwrap();
        let materials = stores.materials.clone();
        let app = App::new(stores, Arc::new(UnconfiguredProvider));
        let original = attach_pcm(
            &app,
            "course",
            &pcm,
            &root.join("media"),
            &ProcessControl::default(),
        )
        .unwrap();
        let script = EditScript {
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
                    src_span: Span { start: 2, end: 9 },
                    new_text: None,
                    ts: None,
                    grounded: None,
                    reason: None,
                },
            ],
        };
        let edited = apply_edit_script("Um hello.", &script);
        materials
            .save_analysis(&SentenceAnalysis {
                word_timing_policy: None,
                sentence_id: material.sentence_ids()[0].clone(),
                script: Some(script),
                target_language: "zh".into(),
                translation: "你好。".into(),
                translation_source_hash: Some(content_hash(edited.as_bytes())),
                fallback_reason: Some("先前清洗诊断保留".into()),
            })
            .unwrap();
        materials
            .save_analysis(&SentenceAnalysis {
                word_timing_policy: None,
                sentence_id: material.sentence_ids()[1].clone(),
                script: None,
                target_language: "zh".into(),
                translation: "再见。".into(),
                translation_source_hash: Some(content_hash(b"Goodbye.")),
                fallback_reason: None,
            })
            .unwrap();
        assert_eq!(app.audio_plan("course").unwrap().spans.len(), 1);
        std::fs::write(
            root.join("blocked-output"),
            b"controlled output directory failure",
        )
        .unwrap();
        Self {
            root,
            app,
            materials,
            original,
        }
    }
    fn request(&self) -> PrepareCourseRequest {
        PrepareCourseRequest {
            text_batch_recipe: None,
            batch_review: None,
            request_id: "019a0000-0000-7000-8000-000000008811".into(),
            material_id: "course".into(),
            target_language: "zh".into(),
        }
    }
    fn fail_clean(
        &self,
        app: &App,
        course: &linewise_app::workspace::CourseView,
    ) -> Result<(), AppError> {
        complete_prepared_media_with(app, course, |app, id, pcm, _, control| {
            render_pcm_assets(app, id, pcm, &self.root.join("blocked-output"), control)
        })
    }
}

#[test]
fn optional_clean_output_failure_completes_original_and_replays_same_durable_version() {
    futures::executor::block_on(async {
        let mut fixture = Fixture::new();
        let request = fixture.request();
        let root = fixture.root.clone();
        let original_bytes = std::fs::read(&fixture.original.raw_audio_path).unwrap();
        let result = fixture
            .app
            .prepare_course_with_completion(request.clone(), 100, |app, course| {
                complete_prepared_media_with(app, course, |app, id, pcm, _, control| {
                    render_pcm_assets(app, id, pcm, &root.join("blocked-output"), control)
                })
            })
            .await
            .unwrap();
        assert_eq!(result.sentences[0].clean_text, "Um hello.");
        assert!(result.sentences[0].translation.is_none());
        let reason = result.sentences[0].fallback_reason.as_deref().unwrap();
        assert!(reason.contains("处理音轨未完成"));
        assert!(reason.contains("先前清洗诊断保留"));
        assert!(reason.contains("译文与原文版本不符"));
        assert_eq!(result.sentences[1].translation.as_deref(), Some("再见。"));
        assert!(fixture.app.audio_plan("course").unwrap().spans.is_empty());
        let assets = fixture.app.media_assets("course").unwrap().unwrap();
        assert_eq!(assets.clean_audio_path, assets.raw_audio_path);
        assert!(assets.contract.mute_spans.spans.is_empty());
        wav::verify_rendered(
            Path::new(&assets.clean_audio_path),
            &assets.contract,
            &ProcessControl::default(),
        )
        .unwrap();
        assert_eq!(
            std::fs::read(&assets.raw_audio_path).unwrap(),
            original_bytes
        );
        let replayed = fixture
            .app
            .prepare_course_with_completion(request.clone(), 101, |_, _| {
                panic!("completed UUID must not rerender or resend")
            })
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(&replayed).unwrap(),
            serde_json::to_value(&result).unwrap()
        );
        drop(fixture);
        let mut app = App::new(
            SqliteStores::open(root.join("state.sqlite")).unwrap(),
            Arc::new(UnconfiguredProvider),
        );
        let cold = app.course("course").unwrap();
        assert_eq!(
            serde_json::to_value(&cold).unwrap(),
            serde_json::to_value(&result).unwrap()
        );
        assert_eq!(app.media_assets("course").unwrap().unwrap(), assets);
        let cold_replay = app
            .prepare_course_with_completion(request, 102, |_, _| {
                panic!("cold completed UUID cannot call completion")
            })
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(cold_replay).unwrap(),
            serde_json::to_value(result).unwrap()
        );
    });
}

#[test]
fn successful_clean_render_keeps_accepted_text_and_current_translation() {
    futures::executor::block_on(async {
        let mut fixture = Fixture::new();
        let request = fixture.request();
        let candidate = fixture.app.course("course").unwrap();
        let result = fixture
            .app
            .prepare_course_with_completion(request, 100, complete_prepared_media)
            .await
            .unwrap();
        assert_eq!(
            result.sentences[0].clean_text,
            candidate.sentences[0].clean_text
        );
        assert_eq!(result.sentences[0].translation.as_deref(), Some("你好。"));
        assert_eq!(result.sentences[1].translation.as_deref(), Some("再见。"));
        let media = fixture.app.media_assets("course").unwrap().unwrap();
        assert_eq!(media.contract.mute_spans.spans.len(), 1);
        assert_ne!(media.clean_audio_path, media.raw_audio_path);
        wav::verify_rendered(
            Path::new(&media.clean_audio_path),
            &media.contract,
            &ProcessControl::default(),
        )
        .unwrap();
    });
}

#[test]
fn fallback_storage_failure_rolls_back_all_text_and_media_together() {
    let fixture = Fixture::new();
    let before = fixture
        .materials
        .review_snapshot("course")
        .unwrap()
        .unwrap();
    let connection = rusqlite::Connection::open(fixture.root.join("state.sqlite")).unwrap();
    connection.execute_batch("CREATE TRIGGER reject_media_fallback BEFORE UPDATE ON material_media BEGIN SELECT RAISE(ABORT,'controlled media write failure'); END;").unwrap();
    drop(connection);
    let course = fixture.app.course("course").unwrap();
    assert!(matches!(
        fixture.fail_clean(&fixture.app, &course),
        Err(AppError::Storage(_))
    ));
    assert_eq!(
        fixture
            .materials
            .review_snapshot("course")
            .unwrap()
            .unwrap(),
        before
    );
    assert_eq!(
        fixture.app.media_assets("course").unwrap().unwrap(),
        fixture.original
    );
}

#[test]
fn fallback_never_overwrites_practice_or_srs_scoring_baselines() {
    for srs in [false, true] {
        let fixture = Fixture::new();
        let before = fixture
            .materials
            .review_snapshot("course")
            .unwrap()
            .unwrap();
        let id = before.material.sentence_ids()[0].clone();
        let connection = rusqlite::Connection::open(fixture.root.join("state.sqlite")).unwrap();
        if srs {
            connection.execute("INSERT INTO srs_records(sentence_id,stability,difficulty,lapses,reps,last_review_at,due_at,updated_at) VALUES(?1,1,1,0,1,1,2,1)",[&id]).unwrap();
        } else {
            connection.execute("INSERT INTO practice_events(event_id,material_id,sentence_id,json) VALUES('retained-practice','course',?1,'{}')",[&id]).unwrap();
        }
        drop(connection);
        let course = fixture.app.course("course").unwrap();
        assert!(matches!(
            fixture.fail_clean(&fixture.app, &course),
            Err(AppError::Storage(StorageError::Conflict(_)))
        ));
        assert_eq!(
            fixture
                .materials
                .review_snapshot("course")
                .unwrap()
                .unwrap(),
            before
        );
        assert_eq!(
            fixture.app.media_assets("course").unwrap().unwrap(),
            fixture.original
        );
    }
}

#[test]
fn original_pcm_failure_or_cancellation_is_not_optional() {
    let fixture = Fixture::new();
    let before = fixture
        .materials
        .review_snapshot("course")
        .unwrap()
        .unwrap();
    std::fs::remove_file(&fixture.original.raw_audio_path).unwrap();
    let course = fixture.app.course("course").unwrap();
    assert!(matches!(
        fixture.fail_clean(&fixture.app, &course),
        Err(AppError::Invalid(_))
    ));
    assert_eq!(
        fixture
            .materials
            .review_snapshot("course")
            .unwrap()
            .unwrap(),
        before
    );
    assert_eq!(
        fixture.app.media_assets("course").unwrap().unwrap(),
        fixture.original
    );

    let cancelled = Fixture::new();
    let before = cancelled
        .materials
        .review_snapshot("course")
        .unwrap()
        .unwrap();
    let course = cancelled.app.course("course").unwrap();
    cancelled.app.cancellation_token().cancel();
    assert!(matches!(
        cancelled.fail_clean(&cancelled.app, &course),
        Err(AppError::Cancelled)
    ));
    assert_eq!(
        cancelled
            .materials
            .review_snapshot("course")
            .unwrap()
            .unwrap(),
        before
    );
    assert_eq!(
        cancelled.app.media_assets("course").unwrap().unwrap(),
        cancelled.original
    );
}

#[test]
fn fallback_snapshot_cas_rejects_a_concurrent_review_without_overwriting_it() {
    let fixture = Fixture::new();
    let expected = fixture
        .materials
        .review_snapshot("course")
        .unwrap()
        .unwrap();
    let original = verified_original_media(&fixture.app, &fixture.original).unwrap();
    let analyses = expected
        .analyses
        .iter()
        .map(|old| {
            let mut analysis = old.clone().unwrap();
            analysis.script = None;
            analysis.translation.clear();
            analysis.translation_source_hash = None;
            analysis
        })
        .collect::<Vec<_>>();
    let mut changed = expected.analyses[1].clone().unwrap();
    changed.fallback_reason = Some("concurrent review marker".into());
    fixture.materials.save_analysis(&changed).unwrap();
    let result = fixture.materials.commit_original_media_fallback(
        &expected,
        &fixture.original,
        &analyses,
        &original,
    );
    assert!(matches!(result, Err(StorageError::Conflict(_))));
    assert_eq!(
        fixture.materials.analysis(&changed.sentence_id).unwrap(),
        Some(changed)
    );
    assert_eq!(
        fixture
            .materials
            .analysis(&expected.material.sentence_ids()[0])
            .unwrap(),
        expected.analyses[0]
    );
    assert_eq!(
        fixture.app.media_assets("course").unwrap().unwrap(),
        fixture.original
    );
}

#[test]
fn fallback_media_cas_rejects_a_concurrent_media_registration() {
    let fixture = Fixture::new();
    let expected = fixture
        .materials
        .review_snapshot("course")
        .unwrap()
        .unwrap();
    let original = verified_original_media(&fixture.app, &fixture.original).unwrap();
    let analyses = expected
        .analyses
        .iter()
        .map(|old| {
            let mut analysis = old.clone().unwrap();
            analysis.script = None;
            analysis.translation.clear();
            analysis.translation_source_hash = None;
            analysis
        })
        .collect::<Vec<_>>();
    let mut changed = fixture.original.clone();
    changed.rendered_sha256 = "b".repeat(64);
    fixture.app.register_media(&changed).unwrap();
    let result = fixture.materials.commit_original_media_fallback(
        &expected,
        &fixture.original,
        &analyses,
        &original,
    );
    assert!(matches!(result, Err(StorageError::Conflict(_))));
    assert_eq!(
        fixture
            .materials
            .review_snapshot("course")
            .unwrap()
            .unwrap(),
        expected
    );
    assert_eq!(
        fixture.app.media_assets("course").unwrap().unwrap(),
        changed
    );
}

#[test]
fn candidate_render_failure_preserves_stable_processed_baseline_not_whole_course_raw() {
    futures::executor::block_on(async {
        let mut fixture = Fixture::new();
        complete_prepared_media(&fixture.app, &fixture.app.course("course").unwrap()).unwrap();
        let selected = fixture.app.media_assets("course").unwrap().unwrap();
        let original_course = serde_json::to_value(fixture.app.course("course").unwrap()).unwrap();
        let spec = linewise_app::preparation::CoursePreparationSpec {
            text_batch_recipe: None,
            target_language: "zh".into(),
            translation_recipe:
                linewise_app::preparation::PreparationTranslationRecipe::NeighborContextV1,
            batch_review: None,
        };
        let candidate = fixture
            .app
            .prepare_course_candidate("course", &spec)
            .await
            .unwrap()
            .original_fallback("fixture new draft")
            .unwrap();
        assert!(candidate.mute_spans.spans.is_empty());
        let prepared = candidate_media::prepare_candidate_media_with(
            &fixture.app,
            candidate,
            &selected,
            CandidateMediaScope::WholeCourse,
            "zh",
            |_, _, _, _| {
                Err(PreparedMediaFailure::Optional(
                    "controlled output failure".into(),
                ))
            },
        )
        .await
        .unwrap();
        assert!(prepared.media_fallback);
        assert_eq!(prepared.media, selected);
        assert!(!prepared.candidate.mute_spans.spans.is_empty());
        assert!(prepared.candidate.analyses[0].script.is_some());
        assert_eq!(
            prepared.candidate.course.sentences[0]
                .translation
                .as_deref(),
            Some("你好。")
        );
        assert_eq!(
            serde_json::to_value(fixture.app.course("course").unwrap()).unwrap(),
            original_course
        );
        assert_eq!(fixture.app.media_assets("course").unwrap(), Some(selected));
    });
}
#[test]
fn candidate_media_checks_unpublished_snapshot_without_live_course_and_cancel_stays_hard() {
    futures::executor::block_on(async {
        let mut fixture = Fixture::new();
        let spec = linewise_app::preparation::CoursePreparationSpec {
            text_batch_recipe: None,
            target_language: "zh".into(),
            translation_recipe:
                linewise_app::preparation::PreparationTranslationRecipe::NeighborContextV1,
            batch_review: None,
        };
        let mut candidate = fixture
            .app
            .prepare_course_candidate("course", &spec)
            .await
            .unwrap();
        candidate.course.material_id = "not-published".into();
        candidate.expected.material.material_id = "not-published".into();
        let mut media = fixture.original.clone();
        media.material_id = "not-published".into();
        // First batch has no stored course. All source positions remain global.
        let prepared = prepare_candidate_media(
            &fixture.app,
            candidate.clone(),
            &media,
            CandidateMediaScope::AppendOnlyPrefix,
            "",
        )
        .await
        .unwrap();
        assert!(!prepared.media_fallback);
        assert_eq!(prepared.media.material_id, "not-published");
        assert!(fixture.app.material("not-published").unwrap().is_none());
        fixture.app.cancellation_token().cancel();
        assert!(matches!(
            prepare_candidate_media(
                &fixture.app,
                candidate,
                &media,
                CandidateMediaScope::AppendOnlyPrefix,
                ""
            )
            .await,
            Err(AppError::Cancelled)
        ));
    });
}

#[test]
fn batch_media_failure_translates_only_missing_raw_versions_in_bounded_array_and_reopens_without_calls(
) {
    use async_trait::async_trait;
    use linewise_core::text_batch::{BatchTextRecipe, TextBatchCapability};
    use linewise_providers::{transport::RawProvider, ProviderError};
    use std::sync::Mutex;
    struct BatchOnly(Mutex<Vec<serde_json::Value>>);
    #[async_trait]
    impl RawProvider for BatchOnly {
        fn identity(&self) -> &str {
            "batch-media-fallback-fixture-v1"
        }
        fn text_batch_capability(&self, _: bool) -> Option<TextBatchCapability> {
            Some(TextBatchCapability {
                joint: true,
                rewrite: true,
                translate: true,
            })
        }
        async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
            let request: serde_json::Value = serde_json::from_slice(bytes).unwrap();
            assert_eq!(
                request["operation"], "translate_batch_v1",
                "no legacy per-sentence MT during new-recipe fallback"
            );
            assert_eq!(request["items"].as_array().unwrap().len(), 1);
            assert_eq!(request["items"][0]["text"], "Um hello.");
            self.0.lock().unwrap().push(request);
            Ok(serde_json::to_vec(&serde_json::json!({"schema_version":1,"items":[{"index":0,"translation":"含语气词的原文译文"}]})).unwrap())
        }
    }
    futures::executor::block_on(async {
        let mut fixture = Fixture::new();
        let spec = linewise_app::preparation::CoursePreparationSpec {
            target_language: "zh".into(),
            translation_recipe:
                linewise_app::preparation::PreparationTranslationRecipe::NeighborContextV1,
            batch_review: None,
            text_batch_recipe: None,
        };
        let candidate = fixture
            .app
            .prepare_course_candidate("course", &spec)
            .await
            .unwrap();
        let before = fixture
            .materials
            .review_snapshot("course")
            .unwrap()
            .unwrap();
        let provider = Arc::new(BatchOnly(Mutex::new(vec![])));
        for _ in 0..2 {
            let app = App::new(
                SqliteStores::open(fixture.root.join("state.sqlite")).unwrap(),
                provider.clone(),
            );
            let result = candidate_media::prepare_candidate_media_with_recipe(
                &app,
                candidate.clone(),
                &fixture.original,
                CandidateMediaScope::WholeCourse,
                "zh",
                Some(BatchTextRecipe::CueGroupsAndTextV1),
                |_, _, _, _| {
                    Err(PreparedMediaFailure::Optional(
                        "controlled output failure".into(),
                    ))
                },
            )
            .await
            .unwrap();
            assert!(result.media_fallback);
            assert_eq!(result.media.raw_audio_path, fixture.original.raw_audio_path);
            assert_eq!(result.media.clean_audio_path, result.media.raw_audio_path);
            assert_eq!(result.media.rendered_sha256, fixture.original.rendered_sha256);
            assert_eq!(result.media.contract, fixture.original.contract);
            assert!(result.candidate.analyses[0].script.is_none());
            assert_eq!(
                result.candidate.analyses[0].translation,
                "含语气词的原文译文"
            );
            assert_eq!(
                result.candidate.analyses[0].translation_source_hash,
                Some(content_hash(b"Um hello."))
            );
            assert_eq!(result.candidate.analyses[1].translation, "再见。");
            assert_eq!(
                provider.0.lock().unwrap().len(),
                1,
                "same-version cache/raw prevents cold reopen from dispatching again"
            );
            assert_eq!(
                fixture
                    .materials
                    .review_snapshot("course")
                    .unwrap()
                    .unwrap(),
                before,
                "candidate fallback never publishes early"
            );
        }
    });
}
