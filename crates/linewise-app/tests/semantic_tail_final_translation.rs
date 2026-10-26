//! V2 EOF suffix + approved bounded final-body MT, controlled SQLite only.
use async_trait::async_trait;
use linewise_app::{
    preparation::{CoursePreparationSpec, PreparationTranslationRecipe},
    App, TranscriptBatchInput,
};
use linewise_core::{
    execution::Material,
    semantic_audio_identity::SemanticTailRecipe,
    text_batch::{BatchTextRecipe, TextBatchCapability},
    SplitFidelity, Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
struct Reply {
    fail_mt: bool,
    seen: Mutex<Vec<Value>>,
}
#[async_trait]
impl RawProvider for Reply {
    fn identity(&self) -> &str {
        "tail-final-translation-controlled"
    }
    fn text_batch_capability(&self, _: bool) -> Option<TextBatchCapability> {
        Some(TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: true,
        })
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let r: Value = serde_json::from_slice(bytes).unwrap();
        self.seen.lock().unwrap().push(r.clone());
        let result = match r["operation"].as_str().unwrap() {
            "process_referenced_text_batch_v1" => {
                let units = r["source_units"].as_array().unwrap();
                let cut = units
                    .iter()
                    .position(|u| u["text"].as_str().unwrap().starts_with("Unfinished"))
                    .unwrap();
                let mut start = 0;
                let mut rows = vec![];
                for i in 0..cut {
                    if units[i]["text"].as_str().unwrap().contains('.') {
                        let text = units[start..=i]
                            .iter()
                            .map(|u| u["text"].as_str().unwrap())
                            .collect::<String>();
                        rows.push(json!({"source_range":{"start":start,"end":i+1},"processed_text":text.trim(),"deleted_ranges":[],"translation":format!("PRIMARY{}",rows.len())}));
                        start = i + 1;
                    }
                }
                assert_eq!(start, cut);
                json!({"schema_version":1,"source_binding":r["source_binding"],"sentences":rows,"pending_tail":{"start":cut,"end":units.len()-1}})
            }
            "translate_batch_v1" => {
                assert_eq!(
                    r["items"].as_array().unwrap().len(),
                    1,
                    "prefix MT must remain bound to its adopted same body"
                );
                assert_eq!(r["items"][0]["text"], "Unfinished tail words");
                if self.fail_mt {
                    return Err(ProviderError::RejectedPermanent {
                        code: 402,
                        detail: "controlled optional MT rejection".into(),
                    });
                }
                json!({"schema_version":1,"items":[{"index":0,"translation":"TAIL FINAL MT"}]})
            }
            op => panic!("unexpected additional primary/review/body edit: {op}"),
        };
        Ok(serde_json::to_vec(&result).unwrap())
    }
}
fn raw() -> Subtitle {
    Subtitle {
        lang: "en".into(),
        cues: [
            "First complete.",
            "Second complete.",
            "Unfinished tail words",
        ]
        .iter()
        .enumerate()
        .map(|(id, text)| {
            let start = id as u64 * 1100;
            SubtitleCue {
                id: id as u64,
                start_ms: start,
                end_ms: start + 1000,
                end_estimated: false,
                text: (*text).into(),
                words: text
                    .split_whitespace()
                    .enumerate()
                    .map(|(i, w)| WordSpan {
                        text: w.into(),
                        start_ms: start + i as u64 * 250,
                        end_ms: start + i as u64 * 250 + 200,
                        confidence: None,
                    })
                    .collect(),
            }
        })
        .collect(),
    }
}
#[test]
fn eof_tail_uses_only_existing_final_mt_while_prefix_mt_and_audio_stay_unchanged() {
    futures::executor::block_on(async {
        for fail_mt in [false, true] {
            let provider = Arc::new(Reply {
                fail_mt,
                seen: Mutex::default(),
            });
            let mut app = App::new(
                linewise_storage::SqliteStores::memory().unwrap(),
                provider.clone(),
            );
            let prefix = Material {
                material_id: "tail-final-course".into(),
                source_hash: "a".repeat(64),
                processing_fingerprint: "b".repeat(64),
                raw: Subtitle {
                    lang: "en".into(),
                    cues: vec![],
                },
                linear: Subtitle {
                    lang: "en".into(),
                    cues: vec![],
                },
                sentences: vec![],
            };
            let spec = CoursePreparationSpec {
                target_language: "zh".into(),
                translation_recipe: PreparationTranslationRecipe::FinalTextBoundedV1,
                batch_review: None,
                text_batch_recipe: Some(BatchTextRecipe::ReferencedProcessedTextV6),
            };
            let original = raw();
            let primary = app
                .prepare_semantic_primary_with_tail_recipe(
                    TranscriptBatchInput {
                        prefix: &prefix,
                        raw: original.clone(),
                        degraded_ranges: vec![],
                        spec: &spec,
                        sentence_policy: None,
                        coarse_tail: false,
                    },
                    false,
                    None,
                    None,
                    Some(SemanticTailRecipe::HoldUnclaimedSuffixV2),
                )
                .await
                .unwrap();
            let result = app.finish_semantic_primary(&prefix, primary).await.unwrap();
            assert_eq!(result.next_material.raw, original);
            assert!(result.candidate.mute_spans.spans.is_empty());
            assert_eq!(result.next_material.sentences.len(), 3);
            assert_eq!(
                result.next_material.sentences[2].fidelity,
                SplitFidelity::Degraded
            );
            for (i, analysis) in result.candidate.analyses[..2].iter().enumerate() {
                assert_eq!(analysis.translation, format!("PRIMARY{i}"));
                assert!(analysis.fallback_reason.is_none());
            }
            let tail = &result.candidate.analyses[2];
            if fail_mt {
                assert!(tail.translation.is_empty());
            } else {
                assert_eq!(tail.translation, "TAIL FINAL MT");
            }
            assert!(tail
                .fallback_reason
                .as_deref()
                .unwrap()
                .contains("末尾未确认范围"));
            let seen = provider.seen.lock().unwrap();
            assert_eq!(seen.len(), 2);
            assert_eq!(seen[0]["operation"], "process_referenced_text_batch_v1");
            assert_eq!(seen[1]["operation"], "translate_batch_v1");
        }
    });
}
