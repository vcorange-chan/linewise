//! Optional complete evidence travels in the same immutable native artifact.
//! Reading an existing report never constructs a provider or starts inference.
use linewise_app::text_import::LocalAlignmentRequest;
use linewise_core::{
    cachekey::content_hash,
    execution::valid_request_id,
    native_stage::{
        NativeAlignmentBinding, NativeAlignmentEvaluation, NativeFileRef, NativeStageKey,
        NativeStageOperation, NativeStageRecord, NativeStageRequest, NativeStageState,
    },
    ports::NativeStageRepo,
};
use linewise_media::ctc_evaluation::CompleteAlignmentEvaluation;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

const FORMAT: &str = "linewise-native-alignment-evaluation-v1";
const MAX_RAW_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    format: String,
    key: NativeStageKey,
    request: NativeStageRequest,
    strict_response: Box<RawValue>,
    complete_evaluation: Option<Box<RawValue>>,
    evaluation_failure: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct SavedAlignmentEvaluation {
    pub key: NativeStageKey,
    pub artifact: NativeFileRef,
    pub pcm: NativeFileRef,
    pub report_sha256: String,
    pub report: CompleteAlignmentEvaluation,
}

/// Projection of an immutable report. It is not a timing confirmation or course.
#[derive(Debug, Serialize)]
pub struct SavedAlignmentReview {
    pub request_id: String,
    pub status: &'static str,
    pub report_sha256: Option<String>,
    pub pcm_sha256: Option<String>,
    pub sentences_sha256: Option<String>,
    pub review: Option<linewise_core::sentence_timing_review::SentenceTimingReview>,
    pub confirmations: Vec<linewise_core::sentence_timing_confirmation::SentenceTimingConfirmation>,
}

/// All entrypoints read the same saved artifact; absence never starts inference.
pub fn saved_review(
    stages: &dyn NativeStageRepo,
    request_id: &str,
) -> Result<SavedAlignmentReview, String> {
    let saved = saved_evaluation(stages, request_id)?;
    match saved {
        None => Ok(SavedAlignmentReview {
            request_id: request_id.into(),
            status: "not_available",
            report_sha256: None,
            pcm_sha256: None,
            sentences_sha256: None,
            review: None,
            confirmations: Vec::new(),
        }),
        Some(saved) => {
            let review = saved
                .report
                .sentence_review()
                .map_err(|error| error.to_string())?;
            Ok(SavedAlignmentReview {
                request_id: request_id.into(),
                status: "available",
                report_sha256: Some(saved.report_sha256),
                pcm_sha256: Some(saved.report.binding.pcm.sha256),
                sentences_sha256: Some(saved.report.binding.sentences_sha256),
                review: Some(review),
                confirmations: Vec::new(),
            })
        }
    }
}

/// Called before publication, without accepting or parsing the business result.
/// Optional evidence exceeding the existing raw limit is explicitly omitted;
/// this cannot turn an otherwise usable strict response into a failed course.
pub(crate) fn encode(
    permit: &NativeStageRecord,
    strict: Vec<u8>,
    report: Option<CompleteAlignmentEvaluation>,
    failure: Option<String>,
) -> Result<Vec<u8>, serde_json::Error> {
    let mut envelope = Envelope {
        format: FORMAT.into(),
        key: permit.key.clone(),
        request: permit.request.clone(),
        strict_response: serde_json::from_slice(&strict)?,
        complete_evaluation: report
            .map(|report| serde_json::to_string(&report))
            .transpose()?
            .map(RawValue::from_string)
            .transpose()?,
        evaluation_failure: failure,
    };
    let mut raw = serde_json::to_vec(&envelope)?;
    if raw.len() > MAX_RAW_BYTES {
        envelope.complete_evaluation = None;
        envelope.evaluation_failure = Some("alignment_evaluation_report_too_large".into());
        raw = serde_json::to_vec(&envelope)?;
        if raw.len() > MAX_RAW_BYTES {
            // The existing driver still enforces the strict raw limit itself.
            // Never truncate or overwrite the completed strict response.
            return Ok(strict);
        }
    }
    Ok(raw)
}

fn parse(raw: &[u8]) -> Result<Option<Envelope>, String> {
    #[derive(Deserialize)]
    struct FormatProbe {
        #[serde(default)]
        format: Option<String>,
    }
    // Unknown fields are skipped without decoding report numbers into f64.
    // Even an optional report containing 1e999 cannot break a valid strict result.
    let probe: FormatProbe =
        serde_json::from_slice(raw).map_err(|_| "invalid saved alignment response")?;
    if probe.format.is_none() {
        return Ok(None);
    }
    let envelope: Envelope =
        serde_json::from_slice(raw).map_err(|_| "invalid saved alignment evaluation")?;
    if envelope.format != FORMAT
        || !envelope.key.validate()
        || envelope.request.validate().is_err()
        || envelope.key.stage_id != envelope.request.stage_id
        || envelope.key.request_hash != envelope.request.request_hash
    {
        return Err("saved alignment evaluation identity changed".into());
    }
    Ok(Some(envelope))
}

fn validate_policy(envelope: &Envelope) -> Result<(), String> {
    if !matches!(
        envelope.request.operation,
        NativeStageOperation::Align {
            evaluation: Some(NativeAlignmentEvaluation::CompleteWordsV1),
            ..
        }
    ) {
        return Err("saved alignment evaluation policy changed".into());
    }
    Ok(())
}

/// Optional evidence is parsed separately from the basic strict response.
/// A bad report disables review of that report, not an otherwise usable course.
fn validated_report(envelope: &Envelope) -> Result<Option<CompleteAlignmentEvaluation>, String> {
    validate_policy(envelope)?;
    let NativeStageOperation::Align {
        pcm,
        model,
        sentences,
        language,
        ..
    } = &envelope.request.operation
    else {
        unreachable!()
    };
    let Some(raw_report) = &envelope.complete_evaluation else {
        return Ok(None);
    };
    let report: CompleteAlignmentEvaluation = serde_json::from_str(raw_report.get())
        .map_err(|_| "invalid complete alignment evidence")?;
    report
        .validate()
        .map_err(|_| "invalid complete alignment evidence")?;
    if envelope.evaluation_failure.is_some()
        || report.binding.pcm.sha256 != pcm.sha256
        || report.binding.pcm.bytes != pcm.byte_len
        || report.binding.model_sha256 != model.sha256
        || report.binding.sentences != *sentences
        || report.binding.language != *language
    {
        return Err("saved alignment evaluation input changed".into());
    }
    Ok(Some(report))
}

/// Only after original raw persistence. Legacy responses remain exact bytes;
/// an opt-in envelope yields its exact strict payload for the existing App DTO.
pub(crate) fn strict_payload(
    raw: &[u8],
    input: &LocalAlignmentRequest,
    policy: Option<NativeAlignmentEvaluation>,
) -> Result<Vec<u8>, String> {
    let payload = match parse(raw)? {
        None => raw.to_vec(),
        Some(envelope) => {
            validate_policy(&envelope)?;
            if policy != Some(NativeAlignmentEvaluation::CompleteWordsV1) {
                return Err("unexpected alignment evaluation policy".into());
            }
            let NativeStageOperation::Align {
                pcm,
                sentences,
                language,
                ..
            } = &envelope.request.operation
            else {
                unreachable!()
            };
            if input.operation != "align_text"
                || input.source_hash != pcm.sha256
                || input.audio_path != pcm.path
                || input.sentences != *sentences
                || input.language != *language
            {
                return Err("saved alignment evaluation request changed".into());
            }
            envelope.strict_response.get().as_bytes().to_vec()
        }
    };
    linewise_media::alignment::parse_alignment_response(
        &payload,
        &input.sentences,
        &input.language,
    )
    .map_err(|error| error.to_string())?;
    Ok(payload)
}

/// V5 receives only one exact stopped native artifact, never the latest stage
/// for a parent. No model, PCM or current configuration is reopened here.
pub(crate) fn scoped_evaluation(
    raw: &[u8],
    record: &NativeStageRecord,
    binding: &NativeAlignmentBinding,
) -> Result<
    (
        Option<CompleteAlignmentEvaluation>,
        Option<String>,
        linewise_media::alignment::AlignmentResponse,
    ),
    String,
> {
    let artifact = record
        .artifact
        .as_ref()
        .ok_or("semantic_alignment_artifact_missing")?;
    if record.validate().is_err()
        || record.state != NativeStageState::Stopped
        || artifact.file.byte_len != raw.len() as u64
        || artifact.file.sha256 != content_hash(raw)
    {
        return Err("semantic_alignment_artifact_changed".into());
    }
    let envelope = parse(raw)?.ok_or("semantic_alignment_complete_artifact_missing")?;
    if envelope.key != record.key || envelope.request != record.request {
        return Err("semantic_alignment_native_identity_changed".into());
    }
    let NativeStageOperation::Align {
        model,
        evaluation,
        sentences,
        language,
        ..
    } = &record.request.operation
    else {
        return Err("semantic_alignment_native_kind_changed".into());
    };
    if model != &binding.model || evaluation != &binding.evaluation {
        return Err("semantic_alignment_model_identity_changed".into());
    }
    let strict = linewise_media::alignment::parse_alignment_response(
        envelope.strict_response.get().as_bytes(),
        sentences,
        language,
    )
    .map_err(|error| error.to_string())?;
    let report = validated_report(&envelope)?;
    let report_hash = envelope
        .complete_evaluation
        .as_ref()
        .map(|value| content_hash(value.get().as_bytes()));
    Ok((report, report_hash, strict))
}

/// Read only. A legacy failed response with no complete words stays absent,
/// including when current model/runtime files are missing or have changed.
pub fn saved_evaluation(
    stages: &dyn NativeStageRepo,
    request_id: &str,
) -> Result<Option<SavedAlignmentEvaluation>, String> {
    if !valid_request_id(request_id) {
        return Err("valid alignment request UUID required".into());
    }
    let records = stages.list_for_job(request_id).map_err(|e| e.to_string())?;
    let Some(record) = records.iter().rev().find(|record| {
        matches!(record.request.operation, NativeStageOperation::Align { .. })
            && record.state == NativeStageState::Stopped
            && record.artifact.is_some()
    }) else {
        return Ok(None);
    };
    if matches!(
        record.request.operation,
        NativeStageOperation::Align {
            evaluation: Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { .. }),
            ..
        }
    ) {
        // V2 has its own complete sentence artifact and provenance. Existing
        // V1 report/confirmation queries never reinterpret or upgrade it.
        return Ok(None);
    }
    let artifact = &record.artifact.as_ref().expect("filtered artifact").file;
    if artifact.byte_len > MAX_RAW_BYTES as u64 {
        return Err("saved alignment evaluation exceeds raw limit".into());
    }
    // Align's existing persistence transaction binds these database bytes to
    // the exact artifact digest. Querying evidence does not reopen a model,
    // runtime, source PCM or disposable output file, and never repairs a task.
    let raw = stages
        .raw(&record.key)
        .map_err(|e| e.to_string())?
        .ok_or("saved alignment original unavailable")?;
    if raw.len() as u64 != artifact.byte_len || content_hash(&raw) != artifact.sha256 {
        return Err("saved alignment evaluation artifact changed".into());
    }
    let Some(envelope) = parse(&raw)? else {
        return Ok(None);
    };
    let report = validated_report(&envelope)?;
    if envelope.key != record.key || envelope.request != record.request {
        return Err("saved alignment evaluation stage changed".into());
    }
    let NativeStageOperation::Align {
        pcm,
        model,
        evaluation,
        ..
    } = &record.request.operation
    else {
        unreachable!()
    };
    let binding = stages
        .alignment_model(request_id)
        .map_err(|e| e.to_string())?
        .ok_or("saved alignment admission missing")?;
    if binding.model != *model || binding.evaluation != *evaluation {
        return Err("saved alignment evaluation admission changed".into());
    }
    let Some(report) = report else {
        return Ok(None);
    };
    // Identity is the exact persisted report payload. Do not reserialize f64
    // diagnostics: parser/formatter changes must not rename an unchanged original.
    let report_sha256 = content_hash(
        envelope
            .complete_evaluation
            .as_ref()
            .expect("validated report")
            .get()
            .as_bytes(),
    );
    Ok(Some(SavedAlignmentEvaluation {
        key: record.key.clone(),
        artifact: artifact.clone(),
        pcm: pcm.clone(),
        report_sha256,
        report,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use linewise_core::processing_queue::WorkerLease;

    fn fixture() -> (NativeStageRecord, LocalAlignmentRequest) {
        let pcm = NativeFileRef {
            path: "owned/pcm.wav".into(),
            sha256: content_hash(b"pcm"),
            byte_len: 3,
        };
        let input = LocalAlignmentRequest {
            operation: "align_text".into(),
            semantic_window: None,
            audio_path: pcm.path.clone(),
            source_hash: pcm.sha256.clone(),
            sentences: vec!["Hello world.".into()],
            language: "en".into(),
        };
        let request = NativeStageRequest::new(
            content_hash(b"alignment-report-test"),
            NativeStageOperation::Align {
                pcm: pcm.clone(),
                model: pcm,
                acoustic: None,
                evaluation: Some(NativeAlignmentEvaluation::CompleteWordsV1),
                sentences: input.sentences.clone(),
                language: input.language.clone(),
            },
        )
        .unwrap();
        let key = NativeStageKey {
            request_id: "019a0000-0000-7000-8000-000000001995".into(),
            worker: WorkerLease {
                owner_id: "declared-report-test".into(),
                term: 1,
            },
            generation: 1,
            stage_id: request.stage_id.clone(),
            attempt: 1,
            request_hash: request.request_hash.clone(),
            broker_session: "declared-report-test".into(),
        };
        (
            NativeStageRecord {
                key,
                request,
                output_path: "unused/output.json".into(),
                state: NativeStageState::Running,
                revision: 1,
                cancel_requested: false,
                artifact: None,
                stop: None,
            },
            input,
        )
    }

    const FAILED: &[u8] =
        br#"{"status":"failed","subtitle":null,"reason":"ctc_evidence_below_threshold"}"#;

    #[test]
    fn legacy_raw_remains_exact_and_has_no_report_or_io() {
        let (_, input) = fixture();
        let legacy = b" {\"status\":\"unsupported\",\"subtitle\":null,\"reason\":\"alignment_model_unavailable\"} \n";
        assert_eq!(strict_payload(legacy, &input, None).unwrap(), legacy);
        assert!(parse(legacy).unwrap().is_none());
    }

    #[test]
    fn report_failure_does_not_rewrite_strict_result_or_infer_success() {
        let (permit, input) = fixture();
        let raw = encode(&permit, FAILED.to_vec(), None, Some("ctc_no_path".into())).unwrap();
        let envelope = parse(&raw).unwrap().unwrap();
        assert!(validated_report(&envelope).unwrap().is_none());
        assert_eq!(envelope.evaluation_failure.as_deref(), Some("ctc_no_path"));
        assert_eq!(
            strict_payload(
                &raw,
                &input,
                Some(NativeAlignmentEvaluation::CompleteWordsV1)
            )
            .unwrap(),
            FAILED
        );
        assert!(strict_payload(&raw, &input, None).is_err());
    }

    #[test]
    fn malformed_optional_report_disables_review_but_basic_strict_response_survives() {
        let (permit, input) = fixture();
        let raw = encode(&permit, FAILED.to_vec(), None, None).unwrap();
        let mut envelope = parse(&raw).unwrap().unwrap();
        envelope.complete_evaluation =
            Some(RawValue::from_string(r#"{"broken_optional_report":1e999}"#.into()).unwrap());
        assert!(validated_report(&envelope).is_err());
        let raw = serde_json::to_vec(&envelope).unwrap();
        assert_eq!(
            strict_payload(
                &raw,
                &input,
                Some(NativeAlignmentEvaluation::CompleteWordsV1)
            )
            .unwrap(),
            FAILED
        );
    }

    #[test]
    fn wrong_material_or_stage_identity_cannot_supply_a_strict_result() {
        let (permit, mut input) = fixture();
        let raw = encode(&permit, FAILED.to_vec(), None, None).unwrap();
        input.source_hash = content_hash(b"different source");
        assert!(strict_payload(
            &raw,
            &input,
            Some(NativeAlignmentEvaluation::CompleteWordsV1)
        )
        .is_err());
        let mut envelope = parse(&raw).unwrap().unwrap();
        envelope.key.request_hash = content_hash(b"different request");
        assert!(parse(&serde_json::to_vec(&envelope).unwrap()).is_err());
    }
}
