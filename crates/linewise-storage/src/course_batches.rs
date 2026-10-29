//! Append-only publication. Old sentence/analysis/learning/media rows are never
//! replaced, apart from evidence-bound seam padding reclaimed atomically;
//! the parent's existing lifecycle and deletion registry fence IO.
use super::*;
use linewise_core::{
    course_batch_publication::{
        CourseBatchAppendMutation, CourseBatchAppendOutcome, CourseBatchAppendReceipt,
        CourseBatchCursor,
    },
    course_batches::CourseBatchPlan,
    execution::{Checkpoint, MediaAssets},
    DispatchStep, TaskLifecycle,
};
type ProductionRow = (String, String, String, u64, u64, u64, String);
type OwnerRow = (u64, Option<String>, Option<u64>, String, bool, Vec<u8>);
fn conflict(message: &str) -> StorageError {
    StorageError::Conflict(message.into())
}
fn production(
    connection: &Connection,
    id: &str,
) -> Result<Option<(CourseBatchCursor, CourseBatchPlan)>, StorageError> {
    let row:Option<ProductionRow>=connection.query_row(
        "SELECT parent_request_id,plan_id,plan_json,next_index,published_until_ms,sentence_count,prefix_hash FROM course_batch_production WHERE material_id=?1",
        [id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?)),
    ).optional().map_err(io)?;
    row.map(
        |(parent, plan_id, json, next_index, published_until_ms, sentence_count, prefix_hash)| {
            let plan: CourseBatchPlan = serde_json::from_str(&json).map_err(corrupt)?;
            if plan.id().map_err(corrupt)? != plan_id
                || plan.course_id().map_err(corrupt)? != id
                || next_index == 0
                || next_index > plan.batch_count().map_err(corrupt)?
                || plan.window(next_index - 1).map_err(corrupt)?.end_ms != published_until_ms
            {
                return Err(corrupt("invalid course batch cursor"));
            }
            Ok((
                CourseBatchCursor {
                    parent_request_id: parent,
                    plan_id,
                    material_id: id.into(),
                    next_index,
                    total_batches: plan.batch_count().map_err(corrupt)?,
                    published_until_ms,
                    source_duration_ms: plan.duration_ms,
                    sentence_count,
                    prefix_hash,
                },
                plan,
            ))
        },
    )
    .transpose()
}
pub(super) fn cursor(
    connection: &Connection,
    id: &str,
) -> Result<Option<CourseBatchCursor>, StorageError> {
    Ok(production(connection, id)?.map(|p| p.0))
}
fn evidence(connection: &Connection, m: &CourseBatchAppendMutation) -> Result<(), StorageError> {
    if let Some(e) = &m.local_chunk_evidence {
        let saved = super::asr_chunks::journal(connection, &e.plan_id)?
            .ok_or_else(|| conflict("course batch ASR plan missing"))?;
        let plan = &saved.plan;
        if plan.request_id != m.parent_request_id
            || plan.parent_task_id != e.parent_task_id
            || plan.parent_request_hash != e.parent_request_hash
            || e.next_index > saved.cursor.next_index
            || e.next_frame > saved.cursor.next_frame
            || plan.total_frames * 1000 / u64::from(plan.sample_rate) != m.plan.duration_ms
        {
            return Err(conflict("course batch ASR prefix binding changed"));
        }
        let request: Option<String> = connection
            .query_row(
                "SELECT request_hash FROM tasks WHERE task_id=?1",
                [&e.parent_task_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        if request.as_deref() != Some(e.parent_request_hash.as_str()) {
            return Err(conflict("course batch ASR request evidence missing"));
        }
        let mut cursor = plan.initial_cursor().map_err(corrupt)?;
        for index in 0..e.next_index {
            let (receipt, _, accepted) = super::asr_chunks::chunk(connection, plan, index)?
                .ok_or_else(|| conflict("course batch ASR prefix has a hole"))?;
            if !accepted || receipt.previous_chain_hash != cursor.chain_hash {
                return Err(conflict("course batch ASR prefix is not accepted"));
            }
            cursor.next_index += 1;
            cursor.revision += 1;
            cursor.next_frame = receipt.window.end_frame;
            cursor.chain_hash = receipt.chain_hash;
        }
        if cursor.next_frame != e.next_frame || cursor.chain_hash != e.chain_hash {
            return Err(conflict("course batch ASR prefix chain changed"));
        }
        let observed_ms = e.next_frame * 1000 / u64::from(plan.sample_rate);
        if observed_ms < m.plan.window(m.batch_index).map_err(corrupt)?.end_ms {
            return Err(conflict(
                "course batch has not received its scheduled ASR window",
            ));
        }
        if m.next_material
            .raw
            .cues
            .iter()
            .any(|cue| cue.end_ms > observed_ms)
        {
            return Err(conflict("course batch exceeds accepted ASR audio"));
        }
    }
    for e in &m.raw_evidence {
        let request: Option<String> = connection
            .query_row(
                "SELECT request_hash FROM tasks WHERE task_id=?1",
                [&e.task_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        let raw: Option<(String, Vec<u8>)> = connection
            .query_row(
                "SELECT hash,bytes FROM raw_responses WHERE task_id=?1",
                [&e.task_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(io)?;
        let last: Option<String> = connection
            .query_row(
                "SELECT json FROM checkpoints WHERE task_id=?1 ORDER BY ordinal DESC LIMIT 1",
                [&e.task_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        let Some((hash, bytes)) = raw else {
            return Err(conflict("course batch original response missing"));
        };
        let last: Checkpoint =
            serde_json::from_str(&last.ok_or_else(|| conflict("course batch checkpoint missing"))?)
                .map_err(corrupt)?;
        if request.as_deref() != Some(e.request_hash.as_str())
            || hash != e.response_hash
            || content_hash(&bytes) != e.response_hash
            || last.task_id != e.task_id
            || last.request_hash != e.request_hash
            || last.step.rank() < DispatchStep::ResponsePersisted.rank()
            || last.response_hash.as_deref() != Some(e.response_hash.as_str())
        {
            return Err(conflict("course batch original response differs"));
        }
    }
    Ok(())
}
fn media(connection: &Connection, id: &str) -> Result<Option<MediaAssets>, StorageError> {
    let json: Option<String> = connection
        .query_row(
            "SELECT json FROM material_media WHERE material_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    json.map(|v| serde_json::from_str(&v).map_err(corrupt))
        .transpose()
}
fn original_media(m: &MediaAssets, plan: &CourseBatchPlan) -> Result<(), StorageError> {
    validate_media_assets(m)?;
    if m.material_id != plan.course_id().map_err(corrupt)?
        || m.raw_audio_path.is_empty()
        || m.raw_audio_path != m.clean_audio_path
        || !m.contract.mute_spans.spans.is_empty()
        || m.acoustic_boundaries.is_some()
        || m.acoustic_media_identity.is_some()
        || m.contract.source_duration_ms() != plan.duration_ms
    {
        return Err(conflict(
            "course batch requires sealed whole-source original media",
        ));
    }
    Ok(())
}
fn prepared_batch_snapshot(
    connection: &Connection,
    m: &CourseBatchAppendMutation,
    old_media: Option<&MediaAssets>,
) -> Result<MediaAssets, StorageError> {
    use linewise_core::execution::{
        MaterialReviewSnapshot, PreparedCourseMutation, SentenceAnalysis, SentenceChoice,
    };
    let prepared = m
        .prepared_media
        .as_ref()
        .ok_or_else(|| corrupt("prepared batch missing"))?;
    let current = super::review::snapshot(connection, &m.next_material.material_id)?;
    if current.as_ref() != prepared.expected_prefix.as_ref() {
        return Err(conflict("course_batch.prepared_snapshot_changed"));
    }
    match (&current, old_media, &m.initial_media) {
        (None, None, Some(initial)) if initial == &prepared.expected_media => {
            original_media(initial, &m.plan)?
        }
        (Some(_), Some(old), None) if old == &prepared.expected_media => {
            validate_media_assets(old)?;
            if old.contract.source_duration_ms() != m.plan.duration_ms {
                return Err(conflict("course_batch.prepared_media_changed"));
            }
        }
        (Some(_), Some(old), Some(initial))
            if old == initial && old == &prepared.expected_media =>
        {
            validate_media_assets(old)?
        }
        _ => return Err(conflict("course_batch.prepared_media_changed")),
    }
    if prepared.expected_media.contract.source_duration_ms() != m.plan.duration_ms {
        return Err(conflict("course_batch.prepared_media_changed"));
    }
    let old_count = current.as_ref().map_or(0, |s| s.material.sentences.len());
    let ids = m.next_material.sentence_ids();
    let mut analyses = current
        .as_ref()
        .map(|s| s.analyses.clone())
        .unwrap_or_default();
    let mut choices = current
        .as_ref()
        .map(|s| s.choices.clone())
        .unwrap_or_default();
    if let Some(current) = &current {
        linewise_core::batch_audio_seam::rebind_choices(&current.material, &m.next_material, &mut choices);
    }
    analyses.extend(m.new_analyses.iter().cloned().map(Some));
    choices.extend(ids.iter().skip(old_count).map(|id| SentenceChoice {
        sentence_id: id.clone(),
        ..Default::default()
    }));
    if let Some(spec) = &m.plan.preparation {
        if m.new_analyses
            .iter()
            .any(|a| a.target_language != spec.target_language)
        {
            return Err(conflict("course batch preparation target changed"));
        }
    }
    let next_analyses = analyses
        .iter()
        .zip(&ids)
        .map(|(a, id)| {
            a.clone().unwrap_or(SentenceAnalysis {
                word_timing_policy: None,
                sentence_id: id.clone(),
                script: None,
                target_language: String::new(),
                translation: String::new(),
                translation_source_hash: None,
                fallback_reason: None,
            })
        })
        .collect();
    let expected = MaterialReviewSnapshot {
        material: m.next_material.clone(),
        analyses,
        choices,
    };
    // Reuse the existing pure text/script/translation/mute/timeline validator.
    // This does not invoke its whole-course parent/final-batch publication path.
    super::prepared_course::candidate_snapshot(&PreparedCourseMutation {
        parent_request_id: m.parent_request_id.clone(),
        worker: m.worker.clone(),
        generation: m.generation,
        expected,
        expected_media: Some(prepared.expected_media.clone()),
        analyses: next_analyses,
        next_media: Some(prepared.next_media.clone()),
    })?;
    Ok(prepared.next_media.clone())
}
pub(super) fn append(
    stores: &SqliteStores,
    m: &CourseBatchAppendMutation,
) -> Result<CourseBatchAppendOutcome, StorageError> {
    m.validate().map_err(corrupt)?;
    let input_hash = m.fingerprint().map_err(corrupt)?;
    let plan_id = m.plan.id().map_err(corrupt)?;
    let window = m.plan.window(m.batch_index).map_err(corrupt)?;
    let next = &m.next_material;
    let next_json = serde_json::to_string(next).map_err(corrupt)?;
    let next_hash = content_hash(next_json.as_bytes());
    let mut connection = stores.lock()?;
    let tx = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(io)?;
    super::job_purge::assert_not_deleted(&tx, &m.parent_request_id)?;
    // Historical batch replay never writes the present material or resets the
    // newer cursor, including after cancellation or a later completed batch.
    let old_receipt:Option<(String,Vec<u8>,String)>=tx.query_row("SELECT input_hash,receipt,receipt_hash FROM course_batch_publications WHERE parent_request_id=?1 AND batch_index=?2",params![m.parent_request_id,m.batch_index],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(io)?;
    if let Some((fingerprint, bytes, hash)) = old_receipt {
        let receipt: CourseBatchAppendReceipt = serde_json::from_slice(&bytes).map_err(corrupt)?;
        if fingerprint != input_hash
            || hash != content_hash(&bytes)
            || receipt.parent_request_id != m.parent_request_id
            || receipt.plan_id != plan_id
            || receipt.batch_id != window.id
            || receipt.batch_index != m.batch_index
            || receipt.material_id != next.material_id
            || receipt.prefix_hash != next_hash
        {
            return Err(conflict("course batch replay input changed"));
        }
        return Ok(CourseBatchAppendOutcome {
            receipt,
            replayed: true,
        });
    }
    assert_parent_scope(
        &tx,
        &m.parent_request_id,
        &m.worker,
        m.generation,
        &m.plan.processing_identity,
    )?;
    assert_frozen_business_window(&tx, m)?;
    let old = production(&tx, &next.material_id)?;
    let material_json: Option<String> = tx
        .query_row(
            "SELECT json FROM materials WHERE material_id=?1",
            [&next.material_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    let previous: Option<Material> = material_json
        .map(|j| serde_json::from_str(&j).map_err(corrupt))
        .transpose()?;
    let old_count = match (&old, &previous) {
        (None, None) if m.batch_index == 0 && m.expected_next_index == 0 => 0,
        (Some((cursor, plan)), Some(previous))
            if cursor.parent_request_id == m.parent_request_id
                && cursor.plan_id == plan_id
                && plan == &m.plan
                && cursor.next_index == m.batch_index
                && m.expected_next_index == cursor.next_index =>
        {
            if cursor.prefix_hash
                != content_hash(serde_json::to_string(previous).map_err(corrupt)?.as_bytes())
                || previous.material_id != next.material_id
                || previous.source_hash != next.source_hash
                || previous.processing_fingerprint != next.processing_fingerprint
                || previous.raw.lang != next.raw.lang
                || previous.linear.lang != next.linear.lang
                || !next.raw.cues.starts_with(&previous.raw.cues)
                || !linewise_core::batch_audio_seam::preserves_prefix(previous, next)
            {
                return Err(conflict("course batch cannot replace its published prefix"));
            }
            previous.sentences.len()
        }
        _ => return Err(conflict("course batch publication cursor changed")),
    };
    let ids = next.sentence_ids();
    let new_ids = &ids[old_count..];
    if m.new_analyses.len() != new_ids.len()
        || m.new_analyses
            .iter()
            .zip(new_ids)
            .any(|(a, id)| a.sentence_id != *id)
    {
        return Err(conflict(
            "course batch analyses must belong only to new sentences",
        ));
    }
    evidence(&tx, m)?;
    let old_media = media(&tx, &next.material_id)?;
    let prepared_media = if m.prepared_media.is_some() {
        Some(prepared_batch_snapshot(&tx, m, old_media.as_ref())?)
    } else {
        None
    };
    if prepared_media.is_none() {
        match (&previous, &old_media, &m.initial_media) {
            (None, None, Some(value)) => original_media(value, &m.plan)?,
            (Some(_), Some(old), None) => original_media(old, &m.plan)?,
            (Some(_), Some(old), Some(supplied)) if old == supplied => {
                original_media(old, &m.plan)?
            }
            _ => {
                return Err(conflict(
                    "course batch cannot replace active media references",
                ));
            }
        }
    }
    if previous.is_none() {
        tx.execute(
            "INSERT INTO materials(material_id,source_hash,json) VALUES(?1,?2,?3)",
            params![next.material_id, next.source_hash, next_json],
        )
        .map_err(io)?;
    } else {
        tx.execute(
            "UPDATE materials SET json=?2 WHERE material_id=?1",
            params![next.material_id, next_json],
        )
        .map_err(io)?;
    }
    // Same transaction as the suffix: reclaim only proven optional padding.
    // IDs/text/analyses/learning rows remain unchanged; historical receipts
    // still replay their original snapshot without rewriting this material.
    if let Some(previous) = &previous {
        if let Some((old, new)) = previous
            .sentences
            .last()
            .zip(next.sentences.get(old_count.saturating_sub(1)))
        {
            if old != new {
                let id = &next.sentence_ids()[old_count - 1];
                let changed = tx
                    .execute(
                        "UPDATE sentences SET json=?2 WHERE sentence_id=?1",
                        params![id, serde_json::to_string(new).map_err(corrupt)?],
                    )
                    .map_err(io)?;
                if changed != 1 {
                    return Err(conflict("course_batch.seam_snapshot_changed"));
                }
                // Rebind the manual range atomically with the derived seam. A
                // stale source/text binding is deliberately left untrusted.
                let json: Option<String> = tx.query_row(
                    "SELECT json FROM sentence_choices WHERE sentence_id=?1", [id], |r| r.get(0)
                ).optional().map_err(io)?;
                if let Some(json) = json {
                    let mut choices: [linewise_core::execution::SentenceChoice; 1] = [serde_json::from_str(&json).map_err(corrupt)?];
                    linewise_core::batch_audio_seam::rebind_choices(previous, next, &mut choices);
                    tx.execute("UPDATE sentence_choices SET json=?2 WHERE sentence_id=?1",
                        params![id, serde_json::to_string(&choices[0]).map_err(corrupt)?]).map_err(io)?;
                }

            }
        }
    }
    for ((sentence, id), analysis) in next.sentences[old_count..]
        .iter()
        .zip(new_ids)
        .zip(&m.new_analyses)
    {
        tx.execute(
            "INSERT INTO sentences(sentence_id,material_id,json) VALUES(?1,?2,?3)",
            params![
                id,
                next.material_id,
                serde_json::to_string(sentence).map_err(corrupt)?
            ],
        )
        .map_err(io)?;
        tx.execute(
            "INSERT INTO sentence_analysis(sentence_id,json) VALUES(?1,?2)",
            params![id, serde_json::to_string(analysis).map_err(corrupt)?],
        )
        .map_err(io)?;
    }
    if previous.is_none() {
        let initial = prepared_media
            .as_ref()
            .or(m.initial_media.as_ref())
            .ok_or_else(|| conflict("initial course media missing"))?;
        tx.execute(
            "INSERT INTO material_media(material_id,json) VALUES(?1,?2)",
            params![
                next.material_id,
                serde_json::to_string(initial).map_err(corrupt)?
            ],
        )
        .map_err(io)?;
        tx.execute("INSERT INTO course_batch_production(material_id,parent_request_id,plan_id,plan_json,next_index,published_until_ms,sentence_count,prefix_hash) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",params![next.material_id,m.parent_request_id,plan_id,serde_json::to_string(&m.plan).map_err(corrupt)?,m.batch_index+1,window.end_ms,next.sentences.len() as u64,next_hash]).map_err(io)?;
        super::display_metadata::link(&tx, &m.parent_request_id, &next.material_id)?;
    } else {
        if let Some(value) = &prepared_media {
            tx.execute(
                "UPDATE material_media SET json=?2 WHERE material_id=?1",
                params![
                    next.material_id,
                    serde_json::to_string(value).map_err(corrupt)?
                ],
            )
            .map_err(io)?;
        }
        let changed=tx.execute("UPDATE course_batch_production SET next_index=?2,published_until_ms=?3,sentence_count=?4,prefix_hash=?5 WHERE material_id=?1 AND next_index=?6 AND parent_request_id=?7",params![next.material_id,m.batch_index+1,window.end_ms,next.sentences.len() as u64,next_hash,m.expected_next_index,m.parent_request_id]).map_err(io)?;
        if changed != 1 {
            return Err(conflict("course batch publication CAS changed"));
        }
    }
    let receipt = CourseBatchAppendReceipt {
        parent_request_id: m.parent_request_id.clone(),
        plan_id,
        batch_id: window.id,
        batch_index: m.batch_index,
        material_id: next.material_id.clone(),
        published_batches: m.batch_index + 1,
        total_batches: m.plan.batch_count().map_err(corrupt)?,
        sentence_count: next.sentences.len() as u64,
        published_until_ms: window.end_ms,
        source_duration_ms: m.plan.duration_ms,
        prefix_hash: next_hash,
    };
    let encoded = serde_json::to_vec(&receipt).map_err(corrupt)?;
    tx.execute("INSERT INTO course_batch_publications(parent_request_id,batch_index,input_hash,receipt,receipt_hash) VALUES(?1,?2,?3,?4,?5)",params![m.parent_request_id,m.batch_index,input_hash,encoded,content_hash(&encoded)]).map_err(io)?;
    tx.commit().map_err(io)?;
    Ok(CourseBatchAppendOutcome {
        receipt,
        replayed: false,
    })
}

/// An explicit unknown/malformed policy must never fall through historical
/// bare-identity shortcuts. Opaque historical payloads without it stay legacy.
fn semantic_tail_policy(
    command: &linewise_core::processing_queue::NewProcessingJob,
) -> Result<Option<linewise_core::semantic_audio_identity::SemanticTailRecipe>, StorageError> {
    let Ok(payload) = serde_json::from_slice::<serde_json::Value>(&command.payload) else {
        return Ok(None);
    };
    let Some(policy) = payload.get("semantic_tail_recipe").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    serde_json::from_value(policy.clone())
        .map(Some)
        .map_err(|_| conflict("course_batch.invalid_semantic_tail_policy"))
}

fn semantic_alignment_fallback_policy(
    command: &linewise_core::processing_queue::NewProcessingJob,
) -> Result<
    Option<linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe>,
    StorageError,
> {
    let Ok(payload) = serde_json::from_slice::<serde_json::Value>(&command.payload) else {
        return Ok(None);
    };
    let Some(policy) = payload
        .get("semantic_alignment_fallback_recipe")
        .filter(|v| !v.is_null())
    else {
        return Ok(None);
    };
    serde_json::from_value(policy.clone())
        .map(Some)
        .map_err(|_| conflict("course_batch.invalid_semantic_alignment_fallback_policy"))
}

fn business_batch_window_policy(
    command: &linewise_core::processing_queue::NewProcessingJob,
) -> Result<Option<linewise_core::course_batches::BusinessBatchWindowRecipe>, StorageError> {
    let Ok(payload) = serde_json::from_slice::<serde_json::Value>(&command.payload) else {
        return Ok(None);
    };
    let Some(policy) = payload
        .get("business_batch_window_recipe")
        .filter(|v| !v.is_null())
    else {
        return Ok(None);
    };
    serde_json::from_value(policy.clone())
        .map(Some)
        .map_err(|_| conflict("course_batch.invalid_business_batch_window_policy"))
}

fn source_text_budget_policy(
    command: &linewise_core::processing_queue::NewProcessingJob,
) -> Result<Option<linewise_core::source_text_batch::SourceTextBudgetRecipe>, StorageError> {
    let Ok(payload) = serde_json::from_slice::<serde_json::Value>(&command.payload) else {
        return Ok(None);
    };
    let Some(policy) = payload
        .get("source_text_budget_recipe")
        .filter(|v| !v.is_null())
    else {
        return Ok(None);
    };
    serde_json::from_value(policy.clone())
        .map(Some)
        .map_err(|_| conflict("course_batch.invalid_source_text_budget_policy"))
}

/// Only an explicit new window selection is constrained here. Historical None
/// preserves all old adapter-bounded/custom plans, not a new implicit default.
fn assert_frozen_business_window(
    connection: &Connection,
    m: &CourseBatchAppendMutation,
) -> Result<(), StorageError> {
    let bytes: Vec<u8> = connection
        .query_row(
            "SELECT command FROM processing_jobs WHERE request_id=?1",
            [&m.parent_request_id],
            |r| r.get(0),
        )
        .map_err(io)?;
    let command: linewise_core::processing_queue::NewProcessingJob =
        serde_json::from_slice(&bytes).map_err(corrupt)?;
    if let Some(policy) = business_batch_window_policy(&command)? {
        if m.plan.target_window_ms
            != linewise_core::course_batches::business_batch_window_ms(Some(policy))
        {
            return Err(conflict("course_batch.business_window_changed"));
        }
    }
    Ok(())
}

/// Recompute only the admitted semantic audio variant. A prefix is never authority;
/// paths are non-secret frozen values and this helper performs no native IO.
fn semantic_parent_identity(
    command: &linewise_core::processing_queue::NewProcessingJob,
    base: &str,
    tail: Option<linewise_core::semantic_audio_identity::SemanticTailRecipe>,
    fallback: Option<linewise_core::semantic_audio_identity::SemanticAlignmentFallbackRecipe>,
    business: Option<linewise_core::course_batches::BusinessBatchWindowRecipe>,
    budget: Option<linewise_core::source_text_batch::SourceTextBudgetRecipe>,
) -> Result<Option<String>, StorageError> {
    use linewise_core::{
        processing_queue::ProcessingOperation,
        semantic_audio_identity::{
            business_batch_window_processing_identity,
            semantic_alignment_fallback_processing_identity, semantic_audio_processing_identity,
            semantic_ctc_provider_identity, semantic_ctc_silero_provider_identity,
            semantic_source_budget_processing_identity, semantic_tail_processing_identity,
        },
        text_batch::BatchTextRecipe,
    };
    if !matches!(
        command.operation,
        ProcessingOperation::AudioSource | ProcessingOperation::AudioPcm
    ) {
        return Ok(None);
    }
    if content_hash(&command.payload) != command.payload_hash {
        return Ok(None);
    }
    let payload: serde_json::Value = serde_json::from_slice(&command.payload).map_err(corrupt)?;
    let Some(envelope) = payload.as_object() else {
        return Ok(None);
    };
    if payload["version"].as_u64() != Some(1)
        || envelope.keys().any(|key| {
            !matches!(
                key.as_str(),
                "version"
                    | "command"
                    | "file_speech"
                    | "course_batch_policy"
                    | "recorded_text_batch_recipe"
                    | "semantic_tail_recipe"
                    | "semantic_alignment_fallback_recipe"
                    | "business_batch_window_recipe"
                    | "source_text_budget_recipe"
                    | "cloud_asr_scheduling_recipe"
                    | "course_instance_recipe"
            )
        })
    {
        return Ok(None);
    }
    if let Some(recipe) = payload
        .get("cloud_asr_scheduling_recipe")
        .filter(|v| !v.is_null())
    {
        if serde_json::from_value::<linewise_core::course_batches::CloudAsrSchedulingRecipe>(
            recipe.clone(),
        )
        .is_err()
            || business.is_none()
            || payload["file_speech"]["kind"].as_str() != Some("cloud")
            || serde_json::from_value::<linewise_core::course_batches::CourseBatchPolicy>(
                payload["course_batch_policy"].clone(),
            )
            .is_err()
        {
            return Ok(None);
        }
    }
    let Some(variants) = payload["command"].as_object().filter(|v| v.len() == 1) else {
        return Ok(None);
    };
    let (tag, value) = variants.iter().next().expect("one checked variant");
    let native = match (command.operation, tag.as_str()) {
        (ProcessingOperation::AudioSource, "audio_source")
        | (ProcessingOperation::AudioPcm, "audio_pcm") => false,
        (ProcessingOperation::AudioSource, "native_audio_source") => true,
        _ => return Ok(None),
    };
    let Some(body) = value.as_object() else {
        return Ok(None);
    };
    if body.len() != 2 || !body.contains_key("request") || !body.contains_key("config") {
        return Ok(None);
    }
    let request = &body["request"];
    if request["idempotency_key"].as_str() != Some(command.request_id.as_str()) {
        return Ok(None);
    }
    let Ok(spec) = serde_json::from_value::<linewise_core::course_batches::CoursePreparationSpec>(
        request["preparation"].clone(),
    ) else {
        return Ok(None);
    };
    if !matches!(
        spec.text_batch_recipe,
        Some(
            BatchTextRecipe::SemanticTextFirstV5
                | BatchTextRecipe::ReferencedProcessedTextV6
                | BatchTextRecipe::EndpointProcessedTextV7
                | BatchTextRecipe::EndpointProcessedTextV8
        )
    ) {
        return Ok(None);
    }
    if tail
        == Some(linewise_core::semantic_audio_identity::SemanticTailRecipe::HoldUnclaimedSuffixV2)
        && !matches!(
            spec.text_batch_recipe,
            Some(
                BatchTextRecipe::ReferencedProcessedTextV6
                    | BatchTextRecipe::EndpointProcessedTextV7
                    | BatchTextRecipe::EndpointProcessedTextV8
            )
        )
    {
        return Ok(None);
    }
    if !linewise_core::source_text_batch::budget_matches_business_window(budget, business) {
        return Ok(None);
    }
    let Some(config) = body["config"].as_object() else {
        return Ok(None);
    };
    if native {
        let frozen_cloud_ctc = config
            .get("offline_alignment")
            .is_some_and(|v| !v.is_null())
            && payload["file_speech"]["kind"].as_str() == Some("cloud")
            && payload["file_speech"]["identity"]
                .as_str()
                .is_some_and(|v| !v.is_empty());
        if config.keys().any(|key| {
            !matches!(
                key.as_str(),
                "model_path" | "job_root" | "offline_alignment"
            )
        }) || config
            .get("job_root")
            .and_then(|v| v.as_str())
            .is_none_or(str::is_empty)
            || config
                .get("model_path")
                .and_then(|v| v.as_str())
                .is_none_or(|model| model.is_empty() && !frozen_cloud_ctc)
        {
            return Ok(None);
        }
    }
    let provider = match config.get("offline_alignment").filter(|v| !v.is_null()) {
        None => None,
        Some(value) => {
            let Some(alignment) = value.as_object() else {
                return Ok(None);
            };
            if alignment.keys().any(|key| {
                !matches!(
                    key.as_str(),
                    "model_path" | "job_root" | "decode" | "acoustic" | "evaluation"
                )
            }) {
                return Ok(None);
            }
            let (Some(model), Some(root)) =
                (value["model_path"].as_str(), value["job_root"].as_str())
            else {
                return Ok(None);
            };
            let identity = match value.get("acoustic").filter(|value| !value.is_null()) {
                None => semantic_ctc_provider_identity(model, root),
                Some(value) => {
                    let Some(acoustic) = value.as_object() else {
                        return Ok(None);
                    };
                    if acoustic
                        .keys()
                        .any(|key| !matches!(key.as_str(), "model_path" | "policy"))
                    {
                        return Ok(None);
                    }
                    let Some(acoustic_model) = value["model_path"].as_str() else {
                        return Ok(None);
                    };
                    let policy = match acoustic.get("policy") {
                        None => Default::default(),
                        Some(value) => {
                            let Ok(policy) = serde_json::from_value::<
                                linewise_core::acoustic_boundary::BoundaryPolicy,
                            >(value.clone()) else {
                                return Ok(None);
                            };
                            policy
                        }
                    };
                    semantic_ctc_silero_provider_identity(model, root, acoustic_model, policy)
                }
            };
            let Ok(identity) = identity else {
                return Ok(None);
            };
            Some(identity)
        }
    };
    if fallback.is_some() && provider.is_none() {
        return Ok(None);
    }
    let legacy = if native && provider.is_none() {
        // No CTC field: preserve the original Android base byte for byte.
        base.to_owned()
    } else {
        semantic_audio_processing_identity(base, provider.as_deref()).map_err(corrupt)?
    };
    let selected_tail = semantic_tail_processing_identity(&legacy, tail).map_err(corrupt)?;
    let selected_fallback =
        semantic_alignment_fallback_processing_identity(&selected_tail, fallback)
            .map_err(corrupt)?;
    let selected_business =
        business_batch_window_processing_identity(&selected_fallback, business).map_err(corrupt)?;
    let selected_budget =
        semantic_source_budget_processing_identity(&selected_business, budget).map_err(corrupt)?;
    let instance = payload
        .get("course_instance_recipe")
        .filter(|v| !v.is_null())
        .map(|v| {
            serde_json::from_value::<linewise_core::semantic_audio_identity::CourseInstanceRecipe>(
                v.clone(),
            )
        })
        .transpose()
        .map_err(corrupt)?;
    linewise_core::semantic_audio_identity::course_instance_processing_identity(
        &selected_budget,
        instance,
        &command.request_id,
    )
    .map(Some)
    .map_err(corrupt)
}

/// A new native CTC selection must never use historical bare authorization.
fn has_native_semantic_alignment(
    command: &linewise_core::processing_queue::NewProcessingJob,
) -> bool {
    serde_json::from_slice::<serde_json::Value>(&command.payload)
        .ok()
        .is_some_and(|p| {
            let native = &p["command"]["native_audio_source"];
            native["request"]["preparation"]["text_batch_recipe"]
                .as_str()
                .is_some_and(|recipe| {
                    matches!(
                        recipe,
                        "semantic_text_first_v5"
                            | "referenced_processed_text_v6"
                            | "endpoint_processed_text_v7"
                            | "endpoint_processed_text_v8"
                    )
                })
                && !native["config"]["offline_alignment"].is_null()
        })
}

/// Internal actor controls have no caller-supplied plan identity. Derive their
/// scope from the immutable command; publication must still supply its real plan.
pub(super) fn frozen_parent_scope_identity(
    command: &linewise_core::processing_queue::NewProcessingJob,
) -> Result<String, StorageError> {
    let tail = semantic_tail_policy(command)?;
    let fallback = semantic_alignment_fallback_policy(command)?;
    let business = business_batch_window_policy(command)?;
    let budget = source_text_budget_policy(command)?;
    if tail.is_none()
        && fallback.is_none()
        && business.is_none()
        && budget.is_none()
        && !has_native_semantic_alignment(command)
    {
        return Ok(command.service_identity.clone());
    }
    semantic_parent_identity(
        command,
        &command.service_identity,
        tail,
        fallback,
        business,
        budget,
    )?
    .ok_or_else(|| conflict("course_batch.invalid_semantic_tail_parent"))
}

pub(super) fn assert_parent_scope(
    connection: &Connection,
    parent: &str,
    worker: &linewise_core::processing_queue::WorkerLease,
    generation: u64,
    processing_identity: &str,
) -> Result<(), StorageError> {
    super::job_purge::assert_not_deleted(connection, parent)?;
    let current_worker: Option<(String, u64)> = connection
        .query_row(
            "SELECT owner_id,term FROM processing_worker WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(io)?;
    if current_worker != Some((worker.owner_id.clone(), worker.term)) {
        return Err(conflict("course batch global worker term changed"));
    }
    let owner:Option<OwnerRow>=connection.query_row("SELECT generation,owner_id,owner_term,state,cancel_requested,command FROM processing_jobs WHERE request_id=?1",[parent],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).optional().map_err(io)?;
    let Some((current_generation, owner, term, state, cancelled, command)) = owner else {
        return Err(conflict("course batch parent job missing"));
    };
    let command: linewise_core::processing_queue::NewProcessingJob =
        serde_json::from_slice(&command).map_err(corrupt)?;
    let state: TaskLifecycle =
        serde_json::from_value(serde_json::Value::String(state)).map_err(corrupt)?;
    let tail = semantic_tail_policy(&command)?;
    let fallback = semantic_alignment_fallback_policy(&command)?;
    let business = business_batch_window_policy(&command)?;
    let budget = source_text_budget_policy(&command)?;
    let legacy_policy = tail.is_none()
        && fallback.is_none()
        && business.is_none()
        && budget.is_none()
        && !has_native_semantic_alignment(&command);
    let same_identity = legacy_policy && command.service_identity == processing_identity;
    let explicitly_recorded = legacy_policy
        && processing_identity
            == format!(
                "{}:{}",
                linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE,
                command.service_identity
            )
        && super::text_failure_resolution::authorizes_recorded_batches(connection, &command)?;
    let semantic = if same_identity || explicitly_recorded {
        false
    } else {
        let direct = semantic_parent_identity(
            &command,
            &command.service_identity,
            tail,
            fallback,
            business,
            budget,
        )?;
        let recorded_base = format!(
            "{}:{}",
            linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE,
            command.service_identity
        );
        direct.as_deref() == Some(processing_identity)
            || (semantic_parent_identity(
                &command,
                &recorded_base,
                tail,
                fallback,
                business,
                budget,
            )?
            .as_deref()
                == Some(processing_identity)
                && super::text_failure_resolution::authorizes_recorded_batches(
                    connection, &command,
                )?)
    };
    if current_generation != generation
        || owner.as_deref() != Some(worker.owner_id.as_str())
        || term != Some(worker.term)
        || cancelled
        || !matches!(state, TaskLifecycle::Active | TaskLifecycle::Restoring)
        || !(same_identity || explicitly_recorded || semantic)
    {
        return Err(conflict("course batch parent scope changed or stopped"));
    }
    Ok(())
}

pub(super) fn publish_analyses(
    stores: &SqliteStores,
    m: &linewise_core::course_batch_publication::CourseBatchAnalysisMutation,
) -> Result<linewise_core::course_batch_publication::CourseBatchAnalysisOutcome, StorageError> {
    use linewise_core::{
        course_batch_publication::CourseBatchAnalysisOutcome,
        execution::{Material, SentenceAnalysis, SentenceChoice},
    };
    m.validate().map_err(corrupt)?;
    let mut connection = stores.lock()?;
    let tx = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(io)?;
    super::job_purge::assert_not_deleted(&tx, &m.parent_request_id)?;
    let (cursor, plan) = production(&tx, &m.material_id)?
        .ok_or_else(|| conflict("course batch production missing"))?;
    if cursor.parent_request_id != m.parent_request_id
        || cursor.prefix_hash != m.expected_prefix_hash
    {
        return Err(conflict("course batch analysis prefix changed"));
    }
    assert_parent_scope(
        &tx,
        &m.parent_request_id,
        &m.worker,
        m.generation,
        &plan.processing_identity,
    )?;
    let material_json: String = tx
        .query_row(
            "SELECT json FROM materials WHERE material_id=?1",
            [&m.material_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(io)?
        .ok_or_else(|| conflict("course batch material missing"))?;
    let material: Material = serde_json::from_str(&material_json).map_err(corrupt)?;
    if content_hash(material_json.as_bytes()) != cursor.prefix_hash
        || material.material_id != m.material_id
        || material.source_hash != plan.source_hash
        || material.processing_fingerprint != cursor.plan_id
        || material.sentences.len() as u64 != cursor.sentence_count
    {
        return Err(conflict(
            "course batch analysis material differs from prefix",
        ));
    }
    original_media(
        &media(&tx, &m.material_id)?.ok_or_else(|| conflict("course batch media missing"))?,
        &plan,
    )?;
    let ids = material.sentence_ids();
    let sentences: std::collections::BTreeMap<_, _> = ids
        .iter()
        .zip(&material.sentences)
        .map(|(id, sentence)| (id.as_str(), sentence))
        .collect();
    let mut outcome = CourseBatchAnalysisOutcome {
        updated_sentence_ids: vec![],
        conflicted_sentence_ids: vec![],
    };
    for update in &m.updates {
        let id = &update.expected.sentence_id;
        let sentence = sentences
            .get(id.as_str())
            .ok_or_else(|| conflict("course batch analysis sentence is outside prefix"))?;
        let stored_sentence: Option<(String, String)> = tx
            .query_row(
                "SELECT material_id,json FROM sentences WHERE sentence_id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(io)?;
        let Some((stored_material_id, stored_sentence_json)) = stored_sentence else {
            return Err(conflict("course batch sentence row missing"));
        };
        let stored_sentence: linewise_core::Sentence =
            serde_json::from_str(&stored_sentence_json).map_err(corrupt)?;
        if stored_material_id != m.material_id || stored_sentence != **sentence {
            return Err(conflict("course batch analysis sentence evidence changed"));
        }
        if plan
            .preparation
            .as_ref()
            .is_some_and(|spec| update.next.target_language != spec.target_language)
        {
            return Err(conflict(
                "course batch translation target differs from admitted preparation",
            ));
        }
        if !update.next.translation.is_empty()
            && update.next.translation_source_hash.as_deref()
                != Some(content_hash(sentence.raw_text.as_bytes()).as_str())
        {
            return Err(conflict(
                "course batch translation must belong to original sentence text",
            ));
        }
        let current_json: Option<String> = tx
            .query_row(
                "SELECT json FROM sentence_analysis WHERE sentence_id=?1",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(io)?;
        let current: Option<SentenceAnalysis> = current_json
            .as_ref()
            .map(|json| serde_json::from_str(json).map_err(corrupt))
            .transpose()?;
        let choice_json: Option<String> = tx
            .query_row(
                "SELECT json FROM sentence_choices WHERE sentence_id=?1",
                [id],
                |row| row.get(0),
            )
            .optional()
            .map_err(io)?;
        let choice: Option<SentenceChoice> = choice_json
            .map(|json| serde_json::from_str(&json).map_err(corrupt))
            .transpose()?;
        if choice
            .as_ref()
            .is_some_and(|choice| choice.sentence_id != *id)
        {
            return Err(corrupt("course batch choice belongs to another sentence"));
        }
        if choice
            .as_ref()
            .is_some_and(|choice| choice.restored || choice.adopted_ungrounded)
            || current
                .as_ref()
                .is_none_or(|current| current != &update.expected && current != &update.next)
        {
            outcome.conflicted_sentence_ids.push(id.clone());
            continue;
        }
        if current.as_ref() == Some(&update.next) {
            outcome.updated_sentence_ids.push(id.clone());
            continue;
        }
        let changed = tx
            .execute(
                "UPDATE sentence_analysis SET json=?2 WHERE sentence_id=?1 AND json=?3",
                params![
                    id,
                    serde_json::to_string(&update.next).map_err(corrupt)?,
                    current_json
                ],
            )
            .map_err(io)?;
        if changed == 1 {
            outcome.updated_sentence_ids.push(id.clone());
        } else {
            outcome.conflicted_sentence_ids.push(id.clone());
        }
    }
    tx.commit().map_err(io)?;
    Ok(outcome)
}
