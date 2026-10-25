//! Trusted local stage CAS. The repository verifies ownership, never JNI exit.
use super::*;
use linewise_core::{
    native_stage::{
        transition, NativePermitReclaimProof, NativeStageArtifact, NativeStageEvent,
        NativeStageKey, NativeStageKind, NativeStageRecord, NativeStageRequest, NativeStageState,
        NativeStopProof, NativeStopReceipt,
    },
    ports::NativeStageRepo,
    processing_queue::WorkerLease,
};
use rusqlite::TransactionBehavior;

fn conflict(message: &str) -> StorageError {
    StorageError::Conflict(message.into())
}
fn state(value: NativeStageState) -> Result<String, StorageError> {
    serde_json::to_value(value)
        .map_err(corrupt)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| corrupt("invalid native stage state"))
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
        return Err(conflict("native stage worker term changed"));
    }
    Ok(())
}
struct Job {
    owner: Option<String>,
    term: Option<u64>,
    generation: u64,
    state: String,
    cancelled: bool,
}
impl Job {
    fn executing(&self) -> bool {
        matches!(self.state.as_str(), "active" | "restoring" | "cancelling")
    }
    fn matches(&self, worker: &WorkerLease, generation: u64) -> bool {
        self.owner.as_deref() == Some(worker.owner_id.as_str())
            && self.term == Some(worker.term)
            && self.generation == generation
    }
}
fn job(tx: &Transaction<'_>, id: &str) -> Result<Job, StorageError> {
    tx.query_row("SELECT owner_id,owner_term,generation,state,cancel_requested FROM processing_jobs WHERE request_id=?1",
        [id],|r| Ok(Job { owner:r.get(0)?,term:r.get(1)?,generation:r.get(2)?,state:r.get(3)?,cancelled:r.get(4)? }))
        .optional().map_err(io)?.ok_or_else(|| conflict("native stage queue job missing"))
}
struct Stored {
    bytes: Vec<u8>,
    hash: String,
    id: String,
    stage: String,
    attempt: u64,
    generation: u64,
    owner: String,
    term: u64,
    state: String,
    revision: u64,
    raw: Option<Vec<u8>>,
    raw_hash: Option<String>,
    output: String,
}
pub(super) type StageWithRaw = (NativeStageRecord, Option<Vec<u8>>);
const COLUMNS: &str = "record,record_hash,request_id,stage_id,attempt,generation,owner_id,owner_term,state,revision,raw,raw_hash,output_path";
fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Stored> {
    Ok(Stored {
        bytes: r.get(0)?,
        hash: r.get(1)?,
        id: r.get(2)?,
        stage: r.get(3)?,
        attempt: r.get(4)?,
        generation: r.get(5)?,
        owner: r.get(6)?,
        term: r.get(7)?,
        state: r.get(8)?,
        revision: r.get(9)?,
        raw: r.get(10)?,
        raw_hash: r.get(11)?,
        output: r.get(12)?,
    })
}
fn decode(stored: Stored) -> Result<StageWithRaw, StorageError> {
    if content_hash(&stored.bytes) != stored.hash {
        return Err(corrupt("native stage checksum mismatch"));
    }
    let value: NativeStageRecord = serde_json::from_slice(&stored.bytes).map_err(corrupt)?;
    value.validate().map_err(corrupt)?;
    if value.key.request_id != stored.id
        || value.key.stage_id != stored.stage
        || value.key.attempt != stored.attempt
        || value.key.generation != stored.generation
        || value.key.worker.owner_id != stored.owner
        || value.key.worker.term != stored.term
        || state(value.state)? != stored.state
        || value.revision != stored.revision
        || value.output_path != stored.output
    {
        return Err(corrupt("native stage normalized identity mismatch"));
    }
    match (
        &value.artifact,
        value.request.operation.kind(),
        &stored.raw,
        &stored.raw_hash,
    ) {
        (
            Some(artifact),
            NativeStageKind::Transcribe | NativeStageKind::Align,
            Some(raw),
            Some(hash),
        ) if content_hash(raw) == *hash
            && artifact.file.sha256 == *hash
            && artifact.file.byte_len == raw.len() as u64 => {}
        (None, _, None, None) | (Some(_), NativeStageKind::Decode, None, None) => {}
        _ => return Err(corrupt("native raw artifact checksum mismatch")),
    }
    Ok((value, stored.raw))
}
pub(super) fn read(
    connection: &Connection,
    key: &NativeStageKey,
) -> Result<Option<StageWithRaw>, StorageError> {
    let value = connection.query_row(&format!("SELECT {COLUMNS} FROM native_stages WHERE request_id=?1 AND stage_id=?2 AND attempt=?3"),
        params![key.request_id,key.stage_id,key.attempt],row).optional().map_err(io)?.map(decode).transpose()?;
    if value.as_ref().is_some_and(|(v, _)| v.key != *key) {
        return Err(conflict("native permit identity changed"));
    }
    Ok(value)
}
pub(super) fn save(
    tx: &Transaction<'_>,
    old: &NativeStageRecord,
    next: &mut NativeStageRecord,
    raw: Option<&[u8]>,
) -> Result<(), StorageError> {
    next.revision = old
        .revision
        .checked_add(1)
        .filter(|n| *n <= i64::MAX as u64)
        .ok_or_else(|| corrupt("native stage revision exhausted"))?;
    next.validate().map_err(corrupt)?;
    let bytes = serde_json::to_vec(next).map_err(corrupt)?;
    let count=tx.execute("UPDATE native_stages SET state=?1,revision=?2,record=?3,record_hash=?4,raw=?5,raw_hash=?6 WHERE request_id=?7 AND stage_id=?8 AND attempt=?9 AND revision=?10 AND generation=?11 AND owner_id=?12 AND owner_term=?13",
        params![state(next.state)?,next.revision,bytes,content_hash(&bytes),raw,raw.map(content_hash),old.key.request_id,old.key.stage_id,old.key.attempt,old.revision,old.key.generation,old.key.worker.owner_id,old.key.worker.term]).map_err(io)?;
    if count != 1 {
        return Err(conflict("native stage compare-and-swap failed"));
    }
    Ok(())
}
pub(super) fn assert_chunk_execution(
    tx: &Transaction<'_>,
    key: &NativeStageKey,
    allow_cancelled: bool,
) -> Result<NativeStageRecord, StorageError> {
    if !key.validate() {
        return Err(conflict("invalid local execution key"));
    }
    assert_worker(tx, &key.worker)?;
    let job = job(tx, &key.request_id)?;
    if !job.matches(&key.worker, key.generation)
        || !job.executing()
        || (!allow_cancelled && job.cancelled)
    {
        return Err(conflict(
            "local execution worker/generation changed or cancelled",
        ));
    }
    Ok(read(tx, key)?
        .ok_or_else(|| conflict("local execution missing"))?
        .0)
}
impl SqliteStores {
    fn mutate_native<F>(
        &self,
        key: &NativeStageKey,
        revision: u64,
        mutation: F,
    ) -> Result<NativeStageRecord, StorageError>
    where
        F: FnOnce(
            &Job,
            &NativeStageRecord,
            Option<&[u8]>,
        ) -> Result<(NativeStageRecord, Option<Vec<u8>>), StorageError>,
    {
        if !key.validate() {
            return Err(conflict("invalid native stage key"));
        }
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        assert_worker(&tx, &key.worker)?;
        let job = job(&tx, &key.request_id)?;
        if !job.matches(&key.worker, key.generation) {
            return Err(conflict("native stage job generation changed"));
        }
        let (old, raw) = read(&tx, key)?.ok_or_else(|| conflict("native stage missing"))?;
        let (mut next, next_raw) = mutation(&job, &old, raw.as_deref())?;
        if old != next || raw != next_raw {
            if old.revision != revision || !job.executing() {
                return Err(conflict("native stage revision or execution state changed"));
            }
            save(&tx, &old, &mut next, next_raw.as_deref())?;
        } else if revision > old.revision {
            return Err(conflict("native stage revision is from the future"));
        }
        tx.commit().map_err(io)?;
        Ok(next)
    }
}
impl NativeStageRepo for SqliteStores {
    fn bind_alignment_model(
        &self,
        request_id: &str,
        envelope: &str,
        binding: &linewise_core::native_stage::NativeAlignmentBinding,
    ) -> Result<linewise_core::native_stage::NativeAlignmentBinding, StorageError> {
        if !binding.validate() {
            return Err(corrupt("invalid native alignment binding"));
        }
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        let accepted: Option<String> = tx
            .query_row(
                "SELECT envelope_hash FROM file_commands WHERE request_id=?1",
                [request_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        if accepted.as_deref() != Some(envelope) {
            return Err(conflict("alignment input envelope changed"));
        }
        let unavailable: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM native_alignment_models WHERE request_id=?1 AND unavailable_reason IS NOT NULL)", [request_id], |r| r.get(0)).map_err(io)?;
        if unavailable {
            return Err(conflict(
                "alignment unavailable admission cannot change model",
            ));
        }
        let bytes = serde_json::to_vec(binding).map_err(corrupt)?;
        let old: Option<(String, Vec<u8>, String)> = tx.query_row("SELECT envelope,binding,binding_hash FROM native_alignment_models WHERE request_id=?1", [request_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(io)?;
        if let Some((old_envelope, old_bytes, old_hash)) = old {
            if content_hash(&old_bytes) != old_hash {
                return Err(corrupt("alignment binding checksum mismatch"));
            }
            if old_envelope != envelope || old_bytes != bytes {
                return Err(conflict("alignment model or recipe changed"));
            }
        } else {
            tx.execute("INSERT INTO native_alignment_models(request_id,envelope,binding,binding_hash) VALUES(?1,?2,?3,?4)", params![request_id,envelope,bytes,content_hash(&bytes)]).map_err(io)?;
        }
        tx.commit().map_err(io)?;
        Ok(binding.clone())
    }
    fn alignment_model(
        &self,
        request_id: &str,
    ) -> Result<Option<linewise_core::native_stage::NativeAlignmentBinding>, StorageError> {
        let connection = self.lock()?;
        let row: Option<(Vec<u8>,String,String,String)> = connection.query_row("SELECT a.binding,a.binding_hash,a.envelope,f.envelope_hash FROM native_alignment_models a JOIN file_commands f ON f.request_id=a.request_id WHERE a.request_id=?1 AND a.binding IS NOT NULL", [request_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(io)?;
        row.map(|(bytes, hash, envelope, accepted)| {
            if content_hash(&bytes) != hash || envelope != accepted {
                return Err(corrupt("alignment binding checksum or envelope mismatch"));
            }
            let value: linewise_core::native_stage::NativeAlignmentBinding =
                serde_json::from_slice(&bytes).map_err(corrupt)?;
            if !value.validate() {
                return Err(corrupt("invalid native alignment binding"));
            }
            Ok(value)
        })
        .transpose()
    }
    fn bind_alignment_unavailable(
        &self,
        request_id: &str,
        envelope: &str,
        reason: &str,
    ) -> Result<(), StorageError> {
        if !matches!(
            reason,
            "missing_audio"
                | "language_not_installed"
                | "alignment_model_unavailable"
                | "alignment_runtime_unavailable"
        ) {
            return Err(corrupt("invalid alignment unavailable reason"));
        }
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        let accepted: Option<String> = tx
            .query_row(
                "SELECT envelope_hash FROM file_commands WHERE request_id=?1",
                [request_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        if accepted.as_deref() != Some(envelope) {
            return Err(conflict("alignment input envelope changed"));
        }
        let old: Option<(String,Option<String>)> = tx.query_row("SELECT envelope,unavailable_reason FROM native_alignment_models WHERE request_id=?1", [request_id], |r| Ok((r.get(0)?,r.get(1)?))).optional().map_err(io)?;
        if let Some((old_envelope, old_reason)) = old {
            if old_envelope != envelope || old_reason.as_deref() != Some(reason) {
                return Err(conflict("alignment admission cannot change capability"));
            }
        } else {
            tx.execute("INSERT INTO native_alignment_models(request_id,envelope,unavailable_reason) VALUES(?1,?2,?3)",params![request_id,envelope,reason]).map_err(io)?;
        }
        tx.commit().map_err(io)
    }
    fn alignment_unavailable(&self, request_id: &str) -> Result<Option<String>, StorageError> {
        let connection = self.lock()?;
        connection.query_row("SELECT a.unavailable_reason FROM native_alignment_models a JOIN file_commands f ON f.request_id=a.request_id WHERE a.request_id=?1 AND a.envelope=f.envelope_hash AND a.unavailable_reason IS NOT NULL",[request_id],|r|r.get(0)).optional().map_err(io)
    }
    fn bind_execution_process(
        &self,
        key: &NativeStageKey,
        revision: u64,
        processes: &linewise_core::native_stage::NativeExecutionProcesses,
    ) -> Result<NativeStageRecord, StorageError> {
        super::native_processes::bind(self, key, revision, processes)
    }
    fn execution_process(
        &self,
        key: &NativeStageKey,
    ) -> Result<Option<linewise_core::native_stage::NativeExecutionProcesses>, StorageError> {
        let connection = self.lock()?;
        if read(&connection, key)?.is_none() {
            return Ok(None);
        }
        super::native_processes::read(&connection, key)
    }
    fn reconcile_process_death(
        &self,
        key: &NativeStageKey,
        revision: u64,
        worker: &WorkerLease,
        proof: &linewise_core::native_stage::NativeProcessDeathProof,
    ) -> Result<NativeStageRecord, StorageError> {
        super::native_processes::reconcile(self, key, revision, worker, proof)
    }
    fn permit(
        &self,
        worker: &WorkerLease,
        request_id: &str,
        generation: u64,
        request: &NativeStageRequest,
        broker_session: &str,
        output_path: &str,
    ) -> Result<NativeStageRecord, StorageError> {
        request.validate().map_err(corrupt)?;
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        assert_worker(&tx, worker)?;
        let job = job(&tx, request_id)?;
        if !job.matches(worker, generation)
            || !matches!(job.state.as_str(), "active" | "restoring")
            || job.cancelled
        {
            return Err(conflict(
                "native permit requires the current uncancelled active job",
            ));
        }
        let old=tx.query_row(&format!("SELECT {COLUMNS} FROM native_stages WHERE request_id=?1 AND stage_id=?2 ORDER BY attempt DESC LIMIT 1"),
            params![request_id,request.stage_id],row).optional().map_err(io)?.map(decode).transpose()?.map(|(v,_)|v);
        if let Some(old) = &old {
            if old.request != *request {
                return Err(conflict("native stage logical request changed"));
            }
            if old.key.worker == *worker
                && old.key.generation == generation
                && old.key.broker_session == broker_session
                && old.output_path == output_path
            {
                tx.commit().map_err(io)?;
                return Ok(old.clone());
            }
            if old.state != NativeStageState::Stopped || old.artifact.is_some() {
                return Err(conflict(
                    "native stage has an unresolved execution or reusable artifact",
                ));
            }
        }
        let key = NativeStageKey {
            request_id: request_id.into(),
            worker: worker.clone(),
            generation,
            stage_id: request.stage_id.clone(),
            attempt: old
                .as_ref()
                .map_or(Some(1), |v| v.key.attempt.checked_add(1))
                .filter(|v| *v <= i64::MAX as u64)
                .ok_or_else(|| corrupt("native stage attempt exhausted"))?,
            request_hash: request.request_hash.clone(),
            broker_session: broker_session.into(),
        };
        let value = NativeStageRecord {
            key,
            request: request.clone(),
            output_path: output_path.into(),
            state: NativeStageState::Permitted,
            revision: 0,
            cancel_requested: false,
            artifact: None,
            stop: None,
        };
        value.validate().map_err(corrupt)?;
        let overwrites_input = match &request.operation {
            linewise_core::native_stage::NativeStageOperation::AcousticOnly {
                pcm,
                acoustic,
                ..
            } => pcm.path == output_path || acoustic.model.path == output_path,
            linewise_core::native_stage::NativeStageOperation::Decode { source } => {
                source.path == output_path
            }
            linewise_core::native_stage::NativeStageOperation::Transcribe {
                pcm, model, ..
            } => pcm.path == output_path || model.path == output_path,
            linewise_core::native_stage::NativeStageOperation::Align {
                pcm,
                model,
                acoustic,
                ..
            } => {
                pcm.path == output_path
                    || model.path == output_path
                    || acoustic
                        .as_ref()
                        .is_some_and(|a| a.model.path == output_path)
            }
        };
        if overwrites_input {
            return Err(conflict("native output must not overwrite an input"));
        }
        let busy: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM native_stages WHERE state!='stopped')",
                [],
                |r| r.get(0),
            )
            .map_err(io)?;
        if busy {
            return Err(conflict("previous native execution stop not confirmed"));
        }
        let bytes = serde_json::to_vec(&value).map_err(corrupt)?;
        tx.execute("INSERT INTO native_stages(request_id,stage_id,attempt,generation,owner_id,owner_term,state,revision,record,record_hash,output_path) VALUES(?1,?2,?3,?4,?5,?6,'permitted',0,?7,?8,?9)",
            params![request_id,request.stage_id,value.key.attempt,generation,worker.owner_id,worker.term,bytes,content_hash(&bytes),output_path]).map_err(io)?;
        tx.commit().map_err(io)?;
        Ok(value)
    }
    fn get(&self, key: &NativeStageKey) -> Result<Option<NativeStageRecord>, StorageError> {
        let connection = self.lock()?;
        read(&connection, key).map(|v| v.map(|(r, _)| r))
    }
    fn list_for_job(&self, request_id: &str) -> Result<Vec<NativeStageRecord>, StorageError> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare(&format!(
                "SELECT {COLUMNS} FROM native_stages WHERE request_id=?1 ORDER BY stage_id,attempt"
            ))
            .map_err(io)?;
        let values = statement
            .query_map([request_id], row)
            .map_err(io)?
            .map(|r| decode(r.map_err(io)?).map(|(v, _)| v))
            .collect();
        values
    }
    fn mark_running(
        &self,
        key: &NativeStageKey,
        revision: u64,
    ) -> Result<NativeStageRecord, StorageError> {
        self.mutate_native(key, revision, |job, old, raw| {
            if job.cancelled || old.cancel_requested {
                return Err(conflict("native start cancelled before execution"));
            }
            let mut next = old.clone();
            if old.state != NativeStageState::Running {
                next.state = transition(old.state, NativeStageEvent::Start).map_err(conflict)?;
            }
            Ok((next, raw.map(<[u8]>::to_vec)))
        })
    }
    fn request_cancel(
        &self,
        key: &NativeStageKey,
        revision: u64,
    ) -> Result<NativeStageRecord, StorageError> {
        self.mutate_native(key, revision, |job, old, raw| {
            if !job.cancelled {
                return Err(conflict(
                    "cancel the persistent queue job before forwarding native cancel",
                ));
            }
            let mut next = old.clone();
            if !old.cancel_requested {
                next.state = transition(old.state, NativeStageEvent::Cancel).map_err(conflict)?;
                next.cancel_requested = true;
            }
            Ok((next, raw.map(<[u8]>::to_vec)))
        })
    }
    fn persist_artifact(
        &self,
        key: &NativeStageKey,
        revision: u64,
        artifact: &NativeStageArtifact,
        raw: Option<&[u8]>,
    ) -> Result<NativeStageRecord, StorageError> {
        if !artifact.file.validate() {
            return Err(corrupt("invalid native artifact"));
        }
        self.mutate_native(key, revision, |_, old, saved_raw| {
            if artifact.file.path != old.output_path {
                return Err(conflict("native artifact is outside its reserved output"));
            }
            match (old.request.operation.kind(), raw) {
                (NativeStageKind::Transcribe | NativeStageKind::Align, Some(bytes))
                    if artifact.file.byte_len == bytes.len() as u64
                        && artifact.file.sha256 == content_hash(bytes) => {}
                (NativeStageKind::Decode, None) => {}
                _ => {
                    return Err(conflict(
                        "native raw bytes do not prove the complete artifact",
                    ))
                }
            }
            if let Some(saved) = &old.artifact {
                if saved != artifact || saved_raw != raw {
                    return Err(conflict("immutable native artifact changed"));
                }
                return Ok((old.clone(), saved_raw.map(<[u8]>::to_vec)));
            }
            let mut next = old.clone();
            next.state =
                transition(old.state, NativeStageEvent::PersistArtifact).map_err(conflict)?;
            next.artifact = Some(artifact.clone());
            Ok((next, raw.map(<[u8]>::to_vec)))
        })
    }
    fn recover_stopped_artifact(
        &self,
        old_key: &NativeStageKey,
        expected_revision: u64,
        current_worker: &WorkerLease,
        artifact: &NativeStageArtifact,
        raw: Option<&[u8]>,
    ) -> Result<NativeStageRecord, StorageError> {
        if !old_key.validate() || !artifact.file.validate() {
            return Err(conflict("invalid recovered native artifact identity"));
        }
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        assert_worker(&tx, current_worker)?;
        let current_job = job(&tx, &old_key.request_id)?;
        if !current_job.executing()
            || !current_job.matches(current_worker, current_job.generation)
            || current_job.generation < old_key.generation
            || (current_job.generation == old_key.generation && *current_worker != old_key.worker)
        {
            return Err(conflict(
                "recovered artifact requires the current executing job owner",
            ));
        }
        let (old, saved_raw) =
            read(&tx, old_key)?.ok_or_else(|| conflict("old native execution missing"))?;
        if old.state != NativeStageState::Stopped
            || old.stop.as_ref().map(|stop| &stop.key) != Some(old_key)
            || super::native_processes::read(&tx, old_key)?.is_none()
        {
            return Err(conflict(
                "recovered artifact requires a stopped bound execution",
            ));
        }
        if artifact.file.path != old.output_path {
            return Err(conflict(
                "recovered artifact is outside the original reserved output",
            ));
        }
        match (old.request.operation.kind(), raw) {
            (NativeStageKind::Transcribe | NativeStageKind::Align, Some(bytes))
                if artifact.file.byte_len == bytes.len() as u64
                    && artifact.file.sha256 == content_hash(bytes) => {}
            (NativeStageKind::Decode, None) => {}
            _ => {
                return Err(conflict(
                    "recovered raw bytes do not prove the complete artifact",
                ))
            }
        }
        if let Some(saved) = &old.artifact {
            if saved != artifact || saved_raw.as_deref() != raw {
                return Err(conflict("immutable recovered native artifact changed"));
            }
            // Lost DB ACK replay is read-only. A future revision is never valid.
            if expected_revision > old.revision {
                return Err(conflict("recovered native revision is from the future"));
            }
            tx.commit().map_err(io)?;
            return Ok(old);
        }
        if old.revision != expected_revision {
            return Err(conflict("recovered native artifact revision changed"));
        }
        let mut next = old.clone();
        next.artifact = Some(artifact.clone());
        // Preserve OLD key/worker/generation/state/stop. This transaction only
        // closes the immutable-file/DB gap and grants no new execution rights.
        save(&tx, &old, &mut next, raw)?;
        tx.commit().map_err(io)?;
        Ok(next)
    }
    fn acknowledge_stop(
        &self,
        key: &NativeStageKey,
        revision: u64,
        proof: &NativeStopProof,
    ) -> Result<NativeStageRecord, StorageError> {
        if proof.key() != key {
            return Err(conflict("native exit proof belongs to another permit"));
        }
        self.mutate_native(key, revision, |_, old, raw| {
            let mut next = old.clone();
            if old.stop.is_none() {
                next.state =
                    transition(old.state, NativeStageEvent::ConfirmStop).map_err(conflict)?;
                next.stop = Some(NativeStopReceipt { key: key.clone() });
            }
            Ok((next, raw.map(<[u8]>::to_vec)))
        })
    }
    fn reclaim_unstarted(
        &self,
        key: &NativeStageKey,
        revision: u64,
        proof: &NativePermitReclaimProof,
    ) -> Result<NativeStageRecord, StorageError> {
        if proof.key() != key {
            return Err(conflict("native reclaim proof belongs to another permit"));
        }
        self.mutate_native(key, revision, |job, old, raw| {
            if old.revision != revision
                || old.state != NativeStageState::Permitted
                || old.artifact.is_some()
                || raw.is_some()
                || old.stop.is_some()
            {
                return Err(conflict("only the exact unstarted permit can be reclaimed"));
            }
            let mut next = old.clone();
            next.state =
                transition(old.state, NativeStageEvent::ReclaimUnstarted).map_err(conflict)?;
            next.cancel_requested |= job.cancelled;
            next.stop = Some(NativeStopReceipt { key: key.clone() });
            Ok((next, None))
        })
    }
    fn recover(&self, worker: &WorkerLease) -> Result<Vec<NativeStageRecord>, StorageError> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(io)?;
        assert_worker(&tx, worker)?;
        let records = {
            let mut statement = tx
                .prepare(&format!(
                    "SELECT {COLUMNS} FROM native_stages WHERE state!='stopped'"
                ))
                .map_err(io)?;
            let values = statement
                .query_map([], row)
                .map_err(io)?
                .map(|r| decode(r.map_err(io)?))
                .collect::<Result<Vec<_>, _>>()?;
            values
        };
        let mut changed = vec![];
        for (old, raw) in records {
            if old.key.worker == *worker {
                return Err(conflict(
                    "cannot recover the current native worker's live permit",
                ));
            }
            if old.state == NativeStageState::Interrupted {
                changed.push(old);
                continue;
            }
            let mut next = old.clone();
            next.state = transition(old.state, NativeStageEvent::Recover).map_err(conflict)?;
            save(&tx, &old, &mut next, raw.as_deref())?;
            changed.push(next);
        }
        tx.commit().map_err(io)?;
        Ok(changed)
    }
    fn raw(&self, key: &NativeStageKey) -> Result<Option<Vec<u8>>, StorageError> {
        let connection = self.lock()?;
        Ok(read(&connection, key)?.and_then(|(_, raw)| raw))
    }
}
