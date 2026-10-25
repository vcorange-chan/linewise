//! A local runtime's executable file path is not a dispatch identity.
//! Old actual-path tasks remain authoritative; new tasks record a stable
//! content-addressed path and map it only at the private runtime boundary.
use crate::{executor, AppError};
use async_trait::async_trait;
use linewise_core::{cachekey::content_hash, ports::CheckpointRepo};
use linewise_providers::{
    transport::{DispatchCapability, ProviderFailure, RawProvider},
    NotSentCause, ProviderError,
};
use serde::de::DeserializeOwned;
use serde_json::Value;

fn task_id(provider_identity: &str, request: &[u8]) -> String {
    content_hash(format!("{}:{}", provider_identity, content_hash(request)).as_bytes())
}

fn logical_request(execution_request: &[u8]) -> Result<Vec<u8>, AppError> {
    let mut logical: Value =
        serde_json::from_slice(execution_request).map_err(|e| AppError::Invalid(e.to_string()))?;
    if !matches!(
        logical["operation"].as_str(),
        Some(
            "transcribe_audio"
                | "align_text"
                | "align_semantic_window_v5"
                | "refine_semantic_audio_v1"
        )
    ) || logical["audio_path"].as_str().is_none_or(str::is_empty)
    {
        return Err(AppError::Invalid("invalid local runtime request".into()));
    }
    let source_hash = logical["source_hash"]
        .as_str()
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| AppError::Invalid("invalid local audio content identity".into()))?;
    logical["audio_path"] = format!("linewise-local-v1:sha256:{source_hash}").into();
    serde_json::to_vec(&logical).map_err(|e| AppError::Invalid(e.to_string()))
}
/// Pure identities for already-recorded trusted local work. The first tuple
/// retains exact historical actual-path bytes; the second uses the same
/// content-addressed path projection as execute_local. No lookup, dispatch,
/// model selection or permission is performed by this helper.
pub fn local_request_identity_candidates(
    provider_identity: &str,
    execution_request: &[u8],
) -> Result<Vec<(String, String)>, AppError> {
    let logical = logical_request(execution_request)?;
    let legacy = (
        task_id(provider_identity, execution_request),
        content_hash(execution_request),
    );
    let stable = (task_id(provider_identity, &logical), content_hash(&logical));
    if legacy == stable {
        Ok(vec![legacy])
    } else {
        Ok(vec![legacy, stable])
    }
}

pub(crate) async fn execute_local<T: DeserializeOwned>(
    journal: &dyn CheckpointRepo,
    provider: &dyn RawProvider,
    execution_request: &[u8],
) -> Result<T, AppError> {
    // Preserve the exact old byte order and request identity. In particular a
    // sent old task without a response must never become a fresh logical task.
    let old_task = task_id(provider.identity(), execution_request);
    if journal.latest(&old_task)?.is_some() {
        return executor::execute(journal, provider, &old_task, execution_request).await;
    }
    let logical_request = logical_request(execution_request)?;
    let task = task_id(provider.identity(), &logical_request);
    let mapped = LocalPathProvider {
        provider,
        logical_request,
        execution_request,
    };
    executor::execute(journal, &mapped, &task, &mapped.logical_request).await
}

struct LocalPathProvider<'a> {
    provider: &'a dyn RawProvider,
    logical_request: Vec<u8>,
    execution_request: &'a [u8],
}
#[async_trait]
impl RawProvider for LocalPathProvider<'_> {
    fn course_batch_policy(&self) -> Option<linewise_core::course_batches::CourseBatchPolicy> {
        self.provider.course_batch_policy()
    }
    fn identity(&self) -> &str {
        self.provider.identity()
    }
    fn capability(&self) -> DispatchCapability {
        self.provider.capability()
    }
    async fn send(&self, task: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        if request != self.logical_request {
            return Err(ProviderError::NotSent {
                cause: NotSentCause::InvalidInput {
                    detail: "local request mapping changed".into(),
                },
            });
        }
        self.provider.send(task, self.execution_request).await
    }
    async fn send_detailed(&self, task: &str, request: &[u8]) -> Result<Vec<u8>, ProviderFailure> {
        if request != self.logical_request {
            return Err(ProviderError::NotSent {
                cause: NotSentCause::InvalidInput {
                    detail: "local request mapping changed".into(),
                },
            }
            .into());
        }
        self.provider
            .send_detailed(task, self.execution_request)
            .await
    }
    async fn preflight_fresh_local(&self, request: &[u8]) -> Result<(), ProviderError> {
        if request != self.logical_request {
            return Err(ProviderError::NotSent {
                cause: NotSentCause::InvalidInput {
                    detail: "local request mapping changed".into(),
                },
            });
        }
        self.provider
            .preflight_fresh_local(self.execution_request)
            .await
    }
    async fn send_fresh_local(
        &self,
        task: &str,
        request: &[u8],
        fresh: &linewise_core::asr_chunks::FreshLocalDispatchProof,
    ) -> Result<Vec<u8>, ProviderError> {
        if request != self.logical_request
            || fresh.task_id() != task
            || fresh.request_hash() != content_hash(request)
        {
            return Err(ProviderError::NotSent {
                cause: NotSentCause::InvalidInput {
                    detail: "local request mapping changed".into(),
                },
            });
        }
        self.provider
            .send_fresh_local(task, self.execution_request, fresh)
            .await
    }
    async fn continue_local_chunks(
        &self,
        task: &str,
        request: &[u8],
    ) -> Option<Result<Vec<u8>, ProviderError>> {
        if request != self.logical_request {
            return Some(Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            }));
        }
        self.provider
            .continue_local_chunks(task, self.execution_request)
            .await
    }
    async fn send_fresh_local_with_context(
        &self,
        task: &str,
        request: &[u8],
        fresh: &linewise_core::asr_chunks::FreshLocalDispatchProof,
        context: linewise_providers::transport::ProviderExecutionContext,
    ) -> Result<Vec<u8>, ProviderError> {
        if request != self.logical_request
            || fresh.task_id() != task
            || fresh.request_hash() != content_hash(request)
        {
            return Err(ProviderError::NotSent {
                cause: NotSentCause::InvalidInput {
                    detail: "local request mapping changed".into(),
                },
            });
        }
        self.provider
            .send_fresh_local_with_context(task, self.execution_request, fresh, context)
            .await
    }
    async fn continue_local_chunks_with_context(
        &self,
        task: &str,
        request: &[u8],
        context: linewise_providers::transport::ProviderExecutionContext,
    ) -> Option<Result<Vec<u8>, ProviderError>> {
        if request != self.logical_request {
            return Some(Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            }));
        }
        self.provider
            .continue_local_chunks_with_context(task, self.execution_request, context)
            .await
    }
    fn decode_response(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        self.provider
            .decode_response_for(self.execution_request, raw)
    }
    fn decode_response_for(&self, request: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        if request != self.logical_request {
            return Err("local request mapping changed".into());
        }
        self.provider
            .decode_response_for(self.execution_request, raw)
    }
}
