//! Course-sized processing windows and measured per-stage progress.
//!
//! These are pure shared contracts, not another queue or workflow executor.
//! A ten-minute window is scheduling input, not proof of a safe sentence cut.
//! Request UUID allocation, dispatch/raw journals, seam reconciliation,
//! atomic course append and deletion fencing remain in their existing layers.
use crate::cachekey::content_hash;
use serde::{Deserialize, Serialize};

/// Side-channel observations only. Reporting never authorizes dispatch,
/// settles a task or changes the immutable request/raw-response identity.
pub trait StageProgressSink: Send + Sync {
    fn report(&self, measurement: MeasuredStageProgress);
    fn report_text_stream(&self, _update: crate::text_stream::TextStreamUpdate) {}
    /// Capture the observation scope before starting asynchronous IO.
    fn current_batch(&self, _stage: CourseBatchStage) -> Option<BatchPosition> {
        None
    }
    /// A low-frequency observation AFTER its business transaction committed.
    /// Real stores may wait for a short connection lock; this remains diagnostic
    /// only and never authorizes work or changes business success.
    fn report_committed(&self, measurement: MeasuredStageProgress) {
        self.report(measurement);
    }
    /// Separate diagnostics: a failed display write must not replace a genuine
    /// provider result or prevent original-response persistence.
    fn persistence_failure_count(&self) -> u64 {
        0
    }
}

/// Trusted adapter capability, frozen in the admitted command payload. Missing
/// on historical jobs means whole-file execution, never an implicit upgrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CourseBatchPolicy {
    TenMinuteOriginalV1,
}

/// Frozen scheduling only: original ASR/provider and text recipe identities stay intact.
/// Missing on admitted historical commands preserves consumer-driven prefetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudAsrSchedulingRecipe {
    IndependentSealedDeliveriesV1,
}

/// Business publication windows, independent from provider ASR request limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BusinessBatchWindowRecipe {
    ThirtyMinutesV1,
    TwentyMinutesV1,
}

/// Historical missing envelope selections keep ten-minute business windows.
pub fn business_batch_window_ms(recipe: Option<BusinessBatchWindowRecipe>) -> u64 {
    match recipe {
        None => DEFAULT_COURSE_BATCH_MS,
        Some(BusinessBatchWindowRecipe::ThirtyMinutesV1) => 30 * 60 * 1000,
        Some(BusinessBatchWindowRecipe::TwentyMinutesV1) => 20 * 60 * 1000,
    }
}

/// Frozen text preparation recipe for newly admitted audio imports.
/// A missing selection never invokes translation or changes historical jobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreparationTranslationRecipe {
    NeighborContextV1,
    /// Explicit final-body translation completion; frozen only in new jobs.
    FinalTextBoundedV1,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchReviewMode {
    Disabled,
    Configured,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchReviewThinkingRecipe {
    EnabledV1,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchReviewSpec {
    pub mode: BatchReviewMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_recipe: Option<BatchReviewThinkingRecipe>,
}
impl BatchReviewSpec {
    pub fn validate(&self) -> Result<(), &'static str> {
        match (self.mode, self.thinking_recipe) {
            (BatchReviewMode::Disabled, None)
            | (BatchReviewMode::Configured, Some(BatchReviewThinkingRecipe::EnabledV1)) => Ok(()),
            _ => Err("batch review thinking recipe must be explicit for configured mode only"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoursePreparationSpec {
    pub target_language: String,
    pub translation_recipe: PreparationTranslationRecipe,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_review: Option<BatchReviewSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_batch_recipe: Option<crate::text_batch::BatchTextRecipe>,
}
impl CoursePreparationSpec {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.translation_recipe == PreparationTranslationRecipe::FinalTextBoundedV1
            && !matches!(
                self.text_batch_recipe,
                Some(
                    crate::text_batch::BatchTextRecipe::ReferencedProcessedTextV6
                        | crate::text_batch::BatchTextRecipe::EndpointProcessedTextV7
                        | crate::text_batch::BatchTextRecipe::EndpointProcessedTextV8
                )
            )
        {
            return Err("final text translation requires V6");
        }
        if let Some(review) = &self.batch_review {
            review.validate()?;
        }
        if (self.target_language.is_empty()
            && self.batch_review.is_none()
            && self.text_batch_recipe.is_none())
            || self.target_language != self.target_language.trim()
            || self.target_language.len() > 64
            || self.target_language.chars().any(char::is_control)
        {
            return Err("explicit translation target language required");
        }
        Ok(())
    }
}

pub const COURSE_BATCH_PLAN_VERSION: u32 = 1;
pub const DEFAULT_COURSE_BATCH_MS: u64 = 10 * 60 * 1000;
pub const MAX_COURSE_DURATION_MS: u64 = 4 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseBatchPlan {
    pub version: u32,
    pub source_hash: String,
    /// Frozen admitted provider/processing recipe, never live settings or keys.
    pub processing_identity: String,
    pub duration_ms: u64,
    pub target_window_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preparation: Option<CoursePreparationSpec>,
    /// Publication boundaries are independent of optional text/review roles.
    /// Missing on old plans preserves their original resegmentation recipe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentence_policy: Option<crate::offline_sentences::SentenceUnitPolicy>,
}
impl CourseBatchPlan {
    pub fn new(
        source_hash: String,
        processing_identity: String,
        duration_ms: u64,
    ) -> Result<Self, &'static str> {
        let plan = Self {
            version: COURSE_BATCH_PLAN_VERSION,
            source_hash: source_hash.to_ascii_lowercase(),
            processing_identity,
            duration_ms,
            target_window_ms: DEFAULT_COURSE_BATCH_MS,
            preparation: None,
            sentence_policy: None,
        };
        plan.validate()?;
        Ok(plan)
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if let Some(spec) = &self.preparation {
            spec.validate()?;
        }
        if self.version != COURSE_BATCH_PLAN_VERSION
            || self.source_hash.len() != 64
            || !self
                .source_hash
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || self.processing_identity.is_empty()
            || self.processing_identity.len() > 16 * 1024
            || self.processing_identity.chars().any(char::is_control)
            || !(1..=MAX_COURSE_DURATION_MS).contains(&self.duration_ms)
            || self.target_window_ms == 0
        {
            return Err("invalid course batch plan");
        }
        Ok(())
    }
    pub fn id(&self) -> Result<String, &'static str> {
        self.validate()?;
        Ok(content_hash(
            &serde_json::to_vec(self).map_err(|_| "invalid course batch encoding")?,
        ))
    }
    /// One course identity for every batch in this frozen processing plan.
    pub fn course_id(&self) -> Result<String, &'static str> {
        Ok(content_hash(
            format!("course-batches-v1:{}", self.id()?).as_bytes(),
        ))
    }
    pub fn batch_count(&self) -> Result<u64, &'static str> {
        self.validate()?;
        Ok(self.duration_ms.div_ceil(self.target_window_ms))
    }
    /// Lazy access avoids allocating all windows for an untrusted small target.
    pub fn window(&self, index: u64) -> Result<CourseBatchWindow, &'static str> {
        if index >= self.batch_count()? {
            return Err("course batch index out of range");
        }
        let start_ms = index
            .checked_mul(self.target_window_ms)
            .ok_or("course batch overflow")?;
        let end_ms = start_ms
            .saturating_add(self.target_window_ms)
            .min(self.duration_ms);
        let id = content_hash(
            &serde_json::to_vec(&("course-batch-v1", self.id()?, index, start_ms, end_ms))
                .map_err(|_| "invalid course batch identity")?,
        );
        Ok(CourseBatchWindow {
            id,
            index,
            start_ms,
            end_ms,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseBatchWindow {
    /// Business identity only. This hash is not a network request/replay UUID.
    pub id: String,
    pub index: u64,
    /// Non-overlapping ownership interval on the complete source timeline.
    pub start_ms: u64,
    pub end_ms: u64,
}
impl CourseBatchWindow {
    /// Extra source context may overlap. The owned interval stays unchanged;
    /// the caller must use actual text/audio evidence to resolve the seam.
    pub fn with_context(
        &self,
        context_ms: u64,
        source_duration_ms: u64,
    ) -> Result<CourseBatchReadWindow, &'static str> {
        if self.start_ms >= self.end_ms || self.end_ms > source_duration_ms {
            return Err("invalid course batch interval");
        }
        Ok(CourseBatchReadWindow {
            owned: self.clone(),
            read_start_ms: self.start_ms.saturating_sub(context_ms),
            read_end_ms: self
                .end_ms
                .saturating_add(context_ms)
                .min(source_duration_ms),
        })
    }
    pub fn owns_anchor(&self, source_time_ms: u64) -> bool {
        self.start_ms <= source_time_ms && source_time_ms < self.end_ms
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseBatchReadWindow {
    pub owned: CourseBatchWindow,
    pub read_start_ms: u64,
    pub read_end_ms: u64,
}
impl CourseBatchReadWindow {
    /// Provider offsets start at the actual read/context origin, not at the
    /// nominal ownership boundary. Never rewrite the original provider times.
    pub fn to_source_span(&self, start_ms: u64, end_ms: u64) -> Result<(u64, u64), &'static str> {
        if self.read_start_ms > self.owned.start_ms
            || self.read_end_ms < self.owned.end_ms
            || self.owned.start_ms >= self.owned.end_ms
            || start_ms >= end_ms
            || end_ms > self.read_end_ms.saturating_sub(self.read_start_ms)
        {
            return Err("invalid course batch local time");
        }
        Ok((self.read_start_ms + start_ms, self.read_start_ms + end_ms))
    }
}

/// Independent stage rows replace neither the historical one-stage queue
/// field nor its monotone transition rules. Different rows may run together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CourseBatchStage {
    Prepare,
    Upload,
    Asr,
    Text,
    Cleanup,
    Verification,
    /// Whole CTC call region; configured Silero may execute inside this region.
    Alignment,
    /// An independent Silero acoustic pass, distinct from combined alignment.
    Acoustic,
    Translation,
    Media,
    Publish,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageActivity {
    Waiting,
    Running,
    WaitingForProvider,
    Completed,
    /// This batch added no work for an already observed optional stage.
    Skipped,
    Stopped,
    Failed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressBasis {
    WholeSource,
    ReceivedInput,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressUnit {
    AudioMs,
    Items,
    Batches,
    Bytes,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchPosition {
    /// Zero based stable batch index; user labels add one.
    pub index: u64,
    pub total: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeasuredStageProgress {
    pub stage: CourseBatchStage,
    pub status: StageActivity,
    pub basis: ProgressBasis,
    pub unit: ProgressUnit,
    /// Observed work only: bytes sent, audio time sent/committed or items done.
    /// Upload completion is not recognizer completion or acoustic correctness.
    pub completed: u64,
    /// No supplier-internal measurement means None, not an invented estimate.
    pub total: Option<u64>,
    pub batch: Option<BatchPosition>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressMeasurementIssue {
    CompletedExceedsTotal,
    InvalidBatchPosition,
    CompletionCountsIncomplete,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressObservationScope {
    FinishedTask,
    LastMeasuredWork,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageProgressView {
    #[serde(flatten)]
    pub measurement: MeasuredStageProgress,
    pub percent: Option<u8>,
    pub measurement_issue: Option<ProgressMeasurementIssue>,
    /// A completed job retains observations, not a claim that every source
    /// batch executed this stage. Old stored records need no rewrite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_scope: Option<ProgressObservationScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_stream: Option<crate::text_stream::TextStreamSnapshot>,
}
impl MeasuredStageProgress {
    /// Bad diagnostics disable the percentage, never mutate business state or
    /// stop otherwise usable course work. The issue remains visible to callers.
    /// A settled cancellation keeps the measured prefix but cannot advertise
    /// that an old stage is still running or that the full input completed.
    pub fn view_for_task(&self, state: crate::TaskLifecycle) -> StageProgressView {
        let mut view = self.view();
        if state == crate::TaskLifecycle::Completed {
            view.observation_scope = Some(ProgressObservationScope::FinishedTask);
            // Counts still describe their actual observation. Never promote
            // the last nonempty batch to an invented whole-course total.
            if self.basis == ProgressBasis::ReceivedInput
                && self.unit == ProgressUnit::Items
                && self.stage != CourseBatchStage::Text
                && self.batch.is_some()
                && self.status != StageActivity::Skipped
            {
                view.observation_scope = Some(ProgressObservationScope::LastMeasuredWork);
                view.percent = None;
            }
            view.measurement.batch = None;
        }
        if matches!(
            state,
            crate::TaskLifecycle::Completed
                | crate::TaskLifecycle::Cancelled
                | crate::TaskLifecycle::NeedsManual
                | crate::TaskLifecycle::AwaitingRetry
                | crate::TaskLifecycle::Interrupted
        ) && matches!(
            view.measurement.status,
            StageActivity::Waiting | StageActivity::Running | StageActivity::WaitingForProvider
        ) {
            // Only the view of unfinished activity changes. Completed work,
            // failures and measured prefix counts remain durable observations.
            // Cancelling still owns its worker until actual exit is proved.
            view.measurement.status = StageActivity::Stopped;
        }
        view
    }
    pub fn view(&self) -> StageProgressView {
        let issue = if self
            .batch
            .as_ref()
            .is_some_and(|b| b.total == 0 || b.index >= b.total)
        {
            Some(ProgressMeasurementIssue::InvalidBatchPosition)
        } else if self.total.is_some_and(|n| self.completed > n) {
            Some(ProgressMeasurementIssue::CompletedExceedsTotal)
        } else if self.status == StageActivity::Completed
            && self.total.is_some_and(|n| self.completed != n)
        {
            Some(ProgressMeasurementIssue::CompletionCountsIncomplete)
        } else {
            None
        };
        let percent = if issue.is_some() || self.status == StageActivity::Skipped {
            None
        } else {
            self.total
                .filter(|n| *n > 0)
                .map(|n| (u128::from(self.completed) * 100 / u128::from(n)) as u8)
        };
        StageProgressView {
            measurement: self.clone(),
            percent,
            measurement_issue: issue,
            observation_scope: None,
            text_stream: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plan(duration_ms: u64) -> CourseBatchPlan {
        CourseBatchPlan::new(
            "a".repeat(64),
            "admitted-provider-and-processing-v1".into(),
            duration_ms,
        )
        .unwrap()
    }
    fn progress(stage: CourseBatchStage, done: u64, total: Option<u64>) -> MeasuredStageProgress {
        MeasuredStageProgress {
            stage,
            status: StageActivity::Running,
            basis: ProgressBasis::ReceivedInput,
            unit: ProgressUnit::Items,
            completed: done,
            total,
            batch: None,
        }
    }
    #[test]
    fn ninety_minutes_owns_nine_contiguous_ten_minute_windows() {
        let p = plan(90 * 60 * 1000);
        assert_eq!(p.batch_count(), Ok(9));
        let windows = (0..9).map(|i| p.window(i).unwrap()).collect::<Vec<_>>();
        assert_eq!(windows[0].start_ms, 0);
        assert_eq!(windows[8].end_ms, p.duration_ms);
        for pair in windows.windows(2) {
            assert_eq!(pair[0].end_ms, pair[1].start_ms);
            assert_ne!(pair[0].id, pair[1].id);
        }
        assert!(p.window(9).is_err());
    }
    #[test]
    fn explicit_sentence_policy_changes_identity_without_upgrading_legacy_bytes() {
        let old = plan(1_200_000);
        let bytes = serde_json::to_vec(&old).unwrap();
        assert!(!serde_json::to_value(&old)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("sentence_policy"));
        let restored: CourseBatchPlan = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(serde_json::to_vec(&restored).unwrap(), bytes);
        let mut next = old.clone();
        next.sentence_policy = Some(crate::offline_sentences::SentenceUnitPolicy::SentenceFirstV1);
        assert_ne!(old.id().unwrap(), next.id().unwrap());
        assert_ne!(old.course_id().unwrap(), next.course_id().unwrap());
        assert_ne!(old.window(0).unwrap().id, next.window(0).unwrap().id);
        assert_eq!(
            serde_json::to_value(&next).unwrap()["sentence_policy"],
            "sentence_first_v1"
        );
    }
    #[test]
    fn short_tail_preserves_actual_course_end_without_padding() {
        let p = plan(4_607_675);
        assert_eq!(p.batch_count(), Ok(8));
        let last = p.window(7).unwrap();
        assert_eq!((last.start_ms, last.end_ms), (4_200_000, 4_607_675));
    }
    #[test]
    fn saved_plan_replay_keeps_ids_but_changed_recipe_cannot_impersonate_batch() {
        let p = plan(1_200_000);
        let encoded = serde_json::to_vec(&p).unwrap();
        let restored: CourseBatchPlan = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(p.window(1), restored.window(1));
        let mut changed = p.clone();
        changed.processing_identity = "different-provider-v1".into();
        assert_ne!(p.window(1).unwrap().id, changed.window(1).unwrap().id);
    }
    #[test]
    fn input_and_window_recipe_are_both_part_of_batch_identity() {
        let p = plan(1_200_000);
        let mut source = p.clone();
        source.source_hash = "b".repeat(64);
        let mut window = p.clone();
        window.target_window_ms = 300_000;
        assert_ne!(p.id().unwrap(), source.id().unwrap());
        assert_ne!(p.id().unwrap(), window.id().unwrap());
    }
    #[test]
    fn context_overlap_does_not_change_ownership_and_uses_read_origin_for_times() {
        let p = plan(1_300_000);
        let one = p.window(0).unwrap();
        let two = p.window(1).unwrap();
        let read = two.with_context(2_000, p.duration_ms).unwrap();
        assert_eq!((read.read_start_ms, read.read_end_ms), (598_000, 1_202_000));
        assert!(!one.owns_anchor(600_000));
        assert!(two.owns_anchor(600_000));
        assert_eq!(read.to_source_span(2_100, 2_500), Ok((600_100, 600_500)));
        assert!(read.to_source_span(0, 604_001).is_err());
    }
    #[test]
    fn context_clamps_only_to_real_source_edges() {
        let p = plan(601_000);
        assert_eq!(
            p.window(0)
                .unwrap()
                .with_context(u64::MAX, p.duration_ms)
                .unwrap()
                .read_start_ms,
            0
        );
        assert_eq!(
            p.window(1)
                .unwrap()
                .with_context(u64::MAX, p.duration_ms)
                .unwrap()
                .read_end_ms,
            p.duration_ms
        );
    }
    #[test]
    fn invalid_empty_and_unbounded_plans_cannot_allocate_or_produce_windows() {
        for duration in [0, MAX_COURSE_DURATION_MS + 1, u64::MAX] {
            assert!(CourseBatchPlan::new("a".repeat(64), "recipe".into(), duration).is_err());
        }
        let mut p = plan(1);
        p.target_window_ms = 0;
        assert!(p.window(0).is_err());
        let mut p = plan(1);
        p.source_hash = "not-a-hash".into();
        assert!(p.id().is_err());
    }
    #[test]
    fn asr_uses_whole_source_and_text_counts_can_decrease_when_input_arrives() {
        let mut asr = progress(CourseBatchStage::Asr, 30_000, Some(90_000));
        asr.basis = ProgressBasis::WholeSource;
        asr.unit = ProgressUnit::AudioMs;
        assert_eq!(asr.view().percent, Some(33));
        let mut text = progress(CourseBatchStage::Text, 9, Some(10));
        assert_eq!(text.view().percent, Some(90));
        text.total = Some(45);
        assert_eq!(text.view().percent, Some(20));
        assert_eq!(text.completed, 9);
    }
    #[test]
    fn unknown_provider_progress_and_zero_received_input_have_no_percentage() {
        let mut p = progress(CourseBatchStage::Asr, 0, None);
        p.status = StageActivity::WaitingForProvider;
        assert_eq!(p.view().percent, None);
        assert_eq!(p.view().measurement_issue, None);
        assert_eq!(
            progress(CourseBatchStage::Text, 0, Some(0)).view().percent,
            None
        );
    }
    #[test]
    fn upload_complete_cannot_complete_the_recognizer_row() {
        let mut upload = progress(CourseBatchStage::Upload, 76_000, Some(76_000));
        upload.unit = ProgressUnit::AudioMs;
        upload.status = StageActivity::Completed;
        let asr = progress(CourseBatchStage::Asr, 0, None);
        assert_eq!(upload.view().percent, Some(100));
        assert_eq!(asr.view().percent, None);
        assert_ne!(asr.status, StageActivity::Completed);
    }
    #[test]
    fn invalid_measurement_is_marked_not_clamped_to_fake_success() {
        let bad = progress(CourseBatchStage::Text, 11, Some(10)).view();
        assert_eq!(bad.percent, None);
        assert_eq!(
            bad.measurement_issue,
            Some(ProgressMeasurementIssue::CompletedExceedsTotal)
        );
        let mut p = progress(CourseBatchStage::Text, 5, Some(10));
        p.status = StageActivity::Completed;
        assert_eq!(
            p.view().measurement_issue,
            Some(ProgressMeasurementIssue::CompletionCountsIncomplete)
        );
    }
    #[test]
    fn large_real_counters_do_not_overflow_percentage_calculation() {
        assert_eq!(
            progress(CourseBatchStage::Media, u64::MAX - 1, Some(u64::MAX))
                .view()
                .percent,
            Some(99)
        );
    }
    #[test]
    fn wire_view_contains_measured_counts_and_independent_scope() {
        let mut p = progress(CourseBatchStage::Text, 9, Some(45));
        p.batch = Some(BatchPosition { index: 1, total: 9 });
        let v = serde_json::to_value(p.view()).unwrap();
        assert_eq!(v["stage"], "text");
        assert_eq!(v["basis"], "received_input");
        assert_eq!(v["completed"], 9);
        assert_eq!(v["total"], 45);
        assert_eq!(v["percent"], 20);
        assert_eq!(v["batch"]["index"], 1);
    }
    #[test]
    fn settled_cancel_keeps_prefix_counts_and_marks_old_stage_stopped() {
        let p = progress(CourseBatchStage::Asr, 30, Some(100));
        let v = p.view_for_task(crate::TaskLifecycle::Cancelled);
        assert_eq!(v.percent, Some(30));
        assert_eq!(v.measurement.completed, 30);
        assert_eq!(v.measurement.status, StageActivity::Stopped);
        assert_eq!(
            p.view_for_task(crate::TaskLifecycle::Cancelling)
                .measurement
                .status,
            StageActivity::Running
        );
    }
}

/// Publish through an observed complete cue boundary; the remaining sound is
/// read again by the next request, rather than cutting a sentence at ten minutes.
/// If no terminal punctuation exists, keep the observed range explicitly coarse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CourseBatchPrefix {
    pub cue_count: usize,
    pub next_start_ms: u64,
    pub coarse_tail: bool,
}
pub fn course_batch_prefix(
    track: &crate::Subtitle,
    last_batch: bool,
    read_end_ms: u64,
) -> Result<CourseBatchPrefix, &'static str> {
    crate::validate_subtitle(track).map_err(|_| "invalid batch subtitle")?;
    if read_end_ms == 0 || track.cues.iter().any(|cue| cue.end_ms > read_end_ms) {
        return Err("batch cue exceeds its observed audio");
    }
    let terminal = |text: &str| {
        text.trim_end()
            .trim_end_matches(['"', '\'', '”', '’', ')', ']', '）'])
            .ends_with(['.', '?', '!', '。', '？', '！'])
    };
    if last_batch {
        return Ok(CourseBatchPrefix {
            cue_count: track.cues.len(),
            next_start_ms: read_end_ms,
            coarse_tail: track
                .cues
                .last()
                .is_some_and(|cue| cue.end_estimated || !terminal(&cue.text)),
        });
    }
    // Reuse the existing English abbreviation/decimal/quote rules on a text
    // projection. No original text or word timestamp is rewritten by this test.
    let mut joined = String::new();
    let mut ends = Vec::with_capacity(track.cues.len());
    for cue in &track.cues {
        if !joined.is_empty() {
            joined.push(' ');
        }
        joined.push_str(&cue.text);
        ends.push(joined.trim_end().len());
    }
    let english_boundaries = if track.lang.split('-').next() == Some("en") {
        Some(
            crate::offline_sentences::english_sentence_spans(&joined)
                .into_iter()
                .filter(|span| {
                    span.ending == crate::offline_sentences::SentenceEnding::TerminalPunctuation
                })
                .map(|span| joined[..span.end].trim_end().len())
                .collect::<std::collections::BTreeSet<_>>(),
        )
    } else {
        None
    };
    // Always carry the final provider cue into the next read when possible:
    // a chunk's final punctuation alone cannot prove its acoustic/semantic seam.
    if let Some((index, cue)) = track.cues.iter().enumerate().rev().find(|(index, cue)| {
        *index + 1 < track.cues.len()
            && !cue.end_estimated
            && terminal(&cue.text)
            && english_boundaries
                .as_ref()
                .is_none_or(|boundaries| boundaries.contains(&ends[*index]))
    }) {
        return Ok(CourseBatchPrefix {
            cue_count: index + 1,
            next_start_ms: cue.end_ms,
            coarse_tail: false,
        });
    }
    // No evidence for a complete final sentence is an optional enhancement
    // failure, not permission to drop content or stop the whole course.
    Ok(CourseBatchPrefix {
        cue_count: track.cues.len(),
        next_start_ms: track.cues.last().map_or(read_end_ms, |cue| cue.end_ms),
        coarse_tail: !track.cues.is_empty(),
    })
}
#[cfg(test)]
mod batch_seam_tests {
    use super::*;
    fn track(texts: &[&str]) -> crate::Subtitle {
        crate::Subtitle {
            lang: "en".into(),
            cues: texts
                .iter()
                .enumerate()
                .map(|(i, text)| crate::SubtitleCue {
                    id: i as u64,
                    start_ms: i as u64 * 1000,
                    end_ms: (i as u64 + 1) * 1000,
                    end_estimated: false,
                    text: (*text).into(),
                    words: vec![],
                })
                .collect(),
        }
    }
    #[test]
    fn unfinished_tail_is_re_read_from_last_complete_cue_boundary() {
        let source = track(&[
            "One complete sentence.",
            "Another complete sentence.",
            "And an unfinished",
        ]);
        let before = source.clone();
        let prefix = course_batch_prefix(&source, false, 3000).unwrap();
        assert_eq!(
            prefix,
            CourseBatchPrefix {
                cue_count: 2,
                next_start_ms: 2000,
                coarse_tail: false
            }
        );
        assert_eq!(source, before);
    }
    #[test]
    fn abbreviation_context_reuses_existing_english_rules() {
        let prefix = course_batch_prefix(
            &track(&["Dr.", "Smith explains the proof.", "Then he"]),
            false,
            3000,
        )
        .unwrap();
        assert_eq!(prefix.cue_count, 2);
        assert_eq!(prefix.next_start_ms, 2000);
    }
    #[test]
    fn last_cue_is_carried_even_when_it_has_a_period() {
        let prefix =
            course_batch_prefix(&track(&["First sentence.", "Last sentence."]), false, 2000)
                .unwrap();
        assert_eq!(prefix.cue_count, 1);
        assert_eq!(prefix.next_start_ms, 1000);
    }
    #[test]
    fn absent_sentence_boundary_retains_coarse_content_instead_of_failing() {
        let prefix = course_batch_prefix(
            &track(&["continuous speech without punctuation"]),
            false,
            1000,
        )
        .unwrap();
        assert!(prefix.coarse_tail);
        assert_eq!(prefix.cue_count, 1);
    }
    #[test]
    fn final_unpunctuated_tail_is_not_claimed_as_a_complete_sentence() {
        let prefix = course_batch_prefix(&track(&["A final fragment"]), true, 1000).unwrap();
        assert!(prefix.coarse_tail);
        assert_eq!(prefix.next_start_ms, 1000);
    }
    #[test]
    fn cue_beyond_observed_audio_is_a_base_integrity_failure() {
        assert!(course_batch_prefix(&track(&["Hello."]), false, 999).is_err());
    }
}

#[cfg(test)]
mod inactive_stage_projection_tests {
    use super::*;
    fn progress(status: StageActivity) -> MeasuredStageProgress {
        MeasuredStageProgress {
            stage: CourseBatchStage::Translation,
            status,
            basis: ProgressBasis::ReceivedInput,
            unit: ProgressUnit::Items,
            completed: 3,
            total: Some(10),
            batch: Some(BatchPosition { index: 1, total: 4 }),
        }
    }
    #[test]
    fn paused_retry_manual_and_interrupted_rows_stop_claiming_active_work() {
        for state in [
            crate::TaskLifecycle::NeedsManual,
            crate::TaskLifecycle::AwaitingRetry,
            crate::TaskLifecycle::Interrupted,
            crate::TaskLifecycle::Cancelled,
        ] {
            for status in [
                StageActivity::Waiting,
                StageActivity::Running,
                StageActivity::WaitingForProvider,
            ] {
                let p = progress(status);
                let mut expected = p.view();
                expected.measurement.status = StageActivity::Stopped;
                let projected = p.view_for_task(state);
                assert_eq!(projected, expected);
                assert_eq!(p.status, status);
                assert_eq!(projected.percent, Some(30));
            }
        }
    }
    #[test]
    fn active_restoring_and_cancelling_still_report_real_in_flight_activity() {
        for state in [
            crate::TaskLifecycle::Active,
            crate::TaskLifecycle::Restoring,
            crate::TaskLifecycle::Cancelling,
        ] {
            for status in [StageActivity::Running, StageActivity::WaitingForProvider] {
                let p = progress(status);
                assert_eq!(p.view_for_task(state), p.view());
            }
        }
    }
    #[test]
    fn completed_failed_skipped_and_stopped_observations_are_not_rewritten() {
        for state in [
            crate::TaskLifecycle::NeedsManual,
            crate::TaskLifecycle::AwaitingRetry,
            crate::TaskLifecycle::Interrupted,
            crate::TaskLifecycle::Cancelled,
        ] {
            for status in [
                StageActivity::Completed,
                StageActivity::Failed,
                StageActivity::Skipped,
                StageActivity::Stopped,
            ] {
                let mut p = progress(status);
                if status == StageActivity::Completed {
                    p.completed = 10;
                }
                assert_eq!(p.view_for_task(state), p.view());
            }
        }
    }
    #[test]
    fn stopping_a_view_preserves_invalid_measurement_diagnostics_and_counts() {
        let mut p = progress(StageActivity::WaitingForProvider);
        p.completed = 11;
        let before = p.view();
        let after = p.view_for_task(crate::TaskLifecycle::NeedsManual);
        assert_eq!(after.measurement.completed, 11);
        assert_eq!(after.measurement.total, Some(10));
        assert_eq!(after.percent, before.percent);
        assert_eq!(after.measurement_issue, before.measurement_issue);
        assert_eq!(after.measurement.status, StageActivity::Stopped);
    }
}

#[cfg(test)]
mod preparation_contract_tests {
    use super::*;
    fn spec(target: &str) -> CoursePreparationSpec {
        CoursePreparationSpec {
            text_batch_recipe: None,
            target_language: target.into(),
            translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
            batch_review: None,
        }
    }
    #[test]
    fn missing_selection_preserves_legacy_plan_bytes_and_identity() {
        let p = CourseBatchPlan::new("a".repeat(64), "provider-v1".into(), 601_000).unwrap();
        let legacy = serde_json::json!({"version":1,"source_hash":"a".repeat(64),"processing_identity":"provider-v1","duration_ms":601_000,"target_window_ms":600_000});
        assert_eq!(serde_json::to_value(&p).unwrap(), legacy);
        let decoded: CourseBatchPlan = serde_json::from_value(legacy).unwrap();
        assert_eq!(decoded.preparation, None);
        assert_eq!(decoded.id(), p.id());
    }
    #[test]
    fn preparation_selection_and_target_are_part_of_same_course_identity() {
        let mut p = CourseBatchPlan::new("a".repeat(64), "provider-v1".into(), 601_000).unwrap();
        let original = p.course_id().unwrap();
        p.preparation = Some(spec("zh"));
        let chinese = p.course_id().unwrap();
        p.preparation = Some(spec("en"));
        let english = p.course_id().unwrap();
        assert_ne!(original, chinese);
        assert_ne!(chinese, english);
        assert_ne!(p.window(0).unwrap().id, p.window(1).unwrap().id);
        let restored: CourseBatchPlan =
            serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(restored, p);
    }
    #[test]
    fn explicit_target_is_required_and_unknown_recipes_are_rejected() {
        for bad in ["", " ", " zh", "zh ", "zh\n"] {
            assert!(spec(bad).validate().is_err());
        }
        for valid in ["zh", "en", "zh-Hans", "es"] {
            assert!(spec(valid).validate().is_ok());
        }
        assert!(serde_json::from_value::<CoursePreparationSpec>(
            serde_json::json!({"target_language":"zh","translation_recipe":"future_unknown"})
        )
        .is_err());
        assert!(serde_json::from_value::<CoursePreparationSpec>(
            serde_json::json!({"translation_recipe":"neighbor_context_v1"})
        )
        .is_err());
    }
    #[test]
    fn review_mode_is_explicit_and_legacy_none_has_identical_bytes() {
        let legacy =
            serde_json::json!({"target_language":"zh","translation_recipe":"neighbor_context_v1"});
        assert_eq!(serde_json::to_value(spec("zh")).unwrap(), legacy);
        assert!(serde_json::from_value::<CoursePreparationSpec>(legacy)
            .unwrap()
            .batch_review
            .is_none());
        let disabled = BatchReviewSpec {
            mode: BatchReviewMode::Disabled,
            thinking_recipe: None,
        };
        assert_eq!(
            serde_json::to_value(&disabled).unwrap(),
            serde_json::json!({"mode":"disabled"})
        );
        let configured = BatchReviewSpec {
            mode: BatchReviewMode::Configured,
            thinking_recipe: Some(BatchReviewThinkingRecipe::EnabledV1),
        };
        assert_eq!(
            serde_json::to_value(&configured).unwrap(),
            serde_json::json!({"mode":"configured","thinking_recipe":"enabled_v1"})
        );
        assert!(BatchReviewSpec {
            mode: BatchReviewMode::Configured,
            thinking_recipe: None
        }
        .validate()
        .is_err());
        assert!(BatchReviewSpec {
            mode: BatchReviewMode::Disabled,
            thinking_recipe: Some(BatchReviewThinkingRecipe::EnabledV1)
        }
        .validate()
        .is_err());
    }
    #[test]
    fn new_review_modes_allow_explicit_source_only_without_relaxing_legacy_target_rules() {
        assert!(spec("").validate().is_err());
        for mode in [BatchReviewMode::Disabled, BatchReviewMode::Configured] {
            let mut next = spec("");
            next.batch_review = Some(BatchReviewSpec {
                mode,
                thinking_recipe: (mode == BatchReviewMode::Configured)
                    .then_some(BatchReviewThinkingRecipe::EnabledV1),
            });
            assert!(next.validate().is_ok());
            let mut plan = CourseBatchPlan::new("a".repeat(64), "provider".into(), 1000).unwrap();
            let old_id = plan.id().unwrap();
            plan.preparation = Some(next);
            assert_ne!(plan.id().unwrap(), old_id);
        }
    }
}

#[cfg(test)]
mod business_batch_window_contract_tests {
    use super::*;
    #[test]
    fn business_window_none_keeps_legacy_plan_and_course_goldens() {
        assert_eq!(DEFAULT_COURSE_BATCH_MS, 600_000);
        assert_eq!(business_batch_window_ms(None), 600_000);
        let plan = CourseBatchPlan::new(
            content_hash(b"business-window-fixture"),
            "fixture-service".into(),
            5_400_000,
        )
        .unwrap();
        assert_eq!(
            plan.id().unwrap(),
            "7cc5d2eca858aeb009ee5ae21dcd00d9c5252a5386d3dfc16e7c3a92870371ad"
        );
        assert_eq!(
            plan.course_id().unwrap(),
            "a1cd00124e3146696673632dd31255fd5973466b686780f1aeb9188cf6cb2cd6"
        );
        assert_eq!(plan.batch_count().unwrap(), 9);
        assert_eq!(plan.window(0).unwrap().end_ms, 600_000);
    }
    #[test]
    fn business_window_thirty_minutes_makes_three_windows_for_ninety_minutes() {
        let recipe = BusinessBatchWindowRecipe::ThirtyMinutesV1;
        assert_eq!(
            serde_json::to_string(&recipe).unwrap(),
            "\"thirty_minutes_v1\""
        );
        assert!(serde_json::from_str::<BusinessBatchWindowRecipe>("\"future_window\"").is_err());
        let mut plan = CourseBatchPlan::new(
            content_hash(b"business-window-fixture"),
            "fixture-service".into(),
            5_400_000,
        )
        .unwrap();
        let old = plan.id().unwrap();
        plan.target_window_ms = business_batch_window_ms(Some(recipe));
        assert_eq!(plan.target_window_ms, 1_800_000);
        assert_eq!(plan.batch_count().unwrap(), 3);
        assert_ne!(plan.id().unwrap(), old);
        assert_eq!(
            (
                plan.window(0).unwrap().start_ms,
                plan.window(2).unwrap().end_ms
            ),
            (0, 5_400_000)
        );
        assert_eq!(plan.window(1).unwrap().start_ms, 1_800_000);
    }
}

#[cfg(test)]
mod final_text_translation_recipe_tests {
    use super::*;
    #[test]
    fn final_completion_is_explicit_new_v6_identity_and_legacy_shape_is_unchanged() {
        let old = serde_json::json!({"target_language":"zh","translation_recipe":"neighbor_context_v1","text_batch_recipe":"referenced_processed_text_v6"});
        let legacy: CoursePreparationSpec = serde_json::from_value(old.clone()).unwrap();
        assert!(legacy.validate().is_ok());
        assert_eq!(serde_json::to_value(&legacy).unwrap(), old);
        let mut new = legacy.clone();
        new.translation_recipe = PreparationTranslationRecipe::FinalTextBoundedV1;
        assert!(new.validate().is_ok());
        assert_ne!(
            serde_json::to_vec(&legacy).unwrap(),
            serde_json::to_vec(&new).unwrap()
        );
        new.text_batch_recipe = Some(crate::text_batch::BatchTextRecipe::EndpointProcessedTextV7);
        assert!(new.validate().is_ok());
        new.text_batch_recipe = Some(crate::text_batch::BatchTextRecipe::SemanticTextFirstV5);
        assert!(new.validate().is_err());
    }
}

#[cfg(test)]
mod completed_stage_observation_tests {
    use super::*;
    #[test]
    fn completed_job_clears_old_batch_labels_without_inventing_counts_or_success() {
        for stage in [
            CourseBatchStage::Prepare,
            CourseBatchStage::Verification,
            CourseBatchStage::Alignment,
            CourseBatchStage::Acoustic,
            CourseBatchStage::Cleanup,
            CourseBatchStage::Translation,
        ] {
            for status in [
                StageActivity::Waiting,
                StageActivity::Running,
                StageActivity::WaitingForProvider,
                StageActivity::Completed,
                StageActivity::Failed,
                StageActivity::Stopped,
            ] {
                let measurement = MeasuredStageProgress {
                    stage,
                    status,
                    basis: ProgressBasis::ReceivedInput,
                    unit: ProgressUnit::Items,
                    completed: 149,
                    total: Some(149),
                    batch: Some(BatchPosition { index: 2, total: 4 }),
                };
                let before = serde_json::to_vec(&measurement).unwrap();
                let view = measurement.view_for_task(crate::TaskLifecycle::Completed);
                assert!(view.measurement.batch.is_none());
                assert_eq!(
                    view.observation_scope,
                    Some(ProgressObservationScope::LastMeasuredWork)
                );
                assert_eq!(
                    (view.measurement.completed, view.measurement.total),
                    (149, Some(149))
                );
                assert!(view.percent.is_none());
                assert_eq!(
                    view.measurement.status,
                    if matches!(
                        status,
                        StageActivity::Waiting
                            | StageActivity::Running
                            | StageActivity::WaitingForProvider
                    ) {
                        StageActivity::Stopped
                    } else {
                        status
                    }
                );
                assert_eq!(serde_json::to_vec(&measurement).unwrap(), before);
            }
        }
    }
    #[test]
    fn skipped_is_not_a_fabricated_one_hundred_percent_completion() {
        let p = MeasuredStageProgress {
            stage: CourseBatchStage::Translation,
            status: StageActivity::Skipped,
            basis: ProgressBasis::ReceivedInput,
            unit: ProgressUnit::Items,
            completed: 0,
            total: Some(0),
            batch: Some(BatchPosition { index: 3, total: 4 }),
        };
        let active = p.view_for_task(crate::TaskLifecycle::Active);
        assert_eq!(active.measurement.batch, p.batch);
        assert!(active.percent.is_none());
        assert!(active.measurement_issue.is_none());
        assert!(active.observation_scope.is_none());
        let completed = p.view_for_task(crate::TaskLifecycle::Completed);
        assert!(completed.measurement.batch.is_none());
        assert_eq!(completed.measurement.status, StageActivity::Skipped);
        assert_eq!(
            serde_json::from_slice::<MeasuredStageProgress>(&serde_json::to_vec(&p).unwrap())
                .unwrap(),
            p
        );
    }
    #[test]
    fn whole_source_and_accumulated_text_counts_keep_their_true_completion() {
        for stage in [
            CourseBatchStage::Text,
            CourseBatchStage::Asr,
            CourseBatchStage::Upload,
            CourseBatchStage::Publish,
            CourseBatchStage::Media,
        ] {
            let p = MeasuredStageProgress {
                stage,
                status: StageActivity::Completed,
                basis: if stage == CourseBatchStage::Text {
                    ProgressBasis::ReceivedInput
                } else {
                    ProgressBasis::WholeSource
                },
                unit: ProgressUnit::Items,
                completed: 4,
                total: Some(4),
                batch: Some(BatchPosition { index: 3, total: 4 }),
            };
            let v = p.view_for_task(crate::TaskLifecycle::Completed);
            assert_eq!(v.percent, Some(100));
            assert_eq!(
                v.observation_scope,
                Some(ProgressObservationScope::FinishedTask)
            );
            assert!(v.measurement.batch.is_none());
            assert_eq!(p.view_for_task(crate::TaskLifecycle::Active), p.view());
        }
    }
}
