//! One independent Silero stage per supplied batch, using real ASR anchors.
use super::*;
use linewise_app::text_import::{LocalAcousticRequest, LocalAcousticResponse};
use linewise_core::native_stage::{NativeStageRecord, NativeStageState};

pub(super) fn input(bytes: &[u8]) -> Option<LocalAcousticRequest> {
    serde_json::from_slice::<LocalAcousticRequest>(bytes)
        .ok()
        .filter(|request| request.operation == "refine_semantic_audio_v1")
}
fn id(
    provider: &OfflineCtcProvider,
    input: &LocalAcousticRequest,
) -> Result<String, ProviderError> {
    let acoustic = provider
        .config
        .acoustic
        .as_ref()
        .ok_or_else(|| not_sent("silero_not_configured"))?;
    if input.scope.start_frame >= input.scope.end_frame
        || input.scope.sample_rate_hz < 8000
        || input.scope.sample_rate_hz > 192000
        || input.scope.end_frame > u64::from(input.scope.sample_rate_hz) * 14400
        || input.source_hash.len() != 64
        || input.subtitle.cues.is_empty()
        || linewise_core::validate_subtitle(&input.subtitle).is_err()
        || (input.anchor_kind == linewise_core::native_stage::NativeAcousticAnchorKind::SourceWords
            && input.subtitle.cues.iter().any(|cue| cue.words.is_empty()))
    {
        return Err(not_sent("silero_invalid_source_anchors"));
    }
    let bytes = serde_json::to_vec(&("semantic-asr-anchors-silero-only-v1", input, acoustic))
        .map_err(|_| not_sent("silero_invalid_identity"))?;
    Ok(content_hash(&bytes))
}
fn record(
    provider: &OfflineCtcProvider,
    id: &str,
) -> Result<Option<NativeStageRecord>, ProviderError> {
    Ok(provider
        .stages
        .list_for_job(&provider.job.command.request_id)
        .map_err(|_| not_sent("silero_stage_unavailable"))?
        .into_iter()
        .rev()
        .find(|r| r.key.stage_id == id))
}
pub(super) fn saved(
    provider: &OfflineCtcProvider,
    input: &LocalAcousticRequest,
) -> Result<Option<Vec<u8>>, ProviderError> {
    let id = id(provider, input)?;
    let Some(record) = record(provider, &id)? else {
        return Ok(None);
    };
    if record.state != NativeStageState::Stopped {
        return Ok(None);
    }
    provider
        .stages
        .raw(&record.key)
        .map_err(|_| not_sent("silero_original_unavailable"))
}
pub(super) fn run(
    provider: &OfflineCtcProvider,
    input: &LocalAcousticRequest,
) -> Result<Vec<u8>, ProviderError> {
    let stage = id(provider, input)?;
    let platform = provider
        .platform
        .as_ref()
        .ok_or_else(|| not_sent("silero_runtime_unavailable"))?;
    if !platform.supports_acoustic_boundaries() {
        return Err(not_sent("silero_runtime_unavailable"));
    }
    let control = ProcessControl::from_shared_cancel(provider.cancellation.shared_flag());
    let request = match record(provider, &stage)? {
        Some(old) => old.request,
        None => {
            let config = provider
                .config
                .acoustic
                .as_ref()
                .ok_or_else(|| not_sent("silero_not_configured"))?;
            let acoustic = linewise_core::native_stage::NativeAcousticConfig {
                model: file_ref(&config.model_path, &control)
                    .map_err(|_| not_sent("silero_model_unavailable"))?,
                policy: config.policy,
            };
            let pcm = semantic_window::prepare_pcm(
                &LocalAlignmentRequest {
                    operation: "align_semantic_window_v5".into(),
                    audio_path: input.audio_path.clone(),
                    source_hash: input.source_hash.clone(),
                    language: input.subtitle.lang.clone(),
                    sentences: input
                        .subtitle
                        .cues
                        .iter()
                        .map(|cue| cue.text.clone())
                        .collect(),
                    semantic_window: Some(input.scope.clone()),
                },
                &provider.config.job_root,
                &stage,
                &control,
            )?;
            NativeStageRequest::new(
                stage.clone(),
                NativeStageOperation::AcousticOnly {
                    pcm,
                    acoustic,
                    anchor_kind: input.anchor_kind,
                    subtitle_json: serde_json::to_string(&input.subtitle)
                        .map_err(|_| not_sent("silero_invalid_anchors"))?,
                },
            )
            .map_err(not_sent)?
        }
    };
    let driver = NativeStageDriver::new(
        provider.stages.clone(),
        provider.queue.clone(),
        deferred_stage_port(platform.clone()),
        &provider.config.job_root.join("native"),
        format!("semantic-acoustic-v1:{}", provider.job.command.request_id),
    )
    .map_err(|_| not_sent("silero_storage_unavailable"))?;
    let result = driver
        .run_with_admission(
            &provider.job,
            request,
            provider.cancellation.clone(),
            |record| {
                let processes = platform
                    .processes()
                    .map_err(|_| NativeDriverError::InvalidRequest)?;
                provider
                    .stages
                    .bind_execution_process(&record.key, record.revision, &processes)
                    .map_err(|_| NativeDriverError::Storage)?;
                Ok(())
            },
        )
        .map_err(|error| match error {
            NativeDriverError::Cancelled => ProviderError::Cancelled,
            _ => ProviderError::Ambiguous {
                task_ref: provider.job.command.request_id.clone(),
            },
        })?;
    if let Some(raw) = result.raw {
        return Ok(raw);
    }
    if result.outcome == NativeOutcome::Cancelled {
        return Err(ProviderError::Cancelled);
    }
    Err(not_sent("silero_stage_failed"))
}
pub(super) fn decode(
    provider: &OfflineCtcProvider,
    input: &LocalAcousticRequest,
    raw: &[u8],
) -> Result<Vec<u8>, String> {
    let id = id(provider, input).map_err(|_| "silero_source_changed")?;
    let record = record(provider, &id)
        .map_err(|_| "silero_stage_unavailable")?
        .ok_or("silero_stage_missing")?;
    let original = provider
        .stages
        .raw(&record.key)
        .map_err(|_| "silero_original_unavailable")?
        .ok_or("silero_original_missing")?;
    let artifact = record.artifact.as_ref().ok_or("silero_artifact_missing")?;
    if record.state != NativeStageState::Stopped
        || original != raw
        || artifact.file.sha256 != content_hash(raw)
        || artifact.file.byte_len != raw.len() as u64
    {
        return Err("silero_original_changed".into());
    }
    let report: crate::native_semantic_audio::AcousticArtifact =
        serde_json::from_slice(raw).map_err(|_| "silero_invalid_artifact")?;
    if report.key != record.key || report.request != record.request {
        return Err("silero_permit_changed".into());
    }
    let NativeStageOperation::AcousticOnly {
        acoustic,
        subtitle_json,
        pcm,
        anchor_kind,
    } = &record.request.operation
    else {
        return Err("silero_operation_changed".into());
    };
    if anchor_kind != &input.anchor_kind
        || serde_json::to_string(&input.subtitle).ok().as_ref() != Some(subtitle_json)
    {
        return Err("silero_anchors_changed".into());
    }
    if let Some(boundaries) = &report.boundaries {
        let duration = linewise_media::ctc_evaluation::duration_ms(
            input.scope.end_frame - input.scope.start_frame,
            input.scope.sample_rate_hz,
        );
        boundaries
            .validate(duration.saturating_add(1))
            .map_err(str::to_owned)?;
        if report.reason.is_some()
            || boundaries.model_sha256 != acoustic.model.sha256
            || boundaries.policy != acoustic.policy
            || boundaries.sentences.len() != input.subtitle.cues.len()
            || boundaries
                .sentences
                .iter()
                .zip(&input.subtitle.cues)
                .any(|(range, cue)| {
                    range.evidence.start_ms != cue.start_ms || range.evidence.end_ms != cue.end_ms
                })
        {
            return Err("silero_evidence_changed".into());
        }
    } else if report.reason.as_ref().is_none_or(|s| s.is_empty()) {
        return Err("silero_failure_missing".into());
    }
    let _ = pcm;
    serde_json::to_vec(&LocalAcousticResponse {
        source_hash: input.source_hash.clone(),
        scope: input.scope.clone(),
        boundaries: report.boundaries,
        reason: report.reason,
    })
    .map_err(|_| "silero_response_encoding_failed".into())
}
