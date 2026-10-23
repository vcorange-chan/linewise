//! Durable service binding. Helpers share the business transaction, so no
//! process may dispatch between acceptance and recording its service identity.
use super::*;

pub(super) struct ProcessingReceipt {
    pub result: Option<Vec<u8>>,
}

pub(super) fn read_processing(
    tx: &Transaction<'_>,
    key: &str,
    fingerprint: &str,
    context: Option<&str>,
) -> Result<Option<ProcessingReceipt>, StorageError> {
    super::job_purge::assert_not_deleted(tx, key)?;
    if context.is_some_and(|value| value.is_empty() || value.len() > 16 * 1024) {
        return Err(corrupt("invalid processing service identity"));
    }
    let row: Option<(String, Option<String>, Option<Vec<u8>>)> = tx
        .query_row(
            "SELECT fingerprint,context_hash,result FROM processing_commands WHERE request_id=?1",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(io)?;
    let Some((stored_fingerprint, bound_context, result)) = row else {
        return Ok(None);
    };
    if stored_fingerprint != fingerprint {
        return Err(StorageError::Conflict(
            "UUID reused for different processing input".into(),
        ));
    }
    match (&bound_context, context, &result) {
        (Some(bound), Some(requested), _) if *bound != content_hash(requested.as_bytes()) => {
            return Err(StorageError::Conflict("processing service changed; the original UUID must retain its accepted service identity".into()));
        }
        (Some(_), None, None) => {
            return Err(StorageError::Conflict(
                "pending processing UUID requires its accepted service context".into(),
            ))
        }
        (None, _, None) => {
            return Err(corrupt(
                "legacy processing completion is missing its result",
            ))
        }
        _ => {}
    }
    Ok(Some(ProcessingReceipt { result }))
}

pub(super) fn remember_processing(
    tx: &Transaction<'_>,
    key: &str,
    fingerprint: &str,
    context: Option<&str>,
    result: &IdemBegin,
) -> Result<(), StorageError> {
    super::job_purge::assert_not_deleted(tx, key)?;
    let bytes = match result {
        IdemBegin::Replayed(bytes) => Some(bytes),
        _ => None,
    };
    if context.is_none() && bytes.is_none() {
        return Err(corrupt(
            "cannot infer service identity for an unfinished legacy request",
        ));
    }
    tx.execute(
        "INSERT INTO processing_commands(request_id,fingerprint,context_hash,result) VALUES(?1,?2,?3,?4) ON CONFLICT(request_id) DO NOTHING",
        params![key,fingerprint,context.map(|value| content_hash(value.as_bytes())),bytes],
    ).map_err(io)?;
    if let Some(bytes) = bytes {
        finish_processing(tx, key, fingerprint, bytes)?;
    }
    Ok(())
}

pub(super) fn finish_processing(
    tx: &Transaction<'_>,
    key: &str,
    fingerprint: &str,
    bytes: &[u8],
) -> Result<(), StorageError> {
    super::job_purge::assert_not_deleted(tx, key)?;
    let existing: Option<(String, Option<Vec<u8>>)> = tx
        .query_row(
            "SELECT fingerprint,result FROM processing_commands WHERE request_id=?1",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(io)?;
    let Some((stored, old)) = existing else {
        return Ok(());
    };
    if stored != fingerprint || old.as_deref().is_some_and(|old| old != bytes) {
        return Err(StorageError::Conflict(
            "processing completion cannot replace its accepted result".into(),
        ));
    }
    let n = tx
        .execute(
            "UPDATE processing_commands SET result=?3 WHERE request_id=?1 AND fingerprint=?2",
            params![key, fingerprint, bytes],
        )
        .map_err(io)?;
    if n != 1 {
        return Err(StorageError::Conflict(
            "processing identity disappeared".into(),
        ));
    }
    Ok(())
}
