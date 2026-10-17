//! sqlite 子模块：派发尝试日志只追加，写入前检查序号/原件/请求绑定。
use super::{corrupt, io, raw};
use linewise_core::{
    cachekey::content_hash,
    dispatch_audit::{validate_append, DispatchAuditEntry, DispatchAuditEvent},
    ports::StorageError,
};
use rusqlite::{params, Connection, OptionalExtension};

pub(super) fn read(
    connection: &Connection,
    task_id: &str,
) -> Result<Vec<DispatchAuditEntry>, StorageError> {
    let request_hash: Option<String> = connection
        .query_row(
            "SELECT request_hash FROM task_dispatch WHERE task_id=?1",
            [task_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    let mut statement=connection.prepare("SELECT ordinal,attempt,request_hash,json FROM dispatch_attempt_audit WHERE task_id=?1 ORDER BY ordinal").map_err(io)?;
    let rows = statement
        .query_map([task_id], |r| {
            Ok((
                r.get::<_, usize>(0)?,
                r.get::<_, u32>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .map_err(io)?;
    let mut entries = vec![];
    for row in rows {
        let (ordinal, attempt, hash, json) = row.map_err(io)?;
        let entry: DispatchAuditEntry = serde_json::from_str(&json).map_err(corrupt)?;
        if ordinal != entries.len()
            || entry.task_id != task_id
            || entry.attempt != attempt
            || entry.request_hash != hash
            || Some(&hash) != request_hash.as_ref()
        {
            return Err(corrupt("dispatch audit identity or ordinal mismatch"));
        }
        validate_append(&entries, &entry).map_err(corrupt)?;
        if let DispatchAuditEvent::ResponsePersisted { response_hash } = &entry.event {
            let bytes =
                raw(connection, task_id)?.ok_or_else(|| corrupt("audit response proof missing"))?;
            if content_hash(&bytes) != *response_hash {
                return Err(corrupt("audit response proof checksum mismatch"));
            }
        }
        entries.push(entry);
    }
    Ok(entries)
}

pub(super) fn append(
    connection: &mut Connection,
    entry: &DispatchAuditEntry,
) -> Result<(), StorageError> {
    let tx = connection.transaction().map_err(io)?;
    let entries = read(&tx, &entry.task_id)?;
    validate_append(&entries, entry).map_err(|e| StorageError::Conflict(e.into()))?;
    let hash: Option<String> = tx
        .query_row(
            "SELECT request_hash FROM task_dispatch WHERE task_id=?1",
            [&entry.task_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    if hash.as_deref() != Some(&entry.request_hash) {
        return Err(StorageError::Conflict(
            "dispatch audit request mismatch".into(),
        ));
    }
    let response = raw(&tx, &entry.task_id)?;
    match &entry.event {
        DispatchAuditEvent::ResponsePersisted { response_hash }
            if response
                .as_ref()
                .is_some_and(|b| content_hash(b) == *response_hash) =>
        {
            ()
        }
        DispatchAuditEvent::ResponsePersisted { .. } => {
            return Err(StorageError::Conflict(
                "response outcome requires stored original".into(),
            ))
        }
        _ if response.is_some() => {
            return Err(StorageError::Conflict(
                "cannot append no-response outcome after stored response".into(),
            ))
        }
        _ => (),
    }
    tx.execute("INSERT INTO dispatch_attempt_audit(task_id,ordinal,attempt,request_hash,json) VALUES(?1,?2,?3,?4,?5)",
        params![entry.task_id,entries.len() as u64,entry.attempt,entry.request_hash,serde_json::to_string(entry).map_err(corrupt)?]).map_err(io)?;
    tx.commit().map_err(io)
}
