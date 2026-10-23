//! Atomic publication of a separate original-audio listening course.
use super::*;
use linewise_core::{
    ports::{TimingCoursePublicationMutation, TimingCoursePublicationReceipt},
    sentence_timing_confirmation::{current_confirmations, TimingDecision},
    sentence_timing_course::COURSE_RECIPE,
};
use std::collections::BTreeSet;

pub(super) const CONTEXT: &str = "confirmed-sentence-timing-course-v1";
type ProcessingReceipt = (String, Option<String>, Option<Vec<u8>>);

pub(super) fn owns_uuid(connection: &Connection, key: &str) -> Result<bool, StorageError> {
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM processing_commands WHERE request_id=?1 AND context_hash=?2)",
        params![key,content_hash(CONTEXT.as_bytes())], |row| row.get(0),
    ).map_err(io)
}

fn replay(
    connection: &Connection,
    request: &linewise_core::sentence_timing_course::CreateSentenceTimingCourseRequest,
    fingerprint: &str,
) -> Result<Option<Vec<u8>>, StorageError> {
    super::job_purge::assert_not_deleted(connection, &request.request_id)?;
    let row: Option<ProcessingReceipt> = connection
        .query_row(
            "SELECT fingerprint,context_hash,result FROM processing_commands WHERE request_id=?1",
            [&request.request_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(io)?;
    let Some((stored_fingerprint, context, bytes)) = row else {
        return Ok(None);
    };
    if stored_fingerprint != fingerprint
        || context.as_deref() != Some(content_hash(CONTEXT.as_bytes()).as_str())
    {
        return Err(StorageError::Conflict(
            "UUID belongs to a different publication or command".into(),
        ));
    }
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let receipt: TimingCoursePublicationReceipt =
        serde_json::from_slice(&bytes).map_err(corrupt)?;
    receipt.request.validate().map_err(corrupt)?;
    receipt.plan.validate().map_err(corrupt)?;
    let requested = receipt
        .request
        .confirmation_request_ids
        .iter()
        .collect::<BTreeSet<_>>();
    let planned = receipt
        .plan
        .confirmation_request_ids
        .iter()
        .collect::<BTreeSet<_>>();
    if receipt.request != *request
        || receipt.request.fingerprint().map_err(corrupt)? != fingerprint
        || receipt.plan.binding != request.binding
        || receipt.plan.recipe != COURSE_RECIPE
        || requested != planned
        || receipt.material_id != receipt.plan.identity
        || serde_json::to_vec(&receipt).map_err(corrupt)? != bytes
    {
        return Err(corrupt("confirmed timing course receipt identity mismatch"));
    }
    Ok(Some(bytes))
}

pub(super) fn get(
    connection: &Connection,
    request: &linewise_core::sentence_timing_course::CreateSentenceTimingCourseRequest,
) -> Result<Option<Vec<u8>>, StorageError> {
    request.validate().map_err(corrupt)?;
    replay(
        connection,
        request,
        &request.fingerprint().map_err(corrupt)?,
    )
}

fn validate(mutation: &TimingCoursePublicationMutation) -> Result<(), StorageError> {
    let request = &mutation.request;
    request.validate().map_err(corrupt)?;
    let plan = &mutation.plan;
    plan.validate().map_err(corrupt)?;
    let material = &mutation.material;
    let media = &mutation.media;
    let valid_hash =
        |hash: &str| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit());
    let selected = request
        .confirmation_request_ids
        .iter()
        .collect::<BTreeSet<_>>();
    let planned = plan
        .confirmation_request_ids
        .iter()
        .collect::<BTreeSet<_>>();
    if plan.recipe != COURSE_RECIPE
        || plan.binding != request.binding
        || !valid_hash(&plan.identity)
        || !valid_hash(&material.source_hash)
        || plan.sentences.is_empty()
        || plan.source_sentence_count < plan.sentences.len()
        || plan.sentences.len() != plan.confirmation_request_ids.len()
        || planned.len() != plan.confirmation_request_ids.len()
        || selected != planned
        || mutation.expected_confirmations.len() != plan.sentences.len()
        || material.material_id != plan.identity
        || material.processing_fingerprint != plan.identity
        || material.raw != material.linear
        || material.raw.lang.is_empty()
        || material.sentences.len() != plan.sentences.len()
        || material.raw.cues.len() != plan.sentences.len()
        || mutation.analyses.len() != plan.sentences.len()
    {
        return Err(corrupt(
            "invalid confirmed timing course identity or coverage",
        ));
    }
    let complete = plan.sentences.len() == plan.source_sentence_count
        && plan
            .sentences
            .iter()
            .enumerate()
            .all(|(index, candidate)| candidate.sentence_index == index);
    if complete != plan.complete_source_coverage {
        return Err(corrupt("confirmed timing course coverage differs"));
    }
    validate_media_assets(media)?;
    if media.material_id != material.material_id
        || media.raw_audio_path.is_empty()
        || media.raw_audio_path != media.clean_audio_path
        || media.rendered_sha256 != plan.binding.pcm_sha256
        || !media.contract.mute_spans.spans.is_empty()
        || media.acoustic_boundaries.is_some()
        || media.acoustic_media_identity.is_some()
    {
        return Err(corrupt(
            "confirmed timing course must retain unmodified source audio",
        ));
    }
    for (index, candidate) in plan.sentences.iter().enumerate() {
        let confirmation = &mutation.expected_confirmations[index];
        confirmation.validate().map_err(corrupt)?;
        let selected = &confirmation.request;
        let sentence = &material.sentences[index];
        let cue = &material.raw.cues[index];
        let cue_index =
            u32::try_from(index).map_err(|_| corrupt("too many confirmed sentences"))?;
        if selected.binding != plan.binding
            || selected.request_id != plan.confirmation_request_ids[index]
            || selected.decision != TimingDecision::Accept
            || !selected.listened
            || selected.sentence_index != candidate.sentence_index
            || selected.start_ms != candidate.start_ms
            || selected.end_ms != candidate.end_ms
            || candidate.sentence_index >= plan.source_sentence_count
            || candidate.start_ms >= candidate.end_ms
            || candidate.text.is_empty()
            || !candidate.eligible_for_listening_confirmation
            || candidate.production_accepted
            || candidate.human_listening_performed
            || candidate.end_ms > media.contract.source_duration_ms()
            || (index > 0
                && (plan.sentences[index - 1].sentence_index >= candidate.sentence_index
                    || plan.sentences[index - 1].end_ms > candidate.start_ms))
            || sentence.id != index as u64
            || sentence.first_cue_index != cue_index
            || sentence.last_cue_index != cue_index
            || sentence.start_ms != candidate.start_ms
            || sentence.end_ms != candidate.end_ms
            || sentence.raw_text != candidate.text
            || !sentence.words.is_empty()
            || cue.id != index as u64
            || cue.start_ms != candidate.start_ms
            || cue.end_ms != candidate.end_ms
            || cue.text != candidate.text
            || cue.end_estimated
            || !cue.words.is_empty()
        {
            return Err(corrupt(
                "confirmed timing course candidate differs from saved decision",
            ));
        }
    }
    for (id, analysis) in material.sentence_ids().iter().zip(&mutation.analyses) {
        if analysis.sentence_id != *id
            || analysis.script.is_some()
            || !analysis.translation.is_empty()
            || analysis.translation_source_hash.is_some()
            || analysis
                .fallback_reason
                .as_ref()
                .is_none_or(|reason| reason.is_empty())
        {
            return Err(corrupt(
                "confirmed timing course analysis must retain unverified word status",
            ));
        }
    }
    let receipt = TimingCoursePublicationReceipt {
        request: request.clone(),
        plan: plan.clone(),
        material_id: material.material_id.clone(),
    };
    if serde_json::to_vec(&receipt).map_err(corrupt)? != mutation.result {
        return Err(corrupt("confirmed timing course result mismatch"));
    }
    Ok(())
}

fn save_immutable(
    connection: &Connection,
    mutation: &TimingCoursePublicationMutation,
) -> Result<(), StorageError> {
    save_content_immutable(
        connection,
        &mutation.material,
        &mutation.analyses,
        &mutation.media,
    )
}

/// Shared content persistence, without either manual or automatic authorization.
pub(super) fn save_content_immutable(
    connection: &Connection,
    material: &Material,
    analyses: &[linewise_core::execution::SentenceAnalysis],
    media: &linewise_core::execution::MediaAssets,
) -> Result<(), StorageError> {
    let material_json = serde_json::to_string(material).map_err(corrupt)?;
    let old: Option<(String, String)> = connection
        .query_row(
            "SELECT source_hash,json FROM materials WHERE material_id=?1",
            [&material.material_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(io)?;
    if let Some((source_hash, old)) = old {
        let snapshot = super::review::snapshot(connection, &material.material_id)?
            .ok_or_else(|| corrupt("confirmed course snapshot missing"))?;
        let stored_media: Option<String> = connection
            .query_row(
                "SELECT json FROM material_media WHERE material_id=?1",
                [&material.material_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(io)?;
        let sentence_rows: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sentences WHERE material_id=?1",
                [&material.material_id],
                |row| row.get(0),
            )
            .map_err(io)?;
        let expected_analyses = analyses.iter().cloned().map(Some).collect::<Vec<_>>();
        if source_hash != material.source_hash
            || old != material_json
            || snapshot.analyses != expected_analyses
            || sentence_rows != material.sentences.len() as i64
            || stored_media.as_deref()
                != Some(serde_json::to_string(media).map_err(corrupt)?.as_str())
        {
            return Err(StorageError::Conflict(
                "cannot replace an existing derived course".into(),
            ));
        }
        for (sentence, id) in material.sentences.iter().zip(material.sentence_ids()) {
            let stored: String = connection
                .query_row(
                    "SELECT json FROM sentences WHERE sentence_id=?1 AND material_id=?2",
                    params![id, material.material_id],
                    |row| row.get(0),
                )
                .map_err(io)?;
            if stored != serde_json::to_string(sentence).map_err(corrupt)? {
                return Err(StorageError::Conflict(
                    "cannot replace an existing derived sentence".into(),
                ));
            }
        }
        return Ok(());
    }
    let draft: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM reading_drafts WHERE material_id=?1)",
            [&material.material_id],
            |row| row.get(0),
        )
        .map_err(io)?;
    if draft {
        return Err(StorageError::Conflict(
            "derived identity belongs to a reading draft".into(),
        ));
    }
    connection
        .execute(
            "INSERT INTO materials(material_id,source_hash,json) VALUES(?1,?2,?3)",
            params![material.material_id, material.source_hash, material_json],
        )
        .map_err(io)?;
    for ((sentence, id), analysis) in material
        .sentences
        .iter()
        .zip(material.sentence_ids())
        .zip(analyses)
    {
        connection
            .execute(
                "INSERT INTO sentences(sentence_id,material_id,json) VALUES(?1,?2,?3)",
                params![
                    id,
                    material.material_id,
                    serde_json::to_string(sentence).map_err(corrupt)?
                ],
            )
            .map_err(io)?;
        connection
            .execute(
                "INSERT INTO sentence_analysis(sentence_id,json) VALUES(?1,?2)",
                params![id, serde_json::to_string(analysis).map_err(corrupt)?],
            )
            .map_err(io)?;
    }
    connection
        .execute(
            "INSERT INTO material_media(material_id,json) VALUES(?1,?2)",
            params![
                material.material_id,
                serde_json::to_string(media).map_err(corrupt)?
            ],
        )
        .map_err(io)?;
    Ok(())
}

pub(super) fn commit(
    connection: &mut Connection,
    mutation: &TimingCoursePublicationMutation,
) -> Result<Vec<u8>, StorageError> {
    mutation.request.validate().map_err(corrupt)?;
    let request = &mutation.request;
    let fingerprint = request.fingerprint().map_err(corrupt)?;
    let tx = connection.transaction().map_err(io)?;
    if let Some(bytes) = replay(&tx, request, &fingerprint)? {
        return Ok(bytes);
    }
    validate(mutation)?;
    let current = current_confirmations(
        &super::sentence_timing_confirmations::history(&tx, &request.binding.source_request_id)?,
        &request.binding,
    );
    let selected = mutation
        .plan
        .sentences
        .iter()
        .map(|candidate| candidate.sentence_index)
        .collect::<BTreeSet<_>>();
    let current = current
        .into_iter()
        .filter(|record| selected.contains(&record.request.sentence_index))
        .collect::<Vec<_>>();
    if current != mutation.expected_confirmations {
        return Err(StorageError::Conflict(
            "selected listening decisions changed before publication".into(),
        ));
    }
    let foreign: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM file_commands WHERE request_id=?1) OR EXISTS(SELECT 1 FROM processing_jobs WHERE request_id=?1)", [&request.request_id], |row| row.get(0)).map_err(io)?;
    if foreign || super::sentence_timing_confirmations::receipt(&tx, &request.request_id)?.is_some()
    {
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
        Some((stored, _)) if *stored != fingerprint => {
            return Err(StorageError::Conflict(
                "publication UUID input changed".into(),
            ))
        }
        Some((_, Some(_))) => {
            return Err(corrupt(
                "publication completion missing its permanent receipt",
            ))
        }
        _ => {}
    }
    save_immutable(&tx, mutation)?;
    if envelope.is_some() {
        let changed = tx.execute("UPDATE idempotency_keys SET result=?3 WHERE key=?1 AND fingerprint=?2 AND result IS NULL", params![request.request_id,fingerprint,mutation.result]).map_err(io)?;
        if changed != 1 {
            return Err(StorageError::Conflict(
                "publication command envelope changed".into(),
            ));
        }
    } else {
        tx.execute(
            "INSERT INTO idempotency_keys(key,fingerprint,expires_at,result) VALUES(?1,?2,?3,?4)",
            params![
                request.request_id,
                fingerprint,
                request.now_ms.saturating_add(86_400_000),
                mutation.result
            ],
        )
        .map_err(io)?;
    }
    super::processing_commands::remember_processing(
        &tx,
        &request.request_id,
        &fingerprint,
        Some(CONTEXT),
        &IdemBegin::Replayed(mutation.result.clone()),
    )?;
    tx.commit().map_err(io)?;
    Ok(mutation.result.clone())
}
