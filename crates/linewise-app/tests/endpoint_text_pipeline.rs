//! V7 public App path; controlled provider, no model/network/media process.
use async_trait::async_trait;
use linewise_app::{
    App, TranscriptBatchInput,
    preparation::{CoursePreparationSpec, PreparationTranslationRecipe},
};
use linewise_core::{
    Subtitle, SubtitleCue, WordSpan,
    course_batches::{BatchReviewMode, BatchReviewSpec, BatchReviewThinkingRecipe},
    execution::Material,
    text_batch::{BatchTextRecipe, TextBatchCapability},
};
use linewise_providers::{
    ProviderError,
    transport::{DispatchCapability, RawProvider},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

struct Fixture {
    primary_bad: bool,
    review_bad: bool,
    defer_tail: bool,
    endpoint_drift: bool,
    calls: Mutex<Vec<Value>>,
    task_ids: Mutex<Vec<String>>,
}
#[async_trait]
impl RawProvider for Fixture {
    fn identity(&self) -> &str {
        "endpoint-controlled-v7"
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    fn text_batch_capability(&self, _: bool) -> Option<TextBatchCapability> {
        Some(TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: true,
        })
    }
    async fn send(&self, task_id: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let request: Value = serde_json::from_slice(bytes).unwrap();
        let endpoint = matches!(request["recipe"].as_str(), Some("endpoint_processed_text_v7" | "endpoint_processed_text_v8"));
        let text_only_v8 = request["recipe"] == "endpoint_processed_text_v8" && !self.endpoint_drift;
        assert_eq!(request["schema_version"], if endpoint { 2 } else { 1 });
        let review = request["operation"] == "review_referenced_text_batch_v1";
        if review && self.primary_bad {
            assert_eq!(request["processor_plan"][1]["processed_text"], "Beta.");
            assert!(request["processor_plan"][1]["translation"].is_null());
        }
        let units = request["source_units"].as_array().unwrap();
        assert_eq!(units.len(), 3);
        let pending = self.defer_tail && request["window"]["source_complete"] == false;
        let sentences = units
            .iter()
            .take(units.len() - usize::from(pending))
            .enumerate()
            .map(|(i, unit)| {
                let invalid = i == 1
                    && if review {
                        self.review_bad
                    } else {
                        self.primary_bad
                    };
                let text = if invalid {
                    "Unrelated content.".to_owned()
                } else if review && i == 0 {
                    "ALPHA.".to_owned()
                } else {
                    unit["text"].as_str().unwrap().trim().to_owned()
                };
                let mut row = json!({"processed_text":text,"deleted_ranges":[],
                "translation":format!("{}-{i}",if review {"review"}else{"primary"})});
                if text_only_v8 {
                    row.as_object_mut().unwrap().remove("deleted_ranges");
                } else if endpoint {
                    row["source_end"] = json!(if self.endpoint_drift && i == 1 { 1 } else { i + 1 })
                } else {
                    // Historical V6 source ownership is still strict. V7's
                    // endpoints cannot express an independently wrong start.
                    row["source_range"] = json!({"start":if invalid {i+1}else{i},"end":i+1})
                }
                row
            })
            .collect::<Vec<_>>();
        let response = json!({"schema_version":if endpoint{2}else{1},
            "source_binding":request["source_binding"],"sentences":sentences,
            "pending_tail":if endpoint{json!(pending)}else{Value::Null}});
        self.calls.lock().unwrap().push(request);
        self.task_ids.lock().unwrap().push(task_id.to_owned());
        Ok(serde_json::to_vec(&response).unwrap())
    }
}
fn prefix() -> Material {
    Material {
        material_id: "endpoint-course".into(),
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
    }
}
fn raw() -> Subtitle {
    Subtitle {
        lang: "en".into(),
        cues: ["Alpha.", "Beta.", "Gamma."]
            .into_iter()
            .enumerate()
            .map(|(i, text)| {
                let start = i as u64 * 1000;
                SubtitleCue {
                    id: i as u64,
                    start_ms: start,
                    end_ms: start + 900,
                    end_estimated: false,
                    text: format!("{text} "),
                    words: vec![WordSpan {
                        text: text.into(),
                        start_ms: start,
                        end_ms: start + 900,
                        confidence: None,
                    }],
                }
            })
            .collect(),
    }
}
fn specification(recipe: BatchTextRecipe, review: bool) -> CoursePreparationSpec {
    CoursePreparationSpec {
        target_language: "zh".into(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        text_batch_recipe: Some(recipe),
        batch_review: review.then_some(BatchReviewSpec {
            mode: BatchReviewMode::Configured,
            thinking_recipe: Some(BatchReviewThinkingRecipe::EnabledV1),
        }),
    }
}
fn run(
    primary_bad: bool,
    review_bad: bool,
    review: bool,
    recipe: BatchTextRecipe,
) -> (linewise_app::PreparedTranscriptBatch, Arc<Fixture>) {
    run_with_endpoint_drift(primary_bad, review_bad, review, recipe, false)
}
fn run_with_endpoint_drift(
    primary_bad: bool,
    review_bad: bool,
    review: bool,
    recipe: BatchTextRecipe,
    endpoint_drift: bool,
) -> (linewise_app::PreparedTranscriptBatch, Arc<Fixture>) {
    let provider = Arc::new(Fixture {
        primary_bad,
        review_bad,
        defer_tail: false,
        endpoint_drift,
        calls: Mutex::new(vec![]),
        task_ids: Mutex::new(vec![]),
    });
    let mut app = App::new(
        linewise_storage::SqliteStores::memory().unwrap(),
        provider.clone(),
    );
    let prefix = prefix();
    let spec = specification(recipe, review);
    let result = futures::executor::block_on(app.prepare_transcript_batch(TranscriptBatchInput {
        prefix: &prefix,
        raw: raw(),
        degraded_ranges: vec![],
        spec: &spec,
        sentence_policy: None,
        coarse_tail: false,
    }))
    .unwrap();
    (result, provider)
}
#[test]
fn v7_public_pipeline_falls_back_only_bad_sentence_and_keeps_other_translations() {
    let (result, provider) = run(true, false, false, BatchTextRecipe::EndpointProcessedTextV7);
    assert_eq!(result.next_material.sentences.len(), 3);
    assert_eq!(result.candidate.analyses[0].translation, "primary-0");
    assert!(result.candidate.analyses[1].translation.is_empty());
    assert_eq!(result.next_material.sentences[1].raw_text.trim(), "Beta.");
    assert_eq!(
        result.next_material.sentences[1].fidelity,
        linewise_core::SplitFidelity::Evidenced,
        "a rejected cleanup candidate does not make reliable sentence timing coarse"
    );
    assert_eq!(result.candidate.analyses[2].translation, "primary-2");
    assert_eq!(provider.calls.lock().unwrap().len(), 1);
}
#[test]
fn v7_review_bad_range_keeps_primary_body_and_translation_and_adopts_good_neighbors() {
    let (result, provider) = run(false, true, true, BatchTextRecipe::EndpointProcessedTextV7);
    assert_eq!(result.next_material.sentences.len(), 3);
    assert_eq!(result.candidate.analyses[0].translation, "review-0");
    assert_eq!(result.candidate.analyses[1].translation, "primary-1");
    assert_eq!(result.candidate.analyses[2].translation, "review-2");
    let first = &result.candidate.analyses[0];
    assert!(
        first.script.is_some(),
        "valid review capitalization is adopted"
    );
    assert!(
        result.candidate.analyses[1]
            .fallback_reason
            .as_deref()
            .unwrap()
            .contains("保留主处理")
    );
    assert_eq!(provider.calls.lock().unwrap().len(), 2);
}
#[test]
fn v7_review_receives_normalized_primary_instead_of_rejected_candidate() {
    let (result, provider) = run(true, false, true, BatchTextRecipe::EndpointProcessedTextV7);
    assert_eq!(result.next_material.sentences.len(), 3);
    assert_eq!(result.candidate.analyses[1].translation, "review-1");
    assert_eq!(provider.calls.lock().unwrap().len(), 2);
}
#[test]
fn v6_frozen_wire_keeps_schema_one_and_full_response_validation() {
    let (result, provider) = run(
        false,
        false,
        false,
        BatchTextRecipe::ReferencedProcessedTextV6,
    );
    assert_eq!(result.next_material.sentences.len(), 3);
    assert_eq!(result.candidate.analyses[1].translation, "primary-1");
    let requests = provider.calls.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["recipe"], "referenced_processed_text_v6");
    assert_eq!(requests[0]["schema_version"], 1);
}

#[test]
fn v6_invalid_source_range_keeps_legacy_whole_window_fallback() {
    let (result, provider) = run(
        true,
        false,
        false,
        BatchTextRecipe::ReferencedProcessedTextV6,
    );
    assert_eq!(result.next_material.sentences.len(), 1);
    assert!(result.candidate.analyses[0].translation.is_empty());
    assert_eq!(provider.calls.lock().unwrap().len(), 1);
}

#[test]
fn v7_pending_tail_retains_only_last_cue_and_publishes_verified_prefix() {
    pending_tail_retains_verified_prefix(BatchTextRecipe::EndpointProcessedTextV7);
}
#[test]
fn v8_body_only_pending_tail_retains_only_last_cue_and_publishes_verified_prefix() {
    pending_tail_retains_verified_prefix(BatchTextRecipe::EndpointProcessedTextV8);
}
fn pending_tail_retains_verified_prefix(recipe: BatchTextRecipe) {
    let provider = Arc::new(Fixture { primary_bad:false, review_bad:false, defer_tail:true, endpoint_drift:false,
        calls:Mutex::new(vec![]), task_ids:Mutex::new(vec![]) });
    let mut app = App::new(linewise_storage::SqliteStores::memory().unwrap(), provider.clone());
    let prefix = prefix();
    let spec = specification(recipe, false);
    let primary = futures::executor::block_on(app.prepare_semantic_primary_with_tail_recipe(
        TranscriptBatchInput { prefix:&prefix, raw:raw(), degraded_ranges:vec![],
            spec:&spec, sentence_policy:None, coarse_tail:false },
        true, None, None, Some(linewise_core::semantic_audio_identity::SemanticTailRecipe::HoldUnclaimedSuffixV2),
    )).unwrap();
    assert_eq!(primary.consumed_raw_cues(), 2);
    assert_eq!(primary.retained_raw().cues.len(), 1);
    assert_eq!(primary.retained_raw().cues[0].text.trim(), "Gamma.");
    let ready = futures::executor::block_on(app.finish_semantic_primary(&prefix, primary)).unwrap();
    assert_eq!(ready.next_material.sentences.len(), 2);
    assert_eq!(ready.candidate.analyses[1].translation, "primary-1");
    assert_eq!(provider.calls.lock().unwrap().len(), 1);
}

#[test]
fn v8_public_pipeline_recovers_text_anchored_endpoint_drift_without_reissuing() {
    let (result, provider) = run_with_endpoint_drift(
        false, false, false, BatchTextRecipe::EndpointProcessedTextV8, true,
    );
    assert_eq!(result.next_material.sentences.len(), 3);
    for (i, sentence) in result.candidate.analyses.iter().enumerate() {
        assert_eq!(sentence.translation, format!("primary-{i}"));
    }
    let calls = provider.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["recipe"], "endpoint_processed_text_v8");
    assert_eq!(calls[0]["schema_version"], 2);
}

#[test]
fn v8_review_uses_the_same_local_decoder_and_preserves_valid_translation() {
    let (result, provider) = run_with_endpoint_drift(
        false, false, true, BatchTextRecipe::EndpointProcessedTextV8, true,
    );
    assert_eq!(result.next_material.sentences.len(), 3);
    for (i, sentence) in result.candidate.analyses.iter().enumerate() {
        assert_eq!(sentence.translation, format!("review-{i}"));
    }
    assert_eq!(provider.calls.lock().unwrap().len(), 2);
}

#[test]
fn v7_endpoint_drift_retains_its_frozen_strict_whole_response_fallback() {
    let (result, provider) = run_with_endpoint_drift(
        false, false, false, BatchTextRecipe::EndpointProcessedTextV7, true,
    );
    assert_eq!(result.next_material.sentences.len(), 1);
    assert!(result.candidate.analyses[0].translation.is_empty());
    assert_eq!(provider.calls.lock().unwrap().len(), 1);
}

#[test]
fn v8_recipe_creates_a_new_text_request_id_with_the_same_source_evidence() {
    let (_, v7) = run(false, false, false, BatchTextRecipe::EndpointProcessedTextV7);
    let (_, v8) = run(false, false, false, BatchTextRecipe::EndpointProcessedTextV8);
    assert_ne!(v7.task_ids.lock().unwrap()[0], v8.task_ids.lock().unwrap()[0]);
    let old = v7.calls.lock().unwrap();
    let new = v8.calls.lock().unwrap();
    assert_eq!(old[0]["source_units"], new[0]["source_units"]);
    // The parent window also freezes the text recipe, so its binding changes.
    // The immutable source units and transport budget remain identical.
    assert_ne!(old[0]["source_binding"], new[0]["source_binding"]);
    assert_ne!(old[0]["window"]["parent_request_hash"], new[0]["window"]["parent_request_hash"]);
    assert_eq!(old[0]["window"]["source_complete"], new[0]["window"]["source_complete"]);
    assert_eq!(old[0]["window"]["budget_recipe"], new[0]["window"]["budget_recipe"]);
}

#[test]
fn v8_body_only_primary_and_review_do_not_require_model_generated_source_ids() {
    for review in [false, true] {
        let (result, provider) = run(false, false, review, BatchTextRecipe::EndpointProcessedTextV8);
        assert_eq!(result.next_material.sentences.len(), 3);
        for (i, sentence) in result.candidate.analyses.iter().enumerate() {
            assert_eq!(sentence.translation, format!("{}-{i}", if review { "review" } else { "primary" }));
        }
        assert_eq!(provider.calls.lock().unwrap().len(), if review { 2 } else { 1 });
    }
}
