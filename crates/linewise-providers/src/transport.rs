//! 原始响应边界：实现不得在返回前语义解码；app 先持久化字节再解析。
use crate::{NotSentCause, ProviderError};
use async_trait::async_trait;

/// 只能由受信组合根选中的adapter声明，业务输入/UI不能覆盖。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchCapability {
    External,
    LocalReadOnly,
}

#[async_trait]
pub trait RawProvider: Send + Sync {
    /// 稳定非机密模型/协议标识，绑定恢复身份；禁止含 Key。
    fn identity(&self) -> &str;
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::External
    }
    async fn send(&self, task_id: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError>;
    /// 仅在 app 保存并校验完整 wire 原件后调用；解析失败不可导致重新派发。
    fn decode_response(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        Ok(raw.to_vec())
    }
    /// 保存原件后进行与原请求绑定的验证；恢复仍使用同一份请求字节。
    fn decode_response_for(&self, _request: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        self.decode_response(raw)
    }
}

/// 无配置可启动；仅真实业务调用时报缺配置，不做预检。
pub struct UnconfiguredProvider;
#[async_trait]
impl RawProvider for UnconfiguredProvider {
    fn identity(&self) -> &str {
        "unconfigured"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        Err(ProviderError::NotSent {
            cause: NotSentCause::InvalidInput {
                detail: "processing provider is not configured".into(),
            },
        })
    }
}

/// 明确传输阶段：发送后未获结果的超时不能按 Unavailable 自动重发。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendPhase {
    BeforeSend,
    MayHaveSent,
}

pub fn classify_timeout(phase: SendPhase, task_id: &str) -> ProviderError {
    match phase {
        SendPhase::BeforeSend => ProviderError::NotSent {
            cause: NotSentCause::TransportBeforeSend {
                detail: "transport timed out before sending".into(),
            },
        },
        SendPhase::MayHaveSent => ProviderError::Ambiguous {
            task_ref: task_id.into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProviderRetryPolicy, RetryClass};
    #[test]
    fn timeout_retry_policy_depends_on_send_evidence() {
        let policy = ProviderRetryPolicy::default();
        assert_eq!(
            policy.classify(&classify_timeout(SendPhase::BeforeSend, "t")),
            RetryClass::SafeRetry
        );
        assert_eq!(
            policy.classify(&classify_timeout(SendPhase::MayHaveSent, "t")),
            RetryClass::LedgerQueryOnly
        );
        assert!(!policy.is_retryable(&classify_timeout(SendPhase::MayHaveSent, "t")));
    }
}
