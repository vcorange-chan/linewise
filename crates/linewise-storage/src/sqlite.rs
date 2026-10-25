use linewise_core::{
    cachekey::content_hash,
    execution::{validate_checkpoint, Checkpoint, Material},
    ports::{CheckpointRepo, IdemBegin, IdempotencyStore, MaterialRepo, StorageError, StoreBundle},
    DispatchStep,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};
#[path = "asr_chunks.rs"]
mod asr_chunks;
#[path = "confirmed_timing_course.rs"]
mod confirmed_timing_course;
#[path = "course_batches.rs"]
mod course_batches;
#[path = "course_deletion.rs"]
mod course_deletion;
#[path = "dispatch_audit.rs"]
mod dispatch_audit;
#[path = "display_metadata.rs"]
mod display_metadata;
#[path = "file_commands.rs"]
mod file_commands;
#[path = "job_purge.rs"]
mod job_purge;
#[path = "learning.rs"]
mod learning;
#[path = "manual_playback_bounds.rs"]
mod manual_playback_bounds;
#[path = "native_processes.rs"]
mod native_processes;
#[path = "native_sentence_course.rs"]
mod native_sentence_course;
#[path = "native_stage.rs"]
mod native_stage;
#[path = "prepared_course.rs"]
mod prepared_course;
#[path = "processing_commands.rs"]
mod processing_commands;
#[path = "processing_queue.rs"]
mod processing_queue;
#[path = "review.rs"]
mod review;
#[path = "sentence_timing_confirmations.rs"]
mod sentence_timing_confirmations;
#[path = "stage_progress.rs"]
mod stage_progress;
#[path = "stage_trace.rs"]
mod stage_trace;
#[path = "text_failure_resolution.rs"]
mod text_failure_resolution;

pub struct SqliteStores {
    connection: Mutex<Connection>,
    input_root: PathBuf,
}
fn io(e: rusqlite::Error) -> StorageError {
    match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase) => {
            StorageError::Corrupt("storage.sqlite_corrupt".into())
        }
        _ => StorageError::Io(e.to_string()),
    }
}
fn corrupt(e: impl ToString) -> StorageError {
    StorageError::Corrupt(e.to_string())
}

fn validate_media_assets(
    assets: &linewise_core::execution::MediaAssets,
) -> Result<(), StorageError> {
    if !assets.contract.verify_length_unchanged()
        || !assets.contract.verify_mute_spans()
        || assets.contract.sample_rate_hz == 0
        || assets.rendered_sha256.len() != 64
        || !assets
            .rendered_sha256
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        return Err(corrupt("invalid rendered media proof"));
    }
    if let Some(boundaries) = &assets.acoustic_boundaries {
        boundaries
            .validate(
                assets
                    .contract
                    .source_pcm_samples
                    .saturating_mul(1000)
                    .div_ceil(u64::from(assets.contract.sample_rate_hz)),
            )
            .map_err(corrupt)?;
    }
    if assets
        .acoustic_media_identity
        .as_ref()
        .is_some_and(|identity| assets.acoustic_boundaries.is_none() || !identity.validate())
    {
        return Err(corrupt("invalid acoustic media identity"));
    }
    Ok(())
}

impl SqliteStores {
    pub fn open(path: impl AsRef<Path>) -> Result<StoreBundle, StorageError> {
        Self::from_connection(Connection::open(path).map_err(io)?)
    }
    pub fn memory() -> Result<StoreBundle, StorageError> {
        Self::from_connection(Connection::open_in_memory().map_err(io)?)
    }
    fn from_connection(mut connection: Connection) -> Result<StoreBundle, StorageError> {
        connection
            .busy_timeout(std::time::Duration::from_secs(5))
            .map_err(io)?;
        connection
            .execute_batch(
                "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;",
            )
            .map_err(io)?;
        let version: u32 = connection
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(io)?;
        if version > 27 {
            return Err(corrupt("database version newer than supported"));
        }
        if version == 0 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0001.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 1).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 2 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0002.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 2).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 3 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0003.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 3).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 4 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0004.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 4).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 5 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0005.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 5).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 6 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0006.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 6).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 7 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0007.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 7).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 8 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0008.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 8).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 9 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0009.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 9).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 10 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0010.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 10).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 11 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0011.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 11).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 12 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0012.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 12).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 13 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0013.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 13).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 14 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0014.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 14).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 15 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0015.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 15).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 16 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0016.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 16).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 17 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0017.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 17).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 18 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0018.sql"))
                .map_err(io)?;
            {
                let mut query = tx
                    .prepare("SELECT request_id,command FROM processing_jobs")
                    .map_err(io)?;
                let mut rows = query.query([]).map_err(io)?;
                while let Some(row) = rows.next().map_err(io)? {
                    let id: String = row.get(0).map_err(io)?;
                    let bytes: Vec<u8> = row.get(1).map_err(io)?;
                    let command: linewise_core::processing_queue::NewProcessingJob =
                        serde_json::from_slice(&bytes).map_err(corrupt)?;
                    tx.execute(
                        "UPDATE processing_jobs SET requires_native_runtime=?1 WHERE request_id=?2",
                        rusqlite::params![command.requires_native_runtime(), id],
                    )
                    .map_err(io)?;
                }
            }
            tx.pragma_update(None, "user_version", 18).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 19 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0019.sql"))
                .map_err(io)?;
            // Backfill only a proven completed result's course association, never
            // rewrite command payloads or infer dispatch/retry permissions.
            let completed = {
                let mut statement = tx
                    .prepare(
                        "SELECT request_id,result FROM processing_jobs WHERE state='completed'",
                    )
                    .map_err(io)?;
                let rows = statement
                    .query_map([], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
                    })
                    .map_err(io)?;
                rows.collect::<Result<Vec<_>, _>>().map_err(io)?
            };
            for (key, bytes) in completed {
                if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                    if let Some(id) = value.get("material_id").and_then(|v| v.as_str()) {
                        display_metadata::link(&tx, &key, id)?;
                    }
                }
            }
            tx.pragma_update(None, "user_version", 19).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 20 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0020.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 20).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 21 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0021.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 21).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 22 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0022.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 22).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 23 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0023.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 23).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 24 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0024.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 24).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 25 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0025.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 25).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 26 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0026.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 26).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        if version < 27 {
            let tx = connection.transaction().map_err(io)?;
            tx.execute_batch(include_str!("../migrations/0027.sql"))
                .map_err(io)?;
            tx.pragma_update(None, "user_version", 27).map_err(io)?;
            tx.commit().map_err(io)?;
        }
        let input_root = if let Some(path) = connection
            .path()
            .filter(|p| !p.is_empty() && *p != ":memory:")
        {
            let mut path = PathBuf::from(path);
            if !path.is_absolute() {
                path = std::env::current_dir()
                    .map_err(|e| corrupt(e.to_string()))?
                    .join(path);
            }
            let mut name = path
                .file_name()
                .ok_or_else(|| corrupt("database filename required"))?
                .to_os_string();
            name.push(".inputs");
            path.set_file_name(name);
            path
        } else {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(corrupt)?
                .as_nanos();
            std::env::temp_dir().join(format!(
                "linewise-inputs-{}-{now}-{}",
                std::process::id(),
                SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ))
        };
        let store = Arc::new(Self {
            connection: Mutex::new(connection),
            input_root,
        });
        Ok(StoreBundle {
            checkpoints: store.clone(),
            materials: store.clone(),
            idempotency: store.clone(),
            learning: store.clone(),
            queue: store.clone(),
            native_stages: store.clone(),
            asr_chunks: store,
        })
    }
    fn lock(&self) -> Result<MutexGuard<'_, Connection>, StorageError> {
        self.connection
            .lock()
            .map_err(|_| corrupt("storage lock poisoned"))
    }
}

fn raw(connection: &Connection, id: &str) -> Result<Option<Vec<u8>>, StorageError> {
    let record: Option<(String, Vec<u8>)> = connection
        .query_row(
            "SELECT hash,bytes FROM raw_responses WHERE task_id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(io)?;
    match record {
        Some((hash, bytes)) if content_hash(&bytes) == hash => Ok(Some(bytes)),
        Some(_) => Err(corrupt("raw response checksum mismatch")),
        None => Ok(None),
    }
}
fn trace(connection: &Connection, id: &str) -> Result<Vec<Checkpoint>, StorageError> {
    let mut statement = connection
        .prepare("SELECT ordinal,json FROM checkpoints WHERE task_id=?1 ORDER BY ordinal")
        .map_err(io)?;
    let rows = statement
        .query_map([id], |r| {
            Ok((r.get::<_, usize>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(io)?;
    let bytes = raw(connection, id)?;
    let mut checkpoints = vec![];
    for row in rows {
        let (ordinal, json) = row.map_err(io)?;
        let cp: Checkpoint = serde_json::from_str(&json).map_err(corrupt)?;
        if cp.task_id != id || ordinal != checkpoints.len() || ordinal != cp.step.rank() as usize {
            return Err(corrupt("checkpoint identity or ordinal mismatch"));
        }
        let evidence = if cp.step.rank() >= 2 {
            bytes.as_deref()
        } else {
            None
        };
        validate_checkpoint(checkpoints.last(), &cp, evidence).map_err(corrupt)?;
        checkpoints.push(cp);
    }
    if bytes.is_some() && checkpoints.last().is_none_or(|c| c.step.rank() < 2) {
        return Err(corrupt("orphan response"));
    }
    Ok(checkpoints)
}
fn append(
    tx: &Transaction<'_>,
    cp: &Checkpoint,
    response: Option<&[u8]>,
) -> Result<(), StorageError> {
    let previous = trace(tx, &cp.task_id)?;
    let stored = raw(tx, &cp.task_id)?;
    validate_checkpoint(previous.last(), cp, response.or(stored.as_deref()))
        .map_err(|e| StorageError::Conflict(e.into()))?;
    if previous.is_empty() {
        tx.execute(
            "INSERT INTO tasks(task_id,request_hash) VALUES(?1,?2)",
            params![cp.task_id, cp.request_hash],
        )
        .map_err(io)?;
        tx.execute(
            "INSERT INTO task_dispatch(task_id,request_hash) VALUES(?1,?2)",
            params![cp.task_id, cp.request_hash],
        )
        .map_err(io)?;
    }
    if let Some(bytes) = response {
        if cp.step != DispatchStep::ResponsePersisted {
            return Err(corrupt("raw response at wrong step"));
        }
        tx.execute(
            "INSERT INTO raw_responses(task_id,hash,bytes) VALUES(?1,?2,?3)",
            params![cp.task_id, content_hash(bytes), bytes],
        )
        .map_err(io)?;
    }
    let json = serde_json::to_string(cp).map_err(corrupt)?;
    tx.execute(
        "INSERT INTO checkpoints(task_id,ordinal,json) VALUES(?1,?2,?3)",
        params![cp.task_id, cp.step.rank(), json],
    )
    .map_err(io)?;
    Ok(())
}
impl CheckpointRepo for SqliteStores {
    fn dispatch_audit(
        &self,
        id: &str,
    ) -> Result<Vec<linewise_core::dispatch_audit::DispatchAuditEntry>, StorageError> {
        dispatch_audit::read(&*self.lock()?, id)
    }
    fn append_dispatch_audit(
        &self,
        entry: &linewise_core::dispatch_audit::DispatchAuditEntry,
    ) -> Result<(), StorageError> {
        dispatch_audit::append(&mut *self.lock()?, entry)
    }
    fn latest(&self, id: &str) -> Result<Option<Checkpoint>, StorageError> {
        Ok(trace(&*self.lock()?, id)?.pop())
    }
    fn trace(&self, id: &str) -> Result<Vec<Checkpoint>, StorageError> {
        trace(&*self.lock()?, id)
    }
    fn raw_response(&self, id: &str) -> Result<Option<Vec<u8>>, StorageError> {
        raw(&*self.lock()?, id)
    }
    fn save(&self, cp: &Checkpoint) -> Result<(), StorageError> {
        let mut connection = self.lock()?;
        let tx = connection.transaction().map_err(io)?;
        append(&tx, cp, None)?;
        tx.commit().map_err(io)
    }
    fn save_response(&self, cp: &Checkpoint, bytes: &[u8]) -> Result<(), StorageError> {
        let mut connection = self.lock()?;
        let tx = connection.transaction().map_err(io)?;
        append(&tx, cp, Some(bytes))?;
        tx.commit().map_err(io)
    }
}
impl MaterialRepo for SqliteStores {
    fn commit_sentence_playback_bounds(
        &self,
        mutation: &linewise_core::ports::SentencePlaybackBoundsMutation,
    ) -> Result<Vec<u8>, StorageError> {
        manual_playback_bounds::commit(&mut *self.lock()?, mutation)
    }
    fn publish_prepared_course(
        &self,
        mutation: &linewise_core::execution::PreparedCourseMutation,
    ) -> Result<(), StorageError> {
        prepared_course::publish(self, mutation)
    }
    fn publish_course_batch_analyses(
        &self,
        m: &linewise_core::course_batch_publication::CourseBatchAnalysisMutation,
    ) -> Result<linewise_core::course_batch_publication::CourseBatchAnalysisOutcome, StorageError>
    {
        course_batches::publish_analyses(self, m)
    }
    fn append_course_batch(
        &self,
        m: &linewise_core::course_batch_publication::CourseBatchAppendMutation,
    ) -> Result<linewise_core::course_batch_publication::CourseBatchAppendOutcome, StorageError>
    {
        course_batches::append(self, m)
    }
    fn course_batch_cursor(
        &self,
        id: &str,
    ) -> Result<Option<linewise_core::course_batch_publication::CourseBatchCursor>, StorageError>
    {
        course_batches::cursor(&*self.lock()?, id)
    }
    fn course_provenance(
        &self,
        id: &str,
    ) -> Result<Option<linewise_core::execution::NativeSentenceCourseProvenance>, StorageError>
    {
        native_sentence_course::provenance(&*self.lock()?, id)
    }
    fn commit_native_sentence_course(
        &self,
        mutation: &linewise_core::ports::NativeSentenceCourseMutation,
    ) -> Result<Vec<u8>, StorageError> {
        native_sentence_course::commit(&mut *self.lock()?, mutation)
    }
    fn course_removal(
        &self,
        request: &linewise_core::course_deletion::RemoveMyCourseRequest,
    ) -> Result<Option<linewise_core::course_deletion::CourseRemovalOutcome>, StorageError> {
        let connection = self.lock()?;
        course_deletion::replay(&connection, request)
    }
    fn remove_my_course(
        &self,
        mutation: &linewise_core::course_deletion::CourseRemovalMutation,
    ) -> Result<linewise_core::course_deletion::CourseRemovalOutcome, StorageError> {
        course_deletion::remove(self, mutation)
    }
    fn display_name(&self, id: &str) -> Result<Option<String>, StorageError> {
        display_metadata::course_name(&*self.lock()?, id)
    }
    fn rename_course(&self, id: &str, display_name: &str) -> Result<String, StorageError> {
        let name = linewise_core::processing_queue::normalize_display_name(display_name)
            .map_err(corrupt)?;
        let mut connection = self.lock()?;
        let tx = connection.transaction().map_err(io)?;
        display_metadata::rename_course(&tx, id, &name)?;
        tx.commit().map_err(io)?;
        Ok(name)
    }
    fn review_snapshot(
        &self,
        id: &str,
    ) -> Result<Option<linewise_core::execution::MaterialReviewSnapshot>, StorageError> {
        let mut connection = self.lock()?;
        let tx = connection.transaction().map_err(io)?;
        review::snapshot(&tx, id)
    }
    fn current_structure_revision(&self, material_id: &str) -> Result<String, StorageError> {
        review::current_structure_revision(&*self.lock()?, material_id)
    }
    fn assert_structure_editable(&self, material_id: &str) -> Result<(), StorageError> {
        review::assert_structure_editable(&*self.lock()?, material_id)
    }
    fn commit_sentence_structure(
        &self,
        mutation: &linewise_core::execution::SentenceStructureMutation,
    ) -> Result<Vec<u8>, StorageError> {
        review::commit_structure(&mut *self.lock()?, mutation)
    }
    fn commit_sentence_review(
        &self,
        mutation: &linewise_core::execution::SentenceReviewMutation,
    ) -> Result<Vec<u8>, StorageError> {
        review::commit_review(&mut *self.lock()?, mutation)
    }
    fn commit_sentence_timing_confirmation(
        &self,
        mutation: &linewise_core::sentence_timing_confirmation::TimingConfirmationMutation,
    ) -> Result<Vec<u8>, StorageError> {
        sentence_timing_confirmations::commit(&mut *self.lock()?, mutation)
    }
    fn sentence_timing_confirmations(
        &self,
        source_request_id: &str,
    ) -> Result<
        Vec<linewise_core::sentence_timing_confirmation::SentenceTimingConfirmation>,
        StorageError,
    > {
        sentence_timing_confirmations::history(&*self.lock()?, source_request_id)
    }
    fn commit_confirmed_timing_course(
        &self,
        mutation: &linewise_core::ports::TimingCoursePublicationMutation,
    ) -> Result<Vec<u8>, StorageError> {
        confirmed_timing_course::commit(&mut *self.lock()?, mutation)
    }
    fn get_confirmed_timing_course(
        &self,
        request: &linewise_core::sentence_timing_course::CreateSentenceTimingCourseRequest,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        confirmed_timing_course::get(&*self.lock()?, request)
    }
    fn put_reading(
        &self,
        draft: &linewise_core::execution::ReadingDraft,
    ) -> Result<String, StorageError> {
        review::put_reading(&mut *self.lock()?, draft)
    }
    fn get_reading(
        &self,
        id: &str,
    ) -> Result<Option<linewise_core::execution::ReadingDraft>, StorageError> {
        review::reading(&*self.lock()?, id)
    }
    fn list_reading(&self) -> Result<Vec<linewise_core::execution::ReadingDraft>, StorageError> {
        review::list_reading(&*self.lock()?)
    }
    fn sentence_choice(
        &self,
        id: &str,
    ) -> Result<Option<linewise_core::execution::SentenceChoice>, StorageError> {
        review::choice(&*self.lock()?, id)
    }
    fn save_sentence_choice(
        &self,
        choice: &linewise_core::execution::SentenceChoice,
    ) -> Result<(), StorageError> {
        review::save_choice(&mut *self.lock()?, choice)
    }
    fn translation(
        &self,
        key: &linewise_core::cache::TranslationCacheKey,
    ) -> Result<Option<String>, StorageError> {
        review::translation(&*self.lock()?, key)
    }
    fn save_translation(
        &self,
        key: &linewise_core::cache::TranslationCacheKey,
        text: &str,
    ) -> Result<String, StorageError> {
        review::save_translation(&mut *self.lock()?, key, text)
    }
    fn media_assets(
        &self,
        id: &str,
    ) -> Result<Option<linewise_core::execution::MediaAssets>, StorageError> {
        let connection = self.lock()?;
        let json: Option<String> = connection
            .query_row(
                "SELECT json FROM material_media WHERE material_id=?1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        json.map(|s| serde_json::from_str(&s).map_err(corrupt))
            .transpose()
    }
    fn save_media_assets(
        &self,
        assets: &linewise_core::execution::MediaAssets,
    ) -> Result<(), StorageError> {
        validate_media_assets(assets)?;
        self.lock()?.execute("INSERT INTO material_media(material_id,json) VALUES(?1,?2) ON CONFLICT(material_id) DO UPDATE SET json=excluded.json",params![assets.material_id,serde_json::to_string(assets).map_err(corrupt)?]).map_err(io)?;
        Ok(())
    }
    fn commit_original_media_fallback(
        &self,
        expected: &linewise_core::execution::MaterialReviewSnapshot,
        expected_media: &linewise_core::execution::MediaAssets,
        analyses: &[linewise_core::execution::SentenceAnalysis],
        original_media: &linewise_core::execution::MediaAssets,
    ) -> Result<(), StorageError> {
        review::commit_original_media_fallback(
            &mut *self.lock()?,
            expected,
            expected_media,
            analyses,
            original_media,
        )
    }
    fn analysis(
        &self,
        id: &str,
    ) -> Result<Option<linewise_core::execution::SentenceAnalysis>, StorageError> {
        let connection = self.lock()?;
        let json: Option<String> = connection
            .query_row(
                "SELECT json FROM sentence_analysis WHERE sentence_id=?1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        json.map(|s| serde_json::from_str(&s).map_err(corrupt))
            .transpose()
    }
    fn save_analysis(
        &self,
        analysis: &linewise_core::execution::SentenceAnalysis,
    ) -> Result<(), StorageError> {
        let mut connection = self.lock()?;
        let tx = connection.transaction().map_err(io)?;
        let old: Option<String> = tx
            .query_row(
                "SELECT json FROM sentence_analysis WHERE sentence_id=?1",
                [&analysis.sentence_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        let history: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM practice_events WHERE sentence_id=?1)",
                [&analysis.sentence_id],
                |r| r.get(0),
            )
            .map_err(io)?;
        if history {
            let old: Option<linewise_core::execution::SentenceAnalysis> = old
                .map(|s| serde_json::from_str(&s).map_err(corrupt))
                .transpose()?;
            if old.as_ref().and_then(|s| s.script.as_ref()) != analysis.script.as_ref() {
                return Err(StorageError::Conflict(
                    "cannot change scoring baseline after practice".into(),
                ));
            }
        }
        tx.execute("INSERT INTO sentence_analysis(sentence_id,json) VALUES(?1,?2) ON CONFLICT(sentence_id) DO UPDATE SET json=excluded.json",params![analysis.sentence_id,serde_json::to_string(analysis).map_err(corrupt)?]).map_err(io)?;
        tx.commit().map_err(io)
    }
    fn list(&self) -> Result<Vec<Material>, StorageError> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare("SELECT json FROM materials WHERE material_id NOT IN (SELECT parent_material_id FROM manual_structure_revisions) ORDER BY material_id")
            .map_err(io)?;
        let rows = statement
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(io)?;
        rows.map(|row| serde_json::from_str(&row.map_err(io)?).map_err(corrupt))
            .collect()
    }
    fn put(&self, material: &Material) -> Result<String, StorageError> {
        let mut connection = self.lock()?;
        let tx = connection.transaction().map_err(io)?;
        let history: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM practice_events WHERE material_id=?1) OR EXISTS(SELECT 1 FROM srs_records JOIN sentences USING(sentence_id) WHERE material_id=?1)",
            [&material.material_id], |r| r.get(0)).map_err(io)?;
        let json = serde_json::to_string(material).map_err(corrupt)?;
        if history {
            let old: Option<String> = tx
                .query_row(
                    "SELECT json FROM materials WHERE material_id=?1",
                    [&material.material_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(io)?;
            if old.as_deref() != Some(&json) {
                return Err(StorageError::Conflict(
                    "cannot replace learned sentences".into(),
                ));
            }
            return Ok(material.material_id.clone());
        }
        tx.execute("INSERT INTO materials(material_id,source_hash,json) VALUES(?1,?2,?3) ON CONFLICT(material_id) DO UPDATE SET json=excluded.json",
            params![material.material_id,material.source_hash,json]).map_err(io)?;
        tx.execute(
            "DELETE FROM sentences WHERE material_id=?1",
            [&material.material_id],
        )
        .map_err(io)?;
        for (sentence, id) in material.sentences.iter().zip(material.sentence_ids()) {
            tx.execute(
                "INSERT INTO sentences(sentence_id,material_id,json) VALUES(?1,?2,?3)",
                params![
                    id,
                    material.material_id,
                    serde_json::to_string(sentence).map_err(corrupt)?
                ],
            )
            .map_err(io)?;
        }
        tx.commit().map_err(io)?;
        Ok(material.material_id.clone())
    }
    fn get(&self, id: &str) -> Result<Option<Material>, StorageError> {
        let connection = self.lock()?;
        let json: Option<String> = connection
            .query_row(
                "SELECT json FROM materials WHERE material_id=?1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(io)?;
        json.map(|s| serde_json::from_str(&s).map_err(corrupt))
            .transpose()
    }
}
impl IdempotencyStore for SqliteStores {
    fn begin_processing(
        &self,
        key: &str,
        fingerprint: &str,
        service_identity: &str,
        file_envelope: Option<&str>,
        now: i64,
    ) -> Result<IdemBegin, StorageError> {
        self.begin_command(key, fingerprint, now, file_envelope, Some(service_identity))
    }
    fn begin_file_command(
        &self,
        key: &str,
        envelope: &str,
        now: i64,
    ) -> Result<linewise_core::file_command::FileCommandReceipt, StorageError> {
        self.accept_file_command(key, envelope, now)
    }
    fn save_file_inputs(
        &self,
        key: &str,
        envelope: &str,
        expected: Option<&linewise_core::file_command::FileInputManifest>,
        next: &linewise_core::file_command::FileInputManifest,
    ) -> Result<(), StorageError> {
        self.persist_file_inputs(key, envelope, expected, next)
    }
    fn begin_file_business(
        &self,
        key: &str,
        envelope: &str,
        fingerprint: &str,
        now: i64,
    ) -> Result<IdemBegin, StorageError> {
        self.begin_command(key, fingerprint, now, Some(envelope), None)
    }
    fn begin(&self, key: &str, fingerprint: &str, now: i64) -> Result<IdemBegin, StorageError> {
        self.begin_command(key, fingerprint, now, None, None)
    }
    fn finish(&self, key: &str, fingerprint: &str, result: &[u8]) -> Result<(), StorageError> {
        self.finish_command(key, fingerprint, result)
    }
}
