//! 桌面本地ASR组合根。无启动推理/下载；app保存原件后再解析词戳。
use async_trait::async_trait;
use linewise_app::{
    audio_import::{LocalAsrRequest, ProcessAudioRequest},
    contract::CommandResult,
    App,
};
use linewise_media::{
    checksum::file_sha256,
    process::ProcessControl,
    speech::{parse_whisper_response, LocalSpeechRuntime, WhisperPythonRuntime},
    wav,
};
use linewise_providers::{transport::RawProvider, NotSentCause, ProviderError};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WhisperConfig {
    pub executable: PathBuf,
    pub ffmpeg: PathBuf,
    pub model_dir: PathBuf,
    pub model: String,
    pub job_root: PathBuf,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioFileRequest {
    pub idempotency_key: String,
    pub pcm_path: PathBuf,
    pub language: String,
}
pub fn whisper_provider(config: WhisperConfig) -> Result<Arc<dyn RawProvider>, String> {
    if config.model.is_empty()
        || config.model.contains(['/', '\\'])
        || config.executable.as_os_str().is_empty()
        || config.ffmpeg.as_os_str().is_empty()
        || config.model_dir.as_os_str().is_empty()
        || config.job_root.as_os_str().is_empty()
    {
        return Err("invalid local speech configuration".into());
    }
    let identity_bytes = serde_json::to_vec(&(
        &config.executable,
        &config.ffmpeg,
        &config.model_dir,
        &config.model,
    ))
    .map_err(|_| "invalid local speech configuration")?;
    let identity = format!(
        "local-whisper-python-v1:{}",
        linewise_core::cachekey::content_hash(&identity_bytes)
    );
    Ok(Arc::new(WhisperProvider {
        config,
        identity,
        busy: Arc::new(AtomicBool::new(false)),
    }))
}
struct WhisperProvider {
    config: WhisperConfig,
    identity: String,
    busy: Arc<AtomicBool>,
}
struct Permit(Arc<AtomicBool>);
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
fn not_sent(detail: &str) -> ProviderError {
    ProviderError::NotSent {
        cause: NotSentCause::InvalidInput {
            detail: detail.into(),
        },
    }
}
#[async_trait]
impl RawProvider for WhisperProvider {
    fn identity(&self) -> &str {
        &self.identity
    }
    async fn send(&self, task_id: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let input: LocalAsrRequest = serde_json::from_slice(request)
            .map_err(|_| not_sent("invalid local speech request"))?;
        if input.operation != "transcribe_audio" {
            return Err(not_sent("unsupported local speech operation"));
        }
        self.busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| ProviderError::NotSent {
                cause: NotSentCause::TransportBeforeSend {
                    detail: "local speech engine is busy; inference was not started".into(),
                },
            })?;
        let permit = Permit(self.busy.clone());
        let config = self.config.clone();
        let task = task_id.to_string();
        let interrupted = task.clone();
        let (tx, rx) = futures_channel::oneshot::channel();
        std::thread::Builder::new()
            .name("linewise-local-speech".into())
            .spawn(move || {
                let _permit = permit;
                let result = transcribe(&config, &input, &task);
                let _ = tx.send(result);
            })
            .map_err(|_| ProviderError::NotSent {
                cause: NotSentCause::TransportBeforeSend {
                    detail: "cannot start local speech worker".into(),
                },
            })?;
        rx.await.map_err(|_| ProviderError::Ambiguous {
            task_ref: interrupted,
        })?
    }
    fn decode_response(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        let subtitle = parse_whisper_response(raw).map_err(|e| e.to_string())?;
        serde_json::to_vec(&subtitle).map_err(|_| "cannot decode local speech response".into())
    }
}
fn transcribe(
    config: &WhisperConfig,
    input: &LocalAsrRequest,
    task_id: &str,
) -> Result<Vec<u8>, ProviderError> {
    let control = ProcessControl::default();
    let path = Path::new(&input.audio_path);
    let hash =
        file_sha256(path, &control).map_err(|_| not_sent("local audio file cannot be read"))?;
    if hash != input.source_hash {
        return Err(not_sent("local audio content changed"));
    }
    if !config.executable.is_file()
        || !config.ffmpeg.is_file()
        || !config
            .model_dir
            .join(format!("{}.pt", config.model))
            .is_file()
    {
        return Err(not_sent(
            "install and configure the local speech runtime and model",
        ));
    }
    std::fs::create_dir_all(&config.job_root)
        .map_err(|_| not_sent("local speech working directory cannot be created"))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| not_sent("system clock cannot create local speech job"))?
        .as_nanos();
    let job = config.job_root.join(format!(
        "{}-{stamp}",
        linewise_core::cachekey::content_hash(task_id.as_bytes())
    ));
    let runtime = WhisperPythonRuntime {
        executable: config.executable.clone(),
        ffmpeg: config.ffmpeg.clone(),
        model_dir: config.model_dir.clone(),
        model: config.model.clone(),
    };
    let language = input.language.split('-').next().unwrap_or(&input.language);
    let result = runtime
        .transcribe_raw(path, language, &job, &control)
        .map_err(|error| match error {
            linewise_media::MediaError::Cancelled => ProviderError::Cancelled,
            _ => ProviderError::Ambiguous {
                task_ref: task_id.into(),
            },
        });
    // 只清理本次唯一job下的已知JSON和空目录；不递归删除用户目录。
    if let Some(stem) = path.file_stem() {
        let mut name = stem.to_os_string();
        name.push(".json");
        let _ = std::fs::remove_file(job.join(name));
    }
    let _ = std::fs::remove_dir(&job);
    let raw = result?;
    if file_sha256(path, &control).map_err(|_| ProviderError::Ambiguous {
        task_ref: task_id.into(),
    })? != input.source_hash
    {
        return Err(ProviderError::Ambiguous {
            task_ref: task_id.into(),
        });
    }
    Ok(raw)
}

/// 入口接收本地抽轨后的PCM；长文件流式hash，进度读取不受此worker阻塞。
pub async fn process_audio(
    app: &mut App,
    request: AudioFileRequest,
    asr: Arc<dyn RawProvider>,
    now_ms: i64,
) -> Result<CommandResult, String> {
    let (tx, rx) = futures_channel::oneshot::channel();
    let source = request.pcm_path;
    std::thread::Builder::new()
        .name("linewise-audio-identity".into())
        .spawn(move || {
            let result: Result<(PathBuf, String, u64), String> = (|| {
                let path = std::fs::canonicalize(&source)
                    .map_err(|_| "local PCM file cannot be read".to_string())?;
                let info = wav::inspect(&path).map_err(|e| e.to_string())?;
                let duration = info.duration_ms();
                if duration == 0 || duration > 14_400_000 {
                    return Err("audio must be at most four hours".into());
                }
                let hash =
                    file_sha256(&path, &ProcessControl::default()).map_err(|e| e.to_string())?;
                Ok((path, hash, duration))
            })();
            let _ = tx.send(result);
        })
        .map_err(|_| "cannot start audio identity worker".to_string())?;
    let (path, source_hash, media_duration_ms) = rx
        .await
        .map_err(|_| "audio identity worker interrupted".to_string())??;
    app.process_audio(
        ProcessAudioRequest {
            idempotency_key: request.idempotency_key,
            audio_path: path.to_string_lossy().into_owned(),
            source_hash,
            language: request.language,
            media_duration_ms,
        },
        asr,
        now_ms,
    )
    .await
    .map_err(|e| e.to_string())
}
