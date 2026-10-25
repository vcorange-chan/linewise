//! Saved evaluation validation needs no ORT feature, file IO or model.
use linewise_media::{ctc, ctc_evaluation::*};
use sha2::{Digest, Sha256};
fn report() -> CompleteAlignmentEvaluation {
    let vocabulary = ctc::Vocabulary::english(&[
        "-", "|", "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P",
        "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z", "'",
    ])
    .unwrap();
    let sentences = vec![" A, B!".to_string()];
    let plan = ctc::TextPlan::english(&sentences, &vocabulary).unwrap();
    let frames = [
        ('-', 0.99f32),
        ('A', 0.2),
        ('|', 0.99),
        ('B', 0.9),
        ('-', 0.99),
    ];
    let values = frames
        .iter()
        .flat_map(|(character, probability)| {
            let token = if *character == '-' {
                0
            } else {
                vocabulary.token(*character).unwrap()
            };
            (0..29).map(move |index| {
                if index == token {
                    probability.ln()
                } else {
                    ((1.0 - probability) / 28.0).ln()
                }
            })
        })
        .collect::<Vec<_>>();
    let evidence = ctc::evaluate_section(
        &plan,
        ctc::Section {
            word_start: 0,
            word_end: 2,
            frame_start: 0,
            frame_end: 5,
        },
        &ctc::Emissions::new(&values, &vocabulary, 0).unwrap(),
    )
    .unwrap();
    let words = evidence
        .evidence
        .words
        .iter()
        .map(|word| EvaluationWord {
            word_index: word.word_index,
            sentence_index: word.sentence_index,
            original: word.original.clone(),
            normalized: plan.words()[word.word_index].normalized.clone(),
            start_frame: word.start_frame,
            end_frame: word.end_frame,
            start_ms: word.start_ms,
            end_ms: word.end_ms,
            confidence: word.confidence,
        })
        .collect();
    let sentences_sha256 = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&sentences).unwrap())
    );
    CompleteAlignmentEvaluation {
        schema_version: 1,
        recipe: COMPLETE_EVIDENCE_RECIPE_V1.into(),
        historical_min_word_confidence: 0.5,
        binding: EvaluationBinding {
            language: "en".into(),
            pcm: EvaluationPcmBinding {
                sha256: "a".repeat(64),
                bytes: 3404,
                sample_rate_hz: 16000,
                channels: 1,
                frames: 1680,
                output_samples_16k: 1680,
                emission_frames: 5,
            },
            sentences,
            sentences_sha256,
            model_sha256: "b".repeat(64),
            model_recipe_sha256: "c".repeat(64),
            runtime_sha256: "d".repeat(64),
            alignment_identity: "e".repeat(64),
            decoder_identity: format!(
                "linewise-ctc-viterbi-f64-stay-advance-skip-v1:{}",
                "f".repeat(64)
            ),
            resampler_recipe: linewise_media::ctc_pcm::RESAMPLER_RECIPE_ID.into(),
        },
        sections: vec![EvaluationSection {
            word_start: 0,
            word_end: 2,
            frame_start: 0,
            frame_end: 5,
            path_log_probability: evidence.evidence.path_log_probability,
        }],
        words,
        rejections: evidence.rejections.into_iter().map(Into::into).collect(),
    }
}
#[test]
fn complete_saved_evidence_roundtrips_without_ort_and_keeps_low_words() {
    let report = report();
    report.validate().unwrap();
    assert_eq!(report.words.len(), 2);
    assert_eq!(report.rejections.len(), 1);
    assert!(report.words[0].confidence < 0.5);
    assert!(report.words[1].confidence >= 0.5);
    let bytes = serde_json::to_vec(&report).unwrap();
    let restored: CompleteAlignmentEvaluation = serde_json::from_slice(&bytes).unwrap();
    restored.validate().unwrap();
    assert_eq!(restored.binding, report.binding);
    assert_eq!(restored.words, report.words);
    assert_eq!(restored.rejections, report.rejections);
    assert_eq!(restored.sections.len(), report.sections.len());
    for (restored, original) in restored.sections.iter().zip(&report.sections) {
        assert_eq!(
            (
                restored.word_start,
                restored.word_end,
                restored.frame_start,
                restored.frame_end
            ),
            (
                original.word_start,
                original.word_end,
                original.frame_start,
                original.frame_end
            )
        );
        assert!(
            (restored.path_log_probability - original.path_log_probability).abs()
                <= f64::EPSILON * original.path_log_probability.abs().max(1.0)
        );
    }
    let json = serde_json::to_value(report).unwrap();
    for absent in [
        "subtitle",
        "accepted",
        "production_accepted",
        "human_reviewed",
        "human_listening_performed",
    ] {
        assert!(json.get(absent).is_none());
    }
}
#[test]
fn every_low_word_requires_one_exact_rejection_in_original_order() {
    let source = report();
    for edit in [
        |report: &mut CompleteAlignmentEvaluation| {
            report.rejections.clear();
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.rejections.push(report.rejections[0].clone());
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.rejections[0].word_index = 1;
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.rejections[0].confidence = Some(0.3);
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.rejections[0].stage = "assemble_subtitle".into();
        },
    ] {
        let mut invalid = source.clone();
        edit(&mut invalid);
        assert_eq!(
            invalid.validate().unwrap_err(),
            EvaluationError::RejectionMismatch
        );
    }
    let mut threshold = source;
    threshold.words[0].confidence = 0.5;
    threshold.rejections.clear();
    threshold.validate().unwrap();
}
#[test]
fn nonfinite_out_of_range_or_nonpositive_word_evidence_is_not_a_valid_candidate() {
    let source = report();
    for edit in [
        |report: &mut CompleteAlignmentEvaluation| {
            report.words[1].confidence = f64::NAN;
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.words[1].confidence = -0.1;
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.words[1].confidence = 1.1;
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.words[1].end_frame = report.words[1].start_frame;
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.words[1].start_ms += 1;
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.words[1].end_frame = 6;
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.sections[0].path_log_probability = f64::INFINITY;
        },
    ] {
        let mut invalid = source.clone();
        edit(&mut invalid);
        assert_eq!(
            invalid.validate().unwrap_err(),
            EvaluationError::InvalidEvidence
        );
    }
}
#[test]
fn missing_reordered_or_changed_original_words_are_not_complete_evidence() {
    let source = report();
    for edit in [
        |report: &mut CompleteAlignmentEvaluation| {
            report.words.pop();
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.words.swap(0, 1);
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.words[1].sentence_index = 1;
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.words[1].original = "C".into();
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.words[1].normalized = "C".into();
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.sections[0].frame_end = 4;
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.sections[0].word_start = 1;
        },
    ] {
        let mut invalid = source.clone();
        edit(&mut invalid);
        assert_eq!(
            invalid.validate().unwrap_err(),
            EvaluationError::TargetCoverageMismatch
        );
    }
}
#[test]
fn version_policy_source_text_and_pcm_geometry_are_bound() {
    let source = report();
    for edit in [
        |report: &mut CompleteAlignmentEvaluation| {
            report.historical_min_word_confidence = 0.3;
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.binding.sentences[0].push(' ');
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.binding.pcm.emission_frames += 1;
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.binding.pcm.output_samples_16k += 1;
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.binding.pcm.sample_rate_hz = 0;
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.binding.model_sha256 = "wrong".into();
        },
        |report: &mut CompleteAlignmentEvaluation| {
            report.binding.language = "zh".into();
        },
    ] {
        let mut invalid = source.clone();
        edit(&mut invalid);
        assert_eq!(
            invalid.validate().unwrap_err(),
            EvaluationError::InvalidBinding
        );
    }
    let mut unsupported = source.clone();
    unsupported.schema_version = 2;
    assert_eq!(
        unsupported.validate().unwrap_err(),
        EvaluationError::UnsupportedVersion
    );
    let mut unknown = serde_json::to_value(source).unwrap();
    unknown["human_reviewed"] = serde_json::json!(true);
    assert!(serde_json::from_value::<CompleteAlignmentEvaluation>(unknown).is_err());
}

#[test]
fn sentence_review_keeps_exact_original_and_never_accepts_low_word_evidence() {
    let report = report();
    let before = serde_json::to_vec(&report).unwrap();
    let review = report.sentence_review().unwrap();
    assert_eq!(review.recipe, "sentence-timing-review-v1");
    assert_eq!(review.word_count, 2);
    assert_eq!(review.low_word_count, 1);
    assert_eq!(review.sentences.len(), 1);
    let candidate = &review.sentences[0];
    assert_eq!(candidate.text, " A, B!");
    assert_eq!(candidate.start_ms, report.words[0].start_ms);
    assert_eq!(candidate.end_ms, report.words[1].end_ms);
    assert_eq!(candidate.low_word_indices, vec![0]);
    assert!(candidate
        .issues
        .contains(&linewise_core::sentence_timing_review::SentenceTimingIssue::LowStartAnchor));
    assert!(!candidate.eligible_for_listening_confirmation);
    assert!(!candidate.production_accepted);
    assert!(!candidate.human_listening_performed);
    assert_eq!(serde_json::to_vec(&report).unwrap(), before);
}

#[test]
fn paragraph_report_reuses_exact_words_when_local_rule_finds_multiple_sentences() {
    let mut report = report();
    report.binding.sentences = vec![" A! B!".into()];
    report.binding.sentences_sha256 = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&report.binding.sentences).unwrap())
    );
    report.validate().unwrap();
    let before = serde_json::to_vec(&report).unwrap();
    let review = report.sentence_review().unwrap();
    assert_eq!(review.sentences.len(), 2);
    assert_eq!(
        review
            .sentences
            .iter()
            .map(|s| s.text.as_str())
            .collect::<String>(),
        " A! B!"
    );
    assert_eq!(
        (review.sentences[0].word_start, review.sentences[0].word_end),
        (0, 1)
    );
    assert_eq!(
        (review.sentences[1].word_start, review.sentences[1].word_end),
        (1, 2)
    );
    assert_eq!(review.sentences[1].start_ms, report.words[1].start_ms);
    assert_eq!(review.sentences[1].end_ms, report.words[1].end_ms);
    assert!(review.sentences[1]
        .issues
        .contains(&linewise_core::sentence_timing_review::SentenceTimingIssue::LowPreviousAnchor));
    assert!(!review.sentences[1].eligible_for_listening_confirmation);
    assert_eq!(serde_json::to_vec(&report).unwrap(), before);
}

#[test]
fn sentence_review_does_not_repair_corrupt_or_incomplete_original_evidence() {
    let mut changed = report();
    changed.words[0].original = "Elsewhere".into();
    assert!(changed.sentence_review().is_err());
    let mut missing = report();
    missing.words.pop();
    assert!(missing.sentence_review().is_err());
    let mut nonfinite = report();
    nonfinite.words[1].confidence = f64::NAN;
    assert!(nonfinite.sentence_review().is_err());
    let mut wrong_hash = report();
    wrong_hash.binding.sentences_sha256 = "0".repeat(64);
    assert!(wrong_hash.sentence_review().is_err());
}

#[test]
fn unpunctuated_tail_stays_in_preview_with_exact_saved_timing() {
    let mut report = report();
    report.binding.sentences = vec![" A B".into()];
    report.binding.sentences_sha256 = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&report.binding.sentences).unwrap())
    );
    report.validate().unwrap();
    let review = report.sentence_review().unwrap();
    assert_eq!(review.sentences[0].text, " A B");
    assert!(review.sentences[0]
        .issues
        .contains(&linewise_core::sentence_timing_review::SentenceTimingIssue::UnpunctuatedTail));
    assert!(!review.sentences[0].eligible_for_listening_confirmation);
    assert_eq!(review.sentences[0].start_ms, report.words[0].start_ms);
    assert_eq!(review.sentences[0].end_ms, report.words[1].end_ms);
}

fn observation_for(
    report: &CompleteAlignmentEvaluation,
) -> linewise_media::vad_observation::SileroObservation {
    use linewise_media::vad_observation::*;
    let samples = report.binding.pcm.output_samples_16k;
    SileroObservation {
        schema_version: 1,
        recipe: OBSERVATION_RECIPE.into(),
        inference_recipe: VAD_RECIPE.into(),
        model_sha256: "1".repeat(64),
        runtime_sha256: report.binding.runtime_sha256.clone(),
        resampler_recipe: report.binding.resampler_recipe.clone(),
        pcm: report.binding.pcm.clone(),
        frames: (0..samples)
            .step_by(512)
            .map(|start| VadSampleFrame {
                start_sample: start,
                end_sample: (start + 512).min(samples),
                speech_probability: if start == 0 { 0.1 } else { 0.9 },
            })
            .collect(),
    }
}

#[test]
fn shared_sentence_inputs_keep_the_exact_v1_projection_and_source_bytes() {
    let mut report = report();
    report.binding.sentences = vec![" A! B!".into()];
    report.binding.sentences_sha256 = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&report.binding.sentences).unwrap())
    );
    let before = serde_json::to_vec(&report).unwrap();
    let inputs = report.sentence_timing_inputs().unwrap();
    let old = linewise_core::sentence_timing_review::evaluate(
        &inputs.sentences,
        &inputs.words,
        inputs.duration_ms,
    )
    .unwrap();
    assert_eq!(
        serde_json::to_vec(&old).unwrap(),
        serde_json::to_vec(&report.sentence_review().unwrap()).unwrap()
    );
    assert_eq!(
        inputs
            .sentences
            .iter()
            .map(|sentence| sentence.text.as_str())
            .collect::<String>(),
        " A! B!"
    );
    assert_eq!(inputs.words.len(), 2);
    assert_eq!(inputs.words[0].confidence, report.words[0].confidence);
    assert_eq!(serde_json::to_vec(&report).unwrap(), before);
}

#[test]
fn v2_plans_from_complete_low_score_evidence_without_a_strict_subtitle() {
    use linewise_core::sentence_boundary_v2::{BoundaryBasisV2, BoundaryKindV2};
    let report = report();
    assert!(report.rejections[0].confidence.unwrap() < 0.5);
    assert!(!report.sentence_review().unwrap().sentences[0].eligible_for_listening_confirmation);
    let observation = observation_for(&report);
    let before = serde_json::to_vec(&report).unwrap();
    let observed_before = serde_json::to_vec(&observation).unwrap();
    let plan = report
        .sentence_boundaries_v2(&observation, &[], Default::default())
        .unwrap();
    assert_eq!(plan.units.len(), 1);
    assert_eq!(plan.units[0].kind, BoundaryKindV2::Acoustic);
    assert_eq!(
        plan.units[0].start_basis,
        Some(BoundaryBasisV2::ObservedQuiet)
    );
    assert_eq!(plan.units[0].low_word_indices, vec![0]);
    assert!(plan.units[0].playback.is_some());
    assert!(!plan.units[0].word_timing_verified);
    assert_eq!(
        plan.units[0].ctc_evidence.start_ms,
        report.words[0].start_ms
    );
    assert_eq!(serde_json::to_vec(&report).unwrap(), before);
    assert_eq!(serde_json::to_vec(&observation).unwrap(), observed_before);
}

#[test]
fn v2_keeps_an_unresolved_weak_outer_edge_in_the_plan_without_a_course_claim() {
    use linewise_core::sentence_boundary_v2::BoundaryKindV2;
    let mut report = report();
    // With source-edge retention, a strong other end is independently usable.
    // This case has no reliable word or quiet edge anywhere in the local unit.
    report.words[1].confidence = 0.1;
    let word = &report.words[1];
    let mut rejection = report.rejections[0].clone();
    rejection.word_index = word.word_index;
    rejection.sentence_index = word.sentence_index;
    rejection.start_frame = word.start_frame;
    rejection.end_frame = word.end_frame;
    rejection.start_ms = word.start_ms;
    rejection.end_ms = word.end_ms;
    rejection.confidence = Some(word.confidence);
    report.rejections.push(rejection);
    report.validate().unwrap();
    let mut observation = observation_for(&report);
    for frame in &mut observation.frames {
        frame.speech_probability = 0.9;
    }
    let plan = report
        .sentence_boundaries_v2(&observation, &[], Default::default())
        .unwrap();
    assert_eq!(plan.units[0].kind, BoundaryKindV2::Unresolved);
    assert!(plan.units[0].playback.is_none());
    assert_eq!(plan.units[0].low_word_indices, vec![0, 1]);
    assert!(!plan.units[0].word_timing_verified);
}

#[test]
fn v2_rejects_unbound_vad_or_corrupt_ctc_instead_of_repairing_evidence() {
    let report = report();
    let mut observation = observation_for(&report);
    observation.pcm.sha256 = "2".repeat(64);
    assert_eq!(
        report
            .sentence_boundaries_v2(&observation, &[], Default::default())
            .unwrap_err(),
        EvaluationError::InvalidAcousticEvidence
    );
    observation = observation_for(&report);
    observation.frames[1].start_sample += 1;
    assert_eq!(
        report
            .sentence_boundaries_v2(&observation, &[], Default::default())
            .unwrap_err(),
        EvaluationError::InvalidAcousticEvidence
    );
    observation = observation_for(&report);
    let mut changed = report.clone();
    changed.words[0].original = "Other".into();
    assert_eq!(
        changed
            .sentence_boundaries_v2(&observation, &[], Default::default())
            .unwrap_err(),
        EvaluationError::TargetCoverageMismatch
    );
}

#[test]
fn semantic_projection_preserves_the_exact_supplied_unit_and_old_projection() {
    let mut value = report();
    value.binding.sentences = vec![" A! B!".into()];
    value.binding.sentences_sha256 = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&value.binding.sentences).unwrap())
    );
    let original = serde_json::to_vec(&value).unwrap();
    assert_eq!(value.sentence_timing_inputs().unwrap().sentences.len(), 2);
    let inputs = value
        .sentence_timing_inputs_with_mode(SentenceTimingMode::SuppliedSemanticUnitsV5)
        .unwrap();
    assert_eq!(inputs.sentences.len(), 1);
    assert_eq!(inputs.sentences[0].text, " A! B!");
    assert_eq!(
        (
            inputs.sentences[0].source_start,
            inputs.sentences[0].source_end
        ),
        (0, 6)
    );
    assert_eq!(
        (inputs.sentences[0].word_start, inputs.sentences[0].word_end),
        (0, 2)
    );
    assert_eq!(inputs.words.len(), 2);
    assert!(inputs.words[0].confidence < 0.5);
    assert_eq!(serde_json::to_vec(&value).unwrap(), original);
}

#[test]
fn semantic_projection_does_not_bypass_saved_word_binding_checks() {
    let mut value = report();
    value.words[0].original = "invented".into();
    assert!(value
        .sentence_timing_inputs_with_mode(SentenceTimingMode::SuppliedSemanticUnitsV5)
        .is_err());
}
