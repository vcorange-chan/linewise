//! Batch calls are observed at the shared RawProvider boundary; no real API.
use async_trait::async_trait;
use linewise_app::{
    preparation::{
        BatchReviewMode, BatchReviewSpec, CoursePreparationSpec, PreparationTranslationRecipe,
    },
    App, AppError, TranscriptBatchInput,
};
use linewise_core::{
    cachekey::content_hash,
    execution::{Material, MaterialReviewSnapshot, SentenceChoice},
    offline_sentences::SentenceUnitPolicy,
    text_batch::{BatchTextRecipe, TextBatchCapability},
    Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
#[derive(Clone, Copy)]
enum Mode {
    Joint,
    Separate,
    BadScript,
    BadCoverage,
    Unknown,
    BadFixed,
    Cancel,
}
struct Model {
    mode: Mode,
    seen: Mutex<Vec<(String, Value)>>,
    cancel: Mutex<Option<linewise_app::cancellation::CancellationToken>>,
    cancel_once: AtomicBool,
}
#[async_trait]
impl RawProvider for Model {
    fn identity(&self) -> &str {
        "batched-text-shared-fixture-v1"
    }
    fn text_batch_capability(&self, include_translation: bool) -> Option<TextBatchCapability> {
        Some(TextBatchCapability {
            joint: !matches!(self.mode, Mode::Separate),
            rewrite: true,
            translate: include_translation,
        })
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let request: Value = serde_json::from_slice(bytes).unwrap();
        self.seen
            .lock()
            .unwrap()
            .push((task.into(), request.clone()));
        let response = match request["operation"].as_str().unwrap() {
            "process_transcript_batch_v1" => {
                if matches!(self.mode, Mode::Unknown) {
                    return Err(ProviderError::Ambiguous {
                        task_ref: task.into(),
                    });
                }
                let cues = request["cues"].as_array().unwrap();
                let mut groups=cues.iter().enumerate().map(|(index,cue)|json!({"cue_indices":[index],"script":null,"translation":if request["target_language"]==""{Value::Null}else{json!(format!("JOINT {}",cue["text"].as_str().unwrap()))}})).collect::<Vec<_>>();
                if matches!(self.mode, Mode::BadCoverage) && cues.len() > 2 {
                    groups =
                        vec![json!({"cue_indices":[0,2],"script":null,"translation":"unowned"})];
                }
                if matches!(self.mode, Mode::BadFixed)
                    && request.get("fixed_groups").is_some()
                    && cues.len() > 1
                {
                    groups = vec![
                        json!({"cue_indices":(0..cues.len()).collect::<Vec<_>>(),"script":null,"translation":"must not merge known sentences"}),
                    ];
                }
                if matches!(self.mode, Mode::BadScript) && request["window"]["start"] == 0 {
                    let len = cues[0]["text"].as_str().unwrap().chars().count();
                    groups[0]["script"] = json!({"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":6},"new_text":null,"ts":null,"grounded":null,"reason":null},{"op":"delete","src_span":{"start":6,"end":9},"new_text":null,"ts":null,"grounded":null,"reason":"filler"},{"op":"keep","src_span":{"start":9,"end":len},"new_text":null,"ts":null,"grounded":null,"reason":null}]});
                    groups[0]["translation"] = json!("BAD MT paired with deleted negation");
                }
                if matches!(self.mode, Mode::Cancel)
                    && !self.cancel_once.swap(true, Ordering::SeqCst)
                {
                    self.cancel.lock().unwrap().as_ref().unwrap().cancel();
                }
                json!({"schema_version":1,"groups":groups})
            }
            "group_fragments" => {
                json!({"groups":(0..request["cues"].as_array().unwrap().len()).map(|i|vec![i]).collect::<Vec<_>>()})
            }
            "rewrite_batch_v1" => {
                json!({"schema_version":1,"items":request["items"].as_array().unwrap().iter().map(|item|json!({"index":item["index"],"script":null})).collect::<Vec<_>>()})
            }
            "translate_batch_v1" => {
                json!({"schema_version":1,"items":request["items"].as_array().unwrap().iter().map(|item|json!({"index":item["index"],"translation":format!("BATCH {}",item["text"].as_str().unwrap())})).collect::<Vec<_>>()})
            }
            "review_batch" => json!({"schema_version":1,"corrections":[]}),
            other => panic!("unexpected legacy/per-sentence dispatch {other}"),
        };
        Ok(serde_json::to_vec(&response).unwrap())
    }
}
fn model(mode: Mode) -> Arc<Model> {
    Arc::new(Model {
        mode,
        seen: Mutex::new(vec![]),
        cancel: Mutex::new(None),
        cancel_once: AtomicBool::new(false),
    })
}
fn source(n: usize) -> Subtitle {
    Subtitle {
        lang: "en".into(),
        cues: (0..n)
            .map(|i| {
                let text = if i == 0 {
                    "We do not change 12 units.".into()
                } else {
                    format!("Statement number {i} is complete.")
                };
                let words = text
                    .split_whitespace()
                    .enumerate()
                    .map(|(j, w)| WordSpan {
                        text: w.into(),
                        start_ms: i as u64 * 2000 + 100 + j as u64 * 200,
                        end_ms: i as u64 * 2000 + 250 + j as u64 * 200,
                        confidence: None,
                    })
                    .collect();
                SubtitleCue {
                    id: i as u64,
                    start_ms: i as u64 * 2000,
                    end_ms: i as u64 * 2000 + 1800,
                    text,
                    words,
                    end_estimated: false,
                }
            })
            .collect(),
    }
}
fn prefix() -> Material {
    Material {
        material_id: "batch-course".into(),
        source_hash: content_hash(b"whole source"),
        processing_fingerprint: content_hash(b"frozen versioned plan"),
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
fn spec(target: &str) -> CoursePreparationSpec {
    CoursePreparationSpec {
        target_language: target.into(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        batch_review: Some(BatchReviewSpec {
            mode: BatchReviewMode::Disabled,
            thinking_recipe: None,
        }),
        text_batch_recipe: Some(BatchTextRecipe::CueGroupsAndTextV1),
    }
}
fn calls(model: &Model, op: &str) -> usize {
    model
        .seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, r)| r["operation"] == op)
        .count()
}
fn fixture(
    mode: Mode,
) -> (
    App,
    Arc<Model>,
    Arc<dyn linewise_core::ports::CheckpointRepo>,
) {
    let stores = linewise_storage::SqliteStores::memory().unwrap();
    let journal = stores.checkpoints.clone();
    let m = model(mode);
    let app = App::new(stores, m.clone());
    *m.cancel.lock().unwrap() = Some(app.cancellation_token());
    (app, m, journal)
}
async fn build(
    app: &mut App,
    raw: Subtitle,
    target: &str,
) -> Result<linewise_app::PreparedTranscriptBatch, AppError> {
    let p = prefix();
    let s = spec(target);
    app.prepare_transcript_batch(TranscriptBatchInput {
        prefix: &p,
        raw,
        degraded_ranges: vec![],
        spec: &s,
        sentence_policy: Some(SentenceUnitPolicy::SentenceFirstV1),
        coarse_tail: false,
    })
    .await
}
#[test]
fn joint_five_sentences_are_one_call_and_optional_review_is_separate() {
    futures::executor::block_on(async {
        let (mut app, m, _) = fixture(Mode::Joint);
        let raw = source(5);
        let result = build(&mut app, raw.clone(), "zh").await.unwrap();
        assert_eq!(calls(&m, "process_transcript_batch_v1"), 1);
        assert_eq!(m.seen.lock().unwrap().len(), 1);
        assert_eq!(result.candidate.analyses.len(), 5);
        for (analysis, sentence) in result
            .candidate
            .analyses
            .iter()
            .zip(&result.candidate.expected.material.sentences)
        {
            assert_eq!(analysis.translation, format!("JOINT {}", sentence.raw_text));
            assert_eq!(
                analysis.translation_source_hash,
                Some(content_hash(sentence.raw_text.as_bytes()))
            );
        }
        assert_eq!(result.next_material.raw, raw);
        assert!(app.material("batch-course").unwrap().is_none());
        let p = prefix();
        let mut s = spec("zh");
        s.batch_review = Some(BatchReviewSpec {
            mode: BatchReviewMode::Configured,
            thinking_recipe: Some(linewise_app::preparation::BatchReviewThinkingRecipe::EnabledV1),
        });
        app.prepare_transcript_batch(TranscriptBatchInput {
            prefix: &p,
            raw: source(5),
            degraded_ranges: vec![],
            spec: &s,
            sentence_policy: Some(SentenceUnitPolicy::SentenceFirstV1),
            coarse_tail: false,
        })
        .await
        .unwrap();
        assert_eq!(calls(&m, "review_batch"), 1);
        assert_eq!(calls(&m, "verify_equivalence"), 0);
    });
}
#[test]
fn separate_compatibility_uses_purpose_arrays_not_per_sentence_requests() {
    futures::executor::block_on(async {
        let (mut app, m, _) = fixture(Mode::Separate);
        let result = build(&mut app, source(5), "zh").await.unwrap();
        assert_eq!(calls(&m, "group_fragments"), 1);
        assert_eq!(calls(&m, "rewrite_batch_v1"), 1);
        assert_eq!(calls(&m, "translate_batch_v1"), 1);
        let seen = m.seen.lock().unwrap();
        for (_, request) in seen.iter().filter(|(_, r)| {
            r["operation"] == "rewrite_batch_v1" || r["operation"] == "translate_batch_v1"
        }) {
            assert_eq!(request["items"].as_array().unwrap().len(), 5);
        }
        assert!(result
            .candidate
            .analyses
            .iter()
            .all(|a| a.translation.starts_with("BATCH ")));
    });
}
#[test]
fn rejected_script_drops_its_mt_and_retranslates_raw_in_one_batch() {
    futures::executor::block_on(async {
        let (mut app, m, _) = fixture(Mode::BadScript);
        let result = build(&mut app, source(5), "zh").await.unwrap();
        assert!(result.candidate.analyses[0].script.is_none());
        assert!(result.candidate.analyses[0]
            .translation
            .starts_with("BATCH We do not"));
        assert!(result.candidate.analyses[1..]
            .iter()
            .all(|a| a.translation.starts_with("JOINT ")));
        assert_eq!(calls(&m, "translate_batch_v1"), 1);
        let seen = m.seen.lock().unwrap();
        let mt = &seen
            .iter()
            .find(|(_, r)| r["operation"] == "translate_batch_v1")
            .unwrap()
            .1;
        assert_eq!(mt["items"].as_array().unwrap().len(), 1);
        assert!(mt["items"][0]["text"].as_str().unwrap().contains("not"));
    });
}
#[test]
fn invalid_cue_ownership_retains_whole_original_window_without_hidden_mt_calls() {
    futures::executor::block_on(async {
        let (mut app, m, _) = fixture(Mode::BadCoverage);
        let raw = source(5);
        let result = build(&mut app, raw.clone(), "zh").await.unwrap();
        assert_eq!(result.next_material.raw, raw);
        assert_eq!(result.window_issues.len(), 1);
        assert!(result
            .candidate
            .analyses
            .iter()
            .all(|a| a.translation.is_empty()));
        assert_eq!(m.seen.lock().unwrap().len(), 1);
        assert!(result
            .candidate
            .expected
            .material
            .sentences
            .iter()
            .all(|s| s.fidelity == linewise_core::SplitFidelity::Degraded));
    });
}
#[test]
fn micro_window_pending_tail_is_reincluded_without_duplicate_or_missing_cues() {
    futures::executor::block_on(async {
        let (mut app, m, _) = fixture(Mode::Joint);
        let raw = source(30);
        let result = build(&mut app, raw.clone(), "zh").await.unwrap();
        assert_eq!(result.next_material.raw, raw);
        assert_eq!(result.candidate.analyses.len(), 30);
        assert_eq!(calls(&m, "process_transcript_batch_v1"), 2);
        let seen = m.seen.lock().unwrap();
        assert!(seen[1].1["window"]["pending_tail_count"].as_u64().unwrap() > 0);
        let ids = result.next_material.sentence_ids();
        assert_eq!(
            ids.iter().collect::<std::collections::BTreeSet<_>>().len(),
            30
        );
    });
}
#[test]
fn known_sentences_keep_original_ids_and_fixed_group_violation_keeps_baseline() {
    futures::executor::block_on(async {
        for mode in [Mode::Joint, Mode::BadFixed] {
            let (mut app, m, _) = fixture(mode);
            let raw = source(3);
            let mut material = prefix();
            material.raw = raw.clone();
            material.linear = raw.clone();
            material.sentences =
                linewise_core::segment_cues(&raw.cues, &[vec![0], vec![1], vec![2]]).unwrap();
            let ids = material.sentence_ids();
            let expected = MaterialReviewSnapshot {
                material,
                analyses: vec![None; 3],
                choices: ids
                    .iter()
                    .map(|id| SentenceChoice {
                        sentence_id: id.clone(),
                        ..Default::default()
                    })
                    .collect(),
            };
            let before = serde_json::to_vec(&expected).unwrap();
            let result = app
                .prepare_existing_text_batch(expected.clone(), &spec("zh"))
                .await
                .unwrap();
            assert_eq!(
                result
                    .analyses
                    .iter()
                    .map(|a| a.sentence_id.clone())
                    .collect::<Vec<_>>(),
                ids
            );
            assert_eq!(serde_json::to_vec(&expected).unwrap(), before);
            if matches!(mode, Mode::BadFixed) {
                assert!(result.analyses.iter().all(|a| a.translation.is_empty()));
            } else {
                assert!(result.analyses.iter().all(|a| !a.translation.is_empty()));
            }
            assert_eq!(m.seen.lock().unwrap().len(), 1);
            assert!(m.seen.lock().unwrap()[0].1["fixed_groups"].is_array());
        }
    });
}
#[test]
fn source_only_and_oversized_complete_sentence_do_not_invent_translation_or_force_split() {
    futures::executor::block_on(async {
        let (mut app, m, _) = fixture(Mode::Joint);
        let result = build(&mut app, source(3), "").await.unwrap();
        assert!(result
            .candidate
            .analyses
            .iter()
            .all(|a| a.translation.is_empty()));
        assert_eq!(calls(&m, "translate_batch_v1"), 0);
        let mut huge = source(1);
        huge.cues[0].text = format!("{}.", "a".repeat(5000));
        huge.cues[0].words.clear();
        let result = build(&mut app, huge.clone(), "").await.unwrap();
        assert_eq!(result.next_material.sentences.len(), 1);
        assert_eq!(
            result.next_material.sentences[0].raw_text,
            huge.cues[0].text
        );
        assert_eq!(m.seen.lock().unwrap().len(), 1);
    });
}
#[test]
fn unknown_joint_result_is_not_retried_and_cancellation_retains_received_raw() {
    futures::executor::block_on(async {
        let (mut app, m, _) = fixture(Mode::Unknown);
        build(&mut app, source(3), "zh").await.unwrap();
        let count = m.seen.lock().unwrap().len();
        build(&mut app, source(3), "zh").await.unwrap();
        assert_eq!(m.seen.lock().unwrap().len(), count);
        assert_eq!(calls(&m, "translate_batch_v1"), 0);
        let (mut app, m, journal) = fixture(Mode::Cancel);
        assert!(matches!(
            build(&mut app, source(3), "zh").await,
            Err(AppError::Cancelled)
        ));
        let task = m.seen.lock().unwrap()[0].0.clone();
        assert!(journal.raw_response(&task).unwrap().is_some());
    });
}
