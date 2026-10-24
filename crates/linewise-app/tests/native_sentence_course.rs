//! Controlled SQLite/response tests, not model or listening acceptance.
use async_trait::async_trait;
use linewise_app::{
    playback::AuditionMedia,
    text_import::{
        OfflineTextPolicy, ProcessTextRequest, SentenceAlignmentV2Response, SentenceBoundaryMedia,
        TextAlignmentResponse, TextAlignmentStatus, OFFLINE_TEXT_BOUNDARIES_RECIPE,
    },
    App, AppError,
};
use linewise_core::{
    acoustic_boundary::TimeRange,
    cachekey::content_hash,
    execution::ReadingReason,
    ports::StorageError,
    sentence_boundary_v2::{
        BoundaryBasisV2, BoundaryKindV2, SentenceBoundaryPlanV2, SentenceBoundaryPolicyV2,
        SentenceBoundaryUnitV2, SENTENCE_BOUNDARY_RECIPE_V2,
    },
    SplitFidelity,
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider, UnconfiguredProvider},
    ProviderError,
};
use linewise_storage::SqliteStores;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
struct Response {
    raw: Vec<u8>,
    calls: AtomicUsize,
}
fn shared(stores: &linewise_core::ports::StoreBundle) -> linewise_core::ports::StoreBundle {
    linewise_core::ports::StoreBundle {
        checkpoints: stores.checkpoints.clone(),
        materials: stores.materials.clone(),
        idempotency: stores.idempotency.clone(),
        learning: stores.learning.clone(),
        queue: stores.queue.clone(),
        native_stages: stores.native_stages.clone(),
        asr_chunks: stores.asr_chunks.clone(),
    }
}
#[async_trait]
impl RawProvider for Response {
    fn identity(&self) -> &str {
        "controlled-native-sentence-v2"
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.raw.clone())
    }
}
fn policy() -> OfflineTextPolicy {
    OfflineTextPolicy::EnglishSentenceBoundariesV2 {
        policy: SentenceBoundaryPolicyV2::default(),
    }
}
fn request() -> ProcessTextRequest {
    ProcessTextRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000981".into(),
        source: b"Hello world. Missing words. Third phrase. Fourth part.".to_vec(),
        language: "en".into(),
        audio_path: Some("private-source.wav".into()),
        audio_hash: Some(content_hash(b"controlled pcm")),
        audio_duration_ms: Some(4000),
    }
}
fn media() -> SentenceBoundaryMedia {
    SentenceBoundaryMedia {
        source_media_path: Some("external-original.mp4".into()),
        pcm: AuditionMedia {
            path: "private-source.wav".into(),
            sha256: content_hash(b"controlled pcm"),
            sample_rate_hz: 16000,
            channels: 1,
            frames: 64000,
        },
    }
}
fn reply(all_unresolved: bool) -> SentenceAlignmentV2Response {
    let request = request();
    let texts = policy()
        .sentence_plan(std::str::from_utf8(&request.source).unwrap())
        .sentences;
    assert_eq!(texts.len(), 4);
    let unit = |start, end, kind, range| SentenceBoundaryUnitV2 {
        sentence_start: start,
        sentence_end: end,
        ctc_evidence: TimeRange {
            start_ms: start as u64 * 1000 + 10,
            end_ms: end as u64 * 1000 - 10,
        },
        playback: range,
        kind,
        start_basis: range.map(|_| BoundaryBasisV2::ReliableCtc),
        end_basis: range.map(|_| BoundaryBasisV2::ReliableCtc),
        low_word_indices: vec![1],
        unresolved_boundaries: vec![],
        issues: vec![],
        coarse_source_sha256: None,
        word_timing_verified: false,
    };
    let units = if all_unresolved {
        vec![unit(0, 4, BoundaryKindV2::Unresolved, None)]
    } else {
        vec![
            unit(
                0,
                1,
                BoundaryKindV2::ReliableCtc,
                Some(TimeRange {
                    start_ms: 0,
                    end_ms: 900,
                }),
            ),
            unit(1, 2, BoundaryKindV2::Unresolved, None),
            unit(
                2,
                4,
                BoundaryKindV2::ReliableCoarse,
                Some(TimeRange {
                    start_ms: 2000,
                    end_ms: 4000,
                }),
            ),
        ]
    };
    SentenceAlignmentV2Response {
        recipe: OFFLINE_TEXT_BOUNDARIES_RECIPE.into(),
        report_sha256: content_hash(b"original report bytes"),
        pcm_sha256: request.audio_hash.unwrap(),
        sentences_sha256: content_hash(&serde_json::to_vec(&texts).unwrap()),
        language: "en".into(),
        sentences: texts,
        duration_ms: 4000,
        plan: SentenceBoundaryPlanV2 {
            recipe: SENTENCE_BOUNDARY_RECIPE_V2.into(),
            policy: SentenceBoundaryPolicyV2::default(),
            source_sentence_count: 4,
            word_count: 8,
            units,
        },
    }
}
fn provider(value: impl serde::Serialize) -> Arc<Response> {
    Arc::new(Response {
        raw: serde_json::to_vec(&value).unwrap(),
        calls: AtomicUsize::new(0),
    })
}
fn database() -> std::path::PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/native-sentence-app-tests");
    std::fs::create_dir_all(&root).unwrap();
    root.join(format!(
        "{}-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ))
}
#[test]
fn partial_course_keeps_every_source_character_and_replays_after_reopen_without_inference() {
    futures::executor::block_on(async {
        let path = database();
        let stores = SqliteStores::open(&path).unwrap();
        let native = provider(reply(false));
        let mut app = App::new(shared(&stores), Arc::new(UnconfiguredProvider));
        let result = app
            .process_offline_text_with_policy_and_media(
                request(),
                Some(native.clone()),
                policy(),
                Some(media()),
                100,
            )
            .await
            .unwrap();
        let course = stores.materials.get(&result.material_id).unwrap().unwrap();
        assert_eq!(result.sentence_count, 2);
        assert_eq!(course.sentences[0].fidelity, SplitFidelity::Evidenced);
        assert_eq!(course.sentences[1].fidelity, SplitFidelity::Degraded);
        assert!(course.sentences.iter().all(|s| s.words.is_empty()));
        let provenance = stores
            .materials
            .course_provenance(&result.material_id)
            .unwrap()
            .unwrap();
        assert_eq!(provenance.playable_source_sentence_count, 3);
        assert_eq!(provenance.source_sentence_count, 4);
        assert!(!provenance.complete_source_coverage);
        assert!(!provenance.word_timing_verified);
        let full = stores
            .materials
            .get_reading(&provenance.source_reading_id)
            .unwrap()
            .unwrap();
        assert_eq!(full.raw_text.as_bytes(), request().source);
        assert_eq!(full.sentences.concat(), full.raw_text);
        assert_ne!(full.material_id, result.material_id);
        assert_eq!(full.reason, ReadingReason::SentenceSource);
        let view = app.course(&result.material_id).unwrap();
        assert_eq!(view.source_coverage.unwrap().coarse_unit_count, 1);
        assert!(view.reading_notice.unwrap().contains("3/4句"));
        assert_eq!(app.library().unwrap().len(), 2);
        let old_receipt = stores
            .idempotency
            .begin_processing(
                &request().idempotency_key,
                &full.processing_fingerprint,
                &policy().processing_identity(),
                None,
                100,
            )
            .unwrap();
        drop(app);
        drop(stores);
        let cold = SqliteStores::open(&path).unwrap();
        let mut app = App::new(shared(&cold), Arc::new(UnconfiguredProvider));
        let replay = app
            .process_offline_text_with_policy_and_media(
                request(),
                Some(native.clone()),
                policy(),
                None,
                101,
            )
            .await
            .unwrap();
        assert_eq!(result, replay);
        assert_eq!(native.calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            cold.idempotency
                .begin_processing(
                    &request().idempotency_key,
                    &full.processing_fingerprint,
                    &policy().processing_identity(),
                    None,
                    101
                )
                .unwrap(),
            old_receipt
        );
        assert_eq!(
            cold.materials
                .course_provenance(&result.material_id)
                .unwrap(),
            Some(provenance)
        );
        let wrong_mode = app.process_offline_text(request(), Some(native), 102).await;
        assert!(matches!(
            wrong_mode,
            Err(AppError::Storage(StorageError::Conflict(_)))
        ));
    });
}
#[test]
fn no_playable_unit_and_known_completed_failure_keep_full_reading_only() {
    futures::executor::block_on(async {
        for raw in [
            serde_json::to_value(reply(true)).unwrap(),
            serde_json::to_value(TextAlignmentResponse {
                status: TextAlignmentStatus::Failed,
                subtitle: None,
                reason: Some("controlled known completed failure".into()),
                acoustic_boundaries: None,
            })
            .unwrap(),
        ] {
            let stores = SqliteStores::memory().unwrap();
            let native = provider(raw);
            let mut app = App::new(shared(&stores), Arc::new(UnconfiguredProvider));
            let result = app
                .process_offline_text_with_policy_and_media(
                    request(),
                    Some(native.clone()),
                    policy(),
                    Some(media()),
                    100,
                )
                .await
                .unwrap();
            assert!(stores.materials.get(&result.material_id).unwrap().is_none());
            assert_eq!(
                stores
                    .materials
                    .get_reading(&result.material_id)
                    .unwrap()
                    .unwrap()
                    .raw_text
                    .as_bytes(),
                request().source
            );
            assert!(app.course(&result.material_id).unwrap().reading_only);
            assert_eq!(native.calls.load(Ordering::SeqCst), 1);
        }
    });
}
#[test]
fn publication_failure_rolls_back_every_output_and_saved_raw_is_reused_on_retry() {
    futures::executor::block_on(async {
        let path = database();
        let stores = SqliteStores::open(&path).unwrap();
        let sql = rusqlite::Connection::open(&path).unwrap();
        sql.execute_batch("CREATE TRIGGER fail_native_coverage BEFORE INSERT ON course_provenance BEGIN SELECT RAISE(ABORT,'controlled coverage write failure'); END;").unwrap();
        let native = provider(reply(false));
        let mut app = App::new(shared(&stores), Arc::new(UnconfiguredProvider));
        assert!(matches!(
            app.process_offline_text_with_policy_and_media(
                request(),
                Some(native.clone()),
                policy(),
                Some(media()),
                100
            )
            .await,
            Err(AppError::Storage(_))
        ));
        for table in [
            "materials",
            "reading_drafts",
            "sentences",
            "sentence_analysis",
            "material_media",
            "course_provenance",
        ] {
            assert_eq!(
                sql.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        assert_eq!(
            sql.query_row(
                "SELECT COUNT(*) FROM processing_commands WHERE result IS NOT NULL",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
        sql.execute_batch("DROP TRIGGER fail_native_coverage")
            .unwrap();
        let result = app
            .process_offline_text_with_policy_and_media(
                request(),
                Some(native.clone()),
                policy(),
                Some(media()),
                101,
            )
            .await
            .unwrap();
        assert!(!app.course(&result.material_id).unwrap().reading_only);
        assert_eq!(native.calls.load(Ordering::SeqCst), 1);
    });
}
#[test]
fn identity_mismatch_and_cancellation_are_not_reported_as_successful_fallback() {
    futures::executor::block_on(async {
        let stores = SqliteStores::memory().unwrap();
        let mut bad = reply(false);
        bad.pcm_sha256 = content_hash(b"other PCM");
        let native = provider(bad);
        let mut app = App::new(shared(&stores), Arc::new(UnconfiguredProvider));
        assert!(matches!(
            app.process_offline_text_with_policy_and_media(
                request(),
                Some(native.clone()),
                policy(),
                Some(media()),
                100
            )
            .await,
            Err(AppError::Invalid(_))
        ));
        assert!(app.library().unwrap().is_empty());
        app.cancellation_token().cancel();
        assert!(matches!(
            app.process_offline_text_with_policy_and_media(
                request(),
                Some(native),
                policy(),
                Some(media()),
                101
            )
            .await,
            Err(AppError::Cancelled)
        ));
        assert!(app.library().unwrap().is_empty());
    });
}
