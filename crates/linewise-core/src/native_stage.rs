//! Durable permits for trusted local native work. No IO, JNI or JSON stop proof.
use crate::{cachekey::content_hash, execution::valid_request_id, processing_queue::WorkerLease};
use serde::{Deserialize, Serialize};

fn hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn label(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeFileRef {
    pub path: String,
    pub sha256: String,
    pub byte_len: u64,
}
impl NativeFileRef {
    pub fn validate(&self) -> bool {
        label(&self.path, 32 * 1024)
            && hash(&self.sha256)
            && self.byte_len > 0
            && self.byte_len <= i64::MAX as u64
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeStageKind {
    Decode,
    Transcribe,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NativeStageOperation {
    Decode {
        source: NativeFileRef,
    },
    Transcribe {
        pcm: NativeFileRef,
        model: NativeFileRef,
        language: String,
    },
}
impl NativeStageOperation {
    pub fn kind(&self) -> NativeStageKind {
        match self {
            Self::Decode { .. } => NativeStageKind::Decode,
            Self::Transcribe { .. } => NativeStageKind::Transcribe,
        }
    }
    pub fn validate(&self) -> bool {
        match self {
            Self::Decode { source } => source.validate(),
            Self::Transcribe {
                pcm,
                model,
                language,
            } => pcm.validate() && model.validate() && label(language, 128),
        }
    }
}
/// This hash binds the exact stage input, not the existing business/provider
/// task hash. Attempt output paths/session/generation are deliberately separate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeStageRequest {
    pub stage_id: String,
    pub operation: NativeStageOperation,
    pub request_hash: String,
}
impl NativeStageRequest {
    pub fn new(stage_id: String, operation: NativeStageOperation) -> Result<Self, &'static str> {
        let request_hash = content_hash(
            &serde_json::to_vec(&operation).map_err(|_| "invalid native stage operation")?,
        );
        let value = Self {
            stage_id,
            operation,
            request_hash,
        };
        value.validate()?;
        Ok(value)
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if !hash(&self.stage_id)
            || !self.operation.validate()
            || serde_json::to_vec(&self.operation)
                .map(|b| content_hash(&b))
                .ok()
                .as_ref()
                != Some(&self.request_hash)
        {
            return Err("invalid native stage request");
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeStageKey {
    pub request_id: String,
    pub worker: WorkerLease,
    pub generation: u64,
    pub stage_id: String,
    pub attempt: u64,
    pub request_hash: String,
    pub broker_session: String,
}
impl NativeStageKey {
    pub fn validate(&self) -> bool {
        valid_request_id(&self.request_id)
            && label(&self.worker.owner_id, 1024)
            && self.worker.term > 0
            && self.worker.term <= i64::MAX as u64
            && self.generation > 0
            && self.generation <= i64::MAX as u64
            && self.attempt > 0
            && self.attempt <= i64::MAX as u64
            && hash(&self.stage_id)
            && hash(&self.request_hash)
            && label(&self.broker_session, 1024)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeStageState {
    Permitted,
    Running,
    Cancelling,
    ArtifactPersisted,
    Stopped,
    Interrupted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeStageEvent {
    Start,
    Cancel,
    PersistArtifact,
    ConfirmStop,
    ReclaimUnstarted,
    Recover,
}
pub fn transition(
    state: NativeStageState,
    event: NativeStageEvent,
) -> Result<NativeStageState, &'static str> {
    use NativeStageEvent as E;
    use NativeStageState as S;
    match (state, event) {
        (S::Permitted, E::Start) => Ok(S::Running),
        // Retain the pre-dispatch phase. Cancellation is recorded separately;
        // only a trusted closed-gate proof can reclaim this unstarted permit.
        (S::Permitted, E::Cancel) => Ok(S::Permitted),
        (S::Running, E::Cancel) => Ok(S::Cancelling),
        (S::Permitted, E::ReclaimUnstarted) => Ok(S::Stopped),
        (S::Running | S::Cancelling, E::PersistArtifact) => Ok(S::ArtifactPersisted),
        (S::ArtifactPersisted, E::Cancel) => Ok(S::ArtifactPersisted),
        (S::Permitted | S::Running | S::Cancelling | S::ArtifactPersisted, E::ConfirmStop) => {
            Ok(S::Stopped)
        }
        (S::Permitted | S::Running | S::Cancelling | S::ArtifactPersisted, E::Recover) => {
            Ok(S::Interrupted)
        }
        _ => Err("invalid native stage transition"),
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeStageArtifact {
    pub file: NativeFileRef,
}

/// Read-only quiescence receipt: either a real invocation exited, or a trusted
/// adapter reclaimed an undelivered permit after closing its dispatch gate.
/// It does NOT claim every stage actually ran. Deserialization grants no
/// mutation authority; the two mutation paths require separate proof types.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeStopReceipt {
    pub key: NativeStageKey,
}

/// Trusted internal boundary, deliberately NOT Serialize/Deserialize. A native
/// adapter may construct this ONLY after the actual runnable/native invocation
/// returned and all resource/watcher cleanup joined. cancel()/Future.cancel(),
/// timeouts, a mailbox JSON boolean or OS worker-lock acquisition are NOT proof.
///
/// ```compile_fail
/// use linewise_core::native_stage::NativeStopProof;
/// let _: NativeStopProof = serde_json::from_str(r#"{"stopped":true}"#).unwrap();
/// ```
#[derive(Debug)]
pub struct NativeStopProof {
    key: NativeStageKey,
}
impl NativeStopProof {
    pub fn after_actual_exit(key: NativeStageKey) -> Self {
        Self { key }
    }
    pub fn key(&self) -> &NativeStageKey {
        &self.key
    }
}
/// Trusted assertion of NEVER delivered work, distinct from an actual exit.
/// Construct only after closing this exact permit's dispatch gate, preventing
/// any delayed delivery, and confirming no native invocation/Future received
/// it. A cancellation flag, missing start ACK or transport error is NOT proof.
/// There is deliberately no conversion from NativeStopProof or Deserialize.
///
/// ```compile_fail
/// use linewise_core::native_stage::NativePermitReclaimProof;
/// let _: NativePermitReclaimProof = serde_json::from_str(r#"{"reclaimed":true}"#).unwrap();
/// ```
/// ```compile_fail
/// use linewise_core::native_stage::{NativeStopProof, NativePermitReclaimProof};
/// fn cannot_substitute_actual_exit(exit: NativeStopProof) -> NativePermitReclaimProof {
///     exit
/// }
/// ```
#[derive(Debug)]
pub struct NativePermitReclaimProof {
    key: NativeStageKey,
}
impl NativePermitReclaimProof {
    pub fn after_dispatch_gate_closed_before_delivery(key: NativeStageKey) -> Self {
        Self { key }
    }
    pub fn key(&self) -> &NativeStageKey {
        &self.key
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeStageRecord {
    pub key: NativeStageKey,
    pub request: NativeStageRequest,
    pub output_path: String,
    pub state: NativeStageState,
    pub revision: u64,
    pub cancel_requested: bool,
    pub artifact: Option<NativeStageArtifact>,
    pub stop: Option<NativeStopReceipt>,
}
impl NativeStageRecord {
    pub fn validate(&self) -> Result<(), &'static str> {
        self.request.validate()?;
        if !self.key.validate()
            || self.key.stage_id != self.request.stage_id
            || self.key.request_hash != self.request.request_hash
            || !label(&self.output_path, 32 * 1024)
            || self.revision > i64::MAX as u64
            || (self.state == NativeStageState::Stopped) != self.stop.is_some()
            || self.stop.as_ref().is_some_and(|p| p.key != self.key)
            || self
                .artifact
                .as_ref()
                .is_some_and(|a| !a.file.validate() || a.file.path != self.output_path)
            || (self.state == NativeStageState::ArtifactPersisted && self.artifact.is_none())
            || (self.state == NativeStageState::Cancelling && !self.cancel_requested)
            || (matches!(
                self.state,
                NativeStageState::Permitted
                    | NativeStageState::Running
                    | NativeStageState::Cancelling
            ) && self.artifact.is_some())
        {
            return Err("native stage invariant violated");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn state_machine_does_not_infer_stop_from_cancel_raw_or_recovery() {
        use NativeStageEvent as E;
        use NativeStageState as S;
        assert_eq!(transition(S::Running, E::Cancel), Ok(S::Cancelling));
        assert_eq!(transition(S::Permitted, E::Cancel), Ok(S::Permitted));
        assert_eq!(
            transition(S::Permitted, E::ReclaimUnstarted),
            Ok(S::Stopped)
        );
        for state in [S::Running, S::Cancelling, S::ArtifactPersisted] {
            assert!(transition(state, E::ReclaimUnstarted).is_err());
        }
        assert_eq!(
            transition(S::Cancelling, E::PersistArtifact),
            Ok(S::ArtifactPersisted)
        );
        assert_eq!(
            transition(S::ArtifactPersisted, E::Recover),
            Ok(S::Interrupted)
        );
        for event in [
            E::Start,
            E::Cancel,
            E::PersistArtifact,
            E::ConfirmStop,
            E::ReclaimUnstarted,
            E::Recover,
        ] {
            assert!(transition(S::Stopped, event).is_err());
            assert!(transition(S::Interrupted, event).is_err());
        }
        assert!(transition(S::Permitted, E::PersistArtifact).is_err());
    }
}
