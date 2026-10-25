//! Scoped durable phase projection. A UI never derives the active task's phase
//! from the session-wide event list or a simulated timer.
use crate::{App, AppError};
use linewise_core::course_batches::{MeasuredStageProgress, StageProgressSink};
use linewise_core::{
    ports::{ProcessingQueueRepo, StorageError},
    processing_queue::{ProcessingJob, WorkerLease},
    Stage, TaskLifecycle,
};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(crate) struct ActiveProgress {
    identity: Arc<()>,
    closed: Arc<AtomicBool>,
    failures: Arc<AtomicU64>,
    batch_stage_revisits: Arc<AtomicBool>,
    bound_batch: Option<linewise_core::course_batches::BatchPosition>,
    key: String,
    generation: u64,
    worker: WorkerLease,
    repo: Arc<dyn ProcessingQueueRepo>,
}
pub(crate) type ProgressSlot = Arc<Mutex<Option<ActiveProgress>>>;
pub struct ProcessingProgressGuard {
    slot: ProgressSlot,
    identity: Arc<()>,
    closed: Arc<AtomicBool>,
}
impl Drop for ProcessingProgressGuard {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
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
        let closed = Arc::new(AtomicBool::new(false));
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
            closed: closed.clone(),
            failures: Arc::new(AtomicU64::new(0)),
            batch_stage_revisits: Arc::new(AtomicBool::new(false)),
            bound_batch: None,
            key: job.command.request_id.clone(),
            generation: job.generation,
            worker,
            repo: self.stores.queue.clone(),
        });
        Ok(ProcessingProgressGuard {
            slot: self.processing_progress.clone(),
            identity,
            closed,
        })
    }
    /// A bounded leaf snapshots its batch before any asynchronous call. Owner,
    /// generation and cancellation still use the original admitted lifetime.
    pub fn fork_text_batch_execution_context(
        &self,
        batch: linewise_core::course_batches::BatchPosition,
    ) -> Self {
        let mut context = self.fork_current_text_execution_context();
        let mut active = self
            .processing_progress
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(scope) = &mut active {
            scope.bound_batch = Some(batch);
        }
        context.processing_progress = Arc::new(Mutex::new(active));
        context
    }
    /// Clone a task/owner/generation-bound observation sink. The worker may
    /// hold App across processing; provider callbacks need neither App nor its
    /// async lock, and failures are separate from the real provider result.
    pub fn processing_progress_sink(&self) -> Option<Arc<dyn StageProgressSink>> {
        let active = self
            .processing_progress
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()?;
        Some(Arc::new(ScopedStageProgressSink {
            active,
            last: Mutex::new(Vec::new()),
        }))
    }
    pub fn active_processing_job(&self) -> Result<Option<ProcessingJob>, AppError> {
        let active = self
            .processing_progress
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let Some(active) = active else {
            return Ok(None);
        };
        let current = active
            .repo
            .get(&active.key)?
            .ok_or_else(|| AppError::Invalid("processing job missing".into()))?;
        if current.generation != active.generation
            || current.worker.as_ref() != Some(&active.worker)
        {
            return Err(AppError::Cancelled);
        }
        Ok(Some(current))
    }
    /// Only a recipe explicitly frozen in this claimed job can revisit stages.
    /// This does not relax repository transition rules for historical tasks.
    pub fn enable_course_batch_stages(
        &self,
        policy: linewise_core::course_batches::CourseBatchPolicy,
    ) -> Result<(), AppError> {
        let job = self
            .active_processing_job()?
            .ok_or_else(|| AppError::Invalid("batch execution requires a claimed job".into()))?;
        let payload: serde_json::Value = serde_json::from_slice(&job.command.payload)
            .map_err(|_| AppError::Invalid("invalid batch job payload".into()))?;
        let native_batch = payload.get("course_batch_policy")
            == Some(
                &serde_json::to_value(policy)
                    .map_err(|_| AppError::Invalid("invalid batch recipe".into()))?,
            );
        let recorded_batch = payload["recorded_text_batch_recipe"].as_str()
            == Some(linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE)
            || self
                .stores
                .queue
                .text_failure_resolutions(&job.command.request_id)?
                .last()
                .is_some_and(|record| {
                    record.parent_payload_hash == job.command.payload_hash
                        && record.parent_service_identity == job.command.service_identity
                        && record.text_batch_recipe
                            == linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE
                });
        if !native_batch && !recorded_batch {
            return Err(AppError::Invalid("batch recipe was not admitted".into()));
        }
        if let Some(active) = self
            .processing_progress
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            active.batch_stage_revisits.store(true, Ordering::Release);
        }
        Ok(())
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
            if active.batch_stage_revisits.load(Ordering::Acquire)
                && current.stage.is_some_and(|old| {
                    linewise_core::processing_queue::stage_rank(old)
                        > linewise_core::processing_queue::stage_rank(stage)
                })
            {
                // Historical single-stage metadata stays at its high-water
                // mark. Independent measured rows describe concurrent batches.
                return Ok(());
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

struct ScopedStageProgressSink {
    active: ActiveProgress,
    last: Mutex<Vec<(Instant, MeasuredStageProgress)>>,
}
impl ScopedStageProgressSink {
    fn persist(&self, measurement: &MeasuredStageProgress, committed: bool) {
        if self.active.closed.load(Ordering::Acquire) {
            return;
        }
        let mut measurement = measurement.clone();
        if let Some(batch) = &self.active.bound_batch {
            measurement.batch = Some(batch.clone());
        }
        let measurement = &measurement;
        let result = if committed {
            self.active.repo.record_committed_stage_progress(
                &self.active.worker,
                &self.active.key,
                self.active.generation,
                measurement,
            )
        } else {
            self.active.repo.record_stage_progress(
                &self.active.worker,
                &self.active.key,
                self.active.generation,
                measurement,
            )
        };
        if result.is_err() {
            self.active.failures.fetch_add(1, Ordering::Relaxed);
        }
    }
}
impl StageProgressSink for ScopedStageProgressSink {
    fn current_batch(
        &self,
        stage: linewise_core::course_batches::CourseBatchStage,
    ) -> Option<linewise_core::course_batches::BatchPosition> {
        if self.active.closed.load(Ordering::Acquire) {
            return None;
        }
        let job = self.active.repo.get(&self.active.key).ok()??;
        if job.generation != self.active.generation
            || job.worker.as_ref() != Some(&self.active.worker)
        {
            return None;
        }
        if let Some(batch) = &self.active.bound_batch {
            return Some(batch.clone());
        }
        self.active
            .repo
            .stage_progress(&self.active.key)
            .ok()?
            .into_iter()
            .find(|v| v.measurement.stage == stage)?
            .measurement
            .batch
    }
    fn report_text_stream(&self, mut update: linewise_core::text_stream::TextStreamUpdate) {
        if self.active.closed.load(Ordering::Acquire) {
            return;
        }
        if let Some(batch) = &self.active.bound_batch {
            update.snapshot.batch = Some(batch.clone());
        }
        if self
            .active
            .repo
            .record_text_stream(
                &self.active.worker,
                &self.active.key,
                self.active.generation,
                &update,
            )
            .is_err()
        {
            self.active.failures.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn report_committed(&self, measurement: MeasuredStageProgress) {
        if self.active.closed.load(Ordering::Acquire) {
            return;
        }
        let mut latest = self.last.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(entry) = latest
            .iter_mut()
            .find(|(_, p)| p.stage == measurement.stage)
        {
            *entry = (Instant::now(), measurement.clone());
        } else {
            latest.push((Instant::now(), measurement.clone()));
        }
        // Never retain the throttle mutex while waiting for SQLite. Milestones
        // bypass both the one-second cadence and an earlier dropped equal tick.
        drop(latest);
        self.persist(&measurement, true);
    }

    fn report(&self, measurement: MeasuredStageProgress) {
        if self.active.closed.load(Ordering::Acquire) {
            return;
        }
        // Keep disk writes out of the audio packet cadence. First observations,
        // changed status/input totals and a measured final count are immediate.
        let now = Instant::now();
        let mut latest = self.last.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, old)) = latest
            .iter_mut()
            .find(|(_, p)| p.stage == measurement.stage)
        {
            if *old == measurement {
                return;
            }
            if old.status == measurement.status
                && old.batch == measurement.batch
                && old.total == measurement.total
                && measurement.total != Some(measurement.completed)
                && now.duration_since(*at) < Duration::from_secs(1)
            {
                return;
            }
            *at = now;
            *old = measurement.clone();
        } else {
            latest.push((now, measurement.clone()));
        }
        drop(latest);
        if self.active.closed.load(Ordering::Acquire) {
            return;
        }
        self.persist(&measurement, false);
    }
    fn persistence_failure_count(&self) -> u64 {
        self.active.failures.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod committed_progress_tests {
    use super::*;
    use linewise_core::course_batches::{
        CourseBatchStage, ProgressBasis, ProgressUnit, StageActivity,
    };
    #[test]
    fn committed_bypasses_equal_tick_suppression_and_errors_stay_diagnostic() {
        let stores = linewise_storage::SqliteStores::memory().unwrap();
        let sink = ScopedStageProgressSink {
            active: ActiveProgress {
                identity: Arc::new(()),
                closed: Arc::new(AtomicBool::new(false)),
                failures: Arc::new(AtomicU64::new(0)),
                batch_stage_revisits: Arc::new(AtomicBool::new(false)),
                bound_batch: None,
                key: "missing-job".into(),
                generation: 1,
                worker: WorkerLease {
                    owner_id: "owner".into(),
                    term: 1,
                },
                repo: stores.queue,
            },
            last: Mutex::new(Vec::new()),
        };
        let m = MeasuredStageProgress {
            stage: CourseBatchStage::Text,
            status: StageActivity::Running,
            basis: ProgressBasis::ReceivedInput,
            unit: ProgressUnit::Items,
            completed: 2,
            total: Some(10),
            batch: None,
        };
        sink.report(m.clone());
        assert_eq!(sink.persistence_failure_count(), 1);
        sink.report(m.clone());
        assert_eq!(
            sink.persistence_failure_count(),
            1,
            "equal ordinary tick is suppressed"
        );
        sink.report_committed(m.clone());
        assert_eq!(
            sink.persistence_failure_count(),
            2,
            "equal committed event must reach the fenced repository"
        );
        sink.active.closed.store(true, Ordering::Release);
        sink.report_committed(m);
        assert_eq!(
            sink.persistence_failure_count(),
            2,
            "closed scope stays closed"
        );
    }
}
