//! One transport schema for queue control, shared by FFI and JSON-RPC.
use crate::{processing_queue::ProcessingCommand, processing_runtime::ProcessingHandle};
use linewise_core::{
    processing_queue::{FailureKind, JobFailure, ProcessingJob, ProcessingJobSummary},
    TaskLifecycle,
};
use linewise_media::process::ProcessControl;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum QueueCommand {
    #[serde(rename = "remove_course")]
    RemoveCourse(linewise_core::course_deletion::RemoveMyCourseRequest),
    #[serde(rename = "queue_submit")]
    Submit {
        command: Box<ProcessingCommand>,
        now_ms: i64,
        #[serde(default)]
        display_name: Option<String>,
        #[serde(default)]
        default_display_name: Option<String>,
    },
    #[serde(rename = "queue_alignment_review")]
    AlignmentReview { request_id: String },
    #[serde(rename = "queue_alignment_audition_open")]
    AlignmentAuditionOpen(crate::alignment_audition::OpenAlignmentAudition),
    #[serde(rename = "queue_alignment_audition_intent")]
    AlignmentAuditionIntent {
        audition_id: String,
        intent: linewise_app::playback::PlaybackIntent,
    },
    #[serde(rename = "queue_alignment_audition_select")]
    AlignmentAuditionSelect {
        audition_id: String,
        sentence_index: usize,
    },
    #[serde(rename = "queue_alignment_audition_close")]
    AlignmentAuditionClose { audition_id: String },
    #[serde(rename = "queue_confirm_alignment_timing")]
    ConfirmAlignmentTiming {
        request: linewise_core::sentence_timing_confirmation::ConfirmSentenceTimingRequest,
    },
    #[serde(rename = "queue_create_alignment_course")]
    CreateAlignmentCourse {
        request: linewise_core::sentence_timing_course::CreateSentenceTimingCourseRequest,
    },
    #[serde(rename = "queue_snapshot")]
    Snapshot {},
    #[serde(rename = "queue_rename")]
    Rename {
        request_id: String,
        display_name: String,
    },
    #[serde(rename = "queue_delete")]
    Delete {
        request_id: String,
        expected_revision: u64,
    },
    #[serde(rename = "queue_get")]
    Get { request_id: String },
    #[serde(rename = "queue_cancel")]
    Cancel {
        request_id: String,
        expected_revision: u64,
    },
    #[serde(rename = "queue_resolve_text_failure")]
    ResolveTextFailure(linewise_core::text_failure_resolution::TextFailureResolutionRequest),
    #[serde(rename = "queue_resume")]
    Resume {
        request_id: String,
        expected_revision: u64,
    },
}
#[derive(Serialize)]
struct JobView {
    #[serde(flatten)]
    summary: ProcessingJobSummary,
    result: Option<serde_json::Value>,
    hidden: bool,
    text_failure_decision: Option<crate::processing_runtime::TextFailureDecisionView>,
}
fn view(handle: &ProcessingHandle, job: ProcessingJob) -> Result<JobView, String> {
    let allowed_actions = handle.actions_for(&job)?;
    let display = handle.display(&job.command.request_id)?;
    let result = job
        .result
        .as_deref()
        .map(serde_json::from_slice)
        .transpose()
        .map_err(|_| "queue result is invalid")?;
    let requires_native_runtime = job.command.requires_native_runtime();
    let completion_notice = if job.state == TaskLifecycle::Completed {
        handle.completion_notice(&job.command.request_id)?
    } else {
        None
    };
    let text_failure_decision = handle.text_failure_decision(&job.command.request_id)?;
    let stage_progress = handle.stage_progress(&job.command.request_id)?;
    let stage = linewise_core::processing_queue::current_processing_stage(
        job.stage,
        job.state,
        &stage_progress,
    );
    Ok(JobView {
        text_failure_decision,
        summary: ProcessingJobSummary {
            material_id: display.material_id,
            stage_progress,
            completion_notice,
            display_name: display.display_name,
            requires_native_runtime,
            request_id: job.command.request_id,
            operation: job.command.operation,
            enqueue_seq: job.enqueue_seq,
            state: job.state,
            stage,
            revision: job.revision,
            generation: job.generation,
            cancel_requested: job.cancel_requested,
            created_at_ms: job.command.created_at_ms,
            failure: job.failure,
            allowed_actions,
        },
        result,
        hidden: display.hidden,
    })
}
/// Unknown queue_* commands and malformed known commands are errors; they never
/// fall through into a parallel App implementation. Results omit input payloads.
pub fn command(handle: &ProcessingHandle, json: &str) -> Result<Option<String>, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|_| "invalid workspace command")?;
    let queue = value.as_object().is_some_and(|map| {
        map.keys().any(|key| key.starts_with("queue_")) || map.contains_key("remove_course")
    });
    if !queue {
        return Ok(None);
    }
    let request: QueueCommand =
        serde_json::from_value(value).map_err(|_| "invalid processing queue command")?;
    let result = match request {
        QueueCommand::RemoveCourse(request) => serde_json::to_value(handle.remove_course(request)?),
        QueueCommand::Submit {
            command,
            now_ms,
            display_name,
            default_display_name,
        } => serde_json::to_value(view(
            handle,
            handle.enqueue_with_names(
                *command,
                now_ms,
                &ProcessControl::default(),
                display_name.as_deref(),
                default_display_name.as_deref(),
            )?,
        )?),
        QueueCommand::AlignmentReview { request_id } => {
            serde_json::to_value(handle.alignment_review(&request_id)?)
        }
        QueueCommand::AlignmentAuditionOpen(request) => {
            serde_json::to_value(handle.open_alignment_audition(request)?)
        }
        QueueCommand::AlignmentAuditionIntent {
            audition_id,
            intent,
        } => serde_json::to_value(handle.alignment_audition_intent(&audition_id, intent)?),
        QueueCommand::AlignmentAuditionSelect {
            audition_id,
            sentence_index,
        } => serde_json::to_value(handle.select_alignment_audition(&audition_id, sentence_index)?),
        QueueCommand::AlignmentAuditionClose { audition_id } => {
            handle.close_alignment_audition(&audition_id)?;
            Ok(serde_json::json!({"audition_id":audition_id,"closed":true}))
        }
        QueueCommand::ConfirmAlignmentTiming { request } => {
            serde_json::to_value(handle.confirm_alignment_timing(request)?)
        }
        QueueCommand::CreateAlignmentCourse { request } => {
            serde_json::to_value(handle.create_alignment_course(request)?)
        }
        QueueCommand::Rename {
            request_id,
            display_name,
        } => serde_json::to_value(handle.rename(&request_id, &display_name)?),
        QueueCommand::Delete {
            request_id,
            expected_revision,
        } => serde_json::to_value(handle.delete_task(&request_id, expected_revision)?),
        QueueCommand::Snapshot {} => {
            let overview = handle.overview()?;
            let blocked_by = overview.blocked_by().map(|job| {
                serde_json::json!({
                    "request_id": job.request_id,
                    "enqueue_seq": job.enqueue_seq,
                    "display_name": job.display_name,
                    "state": job.state,
                })
            });
            serde_json::to_value(overview).map(|mut snapshot| {
                snapshot["blocked_by"] = serde_json::json!(blocked_by);
                snapshot["runtime_notice"] = serde_json::json!(handle.runtime_notice());
                snapshot["runtime_failure"] = serde_json::json!(handle.runtime_failure());
                snapshot["current_cue_grouping_version"] =
                    serde_json::json!(handle.current_cue_grouping_version());
                snapshot["current_text_service_identity"] =
                    serde_json::json!(handle.current_text_service_identity());
                if let Some(jobs) = snapshot["jobs"].as_array_mut() {
                    for job in jobs {
                        if matches!(
                            job["state"].as_str(),
                            Some("needs_manual" | "awaiting_retry" | "interrupted")
                        ) && matches!(
                            job["operation"].as_str(),
                            Some("audio_source" | "audio_pcm")
                        ) && job["failure"]["task_id"].as_str().is_some()
                        {
                            if let Some(id) = job["request_id"].as_str() {
                                job["text_failure_decision"] = serde_json::json!(handle
                                    .text_failure_decision(id)
                                    .ok()
                                    .flatten());
                            }
                        } else {
                            job["text_failure_decision"] = serde_json::Value::Null;
                        }
                    }
                }
                snapshot
            })
        }
        QueueCommand::Get { request_id } => serde_json::to_value(
            handle
                .get(&request_id)?
                .map(|job| view(handle, job))
                .transpose()?,
        ),
        QueueCommand::Cancel {
            request_id,
            expected_revision,
        } => serde_json::to_value(view(
            handle,
            handle.cancel(&request_id, expected_revision)?,
        )?),
        QueueCommand::ResolveTextFailure(request) => {
            let resolved = handle.resolve_text_failure(&request)?;
            Ok(serde_json::json!({"record":resolved.record,"job":view(handle,resolved.job)?}))
        }
        QueueCommand::Resume {
            request_id,
            expected_revision,
        } => serde_json::to_value(view(
            handle,
            handle.resume(&request_id, expected_revision)?,
        )?),
    }
    .map_err(|_| "queue response cannot be encoded")?;
    serde_json::to_string(&result)
        .map(Some)
        .map_err(|_| "queue response cannot be encoded".into())
}
pub fn result_bytes(job: &ProcessingJob) -> Result<Vec<u8>, String> {
    if job.state == TaskLifecycle::Completed {
        return job
            .result
            .clone()
            .ok_or_else(|| "completed queue result is missing".into());
    }
    if job.state == TaskLifecycle::Cancelled {
        return Err("Cancelled".into());
    }
    if job.state == TaskLifecycle::Interrupted {
        return Err("Interrupted: explicitly resume the original request".into());
    }
    Err(match &job.failure {
        Some(JobFailure {
            kind: FailureKind::Ambiguous,
            task_id,
            ..
        }) => format!(
            "Ambiguous: {}",
            task_id.as_deref().unwrap_or("original dispatch")
        ),
        Some(failure) => format!("processing requires attention: {}", failure.code),
        None => "processing request is still pending".into(),
    })
}
