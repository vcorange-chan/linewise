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
        };
        plan.validate()?;
        Ok(plan)
    }
    pub fn validate(&self) -> Result<(), &'static str> {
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageProgressView {
    #[serde(flatten)]
    pub measurement: MeasuredStageProgress,
    pub percent: Option<u8>,
    pub measurement_issue: Option<ProgressMeasurementIssue>,
}
impl MeasuredStageProgress {
    /// Bad diagnostics disable the percentage, never mutate business state or
    /// stop otherwise usable course work. The issue remains visible to callers.
    /// A settled cancellation keeps the measured prefix but cannot advertise
    /// that an old stage is still running or that the full input completed.
    pub fn view_for_task(&self, state: crate::TaskLifecycle) -> StageProgressView {
        let mut view = self.view();
        if state == crate::TaskLifecycle::Cancelled {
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
        let percent = if issue.is_some() {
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
