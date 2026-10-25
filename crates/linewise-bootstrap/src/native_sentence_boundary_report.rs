//! V2 originals are independent from strict subtitle acceptance and V1 review.
//! Only the native driver may persist them; decoding verifies that exact saved
//! artifact before returning the narrow App sentence-boundary DTO.
use linewise_app::text_import::{LocalAlignmentRequest, SentenceAlignmentV2Response};
use linewise_core::{
    cachekey::content_hash,
    native_stage::{
        NativeAlignmentBinding, NativeAlignmentEvaluation, NativeStageKey, NativeStageOperation,
        NativeStageRecord, NativeStageRequest, NativeStageState,
    },
    sentence_boundary_v2::{SentenceBoundaryPlanV2, SentenceBoundaryPolicyV2},
};
use linewise_media::{
    ctc_evaluation::CompleteAlignmentEvaluation, vad_observation::SileroObservation,
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

const FORMAT: &str = "linewise-native-sentence-boundary-artifact-v2";
const REPORT_RECIPE: &str = "linewise-native-complete-ctc-silero-sentence-report-v2";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    format: String,
    key: NativeStageKey,
    request: NativeStageRequest,
    runtime_recipe_sha256: String,
    strict_response: Box<RawValue>,
    report_sha256: String,
    report: Box<RawValue>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    recipe: String,
    policy: SentenceBoundaryPolicyV2,
    complete_ctc_sha256: Option<String>,
    complete_ctc: Option<Box<RawValue>>,
    observation: Option<SileroObservation>,
    #[serde(default)]
    observation_failure: Option<ObservationFailure>,
    plan: Option<SentenceBoundaryPlanV2>,
    failure: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ObservationFailure {
    Unavailable(String),
    Cancelled,
    Fatal(String),
}

pub(crate) fn optional_observation_failure(code: &str) -> bool {
    matches!(
        code,
        "silero_onnx_runtime_failed"
            | "silero_runtime_io_mismatch"
            | "silero_probability_invalid"
            | "silero_state_invalid"
            | "silero_audio_duration_unsupported"
    )
}

fn plan(
    complete: &CompleteAlignmentEvaluation,
    observation: Option<&SileroObservation>,
    policy: SentenceBoundaryPolicyV2,
) -> Result<SentenceBoundaryPlanV2, String> {
    if let Some(observation) = observation {
        return complete
            .sentence_boundaries_v2(observation, &[], policy)
            .map_err(|error| error.code().to_owned());
    }
    // No observation means no quiet or coverage evidence. The same Core
    // planner may retain reliable CTC/source bounds and marks missing VAD.
    let inputs = complete
        .sentence_timing_inputs()
        .map_err(|error| error.code().to_owned())?;
    linewise_core::sentence_boundary_v2::plan(
        &inputs.sentences,
        &inputs.words,
        &[],
        &[],
        inputs.duration_ms,
        policy,
    )
    .map_err(str::to_owned)
}

fn policy(request: &NativeStageRequest) -> Result<SentenceBoundaryPolicyV2, String> {
    if request.validate().is_err() {
        return Err("sentence_boundary_v2_invalid_native_request".into());
    }
    match &request.operation {
        NativeStageOperation::Align {
            evaluation: Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { policy }),
            ..
        } => Ok(*policy),
        _ => Err("sentence_boundary_v2_policy_missing".into()),
    }
}

/// Assemble exact evidence once, before publication. A failed strict response
/// never gates observation or planning. Completed originals are not truncated
/// or rewritten to fit the driver's pre-existing raw size limit.
pub(crate) fn encode(
    permit: &NativeStageRecord,
    runtime_recipe_sha256: String,
    strict: Vec<u8>,
    complete: Option<CompleteAlignmentEvaluation>,
    observation: Option<SileroObservation>,
    mut failure: Option<String>,
    observation_failure: Option<ObservationFailure>,
) -> Result<Vec<u8>, String> {
    let policy = policy(&permit.request)?;
    let complete_ctc = complete
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| "sentence_boundary_v2_ctc_encoding_failed")?
        .map(RawValue::from_string)
        .transpose()
        .map_err(|_| "sentence_boundary_v2_ctc_encoding_failed")?;
    let optional_failure = matches!(&observation_failure,
        Some(ObservationFailure::Unavailable(code)) if optional_observation_failure(code));
    let plan = match &complete {
        Some(complete) if failure.is_none() && (observation.is_some() || optional_failure) => {
            match plan(complete, observation.as_ref(), policy) {
                Ok(plan) => Some(plan),
                Err(error) => {
                    failure = Some(error);
                    None
                }
            }
        }
        _ if observation_failure.is_none() => {
            failure.get_or_insert_with(|| "sentence_boundary_v2_evidence_unavailable".into());
            None
        }
        _ => None,
    };
    let report = Report {
        recipe: REPORT_RECIPE.into(),
        policy,
        complete_ctc_sha256: complete_ctc
            .as_ref()
            .map(|raw| content_hash(raw.get().as_bytes())),
        complete_ctc,
        observation,
        observation_failure,
        plan,
        failure,
    };
    let report = RawValue::from_string(
        serde_json::to_string(&report)
            .map_err(|_| "sentence_boundary_v2_report_encoding_failed")?,
    )
    .map_err(|_| "sentence_boundary_v2_report_encoding_failed")?;
    serde_json::to_vec(&Envelope {
        format: FORMAT.into(),
        key: permit.key.clone(),
        request: permit.request.clone(),
        runtime_recipe_sha256,
        strict_response: serde_json::from_slice(&strict)
            .map_err(|_| "sentence_boundary_v2_strict_original_invalid")?,
        report_sha256: content_hash(report.get().as_bytes()),
        report,
    })
    .map_err(|_| "sentence_boundary_v2_artifact_encoding_failed".into())
}

/// The caller must obtain record and raw from the same stopped NativeStageRepo
/// entry, not from a current output file. No model/runtime/PCM is opened here.
pub(crate) fn decode_saved(
    raw: &[u8],
    input: &LocalAlignmentRequest,
    binding: &NativeAlignmentBinding,
    record: &NativeStageRecord,
) -> Result<Vec<u8>, String> {
    let envelope: Envelope =
        serde_json::from_slice(raw).map_err(|_| "sentence_boundary_v2_artifact_invalid")?;
    let artifact = record
        .artifact
        .as_ref()
        .ok_or("sentence_boundary_v2_saved_artifact_missing")?;
    if envelope.format != FORMAT
        || record.state != NativeStageState::Stopped
        || !envelope.key.validate()
        || envelope.key != record.key
        || envelope.request != record.request
        || envelope.key.stage_id != envelope.request.stage_id
        || envelope.key.request_hash != envelope.request.request_hash
        || !artifact.file.validate()
        || artifact.file.path != record.output_path
        || content_hash(raw) != artifact.file.sha256
        || raw.len() as u64 != artifact.file.byte_len
        || !binding.validate()
        || envelope.runtime_recipe_sha256 != binding.recipe_hash
    {
        return Err("sentence_boundary_v2_saved_identity_changed".into());
    }
    let policy = policy(&envelope.request)?;
    let NativeStageOperation::Align {
        pcm,
        model,
        acoustic,
        evaluation,
        sentences,
        language,
    } = &envelope.request.operation
    else {
        unreachable!()
    };
    let semantic = input.semantic_window.as_ref();
    let source_matches = if semantic.is_some() {
        input.operation == "align_semantic_window_v5"
    } else {
        input.operation == "align_text"
            && input.audio_path == pcm.path
            && input.source_hash == pcm.sha256
    };
    if !source_matches
        || input.sentences != *sentences
        || input.language != *language
        || binding.model != *model
        || binding.acoustic != *acoustic
        || binding.evaluation != *evaluation
        || content_hash(envelope.report.get().as_bytes()) != envelope.report_sha256
    {
        return Err("sentence_boundary_v2_input_changed".into());
    }
    let report: Report = serde_json::from_str(envelope.report.get())
        .map_err(|_| "sentence_boundary_v2_report_invalid")?;
    if report.recipe != REPORT_RECIPE || report.policy != policy {
        return Err("sentence_boundary_v2_report_policy_changed".into());
    }
    let complete: Option<CompleteAlignmentEvaluation> = match &report.complete_ctc {
        Some(original) => {
            if report.complete_ctc_sha256.as_deref()
                != Some(content_hash(original.get().as_bytes()).as_str())
            {
                return Err("sentence_boundary_v2_ctc_original_changed".into());
            }
            let complete: CompleteAlignmentEvaluation = serde_json::from_str(original.get())
                .map_err(|_| "sentence_boundary_v2_ctc_invalid")?;
            complete.validate().map_err(|error| error.to_string())?;
            if complete.binding.pcm.sha256 != pcm.sha256
                || complete.binding.pcm.bytes != pcm.byte_len
                || complete.binding.model_sha256 != model.sha256
                || complete.binding.sentences != *sentences
                || complete.binding.language != *language
            {
                return Err("sentence_boundary_v2_ctc_binding_changed".into());
            }
            Some(complete)
        }
        None => {
            if report.complete_ctc_sha256.is_some() {
                return Err("sentence_boundary_v2_ctc_original_missing".into());
            }
            None
        }
    };
    if let Some(observation) = &report.observation {
        observation.validate().map_err(str::to_owned)?;
        let complete = complete
            .as_ref()
            .ok_or("sentence_boundary_v2_ctc_missing")?;
        let acoustic = acoustic
            .as_ref()
            .ok_or("sentence_boundary_v2_vad_missing")?;
        if observation.pcm != complete.binding.pcm
            || observation.model_sha256 != acoustic.model.sha256
            || observation.runtime_sha256 != complete.binding.runtime_sha256
        {
            return Err("sentence_boundary_v2_observation_binding_changed".into());
        }
    }
    if let Some(observation_failure) = &report.observation_failure {
        if report.observation.is_some() || complete.is_none() {
            return Err("sentence_boundary_v2_observation_failure_changed".into());
        }
        match observation_failure {
            ObservationFailure::Unavailable(code) if optional_observation_failure(code) => (),
            ObservationFailure::Cancelled if report.plan.is_none() => {
                return serde_json::to_vec(&serde_json::json!({
                    "status":"failed", "subtitle":null,
                    "reason":"sentence_boundary_v2_observation_cancelled",
                }))
                .map_err(|_| "sentence_boundary_v2_failure_encoding_failed".into());
            }
            ObservationFailure::Fatal(code) if !code.is_empty() && report.plan.is_none() => {
                return Err(format!("sentence_boundary_v2_saved_fatal:{code}"));
            }
            _ => return Err("sentence_boundary_v2_observation_failure_changed".into()),
        }
    }
    if let Some(reason) = &report.failure {
        if semantic.is_some()
            && matches!(
                reason.as_str(),
                "ctc_onnx_model_hash_mismatch"
                    | "ctc_onnx_model_changed_during_open"
                    | "ctc_onnx_recipe_hash_mismatch"
                    | "ctc_onnx_evaluation_pcm_changed"
                    | "ctc_onnx_io_failed"
                    | "ctc_onnx_frame_coverage_mismatch"
                    | "ctc_onnx_second_pass_coverage_mismatch"
            )
        {
            return Err("semantic_alignment_native_input_integrity_failed".into());
        }
        if reason.is_empty() || report.plan.is_some() {
            return Err("sentence_boundary_v2_failure_changed".into());
        }
        return serde_json::to_vec(&serde_json::json!({
            "status":"failed","subtitle":null,"reason":reason,
        }))
        .map_err(|_| "sentence_boundary_v2_failure_encoding_failed".into());
    }
    let complete = complete.ok_or("sentence_boundary_v2_complete_evidence_missing")?;
    if report.observation.is_none()
        && !matches!(
            report.observation_failure,
            Some(ObservationFailure::Unavailable(_))
        )
    {
        return Err("sentence_boundary_v2_observation_missing".into());
    }
    let plan = plan(&complete, report.observation.as_ref(), policy)?;
    if report.plan.as_ref() != Some(&plan) {
        return Err("sentence_boundary_v2_saved_plan_changed".into());
    }
    let inputs = complete
        .sentence_timing_inputs()
        .map_err(|error| error.to_string())?;
    if let Some(scope) = semantic {
        use linewise_app::text_import::{
            SemanticAlignmentWindowResponse, SemanticAlignmentWord, TextAlignmentStatus,
        };
        if complete.binding.pcm.frames != scope.end_frame - scope.start_frame
            || complete.binding.pcm.sample_rate_hz != scope.sample_rate_hz
        {
            return Err("semantic_alignment_pcm_scope_changed".into());
        }
        let inputs = complete
            .sentence_timing_inputs_with_mode(
                linewise_media::ctc_evaluation::SentenceTimingMode::SuppliedSemanticUnitsV5,
            )
            .map_err(|error| error.to_string())?;
        let frames = report
            .observation
            .as_ref()
            .map(|observation| observation.frames_v2(&complete.binding.pcm))
            .transpose()
            .map_err(str::to_owned)?
            .unwrap_or_default();
        let semantic_plan = linewise_core::sentence_boundary_v2::plan(
            &inputs.sentences,
            &inputs.words,
            &frames,
            &[],
            inputs.duration_ms,
            policy,
        )
        .map_err(str::to_owned)?;
        return serde_json::to_vec(&SemanticAlignmentWindowResponse {
            status: TextAlignmentStatus::Aligned,
            reason: None,
            semantic_window: scope.clone(),
            sentences: input.sentences.clone(),
            duration_ms: inputs.duration_ms,
            source_offset_ms: linewise_media::ctc_evaluation::duration_ms(
                scope.start_frame,
                scope.sample_rate_hz,
            ),
            pcm_sha256: input.source_hash.clone(),
            window_pcm_sha256: Some(complete.binding.pcm.sha256.clone()),
            report_sha256: Some(envelope.report_sha256),
            plan: Some(semantic_plan),
            words: complete
                .words
                .iter()
                .map(|word| SemanticAlignmentWord {
                    word_index: word.word_index,
                    sentence_index: word.sentence_index,
                    original: word.original.clone(),
                    start_ms: word.start_ms,
                    end_ms: word.end_ms,
                    confidence: word.confidence,
                })
                .collect(),
        })
        .map_err(|_| "semantic_alignment_response_encoding_failed".into());
    }
    serde_json::to_vec(&SentenceAlignmentV2Response {
        recipe: linewise_app::text_import::OFFLINE_TEXT_BOUNDARIES_RECIPE.into(),
        report_sha256: envelope.report_sha256,
        pcm_sha256: complete.binding.pcm.sha256,
        sentences_sha256: complete.binding.sentences_sha256,
        language: complete.binding.language,
        sentences: complete.binding.sentences,
        duration_ms: inputs.duration_ms,
        plan,
    })
    .map_err(|_| "sentence_boundary_v2_app_response_encoding_failed".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use linewise_core::{
        native_stage::{NativeAcousticConfig, NativeFileRef, NativeStageArtifact},
        processing_queue::WorkerLease,
    };
    use linewise_media::{ctc, ctc_evaluation::COMPLETE_EVIDENCE_RECIPE_V1, vad_observation};

    const STRICT_FAILED: &[u8] =
        br#"{"status":"failed","subtitle":null,"reason":"ctc_evidence_below_threshold"}"#;

    fn fixture() -> (
        NativeStageRecord,
        LocalAlignmentRequest,
        NativeAlignmentBinding,
    ) {
        let file = |name: &str, byte_len| NativeFileRef {
            path: format!("unused/{name}"),
            sha256: content_hash(name.as_bytes()),
            byte_len,
        };
        let pcm = file("source.wav", 32_044);
        let model = file("ctc.onnx", 10);
        let acoustic = NativeAcousticConfig {
            model: file("silero.onnx", 10),
            policy: Default::default(),
        };
        let evaluation = NativeAlignmentEvaluation::SentenceBoundariesV2 {
            policy: SentenceBoundaryPolicyV2::default(),
        };
        let input = LocalAlignmentRequest {
            semantic_window: None,
            operation: "align_text".into(),
            audio_path: pcm.path.clone(),
            source_hash: pcm.sha256.clone(),
            sentences: vec!["Hello weak world.".into()],
            language: "en".into(),
        };
        let request = NativeStageRequest::new(
            content_hash(b"align-v2"),
            NativeStageOperation::Align {
                pcm,
                model: model.clone(),
                acoustic: Some(acoustic.clone()),
                evaluation: Some(evaluation),
                sentences: input.sentences.clone(),
                language: input.language.clone(),
            },
        )
        .unwrap();
        let key = NativeStageKey {
            request_id: "019a0000-0000-7000-8000-000000009300".into(),
            worker: WorkerLease {
                owner_id: "controlled-v2-report".into(),
                term: 1,
            },
            generation: 1,
            stage_id: request.stage_id.clone(),
            attempt: 1,
            request_hash: request.request_hash.clone(),
            broker_session: "controlled-report".into(),
        };
        (
            NativeStageRecord {
                key,
                request,
                output_path: "unused/original.json".into(),
                state: NativeStageState::Running,
                revision: 1,
                cancel_requested: false,
                artifact: None,
                stop: None,
            },
            input,
            NativeAlignmentBinding {
                model,
                recipe_hash: content_hash(b"runtime-recipe"),
                acoustic: Some(acoustic),
                evaluation: Some(evaluation),
            },
        )
    }

    fn complete(record: &NativeStageRecord) -> CompleteAlignmentEvaluation {
        let NativeStageOperation::Align {
            pcm,
            model,
            sentences,
            ..
        } = &record.request.operation
        else {
            unreachable!()
        };
        let ranges = [(0u64, 12u64, 0.9), (13, 24, 0.25), (25, 48, 0.9)];
        let words: Vec<_> = ["Hello", "weak", "world"]
            .iter()
            .zip(&ranges)
            .enumerate()
            .map(|(index, (word, (start, end, confidence)))| {
                serde_json::json!({
                    "word_index":index,"sentence_index":0,"original":word,
                    "normalized":word.to_uppercase(),"start_frame":start,"end_frame":end,
                    "start_ms":2+start*20,"end_ms":2+end*20,"confidence":confidence,
                })
            })
            .collect();
        let report: CompleteAlignmentEvaluation = serde_json::from_value(serde_json::json!({
            "schema_version":1,"recipe":COMPLETE_EVIDENCE_RECIPE_V1,"historical_min_word_confidence":0.5,
            "binding":{"language":"en","pcm":{"sha256":pcm.sha256,"bytes":pcm.byte_len,
                "sample_rate_hz":16000,"channels":1,"frames":16000,"output_samples_16k":16000,
                "emission_frames":49},"sentences":sentences,
                "sentences_sha256":content_hash(&serde_json::to_vec(sentences).unwrap()),
                "model_sha256":model.sha256,"model_recipe_sha256":content_hash(b"ctc recipe"),
                "runtime_sha256":content_hash(b"runtime"),"alignment_identity":content_hash(b"alignment"),
                "decoder_identity":format!("linewise-ctc-viterbi-f64-stay-advance-skip-v1:{}",content_hash(b"decoder")),
                "resampler_recipe":linewise_media::ctc_pcm::RESAMPLER_RECIPE_ID},
            "sections":[{"word_start":0,"word_end":3,"frame_start":0,"frame_end":49,
                "path_log_probability":-20.0}],"words":words,
            "rejections":[{"stage":"align_section","predicate":"below_minimum_confidence",
                "word_index":1,"sentence_index":0,"section_frame_start":0,"section_frame_end":49,
                "start_frame":13,"end_frame":24,"start_ms":262,"end_ms":482,
                "confidence":0.25,"minimum_confidence":ctc::MIN_WORD_CONFIDENCE}],
        })).unwrap();
        report.validate().unwrap();
        report
    }

    fn observation(
        record: &NativeStageRecord,
        complete: &CompleteAlignmentEvaluation,
    ) -> SileroObservation {
        let NativeStageOperation::Align {
            acoustic: Some(acoustic),
            ..
        } = &record.request.operation
        else {
            unreachable!()
        };
        let report = SileroObservation {
            schema_version: 1,
            recipe: vad_observation::OBSERVATION_RECIPE.into(),
            inference_recipe: vad_observation::VAD_RECIPE.into(),
            model_sha256: acoustic.model.sha256.clone(),
            runtime_sha256: complete.binding.runtime_sha256.clone(),
            resampler_recipe: complete.binding.resampler_recipe.clone(),
            pcm: complete.binding.pcm.clone(),
            frames: (0..16_000u64)
                .step_by(512)
                .map(|start| vad_observation::VadSampleFrame {
                    start_sample: start,
                    end_sample: (start + 512).min(16_000),
                    speech_probability: 1.0,
                })
                .collect(),
        };
        report.validate().unwrap();
        report
    }

    fn stopped(mut record: NativeStageRecord, raw: &[u8]) -> NativeStageRecord {
        record.state = NativeStageState::Stopped;
        record.artifact = Some(NativeStageArtifact {
            file: NativeFileRef {
                path: record.output_path.clone(),
                sha256: content_hash(raw),
                byte_len: raw.len() as u64,
            },
        });
        record
    }

    #[test]
    fn failed_strict_does_not_gate_complete_observation_or_sentence_plan() {
        let (record, input, binding) = fixture();
        let complete = complete(&record);
        let observation = observation(&record, &complete);
        let original_ctc = serde_json::to_vec(&complete).unwrap();
        let raw = encode(
            &record,
            binding.recipe_hash.clone(),
            STRICT_FAILED.to_vec(),
            Some(complete),
            Some(observation),
            None,
            None,
        )
        .unwrap();
        let envelope: Envelope = serde_json::from_slice(&raw).unwrap();
        let report: Report = serde_json::from_str(envelope.report.get()).unwrap();
        assert_eq!(report.complete_ctc.unwrap().get().as_bytes(), original_ctc);
        assert_eq!(
            report.complete_ctc_sha256,
            Some(content_hash(&original_ctc))
        );
        assert!(report.observation.is_some());
        assert!(report.failure.is_none());
        assert_eq!(envelope.strict_response.get().as_bytes(), STRICT_FAILED);
        let decoded = decode_saved(&raw, &input, &binding, &stopped(record, &raw)).unwrap();
        let decoded: SentenceAlignmentV2Response = serde_json::from_slice(&decoded).unwrap();
        assert_eq!(decoded.report_sha256, envelope.report_sha256);
        assert_eq!(decoded.plan.word_count, 3);
        assert!(decoded
            .plan
            .units
            .iter()
            .all(|unit| !unit.word_timing_verified));
    }

    #[test]
    fn known_saved_failure_remains_failure_without_a_fabricated_plan() {
        let (record, input, binding) = fixture();
        let raw = encode(
            &record,
            binding.recipe_hash.clone(),
            STRICT_FAILED.to_vec(),
            None,
            None,
            Some("ctc_no_path".into()),
            None,
        )
        .unwrap();
        let decoded = decode_saved(&raw, &input, &binding, &stopped(record, &raw)).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&decoded).unwrap();
        assert_eq!(value["status"], "failed");
        assert_eq!(value["reason"], "ctc_no_path");
        assert!(value.get("plan").is_none());
    }

    #[test]
    fn observation_cancel_after_complete_ctc_retains_original_without_a_plan() {
        let (record, input, binding) = fixture();
        let complete = complete(&record);
        let original = serde_json::to_vec(&complete).unwrap();
        let raw = encode(
            &record,
            binding.recipe_hash.clone(),
            STRICT_FAILED.to_vec(),
            Some(complete),
            None,
            None,
            Some(ObservationFailure::Cancelled),
        )
        .unwrap();
        let envelope: Envelope = serde_json::from_slice(&raw).unwrap();
        let report: Report = serde_json::from_str(envelope.report.get()).unwrap();
        assert_eq!(report.complete_ctc.unwrap().get().as_bytes(), original);
        assert_eq!(envelope.strict_response.get().as_bytes(), STRICT_FAILED);
        assert!(report.observation.is_none());
        assert!(report.plan.is_none());
        let decoded = decode_saved(&raw, &input, &binding, &stopped(record, &raw)).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&decoded).unwrap();
        assert_eq!(value["status"], "failed");
        assert_eq!(
            value["reason"],
            "sentence_boundary_v2_observation_cancelled"
        );
    }

    #[test]
    fn unsaved_changed_artifact_or_input_cannot_be_decoded_as_a_v2_result() {
        let (record, mut input, binding) = fixture();
        let raw = encode(
            &record,
            binding.recipe_hash.clone(),
            STRICT_FAILED.to_vec(),
            None,
            None,
            Some("ctc_no_path".into()),
            None,
        )
        .unwrap();
        assert!(decode_saved(&raw, &input, &binding, &record).is_err());
        let saved = stopped(record, &raw);
        input.sentences[0].push('!');
        assert!(decode_saved(&raw, &input, &binding, &saved).is_err());
        input.sentences[0].pop();
        let mut changed = raw.clone();
        changed.push(b' ');
        assert!(decode_saved(&changed, &input, &binding, &saved).is_err());
    }

    #[test]
    fn policy_and_runtime_admission_are_not_inferred_from_current_configuration() {
        let (record, input, mut binding) = fixture();
        let raw = encode(
            &record,
            binding.recipe_hash.clone(),
            STRICT_FAILED.to_vec(),
            None,
            None,
            Some("ctc_no_path".into()),
            None,
        )
        .unwrap();
        let saved = stopped(record, &raw);
        binding.recipe_hash = content_hash(b"another runtime");
        assert!(decode_saved(&raw, &input, &binding, &saved).is_err());
        binding.recipe_hash = content_hash(b"runtime-recipe");
        binding.evaluation = Some(NativeAlignmentEvaluation::CompleteWordsV1);
        assert!(decode_saved(&raw, &input, &binding, &saved).is_err());
    }

    #[test]
    fn optional_vad_failure_uses_existing_ctc_plan_without_inventing_quiet() {
        let (record, input, binding) = fixture();
        let complete = complete(&record);
        let original = serde_json::to_vec(&complete).unwrap();
        let raw = encode(
            &record,
            binding.recipe_hash.clone(),
            STRICT_FAILED.to_vec(),
            Some(complete),
            None,
            None,
            Some(ObservationFailure::Unavailable(
                "silero_onnx_runtime_failed".into(),
            )),
        )
        .unwrap();
        let envelope: Envelope = serde_json::from_slice(&raw).unwrap();
        let report: Report = serde_json::from_str(envelope.report.get()).unwrap();
        assert_eq!(report.complete_ctc.unwrap().get().as_bytes(), original);
        assert!(report.observation.is_none());
        let decoded: SentenceAlignmentV2Response = serde_json::from_slice(
            &decode_saved(&raw, &input, &binding, &stopped(record, &raw)).unwrap(),
        )
        .unwrap();
        assert!(decoded
            .plan
            .units
            .iter()
            .any(|unit| unit.playback.is_some()));
        assert!(decoded
            .plan
            .units
            .iter()
            .all(|unit| !unit.word_timing_verified
                && unit.start_basis
                    != Some(linewise_core::sentence_boundary_v2::BoundaryBasisV2::ObservedQuiet)
                && unit.end_basis
                    != Some(linewise_core::sentence_boundary_v2::BoundaryBasisV2::ObservedQuiet)));
    }

    #[test]
    fn identity_and_unclassified_vad_faults_retain_ctc_but_never_become_success() {
        for code in [
            "silero_observation_pcm_mismatch",
            "silero_model_identity_changed",
            "ctc_onnx_io_failed",
            "ctc_onnx_runtime_failed",
        ] {
            assert!(!optional_observation_failure(code));
            let (record, input, binding) = fixture();
            let original = complete(&record);
            let raw = encode(
                &record,
                binding.recipe_hash.clone(),
                STRICT_FAILED.to_vec(),
                Some(original),
                None,
                None,
                Some(ObservationFailure::Fatal(code.into())),
            )
            .unwrap();
            let envelope: Envelope = serde_json::from_slice(&raw).unwrap();
            let report: Report = serde_json::from_str(envelope.report.get()).unwrap();
            assert!(report.complete_ctc.is_some());
            assert!(report.observation.is_none());
            assert!(report.plan.is_none());
            assert_eq!(
                decode_saved(&raw, &input, &binding, &stopped(record, &raw)).unwrap_err(),
                format!("sentence_boundary_v2_saved_fatal:{code}")
            );
        }
    }
}
