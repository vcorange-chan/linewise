//! 原始响应边界：实现不得在返回前语义解码；app 先持久化字节再解析。
use crate::{NotSentCause, ProviderError};
use async_trait::async_trait;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderFailure {
    pub error: ProviderError,
    pub details: Option<Box<linewise_core::processing_queue::ProviderFailureDetails>>,
}
impl From<ProviderError> for ProviderFailure {
    fn from(error: ProviderError) -> Self {
        let serialized_details = match &error {
            ProviderError::RejectedPermanent { detail, .. } => Some(detail.as_str()),
            ProviderError::Unavailable { source_detail } => Some(source_detail.as_str()),
            ProviderError::NotSent {
                cause: NotSentCause::TransportBeforeSend { detail },
            } => Some(detail.as_str()),
            _ => None,
        };
        let details = serialized_details.and_then(|value| serde_json::from_str(value).ok());
        Self { error, details }
    }
}

/// Non-serialized task-owned transport controls. Progress is observational;
/// cancellation does not grant permission to retry an unknown request.
#[derive(Clone)]
pub struct ProviderExecutionContext {
    pub cancelled: Arc<AtomicBool>,
    pub progress: Option<Arc<dyn linewise_core::course_batches::StageProgressSink>>,
}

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
    /// Pure opt-in recovery from a terminal response's saved public metadata.
    /// No IO, resend, inferred success, or unknown-outcome recovery is allowed.
    /// The executor binds this evidence to the original task/request/attempt.
    fn recover_recorded_response(
        &self,
        _request: &[u8],
        _details: &linewise_core::processing_queue::ProviderFailureDetails,
    ) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }
    /// Version of the immutable logical cue-grouping recipe. Existing adapters
    /// keep v1; a new version changes request bytes, never old sent evidence.
    /// True only inside a newly persisted explicit recovery attempt whose
    /// frozen recipe permits a new v2 request, never for ordinary old work.
    fn cue_grouping_can_upgrade(&self) -> bool {
        false
    }
    fn cue_grouping_version(&self) -> u32 {
        1
    }
    /// Trusted capability copied into a newly admitted command. Execution must
    /// use that durable recipe, never re-read this method to upgrade an old job.
    fn course_batch_policy(&self) -> Option<linewise_core::course_batches::CourseBatchPolicy> {
        None
    }
    /// Opt-in capability for newly frozen batch-text recipes only. Missing keeps
    /// historical requests unchanged; this method never authorizes an upgrade.
    fn text_batch_capability(
        &self,
        _include_translation: bool,
    ) -> Option<linewise_core::text_batch::TextBatchCapability> {
        None
    }
    /// Explicit new protocol declaration, independent of legacy cue-batch joint
    /// support. A custom/old adapter must opt in before new jobs select V5.
    /// This is pure capability metadata, never a preflight or resend authority.
    fn supports_source_text_batch(&self, _include_translation: bool) -> bool {
        false
    }
    /// Trusted adapter-declared response recipes for the identical current
    /// configuration. Only already admitted jobs may select these identities;
    /// new jobs always use identity(). No account or runtime probing here.
    fn historical_response_versions(&self) -> Vec<std::sync::Arc<dyn RawProvider>> {
        Vec::new()
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::External
    }
    async fn send(&self, task_id: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError>;
    /// Preserve the retry class independently of public provider diagnostics.
    /// Existing adapters keep their exact send behavior through this default.
    async fn send_detailed(
        &self,
        task_id: &str,
        request: &[u8],
    ) -> Result<Vec<u8>, ProviderFailure> {
        self.send(task_id, request).await.map_err(Into::into)
    }
    /// Cooperative transport cancellation. The caller still waits for the
    /// adapter's real return; dropping this future is not an exit proof.
    /// Adapters must return any already received terminal raw response intact.
    async fn send_detailed_with_cancel(
        &self,
        task_id: &str,
        request: &[u8],
        cancelled: Arc<AtomicBool>,
    ) -> Result<Vec<u8>, ProviderFailure> {
        if cancelled.load(Ordering::Acquire) {
            return Err(ProviderError::Cancelled.into());
        }
        self.send_detailed(task_id, request).await
    }
    async fn send_detailed_with_context(
        &self,
        task_id: &str,
        request: &[u8],
        context: ProviderExecutionContext,
    ) -> Result<Vec<u8>, ProviderFailure> {
        self.send_detailed_with_cancel(task_id, request, context.cancelled)
            .await
    }
    /// Explicit local-operation preparation, only before a first dispatch is
    /// recorded. May inspect the installed environment; MUST NOT load a model,
    /// infer, download, or send a provider request. Historical Sent/raw skips it.
    async fn preflight_fresh_local(&self, _request: &[u8]) -> Result<(), ProviderError> {
        Ok(())
    }
    /// Trusted local-only first entry, after the executor durably records its
    /// first Sent + Intent. The default preserves legacy adapters. A chunked
    /// adapter may bind this ephemeral proof to a NEW immutable local plan;
    /// historical Sent/Intent records cannot reconstruct it.
    async fn send_fresh_local(
        &self,
        task_id: &str,
        request: &[u8],
        _fresh: &linewise_core::asr_chunks::FreshLocalDispatchProof,
    ) -> Result<Vec<u8>, ProviderError> {
        self.send(task_id, request).await
    }
    /// Same local dispatch proof and immutable bytes, with observation only.
    async fn send_fresh_local_with_context(
        &self,
        task_id: &str,
        request: &[u8],
        fresh: &linewise_core::asr_chunks::FreshLocalDispatchProof,
        context: ProviderExecutionContext,
    ) -> Result<Vec<u8>, ProviderError> {
        if context.cancelled.load(Ordering::Acquire) {
            return Err(ProviderError::Cancelled);
        }
        self.send_fresh_local(task_id, request, fresh).await
    }
    /// A dedicated continuation of an ALREADY bound local chunk plan. Return
    /// None when this adapter has no such plan. Some(Err) MUST NOT fall back to
    /// send. The adapter verifies original input/recipe, durable prefix and real
    /// prior execution exit before issuing any remaining chunk. This does not
    /// authorize whole-task or external-provider resend, nor a new Intent.
    async fn continue_local_chunks(
        &self,
        _task_id: &str,
        _request: &[u8],
    ) -> Option<Result<Vec<u8>, ProviderError>> {
        None
    }
    async fn continue_local_chunks_with_context(
        &self,
        task_id: &str,
        request: &[u8],
        context: ProviderExecutionContext,
    ) -> Option<Result<Vec<u8>, ProviderError>> {
        if context.cancelled.load(Ordering::Acquire) {
            return Some(Err(ProviderError::Cancelled));
        }
        self.continue_local_chunks(task_id, request).await
    }
    /// 仅在 app 保存并校验完整 wire 原件后调用；解析失败不可导致重新派发。
    fn decode_response(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        Ok(raw.to_vec())
    }
    /// 保存原件后进行与原请求绑定的验证；恢复仍使用同一份请求字节。
    fn decode_response_for(&self, _request: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        self.decode_response(raw)
    }
    /// Pure opt-in projection of an already saved original using the actual,
    /// immutable recorded clip duration supplied by the trusted caller. This
    /// neither changes dispatch identity/request bytes nor authorizes a send.
    /// Callers must freeze permission for this projection in a new business
    /// recipe; historical jobs keep decode_response_for unchanged.
    fn decode_response_for_recorded_duration(
        &self,
        request: &[u8],
        raw: &[u8],
        _duration_ms: u64,
    ) -> Result<Vec<u8>, String> {
        self.decode_response_for(request, raw)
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
