//! Pure saved-observation checks; no ORT feature, inference, audio IO or model.
use linewise_media::{
    ctc_evaluation::EvaluationPcmBinding,
    ctc_pcm::RESAMPLER_RECIPE_ID,
    vad_observation::{
        SileroObservation, VadSampleFrame, OBSERVATION_RECIPE, SOURCE_TIME_RECIPE_V2, VAD_RECIPE,
    },
};

fn observation(source_frames: u64, source_rate: u32) -> SileroObservation {
    let samples = (source_frames * 16_000).div_ceil(u64::from(source_rate));
    let frames = (0..samples)
        .step_by(512)
        .map(|start| VadSampleFrame {
            start_sample: start,
            end_sample: (start + 512).min(samples),
            speech_probability: 0.1,
        })
        .collect();
    SileroObservation {
        schema_version: 1,
        recipe: OBSERVATION_RECIPE.into(),
        inference_recipe: VAD_RECIPE.into(),
        model_sha256: "b".repeat(64),
        runtime_sha256: "c".repeat(64),
        resampler_recipe: RESAMPLER_RECIPE_ID.into(),
        pcm: EvaluationPcmBinding {
            sha256: "a".repeat(64),
            bytes: 44 + source_frames * 2,
            frames: source_frames,
            sample_rate_hz: source_rate,
            channels: 1,
            output_samples_16k: samples,
            emission_frames: (samples - 400) / 320 + 1,
        },
        frames,
    }
}

#[test]
fn complete_observation_roundtrips_with_actual_sample_tail_and_no_runtime() {
    let input = observation(1681, 16_000);
    input.validate().unwrap();
    assert_eq!(input.frames.last().unwrap().end_sample, 1681);
    let bytes = serde_json::to_vec(&input).unwrap();
    let restored: SileroObservation = serde_json::from_slice(&bytes).unwrap();
    restored.validate().unwrap();
    assert_eq!(input, restored);
    assert_eq!(serde_json::to_vec(&restored).unwrap(), bytes);
    assert_eq!(
        input.frames_v2(&input.pcm).unwrap().last().unwrap().end_ms,
        105
    );
    assert_eq!(serde_json::to_vec(&input).unwrap(), bytes);
}

#[test]
fn original_pcm_ratio_and_ties_even_define_v2_end_without_a_tolerance() {
    for (frames, rate, expected) in [
        (1608, 16_000, 100),
        (1624, 16_000, 102),
        (4411, 44_100, 100),
    ] {
        let input = observation(frames, rate);
        let mapped = input.frames_v2(&input.pcm).unwrap();
        assert_eq!(mapped.last().unwrap().end_ms, expected);
        assert_eq!(mapped[0].start_ms, 0);
        assert_eq!(mapped[0].end_ms, 32);
        assert!(mapped
            .windows(2)
            .all(|pair| pair[0].end_ms == pair[1].start_ms));
        assert!(mapped
            .iter()
            .all(|frame| frame.start_ms < frame.end_ms && frame.end_ms <= expected));
    }
    let ratio = observation(4411, 44_100);
    assert_eq!(ratio.pcm.output_samples_16k, 1601);
    assert_eq!(ratio.pcm.output_samples_16k.div_ceil(16), 101);
    assert_eq!(
        ratio.frames_v2(&ratio.pcm).unwrap().last().unwrap().end_ms,
        100
    );
    assert_eq!(
        SOURCE_TIME_RECIPE_V2,
        "silero-16k-samples-original-pcm-ties-even-ms-v2"
    );
}

#[test]
fn submillisecond_tail_is_retained_in_samples_without_inventing_one_ms() {
    let input = observation(2049, 16_000);
    assert_eq!(input.frames.len(), 5);
    assert_eq!(
        (input.frames[4].start_sample, input.frames[4].end_sample),
        (2048, 2049)
    );
    let mapped = input.frames_v2(&input.pcm).unwrap();
    assert_eq!(mapped.len(), 4);
    assert_eq!(mapped.last().unwrap().end_ms, 128);
    assert_eq!(input.frames.len(), 5);
}

#[test]
fn expected_pcm_identity_size_format_and_sample_counts_must_match_exactly() {
    let input = observation(1680, 16_000);
    for change in [
        |pcm: &mut EvaluationPcmBinding| pcm.sha256 = "d".repeat(64),
        |pcm: &mut EvaluationPcmBinding| pcm.bytes += 2,
        |pcm: &mut EvaluationPcmBinding| {
            pcm.channels = 2;
            pcm.bytes = pcm.frames * 4 + 44;
        },
        |pcm: &mut EvaluationPcmBinding| pcm.frames += 1,
        |pcm: &mut EvaluationPcmBinding| pcm.sample_rate_hz = 8000,
        |pcm: &mut EvaluationPcmBinding| pcm.output_samples_16k += 1,
        |pcm: &mut EvaluationPcmBinding| pcm.emission_frames += 1,
    ] {
        let mut other = input.pcm.clone();
        change(&mut other);
        assert!(input.frames_v2(&other).is_err());
    }
}

#[test]
fn gaps_overlaps_padded_tail_and_bad_probabilities_never_become_quiet() {
    let original = observation(1680, 16_000);
    for change in [
        |value: &mut SileroObservation| value.frames[1].start_sample += 1,
        |value: &mut SileroObservation| value.frames[1].start_sample -= 1,
        |value: &mut SileroObservation| value.frames.last_mut().unwrap().end_sample = 2048,
        |value: &mut SileroObservation| {
            value.frames.pop();
        },
        |value: &mut SileroObservation| value.frames[1].speech_probability = f32::NAN,
        |value: &mut SileroObservation| value.frames[1].speech_probability = 1.01,
        |value: &mut SileroObservation| value.frames[1].speech_probability = -0.01,
    ] {
        let mut changed = original.clone();
        change(&mut changed);
        assert!(changed.validate().is_err());
        assert!(changed.frames_v2(&original.pcm).is_err());
    }
}

#[test]
fn recipe_model_runtime_and_pcm_metadata_are_not_silently_repaired() {
    let original = observation(1680, 16_000);
    for change in [
        |value: &mut SileroObservation| value.schema_version = 2,
        |value: &mut SileroObservation| value.recipe = "future".into(),
        |value: &mut SileroObservation| value.inference_recipe = "other-model".into(),
        |value: &mut SileroObservation| value.resampler_recipe = "other-lattice".into(),
        |value: &mut SileroObservation| value.model_sha256 = "unknown".into(),
        |value: &mut SileroObservation| value.runtime_sha256 = "unknown".into(),
        |value: &mut SileroObservation| value.pcm.frames = 0,
    ] {
        let mut changed = original.clone();
        change(&mut changed);
        assert!(changed.validate().is_err());
    }
    let mut extra = serde_json::to_value(&original).unwrap();
    extra["human_confirmed"] = true.into();
    assert!(serde_json::from_value::<SileroObservation>(extra).is_err());
}
