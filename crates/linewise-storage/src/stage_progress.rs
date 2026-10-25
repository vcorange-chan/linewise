//! Durable display observations, separate from immutable jobs and checkpoints.
use super::*;
use linewise_core::{
    course_batches::{MeasuredStageProgress, StageActivity, StageProgressView},
    processing_queue::WorkerLease,
    TaskLifecycle,
};

type ProgressOwnerRow = (
    u64,
    Option<String>,
    Option<u64>,
    String,
    bool,
    Option<String>,
);

struct StoredProgress {
    generation: u64,
    stages: Vec<MeasuredStageProgress>,
    streams: Vec<linewise_core::text_stream::TextStreamSnapshot>,
}

fn stored(json: Option<&str>, generation: u64) -> StoredProgress {
    json.filter(|s| s.len() <= 32 * 1024)
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .and_then(|v| {
            Some(StoredProgress {
                generation: v["generation"].as_u64()?,
                streams: serde_json::from_value(v["text_streams"].clone()).unwrap_or_default(),
                stages: serde_json::from_value(v["stages"].clone()).ok()?,
            })
        })
        .filter(|p| {
            p.generation == generation
                && p.stages.len() <= 9
                && p.streams.len() <= 9
                && p.streams.iter().all(|s| s.valid())
        })
        .unwrap_or(StoredProgress {
            generation,
            stages: Vec::new(),
            streams: Vec::new(),
        })
}
pub(super) fn project(
    json: Option<&str>,
    generation: u64,
    state: TaskLifecycle,
) -> Vec<StageProgressView> {
    let saved = stored(json, generation);
    saved
        .stages
        .iter()
        .map(|p| {
            let mut view = p.view_for_task(state);
            view.text_stream = saved
                .streams
                .iter()
                .find(|s| {
                    s.stage == p.stage
                        && p.batch
                            .as_ref()
                            .zip(s.batch.as_ref())
                            .is_none_or(|(p, s)| p.index <= s.index)
                })
                .map(|s| s.for_task(state));
            view
        })
        .collect()
}
pub(super) fn record(
    stores: &SqliteStores,
    worker: &WorkerLease,
    key: &str,
    generation: u64,
    measurement: &MeasuredStageProgress,
) -> Result<(), StorageError> {
    record_with_policy(stores, worker, key, generation, measurement, false)
}
pub(super) fn record_committed(
    stores: &SqliteStores,
    worker: &WorkerLease,
    key: &str,
    generation: u64,
    measurement: &MeasuredStageProgress,
) -> Result<(), StorageError> {
    record_with_policy(stores, worker, key, generation, measurement, true)
}
fn record_with_policy(
    stores: &SqliteStores,
    worker: &WorkerLease,
    key: &str,
    generation: u64,
    measurement: &MeasuredStageProgress,
    committed: bool,
) -> Result<(), StorageError> {
    // Frequent observations may be dropped rather than stall audio upload.
    // Terminal observations follow completed business transactions and must
    // survive short connection contention; failures remain diagnostic only.
    let mut connection = if committed
        || matches!(
            measurement.status,
            StageActivity::Completed | StageActivity::Failed | StageActivity::Stopped
        ) {
        stores.lock()?
    } else {
        stores
            .connection
            .try_lock()
            .map_err(|_| StorageError::Io("progress storage is busy".into()))?
    };
    let tx = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(io)?;
    let row:Option<ProgressOwnerRow>=tx.query_row(
        "SELECT p.generation,p.owner_id,p.owner_term,p.state,p.cancel_requested,m.progress_json FROM processing_jobs p LEFT JOIN processing_job_metadata m ON m.request_id=p.request_id WHERE p.request_id=?1",
        [key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)),
    ).optional().map_err(io)?;
    let Some((actual_generation, owner, term, state, cancelled, json)) = row else {
        return Err(StorageError::Conflict("progress job missing".into()));
    };
    let state: TaskLifecycle =
        serde_json::from_value(serde_json::Value::String(state)).map_err(corrupt)?;
    if actual_generation != generation
        || owner.as_deref() != Some(worker.owner_id.as_str())
        || term != Some(worker.term)
        || cancelled
        || !matches!(state, TaskLifecycle::Active | TaskLifecycle::Restoring)
    {
        return Err(StorageError::Conflict(
            "progress scope is no longer active".into(),
        ));
    }
    let mut next = stored(json.as_deref(), generation);
    if let Some(existing) = next
        .stages
        .iter_mut()
        .find(|p| p.stage == measurement.stage)
    {
        // Delayed ordinary callbacks cannot roll back a committed global ASR
        // cursor or published text prefix. Cleanup/translation received-input
        // counters intentionally retain their existing reset/growth behavior.
        let stale_tick = !committed
            && matches!(
                measurement.status,
                StageActivity::Running | StageActivity::Waiting | StageActivity::WaitingForProvider
            )
            && matches!(
                measurement.stage,
                linewise_core::course_batches::CourseBatchStage::Asr
                    | linewise_core::course_batches::CourseBatchStage::Text
            )
            && existing.basis == measurement.basis
            && existing.unit == measurement.unit
            && (measurement.completed < existing.completed
                || measurement
                    .total
                    .zip(existing.total)
                    .is_some_and(|(new, old)| new < old)
                || (existing.total.is_some() && measurement.total.is_none())
                || (existing.status == StageActivity::Completed
                    && existing.view().measurement_issue.is_none())
                || measurement
                    .batch
                    .as_ref()
                    .zip(existing.batch.as_ref())
                    .is_some_and(|(new, old)| new.index < old.index));
        if stale_tick {
            return Ok(());
        }
        *existing = measurement.clone();
    } else {
        next.stages.push(measurement.clone());
    }
    let encoded = serde_json::to_string(&encoded(&next)).map_err(corrupt)?;
    tx.execute("INSERT INTO processing_job_metadata(request_id,progress_json) VALUES(?1,?2) ON CONFLICT(request_id) DO UPDATE SET progress_json=excluded.progress_json",params![key,encoded]).map_err(io)?;
    tx.commit().map_err(io)
}
fn encoded(progress: &StoredProgress) -> serde_json::Value {
    let mut value = serde_json::json!({"generation":progress.generation,"stages":progress.stages});
    if !progress.streams.is_empty() {
        value["text_streams"] = serde_json::json!(progress.streams);
    }
    value
}
/// Evidence can still arrive while cancellation is being acknowledged, until
/// this exact worker/generation exits. No queue state or slot is changed here.
pub(super) fn record_stream(
    stores: &SqliteStores,
    worker: &WorkerLease,
    key: &str,
    generation: u64,
    update: &linewise_core::text_stream::TextStreamUpdate,
) -> Result<(), StorageError> {
    use linewise_core::course_batches::{ProgressBasis, ProgressUnit};
    if !update.snapshot.valid() || update.raw.len() > 1024 * 1024 || update.sentences.len() > 10000
    {
        return Err(corrupt("invalid stream observation"));
    }
    let mut connection = stores.lock()?;
    let tx = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(io)?;
    let row: Option<ProgressOwnerRow> = tx.query_row(
        "SELECT p.generation,p.owner_id,p.owner_term,p.state,p.cancel_requested,m.progress_json FROM processing_jobs p LEFT JOIN processing_job_metadata m ON m.request_id=p.request_id WHERE p.request_id=?1",
        [key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)),
    ).optional().map_err(io)?;
    let Some((actual, owner, term, state, cancelled, json)) = row else {
        return Err(StorageError::Conflict("stream job missing".into()));
    };
    let state: TaskLifecycle =
        serde_json::from_value(serde_json::Value::String(state)).map_err(corrupt)?;
    if actual != generation
        || owner.as_deref() != Some(worker.owner_id.as_str())
        || term != Some(worker.term)
        || !matches!(
            state,
            TaskLifecycle::Active | TaskLifecycle::Restoring | TaskLifecycle::Cancelling
        )
    {
        return Err(StorageError::Conflict(
            "stream owner is no longer active".into(),
        ));
    }
    let mut next = stored(json.as_deref(), generation);
    let mut snapshot = update.snapshot.clone();
    if cancelled {
        snapshot.phase = linewise_core::text_stream::TextStreamPhase::Stopped;
    }
    if let Some(old) = next.streams.iter_mut().find(|s| s.stage == snapshot.stage) {
        if old.started_at_ms > snapshot.started_at_ms
            || (old.call_id == snapshot.call_id && old.sequence >= snapshot.sequence)
        {
            return Ok(());
        }
        if old.call_id == snapshot.call_id
            && (old.received_bytes > snapshot.received_bytes
                || old.received_sentences > snapshot.received_sentences)
        {
            return Err(StorageError::Conflict(
                "stream counters moved backwards".into(),
            ));
        }
        *old = snapshot.clone();
    } else {
        next.streams.push(snapshot.clone());
    }
    if !next.stages.iter().any(|s| s.stage == snapshot.stage) {
        next.stages.push(MeasuredStageProgress {
            stage: snapshot.stage,
            status: StageActivity::WaitingForProvider,
            basis: ProgressBasis::ReceivedInput,
            unit: ProgressUnit::Items,
            completed: 0,
            total: None,
            batch: snapshot.batch.clone(),
        });
    }
    if !update.raw.is_empty() || !update.sentences.is_empty() {
        tx.execute("INSERT INTO processing_text_stream_parts(request_id,generation,call_id,sequence,raw,sentences_json) VALUES(?1,?2,?3,?4,?5,?6)",
            params![key,generation,snapshot.call_id,snapshot.sequence,update.raw,serde_json::to_string(&update.sentences).map_err(corrupt)?]).map_err(io)?;
    }
    let json = serde_json::to_string(&encoded(&next)).map_err(corrupt)?;
    tx.execute("INSERT INTO processing_job_metadata(request_id,progress_json) VALUES(?1,?2) ON CONFLICT(request_id) DO UPDATE SET progress_json=excluded.progress_json",params![key,json]).map_err(io)?;
    tx.commit().map_err(io)
}
pub(super) fn get(
    connection: &Connection,
    key: &str,
) -> Result<Vec<StageProgressView>, StorageError> {
    let row:Option<(u64,String,Option<String>)>=connection.query_row(
        "SELECT p.generation,p.state,CASE WHEN length(m.progress_json)<=32768 THEN m.progress_json ELSE NULL END FROM processing_jobs p LEFT JOIN processing_job_metadata m ON m.request_id=p.request_id WHERE p.request_id=?1",
        [key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
    ).optional().map_err(io)?;
    match row {
        Some((generation, state, json)) => Ok(project(
            json.as_deref(),
            generation,
            serde_json::from_value(serde_json::Value::String(state)).map_err(corrupt)?,
        )),
        None => Ok(Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use linewise_core::course_batches::{CourseBatchStage, ProgressBasis, ProgressUnit};
    use std::{sync::mpsc, thread, time::Duration};

    fn stores() -> SqliteStores {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(
            "CREATE TABLE processing_jobs(request_id TEXT PRIMARY KEY,generation INTEGER,owner_id TEXT,owner_term INTEGER,state TEXT,cancel_requested INTEGER);
             CREATE TABLE processing_job_metadata(request_id TEXT PRIMARY KEY,progress_json TEXT);
             INSERT INTO processing_jobs VALUES('job',1,'owner',1,'active',0);",
        ).unwrap();
        SqliteStores {
            connection: Mutex::new(connection),
            input_root: std::env::temp_dir(),
        }
    }
    fn owner() -> WorkerLease {
        WorkerLease {
            owner_id: "owner".into(),
            term: 1,
        }
    }
    fn measurement(status: StageActivity) -> MeasuredStageProgress {
        MeasuredStageProgress {
            stage: CourseBatchStage::Media,
            status,
            basis: ProgressBasis::ReceivedInput,
            unit: ProgressUnit::Items,
            completed: u64::from(status == StageActivity::Completed),
            total: Some(1),
            batch: None,
        }
    }
    fn terminal_survives_contention(status: StageActivity) {
        let stores = stores();
        record(
            &stores,
            &owner(),
            "job",
            1,
            &measurement(StageActivity::Running),
        )
        .unwrap();
        let held = stores.connection.lock().unwrap();
        thread::scope(|scope| {
            let (started_tx, started_rx) = mpsc::channel();
            let (done_tx, done_rx) = mpsc::channel();
            let stores = &stores;
            let writer = scope.spawn(move || {
                started_tx.send(()).unwrap();
                done_tx
                    .send(record(stores, &owner(), "job", 1, &measurement(status)))
                    .unwrap();
            });
            started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            // A channel deadline observes the lock protocol, not an audio timing
            // target. The old try_lock implementation returns Busy here.
            assert!(matches!(
                done_rx.recv_timeout(Duration::from_millis(100)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ));
            drop(held);
            done_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .unwrap();
            writer.join().unwrap();
        });
        let rows = get(&stores.connection.lock().unwrap(), "job").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].measurement, measurement(status));
    }
    #[test]
    fn completed_waits_for_short_connection_contention_and_is_persisted() {
        terminal_survives_contention(StageActivity::Completed);
    }
    #[test]
    fn failed_waits_for_short_connection_contention_and_is_persisted() {
        terminal_survives_contention(StageActivity::Failed);
    }
    #[test]
    fn stopped_waits_for_short_connection_contention_and_is_persisted() {
        terminal_survives_contention(StageActivity::Stopped);
    }
    #[test]
    fn frequent_observations_return_busy_without_waiting_for_held_connection() {
        let stores = stores();
        let _held = stores.connection.lock().unwrap();
        for status in [
            StageActivity::Running,
            StageActivity::WaitingForProvider,
            StageActivity::Waiting,
        ] {
            assert!(
                matches!(record(&stores, &owner(), "job", 1, &measurement(status)), Err(StorageError::Io(message)) if message == "progress storage is busy")
            );
        }
    }
    #[test]
    fn running_committed_milestone_waits_short_lock_and_is_not_dropped() {
        let stores = stores();
        let held = stores.connection.lock().unwrap();
        let mut milestone = measurement(StageActivity::Running);
        milestone.stage = CourseBatchStage::Text;
        milestone.completed = 20;
        milestone.total = Some(100);
        thread::scope(|scope| {
            let (started_tx, started_rx) = mpsc::channel();
            let (done_tx, done_rx) = mpsc::channel();
            let stores = &stores;
            let milestone = &milestone;
            let writer = scope.spawn(move || {
                started_tx.send(()).unwrap();
                done_tx
                    .send(record_committed(stores, &owner(), "job", 1, milestone))
                    .unwrap();
            });
            started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(matches!(
                done_rx.recv_timeout(Duration::from_millis(100)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ));
            drop(held);
            done_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .unwrap();
            writer.join().unwrap();
        });
        let rows = get(&stores.connection.lock().unwrap(), "job").unwrap();
        assert_eq!(rows[0].measurement, milestone);
        assert_eq!(rows[0].percent, Some(20));
        assert_eq!(rows[0].measurement.status, StageActivity::Running);
    }
    #[test]
    fn stale_ticks_cannot_regress_committed_asr_or_text_counts_totals_or_completion() {
        for stage in [CourseBatchStage::Asr, CourseBatchStage::Text] {
            let stores = stores();
            let mut committed = measurement(StageActivity::Running);
            committed.stage = stage;
            committed.completed = 20;
            committed.total = Some(100);
            committed.batch =
                Some(linewise_core::course_batches::BatchPosition { index: 2, total: 8 });
            record_committed(&stores, &owner(), "job", 1, &committed).unwrap();
            for variant in 0..4 {
                let mut stale = committed.clone();
                match variant {
                    0 => stale.completed = 10,
                    1 => stale.total = Some(50),
                    2 => stale.total = None,
                    _ => stale.batch.as_mut().unwrap().index = 1,
                }
                record(&stores, &owner(), "job", 1, &stale).unwrap();
                assert_eq!(
                    get(&stores.connection.lock().unwrap(), "job").unwrap()[0].measurement,
                    committed
                );
            }
            committed.status = StageActivity::Completed;
            committed.completed = 100;
            record_committed(&stores, &owner(), "job", 1, &committed).unwrap();
            let mut late = committed.clone();
            late.status = StageActivity::Running;
            record(&stores, &owner(), "job", 1, &late).unwrap();
            assert_eq!(
                get(&stores.connection.lock().unwrap(), "job").unwrap()[0].measurement,
                committed
            );
        }
    }
    #[test]
    fn committed_milestone_retains_generation_and_cancellation_fences() {
        let stores = stores();
        let p = measurement(StageActivity::Running);
        assert!(matches!(
            record_committed(&stores, &owner(), "job", 2, &p),
            Err(StorageError::Conflict(_))
        ));
        stores
            .connection
            .lock()
            .unwrap()
            .execute("UPDATE processing_jobs SET cancel_requested=1", [])
            .unwrap();
        assert!(matches!(
            record_committed(&stores, &owner(), "job", 1, &p),
            Err(StorageError::Conflict(_))
        ));
        assert!(get(&stores.connection.lock().unwrap(), "job")
            .unwrap()
            .is_empty());
    }
}
