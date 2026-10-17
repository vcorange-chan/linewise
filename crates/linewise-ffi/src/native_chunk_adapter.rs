//! Private synchronous Kotlin chunk IO. Repository/cursor and course decisions
//! remain in bootstrap; no public JSON can supply a native stop proof.
use crate::native_jvm::{ChunkControl, ChunkRequest, JvmStageBridge};
use linewise_bootstrap::asr_chunk_stage::{ChunkSessionError, ChunkSessionIo};
use linewise_core::{
    asr_chunks::{AsrChunkPlan, AsrChunkWindow},
    native_stage::{
        NativeExecutionProcesses, NativeFileRef, NativeStageKey, NativeStageRecord, NativeStopProof,
    },
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

pub struct AndroidChunkSessionIo {
    bridge: Arc<JvmStageBridge>,
    gates: Mutex<BTreeMap<String, bool>>,
}
impl AndroidChunkSessionIo {
    pub fn from_bridge(bridge: Arc<JvmStageBridge>) -> Self {
        Self {
            bridge,
            gates: Mutex::default(),
        }
    }
    fn key(key: &NativeStageKey) -> Result<String, ChunkSessionError> {
        if !key.validate() {
            return Err(ChunkSessionError::Failed);
        }
        serde_json::to_string(key).map_err(|_| ChunkSessionError::Failed)
    }
    fn reply(
        &self,
        key: &NativeStageKey,
        operation: ChunkRequest,
        payload: &str,
    ) -> Result<Reply, ChunkSessionError> {
        let json = self
            .bridge
            .chunk_request(operation, payload)
            .map_err(|_| ChunkSessionError::Uncertain)?;
        if json.len() > 128 * 1024 {
            return Err(ChunkSessionError::Uncertain);
        }
        let reply: Reply = serde_json::from_str(&json).map_err(|_| ChunkSessionError::Uncertain)?;
        if reply.version != 1
            || &reply.key != key
            || reply.code.is_empty()
            || reply.code.len() > 128
            || !reply
                .code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(ChunkSessionError::Uncertain);
        }
        match reply.status {
            Status::Cancelled => Err(ChunkSessionError::Cancelled),
            Status::Failed => Err(ChunkSessionError::Failed),
            Status::Unknown => Err(ChunkSessionError::Uncertain),
            _ => Ok(reply),
        }
    }
}
#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Status {
    Prepared,
    Loaded,
    Published,
    Cancelled,
    Failed,
    Unknown,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    version: u32,
    key: NativeStageKey,
    status: Status,
    code: String,
    #[serde(default)]
    processes: Option<NativeExecutionProcesses>,
    #[serde(default)]
    artifact: Option<NativeFileRef>,
}
impl ChunkSessionIo for AndroidChunkSessionIo {
    fn begin_execution(&self, record: &NativeStageRecord) -> Result<(), ChunkSessionError> {
        let key = Self::key(&record.key)?;
        {
            let mut gates = self.gates.lock().unwrap_or_else(|p| p.into_inner());
            if gates.contains_key(&key) {
                return Err(ChunkSessionError::Uncertain);
            }
            gates.insert(key.clone(), false);
        }
        self.bridge
            .chunk_control(ChunkControl::Begin, &key)
            .map_err(|_| ChunkSessionError::Uncertain)
    }
    fn prepare(
        &self,
        record: &NativeStageRecord,
        plan: &AsrChunkPlan,
        resume_start_frame: u64,
    ) -> Result<NativeExecutionProcesses, ChunkSessionError> {
        let key = Self::key(&record.key)?;
        let payload=serde_json::json!({"version":1,"stage_key_json":key,"record":record,"plan_id":plan.id().map_err(|_|ChunkSessionError::Failed)?,"plan":plan,"resume_start_frame":resume_start_frame}).to_string();
        let reply = self.reply(&record.key, ChunkRequest::Prepare, &payload)?;
        if reply.status != Status::Prepared || reply.artifact.is_some() {
            return Err(ChunkSessionError::Uncertain);
        }
        let processes = reply.processes.ok_or(ChunkSessionError::Uncertain)?;
        processes
            .validate()
            .map_err(|_| ChunkSessionError::Uncertain)?;
        if !verify_current_process(&processes) {
            return Err(ChunkSessionError::Uncertain);
        }
        Ok(processes)
    }
    fn load(&self, key: &NativeStageKey) -> Result<(), ChunkSessionError> {
        let reply = self.reply(key, ChunkRequest::Load, &Self::key(key)?)?;
        if reply.status != Status::Loaded || reply.processes.is_some() || reply.artifact.is_some() {
            return Err(ChunkSessionError::Uncertain);
        }
        Ok(())
    }
    fn next(
        &self,
        key: &NativeStageKey,
        window: &AsrChunkWindow,
        final_path: &Path,
    ) -> Result<(), ChunkSessionError> {
        let payload=serde_json::json!({"version":1,"stage_key_json":Self::key(key)?,"window":window,"final_path":final_path}).to_string();
        let reply = self.reply(key, ChunkRequest::Next, &payload)?;
        let artifact = reply.artifact.ok_or(ChunkSessionError::Uncertain)?;
        if reply.status != Status::Published
            || reply.processes.is_some()
            || !artifact.validate()
            || Path::new(&artifact.path) != final_path
        {
            return Err(ChunkSessionError::Uncertain);
        }
        Ok(())
    }
    fn publish_manifest(
        &self,
        record: &NativeStageRecord,
        bytes: &[u8],
    ) -> Result<(), ChunkSessionError> {
        let payload=serde_json::json!({"version":1,"stage_key_json":Self::key(&record.key)?,"record":record,"body_base64":base64(bytes)}).to_string();
        let reply = self.reply(&record.key, ChunkRequest::Publish, &payload)?;
        let artifact = reply.artifact.ok_or(ChunkSessionError::Uncertain)?;
        if reply.status != Status::Published
            || reply.processes.is_some()
            || !artifact.validate()
            || artifact.path != record.output_path
            || artifact.sha256 != linewise_core::cachekey::content_hash(bytes)
            || artifact.byte_len != bytes.len() as u64
        {
            return Err(ChunkSessionError::Uncertain);
        }
        Ok(())
    }
    fn request_cancel(&self, key: &NativeStageKey) {
        if let Ok(key) = Self::key(key) {
            let _ = self.bridge.chunk_control(ChunkControl::Cancel, &key);
        }
    }
    fn close(&self, key: &NativeStageKey) -> Option<NativeStopProof> {
        let encoded = Self::key(key).ok()?;
        let closed = self
            .gates
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&encoded)
            .copied()?;
        if !closed {
            self.bridge
                .chunk_control(ChunkControl::Close, &encoded)
                .ok()?;
            *self
                .gates
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get_mut(&encoded)? = true;
        }
        Some(NativeStopProof::after_actual_exit(key.clone()))
    }
    fn wait_for_exit(&self, key: &NativeStageKey) -> NativeStopProof {
        loop {
            if let Some(proof) = self.close(key) {
                return proof;
            }
            // Only an actual known-gate close may finish this wait. Java
            // exceptions/unavailable bridge never become a local stop flag.
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn release(&self, key: &NativeStageKey) {
        if let Ok(encoded) = Self::key(key) {
            let closed = self
                .gates
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&encoded)
                .copied()
                == Some(true);
            if closed
                && self
                    .bridge
                    .chunk_control(ChunkControl::Release, &encoded)
                    .is_ok()
            {
                self.gates
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&encoded);
            }
        }
    }
}
#[cfg(target_os = "android")]
fn verify_current_process(processes: &NativeExecutionProcesses) -> bool {
    use linewise_core::native_stage::NativeProcessPlatform;
    let actual = (|| -> Option<(String, String)> {
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .ok()?
            .trim()
            .to_owned();
        let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
        let tail = stat.rsplit_once(") ")?.1;
        let start = tail.split_whitespace().nth(19)?.to_owned();
        Some((boot, start))
    })();
    actual.is_some_and(|(boot, start)| {
        processes.coordinator == processes.runner
            && processes.coordinator.platform == NativeProcessPlatform::Android
            && processes.coordinator.pid == std::process::id()
            && processes.coordinator.boot_identity == boot
            && processes.coordinator.start_token == start
    })
}
#[cfg(not(target_os = "android"))]
fn verify_current_process(_: &NativeExecutionProcesses) -> bool {
    false
}
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let a = group[0];
        let b = group.get(1).copied().unwrap_or(0);
        let c = group.get(2).copied().unwrap_or(0);
        out.push(ABC[(a >> 2) as usize] as char);
        out.push(ABC[(((a & 3) << 4) | (b >> 4)) as usize] as char);
        out.push(if group.len() > 1 {
            ABC[(((b & 15) << 2) | (c >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if group.len() > 2 {
            ABC[(c & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}
#[cfg(test)]
mod tests {
    #[test]
    fn manifest_base64_preserves_binary_utf8_and_padding() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foo"), "Zm9v");
        assert_eq!(super::base64("原件".as_bytes()), "5Y6f5Lu2");
    }
}
