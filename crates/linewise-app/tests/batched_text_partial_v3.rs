//! V3 keeps verified ownership even when optional per-group fields are invalid.
use async_trait::async_trait;
use linewise_app::{
    preparation::{CoursePreparationSpec, PreparationTranslationRecipe},
    App, TranscriptBatchInput,
};
use linewise_core::{
    cachekey::content_hash,
    execution::Material,
    offline_sentences::SentenceUnitPolicy,
    text_batch::{BatchTextRecipe, TextBatchCapability},
    Subtitle, SubtitleCue,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
#[derive(Clone, Copy)]
enum Fault {
    StringScript,
    UnknownOp,
    BadSpan,
    Aliases,
    BadTranslation,
    LegacyAlias,
    Coverage,
    Malformed,
    Unknown,
    SupplementUnknown,
}
struct Model {
    fault: Fault,
    seen: Mutex<Vec<Value>>,
}
fn keep(n: usize) -> Value {
    json!({"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":n},"new_text":null,"ts":null,"grounded":null,"reason":null}]})
}
fn delete_filler(n: usize) -> Value {
    json!({"schema_version":2,"ops":[{"op":"delete","src_span":{"start":0,"end":3},"new_text":null,"ts":null,"grounded":null,"reason":"filler"},{"op":"keep","src_span":{"start":3,"end":n},"new_text":null,"ts":null,"grounded":null,"reason":null}]})
}
#[async_trait]
impl RawProvider for Model {
    fn identity(&self) -> &str {
        "v3-per-group-fault-fixture"
    }
    fn text_batch_capability(&self, mt: bool) -> Option<TextBatchCapability> {
        Some(TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: mt,
        })
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let v: Value = serde_json::from_slice(bytes).unwrap();
        self.seen.lock().unwrap().push(v.clone());
        assert!(matches!(
            v["recipe"].as_str(),
            Some("cue_groups_and_text_v3" | "cue_groups_and_text_v4")
        ));
        match v["operation"].as_str().unwrap() {
            "process_transcript_batch_v1" => {
                if matches!(self.fault, Fault::Malformed) {
                    return Ok(b"{not-json".to_vec());
                }
                if matches!(self.fault, Fault::Unknown) {
                    return Err(ProviderError::Ambiguous {
                        task_ref: task.into(),
                    });
                }
                let cues = v["cues"].as_array().unwrap();
                let mut groups=cues.iter().enumerate().map(|(i,c)|json!({"cue_indices":[i],"edit_script":keep(c["text"].as_str().unwrap().chars().count()),"translation":format!("VALID {i}")})).collect::<Vec<_>>();
                let n = cues[0]["text"].as_str().unwrap().chars().count();
                match self.fault {
                    Fault::StringScript | Fault::SupplementUnknown => {
                        groups[0]["edit_script"] =
                            json!("copied source text is not an edit protocol");
                        groups[0]["translation"] = json!("UNSAFE paired MT");
                    }
                    Fault::UnknownOp => {
                        groups[0]["edit_script"] = json!({"schema_version":2,"ops":[{"op":"rewrite","text":"not allowed"}]});
                        groups[0]["translation"] = json!("UNSAFE paired MT");
                    }
                    Fault::BadSpan => {
                        groups[0]["edit_script"] = keep(n + 1);
                        groups[0]["translation"] = json!("UNSAFE paired MT");
                    }
                    Fault::Aliases => {
                        groups[0]["edit_script"] = Value::Null;
                        groups[0]["script"] = Value::Null;
                        groups[0]["translation"] = json!("UNSAFE paired MT");
                    }
                    Fault::BadTranslation => {
                        groups[0]["edit_script"] = delete_filler(n);
                        groups[0]["translation"] = json!(["not a string"]);
                    }
                    Fault::LegacyAlias => {
                        let script = groups[0]
                            .as_object_mut()
                            .unwrap()
                            .remove("edit_script")
                            .unwrap();
                        groups[0]["script"] = script;
                    }
                    Fault::Coverage => {
                        groups[0]["cue_indices"] = json!([0, 1]);
                        groups[1]["cue_indices"] = json!([1]);
                    }
                    _ => {}
                }
                Ok(serde_json::to_vec(&json!({"schema_version":1,"groups":groups})).unwrap())
            }
            "translate_batch_v1" => {
                if matches!(self.fault, Fault::SupplementUnknown) {
                    return Err(ProviderError::Ambiguous {
                        task_ref: task.into(),
                    });
                }
                Ok(serde_json::to_vec(&json!({"schema_version":1,"items":v["items"].as_array().unwrap().iter().map(|i|json!({"index":i["index"],"translation":format!("REPAIR {}",i["text"].as_str().unwrap())})).collect::<Vec<_>>()})).unwrap())
            }
            other => panic!("unexpected automatic cleanup or per-sentence call: {other}"),
        }
    }
}
fn source() -> Subtitle {
    Subtitle {
        lang: "en".into(),
        cues: [
            "um we can learn this topic today.",
            "Another complete sentence follows.",
        ]
        .iter()
        .enumerate()
        .map(|(i, text)| SubtitleCue {
            id: i as u64,
            start_ms: i as u64 * 4000,
            end_ms: i as u64 * 4000 + 3500,
            end_estimated: false,
            text: (*text).into(),
            words: text
                .split_whitespace()
                .enumerate()
                .map(|(j, word)| linewise_core::WordSpan {
                    text: word.into(),
                    start_ms: i as u64 * 4000 + 100 + j as u64 * 450,
                    end_ms: i as u64 * 4000 + 400 + j as u64 * 450,
                    confidence: None,
                })
                .collect(),
        })
        .collect(),
    }
}
fn prefix() -> Material {
    Material {
        material_id: "v3-source-course".into(),
        source_hash: content_hash(b"source"),
        processing_fingerprint: content_hash(b"V3 frozen scope"),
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
fn selection() -> CoursePreparationSpec {
    CoursePreparationSpec {
        target_language: "zh".into(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        batch_review: None,
        text_batch_recipe: Some(BatchTextRecipe::CueGroupsAndTextV3),
    }
}
fn app(fault: Fault) -> (App, Arc<Model>) {
    let m = Arc::new(Model {
        fault,
        seen: Mutex::new(vec![]),
    });
    (
        App::new(linewise_storage::SqliteStores::memory().unwrap(), m.clone()),
        m,
    )
}
async fn build(a: &mut App) -> linewise_app::PreparedTranscriptBatch {
    a.prepare_transcript_batch(TranscriptBatchInput {
        prefix: &prefix(),
        raw: source(),
        degraded_ranges: vec![],
        spec: &selection(),
        sentence_policy: Some(SentenceUnitPolicy::SentenceFirstV1),
        coarse_tail: false,
    })
    .await
    .unwrap()
}
#[test]
fn invalid_optional_edits_keep_valid_groups_and_repair_only_original_mt() {
    futures::executor::block_on(async {
        for fault in [
            Fault::StringScript,
            Fault::UnknownOp,
            Fault::BadSpan,
            Fault::Aliases,
        ] {
            let (mut a, m) = app(fault);
            let r = build(&mut a).await;
            assert_eq!(r.next_material.sentences.len(), 2);
            assert!(r.window_issues.is_empty());
            assert!(r.candidate.analyses[0].script.is_none());
            assert_eq!(
                r.candidate.analyses[0].translation,
                format!("REPAIR {}", source().cues[0].text)
            );
            assert!(r.candidate.analyses[0]
                .fallback_reason
                .as_deref()
                .unwrap()
                .contains("未采用"));
            assert_eq!(r.candidate.analyses[1].translation, "VALID 1");
            let seen = m.seen.lock().unwrap();
            assert_eq!(seen.len(), 2);
            assert_eq!(seen[1]["items"].as_array().unwrap().len(), 1);
            assert_eq!(seen[1]["items"][0]["text"], source().cues[0].text);
        }
    });
}
#[test]
fn invalid_translation_keeps_valid_edit_and_translates_its_exact_clean_version() {
    futures::executor::block_on(async {
        let (mut a, m) = app(Fault::BadTranslation);
        let r = build(&mut a).await;
        assert!(r.candidate.analyses[0].script.is_some());
        assert_eq!(
            r.candidate.course.sentences[0].clean_text,
            "we can learn this topic today."
        );
        assert_eq!(
            r.candidate.analyses[0].translation,
            "REPAIR we can learn this topic today."
        );
        assert_eq!(
            m.seen.lock().unwrap()[1]["items"][0]["text"],
            "we can learn this topic today."
        );
    });
}
#[test]
fn explicit_legacy_alias_is_valid_but_invalid_coverage_and_json_still_reject_whole_window() {
    futures::executor::block_on(async {
        let (mut a, m) = app(Fault::LegacyAlias);
        let r = build(&mut a).await;
        assert_eq!(r.candidate.analyses[0].translation, "VALID 0");
        assert_eq!(m.seen.lock().unwrap().len(), 1);
        for fault in [Fault::Coverage, Fault::Malformed] {
            let (mut a, m) = app(fault);
            let r = build(&mut a).await;
            assert_eq!(r.next_material.raw, source());
            assert_eq!(r.window_issues.len(), 1);
            assert!(r
                .candidate
                .analyses
                .iter()
                .all(|a| a.translation.is_empty()));
            assert_eq!(m.seen.lock().unwrap().len(), 1);
        }
    });
}
#[test]
fn unknown_primary_or_supplement_is_never_automatically_resent_on_replay() {
    futures::executor::block_on(async {
        for fault in [Fault::Unknown, Fault::SupplementUnknown] {
            let (mut a, m) = app(fault);
            let first = build(&mut a).await;
            let count = m.seen.lock().unwrap().len();
            let again = build(&mut a).await;
            assert_eq!(again.next_material, first.next_material);
            assert_eq!(m.seen.lock().unwrap().len(), count);
            if matches!(fault, Fault::SupplementUnknown) {
                assert_eq!(first.next_material.sentences.len(), 2);
                assert_eq!(first.candidate.analyses[1].translation, "VALID 1");
            }
        }
    });
}
#[test]
fn fixed_existing_course_v3_uses_same_per_sentence_field_isolation_without_changing_ids() {
    futures::executor::block_on(async {
        let (mut a, m) = app(Fault::StringScript);
        let mut material = prefix();
        material.raw = source();
        material.linear = source();
        material.sentences =
            linewise_core::segment_cues(&material.linear.cues, &[vec![0], vec![1]]).unwrap();
        let ids = material.sentence_ids();
        let expected = linewise_core::execution::MaterialReviewSnapshot {
            material,
            analyses: vec![None, None],
            choices: ids
                .iter()
                .map(|id| linewise_core::execution::SentenceChoice {
                    sentence_id: id.clone(),
                    ..Default::default()
                })
                .collect(),
        };
        let candidate = a
            .prepare_existing_text_batch(expected, &selection())
            .await
            .unwrap();
        assert_eq!(
            candidate
                .analyses
                .iter()
                .map(|a| a.sentence_id.clone())
                .collect::<Vec<_>>(),
            ids
        );
        assert!(candidate.analyses[0].script.is_none());
        assert!(candidate.analyses[0].translation.starts_with("REPAIR "));
        assert_eq!(candidate.analyses[1].translation, "VALID 1");
        assert!(m.seen.lock().unwrap()[0].get("fixed_groups").is_some());
    });
}

#[test]
fn v4_reuses_per_group_auxiliary_isolation_without_losing_valid_ownership() {
    futures::executor::block_on(async {
        let (mut app, model) = app(Fault::StringScript);
        let mut spec = selection();
        spec.text_batch_recipe = Some(BatchTextRecipe::CueGroupsAndTextV4);
        let result = app
            .prepare_transcript_batch(TranscriptBatchInput {
                prefix: &prefix(),
                raw: source(),
                degraded_ranges: vec![],
                spec: &spec,
                sentence_policy: Some(SentenceUnitPolicy::SentenceFirstV1),
                coarse_tail: false,
            })
            .await
            .unwrap();
        assert_eq!(result.next_material.raw, source());
        assert_eq!(result.next_material.sentences.len(), 2);
        assert!(result.window_issues.is_empty());
        assert!(result.candidate.analyses[0].script.is_none());
        assert!(result.candidate.analyses[0]
            .translation
            .starts_with("REPAIR "));
        assert_eq!(result.candidate.analyses[1].translation, "VALID 1");
        let sent = model.seen.lock().unwrap();
        assert_eq!(sent.len(), 2);
        assert!(sent.iter().all(|r| r["recipe"] == "cue_groups_and_text_v4"));
        assert_eq!(sent[1]["items"].as_array().unwrap().len(), 1);
    });
}
