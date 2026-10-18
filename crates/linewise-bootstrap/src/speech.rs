//! 桌面本地ASR组合根。无启动推理/下载；app保存原件后再解析词戳。
use async_trait::async_trait;
use linewise_app::{
    audio_import::{LocalAsrRequest, ProcessAudioRequest},
    cancellation::CancellationToken,
    contract::CommandResult,
    App, AppError,
};
use linewise_media::{
    checksum::file_sha256,
    process::ProcessControl,
    speech::{parse_whisper_response, LocalSpeechRuntime, WhisperPythonRuntime},
    wav,
};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    NotSentCause, ProviderError,
};
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceManifest {
    version: u32,
    source_hash: String,
    pcm_hash: String,
    duration_ms: u64,
}
pub(crate) struct PreparedSource {
    pub(crate) path: PathBuf,
    pub(crate) origin_hash: Option<String>,
}
/// 音频解码与Whisper模型配置独立，TXT对齐和ASR共用稳定派生文件。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceDecodeConfig {
    pub ffmpeg: PathBuf,
    pub ffprobe: Option<PathBuf>,
    pub job_root: PathBuf,
}
impl From<&WhisperConfig> for SourceDecodeConfig {
    fn from(config: &WhisperConfig) -> Self {
        Self {
            ffmpeg: config.ffmpeg.clone(),
            ffprobe: config.ffprobe_path.clone(),
            job_root: config.job_root.clone(),
        }
    }
}

/// 无字幕视频/MP3入口先在本地抽轨，再进入同一个ASR/分组链。
/// source_path与pcm_path为同一JSON字段的兼容别名，Flutter不负责FFmpeg规则。
pub(crate) async fn process_source_file_with_provider_typed(
    app: &mut App,
    request: AudioFileRequest,
    config: WhisperConfig,
    asr: Arc<dyn RawProvider>,
    now_ms: i64,
) -> Result<CommandResult, AppError> {
    app.check_cancelled()?;
    if !linewise_core::execution::valid_request_id(&request.idempotency_key) {
        return Err(AppError::Invalid("request UUID v7 required".into()));
    }
    let mut accepted = crate::file_commands::accept(
        app,
        &request.idempotency_key,
        (
            linewise_core::processing_queue::ProcessingOperation::AudioSource,
            "process_source_file",
        ),
        &request,
        &config,
        now_ms,
    )
    .map_err(AppError::Invalid)?;
    if let Some(result) = accepted.result.take() {
        return Ok(result);
    }
    let cancel = app.cancellation_token();
    let control = ProcessControl::from_shared_cancel(cancel.shared_flag());
    let source = request.pcm_path.clone();
    let decode_config = SourceDecodeConfig::from(&config);
    let (tx, rx) = futures_channel::oneshot::channel();
    std::thread::Builder::new()
        .name("linewise-source-decode".into())
        .spawn(move || {
            let result = (|| {
                let owned = accepted
                    .capture("source", Some(&source), None, &control)?
                    .ok_or("source input missing")?;
                let prepared = prepare_source(&owned, &decode_config, &control)?;
                Ok::<_, String>((accepted, prepared))
            })();
            let _ = tx.send(result);
        })
        .map_err(|_| AppError::Invalid("cannot start media decoding worker".into()))?;
    let (mut accepted, prepared) = rx
        .await
        .map_err(|_| AppError::Invalid("media decoding worker interrupted".into()))?
        .map_err(AppError::Invalid)?;
    let _binding = accepted.bind(app).map_err(AppError::Invalid)?;
    process_audio_with_origin_typed(
        app,
        AudioFileRequest {
            pcm_path: prepared.path,
            ..request
        },
        asr,
        now_ms,
        prepared.origin_hash,
    )
    .await
}
pub(crate) fn prepare_source(
    source: &Path,
    config: &SourceDecodeConfig,
    control: &ProcessControl,
) -> Result<PreparedSource, String> {
    use linewise_media::runtime::{FfmpegRuntime, MediaRuntime};
    let error = |e: std::io::Error| e.to_string();
    if control.is_cancelled() {
        return Err("media operation cancelled".into());
    }
    let source = std::fs::canonicalize(source).map_err(error)?;
    if let Ok(info) = wav::inspect(&source) {
        if info.duration_ms() == 0 || info.duration_ms() > 14_400_000 {
            return Err("audio must be at most four hours".into());
        }
        return Ok(PreparedSource {
            path: source,
            origin_hash: None,
        });
    }
    let source_hash = file_sha256(&source, control).map_err(|e| e.to_string())?;
    let root = config.job_root.join("imports");
    std::fs::create_dir_all(&root).map_err(error)?;
    let root = std::fs::canonicalize(root).map_err(error)?;
    let directory = root.join(&source_hash);
    std::fs::create_dir_all(&directory).map_err(error)?;
    let directory = std::fs::canonicalize(directory).map_err(error)?;
    if !directory.starts_with(&root) {
        return Err("media cache directory escaped configured working root".into());
    }
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("decode.lock"))
        .map_err(error)?;
    // OS文件锁随进程退出释放，不会留下“崩溃后的永久busy”状态。
    crate::file_lock::try_lock_exclusive(&lock).map_err(|error| {
        if error.kind() == std::io::ErrorKind::WouldBlock {
            "this media source is already being decoded".to_owned()
        } else {
            format!("media cache lock unavailable: {error}")
        }
    })?;
    let pcm = directory.join("decoded.wav");
    let manifest = directory.join("source.json");
    let verified = valid_source_cache(&pcm, &manifest, &source_hash, control);
    if !verified {
        if let Some(code) = missing_decode_tool(config) {
            return Err(code.into());
        }
        let ffprobe = config
            .ffprobe
            .as_ref()
            .ok_or("configure ffprobe before importing video or compressed audio")?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let partial = directory.join(format!("decode-{}-{stamp}.partial.wav", std::process::id()));
        let runtime = FfmpegRuntime {
            ffmpeg: config.ffmpeg.clone(),
            ffprobe: ffprobe.clone(),
        };
        let info = runtime
            .extract_pcm(&source, &partial, control)
            .map_err(|e| e.to_string())?;
        let result = (|| -> Result<(), String> {
            if file_sha256(&source, control).map_err(|e| e.to_string())? != source_hash {
                return Err("source media changed while decoding".into());
            }
            let pcm_hash = file_sha256(&partial, control).map_err(|e| e.to_string())?;
            std::fs::OpenOptions::new()
                .write(true)
                .open(&partial)
                .map_err(error)?
                .sync_all()
                .map_err(error)?;
            let stored = SourceManifest {
                version: 1,
                source_hash: source_hash.clone(),
                pcm_hash,
                duration_ms: info.duration_ms(),
            };
            let pending_manifest = directory.join(format!(
                "source-{}-{stamp}.partial.json",
                std::process::id()
            ));
            let mut output = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&pending_manifest)
                .map_err(error)?;
            output
                .write_all(&serde_json::to_vec(&stored).map_err(|e| e.to_string())?)
                .map_err(error)?;
            output.sync_all().map_err(error)?;
            drop(output);
            // 无效/中断缓存保留作隔离件，不把无manifest文件当作已完成解码。
            if pcm.exists() {
                std::fs::rename(&pcm, directory.join(format!("unverified-{stamp}.wav")))
                    .map_err(error)?;
            }
            if manifest.exists() {
                std::fs::rename(
                    &manifest,
                    directory.join(format!("unverified-{stamp}.json")),
                )
                .map_err(error)?;
            }
            std::fs::rename(&partial, &pcm).map_err(error)?;
            std::fs::rename(&pending_manifest, &manifest).map_err(error)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&partial);
        }
        result?;
    }
    drop(lock);
    Ok(PreparedSource {
        path: pcm,
        origin_hash: Some(source_hash),
    })
}

fn missing_decode_tool(config: &SourceDecodeConfig) -> Option<&'static str> {
    if config.ffmpeg.as_os_str().is_empty() {
        Some("media.ffmpeg_not_configured")
    } else if config
        .ffprobe
        .as_ref()
        .is_none_or(|path| path.as_os_str().is_empty())
    {
        Some("media.ffprobe_not_configured")
    } else {
        None
    }
}

/// The worker and admission use the same existing cache evidence. File hashes,
/// duration and version remain mandatory; mere file presence is not a cache hit.
fn valid_source_cache(
    pcm: &Path,
    manifest: &Path,
    source_hash: &str,
    control: &ProcessControl,
) -> bool {
    (|| -> Option<()> {
        if std::fs::metadata(manifest).ok()?.len() > 4096 {
            return None;
        }
        let stored: SourceManifest =
            serde_json::from_slice(&std::fs::read(manifest).ok()?).ok()?;
        if stored.version != 1 || stored.source_hash != source_hash {
            return None;
        }
        let info = wav::inspect(pcm).ok()?;
        if info.duration_ms() == 0
            || info.duration_ms() > 14_400_000
            || info.duration_ms() != stored.duration_ms
            || file_sha256(pcm, control).ok()? != stored.pcm_hash
        {
            return None;
        }
        Some(())
    })()
    .is_some()
}

/// Only a fresh Windows source admission needs this structural check. Known
/// PCM and verified decoded output need no executable. It never launches tools,
/// inspects model configuration or contacts a speech/text service.
#[cfg(windows)]
pub(crate) fn validate_source_decode_configuration(
    source: &Path,
    source_hash: &str,
    config: &SourceDecodeConfig,
    control: &ProcessControl,
) -> Result<(), String> {
    let Some(code) = missing_decode_tool(config) else {
        return Ok(());
    };
    if wav::inspect(source).is_ok() {
        return Ok(());
    }
    let directory = config.job_root.join("imports").join(source_hash);
    if valid_source_cache(
        &directory.join("decoded.wav"),
        &directory.join("source.json"),
        source_hash,
        control,
    ) {
        return Ok(());
    }
    Err(code.into())
}

#[cfg(test)]
mod source_tests {
    use super::*;
    #[test]
    #[ignore = "requires explicit installed FFmpeg/ffprobe and PCM fixture"]
    fn actual_source_decode_keeps_identity_stable_and_recovers_uncommitted_cache() {
        let ffmpeg: PathBuf = std::env::var_os("LINEWISE_FFMPEG").unwrap().into();
        let ffprobe: PathBuf = std::env::var_os("LINEWISE_FFPROBE").unwrap().into();
        let fixture: PathBuf = std::env::var_os("LINEWISE_SPEECH_FIXTURE").unwrap().into();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../target/source-decode-tests/{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let config = WhisperConfig {
            executable: "unused-whisper.exe".into(),
            ffmpeg: ffmpeg.clone(),
            ffprobe_path: Some(ffprobe),
            model_dir: "unused-model".into(),
            model: "small".into(),
            job_root: root.join("jobs"),
        };
        for format in ["mp3", "mp4"] {
            let input = root.join(format!("source.{format}"));
            let mut command = std::process::Command::new(&ffmpeg);
            command.args(["-nostdin", "-v", "error"]);
            if format == "mp4" {
                command.args(["-f", "lavfi", "-i", "color=c=black:s=32x32:r=10"]);
            }
            command.arg("-i").arg(&fixture);
            if format == "mp4" {
                command.args([
                    "-map",
                    "0:v:0",
                    "-map",
                    "1:a:0",
                    "-c:v",
                    "mpeg4",
                    "-c:a",
                    "aac",
                    "-shortest",
                ]);
            } else {
                command.args(["-c:a", "libmp3lame"]);
            }
            let output = command.arg(&input).output().unwrap();
            assert!(output.status.success(), "fixture generation failed");
            let control = ProcessControl::default();
            let source_hash = file_sha256(&input, &control).unwrap();
            let decode_config = SourceDecodeConfig::from(&config);
            let first = prepare_source(&input, &decode_config, &control).unwrap();
            assert_eq!(first.origin_hash.as_deref(), Some(source_hash.as_str()));
            let pcm_hash = file_sha256(&first.path, &control).unwrap();
            assert_ne!(pcm_hash, source_hash);
            assert!(wav::inspect(&first.path).unwrap().duration_ms() > 1000);
            let moved = root.join(format!("renamed.{format}"));
            std::fs::rename(&input, &moved).unwrap();
            let second = prepare_source(&moved, &decode_config, &control).unwrap();
            assert_eq!(first.path, second.path);
            assert_eq!(file_sha256(&second.path, &control).unwrap(), pcm_hash);
            // 模拟PCM已落盘但manifest事务尚未完成时中断；必须重建而非猜测已完成。
            let manifest = first.path.parent().unwrap().join("source.json");
            std::fs::remove_file(&manifest).unwrap();
            let third = prepare_source(&moved, &decode_config, &control).unwrap();
            assert_eq!(third.path, first.path);
            assert_eq!(file_sha256(&third.path, &control).unwrap(), pcm_hash);
            assert_eq!(file_sha256(&moved, &control).unwrap(), source_hash);
            assert!(manifest.is_file());
            assert!(first.path.parent().unwrap().read_dir().unwrap().any(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("unverified-")));
        }
    }
    #[test]
    fn source_path_alias_and_old_whisper_configuration_remain_compatible() {
        let input: AudioFileRequest = serde_json::from_value(
            serde_json::json!({"idempotency_key":"key","source_path":"movie.mp4","language":"en"}),
        )
        .unwrap();
        assert_eq!(input.pcm_path, PathBuf::from("movie.mp4"));
        let config:WhisperConfig=serde_json::from_value(serde_json::json!({"executable":"whisper.exe","ffmpeg":"ffmpeg.exe","model_dir":"models","model":"small","job_root":"jobs"})).unwrap();
        assert_eq!(config.ffprobe_path, None);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WhisperConfig {
    pub executable: PathBuf,
    pub ffmpeg: PathBuf,
    #[serde(default)]
    pub ffprobe_path: Option<PathBuf>,
    pub model_dir: PathBuf,
    pub model: String,
    pub job_root: PathBuf,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioFileRequest {
    pub idempotency_key: String,
    #[serde(alias = "source_path")]
    pub pcm_path: PathBuf,
    pub language: String,
}
pub fn whisper_provider(config: WhisperConfig) -> Result<Arc<dyn RawProvider>, String> {
    whisper_provider_with_cancel(config, CancellationToken::default())
}
pub fn whisper_provider_with_cancel(
    config: WhisperConfig,
    cancellation: CancellationToken,
) -> Result<Arc<dyn RawProvider>, String> {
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
        cancellation,
    }))
}
struct WhisperProvider {
    config: WhisperConfig,
    identity: String,
    busy: Arc<AtomicBool>,
    cancellation: CancellationToken,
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
    fn capability(&self) -> DispatchCapability {
        DispatchCapability::LocalReadOnly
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
        let cancellation = self.cancellation.clone();
        let task = task_id.to_string();
        let interrupted = task.clone();
        let (tx, rx) = futures_channel::oneshot::channel();
        std::thread::Builder::new()
            .name("linewise-local-speech".into())
            .spawn(move || {
                let _permit = permit;
                let result = transcribe(&config, &input, &task, &cancellation);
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
    fn decode_response_for(&self, request: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        let input: LocalAsrRequest =
            serde_json::from_slice(request).map_err(|_| "invalid saved local speech request")?;
        // 完整raw已保存，即使取消也先验证/保留原件，不把其丢回未知结果。
        let hash = file_sha256(Path::new(&input.audio_path), &ProcessControl::default())
            .map_err(|_| "local audio cannot be verified after inference")?;
        if hash != input.source_hash {
            return Err("local audio content changed during inference".into());
        }
        self.decode_response(raw)
    }
}
fn transcribe(
    config: &WhisperConfig,
    input: &LocalAsrRequest,
    task_id: &str,
    cancellation: &CancellationToken,
) -> Result<Vec<u8>, ProviderError> {
    let control = ProcessControl::from_shared_cancel(cancellation.shared_flag());
    let path = Path::new(&input.audio_path);
    let hash = file_sha256(path, &control).map_err(|error| {
        if matches!(error, linewise_media::MediaError::Cancelled) {
            ProviderError::Cancelled
        } else {
            not_sent("local audio file cannot be read")
        }
    })?;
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
    Ok(raw)
}

/// 入口接收本地抽轨后的PCM；长文件流式hash，进度读取不受此worker阻塞。
pub async fn process_audio(
    app: &mut App,
    request: AudioFileRequest,
    asr: Arc<dyn RawProvider>,
    now_ms: i64,
) -> Result<CommandResult, String> {
    process_audio_typed(app, request, asr, now_ms)
        .await
        .map_err(|e| e.to_string())
}
pub async fn process_audio_typed(
    app: &mut App,
    request: AudioFileRequest,
    asr: Arc<dyn RawProvider>,
    now_ms: i64,
) -> Result<CommandResult, AppError> {
    app.check_cancelled()?;
    let mut accepted = crate::file_commands::accept(
        app,
        &request.idempotency_key,
        (
            linewise_core::processing_queue::ProcessingOperation::AudioPcm,
            "process_pcm_audio",
        ),
        &request,
        &asr.identity(),
        now_ms,
    )
    .map_err(AppError::Invalid)?;
    if let Some(result) = accepted.result.take() {
        return Ok(result);
    }
    let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
    let source = request.pcm_path.clone();
    let (tx, rx) = futures_channel::oneshot::channel();
    std::thread::Builder::new()
        .name("linewise-pcm-accept".into())
        .spawn(move || {
            let result = (|| {
                let owned = accepted
                    .capture("source", Some(&source), None, &control)?
                    .ok_or("source input missing")?;
                Ok::<_, String>((accepted, owned))
            })();
            let _ = tx.send(result);
        })
        .map_err(|_| AppError::Invalid("cannot start PCM acceptance worker".into()))?;
    let (mut accepted, owned) = rx
        .await
        .map_err(|_| AppError::Invalid("PCM acceptance worker interrupted".into()))?
        .map_err(AppError::Invalid)?;
    let _binding = accepted.bind(app).map_err(AppError::Invalid)?;
    process_audio_with_origin_typed(
        app,
        AudioFileRequest {
            pcm_path: owned,
            ..request
        },
        asr,
        now_ms,
        None,
    )
    .await
}
pub(crate) async fn process_audio_with_origin_typed(
    app: &mut App,
    request: AudioFileRequest,
    asr: Arc<dyn RawProvider>,
    now_ms: i64,
    origin_hash: Option<String>,
) -> Result<CommandResult, AppError> {
    app.check_cancelled()?;
    let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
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
                let hash = file_sha256(&path, &control).map_err(|e| e.to_string())?;
                Ok((path, hash, duration))
            })();
            let _ = tx.send(result);
        })
        .map_err(|_| AppError::Invalid("cannot start audio identity worker".into()))?;
    let (path, source_hash, media_duration_ms) = rx
        .await
        .map_err(|_| AppError::Invalid("audio identity worker interrupted".into()))?
        .map_err(AppError::Invalid)?;
    app.process_audio(
        ProcessAudioRequest {
            idempotency_key: request.idempotency_key,
            audio_path: path.to_string_lossy().into_owned(),
            source_hash,
            origin_hash,
            language: request.language,
            media_duration_ms,
        },
        asr,
        now_ms,
    )
    .await
}
