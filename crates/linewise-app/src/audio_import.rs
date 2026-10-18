//! 音频制课只增加ASR取证步骤；切句与材料存储复用字幕链。
use crate::{
    contract::{CommandResult, Event},
    App, AppError,
};
use linewise_core::{
    cachekey::content_hash, execution::valid_request_id, ports::IdemBegin, Stage, Subtitle,
};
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
    /// 原视频/压缩音频身份；source_hash始终是实际ASR读取的PCM摘要。
    #[serde(default)]
    pub origin_hash: Option<String>,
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
        self.process_audio_with_completion(request, asr, now_ms, |_, _| Ok(()))
            .await
    }
    /// Complete the local media tail before publishing the business receipt.
    /// A failed tail preserves the material and recorded provider responses.
    pub async fn process_audio_with_completion<F>(
        &mut self,
        request: ProcessAudioRequest,
        asr: Arc<dyn RawProvider>,
        now_ms: i64,
        complete: F,
    ) -> Result<CommandResult, AppError>
    where
        F: FnOnce(&App, &CommandResult) -> Result<(), AppError>,
    {
        self.process_audio_for_operation(
            request,
            asr,
            linewise_core::processing_queue::ProcessingOperation::AudioPcm,
            now_ms,
            complete,
        )
        .await
    }
    /// Import an already recorded response without depending on a configured
    /// file-ASR service. Fingerprints and provider task bytes remain unchanged.
    pub async fn process_saved_transcript(
        &mut self,
        request: ProcessAudioRequest,
        response: Arc<dyn RawProvider>,
        now_ms: i64,
    ) -> Result<CommandResult, AppError> {
        self.process_audio_for_operation(
            request,
            response,
            linewise_core::processing_queue::ProcessingOperation::LocalTranscript,
            now_ms,
            |_, _| Ok(()),
        )
        .await
    }
    async fn process_audio_for_operation<F>(
        &mut self,
        request: ProcessAudioRequest,
        asr: Arc<dyn RawProvider>,
        operation: linewise_core::processing_queue::ProcessingOperation,
        now_ms: i64,
        complete: F,
    ) -> Result<CommandResult, AppError>
    where
        F: FnOnce(&App, &CommandResult) -> Result<(), AppError>,
    {
        self.check_cancelled()?;
        let asr = crate::cancellation::guard_provider(asr, self.cancellation_token());
        if !valid_request_id(&request.idempotency_key) {
            return Err(AppError::Invalid("request UUID v7 required".into()));
        }
        if request.audio_path.is_empty()
            || request.language.is_empty()
            || request.source_hash.len() != 64
            || !request.source_hash.bytes().all(|b| b.is_ascii_hexdigit())
            || request.origin_hash.as_ref().is_some_and(|hash| {
                hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            })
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
            #[serde(skip_serializing_if = "Option::is_none")]
            audio_hash: Option<&'a str>,
        }
        let material_hash = request
            .origin_hash
            .as_deref()
            .unwrap_or(&request.source_hash);
        let identity = serde_json::to_vec(&Input {
            processing_version: 1,
            source_hash: material_hash,
            language: &request.language,
            duration_ms: request.media_duration_ms,
            asr_identity: asr.identity(),
            audio_hash: request
                .origin_hash
                .as_ref()
                .map(|_| request.source_hash.as_str()),
        })
        .map_err(|e| AppError::Invalid(e.to_string()))?;
        let fingerprint = content_hash(&identity);
        if let IdemBegin::Replayed(bytes) =
            self.begin_import_command(&request.idempotency_key, &fingerprint, operation, now_ms)?
        {
            return serde_json::from_slice(&bytes).map_err(|e| AppError::Invalid(e.to_string()));
        }
        self.emit(Event::ImportStarted)?;
        if let Some(existing) = self.material(material_hash)? {
            if existing.processing_fingerprint != fingerprint {
                return Err(AppError::Invalid(
                    "processing options differ; explicit reprocessing required".into(),
                ));
            }
            let result = CommandResult {
                material_id: material_hash.into(),
                sentence_count: existing.sentences.len(),
            };
            complete(self, &result)?;
            self.finish(&request.idempotency_key, &fingerprint, &result)?;
            return Ok(result);
        }
        self.emit(Event::TaskStageChanged {
            stage: Stage::Asr,
            percent: 0,
        })?;
        let bytes = serde_json::to_vec(&LocalAsrRequest {
            operation: "transcribe_audio".into(),
            audio_path: request.audio_path,
            source_hash: request.source_hash.clone(),
            language: request.language.clone(),
        })
        .map_err(|e| AppError::Invalid(e.to_string()))?;
        // decoder只在executor完成原始响应事务与摘要校验后执行。
        self.check_cancelled()?;
        let mut raw: Subtitle =
            crate::local_provider::execute_local(&*self.stores.checkpoints, &*asr, &bytes).await?;
        self.check_cancelled()?;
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
        })?;
        let result = self
            .group_and_store(material_hash, &fingerprint, raw.clone(), raw)
            .await?;
        complete(self, &result)?;
        self.finish(&request.idempotency_key, &fingerprint, &result)?;
        Ok(result)
    }
}
