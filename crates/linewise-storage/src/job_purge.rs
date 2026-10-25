//! Retire queue records independently of reusable execution evidence. Only the
//! UUID tombstone survives in the identity registry; cleanup paths are separate
//! temporary work items, removed after filesystem acknowledgement.
use super::*;
use linewise_core::{
    native_stage::{NativeStageOperation, NativeStageRecord, NativeStageState},
    processing_queue::{JobCleanupFile, JobPurgePlan},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn is_deleted(connection: &Connection, key: &str) -> Result<bool, StorageError> {
    connection.query_row("SELECT EXISTS(SELECT 1 FROM processing_request_identities WHERE request_id=?1 AND deleted=1)",[key],|row|row.get(0)).map_err(io)
}
pub(super) fn assert_not_deleted(connection: &Connection, key: &str) -> Result<(), StorageError> {
    if is_deleted(connection, key)? {
        return Err(StorageError::Conflict("metadata.job_deleted".into()));
    }
    Ok(())
}
fn retained_evidence(connection: &Connection, key: &str) -> Result<bool, StorageError> {
    // Ordinary provider tasks predate an outer-command ownership map. Never
    // infer exclusivity from their content hash or delete a shared cache hit.
    connection.query_row("SELECT EXISTS(SELECT 1 FROM tasks) OR EXISTS(SELECT 1 FROM native_stages WHERE request_id=?1) OR EXISTS(SELECT 1 FROM asr_plans WHERE request_id=?1) OR EXISTS(SELECT 1 FROM sentence_timing_confirmations WHERE source_request_id=?1)",[key],|row|row.get(0)).map_err(io)
}
fn stage_rows(connection: &Connection, key: &str) -> Result<Vec<NativeStageRecord>, StorageError> {
    let mut query=connection.prepare("SELECT stage_id,attempt,record FROM native_stages WHERE request_id=?1 ORDER BY stage_id,attempt").map_err(io)?;
    let rows = query
        .query_map([key], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, u64>(1)?,
                row.get::<_, Vec<u8>>(2)?,
            ))
        })
        .map_err(io)?;
    let mut stages = Vec::new();
    for row in rows {
        let (stage, attempt, bytes) = row.map_err(io)?;
        let candidate: NativeStageRecord = serde_json::from_slice(&bytes).map_err(corrupt)?;
        if candidate.key.request_id != key
            || candidate.key.stage_id != stage
            || candidate.key.attempt != attempt
        {
            return Err(corrupt("purge native identity mismatch"));
        }
        // The shared reader verifies checksum, normalized columns, raw artifact
        // and the persisted stop receipt; SQL state alone is not exit proof.
        let (verified, _) = super::native_stage::read(connection, &candidate.key)?
            .ok_or_else(|| corrupt("purge native evidence disappeared"))?;
        if verified.state != NativeStageState::Stopped {
            return Err(StorageError::Conflict("metadata.job_not_stopped".into()));
        }
        stages.push(verified);
    }
    Ok(stages)
}
fn own_candidate(path: &str, root: &Path, set: &mut BTreeMap<String, String>) {
    // Filesystem canonicalization and aliases are checked by bootstrap. This
    // only admits explicit app-owned paths; original sources/models stay out.
    if Path::new(path).is_absolute() && Path::new(path).starts_with(root) {
        set.entry(path.into())
            .or_insert_with(|| root.to_string_lossy().into_owned());
    }
}
pub(super) fn plan(connection: &Connection, key: &str) -> Result<JobPurgePlan, StorageError> {
    let mut query = connection
        .prepare("SELECT path,owned_root FROM job_purge_cleanup WHERE request_id=?1 ORDER BY path")
        .map_err(io)?;
    let files = query
        .query_map([key], |row| {
            Ok(JobCleanupFile {
                path: row.get(0)?,
                owned_root: row.get(1)?,
            })
        })
        .map_err(io)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(io)?;
    Ok(JobPurgePlan {
        request_id: key.into(),
        retained_shared_evidence: retained_evidence(connection, key)?,
        cleanup_files: files,
    })
}
pub(super) fn purge(
    stores: &SqliteStores,
    key: &str,
    revision: u64,
) -> Result<JobPurgePlan, StorageError> {
    if !linewise_core::execution::valid_request_id(key) {
        return Err(corrupt("request UUID v7 required"));
    }
    let mut connection = stores.lock()?;
    let tx = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(io)?;
    let result = purge_in_transaction(stores, &tx, key, revision)?;
    tx.commit().map_err(io)?;
    Ok(result)
}
pub(super) fn purge_in_transaction(
    stores: &SqliteStores,
    tx: &Transaction<'_>,
    key: &str,
    revision: u64,
) -> Result<JobPurgePlan, StorageError> {
    if is_deleted(tx, key)? {
        return plan(tx, key);
    }
    let current: Option<(String, u64)> = tx
        .query_row(
            "SELECT state,revision FROM processing_jobs WHERE request_id=?1",
            [key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(io)?;
    let (state, current_revision) =
        current.ok_or_else(|| StorageError::Conflict("metadata.job_not_found".into()))?;
    if !matches!(state.as_str(), "completed" | "cancelled") {
        return Err(StorageError::Conflict("metadata.job_not_stopped".into()));
    }
    if current_revision != revision {
        return Err(StorageError::Conflict("queue revision changed".into()));
    }
    let stages = stage_rows(tx, key)?;
    let mut candidates = BTreeMap::new();
    let input: Option<(Option<Vec<u8>>, Option<String>)> = tx
        .query_row(
            "SELECT manifest,manifest_hash FROM file_commands WHERE request_id=?1",
            [key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(io)?;
    if let Some((bytes, hash)) = input {
        if let Some(input) = super::file_commands::manifest(bytes, hash)? {
            for (role, file) in input.inputs {
                if !role.contains("model") {
                    if let Some(file) = file {
                        own_candidate(&file.path, &stores.input_root, &mut candidates);
                    }
                }
            }
        }
    }
    for stage in &stages {
        // The driver reserves each exact output in a freshly created, private
        // native-stage directory. Its verified stopped record is explicit
        // ownership, even when a configured job root is outside input_root.
        // Do not infer ownership of arbitrary source/PCM/model inputs here.
        let output = Path::new(&stage.output_path);
        if output.is_absolute() {
            if let Some(parent) = output.parent() {
                candidates
                    .entry(stage.output_path.clone())
                    .or_insert_with(|| parent.to_string_lossy().into_owned());
            }
        }
        match &stage.request.operation {
            NativeStageOperation::Decode { source } => {
                own_candidate(&source.path, &stores.input_root, &mut candidates)
            }
            NativeStageOperation::Transcribe { pcm, .. }
            | NativeStageOperation::Align { pcm, .. }
            | NativeStageOperation::AcousticOnly { pcm, .. } => {
                own_candidate(&pcm.path, &stores.input_root, &mut candidates)
            }
        }
    }
    if tx
        .execute(
            "UPDATE processing_request_identities SET deleted=1 WHERE request_id=?1 AND deleted=0",
            [key],
        )
        .map_err(io)?
        != 1
    {
        return Err(corrupt("purge request identity missing"));
    }
    for (path, owned_root) in candidates {
        tx.execute(
            "INSERT INTO job_purge_cleanup(request_id,path,owned_root) VALUES(?1,?2,?3)",
            params![key, path, owned_root],
        )
        .map_err(io)?;
    }
    super::text_failure_resolution::purge_parent(tx, key)?;
    // Remove only this terminal command's presentation/body/result/diagnostic
    // records. Course, learning, human decisions and shared caches are separate.
    for table in [
        "native_alignment_models",
        "file_commands",
        "processing_commands",
        "idempotency_keys",
        "processing_job_metadata",
    ] {
        let column = if table == "idempotency_keys" {
            "key"
        } else {
            "request_id"
        };
        tx.execute(&format!("DELETE FROM {table} WHERE {column}=?1"), [key])
            .map_err(io)?;
    }
    if tx
        .execute(
            "DELETE FROM processing_jobs WHERE request_id=?1 AND revision=?2",
            params![key, revision],
        )
        .map_err(io)?
        != 1
    {
        return Err(StorageError::Conflict("queue revision changed".into()));
    }
    let result = plan(tx, key)?;
    Ok(result)
}
pub(super) fn pending(connection: &Connection) -> Result<Vec<JobPurgePlan>, StorageError> {
    let mut query = connection
        .prepare("SELECT DISTINCT request_id FROM job_purge_cleanup ORDER BY request_id")
        .map_err(io)?;
    let ids = query
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(io)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(io)?;
    ids.iter().map(|key| plan(connection, key)).collect()
}
pub(super) fn finish(
    connection: &mut Connection,
    key: &str,
    paths: &[String],
) -> Result<(), StorageError> {
    let tx = connection.transaction().map_err(io)?;
    if !is_deleted(&tx, key)? {
        return Err(StorageError::Conflict("metadata.job_not_deleted".into()));
    }
    for path in paths {
        tx.execute(
            "DELETE FROM job_purge_cleanup WHERE request_id=?1 AND path=?2",
            params![key, path],
        )
        .map_err(io)?;
    }
    tx.commit().map_err(io)
}
pub(super) fn protected_paths(connection: &Connection) -> Result<Vec<String>, StorageError> {
    let mut protected = BTreeSet::new();
    {
        let mut query = connection
            .prepare("SELECT json FROM material_media")
            .map_err(io)?;
        let rows = query
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(io)?;
        for json in rows {
            let media: linewise_core::execution::MediaAssets =
                serde_json::from_str(&json.map_err(io)?).map_err(corrupt)?;
            validate_media_assets(&media)?;
            protected.insert(media.raw_audio_path);
            protected.insert(media.clean_audio_path);
            if let Some(source) = media.source_media_path {
                protected.insert(source);
            }
        }
    }
    {
        let mut query = connection
            .prepare("SELECT manifest,manifest_hash FROM file_commands WHERE manifest IS NOT NULL")
            .map_err(io)?;
        let rows = query
            .query_map([], |row| {
                Ok((
                    row.get::<_, Option<Vec<u8>>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                ))
            })
            .map_err(io)?;
        for row in rows {
            let (bytes, hash) = row.map_err(io)?;
            if let Some(input) = super::file_commands::manifest(bytes, hash)? {
                for file in input.inputs.into_values().flatten() {
                    protected.insert(file.path);
                }
            }
        }
    }
    {
        let mut query=connection.prepare("SELECT n.request_id,n.record,n.record_hash,COALESCE(i.deleted,0) FROM native_stages n LEFT JOIN processing_request_identities i ON i.request_id=n.request_id").map_err(io)?;
        let rows = query
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, bool>(3)?,
                ))
            })
            .map_err(io)?;
        for row in rows {
            let (key, bytes, hash, deleted) = row.map_err(io)?;
            if content_hash(&bytes) != hash {
                return Err(corrupt("cleanup native record checksum mismatch"));
            }
            let stage: NativeStageRecord = serde_json::from_slice(&bytes).map_err(corrupt)?;
            stage.validate().map_err(corrupt)?;
            if stage.key.request_id != key {
                return Err(corrupt("cleanup native record identity mismatch"));
            }
            if !deleted {
                protected.insert(stage.output_path);
            }
            match stage.request.operation {
                NativeStageOperation::AcousticOnly { pcm, acoustic, .. } => {
                    if !deleted {
                        protected.insert(pcm.path);
                    }
                    protected.insert(acoustic.model.path);
                }
                NativeStageOperation::Decode { source } => {
                    if !deleted {
                        protected.insert(source.path);
                    }
                }
                NativeStageOperation::Transcribe { pcm, model, .. } => {
                    if !deleted {
                        protected.insert(pcm.path);
                    }
                    protected.insert(model.path);
                }
                NativeStageOperation::Align {
                    pcm,
                    model,
                    acoustic,
                    ..
                } => {
                    if !deleted {
                        protected.insert(pcm.path);
                    }
                    protected.insert(model.path);
                    if let Some(acoustic) = acoustic {
                        protected.insert(acoustic.model.path);
                    }
                }
            }
        }
    }
    // Stopped deleted-job stage files are not automatically protected merely
    // by archival SQLite receipts; live courses/other requests above protect
    // their actual paths. Shared raw/ASR provenance remains in SQLite unchanged.
    Ok(protected.into_iter().collect())
}
