//! Durable display observations, separate from immutable jobs and checkpoints.
use super::*;
use linewise_core::{
    course_batches::{MeasuredStageProgress, StageProgressView},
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
    // Upload callbacks must never wait for another App operation to release
    // this connection. A missed display observation is diagnostic, not a job
    // failure; the sink records the separate persistence-failure count.
    let mut connection = stores
        .connection
        .try_lock()
        .map_err(|_| StorageError::Io("progress storage is busy".into()))?;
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
