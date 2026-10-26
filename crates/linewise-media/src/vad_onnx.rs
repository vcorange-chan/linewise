//! Silero recurrent ONNX inference on the existing global 16kHz PCM lattice.
//! Explicit local files only. Uses the same ORT loader and cancellation as CTC.
use crate::{
    alignment::AlignmentResponse,
    checksum::file_sha256,
    ctc_evaluation::EvaluationPcmBinding,
    ctc_onnx::{initialize_runtime, CtcCancellation, EvaluationPcmSource, OnnxCtcError, Result},
    ctc_pcm::Pcm16kReader,
    process::ProcessControl,
    vad_observation::{SileroObservation, VadSampleFrame, OBSERVATION_RECIPE},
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

pub use crate::vad_observation::VAD_RECIPE;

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

/// Retain and parse completed CTC evidence before the caller borrows/opens its
/// reusable refiner. Failed model loading therefore keeps the same sidecar and
/// optional-acoustic fallback as the legacy wrapper; absent subtitles do no work.
pub fn refine_alignment_raw_with_refiner(
    raw: &[u8],
    ctc_original: &Path,
    config: &SileroConfig,
    refine: impl FnOnce(&Subtitle) -> Result<AcousticBoundaries>,
) -> Result<Vec<u8>> {
    refine_saved_alignment(raw, ctc_original, config, refine)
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

/// A caller-owned, sequential Silero model session. Model/runtime identity and
/// I/O are verified on open; no audio-dependent recurrent state is retained here.
/// The owner must key any observation cache by the exact PCM, model, policy,
/// resampler/sample format and runtime identities, rather than by target rows.
pub struct SileroRuntime {
    session: Session,
    config: SileroConfig,
    runtime_sha256: String,
}

impl SileroRuntime {
    pub fn open(
        runtime_library: &Path,
        config: &SileroConfig,
        cancel: &CtcCancellation,
    ) -> Result<Self> {
        cancel.check()?;
        let control = ProcessControl::from_shared_cancel(cancel.shared_flag());
        if file_sha256(&config.model_path, &control).map_err(media_error)? != config.model_sha256 {
            return invalid("silero_model_identity_changed");
        }
        let runtime_sha256 = initialize_runtime(runtime_library)?;
        cancel.check()?;
        let session = Session::builder()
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
        // Bound model replacement during session construction once per open.
        // Subsequent observations use this already-loaded immutable model.
        if file_sha256(&config.model_path, &control).map_err(media_error)? != config.model_sha256 {
            return invalid("silero_model_identity_changed");
        }
        Ok(Self {
            session,
            config: config.clone(),
            runtime_sha256,
        })
    }

    pub fn config(&self) -> &SileroConfig {
        &self.config
    }

    pub fn runtime_sha256(&self) -> &str {
        &self.runtime_sha256
    }

    /// Retain the completed CTC original before parsing or refining it with
    /// this already-open model session. Uses the same fallback and evidence
    /// ordering as the free compatibility wrapper.
    pub fn refine_alignment_raw(
        &mut self,
        audio: &Path,
        raw: &[u8],
        ctc_original: &Path,
        cancel: &CtcCancellation,
    ) -> Result<Vec<u8>> {
        let config = self.config.clone();
        refine_saved_alignment(raw, ctc_original, &config, |subtitle| {
            self.refine_audio(audio, subtitle, cancel)
        })
    }

    /// Historical word-anchor refinement, with the unchanged V1 sample/time
    /// projection. This reuses only the model session, never an audio's state.
    pub fn refine_audio(
        &mut self,
        audio: &Path,
        subtitle: &Subtitle,
        cancel: &CtcCancellation,
    ) -> Result<AcousticBoundaries> {
        cancel.check()?;
        self.config
            .policy
            .validate()
            .map_err(OnnxCtcError::Invalid)?;
        let observed =
            self.infer_samples(Pcm16kReader::open(audio).map_err(media_error)?, cancel)?;
        legacy_boundaries(
            &self.config,
            subtitle,
            observed.output_samples_16k,
            &observed.frames,
        )
    }

    /// Explicit coarse-envelope refinement, retaining the legacy V1 projection
    /// and original cue evidence without inventing word timestamps.
    pub fn refine_source_envelopes_audio(
        &mut self,
        audio: &Path,
        subtitle: &Subtitle,
        cancel: &CtcCancellation,
    ) -> Result<AcousticBoundaries> {
        cancel.check()?;
        self.config
            .policy
            .validate()
            .map_err(OnnxCtcError::Invalid)?;
        let observed =
            self.infer_samples(Pcm16kReader::open(audio).map_err(media_error)?, cancel)?;
        let anchors = subtitle
            .cues
            .iter()
            .map(|cue| TimeRange {
                start_ms: cue.start_ms,
                end_ms: cue.end_ms,
            })
            .collect::<Vec<_>>();
        legacy_ranges(
            &self.config,
            &anchors,
            observed.output_samples_16k,
            &observed.frames,
        )
    }

    /// Observe one complete original PCM binding. Every call resets state,
    /// context and accumulated probabilities, including after a failed/cancelled
    /// previous call. The cancellation registration belongs only to each run.
    pub fn observe_audio(
        &mut self,
        audio: &Path,
        expected_pcm: &EvaluationPcmBinding,
        cancel: &CtcCancellation,
    ) -> Result<SileroObservation> {
        let (source, reader) = observation_source(audio, expected_pcm, cancel)?;
        self.observe_source(source, reader, expected_pcm, cancel)
    }

    fn observe_source(
        &mut self,
        source: EvaluationPcmSource,
        reader: Pcm16kReader,
        expected_pcm: &EvaluationPcmBinding,
        cancel: &CtcCancellation,
    ) -> Result<SileroObservation> {
        let observed = self.infer_samples(reader, cancel)?;
        let pcm = source.finish(observed.output_samples_16k, expected_pcm.emission_frames)?;
        if pcm != *expected_pcm {
            return invalid("silero_observation_pcm_mismatch");
        }
        let result = SileroObservation {
            schema_version: 1,
            recipe: OBSERVATION_RECIPE.into(),
            inference_recipe: VAD_RECIPE.into(),
            model_sha256: self.config.model_sha256.clone(),
            runtime_sha256: self.runtime_sha256.clone(),
            resampler_recipe: crate::ctc_pcm::RESAMPLER_RECIPE_ID.into(),
            pcm,
            frames: observed.frames,
        };
        result.validate().map_err(OnnxCtcError::Invalid)?;
        Ok(result)
    }

    fn infer_samples(
        &mut self,
        reader: Pcm16kReader,
        cancel: &CtcCancellation,
    ) -> Result<SampleObservation> {
        infer_reader(reader, cancel, |input, state| {
            infer_frame(&mut self.session, input, state, cancel)
        })
    }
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
    SileroRuntime::open(runtime_library, config, cancel)?.refine_audio(audio, subtitle, cancel)
}

/// Explicit source-envelope refinement. This preserves coarse provenance and
/// never invents words. The historical word-only entry remains strict.
pub fn refine_source_envelopes_audio(
    runtime_library: &Path,
    config: &SileroConfig,
    audio: &Path,
    subtitle: &Subtitle,
    cancel: &CtcCancellation,
) -> Result<AcousticBoundaries> {
    cancel.check()?;
    config.policy.validate().map_err(OnnxCtcError::Invalid)?;
    SileroRuntime::open(runtime_library, config, cancel)?
        .refine_source_envelopes_audio(audio, subtitle, cancel)
}

/// Explicit complete observation for sentence-first planning. The caller must
/// drop the completed CTC session before entry. No CTC work is run here.
/// The expected PCM is a validated complete report's exact original binding.
pub fn observe_audio(
    runtime_library: &Path,
    config: &SileroConfig,
    audio: &Path,
    expected_pcm: &EvaluationPcmBinding,
    cancel: &CtcCancellation,
) -> Result<SileroObservation> {
    // Keep the legacy wrapper's PCM validation ahead of any model/runtime I/O.
    let (source, reader) = observation_source(audio, expected_pcm, cancel)?;
    SileroRuntime::open(runtime_library, config, cancel)?.observe_source(
        source,
        reader,
        expected_pcm,
        cancel,
    )
}

fn observation_source(
    audio: &Path,
    expected_pcm: &EvaluationPcmBinding,
    cancel: &CtcCancellation,
) -> Result<(EvaluationPcmSource, Pcm16kReader)> {
    cancel.check()?;
    expected_pcm
        .validate()
        .map_err(|_| OnnxCtcError::Invalid("silero_expected_pcm_invalid"))?;
    let source = EvaluationPcmSource::open(audio, cancel)?;
    let reader = source.reader()?;
    if source.binding(reader.frames(), expected_pcm.emission_frames) != *expected_pcm {
        return invalid("silero_observation_pcm_mismatch");
    }
    Ok((source, reader))
}

struct SampleObservation {
    output_samples_16k: u64,
    frames: Vec<VadSampleFrame>,
}

fn infer_frame(
    session: &mut Session,
    input: &[f32; 576],
    state: &[f32; 256],
    cancel: &CtcCancellation,
) -> Result<(f32, [f32; 256])> {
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
    let mut owned_state = [0.0; 256];
    owned_state.copy_from_slice(next_state);
    drop(outputs);
    drop(registration);
    Ok((probability, owned_state))
}

/// One audio pass on a reusable predictor. All audio-dependent state is local to
/// this function, and short-tail zero padding is excluded from observed ranges.
fn infer_reader(
    mut reader: Pcm16kReader,
    cancel: &CtcCancellation,
    mut predict: impl FnMut(&[f32; 576], &[f32; 256]) -> Result<(f32, [f32; 256])>,
) -> Result<SampleObservation> {
    cancel.check()?;
    let control = ProcessControl::from_shared_cancel(cancel.shared_flag());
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
            let (probability, next_state) = predict(&input, &state)?;
            state = next_state;
            context.copy_from_slice(&input[512..]);
            let sample_start = start + index as u64 * 512;
            let sample_end = sample_start + samples.len() as u64;
            frames.push(VadSampleFrame {
                start_sample: sample_start,
                end_sample: sample_end,
                speech_probability: probability,
            });
        }
        start = end;
    }
    // A late cancellation must not erase complete inference evidence.
    Ok(SampleObservation {
        output_samples_16k: total,
        frames,
    })
}

fn legacy_boundaries(
    config: &SileroConfig,
    subtitle: &Subtitle,
    total: u64,
    samples: &[VadSampleFrame],
) -> Result<AcousticBoundaries> {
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
    legacy_ranges(config, &anchors, total, samples)
}
fn legacy_ranges(
    config: &SileroConfig,
    anchors: &[TimeRange],
    total: u64,
    samples: &[VadSampleFrame],
) -> Result<AcousticBoundaries> {
    // V1's original floor-start/ceil-end and ceil-total mapping stays unchanged.
    let frames: Vec<_> = samples
        .iter()
        .map(|frame| VadFrame {
            start_ms: frame.start_sample / 16,
            end_ms: frame.end_sample.div_ceil(16),
            speech_probability: frame.speech_probability,
        })
        .collect();
    let sentences = acoustic_boundary::refine(anchors, &frames, total.div_ceil(16), config.policy)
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
    fn mock_pcm(samples: &[i16]) -> PathBuf {
        let path = evidence_path();
        let bytes = (samples.len() * 2) as u32;
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&(36 + bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&16_000_u32.to_le_bytes());
        wav.extend_from_slice(&32_000_u32.to_le_bytes());
        wav.extend_from_slice(&2_u16.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&bytes.to_le_bytes());
        for sample in samples {
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        std::fs::write(&path, wav).unwrap();
        path
    }

    #[test]
    fn reused_predictor_resets_recurrent_context_and_probability_frames_for_each_audio() {
        let path = mock_pcm(&[8192; 515]);
        let mut calls = 0;
        let mut predictor = |input: &[f32; 576], state: &[f32; 256]| {
            if calls % 2 == 0 {
                assert_eq!(state, &[0.0; 256]);
                assert_eq!(&input[..64], &[0.0; 64]);
            } else {
                assert_eq!(state, &[0.25; 256]);
                assert_eq!(&input[..64], &[0.25; 64]);
                assert_eq!(&input[64..67], &[0.25; 3]);
                assert!(input[67..].iter().all(|v| *v == 0.0));
            }
            calls += 1;
            Ok((state[0], [state[0] + 0.25; 256]))
        };
        let cancel = CtcCancellation::new();
        let first =
            infer_reader(Pcm16kReader::open(&path).unwrap(), &cancel, &mut predictor).unwrap();
        let second =
            infer_reader(Pcm16kReader::open(&path).unwrap(), &cancel, &mut predictor).unwrap();
        assert_eq!(calls, 4);
        assert_eq!(first.output_samples_16k, 515);
        assert_eq!(first.frames, second.frames);
        assert_eq!(second.frames.len(), 2);
        assert_eq!(second.frames[0].start_sample, 0);
        assert_eq!(second.frames[1].end_sample, 515);
        assert_eq!(second.frames[0].speech_probability, 0.0);
        assert_eq!(second.frames[1].speech_probability, 0.25);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn failed_audio_discards_partial_state_before_reusing_the_predictor() {
        let path = mock_pcm(&[8192; 515]);
        let mut calls = 0;
        let mut predictor = |input: &[f32; 576], state: &[f32; 256]| {
            calls += 1;
            if calls == 2 {
                assert_eq!(state, &[0.25; 256]);
                return invalid("mock_silero_failure");
            }
            if calls == 3 {
                assert_eq!(state, &[0.0; 256]);
                assert_eq!(&input[..64], &[0.0; 64]);
            }
            Ok((state[0], [state[0] + 0.25; 256]))
        };
        let cancel = CtcCancellation::new();
        let failed = infer_reader(Pcm16kReader::open(&path).unwrap(), &cancel, &mut predictor);
        assert!(matches!(
            failed,
            Err(OnnxCtcError::Invalid("mock_silero_failure"))
        ));
        let recovered =
            infer_reader(Pcm16kReader::open(&path).unwrap(), &cancel, &mut predictor).unwrap();
        assert_eq!(calls, 4);
        assert_eq!(recovered.frames.len(), 2);
        assert_eq!(recovered.frames[0].start_sample, 0);
        assert_eq!(recovered.frames[0].speech_probability, 0.0);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn cancelled_audio_does_not_bind_the_next_audio_to_its_token_or_state() {
        let path = mock_pcm(&[8192; 515]);
        let cancelled = CtcCancellation::new();
        let mut first = true;
        let mut predictor = |input: &[f32; 576], state: &[f32; 256]| {
            assert_eq!(state, &[0.0; 256]);
            assert_eq!(&input[..64], &[0.0; 64]);
            if first {
                first = false;
                cancelled.cancel()?;
            }
            Ok((0.25, [0.25; 256]))
        };
        let result = infer_reader(
            Pcm16kReader::open(&path).unwrap(),
            &cancelled,
            &mut predictor,
        );
        assert!(matches!(result, Err(OnnxCtcError::Cancelled)));
        let next_path = mock_pcm(&[8192; 3]);
        let next = infer_reader(
            Pcm16kReader::open(&next_path).unwrap(),
            &CtcCancellation::new(),
            &mut predictor,
        )
        .unwrap();
        assert_eq!(next.frames.len(), 1);
        assert_eq!(next.frames[0].start_sample, 0);
        assert_eq!(next.frames[0].end_sample, 3);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(next_path).unwrap();
    }

    #[test]
    fn pre_cancelled_runtime_open_does_not_load_a_model_or_native_library() {
        let cancel = CtcCancellation::new();
        cancel.cancel().unwrap();
        assert!(matches!(
            SileroRuntime::open(
                Path::new("missing-runtime"),
                &SileroConfig {
                    model_path: "missing-model".into(),
                    model_sha256: "".into(),
                    policy: Default::default(),
                },
                &cancel,
            ),
            Err(OnnxCtcError::Cancelled)
        ));
    }

    #[test]
    fn explicit_envelopes_share_refinement_without_relaxing_legacy_word_evidence() {
        let config = SileroConfig {
            model_path: "not-loaded".into(),
            model_sha256: "a".repeat(64),
            policy: Default::default(),
        };
        let subtitle = Subtitle {
            lang: "en".into(),
            cues: vec![linewise_core::SubtitleCue {
                id: 0,
                start_ms: 150,
                end_ms: 350,
                end_estimated: false,
                text: "Original coarse cue.".into(),
                words: vec![],
            }],
        };
        let frames = (0..8000u64)
            .step_by(512)
            .map(|n| VadSampleFrame {
                start_sample: n,
                end_sample: (n + 512).min(8000),
                speech_probability: 0.0,
            })
            .collect::<Vec<_>>();
        assert!(matches!(
            legacy_boundaries(&config, &subtitle, 8000, &frames),
            Err(OnnxCtcError::Invalid("silero_requires_word_anchors"))
        ));
        let evidence = TimeRange {
            start_ms: 150,
            end_ms: 350,
        };
        let refined = legacy_ranges(&config, &[evidence], 8000, &frames).unwrap();
        assert_eq!(refined.sentences[0].evidence, evidence);
        assert!(refined.sentences[0].playback.start_ms <= 150);
        assert!(refined.sentences[0].playback.end_ms >= 350);
        assert!(subtitle.cues[0].words.is_empty());
    }
    #[test]
    fn legacy_range_mapping_and_serialized_recipe_keep_v1_ceil_semantics() {
        let samples = vec![
            VadSampleFrame {
                start_sample: 0,
                end_sample: 512,
                speech_probability: 0.1,
            },
            VadSampleFrame {
                start_sample: 512,
                end_sample: 1024,
                speech_probability: 0.9,
            },
            VadSampleFrame {
                start_sample: 1024,
                end_sample: 1536,
                speech_probability: 0.1,
            },
            VadSampleFrame {
                start_sample: 1536,
                end_sample: 1681,
                speech_probability: 0.1,
            },
        ];
        let config = SileroConfig {
            model_path: "unused".into(),
            model_sha256: "a".repeat(64),
            policy: Default::default(),
        };
        let subtitle: Subtitle = serde_json::from_str(r#"{"lang":"en","cues":[{"id":0,"start_ms":20,"end_ms":80,"text":"Hello.","words":[{"start_ms":20,"end_ms":80,"text":"Hello","confidence":0.9}]}]}"#).unwrap();
        // Written as the original pre-extraction expression, not a V2 projection.
        let frames: Vec<_> = samples
            .iter()
            .map(|frame| VadFrame {
                start_ms: frame.start_sample / 16,
                end_ms: frame.end_sample.div_ceil(16),
                speech_probability: frame.speech_probability,
            })
            .collect();
        assert_eq!(frames.last().unwrap().end_ms, 106);
        let expected = AcousticBoundaries {
            recipe: format!("{VAD_RECIPE}:{}", acoustic_boundary::BOUNDARY_RECIPE),
            model_sha256: config.model_sha256.clone(),
            policy: config.policy,
            sentences: acoustic_boundary::refine(
                &[TimeRange {
                    start_ms: 20,
                    end_ms: 80,
                }],
                &frames,
                1681_u64.div_ceil(16),
                config.policy,
            )
            .unwrap(),
        };
        let actual = legacy_boundaries(&config, &subtitle, 1681, &samples).unwrap();
        assert_eq!(
            serde_json::to_vec(&actual).unwrap(),
            serde_json::to_vec(&expected).unwrap()
        );
        assert_eq!(
            actual.recipe,
            "silero-onnx-16k-512-context64-state2x1x128-v1:word-anchors-silero-quiet-neighbour-v1"
        );
    }

    #[test]
    fn pre_cancelled_explicit_observation_does_not_touch_pcm_model_or_runtime() {
        let cancel = CtcCancellation::new();
        cancel.cancel().unwrap();
        let invalid_pcm = EvaluationPcmBinding {
            sha256: "".into(),
            bytes: 0,
            sample_rate_hz: 0,
            channels: 0,
            frames: 0,
            output_samples_16k: 0,
            emission_frames: 0,
        };
        let result = observe_audio(
            Path::new("missing-runtime"),
            &SileroConfig {
                model_path: "missing-model".into(),
                model_sha256: "".into(),
                policy: Default::default(),
            },
            Path::new("missing-audio"),
            &invalid_pcm,
            &cancel,
        );
        assert!(matches!(result, Err(OnnxCtcError::Cancelled)));
    }

    #[test]
    fn wrong_actual_pcm_identity_is_rejected_before_any_model_or_runtime_access() {
        let path = evidence_path();
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&(36_u32 + 1680 * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&16_000_u32.to_le_bytes());
        wav.extend_from_slice(&32_000_u32.to_le_bytes());
        wav.extend_from_slice(&2_u16.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(1680_u32 * 2).to_le_bytes());
        wav.resize(44 + 1680 * 2, 0);
        std::fs::write(&path, &wav).unwrap();
        let expected = EvaluationPcmBinding {
            sha256: "0".repeat(64),
            bytes: wav.len() as u64,
            sample_rate_hz: 16000,
            channels: 1,
            frames: 1680,
            output_samples_16k: 1680,
            emission_frames: 5,
        };
        let error = observe_audio(
            Path::new("missing-runtime"),
            &SileroConfig {
                model_path: "missing-model".into(),
                model_sha256: "a".repeat(64),
                policy: Default::default(),
            },
            &path,
            &expected,
            &CtcCancellation::new(),
        )
        .unwrap_err();
        assert_eq!(error.code(), "silero_observation_pcm_mismatch");
        assert_eq!(std::fs::read(&path).unwrap(), wav);
        std::fs::remove_file(path).unwrap();
    }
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
    fn completed_ctc_is_saved_before_the_reused_refiner_and_its_result_is_preserved() {
        let raw = br#"{"status":"aligned","reason":null,"subtitle":{"lang":"en","cues":[{"id":0,"start_ms":100,"end_ms":500,"text":"Hello.","words":[{"start_ms":100,"end_ms":500,"text":"Hello","confidence":0.9}]}]}}"#;
        let path = evidence_path();
        let config = SileroConfig {
            model_path: "unused".into(),
            model_sha256: "a".repeat(64),
            policy: Default::default(),
        };
        let expected = AcousticBoundaries {
            recipe: "reused-refiner-fixture".into(),
            model_sha256: config.model_sha256.clone(),
            policy: config.policy,
            sentences: vec![SentencePlaybackRange {
                evidence: TimeRange {
                    start_ms: 100,
                    end_ms: 500,
                },
                playback: TimeRange {
                    start_ms: 80,
                    end_ms: 520,
                },
                issues: vec![],
            }],
        };
        let mut calls = 0;
        let response = refine_alignment_raw_with_refiner(raw, &path, &config, |subtitle| {
            assert_eq!(std::fs::read(&path).unwrap(), raw);
            assert_eq!(subtitle.cues[0].words[0].start_ms, 100);
            calls += 1;
            Ok(expected.clone())
        })
        .unwrap();
        assert_eq!(calls, 1);
        let response: AlignmentResponse = serde_json::from_slice(&response).unwrap();
        assert_eq!(response.status, crate::alignment::AlignmentStatus::Aligned);
        assert!(response.reason.is_none());
        assert_eq!(response.acoustic_boundaries, Some(expected));
        assert_eq!(response.subtitle.unwrap().cues[0].words[0].end_ms, 500);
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
