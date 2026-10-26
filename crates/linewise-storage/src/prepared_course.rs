//! Final prepared text/audio publication. No native IO or new task protocol.
use super::*;
use linewise_core::{
    execution::{MaterialReviewSnapshot, PreparedCourseMutation},
    mute::{plan_mute_with_policy, MuteSpans},
    processing_queue::{NewProcessingJob, ProcessingOperation},
};
fn conflict(code: &str) -> StorageError {
    StorageError::Conflict(code.into())
}
pub(super) fn candidate_snapshot(
    m: &PreparedCourseMutation,
) -> Result<MaterialReviewSnapshot, StorageError> {
    let media_pair = match (&m.expected_media, &m.next_media) {
        (Some(expected), Some(next)) => {
            validate_media_assets(expected)?;
            validate_media_assets(next)?;
            if expected.material_id != m.expected.material.material_id
                || next.material_id != m.expected.material.material_id
            {
                return Err(corrupt("prepared_course.invalid_candidate"));
            }
            let mut same = next.clone();
            same.clean_audio_path = expected.clean_audio_path.clone();
            same.rendered_sha256 = expected.rendered_sha256.clone();
            same.contract.mute_spans = expected.contract.mute_spans.clone();
            if &same != expected
                || next.clean_audio_path.is_empty()
                || (next.clean_audio_path == expected.clean_audio_path && next != expected)
            {
                return Err(corrupt("prepared_course.incompatible_timeline"));
            }
            Some(next)
        }
        (None, None) => None,
        _ => return Err(corrupt("prepared_course.media_pair_required")),
    };
    let ids = m.expected.material.sentence_ids();
    if !linewise_core::execution::valid_request_id(&m.parent_request_id)
        || m.expected.analyses.len() != ids.len()
        || m.expected.choices.len() != ids.len()
        || m.analyses.len() != ids.len()
    {
        return Err(corrupt("prepared_course.invalid_candidate"));
    }
    let mut spans = vec![];
    for (((analysis, id), sentence), choice) in m
        .analyses
        .iter()
        .zip(&ids)
        .zip(&m.expected.material.sentences)
        .zip(&m.expected.choices)
    {
        if analysis.sentence_id != *id || choice.sentence_id != *id {
            return Err(corrupt("prepared_course.invalid_candidate"));
        }
        if let Some(script) = &analysis.script {
            linewise_core::validate::validate_edit_script(&sentence.raw_text, script)
                .map_err(|_| corrupt("prepared_course.invalid_script"))?;
        }
        let text = if choice.restored {
            sentence.raw_text.clone()
        } else if let Some(script) = &analysis.script {
            if choice.adopted_ungrounded {
                linewise_core::guard::adopt_ungrounded(script).apply(&sentence.raw_text)
            } else {
                linewise_core::guard::apply_edit_script(&sentence.raw_text, script)
            }
        } else {
            sentence.raw_text.clone()
        };
        if text.trim().is_empty()
            || (!analysis.translation.is_empty()
                && analysis.translation_source_hash.as_deref()
                    != Some(content_hash(text.as_bytes()).as_str()))
            || (analysis.translation.is_empty() && analysis.translation_source_hash.is_some())
        {
            return Err(corrupt("prepared_course.text_version_mismatch"));
        }
        if !choice.restored {
            if let Some(script) = &analysis.script {
                // Match the producer's persisted per-analysis timing policy.
                // None retains the historical complete-word mute calculation.
                spans.extend(
                    plan_mute_with_policy(sentence, script, 50, analysis.word_timing_policy.as_ref())
                        .map_err(corrupt)?
                        .mute_spans
                        .spans,
                );
            }
        }
    }
    spans.sort_by_key(|span| span.start_ms);
    if media_pair.is_some_and(|media| media.contract.mute_spans != (MuteSpans { spans })) {
        return Err(corrupt("prepared_course.audio_text_mismatch"));
    }
    let mut next = m.expected.clone();
    next.analyses = m.analyses.iter().cloned().map(Some).collect();
    Ok(next)
}
/// Parse only the admitted Prepare wire shape, never a generic nested ID hint.
/// This storage layer cannot depend on bootstrap; reuse the core typed recipe
/// and reject any command variant or request field outside the frozen contract.
fn authorizes_prepare(command: &NewProcessingJob, material_id: &str) -> Result<(), StorageError> {
    let bad = || conflict("prepared_course.parent_course_mismatch");
    let value: serde_json::Value = serde_json::from_slice(&command.payload).map_err(corrupt)?;
    let envelope = value.as_object().ok_or_else(bad)?;
    if envelope.len() != 2 || value["version"] != 1 {
        return Err(bad());
    }
    let variants = value["command"].as_object().ok_or_else(bad)?;
    if variants.len() != 1 {
        return Err(bad());
    }
    let prepare = variants
        .get("prepare")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(bad)?;
    if !prepare.contains_key("request")
        || prepare
            .keys()
            .any(|key| !["request", "translation_recipe"].contains(&key.as_str()))
    {
        return Err(bad());
    }
    let request = prepare["request"].as_object().ok_or_else(bad)?;
    if request.keys().any(|key| {
        ![
            "request_id",
            "material_id",
            "target_language",
            "batch_review",
            "text_batch_recipe",
        ]
        .contains(&key.as_str())
    }) || request
        .get("request_id")
        .and_then(serde_json::Value::as_str)
        != Some(command.request_id.as_str())
        || request
            .get("material_id")
            .and_then(serde_json::Value::as_str)
            != Some(material_id)
        || (request
            .get("batch_review")
            .is_none_or(serde_json::Value::is_null)
            && request
                .get("text_batch_recipe")
                .is_none_or(serde_json::Value::is_null))
    {
        return Err(bad());
    }
    let spec: linewise_core::course_batches::CoursePreparationSpec = serde_json::from_value(serde_json::json!({
        "target_language":request.get("target_language"),
        "translation_recipe":prepare.get("translation_recipe").filter(|v| !v.is_null()).cloned().unwrap_or_else(|| serde_json::json!("neighbor_context_v1")),
        "batch_review":request.get("batch_review"),
        "text_batch_recipe":request.get("text_batch_recipe"),
    })).map_err(|_| bad())?;
    spec.validate().map_err(|_| bad())
}

pub(super) fn publish(
    stores: &SqliteStores,
    m: &PreparedCourseMutation,
) -> Result<(), StorageError> {
    let next = candidate_snapshot(m)?;
    let id = &m.expected.material.material_id;
    let mut connection = stores.lock()?;
    let tx = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(io)?;
    super::job_purge::assert_not_deleted(&tx, &m.parent_request_id)?;
    let command: Option<Vec<u8>> = tx
        .query_row(
            "SELECT command FROM processing_jobs WHERE request_id=?1",
            [&m.parent_request_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(io)?;
    let command: NewProcessingJob =
        serde_json::from_slice(&command.ok_or_else(|| conflict("prepared_course.parent_missing"))?)
            .map_err(corrupt)?;
    command.validate().map_err(corrupt)?;
    if command.request_id != m.parent_request_id {
        return Err(conflict("prepared_course.parent_course_mismatch"));
    }
    let actor_identity = super::course_batches::frozen_parent_scope_identity(&command)?;
    super::course_batches::assert_parent_scope(
        &tx,
        &m.parent_request_id,
        &m.worker,
        m.generation,
        &actor_identity,
    )?;
    if command.operation == ProcessingOperation::Prepare {
        authorizes_prepare(&command, id)?;
    } else if let Some(cursor) = super::course_batches::cursor(&tx, id)? {
        if cursor.parent_request_id != m.parent_request_id
            || cursor.next_index != cursor.total_batches
            || cursor.prefix_hash
                != content_hash(
                    serde_json::to_string(&m.expected.material)
                        .map_err(corrupt)?
                        .as_bytes(),
                )
        {
            return Err(conflict("prepared_course.parent_course_mismatch"));
        }
    } else {
        let result: Option<Vec<u8>> = tx
            .query_row(
                "SELECT result FROM idempotency_keys WHERE key=?1",
                [&m.parent_request_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(io)?
            .flatten();
        let result: Option<serde_json::Value> = result
            .map(|bytes| serde_json::from_slice(&bytes).map_err(corrupt))
            .transpose()?;
        if result
            .as_ref()
            .and_then(|value| value.get("material_id"))
            .and_then(serde_json::Value::as_str)
            != Some(id.as_str())
        {
            return Err(conflict("prepared_course.parent_course_mismatch"));
        }
    }
    let current = super::review::snapshot(&tx, id)?;
    let media_json: Option<String> = tx
        .query_row(
            "SELECT json FROM material_media WHERE material_id=?1",
            [id],
            |row| row.get(0),
        )
        .optional()
        .map_err(io)?;
    let media: Option<linewise_core::execution::MediaAssets> = media_json
        .map(|json| serde_json::from_str(&json).map_err(corrupt))
        .transpose()?;
    if current.as_ref() == Some(&next) && media == m.next_media {
        tx.commit().map_err(io)?;
        return Ok(());
    }
    if current.as_ref() != Some(&m.expected) {
        return Err(conflict("prepared_course.snapshot_changed"));
    }
    if media != m.expected_media {
        return Err(conflict("prepared_course.media_changed"));
    }
    for (((analysis, previous), sentence), choice) in m
        .analyses
        .iter()
        .zip(&m.expected.analyses)
        .zip(&m.expected.material.sentences)
        .zip(&m.expected.choices)
    {
        let learned:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM practice_events WHERE sentence_id=?1) OR EXISTS(SELECT 1 FROM srs_records WHERE sentence_id=?1)",[&analysis.sentence_id],|row|row.get(0)).map_err(io)?;
        if learned
            && scoring_baseline(sentence, previous.as_ref(), choice)
                != scoring_baseline(sentence, Some(analysis), choice)
        {
            return Err(conflict("prepared_course.learning_changed"));
        }
        tx.execute("INSERT INTO sentence_analysis(sentence_id,json) VALUES(?1,?2) ON CONFLICT(sentence_id) DO UPDATE SET json=excluded.json",params![analysis.sentence_id,serde_json::to_string(analysis).map_err(corrupt)?]).map_err(io)?;
    }
    if let Some(next_media) = &m.next_media {
        let changed = tx
            .execute(
                "UPDATE material_media SET json=?2 WHERE material_id=?1",
                params![id, serde_json::to_string(next_media).map_err(corrupt)?],
            )
            .map_err(io)?;
        if changed != 1 {
            return Err(conflict("prepared_course.media_changed"));
        }
    }
    tx.commit().map_err(io)
}

fn scoring_baseline(
    sentence: &linewise_core::Sentence,
    analysis: Option<&linewise_core::execution::SentenceAnalysis>,
    choice: &linewise_core::execution::SentenceChoice,
) -> (String, Vec<String>) {
    if choice.restored {
        return (sentence.raw_text.clone(), vec![]);
    }
    match analysis.and_then(|analysis| analysis.script.as_ref()) {
        None => (sentence.raw_text.clone(), vec![]),
        Some(script) => {
            let text = if choice.adopted_ungrounded {
                linewise_core::guard::adopt_ungrounded(script).apply(&sentence.raw_text)
            } else {
                linewise_core::guard::apply_edit_script(&sentence.raw_text, script)
            };
            (
                text,
                linewise_core::scoring::exempt_words_selected(
                    &sentence.raw_text,
                    script,
                    choice.adopted_ungrounded,
                ),
            )
        }
    }
}
