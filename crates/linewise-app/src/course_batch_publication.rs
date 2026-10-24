//! Shared publication entry. A committed batch stays successful even when an
//! optional playback projection cannot be refreshed.
use crate::{App, AppError};
use linewise_core::course_batch_publication::{
    CourseBatchAppendMutation, CourseBatchAppendOutcome, CourseBatchCursor,
};
impl App {
    pub fn publish_prepared_course(
        &self,
        mutation: &linewise_core::execution::PreparedCourseMutation,
    ) -> Result<(), AppError> {
        let mut prepared = mutation.expected.clone();
        prepared.analyses = mutation.analyses.iter().cloned().map(Some).collect();
        let course = crate::workspace::course_from_snapshot(&prepared)?;
        self.playback_reader()
            .commit_prepared_course(course, mutation.next_media.clone(), || {
                self.stores
                    .materials
                    .publish_prepared_course(mutation)
                    .map_err(AppError::from)
            })
    }
    pub fn publish_course_batch_analyses(
        &self,
        mutation: &linewise_core::course_batch_publication::CourseBatchAnalysisMutation,
    ) -> Result<linewise_core::course_batch_publication::CourseBatchAnalysisOutcome, AppError> {
        // Storage owns the prefix/lease and per-row CAS. A successful write
        // never issues a playback intent or invalidates the active session.
        Ok(self
            .stores
            .materials
            .publish_course_batch_analyses(mutation)?)
    }
    pub fn course_batch_cursor(
        &self,
        material_id: &str,
    ) -> Result<Option<CourseBatchCursor>, AppError> {
        Ok(self.stores.materials.course_batch_cursor(material_id)?)
    }
    pub fn append_course_batch(
        &self,
        mutation: &CourseBatchAppendMutation,
    ) -> Result<CourseBatchAppendOutcome, AppError> {
        // Cache observations are optional. Storage remains the authoritative
        // append/lease/deletion transaction, not the current UI configuration.
        let previous = self
            .stores
            .materials
            .get(&mutation.next_material.material_id)
            .ok()
            .flatten();
        let outcome = self.stores.materials.append_course_batch(mutation)?;
        if !outcome.replayed {
            if let Some(previous) = previous {
                let next = &mutation.next_material;
                if previous.material_id == next.material_id
                    && previous.source_hash == next.source_hash
                    && previous.processing_fingerprint == next.processing_fingerprint
                    && next.sentences.starts_with(&previous.sentences)
                    && next.raw.cues.starts_with(&previous.raw.cues)
                    && next.linear.cues.starts_with(&previous.linear.cues)
                {
                    if let (Ok(course), Ok(assets)) = (
                        self.course(&next.material_id),
                        self.stores.materials.media_assets(&next.material_id),
                    ) {
                        self.playback_reader().extend_course_prefix(course, assets);
                    }
                }
            }
        }
        Ok(outcome)
    }
}
