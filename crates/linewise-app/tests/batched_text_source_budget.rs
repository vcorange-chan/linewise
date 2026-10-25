//! Controlled request budgets, no HTTP/model/native IO.
use async_trait::async_trait;
use linewise_app::{App, TranscriptBatchInput};
use linewise_core::{
    course_batches::{
        BatchReviewMode, BatchReviewSpec, BatchReviewThinkingRecipe, CoursePreparationSpec,
        PreparationTranslationRecipe,
    },
    execution::Material,
    source_text_batch::SourceTextBudgetRecipe,
    text_batch::{BatchTextRecipe, TextBatchCapability},
    Subtitle, SubtitleCue,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
struct Text {
    requests: Mutex<Vec<Value>>,
    large_mt: bool,
}
#[async_trait]
impl RawProvider for Text {
    fn identity(&self) -> &str {
        "source-budget-app-fixture"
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
        assert!(matches!(
            r["operation"].as_str(),
            Some("process_source_text_batch_v1" | "review_source_text_batch_v1")
        ));
        let source = r["source_text"].as_str().unwrap().to_owned();
        self.requests.lock().unwrap().push(r);
        Ok(serde_json::to_vec(&json!({"schema_version":1,"sentences":[{"source_text":source,"edit_script":null,"translation":if self.large_mt{"译".repeat(50_000)}else{"MT".into()}}]})).unwrap())
    }
}
async fn build(
    budget: Option<SourceTextBudgetRecipe>,
    review: bool,
    large_mt: bool,
) -> (linewise_app::PreparedTranscriptBatch, Arc<Text>) {
    let text = Arc::new(Text {
        requests: Mutex::new(vec![]),
        large_mt,
    });
    let mut app = App::new(
        linewise_storage::SqliteStores::memory().unwrap(),
        text.clone(),
    );
    let empty = Subtitle {
        lang: "en".into(),
        cues: vec![],
    };
    let prefix = Material {
        material_id: "budget-course".into(),
        source_hash: "a".repeat(64),
        processing_fingerprint: "b".repeat(64),
        raw: empty.clone(),
        linear: empty,
        sentences: vec![],
    };
    let body = format!("{}.", "Repeated source word ".repeat(1600));
    assert!((32_000..48_000).contains(&body.chars().count()));
    let raw = Subtitle {
        lang: "en".into(),
        cues: vec![SubtitleCue {
            id: 0,
            start_ms: 0,
            end_ms: 1_800_000,
            end_estimated: false,
            text: body,
            words: vec![],
        }],
    };
    let spec = CoursePreparationSpec {
        target_language: "zh".into(),
        translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
        batch_review: review.then_some(BatchReviewSpec {
            mode: BatchReviewMode::Configured,
            thinking_recipe: Some(BatchReviewThinkingRecipe::EnabledV1),
        }),
        text_batch_recipe: Some(BatchTextRecipe::SemanticTextFirstV5),
    };
    let ready = app
        .prepare_transcript_window_with_budget(
            TranscriptBatchInput {
                prefix: &prefix,
                raw: raw.clone(),
                degraded_ranges: vec![],
                spec: &spec,
                sentence_policy: None,
                coarse_tail: false,
            },
            false,
            None,
            budget,
        )
        .await
        .unwrap();
    assert_eq!(ready.next_material.raw, raw);
    assert_eq!(ready.consumed_raw_cues, 1);
    assert!(ready.retained_raw.cues.is_empty());
    (ready, text)
}
#[test]
fn thirty_minute_budget_processes_32k_source_in_one_primary_and_accepts_matching_large_translation()
{
    futures::executor::block_on(async {
        let (ready, text) = build(
            Some(SourceTextBudgetRecipe::ThirtyMinuteJointV1),
            false,
            true,
        )
        .await;
        let requests = text.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0]["window"]["budget_recipe"],
            "thirty_minute_joint_v1"
        );
        assert_eq!(ready.next_material.sentences.len(), 1);
        assert_eq!(ready.candidate.analyses[0].translation.len(), 150_000);
        assert_eq!(
            ready.candidate.analyses[0]
                .translation_source_hash
                .as_deref(),
            Some(
                linewise_core::cachekey::content_hash(
                    ready.next_material.sentences[0].raw_text.as_bytes()
                )
                .as_str()
            )
        );
    });
}
#[test]
fn historical_none_budget_still_emits_12k_windows_and_omits_optional_wire_key() {
    futures::executor::block_on(async {
        let (_, text) = build(None, false, false).await;
        let requests = text.requests.lock().unwrap();
        assert!(requests.len() >= 3);
        for r in requests.iter() {
            assert!(r["window"].get("budget_recipe").is_none());
            assert!(r["source_text"].as_str().unwrap().chars().count() <= 12_000);
        }
    });
}
#[test]
fn optional_source_review_receives_the_same_frozen_large_window_before_alignment() {
    futures::executor::block_on(async {
        let (ready, text) = build(
            Some(SourceTextBudgetRecipe::ThirtyMinuteJointV1),
            true,
            false,
        )
        .await;
        assert_eq!(ready.next_material.sentences.len(), 1);
        let requests = text.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0]["operation"], "process_source_text_batch_v1");
        assert_eq!(requests[1]["operation"], "review_source_text_batch_v1");
        assert_eq!(requests[0]["window"], requests[1]["window"]);
        assert_eq!(requests[0]["source_text"], requests[1]["source_text"]);
    });
}

#[test]
fn twenty_minute_stream_recipe_collects_whole_primary_before_one_batch_review() {
    let (_,text)=futures::executor::block_on(build(Some(SourceTextBudgetRecipe::TwentyMinuteJointStreamV1),true,false));
    let requests=text.requests.lock().unwrap();
    assert_eq!(requests.len(),2,"one primary plus one whole-window review, never one call per sentence");
    assert_eq!(requests[0]["operation"],"process_source_text_batch_v1");
    assert_eq!(requests[1]["operation"],"review_source_text_batch_v1");
    assert_eq!(requests[0]["window"]["budget_recipe"],"twenty_minute_joint_stream_v1");
    assert_eq!(requests[0]["source_text"],requests[1]["source_text"]);
}
