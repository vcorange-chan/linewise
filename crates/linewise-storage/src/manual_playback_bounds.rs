//! Explicit user playback choices use existing choice rows and UUID receipts.
use super::*;
use linewise_core::{
    ports::SentencePlaybackBoundsMutation, sentence_playback_bounds::SentencePlaybackBoundsReceipt,
};
pub(super) fn commit(
    connection: &mut Connection,
    mutation: &SentencePlaybackBoundsMutation,
) -> Result<Vec<u8>, StorageError> {
    let tx = connection.transaction().map_err(io)?;
    let envelope: Option<(String, Option<Vec<u8>>)> = tx
        .query_row(
            "SELECT fingerprint,result FROM idempotency_keys WHERE key=?1",
            [&mutation.request_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(io)?;
    let Some((fingerprint, result)) = envelope else {
        return Err(StorageError::Conflict(
            "missing boundary command envelope".into(),
        ));
    };
    if fingerprint != mutation.fingerprint {
        return Err(StorageError::Conflict("boundary UUID input changed".into()));
    }
    if let Some(result) = result {
        return Ok(result);
    }
    let raw: Option<String> = tx
        .query_row(
            "SELECT json FROM materials WHERE material_id=?1",
            [&mutation.material_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    let material: Material = serde_json::from_str(
        &raw.ok_or_else(|| StorageError::Conflict("boundary course removed".into()))?,
    )
    .map_err(corrupt)?;
    if material.source_hash != mutation.expected_source_hash {
        return Err(StorageError::Conflict("boundary source changed".into()));
    }
    let sid = &mutation.expected_choice.sentence_id;
    let ids = material.sentence_ids();
    let index = ids
        .iter()
        .position(|id| id == sid)
        .ok_or_else(|| StorageError::Conflict("boundary sentence removed".into()))?;
    if material.sentences[index] != mutation.expected_sentence {
        return Err(StorageError::Conflict("boundary sentence changed".into()));
    }
    let old =
        super::review::choice(&tx, sid)?.unwrap_or(linewise_core::execution::SentenceChoice {
            sentence_id: sid.clone(),
            ..Default::default()
        });
    if old != mutation.expected_choice {
        return Err(StorageError::Conflict("boundary choice changed".into()));
    }
    let raw: Option<String> = tx
        .query_row(
            "SELECT json FROM material_media WHERE material_id=?1",
            [&mutation.material_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    let media: linewise_core::execution::MediaAssets = serde_json::from_str(
        &raw.ok_or_else(|| StorageError::Conflict("boundary media removed".into()))?,
    )
    .map_err(corrupt)?;
    if media != mutation.expected_media {
        return Err(StorageError::Conflict("boundary media changed".into()));
    }
    validate_media_assets(&media)?;
    mutation
        .bounds
        .validate(
            &material.source_hash,
            &material.sentences[index],
            media.contract.source_duration_ms(),
        )
        .map_err(corrupt)?;
    let mut next = old;
    next.playback_bounds = Some(mutation.bounds.clone());
    tx.execute("INSERT INTO sentence_choices(sentence_id,json) VALUES(?1,?2) ON CONFLICT(sentence_id) DO UPDATE SET json=excluded.json",params![sid,serde_json::to_string(&next).map_err(corrupt)?]).map_err(io)?;
    let record = SentencePlaybackBoundsReceipt {
        request_id: mutation.request_id.clone(),
        material_id: mutation.material_id.clone(),
        sentence_id: sid.clone(),
        bounds: mutation.bounds.clone(),
    };
    let bytes = serde_json::to_vec(&record).map_err(corrupt)?;
    tx.execute(
        "UPDATE idempotency_keys SET result=?2 WHERE key=?1",
        params![mutation.request_id, bytes],
    )
    .map_err(io)?;
    tx.commit().map_err(io)?;
    Ok(bytes)
}
