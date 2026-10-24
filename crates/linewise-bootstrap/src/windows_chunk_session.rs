//! Windows-only trusted IO adapter. Repository admission/cursor stays shared.
#![cfg(all(windows, feature = "factory-media"))]
use crate::asr_chunk_stage::{ChunkSessionError, ChunkSessionIo};
use linewise_core::{
    asr_chunks::{AsrChunkPlan, AsrChunkWindow},
    native_stage::{
        NativeExecutionProcesses, NativeStageKey, NativeStageRecord, NativeStageRequest,
        NativeStopProof,
    },
};
use linewise_media::whisper_session::{
    publish_new, SessionPrepareFailure, WhisperChunkConfig, WhisperChunkRuntime,
    WhisperChunkSession,
};
use linewise_windows_process::{capture_current_identity, ProcessCancellation};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

enum State {
    NoResources,
    Session(Box<WhisperChunkSession>),
    PrepareFailed(SessionPrepareFailure),
    Closed,
}
struct CancelState {
    requested: bool,
    handle: Option<ProcessCancellation>,
}
struct Entry {
    request: NativeStageRequest,
    output_path: String,
    state: Mutex<State>,
    cancel: Mutex<CancelState>,
}
#[derive(Default)]
struct Gates {
    entries: BTreeMap<String, Arc<Entry>>,
    retired: BTreeSet<String>,
}
pub struct WindowsChunkSessionIo {
    runtime: WhisperChunkRuntime,
    gates: Mutex<Gates>,
}
fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|p| p.into_inner())
}
fn id(key: &NativeStageKey) -> Option<String> {
    key.validate()
        .then(|| serde_json::to_string(key).ok())
        .flatten()
}
impl WindowsChunkSessionIo {
    /// No process, filesystem, package probe, model or network at construction.
    pub fn new(config: WhisperChunkConfig) -> Self {
        Self {
            runtime: WhisperChunkRuntime::new(config),
            gates: Mutex::default(),
        }
    }
    /// Explicit GPU-only runtime; does not start IO or probe CUDA at construction.
    pub fn cuda_required(config: WhisperChunkConfig) -> Self {
        Self {
            runtime: WhisperChunkRuntime::cuda_required(config),
            gates: Mutex::default(),
        }
    }
    pub fn recipe_hash(&self) -> String {
        self.runtime.recipe_hash()
    }
    fn entry(&self, key: &NativeStageKey) -> Option<Arc<Entry>> {
        lock(&self.gates).entries.get(&id(key)?).cloned()
    }
    fn cancelled(entry: &Entry) -> bool {
        lock(&entry.cancel).requested
    }
}
impl ChunkSessionIo for WindowsChunkSessionIo {
    fn begin_execution(&self, record: &NativeStageRecord) -> Result<(), ChunkSessionError> {
        record.validate().map_err(|_| ChunkSessionError::Failed)?;
        let key = id(&record.key).ok_or(ChunkSessionError::Failed)?;
        let mut gates = lock(&self.gates);
        if gates.retired.contains(&key) {
            return Err(ChunkSessionError::Failed);
        }
        if let Some(entry) = gates.entries.get(&key) {
            if entry.request != record.request
                || entry.output_path != record.output_path
                || matches!(*lock(&entry.state), State::Closed)
            {
                return Err(ChunkSessionError::Failed);
            }
            return Ok(());
        }
        gates.entries.insert(
            key,
            Arc::new(Entry {
                request: record.request.clone(),
                output_path: record.output_path.clone(),
                state: Mutex::new(State::NoResources),
                cancel: Mutex::new(CancelState {
                    requested: false,
                    handle: None,
                }),
            }),
        );
        Ok(())
    }
    fn prepare(
        &self,
        record: &NativeStageRecord,
        plan: &AsrChunkPlan,
        resume_start_frame: u64,
    ) -> Result<NativeExecutionProcesses, ChunkSessionError> {
        let entry = self
            .entry(&record.key)
            .ok_or(ChunkSessionError::Uncertain)?;
        if entry.request != record.request || entry.output_path != record.output_path {
            return Err(ChunkSessionError::Failed);
        }
        let mut state = lock(&entry.state);
        if !matches!(*state, State::NoResources) {
            return Err(ChunkSessionError::Failed);
        }
        if Self::cancelled(&entry) {
            return Err(ChunkSessionError::Cancelled);
        }
        let coordinator = match capture_current_identity() {
            Ok(coordinator) => coordinator,
            Err(_) => {
                *state = State::PrepareFailed(
                    linewise_media::whisper_session::SessionError::Failed(
                        "coordinator identity unavailable",
                    )
                    .into(),
                );
                return Err(ChunkSessionError::Failed);
            }
        };
        match self.runtime.prepare(record, plan, resume_start_frame) {
            Ok(session) => {
                let processes = NativeExecutionProcesses {
                    coordinator,
                    runner: session.identity().clone(),
                };
                let mut cancellation = lock(&entry.cancel);
                let handle = session.cancel_handle();
                if cancellation.requested {
                    let _ = handle.request_termination();
                }
                cancellation.handle = Some(handle);
                *state = State::Session(Box::new(session));
                Ok(processes)
            }
            Err(failure) => {
                *state = State::PrepareFailed(failure);
                Err(ChunkSessionError::Failed)
            }
        }
    }
    fn load(&self, key: &NativeStageKey) -> Result<(), ChunkSessionError> {
        let entry = self.entry(key).ok_or(ChunkSessionError::Uncertain)?;
        if Self::cancelled(&entry) {
            return Err(ChunkSessionError::Cancelled);
        }
        let mut state = lock(&entry.state);
        match &mut *state {
            State::Session(session) => session.load().map_err(|_| ChunkSessionError::Uncertain),
            _ => Err(ChunkSessionError::Failed),
        }
    }
    fn next(
        &self,
        key: &NativeStageKey,
        window: &AsrChunkWindow,
        final_path: &Path,
    ) -> Result<(), ChunkSessionError> {
        let entry = self.entry(key).ok_or(ChunkSessionError::Uncertain)?;
        if Self::cancelled(&entry) {
            return Err(ChunkSessionError::Cancelled);
        }
        let mut state = lock(&entry.state);
        let result = match &mut *state {
            State::Session(session) => session
                .next(window, final_path)
                .map(|_| ())
                .map_err(|_| ChunkSessionError::Uncertain),
            _ => Err(ChunkSessionError::Failed),
        };
        // An already-published final is collected by the shared orchestrator even
        // when cancellation or a missing ACK makes this control result an error.
        if Self::cancelled(&entry) {
            Err(ChunkSessionError::Cancelled)
        } else {
            result
        }
    }
    fn publish_manifest(
        &self,
        record: &NativeStageRecord,
        bytes: &[u8],
    ) -> Result<(), ChunkSessionError> {
        let entry = self
            .entry(&record.key)
            .ok_or(ChunkSessionError::Uncertain)?;
        if entry.request != record.request || entry.output_path != record.output_path {
            return Err(ChunkSessionError::Failed);
        }
        if !matches!(*lock(&entry.state), State::Closed) {
            return Err(ChunkSessionError::Uncertain);
        }
        publish_new(Path::new(&record.output_path), bytes).map_err(|_| ChunkSessionError::Failed)
    }
    fn request_cancel(&self, key: &NativeStageKey) {
        let Some(entry) = self.entry(key) else { return };
        let handle = {
            let mut cancel = lock(&entry.cancel);
            cancel.requested = true;
            cancel.handle.clone()
        };
        // Never acquire the session/next lock. The exact old HANDLE cannot target
        // a different job/PID incarnation, even if this notification arrives late.
        if let Some(handle) = handle {
            let _ = handle.request_termination();
        }
    }
    fn close(&self, key: &NativeStageKey) -> Option<NativeStopProof> {
        let token = id(key)?;
        let entry = {
            let gates = lock(&self.gates);
            if gates.retired.contains(&token) {
                return Some(NativeStopProof::after_actual_exit(key.clone()));
            }
            gates.entries.get(&token).cloned()
        }?;
        let mut state = lock(&entry.state);
        match &mut *state {
            State::NoResources => {} // Explicit begin gate; no prepare was dispatched.
            State::Session(session) => {
                session.close().ok()?;
            } // actual wait + joined reader
            State::PrepareFailed(failure) => {
                failure.cleanup().ok()?;
            } // retains child on error
            State::Closed => {}
        }
        // Closing this gate under the same state mutex prevents a late prepare
        // from spawning after an explicit no-resource/actual-exit conclusion.
        *state = State::Closed;
        lock(&entry.cancel).handle.take();
        Some(NativeStopProof::after_actual_exit(key.clone()))
    }
    fn wait_for_exit(&self, key: &NativeStageKey) -> NativeStopProof {
        loop {
            if let Some(proof) = self.close(key) {
                return proof;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn release(&self, key: &NativeStageKey) {
        let Some(token) = id(key) else { return };
        let mut gates = lock(&self.gates);
        let closed = gates
            .entries
            .get(&token)
            .is_some_and(|entry| matches!(*lock(&entry.state), State::Closed));
        if closed {
            gates.entries.remove(&token);
            gates.retired.insert(token);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuda_runtime_adapter_constructs_without_io_or_reusing_cpu_recipe() {
        let config = WhisperChunkConfig {
            worker_executable: "Z:/nonexistent-linewise/worker.exe".into(),
            worker_sha256: "49e907719fa53f1b00e43d8721620f42979c31117ed46daa3fadf320aef94b4e"
                .into(),
            model_path: "Z:/nonexistent-linewise/model.bin".into(),
            threads: 1,
        };
        let cpu = WindowsChunkSessionIo::new(config.clone());
        let cuda = WindowsChunkSessionIo::cuda_required(config);
        assert!(lock(&cpu.gates).entries.is_empty());
        assert!(lock(&cuda.gates).entries.is_empty());
        assert_eq!(
            cpu.recipe_hash(),
            "3b4106a3f885c34e40389b16362ab54fd0c34fdddf28f0c16716494ec59b76ea"
        );
        assert_ne!(cpu.recipe_hash(), cuda.recipe_hash());
    }
    use linewise_core::{
        cachekey::content_hash,
        native_stage::{NativeFileRef, NativeStageOperation},
        processing_queue::WorkerLease,
    };
    #[test]
    fn cancel_does_not_wait_for_the_session_mutex_held_by_next() {
        let io = Arc::new(WindowsChunkSessionIo::new(WhisperChunkConfig {
            worker_executable: "C:/unused/python.exe".into(),
            model_path: "C:/unused/local.bin".into(),
            threads: 1,
            worker_sha256: content_hash(b"fixture-worker"),
        }));
        let request = NativeStageRequest::new(
            content_hash(b"asr"),
            NativeStageOperation::Decode {
                source: NativeFileRef {
                    path: "C:/unused/source.wav".into(),
                    sha256: content_hash(b"source"),
                    byte_len: 1,
                },
            },
        )
        .unwrap();
        let key = NativeStageKey {
            request_id: "019a0000-0000-7000-8000-000000000997".into(),
            worker: WorkerLease {
                owner_id: "fixture".into(),
                term: 1,
            },
            generation: 1,
            stage_id: request.stage_id.clone(),
            request_hash: request.request_hash.clone(),
            attempt: 1,
            broker_session: "fixture".into(),
        };
        let entry = Arc::new(Entry {
            request,
            output_path: "unused".into(),
            state: Mutex::new(State::NoResources),
            cancel: Mutex::new(CancelState {
                requested: false,
                handle: None,
            }),
        });
        lock(&io.gates)
            .entries
            .insert(id(&key).unwrap(), entry.clone());
        let held = lock(&entry.state);
        let (tx, rx) = std::sync::mpsc::channel();
        let target = io.clone();
        let thread = std::thread::spawn(move || {
            target.request_cancel(&key);
            tx.send(()).unwrap();
        });
        let completed = rx.recv_timeout(Duration::from_secs(2));
        drop(held);
        thread.join().unwrap();
        assert!(completed.is_ok());
        assert!(lock(&entry.cancel).requested);
    }
}
