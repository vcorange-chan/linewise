//! Bounded immutable local-ASR raw journal. No platform IO or resend permission.
use super::*;
use linewise_core::{
    asr_chunks::{
        AsrChunkCursor, AsrChunkJournal, AsrChunkManifest, AsrChunkPlan, AsrChunkRawReceipt,
        AsrChunkWindow, CompleteChainProof, FreshLocalDispatchProof, ValidatedChunkProof,
    },
    dispatch_audit::DispatchAuditEvent,
    native_stage::{NativeStageKey, NativeStageOperation, NativeStageRecord, NativeStageState},
    ports::AsrChunkRepo,
};
use rusqlite::TransactionBehavior;

fn conflict(message: &str) -> StorageError {
    StorageError::Conflict(message.into())
}

/// Check the current queue/native owner, never infer liveness or stop from it.
fn execution(
    tx: &Transaction<'_>,
    key: &NativeStageKey,
    plan: &AsrChunkPlan,
    allow_cancelled: bool,
) -> Result<NativeStageRecord, StorageError> {
    let stage = super::native_stage::assert_chunk_execution(tx, key, allow_cancelled)?;
    let valid_state = if allow_cancelled {
        matches!(
            stage.state,
            NativeStageState::Permitted
                | NativeStageState::Running
                | NativeStageState::Cancelling
                | NativeStageState::ArtifactPersisted
        )
    } else {
        matches!(
            stage.state,
            NativeStageState::Permitted | NativeStageState::Running
        ) && !stage.cancel_requested
    };
    if !valid_state || stage.key.request_id != plan.request_id {
        return Err(conflict("ASR chunk execution is no longer current"));
    }
    match &stage.request.operation {
        NativeStageOperation::Transcribe {
            pcm,
            model,
            language,
        } if pcm.sha256 == plan.source_pcm_hash
            && model.sha256 == plan.model_hash
            && language == &plan.language => {}
        _ => return Err(conflict("ASR plan does not match its native input")),
    }
    Ok(stage)
}

pub(super) fn journal(
    connection: &Connection,
    id: &str,
) -> Result<Option<AsrChunkJournal>, StorageError> {
    type Stored = (
        Vec<u8>,
        String,
        String,
        String,
        u64,
        u64,
        String,
        u64,
        Option<Vec<u8>>,
        Option<String>,
    );
    let value:Option<Stored> = connection.query_row("SELECT plan,plan_hash,request_id,parent_task_id,next_index,next_frame,chain_hash,revision,manifest,manifest_hash FROM asr_plans WHERE plan_id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?,r.get(9)?))).optional().map_err(io)?;
    let Some((bytes, hash, request, task, index, frame, chain, revision, manifest, manifest_hash)) =
        value
    else {
        return Ok(None);
    };
    if content_hash(&bytes) != hash {
        return Err(corrupt("ASR plan checksum mismatch"));
    }
    let plan: AsrChunkPlan = serde_json::from_slice(&bytes).map_err(corrupt)?;
    if plan.id().map_err(corrupt)? != id
        || plan.request_id != request
        || plan.parent_task_id != task
    {
        return Err(corrupt("ASR plan identity mismatch"));
    }
    let cursor = AsrChunkCursor {
        next_index: index,
        next_frame: frame,
        chain_hash: chain,
        revision,
    };
    cursor.validate(&plan).map_err(corrupt)?;
    let manifest = match (manifest, manifest_hash) {
        (Some(bytes), Some(hash)) if content_hash(&bytes) == hash => {
            let manifest: AsrChunkManifest = serde_json::from_slice(&bytes).map_err(corrupt)?;
            if manifest != expected_manifest(&plan, &cursor)? {
                return Err(corrupt("ASR manifest disagrees with cursor"));
            }
            Some(manifest)
        }
        (None, None) => None,
        _ => return Err(corrupt("ASR manifest checksum mismatch")),
    };
    Ok(Some(AsrChunkJournal {
        plan,
        cursor,
        manifest,
    }))
}
fn expected_manifest(
    plan: &AsrChunkPlan,
    cursor: &AsrChunkCursor,
) -> Result<AsrChunkManifest, StorageError> {
    cursor.validate(plan).map_err(corrupt)?;
    if cursor.next_index != plan.chunk_count().map_err(corrupt)?
        || cursor.next_frame != plan.total_frames
    {
        return Err(conflict("ASR prefix is not a complete recording"));
    }
    Ok(AsrChunkManifest {
        version: 1,
        plan_id: plan.id().map_err(corrupt)?,
        chunk_count: cursor.next_index,
        total_frames: plan.total_frames,
        chain_hash: cursor.chain_hash.clone(),
    })
}
pub(super) fn chunk(
    connection: &Connection,
    plan: &AsrChunkPlan,
    index: u64,
) -> Result<Option<(AsrChunkRawReceipt, Vec<u8>, bool)>, StorageError> {
    type Stored = (Vec<u8>, String, Vec<u8>, String, bool);
    let stored:Option<Stored>=connection.query_row("SELECT receipt,receipt_hash,raw,raw_hash,accepted FROM asr_chunks WHERE plan_id=?1 AND chunk_index=?2",params![plan.id().map_err(corrupt)?,index],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional().map_err(io)?;
    let Some((bytes, hash, raw, raw_hash, accepted)) = stored else {
        return Ok(None);
    };
    if content_hash(&bytes) != hash || content_hash(&raw) != raw_hash {
        return Err(corrupt("ASR raw/receipt checksum mismatch"));
    }
    let receipt: AsrChunkRawReceipt = serde_json::from_slice(&bytes).map_err(corrupt)?;
    receipt.validate(plan, &raw).map_err(corrupt)?;
    if receipt.window.index != index || receipt.raw_hash != raw_hash {
        return Err(corrupt("ASR raw normalized index/hash mismatch"));
    }
    Ok(Some((receipt, raw, accepted)))
}
fn save_raw(
    tx: &Transaction<'_>,
    journal: &AsrChunkJournal,
    source: &NativeStageKey,
    revision: u64,
    window: &AsrChunkWindow,
    raw: &[u8],
) -> Result<AsrChunkRawReceipt, StorageError> {
    if let Some((old, bytes, _)) = chunk(tx, &journal.plan, window.index)? {
        if old.window != *window || bytes != raw || old.execution != *source {
            return Err(conflict("immutable ASR chunk raw/provenance changed"));
        }
        return Ok(old);
    }
    if journal.manifest.is_some()
        || journal.cursor.revision != revision
        || journal
            .plan
            .window(journal.cursor.next_index)
            .map_err(corrupt)?
            != *window
    {
        return Err(conflict("ASR raw is not the current contiguous chunk"));
    }
    let receipt = AsrChunkRawReceipt::new(&journal.plan, source.clone(), &journal.cursor, raw)
        .map_err(corrupt)?;
    let bytes = serde_json::to_vec(&receipt).map_err(corrupt)?;
    tx.execute("INSERT INTO asr_chunks(plan_id,chunk_index,receipt,receipt_hash,raw,raw_hash) VALUES(?1,?2,?3,?4,?5,?6)",params![receipt.plan_id,window.index,bytes,content_hash(&bytes),raw,receipt.raw_hash]).map_err(io)?;
    Ok(receipt)
}
impl AsrChunkRepo for SqliteStores {
    fn begin_plan(
        &self,
        key: &NativeStageKey,
        plan: &AsrChunkPlan,
        fresh: &FreshLocalDispatchProof,
    ) -> Result<AsrChunkJournal, StorageError> {
        let id = plan.id().map_err(corrupt)?;
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        if let Some(old) = journal(&tx, &id)? {
            // Exact historical replay is read-only, not authority to execute it.
            if old.plan != *plan {
                return Err(conflict("ASR plan changed"));
            }
            tx.commit().map_err(io)?;
            return Ok(old);
        }
        let stage = execution(&tx, key, plan, false)?;
        if stage.state != NativeStageState::Permitted {
            return Err(conflict("new ASR plan requires an unstarted native permit"));
        }
        let occupied: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM asr_plans WHERE request_id=?1 OR parent_task_id=?2)",
                params![plan.request_id, plan.parent_task_id],
                |r| r.get(0),
            )
            .map_err(io)?;
        if occupied {
            return Err(conflict("ASR UUID or task already binds another plan"));
        }
        if fresh.task_id() != plan.parent_task_id
            || fresh.request_hash() != plan.parent_request_hash
        {
            return Err(conflict(
                "fresh local dispatch proof belongs to another ASR task",
            ));
        }
        let checkpoints = super::trace(&tx, &plan.parent_task_id)?;
        let audit = super::dispatch_audit::read(&tx, &plan.parent_task_id)?;
        if checkpoints.last().is_none_or(|cp| {
            cp.step != DispatchStep::Sent || cp.request_hash != plan.parent_request_hash
        }) || audit.len() != 1
            || audit[0].attempt != 1
            || audit[0].event != DispatchAuditEvent::Intent
            || audit[0].request_hash != plan.parent_request_hash
            || super::raw(&tx, &plan.parent_task_id)?.is_some()
        {
            return Err(conflict(
                "new ASR plan requires the exact first local Sent/Intent and ephemeral fresh proof",
            ));
        }
        let bytes = serde_json::to_vec(plan).map_err(corrupt)?;
        tx.execute("INSERT INTO asr_plans(plan_id,request_id,parent_task_id,plan,plan_hash,chain_hash) VALUES(?1,?2,?3,?4,?5,?1)",params![id,plan.request_id,plan.parent_task_id,bytes,content_hash(&bytes)]).map_err(io)?;
        let value = AsrChunkJournal {
            plan: plan.clone(),
            cursor: plan.initial_cursor().map_err(corrupt)?,
            manifest: None,
        };
        tx.commit().map_err(io)?;
        Ok(value)
    }
    fn journal(&self, plan_id: &str) -> Result<Option<AsrChunkJournal>, StorageError> {
        let connection = self.lock()?;
        journal(&connection, plan_id)
    }
    fn journal_for_task(
        &self,
        parent_task_id: &str,
    ) -> Result<Option<AsrChunkJournal>, StorageError> {
        let connection = self.lock()?;
        let id: Option<String> = connection
            .query_row(
                "SELECT plan_id FROM asr_plans WHERE parent_task_id=?1",
                [parent_task_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        id.map(|id| {
            journal(&connection, &id)?.ok_or_else(|| corrupt("ASR plan lookup disappeared"))
        })
        .transpose()
    }
    fn preserve_raw(
        &self,
        key: &NativeStageKey,
        plan_id: &str,
        revision: u64,
        window: &AsrChunkWindow,
        raw: &[u8],
    ) -> Result<AsrChunkRawReceipt, StorageError> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        let journal = journal(&tx, plan_id)?.ok_or_else(|| conflict("ASR plan missing"))?;
        let stage = execution(&tx, key, &journal.plan, true)?;
        if !matches!(
            stage.state,
            NativeStageState::Running | NativeStageState::Cancelling
        ) {
            return Err(conflict("ASR raw requires its running invocation"));
        }
        if super::native_processes::read(&tx, key)?.is_none() {
            return Err(conflict(
                "ASR raw requires its proven execution-process binding",
            ));
        }
        let receipt = save_raw(&tx, &journal, key, revision, window, raw)?;
        tx.commit().map_err(io)?;
        Ok(receipt)
    }
    fn preserve_recovered_raw(
        &self,
        current: &NativeStageKey,
        source: &NativeStageKey,
        plan_id: &str,
        revision: u64,
        window: &AsrChunkWindow,
        raw: &[u8],
    ) -> Result<AsrChunkRawReceipt, StorageError> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        let journal = journal(&tx, plan_id)?.ok_or_else(|| conflict("ASR plan missing"))?;
        let current_stage = execution(&tx, current, &journal.plan, true)?;
        let old = super::native_stage::read(&tx, source)?
            .ok_or_else(|| conflict("ASR raw source execution missing"))?
            .0;
        if old.state != NativeStageState::Stopped
            || old.stop.is_none()
            || old.key.request_id != journal.plan.request_id
            || old.key.stage_id != current.stage_id
            || old.key.attempt >= current.attempt
            || old.key.generation > current.generation
            || old.request != current_stage.request
            || super::native_processes::read(&tx, source)?.is_none()
        {
            return Err(conflict(
                "ASR recovered raw requires its exact stopped original execution/domain",
            ));
        }
        let receipt = save_raw(&tx, &journal, source, revision, window, raw)?;
        tx.commit().map_err(io)?;
        Ok(receipt)
    }
    fn accept_chunk(
        &self,
        key: &NativeStageKey,
        revision: u64,
        proof: &ValidatedChunkProof,
    ) -> Result<AsrChunkCursor, StorageError> {
        let receipt = proof.receipt();
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        let journal =
            journal(&tx, &receipt.plan_id)?.ok_or_else(|| conflict("ASR plan missing"))?;
        execution(&tx, key, &journal.plan, true)?;
        let (stored, _, accepted) = chunk(&tx, &journal.plan, receipt.window.index)?
            .ok_or_else(|| conflict("ASR raw must be durable before validation"))?;
        if stored != *receipt {
            return Err(conflict("ASR validation belongs to another raw receipt"));
        }
        if accepted {
            if receipt.window.index >= journal.cursor.next_index {
                return Err(corrupt("accepted ASR chunk lies beyond cursor"));
            }
            tx.commit().map_err(io)?;
            return Ok(journal.cursor);
        }
        if journal.manifest.is_some()
            || journal.cursor.revision != revision
            || journal.cursor.next_index != receipt.window.index
            || journal.cursor.next_frame != receipt.window.start_frame
            || journal.cursor.chain_hash != receipt.previous_chain_hash
        {
            return Err(conflict("ASR cursor compare-and-swap failed"));
        }
        let next = AsrChunkCursor {
            next_index: journal.cursor.next_index + 1,
            next_frame: receipt.window.end_frame,
            chain_hash: receipt.chain_hash.clone(),
            revision: revision + 1,
        };
        next.validate(&journal.plan).map_err(corrupt)?;
        let changed=tx.execute("UPDATE asr_plans SET next_index=?1,next_frame=?2,chain_hash=?3,revision=?4 WHERE plan_id=?5 AND revision=?6",params![next.next_index,next.next_frame,next.chain_hash,next.revision,receipt.plan_id,revision]).map_err(io)?;
        if changed != 1 {
            return Err(conflict("ASR cursor compare-and-swap failed"));
        }
        tx.execute(
            "UPDATE asr_chunks SET accepted=1 WHERE plan_id=?1 AND chunk_index=?2 AND accepted=0",
            params![receipt.plan_id, receipt.window.index],
        )
        .map_err(io)?;
        tx.commit().map_err(io)?;
        Ok(next)
    }
    fn raw_chunk(
        &self,
        plan_id: &str,
        index: u64,
    ) -> Result<Option<(AsrChunkRawReceipt, Vec<u8>)>, StorageError> {
        let connection = self.lock()?;
        let Some(journal) = journal(&connection, plan_id)? else {
            return Ok(None);
        };
        Ok(chunk(&connection, &journal.plan, index)?.map(|(r, b, _)| (r, b)))
    }
    fn finish_manifest(
        &self,
        key: &NativeStageKey,
        revision: u64,
        proof: &CompleteChainProof,
    ) -> Result<AsrChunkManifest, StorageError> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        let journal = journal(&tx, proof.plan_id())?.ok_or_else(|| conflict("ASR plan missing"))?;
        execution(&tx, key, &journal.plan, true)?;
        if proof.cursor() != &journal.cursor || revision != journal.cursor.revision {
            return Err(conflict("ASR complete proof cursor changed"));
        }
        let expected = expected_manifest(&journal.plan, &journal.cursor)?;
        if let Some(saved) = journal.manifest {
            tx.commit().map_err(io)?;
            return Ok(saved);
        }
        // One bounded raw chunk at a time, once at finalization. No accumulated
        // subtitle JSON or repeated hashing/copying of the growing prefix.
        let mut previous = journal.plan.id().map_err(corrupt)?;
        for index in 0..journal.cursor.next_index {
            let (receipt, _, accepted) = chunk(&tx, &journal.plan, index)?
                .ok_or_else(|| corrupt("ASR complete chain has a hole"))?;
            if !accepted || receipt.previous_chain_hash != previous {
                return Err(corrupt(
                    "ASR complete chain is not contiguous and validated",
                ));
            }
            previous = receipt.chain_hash;
        }
        if previous != journal.cursor.chain_hash {
            return Err(corrupt("ASR complete chain head mismatch"));
        }
        let bytes = serde_json::to_vec(&expected).map_err(corrupt)?;
        tx.execute(
            "UPDATE asr_plans SET manifest=?1,manifest_hash=?2 WHERE plan_id=?3 AND revision=?4",
            params![bytes, content_hash(&bytes), proof.plan_id(), revision],
        )
        .map_err(io)?;
        tx.commit().map_err(io)?;
        Ok(expected)
    }
}
