//! Explicit text-failure decisions. Control receipts never rewrite sent evidence.
use crate::{
    cachekey::content_hash, execution::valid_request_id, processing_queue::ProcessingJob, Stage,
    TaskLifecycle,
};
use serde::{Deserialize, Serialize};

pub const TEXT_FAILURE_RECIPE: &str = "recorded-asr-ten-minute-v1";
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum TextFailureAction {
    RetryOnce {},
    KeepOriginal {},
    ChangeService { text_service_identity: String },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextFailureResolutionRequest {
    pub control_request_id: String,
    pub request_id: String,
    pub expected_revision: u64,
    pub failed_task_id: String,
    pub action: TextFailureAction,
    pub now_ms: i64,
}
impl TextFailureResolutionRequest {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !valid_request_id(&self.control_request_id)
            || !valid_request_id(&self.request_id)
            || self.control_request_id == self.request_id
            || self.failed_task_id.is_empty()
            || self.failed_task_id.len() > 1024
            || self.failed_task_id.chars().any(char::is_control)
            || !(0..=253_402_214_400_000).contains(&self.now_ms)
        {
            return Err("text_failure.invalid_request");
        }
        if let TextFailureAction::ChangeService {
            text_service_identity,
        } = &self.action
        {
            validate_identity(text_service_identity)?;
        }
        Ok(())
    }
}
pub fn validate_identity(identity: &str) -> Result<(), &'static str> {
    if identity.is_empty() || identity.len() > 16 * 1024 || identity.chars().any(char::is_control) {
        Err("text_failure.invalid_service_identity")
    } else {
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextFailureResolutionRecord {
    pub schema_version: u32,
    pub request: TextFailureResolutionRequest,
    pub ordinal: u64,
    pub stage: Stage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_index: Option<u64>,
    pub failure_chain_task_id: String,
    pub parent_payload_hash: String,
    pub parent_service_identity: String,
    pub original_speech_identity: Option<String>,
    pub original_text_identity: String,
    pub selected_text_identity: String,
    pub failed_request_hash: String,
    pub attempt_task_id: Option<String>,
    pub retry_used: bool,
    pub text_batch_recipe: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cue_grouping_version: Option<u32>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextFailureResolution {
    pub record: TextFailureResolutionRecord,
    pub job: ProcessingJob,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextFailureCapabilities {
    pub failed_task_id: Option<String>,
    pub can_retry_once: bool,
    pub can_keep_original: bool,
    pub can_change_service: bool,
}
pub fn is_text_stage(stage: Option<Stage>) -> bool {
    matches!(
        stage,
        Some(Stage::Segment | Stage::Refill | Stage::Resegment | Stage::Rewrite | Stage::Translate)
    )
}
pub fn capabilities(
    job: &ProcessingJob,
    history: &[TextFailureResolutionRecord],
) -> TextFailureCapabilities {
    capabilities_for_batch(job, history, None)
}
/// Group failures carry an explicit source marker, since the legacy queue
/// stage is a high-water display value and may still say Translate.
pub fn effective_failure_stage(job: &ProcessingJob) -> Option<Stage> {
    if job
        .failure
        .as_ref()
        .is_some_and(|failure| failure.code.starts_with("semantic_grouping."))
    {
        Some(Stage::Segment)
    } else {
        job.stage
    }
}
fn semantic_stage(stage: Option<Stage>) -> Option<Stage> {
    match stage {
        Some(Stage::Refill | Stage::Resegment) => Some(Stage::Segment),
        other => other,
    }
}
pub fn same_failure_scope(
    record: &TextFailureResolutionRecord,
    job: &ProcessingJob,
    batch_index: Option<u64>,
) -> bool {
    semantic_stage(Some(record.stage)) == semantic_stage(effective_failure_stage(job))
        && record.batch_index.unwrap_or(0) == batch_index.unwrap_or(0)
}
pub fn capabilities_for_batch(
    job: &ProcessingJob,
    history: &[TextFailureResolutionRecord],
    batch_index: Option<u64>,
) -> TextFailureCapabilities {
    let eligible = matches!(
        job.state,
        TaskLifecycle::NeedsManual | TaskLifecycle::AwaitingRetry | TaskLifecycle::Interrupted
    ) && !job.cancel_requested
        && is_text_stage(effective_failure_stage(job))
        && job
            .failure
            .as_ref()
            .and_then(|f| f.task_id.as_ref())
            .is_some();
    let used = history
        .iter()
        .any(|r| same_failure_scope(r, job, batch_index) && r.retry_used);
    TextFailureCapabilities {
        failed_task_id: job.failure.as_ref().and_then(|f| f.task_id.clone()),
        can_retry_once: eligible && !used,
        can_keep_original: eligible && used,
        can_change_service: eligible,
    }
}
/// Provider task identity, not a replacement command UUID. The original task
/// stays immutable and is read through the explicit decision's alias mapping.
pub fn attempt_task_id(control_request_id: &str, failed_task_id: &str, identity: &str) -> String {
    content_hash(
        &serde_json::to_vec(&(
            "text-failure-attempt-v1",
            control_request_id,
            failed_task_id,
            identity,
        ))
        .expect("string tuple serializes"),
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextFailureControlReceipt {
    pub kind: String,
    pub record: TextFailureResolutionRecord,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wire_actions_are_external_tagged_and_unknown_fields_rejected() {
        assert_eq!(
            serde_json::to_value(TextFailureAction::RetryOnce {}).unwrap(),
            serde_json::json!({"retry_once":{}})
        );
        assert!(serde_json::from_value::<TextFailureAction>(
            serde_json::json!({"retry_once":{"automatic":true}})
        )
        .is_err());
        let action = TextFailureAction::ChangeService {
            text_service_identity: "registry-B".into(),
        };
        assert_eq!(
            serde_json::to_value(action).unwrap(),
            serde_json::json!({"change_service":{"text_service_identity":"registry-B"}})
        );
    }
    #[test]
    fn attempt_identity_is_stable_and_bound_to_control_failure_and_registry() {
        let a = attempt_task_id("control-A", "failed-task", "registry-A");
        assert_eq!(a, attempt_task_id("control-A", "failed-task", "registry-A"));
        assert_ne!(a, attempt_task_id("control-B", "failed-task", "registry-A"));
        assert_ne!(
            a,
            attempt_task_id("control-A", "failed-other-task", "registry-A")
        );
        assert_ne!(a, attempt_task_id("control-A", "failed-task", "registry-B"));
    }
}

/// Authoritative text input window, written before its model request. This is
/// a small execution binding, not a display percentage or a second task queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextFailureBatchBinding {
    pub schema_version: u32,
    pub request_id: String,
    pub parent_payload_hash: String,
    pub parent_service_identity: String,
    pub worker: crate::processing_queue::WorkerLease,
    pub generation: u64,
    pub batch_index: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextFailureBatchReceipt {
    pub kind: String,
    pub binding: TextFailureBatchBinding,
}
