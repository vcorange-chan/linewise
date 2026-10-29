//! Pure semantic audio identities shared by admission and publication authorization.
//! Serialization below is frozen to the original Bootstrap V5 algorithm.
use crate::cachekey::content_hash;
use serde::{Deserialize, Serialize};

/// Equivalent to NativeCtcConfig after V5 removes decode/acoustic and selects
/// CompleteWordsV1. Field order is part of the historical hash, not a map.
pub fn semantic_ctc_provider_identity(
    model_path: &str,
    job_root: &str,
) -> Result<String, &'static str> {
    if model_path.is_empty() || job_root.is_empty() {
        return Err("offline CTC requires a model and job root; decoded PCM is already sealed");
    }
    #[derive(Serialize)]
    struct NormalizedConfig<'a> {
        model_path: &'a str,
        job_root: &'a str,
        evaluation: &'static str,
    }
    let config = NormalizedConfig {
        model_path,
        job_root,
        evaluation: "complete_words_v1",
    };
    let bytes = serde_json::to_vec(&("offline-native-ctc-boundaries-v1", config))
        .map_err(|_| "invalid offline alignment configuration")?;
    let base = format!("local-offline-ctc-v1:{}", content_hash(&bytes));
    Ok(format!(
        "local-semantic-ctc-v5:{}",
        content_hash(base.as_bytes())
    ))
}

/// Explicit CTC + Silero identity shared by the native producer and storage's
/// frozen-parent authorization. Field order matches the admitted V2 transport.
/// This is configuration normalization only; it performs no model/runtime IO.
pub fn semantic_ctc_silero_provider_identity(
    model_path: &str,
    job_root: &str,
    acoustic_model_path: &str,
    acoustic_policy: crate::acoustic_boundary::BoundaryPolicy,
) -> Result<String, &'static str> {
    if model_path.is_empty() || job_root.is_empty() || acoustic_model_path.is_empty() {
        return Err("semantic alignment requires model paths and a job root");
    }
    acoustic_policy.validate()?;
    #[derive(Serialize)]
    struct Acoustic<'a> {
        model_path: &'a str,
        policy: crate::acoustic_boundary::BoundaryPolicy,
    }
    #[derive(Serialize)]
    struct NormalizedConfig<'a> {
        model_path: &'a str,
        job_root: &'a str,
        acoustic: Acoustic<'a>,
        evaluation: crate::native_stage::NativeAlignmentEvaluation,
    }
    let config = NormalizedConfig {
        model_path,
        job_root,
        acoustic: Acoustic {
            model_path: acoustic_model_path,
            policy: acoustic_policy,
        },
        evaluation: crate::native_stage::NativeAlignmentEvaluation::SentenceBoundariesV2 {
            policy: Default::default(),
        },
    };
    let bytes = serde_json::to_vec(&("semantic-complete-ctc-silero-v1", config))
        .map_err(|_| "invalid semantic acoustic configuration")?;
    Ok(format!(
        "local-semantic-ctc-silero-v1:{}",
        content_hash(&bytes)
    ))
}

pub fn semantic_audio_processing_identity(
    base: &str,
    provider_identity: Option<&str>,
) -> Result<String, &'static str> {
    let bytes = serde_json::to_vec(&(base, provider_identity))
        .map_err(|_| "invalid semantic audio identity")?;
    Ok(format!("semantic-audio-v5:{}", content_hash(&bytes)))
}

/// Frozen per-command semantic tail rule. Missing on historical envelopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticTailRecipe {
    HoldLastGroupV1,
    /// Preserve a proven prefix while holding the complete unclaimed suffix.
    HoldUnclaimedSuffixV2,
}

/// Wrap the already-established desktop/native identity, never reinterpret it.
/// None must preserve every historical string byte, including native base IDs.
pub fn semantic_tail_processing_identity(
    base: &str,
    policy: Option<SemanticTailRecipe>,
) -> Result<String, &'static str> {
    let Some(policy) = policy else {
        return Ok(base.to_owned());
    };
    let bytes = serde_json::to_vec(&("semantic-tail-processing-v1", base, policy))
        .map_err(|_| "invalid semantic tail identity")?;
    Ok(format!("semantic-audio-tail-v1:{}", content_hash(&bytes)))
}

/// Independent fallback rule; it never changes the frozen tail recipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticAlignmentFallbackRecipe {
    AnchoredThreeRoundsV1,
    /// Retain source-mapped word anchors and align missing cleanup targets.
    /// Existing accepted V1 jobs keep their historical projection unchanged.
    AnchoredThreeRoundsAndWordTargetsV2,
}

/// Apply AFTER the original desktop/native and optional tail identities.
/// Missing policy preserves every previous course/request identity byte.
pub fn semantic_alignment_fallback_processing_identity(
    base: &str,
    policy: Option<SemanticAlignmentFallbackRecipe>,
) -> Result<String, &'static str> {
    let Some(policy) = policy else {
        return Ok(base.to_owned());
    };
    let bytes = serde_json::to_vec(&("semantic-alignment-fallback-processing-v1", base, policy))
        .map_err(|_| "invalid semantic alignment fallback identity")?;
    Ok(format!(
        "semantic-audio-fallback-v1:{}",
        content_hash(&bytes)
    ))
}

/// Apply after optional alignment fallback. None preserves historical IDs.
pub fn business_batch_window_processing_identity(
    base: &str,
    policy: Option<crate::course_batches::BusinessBatchWindowRecipe>,
) -> Result<String, &'static str> {
    let Some(policy) = policy else {
        return Ok(base.to_owned());
    };
    let bytes = serde_json::to_vec(&("business-batch-window-processing-v1", base, policy))
        .map_err(|_| "invalid business batch window identity")?;
    Ok(format!("business-batch-window-v1:{}", content_hash(&bytes)))
}

/// Independent text budget selection, after the frozen business window ID.
pub fn semantic_source_budget_processing_identity(
    base: &str,
    policy: Option<crate::source_text_batch::SourceTextBudgetRecipe>,
) -> Result<String, &'static str> {
    let Some(policy) = policy else {
        return Ok(base.to_owned());
    };
    let bytes = serde_json::to_vec(&("semantic-source-budget-processing-v1", base, policy))
        .map_err(|_| "invalid semantic source budget identity")?;
    Ok(format!(
        "semantic-source-budget-v1:{}",
        content_hash(&bytes)
    ))
}

/// New user-created courses are distinct from retrying an existing parent.
/// The optional frozen recipe preserves every historical plan identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CourseInstanceRecipe {
    RequestScopedV1,
}

pub fn course_instance_processing_identity(
    base: &str,
    recipe: Option<CourseInstanceRecipe>,
    request_id: &str,
) -> Result<String, &'static str> {
    if recipe.is_none() {
        return Ok(base.to_owned());
    }
    if !crate::execution::valid_request_id(request_id) {
        return Err("course instance requires its admitted request UUID");
    }
    let bytes = serde_json::to_vec(&("course-instance-v1", base, request_id))
        .map_err(|_| "invalid course instance identity")?;
    Ok(format!("course-instance-v1:{}", content_hash(&bytes)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn course_instance_separates_new_requests_and_preserves_retry_and_legacy() {
        use super::*;
        let a = "019a0000-0000-7000-8000-000000000001";
        let b = "019a0000-0000-7000-8000-000000000002";
        let recipe = Some(CourseInstanceRecipe::RequestScopedV1);
        assert_eq!(course_instance_processing_identity("old", None, a).unwrap(), "old");
        let first = course_instance_processing_identity("old", recipe, a).unwrap();
        assert_eq!(first, course_instance_processing_identity("old", recipe, a).unwrap());
        assert_ne!(first, course_instance_processing_identity("old", recipe, b).unwrap());
        assert!(course_instance_processing_identity("old", recipe, "invalid").is_err());
    }

    use super::*;
    #[test]
    fn v5_identity_matches_frozen_bootstrap_algorithm_and_golden() {
        // Original serde NativeCtcConfig layout, including skipped None fields.
        #[derive(Serialize)]
        struct LegacyConfig<'a> {
            model_path: &'a std::path::Path,
            job_root: &'a std::path::Path,
            #[serde(skip_serializing_if = "Option::is_none")]
            decode: Option<()>,
            #[serde(skip_serializing_if = "Option::is_none")]
            acoustic: Option<()>,
            evaluation: Option<crate::native_stage::NativeAlignmentEvaluation>,
        }
        let old = LegacyConfig {
            model_path: std::path::Path::new("models/english.onnx"),
            job_root: std::path::Path::new("private/alignment"),
            decode: None,
            acoustic: None,
            evaluation: Some(crate::native_stage::NativeAlignmentEvaluation::CompleteWordsV1),
        };
        let bytes = serde_json::to_vec(&("offline-native-ctc-boundaries-v1", old)).unwrap();
        let old_base = format!("local-offline-ctc-v1:{}", content_hash(&bytes));
        let expected = format!(
            "local-semantic-ctc-v5:{}",
            content_hash(old_base.as_bytes())
        );
        let got =
            semantic_ctc_provider_identity("models/english.onnx", "private/alignment").unwrap();
        assert_eq!(got, expected);
        assert_eq!(
            got,
            "local-semantic-ctc-v5:6f064a14501ff680266c635ba9c57be7cfe23afc1e78d30b246bb276590adfaf"
        );
        assert_eq!(
            semantic_audio_processing_identity("fixture-service", Some(&got)).unwrap(),
            "semantic-audio-v5:e244ec02fa97c5eb9c1f68ea0aac81e0214f134a458304e139adedf5faf67000"
        );
        let old_none = serde_json::to_vec(&("fixture-service", None::<String>)).unwrap();
        assert_eq!(
            semantic_audio_processing_identity("fixture-service", None).unwrap(),
            format!("semantic-audio-v5:{}", content_hash(&old_none))
        );
    }
    #[test]
    fn v5_identity_keeps_exact_paths_and_optional_selection() {
        let original = semantic_ctc_provider_identity("model.onnx", "jobs").unwrap();
        assert_ne!(
            original,
            semantic_ctc_provider_identity("MODEL.onnx", "jobs").unwrap()
        );
        assert_ne!(
            original,
            semantic_ctc_provider_identity("model.onnx", "other").unwrap()
        );
        assert_ne!(
            semantic_audio_processing_identity("a", Some(&original)).unwrap(),
            semantic_audio_processing_identity("b", Some(&original)).unwrap()
        );
        assert!(semantic_ctc_provider_identity("", "jobs").is_err());
        assert!(semantic_ctc_provider_identity("model", "").is_err());
    }
    #[test]
    fn semantic_tail_none_preserves_desktop_and_native_identity_bytes() {
        for base in [
            "semantic-audio-v5:e244ec02fa97c5eb9c1f68ea0aac81e0214f134a458304e139adedf5faf67000",
            "native-service-v1:fixture",
            "recorded-asr-ten-minute-v1:native-service-v1:fixture",
            "recorded-processing",
        ] {
            assert_eq!(
                semantic_tail_processing_identity(base, None)
                    .unwrap()
                    .as_bytes(),
                base.as_bytes()
            );
        }
    }
    #[test]
    fn semantic_tail_some_is_frozen_versioned_and_strict() {
        let policy = SemanticTailRecipe::HoldLastGroupV1;
        assert_eq!(
            serde_json::to_string(&policy).unwrap(),
            "\"hold_last_group_v1\""
        );
        assert!(serde_json::from_str::<SemanticTailRecipe>("\"future_rule\"").is_err());
        let desktop =
            "semantic-audio-v5:e244ec02fa97c5eb9c1f68ea0aac81e0214f134a458304e139adedf5faf67000";
        let wrapped = semantic_tail_processing_identity(desktop, Some(policy)).unwrap();
        assert_eq!(
            wrapped,
            "semantic-audio-tail-v1:2466e15547a6df4aa8c20b3aee55f51d9c4666062aa79a044bf54218ba7cc972"
        );
        assert_ne!(wrapped, desktop);
        assert_ne!(
            wrapped,
            semantic_tail_processing_identity("native-service-v1:fixture", Some(policy)).unwrap()
        );
    }
    #[test]
    fn alignment_fallback_none_preserves_legacy_and_tail_identity_bytes() {
        let tail = semantic_tail_processing_identity(
            "native-service-v1:fixture",
            Some(SemanticTailRecipe::HoldLastGroupV1),
        )
        .unwrap();
        for base in [
            "native-service-v1:fixture",
            "semantic-audio-v5:fixture",
            tail.as_str(),
        ] {
            assert_eq!(
                semantic_alignment_fallback_processing_identity(base, None)
                    .unwrap()
                    .as_bytes(),
                base.as_bytes()
            );
        }
    }
    #[test]
    fn alignment_fallback_some_is_independent_ordered_and_strict() {
        let policy = SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsV1;
        assert_eq!(
            serde_json::to_string(&policy).unwrap(),
            "\"anchored_three_rounds_v1\""
        );
        assert!(serde_json::from_str::<SemanticAlignmentFallbackRecipe>("\"unknown\"").is_err());
        assert_eq!(
            semantic_alignment_fallback_processing_identity("fixture-tail-identity", Some(policy))
                .unwrap(),
            "semantic-audio-fallback-v1:5a750a64d9dcc6851c48cd99c7504a3915fd1f3f0a9413b3669c91ddd05358d8"
        );
        let tail =
            semantic_tail_processing_identity("base", Some(SemanticTailRecipe::HoldLastGroupV1))
                .unwrap();
        let forward = semantic_alignment_fallback_processing_identity(&tail, Some(policy)).unwrap();
        let fallback =
            semantic_alignment_fallback_processing_identity("base", Some(policy)).unwrap();
        assert_ne!(
            forward,
            semantic_tail_processing_identity(&fallback, Some(SemanticTailRecipe::HoldLastGroupV1))
                .unwrap()
        );
        assert_ne!(forward, tail);
    }
    #[test]
    fn business_and_source_budget_none_preserve_all_previous_identity_bytes() {
        let tail = semantic_tail_processing_identity(
            "native-service",
            Some(SemanticTailRecipe::HoldLastGroupV1),
        )
        .unwrap();
        let fallback = semantic_alignment_fallback_processing_identity(
            &tail,
            Some(SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsV1),
        )
        .unwrap();
        for old in ["native-service", tail.as_str(), fallback.as_str()] {
            let business = business_batch_window_processing_identity(old, None).unwrap();
            assert_eq!(business.as_bytes(), old.as_bytes());
            assert_eq!(
                semantic_source_budget_processing_identity(&business, None)
                    .unwrap()
                    .as_bytes(),
                old.as_bytes()
            );
        }
    }
    #[test]
    fn cleanup_word_targets_v2_has_an_independent_processing_identity() {
        let legacy = semantic_alignment_fallback_processing_identity(
            "same-service",
            Some(SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsV1),
        )
        .unwrap();
        let current = semantic_alignment_fallback_processing_identity(
            "same-service",
            Some(SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsAndWordTargetsV2),
        )
        .unwrap();
        assert_ne!(legacy, current);
        assert_eq!(
            serde_json::to_string(
                &SemanticAlignmentFallbackRecipe::AnchoredThreeRoundsAndWordTargetsV2
            )
            .unwrap(),
            "\"anchored_three_rounds_and_word_targets_v2\""
        );
    }
    #[test]
    fn business_then_source_budget_is_independent_and_ordered() {
        use crate::{
            course_batches::BusinessBatchWindowRecipe, source_text_batch::SourceTextBudgetRecipe,
        };
        let window = Some(BusinessBatchWindowRecipe::ThirtyMinutesV1);
        let budget = Some(SourceTextBudgetRecipe::ThirtyMinuteJointV1);
        let business = business_batch_window_processing_identity("old-id", window).unwrap();
        let joined = semantic_source_budget_processing_identity(&business, budget).unwrap();
        assert_ne!(business, "old-id");
        assert_ne!(joined, business);
        assert_ne!(
            joined,
            business_batch_window_processing_identity(
                &semantic_source_budget_processing_identity("old-id", budget).unwrap(),
                window
            )
            .unwrap()
        );
    }
}
