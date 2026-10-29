//! Explicit offline diagnostic; never dispatches a model request.
#[test]
#[ignore = "requires a private saved source/response fixture"]
fn inspect_saved_endpoint_window() {
    use linewise_core::{processed_text_batch::*, source_text_batch::SourceTextPlan};
    let path = std::env::var_os("LINEWISE_SAVED_TEXT_FIXTURE").unwrap();
    let f: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let raw: linewise_core::Subtitle = serde_json::from_value(f["raw"].clone()).unwrap();
    let source = SourceTextPlan::from_fragments(
        &raw.cues.iter().map(|c| c.text.clone()).collect::<Vec<_>>(),
    );
    let plan =
        ReferencedTextPlan::from_source_plan(&SourceTextPlan::from_text(&source.source_text));
    let spec: linewise_core::course_batches::CoursePreparationSpec =
        serde_json::from_value(f["preparation"].clone()).unwrap();
    let parent = linewise_core::cachekey::content_hash(
        &serde_json::to_vec(&(f["prefix_fingerprint"].as_str().unwrap(), &spec, &raw)).unwrap(),
    );
    let window_parent = linewise_core::cachekey::content_hash(
        &serde_json::to_vec(&(parent.as_str(), 0usize, source.source_text.len())).unwrap(),
    );
    let expected = plan.source_binding(&window_parent);
    println!(
        "expected_binding={expected} response_binding={}",
        f["response"]["source_binding"]
    );
    for budget in [
        None,
        Some(linewise_core::source_text_batch::SourceTextBudgetRecipe::TwentyMinuteJointStreamV1),
    ] {
        let request = ReferencedTextBatchRequest {
            operation: linewise_core::text_batch::TextBatchOperation::ProcessReferencedTextBatchV1,
            recipe: spec.text_batch_recipe.unwrap(),
            schema_version: 2,
            language: raw.lang.clone(),
            target_language: spec.target_language.clone(),
            window: linewise_core::source_text_batch::SourceTextWindow {
                budget_recipe: budget,
                parent_request_hash: window_parent.clone(),
                source_complete: false,
            },
            context_before: vec![],
            context_after: vec![],
            source_binding: expected.clone(),
            source_units: plan.units.clone(),
        };
        let logical = serde_json::to_value(&request).unwrap();
        println!(
            "budget={budget:?} logical_request_hash={}",
            linewise_core::cachekey::content_hash(&serde_json::to_vec(&logical).unwrap())
        );
    }
    let primary =
        serde_json::from_str::<serde_json::Value>(f["primary_content"].as_str().unwrap()).unwrap();
    let decoded = decode_endpoint_text_response_local_recovery(
        &plan,
        primary.clone(),
        false,
        "zh",
        &expected,
        "en",
    )
    .unwrap();
    println!(
        "saved_primary_candidates={} retained={} local_fallbacks={}",
        primary["sentences"].as_array().unwrap().len(),
        decoded.response.sentences.len(),
        decoded.fallback_ranges.len()
    );
    assert!(decoded.response.sentences.len() > 100);
    let result = decode_endpoint_text_response_local_recovery(
        &plan,
        f["response"].clone(),
        false,
        "zh",
        f["response"]["source_binding"].as_str().unwrap(),
        "en",
    );
    match result {
        Ok(r) => println!(
            "candidates={} retained={} coarse={} translated={} pending={:?}",
            f["response"]["sentences"].as_array().unwrap().len(),
            r.response.sentences.len(),
            r.fallback_ranges.len(),
            r.validation
                .validated
                .sentences
                .iter()
                .filter(|s| s.translation.is_some())
                .count(),
            r.response.pending_tail
        ),
        Err(e) => println!("SAVED_RESPONSE_REJECTED: {e}"),
    }
}

struct SavedText {
    primary: serde_json::Value,
    review: serde_json::Value,
}
#[async_trait::async_trait]
impl linewise_providers::transport::RawProvider for SavedText {
    fn identity(&self) -> &str {
        "saved-text-offline-replay"
    }
    fn text_batch_capability(
        &self,
        mt: bool,
    ) -> Option<linewise_core::text_batch::TextBatchCapability> {
        Some(linewise_core::text_batch::TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: mt,
        })
    }
    async fn send(
        &self,
        _: &str,
        bytes: &[u8],
    ) -> Result<Vec<u8>, linewise_providers::ProviderError> {
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        let result = match input["operation"].as_str().unwrap() {
            "process_referenced_text_batch_v1" => &self.primary,
            "review_referenced_text_batch_v1" => &self.review,
            "translate_batch_v1" => {
                return Err(linewise_providers::ProviderError::RejectedPermanent {
                    code: 400,
                    detail: "offline replay excludes supplementary translation".into(),
                })
            }
            other => panic!("unexpected extra operation, offline replay never dispatches: {other}"),
        };
        assert_eq!(input["source_binding"], result["source_binding"]);
        Ok(serde_json::to_vec(result).unwrap())
    }
}
#[test]
#[ignore = "requires a private saved source/response fixture"]
fn saved_first_batch_retains_sentences_without_asr_api_or_model_execution() {
    futures::executor::block_on(async {
        let f: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var_os("LINEWISE_SAVED_TEXT_FIXTURE").unwrap()).unwrap(),
        )
        .unwrap();
        let raw: linewise_core::Subtitle = serde_json::from_value(f["raw"].clone()).unwrap();
        let provider = std::sync::Arc::new(SavedText {
            primary: serde_json::from_str(f["primary_content"].as_str().unwrap()).unwrap(),
            review: f["response"].clone(),
        });
        let mut app =
            linewise_app::App::new(linewise_storage::SqliteStores::memory().unwrap(), provider);
        let spec: linewise_core::course_batches::CoursePreparationSpec =
            serde_json::from_value(f["preparation"].clone()).unwrap();
        let empty = linewise_core::Subtitle {
            lang: raw.lang.clone(),
            cues: vec![],
        };
        let prefix = linewise_core::execution::Material {
            material_id: "saved-test".into(),
            source_hash: "a".repeat(64),
            processing_fingerprint: f["prefix_fingerprint"].as_str().unwrap().into(),
            raw: empty.clone(),
            linear: empty,
            sentences: vec![],
        };
        let result=app.prepare_transcript_window_with_budget(linewise_app::TranscriptBatchInput{
            prefix:&prefix,raw:raw.clone(),degraded_ranges:vec![],spec:&spec,sentence_policy:None,coarse_tail:false,
        },true,None,Some(linewise_core::source_text_batch::SourceTextBudgetRecipe::TwentyMinuteJointStreamV1)).await.unwrap();
        assert_eq!(result.next_material.raw, raw);
        println!(
            "App in-memory saved first window: {} units, first text chars={}, first range={}..{}",
            result.next_material.sentences.len(),
            result.next_material.sentences[0].raw_text.len(),
            result.next_material.sentences[0].start_ms,
            result.next_material.sentences[0].end_ms
        );
        assert!(result.next_material.sentences.len() > 100);
        assert!(result.next_material.sentences[0].end_ms < 30_000);
    });
}
