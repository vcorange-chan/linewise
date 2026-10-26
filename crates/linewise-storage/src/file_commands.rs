use super::*;
use linewise_core::file_command::{FileCommandReceipt, FileInputManifest};

type Binding = (String, Option<String>, Option<String>, Option<Vec<u8>>);

type FileRow = (
    String,
    Option<String>,
    Option<String>,
    Option<Vec<u8>>,
    Option<String>,
    Option<Vec<u8>>,
);
pub(super) fn manifest(
    bytes: Option<Vec<u8>>,
    hash: Option<String>,
) -> Result<Option<FileInputManifest>, StorageError> {
    match (bytes, hash) {
        (None, None) => Ok(None),
        (Some(bytes), Some(hash)) if content_hash(&bytes) == hash => {
            let value: FileInputManifest = serde_json::from_slice(&bytes).map_err(corrupt)?;
            if !value.valid_extension_of(None) {
                return Err(corrupt("invalid file input manifest"));
            }
            Ok(Some(value))
        }
        _ => Err(corrupt("file input manifest checksum mismatch")),
    }
}
/// A terminal cancelled queue job with no published result no longer owns the
/// cross-UUID *active* business slot. Keep every identity/checkpoint/cache row:
/// recorded dispatch still decides whether any provider request may run again.
fn cancelled_unpublished(tx: &Transaction<'_>, key: &str) -> Result<bool, StorageError> {
    let Some(job) = super::processing_queue::read(tx, key)? else {
        return Ok(false);
    };
    if job.state != linewise_core::TaskLifecycle::Cancelled || !job.cancel_requested {
        return Ok(false);
    }
    let published: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM course_batch_production WHERE parent_request_id=?1)
             OR EXISTS(SELECT 1 FROM course_batch_publications WHERE parent_request_id=?1)
             OR EXISTS(SELECT 1 FROM processing_commands WHERE request_id=?1 AND result IS NOT NULL)
             OR EXISTS(SELECT 1 FROM file_commands WHERE request_id=?1 AND result IS NOT NULL)",
            [key],
            |row| row.get(0),
        )
        .map_err(io)?;
    if published {
        return Ok(false);
    }
    // Do not infer native exit from a lease, elapsed time, or SQL state alone.
    // Reuse the reader that verifies the record/hash and exact stop receipt.
    let records = {
        let mut statement = tx
            .prepare("SELECT record FROM native_stages WHERE request_id=?1")
            .map_err(io)?;
        let rows = statement
            .query_map([key], |row| row.get::<_, Vec<u8>>(0))
            .map_err(io)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(io)?
    };
    for bytes in records {
        let record: linewise_core::native_stage::NativeStageRecord =
            serde_json::from_slice(&bytes).map_err(corrupt)?;
        let (verified, _) = super::native_stage::read(tx, &record.key)?
            .ok_or_else(|| corrupt("cancelled processing native evidence disappeared"))?;
        if verified.state != linewise_core::native_stage::NativeStageState::Stopped {
            return Ok(false);
        }
    }
    Ok(true)
}
impl SqliteStores {
    pub(super) fn begin_command(
        &self,
        key: &str,
        fingerprint: &str,
        now: i64,
        envelope: Option<&str>,
        processing_context: Option<&str>,
    ) -> Result<IdemBegin, StorageError> {
        let mut connection = self.lock()?;
        let tx = connection.transaction().map_err(io)?;
        super::job_purge::assert_not_deleted(&tx, key)?;
        if let Some(receipt) = super::sentence_timing_confirmations::receipt(&tx, key)? {
            if envelope.is_some()
                || processing_context.is_some()
                || receipt.fingerprint != fingerprint
            {
                return Err(StorageError::Conflict(
                    "UUID belongs to an immutable sentence timing confirmation".into(),
                ));
            }
            return Ok(IdemBegin::Replayed(receipt.bytes));
        }
        let processing =
            super::processing_commands::read_processing(&tx, key, fingerprint, processing_context)?;
        let binding:Option<Binding>=tx.query_row("SELECT envelope_hash,inner_fingerprint,legacy_fingerprint,result FROM file_commands WHERE request_id=?1",[key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(io)?;
        if let Some((accepted, inner, legacy, result)) = &binding {
            if envelope.is_some_and(|hash| hash != accepted)
                || inner
                    .as_deref()
                    .or(legacy.as_deref())
                    .is_some_and(|fp| fp != fingerprint)
            {
                return Err(StorageError::Conflict(
                    "UUID reused for a different file business input".into(),
                ));
            }
            if let (Some(_), Some(bytes)) = (inner, result) {
                let result = IdemBegin::Replayed(bytes.clone());
                if processing_context.is_some() {
                    super::processing_commands::remember_processing(
                        &tx,
                        key,
                        fingerprint,
                        None,
                        &result,
                    )?;
                }
                tx.commit().map_err(io)?;
                return Ok(result);
            }
            if envelope.is_none() && !(inner.is_none() && legacy.as_deref() == Some(fingerprint)) {
                return Err(StorageError::Conflict(
                    "file command UUID requires its accepted envelope".into(),
                ));
            }
            if envelope.is_some() {
                let (bytes, hash): (Option<Vec<u8>>, Option<String>) = tx
                    .query_row(
                        "SELECT manifest,manifest_hash FROM file_commands WHERE request_id=?1",
                        [key],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .map_err(io)?;
                if !manifest(bytes, hash)?
                    .is_some_and(|m| m.sealed && m.inputs.values().any(Option::is_some))
                {
                    return Err(StorageError::Conflict(
                        "file inputs must be captured and sealed before processing".into(),
                    ));
                }
            }
        } else if envelope.is_some() {
            return Err(StorageError::Conflict(
                "file command was not accepted".into(),
            ));
        }
        if let Some(bytes) = processing
            .as_ref()
            .and_then(|receipt| receipt.result.as_ref())
        {
            if envelope.is_some() {
                tx.execute("UPDATE file_commands SET inner_fingerprint=?2,result=COALESCE(result,?3) WHERE request_id=?1",params![key,fingerprint,bytes]).map_err(io)?;
            }
            let result = IdemBegin::Replayed(bytes.clone());
            tx.commit().map_err(io)?;
            return Ok(result);
        }
        if envelope.is_some() {
            if let Some((_, None, Some(_), _)) = &binding {
                let completed: Option<Vec<u8>> = tx
                    .query_row(
                        "SELECT result FROM idempotency_keys WHERE key=?1 AND fingerprint=?2",
                        params![key, fingerprint],
                        |r| r.get::<_, Option<Vec<u8>>>(0),
                    )
                    .optional()
                    .map_err(io)?
                    .flatten();
                if let Some(bytes) = completed {
                    tx.execute("UPDATE file_commands SET inner_fingerprint=?2,result=?3 WHERE request_id=?1",params![key,fingerprint,bytes]).map_err(io)?;
                    if processing_context.is_some() {
                        super::processing_commands::remember_processing(
                            &tx,
                            key,
                            fingerprint,
                            None,
                            &IdemBegin::Replayed(bytes.clone()),
                        )?;
                    }
                    tx.commit().map_err(io)?;
                    return Ok(IdemBegin::Replayed(bytes));
                }
                return Err(StorageError::Conflict("legacy file command is incomplete; restore its original execution evidence before retrying".into()));
            }
        }
        if processing_context.is_some() && processing.is_none() {
            let legacy: Option<(String, Option<Vec<u8>>)> = tx
                .query_row(
                    "SELECT fingerprint,result FROM idempotency_keys WHERE key=?1",
                    [key],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(io)?;
            let proven_file_context = envelope.is_some()
                && binding
                    .as_ref()
                    .is_some_and(|(_, inner, _, _)| inner.as_deref() == Some(fingerprint));
            match legacy {
                Some((hash,_)) if hash != fingerprint => return Err(StorageError::Conflict("UUID reused for different legacy processing input".into())),
                Some((_,Some(bytes))) => {
                    let result = IdemBegin::Replayed(bytes);
                    super::processing_commands::remember_processing(
                        &tx,key,fingerprint,
                        None,&result,
                    )?;
                    tx.commit().map_err(io)?;
                    return Ok(result);
                }
                Some((_,None)) if !proven_file_context => return Err(StorageError::Conflict("legacy processing command has no proven service identity; restore its original execution evidence".into())),
                _ => {}
            }
        }
        tx.execute(
            "DELETE FROM idempotency_keys WHERE key=?1 AND expires_at<=?2 AND result IS NOT NULL",
            params![key, now],
        )
        .map_err(io)?;
        let old: Option<(String, Option<Vec<u8>>)> = tx
            .query_row(
                "SELECT fingerprint,result FROM idempotency_keys WHERE key=?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(io)?;
        let result = match old {
            Some((hash, _)) if hash != fingerprint => {
                return Err(StorageError::Conflict(
                    "UUID reused for different command".into(),
                ))
            }
            Some((_, Some(bytes))) => IdemBegin::Replayed(bytes),
            Some((_, None)) => IdemBegin::InProgress,
            None => {
                let pending = {
                    let mut statement = tx.prepare("SELECT key FROM idempotency_keys WHERE fingerprint=?1 AND result IS NULL AND key<>?2 ORDER BY key").map_err(io)?;
                    let rows = statement
                        .query_map(params![fingerprint, key], |row| row.get::<_, String>(0))
                        .map_err(io)?;
                    rows.collect::<Result<Vec<_>, _>>().map_err(io)?
                };
                for previous in pending {
                    if processing_context.is_some() && cancelled_unpublished(&tx, &previous)? {
                        continue;
                    }
                    return Err(StorageError::Conflict(
                        "the same input is still in progress; resume its original UUID".into(),
                    ));
                }
                tx.execute(
                    "INSERT INTO idempotency_keys(key,fingerprint,expires_at) VALUES(?1,?2,?3)",
                    params![key, fingerprint, now.saturating_add(86_400_000)],
                )
                .map_err(io)?;
                IdemBegin::Fresh
            }
        };
        if envelope.is_some() {
            let replay = match &result {
                IdemBegin::Replayed(bytes) => Some(bytes),
                _ => None,
            };
            tx.execute("UPDATE file_commands SET inner_fingerprint=?2,result=COALESCE(result,?3) WHERE request_id=?1",params![key,fingerprint,replay]).map_err(io)?;
        }
        if processing_context.is_some() {
            super::processing_commands::remember_processing(
                &tx,
                key,
                fingerprint,
                processing_context,
                &result,
            )?;
        }
        tx.commit().map_err(io)?;
        Ok(result)
    }
    pub(super) fn finish_command(
        &self,
        key: &str,
        fingerprint: &str,
        result: &[u8],
    ) -> Result<(), StorageError> {
        let mut connection = self.lock()?;
        let tx = connection.transaction().map_err(io)?;
        finish_in_transaction(&tx, key, fingerprint, result)?;
        tx.commit().map_err(io)?;
        Ok(())
    }
    pub(super) fn accept_file_command(
        &self,
        key: &str,
        envelope: &str,
        now: i64,
    ) -> Result<FileCommandReceipt, StorageError> {
        if !linewise_core::execution::valid_request_id(key)
            || envelope.len() != 64
            || !envelope.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(corrupt("invalid file command identity"));
        }
        let mut connection = self.lock()?;
        let tx = connection.transaction().map_err(io)?;
        super::job_purge::assert_not_deleted(&tx, key)?;
        if super::sentence_timing_confirmations::receipt(&tx, key)?.is_some() {
            return Err(StorageError::Conflict(
                "UUID belongs to an immutable sentence timing confirmation".into(),
            ));
        }
        if super::confirmed_timing_course::owns_uuid(&tx, key)? {
            return Err(StorageError::Conflict(
                "UUID belongs to an immutable confirmed timing course".into(),
            ));
        }
        let row:Option<FileRow>=tx.query_row("SELECT envelope_hash,inner_fingerprint,legacy_fingerprint,manifest,manifest_hash,result FROM file_commands WHERE request_id=?1",[key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).optional().map_err(io)?;
        let (input, result) = match row {
            Some((hash, _, _, _, _, _)) if hash != envelope => {
                return Err(StorageError::Conflict(
                    "UUID reused for a different file command".into(),
                ))
            }
            Some((_, inner, _, bytes, hash, result)) => {
                let input = manifest(bytes, hash)?;
                let recovered = if result.is_none() {
                    if let Some(inner) = inner {
                        tx.query_row(
                            "SELECT result FROM idempotency_keys WHERE key=?1 AND fingerprint=?2",
                            params![key, inner],
                            |r| r.get::<_, Option<Vec<u8>>>(0),
                        )
                        .optional()
                        .map_err(io)?
                        .flatten()
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(bytes) = &recovered {
                    tx.execute(
                        "UPDATE file_commands SET result=?2 WHERE request_id=?1",
                        params![key, bytes],
                    )
                    .map_err(io)?;
                }
                (input, result.or(recovered))
            }
            None => {
                let legacy: Option<String> = tx
                    .query_row(
                        "SELECT fingerprint FROM idempotency_keys WHERE key=?1",
                        [key],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(io)?;
                tx.execute("INSERT INTO file_commands(request_id,envelope_hash,legacy_fingerprint,created_at) VALUES(?1,?2,?3,?4)",params![key,envelope,legacy,now]).map_err(io)?;
                (None, None)
            }
        };
        tx.commit().map_err(io)?;
        Ok(FileCommandReceipt {
            directory: self.input_root.join(key).to_string_lossy().into_owned(),
            manifest: input,
            result,
        })
    }
    pub(super) fn persist_file_inputs(
        &self,
        key: &str,
        envelope: &str,
        expected: Option<&FileInputManifest>,
        next: &FileInputManifest,
    ) -> Result<(), StorageError> {
        if !next.valid_extension_of(expected) {
            return Err(corrupt(
                "file snapshots may only append immutable input roles",
            ));
        }
        let bytes = serde_json::to_vec(next).map_err(corrupt)?;
        if bytes.len() > 256 * 1024 {
            return Err(corrupt("file input manifest too large"));
        }
        let mut connection = self.lock()?;
        let tx = connection.transaction().map_err(io)?;
        super::job_purge::assert_not_deleted(&tx, key)?;
        let row:Option<(String,Option<Vec<u8>>,Option<String>)>=tx.query_row("SELECT envelope_hash,manifest,manifest_hash FROM file_commands WHERE request_id=?1",[key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(io)?;
        let Some((hash, old, old_hash)) = row else {
            return Err(StorageError::Conflict(
                "file command was not accepted".into(),
            ));
        };
        if hash != envelope || manifest(old, old_hash)?.as_ref() != expected {
            return Err(StorageError::Conflict("file input snapshot changed".into()));
        }
        tx.execute(
            "UPDATE file_commands SET manifest=?2,manifest_hash=?3 WHERE request_id=?1",
            params![key, bytes, content_hash(&bytes)],
        )
        .map_err(io)?;
        tx.commit().map_err(io)?;
        Ok(())
    }
}

pub(super) fn finish_in_transaction(
    tx: &Transaction<'_>,
    key: &str,
    fingerprint: &str,
    result: &[u8],
) -> Result<(), StorageError> {
    super::job_purge::assert_not_deleted(tx, key)?;
    let binding: Option<(Option<String>, Option<String>)> = tx
        .query_row(
            "SELECT inner_fingerprint,legacy_fingerprint FROM file_commands WHERE request_id=?1",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(io)?;
    let publish_file = match binding {
        Some((Some(inner), _)) if inner == fingerprint => true,
        Some((None, Some(legacy))) if legacy == fingerprint => false,
        Some(_) => {
            return Err(StorageError::Conflict(
                "file business fingerprint is not bound".into(),
            ))
        }
        None => false,
    };
    let n=tx.execute("UPDATE idempotency_keys SET result=?3 WHERE key=?1 AND fingerprint=?2 AND (result IS NULL OR result=?3)",params![key,fingerprint,result]).map_err(io)?;
    if n != 1 {
        return Err(StorageError::Conflict(
            "missing or conflicting command envelope".into(),
        ));
    }
    if publish_file {
        let n=tx.execute("UPDATE file_commands SET result=?3 WHERE request_id=?1 AND inner_fingerprint=?2 AND (result IS NULL OR result=?3)",params![key,fingerprint,result]).map_err(io)?;
        if n != 1 {
            return Err(StorageError::Conflict(
                "missing or conflicting file result".into(),
            ));
        }
    }
    super::processing_commands::finish_processing(tx, key, fingerprint, result)?;
    Ok(())
}
