//! 音频制课只增加ASR取证步骤；切句与材料存储复用字幕链。
use crate::{
    contract::{CommandResult, Event},
    executor, App, AppError,
};
use linewise_core::{cachekey::content_hash, execution::valid_request_id, Stage, Subtitle};
use linewise_providers::transport::RawProvider;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// 文件hash/长度由本地媒体组合根计算；不是UI猜测的时长/文件名去重。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessAudioRequest {
    pub idempotency_key: String,
    pub audio_path: String,
    pub source_hash: String,
    pub language: String,
    pub media_duration_ms: u64,
}
/// adapter输入单源；path只用于本地运行时，不发送给云LLM。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalAsrRequest {
    pub operation: String,
    pub audio_path: String,
    pub source_hash: String,
    pub language: String,
}
impl App {
    pub async fn process_audio(
        &mut self,
        request: ProcessAudioRequest,
        asr: Arc<dyn RawProvider>,
        now_ms: i64,
    ) -> Result<CommandResult, AppError> {
        if !valid_request_id(&request.idempotency_key) {
            return Err(AppError::Invalid("request UUID v7 required".into()));
        }
        if request.audio_path.is_empty()
            || request.language.is_empty()
            || request.source_hash.len() != 64
            || !request.source_hash.bytes().all(|b| b.is_ascii_hexdigit())
            || request.media_duration_ms == 0
            || request.media_duration_ms > 14_400_000
        {
            return Err(AppError::Invalid(
                "invalid local audio identity, language or duration".into(),
            ));
        }
        #[derive(Serialize)]
        struct Input<'a> {
            processing_version: u32,
            source_hash: &'a str,
            language: &'a str,
            duration_ms: u64,
            asr_identity: &'a str,
        }
        let identity = serde_json::to_vec(&Input {
            processing_version: 1,
            source_hash: &request.source_hash,
            language: &request.language,
            duration_ms: request.media_duration_ms,
            asr_identity: asr.identity(),
        })
        .map_err(|e| AppError::Invalid(e.to_string()))?;
        let fingerprint = content_hash(&identity);
        if let Some(result) = self.begin_import(
            &request.idempotency_key,
            &fingerprint,
            &request.source_hash,
            now_ms,
        )? {
            return Ok(result);
        }
        self.emit(Event::TaskStageChanged {
            stage: Stage::Asr,
            percent: 0,
        });
        let bytes = serde_json::to_vec(&LocalAsrRequest {
            operation: "transcribe_audio".into(),
            audio_path: request.audio_path,
            source_hash: request.source_hash.clone(),
            language: request.language.clone(),
        })
        .map_err(|e| AppError::Invalid(e.to_string()))?;
        let task_id =
            content_hash(format!("{}:{}", asr.identity(), content_hash(&bytes)).as_bytes());
        // decoder只在executor完成原始响应事务与摘要校验后执行。
        let mut raw: Subtitle =
            executor::execute(&*self.stores.checkpoints, &*asr, &task_id, &bytes).await?;
        if raw.lang.split('-').next() != request.language.split('-').next() {
            return Err(AppError::Invalid(
                "speech language does not match requested language".into(),
            ));
        }
        if raw.cues.is_empty()
            || raw
                .cues
                .iter()
                .any(|cue| cue.end_ms > request.media_duration_ms)
        {
            return Err(AppError::Invalid(
                "speech response is empty or exceeds audio duration".into(),
            ));
        }
        raw.lang = request.language;
        self.emit(Event::TaskStageChanged {
            stage: Stage::Asr,
            percent: 100,
        });
        let result = self
            .group_and_store(&request.source_hash, &fingerprint, raw.clone(), raw)
            .await?;
        self.finish(&request.idempotency_key, &fingerprint, &result)?;
        Ok(result)
    }
}
