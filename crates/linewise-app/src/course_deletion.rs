//! Shared course-removal business entry. Platform cleanup is a separate tail.
use crate::{playback::PlaybackReader, App, AppError};
use linewise_core::{
    course_deletion::{
        CourseRemovalMutation, CourseRemovalOutcome, CourseRemovalReceipt, RemoveMyCourseRequest,
    },
    ports::MaterialRepo,
};
use serde::Serialize;

/// Public transport result excludes private cleanup paths and ownership roots.
#[derive(Debug, Clone, Serialize)]
pub struct CourseRemovalView {
    #[serde(flatten)]
    pub receipt: CourseRemovalReceipt,
    pub replayed: bool,
    pub cleanup_pending: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup_notice: Option<String>,
}
impl CourseRemovalView {
    pub fn from_outcome(outcome: &CourseRemovalOutcome) -> Self {
        Self {
            receipt: outcome.receipt.clone(),
            replayed: outcome.replayed,
            cleanup_pending: outcome.cleanup.cleanup_files.len(),
            cleanup_notice: None,
        }
    }
}

/// Every entry uses the same atomic repository mutation and cached-playback
/// retirement. The playback lock also fences a concurrent old deletion replay:
/// replaying a receipt never invalidates a newly imported course with that ID.
pub fn remove(
    materials: &dyn MaterialRepo,
    playback: &PlaybackReader,
    mutation: &CourseRemovalMutation,
) -> Result<CourseRemovalOutcome, AppError> {
    mutation
        .request
        .validate()
        .map_err(|message| AppError::Invalid(message.into()))?;
    playback.commit_course_removal(&mutation.request.material_id, || {
        materials
            .remove_my_course(mutation)
            .map_err(AppError::Storage)
    })
}
impl App {
    pub fn remove_my_course(
        &self,
        request: RemoveMyCourseRequest,
    ) -> Result<CourseRemovalView, AppError> {
        let outcome = remove(
            self.stores.materials.as_ref(),
            &self.playback_reader(),
            &CourseRemovalMutation {
                request,
                related_jobs: vec![],
                owned_files: vec![],
            },
        )?;
        Ok(CourseRemovalView::from_outcome(&outcome))
    }
}
