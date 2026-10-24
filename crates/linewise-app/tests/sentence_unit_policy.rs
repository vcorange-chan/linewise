//! Pure synthetic group provider plus private SQLite; no API or model.
use async_trait::async_trait;
use linewise_app::App;
use linewise_core::{
    offline_sentences::SentenceUnitPolicy, SplitFidelity, Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
struct Groups(AtomicUsize);
#[async_trait]
impl RawProvider for Groups {
    fn identity(&self) -> &str {
        "sentence-unit-policy-groups-v1"
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::AcqRel);
        let request: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        let count = request["cues"].as_array().unwrap().len();
        Ok(
            serde_json::to_vec(&serde_json::json!({"groups":[(0..count).collect::<Vec<_>>()]}))
                .unwrap(),
        )
    }
}
fn cue(id: u64, start: u64, end: u64, text: &str) -> SubtitleCue {
    SubtitleCue {
        id,
        start_ms: start,
        end_ms: end,
        end_estimated: false,
        text: text.into(),
        words: vec![],
    }
}
fn fixture() -> (App, Arc<Groups>) {
    let provider = Arc::new(Groups(AtomicUsize::new(0)));
    let stores = linewise_storage::SqliteStores::memory().unwrap();
    (App::new(stores, provider.clone()), provider)
}
fn build(
    app: &mut App,
    cues: Vec<SubtitleCue>,
    language: &str,
    policy: Option<SentenceUnitPolicy>,
) -> linewise_core::execution::Material {
    let raw = Subtitle {
        lang: language.into(),
        cues,
    };
    futures::executor::block_on(app.build_audio_batch_material_with_issues_and_policy(
        "private-material",
        "private-sentence-recipe",
        raw.clone(),
        raw,
        vec![],
        policy,
    ))
    .unwrap()
    .material
}
fn first() -> Option<SentenceUnitPolicy> {
    Some(SentenceUnitPolicy::SentenceFirstV1)
}
#[test]
fn actual_astro_205_latin_13100ms_complete_sentence_is_preserved_and_legacy_unchanged() {
    let before=" So when this thing is deploying, it actually runs a build, and during that build process, what happens is for each one of those individual pages that we have in our Astro application,";
    let after = " it actually generates the HTML file at build time for each one of those.";
    let cues = vec![cue(24, 0, 8500, before), cue(27, 8500, 13100, after)];
    let (mut app, provider) = fixture();
    let legacy = build(&mut app, cues.clone(), "en", None);
    assert_eq!(
        legacy.sentences.len(),
        2,
        "historical admitted policy still has its original split"
    );
    let next = build(&mut app, cues.clone(), "en", first());
    assert_eq!(next.sentences.len(), 1);
    assert_eq!(
        (next.sentences[0].start_ms, next.sentences[0].end_ms),
        (0, 13100)
    );
    assert_eq!(
        next.sentences[0]
            .raw_text
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .count(),
        205
    );
    assert_eq!(next.sentences[0].raw_text, format!("{before}{after}"));
    assert_eq!(next.raw.cues, cues);
    assert_eq!(
        provider.0.load(Ordering::Acquire),
        1,
        "accepted raw grouping is reusable, not upgraded or resent"
    );
    let legacy_again = build(&mut app, cues, "en", None);
    assert_eq!(legacy_again, legacy);
}
#[test]
fn multiple_short_complete_sentences_split_only_at_original_cue_boundaries() {
    let (mut app, _) = fixture();
    let result = build(
        &mut app,
        vec![
            cue(0, 100, 900, "First complete sentence."),
            cue(1, 1100, 1900, "Another complete sentence."),
        ],
        "en",
        first(),
    );
    assert_eq!(result.sentences.len(), 2);
    assert_eq!(
        (result.sentences[0].start_ms, result.sentences[0].end_ms),
        (100, 900)
    );
    assert_eq!(
        (result.sentences[1].start_ms, result.sentences[1].end_ms),
        (1100, 1900)
    );
}
#[test]
fn abbreviation_and_decimal_do_not_add_spurious_sentence_cuts() {
    let (mut app, _) = fixture();
    let result = build(
        &mut app,
        vec![
            cue(
                0,
                0,
                20000,
                "Dr. Smith measured 3.14 metres, i.e. the original full length.",
            ),
            cue(1, 20010, 23000, "We agree."),
        ],
        "en",
        first(),
    );
    assert_eq!(result.sentences.len(), 2);
    assert!(result.sentences[0]
        .raw_text
        .contains("Dr. Smith measured 3.14"));
    assert!(result.sentences[0].raw_text.contains("i.e."));
}
#[test]
fn missing_internal_timestamps_keep_full_coarse_block_without_interpolation_or_failure() {
    let (mut app, _) = fixture();
    let text = "First complete sentence. Another complete sentence.";
    let result = build(&mut app, vec![cue(0, 100, 4000, text)], "en", first());
    assert_eq!(result.sentences.len(), 1);
    assert_eq!(result.sentences[0].raw_text, text);
    assert_eq!(
        (result.sentences[0].start_ms, result.sentences[0].end_ms),
        (100, 4000)
    );
    assert_eq!(result.sentences[0].fidelity, SplitFidelity::Degraded);
    assert!(result.sentences[0].words.is_empty());
}
#[test]
fn complete_word_evidence_can_split_two_sentences_inside_one_cue() {
    let (mut app, _) = fixture();
    let mut input = cue(
        0,
        100,
        1900,
        "First complete sentence. Another complete sentence.",
    );
    input.words = [
        "First", "complete", "sentence", "Another", "complete", "sentence",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, text)| WordSpan {
        text: text.into(),
        start_ms: 100 + i as u64 * 300,
        end_ms: 300 + i as u64 * 300,
        confidence: None,
    })
    .collect();
    let result = build(&mut app, vec![input], "en", first());
    assert_eq!(result.sentences.len(), 2);
    assert_eq!(
        (result.sentences[0].start_ms, result.sentences[0].end_ms),
        (100, 900)
    );
    assert_eq!(
        (result.sentences[1].start_ms, result.sentences[1].end_ms),
        (1000, 1900)
    );
    assert_eq!(
        result
            .sentences
            .iter()
            .map(|s| s.words.len())
            .sum::<usize>(),
        6
    );
}
#[test]
fn non_english_keeps_model_semantic_group_without_length_only_split_or_english_rules() {
    let (mut app, _) = fixture();
    let text = "这是同一个模型已经确认的完整长句，没有按字符数量强制切成零碎句子的必要。";
    let result = build(
        &mut app,
        vec![
            cue(0, 0, 14000, text),
            cue(
                1,
                14000,
                28000,
                "这一部分仍属于供应商明确选择的同一个语义组。",
            ),
        ],
        "zh",
        first(),
    );
    assert_eq!(result.sentences.len(), 1);
    assert_eq!(
        (result.sentences[0].start_ms, result.sentences[0].end_ms),
        (0, 28000)
    );
    assert!(result.sentences[0].raw_text.contains(text));
}
#[test]
fn incomplete_source_tail_retains_original_text_and_is_marked_coarse() {
    let (mut app, _) = fixture();
    let text = "This is still an unfinished clause without punctuation";
    let result = build(&mut app, vec![cue(0, 0, 21000, text)], "en", first());
    assert_eq!(result.sentences.len(), 1);
    assert_eq!(result.sentences[0].raw_text, text);
    assert_eq!(result.sentences[0].fidelity, SplitFidelity::Degraded);
}

#[test]
fn explicit_sentence_policy_cannot_reinterpret_an_existing_import_uuid() {
    use linewise_app::audio_import::ProcessAudioRequest;
    let (mut app, provider) = fixture();
    let request = ProcessAudioRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000008501".into(),
        audio_path: "immutable.wav".into(),
        source_hash: linewise_core::cachekey::content_hash(b"source"),
        origin_hash: None,
        language: "en".into(),
        media_duration_ms: 13100,
    };
    let expected = linewise_app::audio_import::configured_text_audio_fingerprint(
        &request,
        "same-asr",
        provider.identity(),
    )
    .unwrap();
    let (legacy, _) = app
        .begin_configured_recorded_audio_recovery(&request, "same-asr", 1)
        .unwrap();
    assert_eq!(legacy, expected);
    assert!(app
        .begin_configured_recorded_audio_recovery_with_sentence_policy(
            &request,
            "same-asr",
            first(),
            2
        )
        .is_err());
    let mut new_request = request.clone();
    new_request.idempotency_key = "019a0000-0000-7000-8000-000000008502".into();
    let (current, replay) = app
        .begin_configured_recorded_audio_recovery_with_sentence_policy(
            &new_request,
            "same-asr",
            first(),
            3,
        )
        .unwrap();
    assert_ne!(current, legacy);
    assert!(replay.is_none());
    assert_eq!(
        app.begin_configured_recorded_audio_recovery_with_sentence_policy(
            &new_request,
            "same-asr",
            first(),
            4
        )
        .unwrap()
        .0,
        current
    );
    assert_eq!(
        provider.0.load(Ordering::Acquire),
        0,
        "fingerprinting has no network or model call"
    );
}
