//! Durable user commands above provider-level tasks. No IO or dispatch proof.
use crate::{cachekey::content_hash, execution::valid_request_id, Stage, TaskLifecycle};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessingOperation {
    Subtitle,
    TextMemory,
    TextFile,
    AudioSource,
    AudioPcm,
    LocalTranscript,
    Prepare,
}

/// Payload schema validation belongs to the shared bootstrap command decoder.
/// Its typed DTO contains no credential values. A queue receipt is NOT proof of
/// an earlier business begin, provider dispatch, response, or service identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewProcessingJob {
    pub request_id: String,
    pub operation: ProcessingOperation,
    pub payload: Vec<u8>,
    pub payload_hash: String,
    pub service_identity: String,
    pub file_envelope: Option<String>,
    pub created_at_ms: i64,
}
impl NewProcessingJob {
    /// A transport hint derived from the admitted command, never an exit or
    /// dispatch proof. No additional field is serialized into old commands.
    pub fn requires_native_runtime(&self) -> bool {
        serde_json::from_slice::<serde_json::Value>(&self.payload)
            .ok()
            .is_some_and(|v| {
                v["version"] == 1
                    && v["command"].as_object().is_some_and(|c| {
                        c.len() == 1
                            && (c.contains_key("native_audio_source")
                                || c.contains_key("native_text_file")
                                || c.contains_key("offline_native_text_file")
                                || c.contains_key("native_subtitle_media"))
                    })
            })
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if !valid_request_id(&self.request_id)
            || !(0..=253_402_214_400_000).contains(&self.created_at_ms)
            || self.service_identity.is_empty()
            || self.service_identity.len() > 16 * 1024
            || self.service_identity.chars().any(char::is_control)
            || self.payload_hash != content_hash(&self.payload)
            || !serde_json::from_slice::<serde_json::Value>(&self.payload)
                .is_ok_and(|v| v.is_object())
            || self
                .file_envelope
                .as_ref()
                .is_some_and(|h| h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err("invalid processing queue command");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerLease {
    pub owner_id: String,
    pub term: u64,
}

/// This is an explicit composition-root assertion, not a database-verifiable
/// OS lock. Construct ONLY after acquiring the database's exclusive worker lock
/// and retain that lock until all old work has stopped. Never mint from a TTL.
/// Queue CAS fences writes; it cannot stop an old process's network effects.
pub struct ExclusiveWorkerProof {
    owner_id: String,
}
impl ExclusiveWorkerProof {
    pub fn after_acquiring_process_lock(owner_id: String) -> Self {
        Self { owner_id }
    }
    pub fn owner_id(&self) -> &str {
        &self.owner_id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    Ambiguous,
    Retryable,
    Manual,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderFailureDetails {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ws_message_type: Option<String>,
    pub vendor_code: Option<String>,
    pub message: String,
    pub request_id: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobFailure {
    pub kind: FailureKind,
    /// Stable non-secret code, never an arbitrary provider exception/body.
    pub code: String,
    pub task_id: Option<String>,
    /// Public, credential-redacted vendor response. Old records remain valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<ProviderFailureDetails>,
}
impl JobFailure {
    pub fn validate(&self) -> bool {
        !self.code.is_empty()
            && self.code.len() <= 256
            && self
                .code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b))
            && self.task_id.as_ref().is_none_or(|id| {
                !id.is_empty() && id.len() <= 1024 && !id.chars().any(char::is_control)
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessingJob {
    pub command: NewProcessingJob,
    pub enqueue_seq: u64,
    pub state: TaskLifecycle,
    pub stage: Option<Stage>,
    pub revision: u64,
    pub generation: u64,
    pub worker: Option<WorkerLease>,
    pub cancel_requested: bool,
    pub result: Option<Vec<u8>>,
    pub failure: Option<JobFailure>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueSnapshot {
    pub jobs: Vec<ProcessingJob>,
    pub queue_depth: u64,
}
/// Display-only current-course notice. It grants no action or evidence of
/// dispatch, completion, acoustic accuracy or successful optional processing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourseCompletionNotice {
    pub affected_sentences: u64,
}
pub fn course_completion_notice(
    state: TaskLifecycle,
    affected_sentences: u64,
) -> Option<CourseCompletionNotice> {
    (state == TaskLifecycle::Completed && affected_sentences > 0)
        .then_some(CourseCompletionNotice { affected_sentences })
}

/// Display-only stage selection. The durable queue stage remains its historical
/// high-water mark; independent measured activities can revisit text work.
/// Terminal/cancelled task labels retain their historical last stage.
pub fn current_processing_stage(
    historical: Option<Stage>,
    state: TaskLifecycle,
    progress: &[crate::course_batches::StageProgressView],
) -> Option<Stage> {
    use crate::course_batches::{CourseBatchStage as B, StageActivity as A};
    if state != TaskLifecycle::Active {
        return historical;
    }
    let asr_complete = progress.iter().any(|p| {
        p.measurement.stage == B::Asr
            && p.measurement.status == A::Completed
            && p.measurement_issue.is_none()
    });
    progress
        .iter()
        .filter(|p| p.measurement_issue.is_none())
        .filter(|p| {
            matches!(p.measurement.status, A::Running | A::WaitingForProvider)
                || (asr_complete && p.measurement.status == A::Waiting)
        })
        .filter_map(|p| {
            let (stage, rank) = match p.measurement.stage {
                B::Asr => (Stage::Asr, 0),
                B::Text => (Stage::Segment, 1),
                B::Cleanup => (Stage::Rewrite, 2),
                B::Verification => (Stage::Rewrite, 3),
                B::Translation => (Stage::Translate, 4),
                B::Media => (Stage::Mute, 5),
                // These activities have no corresponding historical Stage;
                // leave their exact names in the independent measured rows.
                B::Prepare | B::Upload | B::Alignment | B::Acoustic | B::Publish => return None,
            };
            Some((
                stage != Stage::Asr,
                p.measurement.batch.as_ref().map_or(0, |b| b.index),
                rank,
                stage,
            ))
        })
        .max_by_key(|(text, batch, rank, _)| (*text, *batch, *rank))
        .map(|(_, _, _, stage)| stage)
        .or(historical)
}

/// Status queries never carry saved source bytes or business result bodies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessingJobSummary {
    /// Published prefix can be opened before the parent job completes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_id: Option<String>,
    /// Measured per-stage observations, independent of queue transition rank.
    #[serde(default)]
    pub stage_progress: Vec<crate::course_batches::StageProgressView>,
    /// Current linked course only; old job receipts and identities stay frozen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_notice: Option<CourseCompletionNotice>,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub requires_native_runtime: bool,
    pub request_id: String,
    pub operation: ProcessingOperation,
    pub enqueue_seq: u64,
    pub state: TaskLifecycle,
    pub stage: Option<Stage>,
    pub revision: u64,
    pub generation: u64,
    pub cancel_requested: bool,
    pub created_at_ms: i64,
    pub failure: Option<JobFailure>,
    /// Advisory only: the repository's current revision/CAS remains decisive.
    pub allowed_actions: Vec<ProcessingAction>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessingAction {
    Cancel,
    Resume,
    Rename,
    Delete,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessingJobActions {
    pub request_id: String,
    pub revision: u64,
    pub allowed_actions: Vec<ProcessingAction>,
}
/// Facts come from small metadata in a single database read. No caller payload,
/// failure code or reported stopped boolean is dispatch/retry evidence.
pub struct QueueActionFacts {
    pub state: TaskLifecycle,
    pub cancel_requested: bool,
    pub is_fifo_head: bool,
    pub native_busy: bool,
    pub own_native_busy: bool,
    pub business_completed: bool,
}
pub fn queue_allowed_actions(facts: QueueActionFacts) -> Vec<ProcessingAction> {
    let mut actions = Vec::new();
    // Cancelling a live job may record intent without freeing its slot. Other
    // states, and a committed result reconciliation, would release the slot.
    let cancellation_releases = !matches!(
        facts.state,
        TaskLifecycle::Active | TaskLifecycle::Restoring
    ) || facts.business_completed;
    // A crash can retain accepted cancellation intent in Interrupted. That
    // intent must not hide the explicit action which now settles cancellation.
    let cancellation_pending = facts.cancel_requested
        && matches!(
            facts.state,
            TaskLifecycle::Active | TaskLifecycle::Restoring | TaskLifecycle::Cancelling
        );
    if !cancellation_pending
        && transition(facts.state, QueueTransition::RequestCancel).is_ok()
        && !(facts.own_native_busy && cancellation_releases)
    {
        actions.push(ProcessingAction::Cancel);
    }
    if facts.is_fifo_head
        && !facts.native_busy
        && transition(facts.state, QueueTransition::Resume).is_ok()
    {
        actions.push(ProcessingAction::Resume);
    }
    actions.push(ProcessingAction::Rename);
    if facts.state.is_terminal() && !facts.own_native_busy {
        actions.push(ProcessingAction::Delete);
    }
    actions
}

/// Presentation metadata never participates in command identity or worker CAS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobDisplay {
    pub material_id: Option<String>,
    pub request_id: String,
    pub display_name: String,
    pub hidden: bool,
}

/// A narrow, durable per-file cleanup entry after queue deletion. It carries
/// no command text, title, failure or business result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobCleanupFile {
    pub path: String,
    pub owned_root: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobPurgePlan {
    pub request_id: String,
    pub retained_shared_evidence: bool,
    pub cleanup_files: Vec<JobCleanupFile>,
}

pub fn normalize_display_name(value: &str) -> Result<String, &'static str> {
    let name = value.trim();
    if name.is_empty() || name.chars().count() > 255 || name.chars().any(char::is_control) {
        return Err("metadata.invalid_display_name");
    }
    Ok(name.to_owned())
}
/// Allocate a display-only default filename without changing existing labels.
/// The last extension is retained; colliding defaults receive 1, 2, ... before
/// that extension. Names are compared exactly as the UI displays them.
pub fn unique_default_display_name(
    default_name: &str,
    occupied_names: &[String],
) -> Result<String, &'static str> {
    let name = normalize_display_name(default_name)?;
    let occupied = occupied_names
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    if !occupied.contains(name.as_str()) {
        return Ok(name);
    }
    let (stem, extension) = name
        .rsplit_once('.')
        .filter(|(stem, extension)| !stem.is_empty() && !extension.is_empty())
        .map_or((name.as_str(), String::new()), |(stem, extension)| {
            (stem, format!(".{extension}"))
        });
    let extension_chars = extension.chars().count();
    for number in 1..=u64::MAX {
        let suffix = number.to_string();
        let room = 255usize
            .checked_sub(extension_chars + suffix.len())
            .ok_or("metadata.display_name_exhausted")?;
        let candidate = format!(
            "{}{}{}",
            stem.chars().take(room).collect::<String>(),
            suffix,
            extension
        );
        if !occupied.contains(candidate.as_str()) {
            return Ok(candidate);
        }
    }
    Err("metadata.display_name_exhausted")
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueOverview {
    pub jobs: Vec<ProcessingJobSummary>,
    pub queue_depth: u64,
}
impl QueueOverview {
    /// Explains the existing FIFO wait. This grants no action or exit proof.
    pub fn blocked_by(&self) -> Option<&ProcessingJobSummary> {
        if self.queue_depth == 0 {
            return None;
        }
        self.jobs
            .iter()
            .filter(|job| !job.state.is_terminal())
            .min_by_key(|job| job.enqueue_seq)
            .filter(|job| {
                matches!(
                    job.state,
                    TaskLifecycle::NeedsManual
                        | TaskLifecycle::AwaitingRetry
                        | TaskLifecycle::Interrupted
                )
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueTransition {
    Claim,
    Resume,
    Advance,
    RetryableFailure,
    ManualFailure,
    Complete,
    RequestCancel,
    SettleCancel,
    Recover,
}
/// Single source of lifecycle transitions. Admission/capacity and owner CAS are
/// repository concerns; dispatch retry eligibility remains in dispatch_audit.
pub fn transition(
    state: TaskLifecycle,
    event: QueueTransition,
) -> Result<TaskLifecycle, &'static str> {
    use QueueTransition as E;
    use TaskLifecycle as S;
    match (state, event) {
        (S::Queued, E::Claim) => Ok(S::Active),
        (S::AwaitingRetry | S::NeedsManual, E::Resume) => Ok(S::Active),
        (S::Interrupted, E::Resume) => Ok(S::Restoring),
        (S::Active | S::Restoring, E::Advance) => Ok(S::Active),
        (S::Active | S::Restoring, E::RetryableFailure) => Ok(S::AwaitingRetry),
        (S::Active | S::Restoring, E::ManualFailure) => Ok(S::NeedsManual),
        (S::Active | S::Restoring, E::Complete) => Ok(S::Completed),
        (S::Active | S::Restoring, E::RequestCancel) => Ok(S::Cancelling),
        (S::Queued | S::AwaitingRetry | S::NeedsManual | S::Interrupted, E::RequestCancel) => {
            Ok(S::Cancelled)
        }
        (S::Cancelling, E::SettleCancel) => Ok(S::Cancelled),
        (S::Active | S::Restoring | S::Cancelling, E::Recover) => Ok(S::Interrupted),
        _ => Err("invalid processing queue transition"),
    }
}
pub const fn stage_rank(stage: Stage) -> u8 {
    match stage {
        Stage::Asr => 0,
        Stage::Segment => 1,
        Stage::Refill => 2,
        Stage::Resegment => 3,
        Stage::Rewrite => 4,
        Stage::Mute => 5,
        Stage::Translate => 6,
        Stage::Export => 7,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn queue_summary(seq: u64, state: TaskLifecycle) -> ProcessingJobSummary {
        ProcessingJobSummary {
            material_id: None,
            stage_progress: Vec::new(),
            completion_notice: None,
            display_name: format!("course-{seq}.mp4"),
            requires_native_runtime: false,
            request_id: format!("job-{seq}"),
            operation: ProcessingOperation::Subtitle,
            enqueue_seq: seq,
            state,
            stage: None,
            revision: 1,
            generation: 0,
            cancel_requested: false,
            created_at_ms: 0,
            failure: None,
            allowed_actions: Vec::new(),
        }
    }

    #[test]
    fn measured_activity_projects_current_stage_without_mutating_history() {
        use crate::course_batches::*;
        let row = |stage, status, batch, completed| {
            MeasuredStageProgress {
                stage,
                status,
                basis: ProgressBasis::ReceivedInput,
                unit: ProgressUnit::Items,
                completed,
                total: Some(10),
                batch: Some(BatchPosition {
                    index: batch,
                    total: 8,
                }),
            }
            .view()
        };
        let mut rows = vec![
            row(CourseBatchStage::Asr, StageActivity::Completed, 7, 10),
            row(
                CourseBatchStage::Text,
                StageActivity::WaitingForProvider,
                0,
                0,
            ),
        ];
        for activity in [
            StageActivity::Running,
            StageActivity::WaitingForProvider,
            StageActivity::Waiting,
        ] {
            rows[1].measurement.status = activity;
            assert_eq!(
                current_processing_stage(Some(Stage::Asr), TaskLifecycle::Active, &rows),
                Some(Stage::Segment)
            );
        }
        // Real concurrent ASR work remains measured separately from text.
        rows[0] = row(CourseBatchStage::Asr, StageActivity::Running, 7, 5);
        rows[1] = row(
            CourseBatchStage::Text,
            StageActivity::WaitingForProvider,
            1,
            3,
        );
        assert_eq!(
            current_processing_stage(Some(Stage::Asr), TaskLifecycle::Active, &rows),
            Some(Stage::Segment)
        );
        rows.push(row(
            CourseBatchStage::Translation,
            StageActivity::Running,
            0,
            5,
        ));
        assert_eq!(
            current_processing_stage(Some(Stage::Translate), TaskLifecycle::Active, &rows),
            Some(Stage::Segment)
        );
        for state in [
            TaskLifecycle::Cancelled,
            TaskLifecycle::NeedsManual,
            TaskLifecycle::Completed,
            TaskLifecycle::Cancelling,
            TaskLifecycle::Restoring,
        ] {
            assert_eq!(
                current_processing_stage(Some(Stage::Asr), state, &rows),
                Some(Stage::Asr)
            );
        }
        assert_eq!(
            current_processing_stage(Some(Stage::Asr), TaskLifecycle::Active, &[]),
            Some(Stage::Asr)
        );
        rows[1] = row(CourseBatchStage::Text, StageActivity::Running, 1, 11);
        rows.truncate(2);
        assert_eq!(
            current_processing_stage(Some(Stage::Asr), TaskLifecycle::Active, &rows),
            Some(Stage::Asr)
        );
    }

    #[test]
    fn completion_notice_only_describes_completed_current_course_and_is_optional() {
        assert_eq!(course_completion_notice(TaskLifecycle::Completed, 0), None);
        assert_eq!(
            course_completion_notice(TaskLifecycle::Completed, 3),
            Some(CourseCompletionNotice {
                affected_sentences: 3,
            })
        );
        for state in [
            TaskLifecycle::Queued,
            TaskLifecycle::Active,
            TaskLifecycle::Restoring,
            TaskLifecycle::AwaitingRetry,
            TaskLifecycle::NeedsManual,
            TaskLifecycle::Interrupted,
            TaskLifecycle::Cancelling,
            TaskLifecycle::Cancelled,
        ] {
            assert_eq!(course_completion_notice(state, 3), None);
        }
        let healthy = queue_summary(1, TaskLifecycle::Completed);
        let legacy = serde_json::to_vec(&healthy).unwrap();
        assert_eq!(
            legacy.as_slice(),
            br#"{"stage_progress":[],"display_name":"course-1.mp4","requires_native_runtime":false,"request_id":"job-1","operation":"subtitle","enqueue_seq":1,"state":"completed","stage":null,"revision":1,"generation":0,"cancel_requested":false,"created_at_ms":0,"failure":null,"allowed_actions":[]}"#
        );
        assert!(!String::from_utf8(legacy.clone())
            .unwrap()
            .contains("completion_notice"));
        let decoded: ProcessingJobSummary = serde_json::from_slice(&legacy).unwrap();
        assert_eq!(decoded.completion_notice, None);
        assert_eq!(serde_json::to_vec(&decoded).unwrap(), legacy);
        let mut partial = healthy;
        partial.completion_notice = course_completion_notice(partial.state, 3);
        assert_eq!(
            serde_json::to_value(partial).unwrap()["completion_notice"],
            serde_json::json!({"affected_sentences":3})
        );
    }

    #[test]
    fn fifo_blocker_skips_terminal_history_and_uses_enqueue_order() {
        for state in [
            TaskLifecycle::NeedsManual,
            TaskLifecycle::AwaitingRetry,
            TaskLifecycle::Interrupted,
        ] {
            let overview = QueueOverview {
                jobs: vec![
                    queue_summary(6, TaskLifecycle::Queued),
                    queue_summary(1, TaskLifecycle::Cancelled),
                    queue_summary(5, state),
                    queue_summary(2, TaskLifecycle::Completed),
                ],
                queue_depth: 1,
            };
            assert_eq!(overview.blocked_by().unwrap().request_id, "job-5");
            assert_eq!(overview.blocked_by().unwrap().state, state);
        }
    }

    #[test]
    fn fifo_blocker_does_not_label_normal_progress_or_later_attention_as_blocking() {
        for state in [
            TaskLifecycle::Queued,
            TaskLifecycle::Active,
            TaskLifecycle::Restoring,
            TaskLifecycle::Cancelling,
        ] {
            let overview = QueueOverview {
                jobs: vec![
                    queue_summary(6, TaskLifecycle::NeedsManual),
                    queue_summary(5, state),
                    queue_summary(7, TaskLifecycle::Queued),
                ],
                queue_depth: 1,
            };
            assert!(overview.blocked_by().is_none());
        }
        let mut overview = QueueOverview {
            jobs: vec![queue_summary(5, TaskLifecycle::NeedsManual)],
            queue_depth: 0,
        };
        assert!(overview.blocked_by().is_none());
        overview.jobs.clear();
        assert!(overview.blocked_by().is_none());
    }

    #[test]
    fn names_are_unicode_display_metadata_and_terminal_delete_requires_own_exit() {
        assert_eq!(
            normalize_display_name("  中文 🎧.mp4 ").unwrap(),
            "中文 🎧.mp4"
        );
        assert!(normalize_display_name(&"界".repeat(255)).is_ok());
        for name in ["".into(), "  ".into(), "a\nb".into(), "界".repeat(256)] {
            assert!(normalize_display_name(&name).is_err());
        }
        for state in [
            TaskLifecycle::Active,
            TaskLifecycle::Cancelling,
            TaskLifecycle::Interrupted,
            TaskLifecycle::Completed,
            TaskLifecycle::Cancelled,
        ] {
            for own_native_busy in [true, false] {
                let actions = queue_allowed_actions(QueueActionFacts {
                    state,
                    cancel_requested: false,
                    is_fifo_head: true,
                    native_busy: true,
                    own_native_busy,
                    business_completed: false,
                });
                assert!(actions.contains(&ProcessingAction::Rename));
                assert_eq!(
                    actions.contains(&ProcessingAction::Delete),
                    state.is_terminal() && !own_native_busy
                );
            }
        }
    }
    #[test]
    fn failure_details_are_optional_and_old_record_bytes_are_unchanged() {
        let old = r#"{"kind":"retryable","code":"provider_rate_limited","task_id":null}"#;
        let mut failure: JobFailure = serde_json::from_str(old).unwrap();
        assert!(failure.details.is_none());
        assert_eq!(serde_json::to_string(&failure).unwrap(), old);
        failure.details = Some(ProviderFailureDetails {
            http_status: Some(429),
            ws_message_type: None,
            vendor_code: Some("quota_exceeded".into()),
            message: "余额不足".into(),
            request_id: Some("vendor-request".into()),
        });
        let saved = serde_json::to_vec(&failure).unwrap();
        assert_eq!(
            serde_json::from_slice::<JobFailure>(&saved).unwrap(),
            failure
        );
        assert!(failure.validate());
    }
    #[test]
    fn failure_details_keep_http_record_bytes_and_websocket_type_distinct() {
        let old =
            r#"{"http_status":429,"vendor_code":"1302","message":"rate limit","request_id":null}"#;
        let http: ProviderFailureDetails = serde_json::from_str(old).unwrap();
        assert_eq!(http.http_status, Some(429));
        assert_eq!(http.ws_message_type, None);
        assert_eq!(serde_json::to_string(&http).unwrap(), old);
        let frame = ProviderFailureDetails {
            http_status: None,
            ws_message_type: Some("15".into()),
            vendor_code: Some("55000031".into()),
            message: "original frame reason".into(),
            request_id: Some("original-frame-id".into()),
        };
        let saved = serde_json::to_value(&frame).unwrap();
        assert!(saved.get("http_status").is_none());
        assert_eq!(saved["ws_message_type"], "15");
        assert_eq!(
            serde_json::from_value::<ProviderFailureDetails>(saved).unwrap(),
            frame
        );
    }
    #[test]
    fn recovered_cancellation_can_finish_only_after_its_native_domain_stopped() {
        use ProcessingAction as A;
        use TaskLifecycle as S;
        for own_native_busy in [false, true] {
            let actions = queue_allowed_actions(QueueActionFacts {
                state: S::Interrupted,
                cancel_requested: true,
                is_fifo_head: true,
                native_busy: own_native_busy,
                own_native_busy,
                business_completed: false,
            });
            assert_eq!(
                actions,
                if own_native_busy {
                    vec![A::Rename]
                } else {
                    vec![A::Cancel, A::Resume, A::Rename]
                }
            );
        }
        for state in [S::Active, S::Restoring, S::Cancelling] {
            assert!(
                queue_allowed_actions(QueueActionFacts {
                    state,
                    cancel_requested: true,
                    is_fifo_head: true,
                    native_busy: false,
                    own_native_busy: false,
                    business_completed: false,
                })
                .as_slice()
                    == [A::Rename]
            );
        }
    }
    #[test]
    fn action_projection_uses_transitions_and_never_grants_native_retry_authority() {
        use ProcessingAction as A;
        use TaskLifecycle as S;
        for state in [
            S::Queued,
            S::Active,
            S::Restoring,
            S::Cancelling,
            S::AwaitingRetry,
            S::NeedsManual,
            S::Interrupted,
            S::Completed,
            S::Cancelled,
        ] {
            for is_fifo_head in [false, true] {
                let actions = queue_allowed_actions(QueueActionFacts {
                    state,
                    cancel_requested: false,
                    is_fifo_head,
                    native_busy: false,
                    own_native_busy: false,
                    business_completed: false,
                });
                assert_eq!(
                    actions.contains(&A::Cancel),
                    transition(state, QueueTransition::RequestCancel).is_ok()
                );
                assert_eq!(
                    actions.contains(&A::Resume),
                    is_fifo_head && transition(state, QueueTransition::Resume).is_ok()
                );
            }
        }
        for state in [S::Interrupted, S::AwaitingRetry, S::NeedsManual] {
            assert!(
                queue_allowed_actions(QueueActionFacts {
                    state,
                    cancel_requested: false,
                    is_fifo_head: true,
                    native_busy: true,
                    own_native_busy: true,
                    business_completed: false
                })
                .as_slice()
                    == [A::Rename]
            );
        }
        assert_eq!(
            queue_allowed_actions(QueueActionFacts {
                state: S::Active,
                cancel_requested: false,
                is_fifo_head: true,
                native_busy: true,
                own_native_busy: true,
                business_completed: false
            }),
            vec![A::Cancel, A::Rename]
        );
        assert!(
            queue_allowed_actions(QueueActionFacts {
                state: S::Active,
                cancel_requested: false,
                is_fifo_head: true,
                native_busy: true,
                own_native_busy: true,
                business_completed: true
            })
            .as_slice()
                == [A::Rename]
        );
    }
    #[test]
    fn lifecycle_matrix_has_no_terminal_reentry_or_unrequested_retry() {
        use TaskLifecycle as S;
        let events = [
            QueueTransition::Claim,
            QueueTransition::Resume,
            QueueTransition::Advance,
            QueueTransition::RetryableFailure,
            QueueTransition::ManualFailure,
            QueueTransition::Complete,
            QueueTransition::RequestCancel,
            QueueTransition::SettleCancel,
            QueueTransition::Recover,
        ];
        for state in [S::Completed, S::Cancelled] {
            for event in events {
                assert!(transition(state, event).is_err());
            }
        }
        assert!(transition(S::Queued, QueueTransition::Complete).is_err());
        assert!(transition(S::AwaitingRetry, QueueTransition::Claim).is_err());
        assert_eq!(
            transition(S::Interrupted, QueueTransition::Resume),
            Ok(S::Restoring)
        );
        assert_eq!(
            transition(S::Queued, QueueTransition::RequestCancel),
            Ok(S::Cancelled)
        );
    }
}

#[cfg(test)]
mod default_name_tests {
    use super::unique_default_display_name;
    fn names(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }
    #[test]
    fn default_names_keep_filename_then_increment_before_last_extension() {
        assert_eq!(
            unique_default_display_name("file.mp4", &[]).unwrap(),
            "file.mp4"
        );
        assert_eq!(
            unique_default_display_name("file.mp4", &names(&["file.mp4", "file1.mp4"])).unwrap(),
            "file2.mp4"
        );
        assert_eq!(
            unique_default_display_name("archive.tar.gz", &names(&["archive.tar.gz"])).unwrap(),
            "archive.tar1.gz"
        );
    }
    #[test]
    fn default_names_skip_reserved_custom_labels_and_reuse_the_first_gap() {
        assert_eq!(
            unique_default_display_name(
                "lecture.wav",
                &names(&["lecture.wav", "lecture2.wav", "unrelated"])
            )
            .unwrap(),
            "lecture1.wav"
        );
        assert_eq!(
            unique_default_display_name("lecture1.wav", &names(&["lecture1.wav"])).unwrap(),
            "lecture11.wav"
        );
    }
    #[test]
    fn default_names_handle_unicode_dotfiles_and_extensionless_inputs() {
        for (name, expected) in [
            ("中文 🎧.wav", "中文 🎧1.wav"),
            (".env", ".env1"),
            ("lecture", "lecture1"),
            ("trailing.", "trailing.1"),
        ] {
            assert_eq!(
                unique_default_display_name(name, &[name.into()]).unwrap(),
                expected
            );
        }
        assert_eq!(
            unique_default_display_name("  实验课.mp4  ", &[]).unwrap(),
            "实验课.mp4"
        );
    }
    #[test]
    fn default_names_reserve_suffix_space_without_splitting_unicode_or_extension() {
        let name = format!("{}.wav", "界".repeat(251));
        let assigned = unique_default_display_name(&name, std::slice::from_ref(&name)).unwrap();
        assert_eq!(assigned.chars().count(), 255);
        assert!(assigned.ends_with("1.wav"));
        assert!(assigned.starts_with(&"界".repeat(250)));
    }
    #[test]
    fn default_names_keep_existing_validation_and_never_mutate_occupied_labels() {
        let occupied = names(&["file.mp4", "file1.mp4"]);
        let before = occupied.clone();
        assert_eq!(
            unique_default_display_name("file.mp4", &occupied).unwrap(),
            "file2.mp4"
        );
        assert_eq!(occupied, before);
        for bad in ["".into(), "  ".into(), "bad\nname".into(), "界".repeat(256)] {
            assert!(unique_default_display_name(&bad, &[]).is_err());
        }
    }
}
