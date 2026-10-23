//! Append-only listening declarations; no source report, timing or course writes.
use super::*;
use linewise_core::sentence_timing_confirmation::{
    SentenceTimingConfirmation, TimingConfirmationMutation,
};

type Row = (String, String, String, String, i64, Vec<u8>, String);
pub(super) struct Receipt {
    pub fingerprint: String,
    pub confirmation: SentenceTimingConfirmation,
    pub bytes: Vec<u8>,
}

fn row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
    ))
}
fn verified(row: Row) -> Result<Receipt, StorageError> {
    let (request_id, fingerprint, source_id, report_sha256, sentence_index, bytes, hash) = row;
    if content_hash(&bytes) != hash {
        return Err(corrupt("sentence timing confirmation checksum mismatch"));
    }
    let confirmation: SentenceTimingConfirmation =
        serde_json::from_slice(&bytes).map_err(corrupt)?;
    confirmation.validate().map_err(corrupt)?;
    let request = &confirmation.request;
    if request.request_id != request_id
        || request.binding.source_request_id != source_id
        || request.binding.report_sha256 != report_sha256
        || i64::try_from(request.sentence_index).ok() != Some(sentence_index)
        || request.fingerprint().map_err(corrupt)? != fingerprint
        || serde_json::to_vec(&confirmation).map_err(corrupt)? != bytes
    {
        return Err(corrupt("sentence timing confirmation identity mismatch"));
    }
    Ok(Receipt {
        fingerprint,
        confirmation,
        bytes,
    })
}

/// Permanent receipts are checked before the generic idempotency TTL cleanup.
pub(super) fn receipt(
    connection: &Connection,
    request_id: &str,
) -> Result<Option<Receipt>, StorageError> {
    connection
        .query_row(
            "SELECT command_request_id,fingerprint,source_request_id,report_sha256,sentence_index,record,record_hash FROM sentence_timing_confirmations WHERE command_request_id=?1",
            [request_id], row,
        )
        .optional().map_err(io)?.map(verified).transpose()
}

pub(super) fn history(
    connection: &Connection,
    source_request_id: &str,
) -> Result<Vec<SentenceTimingConfirmation>, StorageError> {
    if !linewise_core::execution::valid_request_id(source_request_id) {
        return Err(corrupt("valid sentence timing source UUID required"));
    }
    let mut query = connection.prepare(
        "SELECT command_request_id,fingerprint,source_request_id,report_sha256,sentence_index,record,record_hash FROM sentence_timing_confirmations WHERE source_request_id=?1 ORDER BY seq",
    ).map_err(io)?;
    let rows = query.query_map([source_request_id], row).map_err(io)?;
    rows.map(|value| verified(value.map_err(io)?).map(|receipt| receipt.confirmation))
        .collect()
}

pub(super) fn commit(
    connection: &mut Connection,
    mutation: &TimingConfirmationMutation,
) -> Result<Vec<u8>, StorageError> {
    mutation.confirmation.validate().map_err(corrupt)?;
    let request = &mutation.confirmation.request;
    if request.fingerprint().map_err(corrupt)? != mutation.fingerprint
        || serde_json::to_vec(&mutation.confirmation).map_err(corrupt)? != mutation.result
    {
        return Err(corrupt("sentence timing confirmation result mismatch"));
    }
    let sentence_index = i64::try_from(request.sentence_index)
        .map_err(|_| corrupt("sentence timing confirmation index overflow"))?;
    let tx = connection.transaction().map_err(io)?;
    if let Some(saved) = receipt(&tx, &request.request_id)? {
        if saved.fingerprint != mutation.fingerprint || saved.bytes != mutation.result {
            return Err(StorageError::Conflict(
                "sentence timing confirmation UUID input changed".into(),
            ));
        }
        return Ok(saved.bytes);
    }
    let other_command: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM file_commands WHERE request_id=?1) OR EXISTS(SELECT 1 FROM processing_commands WHERE request_id=?1) OR EXISTS(SELECT 1 FROM processing_jobs WHERE request_id=?1)",
        [&request.request_id], |row| row.get(0),
    ).map_err(io)?;
    if other_command {
        return Err(StorageError::Conflict(
            "UUID belongs to another command".into(),
        ));
    }
    let envelope: Option<(String, Option<Vec<u8>>)> = tx
        .query_row(
            "SELECT fingerprint,result FROM idempotency_keys WHERE key=?1",
            [&request.request_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(io)?;
    match &envelope {
        Some((fingerprint, _)) if *fingerprint != mutation.fingerprint => {
            return Err(StorageError::Conflict(
                "UUID reused for different command".into(),
            ));
        }
        Some((_, Some(_))) => {
            return Err(corrupt(
                "completed confirmation envelope has no immutable receipt",
            ));
        }
        _ => {}
    }
    tx.execute(
        "INSERT INTO sentence_timing_confirmations(command_request_id,fingerprint,source_request_id,report_sha256,sentence_index,record,record_hash) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![request.request_id,mutation.fingerprint,request.binding.source_request_id,request.binding.report_sha256,sentence_index,mutation.result,content_hash(&mutation.result)],
    ).map_err(io)?;
    if envelope.is_some() {
        let changed = tx.execute(
            "UPDATE idempotency_keys SET result=?3 WHERE key=?1 AND fingerprint=?2 AND result IS NULL",
            params![request.request_id,mutation.fingerprint,mutation.result],
        ).map_err(io)?;
        if changed != 1 {
            return Err(StorageError::Conflict(
                "confirmation command envelope changed".into(),
            ));
        }
    } else {
        tx.execute(
            "INSERT INTO idempotency_keys(key,fingerprint,expires_at,result) VALUES(?1,?2,?3,?4)",
            params![
                request.request_id,
                mutation.fingerprint,
                request.now_ms.saturating_add(86_400_000),
                mutation.result
            ],
        )
        .map_err(io)?;
    }
    tx.commit().map_err(io)?;
    Ok(mutation.result.clone())
}
