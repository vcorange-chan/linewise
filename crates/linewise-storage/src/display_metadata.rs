//! Mutable display metadata is deliberately outside command/business records.
use super::*;
use linewise_core::processing_queue::JobDisplay;

pub(super) fn course_name(
    connection: &Connection,
    id: &str,
) -> Result<Option<String>, StorageError> {
    // Reading-only and timed courses share this namespace. No FK to just materials.
    connection.execute("INSERT OR IGNORE INTO course_metadata(material_id,display_name) SELECT ?1,'课程'||(SELECT COALESCE(MAX(rowid),0)+1 FROM course_metadata) WHERE EXISTS(SELECT 1 FROM materials WHERE material_id=?1) OR EXISTS(SELECT 1 FROM reading_drafts WHERE material_id=?1)", [id]).map_err(io)?;
    connection
        .query_row(
            "SELECT display_name FROM course_metadata WHERE material_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(io)
}
pub(super) fn rename_course(
    connection: &Connection,
    id: &str,
    name: &str,
) -> Result<(), StorageError> {
    if course_name(connection, id)?.is_none() {
        return Err(StorageError::Conflict("metadata.course_not_found".into()));
    }
    connection
        .execute(
            "UPDATE course_metadata SET display_name=?1,explicit_name=1 WHERE material_id=?2",
            params![name, id],
        )
        .map_err(io)?;
    Ok(())
}
pub(super) fn display(
    connection: &Connection,
    key: &str,
) -> Result<Option<JobDisplay>, StorageError> {
    connection.query_row("SELECT p.request_id,COALESCE(m.display_name,c.display_name,'课程'||p.enqueue_seq),COALESCE(m.hidden,0),m.material_id FROM processing_jobs p LEFT JOIN processing_job_metadata m ON m.request_id=p.request_id LEFT JOIN course_metadata c ON c.material_id=m.material_id WHERE p.request_id=?1", [key], |r| Ok(JobDisplay {request_id:r.get(0)?,display_name:r.get(1)?,hidden:r.get(2)?,material_id:r.get(3)?})).optional().map_err(io)
}
/// Called in the same transaction that records completion or admission of Prepare.
pub(super) fn link(connection: &Connection, key: &str, id: &str) -> Result<(), StorageError> {
    if course_name(connection, id)?.is_none() {
        return Ok(());
    }
    let metadata: Option<(Option<String>,bool,Option<String>)> = connection
        .query_row("SELECT display_name,renamed,material_id FROM processing_job_metadata WHERE request_id=?1",[key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(io)?;
    if let Some((name, renamed, linked)) = metadata {
        // A Prepare/completed job already shares the live course name. Its old
        // local label must never overwrite a newer rename at completion.
        if linked.as_deref() == Some(id) {
            return Ok(());
        }
        if let Some(name) = name {
            connection.execute("UPDATE course_metadata SET display_name=?1,explicit_name=1 WHERE material_id=?2 AND (explicit_name=0 OR ?3)",params![name,id,renamed]).map_err(io)?;
        }
    }
    connection
        .execute(
            "UPDATE processing_job_metadata SET material_id=?1 WHERE request_id=?2",
            params![id, key],
        )
        .map_err(io)?;
    Ok(())
}
