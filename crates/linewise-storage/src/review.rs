use super::*;
use linewise_core::{cache::TranslationCacheKey, execution::SentenceChoice};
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
        .prepare("SELECT json FROM reading_drafts ORDER BY material_id")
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
