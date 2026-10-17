//! TXT导入组合根：本地音频准备/CTC注入，业务降级与原文规则在app。
use crate::speech::{prepare_source, SourceDecodeConfig};
use async_trait::async_trait;
use linewise_app::{
    cancellation::CancellationToken,
    contract::CommandResult,
    text_import::{LocalAlignmentRequest, ProcessTextRequest},
    App,
};
use linewise_media::{
    alignment::{parse_alignment_response, CtcAlignmentRuntime},
    checksum::file_sha256,
    process::ProcessControl,
    wav,
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    NotSentCause, ProviderError,
};
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CtcAlignmentConfig {
    pub python_executable: PathBuf,
    pub model_path: PathBuf,
    pub job_root: PathBuf,
    #[serde(default)]
    pub decode: Option<SourceDecodeConfig>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextFileRequest {
    pub idempotency_key: String,
    pub source_path: PathBuf,
    pub language: String,
    #[serde(default)]
    pub audio_path: Option<PathBuf>,
}
struct CtcProvider {
    config: CtcAlignmentConfig,
    cancel: CancellationToken,
    identity: String,
    busy: Arc<AtomicBool>,
}
struct Permit(Arc<AtomicBool>);
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
fn missing(detail: &str) -> ProviderError {
    ProviderError::NotSent {
        cause: NotSentCause::InvalidInput {
            detail: detail.into(),
        },
    }
}
pub fn ctc_provider(
    config: CtcAlignmentConfig,
    cancel: CancellationToken,
) -> Result<Arc<dyn RawProvider>, String> {
    if config.python_executable.as_os_str().is_empty()
        || config.model_path.as_os_str().is_empty()
        || config.job_root.as_os_str().is_empty()
    {
        return Err("local alignment configuration is incomplete".into());
    }
    let bytes = serde_json::to_vec(&(&config.python_executable, &config.model_path))
        .map_err(|_| "invalid alignment configuration")?;
    Ok(Arc::new(CtcProvider {
        config,
        cancel,
        identity: format!(
            "local-ctc-en-v1:{}",
            linewise_core::cachekey::content_hash(&bytes)
        ),
        busy: Arc::new(AtomicBool::new(false)),
    }))
}
#[async_trait]
impl RawProvider for CtcProvider {
    fn identity(&self) -> &str {
        &self.identity
    }
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
    }
    async fn send(&self, task_id: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let request: LocalAlignmentRequest = serde_json::from_slice(bytes)
            .map_err(|_| missing("invalid local alignment request"))?;
        if request.operation != "align_text" {
            return Err(missing("unsupported alignment operation"));
        }
        self.busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| missing("local alignment is already running"))?;
        let permit = Permit(self.busy.clone());
        let config = self.config.clone();
        let task_ref = task_id.to_owned();
        let control = ProcessControl::from_shared_cancel(self.cancel.shared_flag());
        let (tx, rx) = futures_channel::oneshot::channel();
        std::thread::Builder::new()
            .name("linewise-local-alignment".into())
            .spawn(move || {
                let _permit = permit;
                let result = (|| {
                    let hash = file_sha256(std::path::Path::new(&request.audio_path), &control)
                        .map_err(|e| {
                            if matches!(e, linewise_media::MediaError::Cancelled) {
                                ProviderError::Cancelled
                            } else {
                                missing("alignment audio cannot be read")
                            }
                        })?;
                    if hash != request.source_hash {
                        return Err(missing("alignment audio content changed"));
                    }
                    if !config.python_executable.is_file() || !config.model_path.is_file() {
                        return Err(missing("local alignment runtime/model is not installed"));
                    }
                    let runtime = CtcAlignmentRuntime {
                        python_executable: config.python_executable,
                        model_path: config.model_path,
                        job_root: config.job_root,
                    };
                    runtime
                        .align_segments_raw(
                            std::path::Path::new(&request.audio_path),
                            &request.sentences,
                            &request.language,
                            &control,
                        )
                        .map_err(|e| {
                            if matches!(e, linewise_media::MediaError::Cancelled) {
                                ProviderError::Cancelled
                            } else {
                                ProviderError::Ambiguous {
                                    task_ref: task_ref.clone(),
                                }
                            }
                        })
                })();
                let _ = tx.send(result);
            })
            .map_err(|_| missing("cannot start local alignment worker"))?;
        rx.await.map_err(|_| ProviderError::Ambiguous {
            task_ref: task_id.to_owned(),
        })?
    }
    fn decode_response_for(&self, request: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        let input: LocalAlignmentRequest =
            serde_json::from_slice(request).map_err(|_| "invalid recorded alignment request")?;
        let hash = file_sha256(
            std::path::Path::new(&input.audio_path),
            &ProcessControl::default(),
        )
        .map_err(|_| "alignment audio identity cannot be verified")?;
        if hash != input.source_hash {
            return Err("alignment audio content changed".into());
        }
        parse_alignment_response(raw, &input.sentences, &input.language)
            .map_err(|e| e.to_string())?;
        Ok(raw.to_vec())
    }
}

/// 对齐不可用/解码失败仍把真正TXT送入app保存阅读稿；输入文本本身不可读才报错。
pub async fn import_text(
    app: &mut App,
    request: TextFileRequest,
    config: Option<CtcAlignmentConfig>,
    now_ms: i64,
) -> Result<CommandResult, String> {
    app.check_cancelled().map_err(|e| e.to_string())?;
    let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
    let worker_control = control.clone();
    let source = request.source_path.clone();
    let audio = request.audio_path.clone();
    let worker_config = config.clone();
    let (tx, rx) = futures_channel::oneshot::channel();
    std::thread::Builder::new()
        .name("linewise-text-source".into())
        .spawn(move || {
            let result = (|| -> Result<_, String> {
                let mut bytes = vec![];
                std::fs::File::open(&source)
                    .map_err(|_| "text source cannot be read")?
                    .take(16 * 1024 * 1024 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| "text source cannot be read")?;
                if bytes.len() > 16 * 1024 * 1024 {
                    return Err("text source exceeds size limit".into());
                }
                let prepared = match (audio, worker_config) {
                    (Some(audio), Some(config)) => {
                        let decode = config.decode.unwrap_or(SourceDecodeConfig {
                            ffmpeg: PathBuf::new(),
                            ffprobe: None,
                            job_root: config.job_root,
                        });
                        prepare_source(&audio, &decode, &worker_control)
                            .ok()
                            .and_then(|source| {
                                let info = wav::inspect(&source.path).ok()?;
                                let hash = file_sha256(&source.path, &worker_control).ok()?;
                                Some((source.path, hash, info.duration_ms()))
                            })
                    }
                    _ => None,
                };
                Ok((bytes, prepared))
            })();
            let _ = tx.send(result);
        })
        .map_err(|_| "cannot start text source worker".to_string())?;
    let (source, prepared) = rx
        .await
        .map_err(|_| "text source worker interrupted".to_string())??;
    app.check_cancelled().map_err(|e| e.to_string())?;
    let alignment = config.and_then(|config| ctc_provider(config, app.cancellation_token()).ok());
    let (audio_path, audio_hash, audio_duration_ms) = match prepared {
        Some((path, hash, duration)) => (
            Some(path.to_string_lossy().into_owned()),
            Some(hash),
            Some(duration),
        ),
        None => (
            request
                .audio_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            None,
            None,
        ),
    };
    app.process_text(
        ProcessTextRequest {
            idempotency_key: request.idempotency_key,
            source,
            language: request.language,
            audio_path,
            audio_hash,
            audio_duration_ms,
        },
        alignment,
        now_ms,
    )
    .await
    .map_err(|e| e.to_string())
}
