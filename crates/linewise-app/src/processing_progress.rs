//! Scoped durable phase projection. A UI never derives the active task's phase
//! from the session-wide event list or a simulated timer.
use crate::{App, AppError};
use linewise_core::{
    ports::{ProcessingQueueRepo, StorageError},
    processing_queue::{ProcessingJob, WorkerLease},
    Stage, TaskLifecycle,
};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub(crate) struct ActiveProgress {
    identity: Arc<()>,
    key: String,
    generation: u64,
    worker: WorkerLease,
    repo: Arc<dyn ProcessingQueueRepo>,
}
pub(crate) type ProgressSlot = Arc<Mutex<Option<ActiveProgress>>>;
pub struct ProcessingProgressGuard {
    slot: ProgressSlot,
    identity: Arc<()>,
}
impl Drop for ProcessingProgressGuard {
    fn drop(&mut self) {
        let mut slot = self.slot.lock().unwrap_or_else(|p| p.into_inner());
        if slot
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(&s.identity, &self.identity))
        {
            *slot = None;
        }
    }
}
impl App {
    /// Only the shared worker installs this after claiming the exact job.
    /// Dropping the guard detaches it before another queued command starts.
    pub fn enter_processing_progress(
        &self,
        job: &ProcessingJob,
    ) -> Result<ProcessingProgressGuard, AppError> {
        let worker = job
            .worker
            .clone()
            .ok_or_else(|| AppError::Invalid("processing job is not claimed".into()))?;
        let current = self
            .stores
            .queue
            .get(&job.command.request_id)?
            .ok_or_else(|| AppError::Invalid("processing job missing".into()))?;
        if current.generation != job.generation
            || current.worker.as_ref() != Some(&worker)
            || !matches!(
                current.state,
                TaskLifecycle::Active | TaskLifecycle::Restoring
            )
        {
            return Err(AppError::Cancelled);
        }
        let identity = Arc::new(());
        let mut slot = self
            .processing_progress
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if slot.is_some() {
            return Err(AppError::Invalid(
                "another processing progress scope is active".into(),
            ));
        }
        *slot = Some(ActiveProgress {
            identity: identity.clone(),
            key: job.command.request_id.clone(),
            generation: job.generation,
            worker,
            repo: self.stores.queue.clone(),
        });
        Ok(ProcessingProgressGuard {
            slot: self.processing_progress.clone(),
            identity,
        })
    }
    pub(crate) fn persist_processing_stage(&self, stage: Stage) -> Result<(), AppError> {
        let active = self
            .processing_progress
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let Some(active) = active else {
            return Ok(());
        };
        loop {
            let current = active
                .repo
                .get(&active.key)?
                .ok_or_else(|| AppError::Invalid("processing job missing".into()))?;
            if current.worker.as_ref() != Some(&active.worker)
                || current.generation != active.generation
                || current.cancel_requested
                || !matches!(
                    current.state,
                    TaskLifecycle::Active | TaskLifecycle::Restoring
                )
            {
                return Err(AppError::Cancelled);
            }
            if current.stage == Some(stage) {
                return Ok(());
            }
            match active.repo.progress(
                &active.worker,
                &active.key,
                active.generation,
                current.revision,
                stage,
            ) {
                Ok(_) => return Ok(()),
                Err(StorageError::Conflict(_)) => {
                    let next = active
                        .repo
                        .get(&active.key)?
                        .ok_or_else(|| AppError::Invalid("processing job missing".into()))?;
                    if next.revision != current.revision {
                        continue;
                    }
                    return Err(AppError::Invalid(
                        "processing stage cannot move backwards".into(),
                    ));
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
}
