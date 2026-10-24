//! One immutable rendering path for explicit and audio-batch preparation.
use super::*;
use linewise_app::{
    preparation::{PreparedCourseCandidate, PreparedFallbackBasis},
    AppError,
};
use linewise_core::{
    course_batches::*, execution::PreparedCourseMutation, processing_queue::ProcessingJob,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CandidateMediaScope {
    WholeCourse,
    AppendOnlyPrefix,
}
pub(crate) struct PreparedCandidateMedia {
    pub candidate: PreparedCourseCandidate,
    pub media: MediaAssets,
    pub media_fallback: bool,
}

pub(crate) async fn prepare_candidate_media(
    app: &App,
    candidate: PreparedCourseCandidate,
    expected_media: &MediaAssets,
    scope: CandidateMediaScope,
    target_language: &str,
) -> Result<PreparedCandidateMedia, AppError> {
    prepare_candidate_media_for_recipe(app, candidate, expected_media, scope, target_language, None)
        .await
}

pub(crate) async fn prepare_candidate_media_for_recipe(
    app: &App,
    candidate: PreparedCourseCandidate,
    expected_media: &MediaAssets,
    scope: CandidateMediaScope,
    target_language: &str,
    recipe: Option<linewise_core::text_batch::BatchTextRecipe>,
) -> Result<PreparedCandidateMedia, AppError> {
    prepare_candidate_media_with_recipe(
        app,
        candidate,
        expected_media,
        scope,
        target_language,
        recipe,
        |app, candidate, root, control| {
            render_pcm_assets_with_plan(
                app,
                &candidate.course.material_id,
                Path::new(&expected_media.raw_audio_path),
                root,
                control,
                &candidate.course,
                &candidate.mute_spans,
                OriginalPcmHandling::ReuseSealed,
            )
        },
    )
    .await
}

#[cfg(test)]
pub(super) async fn prepare_candidate_media_with<F>(
    app: &App,
    candidate: PreparedCourseCandidate,
    expected_media: &MediaAssets,
    scope: CandidateMediaScope,
    target_language: &str,
    render: F,
) -> Result<PreparedCandidateMedia, AppError>
where
    F: FnOnce(
        &App,
        &PreparedCourseCandidate,
        &Path,
        &ProcessControl,
    ) -> Result<MediaAssets, PreparedMediaFailure>,
{
    prepare_candidate_media_with_recipe(
        app,
        candidate,
        expected_media,
        scope,
        target_language,
        None,
        render,
    )
    .await
}

pub(super) async fn prepare_candidate_media_with_recipe<F>(
    app: &App,
    mut candidate: PreparedCourseCandidate,
    expected_media: &MediaAssets,
    scope: CandidateMediaScope,
    target_language: &str,
    recipe: Option<linewise_core::text_batch::BatchTextRecipe>,
    render: F,
) -> Result<PreparedCandidateMedia, AppError>
where
    F: FnOnce(
        &App,
        &PreparedCourseCandidate,
        &Path,
        &ProcessControl,
    ) -> Result<MediaAssets, PreparedMediaFailure>,
{
    app.check_cancelled()?;
    if candidate.course.material_id != expected_media.material_id {
        return Err(AppError::Invalid("candidate media identity differs".into()));
    }
    let original = verified_original_media_for_course(
        app,
        expected_media,
        &candidate.course,
        &candidate.expected.material,
    )?;
    if expected_media.raw_audio_path == expected_media.clean_audio_path
        && expected_media.contract.mute_spans.spans.is_empty()
        && original.rendered_sha256 != expected_media.rendered_sha256
    {
        return Err(AppError::Invalid(
            "retained original PCM checksum differs".into(),
        ));
    }
    let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
    let selected_valid = selected_media_valid(expected_media, &control);
    let baseline = candidate.published_snapshot_candidate()?;
    let published_baseline_valid =
        selected_valid && baseline.mute_spans == expected_media.contract.mute_spans;
    if scope == CandidateMediaScope::AppendOnlyPrefix {
        // The caller supplies only this new unpublished batch. Old successful
        // scripts retain their selected whole-source media, never re-reviewed.
        candidate
            .mute_spans
            .spans
            .extend(expected_media.contract.mute_spans.spans.clone());
        candidate.mute_spans.spans.sort_by_key(|span| span.start_ms);
        if candidate
            .mute_spans
            .spans
            .windows(2)
            .any(|w| w[0].end_ms > w[1].start_ms)
        {
            return Err(AppError::Invalid(
                "appended mute ranges overlap retained prefix".into(),
            ));
        }
        if !selected_valid && !expected_media.contract.mute_spans.spans.is_empty() {
            return Err(AppError::Invalid(
                "retained processed prefix media is invalid".into(),
            ));
        }
    }
    if selected_valid && candidate.mute_spans == expected_media.contract.mute_spans {
        app.check_cancelled()?;
        return Ok(PreparedCandidateMedia {
            candidate,
            media: expected_media.clone(),
            media_fallback: false,
        });
    }
    let pcm = Path::new(&expected_media.raw_audio_path);
    let root = pcm
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| AppError::Invalid("invalid retained media directory".into()))?;
    let rendered = render(app, &candidate, root, &control).and_then(|mut media| {
        if file_sha256(Path::new(&media.raw_audio_path), &control)
            .map_err(|error| optional_media_failure(app, error))?
            != original.rendered_sha256
        {
            return Err(PreparedMediaFailure::Required(AppError::Invalid(
                "retained original PCM changed".into(),
            )));
        }
        media.source_media_path = expected_media.source_media_path.clone();
        Ok(media)
    });
    match rendered {
        Ok(media) => {
            app.check_cancelled()?;
            Ok(PreparedCandidateMedia {
                candidate,
                media,
                media_fallback: false,
            })
        }
        Err(PreparedMediaFailure::Required(error)) => Err(error),
        Err(PreparedMediaFailure::Optional(_)) => {
            app.check_cancelled()?;
            if verified_original_media_for_course(
                app,
                expected_media,
                &candidate.course,
                &candidate.expected.material,
            )? != original
            {
                return Err(AppError::Invalid(
                    "retained original PCM changed during preparation".into(),
                ));
            }
            let preserve_selected =
                scope == CandidateMediaScope::AppendOnlyPrefix || published_baseline_valid;
            let basis = if scope == CandidateMediaScope::WholeCourse && published_baseline_valid {
                PreparedFallbackBasis::PublishedSnapshot
            } else {
                PreparedFallbackBasis::Original
            };
            let reason = "处理音轨未完成：保留当前可用正文、译文和声音版本，可继续学习";
            let mut fallback = if let Some(recipe) = recipe {
                app.prepare_batch_candidate_media_fallback_with_recipe(
                    &candidate,
                    basis,
                    target_language,
                    reason,
                    recipe,
                )
                .await?
            } else {
                app.prepare_candidate_media_fallback(&candidate, basis, target_language, reason)
                    .await?
            };
            let media = if preserve_selected && selected_valid {
                expected_media.clone()
            } else {
                original
            };
            if scope == CandidateMediaScope::AppendOnlyPrefix {
                // New raw sentences and the previously processed prefix share
                // one same-length track. Only previously verified mutes remain.
                fallback.mute_spans = media.contract.mute_spans.clone();
            }
            Ok(PreparedCandidateMedia {
                candidate: fallback,
                media,
                media_fallback: true,
            })
        }
    }
}
fn selected_media_valid(media: &MediaAssets, control: &ProcessControl) -> bool {
    file_sha256(Path::new(&media.clean_audio_path), control)
        .ok()
        .as_deref()
        == Some(media.rendered_sha256.as_str())
        && wav::verify_rendered(Path::new(&media.clean_audio_path), &media.contract, control)
            .is_ok()
}

/// The explicit Some command uses this same reviewed-candidate/render/publish
/// gate. No media means a real text-only transaction, not fabricated PCM.
pub(crate) async fn complete_prepared_candidate(
    app: &App,
    candidate: PreparedCourseCandidate,
    target_language: &str,
    recipe: Option<linewise_core::text_batch::BatchTextRecipe>,
    job: &ProcessingJob,
) -> Result<linewise_app::workspace::CourseView, AppError> {
    let id = candidate.course.material_id.clone();
    let expected_media = app.media_assets(&id)?;
    let (candidate, next_media, fallback) = match &expected_media {
        Some(media) => {
            report_media(app, StageActivity::Running, 0);
            let prepared = prepare_candidate_media_for_recipe(
                app,
                candidate,
                media,
                CandidateMediaScope::WholeCourse,
                target_language,
                recipe,
            )
            .await?;
            (
                prepared.candidate,
                Some(prepared.media),
                prepared.media_fallback,
            )
        }
        None => (candidate, None, false),
    };
    app.check_cancelled()?;
    app.publish_prepared_course(&PreparedCourseMutation {
        parent_request_id: job.command.request_id.clone(),
        worker: job
            .worker
            .clone()
            .ok_or_else(|| AppError::Invalid("preparation parent has no owner".into()))?,
        generation: job.generation,
        expected: candidate.expected,
        expected_media,
        analyses: candidate.analyses,
        next_media,
    })?;
    if app.media_assets(&id)?.is_some() {
        report_media(
            app,
            if fallback {
                StageActivity::Failed
            } else {
                StageActivity::Completed
            },
            1,
        );
    }
    app.course(&id)
}
fn report_media(app: &App, status: StageActivity, completed: u64) {
    if let Some(sink) = app.processing_progress_sink() {
        sink.report(MeasuredStageProgress {
            stage: CourseBatchStage::Media,
            status,
            basis: ProgressBasis::ReceivedInput,
            unit: ProgressUnit::Items,
            completed,
            total: Some(1),
            batch: None,
        });
    }
}
