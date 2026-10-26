//! Opt-in replay of private provider originals; no network, models or user DB writes.
use linewise_core::{
    processed_text_batch::{self as text, ReferencedTextBatchResponse, ReferencedTextPlan},
    source_text_batch::SourceTextPlan,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct SavedWindow {
    source_text: String,
    response: ReferencedTextBatchResponse,
    candidate_count: usize,
    raw_sha256: String,
}

#[test]
#[ignore = "requires private saved provider originals via LINEWISE_PRIVATE_SOURCE_WINDOWS"]
fn actual_overlapping_and_gapped_windows_preserve_unaffected_candidates() {
    let path = std::env::var("LINEWISE_PRIVATE_SOURCE_WINDOWS").expect("private originals path");
    let original = std::fs::read(&path).unwrap();
    let cases: Vec<SavedWindow> = serde_json::from_slice(&original).unwrap();
    assert_eq!(cases.len(), 2);
    let mut receipts = Vec::new();
    for case in cases {
        let plan =
            ReferencedTextPlan::from_source_plan(&SourceTextPlan::from_text(&case.source_text));
        assert_eq!(case.response.sentences.len(), case.candidate_count);
        assert!(case.response.sentences.last().unwrap().source_range.end <= plan.units.len());
        let binding = &case.response.source_binding;
        // Historical strict replay continues to reject these exact malformed ranges.
        assert!(text::validate_referenced_text_response(
            &plan,
            &case.response,
            true,
            "zh",
            binding,
            "en"
        )
        .is_err());
        let recovered = text::validate_referenced_text_local_recovery(
            &plan,
            &case.response,
            true,
            "zh",
            binding,
            "en",
        )
        .unwrap();
        assert!(!recovered.fallback_ranges.is_empty());
        assert!(recovered.validation.recovery.is_none());
        assert!(recovered.validation.validated.pending_tail.is_none());
        let mut cursor = 0;
        for row in &recovered.response.sentences {
            assert_eq!(row.source_range.start, cursor);
            assert!(row.source_range.end > cursor);
            cursor = row.source_range.end;
        }
        assert_eq!(cursor, plan.units.len(), "all original units owned once");
        let unchanged = case
            .response
            .sentences
            .iter()
            .filter(|row| {
                !recovered
                    .rejected_candidate_ranges
                    .iter()
                    .any(|r| row.source_range.start < r.end && r.start < row.source_range.end)
            })
            .collect::<Vec<_>>();
        assert!(
            unchanged.len() > case.candidate_count / 2,
            "local defects must not discard the entire window"
        );
        for candidate in &unchanged {
            let kept = recovered
                .response
                .sentences
                .iter()
                .find(|row| row.source_range == candidate.source_range)
                .expect("unaffected candidate retained with exact range");
            assert_eq!(kept.processed_text, candidate.processed_text);
            assert_eq!(kept.translation, candidate.translation);
            assert_eq!(
                serde_json::to_value(&kept.deleted_ranges).unwrap(),
                serde_json::to_value(&candidate.deleted_ranges).unwrap()
            );
        }
        let raw: String = recovered
            .validation
            .validated
            .sentences
            .iter()
            .map(|row| row.span.raw_text.as_str())
            .collect();
        assert_eq!(
            raw, plan.source.raw_text,
            "original text/spacing remains lossless"
        );
        for range in &recovered.fallback_ranges {
            let original_span = plan.span(*range).unwrap();
            let adopted = recovered
                .validation
                .validated
                .sentences
                .iter()
                .find(|row| row.span.canonical_span == original_span.canonical_span)
                .expect("fallback belongs to a specific original source span");
            assert_eq!(adopted.processed_text, original_span.source_text);
            assert!(adopted.script.is_none());
            assert!(adopted.translation.is_none());
            assert!(!adopted.diagnostics.is_empty());
        }
        receipts.push(serde_json::json!({
            "raw_sha256": case.raw_sha256,
            "source_units": plan.units.len(),
            "candidates": case.candidate_count,
            "retained_unchanged_candidates": unchanged.len(),
            "fallback_groups": recovered.fallback_ranges.len(),
            "rejected_candidate_groups": recovered.rejected_candidate_ranges.len(),
            "normalized_groups": recovered.response.sentences.len(),
            "coverage_complete": true,
            "original_text_unchanged": true,
            "historical_strict_response_rejected": true
        }));
    }
    assert_eq!(std::fs::read(path).unwrap(), original);
    let receipt = serde_json::json!({"windows":receipts,"new_api_requests":0,"new_asr_runs":0,
        "scope":"Offline saved candidate adoption against persisted original coarse source; request binding supplied from saved response, not reconstructed wire identity; no acoustic or packaged-runtime acceptance"});
    println!("{}", serde_json::to_string(&receipt).unwrap());
    if let Ok(path) = std::env::var("LINEWISE_LOCAL_RECOVERY_RECEIPT") {
        std::fs::write(path, serde_json::to_vec_pretty(&receipt).unwrap()).unwrap();
    }
}
