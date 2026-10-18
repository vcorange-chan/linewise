//! Silero recurrent ONNX inference on the existing global 16kHz PCM lattice.
//! Explicit local files only. Uses the same ORT loader and cancellation as CTC.
use crate::{
    alignment::AlignmentResponse,
    checksum::file_sha256,
    ctc_onnx::{initialize_runtime, CtcCancellation, OnnxCtcError, Result},
    ctc_pcm::Pcm16kReader,
    process::ProcessControl,
};
use linewise_core::{
    acoustic_boundary::{
        self, AcousticBoundaries, BoundaryIssue, BoundaryPolicy, SentencePlaybackRange, TimeRange,
        VadFrame,
    },
    Subtitle,
};
use ort::{
    session::{run_options::RunOptions, Session},
    value::TensorRef,
};
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

pub const VAD_RECIPE: &str = "silero-onnx-16k-512-context64-state2x1x128-v1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SileroConfig {
    pub model_path: PathBuf,
    pub model_sha256: String,
    #[serde(default)]
    pub policy: BoundaryPolicy,
}

fn ort_error(_error: ort::Error) -> OnnxCtcError {
    OnnxCtcError::Invalid("silero_onnx_runtime_failed")
}
fn invalid<T>(code: &'static str) -> Result<T> {
    Err(OnnxCtcError::Invalid(code))
}
fn frame_input(context: &[f32; 64], samples: &[f32]) -> Result<[f32; 576]> {
    if samples.is_empty() || samples.len() > 512 || samples.iter().any(|v| !v.is_finite()) {
        return invalid("silero_invalid_frame");
    }
    let mut input = [0f32; 576];
    input[..64].copy_from_slice(context);
    input[64..64 + samples.len()].copy_from_slice(samples);
    Ok(input)
}

/// One shared native response tail for platform transports. Completed CTC bytes
/// are durably retained before parsing, refinement or cancellation handling.
pub fn refine_alignment_raw(
    runtime_library: &Path,
    config: &SileroConfig,
    audio: &Path,
    ctc_raw: &[u8],
    evidence_path: &Path,
    cancel: &CtcCancellation,
) -> Result<Vec<u8>> {
    refine_saved_alignment(ctc_raw, evidence_path, config, |subtitle| {
        refine_audio(runtime_library, config, audio, subtitle, cancel)
    })
}

fn refine_saved_alignment(
    raw: &[u8],
    evidence_path: &Path,
    config: &SileroConfig,
    refine: impl FnOnce(&Subtitle) -> Result<AcousticBoundaries>,
) -> Result<Vec<u8>> {
    let partial = evidence_path.with_extension("ctc.part");
    let mut evidence = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&partial)?;
    evidence.write_all(raw)?;
    evidence.sync_all()?;
    drop(evidence);
    std::fs::hard_link(&partial, evidence_path)?;
    let _ = std::fs::remove_file(partial);
    let mut response: AlignmentResponse = serde_json::from_slice(raw)?;
    if let Some(subtitle) = response.subtitle.as_ref() {
        response.acoustic_boundaries = Some(match refine(subtitle) {
            Ok(boundaries) => boundaries,
            Err(error) => {
                response.reason = Some(error.code().into());
                AcousticBoundaries {
                    recipe: format!(
                        "{}:unavailable:{}",
                        acoustic_boundary::BOUNDARY_RECIPE,
                        error.code()
                    ),
                    model_sha256: config.model_sha256.clone(),
                    policy: config.policy,
                    sentences: subtitle
                        .cues
                        .iter()
                        .map(|cue| {
                            let evidence = TimeRange {
                                start_ms: cue.start_ms,
                                end_ms: cue.end_ms,
                            };
                            SentencePlaybackRange {
                                evidence,
                                playback: evidence,
                                issues: vec![BoundaryIssue::AcousticUnavailable],
                            }
                        })
                        .collect(),
                }
            }
        });
    }
    serde_json::to_vec(&response).map_err(OnnxCtcError::Json)
}

/// CTC Session must have returned before this function is entered. A missing VAD
/// is an explicit optional capability; it never silently starts Python/downloads.
pub fn refine_audio(
    runtime_library: &Path,
    config: &SileroConfig,
    audio: &Path,
    subtitle: &Subtitle,
    cancel: &CtcCancellation,
) -> Result<AcousticBoundaries> {
    cancel.check()?;
    config.policy.validate().map_err(OnnxCtcError::Invalid)?;
    let control = ProcessControl::from_shared_cancel(cancel.shared_flag());
    if file_sha256(&config.model_path, &control).map_err(media_error)? != config.model_sha256 {
        return invalid("silero_model_identity_changed");
    }
    initialize_runtime(runtime_library)?;
    cancel.check()?;
    let mut session = Session::builder()
        .map_err(ort_error)?
        .with_intra_threads(1)
        .map_err(ort_error)?
        .with_inter_threads(1)
        .map_err(ort_error)?
        .commit_from_file(&config.model_path)
        .map_err(ort_error)?;
    cancel.check()?;
    if session.inputs.len() != 3
        || session.outputs.len() != 2
        || !["input", "state", "sr"]
            .iter()
            .all(|name| session.inputs.iter().any(|v| v.name == *name))
        || !["output", "stateN"]
            .iter()
            .all(|name| session.outputs.iter().any(|v| v.name == *name))
    {
        return invalid("silero_runtime_io_mismatch");
    }
    let mut reader = Pcm16kReader::open(audio).map_err(media_error)?;
    let total = reader.frames();
    if total == 0 || total > 14_400 * 16_000 {
        return invalid("silero_audio_duration_unsupported");
    }
    let mut state = [0f32; 256];
    let mut context = [0f32; 64];
    let mut frames = Vec::with_capacity(total.div_ceil(512) as usize);
    let mut start = 0;
    while start < total {
        cancel.check()?;
        // Read chunks aligned to 512 so state crosses file-read windows exactly.
        let end = (start + 512 * 32).min(total);
        let block = reader
            .read_window(start, end, &control)
            .map_err(media_error)?;
        for (index, samples) in block.chunks(512).enumerate() {
            cancel.check()?;
            let input = frame_input(&context, samples)?;
            let rate = [16_000i64];
            let input_tensor =
                TensorRef::from_array_view(([1usize, 576], &input[..])).map_err(ort_error)?;
            let state_tensor =
                TensorRef::from_array_view(([2usize, 1, 128], &state[..])).map_err(ort_error)?;
            let rate_tensor =
                TensorRef::from_array_view((Vec::<usize>::new(), &rate[..])).map_err(ort_error)?;
            let options = Arc::new(RunOptions::new().map_err(ort_error)?);
            let registration = cancel.register(options.clone())?;
            let outputs = match session.run_with_options(
                ort::inputs!["input"=>input_tensor,"state"=>state_tensor,"sr"=>rate_tensor],
                &options,
            ) {
                Ok(outputs) => outputs,
                Err(_) if cancel.is_cancelled() => return Err(OnnxCtcError::Cancelled),
                Err(error) => return Err(ort_error(error)),
            };
            let (shape, probabilities) = outputs["output"]
                .try_extract_tensor::<f32>()
                .map_err(ort_error)?;
            if shape.as_ref() != [1, 1]
                || probabilities.len() != 1
                || !probabilities[0].is_finite()
                || !(0.0..=1.0).contains(&probabilities[0])
            {
                return invalid("silero_probability_invalid");
            }
            let probability = probabilities[0];
            let (shape, next_state) = outputs["stateN"]
                .try_extract_tensor::<f32>()
                .map_err(ort_error)?;
            if shape.as_ref() != [2, 1, 128]
                || next_state.len() != 256
                || next_state.iter().any(|v| !v.is_finite())
            {
                return invalid("silero_state_invalid");
            }
            state.copy_from_slice(next_state);
            context.copy_from_slice(&input[512..]);
            let sample_start = start + index as u64 * 512;
            let sample_end = sample_start + samples.len() as u64;
            frames.push(VadFrame {
                start_ms: sample_start / 16,
                end_ms: sample_end.div_ceil(16),
                speech_probability: probability,
            });
            drop(outputs);
            drop(registration);
        }
        start = end;
    }
    // All inference is complete. A late cancel cannot erase completed evidence;
    // bounded identity verification still rejects concurrent model replacement.
    if file_sha256(&config.model_path, &ProcessControl::default()).map_err(media_error)?
        != config.model_sha256
    {
        return invalid("silero_model_identity_changed");
    }
    let anchors = subtitle
        .cues
        .iter()
        .map(|cue| {
            if cue.words.is_empty() {
                return Err(OnnxCtcError::Invalid("silero_requires_word_anchors"));
            }
            Ok(TimeRange {
                start_ms: cue.start_ms,
                end_ms: cue.end_ms,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let sentences = acoustic_boundary::refine(&anchors, &frames, total.div_ceil(16), config.policy)
        .map_err(OnnxCtcError::Invalid)?;
    Ok(AcousticBoundaries {
        recipe: format!("{VAD_RECIPE}:{}", acoustic_boundary::BOUNDARY_RECIPE),
        model_sha256: config.model_sha256.clone(),
        policy: config.policy,
        sentences,
    })
}

fn media_error(error: crate::MediaError) -> OnnxCtcError {
    match error {
        crate::MediaError::Cancelled => OnnxCtcError::Cancelled,
        crate::MediaError::Io(error) => OnnxCtcError::Io(error),
        crate::MediaError::Invalid(code) => OnnxCtcError::Invalid(code),
        _ => OnnxCtcError::Invalid("silero_pcm_read_failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn evidence_path() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/vad-contracts");
        std::fs::create_dir_all(&directory).unwrap();
        directory.join(format!(
            "{}-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ))
    }
    #[test]
    fn cancelled_refinement_keeps_completed_ctc_raw_and_original_word_evidence() {
        let raw = br#"{"status":"aligned","reason":null,"subtitle":{"lang":"en","cues":[{"id":0,"start_ms":100,"end_ms":500,"text":"Hello.","words":[{"start_ms":100,"end_ms":500,"text":"Hello","confidence":0.9}]}]}}"#;
        let path = evidence_path();
        let cancel = CtcCancellation::new();
        cancel.cancel().unwrap();
        let output = refine_alignment_raw(
            Path::new("missing-runtime"),
            &SileroConfig {
                model_path: "missing-model".into(),
                model_sha256: "a".repeat(64),
                policy: Default::default(),
            },
            Path::new("missing-audio"),
            raw,
            &path,
            &cancel,
        )
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), raw);
        let response: AlignmentResponse = serde_json::from_slice(&output).unwrap();
        assert_eq!(response.status, crate::alignment::AlignmentStatus::Aligned);
        assert_eq!(response.reason.as_deref(), Some("cancelled"));
        let original = response.subtitle.unwrap();
        assert_eq!(original.cues[0].words[0].start_ms, 100);
        let boundaries = response.acoustic_boundaries.unwrap();
        assert_eq!(
            boundaries.sentences[0].evidence,
            boundaries.sentences[0].playback
        );
        assert_eq!(
            boundaries.sentences[0].issues,
            vec![BoundaryIssue::AcousticUnavailable]
        );
        assert!(cancel.is_cancelled());
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn invalid_ctc_response_is_retained_before_any_parse_failure() {
        let path = evidence_path();
        let raw = b"invalid but retained CTC output";
        let config = SileroConfig {
            model_path: "unused".into(),
            model_sha256: "a".repeat(64),
            policy: Default::default(),
        };
        assert!(refine_saved_alignment(raw, &path, &config, |_| panic!(
            "must not infer on invalid raw"
        ))
        .is_err());
        assert_eq!(std::fs::read(&path).unwrap(), raw);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn frames_keep_last_64_samples_and_pad_only_the_final_tail() {
        let samples = (0..512).map(|n| n as f32 / 512.0).collect::<Vec<_>>();
        let first = frame_input(&[0.0; 64], &samples).unwrap();
        assert_eq!(&first[..64], &[0.0; 64]);
        assert_eq!(&first[64..], &samples);
        let mut context = [0.0; 64];
        context.copy_from_slice(&first[512..]);
        let tail = frame_input(&context, &[0.25, -0.25]).unwrap();
        assert_eq!(&tail[..64], &samples[448..]);
        assert_eq!(&tail[64..66], &[0.25, -0.25]);
        assert!(tail[66..].iter().all(|v| *v == 0.0));
    }
    #[test]
    fn invalid_frame_is_not_sent_to_native_inference() {
        assert!(frame_input(&[0.0; 64], &[]).is_err());
        assert!(frame_input(&[0.0; 64], &[0.0; 513]).is_err());
        assert!(frame_input(&[0.0; 64], &[f32::NAN]).is_err());
    }
    #[test]
    fn pre_cancel_does_not_touch_model_runtime_or_pcm() {
        let cancel = CtcCancellation::new();
        cancel.cancel().unwrap();
        let error = refine_audio(
            Path::new("missing-runtime"),
            &SileroConfig {
                model_path: "missing-model".into(),
                model_sha256: "0".repeat(64),
                policy: BoundaryPolicy::default(),
            },
            Path::new("missing-audio"),
            &Subtitle {
                lang: "en".into(),
                cues: vec![],
            },
            &cancel,
        )
        .unwrap_err();
        assert!(matches!(error, OnnxCtcError::Cancelled));
    }
}
