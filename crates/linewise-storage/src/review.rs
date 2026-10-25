use super::*;
use linewise_core::{cache::TranslationCacheKey, execution::SentenceChoice};
pub(super) fn snapshot(
    connection: &Connection,
    id: &str,
) -> Result<Option<linewise_core::execution::MaterialReviewSnapshot>, StorageError> {
    let json: Option<String> = connection
        .query_row(
            "SELECT json FROM materials WHERE material_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    let Some(json) = json else { return Ok(None) };
    let material: Material = serde_json::from_str(&json).map_err(corrupt)?;
    let mut analyses = Vec::new();
    let mut choices = Vec::new();
    for id in material.sentence_ids() {
        let analysis: Option<String> = connection
            .query_row(
                "SELECT json FROM sentence_analysis WHERE sentence_id=?1",
                [&id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        analyses.push(
            analysis
                .map(|s| serde_json::from_str(&s).map_err(corrupt))
                .transpose()?,
        );
        choices.push(choice(connection, &id)?.unwrap_or(SentenceChoice {
            sentence_id: id,
            ..Default::default()
        }));
    }
    Ok(Some(linewise_core::execution::MaterialReviewSnapshot {
        material,
        analyses,
        choices,
    }))
}

pub(super) fn commit_original_media_fallback(
    connection: &mut Connection,
    expected: &linewise_core::execution::MaterialReviewSnapshot,
    expected_media: &linewise_core::execution::MediaAssets,
    analyses: &[linewise_core::execution::SentenceAnalysis],
    original_media: &linewise_core::execution::MediaAssets,
) -> Result<(), StorageError> {
    validate_media_assets(original_media)?;
    let material = &expected.material;
    let ids = material.sentence_ids();
    let mut permitted_media = expected_media.clone();
    permitted_media.clean_audio_path = expected_media.raw_audio_path.clone();
    permitted_media.rendered_sha256 = original_media.rendered_sha256.clone();
    permitted_media.contract.mute_spans.spans.clear();
    if original_media != &permitted_media
        || original_media.material_id != material.material_id
        || analyses.len() != ids.len()
        || expected.analyses.len() != ids.len()
        || expected.choices.len() != ids.len()
    {
        return Err(corrupt("invalid original media fallback"));
    }
    for ((analysis, id), sentence) in analyses.iter().zip(&ids).zip(&material.sentences) {
        if &analysis.sentence_id != id
            || analysis.script.is_some()
            || (!analysis.translation.is_empty()
                && analysis.translation_source_hash.as_deref()
                    != Some(content_hash(sentence.raw_text.as_bytes()).as_str()))
        {
            return Err(corrupt("original media fallback text version differs"));
        }
    }
    let tx = connection.transaction().map_err(io)?;
    if snapshot(&tx, &material.material_id)?.as_ref() != Some(expected) {
        return Err(StorageError::Conflict(
            "media fallback review baseline changed".into(),
        ));
    }
    let media_json: Option<String> = tx
        .query_row(
            "SELECT json FROM material_media WHERE material_id=?1",
            [&material.material_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(io)?;
    let current_media = media_json
        .map(|json| {
            serde_json::from_str::<linewise_core::execution::MediaAssets>(&json).map_err(corrupt)
        })
        .transpose()?;
    if current_media.as_ref() != Some(expected_media) {
        return Err(StorageError::Conflict(
            "media fallback media baseline changed".into(),
        ));
    }
    for (analysis, previous) in analyses.iter().zip(&expected.analyses) {
        let learned: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM practice_events WHERE sentence_id=?1) OR EXISTS(SELECT 1 FROM srs_records WHERE sentence_id=?1)",
            [&analysis.sentence_id], |row| row.get(0),
        ).map_err(io)?;
        if learned
            && previous
                .as_ref()
                .and_then(|analysis| analysis.script.as_ref())
                != analysis.script.as_ref()
        {
            return Err(StorageError::Conflict(
                "cannot change scoring baseline after practice".into(),
            ));
        }
        tx.execute(
            "INSERT INTO sentence_analysis(sentence_id,json) VALUES(?1,?2) ON CONFLICT(sentence_id) DO UPDATE SET json=excluded.json",
            params![analysis.sentence_id, serde_json::to_string(analysis).map_err(corrupt)?],
        ).map_err(io)?;
    }
    tx.execute(
        "UPDATE material_media SET json=?2 WHERE material_id=?1",
        params![
            original_media.material_id,
            serde_json::to_string(original_media).map_err(corrupt)?
        ],
    )
    .map_err(io)?;
    tx.commit().map_err(io)
}
pub(super) fn commit_review(
    connection: &mut Connection,
    mutation: &linewise_core::execution::SentenceReviewMutation,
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
            "missing review command envelope".into(),
        ));
    };
    if fingerprint != mutation.fingerprint {
        return Err(StorageError::Conflict("review UUID input changed".into()));
    }
    if let Some(result) = result {
        return Ok(result);
    }
    let original = &mutation.expected.material;
    if snapshot(&tx, &original.material_id)?.as_ref() != Some(&mutation.expected) {
        return Err(StorageError::Conflict(
            "review baseline changed; retry command".into(),
        ));
    }
    let ids = original.sentence_ids();
    let index = ids
        .iter()
        .position(|id| *id == mutation.choice.sentence_id)
        .ok_or_else(|| corrupt("review sentence ownership mismatch"))?;
    if mutation.choice.restored && mutation.choice.adopted_ungrounded {
        return Err(corrupt("invalid review choice"));
    }
    let learned: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM practice_events WHERE sentence_id=?1) OR EXISTS(SELECT 1 FROM srs_records WHERE sentence_id=?1)", [&mutation.choice.sentence_id], |r|r.get(0)).map_err(io)?;
    let fork = learned && mutation.expected.choices[index] != mutation.choice;
    let result = if fork {
        if mutation.revision_id == original.material_id || mutation.revision_id.is_empty() {
            return Err(corrupt("invalid revision identity"));
        }
        let mut revised = original.clone();
        revised.material_id = mutation.revision_id.clone();
        tx.execute(
            "INSERT INTO materials(material_id,source_hash,json) VALUES(?1,?2,?3)",
            params![
                revised.material_id,
                revised.source_hash,
                serde_json::to_string(&revised).map_err(corrupt)?
            ],
        )
        .map_err(io)?;
        for (ordinal, (sentence, new_id)) in revised
            .sentences
            .iter()
            .zip(revised.sentence_ids())
            .enumerate()
        {
            tx.execute(
                "INSERT INTO sentences(sentence_id,material_id,json) VALUES(?1,?2,?3)",
                params![
                    new_id,
                    revised.material_id,
                    serde_json::to_string(sentence).map_err(corrupt)?
                ],
            )
            .map_err(io)?;
            if let Some(mut analysis) = mutation.expected.analyses[ordinal].clone() {
                analysis.sentence_id = new_id.clone();
                tx.execute(
                    "INSERT INTO sentence_analysis(sentence_id,json) VALUES(?1,?2)",
                    params![new_id, serde_json::to_string(&analysis).map_err(corrupt)?],
                )
                .map_err(io)?;
            }
            let mut next = if ordinal == index {
                mutation.choice.clone()
            } else {
                mutation.expected.choices[ordinal].clone()
            };
            next.sentence_id = new_id;
            tx.execute(
                "INSERT INTO sentence_choices(sentence_id,json) VALUES(?1,?2)",
                params![
                    next.sentence_id,
                    serde_json::to_string(&next).map_err(corrupt)?
                ],
            )
            .map_err(io)?;
        }
        // Media is immutable and shared by reference. A changed mute plan is
        // rejected by playback until a new clean file is rendered.
        let media: Option<String> = tx
            .query_row(
                "SELECT json FROM material_media WHERE material_id=?1",
                [&original.material_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        if let Some(json) = media {
            let mut media: linewise_core::execution::MediaAssets =
                serde_json::from_str(&json).map_err(corrupt)?;
            media.material_id = revised.material_id.clone();
            tx.execute(
                "INSERT INTO material_media(material_id,json) VALUES(?1,?2)",
                params![
                    media.material_id,
                    serde_json::to_string(&media).map_err(corrupt)?
                ],
            )
            .map_err(io)?;
        }
        tx.execute("INSERT INTO course_revisions(material_id,parent_material_id,request_id,created_at) VALUES(?1,?2,?3,?4)", params![revised.material_id,original.material_id,mutation.request_id,mutation.now_ms]).map_err(io)?;
        &mutation.revision_result
    } else {
        tx.execute("INSERT INTO sentence_choices(sentence_id,json) VALUES(?1,?2) ON CONFLICT(sentence_id) DO UPDATE SET json=excluded.json",params![mutation.choice.sentence_id,serde_json::to_string(&mutation.choice).map_err(corrupt)?]).map_err(io)?;
        &mutation.original_result
    };
    tx.execute(
        "UPDATE idempotency_keys SET result=?2 WHERE key=?1",
        params![mutation.request_id, result],
    )
    .map_err(io)?;
    tx.commit().map_err(io)?;
    Ok(result.clone())
}
pub(super) fn reading(
    connection: &Connection,
    id: &str,
) -> Result<Option<linewise_core::execution::ReadingDraft>, StorageError> {
    let json: Option<String> = connection
        .query_row(
            "SELECT json FROM reading_drafts WHERE material_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    json.map(|s| serde_json::from_str(&s).map_err(corrupt))
        .transpose()
}
pub(super) fn list_reading(
    connection: &Connection,
) -> Result<Vec<linewise_core::execution::ReadingDraft>, StorageError> {
    let mut statement = connection
        .prepare("SELECT json FROM reading_drafts WHERE material_id NOT IN (SELECT parent_material_id FROM manual_structure_revisions) ORDER BY material_id")
        .map_err(io)?;
    let rows = statement
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(io)?;
    rows.map(|r| serde_json::from_str(&r.map_err(io)?).map_err(corrupt))
        .collect()
}
pub(super) fn put_reading(
    connection: &mut Connection,
    draft: &linewise_core::execution::ReadingDraft,
) -> Result<String, StorageError> {
    if draft.sentences.concat() != draft.raw_text || draft.sentences.is_empty() {
        return Err(corrupt(
            "reading draft must preserve every source character",
        ));
    }
    let tx = connection.transaction().map_err(io)?;
    if let Some(old) = reading(&tx, &draft.material_id)? {
        if old.source_hash != draft.source_hash || old.raw_text != draft.raw_text {
            return Err(StorageError::Conflict("reading source changed".into()));
        }
    }
    tx.execute("INSERT INTO reading_drafts(material_id,source_hash,json) VALUES(?1,?2,?3) ON CONFLICT(material_id) DO UPDATE SET json=excluded.json",params![draft.material_id,draft.source_hash,serde_json::to_string(draft).map_err(corrupt)?]).map_err(io)?;
    tx.commit().map_err(io)?;
    Ok(draft.material_id.clone())
}
pub(super) fn choice(
    connection: &Connection,
    id: &str,
) -> Result<Option<SentenceChoice>, StorageError> {
    let json: Option<String> = connection
        .query_row(
            "SELECT json FROM sentence_choices WHERE sentence_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    json.map(|s| serde_json::from_str(&s).map_err(corrupt))
        .transpose()
}
pub(super) fn save_choice(
    connection: &mut Connection,
    next: &SentenceChoice,
) -> Result<(), StorageError> {
    if next.restored && next.adopted_ungrounded {
        return Err(corrupt("restoration and adoption cannot both be selected"));
    }
    let tx = connection.transaction().map_err(io)?;
    let previous = choice(&tx, &next.sentence_id)?.unwrap_or(SentenceChoice {
        sentence_id: next.sentence_id.clone(),
        ..SentenceChoice::default()
    });
    let history: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM practice_events WHERE sentence_id=?1)",
            [&next.sentence_id],
            |r| r.get(0),
        )
        .map_err(io)?;
    if history && previous != *next {
        return Err(StorageError::Conflict(
            "learning baseline already has practice; create a new course revision".into(),
        ));
    }
    tx.execute("INSERT INTO sentence_choices(sentence_id,json) VALUES(?1,?2) ON CONFLICT(sentence_id) DO UPDATE SET json=excluded.json",params![next.sentence_id,serde_json::to_string(next).map_err(corrupt)?]).map_err(io)?;
    tx.commit().map_err(io)
}
fn cache_key(key: &TranslationCacheKey) -> Result<String, StorageError> {
    serde_json::to_string(key).map_err(corrupt)
}
pub(super) fn translation(
    connection: &Connection,
    key: &TranslationCacheKey,
) -> Result<Option<String>, StorageError> {
    connection
        .query_row(
            "SELECT translation FROM translation_cache_local WHERE cache_key=?1",
            [cache_key(key)?],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)
}
pub(super) fn save_translation(
    connection: &mut Connection,
    key: &TranslationCacheKey,
    text: &str,
) -> Result<String, StorageError> {
    let tx = connection.transaction().map_err(io)?;
    tx.execute("INSERT INTO translation_cache_local(cache_key,translation) VALUES(?1,?2) ON CONFLICT(cache_key) DO NOTHING",params![cache_key(key)?,text]).map_err(io)?;
    let stored = translation(&tx, key)?.ok_or_else(|| corrupt("translation write missing"))?;
    tx.commit().map_err(io)?;
    Ok(stored)
}

pub(super) fn current_structure_revision(
    connection: &Connection,
    id: &str,
) -> Result<String, StorageError> {
    connection.query_row("WITH RECURSIVE chain(id) AS (VALUES(?1) UNION ALL SELECT r.material_id FROM manual_structure_revisions r JOIN chain c ON r.parent_material_id=c.id) SELECT id FROM chain WHERE id NOT IN (SELECT parent_material_id FROM manual_structure_revisions)",[id],|r|r.get(0)).map_err(io)
}
pub(super) fn assert_structure_editable(
    connection: &Connection,
    id: &str,
) -> Result<(), StorageError> {
    let newer: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM manual_structure_revisions WHERE parent_material_id=?1)",
            [id],
            |r| r.get(0),
        )
        .map_err(io)?;
    if newer {
        return Err(StorageError::Conflict(
            "course has a newer manual revision".into(),
        ));
    }
    if super::course_batches::cursor(connection, id)?
        .is_some_and(|c| c.next_index < c.total_batches)
    {
        return Err(StorageError::Conflict(
            "课程仍在追加，完成后可分句或合句；制课会继续。".into(),
        ));
    }
    let busy:bool=connection.query_row("SELECT EXISTS(SELECT 1 FROM processing_jobs p JOIN processing_job_metadata j USING(request_id) WHERE j.material_id=?1 AND p.state NOT IN ('completed','cancelled'))",[id],|r|r.get(0)).map_err(io)?;
    if busy {
        return Err(StorageError::Conflict(
            "课程处理尚未结束，完成后可分句或合句；制课会继续。".into(),
        ));
    }
    Ok(())
}
/// Same permanent command envelope/CAS/revision transaction as text review.
pub(super) fn commit_structure(
    connection: &mut Connection,
    m: &linewise_core::execution::SentenceStructureMutation,
) -> Result<Vec<u8>, StorageError> {
    let tx = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(io)?;
    let envelope: Option<(String, Option<Vec<u8>>)> = tx
        .query_row(
            "SELECT fingerprint,result FROM idempotency_keys WHERE key=?1",
            [&m.request_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(io)?;
    let Some((fingerprint, result)) = envelope else {
        return Err(StorageError::Conflict(
            "missing structure command envelope".into(),
        ));
    };
    if fingerprint != m.fingerprint {
        return Err(StorageError::Conflict(
            "structure UUID input changed".into(),
        ));
    }
    if let Some(result) = result {
        return Ok(result);
    }
    let old = &m.expected.material;
    let new = &m.revised.material;
    if snapshot(&tx, &old.material_id)?.as_ref() != Some(&m.expected) {
        return Err(StorageError::Conflict(
            "sentence structure baseline changed".into(),
        ));
    }
    assert_structure_editable(&tx, &old.material_id)?;
    let media: Option<String> = tx
        .query_row(
            "SELECT json FROM material_media WHERE material_id=?1",
            [&old.material_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)?;
    let media = media
        .map(|json| {
            serde_json::from_str::<linewise_core::execution::MediaAssets>(&json).map_err(corrupt)
        })
        .transpose()?;
    if media.as_ref() != Some(&m.expected_media) {
        return Err(StorageError::Conflict(
            "structure media baseline changed".into(),
        ));
    }
    if new.material_id == old.material_id
        || new.material_id.is_empty()
        || new.raw != old.raw
        || new.linear != old.linear
        || new.source_hash != old.source_hash
        || new.processing_fingerprint != old.processing_fingerprint
        || new.sentences.is_empty()
        || m.revised.analyses.len() != new.sentences.len()
        || m.revised.choices.len() != new.sentences.len()
        || old
            .sentences
            .iter()
            .map(|s| s.raw_text.as_str())
            .collect::<String>()
            != new
                .sentences
                .iter()
                .map(|s| s.raw_text.as_str())
                .collect::<String>()
    {
        return Err(corrupt(
            "manual structure must preserve original source and every source character",
        ));
    }
    let old_ids = old.sentence_ids();
    let new_ids = new.sentence_ids();
    let mut old_seen = std::collections::BTreeSet::new();
    let mut new_seen = std::collections::BTreeSet::new();
    for &(before, after) in &m.unchanged {
        let mut a = old
            .sentences
            .get(before)
            .ok_or_else(|| corrupt("unchanged source index invalid"))?
            .clone();
        let b = new
            .sentences
            .get(after)
            .ok_or_else(|| corrupt("unchanged revision index invalid"))?;
        a.id = b.id;
        let mut analysis = m.expected.analyses[before].clone();
        if let Some(a) = analysis.as_mut() {
            a.sentence_id = new_ids[after].clone();
        }
        let mut choice = m.expected.choices[before].clone();
        choice.sentence_id = new_ids[after].clone();
        if a != *b
            || analysis != m.revised.analyses[after]
            || choice != m.revised.choices[after]
            || !old_seen.insert(before)
            || !new_seen.insert(after)
        {
            return Err(corrupt("unchanged learning baseline differs"));
        }
    }
    tx.execute(
        "INSERT INTO materials(material_id,source_hash,json) VALUES(?1,?2,?3)",
        params![
            new.material_id,
            new.source_hash,
            serde_json::to_string(new).map_err(corrupt)?
        ],
    )
    .map_err(io)?;
    for (i, id) in new_ids.iter().enumerate() {
        if m.revised.choices[i].sentence_id != *id
            || m.revised.analyses[i]
                .as_ref()
                .is_some_and(|a| a.sentence_id != *id)
        {
            return Err(corrupt("structure sentence identity mismatch"));
        }
        tx.execute(
            "INSERT INTO sentences(sentence_id,material_id,json) VALUES(?1,?2,?3)",
            params![
                id,
                new.material_id,
                serde_json::to_string(&new.sentences[i]).map_err(corrupt)?
            ],
        )
        .map_err(io)?;
        if let Some(a) = &m.revised.analyses[i] {
            tx.execute(
                "INSERT INTO sentence_analysis(sentence_id,json) VALUES(?1,?2)",
                params![id, serde_json::to_string(a).map_err(corrupt)?],
            )
            .map_err(io)?;
        }
        tx.execute(
            "INSERT INTO sentence_choices(sentence_id,json) VALUES(?1,?2)",
            params![
                id,
                serde_json::to_string(&m.revised.choices[i]).map_err(corrupt)?
            ],
        )
        .map_err(io)?;
    }
    for &(before, after) in &m.unchanged {
        // Practice UUIDs stay in their original revision. Only the unchanged
        // scoring baseline inherits its current review schedule, never duplicates
        // the old event or daily quota usage.
        tx.execute("INSERT INTO srs_records(sentence_id,stability,difficulty,lapses,reps,last_review_at,due_at,updated_at) SELECT ?2,stability,difficulty,lapses,reps,last_review_at,due_at,updated_at FROM srs_records WHERE sentence_id=?1",params![old_ids[before],new_ids[after]]).map_err(io)?;
    }
    let mut media = m.expected_media.clone();
    media.material_id = new.material_id.clone();
    tx.execute(
        "INSERT INTO material_media(material_id,json) VALUES(?1,?2)",
        params![
            new.material_id,
            serde_json::to_string(&media).map_err(corrupt)?
        ],
    )
    .map_err(io)?;
    tx.execute("INSERT INTO course_metadata(material_id,display_name,explicit_name) SELECT ?2,display_name,explicit_name FROM course_metadata WHERE material_id=?1",params![old.material_id,new.material_id]).map_err(io)?;
    tx.execute("INSERT INTO course_revisions(material_id,parent_material_id,request_id,created_at) VALUES(?1,?2,?3,?4)",params![new.material_id,old.material_id,m.request_id,m.now_ms]).map_err(io)?;
    tx.execute(
        "INSERT INTO manual_structure_revisions(parent_material_id,material_id) VALUES(?1,?2)",
        params![old.material_id, new.material_id],
    )
    .map_err(io)?;
    tx.execute(
        "UPDATE idempotency_keys SET result=?2 WHERE key=?1",
        params![m.request_id, m.result],
    )
    .map_err(io)?;
    tx.commit().map_err(io)?;
    Ok(m.result.clone())
}
