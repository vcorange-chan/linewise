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
        let commit = || {
            self.stores
                .materials
                .publish_prepared_course(mutation)
                .map_err(AppError::from)
        };
        match &mutation.next_media {
            Some(media) => {
                self.playback_reader()
                    .commit_prepared_course(course, media.clone(), commit)
            }
            None => self.playback_reader().commit_prepared_text(course, commit),
        }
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
    pub fn course_batch_snapshot(
        &self,
        material_id: &str,
    ) -> Result<Option<linewise_core::execution::MaterialReviewSnapshot>, AppError> {
        Ok(self.stores.materials.review_snapshot(material_id)?)
    }
    pub fn append_course_batch(
        &self,
        mutation: &CourseBatchAppendMutation,
    ) -> Result<CourseBatchAppendOutcome, AppError> {
        if let Some(prepared) = &mutation.prepared_media {
            let mut analyses = prepared
                .expected_prefix
                .as_ref()
                .map(|s| s.analyses.clone())
                .unwrap_or_default();
            let mut choices = prepared
                .expected_prefix
                .as_ref()
                .map(|s| s.choices.clone())
                .unwrap_or_default();
            let seam_previous = prepared.expected_prefix.as_ref().filter(|previous| {
                linewise_core::batch_audio_seam::preserves_prefix(
                    &previous.material,
                    &mutation.next_material,
                )
            });
            let previous_course = seam_previous
                .map(crate::workspace::course_from_snapshot)
                .transpose()?;
            if let Some(previous) = seam_previous {
                linewise_core::batch_audio_seam::rebind_choices(
                    &previous.material,
                    &mutation.next_material,
                    &mut choices,
                );
            }
            let old = analyses.len();
            analyses.extend(mutation.new_analyses.iter().cloned().map(Some));
            choices.extend(
                mutation
                    .next_material
                    .sentence_ids()
                    .into_iter()
                    .skip(old)
                    .map(|id| linewise_core::execution::SentenceChoice {
                        sentence_id: id,
                        ..Default::default()
                    }),
            );
            let next = linewise_core::execution::MaterialReviewSnapshot {
                material: mutation.next_material.clone(),
                analyses,
                choices,
            };
            let course = crate::workspace::course_from_snapshot(&next)?;
            return self.playback_reader().commit_prepared_batch(
                course,
                prepared.next_media.clone(),
                previous_course.as_ref(),
                || {
                    self.stores
                        .materials
                        .append_course_batch(mutation)
                        .map_err(AppError::from)
                },
            );
        }
        // Cache observations are optional. Storage remains the authoritative
        // append/lease/deletion transaction, not the current UI configuration.
        let previous = self
            .stores
            .materials
            .review_snapshot(&mutation.next_material.material_id)
            .ok()
            .flatten();
        let outcome = self.stores.materials.append_course_batch(mutation)?;
        if !outcome.replayed {
            if let Some(previous) = previous {
                let next = &mutation.next_material;
                if previous.material.material_id == next.material_id
                    && previous.material.source_hash == next.source_hash
                    && previous.material.processing_fingerprint == next.processing_fingerprint
                    && linewise_core::batch_audio_seam::preserves_prefix(&previous.material, next)
                {
                    if let (Ok(course), Ok(assets), Ok(old_course)) = (
                        self.course(&next.material_id),
                        self.stores.materials.media_assets(&next.material_id),
                        crate::workspace::course_from_snapshot(&previous),
                    ) {
                        self.playback_reader().extend_course_prefix_from(
                            course,
                            assets,
                            Some(&old_course),
                        );
                    }
                }
            }
        }
        Ok(outcome)
    }
}
