use crate::AppError;
use linewise_core::{
    cachekey::content_hash,
    dispatch_audit::{
        retry_decision, DispatchAuditEntry, DispatchAuditEvent, NotSentProof, RetryDecision,
    },
    execution::Checkpoint,
    ports::CheckpointRepo,
    DispatchStep,
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    NotSentCause, ProviderError,
};
use serde::de::DeserializeOwned;

/// 真实持久化驱动；不存在响应时不能补写已保存/已解析。
pub async fn execute<T: DeserializeOwned>(
    journal: &dyn CheckpointRepo,
    provider: &dyn RawProvider,
    task_id: &str,
    request: &[u8],
) -> Result<T, AppError> {
    let hash = content_hash(request);
    let previous = journal.latest(task_id)?;
    let audit = match journal.dispatch_audit(task_id) {
        Ok(entries) => Some(entries),
        Err(linewise_core::ports::StorageError::Unsupported) => None,
        Err(error) => return Err(error.into()),
    };
    let first_dispatch = previous.is_none();
    if first_dispatch && provider.capability() == DispatchCapability::LocalReadOnly {
        // A missing Python/model must be fixable under the original UUID.
        // No send intent exists yet; this hook may not run inference or network.
        provider
            .preflight_fresh_local(request)
            .await
            .map_err(AppError::Provider)?;
    }
    let mut cp = if let Some(cp) = previous {
        if cp.request_hash != hash {
            return Err(AppError::Invalid("task request changed".into()));
        }
        cp
    } else {
        let mut cp = Checkpoint {
            task_id: task_id.into(),
            request_hash: hash,
            step: DispatchStep::Dispatched,
            response_hash: None,
        };
        journal.save(&cp)?; // durable before all network effects
        cp.step = DispatchStep::Sent;
        journal.save(&cp)?; // conservative send intent before actual send
        cp
    };
    if cp.step.rank() < DispatchStep::ResponsePersisted.rank() {
        // A provider may explicitly recognize a completed terminal outcome
        // misclassified by an older adapter. Only exact audited evidence is
        // eligible; preserve that audit, persist the receipt, and never resend.
        let recovered = if !first_dispatch && cp.step == DispatchStep::Sent {
            match audit.as_ref().and_then(|entries| entries.last()) {
                Some(DispatchAuditEntry {
                    task_id: recorded_task,
                    request_hash,
                    attempt,
                    event: DispatchAuditEvent::PermanentRejected { details: Some(details), .. },
                }) if recorded_task == task_id && request_hash == &cp.request_hash => {
                    provider.recover_recorded_response(request, details)
                        .map_err(AppError::ResponseFormat)?
                        .map(|raw| (raw, *attempt))
                }
                _ => None,
            }
        } else {
            None
        };
        // Only a trusted local adapter may continue an existing, immutable
        // chunk plan. It owns prefix + actual-exit validation. This path neither
        // manufactures a new first-dispatch proof nor appends another Intent.
        // A local continuation error is final for this invocation: never send
        // the whole task as a fallback.
        let continued = if !first_dispatch
            && cp.step == DispatchStep::Sent
            && audit.as_ref().is_some_and(|entries| {
                entries.iter().any(|entry| {
                    entry.task_id == task_id
                        && entry.request_hash == cp.request_hash
                        && entry.attempt == 1
                        && entry.event == DispatchAuditEvent::Intent
                }) && entries.iter().all(|entry| entry.attempt == 1)
            })
            && provider.capability() == DispatchCapability::LocalReadOnly
        {
            provider.continue_local_chunks(task_id, request).await
        } else {
            None
        };
        let (bytes, attempt, append_outcome) = if let Some((raw, attempt)) = recovered {
            (raw, attempt, false)
        } else if let Some(result) = continued {
            // A chunk plan can only be created in the original attempt-1
            // admission. Old adapters use their unchanged retry rules below.
            let pending_intent = audit
                .as_ref()
                .and_then(|entries| entries.last())
                .is_some_and(|entry| entry.event == DispatchAuditEvent::Intent);
            // A recorded ambiguous/cancelled outcome remains an immutable fact.
            // The now-durable response proves completion independently; do not
            // replace the old outcome or append a second outcome to its Intent.
            (result.map_err(AppError::Provider)?, 1, pending_intent)
        } else {
            let attempt = if first_dispatch {
                1
            } else {
                // 只有同request、完整Intent+明确失败处置才允许用户再次操作。
                // 旧日志无审计、进程中断、取消、未知结果均不推断安全重发。
                if cp.step != DispatchStep::Sent {
                    return Err(AppError::Ambiguous(task_id.into()));
                }
                match audit
                    .as_ref()
                    .map(|entries| retry_decision(entries, now_ms()))
                {
                    Some(RetryDecision::Allowed { attempt }) => attempt,
                    Some(RetryDecision::WaitUntil(deadline)) => {
                        return Err(AppError::Provider(ProviderError::RateLimited {
                            retry_after: Some(deadline.saturating_sub(now_ms()).max(0) as u64),
                        }));
                    }
                    Some(RetryDecision::Terminal) => {
                        return Err(terminal_failure(
                            audit.as_deref().unwrap_or_default(),
                            "dispatch attempt reached a terminal outcome",
                        ));
                    }
                    _ => return Err(AppError::Ambiguous(task_id.into())),
                }
            };
            let entry = |event| DispatchAuditEntry {
                task_id: task_id.into(),
                request_hash: cp.request_hash.clone(),
                attempt,
                event,
            };
            if audit.is_some() {
                journal.append_dispatch_audit(&entry(DispatchAuditEvent::Intent))?;
            }
            let sent = if first_dispatch
                && audit.is_some()
                && provider.capability() == DispatchCapability::LocalReadOnly
            {
                let fresh =
                    linewise_core::asr_chunks::FreshLocalDispatchProof::after_first_local_intent(
                        task_id.into(),
                        cp.request_hash.clone(),
                    );
                provider
                    .send_fresh_local(task_id, request, &fresh)
                    .await
                    .map_err(linewise_providers::transport::ProviderFailure::from)
            } else {
                provider.send_detailed(task_id, request).await
            };
            let bytes = match sent {
                Ok(bytes) => bytes,
                Err(failure) => {
                    if audit.is_some() {
                        journal.append_dispatch_audit(&entry(error_disposition(
                            &failure.error,
                            failure.details.as_deref(),
                            now_ms(),
                            provider.capability(),
                            attempt,
                        )))?;
                    }
                    return Err(if failure.details.is_some() {
                        AppError::ProviderDetailed(failure)
                    } else {
                        AppError::Provider(failure.error)
                    });
                }
            };
            (bytes, attempt, true)
        };
        cp.step = DispatchStep::ResponsePersisted;
        cp.response_hash = Some(content_hash(&bytes));
        journal.save_response(&cp, &bytes)?; // raw first; semantic parse below
        if audit.is_some() && append_outcome {
            journal.append_dispatch_audit(&DispatchAuditEntry {
                task_id: task_id.into(),
                request_hash: cp.request_hash.clone(),
                attempt,
                event: DispatchAuditEvent::ResponsePersisted {
                    response_hash: content_hash(&bytes),
                },
            })?;
        }
    }
    let bytes = journal
        .raw_response(task_id)?
        .ok_or_else(|| AppError::Invalid("missing response".into()))?;
    if cp.response_hash.as_deref() != Some(content_hash(&bytes).as_str()) {
        return Err(AppError::Invalid("response changed".into()));
    }
    let decoded = provider
        .decode_response_for(request, &bytes)
        .map_err(|error| {
            // A streaming adapter may receive its vendor error in a terminal
            // frame. That exact frame is already persisted above. Keep its
            // explicitly typed public projection without parsing error prose;
            // conservative Ambiguous preserves the original no-resend rule.
            if let Ok(details) = serde_json::from_str::<
                linewise_core::processing_queue::ProviderFailureDetails,
            >(&error)
            {
                AppError::ProviderDetailed(linewise_providers::transport::ProviderFailure {
                    error: ProviderError::Ambiguous {
                        task_ref: task_id.into(),
                    },
                    details: Some(Box::new(details)),
                })
            } else {
                AppError::ResponseFormat(format!("response envelope: {error}"))
            }
        })?;
    let parsed = serde_json::from_slice(&decoded).map_err(|e| {
        AppError::ResponseFormat(format!(
            "response schema: category={:?} line={} column={}",
            e.classify(),
            e.line(),
            e.column()
        ))
    })?;
    // Parsing is replayable from the saved raw response. The caller commits
    // business state separately; this executor must not record it as advanced.
    // Legacy Parsed/StateAdvanced checkpoints remain readable above.
    Ok(parsed)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}
/// A permanent rejection is durable response evidence, not permission to send
/// again. Restore only details attached to that exact audited task/attempt;
/// legacy kind/code-only receipts retain their original generic error.
pub(crate) fn terminal_failure(entries: &[DispatchAuditEntry], legacy_message: &str) -> AppError {
    if let Some(DispatchAuditEntry {
        event:
            DispatchAuditEvent::PermanentRejected {
                code,
                details: Some(details),
            },
        ..
    }) = entries.last()
    {
        return AppError::ProviderDetailed(linewise_providers::transport::ProviderFailure {
            error: ProviderError::RejectedPermanent {
                code: *code,
                detail: details.message.clone(),
            },
            details: Some(details.clone()),
        });
    }
    AppError::Invalid(legacy_message.into())
}
fn error_disposition(
    error: &ProviderError,
    details: Option<&linewise_core::processing_queue::ProviderFailureDetails>,
    now: i64,
    capability: DispatchCapability,
    attempt: u32,
) -> DispatchAuditEvent {
    match error {
        ProviderError::NotSent { cause } => DispatchAuditEvent::NotSent {
            proof: match cause {
                NotSentCause::InvalidInput { .. } => NotSentProof::InvalidInput,
                NotSentCause::UnsupportedLanguage { .. } => NotSentProof::UnsupportedLanguage,
                NotSentCause::TransportBeforeSend { .. } => NotSentProof::TransportBeforeSend,
            },
        },
        ProviderError::RateLimited { retry_after } => DispatchAuditEvent::RateLimited {
            retry_at_ms: now.saturating_add(retry_after.unwrap_or(500).min(i64::MAX as u64) as i64),
        },
        ProviderError::RejectedPermanent { code, .. } => DispatchAuditEvent::PermanentRejected {
            code: *code,
            details: details.cloned().map(Box::new),
        },
        ProviderError::Unavailable { .. } => DispatchAuditEvent::Unavailable {
            retry_at_ms: Some(
                now.saturating_add(
                    linewise_providers::ProviderRetryPolicy::default()
                        .backoff_ms(error, attempt.saturating_sub(1))
                        .unwrap_or(0)
                        .min(i64::MAX as u64) as i64,
                ),
            ),
        },
        ProviderError::Ambiguous { .. } => DispatchAuditEvent::Ambiguous,
        ProviderError::Cancelled if capability == DispatchCapability::LocalReadOnly => {
            DispatchAuditEvent::LocalCancelled
        }
        ProviderError::Cancelled => DispatchAuditEvent::Cancelled,
    }
}
