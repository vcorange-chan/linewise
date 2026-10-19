//! 持久派发尝试凭据。该日志不能证明“没收到响应”等于“没发送”。
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotSentProof {
    InvalidInput,
    UnsupportedLanguage,
    TransportBeforeSend,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DispatchAuditEvent {
    Intent,
    NotSent {
        proof: NotSentProof,
    },
    RateLimited {
        retry_at_ms: i64,
    },
    PermanentRejected {
        code: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        details: Option<Box<crate::processing_queue::ProviderFailureDetails>>,
    },
    Unavailable {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_at_ms: Option<i64>,
    },
    Ambiguous,
    Cancelled,
    /// 可信本地只读adapter确认停止，无外部付费/写副作用；仅用户命令可再试。
    LocalCancelled,
    ResponsePersisted {
        response_hash: String,
    },
}
impl<'de> Deserialize<'de> for DispatchAuditEvent {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error as _;
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Empty {}
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Proof {
            proof: NotSentProof,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Rate {
            retry_at_ms: i64,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Unavailable {
            #[serde(default)]
            retry_at_ms: Option<i64>,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Code {
            code: u32,
            #[serde(default)]
            details: Option<Box<crate::processing_queue::ProviderFailureDetails>>,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Response {
            response_hash: String,
        }
        let value = serde_json::Value::deserialize(deserializer)?;
        let mut map = match value {
            serde_json::Value::Object(map) => map,
            _ => return Err(D::Error::custom("dispatch audit event requires object")),
        };
        let kind = match map.remove("kind") {
            Some(serde_json::Value::String(kind)) => kind,
            _ => return Err(D::Error::custom("dispatch audit event requires kind")),
        };
        let fields = serde_json::Value::Object(map);
        match kind.as_str() {
            "not_sent" => {
                let value: Proof = serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(Self::NotSent { proof: value.proof })
            }
            "rate_limited" => {
                let value: Rate = serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(Self::RateLimited {
                    retry_at_ms: value.retry_at_ms,
                })
            }
            "permanent_rejected" => {
                let value: Code = serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(Self::PermanentRejected {
                    code: value.code,
                    details: value.details,
                })
            }
            "response_persisted" => {
                let value: Response = serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(Self::ResponsePersisted {
                    response_hash: value.response_hash,
                })
            }
            "unavailable" => {
                let value: Unavailable =
                    serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(Self::Unavailable {
                    retry_at_ms: value.retry_at_ms,
                })
            }
            "intent" | "ambiguous" | "cancelled" | "local_cancelled" => {
                let _: Empty = serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(match kind.as_str() {
                    "intent" => Self::Intent,
                    "ambiguous" => Self::Ambiguous,
                    "local_cancelled" => Self::LocalCancelled,
                    _ => Self::Cancelled,
                })
            }
            _ => Err(D::Error::custom("unknown dispatch audit event")),
        }
    }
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
                DispatchAuditEvent::NotSent { .. }
                    | DispatchAuditEvent::RateLimited { .. }
                    | DispatchAuditEvent::Unavailable { .. }
                    | DispatchAuditEvent::LocalCancelled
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
            DispatchAuditEvent::NotSent { .. } | DispatchAuditEvent::LocalCancelled => last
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
            DispatchAuditEvent::Unavailable {
                retry_at_ms: Some(deadline),
            } if now_ms < deadline => RetryDecision::WaitUntil(deadline),
            // Legacy kind-only Unavailable carries the same trusted
            // no-execution meaning, but has no stored backoff deadline.
            DispatchAuditEvent::Unavailable { .. } => last
                .attempt
                .checked_add(1)
                .map(|attempt| RetryDecision::Allowed { attempt })
                .unwrap_or(RetryDecision::Terminal),
            DispatchAuditEvent::Intent | DispatchAuditEvent::Ambiguous => RetryDecision::Ambiguous,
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
    fn permanent_rejection_keeps_legacy_bytes_and_optional_public_details() {
        let old = r#"{"kind":"permanent_rejected","code":400}"#;
        let event: DispatchAuditEvent = serde_json::from_str(old).unwrap();
        assert_eq!(serde_json::to_string(&event).unwrap(), old);
        assert_eq!(
            retry_decision(&[entry(1, event)], 100),
            RetryDecision::Terminal
        );
        let details = crate::processing_queue::ProviderFailureDetails {
            http_status: Some(400),
            ws_message_type: None,
            vendor_code: Some("invalid_input".into()),
            message: "original rejection reason".into(),
            request_id: Some("request-1".into()),
        };
        let event = DispatchAuditEvent::PermanentRejected {
            code: 400,
            details: Some(Box::new(details)),
        };
        assert_eq!(
            serde_json::from_slice::<DispatchAuditEvent>(&serde_json::to_vec(&event).unwrap())
                .unwrap(),
            event
        );
        assert_eq!(
            retry_decision(&[entry(1, event)], 100),
            RetryDecision::Terminal
        );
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
        let local = vec![
            entry(1, DispatchAuditEvent::Intent),
            entry(1, DispatchAuditEvent::LocalCancelled),
        ];
        assert_eq!(
            retry_decision(&local, 0),
            RetryDecision::Allowed { attempt: 2 }
        );
        assert!(validate_append(&local, &entry(2, DispatchAuditEvent::Intent)).is_ok());
        assert_eq!(
            serde_json::from_str::<DispatchAuditEvent>(r#"{"kind":"local_cancelled"}"#).unwrap(),
            DispatchAuditEvent::LocalCancelled
        );
        assert!(serde_json::from_str::<DispatchAuditEvent>(
            r#"{"kind":"local_cancelled","proof":"ui-claim"}"#
        )
        .is_err());
        assert!(
            serde_json::from_str::<DispatchAuditEvent>(r#"{"kind":"intent","proof":"fake"}"#)
                .is_err()
        );
    }

    #[test]
    fn unavailable_keeps_backoff_and_legacy_trusted_no_execution_semantics() {
        let entries = vec![
            entry(1, DispatchAuditEvent::Intent),
            entry(
                1,
                DispatchAuditEvent::Unavailable {
                    retry_at_ms: Some(500),
                },
            ),
        ];
        assert_eq!(retry_decision(&entries, 499), RetryDecision::WaitUntil(500));
        assert_eq!(
            retry_decision(&entries, 500),
            RetryDecision::Allowed { attempt: 2 }
        );
        assert!(validate_append(&entries, &entry(2, DispatchAuditEvent::Intent)).is_ok());
        assert!(validate_append(&entries, &entry(1, DispatchAuditEvent::Intent)).is_err());
        let old: DispatchAuditEvent = serde_json::from_str(r#"{"kind":"unavailable"}"#).unwrap();
        assert_eq!(old, DispatchAuditEvent::Unavailable { retry_at_ms: None });
        assert_eq!(
            serde_json::to_string(&old).unwrap(),
            r#"{"kind":"unavailable"}"#
        );
        assert_eq!(
            retry_decision(&[entry(1, old)], 0),
            RetryDecision::Allowed { attempt: 2 }
        );
        assert!(serde_json::from_str::<DispatchAuditEvent>(
            r#"{"kind":"unavailable","retry_at_ms":500,"proof":true}"#
        )
        .is_err());
    }
}
