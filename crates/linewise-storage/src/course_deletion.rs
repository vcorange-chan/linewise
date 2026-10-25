//! Atomic local-course removal. Durable deletion receipts are independent from
//! content identities, so replay never deletes a subsequent explicit reimport.
use super::*;
use linewise_core::{
    course_deletion::{
        CourseRemovalEffect, CourseRemovalMutation, CourseRemovalOutcome, CourseRemovalReceipt,
        RemoveMyCourseRequest, REMOVAL_RECIPE,
    },
    execution::MediaAssets,
    processing_queue::JobCleanupFile,
};
use std::collections::{BTreeMap, BTreeSet};

type ReceiptRow = (String, Option<String>, Option<Vec<u8>>);
fn conflict(message: &str) -> StorageError {
    StorageError::Conflict(message.into())
}
fn targets(bytes: &[u8], id: &str) -> bool {
    serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()
        .and_then(|v| {
            v.get("material_id")
                .and_then(|v| v.as_str())
                .map(|v| v == id)
        })
        .unwrap_or(false)
}
fn uuid(key: &str) -> Result<(), StorageError> {
    if linewise_core::execution::valid_request_id(key) {
        Ok(())
    } else {
        Err(corrupt("course command UUID v7 required"))
    }
}
pub(super) fn replay(
    connection: &Connection,
    request: &RemoveMyCourseRequest,
) -> Result<Option<CourseRemovalOutcome>, StorageError> {
    request.validate().map_err(corrupt)?;
    let row: Option<ReceiptRow> = connection
        .query_row(
            "SELECT fingerprint,context_hash,result FROM processing_commands WHERE request_id=?1",
            [&request.request_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(io)?;
    let Some((fingerprint, context, result)) = row else {
        return Ok(None);
    };
    if fingerprint != request.fingerprint().map_err(corrupt)?
        || context.as_deref() != Some(content_hash(REMOVAL_RECIPE.as_bytes()).as_str())
    {
        return Err(conflict(
            "UUID belongs to another course removal or command",
        ));
    }
    let bytes = result.ok_or_else(|| corrupt("course removal receipt is incomplete"))?;
    let receipt: CourseRemovalReceipt = serde_json::from_slice(&bytes).map_err(corrupt)?;
    receipt.request.validate().map_err(corrupt)?;
    let sorted: Vec<_> = receipt
        .retired_request_ids
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if receipt.request != *request
        || receipt.effect != CourseRemovalEffect::DeletedLocal
        || sorted != receipt.retired_request_ids
        || receipt
            .retired_request_ids
            .iter()
            .any(|id| !linewise_core::execution::valid_request_id(id) || *id == request.request_id)
        || serde_json::to_vec(&receipt).map_err(corrupt)? != bytes
        || !super::job_purge::is_deleted(connection, &request.request_id)?
    {
        return Err(corrupt("course removal receipt identity mismatch"));
    }
    let mut cleanup = super::job_purge::plan(connection, &request.request_id)?;
    cleanup.retained_shared_evidence |= receipt.retained_shared_evidence;
    Ok(Some(CourseRemovalOutcome {
        receipt,
        cleanup,
        replayed: true,
    }))
}
fn associated_jobs(
    connection: &Connection,
    mutation: &CourseRemovalMutation,
) -> Result<BTreeMap<String, u64>, StorageError> {
    type Row = (String, String, u64, Option<Vec<u8>>, Option<String>);
    let expected: BTreeMap<_, _> = mutation
        .related_jobs
        .iter()
        .map(|job| (job.request_id.clone(), job.revision))
        .collect();
    if expected.len() != mutation.related_jobs.len() {
        return Err(corrupt("duplicate related course job"));
    }
    for id in expected.keys() {
        uuid(id)?;
        if *id == mutation.request.request_id {
            return Err(conflict("course removal UUID is a related job"));
        }
    }
    let mut query=connection.prepare("SELECT p.request_id,p.state,p.revision,p.result,m.material_id FROM processing_jobs p LEFT JOIN processing_job_metadata m ON m.request_id=p.request_id").map_err(io)?;
    let rows = query
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, u64>(2)?,
                r.get::<_, Option<Vec<u8>>>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })
        .map_err(io)?;
    let mut related = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for row in rows {
        let row: Row = row.map_err(io)?;
        let (id, state, revision, result, material) = row;
        let explicit = expected.get(&id);
        let linked = material.as_deref() == Some(&mutation.request.material_id)
            || result
                .as_deref()
                .is_some_and(|bytes| targets(bytes, &mutation.request.material_id));
        if explicit.is_none() && !linked {
            continue;
        }
        if explicit.is_some()
            && material
                .as_deref()
                .is_some_and(|id| id != mutation.request.material_id)
        {
            return Err(conflict("related job belongs to another course"));
        }
        if explicit.is_some()
            && result
                .as_deref()
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
                .and_then(|value| {
                    value
                        .get("material_id")
                        .and_then(|id| id.as_str())
                        .map(str::to_owned)
                })
                .is_some_and(|id| id != mutation.request.material_id)
        {
            return Err(conflict("related job result belongs to another course"));
        }
        if explicit.is_some_and(|expected| *expected != revision) {
            return Err(conflict("course related job revision changed"));
        }
        if !matches!(state.as_str(), "completed" | "cancelled") {
            return Err(conflict("course_busy"));
        }
        seen.insert(id.clone());
        related.insert(id, revision);
    }
    for id in expected.keys() {
        if !seen.contains(id) && !super::job_purge::is_deleted(connection, id)? {
            return Err(conflict("course related job disappeared"));
        }
    }
    Ok(related)
}
fn matching_receipts(
    connection: &Connection,
    table: &str,
    column: &str,
    id: &str,
    out: &mut BTreeSet<String>,
) -> Result<(), StorageError> {
    let mut query = connection
        .prepare(&format!(
            "SELECT {column},result FROM {table} WHERE result IS NOT NULL"
        ))
        .map_err(io)?;
    let rows = query
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
        })
        .map_err(io)?;
    for row in rows {
        let (key, bytes) = row.map_err(io)?;
        if targets(&bytes, id) {
            uuid(&key)?;
            out.insert(key);
        }
    }
    Ok(())
}
fn retire(connection: &Connection, key: &str) -> Result<(), StorageError> {
    uuid(key)?;
    // Reusing the registry never stores an answer, filename or error body.
    if !super::job_purge::is_deleted(connection, key)? {
        connection.execute("INSERT INTO processing_request_identities(request_id,deleted) VALUES(?1,1) ON CONFLICT(request_id) DO UPDATE SET deleted=1",[key]).map_err(io)?;
    }
    for table in [
        "native_alignment_models",
        "file_commands",
        "processing_commands",
        "idempotency_keys",
    ] {
        let column = if table == "idempotency_keys" {
            "key"
        } else {
            "request_id"
        };
        connection
            .execute(&format!("DELETE FROM {table} WHERE {column}=?1"), [key])
            .map_err(io)?;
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
    json.map(|json| {
        let media: MediaAssets = serde_json::from_str(&json).map_err(corrupt)?;
        validate_media_assets(&media)?;
        if media.material_id != id {
            return Err(corrupt("course media identity mismatch"));
        }
        Ok(media)
    })
    .transpose()
}
fn insert_cleanup(
    connection: &Connection,
    key: &str,
    files: &BTreeMap<String, String>,
) -> Result<(), StorageError> {
    for (path, root) in files {
        connection.execute("INSERT OR IGNORE INTO job_purge_cleanup(request_id,path,owned_root) VALUES(?1,?2,?3)",params![key,path,root]).map_err(io)?;
    }
    Ok(())
}
fn owned_input_media(path: &str, root: &Path) -> bool {
    use std::path::Component;
    let file = Path::new(path);
    // This root belongs to the opened SQLite store, not a caller-supplied
    // parent directory. Only exact target-media files are considered; the
    // existing cleanup tail still verifies aliases and live shared references.
    root.is_absolute()
        && file.is_absolute()
        && file != root
        && !path.chars().any(char::is_control)
        && !file
            .components()
            .any(|part| matches!(part, Component::CurDir | Component::ParentDir))
        && file.starts_with(root)
}
pub(super) fn remove(
    stores: &SqliteStores,
    mutation: &CourseRemovalMutation,
) -> Result<CourseRemovalOutcome, StorageError> {
    let request = &mutation.request;
    request.validate().map_err(corrupt)?;
    let mut connection = stores.lock()?;
    let tx = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(io)?;
    if let Some(replayed) = replay(&tx, request)? {
        return Ok(replayed);
    }
    super::job_purge::assert_not_deleted(&tx, &request.request_id)?;
    let foreign:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM processing_request_identities WHERE request_id=?1) OR EXISTS(SELECT 1 FROM file_commands WHERE request_id=?1) OR EXISTS(SELECT 1 FROM idempotency_keys WHERE key=?1) OR EXISTS(SELECT 1 FROM sentence_timing_confirmations WHERE command_request_id=?1)",[&request.request_id],|r|r.get(0)).map_err(io)?;
    if foreign {
        return Err(conflict("course removal UUID belongs to another command"));
    }
    let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM materials WHERE material_id=?1) OR EXISTS(SELECT 1 FROM reading_drafts WHERE material_id=?1)",[&request.material_id],|r|r.get(0)).map_err(io)?;
    if !exists {
        return Err(conflict("course_not_found"));
    }
    let superseded: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM manual_structure_revisions WHERE parent_material_id=?1)",
            [&request.material_id],
            |r| r.get(0),
        )
        .map_err(io)?;
    if superseded {
        return Err(conflict("请从当前课程删除，历史修订会一同移除。"));
    }
    let mut course_ids = vec![request.material_id.clone()];
    let mut seen = BTreeSet::from([request.material_id.clone()]);
    loop {
        let parent: Option<String> = tx
            .query_row(
                "SELECT parent_material_id FROM manual_structure_revisions WHERE material_id=?1",
                [course_ids.last().unwrap()],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        let Some(parent) = parent else { break };
        if !seen.insert(parent.clone()) {
            return Err(corrupt("manual revision ancestry cycle"));
        }
        course_ids.push(parent);
    }
    let mut jobs = associated_jobs(&tx, mutation)?;
    let mut media_paths = BTreeSet::new();
    for id in &course_ids {
        if id != &request.material_id {
            let mut ancestor = mutation.clone();
            ancestor.request.material_id = id.clone();
            ancestor.related_jobs.clear();
            jobs.extend(associated_jobs(&tx, &ancestor)?);
        }
        if let Some(asset) = media(&tx, id)? {
            media_paths.extend(
                [
                    Some(asset.raw_audio_path),
                    Some(asset.clean_audio_path),
                    asset.source_media_path,
                ]
                .into_iter()
                .flatten(),
            );
        }
    }
    let mut retired = BTreeSet::new();
    for course_id in &course_ids {
        for (table, column) in [
            ("processing_commands", "request_id"),
            ("file_commands", "request_id"),
            ("idempotency_keys", "key"),
        ] {
            matching_receipts(&tx, table, column, course_id, &mut retired)?;
        }
        {
            let mut query = tx
                .prepare("SELECT event_id FROM practice_events WHERE material_id=?1")
                .map_err(io)?;
            for id in query
                .query_map([course_id], |r| r.get::<_, String>(0))
                .map_err(io)?
            {
                let id = id.map_err(io)?;
                uuid(&id)?;
                retired.insert(id);
            }
        }
    }
    // Register cleanup ownership before transferring retired task manifests.
    tx.execute(
        "INSERT INTO processing_request_identities(request_id) VALUES(?1)",
        [&request.request_id],
    )
    .map_err(io)?;
    let mut candidates = BTreeMap::new();
    let mut retained_shared = false;
    for (id, revision) in jobs {
        let job = super::job_purge::purge_in_transaction(stores, &tx, &id, revision)?;
        retained_shared |= job.retained_shared_evidence;
        for file in job.cleanup_files {
            candidates.insert(file.path, file.owned_root);
        }
        tx.execute("DELETE FROM job_purge_cleanup WHERE request_id=?1", [&id])
            .map_err(io)?;
        retired.insert(id);
    }
    // Subtitle/ASR completion renders media beneath the sealed input's media
    // directory, independently of its configured decoder/native job_root.
    for path in &media_paths {
        if owned_input_media(path, &stores.input_root) {
            candidates
                .entry(path.clone())
                .or_insert_with(|| stores.input_root.to_string_lossy().into_owned());
        }
    }
    for JobCleanupFile { path, owned_root } in &mutation.owned_files {
        if !media_paths.contains(path) && !candidates.contains_key(path) {
            return Err(corrupt("cleanup path does not belong to removed course"));
        }
        if !Path::new(path).is_absolute()
            || !Path::new(owned_root).is_absolute()
            || Path::new(path) == Path::new(owned_root)
            || !Path::new(path).starts_with(owned_root)
        {
            return Err(corrupt("invalid course cleanup ownership"));
        }
        candidates
            .entry(path.clone())
            .or_insert_with(|| owned_root.clone());
    }
    let retained_unowned_files = media_paths
        .iter()
        .filter(|path| !candidates.contains_key(*path))
        .count() as u64;
    // Shared provider/translation caches have no reliable exclusive course owner.
    // Original reports/decisions may underpin independent derived courses.
    retained_shared|=tx.query_row("SELECT EXISTS(SELECT 1 FROM tasks) OR EXISTS(SELECT 1 FROM translation_cache_local) OR EXISTS(SELECT 1 FROM sentence_timing_confirmations) OR EXISTS(SELECT 1 FROM course_revisions WHERE parent_material_id=?1)",[&request.material_id],|r|r.get::<_,bool>(0)).map_err(io)?;
    if retired.contains(&request.request_id) {
        return Err(conflict("course removal cannot retire its own receipt"));
    }
    for id in &retired {
        retire(&tx, id)?;
    }
    // All manual ancestors are removed in the same transaction. The media
    // cleanup tail still checks surviving independent course references.
    for course_id in &course_ids {
        tx.execute(
            "DELETE FROM manual_structure_revisions WHERE material_id=?1 OR parent_material_id=?1",
            [course_id],
        )
        .map_err(io)?;
        tx.execute("DELETE FROM learning_results WHERE event_id IN (SELECT event_id FROM practice_events WHERE material_id=?1)",[course_id]).map_err(io)?;
        tx.execute(
            "DELETE FROM practice_events WHERE material_id=?1",
            [course_id],
        )
        .map_err(io)?;
        for table in [
            "study_daily_usage",
            "wrong_words",
            "srs_records",
            "sentence_analysis",
            "sentence_choices",
        ] {
            tx.execute(&format!("DELETE FROM {table} WHERE sentence_id IN (SELECT sentence_id FROM sentences WHERE material_id=?1)"),[course_id]).map_err(io)?;
        }
        for table in [
            "playback_bookmarks",
            "material_media",
            "course_metadata",
            "reading_drafts",
        ] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE material_id=?1"),
                [course_id],
            )
            .map_err(io)?;
        }
        tx.execute(
            "DELETE FROM course_revisions WHERE material_id=?1 OR parent_material_id=?1",
            [course_id],
        )
        .map_err(io)?;
        tx.execute("DELETE FROM sentences WHERE material_id=?1", [course_id])
            .map_err(io)?;
        tx.execute("DELETE FROM materials WHERE material_id=?1", [course_id])
            .map_err(io)?;
    }
    insert_cleanup(&tx, &request.request_id, &candidates)?;
    let receipt = CourseRemovalReceipt {
        request: request.clone(),
        effect: CourseRemovalEffect::DeletedLocal,
        retained_shared_evidence: retained_shared,
        retained_unowned_files,
        retired_request_ids: retired.into_iter().collect(),
    };
    let result = serde_json::to_vec(&receipt).map_err(corrupt)?;
    tx.execute("INSERT INTO processing_commands(request_id,fingerprint,context_hash,result) VALUES(?1,?2,?3,?4)",params![request.request_id,request.fingerprint().map_err(corrupt)?,content_hash(REMOVAL_RECIPE.as_bytes()),result]).map_err(io)?;
    let changed = tx
        .execute(
            "UPDATE processing_request_identities SET deleted=1 WHERE request_id=?1 AND deleted=0",
            [&request.request_id],
        )
        .map_err(io)?;
    if changed != 1 {
        return Err(corrupt("course removal identity missing"));
    }
    let mut cleanup = super::job_purge::plan(&tx, &request.request_id)?;
    cleanup.retained_shared_evidence |= retained_shared;
    tx.commit().map_err(io)?;
    Ok(CourseRemovalOutcome {
        receipt,
        cleanup,
        replayed: false,
    })
}
