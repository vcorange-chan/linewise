//! Controlled V5 App calls; no model, filesystem media or external service.
use async_trait::async_trait;
use linewise_app::{
    preparation::{CoursePreparationSpec, PreparationTranslationRecipe},
    text_import::*,
    App, AppError, SemanticAudioAlignment, TranscriptBatchInput,
};
use linewise_core::{
    acoustic_boundary::TimeRange,
    execution::Material,
    sentence_boundary_v2::*,
    text_batch::{BatchTextRecipe, TextBatchCapability},
    SplitFidelity, Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    ProviderError,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
struct Text {
    seen: Mutex<Vec<Value>>,
    unknown: bool,
    bad: bool,
    delete: bool,
}
#[async_trait]
impl RawProvider for Text {
    fn identity(&self) -> &str {
        "v5-semantic-text-fixture"
    }
    fn text_batch_capability(&self, mt: bool) -> Option<TextBatchCapability> {
        Some(TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: mt,
        })
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let request: Value = serde_json::from_slice(bytes).unwrap();
        self.seen.lock().unwrap().push(request.clone());
        assert_eq!(request["recipe"], "semantic_text_first_v5");
        if request["operation"] == "translate_batch_v1" {
            return Ok(serde_json::to_vec(&json!({"schema_version":1,"items":request["items"].as_array().unwrap().iter().map(|i|json!({"index":i["index"],"translation":format!("RAW {}",i["text"].as_str().unwrap())})).collect::<Vec<_>>()})).unwrap());
        }
        assert_eq!(request["operation"], "process_source_text_batch_v1");
        assert!(request.get("cues").is_none());
        assert!(request.get("words").is_none());
        if self.unknown {
            return Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            });
        }
        let text = request["source_text"].as_str().unwrap();
        let cut = text.find("Now ").unwrap_or(text.len());
        let mut sentences = Vec::new();
        for s in [text[..cut].trim(), text[cut..].trim()]
            .into_iter()
            .filter(|s| !s.is_empty())
        {
            let script = if self.delete && s.starts_with("um ") {
                json!({"schema_version":2,"ops":[{"op":"delete","src_span":{"start":0,"end":3},"new_text":null,"ts":null,"grounded":null,"reason":"filler"},{"op":"keep","src_span":{"start":3,"end":s.chars().count()},"new_text":null,"ts":null,"grounded":null,"reason":null}]})
            } else {
                Value::Null
            };
            sentences.push(json!({"source_text":if self.bad{"invented missing content"}else{s},"edit_script":script,"translation":format!("MT {s}")}));
        }
        Ok(serde_json::to_vec(&json!({"schema_version":1,"sentences":sentences})).unwrap())
    }
}
#[derive(Clone, Copy)]
enum Timing {
    Aligned,
    Unsupported,
    WrongIdentity,
    Cancelled,
}
struct Align {
    mode: Timing,
    seen: Mutex<Vec<LocalAlignmentRequest>>,
}
#[async_trait]
impl RawProvider for Align {
    fn identity(&self) -> &str {
        "v5-local-raw-alignment-fixture"
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let request: LocalAlignmentRequest = serde_json::from_slice(bytes).unwrap();
        self.seen.lock().unwrap().push(request.clone());
        assert_eq!(request.operation, "align_semantic_window_v5");
        assert!(request.sentences.iter().all(|s| !s.trim().is_empty()));
        assert!(!request.sentences[0].contains("cleaned replacement"));
        if matches!(self.mode, Timing::Cancelled) {
            return Err(ProviderError::Cancelled);
        }
        let window = request.semantic_window.unwrap();
        let duration =
            (window.end_frame - window.start_frame) * 1000 / u64::from(window.sample_rate_hz);
        let n = request.sentences.len();
        let aligned = matches!(self.mode, Timing::Aligned | Timing::WrongIdentity);
        let plan = aligned.then(|| SentenceBoundaryPlanV2 {
            recipe: SENTENCE_BOUNDARY_RECIPE_V2.into(),
            policy: SentenceBoundaryPolicyV2::default(),
            source_sentence_count: n,
            word_count: n,
            units: (0..n)
                .map(|i| SentenceBoundaryUnitV2 {
                    sentence_start: i,
                    sentence_end: i + 1,
                    ctc_evidence: TimeRange {
                        start_ms: i as u64 * duration / n as u64,
                        end_ms: (i + 1) as u64 * duration / n as u64,
                    },
                    playback: Some(TimeRange {
                        start_ms: i as u64 * duration / n as u64,
                        end_ms: (i + 1) as u64 * duration / n as u64,
                    }),
                    kind: BoundaryKindV2::ReliableCtc,
                    start_basis: Some(BoundaryBasisV2::ReliableCtc),
                    end_basis: Some(BoundaryBasisV2::ReliableCtc),
                    low_word_indices: vec![],
                    unresolved_boundaries: vec![],
                    issues: vec![BoundaryIssueV2::MissingVadCoverage],
                    coarse_source_sha256: None,
                    word_timing_verified: false,
                })
                .collect(),
        });
        Ok(serde_json::to_vec(&SemanticAlignmentWindowResponse {
            status: if aligned {
                TextAlignmentStatus::Aligned
            } else {
                TextAlignmentStatus::Unsupported
            },
            reason: (!aligned).then(|| "alignment_runtime_unavailable".into()),
            source_offset_ms: window.start_frame * 1000 / u64::from(window.sample_rate_hz),
            duration_ms: duration,
            semantic_window: window,
            sentences: request.sentences,
            pcm_sha256: if matches!(self.mode, Timing::WrongIdentity) {
                "b".repeat(64)
            } else {
                request.source_hash
            },
            window_pcm_sha256: aligned.then(|| "c".repeat(64)),
            report_sha256: aligned.then(|| "d".repeat(64)),
            words: vec![],
            plan,
        })
        .unwrap())
    }
}
fn source(words: bool, filler: bool) -> Subtitle {
    let text = if filler {
        "um First sentence covers a useful classroom topic for every learner today. Now we continue."
    } else {
        "First sentence. Now we continue."
    };
    let tokens = text.split_whitespace().collect::<Vec<_>>();
    Subtitle {
        lang: "en".into(),
        cues: vec![SubtitleCue {
            id: 0,
            start_ms: 0,
            end_ms: 6000.max(tokens.len() as u64 * 700 + 650),
            end_estimated: false,
            text: text.into(),
            words: if words {
                tokens
                    .iter()
                    .enumerate()
                    .map(|(i, t)| WordSpan {
                        text: (*t).into(),
                        start_ms: i as u64 * 700 + 200,
                        end_ms: i as u64 * 700 + 650,
                        confidence: None,
                    })
                    .collect()
            } else {
                vec![]
            },
        }],
    }
}
fn prefix() -> Material {
    Material {
        material_id: "semantic-v5-course".into(),
        source_hash: "a".repeat(64),
        processing_fingerprint: "f".repeat(64),
        raw: Subtitle {
            lang: "en".into(),
            cues: vec![],
        },
        linear: Subtitle {
            lang: "en".into(),
            cues: vec![],
        },
        sentences: vec![],
    }
}
fn spec() -> CoursePreparationSpec {
    CoursePreparationSpec {
        target_language: "zh".into(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        batch_review: None,
        text_batch_recipe: Some(BatchTextRecipe::SemanticTextFirstV5),
    }
}
fn fixture(unknown: bool, bad: bool, delete: bool) -> (App, Arc<Text>) {
    let text = Arc::new(Text {
        seen: Mutex::new(vec![]),
        unknown,
        bad,
        delete,
    });
    (
        App::new(
            linewise_storage::SqliteStores::memory().unwrap(),
            text.clone(),
        ),
        text,
    )
}
async fn build(
    app: &mut App,
    raw: Subtitle,
    timing: Option<Arc<Align>>,
) -> Result<linewise_app::PreparedTranscriptBatch, AppError> {
    let source_frames = raw.cues.last().unwrap().end_ms * 16;
    app.prepare_transcript_batch_with_alignment(
        TranscriptBatchInput {
            prefix: &prefix(),
            raw,
            degraded_ranges: vec![],
            spec: &spec(),
            sentence_policy: None,
            coarse_tail: false,
        },
        timing.map(|provider| SemanticAudioAlignment {
            acoustic_refinement: false,
            fallback_recipe: None,
            provider,
            audio_path: "C:/private/sealed.wav".into(),
            audio_hash: "a".repeat(64),
            sample_rate_hz: 16000,
            source_frames,
        }),
    )
    .await
}
#[test]
fn reliable_existing_words_cut_inside_one_asr_cue_without_calling_ctc() {
    futures::executor::block_on(async {
        let (mut app, text) = fixture(false, false, false);
        let align = Arc::new(Align {
            mode: Timing::Aligned,
            seen: Mutex::new(vec![]),
        });
        let raw = source(true, false);
        let r = build(&mut app, raw.clone(), Some(align.clone()))
            .await
            .unwrap();
        assert_eq!(r.next_material.raw, raw);
        assert_eq!(r.next_material.sentences.len(), 2);
        assert!(r.next_material.sentences[1].raw_text.starts_with("Now"));
        assert!(r.next_material.sentences[0].end_ms < r.next_material.sentences[1].start_ms);
        assert!(align.seen.lock().unwrap().is_empty());
        assert_eq!(text.seen.lock().unwrap().len(), 1);
    });
}
#[test]
fn missing_word_timing_preserves_two_semantic_candidates_in_one_coarse_playback_unit() {
    futures::executor::block_on(async {
        let (mut app, text) = fixture(false, false, false);
        let r = build(&mut app, source(false, false), None).await.unwrap();
        assert_eq!(r.next_material.sentences.len(), 1);
        assert_eq!(
            r.next_material.sentences[0].fidelity,
            SplitFidelity::Degraded
        );
        assert_eq!(
            r.next_material.sentences[0].raw_text,
            "First sentence. Now we continue."
        );
        assert!(r.candidate.analyses[0].translation.contains("MT First"));
        assert!(r.candidate.analyses[0].translation.contains("MT Now"));
        assert_eq!(text.seen.lock().unwrap().len(), 1);
    });
}
#[test]
fn local_raw_alignment_resolves_only_missing_boundary_and_replays_without_new_calls() {
    futures::executor::block_on(async {
        let (mut app, text) = fixture(false, false, false);
        let align = Arc::new(Align {
            mode: Timing::Aligned,
            seen: Mutex::new(vec![]),
        });
        let first = build(&mut app, source(false, false), Some(align.clone()))
            .await
            .unwrap();
        assert_eq!(first.next_material.sentences.len(), 2);
        assert_eq!(first.next_material.sentences[0].end_ms, 3000);
        let again = build(&mut app, source(false, false), Some(align.clone()))
            .await
            .unwrap();
        assert_eq!(again.next_material, first.next_material);
        assert_eq!(align.seen.lock().unwrap().len(), 1);
        assert_eq!(text.seen.lock().unwrap().len(), 1);
    });
}
#[test]
fn unavailable_alignment_keeps_coarse_course_but_identity_and_cancel_remain_errors() {
    futures::executor::block_on(async {
        for mode in [
            Timing::Unsupported,
            Timing::WrongIdentity,
            Timing::Cancelled,
        ] {
            let (mut app, _) = fixture(false, false, false);
            let align = Arc::new(Align {
                mode,
                seen: Mutex::new(vec![]),
            });
            let r = build(&mut app, source(false, false), Some(align)).await;
            match mode {
                Timing::Unsupported => assert_eq!(r.unwrap().next_material.sentences.len(), 1),
                Timing::WrongIdentity => assert!(matches!(r, Err(AppError::Invalid(_)))),
                Timing::Cancelled => assert!(matches!(r, Err(AppError::Cancelled))),
                _ => unreachable!(),
            }
        }
    });
}
#[test]
fn malformed_text_partition_and_unknown_reply_keep_original_without_silent_resend() {
    futures::executor::block_on(async {
        for (unknown, bad) in [(true, false), (false, true)] {
            let (mut app, text) = fixture(unknown, bad, false);
            let first = build(&mut app, source(false, false), None).await.unwrap();
            let calls = text.seen.lock().unwrap().len();
            assert_eq!(first.next_material.sentences.len(), 1);
            assert_eq!(first.window_issues.len(), 1);
            let again = build(&mut app, source(false, false), None).await.unwrap();
            assert_eq!(first.next_material, again.next_material);
            assert_eq!(text.seen.lock().unwrap().len(), calls);
        }
    });
}
#[test]
fn textual_delete_gets_only_program_derived_word_evidence_after_raw_timing() {
    futures::executor::block_on(async {
        let (mut app, _) = fixture(false, false, true);
        let r = build(&mut app, source(true, true), None).await.unwrap();
        let first = &r.candidate.analyses[0];
        assert!(first.script.is_some(), "{:?}", first.fallback_reason);
        let op = &first.script.as_ref().unwrap().ops[0];
        assert_eq!(op.ts.unwrap().from_word, 0);
        assert_eq!(op.ts.unwrap().to_word, 1);
        assert_eq!(op.grounded, Some(true));
        assert!(!r.candidate.course.sentences[0]
            .clean_text
            .starts_with("um "));
    });
}

#[test]
fn text_window_tail_is_reconstructed_from_program_spans_not_cue_or_model_memory() {
    futures::executor::block_on(async {
        let (mut app, model) = fixture(false, false, false);
        let text = format!("First sentence. Now {}done.", "ordinary ".repeat(1600));
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![SubtitleCue {
                id: 0,
                start_ms: 0,
                end_ms: 6000,
                end_estimated: false,
                text: text.clone(),
                words: vec![],
            }],
        };
        let result = build(&mut app, raw.clone(), None).await.unwrap();
        assert_eq!(result.next_material.raw, raw);
        let compact = |text: String| {
            text.chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
        };
        assert_eq!(
            compact(
                result
                    .next_material
                    .sentences
                    .iter()
                    .map(|s| s.raw_text.as_str())
                    .collect()
            ),
            compact(text)
        );
        let seen = model.seen.lock().unwrap();
        let windows = seen
            .iter()
            .filter(|r| r["operation"] == "process_source_text_batch_v1")
            .collect::<Vec<_>>();
        assert!(windows.len() >= 3);
        assert!(
            windows[1]["source_text"]
                .as_str()
                .unwrap()
                .starts_with("Now "),
            "withheld tail is copied from its original span"
        );
        assert!(windows
            .iter()
            .all(|r| r["source_text"].as_str().unwrap().chars().count() <= 12000));
        assert_eq!(
            result.next_material.sentences.len(),
            1,
            "missing acoustic cuts do not become duplicate fake time units"
        );
    });
}

#[test]
fn acoustic_window_budget_never_splits_a_long_semantic_source_or_blocks_course() {
    futures::executor::block_on(async {
        let (mut app, _) = fixture(false, false, false);
        let align = Arc::new(Align {
            mode: Timing::Aligned,
            seen: Mutex::new(vec![]),
        });
        let mut raw = source(false, false);
        raw.cues[0].end_ms = 61_000;
        let result = build(&mut app, raw, Some(align.clone())).await.unwrap();
        assert!(
            align.seen.lock().unwrap().is_empty(),
            "oversized acoustic work is not sent"
        );
        assert_eq!(result.next_material.sentences.len(), 1);
        assert_eq!(result.next_material.sentences[0].end_ms, 61_000);
        assert_eq!(
            result.next_material.sentences[0].fidelity,
            SplitFidelity::Degraded
        );
    });
}

#[test]
fn missing_boundary_neighborhood_uses_original_cues_without_dragging_later_numeric_text() {
    futures::executor::block_on(async {
        let (mut app, _) = fixture(false, false, false);
        let cue = |id, start_ms, end_ms, text: &str| SubtitleCue {
            id,
            start_ms,
            end_ms,
            end_estimated: false,
            text: text.into(),
            words: vec![],
        };
        let raw = Subtitle { lang: "en".into(), cues: vec![
            cue(0, 60000, 64960, "as well. Lastly, we'll talk about a few neat features along the way, like View Transitions,"),
            cue(1, 64960, 69920, "which allows you to add beautiful transitions between your pages and your application with"),
            cue(2, 69920, 74640, "just one line of code.Now if you enjoy what we cover and want to learn"),
            cue(3, 74640, 82240, "more, the full course covers the ins and outs of Astro3.0."),
        ] };
        let align = Arc::new(Align {
            mode: Timing::Unsupported,
            seen: Mutex::new(vec![]),
        });
        let result = build(&mut app, raw.clone(), Some(align.clone()))
            .await
            .unwrap();
        assert_eq!(result.next_material.raw, raw);
        assert_eq!(result.next_material.sentences.last().unwrap().end_ms, 82240);
        assert!(result
            .next_material
            .sentences
            .last()
            .unwrap()
            .raw_text
            .ends_with("Astro3.0."));
        let requests = align.seen.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        let scope = request.semantic_window.as_ref().unwrap();
        assert_eq!(
            (scope.start_frame, scope.end_frame),
            (69920 * 16, 74640 * 16)
        );
        assert!(request.sentences.iter().all(|s| !s.contains("3.0")));
        assert!(request.sentences.last().unwrap().ends_with("learn"));
        assert!(request.sentences.last().unwrap().starts_with("Now "));
    });
}

fn local_boundary_source(incomplete_words: bool) -> Subtitle {
    Subtitle {
        lang: "en".into(),
        cues: vec![
            SubtitleCue {
                id: 0,
                start_ms: 0,
                end_ms: 10_000,
                end_estimated: false,
                text: "Earlier context mentions version 3.0.".into(),
                words: vec![],
            },
            SubtitleCue {
                id: 1,
                start_ms: 10_000,
                end_ms: 14_880,
                end_estimated: false,
                text: "The demonstration has started. Now we begin the example.".into(),
                words: if incomplete_words {
                    vec![WordSpan {
                        text: "The".into(),
                        start_ms: 10_050,
                        end_ms: 10_500,
                        confidence: Some(0.1),
                    }]
                } else {
                    vec![]
                },
            },
        ],
    }
}

#[test]
fn minimal_boundary_neighborhood_excludes_unrelated_numeric_cue_and_keeps_all_source() {
    futures::executor::block_on(async {
        let (mut app, _) = fixture(false, false, false);
        let align = Arc::new(Align {
            mode: Timing::Aligned,
            seen: Mutex::new(vec![]),
        });
        let raw = local_boundary_source(false);
        let result = build(&mut app, raw.clone(), Some(align.clone()))
            .await
            .unwrap();
        let requests = align.seen.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        let scope = request.semantic_window.as_ref().unwrap();
        assert_eq!((scope.start_frame, scope.end_frame), (160_000, 238_080));
        assert_eq!(
            request.sentences,
            [
                "The demonstration has started.",
                "Now we begin the example.",
            ]
        );
        assert!(request.sentences.iter().all(|s| !s.contains("3.0")));
        assert_eq!(result.next_material.raw, raw);
        assert_eq!(result.next_material.sentences.len(), 2);
        // This controlled provider supplies the local cut, not interpolated
        // production evidence. Earlier source is retained outside its clip.
        assert_eq!(result.next_material.sentences[0].start_ms, 0);
        assert_eq!(result.next_material.sentences[0].end_ms, 12_440);
        assert_eq!(result.next_material.sentences[1].start_ms, 12_440);
        assert_eq!(result.next_material.sentences[1].end_ms, 14_880);
        assert_eq!(
            result
                .next_material
                .sentences
                .iter()
                .map(|s| s.raw_text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            raw.cues
                .iter()
                .map(|c| c.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        );
    });
}

#[test]
fn minimal_boundary_neighborhood_without_endpoint_evidence_keeps_coarse_original() {
    futures::executor::block_on(async {
        let (mut app, _) = fixture(false, false, false);
        let align = Arc::new(Align {
            mode: Timing::Unsupported,
            seen: Mutex::new(vec![]),
        });
        let raw = local_boundary_source(true);
        let result = build(&mut app, raw.clone(), Some(align.clone()))
            .await
            .unwrap();
        assert_eq!(align.seen.lock().unwrap().len(), 1);
        assert_eq!(
            result.next_material.raw, raw,
            "raw words and low scores stay unchanged"
        );
        assert_eq!(result.next_material.sentences.len(), 1);
        let sentence = &result.next_material.sentences[0];
        assert_eq!((sentence.start_ms, sentence.end_ms), (0, 14_880));
        assert_eq!(sentence.fidelity, SplitFidelity::Degraded);
        assert!(
            sentence.words.is_empty(),
            "incomplete neighbor evidence cannot become exact word timing"
        );
        assert_eq!(
            sentence.raw_text,
            raw.cues
                .iter()
                .map(|c| c.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        );
        assert!(result.candidate.analyses[0].fallback_reason.is_some());
    });
}

#[derive(Clone, Copy)]
enum SourceReviewMode {
    Split,
    Unknown,
    InvalidCoverage,
    InvalidAuxiliary,
    Cancel,
}
struct SourceReviewedText {
    seen: Mutex<Vec<Value>>,
    mode: SourceReviewMode,
    unknown_primary: bool,
    inner: Arc<Text>,
}
#[async_trait]
impl RawProvider for SourceReviewedText {
    fn identity(&self) -> &str {
        "v5-reviewed-source-fixture"
    }
    fn text_batch_capability(&self, mt: bool) -> Option<TextBatchCapability> {
        self.inner.text_batch_capability(mt)
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let request: Value = serde_json::from_slice(bytes).unwrap();
        self.seen.lock().unwrap().push(request.clone());
        match request["operation"].as_str().unwrap() {
            "process_source_text_batch_v1" => {
                if self.unknown_primary {
                    return Err(ProviderError::Ambiguous {
                        task_ref: task.into(),
                    });
                }
                Ok(serde_json::to_vec(&json!({"schema_version":1,"sentences":[{"source_text":request["source_text"],"edit_script":null,"translation":"PRIMARY completed draft"}]})).unwrap())
            }
            "review_source_text_batch_v1" => {
                assert_eq!(request["thinking_recipe"], "enabled_v1");
                assert_eq!(request["review_recipe"], "source_text_review_v1");
                assert!(request.get("items").is_none());
                assert!(request.get("words").is_none());
                assert!(request["processor_plan"][0].get("start_ms").is_none());
                if matches!(self.mode, SourceReviewMode::Unknown) {
                    return Err(ProviderError::Ambiguous {
                        task_ref: task.into(),
                    });
                }
                if matches!(self.mode, SourceReviewMode::Cancel) {
                    return Err(ProviderError::Cancelled);
                }
                if matches!(self.mode, SourceReviewMode::InvalidCoverage) {
                    return Ok(serde_json::to_vec(&json!({"schema_version":1,"sentences":[{"source_text":"invented content","edit_script":null,"translation":"bad"}]})).unwrap());
                }
                let text = request["source_text"].as_str().unwrap();
                let cut = text.find("Now ").unwrap();
                let mut rows = [text[..cut].trim(), text[cut..].trim()].into_iter().map(|s|json!({"source_text":s,"edit_script":null,"translation":format!("REVIEW {s}")})).collect::<Vec<_>>();
                if matches!(self.mode, SourceReviewMode::InvalidAuxiliary) {
                    rows[0]["edit_script"] = json!("copying source is not an edit program");
                    rows[0]["translation"] = json!("UNSAFE paired MT");
                }
                Ok(serde_json::to_vec(&json!({"schema_version":1,"sentences":rows})).unwrap())
            }
            "translate_batch_v1" => self.inner.send(task, bytes).await,
            other => panic!(
                "V5 must not call the old post-alignment review or per-item text route: {other}"
            ),
        }
    }
}
fn source_review_fixture(
    mode: SourceReviewMode,
    unknown_primary: bool,
) -> (App, Arc<SourceReviewedText>) {
    let model = Arc::new(SourceReviewedText {
        seen: Mutex::new(vec![]),
        mode,
        unknown_primary,
        inner: Arc::new(Text {
            seen: Mutex::new(vec![]),
            unknown: false,
            bad: false,
            delete: false,
        }),
    });
    (
        App::new(
            linewise_storage::SqliteStores::memory().unwrap(),
            model.clone(),
        ),
        model,
    )
}
async fn build_reviewed(
    app: &mut App,
    raw: Subtitle,
    alignment: Option<Arc<Align>>,
) -> Result<linewise_app::PreparedTranscriptBatch, AppError> {
    use linewise_core::course_batches::{
        BatchReviewMode, BatchReviewSpec, BatchReviewThinkingRecipe,
    };
    let mut spec = spec();
    spec.batch_review = Some(BatchReviewSpec {
        mode: BatchReviewMode::Configured,
        thinking_recipe: Some(BatchReviewThinkingRecipe::EnabledV1),
    });
    let source_frames = raw.cues.last().unwrap().end_ms * 16;
    app.prepare_transcript_batch_with_alignment(
        TranscriptBatchInput {
            prefix: &prefix(),
            raw,
            degraded_ranges: vec![],
            spec: &spec,
            sentence_policy: None,
            coarse_tail: false,
        },
        alignment.map(|provider| SemanticAudioAlignment {
            acoustic_refinement: false,
            fallback_recipe: None,
            provider,
            audio_path: "C:/private/reviewed-sealed.wav".into(),
            audio_hash: "a".repeat(64),
            sample_rate_hz: 16000,
            source_frames,
        }),
    )
    .await
}
#[test]
fn source_review_final_sentence_plan_is_aligned_once_and_not_reviewed_again_afterwards() {
    futures::executor::block_on(async {
        let (mut app, model) = source_review_fixture(SourceReviewMode::Split, false);
        let alignment = Arc::new(Align {
            mode: Timing::Aligned,
            seen: Mutex::new(vec![]),
        });
        let raw = source(false, false);
        let result = build_reviewed(&mut app, raw.clone(), Some(alignment.clone()))
            .await
            .unwrap();
        assert_eq!(result.next_material.raw, raw);
        assert_eq!(result.next_material.sentences.len(), 2);
        assert!(result
            .candidate
            .analyses
            .iter()
            .all(|a| a.translation.starts_with("REVIEW ")));
        assert_eq!(
            alignment.seen.lock().unwrap()[0].sentences.len(),
            2,
            "only the reviewed split introduces the missing acoustic boundary"
        );
        let before = model.seen.lock().unwrap().len();
        let again = build_reviewed(&mut app, source(false, false), Some(alignment.clone()))
            .await
            .unwrap();
        assert_eq!(result.next_material, again.next_material);
        assert_eq!(model.seen.lock().unwrap().len(), before);
        assert_eq!(alignment.seen.lock().unwrap().len(), 1);
        {
            let seen = model.seen.lock().unwrap();
            assert_eq!(seen.len(), 2);
            assert_eq!(seen[0]["operation"], "process_source_text_batch_v1");
            assert_eq!(seen[1]["operation"], "review_source_text_batch_v1");
        }
        let existing = app
            .prepare_existing_text_batch(result.candidate.expected.clone(), &spec())
            .await;
        assert!(
            matches!(existing, Err(AppError::Invalid(_))),
            "existing courses never silently adopt V5 segmentation"
        );
        assert_eq!(model.seen.lock().unwrap().len(), before);
    });
}
#[test]
fn source_review_failures_keep_processor_plan_and_translation_without_retry_or_old_review() {
    futures::executor::block_on(async {
        for mode in [SourceReviewMode::Unknown, SourceReviewMode::InvalidCoverage] {
            let (mut app, model) = source_review_fixture(mode, false);
            let alignment = Arc::new(Align {
                mode: Timing::Aligned,
                seen: Mutex::new(vec![]),
            });
            let first = build_reviewed(&mut app, source(false, false), Some(alignment.clone()))
                .await
                .unwrap();
            assert_eq!(first.next_material.sentences.len(), 1);
            assert_eq!(
                first.candidate.analyses[0].translation,
                "PRIMARY completed draft"
            );
            assert!(first.candidate.analyses[0]
                .fallback_reason
                .as_deref()
                .unwrap()
                .contains("批次核对未完成"));
            assert!(alignment.seen.lock().unwrap().is_empty());
            let again = build_reviewed(&mut app, source(false, false), Some(alignment.clone()))
                .await
                .unwrap();
            assert_eq!(first.next_material, again.next_material);
            assert_eq!(
                model.seen.lock().unwrap().len(),
                2,
                "unknown or saved invalid review is never silently retried"
            );
        }
    });
}
#[test]
fn source_review_invalid_optional_item_preserves_legal_split_and_other_items() {
    futures::executor::block_on(async {
        let (mut app, model) = source_review_fixture(SourceReviewMode::InvalidAuxiliary, false);
        let result = build_reviewed(&mut app, source(true, false), None)
            .await
            .unwrap();
        assert_eq!(result.next_material.sentences.len(), 2);
        assert!(result.candidate.analyses[0].script.is_none());
        assert!(result.candidate.analyses[0].translation.starts_with("RAW "));
        assert!(result.candidate.analyses[1]
            .translation
            .starts_with("REVIEW "));
        let seen = model.seen.lock().unwrap();
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[2]["operation"], "translate_batch_v1");
        assert_eq!(seen[2]["items"].as_array().unwrap().len(), 1);
    });
}
#[test]
fn source_review_can_rescue_unknown_primary_with_complete_original_plan_without_resending_it() {
    futures::executor::block_on(async {
        let (mut app, model) = source_review_fixture(SourceReviewMode::Split, true);
        let first = build_reviewed(&mut app, source(true, false), None)
            .await
            .unwrap();
        assert_eq!(first.next_material.sentences.len(), 2);
        assert!(first.window_issues.is_empty());
        assert!(first
            .candidate
            .analyses
            .iter()
            .all(|a| a.translation.starts_with("REVIEW ")));
        let again = build_reviewed(&mut app, source(true, false), None)
            .await
            .unwrap();
        assert_eq!(again.next_material, first.next_material);
        assert_eq!(model.seen.lock().unwrap().len(), 2);
    });
}
#[test]
fn source_review_cancellation_never_becomes_successful_fallback() {
    futures::executor::block_on(async {
        let (mut app, model) = source_review_fixture(SourceReviewMode::Cancel, false);
        let result = build_reviewed(&mut app, source(false, false), None).await;
        assert!(matches!(
            result,
            Err(AppError::Cancelled) | Err(AppError::Provider(ProviderError::Cancelled))
        ));
        assert_eq!(model.seen.lock().unwrap().len(), 2);
    });
}

#[test]
fn http_stream_progress_reaches_actual_app_executor_and_raw_journal() {
    use linewise_core::{
        course_batches::{
            BatchPosition, CourseBatchStage, MeasuredStageProgress, ProgressBasis, ProgressUnit,
            StageActivity,
        },
        processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
        source_text_batch::SourceTextBudgetRecipe,
    };
    use linewise_providers::{
        config::{ChatProfile, MemorySecrets, OperationRoutes, ProviderConfig},
        http::HttpRegistry,
    };
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/chat/completions", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .unwrap();
        let mut wire = Vec::new();
        let mut buffer = [0; 8192];
        loop {
            let n = socket.read(&mut buffer).unwrap();
            assert!(n > 0);
            wire.extend_from_slice(&buffer[..n]);
            if let Some(at) = wire.windows(4).position(|b| b == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&wire[..at]);
                let len = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                if wire.len() >= at + 4 + len {
                    break;
                }
            }
        }
        let at = wire.windows(4).position(|b| b == b"\r\n\r\n").unwrap();
        let request: Value = serde_json::from_slice(&wire[at + 4..]).unwrap();
        assert_eq!(request["stream"], true);
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        let pieces = [
            r#"{"schema_version":1,"sentences":[{"source_text":"First sentence.","edit_script":null,"translation":"MT first"},"#,
            r#"{"source_text":"Now we continue.","edit_script":null,"translation":"MT next"}]}"#,
        ];
        for content in pieces {
            write!(
                socket,
                "data: {}\n\n",
                json!({"choices":[{"index":0,"delta":{"content":content},"finish_reason":null}]})
            )
            .unwrap();
            socket.flush().unwrap();
        }
        write!(
            socket,
            "data: {}\n\ndata: [DONE]\n\n",
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})
        )
        .unwrap();
    });
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .insert("key".into(), "synthetic-key".into())
        .unwrap();
    let registry = HttpRegistry::new(
        ProviderConfig {
            profiles: vec![ChatProfile {
                id: "main".into(),
                endpoint,
                model: "fixture-model".into(),
                credential_ref: "key".into(),
                timeout_ms: 2000,
                request_options: None,
                max_concurrency: None,
            }],
            routes: OperationRoutes {
                text_processing: Some("main".into()),
                ..Default::default()
            },
        },
        secrets,
    )
    .unwrap();
    let stores = linewise_storage::SqliteStores::memory().unwrap();
    let queue = stores.queue.clone();
    let checkpoints = stores.checkpoints.clone();
    let payload = br#"{"fixture":"streamed-text"}"#.to_vec();
    let command = NewProcessingJob {
        request_id: "019a0000-0000-7000-8000-000000009901".into(),
        operation: ProcessingOperation::AudioSource,
        payload_hash: linewise_core::cachekey::content_hash(&payload),
        payload,
        service_identity: registry.identity().into(),
        file_envelope: None,
        created_at_ms: 100,
    };
    queue.enqueue(&command, None).unwrap();
    let worker = queue
        .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
            "stream-app".into(),
        ))
        .unwrap();
    let job = queue.claim_next(&worker).unwrap().unwrap();
    let mut app = App::new(stores, Arc::new(registry));
    let _guard = app.enter_processing_progress(&job).unwrap();
    app.processing_progress_sink()
        .unwrap()
        .report_committed(MeasuredStageProgress {
            stage: CourseBatchStage::Text,
            status: StageActivity::Running,
            basis: ProgressBasis::ReceivedInput,
            unit: ProgressUnit::Items,
            completed: 0,
            total: Some(1),
            batch: Some(BatchPosition { index: 0, total: 1 }),
        });
    let ready =
        futures::executor::block_on(app.prepare_transcript_batch_with_alignment_and_budget(
            TranscriptBatchInput {
                prefix: &prefix(),
                raw: source(true, false),
                degraded_ranges: vec![],
                spec: &spec(),
                sentence_policy: None,
                coarse_tail: false,
            },
            None,
            Some(SourceTextBudgetRecipe::TwentyMinuteJointStreamV1),
        ))
        .unwrap();
    assert_eq!(ready.next_material.sentences.len(), 2);
    let views = queue.stage_progress(&command.request_id).unwrap();
    let observed = views
        .iter()
        .find_map(|v| v.text_stream.as_ref())
        .expect("actual App executor must forward task progress");
    assert_eq!(observed.received_sentences, 2);
    assert_eq!(observed.batch, Some(BatchPosition { index: 0, total: 1 }));
    let raw = checkpoints.latest(&observed.call_id).unwrap().unwrap();
    assert_eq!(raw.step, linewise_core::DispatchStep::ResponsePersisted);
    assert!(raw.response_hash.is_some());
    server.join().unwrap();
}
#[test]
fn semantic_review_reports_running_and_terminal_stage_in_the_actual_job() {
    use linewise_core::{
        course_batches::{CourseBatchStage, StageActivity},
        processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
    };
    for (mode, expected) in [
        (SourceReviewMode::Split, StageActivity::Completed),
        (SourceReviewMode::Unknown, StageActivity::Failed),
    ] {
        let (_, model) = source_review_fixture(mode, false);
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let queue = stores.queue.clone();
        let payload = br#"{"fixture":"source-review-progress"}"#.to_vec();
        let command = NewProcessingJob {
            request_id: "019a0000-0000-7000-8000-000000009902".into(),
            operation: ProcessingOperation::AudioSource,
            payload_hash: linewise_core::cachekey::content_hash(&payload),
            payload,
            service_identity: model.identity().into(),
            file_envelope: None,
            created_at_ms: 100,
        };
        queue.enqueue(&command, None).unwrap();
        let worker = queue
            .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
                "review-progress".into(),
            ))
            .unwrap();
        let job = queue.claim_next(&worker).unwrap().unwrap();
        let mut app = App::new(stores, model);
        let _guard = app.enter_processing_progress(&job).unwrap();
        let result =
            futures::executor::block_on(build_reviewed(&mut app, source(true, false), None))
                .unwrap();
        assert!(!result.next_material.sentences.is_empty());
        let stages = queue.stage_progress(&command.request_id).unwrap();
        let stage = stages
            .iter()
            .find(|s| s.measurement.stage == CourseBatchStage::Verification)
            .expect("V5 review needs its own visible stage");
        assert_eq!(stage.measurement.status, expected);
        assert_eq!(stage.measurement.total, Some(1));
        assert_eq!(
            stage.measurement.completed,
            if expected == StageActivity::Completed {
                1
            } else {
                0
            }
        );
    }
}

struct AcousticOnly {
    seen: Mutex<Vec<LocalAcousticRequest>>,
}
#[async_trait]
impl RawProvider for AcousticOnly {
    fn identity(&self) -> &str {
        "real-asr-acoustic-only-control"
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        // A CTC request cannot decode as this DTO; the reliable path must issue
        // exactly one independent Silero operation for all its source anchors.
        let request: LocalAcousticRequest = serde_json::from_slice(bytes).unwrap();
        assert_eq!(request.operation, "refine_semantic_audio_v1");
        self.seen.lock().unwrap().push(request.clone());
        use linewise_core::acoustic_boundary::*;
        let duration = (request.scope.end_frame - request.scope.start_frame) * 1000
            / u64::from(request.scope.sample_rate_hz);
        let anchors = request
            .subtitle
            .cues
            .iter()
            .map(|cue| TimeRange {
                start_ms: cue.start_ms,
                end_ms: cue.end_ms,
            })
            .collect::<Vec<_>>();
        let sentences = refine(
            &anchors,
            &[VadFrame {
                start_ms: 0,
                end_ms: duration,
                speech_probability: 0.0,
            }],
            duration,
            BoundaryPolicy::default(),
        )
        .unwrap();
        Ok(serde_json::to_vec(&LocalAcousticResponse {
            source_hash: request.source_hash,
            scope: request.scope,
            boundaries: Some(AcousticBoundaries {
                recipe: BOUNDARY_RECIPE.into(),
                model_sha256: "b".repeat(64),
                policy: BoundaryPolicy::default(),
                sentences,
            }),
            reason: None,
        })
        .unwrap())
    }
}
#[test]
fn reliable_asr_words_run_one_silero_batch_without_ctc_or_changing_original_words() {
    futures::executor::block_on(async {
        use linewise_core::{
            course_batches::{CourseBatchStage, StageActivity},
            processing_queue::{ExclusiveWorkerProof, NewProcessingJob, ProcessingOperation},
        };
        let (_, model) = fixture(false, false, false);
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let queue = stores.queue.clone();
        let payload = br#"{"fixture":"acoustic-only-progress"}"#.to_vec();
        let command = NewProcessingJob {
            request_id: "019a0000-0000-7000-8000-000000009903".into(),
            operation: ProcessingOperation::AudioSource,
            payload_hash: linewise_core::cachekey::content_hash(&payload),
            payload,
            service_identity: model.identity().into(),
            file_envelope: None,
            created_at_ms: 100,
        };
        queue.enqueue(&command, None).unwrap();
        let worker = queue
            .start_worker(&ExclusiveWorkerProof::after_acquiring_process_lock(
                "acoustic-progress".into(),
            ))
            .unwrap();
        let job = queue.claim_next(&worker).unwrap().unwrap();
        let mut app = App::new(stores, model);
        let _guard = app.enter_processing_progress(&job).unwrap();
        let provider = Arc::new(AcousticOnly {
            seen: Mutex::new(vec![]),
        });
        let raw = source(true, false);
        let original_words = raw.cues[0].words.clone();
        let result = app
            .prepare_transcript_batch_with_alignment(
                TranscriptBatchInput {
                    prefix: &prefix(),
                    raw: raw.clone(),
                    degraded_ranges: vec![],
                    spec: &spec(),
                    sentence_policy: None,
                    coarse_tail: false,
                },
                Some(SemanticAudioAlignment {
                    provider: provider.clone(),
                    acoustic_refinement: true,
                    audio_path: "not-opened-source.wav".into(),
                    audio_hash: "a".repeat(64),
                    sample_rate_hz: 16000,
                    source_frames: raw.cues[0].end_ms * 16,
                    fallback_recipe: None,
                }),
            )
            .await
            .unwrap();
        let seen = provider.seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].subtitle.cues.len(), 2);
        let stages = queue.stage_progress(&command.request_id).unwrap();
        let acoustic = stages
            .iter()
            .find(|s| s.measurement.stage == CourseBatchStage::Acoustic)
            .expect("actual Silero call owns a visible stage");
        assert_eq!(acoustic.measurement.status, StageActivity::Completed);
        assert_eq!(acoustic.measurement.total, Some(2));
        assert_eq!(acoustic.measurement.completed, 2);
        assert!(stages
            .iter()
            .all(|s| s.measurement.stage != CourseBatchStage::Alignment));
        assert_eq!(result.next_material.raw.cues[0].words, original_words);
        assert_eq!(result.next_material.raw, raw);
        let retained = result
            .next_material
            .linear
            .cues
            .iter()
            .flat_map(|cue| cue.words.clone())
            .collect::<Vec<_>>();
        assert_eq!(retained, original_words);
        for cue in &result.next_material.linear.cues {
            assert!(cue
                .words
                .iter()
                .all(|word| cue.start_ms <= word.start_ms && word.end_ms <= cue.end_ms));
        }
        assert!(
            result.next_material.sentences[0].end_ms <= result.next_material.sentences[1].start_ms
        );
    });
}

#[test]
fn source_cue_envelopes_still_run_silero_without_inventing_words_or_ctc() {
    futures::executor::block_on(async {
        let (mut app, _) = fixture(false, false, false);
        let provider = Arc::new(AcousticOnly {
            seen: Mutex::new(vec![]),
        });
        let raw = Subtitle {
            lang: "en".into(),
            cues: vec![
                SubtitleCue {
                    id: 0,
                    start_ms: 100,
                    end_ms: 2500,
                    end_estimated: false,
                    text: "First sentence.".into(),
                    words: vec![],
                },
                SubtitleCue {
                    id: 1,
                    start_ms: 3000,
                    end_ms: 5900,
                    end_estimated: false,
                    text: "Now we continue.".into(),
                    words: vec![],
                },
            ],
        };
        let result = app
            .prepare_transcript_batch_with_alignment(
                TranscriptBatchInput {
                    prefix: &prefix(),
                    raw: raw.clone(),
                    degraded_ranges: vec![],
                    spec: &spec(),
                    sentence_policy: None,
                    coarse_tail: false,
                },
                Some(SemanticAudioAlignment {
                    provider: provider.clone(),
                    acoustic_refinement: true,
                    audio_path: "not-opened.wav".into(),
                    audio_hash: "a".repeat(64),
                    sample_rate_hz: 16000,
                    source_frames: 6000 * 16,
                    fallback_recipe: None,
                }),
            )
            .await
            .unwrap();
        let seen = provider.seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].anchor_kind,
            linewise_core::native_stage::NativeAcousticAnchorKind::SourceEnvelopes
        );
        assert!(seen[0].subtitle.cues.iter().all(|cue| cue.words.is_empty()));
        assert_eq!(result.next_material.raw, raw);
        assert!(result
            .next_material
            .sentences
            .iter()
            .all(|sentence| sentence.fidelity == SplitFidelity::Degraded));
        assert!(result
            .next_material
            .linear
            .cues
            .iter()
            .all(|cue| cue.words.is_empty()));
    });
}

#[derive(Clone, Copy)]
enum AcousticDefect { OutsidePcm, CrossNeighbour, WrongSource, WrongAnchor, BadPolicy }
struct InvalidAcousticCandidate(AcousticDefect);
#[async_trait]
impl RawProvider for InvalidAcousticCandidate {
    fn identity(&self)->&str { "optional-acoustic-invalid-candidate-v1" }
    fn capability(&self)->DispatchCapability { DispatchCapability::LocalReadOnly }
    async fn send(&self, task:&str, bytes:&[u8])->Result<Vec<u8>,ProviderError> {
        let good=AcousticOnly { seen:Mutex::new(vec![]) };
        let mut response:LocalAcousticResponse=serde_json::from_slice(&good.send(task,bytes).await?).unwrap();
        let boundaries=response.boundaries.as_mut().unwrap();
        match self.0 {
            AcousticDefect::OutsidePcm=>boundaries.sentences[0].playback.end_ms=response.scope.end_frame/16+1000,
            AcousticDefect::CrossNeighbour=>boundaries.sentences[0].playback.end_ms=boundaries.sentences[1].playback.start_ms+1,
            AcousticDefect::WrongSource=>response.source_hash="c".repeat(64),
            AcousticDefect::WrongAnchor=>boundaries.sentences[1].evidence.end_ms+=1,
            AcousticDefect::BadPolicy=>boundaries.policy.minimum_quiet_ms=0,
        }
        Ok(serde_json::to_vec(&response).unwrap())
    }
}
async fn acoustic_defect_result(defect:AcousticDefect)->Result<linewise_app::PreparedTranscriptBatch,AppError> {
    let (mut app,_)=fixture(false,false,false);let raw=source(true,false);
    app.prepare_transcript_batch_with_alignment(TranscriptBatchInput{prefix:&prefix(),raw:raw.clone(),degraded_ranges:vec![],spec:&spec(),sentence_policy:None,coarse_tail:false},Some(SemanticAudioAlignment{provider:Arc::new(InvalidAcousticCandidate(defect)),acoustic_refinement:true,audio_path:"controlled-source.wav".into(),audio_hash:"a".repeat(64),sample_rate_hz:16000,source_frames:raw.cues.last().unwrap().end_ms*16,fallback_recipe:None})).await
}
#[test]
fn optional_acoustic_geometry_failure_keeps_course_source_words_and_translations() {
    futures::executor::block_on(async {
        for defect in [AcousticDefect::OutsidePcm,AcousticDefect::CrossNeighbour] {
            let result=acoustic_defect_result(defect).await.unwrap();
            assert_eq!(result.next_material.raw,source(true,false));
            assert_eq!(result.next_material.sentences.len(),2);
            assert!(result.candidate.analyses.iter().all(|a|!a.translation.is_empty()));
            assert!(result.next_material.sentences.iter().all(|s|!s.words.is_empty()));
            assert!(result.candidate.analyses.iter().any(|a|format!("{a:?}").contains("silero_invalid_playback_ranges")));
        }
    });
}
#[test]
fn optional_acoustic_quality_fallback_does_not_hide_changed_source_anchor_or_policy() {
    futures::executor::block_on(async {
        for defect in [AcousticDefect::WrongSource,AcousticDefect::WrongAnchor,AcousticDefect::BadPolicy] {
            assert!(acoustic_defect_result(defect).await.is_err());
        }
    });
}
