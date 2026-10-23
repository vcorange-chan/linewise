//! Complete Silero observations on the original global 16kHz sample lattice.
//! Read-only validation and time projection need no ORT feature or model.
use crate::{ctc_evaluation::EvaluationPcmBinding, ctc_pcm::RESAMPLER_RECIPE_ID};
use linewise_core::acoustic_boundary::VadFrame;
use serde::{Deserialize, Serialize};

pub const VAD_RECIPE: &str = "silero-onnx-16k-512-context64-state2x1x128-v1";
pub const OBSERVATION_RECIPE: &str = "silero-complete-sample-observation-v1";
pub const SOURCE_TIME_RECIPE_V2: &str = "silero-16k-samples-original-pcm-ties-even-ms-v2";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VadSampleFrame {
    /// Half-open, actual input samples. Final zero padding is never observed audio.
    pub start_sample: u64,
    pub end_sample: u64,
    pub speech_probability: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SileroObservation {
    pub schema_version: u32,
    pub recipe: String,
    pub inference_recipe: String,
    pub model_sha256: String,
    pub runtime_sha256: String,
    pub resampler_recipe: String,
    pub pcm: EvaluationPcmBinding,
    pub frames: Vec<VadSampleFrame>,
}

fn valid_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

impl SileroObservation {
    /// Complete sample coverage and internal identities only. The durable owner
    /// must still bind these identities to its own saved model/PCM originals.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema_version != 1
            || self.recipe != OBSERVATION_RECIPE
            || self.inference_recipe != VAD_RECIPE
            || self.resampler_recipe != RESAMPLER_RECIPE_ID
        {
            return Err("silero_observation_unsupported_recipe");
        }
        self.pcm
            .validate()
            .map_err(|_| "silero_observation_invalid_pcm")?;
        if !valid_hash(&self.model_sha256) || !valid_hash(&self.runtime_sha256) {
            return Err("silero_observation_invalid_identity");
        }
        let total = self.pcm.output_samples_16k;
        if self.frames.len() as u64 != total.div_ceil(512) {
            return Err("silero_observation_incomplete_coverage");
        }
        let mut next = 0;
        for frame in &self.frames {
            if frame.start_sample != next
                || frame.end_sample != (next + 512).min(total)
                || frame.start_sample >= frame.end_sample
                || !frame.speech_probability.is_finite()
                || !(0.0..=1.0).contains(&frame.speech_probability)
            {
                return Err("silero_observation_invalid_sample_frame");
            }
            next = frame.end_sample;
        }
        if next != total {
            return Err("silero_observation_incomplete_coverage");
        }
        Ok(())
    }

    /// V2 uses the same exact source-PCM duration rule as the complete CTC report.
    /// Interior Silero boundaries are multiples of 512/16000 seconds (32ms).
    /// The final endpoint is the original PCM frames/rate, not the resampler's
    /// ceil sample count or the V1 ceil-ms envelope. Both round ties to even.
    /// A submillisecond tail that projects to zero width is retained above but
    /// omitted here; it cannot manufacture a positive quiet interval or 1ms.
    pub fn frames_v2(
        &self,
        expected_pcm: &EvaluationPcmBinding,
    ) -> Result<Vec<VadFrame>, &'static str> {
        self.validate()?;
        expected_pcm
            .validate()
            .map_err(|_| "silero_observation_invalid_expected_pcm")?;
        if self.pcm != *expected_pcm {
            return Err("silero_observation_pcm_mismatch");
        }
        let duration = crate::ctc_evaluation::duration_ms(self.pcm.frames, self.pcm.sample_rate_hz);
        let mut mapped = Vec::with_capacity(self.frames.len());
        for frame in &self.frames {
            let start_ms = crate::ctc_evaluation::duration_ms(frame.start_sample, 16_000);
            let end_ms = if frame.end_sample == self.pcm.output_samples_16k {
                duration
            } else {
                crate::ctc_evaluation::duration_ms(frame.end_sample, 16_000)
            };
            if end_ms < start_ms || end_ms > duration {
                return Err("silero_observation_invalid_time_projection");
            }
            if end_ms > start_ms {
                mapped.push(VadFrame {
                    start_ms,
                    end_ms,
                    speech_probability: frame.speech_probability,
                });
            }
        }
        Ok(mapped)
    }
}
