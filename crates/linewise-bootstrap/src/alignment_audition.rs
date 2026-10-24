//! Audition preparation only. Existing App playback owns all transient state.
use crate::native_alignment_report::{saved_evaluation, SavedAlignmentEvaluation};
use linewise_app::{
    playback::{AuditionMedia, PlaybackReader, PlaybackView},
    timing_confirmation,
};
use linewise_core::{
    ports::{MaterialRepo, NativeStageRepo},
    sentence_timing_confirmation::{
        ConfirmSentenceTimingRequest, SentenceTimingConfirmation, TimingReviewBinding,
    },
    sentence_timing_review::{SentenceTimingCandidate, REVIEW_RECIPE},
};
use linewise_media::{checksum::file_sha256, process::ProcessControl, wav};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenAlignmentAudition {
    pub binding: TimingReviewBinding,
    pub sentence_index: usize,
}
#[derive(Debug, Serialize)]
pub struct AlignmentAudition {
    pub binding: TimingReviewBinding,
    pub candidate: SentenceTimingCandidate,
    pub view: PlaybackView,
}
pub(crate) fn binding(saved: &SavedAlignmentEvaluation, source: &str) -> TimingReviewBinding {
    TimingReviewBinding {
        source_request_id: source.into(),
        report_sha256: saved.report_sha256.clone(),
        pcm_sha256: saved.report.binding.pcm.sha256.clone(),
        sentences_sha256: saved.report.binding.sentences_sha256.clone(),
        review_recipe: REVIEW_RECIPE.into(),
    }
}
fn load(
    stages: &dyn NativeStageRepo,
    expected: &TimingReviewBinding,
) -> Result<SavedAlignmentEvaluation, String> {
    expected.validate().map_err(str::to_owned)?;
    let saved = saved_evaluation(stages, &expected.source_request_id)?
        .ok_or("alignment complete report unavailable")?;
    if binding(&saved, &expected.source_request_id) != *expected {
        return Err("alignment audition binding changed".into());
    }
    Ok(saved)
}
pub fn open(
    stages: &dyn NativeStageRepo,
    playback: &PlaybackReader,
    request: OpenAlignmentAudition,
    control: &ProcessControl,
) -> Result<AlignmentAudition, String> {
    let saved = load(stages, &request.binding)?;
    let review = saved
        .report
        .sentence_review()
        .map_err(|error| error.to_string())?;
    let candidate = review
        .sentences
        .get(request.sentence_index)
        .cloned()
        .ok_or("alignment audition sentence missing")?;
    let path = std::path::Path::new(&saved.pcm.path);
    let bytes = std::fs::metadata(path)
        .map_err(|_| "alignment audition audio unavailable")?
        .len();
    if bytes != saved.pcm.byte_len
        || file_sha256(path, control).map_err(|_| "alignment audition audio unavailable")?
            != saved.pcm.sha256
    {
        return Err("alignment audition audio changed".into());
    }
    let info = wav::inspect(path).map_err(|_| "alignment audition PCM invalid")?;
    let expected = &saved.report.binding.pcm;
    if info.sample_rate_hz != expected.sample_rate_hz
        || info.channels != expected.channels
        || info.frames != expected.frames
    {
        return Err("alignment audition PCM binding changed".into());
    }
    let view = playback
        .open_alignment_audition(
            &request.binding,
            &review,
            request.sentence_index,
            AuditionMedia {
                path: saved.pcm.path.clone(),
                sha256: saved.pcm.sha256.clone(),
                sample_rate_hz: info.sample_rate_hz,
                channels: info.channels,
                frames: info.frames,
            },
        )
        .map_err(|error| error.to_string())?;
    Ok(AlignmentAudition {
        binding: request.binding,
        candidate,
        view,
    })
}
pub fn confirm(
    stages: &dyn NativeStageRepo,
    materials: &dyn MaterialRepo,
    request: ConfirmSentenceTimingRequest,
) -> Result<SentenceTimingConfirmation, String> {
    let saved = load(stages, &request.binding)?;
    let review = saved
        .report
        .sentence_review()
        .map_err(|error| error.to_string())?;
    let expected = binding(&saved, &request.binding.source_request_id);
    timing_confirmation::record(materials, request, &expected, &review)
        .map_err(|error| error.to_string())
}
