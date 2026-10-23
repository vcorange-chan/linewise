//! Publish saved, explicitly selected sentence evidence without new inference.
use crate::{alignment_audition::binding, native_alignment_report::saved_evaluation};
use linewise_app::{
    contract::CommandResult,
    playback::AuditionMedia,
    timing_course::{self, PublishConfirmedTimingCourse},
};
use linewise_core::{
    ports::{MaterialRepo, NativeStageRepo, ProcessingQueueRepo, TimingCoursePublicationReceipt},
    sentence_timing_course::CreateSentenceTimingCourseRequest,
    TaskLifecycle,
};
use linewise_media::{checksum::file_sha256, process::ProcessControl, wav};

pub fn create(
    stages: &dyn NativeStageRepo,
    materials: &dyn MaterialRepo,
    queue: &dyn ProcessingQueueRepo,
    request: CreateSentenceTimingCourseRequest,
    control: &ProcessControl,
) -> Result<TimingCoursePublicationReceipt, String> {
    request.validate().map_err(str::to_owned)?;
    // A committed publication is a historical result. It does not depend on
    // present files, settings, confirmations, or a new native execution.
    if let Some(bytes) = materials
        .get_confirmed_timing_course(&request)
        .map_err(|error| error.to_string())?
    {
        return serde_json::from_slice(&bytes).map_err(|error| error.to_string());
    }
    if control.is_cancelled() {
        return Err("confirmed sentence publication cancelled".into());
    }
    let source_id = &request.binding.source_request_id;
    let saved = saved_evaluation(stages, source_id)?
        .ok_or("saved alignment evaluation unavailable for publication")?;
    let expected = binding(&saved, source_id);
    if expected != request.binding {
        return Err("confirmed sentence publication binding changed".into());
    }
    let job = queue
        .get(source_id)
        .map_err(|error| error.to_string())?
        .ok_or("original alignment task unavailable")?;
    if job.state != TaskLifecycle::Completed {
        return Err("original alignment task has not completed".into());
    }
    let result: CommandResult = serde_json::from_slice(
        job.result
            .as_deref()
            .ok_or("original alignment task result unavailable")?,
    )
    .map_err(|_| "original alignment task result invalid")?;
    let source = materials
        .get_reading(&result.material_id)
        .map_err(|error| error.to_string())?
        .ok_or("original reading draft unavailable")?;
    if source.material_id != result.material_id
        || result.sentence_count != source.sentences.len()
        || source.sentences.concat() != source.raw_text
        || source.sentences != saved.report.binding.sentences
        || source.language != saved.report.binding.language
    {
        return Err("original reading draft differs from the saved alignment source".into());
    }
    let review = saved
        .report
        .sentence_review()
        .map_err(|error| error.to_string())?;
    let path = std::path::Path::new(&saved.pcm.path);
    let bytes = std::fs::metadata(path)
        .map_err(|_| "confirmed sentence audio unavailable")?
        .len();
    let pcm = &saved.report.binding.pcm;
    if bytes != saved.pcm.byte_len
        || bytes != pcm.bytes
        || saved.pcm.sha256 != pcm.sha256
        || file_sha256(path, control).map_err(|error| error.to_string())? != pcm.sha256
    {
        return Err("confirmed sentence audio changed".into());
    }
    let info = wav::inspect(path).map_err(|error| error.to_string())?;
    if info.sample_rate_hz != pcm.sample_rate_hz
        || info.channels != pcm.channels
        || info.frames != pcm.frames
    {
        return Err("confirmed sentence PCM geometry changed".into());
    }
    if control.is_cancelled() {
        return Err("confirmed sentence publication cancelled".into());
    }
    timing_course::publish(PublishConfirmedTimingCourse {
        materials,
        request,
        expected: &expected,
        review: &review,
        source: &source,
        pcm: AuditionMedia {
            path: saved.pcm.path,
            sha256: pcm.sha256.clone(),
            sample_rate_hz: info.sample_rate_hz,
            channels: info.channels,
            frames: info.frames,
        },
    })
    .map_err(|error| error.to_string())
}
