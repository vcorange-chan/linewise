//! SQLite queue CAS. The caller retains an OS-exclusive worker lock; SQLite
//! never interprets a clock/lease expiry as permission to steal a live worker.
use super::*;
use linewise_core::{
    ports::ProcessingQueueRepo,
    processing_queue::{
        course_completion_notice, queue_allowed_actions, stage_rank, transition,
        ExclusiveWorkerProof, FailureKind, JobFailure, NewProcessingJob, ProcessingJob,
        ProcessingJobActions, ProcessingJobSummary, QueueActionFacts, QueueOverview, QueueSnapshot,
        QueueTransition, WorkerLease,
    },
    Stage, TaskLifecycle,
};
use rusqlite::TransactionBehavior;

fn conflict(message: &str) -> StorageError {
    StorageError::Conflict(message.into())
}
fn state_string(value: TaskLifecycle) -> Result<String, StorageError> {
    serde_json::to_value(value)
        .map_err(corrupt)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| corrupt("queue lifecycle must be string"))
}
fn stage_string(value: Stage) -> Result<String, StorageError> {
    serde_json::to_value(value)
        .map_err(corrupt)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| corrupt("queue stage must be string"))
}
struct Stored {
    key: String,
    command: Vec<u8>,
    seq: u64,
    state: String,
    stage: Option<String>,
    revision: u64,
    generation: u64,
    owner: Option<String>,
    term: Option<u64>,
    cancelled: bool,
    result: Option<Vec<u8>>,
    failure: Option<Vec<u8>>,
}
const COLUMNS: &str = "command,enqueue_seq,state,stage,revision,generation,owner_id,owner_term,cancel_requested,result,failure,request_id";
// Both public projections use the same metadata facts; none selects command,
// result bytes or native raw. CTEs calculate the global frontier/slot once.
const ACTION_CTES: &str = "WITH frontier AS (SELECT MIN(enqueue_seq) AS seq FROM processing_jobs WHERE state NOT IN ('completed','cancelled')),
 native_busy AS (SELECT EXISTS(SELECT 1 FROM native_stages WHERE state!='stopped') AS busy)";
const ACTION_FACTS: &str = "p.enqueue_seq=(SELECT seq FROM frontier), (SELECT busy FROM native_busy),
 EXISTS(SELECT 1 FROM native_stages n WHERE n.request_id=p.request_id AND n.state!='stopped'),
 EXISTS(SELECT 1 FROM processing_commands c WHERE c.request_id=p.request_id AND c.result IS NOT NULL)";
// Only linked-course warning counts cross the status boundary. Source,
// command/result bytes, transcript and translated text are never selected.
// Malformed content stays a strict error when opened, not a queue-list failure.
const COURSE_NOTICE_PREDICATE: &str = "(
 CASE WHEN json_valid(s.json) THEN json_extract(s.json,'$.fidelity')='degraded' ELSE 0 END
 OR CASE WHEN json_valid(a.json) THEN length(trim(COALESCE(json_extract(a.json,'$.fallback_reason'),'')))>0 ELSE 0 END
)";
fn projected_actions(
    row: &rusqlite::Row<'_>,
    offset: usize,
    state: TaskLifecycle,
    cancel_requested: bool,
) -> Result<Vec<linewise_core::processing_queue::ProcessingAction>, StorageError> {
    Ok(queue_allowed_actions(QueueActionFacts {
        state,
        cancel_requested,
        is_fifo_head: row
            .get::<_, Option<bool>>(offset)
            .map_err(io)?
            .unwrap_or(false),
        native_busy: row.get(offset + 1).map_err(io)?,
        own_native_busy: row.get(offset + 2).map_err(io)?,
        business_completed: row.get(offset + 3).map_err(io)?,
    }))
}
fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Stored> {
    Ok(Stored {
        key: r.get(11)?,
        command: r.get(0)?,
        seq: r.get(1)?,
        state: r.get(2)?,
        stage: r.get(3)?,
        revision: r.get(4)?,
        generation: r.get(5)?,
        owner: r.get(6)?,
        term: r.get(7)?,
        cancelled: r.get(8)?,
        result: r.get(9)?,
        failure: r.get(10)?,
    })
}
fn decode(value: Stored) -> Result<ProcessingJob, StorageError> {
    let command: NewProcessingJob = serde_json::from_slice(&value.command).map_err(corrupt)?;
    command.validate().map_err(corrupt)?;
    if command.request_id != value.key || value.seq == 0 {
        return Err(corrupt("queue row command identity changed"));
    }
    let state: TaskLifecycle =
        serde_json::from_value(serde_json::Value::String(value.state)).map_err(corrupt)?;
    let worker = match (value.owner, value.term) {
        (Some(owner_id), Some(term)) if !owner_id.is_empty() && term > 0 => {
            Some(WorkerLease { owner_id, term })
        }
        (None, None) => None,
        _ => return Err(corrupt("queue worker identity corrupt")),
    };
    let failure: Option<JobFailure> = value
        .failure
        .map(|b| serde_json::from_slice(&b).map_err(corrupt))
        .transpose()?;
    if failure.as_ref().is_some_and(|f| !f.validate())
        || (state == TaskLifecycle::Completed) != value.result.is_some()
        || (matches!(
            state,
            TaskLifecycle::Active | TaskLifecycle::Restoring | TaskLifecycle::Cancelling
        ) && worker.is_none())
    {
        return Err(corrupt("queue state invariant violated"));
    }
    Ok(ProcessingJob {
        command,
        enqueue_seq: value.seq,
        state,
        stage: value
            .stage
            .map(|s| serde_json::from_value(serde_json::Value::String(s)).map_err(corrupt))
            .transpose()?,
        revision: value.revision,
        generation: value.generation,
        worker,
        cancel_requested: value.cancelled,
        result: value.result,
        failure,
    })
}
pub(super) fn read(
    connection: &Connection,
    key: &str,
) -> Result<Option<ProcessingJob>, StorageError> {
    connection
        .query_row(
            &format!("SELECT {COLUMNS} FROM processing_jobs WHERE request_id=?1"),
            [key],
            row,
        )
        .optional()
        .map_err(io)?
        .map(decode)
        .transpose()
}
fn jobs(connection: &Connection) -> Result<Vec<ProcessingJob>, StorageError> {
    let mut statement = connection
        .prepare(&format!(
            "SELECT {COLUMNS} FROM processing_jobs ORDER BY enqueue_seq"
        ))
        .map_err(io)?;
    let values = statement
        .query_map([], row)
        .map_err(io)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(io)?;
    values.into_iter().map(decode).collect()
}
fn first_unfinished(connection: &Connection) -> Result<Option<ProcessingJob>, StorageError> {
    connection.query_row(&format!("SELECT {COLUMNS} FROM processing_jobs WHERE state NOT IN ('completed','cancelled') ORDER BY enqueue_seq LIMIT 1"),[],row)
        .optional().map_err(io)?.map(decode).transpose()
}
pub(super) fn assert_worker(
    tx: &Transaction<'_>,
    worker: &WorkerLease,
) -> Result<(), StorageError> {
    let current: Option<(String, u64)> = tx
        .query_row(
            "SELECT owner_id,term FROM processing_worker WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(io)?;
    if current != Some((worker.owner_id.clone(), worker.term)) {
        return Err(conflict("worker term changed"));
    }
    Ok(())
}
/// Existing business facts, never values returned by a worker callback. NULL
/// context is a proven legacy completion and stays NULL; admission cannot adopt
/// that historical dispatch as belonging to today's configured service.
fn business_result(
    tx: &Transaction<'_>,
    job: &ProcessingJob,
) -> Result<Option<Vec<u8>>, StorageError> {
    let proven: Option<(Option<String>, Option<Vec<u8>>)> = tx
        .query_row(
            "SELECT context_hash,result FROM processing_commands WHERE request_id=?1",
            [&job.command.request_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(io)?;
    match proven {
        Some((context, bytes)) => {
            if context
                .is_some_and(|hash| hash != content_hash(job.command.service_identity.as_bytes()))
            {
                return Err(conflict(
                    "business completion has a different service identity",
                ));
            }
            Ok(bytes)
        }
        None => Ok(None),
    }
}
fn save(
    tx: &Transaction<'_>,
    old: &ProcessingJob,
    next: &mut ProcessingJob,
) -> Result<(), StorageError> {
    next.revision = old
        .revision
        .checked_add(1)
        .filter(|v| *v <= i64::MAX as u64)
        .ok_or_else(|| corrupt("queue revision exhausted"))?;
    let state = state_string(next.state)?;
    let stage = next.stage.map(stage_string).transpose()?;
    let failure = next
        .failure
        .as_ref()
        .map(serde_json::to_vec)
        .transpose()
        .map_err(corrupt)?;
    let changed = tx.execute("UPDATE processing_jobs SET state=?1,stage=?2,revision=?3,generation=?4,owner_id=?5,owner_term=?6,cancel_requested=?7,result=?8,failure=?9 WHERE request_id=?10 AND revision=?11 AND generation=?12",
        params![state,stage,next.revision,next.generation,next.worker.as_ref().map(|w| &w.owner_id),next.worker.as_ref().map(|w|w.term),next.cancel_requested,next.result,failure,next.command.request_id,old.revision,old.generation]).map_err(io)?;
    if changed != 1 {
        return Err(conflict("queue compare-and-swap failed"));
    }
    if let Some(bytes) = &next.result {
        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) {
            if let Some(id) = value.get("material_id").and_then(|v| v.as_str()) {
                super::display_metadata::link(tx, &next.command.request_id, id)?;
            }
        }
    }
    Ok(())
}
pub(super) fn claim(
    tx: &Transaction<'_>,
    old: &ProcessingJob,
    worker: &WorkerLease,
    event: QueueTransition,
) -> Result<ProcessingJob, StorageError> {
    let first = first_unfinished(tx)?;
    if first.as_ref().map(|j| &j.command.request_id) != Some(&old.command.request_id) {
        return Err(conflict("an earlier unfinished command blocks this job"));
    }
    let mut next = old.clone();
    next.state = transition(old.state, event).map_err(conflict)?;
    if next.cancel_requested {
        next.state = TaskLifecycle::Cancelling;
    }
    next.generation = old
        .generation
        .checked_add(1)
        .filter(|v| *v <= i64::MAX as u64)
        .ok_or_else(|| corrupt("queue generation exhausted"))?;
    next.worker = Some(worker.clone());
    next.failure = None;
    // A new generation reports phases it actually executes. Retaining the old
    // furthest phase would prevent replaying an earlier saved stage on resume.
    next.stage = None;
    save(tx, old, &mut next)?;
    Ok(next)
}
impl SqliteStores {
    fn enqueue_with_display(
        &self,
        command: &NewProcessingJob,
        capacity: Option<u64>,
        display_name: Option<&str>,
        material_id: Option<&str>,
        allocate_default: bool,
    ) -> Result<ProcessingJob, StorageError> {
        command.validate().map_err(corrupt)?;
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        super::job_purge::assert_not_deleted(&tx, &command.request_id)?;
        if let Some(old) = read(&tx, &command.request_id)? {
            if old.command != *command {
                return Err(conflict(
                    "UUID reused for a different queue command or service",
                ));
            }
            tx.commit().map_err(io)?;
            return Ok(old);
        }
        let display_name = if let Some(name) = display_name {
            if allocate_default {
                let mut query=tx.prepare("SELECT COALESCE(m.display_name,c.display_name,'课程'||p.enqueue_seq) FROM processing_jobs p LEFT JOIN processing_job_metadata m ON m.request_id=p.request_id LEFT JOIN course_metadata c ON c.material_id=m.material_id WHERE COALESCE(m.hidden,0)=0").map_err(io)?;
                let occupied = query
                    .query_map([], |row| row.get::<_, String>(0))
                    .map_err(io)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(io)?;
                Some(
                    linewise_core::processing_queue::unique_default_display_name(name, &occupied)
                        .map_err(corrupt)?,
                )
            } else {
                Some(
                    linewise_core::processing_queue::normalize_display_name(name)
                        .map_err(corrupt)?,
                )
            }
        } else {
            None
        };
        let depth: u64 = tx
            .query_row(
                "SELECT COUNT(*) FROM processing_jobs WHERE state='queued'",
                [],
                |r| r.get(0),
            )
            .map_err(io)?;
        if capacity.is_some_and(|limit| depth >= limit) {
            return Err(conflict("LW-CORE-TASK-BUSY: processing queue full"));
        }
        // A queue row cannot invent file acceptance or adopt an unrelated UUID.
        if let Some(envelope) = &command.file_envelope {
            let binding:Option<(String,Option<Vec<u8>>,Option<String>)>=tx.query_row("SELECT envelope_hash,manifest,manifest_hash FROM file_commands WHERE request_id=?1",[&command.request_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(io)?;
            let Some((accepted, Some(bytes), Some(hash))) = binding else {
                return Err(conflict("queue file inputs have not been sealed"));
            };
            let manifest: linewise_core::file_command::FileInputManifest =
                serde_json::from_slice(&bytes).map_err(corrupt)?;
            if accepted != *envelope
                || content_hash(&bytes) != hash
                || !manifest.valid_extension_of(None)
                || !manifest.sealed
                || !manifest.inputs.values().any(Option::is_some)
            {
                return Err(conflict("queue file input proof does not match"));
            }
        } else {
            let accepted: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM file_commands WHERE request_id=?1)",
                    [&command.request_id],
                    |r| r.get(0),
                )
                .map_err(io)?;
            if accepted {
                return Err(conflict(
                    "queue command requires its accepted file envelope",
                ));
            }
        }
        let context: Option<Option<String>> = tx
            .query_row(
                "SELECT context_hash FROM processing_commands WHERE request_id=?1",
                [&command.request_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        if context
            .flatten()
            .is_some_and(|hash| hash != content_hash(command.service_identity.as_bytes()))
        {
            return Err(conflict(
                "processing UUID retains its original service identity",
            ));
        }
        tx.execute(
            "INSERT INTO processing_jobs(request_id,command,state,operation,created_at_ms,requires_native_runtime) VALUES(?1,?2,'queued',?3,?4,?5)",
            params![
                command.request_id,
                serde_json::to_vec(command).map_err(corrupt)?,
                serde_json::to_value(command.operation).map_err(corrupt)?.as_str().ok_or_else(|| corrupt("queue operation must be a string"))?,
                command.created_at_ms,
                command.requires_native_runtime()
            ],
        )
        .map_err(io)?;
        tx.execute(
            "INSERT INTO processing_job_metadata(request_id,display_name) VALUES(?1,?2)",
            params![command.request_id, display_name],
        )
        .map_err(io)?;
        if let Some(id) = material_id {
            super::display_metadata::link(&tx, &command.request_id, id)?;
        }
        let next =
            read(&tx, &command.request_id)?.ok_or_else(|| corrupt("inserted queue job missing"))?;
        tx.commit().map_err(io)?;
        Ok(next)
    }
    fn mutate_job<F>(
        &self,
        worker: &WorkerLease,
        key: &str,
        generation: u64,
        revision: u64,
        mutation: F,
    ) -> Result<ProcessingJob, StorageError>
    where
        F: FnOnce(&Transaction<'_>, &ProcessingJob) -> Result<ProcessingJob, StorageError>,
    {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        assert_worker(&tx, worker)?;
        let old = read(&tx, key)?.ok_or_else(|| conflict("queue job missing"))?;
        if old.worker.as_ref() != Some(worker) || old.generation != generation {
            return Err(conflict("queue execution generation changed"));
        }
        let next = mutation(&tx, &old)?;
        if next == old {
            tx.commit().map_err(io)?;
            return Ok(old);
        }
        if old.revision != revision {
            return Err(conflict("queue revision changed"));
        }
        let mut next = next;
        save(&tx, &old, &mut next)?;
        tx.commit().map_err(io)?;
        Ok(next)
    }
}
impl ProcessingQueueRepo for SqliteStores {
    fn bind_text_failure_batch(
        &self,
        worker: &WorkerLease,
        key: &str,
        generation: u64,
        batch_index: u64,
    ) -> Result<(), StorageError> {
        super::text_failure_resolution::bind_batch(self, worker, key, generation, batch_index)
    }
    fn text_failure_batch(&self, key: &str, generation: u64) -> Result<Option<u64>, StorageError> {
        super::text_failure_resolution::batch(self, key, generation)
    }
    fn resolve_text_failure(
        &self,
        worker: &WorkerLease,
        request: &linewise_core::text_failure_resolution::TextFailureResolutionRequest,
        original_text_identity: &str,
        current_text_identity: &str,
    ) -> Result<linewise_core::text_failure_resolution::TextFailureResolution, StorageError> {
        super::text_failure_resolution::resolve(
            self,
            worker,
            request,
            original_text_identity,
            current_text_identity,
        )
    }
    fn resolve_text_failure_with_cue_recipe(
        &self,
        worker: &WorkerLease,
        request: &linewise_core::text_failure_resolution::TextFailureResolutionRequest,
        original_text_identity: &str,
        current_text_identity: &str,
        cue_grouping_version: u32,
    ) -> Result<linewise_core::text_failure_resolution::TextFailureResolution, StorageError> {
        super::text_failure_resolution::resolve_with_cue_recipe(
            self,
            worker,
            request,
            original_text_identity,
            current_text_identity,
            cue_grouping_version,
        )
    }
    fn text_failure_resolutions(
        &self,
        key: &str,
    ) -> Result<
        Vec<linewise_core::text_failure_resolution::TextFailureResolutionRecord>,
        StorageError,
    > {
        super::text_failure_resolution::records(self, key)
    }
    fn worker_lock_path(&self) -> Result<PathBuf, StorageError> {
        let connection = self.lock()?;
        let mut path = match connection
            .path()
            .filter(|path| !path.is_empty() && *path != ":memory:")
        {
            Some(path) => {
                std::fs::canonicalize(path).map_err(|e| StorageError::Io(e.to_string()))?
            }
            // In-memory stores are not shared across processes. Each instance
            // already has a unique durable-file namespace for its test worker.
            None => self.input_root.clone(),
        };
        let mut name = path
            .file_name()
            .ok_or_else(|| corrupt("database filename required"))?
            .to_os_string();
        name.push(".processing-worker.lock");
        path.set_file_name(name);
        Ok(path)
    }
    fn enqueue(
        &self,
        command: &NewProcessingJob,
        capacity: Option<u64>,
    ) -> Result<ProcessingJob, StorageError> {
        self.enqueue_named(command, capacity, None, None)
    }
    fn enqueue_named(
        &self,
        command: &NewProcessingJob,
        capacity: Option<u64>,
        display_name: Option<&str>,
        material_id: Option<&str>,
    ) -> Result<ProcessingJob, StorageError> {
        self.enqueue_with_display(command, capacity, display_name, material_id, false)
    }
    fn enqueue_default_named(
        &self,
        command: &NewProcessingJob,
        capacity: Option<u64>,
        default_display_name: &str,
        material_id: Option<&str>,
    ) -> Result<ProcessingJob, StorageError> {
        self.enqueue_with_display(
            command,
            capacity,
            Some(default_display_name),
            material_id,
            true,
        )
    }
    fn get(&self, key: &str) -> Result<Option<ProcessingJob>, StorageError> {
        let connection = self.lock()?;
        read(&connection, key)
    }
    fn front(&self) -> Result<Option<ProcessingJob>, StorageError> {
        let connection = self.lock()?;
        first_unfinished(&connection)
    }
    fn completion_notice(
        &self,
        key: &str,
    ) -> Result<Option<linewise_core::processing_queue::CourseCompletionNotice>, StorageError> {
        let connection = self.lock()?;
        let affected: Option<u64> = connection.query_row(
            &format!("SELECT CASE WHEN p.state='completed' THEN (
                SELECT count(*) FROM sentences s LEFT JOIN sentence_analysis a ON a.sentence_id=s.sentence_id
                WHERE s.material_id=m.material_id AND {COURSE_NOTICE_PREDICATE}
            ) ELSE 0 END FROM processing_jobs p LEFT JOIN processing_job_metadata m ON m.request_id=p.request_id WHERE p.request_id=?1"),
            [key], |row| row.get(0),
        ).optional().map_err(io)?;
        Ok(affected.and_then(|count| course_completion_notice(TaskLifecycle::Completed, count)))
    }
    fn record_stage_progress(
        &self,
        worker: &WorkerLease,
        key: &str,
        generation: u64,
        measurement: &linewise_core::course_batches::MeasuredStageProgress,
    ) -> Result<(), StorageError> {
        super::stage_progress::record(self, worker, key, generation, measurement)
    }
    fn record_committed_stage_progress(
        &self,
        worker: &WorkerLease,
        key: &str,
        generation: u64,
        measurement: &linewise_core::course_batches::MeasuredStageProgress,
    ) -> Result<(), StorageError> {
        super::stage_progress::record_committed(self, worker, key, generation, measurement)
    }
    fn record_text_stream(
        &self, worker: &WorkerLease, key: &str, generation: u64,
        update: &linewise_core::text_stream::TextStreamUpdate,
    ) -> Result<(), StorageError> {
        super::stage_progress::record_stream(self, worker, key, generation, update)
    }
    fn stage_progress(
        &self,
        key: &str,
    ) -> Result<Vec<linewise_core::course_batches::StageProgressView>, StorageError> {
        super::stage_progress::get(&*self.lock()?, key)
    }
    fn overview(&self) -> Result<QueueOverview, StorageError> {
        let connection = self.lock()?;
        // Do not SELECT command/result or invoke the full job decoder here.
        let mut statement = connection.prepare(&format!("{ACTION_CTES}, course_notices AS (
 SELECT s.material_id,count(*) AS affected FROM sentences s LEFT JOIN sentence_analysis a ON a.sentence_id=s.sentence_id
 WHERE s.material_id IN (SELECT m.material_id FROM processing_job_metadata m JOIN processing_jobs p ON p.request_id=m.request_id WHERE p.state='completed' AND m.hidden=0)
 AND {COURSE_NOTICE_PREDICATE} GROUP BY s.material_id
 ) SELECT p.request_id,p.operation,p.enqueue_seq,p.state,p.stage,p.revision,p.generation,p.cancel_requested,p.created_at_ms,p.failure,p.requires_native_runtime,{ACTION_FACTS},COALESCE(m.display_name,c.display_name,'课程'||p.enqueue_seq),CASE WHEN p.state='completed' THEN COALESCE(n.affected,0) ELSE 0 END,CASE WHEN length(m.progress_json)<=32768 THEN m.progress_json ELSE NULL END,m.material_id FROM processing_jobs p LEFT JOIN processing_job_metadata m ON m.request_id=p.request_id LEFT JOIN course_metadata c ON c.material_id=m.material_id LEFT JOIN course_notices n ON n.material_id=m.material_id WHERE COALESCE(m.hidden,0)=0 ORDER BY p.enqueue_seq")).map_err(io)?;
        let mut rows = statement.query([]).map_err(io)?;
        let mut summaries = Vec::new();
        let mut queue_depth = 0;
        while let Some(row) = rows.next().map_err(io)? {
            let operation: String = row.get(1).map_err(io)?;
            let state: String = row.get(3).map_err(io)?;
            let stage: Option<String> = row.get(4).map_err(io)?;
            let failure: Option<Vec<u8>> = row.get(9).map_err(io)?;
            let state: TaskLifecycle =
                serde_json::from_value(serde_json::Value::String(state)).map_err(corrupt)?;
            let failure: Option<JobFailure> = failure
                .map(|b| serde_json::from_slice(&b).map_err(corrupt))
                .transpose()?;
            if failure.as_ref().is_some_and(|f| !f.validate()) {
                return Err(corrupt("invalid queue failure summary"));
            }
            if state == TaskLifecycle::Queued {
                queue_depth += 1;
            }
            let stage_progress = super::stage_progress::project(
                row.get::<_, Option<String>>(17).map_err(io)?.as_deref(),
                row.get(6).map_err(io)?,
                state,
            );
            let historical_stage = stage
                .map(|s| serde_json::from_value(serde_json::Value::String(s)).map_err(corrupt))
                .transpose()?;
            let stage = linewise_core::processing_queue::current_processing_stage(
                historical_stage,
                state,
                &stage_progress,
            );
            summaries.push(ProcessingJobSummary {
                material_id: row.get(18).map_err(io)?,
                stage_progress,
                completion_notice: course_completion_notice(state, row.get(16).map_err(io)?),
                display_name: row.get(15).map_err(io)?,
                requires_native_runtime: row.get(10).map_err(io)?,
                request_id: row.get(0).map_err(io)?,
                operation: serde_json::from_value(serde_json::Value::String(operation))
                    .map_err(corrupt)?,
                enqueue_seq: row.get(2).map_err(io)?,
                state,
                stage,
                revision: row.get(5).map_err(io)?,
                generation: row.get(6).map_err(io)?,
                cancel_requested: row.get(7).map_err(io)?,
                created_at_ms: row.get(8).map_err(io)?,
                failure,
                allowed_actions: projected_actions(row, 11, state, row.get(7).map_err(io)?)?,
            });
        }
        Ok(QueueOverview {
            jobs: summaries,
            queue_depth,
        })
    }
    fn actions(&self, key: &str) -> Result<Option<ProcessingJobActions>, StorageError> {
        let connection = self.lock()?;
        let mut statement = connection.prepare(&format!("{ACTION_CTES} SELECT p.request_id,p.revision,p.state,p.cancel_requested,{ACTION_FACTS} FROM processing_jobs p WHERE p.request_id=?1")).map_err(io)?;
        let mut rows = statement.query([key]).map_err(io)?;
        let Some(row) = rows.next().map_err(io)? else {
            return Ok(None);
        };
        let state: String = row.get(2).map_err(io)?;
        let state = serde_json::from_value(serde_json::Value::String(state)).map_err(corrupt)?;
        Ok(Some(ProcessingJobActions {
            request_id: row.get(0).map_err(io)?,
            revision: row.get(1).map_err(io)?,
            allowed_actions: projected_actions(row, 4, state, row.get(3).map_err(io)?)?,
        }))
    }
    fn display(
        &self,
        key: &str,
    ) -> Result<Option<linewise_core::processing_queue::JobDisplay>, StorageError> {
        super::display_metadata::display(&*self.lock()?, key)
    }
    fn rename(
        &self,
        key: &str,
        display_name: &str,
    ) -> Result<linewise_core::processing_queue::JobDisplay, StorageError> {
        let name = linewise_core::processing_queue::normalize_display_name(display_name)
            .map_err(corrupt)?;
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM processing_jobs WHERE request_id=?1)",
                [key],
                |r| r.get(0),
            )
            .map_err(io)?;
        if !exists {
            return Err(conflict("metadata.job_not_found"));
        }
        tx.execute("INSERT INTO processing_job_metadata(request_id,display_name,renamed) VALUES(?1,?2,1) ON CONFLICT(request_id) DO UPDATE SET display_name=excluded.display_name,renamed=1",params![key,name]).map_err(io)?;
        let material_id: Option<String> = tx
            .query_row(
                "SELECT material_id FROM processing_job_metadata WHERE request_id=?1",
                [key],
                |r| r.get(0),
            )
            .map_err(io)?;
        if let Some(id) = material_id {
            super::display_metadata::rename_course(&tx, &id, &name)?;
        }
        let display = super::display_metadata::display(&tx, key)?
            .ok_or_else(|| corrupt("metadata.job_not_found"))?;
        tx.commit().map_err(io)?;
        Ok(display)
    }
    fn is_deleted(&self, key: &str) -> Result<bool, StorageError> {
        super::job_purge::is_deleted(&*self.lock()?, key)
    }
    fn purge(
        &self,
        key: &str,
        expected_revision: u64,
    ) -> Result<linewise_core::processing_queue::JobPurgePlan, StorageError> {
        super::job_purge::purge(self, key, expected_revision)
    }
    fn pending_purge_cleanup(
        &self,
    ) -> Result<Vec<linewise_core::processing_queue::JobPurgePlan>, StorageError> {
        super::job_purge::pending(&*self.lock()?)
    }
    fn finish_purge_cleanup(
        &self,
        key: &str,
        settled_paths: &[String],
    ) -> Result<(), StorageError> {
        super::job_purge::finish(&mut *self.lock()?, key, settled_paths)
    }
    fn cleanup_protected_paths(&self) -> Result<Vec<String>, StorageError> {
        super::job_purge::protected_paths(&*self.lock()?)
    }
    fn hide(&self, key: &str, revision: u64) -> Result<(), StorageError> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        let (state, current_revision): (String, u64) = tx
            .query_row(
                "SELECT state,revision FROM processing_jobs WHERE request_id=?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(io)?
            .ok_or_else(|| conflict("metadata.job_not_found"))?;
        let state: TaskLifecycle =
            serde_json::from_value(serde_json::Value::String(state)).map_err(corrupt)?;
        let busy: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM native_stages WHERE request_id=?1 AND state!='stopped')",[key],|r|r.get(0)).map_err(io)?;
        if !state.is_terminal() || busy {
            return Err(conflict("metadata.job_not_stopped"));
        }
        let hidden = super::display_metadata::display(&tx, key)?.is_some_and(|d| d.hidden);
        if !hidden && current_revision != revision {
            return Err(conflict("queue revision changed"));
        }
        tx.execute("INSERT INTO processing_job_metadata(request_id,hidden) VALUES(?1,1) ON CONFLICT(request_id) DO UPDATE SET hidden=1",[key]).map_err(io)?;
        tx.commit().map_err(io)?;
        Ok(())
    }
    fn snapshot(&self) -> Result<QueueSnapshot, StorageError> {
        let connection = self.lock()?;
        let jobs = jobs(&connection)?;
        let queue_depth = jobs
            .iter()
            .filter(|j| j.state == TaskLifecycle::Queued)
            .count() as u64;
        Ok(QueueSnapshot { jobs, queue_depth })
    }
    fn start_worker(&self, proof: &ExclusiveWorkerProof) -> Result<WorkerLease, StorageError> {
        let owner = proof.owner_id();
        if owner.is_empty() || owner.len() > 256 || owner.chars().any(char::is_control) {
            return Err(corrupt("invalid worker owner"));
        }
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        let old: Option<u64> = tx
            .query_row(
                "SELECT term FROM processing_worker WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        let term = old
            .unwrap_or(0)
            .checked_add(1)
            .filter(|v| *v <= i64::MAX as u64)
            .ok_or_else(|| corrupt("worker term exhausted"))?;
        tx.execute("INSERT INTO processing_worker(singleton,owner_id,term) VALUES(1,?1,?2) ON CONFLICT(singleton) DO UPDATE SET owner_id=excluded.owner_id,term=excluded.term",params![owner,term]).map_err(io)?;
        tx.commit().map_err(io)?;
        Ok(WorkerLease {
            owner_id: owner.into(),
            term,
        })
    }
    fn recover(&self, worker: &WorkerLease) -> Result<Vec<ProcessingJob>, StorageError> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        assert_worker(&tx, worker)?;
        let mut recovered = vec![];
        let active = {
            let mut statement = tx.prepare(&format!("SELECT {COLUMNS} FROM processing_jobs WHERE state IN ('active','restoring','cancelling') ORDER BY enqueue_seq")).map_err(io)?;
            let stored = statement
                .query_map([], row)
                .map_err(io)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(io)?;
            stored
                .into_iter()
                .map(decode)
                .collect::<Result<Vec<_>, _>>()?
        };
        for old in active {
            if matches!(
                old.state,
                TaskLifecycle::Active | TaskLifecycle::Restoring | TaskLifecycle::Cancelling
            ) {
                if old.worker.as_ref() == Some(worker) {
                    return Err(conflict(
                        "cannot recover work owned by the current live term",
                    ));
                }
                let mut next = old.clone();
                next.state = transition(old.state, QueueTransition::Recover).map_err(conflict)?;
                next.worker = None;
                save(&tx, &old, &mut next)?;
                recovered.push(next);
            }
        }
        tx.commit().map_err(io)?;
        Ok(recovered)
    }
    fn claim_next(&self, worker: &WorkerLease) -> Result<Option<ProcessingJob>, StorageError> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        assert_worker(&tx, worker)?;
        let first = first_unfinished(&tx)?;
        let next = match first {
            Some(old) if old.state == TaskLifecycle::Queued => {
                Some(claim(&tx, &old, worker, QueueTransition::Claim)?)
            }
            _ => None,
        };
        tx.commit().map_err(io)?;
        Ok(next)
    }
    fn resume(
        &self,
        worker: &WorkerLease,
        key: &str,
        revision: u64,
    ) -> Result<ProcessingJob, StorageError> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        assert_worker(&tx, worker)?;
        let old = read(&tx, key)?.ok_or_else(|| conflict("queue job missing"))?;
        if old.revision != revision {
            return Err(conflict("queue revision changed"));
        }
        let next = claim(&tx, &old, worker, QueueTransition::Resume)?;
        tx.commit().map_err(io)?;
        Ok(next)
    }
    fn progress(
        &self,
        worker: &WorkerLease,
        key: &str,
        generation: u64,
        revision: u64,
        stage: Stage,
    ) -> Result<ProcessingJob, StorageError> {
        self.mutate_job(worker, key, generation, revision, |_, old| {
            if old
                .stage
                .is_some_and(|previous| stage_rank(stage) < stage_rank(previous))
            {
                return Err(conflict("queue stage cannot move backwards"));
            }
            let mut next = old.clone();
            next.state = transition(old.state, QueueTransition::Advance).map_err(conflict)?;
            next.stage = Some(stage);
            Ok(next)
        })
    }
    fn complete(
        &self,
        worker: &WorkerLease,
        key: &str,
        generation: u64,
        revision: u64,
        result: &[u8],
    ) -> Result<ProcessingJob, StorageError> {
        self.mutate_job(worker, key, generation, revision, |tx, old| {
            if old.state == TaskLifecycle::Completed {
                return if old.result.as_deref() == Some(result) {
                    Ok(old.clone())
                } else {
                    Err(conflict("queue completion is immutable"))
                };
            }
            if business_result(tx, old)?.as_deref() != Some(result) {
                return Err(conflict(
                    "queue completion requires the existing business result",
                ));
            }
            let mut next = old.clone();
            // A cancellation request cannot undo a business transaction already
            // committed. This is reconciliation of a fact, not a new pipeline
            // transition or permission to continue cancelled processing.
            next.state = if old.state == TaskLifecycle::Cancelling {
                TaskLifecycle::Completed
            } else {
                transition(old.state, QueueTransition::Complete).map_err(conflict)?
            };
            next.result = Some(result.into());
            next.failure = None;
            Ok(next)
        })
    }
    fn fail(
        &self,
        worker: &WorkerLease,
        key: &str,
        generation: u64,
        revision: u64,
        failure: &JobFailure,
    ) -> Result<ProcessingJob, StorageError> {
        if !failure.validate() {
            return Err(corrupt("invalid non-secret queue failure"));
        }
        self.mutate_job(worker, key, generation, revision, |_, old| {
            let mut next = old.clone();
            next.state = transition(
                old.state,
                match failure.kind {
                    FailureKind::Retryable => QueueTransition::RetryableFailure,
                    FailureKind::Manual | FailureKind::Ambiguous => QueueTransition::ManualFailure,
                },
            )
            .map_err(conflict)?;
            next.failure = Some(failure.clone());
            Ok(next)
        })
    }
    fn cancel(&self, key: &str, revision: u64) -> Result<ProcessingJob, StorageError> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        let old = read(&tx, key)?.ok_or_else(|| conflict("queue job missing"))?;
        if old.state.is_terminal() {
            tx.commit().map_err(io)?;
            return Ok(old);
        }
        if old.state != TaskLifecycle::Cancelling && old.revision != revision {
            return Err(conflict("queue revision changed"));
        }
        let mut next = old.clone();
        next.cancel_requested = true;
        if let Some(bytes) = business_result(&tx, &old)? {
            next.state = TaskLifecycle::Completed;
            next.result = Some(bytes);
            next.failure = None;
        } else {
            if old.state == TaskLifecycle::Cancelling {
                tx.commit().map_err(io)?;
                return Ok(old);
            }
            next.state = transition(old.state, QueueTransition::RequestCancel).map_err(conflict)?;
        }
        save(&tx, &old, &mut next)?;
        tx.commit().map_err(io)?;
        Ok(next)
    }
    fn settle_cancel(
        &self,
        worker: &WorkerLease,
        key: &str,
        generation: u64,
        revision: u64,
    ) -> Result<ProcessingJob, StorageError> {
        self.mutate_job(worker, key, generation, revision, |tx, old| {
            if old.state.is_terminal() {
                return Ok(old.clone());
            }
            let mut next = old.clone();
            transition(old.state, QueueTransition::SettleCancel).map_err(conflict)?;
            if let Some(bytes) = business_result(tx, old)? {
                next.state = TaskLifecycle::Completed;
                next.result = Some(bytes);
                next.failure = None;
            } else {
                next.state = TaskLifecycle::Cancelled;
            }
            Ok(next)
        })
    }
}
