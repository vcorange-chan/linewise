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
    if !is_text_stage(old.stage)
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
    let current_stage = old
        .stage
        .ok_or_else(|| conflict("text_failure.text_stage_missing"))?;
    let earlier = records
        .iter()
        .filter(|r| r.stage == current_stage)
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
            if text_service_identity != current_text_identity || text_service_identity == effective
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
