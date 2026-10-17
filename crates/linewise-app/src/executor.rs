use crate::AppError;
use linewise_core::{
    cachekey::content_hash, execution::Checkpoint, ports::CheckpointRepo, DispatchStep,
};
use linewise_providers::transport::RawProvider;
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
        let bytes = provider
            .send(task_id, request)
            .await
            .map_err(AppError::Provider)?;
        cp.step = DispatchStep::ResponsePersisted;
        cp.response_hash = Some(content_hash(&bytes));
        journal.save_response(&cp, &bytes)?; // raw first; semantic parse below
        cp
    };
    // 存在派发意图但无响应，即使可能从未送达也不猜测重发。
    if cp.step.rank() < DispatchStep::ResponsePersisted.rank() {
        return Err(AppError::Ambiguous(task_id.into()));
    }
    let bytes = journal
        .raw_response(task_id)?
        .ok_or_else(|| AppError::Invalid("missing response".into()))?;
    if cp.response_hash.as_deref() != Some(content_hash(&bytes).as_str()) {
        return Err(AppError::Invalid("response changed".into()));
    }
    let decoded = provider.decode_response(&bytes).map_err(|e| AppError::Invalid(format!("response envelope: {e}")))?;
    let parsed = serde_json::from_slice(&decoded)
        .map_err(|e| AppError::Invalid(format!("response schema: {e}")))?;
    if cp.step == DispatchStep::ResponsePersisted {
        cp.step = DispatchStep::Parsed;
        journal.save(&cp)?;
    }
    if cp.step == DispatchStep::Parsed {
        cp.step = DispatchStep::StateAdvanced;
        journal.save(&cp)?;
    }
    Ok(parsed)
}
