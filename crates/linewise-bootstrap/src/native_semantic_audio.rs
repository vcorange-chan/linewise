//! Native V5 completion is a transport bridge into the existing course pipeline.
//! No second queue, grouping, alignment, retry or publication rules live here.
use linewise_app::{
    audio_import::{LocalAsrRequest, ProcessAudioRequest},
    contract::CommandResult,
    App, AppError,
};
use linewise_core::{
    course_batches::CourseBatchPolicy,
    native_stage::{NativeFileRef, NativeStageRecord},
    processing_queue::ProcessingJob,
};
use linewise_media::{checksum::file_sha256, process::ProcessControl, wav};
use linewise_providers::transport::RawProvider;
use std::{path::PathBuf, sync::Arc};

/// Android and desktop publish the same permit-bound complete-evidence format.
/// This shim leaves the historically hashed encoder source unchanged.
pub fn encode_complete_words(
    permit: &NativeStageRecord,
    strict: Vec<u8>,
    report: Option<linewise_media::ctc_evaluation::CompleteAlignmentEvaluation>,
    failure: Option<String>,
) -> Result<Vec<u8>, serde_json::Error> {
    crate::native_alignment_report::encode(permit, strict, report, failure)
}

/// Android uses the same complete observation and immutable V2 report as Windows.
/// The CTC session must already have returned before this transport tail starts.
// Parameters carry the already-frozen native permit/CTC original and its
// independent acoustic execution context; keep this transport exception local.
#[cfg(feature = "factory-native-ctc")]
#[allow(clippy::too_many_arguments)]
pub fn encode_sentence_boundaries(
    permit: &NativeStageRecord,
    runtime_recipe: String,
    runtime: &std::path::Path,
    pcm: &std::path::Path,
    strict: Vec<u8>,
    complete: Option<linewise_media::ctc_evaluation::CompleteAlignmentEvaluation>,
    failure: Option<String>,
    cancel: &linewise_media::ctc_onnx::CtcCancellation,
) -> Result<Vec<u8>, String> {
    use crate::native_sentence_boundary_report::ObservationFailure;
    use linewise_media::ctc_onnx::OnnxCtcError;
    let linewise_core::native_stage::NativeStageOperation::Align {
        acoustic: Some(acoustic),
        ..
    } = &permit.request.operation
    else {
        return Err("sentence_boundary_v2_vad_missing".into());
    };
    let mut observation_failure = None;
    let observation = if let Some(complete) = &complete {
        match linewise_media::vad_onnx::observe_audio(
            runtime,
            &linewise_media::vad_onnx::SileroConfig {
                model_path: acoustic.model.path.clone().into(),
                model_sha256: acoustic.model.sha256.clone(),
                policy: acoustic.policy,
            },
            pcm,
            &complete.binding.pcm,
            cancel,
        ) {
            Ok(value) => Some(value),
            Err(error) => {
                observation_failure = Some(match error {
                    OnnxCtcError::Cancelled => ObservationFailure::Cancelled,
                    OnnxCtcError::Invalid(code)
                        if crate::native_sentence_boundary_report::optional_observation_failure(
                            code,
                        ) =>
                    {
                        ObservationFailure::Unavailable(code.into())
                    }
                    other => ObservationFailure::Fatal(other.code().into()),
                });
                None
            }
        }
    } else {
        None
    };
    crate::native_sentence_boundary_report::encode(
        permit,
        runtime_recipe,
        strict,
        complete,
        observation,
        failure,
        observation_failure,
    )
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AcousticArtifact {
    pub key: linewise_core::native_stage::NativeStageKey,
    pub request: linewise_core::native_stage::NativeStageRequest,
    pub boundaries: Option<linewise_core::acoustic_boundary::AcousticBoundaries>,
    pub reason: Option<String>,
}

/// Only Silero is loaded. Both platform transports use the same native call and
/// immutable permit envelope; failure cannot fabricate completed refinement.
#[cfg(feature = "factory-native-ctc")]
pub fn acoustic_only_raw(
    runtime: &std::path::Path,
    permit: &NativeStageRecord,
    cancel: &linewise_media::ctc_onnx::CtcCancellation,
) -> Result<Vec<u8>, linewise_media::ctc_onnx::OnnxCtcError> {
    acoustic_only_raw_with_refiner(permit, cancel, |audio, config, subtitle, kind, cancel| {
        let refine = match kind {
            linewise_core::native_stage::NativeAcousticAnchorKind::SourceWords => {
                linewise_media::vad_onnx::refine_audio
            }
            linewise_core::native_stage::NativeAcousticAnchorKind::SourceEnvelopes => {
                linewise_media::vad_onnx::refine_source_envelopes_audio
            }
        };
        refine(runtime, config, audio, subtitle, cancel)
    })
}

/// Reusable platform-owned VAD session injection. Permit, source identity and
/// immutable artifact checks remain outside the borrowed runtime callback.
#[cfg(feature = "factory-native-ctc")]
pub fn acoustic_only_raw_with_refiner<F>(
    permit: &NativeStageRecord,
    cancel: &linewise_media::ctc_onnx::CtcCancellation,
    mut refine: F,
) -> Result<Vec<u8>, linewise_media::ctc_onnx::OnnxCtcError>
where
    F: FnMut(
        &std::path::Path,
        &linewise_media::vad_onnx::SileroConfig,
        &linewise_core::Subtitle,
        linewise_core::native_stage::NativeAcousticAnchorKind,
        &linewise_media::ctc_onnx::CtcCancellation,
    ) -> Result<
        linewise_core::acoustic_boundary::AcousticBoundaries,
        linewise_media::ctc_onnx::OnnxCtcError,
    >,
{
    use linewise_media::ctc_onnx::OnnxCtcError;
    let linewise_core::native_stage::NativeStageOperation::AcousticOnly {
        pcm,
        acoustic,
        subtitle_json,
        anchor_kind,
    } = &permit.request.operation
    else {
        return Err(OnnxCtcError::Invalid("silero_invalid_permit"));
    };
    if cancel.is_cancelled() || permit.cancel_requested {
        return Err(OnnxCtcError::Cancelled);
    }
    if permit.validate().is_err() {
        return Err(OnnxCtcError::Invalid("silero_invalid_permit"));
    }
    let control = ProcessControl::default();
    let audio = std::path::Path::new(&pcm.path);
    if std::fs::metadata(audio)?.len() != pcm.byte_len
        || file_sha256(audio, &control)
            .map_err(|_| OnnxCtcError::Invalid("silero_pcm_identity_changed"))?
            != pcm.sha256
    {
        return Err(OnnxCtcError::Invalid("silero_pcm_identity_changed"));
    }
    let subtitle = serde_json::from_str(subtitle_json)?;
    let config = linewise_media::vad_onnx::SileroConfig {
        model_path: acoustic.model.path.clone().into(),
        model_sha256: acoustic.model.sha256.clone(),
        policy: acoustic.policy,
    };
    let (boundaries, reason) = match refine(audio, &config, &subtitle, *anchor_kind, cancel) {
        Ok(value) => (Some(value), None),
        Err(OnnxCtcError::Cancelled) => return Err(OnnxCtcError::Cancelled),
        Err(OnnxCtcError::Invalid(code))
            if crate::native_sentence_boundary_report::optional_observation_failure(code)
                || code == "silero_requires_word_anchors" =>
        {
            (None, Some(code.to_owned()))
        }
        Err(error) => return Err(error),
    };
    if cancel.is_cancelled() {
        return Err(OnnxCtcError::Cancelled);
    }
    if std::fs::metadata(audio)?.len() != pcm.byte_len
        || file_sha256(audio, &control)
            .map_err(|_| OnnxCtcError::Invalid("silero_pcm_identity_changed"))?
            != pcm.sha256
    {
        return Err(OnnxCtcError::Invalid("silero_pcm_identity_changed"));
    }
    serde_json::to_vec(&AcousticArtifact {
        key: permit.key.clone(),
        request: permit.request.clone(),
        boundaries,
        reason,
    })
    .map_err(OnnxCtcError::Json)
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn complete(
    app: &mut App,
    request: crate::speech::AudioFileRequest,
    pcm: NativeFileRef,
    asr: Arc<dyn RawProvider>,
    job: &ProcessingJob,
    origin_hash: String,
    media_root: PathBuf,
    source_media: PathBuf,
    now_ms: i64,
    alignment: Arc<dyn RawProvider>,
) -> Result<CommandResult, AppError> {
    app.check_cancelled()?;
    if request.idempotency_key != job.command.request_id {
        return Err(AppError::Invalid("native semantic parent changed".into()));
    }
    let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
    let (tx, rx) = futures_channel::oneshot::channel();
    std::thread::Builder::new()
        .name("linewise-native-semantic-pcm".into())
        .spawn(move || {
            let result = (|| {
                let path = std::fs::canonicalize(&pcm.path)
                    .map_err(|_| "native PCM unavailable".to_owned())?;
                let info = wav::inspect(&path).map_err(|e| e.to_string())?;
                let duration = info.duration_ms();
                if duration == 0 || duration > 14_400_000 {
                    return Err("audio must be at most four hours".into());
                }
                let hash = file_sha256(&path, &control).map_err(|e| e.to_string())?;
                if hash != pcm.sha256 {
                    return Err("native semantic PCM changed".into());
                }
                Ok((path, hash, duration))
            })();
            let _ = tx.send(result);
        })
        .map_err(|_| AppError::Invalid("cannot inspect native semantic PCM".into()))?;
    let (path, source_hash, media_duration_ms) = rx
        .await
        .map_err(|_| AppError::Invalid("native semantic PCM inspection interrupted".into()))?
        .map_err(AppError::Invalid)?;
    let request = ProcessAudioRequest {
        idempotency_key: request.idempotency_key,
        audio_path: path.to_string_lossy().into_owned(),
        source_hash,
        origin_hash: Some(origin_hash),
        language: request.language,
        media_duration_ms,
    };
    let history = app
        .processing_queue_repo()
        .text_failure_resolutions(&job.command.request_id)?;
    if let Some(resolution) = history.last() {
        let logical = LocalAsrRequest {
            operation: "transcribe_audio".into(),
            audio_path: request.audio_path.clone(),
            source_hash: request.source_hash.clone(),
            language: request.language.clone(),
        };
        let bytes = serde_json::to_vec(&logical).map_err(|e| AppError::Invalid(e.to_string()))?;
        let excluded = linewise_app::local_request_identity_candidates(asr.identity(), &bytes)?
            .into_iter()
            .map(|(task, _)| task)
            .collect();
        app.enable_course_batch_stages(CourseBatchPolicy::TenMinuteOriginalV1)?;
        let mut recovered = app.text_failure_execution_context(&history, excluded)?;
        return crate::course_batch_pipeline::run_recorded(
            &mut recovered,
            request,
            asr,
            job,
            Some(resolution),
            &media_root,
            &source_media,
            now_ms,
            Some(alignment),
        )
        .await;
    }
    if let Some(policy) =
        crate::processing_queue::course_batch_policy_for_job(job).map_err(AppError::Invalid)?
    {
        app.enable_course_batch_stages(policy)?;
        return crate::course_batch_pipeline::run(
            app,
            request,
            asr,
            job,
            policy,
            &media_root,
            &source_media,
            now_ms,
            Some(alignment),
        )
        .await;
    }
    app.enable_course_batch_stages(CourseBatchPolicy::TenMinuteOriginalV1)?;
    crate::course_batch_pipeline::run_recorded(
        app,
        request,
        asr,
        job,
        None,
        &media_root,
        &source_media,
        now_ms,
        Some(alignment),
    )
    .await
}

#[cfg(all(test, feature = "factory-native-ctc"))]
mod acoustic_refiner_tests {
    use super::*;
    use linewise_core::{cachekey::content_hash, native_stage::*, processing_queue::WorkerLease};
    use linewise_media::ctc_onnx::{CtcCancellation, OnnxCtcError};
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Fixture {
        root: PathBuf,
        permit: NativeStageRecord,
    }
    impl Fixture {
        fn new() -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let root = std::env::var_os("CARGO_TARGET_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join(format!(
                    "acoustic-refiner-{}-{}",
                    std::process::id(),
                    SEQ.fetch_add(1, Ordering::Relaxed)
                ));
            std::fs::create_dir_all(&root).unwrap();
            let root = root.canonicalize().unwrap();
            let audio = root.join("pcm.wav");
            std::fs::write(&audio, b"immutable PCM identity fixture").unwrap();
            let pcm = NativeFileRef {
                path: audio.to_str().unwrap().into(),
                sha256: file_sha256(&audio, &ProcessControl::default()).unwrap(),
                byte_len: std::fs::metadata(&audio).unwrap().len(),
            };
            let subtitle = linewise_core::Subtitle {
                lang: "en".into(),
                cues: vec![linewise_core::SubtitleCue {
                    id: 0,
                    start_ms: 0,
                    end_ms: 1000,
                    end_estimated: false,
                    text: "hello".into(),
                    words: vec![],
                }],
            };
            let request = NativeStageRequest::new(
                content_hash(b"acoustic fixture"),
                NativeStageOperation::AcousticOnly {
                    pcm: pcm.clone(),
                    acoustic: NativeAcousticConfig {
                        model: pcm,
                        policy: Default::default(),
                    },
                    subtitle_json: serde_json::to_string(&subtitle).unwrap(),
                    anchor_kind: NativeAcousticAnchorKind::SourceEnvelopes,
                },
            )
            .unwrap();
            let key = NativeStageKey {
                request_id: "019a0000-0000-7000-8000-000000000998".into(),
                worker: WorkerLease {
                    owner_id: "acoustic-fixture".into(),
                    term: 1,
                },
                generation: 1,
                stage_id: request.stage_id.clone(),
                attempt: 1,
                request_hash: request.request_hash.clone(),
                broker_session: "acoustic-fixture".into(),
            };
            let permit = NativeStageRecord {
                key,
                request,
                output_path: root.join("artifact.json").to_str().unwrap().into(),
                state: NativeStageState::Running,
                revision: 1,
                cancel_requested: false,
                artifact: None,
                stop: None,
            };
            permit.validate().unwrap();
            Self { root, permit }
        }
        fn audio(&self) -> PathBuf {
            self.root.join("pcm.wav")
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.audio());
            let _ = std::fs::remove_dir(&self.root);
        }
    }
    #[test]
    fn acoustic_refiner_called_once_and_keeps_safe_optional_marker() {
        let fixture = Fixture::new();
        let mut calls = 0;
        let raw = acoustic_only_raw_with_refiner(
            &fixture.permit,
            &CtcCancellation::new(),
            |audio, _, subtitle, kind, _| {
                calls += 1;
                assert_eq!(audio, fixture.audio());
                assert_eq!(subtitle.cues[0].text, "hello");
                assert_eq!(kind, NativeAcousticAnchorKind::SourceEnvelopes);
                Err(OnnxCtcError::Invalid("silero_requires_word_anchors"))
            },
        )
        .unwrap();
        assert_eq!(calls, 1);
        let artifact: AcousticArtifact = serde_json::from_slice(&raw).unwrap();
        assert_eq!(artifact.key, fixture.permit.key);
        assert_eq!(artifact.request, fixture.permit.request);
        assert!(artifact.boundaries.is_none());
        assert_eq!(
            artifact.reason.as_deref(),
            Some("silero_requires_word_anchors")
        );
    }
    #[test]
    fn acoustic_refiner_rejects_changed_pcm_and_permit_before_callback() {
        let mut fixture = Fixture::new();
        let mut calls = 0;
        fixture.permit.key.request_hash = content_hash(b"changed");
        let result = acoustic_only_raw_with_refiner(
            &fixture.permit,
            &CtcCancellation::new(),
            |_, _, _, _, _| {
                calls += 1;
                Err(OnnxCtcError::Invalid("unknown"))
            },
        );
        assert_eq!(result.unwrap_err().code(), "silero_invalid_permit");
        fixture.permit.key.request_hash = fixture.permit.request.request_hash.clone();
        std::fs::write(fixture.audio(), b"changed PCM").unwrap();
        let result = acoustic_only_raw_with_refiner(
            &fixture.permit,
            &CtcCancellation::new(),
            |_, _, _, _, _| {
                calls += 1;
                Err(OnnxCtcError::Invalid("unknown"))
            },
        );
        assert_eq!(result.unwrap_err().code(), "silero_pcm_identity_changed");
        assert_eq!(calls, 0);
    }
    #[test]
    fn acoustic_refiner_cancellation_unknown_and_pcm_changes_stay_strict() {
        for code in [
            "silero_model_changed",
            "silero_pcm_identity_changed",
            "unknown",
        ] {
            let fixture = Fixture::new();
            let result = acoustic_only_raw_with_refiner(
                &fixture.permit,
                &CtcCancellation::new(),
                |_, _, _, _, _| Err(OnnxCtcError::Invalid(code)),
            );
            assert_eq!(result.unwrap_err().code(), code);
        }
        let fixture = Fixture::new();
        let cancel = CtcCancellation::new();
        let result =
            acoustic_only_raw_with_refiner(&fixture.permit, &cancel, |_, _, _, _, cancel| {
                cancel.cancel().unwrap();
                Err(OnnxCtcError::Invalid("silero_requires_word_anchors"))
            });
        assert_eq!(result.unwrap_err().code(), "cancelled");
        let result = acoustic_only_raw_with_refiner(
            &fixture.permit,
            &CtcCancellation::new(),
            |audio, _, _, _, _| {
                std::fs::write(audio, b"changed inside callback").unwrap();
                Err(OnnxCtcError::Invalid("silero_requires_word_anchors"))
            },
        );
        assert_eq!(result.unwrap_err().code(), "silero_pcm_identity_changed");
    }
}
