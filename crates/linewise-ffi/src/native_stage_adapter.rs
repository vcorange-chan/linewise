//! Private trusted JVM receipt adapter. It never parses transcription bodies or
//! grants public JSON stop authority. Session/worker wiring is deliberately separate.
use crate::native_jvm::{self, JvmStageBridge, JvmTransportError};
use linewise_bootstrap::native_stage::{NativeCall, NativeOutcome, NativeStagePort};
use linewise_core::native_stage::{
    NativeFileRef, NativeStageArtifact, NativeStageKey, NativeStageRecord, NativeStopProof,
};
use serde::Deserialize;
use std::sync::Arc;

// The private reply contains only one key, small tags and a file descriptor;
// complete raw stays on disk and never passes through this JSON envelope.
const MAX_RECEIPT_BYTES: usize = 128 * 1024;

pub struct AndroidNativeStagePort {
    bridge: Arc<JvmStageBridge>,
}
impl AndroidNativeStagePort {
    pub fn from_bridge(bridge: Arc<JvmStageBridge>) -> Self {
        Self { bridge }
    }
    /// Clone an already registered bridge only. No registration, Activity,
    /// model initialization, file IO or startup inference happens here.
    pub fn registered() -> Option<Self> {
        native_jvm::bridge().map(Self::from_bridge)
    }
}
impl NativeStagePort for AndroidNativeStagePort {
    fn execute(&self, permit: &NativeStageRecord) -> NativeCall {
        call_from_transport(permit, self.bridge.execute_stage(permit))
    }
    fn request_cancel(&self, key: &NativeStageKey) {
        if let Ok(key_json) = serde_json::to_string(key) {
            // Notification failure does not manufacture a stopped receipt.
            let _ = self.bridge.request_cancel(&key_json);
        }
    }
    fn wait_for_exit(&self, _key: &NativeStageKey) -> NativeStopProof {
        // Kotlin currently has no independent, trustworthy cleanup-completion
        // query. Never re-enter execute, poll cancel, or turn a timeout/unpark
        // into exit evidence. The owning stack/OS worker lock must remain live.
        // Only actual application-process termination ends this unresolved
        // wait; subsequent recovery still requires its separate death proof.
        loop {
            std::thread::park();
        }
    }
    fn release(&self, key: &NativeStageKey) {
        if let Ok(key_json) = serde_json::to_string(key) {
            // A failed release may retain a broker tombstone. It cannot erase
            // the driver's already committed stop/raw facts or authorize work.
            let _ = self.bridge.release(&key_json);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Exited,
    Unknown,
}
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Artifact,
    Cancelled,
    Failed,
}
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Code {
    PermitConflict,
    CoordinatorUnconfirmed,
    CleanupUnconfirmed,
    ArtifactVerificationFailed,
    ArtifactPublicationFailed,
    RawSizeExceeded,
    ArtifactPersisted,
    CancelledBeforeStart,
    CancelledAfterExit,
    NativeStageFailed,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    key: NativeStageKey,
    status: Status,
    outcome: Outcome,
    #[serde(deserialize_with = "nullable_artifact")]
    artifact: Option<NativeFileRef>,
    code: Code,
}
// Nullable is allowed, absence is not: the trusted wrapper always emits the
// artifact field. deserialize_with deliberately has no serde(default).
fn nullable_artifact<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<NativeFileRef>, D::Error> {
    Option::<NativeFileRef>::deserialize(deserializer)
}
impl Reply {
    fn compatible(&self) -> bool {
        use Code as C;
        use Outcome as O;
        use Status as S;
        match (self.status, self.code, self.outcome) {
            (S::Unknown, C::PermitConflict | C::CoordinatorUnconfirmed, O::Failed) => {
                self.artifact.is_none()
            }
            (S::Unknown, C::CleanupUnconfirmed, O::Artifact) => self.artifact.is_some(),
            (S::Unknown, C::CleanupUnconfirmed, O::Cancelled) => self.artifact.is_none(),
            (S::Unknown, C::CleanupUnconfirmed, O::Failed) => true,
            (S::Exited, C::ArtifactPersisted, O::Artifact) => self.artifact.is_some(),
            (S::Exited, C::CancelledBeforeStart | C::CancelledAfterExit, O::Cancelled) => {
                self.artifact.is_none()
            }
            (S::Exited, C::ArtifactVerificationFailed, O::Failed | O::Cancelled) => {
                self.artifact.is_none()
            }
            (S::Exited, C::ArtifactPublicationFailed, O::Failed) => true,
            (S::Exited, C::RawSizeExceeded, O::Failed) => self.artifact.is_some(),
            (S::Exited, C::NativeStageFailed, O::Failed) => self.artifact.is_none(),
            _ => false,
        }
    }
}
fn uncertain() -> NativeCall {
    NativeCall {
        artifact: None,
        outcome: NativeOutcome::Failed,
        exit: None,
    }
}
fn call_from_transport(
    permit: &NativeStageRecord,
    response: Result<String, JvmTransportError>,
) -> NativeCall {
    let Ok(json) = response else {
        return uncertain();
    };
    if json.len() > MAX_RECEIPT_BYTES {
        return uncertain();
    }
    // Deserialize directly, so duplicate identity/status/code fields are errors
    // instead of being overwritten by an intermediate JSON Value/Map.
    let Ok(reply) = serde_json::from_str::<Reply>(&json) else {
        return uncertain();
    };
    if !permit.key.validate()
        || reply.key != permit.key
        || !reply.compatible()
        || reply
            .artifact
            .as_ref()
            .is_some_and(|file| !file.validate() || file.path != permit.output_path)
    {
        return uncertain();
    }
    NativeCall {
        artifact: reply.artifact.map(|file| NativeStageArtifact { file }),
        outcome: match reply.outcome {
            Outcome::Artifact => NativeOutcome::Artifact,
            Outcome::Cancelled => NativeOutcome::Cancelled,
            Outcome::Failed => NativeOutcome::Failed,
        },
        // This parser is private and only consumes the trusted synchronous JVM
        // call. The matching key and explicit cleanup receipt are mandatory.
        exit: (reply.status == Status::Exited)
            .then(|| NativeStopProof::after_actual_exit(permit.key.clone())),
    }
}

#[cfg(test)]
#[path = "native_stage_adapter_tests.rs"]
mod tests;
