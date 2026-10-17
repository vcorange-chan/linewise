//! 持久派发尝试凭据。该日志不能证明“没收到响应”等于“没发送”。
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotSentProof {
    InvalidInput,
    UnsupportedLanguage,
    TransportBeforeSend,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DispatchAuditEvent {
    Intent,
    NotSent { proof: NotSentProof },
    RateLimited { retry_at_ms: i64 },
    PermanentRejected { code: u32 },
    Unavailable,
    Ambiguous,
    Cancelled,
    ResponsePersisted { response_hash: String },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DispatchAuditEntry {
    pub task_id: String,
    pub request_hash: String,
    pub attempt: u32,
    pub event: DispatchAuditEvent,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryDecision {
    Allowed { attempt: u32 },
    WaitUntil(i64),
    Ambiguous,
    Terminal,
}

/// 追加日志必须Intent/Outcome交替；同attempt不可二次Intent或补写多个Outcome。
pub fn validate_append(
    previous: &[DispatchAuditEntry],
    next: &DispatchAuditEntry,
) -> Result<(), &'static str> {
    if next.task_id.is_empty() || next.request_hash.is_empty() || next.attempt == 0 {
        return Err("invalid dispatch audit identity");
    }
    if let Some(first) = previous.first() {
        if first.task_id != next.task_id || first.request_hash != next.request_hash {
            return Err("dispatch audit request identity changed");
        }
    }
    match previous.last() {
        None if next.attempt == 1 && next.event == DispatchAuditEvent::Intent => Ok(()),
        Some(last)
            if last.event == DispatchAuditEvent::Intent
                && next.attempt == last.attempt
                && next.event != DispatchAuditEvent::Intent =>
        {
            Ok(())
        }
        Some(last)
            if matches!(
                last.event,
                DispatchAuditEvent::NotSent { .. } | DispatchAuditEvent::RateLimited { .. }
            ) && last.attempt.checked_add(1) == Some(next.attempt)
                && next.event == DispatchAuditEvent::Intent =>
        {
            Ok(())
        }
        _ => Err("dispatch audit must alternate intent and proven outcome"),
    }
}

pub fn retry_decision(entries: &[DispatchAuditEntry], now_ms: i64) -> RetryDecision {
    match entries.last() {
        None => RetryDecision::Ambiguous,
        Some(last) => match last.event {
            DispatchAuditEvent::NotSent { .. } => last
                .attempt
                .checked_add(1)
                .map(|attempt| RetryDecision::Allowed { attempt })
                .unwrap_or(RetryDecision::Terminal),
            DispatchAuditEvent::RateLimited { retry_at_ms } if now_ms < retry_at_ms => {
                RetryDecision::WaitUntil(retry_at_ms)
            }
            DispatchAuditEvent::RateLimited { .. } => last
                .attempt
                .checked_add(1)
                .map(|attempt| RetryDecision::Allowed { attempt })
                .unwrap_or(RetryDecision::Terminal),
            DispatchAuditEvent::Intent
            | DispatchAuditEvent::Ambiguous
            | DispatchAuditEvent::Unavailable => RetryDecision::Ambiguous,
            _ => RetryDecision::Terminal,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(attempt: u32, event: DispatchAuditEvent) -> DispatchAuditEntry {
        DispatchAuditEntry {
            task_id: "task".into(),
            request_hash: "hash".into(),
            attempt,
            event,
        }
    }
    #[test]
    fn only_explicit_no_execution_proof_unlocks_another_user_attempt() {
        let mut entries = vec![entry(1, DispatchAuditEvent::Intent)];
        assert_eq!(retry_decision(&entries, 100), RetryDecision::Ambiguous);
        let rejection = entry(1, DispatchAuditEvent::RateLimited { retry_at_ms: 120 });
        assert!(validate_append(&entries, &rejection).is_ok());
        entries.push(rejection);
        assert_eq!(retry_decision(&entries, 119), RetryDecision::WaitUntil(120));
        assert_eq!(
            retry_decision(&entries, 120),
            RetryDecision::Allowed { attempt: 2 }
        );
        assert!(validate_append(&entries, &entry(2, DispatchAuditEvent::Intent)).is_ok());
        assert!(validate_append(&entries, &entry(1, DispatchAuditEvent::Intent)).is_err());
        assert!(validate_append(&entries, &entry(2, DispatchAuditEvent::Ambiguous)).is_err());
        assert!(
            serde_json::from_str::<DispatchAuditEvent>(r#"{"kind":"intent","proof":"fake"}"#)
                .is_err()
        );
    }
}
