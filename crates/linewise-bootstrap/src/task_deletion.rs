//! Explicit task removal. Database deletion is durable before best-effort file
//! cleanup; a cleanup failure never changes an already successful deletion.
use crate::task_cleanup::{cleanup_files, CleanupCandidate, CleanupStatus};
use linewise_core::{ports::ProcessingQueueRepo, processing_queue::JobPurgePlan};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Serialize)]
pub struct TaskDeletionReport {
    pub request_id: String,
    pub deleted: bool,
    pub cleanup_pending: usize,
    pub retained_files: usize,
    pub retained_shared_evidence: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup_notice: Option<&'static str>,
}

pub fn delete(
    repo: &dyn ProcessingQueueRepo,
    key: &str,
    revision: u64,
) -> Result<TaskDeletionReport, String> {
    let plan = repo
        .purge(key, revision)
        .map_err(|error| error.to_string())?;
    Ok(cleanup_plan(repo, plan))
}

pub(crate) fn cleanup_plan(
    repo: &dyn ProcessingQueueRepo,
    plan: JobPurgePlan,
) -> TaskDeletionReport {
    let mut report = TaskDeletionReport {
        request_id: plan.request_id.clone(),
        deleted: true,
        cleanup_pending: plan.cleanup_files.len(),
        retained_files: 0,
        retained_shared_evidence: plan.retained_shared_evidence,
        cleanup_notice: None,
    };
    if plan.cleanup_files.is_empty() {
        return report;
    }
    let protected = match repo.cleanup_protected_paths() {
        Ok(paths) => paths.into_iter().map(PathBuf::from).collect::<Vec<_>>(),
        Err(_) => {
            report.cleanup_notice = Some("task_cleanup.reference_lookup_pending");
            return report;
        }
    };
    let candidates = plan
        .cleanup_files
        .iter()
        .map(|file| CleanupCandidate {
            path: PathBuf::from(&file.path),
            owned_root: PathBuf::from(&file.owned_root),
        })
        .collect::<Vec<_>>();
    let outcomes = cleanup_files(&candidates, &protected);
    let mut settled = Vec::new();
    for (file, outcome) in plan.cleanup_files.iter().zip(outcomes) {
        match outcome.status {
            CleanupStatus::Removed | CleanupStatus::Missing => settled.push(file.path.clone()),
            CleanupStatus::Retained(_) => {
                // In-use course files and non-owned paths belong outside this
                // task's pending cleanup; their owners control future removal.
                report.retained_files += 1;
                settled.push(file.path.clone());
            }
            CleanupStatus::Deferred { .. } => {}
        }
    }
    match repo.finish_purge_cleanup(&plan.request_id, &settled) {
        Ok(()) => report.cleanup_pending = plan.cleanup_files.len() - settled.len(),
        Err(_) => report.cleanup_notice = Some("task_cleanup.receipt_pending"),
    }
    report
}

/// A persisted cleanup intent already carries the original delete authority.
/// No new task, inference, external source or model file is created or removed.
pub fn resume_pending_cleanup(repo: &dyn ProcessingQueueRepo) {
    if let Ok(plans) = repo.pending_purge_cleanup() {
        for plan in plans {
            let _ = cleanup_plan(repo, plan);
        }
    }
}
