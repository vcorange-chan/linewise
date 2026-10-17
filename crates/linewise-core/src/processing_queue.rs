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
pub struct JobFailure {
    pub kind: FailureKind,
    /// Stable non-secret code, never an arbitrary provider exception/body.
    pub code: String,
    pub task_id: Option<String>,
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
/// Status queries never carry saved source bytes or business result bodies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessingJobSummary {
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
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueOverview {
    pub jobs: Vec<ProcessingJobSummary>,
    pub queue_depth: u64,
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
