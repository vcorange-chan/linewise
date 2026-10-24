//! Typed orchestration around the single App course-removal entry. No model,
//! service configuration, second queue, or long-running App lock is needed.
use crate::{processing_queue::ProcessingCommand, task_deletion};
use linewise_app::{
    course_deletion::{self, CourseRemovalView},
    playback::PlaybackReader,
};
use linewise_core::{
    course_deletion::{CourseRemovalJob, CourseRemovalMutation, RemoveMyCourseRequest},
    ports::{MaterialRepo, ProcessingQueueRepo},
    processing_queue::{JobCleanupFile, ProcessingOperation},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

pub fn commit(
    materials: &dyn MaterialRepo,
    queue: &dyn ProcessingQueueRepo,
    playback: &PlaybackReader,
    request: RemoveMyCourseRequest,
) -> Result<linewise_core::course_deletion::CourseRemovalOutcome, String> {
    request.validate().map_err(str::to_owned)?;
    // Permanent deletion receipts precede current material, task and file IO.
    // In particular, a replay must leave a later reimport and its audio alone.
    let outcome = if let Some(saved) = materials
        .course_removal(&request)
        .map_err(|error| error.to_string())?
    {
        saved
    } else {
        let mut related = BTreeMap::new();
        let mut roots = BTreeSet::new();
        for summary in queue.overview().map_err(|error| error.to_string())?.jobs {
            let linked = queue
                .display(&summary.request_id)
                .map_err(|error| error.to_string())?
                .is_some_and(|display| {
                    display.material_id.as_deref() == Some(request.material_id.as_str())
                });
            if !linked && summary.operation != ProcessingOperation::Prepare {
                continue;
            }
            let Some(job) = queue
                .get(&summary.request_id)
                .map_err(|error| error.to_string())?
            else {
                continue;
            };
            let command = ProcessingCommand::for_job(&job)?;
            let targets = matches!(&command,ProcessingCommand::Prepare{request:prepared,..} if prepared.material_id==request.material_id);
            if !linked && !targets {
                continue;
            }
            related.insert(
                job.command.request_id.clone(),
                CourseRemovalJob {
                    request_id: job.command.request_id.clone(),
                    revision: job.revision,
                },
            );
            match command {
                ProcessingCommand::NativeAudioSource { config, .. } => {
                    roots.insert(config.job_root);
                }
                ProcessingCommand::NativeTextFile { config, .. }
                | ProcessingCommand::OfflineNativeTextFile { config, .. } => {
                    roots.insert(config.job_root);
                }
                ProcessingCommand::SubtitleMedia { config, .. }
                | ProcessingCommand::NativeSubtitleMedia { config, .. } => {
                    roots.insert(config.job_root);
                }
                ProcessingCommand::AudioSource { config, .. }
                | ProcessingCommand::AudioPcm { config, .. } => {
                    roots.insert(config.job_root);
                    if let Some(alignment) = config.offline_alignment {
                        roots.insert(alignment.job_root);
                    }
                }
                _ => {}
            }
        }
        let mut owned_files = vec![];
        if let Some(media) = materials
            .media_assets(&request.material_id)
            .map_err(|error| error.to_string())?
        {
            for path in [
                Some(media.raw_audio_path),
                Some(media.clean_audio_path),
                media.source_media_path,
            ]
            .into_iter()
            .flatten()
            {
                let file = PathBuf::from(&path);
                if let Some(root) = roots
                    .iter()
                    .find(|root| root.is_absolute() && file.is_absolute() && file.starts_with(root))
                {
                    owned_files.push(JobCleanupFile {
                        path,
                        owned_root: root.to_string_lossy().into_owned(),
                    });
                }
            }
        }
        course_deletion::remove(
            materials,
            playback,
            &CourseRemovalMutation {
                request,
                related_jobs: related.into_values().collect(),
                owned_files,
            },
        )
        .map_err(|error| error.to_string())?
    };
    Ok(outcome)
}

pub fn finish_cleanup(
    queue: &dyn ProcessingQueueRepo,
    outcome: linewise_core::course_deletion::CourseRemovalOutcome,
) -> CourseRemovalView {
    let mut result = CourseRemovalView::from_outcome(&outcome);
    let cleanup = task_deletion::cleanup_plan(queue, outcome.cleanup);
    result.cleanup_pending = cleanup.cleanup_pending;
    result.cleanup_notice = cleanup.cleanup_notice.map(str::to_owned);
    result
}
