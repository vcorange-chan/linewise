//! Observations and private partial evidence, never a published course result.
use crate::course_batches::{BatchPosition, CourseBatchStage};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextStreamPhase {
    Queued,
    Waiting,
    Thinking,
    Writing,
    Received,
    Failed,
    Stopped,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextStreamSnapshot {
    pub call_id: String,
    pub sequence: u64,
    pub started_at_ms: u64,
    pub model: String,
    pub stage: CourseBatchStage,
    pub batch: Option<BatchPosition>,
    pub phase: TextStreamPhase,
    pub elapsed_ms: u64,
    pub received_bytes: u64,
    /// Complete JSON sentence objects received, NOT independently reviewed/adopted.
    pub received_sentences: u64,
    pub error: Option<String>,
}
impl TextStreamSnapshot {
    pub fn valid(&self) -> bool {
        !self.call_id.is_empty()
            && self.call_id.len() <= 160
            && self.model.len() <= 512
            && self.error.as_ref().is_none_or(|s| s.len() <= 2048)
            && self
                .batch
                .as_ref()
                .is_none_or(|b| b.total > 0 && b.index < b.total)
    }
    pub fn for_task(&self, state: crate::TaskLifecycle) -> Self {
        let mut next = self.clone();
        if !matches!(
            state,
            crate::TaskLifecycle::Active
                | crate::TaskLifecycle::Restoring
                | crate::TaskLifecycle::Cancelling
        ) && !matches!(
            next.phase,
            TextStreamPhase::Received | TextStreamPhase::Failed | TextStreamPhase::Stopped
        ) {
            next.phase = TextStreamPhase::Stopped;
        }
        next
    }
}
/// Transport raw bytes and complete candidate objects are saved incrementally.
/// No partial candidate bypasses the normal batch review or full coverage check.
#[derive(Debug, Clone)]
pub struct TextStreamUpdate {
    pub snapshot: TextStreamSnapshot,
    pub raw: Vec<u8>,
    pub sentences: Vec<serde_json::Value>,
}
