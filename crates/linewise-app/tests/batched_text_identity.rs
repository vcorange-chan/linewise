//! Outer recipe identity and saved local-ASR reuse; no real model/API/files.
use async_trait::async_trait;
use linewise_app::{
    audio_import::{LocalAsrRequest, ProcessAudioRequest},
    App,
};
use linewise_core::{
    cachekey::content_hash,
    course_batches::{CoursePreparationSpec, PreparationTranslationRecipe},
    text_batch::BatchTextRecipe,
    Subtitle, SubtitleCue,
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    ProviderError,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
struct NeverText;
#[async_trait]
impl RawProvider for NeverText {
    fn identity(&self) -> &str {
        "same-text-before-and-after-batch"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("identity/replay must not dispatch text")
    }
}
struct LocalAsr(AtomicUsize);
#[async_trait]
impl RawProvider for LocalAsr {
    fn identity(&self) -> &str {
        "same-native-model-and-engine"
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::to_vec(&Subtitle {
            lang: "en".into(),
            cues: vec![SubtitleCue {
                id: 0,
                start_ms: 0,
                end_ms: 2000,
                end_estimated: false,
                text: "The complete recorded sentence.".into(),
                words: vec![],
            }],
        })
        .unwrap())
    }
}
fn request(n: u64) -> ProcessAudioRequest {
    ProcessAudioRequest {
        idempotency_key: format!("019a0000-0000-7000-8000-{n:012x}"),
        audio_path: "first-sealed.wav".into(),
        source_hash: content_hash(b"immutable-pcm"),
        origin_hash: Some(content_hash(b"original-video")),
        language: "en".into(),
        media_duration_ms: 2000,
    }
}
fn spec(target: &str) -> CoursePreparationSpec {
    CoursePreparationSpec {
        target_language: target.into(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        batch_review: None,
        text_batch_recipe: Some(BatchTextRecipe::CueGroupsAndTextV1),
    }
}
#[test]
fn new_recipe_does_not_replay_legacy_success_but_uses_same_saved_asr_after_path_change() {
    let mut app = App::new(
        linewise_storage::SqliteStores::memory().unwrap(),
        Arc::new(NeverText),
    );
    let asr = Arc::new(LocalAsr(AtomicUsize::new(0)));
    let old = request(8701);
    let logical = LocalAsrRequest {
        operation: "transcribe_audio".into(),
        audio_path: old.audio_path.clone(),
        source_hash: old.source_hash.clone(),
        language: old.language.clone(),
    };
    let original = futures::executor::block_on(
        app.audio_batch_transcriber(asr.clone(), None)
            .transcribe(logical.clone(), 2000),
    )
    .unwrap();
    let (legacy, _) = app
        .begin_configured_recorded_audio_recovery_with_preparation(
            &old,
            asr.identity(),
            None,
            None,
            1,
        )
        .unwrap();
    let prior = linewise_app::contract::CommandResult {
        material_id: "old-legacy-material".into(),
        sentence_count: 1,
    };
    app.finish_audio_batch_import(&old.idempotency_key, &legacy, &prior)
        .unwrap();
    let preparation = spec("zh");
    assert!(
        app.begin_configured_recorded_audio_recovery_with_preparation(
            &old,
            asr.identity(),
            None,
            Some(&preparation),
            2
        )
        .is_err(),
        "same UUID cannot change recipe after success"
    );
    let new = request(8702);
    let (fingerprint, replay) = app
        .begin_configured_recorded_audio_recovery_with_preparation(
            &new,
            asr.identity(),
            None,
            Some(&preparation),
            3,
        )
        .unwrap();
    assert_ne!(fingerprint, legacy);
    assert!(
        replay.is_none(),
        "new recipe must actually run, not return old-course success"
    );
    let mut relocated = logical;
    relocated.audio_path = "new-parent-sealed-copy.wav".into();
    let reused =
        futures::executor::block_on(app.replay_saved_audio_batch(relocated, asr.clone(), 2000))
            .unwrap();
    assert_eq!(reused.subtitle, original.subtitle);
    assert_eq!(reused.evidence, original.evidence);
    assert_eq!(
        asr.0.load(Ordering::SeqCst),
        1,
        "new outer text recipe never reruns local ASR"
    );
}
#[test]
fn new_recipe_freezes_entire_spec_while_none_keeps_historical_fingerprint() {
    let mut app = App::new(
        linewise_storage::SqliteStores::memory().unwrap(),
        Arc::new(NeverText),
    );
    let old = request(8703);
    let legacy = linewise_app::audio_import::configured_text_audio_fingerprint(
        &old,
        "asr",
        "same-text-before-and-after-batch",
    )
    .unwrap();
    assert_eq!(
        app.begin_configured_recorded_audio_recovery_with_preparation(&old, "asr", None, None, 1)
            .unwrap()
            .0,
        legacy
    );
    let new = request(8704);
    let preparation = spec("zh");
    let first = app
        .begin_configured_recorded_audio_recovery_with_preparation(
            &new,
            "asr",
            None,
            Some(&preparation),
            2,
        )
        .unwrap()
        .0;
    assert_eq!(
        app.begin_configured_recorded_audio_recovery_with_preparation(
            &new,
            "asr",
            None,
            Some(&preparation),
            3
        )
        .unwrap()
        .0,
        first
    );
    assert!(
        app.begin_configured_recorded_audio_recovery_with_preparation(
            &new,
            "asr",
            None,
            Some(&spec("fr")),
            4
        )
        .is_err(),
        "changing target under one UUID conflicts even with same text provider"
    );
}

#[test]
fn v5_alignment_variant_never_replays_a_completed_coarse_course_or_changes_asr() {
    let mut app = App::new(
        linewise_storage::SqliteStores::memory().unwrap(),
        Arc::new(NeverText),
    );
    let asr = Arc::new(LocalAsr(AtomicUsize::new(0)));
    let first = request(8731);
    let logical = LocalAsrRequest {
        operation: "transcribe_audio".into(),
        audio_path: first.audio_path.clone(),
        source_hash: first.source_hash.clone(),
        language: first.language.clone(),
    };
    let original = futures::executor::block_on(
        app.audio_batch_transcriber(asr.clone(), None)
            .transcribe(logical.clone(), 2000),
    )
    .unwrap();
    let mut preparation = spec("zh");
    preparation.text_batch_recipe = Some(BatchTextRecipe::SemanticTextFirstV5);
    let (coarse, _) = app
        .begin_configured_recorded_audio_recovery_with_preparation_and_variant(
            &first,
            asr.identity(),
            None,
            Some(&preparation),
            Some("v5-without-ctc"),
            1,
        )
        .unwrap();
    let result = linewise_app::contract::CommandResult {
        material_id: "coarse-v5-course".into(),
        sentence_count: 1,
    };
    app.finish_audio_batch_import(&first.idempotency_key, &coarse, &result)
        .unwrap();
    assert!(app
        .begin_configured_recorded_audio_recovery_with_preparation_and_variant(
            &first,
            asr.identity(),
            None,
            Some(&preparation),
            Some("v5-ctc-a"),
            2
        )
        .is_err());
    let second = request(8732);
    let (aligned, replay) = app
        .begin_configured_recorded_audio_recovery_with_preparation_and_variant(
            &second,
            asr.identity(),
            None,
            Some(&preparation),
            Some("v5-ctc-a"),
            3,
        )
        .unwrap();
    assert_ne!(coarse, aligned);
    assert!(
        replay.is_none(),
        "a newly selected alignment must run instead of returning coarse success"
    );
    assert_eq!(
        aligned,
        app.begin_configured_recorded_audio_recovery_with_preparation_and_variant(
            &second,
            asr.identity(),
            None,
            Some(&preparation),
            Some("v5-ctc-a"),
            4
        )
        .unwrap()
        .0
    );
    let reused =
        futures::executor::block_on(app.replay_saved_audio_batch(logical, asr.clone(), 2000))
            .unwrap();
    assert_eq!(reused.evidence, original.evidence);
    assert_eq!(asr.0.load(Ordering::SeqCst), 1);
}
