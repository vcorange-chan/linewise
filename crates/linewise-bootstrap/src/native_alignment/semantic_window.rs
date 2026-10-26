//! V5 local evidence only: exact source frames, immutable native artifact,
//! supplied semantic units. This module never edits a course or starts ASR.
use super::*;
use linewise_app::text_import::{
    SemanticAlignmentWindowResponse, SemanticAlignmentWord, TextAlignmentStatus,
};
use linewise_core::native_stage::{NativeStageRecord, NativeStageState};
use linewise_media::{
    ctc_evaluation::SentenceTimingMode,
    frame_slice::{self, AudioLayer, FrameRange, FrameSliceReport},
};

pub(super) fn valid_operation(input: &LocalAlignmentRequest) -> bool {
    match &input.semantic_window {
        None => input.operation == "align_text",
        Some(scope) => {
            input.operation == "align_semantic_window_v5"
                && scope.source_text_sha256.len() == 64
                && scope
                    .source_text_sha256
                    .bytes()
                    .all(|v| v.is_ascii_hexdigit())
                && scope.source_start < scope.source_end
                && scope.start_frame < scope.end_frame
                && (8_000..=192_000).contains(&scope.sample_rate_hz)
                && scope.end_frame <= u64::from(scope.sample_rate_hz) * 14_400
                && scope.end_frame - scope.start_frame
                    <= u64::from(scope.sample_rate_hz)
                        * linewise_app::text_import::SEMANTIC_ALIGNMENT_MAX_SECONDS
        }
    }
}

pub(super) fn stage_id(
    input: &LocalAlignmentRequest,
    binding: &NativeAlignmentBinding,
) -> Result<String, ProviderError> {
    if !valid_operation(input) {
        return Err(not_sent("invalid semantic alignment scope"));
    }
    let Some(scope) = &input.semantic_window else {
        return Ok(alignment_stage_id());
    };
    if !matches!(
        (binding.evaluation, binding.acoustic.is_some()),
        (Some(NativeAlignmentEvaluation::CompleteWordsV1), false)
            | (
                Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { .. }),
                true
            )
    ) {
        return Err(not_sent("alignment_evaluation_unavailable"));
    }
    let bytes = serde_json::to_vec(&(
        "semantic-alignment-window-v5",
        scope,
        &input.source_hash,
        &input.audio_path,
        &input.sentences,
        &input.language,
        binding,
    ))
    .map_err(|_| not_sent("invalid semantic alignment identity"))?;
    Ok(content_hash(&bytes))
}

pub(super) fn prepare_pcm(
    input: &LocalAlignmentRequest,
    root: &Path,
    stage: &str,
    control: &ProcessControl,
) -> Result<NativeFileRef, ProviderError> {
    prepare_pcm_inner(
        input,
        root,
        stage,
        control,
        #[cfg(windows)]
        None,
    )
}
#[cfg(windows)]
pub(super) fn prepare_pcm_pinned(
    input: &LocalAlignmentRequest,
    root: &Path,
    stage: &str,
    control: &ProcessControl,
    proof: &linewise_media::frame_slice::VerifiedPcmSource,
) -> Result<NativeFileRef, ProviderError> {
    if Path::new(&input.audio_path).canonicalize().ok().as_deref() != Some(proof.path())
        || input.source_hash != proof.sha256()
    {
        return Err(not_sent("semantic alignment pinned source scope changed"));
    }
    prepare_pcm_inner(input, root, stage, control, Some(proof))
}
fn prepare_pcm_inner(
    input: &LocalAlignmentRequest,
    root: &Path,
    stage: &str,
    control: &ProcessControl,
    #[cfg(windows)] proof: Option<&linewise_media::frame_slice::VerifiedPcmSource>,
) -> Result<NativeFileRef, ProviderError> {
    let scope = input
        .semantic_window
        .as_ref()
        .ok_or_else(|| not_sent("semantic alignment scope missing"))?;
    let source = Path::new(&input.audio_path);
    #[cfg(windows)]
    let info = match proof {
        Some(proof) => proof.info().clone(),
        None => wav::inspect(source).map_err(|_| not_sent("semantic alignment PCM invalid"))?,
    };
    #[cfg(not(windows))]
    let info = wav::inspect(source).map_err(|_| not_sent("semantic alignment PCM invalid"))?;
    if info.sample_rate_hz != scope.sample_rate_hz || scope.end_frame > info.frames {
        return Err(not_sent("semantic alignment PCM range changed"));
    }
    let directory = root.join("native").join("semantic-windows").join(stage);
    std::fs::create_dir_all(&directory)
        .map_err(|_| not_sent("semantic alignment storage unavailable"))?;
    let clip = directory.join("window.wav");
    let metadata = directory.join("window.json");
    let range = FrameRange {
        start_frame: scope.start_frame,
        end_frame: scope.end_frame,
    };
    if metadata.exists() {
        let saved: FrameSliceReport = serde_json::from_reader(
            std::fs::File::open(&metadata)
                .map_err(|_| not_sent("semantic alignment slice unreadable"))?,
        )
        .map_err(|_| not_sent("semantic alignment slice invalid"))?;
        if saved.range != range
            || saved.source_sha256 != input.source_hash
            || saved.source_layer != AudioLayer::Raw
        {
            return Err(not_sent("semantic alignment slice scope changed"));
        }
        #[cfg(windows)]
        let result = match proof {
            Some(proof) => frame_slice::verify_verified(proof, &clip, &saved, control),
            None => frame_slice::verify(source, &clip, &saved, control),
        };
        #[cfg(not(windows))]
        let result = frame_slice::verify(source, &clip, &saved, control);
        result.map_err(|error| media_error(error, "semantic alignment slice identity changed"))?;
    } else {
        #[cfg(windows)]
        let result = match proof {
            Some(proof) => frame_slice::slice_verified(
                proof,
                &clip,
                range,
                AudioLayer::Raw,
                &input.source_hash,
                control,
            ),
            None => frame_slice::slice(
                source,
                &clip,
                range,
                AudioLayer::Raw,
                &input.source_hash,
                control,
            ),
        };
        #[cfg(not(windows))]
        let result = frame_slice::slice(
            source,
            &clip,
            range,
            AudioLayer::Raw,
            &input.source_hash,
            control,
        );
        let saved =
            result.map_err(|error| media_error(error, "semantic alignment slice unavailable"))?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&metadata)
            .map_err(|_| not_sent("semantic alignment slice receipt unavailable"))?;
        serde_json::to_writer(&mut file, &saved)
            .map_err(|_| not_sent("semantic alignment slice receipt unavailable"))?;
        use std::io::Write;
        file.write_all(b"\n")
            .and_then(|_| file.sync_all())
            .map_err(|_| not_sent("semantic alignment slice receipt unavailable"))?;
    }
    file_ref(&clip, control).map_err(|_| {
        if control.is_cancelled() {
            ProviderError::Cancelled
        } else {
            not_sent("semantic alignment slice unavailable")
        }
    })
}
fn media_error(error: linewise_media::MediaError, detail: &str) -> ProviderError {
    match error {
        linewise_media::MediaError::Cancelled => ProviderError::Cancelled,
        _ => not_sent(detail),
    }
}
fn response(
    input: &LocalAlignmentRequest,
    reason: Option<String>,
) -> Result<SemanticAlignmentWindowResponse, String> {
    let scope = input
        .semantic_window
        .clone()
        .ok_or("semantic_alignment_scope_missing")?;
    if !valid_operation(input) {
        return Err("semantic_alignment_scope_invalid".into());
    }
    Ok(SemanticAlignmentWindowResponse {
        status: TextAlignmentStatus::Unsupported,
        reason,
        semantic_window: scope.clone(),
        sentences: input.sentences.clone(),
        duration_ms: linewise_media::ctc_evaluation::duration_ms(
            scope.end_frame - scope.start_frame,
            scope.sample_rate_hz,
        ),
        source_offset_ms: linewise_media::ctc_evaluation::duration_ms(
            scope.start_frame,
            scope.sample_rate_hz,
        ),
        pcm_sha256: input.source_hash.clone(),
        window_pcm_sha256: None,
        report_sha256: None,
        plan: None,
        words: Vec::new(),
    })
}

pub(super) struct SavedOriginal {
    pub binding: NativeAlignmentBinding,
    pub record: NativeStageRecord,
    pub raw: Vec<u8>,
}
/// Saved accepted originals need neither a model file nor a platform runtime.
pub(super) fn saved_original(
    stages: &dyn NativeStageRepo,
    job: &ProcessingJob,
    input: &LocalAlignmentRequest,
    expected_evaluation: Option<NativeAlignmentEvaluation>,
) -> Result<Option<SavedOriginal>, ProviderError> {
    let Some(binding) = stages
        .alignment_model(&job.command.request_id)
        .map_err(|_| not_sent("native alignment admission unavailable"))?
    else {
        return Ok(None);
    };
    if binding.evaluation != expected_evaluation {
        return Err(not_sent("native alignment evaluation policy changed"));
    }
    let id = stage_id(input, &binding)?;
    let records = stages
        .list_for_job(&job.command.request_id)
        .map_err(|_| not_sent("native alignment records unavailable"))?;
    let Some(record) = records
        .into_iter()
        .rev()
        .find(|record| record.key.stage_id == id)
    else {
        return Ok(None);
    };
    if record.state != NativeStageState::Stopped || record.artifact.is_none() {
        return Ok(None);
    }
    let Some(raw) = stages
        .raw(&record.key)
        .map_err(|_| not_sent("native alignment original unavailable"))?
    else {
        return Ok(None);
    };
    // Before returning an original over the executor's Sent/ACK gap, validate
    // its exact scope/artifact. This cannot start inference or change receipts.
    decode(input, &raw, &record, &binding)
        .map_err(|_| not_sent("semantic alignment saved original changed"))?;
    Ok(Some(SavedOriginal {
        binding,
        record,
        raw,
    }))
}

pub(super) fn unavailable(bytes: &[u8], error: &ProviderError) -> Option<Vec<u8>> {
    let ProviderError::NotSent {
        cause: NotSentCause::InvalidInput { detail },
    } = error
    else {
        return None;
    };
    if !matches!(
        detail.as_str(),
        "alignment_model_unavailable"
            | "alignment_runtime_unavailable"
            | "alignment_evaluation_unavailable"
    ) {
        return None;
    }
    let input: LocalAlignmentRequest = serde_json::from_slice(bytes).ok()?;
    input.semantic_window.as_ref()?;
    serde_json::to_vec(&response(&input, Some(detail.clone())).ok()?).ok()
}

pub(super) fn validate_unavailable(
    input: &LocalAlignmentRequest,
    raw: &[u8],
) -> Result<bool, String> {
    let Ok(value) = serde_json::from_slice::<SemanticAlignmentWindowResponse>(raw) else {
        return Ok(false);
    };
    let expected = response(input, value.reason.clone())?;
    let allowed = matches!(
        value.reason.as_deref(),
        Some(
            "alignment_model_unavailable"
                | "alignment_runtime_unavailable"
                | "alignment_evaluation_unavailable"
        )
    );
    if value.status != TextAlignmentStatus::Unsupported
        || !allowed
        || serde_json::to_vec(&value).ok() != serde_json::to_vec(&expected).ok()
    {
        return Err("semantic_alignment_capability_changed".into());
    }
    Ok(true)
}

pub(super) fn decode(
    input: &LocalAlignmentRequest,
    raw: &[u8],
    record: &NativeStageRecord,
    binding: &NativeAlignmentBinding,
) -> Result<Vec<u8>, String> {
    if record.state != NativeStageState::Stopped
        || record.key.stage_id
            != stage_id(input, binding).map_err(|_| "semantic_alignment_scope_changed")?
    {
        return Err("semantic_alignment_saved_scope_changed".into());
    }
    if matches!(
        binding.evaluation,
        Some(NativeAlignmentEvaluation::SentenceBoundariesV2 { .. })
    ) {
        let decoded =
            crate::native_sentence_boundary_report::decode_saved(raw, input, binding, record)?;
        if serde_json::from_slice::<SemanticAlignmentWindowResponse>(&decoded).is_ok() {
            return Ok(decoded);
        }
        let failed: linewise_media::alignment::AlignmentResponse =
            serde_json::from_slice(&decoded).map_err(|_| "semantic_alignment_failure_invalid")?;
        let mut output = response(input, failed.reason)?;
        output.status = TextAlignmentStatus::Failed;
        return serde_json::to_vec(&output)
            .map_err(|_| "semantic_alignment_response_encoding_failed".into());
    }
    let (report, report_hash, strict) =
        crate::native_alignment_report::scoped_evaluation(raw, record, binding)?;
    if matches!(
        strict.reason.as_deref(),
        Some(
            "ctc_onnx_model_hash_mismatch"
                | "ctc_onnx_model_changed_during_open"
                | "ctc_onnx_recipe_hash_mismatch"
                | "ctc_onnx_evaluation_pcm_changed"
                | "ctc_onnx_io_failed"
                | "ctc_onnx_frame_coverage_mismatch"
                | "ctc_onnx_second_pass_coverage_mismatch"
        )
    ) {
        return Err("semantic_alignment_native_input_integrity_failed".into());
    }
    let mut output = response(input, strict.reason)?;
    let NativeStageOperation::Align {
        pcm,
        sentences,
        language,
        ..
    } = &record.request.operation
    else {
        return Err("semantic_alignment_stage_changed".into());
    };
    if sentences.as_slice() != input.sentences.as_slice()
        || language.as_str() != input.language.as_str()
    {
        return Err("semantic_alignment_text_changed".into());
    }
    output.window_pcm_sha256 = Some(pcm.sha256.clone());
    output.report_sha256 = report_hash;
    if let Some(report) = report {
        let scope = input
            .semantic_window
            .as_ref()
            .ok_or("semantic_alignment_scope_missing")?;
        if report.binding.pcm.frames != scope.end_frame - scope.start_frame
            || report.binding.pcm.sample_rate_hz != scope.sample_rate_hz
        {
            return Err("semantic_alignment_pcm_scope_changed".into());
        }
        let inputs = report
            .sentence_timing_inputs_with_mode(SentenceTimingMode::SuppliedSemanticUnitsV5)
            .map_err(|error| error.code())?;
        let plan = linewise_core::sentence_boundary_v2::plan(
            &inputs.sentences,
            &inputs.words,
            &[],
            &[],
            inputs.duration_ms,
            Default::default(),
        )
        .map_err(str::to_owned)?;
        output.status = TextAlignmentStatus::Aligned;
        output.reason = None;
        output.words = report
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
            .collect();
        output.plan = Some(plan);
    } else if strict.status == linewise_media::alignment::AlignmentStatus::Failed {
        output.status = TextAlignmentStatus::Failed;
    }
    serde_json::to_vec(&output).map_err(|_| "semantic_alignment_response_encoding_failed".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use linewise_app::text_import::SemanticAlignmentWindow;
    use linewise_core::{
        native_stage::{NativeStageArtifact, NativeStageKey, NativeStopReceipt},
        processing_queue::WorkerLease,
    };
    use linewise_media::{ctc, ctc_evaluation::*};
    fn input() -> LocalAlignmentRequest {
        LocalAlignmentRequest {
            operation: "align_semantic_window_v5".into(),
            audio_path: "missing/full.wav".into(),
            source_hash: "a".repeat(64),
            language: "en".into(),
            sentences: vec![" A. B!".into()],
            semantic_window: Some(SemanticAlignmentWindow {
                source_text_sha256: "b".repeat(64),
                source_start: 4,
                source_end: 10,
                start_frame: 960000,
                end_frame: 961680,
                sample_rate_hz: 16000,
            }),
        }
    }
    fn binding() -> NativeAlignmentBinding {
        NativeAlignmentBinding {
            model: NativeFileRef {
                path: "missing/model.onnx".into(),
                sha256: "b".repeat(64),
                byte_len: 1,
            },
            recipe_hash: "c".repeat(64),
            acoustic: None,
            evaluation: Some(NativeAlignmentEvaluation::CompleteWordsV1),
        }
    }
    fn saved() -> (
        LocalAlignmentRequest,
        NativeAlignmentBinding,
        NativeStageRecord,
        Vec<u8>,
    ) {
        let input = input();
        let binding = binding();
        let vocabulary = ctc::Vocabulary::english(&[
            "-", "|", "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O",
            "P", "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z", "'",
        ])
        .unwrap();
        let text_plan = ctc::TextPlan::english(&input.sentences, &vocabulary).unwrap();
        let values = [
            ('-', 0.99f32),
            ('A', 0.2),
            ('|', 0.99),
            ('B', 0.9),
            ('-', 0.99),
        ]
        .iter()
        .flat_map(|(ch, p)| {
            let token = if *ch == '-' {
                0
            } else {
                vocabulary.token(*ch).unwrap()
            };
            (0..29).map(move |i| {
                if i == token {
                    p.ln()
                } else {
                    ((1.0 - p) / 28.0).ln()
                }
            })
        })
        .collect::<Vec<_>>();
        let evidence = ctc::evaluate_section(
            &text_plan,
            ctc::Section {
                word_start: 0,
                word_end: 2,
                frame_start: 0,
                frame_end: 5,
            },
            &ctc::Emissions::new(&values, &vocabulary, 0).unwrap(),
        )
        .unwrap();
        let pcm = NativeFileRef {
            path: "missing/window.wav".into(),
            sha256: "d".repeat(64),
            byte_len: 3404,
        };
        let request = NativeStageRequest::new(
            stage_id(&input, &binding).unwrap(),
            NativeStageOperation::Align {
                pcm: pcm.clone(),
                model: binding.model.clone(),
                acoustic: None,
                evaluation: binding.evaluation,
                sentences: input.sentences.clone(),
                language: input.language.clone(),
            },
        )
        .unwrap();
        let key = NativeStageKey {
            request_id: "019a0000-0000-7000-8000-000000001995".into(),
            worker: WorkerLease {
                owner_id: "declared-semantic-artifact".into(),
                term: 1,
            },
            generation: 1,
            stage_id: request.stage_id.clone(),
            attempt: 1,
            request_hash: request.request_hash.clone(),
            broker_session: "declared-semantic-artifact".into(),
        };
        let mut record = NativeStageRecord {
            key: key.clone(),
            request,
            output_path: "missing/response.json".into(),
            state: NativeStageState::Stopped,
            revision: 2,
            cancel_requested: false,
            artifact: None,
            stop: Some(NativeStopReceipt { key }),
        };
        let report = CompleteAlignmentEvaluation {
            schema_version: 1,
            recipe: COMPLETE_EVIDENCE_RECIPE_V1.into(),
            historical_min_word_confidence: 0.5,
            binding: EvaluationBinding {
                language: "en".into(),
                pcm: EvaluationPcmBinding {
                    sha256: pcm.sha256.clone(),
                    bytes: pcm.byte_len,
                    sample_rate_hz: 16000,
                    channels: 1,
                    frames: 1680,
                    output_samples_16k: 1680,
                    emission_frames: 5,
                },
                sentences: input.sentences.clone(),
                sentences_sha256: content_hash(&serde_json::to_vec(&input.sentences).unwrap()),
                model_sha256: binding.model.sha256.clone(),
                model_recipe_sha256: "e".repeat(64),
                runtime_sha256: "f".repeat(64),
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
            words: evidence
                .evidence
                .words
                .iter()
                .map(|w| EvaluationWord {
                    word_index: w.word_index,
                    sentence_index: w.sentence_index,
                    original: w.original.clone(),
                    normalized: text_plan.words()[w.word_index].normalized.clone(),
                    start_frame: w.start_frame,
                    end_frame: w.end_frame,
                    start_ms: w.start_ms,
                    end_ms: w.end_ms,
                    confidence: w.confidence,
                })
                .collect(),
            rejections: evidence.rejections.into_iter().map(Into::into).collect(),
        };
        report.validate().unwrap();
        let raw = crate::native_alignment_report::encode(
            &record,
            br#"{"status":"failed","subtitle":null,"reason":"ctc_evidence_below_threshold"}"#
                .to_vec(),
            Some(report),
            None,
        )
        .unwrap();
        record.artifact = Some(NativeStageArtifact {
            file: NativeFileRef {
                path: record.output_path.clone(),
                sha256: content_hash(&raw),
                byte_len: raw.len() as u64,
            },
        });
        (input, binding, record, raw)
    }
    #[test]
    fn explicit_silero_uses_stopped_v2_original_and_preserves_semantic_units() {
        use linewise_core::native_stage::NativeAcousticConfig;
        use linewise_media::vad_observation::{
            SileroObservation, VadSampleFrame, OBSERVATION_RECIPE, VAD_RECIPE,
        };
        let (input, mut binding, mut record, old) = saved();
        let complete: CompleteAlignmentEvaluation = serde_json::from_value(
            serde_json::from_slice::<serde_json::Value>(&old).unwrap()["complete_evaluation"]
                .clone(),
        )
        .unwrap();
        binding.acoustic = Some(NativeAcousticConfig {
            model: NativeFileRef {
                path: "missing/silero.onnx".into(),
                sha256: "9".repeat(64),
                byte_len: 10,
            },
            policy: Default::default(),
        });
        binding.evaluation = Some(NativeAlignmentEvaluation::SentenceBoundariesV2 {
            policy: Default::default(),
        });
        let NativeStageOperation::Align { pcm, .. } = record.request.operation else {
            unreachable!()
        };
        record.request = NativeStageRequest::new(
            stage_id(&input, &binding).unwrap(),
            NativeStageOperation::Align {
                pcm,
                model: binding.model.clone(),
                acoustic: binding.acoustic.clone(),
                evaluation: binding.evaluation,
                sentences: input.sentences.clone(),
                language: input.language.clone(),
            },
        )
        .unwrap();
        record.key.stage_id = record.request.stage_id.clone();
        record.key.request_hash = record.request.request_hash.clone();
        record.stop.as_mut().unwrap().key = record.key.clone();
        let observation = SileroObservation {
            schema_version: 1,
            recipe: OBSERVATION_RECIPE.into(),
            inference_recipe: VAD_RECIPE.into(),
            model_sha256: binding.acoustic.as_ref().unwrap().model.sha256.clone(),
            runtime_sha256: complete.binding.runtime_sha256.clone(),
            resampler_recipe: complete.binding.resampler_recipe.clone(),
            pcm: complete.binding.pcm.clone(),
            frames: (0..1680u64)
                .step_by(512)
                .map(|n| VadSampleFrame {
                    start_sample: n,
                    end_sample: (n + 512).min(1680),
                    speech_probability: 0.0,
                })
                .collect(),
        };
        let raw = crate::native_sentence_boundary_report::encode(
            &record,
            binding.recipe_hash.clone(),
            br#"{"status":"failed","subtitle":null,"reason":"ctc_evidence_below_threshold"}"#
                .to_vec(),
            Some(complete),
            Some(observation),
            None,
            None,
        )
        .unwrap();
        record.artifact = Some(NativeStageArtifact {
            file: NativeFileRef {
                path: record.output_path.clone(),
                sha256: content_hash(&raw),
                byte_len: raw.len() as u64,
            },
        });
        let response: SemanticAlignmentWindowResponse =
            serde_json::from_slice(&decode(&input, &raw, &record, &binding).unwrap()).unwrap();
        assert_eq!(response.status, TextAlignmentStatus::Aligned);
        assert_eq!(response.plan.unwrap().source_sentence_count, 1);
        assert!(response.words[0].confidence < 0.5);
        assert_eq!(response.source_offset_ms, 60000);
        let mut tampered = raw;
        tampered.push(b' ');
        assert!(decode(&input, &tampered, &record, &binding).is_err());
    }

    #[test]
    fn exact_pcm_window_reuses_verified_slice_and_rejects_tampering_or_cancel() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let root = std::env::temp_dir().join(format!(
            "linewise-semantic-pcm-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("source.wav");
        let samples = (0..16000u32)
            .flat_map(|i| (i as i16).to_le_bytes())
            .collect::<Vec<_>>();
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36u32 + samples.len() as u32).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(16000u32.to_le_bytes());
        bytes.extend(32000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((samples.len() as u32).to_le_bytes());
        bytes.extend(samples);
        std::fs::write(&source, &bytes).unwrap();
        let mut request = input();
        request.audio_path = source.to_string_lossy().into();
        request.source_hash = content_hash(&bytes);
        let scope = request.semantic_window.as_mut().unwrap();
        scope.start_frame = 160;
        scope.end_frame = 1760;
        let control = ProcessControl::default();
        let id = stage_id(&request, &binding()).unwrap();
        let clip = prepare_pcm(&request, &root, &id, &control).unwrap();
        assert_eq!(wav::inspect(Path::new(&clip.path)).unwrap().frames, 1600);
        let actual = std::fs::read(&clip.path).unwrap();
        assert_eq!(&actual[44..], &bytes[44 + 160 * 2..44 + 1760 * 2]);
        assert_eq!(prepare_pcm(&request, &root, &id, &control).unwrap(), clip);
        let cancelled = ProcessControl::default();
        cancelled.cancel();
        assert!(matches!(
            prepare_pcm(&request, &root, &id, &cancelled),
            Err(ProviderError::Cancelled)
        ));
        let mut altered = actual;
        altered[44] ^= 1;
        std::fs::write(&clip.path, altered).unwrap();
        assert!(prepare_pcm(&request, &root, &id, &control).is_err());
        assert_eq!(std::fs::read(&source).unwrap(), bytes);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn scoped_stage_identity_binds_text_frames_and_model_without_changing_legacy() {
        let input = input();
        let binding = binding();
        let id = stage_id(&input, &binding).unwrap();
        let mut changed = input.clone();
        changed.semantic_window.as_mut().unwrap().start_frame += 1;
        assert_ne!(stage_id(&changed, &binding).unwrap(), id);
        changed = input.clone();
        changed.sentences[0] = " A! B!".into();
        assert_ne!(stage_id(&changed, &binding).unwrap(), id);
        changed = input.clone();
        changed.semantic_window.as_mut().unwrap().source_start += 1;
        assert_ne!(stage_id(&changed, &binding).unwrap(), id);
        let mut next = binding.clone();
        next.recipe_hash = "f".repeat(64);
        assert_ne!(stage_id(&input, &next).unwrap(), id);
        changed = input;
        changed.operation = "align_text".into();
        changed.semantic_window = None;
        assert_eq!(
            stage_id(&changed, &binding).unwrap(),
            content_hash(b"native-text-align-onnx-v1")
        );
        assert!(!serde_json::to_value(changed)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("semantic_window"));
    }
    #[test]
    fn stopped_scoped_raw_replay_keeps_semantic_unit_low_word_and_local_time() {
        let (input, binding, record, raw) = saved();
        let first = decode(&input, &raw, &record, &binding).unwrap();
        assert_eq!(decode(&input, &raw, &record, &binding).unwrap(), first);
        let value: SemanticAlignmentWindowResponse = serde_json::from_slice(&first).unwrap();
        assert_eq!(value.status, TextAlignmentStatus::Aligned);
        assert_eq!(value.source_offset_ms, 60000);
        assert_eq!(value.duration_ms, 105);
        assert_eq!(value.sentences, input.sentences);
        assert_eq!(value.words.len(), 2);
        assert!(value.words[0].confidence < 0.5);
        assert!(value.words[1].confidence >= 0.5);
        assert!(value.words[1].end_ms < 1000); // not already shifted to source time
        let plan = value.plan.unwrap();
        assert_eq!(plan.units.len(), 1);
        assert_eq!(plan.units[0].sentence_end, 1); // punctuation did not re-split it
        assert_eq!(value.pcm_sha256, input.source_hash);
    }
    #[test]
    fn scope_or_saved_artifact_changes_are_rejected_not_coarse_fallbacks() {
        let (mut input, binding, mut record, mut raw) = saved();
        input.semantic_window.as_mut().unwrap().end_frame += 1;
        assert!(decode(&input, &raw, &record, &binding).is_err());
        input.semantic_window.as_mut().unwrap().end_frame -= 1;
        record.state = NativeStageState::Running;
        assert!(decode(&input, &raw, &record, &binding).is_err());
        record.state = NativeStageState::Stopped;
        raw.push(b' ');
        assert!(decode(&input, &raw, &record, &binding).is_err());
        assert!(unavailable(
            &serde_json::to_vec(&input).unwrap(),
            &ProviderError::Cancelled
        )
        .is_none());
        assert!(unavailable(
            &serde_json::to_vec(&input).unwrap(),
            &ProviderError::Ambiguous {
                task_ref: "unknown".into()
            }
        )
        .is_none());
        assert!(unavailable(
            &serde_json::to_vec(&input).unwrap(),
            &not_sent("native alignment storage unavailable")
        )
        .is_none());
        assert!(unavailable(
            &serde_json::to_vec(&input).unwrap(),
            &not_sent("alignment_model_changed")
        )
        .is_none());
        let missing = unavailable(
            &serde_json::to_vec(&input).unwrap(),
            &not_sent("alignment_model_unavailable"),
        )
        .unwrap();
        assert!(validate_unavailable(&input, &missing).unwrap());
    }
}
