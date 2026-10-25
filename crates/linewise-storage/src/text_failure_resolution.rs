//! Explicit user decisions reuse permanent idempotency receipts, not sent tasks.
use super::*;
use linewise_core::text_failure_resolution::TextFailureControlReceipt as Receipt;
use linewise_core::{
    processing_queue::{ProcessingJob, QueueTransition, WorkerLease},
    text_failure_resolution::*,
    TaskLifecycle,
};
use rusqlite::TransactionBehavior;

const KIND: &str = "text_failure_resolution_v1";
fn conflict(code: &str) -> StorageError {
    StorageError::Conflict(code.into())
}

fn history(
    connection: &Connection,
    job: &ProcessingJob,
) -> Result<Vec<TextFailureResolutionRecord>, StorageError> {
    let mut query=connection.prepare("SELECT result FROM idempotency_keys WHERE CASE WHEN json_valid(CAST(result AS TEXT)) THEN json_extract(CAST(result AS TEXT),'$.kind') END=?1 AND CASE WHEN json_valid(CAST(result AS TEXT)) THEN json_extract(CAST(result AS TEXT),'$.record.request.request_id') END=?2").map_err(io)?;
    let rows = query
        .query_map(params![KIND, job.command.request_id], |r| {
            r.get::<_, Vec<u8>>(0)
        })
        .map_err(io)?;
    let mut records = Vec::new();
    for row in rows {
        let receipt: Receipt = serde_json::from_slice(&row.map_err(io)?).map_err(corrupt)?;
        let r = receipt.record;
        if r.schema_version != 1
            || r.parent_payload_hash != job.command.payload_hash
            || r.parent_service_identity != job.command.service_identity
            || r.ordinal == 0
            || r.text_batch_recipe != TEXT_FAILURE_RECIPE
        {
            return Err(corrupt("text failure receipt binding changed"));
        }
        r.request.validate().map_err(corrupt)?;
        records.push(r);
    }
    records.sort_by_key(|r| r.ordinal);
    if records
        .iter()
        .enumerate()
        .any(|(i, r)| r.ordinal != i as u64 + 1)
    {
        return Err(corrupt("text failure receipt order invalid"));
    }
    Ok(records)
}
/// Only a frozen new recipe or an exact persisted user decision authorizes
/// the recorded-ASR plan identity; no live setting upgrades an old command.
pub(super) fn authorizes_recorded_batches(
    connection: &Connection,
    command: &linewise_core::processing_queue::NewProcessingJob,
) -> Result<bool, StorageError> {
    let payload: serde_json::Value = serde_json::from_slice(&command.payload).map_err(corrupt)?;
    if payload["recorded_text_batch_recipe"] == TEXT_FAILURE_RECIPE {
        return Ok(matches!(
            command.operation,
            linewise_core::processing_queue::ProcessingOperation::AudioSource
                | linewise_core::processing_queue::ProcessingOperation::AudioPcm
        ));
    }
    let job = super::processing_queue::read(connection, &command.request_id)?
        .ok_or_else(|| conflict("text_failure.job_missing"))?;
    Ok(history(connection, &job)?
        .last()
        .is_some_and(|r| r.request.expected_revision < job.revision && r.retry_used))
}
pub(super) fn records(
    stores: &SqliteStores,
    key: &str,
) -> Result<Vec<TextFailureResolutionRecord>, StorageError> {
    let connection = stores.lock()?;
    super::job_purge::assert_not_deleted(&connection, key)?;
    let job = super::processing_queue::read(&connection, key)?
        .ok_or_else(|| conflict("text_failure.job_missing"))?;
    history(&connection, &job)
}
fn failed_request_hash(connection: &Connection, task: &str) -> Result<String, StorageError> {
    let hash: Option<String> = connection
        .query_row(
            "SELECT request_hash FROM tasks WHERE task_id=?1",
            [task],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    let hash = hash.ok_or_else(|| conflict("text_failure.failed_task_missing"))?;
    let bytes: Option<String> = connection
        .query_row(
            "SELECT json FROM checkpoints WHERE task_id=?1 ORDER BY ordinal DESC LIMIT 1",
            [task],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    let cp: Checkpoint = serde_json::from_str(
        &bytes.ok_or_else(|| conflict("text_failure.failed_checkpoint_missing"))?,
    )
    .map_err(corrupt)?;
    if cp.task_id != task || cp.request_hash != hash || hash.len() != 64 {
        return Err(corrupt("text failure task hash differs"));
    }
    if let Some(expected) = cp.response_hash {
        let raw: Option<(String, Vec<u8>)> = connection
            .query_row(
                "SELECT hash,bytes FROM raw_responses WHERE task_id=?1",
                [task],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(io)?;
        if !raw.is_some_and(|(h, b)| h == expected && content_hash(&b) == expected) {
            return Err(corrupt("text failure raw evidence differs"));
        }
    }
    Ok(hash)
}
pub(super) fn resolve(
    stores: &SqliteStores,
    worker: &WorkerLease,
    request: &TextFailureResolutionRequest,
    original_text_identity: &str,
    current_text_identity: &str,
) -> Result<TextFailureResolution, StorageError> {
    resolve_impl(
        stores,
        worker,
        request,
        original_text_identity,
        current_text_identity,
        None,
    )
}
pub(super) fn resolve_with_cue_recipe(
    stores: &SqliteStores,
    worker: &WorkerLease,
    request: &TextFailureResolutionRequest,
    original_text_identity: &str,
    current_text_identity: &str,
    cue_grouping_version: u32,
) -> Result<TextFailureResolution, StorageError> {
    resolve_impl(
        stores,
        worker,
        request,
        original_text_identity,
        current_text_identity,
        Some(cue_grouping_version),
    )
}
fn resolve_impl(
    stores: &SqliteStores,
    worker: &WorkerLease,
    request: &TextFailureResolutionRequest,
    original_text_identity: &str,
    current_text_identity: &str,
    cue_grouping_version: Option<u32>,
) -> Result<TextFailureResolution, StorageError> {
    request.validate().map_err(conflict)?;
    let fingerprint = content_hash(&serde_json::to_vec(&(KIND, request)).map_err(corrupt)?);
    let mut connection = stores.lock()?;
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(io)?;
    super::job_purge::assert_not_deleted(&tx, &request.request_id)?;
    super::job_purge::assert_not_deleted(&tx, &request.control_request_id)?;
    super::processing_queue::assert_worker(&tx, worker)?;
    let old = super::processing_queue::read(&tx, &request.request_id)?
        .ok_or_else(|| conflict("text_failure.job_missing"))?;
    if old.cancel_requested || old.state == TaskLifecycle::Cancelled {
        return Err(conflict("text_failure.cancelled"));
    }
    let replay: Option<(String, Option<Vec<u8>>)> = tx
        .query_row(
            "SELECT fingerprint,result FROM idempotency_keys WHERE key=?1",
            [&request.control_request_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(io)?;
    if let Some((bound, bytes)) = replay {
        if bound != fingerprint {
            return Err(conflict("text_failure.control_uuid_conflict"));
        }
        let receipt: Receipt = serde_json::from_slice(
            &bytes.ok_or_else(|| corrupt("text failure receipt incomplete"))?,
        )
        .map_err(corrupt)?;
        if receipt.kind != KIND
            || receipt.record.request != *request
            || receipt.record.parent_payload_hash != old.command.payload_hash
            || receipt.record.parent_service_identity != old.command.service_identity
        {
            return Err(conflict("text_failure.control_receipt_conflict"));
        }
        tx.commit().map_err(io)?;
        return Ok(TextFailureResolution {
            record: receipt.record,
            job: old,
        });
    }
    if cue_grouping_version.is_some_and(|v| !matches!(v, 1 | 2)) {
        return Err(conflict("text_failure.unsupported_cue_recipe"));
    }
    validate_identity(original_text_identity).map_err(conflict)?;
    validate_identity(current_text_identity).map_err(conflict)?;
    if old.revision != request.expected_revision {
        return Err(conflict("text_failure.revision_changed"));
    }
    if old.cancel_requested
        || !matches!(
            old.state,
            TaskLifecycle::NeedsManual | TaskLifecycle::AwaitingRetry | TaskLifecycle::Interrupted
        )
    {
        return Err(conflict("text_failure.not_waiting"));
    }
    if !is_text_stage(effective_failure_stage(&old))
        || old.failure.as_ref().and_then(|f| f.task_id.as_ref()) != Some(&request.failed_task_id)
    {
        return Err(conflict("text_failure.failed_scope_changed"));
    }
    let active:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM processing_jobs WHERE state IN ('active','restoring','cancelling'))",[],|r|r.get(0)).map_err(io)?;
    if active {
        return Err(conflict("text_failure.worker_active"));
    }
    let native: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM native_stages WHERE state!='stopped')",
            [],
            |r| r.get(0),
        )
        .map_err(io)?;
    if native {
        return Err(conflict("text_failure.native_active"));
    }
    let records = history(&tx, &old)?;
    if records
        .first()
        .is_some_and(|r| r.original_text_identity != original_text_identity)
    {
        return Err(conflict("text_failure.original_text_identity_changed"));
    }
    let batch_index = current_batch(&tx, &old)?;
    let current_stage =
        effective_failure_stage(&old).ok_or_else(|| conflict("text_failure.text_stage_missing"))?;
    let earlier = records
        .iter()
        .filter(|r| same_failure_scope(r, &old, batch_index))
        .collect::<Vec<_>>();
    let already_tried = earlier.iter().any(|r| r.retry_used);
    let effective = records
        .last()
        .map(|r| r.selected_text_identity.as_str())
        .unwrap_or(original_text_identity);
    let selected = match &request.action {
        TextFailureAction::RetryOnce {} => {
            if already_tried {
                return Err(conflict("text_failure.retry_already_used"));
            }
            effective
        }
        TextFailureAction::KeepOriginal {} => {
            if !already_tried {
                return Err(conflict("text_failure.retry_required_first"));
            }
            effective
        }
        TextFailureAction::ChangeService {
            text_service_identity,
        } => {
            // Same service is allowed only for an explicit, forward upgrade
            // of the frozen grouping recipe, never to reset a retry budget.
            let previous_recipe = if old
                .failure
                .as_ref()
                .is_some_and(|failure| failure.code.starts_with("semantic_grouping.v2."))
            {
                2
            } else if old
                .failure
                .as_ref()
                .is_some_and(|failure| failure.code.starts_with("semantic_grouping."))
            {
                1
            } else {
                records
                    .last()
                    .and_then(|r| r.cue_grouping_version)
                    .unwrap_or(1)
            };
            let recipe_upgrade = current_stage == linewise_core::Stage::Segment
                && previous_recipe == 1
                && cue_grouping_version == Some(2);
            if text_service_identity != current_text_identity
                || (text_service_identity == effective && !recipe_upgrade)
            {
                return Err(conflict("text_failure.service_not_changed"));
            }
            text_service_identity
        }
    }
    .to_owned();
    let request_hash = failed_request_hash(&tx, &request.failed_task_id)?;
    let stage_root = earlier
        .first()
        .map(|r| r.failure_chain_task_id.clone())
        .unwrap_or_else(|| request.failed_task_id.clone());
    let payload: serde_json::Value =
        serde_json::from_slice(&old.command.payload).map_err(corrupt)?;
    let record = TextFailureResolutionRecord {
        schema_version: 1,
        request: request.clone(),
        ordinal: records.len() as u64 + 1,
        stage: current_stage,
        batch_index,
        failure_chain_task_id: stage_root,
        parent_payload_hash: old.command.payload_hash.clone(),
        parent_service_identity: old.command.service_identity.clone(),
        original_speech_identity: payload["file_speech"]["identity"]
            .as_str()
            .map(str::to_owned),
        original_text_identity: original_text_identity.into(),
        selected_text_identity: selected.clone(),
        failed_request_hash: request_hash,
        attempt_task_id: (!matches!(request.action, TextFailureAction::KeepOriginal {})).then(
            || {
                attempt_task_id(
                    &request.control_request_id,
                    &request.failed_task_id,
                    &selected,
                )
            },
        ),
        retry_used: true,
        text_batch_recipe: TEXT_FAILURE_RECIPE.into(),
        cue_grouping_version,
    };
    let next = super::processing_queue::claim(&tx, &old, worker, QueueTransition::Resume)?;
    let bytes = serde_json::to_vec(&Receipt {
        kind: KIND.into(),
        record: record.clone(),
    })
    .map_err(corrupt)?;
    tx.execute(
        "INSERT INTO idempotency_keys(key,fingerprint,expires_at,result) VALUES(?1,?2,?3,?4)",
        params![
            request.control_request_id,
            fingerprint,
            253_402_214_400_000i64,
            bytes
        ],
    )
    .map_err(io)?;
    tx.commit().map_err(io)?;
    Ok(TextFailureResolution { record, job: next })
}

const BATCH_KIND: &str = "text_failure_batch_scope_v1";
fn current_batch(
    connection: &Connection,
    job: &ProcessingJob,
) -> Result<Option<u64>, StorageError> {
    let mut query=connection.prepare("SELECT result FROM idempotency_keys WHERE CASE WHEN json_valid(CAST(result AS TEXT)) THEN json_extract(CAST(result AS TEXT),'$.kind') END=?1 AND CASE WHEN json_valid(CAST(result AS TEXT)) THEN json_extract(CAST(result AS TEXT),'$.binding.request_id') END=?2 AND CASE WHEN json_valid(CAST(result AS TEXT)) THEN json_extract(CAST(result AS TEXT),'$.binding.generation') END=?3").map_err(io)?;
    let rows = query
        .query_map(
            params![BATCH_KIND, job.command.request_id, job.generation],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .map_err(io)?;
    let mut result = None;
    for row in rows {
        let value: TextFailureBatchReceipt =
            serde_json::from_slice(&row.map_err(io)?).map_err(corrupt)?;
        let b = value.binding;
        if b.schema_version != 1
            || b.parent_payload_hash != job.command.payload_hash
            || b.parent_service_identity != job.command.service_identity
            || job.worker.as_ref() != Some(&b.worker)
            || b.generation != job.generation
        {
            return Err(corrupt("text failure batch scope identity changed"));
        }
        result = Some(result.map_or(b.batch_index, |old: u64| old.max(b.batch_index)));
    }
    Ok(result)
}
pub(super) fn batch(
    stores: &SqliteStores,
    key: &str,
    generation: u64,
) -> Result<Option<u64>, StorageError> {
    let connection = stores.lock()?;
    super::job_purge::assert_not_deleted(&connection, key)?;
    let job = super::processing_queue::read(&connection, key)?
        .ok_or_else(|| conflict("text_failure.job_missing"))?;
    if job.generation != generation {
        return Err(conflict("text_failure.generation_changed"));
    }
    current_batch(&connection, &job)
}
pub(super) fn bind_batch(
    stores: &SqliteStores,
    worker: &WorkerLease,
    key: &str,
    generation: u64,
    batch_index: u64,
) -> Result<(), StorageError> {
    let mut connection = stores.lock()?;
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(io)?;
    let job = super::processing_queue::read(&tx, key)?
        .ok_or_else(|| conflict("text_failure.job_missing"))?;
    let actor_identity = super::course_batches::frozen_parent_scope_identity(&job.command)?;
    super::course_batches::assert_parent_scope(&tx, key, worker, generation, &actor_identity)?;
    if !authorizes_recorded_batches(&tx, &job.command)? {
        return Err(conflict("text_failure.batch_recipe_not_authorized"));
    }
    if current_batch(&tx, &job)?.is_some_and(|old| batch_index < old) {
        return Err(conflict("text_failure.batch_scope_backwards"));
    }
    let binding = TextFailureBatchBinding {
        schema_version: 1,
        request_id: key.into(),
        parent_payload_hash: job.command.payload_hash.clone(),
        parent_service_identity: job.command.service_identity.clone(),
        worker: worker.clone(),
        generation,
        batch_index,
    };
    let fingerprint = content_hash(&serde_json::to_vec(&binding).map_err(corrupt)?);
    let control_key = format!("text-failure-batch-v1:{key}:{generation}:{batch_index}");
    let old: Option<String> = tx
        .query_row(
            "SELECT fingerprint FROM idempotency_keys WHERE key=?1",
            [&control_key],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    if old.as_ref().is_some_and(|hash| *hash != fingerprint) {
        return Err(conflict("text_failure.batch_binding_changed"));
    }
    let bytes = serde_json::to_vec(&TextFailureBatchReceipt {
        kind: BATCH_KIND.into(),
        binding,
    })
    .map_err(corrupt)?;
    tx.execute("INSERT INTO idempotency_keys(key,fingerprint,expires_at,result) VALUES(?1,?2,253402214400000,?3) ON CONFLICT(key) DO NOTHING",params![control_key,fingerprint,bytes]).map_err(io)?;
    tx.commit().map_err(io)
}
/// Both metadata kinds belong to this parent and leave with its queue record.
pub(super) fn purge_parent(connection: &Connection, key: &str) -> Result<(), StorageError> {
    connection.execute("DELETE FROM idempotency_keys WHERE CASE WHEN json_valid(CAST(result AS TEXT)) THEN json_extract(CAST(result AS TEXT),'$.kind') END=?1 AND CASE WHEN json_valid(CAST(result AS TEXT)) THEN json_extract(CAST(result AS TEXT),'$.record.request.request_id') END=?2",params![KIND,key]).map_err(io)?;
    connection.execute("DELETE FROM idempotency_keys WHERE CASE WHEN json_valid(CAST(result AS TEXT)) THEN json_extract(CAST(result AS TEXT),'$.kind') END=?1 AND CASE WHEN json_valid(CAST(result AS TEXT)) THEN json_extract(CAST(result AS TEXT),'$.binding.request_id') END=?2",params![BATCH_KIND,key]).map_err(io)?;
    Ok(())
}
