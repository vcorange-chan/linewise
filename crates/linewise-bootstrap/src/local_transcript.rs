//! 系统本机推理已落盘的响应入口。Dart只传文件，不解释字幕/词戳。
use linewise_app::{audio_import::ProcessAudioRequest, contract::CommandResult, App};
use linewise_media::{
    checksum::file_sha256, process::ProcessControl, speech::parse_whisper_response, wav,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalTranscriptRequest {
    pub idempotency_key: String,
    pub pcm_path: PathBuf,
    pub source_path: Option<PathBuf>,
    pub language: String,
    pub raw_response_path: PathBuf,
    pub model_path: PathBuf,
}
struct LocalResponse {
    identity: String,
    bytes: Vec<u8>,
}
#[async_trait::async_trait]
impl RawProvider for LocalResponse {
    fn identity(&self) -> &str {
        &self.identity
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        Ok(self.bytes.clone())
    }
    fn decode_response(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        serde_json::to_vec(&parse_whisper_response(raw).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())
    }
}
pub async fn import_local_transcript(
    app: &mut App,
    request: LocalTranscriptRequest,
    now: i64,
) -> Result<CommandResult, String> {
    app.check_cancelled().map_err(|e| e.to_string())?;
    if !linewise_core::execution::valid_request_id(&request.idempotency_key) {
        return Err("request UUID v7 required".into());
    }
    let mut accepted = crate::file_commands::accept(
        app,
        &request.idempotency_key,
        (
            linewise_core::processing_queue::ProcessingOperation::LocalTranscript,
            "import_local_transcript",
        ),
        &request,
        &(),
        now,
    )?;
    if let Some(result) = accepted.result.take() {
        return Ok(result);
    }
    let token = app.cancellation_token();
    let mut input = request.clone();
    let (tx, rx) = futures_channel::oneshot::channel();
    std::thread::spawn(move || {
        let result = (|| -> Result<_, String> {
            let control = ProcessControl::from_shared_cancel(token.shared_flag());
            input.pcm_path = accepted
                .capture("pcm", Some(&input.pcm_path), None, &control)?
                .ok_or("PCM input missing")?;
            input.source_path =
                accepted.capture("origin", input.source_path.as_deref(), None, &control)?;
            input.raw_response_path = accepted
                .capture(
                    "response",
                    Some(&input.raw_response_path),
                    Some(16 * 1024 * 1024),
                    &control,
                )?
                .ok_or("speech response input missing")?;
            let info = wav::inspect(&input.pcm_path).map_err(|e| e.to_string())?;
            if info.duration_ms() == 0 || info.duration_ms() > 14_400_000 {
                return Err("audio must be at most four hours".into());
            }
            let pcm_hash = file_sha256(&input.pcm_path, &control).map_err(|e| e.to_string())?;
            let origin_hash = input
                .source_path
                .as_ref()
                .map(|path| file_sha256(path, &control).map_err(|e| e.to_string()))
                .transpose()?;
            let model_hash = file_sha256(&input.model_path, &control).map_err(|e| e.to_string())?;
            if std::fs::metadata(&input.raw_response_path)
                .map_err(|e| e.to_string())?
                .len()
                > 16 * 1024 * 1024
            {
                return Err("local speech response too large".into());
            }
            let bytes = std::fs::read(&input.raw_response_path).map_err(|e| e.to_string())?;
            Ok((
                accepted,
                input.pcm_path,
                pcm_hash,
                origin_hash,
                model_hash,
                bytes,
                info.duration_ms(),
            ))
        })();
        let _ = tx.send(result);
    });
    let (mut accepted, owned_pcm, pcm_hash, origin_hash, model_hash, bytes, duration) =
        rx.await
            .map_err(|_| "local speech import worker interrupted".to_string())??;
    app.check_cancelled().map_err(|e| e.to_string())?;
    let _binding = accepted.bind(app)?;
    let provider = Arc::new(LocalResponse {
        identity: format!("android-whisper-cpp-v1:{model_hash}"),
        bytes,
    });
    app.process_saved_transcript(
        ProcessAudioRequest {
            idempotency_key: request.idempotency_key,
            audio_path: owned_pcm.to_string_lossy().into_owned(),
            source_hash: pcm_hash,
            origin_hash,
            language: request.language,
            media_duration_ms: duration,
        },
        provider,
        now,
    )
    .await
    .map_err(|e| e.to_string())
}
