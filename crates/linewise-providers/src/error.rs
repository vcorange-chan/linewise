//! Provider 错误层：六态枚举（ADR-U0-06）与重试策略。
//!
//! 六态变体名与重试分路属契约（contract test 断言三家 adapter 同错同码且同
//! [`RetryClass`]）；变体 ↔ LW-PROV 码表一一映射随 adapter 落地。
//! 旧四变体归位：`InvalidInput`/`UnsupportedLanguage` 归 [`NotSentCause`]
//! （NotSent 域前置校验、类型化细分保留）；`Backend`/`Internal` 拆入 `Unavailable`。

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// NotSent 域的类型化细分（本地前置校验失败；未发出、无副作用）。
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NotSentCause {
    /// 输入不合法（文件不存在、参数缺失等）。
    #[error("invalid input: {detail}")]
    InvalidInput {
        /// 失败详情
        detail: String,
    },

    /// 目标语言/语种路由不受支持。
    #[error("unsupported language: {detail}")]
    UnsupportedLanguage {
        /// 不受支持的语种
        detail: String,
    },
}

/// 能力层统一错误类型（六态，ADR-U0-06 冻结）。
///
/// | 变体 | 语义 | 重试路由 |
/// |---|---|---|
/// | [`NotSent`](ProviderError::NotSent) | 未发出（本地失败，无副作用） | 可安全重试/改道 |
/// | [`RejectedPermanent`](ProviderError::RejectedPermanent) | 明确拒绝（4xx）；key 无效属此类 | 不重试；引导设置页 |
/// | [`RateLimited`](ProviderError::RateLimited) | 限流 | 守 retry-after 退避 |
/// | [`Unavailable`](ProviderError::Unavailable) | 5xx/超时/服务忙 | 可重试（退避） |
/// | [`Ambiguous`](ProviderError::Ambiguous) | 已发送、结果未知 | 只沿原 task_id/幂等键查账（ledger），禁直接重发 |
/// | [`Cancelled`](ProviderError::Cancelled) | 用户/系统取消 | 终态 |
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProviderError {
    /// 未发出（本地失败，无副作用）——可安全重试/改道。
    #[error("not sent (local failure, no side effects): {cause}")]
    NotSent {
        /// 类型化细分（前置校验域）
        cause: NotSentCause,
    },

    /// 明确拒绝（4xx）；**key 无效属此类**——不重试，错误信息引导设置页
    /// （红线 1：唯一验证点＝填 key 当刻）。
    #[error("rejected permanent (code {code}): {detail}")]
    RejectedPermanent {
        /// 供应商状态码（如 401/403）
        code: u32,
        /// 拒绝详情（key 类错误须含设置页指引文案）
        detail: String,
    },

    /// 限流——守 retry-after 退避。
    #[error("rate limited (retry-after {retry_after:?} ms)")]
    RateLimited {
        /// 供应商给出的等待时长（毫秒）；None＝未提供
        retry_after: Option<u64>,
    },

    /// 5xx/超时/服务忙——可重试（退避）。
    #[error("unavailable: {detail}")]
    Unavailable {
        /// 底层服务/运行时失败详情
        detail: String,
    },

    /// 已发送、结果未知——**只沿原 task_id/幂等键查账（ledger），禁直接重发**
    /// （`InFlightUnknown` 同义映射至此）。
    #[error("ambiguous (sent, outcome unknown; ledger query only, resend forbidden): {task_ref}")]
    Ambiguous {
        /// 原任务/幂等键引用（查账凭据）
        task_ref: String,
    },

    /// 用户/系统取消——终态。
    #[error("cancelled")]
    Cancelled,
}

/// 重试分路（ADR-U0-06 表的契约化；三家 adapter 同错同 retry_class）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetryClass {
    /// NotSent：可安全重试/改道（无副作用）。
    SafeRetry,
    /// Unavailable：可重试（指数退避）。
    BackoffRetry,
    /// RateLimited：守 retry-after 退避后重试。
    RetryAfterBackoff,
    /// RejectedPermanent/Cancelled：不重试（终局/终态）。
    NoRetry,
    /// Ambiguous：禁直接重发——只沿原 task_id/幂等键查账（ledger）。
    LedgerQueryOnly,
}

/// Provider 重试策略：六态 → 可重试性的判定载体。
///
/// 分路表属契约（[`ProviderRetryPolicy::classify`]）；次数/退避数值属实现
/// 可调项。Ambiguous 恒不可直接重试（防二次计费：不主动二次派发，
/// 只承诺沿原 task_id 查账——ADR-U0-06/08 诚实条款）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderRetryPolicy {
    /// 退避域（Unavailable/RateLimited 无 retry-after 时）的最大尝试次数
    pub max_attempts: u32,
    /// 退避基数（毫秒）；第 n 次重试等待 `base·2^n`（封顶）
    pub base_backoff_ms: u64,
    /// 退避上限（毫秒）
    pub max_backoff_ms: u64,
}

impl Default for ProviderRetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            base_backoff_ms: 500,
            max_backoff_ms: 30_000,
        }
    }
}

impl ProviderRetryPolicy {
    /// 默认策略。
    pub const fn new() -> Self {
        Self {
            max_attempts: 3,
            base_backoff_ms: 500,
            max_backoff_ms: 30_000,
        }
    }

    /// 六态 → 重试分路（ADR-U0-06 表；contract test 断言三家同 retry_class）。
    pub fn classify(&self, error: &ProviderError) -> RetryClass {
        match error {
            ProviderError::NotSent { .. } => RetryClass::SafeRetry,
            ProviderError::RejectedPermanent { .. } => RetryClass::NoRetry,
            ProviderError::RateLimited { .. } => RetryClass::RetryAfterBackoff,
            ProviderError::Unavailable { .. } => RetryClass::BackoffRetry,
            ProviderError::Ambiguous { .. } => RetryClass::LedgerQueryOnly,
            ProviderError::Cancelled => RetryClass::NoRetry,
        }
    }

    /// 是否允许（直接）重试：Ambiguous 恒 false（禁直接重发，只查账）。
    pub fn is_retryable(&self, error: &ProviderError) -> bool {
        matches!(
            self.classify(error),
            RetryClass::SafeRetry | RetryClass::BackoffRetry | RetryClass::RetryAfterBackoff
        )
    }

    /// 第 `attempt` 次重试（0 起）前的建议等待（毫秒）。
    ///
    /// RateLimited 守供应商 retry_after（未给则指数退避）；
    /// Unavailable 指数退避（封顶 [`ProviderRetryPolicy::max_backoff_ms`]）；
    /// NotSent 可立即重发（`Some(0)`）；不可重试/查账路径 `None`。
    pub fn backoff_ms(&self, error: &ProviderError, attempt: u32) -> Option<u64> {
        match self.classify(error) {
            RetryClass::SafeRetry => Some(0),
            RetryClass::RetryAfterBackoff => match error {
                ProviderError::RateLimited {
                    retry_after: Some(ms),
                } => Some(*ms),
                _ => Some(self.exponential(attempt)),
            },
            RetryClass::BackoffRetry => Some(self.exponential(attempt)),
            RetryClass::NoRetry | RetryClass::LedgerQueryOnly => None,
        }
    }

    /// 指数退避（饱和运算封顶，无 panic 路径）。
    fn exponential(&self, attempt: u32) -> u64 {
        let shift = attempt.min(63);
        self.base_backoff_ms
            .saturating_mul(1u64 << shift)
            .min(self.max_backoff_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip<T: Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
        let json = serde_json::to_string(value).expect("serialize");
        serde_json::from_str(&json).expect("deserialize")
    }

    fn samples() -> Vec<ProviderError> {
        vec![
            ProviderError::NotSent {
                cause: NotSentCause::InvalidInput {
                    detail: "missing file".to_string(),
                },
            },
            ProviderError::NotSent {
                cause: NotSentCause::UnsupportedLanguage {
                    detail: "xx-YY".to_string(),
                },
            },
            ProviderError::RejectedPermanent {
                code: 401,
                detail: "invalid api key".to_string(),
            },
            ProviderError::RateLimited {
                retry_after: Some(1_200),
            },
            ProviderError::RateLimited { retry_after: None },
            ProviderError::Unavailable {
                detail: "503 service busy".to_string(),
            },
            ProviderError::Ambiguous {
                task_ref: "task-9f".to_string(),
            },
            ProviderError::Cancelled,
        ]
    }

    #[test]
    fn all_variants_serde_roundtrip() {
        assert_eq!(roundtrip(&samples()), samples());
    }

    #[test]
    fn unknown_variant_is_rejected() {
        // 变异负例：未知变体/裸字符串错误必拒
        assert!(
            serde_json::from_str::<ProviderError>(r#"{"kind":"internal","detail":"x"}"#).is_err()
        );
        assert!(serde_json::from_str::<ProviderError>(r#""backend failure""#).is_err());
        assert!(serde_json::from_str::<NotSentCause>(r#"{"kind":"timeout"}"#).is_err());
    }

    #[test]
    fn retry_routing_matches_adr_table() {
        let policy = ProviderRetryPolicy::new();
        for error in samples() {
            let class = policy.classify(&error);
            let expected = match &error {
                ProviderError::NotSent { .. } => RetryClass::SafeRetry,
                ProviderError::RejectedPermanent { .. } => RetryClass::NoRetry,
                ProviderError::RateLimited { .. } => RetryClass::RetryAfterBackoff,
                ProviderError::Unavailable { .. } => RetryClass::BackoffRetry,
                ProviderError::Ambiguous { .. } => RetryClass::LedgerQueryOnly,
                ProviderError::Cancelled => RetryClass::NoRetry,
            };
            assert_eq!(class, expected, "mismatch for {error:?}");
        }
    }

    #[test]
    fn ambiguous_and_terminal_never_resend() {
        let policy = ProviderRetryPolicy::new();
        let forbidden = [
            ProviderError::Ambiguous {
                task_ref: "task-1".to_string(),
            },
            ProviderError::RejectedPermanent {
                code: 403,
                detail: "forbidden".to_string(),
            },
            ProviderError::Cancelled,
        ];
        for error in forbidden {
            assert!(!policy.is_retryable(&error), "{error:?} must not resend");
            assert_eq!(policy.backoff_ms(&error, 0), None);
        }
    }

    #[test]
    fn retryable_variants_backoff_semantics() {
        let policy = ProviderRetryPolicy::new();
        let not_sent = ProviderError::NotSent {
            cause: NotSentCause::InvalidInput {
                detail: "d".to_string(),
            },
        };
        assert!(policy.is_retryable(&not_sent));
        assert_eq!(policy.backoff_ms(&not_sent, 3), Some(0));

        let unavailable = ProviderError::Unavailable {
            detail: "timeout".to_string(),
        };
        assert_eq!(policy.backoff_ms(&unavailable, 0), Some(500));
        assert_eq!(policy.backoff_ms(&unavailable, 1), Some(1_000));
        assert_eq!(policy.backoff_ms(&unavailable, 2), Some(2_000));
        // 封顶（含饱和位移防护）
        assert_eq!(policy.backoff_ms(&unavailable, 80), Some(30_000));

        let limited = ProviderError::RateLimited {
            retry_after: Some(8_000),
        };
        assert!(policy.is_retryable(&limited));
        assert_eq!(policy.backoff_ms(&limited, 0), Some(8_000)); // 守 retry-after
        let unadvised = ProviderError::RateLimited { retry_after: None };
        assert_eq!(policy.backoff_ms(&unadvised, 0), Some(500)); // 未给则退避
    }
}
