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
}

fn stored(json: Option<&str>, generation: u64) -> StoredProgress {
    json.filter(|s| s.len() <= 32 * 1024)
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .and_then(|v| {
            Some(StoredProgress {
                generation: v["generation"].as_u64()?,
                stages: serde_json::from_value(v["stages"].clone()).ok()?,
            })
        })
        .filter(|p| p.generation == generation && p.stages.len() <= 9)
        .unwrap_or(StoredProgress {
            generation,
            stages: Vec::new(),
        })
}
pub(super) fn project(
    json: Option<&str>,
    generation: u64,
    state: TaskLifecycle,
) -> Vec<StageProgressView> {
    stored(json, generation)
        .stages
        .iter()
        .map(|p| p.view_for_task(state))
        .collect()
}
pub(super) fn record(
    stores: &SqliteStores,
    worker: &WorkerLease,
    key: &str,
    generation: u64,
    measurement: &MeasuredStageProgress,
) -> Result<(), StorageError> {
    // Frequent observations may be dropped rather than stall audio upload.
    // Terminal observations follow completed business transactions and must
    // survive short connection contention; failures remain diagnostic only.
    let mut connection = if matches!(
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
        *existing = measurement.clone();
    } else {
        next.stages.push(measurement.clone());
    }
    let encoded = serde_json::to_string(
        &serde_json::json!({"generation":next.generation,"stages":next.stages}),
    )
    .map_err(corrupt)?;
    tx.execute("INSERT INTO processing_job_metadata(request_id,progress_json) VALUES(?1,?2) ON CONFLICT(request_id) DO UPDATE SET progress_json=excluded.progress_json",params![key,encoded]).map_err(io)?;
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
}
