//! One outer native permit owns a pull-based local model session. Each complete
//! chunk is durable and accepted before the next call, with one real close.
use crate::{
    asr_chunks::{
        chunk_final_path, collect_stopped_final, read_final, ChunkCoordinator, ChunkError,
        ChunkState,
    },
    native_stage::{NativeCall, NativeOutcome, NativeStagePort},
};
use linewise_core::{
    asr_chunks::{AsrChunkManifest, AsrChunkPlan, AsrChunkWindow},
    cachekey::content_hash,
    native_stage::{
        NativeExecutionProcesses, NativeFileRef, NativeStageArtifact, NativeStageKey,
        NativeStageOperation, NativeStageRecord, NativeStageState, NativeStopProof,
    },
    ports::{AsrChunkRepo, NativeStageRepo, ProcessingQueueRepo, StorageError},
    TaskLifecycle,
};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkSessionError {
    Cancelled,
    Failed,
    Uncertain,
}

/// Trusted platform IO. prepare must leave the runner idle/suspended; load runs
/// ONLY after process-domain binding committed. No method dispatches a second
/// chunk on its own. Constructors do not load or download any model.
pub trait ChunkSessionIo: Send + Sync {
    /// Register this exact execution's closed-world dispatch gate before any
    /// preparation. A completed prefix may need no model resources at all;
    /// absent entries for arbitrary keys must never be treated as exit proof.
    fn begin_execution(&self, _record: &NativeStageRecord) -> Result<(), ChunkSessionError> {
        Ok(())
    }
    fn prepare(
        &self,
        record: &NativeStageRecord,
        plan: &AsrChunkPlan,
        resume_start_frame: u64,
    ) -> Result<NativeExecutionProcesses, ChunkSessionError>;
    fn load(&self, key: &NativeStageKey) -> Result<(), ChunkSessionError>;
    fn next(
        &self,
        key: &NativeStageKey,
        window: &AsrChunkWindow,
        final_path: &Path,
    ) -> Result<(), ChunkSessionError>;
    /// Stateless no-replace publication, including after the model was closed.
    fn publish_manifest(
        &self,
        record: &NativeStageRecord,
        bytes: &[u8],
    ) -> Result<(), ChunkSessionError>;
    fn request_cancel(&self, key: &NativeStageKey);
    /// Stop proof requires actual model/process/reader/watcher resource exit.
    /// It is NEVER manufactured from a timeout or cancellation acknowledgement.
    fn close(&self, key: &NativeStageKey) -> Option<NativeStopProof>;
    fn wait_for_exit(&self, key: &NativeStageKey) -> NativeStopProof;
    fn release(&self, key: &NativeStageKey);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkStageFailure {
    Cancelled,
    Native,
    InvalidEvidence,
    Storage,
    Ownership,
}
impl From<ChunkSessionError> for ChunkStageFailure {
    fn from(error: ChunkSessionError) -> Self {
        match error {
            ChunkSessionError::Cancelled => Self::Cancelled,
            ChunkSessionError::Failed | ChunkSessionError::Uncertain => Self::Native,
        }
    }
}
impl From<ChunkError> for ChunkStageFailure {
    fn from(error: ChunkError) -> Self {
        match error {
            ChunkError::Storage(_) => Self::Storage,
            ChunkError::Invalid(_) => Self::InvalidEvidence,
        }
    }
}

/// This is a NEW response envelope, not a legacy Whisper JSON transcript.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChunkManifestResponse {
    pub format: String,
    pub manifest: AsrChunkManifest,
}
impl ChunkManifestResponse {
    pub const FORMAT: &'static str = "linewise-asr-chunks-v1";
    pub fn encode(manifest: AsrChunkManifest) -> Result<Vec<u8>, ChunkStageFailure> {
        serde_json::to_vec(&Self {
            format: Self::FORMAT.into(),
            manifest,
        })
        .map_err(|_| ChunkStageFailure::InvalidEvidence)
    }
}

pub struct ChunkStagePort {
    stages: Arc<dyn NativeStageRepo>,
    chunks: Arc<dyn AsrChunkRepo>,
    queue: Arc<dyn ProcessingQueueRepo>,
    io: Arc<dyn ChunkSessionIo>,
    plan_id: String,
    progress: Option<Arc<dyn linewise_core::course_batches::StageProgressSink>>,
    serial: Mutex<()>,
}
impl ChunkStagePort {
    pub fn new(
        stages: Arc<dyn NativeStageRepo>,
        chunks: Arc<dyn AsrChunkRepo>,
        queue: Arc<dyn ProcessingQueueRepo>,
        io: Arc<dyn ChunkSessionIo>,
        plan_id: String,
    ) -> Self {
        Self {
            stages,
            chunks,
            queue,
            io,
            plan_id,
            progress: None,
            serial: Mutex::new(()),
        }
    }
    pub fn with_progress(
        mut self,
        progress: Option<Arc<dyn linewise_core::course_batches::StageProgressSink>>,
    ) -> Self {
        self.progress = progress;
        self
    }
    fn report_committed(
        &self,
        state: &ChunkState,
        status: linewise_core::course_batches::StageActivity,
    ) {
        use linewise_core::course_batches::*;
        let Some(sink) = &self.progress else {
            return;
        };
        let plan = state.plan();
        let completed =
            (u128::from(state.cursor().next_frame) * 1000 / u128::from(plan.sample_rate)) as u64;
        let total = (u128::from(plan.total_frames) * 1000 / u128::from(plan.sample_rate)) as u64;
        // Last raw chunk alone is not a finished operation: close/manifest and
        // cancellation reconciliation still have to return. Never advertise
        // 100% on a cancelled final chunk, though its raw stays durable.
        if completed >= total && status != StageActivity::Completed {
            return;
        }
        sink.report_committed(MeasuredStageProgress {
            stage: CourseBatchStage::Asr,
            status,
            basis: ProgressBasis::WholeSource,
            unit: ProgressUnit::AudioMs,
            completed,
            total: Some(total),
            batch: None,
        });
    }
    fn current(&self, key: &NativeStageKey) -> Result<NativeStageRecord, ChunkError> {
        self.stages
            .get(key)?
            .ok_or(ChunkError::Invalid("current ASR native stage missing"))
    }
    fn can_start(&self, key: &NativeStageKey) -> Result<(), ChunkStageFailure> {
        let job = self
            .queue
            .get(&key.request_id)
            .map_err(|_| ChunkStageFailure::Storage)?
            .ok_or(ChunkStageFailure::Ownership)?;
        if job.worker.as_ref() != Some(&key.worker) || job.generation != key.generation {
            return Err(ChunkStageFailure::Ownership);
        }
        if job.cancel_requested {
            return Err(ChunkStageFailure::Cancelled);
        }
        if !matches!(job.state, TaskLifecycle::Active | TaskLifecycle::Restoring) {
            return Err(ChunkStageFailure::Ownership);
        }
        let stage = local(|| self.current(key)).map_err(ChunkStageFailure::from)?;
        if stage.cancel_requested {
            return Err(ChunkStageFailure::Cancelled);
        }
        if stage.state != NativeStageState::Running {
            return Err(ChunkStageFailure::Ownership);
        }
        Ok(())
    }
    fn plan_matches(record: &NativeStageRecord, plan: &AsrChunkPlan) -> bool {
        matches!(&record.request.operation,NativeStageOperation::Transcribe {pcm,model,language}
            if record.key.request_id==plan.request_id&&pcm.sha256==plan.source_pcm_hash
                &&model.sha256==plan.model_hash&&language==&plan.language)
    }
    fn recover_prefix(
        &self,
        record: &NativeStageRecord,
        coordinator: &ChunkCoordinator,
        state: &mut ChunkState,
    ) -> Result<(), ChunkStageFailure> {
        let history = local(|| {
            self.stages
                .list_for_job(&record.key.request_id)
                .map_err(ChunkError::Storage)
        })
        .map_err(ChunkStageFailure::from)?;
        while let Some(window) = state.next_window().map_err(ChunkStageFailure::from)? {
            if local(|| coordinator.accept_pending(&record.key, state))
                .map_err(ChunkStageFailure::from)?
                .is_some()
            {
                continue;
            }
            let mut found = None;
            for old in history.iter().filter(|old| {
                old.key.stage_id == record.key.stage_id
                    && old.key.attempt < record.key.attempt
                    && old.state == NativeStageState::Stopped
            }) {
                // Reclaimed admission attempts may never have opened a model.
                // They are not chunk sources; an unexpected final without a
                // bound execution domain remains an error, never inference permission.
                if local(|| {
                    self.stages
                        .execution_process(&old.key)
                        .map_err(ChunkError::Storage)
                })
                .map_err(ChunkStageFailure::from)?
                .is_none()
                {
                    if chunk_final_path(old, window.index)
                        .map_err(ChunkStageFailure::from)?
                        .try_exists()
                        .map_err(|_| ChunkStageFailure::InvalidEvidence)?
                    {
                        return Err(ChunkStageFailure::InvalidEvidence);
                    }
                    continue;
                }
                if let Some(file) =
                    local(|| collect_stopped_final(&*self.stages, &old.key, state.plan(), &window))
                        .map_err(ChunkStageFailure::from)?
                {
                    if found.is_some() {
                        return Err(ChunkStageFailure::InvalidEvidence);
                    }
                    found = Some(file);
                }
            }
            let Some(file) = found else {
                break;
            };
            local(|| coordinator.preserve_recovered_file(&record.key, state, &file))
                .map_err(ChunkStageFailure::from)?;
        }
        Ok(())
    }
    fn infer(
        &self,
        record: &NativeStageRecord,
        coordinator: &ChunkCoordinator,
        state: &mut ChunkState,
        in_flight: &mut Option<AsrChunkWindow>,
    ) -> Result<(), ChunkStageFailure> {
        self.recover_prefix(record, coordinator, state)?;
        self.report_committed(state, linewise_core::course_batches::StageActivity::Running);
        if state
            .next_window()
            .map_err(ChunkStageFailure::from)?
            .is_none()
        {
            return Ok(());
        }
        self.can_start(&record.key)?;
        let processes = self
            .io
            .prepare(record, state.plan(), state.cursor().next_frame)?;
        local(|| {
            let current = self.current(&record.key)?;
            self.stages
                .bind_execution_process(&record.key, current.revision, &processes)
                .map_err(ChunkError::Storage)
        })
        .map_err(ChunkStageFailure::from)?;
        self.can_start(&record.key)?;
        self.io.load(&record.key)?;
        while let Some(window) = state.next_window().map_err(ChunkStageFailure::from)? {
            self.can_start(&record.key)?;
            *in_flight = Some(window.clone());
            let path = chunk_final_path(record, window.index).map_err(ChunkStageFailure::from)?;
            let call = self.io.next(&record.key, &window, &path);
            // A complete published response survives an error or late cancel.
            if let Some(file) = local(|| read_final(record, state.plan(), &window))
                .map_err(ChunkStageFailure::from)?
            {
                local(|| coordinator.preserve_and_accept(&record.key, state, &window, file.raw()))
                    .map_err(ChunkStageFailure::from)?;
                *in_flight = None;
                self.report_committed(state, linewise_core::course_batches::StageActivity::Running);
            } else if call.is_ok() {
                return Err(ChunkStageFailure::InvalidEvidence);
            }
            call?;
        }
        Ok(())
    }
    fn finalize(
        &self,
        record: &NativeStageRecord,
        coordinator: &ChunkCoordinator,
        state: &ChunkState,
    ) -> Result<Option<NativeStageArtifact>, ChunkStageFailure> {
        if state
            .next_window()
            .map_err(ChunkStageFailure::from)?
            .is_some()
        {
            return Ok(None);
        }
        let manifest =
            local(|| coordinator.finish(&record.key, state)).map_err(ChunkStageFailure::from)?;
        let raw = ChunkManifestResponse::encode(manifest)?;
        let published = self.io.publish_manifest(record, &raw);
        // A lost publication ACK must not discard a complete immutable result.
        let path = Path::new(&record.output_path);
        let artifact = (|| {
            if std::fs::canonicalize(path).ok().as_deref() != Some(path)
                || std::fs::metadata(path).ok()?.len() != raw.len() as u64
            {
                return None;
            }
            if std::fs::read(path).ok()? != raw {
                return None;
            }
            Some(NativeStageArtifact {
                file: NativeFileRef {
                    path: record.output_path.clone(),
                    sha256: content_hash(&raw),
                    byte_len: raw.len() as u64,
                },
            })
        })();
        if artifact.is_some() {
            Ok(artifact)
        } else {
            published?;
            Err(ChunkStageFailure::InvalidEvidence)
        }
    }
}
impl NativeStagePort for ChunkStagePort {
    fn execute(&self, record: &NativeStageRecord) -> NativeCall {
        let _serial = self.serial.lock().unwrap_or_else(|p| p.into_inner());
        let coordinator = ChunkCoordinator::new(self.chunks.clone());
        let mut state = local(|| coordinator.restore(&self.plan_id));
        if state
            .as_ref()
            .is_ok_and(|state| !Self::plan_matches(record, state.plan()))
        {
            state = Err(ChunkError::Invalid("ASR plan differs from outer execution"));
        }
        let mut in_flight = None;
        let admission = self.io.begin_execution(record);
        let mut result = match (&mut state, admission) {
            (Ok(state), Ok(())) => self.infer(record, &coordinator, state, &mut in_flight),
            (_, Err(error)) => Err(error.into()),
            _ => Err(ChunkStageFailure::InvalidEvidence),
        };
        // No slot release on cancel/timeout/transport failure. Keep this actual
        // synchronous owner until the complete execution domain really exits.
        let mut exit = self.io.close(&record.key);
        while !exit
            .as_ref()
            .is_some_and(|proof| proof.key() == &record.key)
        {
            exit = Some(self.io.wait_for_exit(&record.key));
        }
        let mut artifact = None;
        if let Ok(state) = &mut state {
            // An uncertain next() may publish only while close drains/joins.
            if let Some(window) = in_flight {
                if state.cursor().next_index == window.index {
                    let saved = local(|| {
                        if let Some(file) = read_final(record, state.plan(), &window)? {
                            coordinator.preserve_and_accept(
                                &record.key,
                                state,
                                &window,
                                file.raw(),
                            )?;
                        }
                        Ok(())
                    });
                    if let Err(error) = saved {
                        result = Err(error.into());
                    }
                }
            }
            match self.finalize(record, &coordinator, state) {
                Ok(value) => artifact = value,
                Err(error) => result = Err(error),
            }
            if artifact.is_some()
                && !matches!(result, Err(ChunkStageFailure::Cancelled))
                && self.can_start(&record.key).is_ok()
            {
                self.report_committed(
                    state,
                    linewise_core::course_batches::StageActivity::Completed,
                );
            } else {
                self.report_committed(
                    state,
                    if matches!(result, Err(ChunkStageFailure::Cancelled)) {
                        linewise_core::course_batches::StageActivity::Stopped
                    } else {
                        linewise_core::course_batches::StageActivity::Failed
                    },
                );
            }
        }
        let outcome = if artifact.is_some() {
            NativeOutcome::Artifact
        } else {
            match result {
                Err(ChunkStageFailure::Cancelled) => NativeOutcome::Cancelled,
                _ => NativeOutcome::Failed,
            }
        };
        NativeCall {
            artifact,
            outcome,
            exit,
        }
    }
    fn request_cancel(&self, key: &NativeStageKey) {
        self.io.request_cancel(key);
    }
    fn wait_for_exit(&self, key: &NativeStageKey) -> NativeStopProof {
        self.io.wait_for_exit(key)
    }
    fn release(&self, key: &NativeStageKey) {
        self.io.release(key);
    }
}

/// Repeat only idempotent local DB IO, never model prepare/load/next or an
/// admission hook. Conflict/corruption is evidence to stop, not retry forever.
fn local<T>(mut operation: impl FnMut() -> Result<T, ChunkError>) -> Result<T, ChunkError> {
    loop {
        match operation() {
            Err(ChunkError::Storage(StorageError::Io(_))) => {
                std::thread::sleep(Duration::from_millis(20))
            }
            result => return result,
        }
    }
}
