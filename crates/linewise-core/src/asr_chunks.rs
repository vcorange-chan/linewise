//! Immutable local-ASR execution plans and bounded raw-chunk receipts.
//! No IO, platform liveness checks, provider dispatch or public retry authority.
use crate::{cachekey::content_hash, execution::valid_request_id, native_stage::NativeStageKey};
use serde::{Deserialize, Serialize};

pub const MAX_CHUNK_RAW_BYTES: usize = 16 * 1024 * 1024;
/// Ephemeral authority from the trusted executor's `previous.is_none()` branch,
/// ONLY after its first Sent checkpoint and attempt-1 Intent both committed.
/// Never reconstruct this from historical Sent/Intent, errors or public JSON.
/// Its existence is not proof that a native session opened or work was sent.
/// ```compile_fail
/// use linewise_core::asr_chunks::FreshLocalDispatchProof;
/// let _: FreshLocalDispatchProof = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct FreshLocalDispatchProof {
    task_id: String,
    request_hash: String,
}
impl FreshLocalDispatchProof {
    pub fn after_first_local_intent(task_id: String, request_hash: String) -> Self {
        Self {
            task_id,
            request_hash,
        }
    }
    pub fn task_id(&self) -> &str {
        &self.task_id
    }
    pub fn request_hash(&self) -> &str {
        &self.request_hash
    }
}
fn hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
/// This is an explicit recipe, never an inferred Whisper default. Future
/// context-carrying recipes must durably checkpoint their actual token state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AsrContextPolicy {
    Independent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AsrChunkPlan {
    pub version: u32,
    pub request_id: String,
    pub parent_task_id: String,
    pub parent_request_hash: String,
    pub source_pcm_hash: String,
    pub model_hash: String,
    /// Binds engine build, decode settings and exact resampling/timebase recipe.
    pub engine_recipe_hash: String,
    pub language: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub total_frames: u64,
    pub chunk_frames: u64,
    pub context_policy: AsrContextPolicy,
}
impl AsrChunkPlan {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1
            || !valid_request_id(&self.request_id)
            || !hash(&self.parent_task_id)
            || !hash(&self.parent_request_hash)
            || !hash(&self.source_pcm_hash)
            || !hash(&self.model_hash)
            || !hash(&self.engine_recipe_hash)
            || self.language.is_empty()
            || self.language.len() > 128
            || self.language.chars().any(char::is_control)
            || !(8_000..=384_000).contains(&self.sample_rate)
            || !(1..=32).contains(&self.channels)
            || self.total_frames == 0
            || self.total_frames > u64::from(self.sample_rate) * 14_400
            || self.chunk_frames != u64::from(self.sample_rate) * 30
        {
            return Err("invalid ASR chunk plan");
        }
        Ok(())
    }
    pub fn id(&self) -> Result<String, &'static str> {
        self.validate()?;
        Ok(content_hash(
            &serde_json::to_vec(self).map_err(|_| "invalid ASR plan encoding")?,
        ))
    }
    pub fn chunk_count(&self) -> Result<u64, &'static str> {
        self.validate()?;
        Ok(self.total_frames.div_ceil(self.chunk_frames))
    }
    pub fn window(&self, index: u64) -> Result<AsrChunkWindow, &'static str> {
        if index >= self.chunk_count()? {
            return Err("ASR chunk index out of range");
        }
        let start_frame = index
            .checked_mul(self.chunk_frames)
            .ok_or("ASR frame overflow")?;
        Ok(AsrChunkWindow {
            index,
            start_frame,
            end_frame: (start_frame + self.chunk_frames).min(self.total_frames),
        })
    }
    pub fn initial_cursor(&self) -> Result<AsrChunkCursor, &'static str> {
        Ok(AsrChunkCursor {
            next_index: 0,
            next_frame: 0,
            chain_hash: self.id()?,
            revision: 0,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AsrChunkWindow {
    pub index: u64,
    pub start_frame: u64,
    pub end_frame: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AsrChunkCursor {
    pub next_index: u64,
    pub next_frame: u64,
    pub chain_hash: String,
    pub revision: u64,
}
impl AsrChunkCursor {
    pub fn validate(&self, plan: &AsrChunkPlan) -> Result<(), &'static str> {
        let count = plan.chunk_count()?;
        if self.next_index > count
            || self.revision != self.next_index
            || !hash(&self.chain_hash)
            || self.next_frame != (self.next_index * plan.chunk_frames).min(plan.total_frames)
            || (self.next_index == 0 && self.chain_hash != plan.id()?)
        {
            return Err("invalid ASR chunk cursor");
        }
        Ok(())
    }
}

/// A durable RAW receipt, not proof that parsing succeeded or native work exited.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AsrChunkRawReceipt {
    pub plan_id: String,
    pub execution: NativeStageKey,
    pub window: AsrChunkWindow,
    pub previous_chain_hash: String,
    pub raw_hash: String,
    pub raw_len: u64,
    pub chain_hash: String,
}
impl AsrChunkRawReceipt {
    pub fn new(
        plan: &AsrChunkPlan,
        execution: NativeStageKey,
        cursor: &AsrChunkCursor,
        raw: &[u8],
    ) -> Result<Self, &'static str> {
        cursor.validate(plan)?;
        if !execution.validate()
            || execution.request_id != plan.request_id
            || raw.is_empty()
            || raw.len() > MAX_CHUNK_RAW_BYTES
        {
            return Err("invalid ASR chunk raw input");
        }
        let mut value = Self {
            plan_id: plan.id()?,
            execution,
            window: plan.window(cursor.next_index)?,
            previous_chain_hash: cursor.chain_hash.clone(),
            raw_hash: content_hash(raw),
            raw_len: raw.len() as u64,
            chain_hash: String::new(),
        };
        value.chain_hash = value.expected_chain_hash()?;
        Ok(value)
    }
    pub fn expected_chain_hash(&self) -> Result<String, &'static str> {
        // Fixed struct/tuple serialization, never caller map order. Execution
        // generation is evidence only: a restarted session retains this chain.
        let bytes = serde_json::to_vec(&(
            &self.plan_id,
            &self.window,
            &self.previous_chain_hash,
            &self.raw_hash,
            self.raw_len,
        ))
        .map_err(|_| "invalid ASR receipt encoding")?;
        Ok(content_hash(&bytes))
    }
    pub fn validate(&self, plan: &AsrChunkPlan, raw: &[u8]) -> Result<(), &'static str> {
        if self.plan_id != plan.id()?
            || !self.execution.validate()
            || self.execution.request_id != plan.request_id
            || self.window != plan.window(self.window.index)?
            || !hash(&self.previous_chain_hash)
            || !hash(&self.raw_hash)
            || self.raw_len != raw.len() as u64
            || raw.is_empty()
            || raw.len() > MAX_CHUNK_RAW_BYTES
            || content_hash(raw) != self.raw_hash
            || self.expected_chain_hash()? != self.chain_hash
        {
            return Err("ASR chunk raw checksum or identity mismatch");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AsrChunkManifest {
    pub version: u32,
    pub plan_id: String,
    pub chunk_count: u64,
    pub total_frames: u64,
    pub chain_hash: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AsrChunkJournal {
    pub plan: AsrChunkPlan,
    pub cursor: AsrChunkCursor,
    pub manifest: Option<AsrChunkManifest>,
}

/// Construct only after parsing the ALREADY durable raw receipt and validating
/// language, complete chunk status, timestamps and exact requested frame range.
/// It grants neither native stop nor external-provider retransmission authority.
/// ```compile_fail
/// use linewise_core::asr_chunks::ValidatedChunkProof;
/// let _: ValidatedChunkProof = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct ValidatedChunkProof {
    receipt: AsrChunkRawReceipt,
}
impl ValidatedChunkProof {
    pub fn after_validating_persisted_raw(receipt: AsrChunkRawReceipt) -> Self {
        Self { receipt }
    }
    pub fn receipt(&self) -> &AsrChunkRawReceipt {
        &self.receipt
    }
}
/// Trusted local coordinator assertion. Storage independently verifies every
/// accepted link before finishing; a complete manifest is still not exit proof.
/// ```compile_fail
/// use linewise_core::asr_chunks::CompleteChainProof;
/// let _: CompleteChainProof = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct CompleteChainProof {
    plan_id: String,
    cursor: AsrChunkCursor,
}
impl CompleteChainProof {
    pub fn after_verifying_contiguous_prefix(plan_id: String, cursor: AsrChunkCursor) -> Self {
        Self { plan_id, cursor }
    }
    pub fn plan_id(&self) -> &str {
        &self.plan_id
    }
    pub fn cursor(&self) -> &AsrChunkCursor {
        &self.cursor
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub fn plan() -> AsrChunkPlan {
        AsrChunkPlan {
            version: 1,
            request_id: "019a0000-0000-7000-8000-000000000001".into(),
            parent_task_id: content_hash(b"task"),
            parent_request_hash: content_hash(b"request"),
            source_pcm_hash: content_hash(b"pcm"),
            model_hash: content_hash(b"model"),
            engine_recipe_hash: content_hash(b"engine"),
            language: "en".into(),
            sample_rate: 44_100,
            channels: 2,
            total_frames: 44_100 * 61 + 17,
            chunk_frames: 44_100 * 30,
            context_policy: AsrContextPolicy::Independent,
        }
    }
    #[test]
    fn windows_cover_exact_source_frames_without_rounded_time_accumulation() {
        let plan = plan();
        assert_eq!(plan.chunk_count().unwrap(), 3);
        let a = plan.window(0).unwrap();
        let b = plan.window(1).unwrap();
        let c = plan.window(2).unwrap();
        assert_eq!(a.end_frame, b.start_frame);
        assert_eq!(b.end_frame, c.start_frame);
        assert_eq!(c.end_frame, plan.total_frames);
        assert!(plan.window(3).is_err());
        let mut bad = plan.clone();
        bad.total_frames = u64::MAX;
        assert!(bad.validate().is_err());
        bad = plan;
        bad.chunk_frames = 0;
        assert!(bad.window(0).is_err());
    }
    #[test]
    fn strict_plan_json_rejects_unknown_recipe_and_changed_input_changes_identity() {
        let plan = plan();
        let mut value = serde_json::to_value(&plan).unwrap();
        value["stopped"] = true.into();
        assert!(serde_json::from_value::<AsrChunkPlan>(value).is_err());
        let mut other = plan.clone();
        other.model_hash = content_hash(b"different");
        assert_ne!(plan.id(), other.id());
        other = plan.clone();
        other.engine_recipe_hash = content_hash(b"recipe2");
        assert_ne!(plan.id(), other.id());
    }
}
