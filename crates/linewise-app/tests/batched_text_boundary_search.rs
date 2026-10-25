//! Controlled search of existing evidence only. No media/model/API IO.
use async_trait::async_trait;
use linewise_app::{
    preparation::{CoursePreparationSpec, PreparationTranslationRecipe},
    text_import::*,
    App, AppError, SemanticAudioAlignment, TranscriptBatchInput,
};
use linewise_core::{
    acoustic_boundary::TimeRange,
    execution::Material,
    semantic_audio_identity::SemanticAlignmentFallbackRecipe,
    sentence_boundary_v2::*,
    text_batch::{BatchTextRecipe, TextBatchCapability},
    Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    ProviderError,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
struct Text;
#[async_trait]
impl RawProvider for Text {
    fn identity(&self) -> &str {
        "anchored-text-fixture"
    }
    fn text_batch_capability(&self, _: bool) -> Option<TextBatchCapability> {
        Some(TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: true,
        })
    }
    async fn send(&self, _: &str, b: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let r: Value = serde_json::from_slice(b).unwrap();
        let t = r["source_text"].as_str().unwrap();
        let cut = t.find("Right").unwrap();
        Ok(serde_json::to_vec(&json!({"schema_version":1,"sentences":[{"source_text":t[..cut].trim(),"translation":"left MT"},{"source_text":t[cut..].trim(),"translation":"right MT"}]})).unwrap())
    }
}
#[derive(Clone, Copy)]
enum Mode {
    LocalThenSuccess,
    Runtime,
    Unknown,
    Cancel,
    Stairs,
    Same,
    Malformed,
    LowRemote,
}
struct Native {
    mode: Mode,
    seen: Mutex<Vec<LocalAlignmentRequest>>,
}
#[async_trait]
impl RawProvider for Native {
    fn identity(&self) -> &str {
        "anchored-native-fixture"
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, task: &str, b: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let req: LocalAlignmentRequest = serde_json::from_slice(b).unwrap();
        let ordinal = {
            let mut seen = self.seen.lock().unwrap();
            seen.push(req.clone());
            seen.len()
        };
        if matches!(self.mode, Mode::Cancel) {
            return Err(ProviderError::Cancelled);
        }
        if matches!(self.mode, Mode::Unknown) {
            return Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            });
        }
        let scope = req.semantic_window.clone().unwrap();
        let offset = scope.start_frame / 16;
        let duration = (scope.end_frame - scope.start_frame) / 16;
        let unavailable = matches!(self.mode, Mode::Runtime)
            || matches!(self.mode, Mode::LocalThenSuccess | Mode::LowRemote) && ordinal == 1;
        let mut words = vec![];
        let all = [
            "One", "two", "three", "four", "five", "left", "Right", "six", "seven", "eight",
            "nine", "ten",
        ];
        for (s, text) in req.sentences.iter().enumerate() {
            for token in text.split_whitespace() {
                let token = token.trim_matches(|c: char| !c.is_alphanumeric());
                let (a, z) = if matches!(self.mode, Mode::Stairs | Mode::Same) {
                    let i = all.iter().position(|w| *w == token).unwrap() as u64;
                    if matches!(self.mode, Mode::Same) {
                        (i * 500, if i == 11 { 6000 } else { i * 500 + 400 })
                    } else {
                        (i * 500, i * 500 + 400)
                    }
                } else {
                    match token {
                        "Last" => (1000, 1400),
                        "left" => (1500, 2400),
                        "Right" => (2700, 3300),
                        "first" => (3600, 4000),
                        _ => (0, 1),
                    }
                };
                if unavailable {
                    continue;
                }
                let confidence = if matches!(self.mode, Mode::Stairs) {
                    let i = all.iter().position(|w| *w == token).unwrap();
                    if i == ordinal || i == 11 - ordinal {
                        0.95
                    } else {
                        0.1
                    }
                } else if matches!(self.mode, Mode::Same) {
                    if token == "One" || token == "ten" {
                        0.95
                    } else {
                        0.1
                    }
                } else if matches!(self.mode, Mode::LowRemote) && token == "first" {
                    0.1
                } else {
                    0.95
                };
                words.push(SemanticAlignmentWord {
                    word_index: words.len(),
                    sentence_index: s,
                    original: token.into(),
                    start_ms: a - offset,
                    end_ms: z - offset,
                    confidence,
                });
            }
        }
        let success = matches!(self.mode, Mode::LocalThenSuccess | Mode::LowRemote) && !unavailable;
        let units = if success {
            (0..req.sentences.len())
                .map(|s| {
                    let ws = words
                        .iter()
                        .filter(|w| w.sentence_index == s)
                        .collect::<Vec<_>>();
                    let range = TimeRange {
                        start_ms: ws.first().unwrap().start_ms,
                        end_ms: ws.last().unwrap().end_ms,
                    };
                    unit(s, s + 1, range, Some(range))
                })
                .collect()
        } else {
            vec![unit(
                0,
                req.sentences.len(),
                TimeRange {
                    start_ms: 0,
                    end_ms: duration,
                },
                None,
            )]
        };
        let plan = (!unavailable).then(|| SentenceBoundaryPlanV2 {
            recipe: SENTENCE_BOUNDARY_RECIPE_V2.into(),
            policy: Default::default(),
            source_sentence_count: req.sentences.len(),
            word_count: words.len(),
            units,
        });
        if matches!(self.mode, Mode::Malformed) {
            words[0].end_ms = words[0].start_ms;
        }
        let response = SemanticAlignmentWindowResponse {
            status: if unavailable {
                TextAlignmentStatus::Unsupported
            } else {
                TextAlignmentStatus::Aligned
            },
            reason: unavailable.then(|| {
                if matches!(self.mode, Mode::Runtime) {
                    "alignment_runtime_unavailable"
                } else {
                    "characters_not_in_installed_model"
                }
                .into()
            }),
            semantic_window: scope,
            sentences: req.sentences,
            source_offset_ms: offset,
            duration_ms: duration,
            pcm_sha256: req.source_hash,
            window_pcm_sha256: (!unavailable).then(|| "b".repeat(64)),
            report_sha256: (!unavailable).then(|| "c".repeat(64)),
            words,
            plan,
        };
        Ok(serde_json::to_vec(&response).unwrap())
    }
}
fn unit(
    a: usize,
    b: usize,
    evidence: TimeRange,
    playback: Option<TimeRange>,
) -> SentenceBoundaryUnitV2 {
    SentenceBoundaryUnitV2 {
        sentence_start: a,
        sentence_end: b,
        ctc_evidence: evidence,
        playback,
        kind: if playback.is_some() {
            BoundaryKindV2::ReliableCtc
        } else {
            BoundaryKindV2::Unresolved
        },
        start_basis: playback.map(|_| BoundaryBasisV2::ReliableCtc),
        end_basis: playback.map(|_| BoundaryBasisV2::ReliableCtc),
        low_word_indices: vec![],
        unresolved_boundaries: vec![],
        issues: vec![],
        coarse_source_sha256: None,
        word_timing_verified: false,
    }
}
fn raw(anchors: bool) -> Subtitle {
    let text = "Bad 3.0. Last left Right first. Tail 3.0.";
    let evidence = [
        ("Bad", 0, 400),
        ("3.0", 500, 900),
        ("Last", 1000, 1400),
        ("left Right", 1500, 3500),
        ("first", 3600, 4000),
        ("Tail", 4100, 4400),
        ("3.0", 4500, 4900),
    ];
    Subtitle {
        lang: "en".into(),
        cues: vec![SubtitleCue {
            id: 0,
            start_ms: 0,
            end_ms: 5000,
            end_estimated: false,
            text: text.into(),
            words: if anchors {
                evidence
                    .iter()
                    .map(|(text, start, end)| WordSpan {
                        text: (*text).into(),
                        start_ms: *start,
                        end_ms: *end,
                        confidence: None,
                    })
                    .collect()
            } else {
                vec![]
            },
        }],
    }
}
fn stairs() -> Subtitle {
    let mut r = raw(false);
    r.cues[0].text = "One two three four five left Right six seven eight nine ten.".into();
    r.cues[0].end_ms = 6000;
    r
}
async fn build(
    raw: Subtitle,
    mode: Mode,
    enabled: bool,
) -> (
    Result<linewise_app::PreparedTranscriptBatch, AppError>,
    Arc<Native>,
) {
    build_filtered(raw, mode, enabled, false).await
}
async fn build_filtered(
    raw: Subtitle,
    mode: Mode,
    enabled: bool,
    degraded: bool,
) -> (
    Result<linewise_app::PreparedTranscriptBatch, AppError>,
    Arc<Native>,
) {
    let n = Arc::new(Native {
        mode,
        seen: Mutex::new(vec![]),
    });
    let mut app = App::new(
        linewise_storage::SqliteStores::memory().unwrap(),
        Arc::new(Text),
    );
    let empty = Subtitle {
        lang: "en".into(),
        cues: vec![],
    };
    let prefix = Material {
        material_id: "anchored-course".into(),
        source_hash: "a".repeat(64),
        processing_fingerprint: "d".repeat(64),
        raw: empty.clone(),
        linear: empty,
        sentences: vec![],
    };
    let spec = CoursePreparationSpec {
        target_language: "zh".into(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        batch_review: None,
        text_batch_recipe: Some(BatchTextRecipe::SemanticTextFirstV5),
    };
    let frames = raw.cues.last().unwrap().end_ms * 16;
    let result = app
        .prepare_transcript_batch_with_alignment(
            TranscriptBatchInput {
                prefix: &prefix,
                raw,
                degraded_ranges: degraded.then_some(0..6000).into_iter().collect(),
                spec: &spec,
                sentence_policy: None,
                coarse_tail: false,
            },
            Some(SemanticAudioAlignment {
                acoustic_refinement: false,
                provider: n.clone(),
                audio_path: "C:/private/sealed.wav".into(),
                audio_hash: "a".repeat(64),
                sample_rate_hz: 16000,
                source_frames: frames,
                fallback_recipe: enabled
                    .then_some(SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsV1),
            }),
        )
        .await;
    (result, n)
}
#[test]
fn local_character_failure_uses_raw_dual_anchors_and_preserves_all_source() {
    futures::executor::block_on(async {
        let original = raw(true);
        let (r, n) = build(original.clone(), Mode::LocalThenSuccess, true).await;
        let r = r.unwrap();
        assert_eq!(r.next_material.raw, original);
        assert_eq!(r.next_material.sentences.len(), 2);
        assert_eq!(r.next_material.sentences[0].end_ms, 2400);
        assert_eq!(r.next_material.sentences[1].start_ms, 2700);
        let seen = n.seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[1].sentences, vec!["Last left", "Right first"]);
        let w = seen[1].semantic_window.as_ref().unwrap();
        assert_eq!((w.start_frame, w.end_frame), (16000, 64000));
        assert!(r
            .candidate
            .analyses
            .iter()
            .all(|a| !a.translation.is_empty()));
    });
}
#[test]
fn missing_anchors_runtime_unsupported_and_legacy_none_never_add_requests() {
    futures::executor::block_on(async {
        let original = raw(true);
        let (r, n) = build_filtered(original.clone(), Mode::LocalThenSuccess, true, true).await;
        let r = r.unwrap();
        assert_eq!(r.next_material.raw, original);
        assert_eq!(r.next_material.sentences.len(), 1);
        assert_eq!(
            n.seen.lock().unwrap().len(),
            1,
            "degraded ASR words cannot be reused as fallback anchors"
        );
        for (source, mode, enabled) in [
            (raw(false), Mode::LocalThenSuccess, true),
            (raw(true), Mode::Runtime, true),
            (raw(true), Mode::LocalThenSuccess, false),
        ] {
            let (r, n) = build(source.clone(), mode, enabled).await;
            let r = r.unwrap();
            assert_eq!(r.next_material.raw, source);
            assert_eq!(r.next_material.sentences.len(), 1);
            assert_eq!(n.seen.lock().unwrap().len(), 1);
        }
    });
}
#[test]
fn three_extra_rounds_are_strictly_inward_and_then_keep_coarse() {
    futures::executor::block_on(async {
        let original = stairs();
        let (r, n) = build(original.clone(), Mode::Stairs, true).await;
        let r = r.unwrap();
        assert_eq!(r.next_material.raw, original);
        assert_eq!(r.next_material.sentences.len(), 1);
        let seen = n.seen.lock().unwrap();
        assert_eq!(seen.len(), 4);
        for pair in seen.windows(2) {
            let a = pair[0].semantic_window.as_ref().unwrap();
            let b = pair[1].semantic_window.as_ref().unwrap();
            assert!(b.start_frame > a.start_frame && b.end_frame < a.end_frame);
            assert!(b.source_start > a.source_start && b.source_end < a.source_end);
        }
    });
}
#[test]
fn unchanged_effective_scope_is_not_resent() {
    futures::executor::block_on(async {
        let (r, n) = build(stairs(), Mode::Same, true).await;
        assert_eq!(r.unwrap().next_material.sentences.len(), 1);
        assert_eq!(n.seen.lock().unwrap().len(), 1);
    });
}
#[test]
fn malformed_local_words_keep_original_coarse_without_global_failure() {
    futures::executor::block_on(async {
        let (r, n) = build(stairs(), Mode::Malformed, true).await;
        let r = r.unwrap();
        assert_eq!(r.next_material.sentences.len(), 1);
        assert_eq!(n.seen.lock().unwrap().len(), 1);
        assert!(r.candidate.analyses[0]
            .fallback_reason
            .as_deref()
            .unwrap()
            .contains("不可核定"));
    });
}
#[test]
fn cancellation_and_unknown_are_not_converted_to_success_or_resent() {
    futures::executor::block_on(async {
        for mode in [Mode::Cancel, Mode::Unknown] {
            let (r, n) = build(raw(true), mode, true).await;
            assert!(r.is_err());
            assert_eq!(n.seen.lock().unwrap().len(), 1);
        }
    });
}

#[test]
fn remote_low_word_does_not_discard_reliable_internal_boundary() {
    futures::executor::block_on(async {
        let (r, n) = build(raw(true), Mode::LowRemote, true).await;
        let r = r.unwrap();
        assert_eq!(n.seen.lock().unwrap().len(), 2);
        assert_eq!(r.next_material.sentences.len(), 2);
        assert_eq!(r.next_material.sentences[0].end_ms, 2400);
        assert_eq!(r.next_material.sentences[1].start_ms, 2700);
        assert!(r.next_material.sentences.iter().all(|s| s.words.is_empty()));
    });
}
