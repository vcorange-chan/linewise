//! Trusted process-domain binding/death reconciliation. This module performs no
//! OS liveness probing; acquiring a DB/worker lock is NEVER a death observation.
use super::*;
use linewise_core::{
    native_stage::{
        NativeExecutionProcesses, NativeProcessDeathProof, NativeProcessDeathReceipt,
        NativeStageKey, NativeStageRecord, NativeStageState, NativeStopReceipt,
    },
    processing_queue::WorkerLease,
};
use rusqlite::TransactionBehavior;

fn conflict(message: &str) -> StorageError {
    StorageError::Conflict(message.into())
}
pub(super) fn read(
    connection: &Connection,
    key: &NativeStageKey,
) -> Result<Option<NativeExecutionProcesses>, StorageError> {
    let stored:Option<(Vec<u8>,String)>=connection.query_row("SELECT binding,binding_hash FROM native_execution_processes WHERE request_id=?1 AND stage_id=?2 AND attempt=?3",params![key.request_id,key.stage_id,key.attempt],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(io)?;
    let Some((bytes, hash)) = stored else {
        return Ok(None);
    };
    if content_hash(&bytes) != hash {
        return Err(corrupt("native process binding checksum mismatch"));
    }
    let binding: NativeExecutionProcesses = serde_json::from_slice(&bytes).map_err(corrupt)?;
    binding.validate().map_err(corrupt)?;
    Ok(Some(binding))
}
pub(super) fn bind(
    stores: &SqliteStores,
    key: &NativeStageKey,
    revision: u64,
    processes: &NativeExecutionProcesses,
) -> Result<NativeStageRecord, StorageError> {
    processes.validate().map_err(corrupt)?;
    let mut connection = stores.lock()?;
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(io)?;
    let old = super::native_stage::assert_chunk_execution(&tx, key, false)?;
    if let Some(existing) = read(&tx, key)? {
        if existing != *processes {
            return Err(conflict("immutable native process domain changed"));
        }
        // Same binding replay is read-only, not new execution authority.
        if revision > old.revision {
            return Err(conflict("native process revision is from the future"));
        }
        tx.commit().map_err(io)?;
        return Ok(old);
    }
    if old.revision != revision
        || !matches!(
            old.state,
            NativeStageState::Permitted | NativeStageState::Running
        )
        || old.artifact.is_some()
        || old.stop.is_some()
    {
        return Err(conflict(
            "native process domain must bind the exact unstarted permit",
        ));
    }
    {
        let mut statement=tx.prepare("SELECT c.receipt,c.receipt_hash FROM asr_chunks c JOIN asr_plans p ON p.plan_id=c.plan_id WHERE p.request_id=?1").map_err(io)?;
        let rows = statement
            .query_map([&key.request_id], |r| {
                Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(io)?;
        for row in rows {
            let (bytes, hash) = row.map_err(io)?;
            if content_hash(&bytes) != hash {
                return Err(corrupt("ASR receipt checksum mismatch during process bind"));
            }
            let receipt: linewise_core::asr_chunks::AsrChunkRawReceipt =
                serde_json::from_slice(&bytes).map_err(corrupt)?;
            if receipt.execution == *key {
                return Err(conflict(
                    "cannot bind a process domain after this attempt produced raw",
                ));
            }
        }
    }
    let bytes = serde_json::to_vec(processes).map_err(corrupt)?;
    tx.execute("INSERT INTO native_execution_processes(request_id,stage_id,attempt,binding,binding_hash) VALUES(?1,?2,?3,?4,?5)",params![key.request_id,key.stage_id,key.attempt,bytes,content_hash(&bytes)]).map_err(io)?;
    let mut next = old.clone();
    super::native_stage::save(&tx, &old, &mut next, None)?;
    tx.commit().map_err(io)?;
    Ok(next)
}

fn death_receipt(
    connection: &Connection,
    key: &NativeStageKey,
) -> Result<Option<NativeProcessDeathReceipt>, StorageError> {
    let stored:Option<(Vec<u8>,String)>=connection.query_row("SELECT receipt,receipt_hash FROM native_process_deaths WHERE request_id=?1 AND stage_id=?2 AND attempt=?3",params![key.request_id,key.stage_id,key.attempt],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(io)?;
    let Some((bytes, hash)) = stored else {
        return Ok(None);
    };
    if content_hash(&bytes) != hash {
        return Err(corrupt("native process death receipt checksum mismatch"));
    }
    let receipt: NativeProcessDeathReceipt = serde_json::from_slice(&bytes).map_err(corrupt)?;
    receipt.validate().map_err(corrupt)?;
    if receipt.key != *key {
        return Err(corrupt("native process death receipt key mismatch"));
    }
    Ok(Some(receipt))
}
pub(super) fn reconcile(
    stores: &SqliteStores,
    key: &NativeStageKey,
    revision: u64,
    current_worker: &WorkerLease,
    proof: &NativeProcessDeathProof,
) -> Result<NativeStageRecord, StorageError> {
    if !key.validate() || proof.key() != key || current_worker == &key.worker {
        return Err(conflict(
            "native death proof belongs to another old execution",
        ));
    }
    let mut connection = stores.lock()?;
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(io)?;
    super::native_stage::assert_worker(&tx, current_worker)?;
    let binding = read(&tx, key)?
        .ok_or_else(|| conflict("legacy native execution has no proven process domain"))?;
    if proof.processes() != &binding {
        return Err(conflict(
            "native death proof does not cover the exact execution domain",
        ));
    }
    let (old, raw) = super::native_stage::read(&tx, key)?
        .ok_or_else(|| conflict("old native execution missing"))?;
    if let Some(saved) = death_receipt(&tx, key)? {
        if old.state != NativeStageState::Stopped
            || saved.processes != binding
            || revision > old.revision
        {
            return Err(corrupt("native process death receipt disagrees with stage"));
        }
        tx.commit().map_err(io)?;
        return Ok(old);
    }
    let job: Option<(String, u64)> = tx
        .query_row(
            "SELECT state,generation FROM processing_jobs WHERE request_id=?1",
            [&key.request_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(io)?;
    if old.revision != revision
        || old.state != NativeStageState::Interrupted
        || job != Some(("interrupted".into(), key.generation))
        || old.stop.is_some()
    {
        return Err(conflict(
            "process death reconciliation requires the exact recovered old generation",
        ));
    }
    let receipt = NativeProcessDeathReceipt {
        key: key.clone(),
        processes: binding,
        verified_by: current_worker.clone(),
    };
    receipt.validate().map_err(corrupt)?;
    let bytes = serde_json::to_vec(&receipt).map_err(corrupt)?;
    tx.execute("INSERT INTO native_process_deaths(request_id,stage_id,attempt,receipt,receipt_hash) VALUES(?1,?2,?3,?4,?5)",params![key.request_id,key.stage_id,key.attempt,bytes,content_hash(&bytes)]).map_err(io)?;
    let mut next = old.clone();
    next.state = linewise_core::native_stage::transition(
        old.state,
        linewise_core::native_stage::NativeStageEvent::ConfirmProcessDeath,
    )
    .map_err(conflict)?;
    next.stop = Some(NativeStopReceipt { key: key.clone() });
    // This is the only cross-owner mutation: exact old key and proof-bound
    // process domain, committed with a separate readable death audit receipt.
    super::native_stage::save(&tx, &old, &mut next, raw.as_deref())?;
    tx.commit().map_err(io)?;
    Ok(next)
}
