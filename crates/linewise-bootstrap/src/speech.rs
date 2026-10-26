//! 桌面本地ASR组合根。无启动推理/下载；app保存原件后再解析词戳。
use async_trait::async_trait;
use linewise_app::{
    App, AppError,
    audio_import::{LocalAsrRequest, ProcessAudioRequest},
    cancellation::CancellationToken,
    contract::CommandResult,
    offline_audio::{OfflineAudioExecution, OfflineAudioMode},
};
use linewise_media::{
    checksum::file_sha256, process::ProcessControl, speech::parse_whisper_response, wav,
};
use linewise_providers::{
    NotSentCause, ProviderError,
    transport::{DispatchCapability, RawProvider},
};
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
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

// Automatic final preparation belongs to an owned durable parent. Legacy
// direct entry points cannot accept the new option and silently omit its tail.
fn require_preparation_parent(app: &App, request: &AudioFileRequest) -> Result<(), AppError> {
    if (request.preparation.is_some() || request.sentence_policy.is_some())
        && app
            .active_processing_job()?
            .is_none_or(|job| job.command.request_id != request.idempotency_key)
    {
        return Err(AppError::Invalid(
            "automatic preparation requires the shared queue_submit audio entry".into(),
        ));
    }
    Ok(())
}

/// 无字幕视频/MP3入口先在本地抽轨，再进入同一个ASR/分组链。
/// source_path与pcm_path为同一JSON字段的兼容别名，Flutter不负责FFmpeg规则。
pub(crate) async fn process_source_file_with_provider_typed(
    app: &mut App,
    request: AudioFileRequest,
    config: WhisperConfig,
    asr: Arc<dyn RawProvider>,
    alignment: Option<Arc<dyn RawProvider>>,
    now_ms: i64,
) -> Result<CommandResult, AppError> {
    require_preparation_parent(app, &request)?;
    app.check_cancelled()?;
    if !linewise_core::execution::valid_request_id(&request.idempotency_key) {
        return Err(AppError::Invalid("request UUID v7 required".into()));
    }
    let identity = audio_processing_identity(
        &config,
        asr.identity(),
        app.processing_identity_for(
            linewise_core::processing_queue::ProcessingOperation::TextMemory,
        ),
    )
    .map_err(AppError::Invalid)?;
    let semantic_alignment = request
        .preparation
        .as_ref()
        .filter(|s| {
            matches!(
                s.text_batch_recipe,
                Some(
                    linewise_core::text_batch::BatchTextRecipe::SemanticTextFirstV5
                        | linewise_core::text_batch::BatchTextRecipe::ReferencedProcessedTextV6
                        | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV7
                        | linewise_core::text_batch::BatchTextRecipe::EndpointProcessedTextV8
                )
            )
        })
        .and(alignment.clone());
    let execution = match config.audio_text_policy() {
        AudioTextPolicy::Legacy => AudioExecution::Legacy,
        AudioTextPolicy::PreserveEnglishSentencesV1 => {
            AudioExecution::Offline(OfflineAudioExecution {
                mode: OfflineAudioMode::EnglishSentencesV1,
                alignment,
            })
        }
        AudioTextPolicy::ConfiguredTextServices => AudioExecution::ConfiguredTextServices,
    };
    let mut accepted = crate::file_commands::accept_with_reader(
        app.file_command_reader(),
        identity.as_deref().unwrap_or_else(|| {
            app.processing_identity_for(
                linewise_core::processing_queue::ProcessingOperation::AudioSource,
            )
        }),
        &request.idempotency_key,
        "process_source_file",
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
                Ok::<_, String>((accepted, prepared, owned))
            })();
            let _ = tx.send(result);
        })
        .map_err(|_| AppError::Invalid("cannot start media decoding worker".into()))?;
    let (mut accepted, prepared, owned) = rx
        .await
        .map_err(|_| AppError::Invalid("media decoding worker interrupted".into()))?
        .map_err(AppError::Invalid)?;
    let media_root = accepted.media_root();
    let _binding = accepted.bind(app).map_err(AppError::Invalid)?;
    process_audio_with_context(
        app,
        AudioFileRequest {
            pcm_path: prepared.path,
            ..request
        },
        asr,
        now_ms,
        AudioCompletion {
            origin_hash: prepared.origin_hash,
            media_root,
            source_media: owned,
            execution,
            semantic_alignment,
        },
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
        let stored: SourceManifest = serde_json::from_slice(&std::fs::read(manifest).ok()?).ok()?;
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
            offline_alignment: None,
            runtime: None,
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
            assert!(first.path.parent().unwrap().read_dir().unwrap().any(|e| {
                e.unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("unverified-")
            }));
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<WhisperRuntime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline_alignment: Option<crate::native_alignment::NativeCtcConfig>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WhisperRuntime {
    #[serde(rename = "whisper_cpp_v1")]
    WhisperCppV1,
    #[serde(rename = "whisper_cpp_cuda_offline_v1")]
    WhisperCppCudaOfflineV1,
    #[serde(rename = "whisper_cpp_cuda_v1")]
    WhisperCppCudaV1,
}

/// Compatibility selectors resolve once into separate speech/text decisions.
/// Historical variants retain their original serialization and execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AudioTextPolicy {
    Legacy,
    PreserveEnglishSentencesV1,
    ConfiguredTextServices,
}
impl AudioTextPolicy {
    pub(crate) fn resolve(runtime: Option<WhisperRuntime>) -> Self {
        match runtime {
            Some(WhisperRuntime::WhisperCppCudaOfflineV1) => Self::PreserveEnglishSentencesV1,
            Some(WhisperRuntime::WhisperCppCudaV1) => Self::ConfiguredTextServices,
            None | Some(WhisperRuntime::WhisperCppV1) => Self::Legacy,
        }
    }
    pub(crate) fn requires_local_asr(self) -> bool {
        self != Self::Legacy
    }
}
impl WhisperConfig {
    pub(crate) fn audio_text_policy(&self) -> AudioTextPolicy {
        AudioTextPolicy::resolve(self.runtime)
    }
}

/// Shared by queue admission, immutable file envelopes and actual execution.
/// Only the outer configured-text identity includes the current text registry.
pub(crate) fn audio_processing_identity(
    config: &WhisperConfig,
    asr_identity: &str,
    text_identity: &str,
) -> Result<Option<String>, String> {
    match config.audio_text_policy() {
        AudioTextPolicy::Legacy => Ok(None),
        AudioTextPolicy::PreserveEnglishSentencesV1 => {
            offline_processing_identity(config, asr_identity)
        }
        AudioTextPolicy::ConfiguredTextServices => Ok(Some(
            linewise_app::audio_import::configured_text_audio_processing_identity(
                asr_identity,
                text_identity,
            ),
        )),
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioFileRequest {
    /// Explicit user selection, saved before the file command is admitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preparation: Option<linewise_core::course_batches::CoursePreparationSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentence_policy: Option<linewise_core::offline_sentences::SentenceUnitPolicy>,
    pub idempotency_key: String,
    #[serde(alias = "source_path")]
    pub pcm_path: PathBuf,
    pub language: String,
}
/// Only the outer audio policy includes optional CTC configuration. The
/// Whisper provider identity and transcribe request remain authoritative.
pub(crate) fn offline_processing_identity(
    config: &WhisperConfig,
    asr_identity: &str,
) -> Result<Option<String>, String> {
    if config.runtime != Some(WhisperRuntime::WhisperCppCudaOfflineV1) {
        return Ok(None);
    }
    let alignment = config
        .offline_alignment
        .as_ref()
        .map(crate::native_alignment::offline_provider_identity)
        .transpose()?;
    Ok(Some(
        OfflineAudioMode::EnglishSentencesV1
            .processing_identity_with_alignment(asr_identity, alignment.as_deref()),
    ))
}

pub fn whisper_provider(config: WhisperConfig) -> Result<Arc<dyn RawProvider>, String> {
    whisper_provider_with_cancel(config, CancellationToken::default())
}
pub fn whisper_provider_with_cancel(
    config: WhisperConfig,
    _cancellation: CancellationToken,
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
        "{}:{}",
        match config.runtime {
            None => "local-whisper-python-v1".to_owned(),
            Some(WhisperRuntime::WhisperCppV1) => "local-whisper-cpp-v1".to_owned(),
            Some(WhisperRuntime::WhisperCppCudaV1) =>
                "local-whisper-cpp:cuda-required-v1".to_owned(),
            Some(WhisperRuntime::WhisperCppCudaOfflineV1) => format!(
                "local-whisper-cpp:cuda-required-v1:{}",
                linewise_core::offline_sentences::ENGLISH_OFFLINE_SENTENCE_RECIPE
            ),
        },
        linewise_core::cachekey::content_hash(&identity_bytes)
    );
    Ok(Arc::new(WhisperProvider { identity }))
}
struct WhisperProvider {
    identity: String,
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
    async fn send(&self, _task_id: &str, _request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        // Decoder/identity compatibility only. No legacy Python process can start.
        Err(not_sent(
            "native Whisper requires an admitted chunk session; reconfigure legacy local runtime",
        ))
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
    process_pcm_audio_typed(app, request, asr, now_ms, AudioExecution::Legacy, None).await
}
pub(crate) async fn process_audio_v5_or_legacy_typed(
    app: &mut App,
    request: AudioFileRequest,
    asr: Arc<dyn RawProvider>,
    now_ms: i64,
    alignment: Option<Arc<dyn RawProvider>>,
) -> Result<CommandResult, AppError> {
    process_pcm_audio_typed(app, request, asr, now_ms, AudioExecution::Legacy, alignment).await
}
/// Explicit cloud-free PCM route used by an admitted Windows GPU job.
pub(crate) async fn process_audio_offline_typed(
    app: &mut App,
    request: AudioFileRequest,
    asr: Arc<dyn RawProvider>,
    execution: OfflineAudioExecution,
    now_ms: i64,
) -> Result<CommandResult, AppError> {
    process_pcm_audio_typed(
        app,
        request,
        asr,
        now_ms,
        AudioExecution::Offline(execution),
        None,
    )
    .await
}
pub(crate) async fn process_audio_configured_text_typed(
    app: &mut App,
    request: AudioFileRequest,
    asr: Arc<dyn RawProvider>,
    now_ms: i64,
    alignment: Option<Arc<dyn RawProvider>>,
) -> Result<CommandResult, AppError> {
    process_pcm_audio_typed(
        app,
        request,
        asr,
        now_ms,
        AudioExecution::ConfiguredTextServices,
        alignment,
    )
    .await
}
async fn process_pcm_audio_typed(
    app: &mut App,
    request: AudioFileRequest,
    asr: Arc<dyn RawProvider>,
    now_ms: i64,
    execution: AudioExecution,
    semantic_alignment: Option<Arc<dyn RawProvider>>,
) -> Result<CommandResult, AppError> {
    require_preparation_parent(app, &request)?;
    app.check_cancelled()?;
    let identity = execution.processing_identity(app, asr.identity());
    let mut accepted = crate::file_commands::accept_with_reader(
        app.file_command_reader(),
        identity.as_deref().unwrap_or_else(|| {
            app.processing_identity_for(
                linewise_core::processing_queue::ProcessingOperation::AudioPcm,
            )
        }),
        &request.idempotency_key,
        "process_pcm_audio",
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
    let media_root = accepted.media_root();
    let _binding = accepted.bind(app).map_err(AppError::Invalid)?;
    process_audio_with_context(
        app,
        AudioFileRequest {
            pcm_path: owned.clone(),
            ..request
        },
        asr,
        now_ms,
        AudioCompletion {
            origin_hash: None,
            media_root,
            source_media: owned,
            execution,
            semantic_alignment,
        },
    )
    .await
}
pub(crate) async fn process_audio_with_origin_typed(
    app: &mut App,
    request: AudioFileRequest,
    asr: Arc<dyn RawProvider>,
    now_ms: i64,
    origin_hash: Option<String>,
    media_root: PathBuf,
    source_media: PathBuf,
) -> Result<CommandResult, AppError> {
    process_audio_with_context(
        app,
        request,
        asr,
        now_ms,
        AudioCompletion {
            origin_hash,
            media_root,
            source_media,
            execution: AudioExecution::Legacy,
            semantic_alignment: None,
        },
    )
    .await
}
enum AudioExecution {
    Legacy,
    Offline(OfflineAudioExecution),
    ConfiguredTextServices,
}
impl AudioExecution {
    fn processing_identity(&self, app: &App, asr: &str) -> Option<String> {
        match self {
            Self::Legacy => None,
            Self::Offline(execution) => Some(
                execution.mode.processing_identity_with_alignment(
                    asr,
                    execution
                        .alignment
                        .as_ref()
                        .map(|provider| provider.identity()),
                ),
            ),
            Self::ConfiguredTextServices => Some(
                linewise_app::audio_import::configured_text_audio_processing_identity(
                    asr,
                    app.processing_identity_for(
                        linewise_core::processing_queue::ProcessingOperation::TextMemory,
                    ),
                ),
            ),
        }
    }
}
struct AudioCompletion {
    origin_hash: Option<String>,
    media_root: PathBuf,
    source_media: PathBuf,
    execution: AudioExecution,
    semantic_alignment: Option<Arc<dyn RawProvider>>,
}
async fn process_audio_with_context(
    app: &mut App,
    request: AudioFileRequest,
    asr: Arc<dyn RawProvider>,
    now_ms: i64,
    completion: AudioCompletion,
) -> Result<CommandResult, AppError> {
    let AudioCompletion {
        origin_hash,
        media_root,
        source_media,
        execution,
        semantic_alignment,
    } = completion;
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
    let request = ProcessAudioRequest {
        idempotency_key: request.idempotency_key,
        audio_path: path.to_string_lossy().into_owned(),
        source_hash,
        origin_hash,
        language: request.language,
        media_duration_ms,
    };
    if let Some(job) = app.active_processing_job()? {
        let history = app
            .processing_queue_repo()
            .text_failure_resolutions(&job.command.request_id)?;
        if let Some(resolution) = history.last() {
            let logical = linewise_app::audio_import::LocalAsrRequest {
                operation: "transcribe_audio".into(),
                audio_path: request.audio_path.clone(),
                source_hash: request.source_hash.clone(),
                language: request.language.clone(),
            };
            let bytes = serde_json::to_vec(&logical)
                .map_err(|error| AppError::Invalid(error.to_string()))?;
            let excluded = linewise_app::local_request_identity_candidates(asr.identity(), &bytes)?
                .into_iter()
                .map(|(task, _)| task)
                .collect();
            app.enable_course_batch_stages(
                linewise_core::course_batches::CourseBatchPolicy::TenMinuteOriginalV1,
            )?;
            let mut recovered = app.text_failure_execution_context(&history, excluded)?;
            if matches!(execution, AudioExecution::ConfiguredTextServices) {
                return crate::course_batch_pipeline::run_live_recorded(
                    &mut recovered,
                    request,
                    asr,
                    &job,
                    Some(resolution),
                    &media_root,
                    &source_media,
                    now_ms,
                    semantic_alignment.clone(),
                )
                .await;
            }
            return crate::course_batch_pipeline::run_recorded(
                &mut recovered,
                request,
                asr,
                &job,
                Some(resolution),
                &media_root,
                &source_media,
                now_ms,
                semantic_alignment.clone(),
            )
            .await;
        }
    }
    if let Some(job) = app.active_processing_job()? {
        if let Some(policy) =
            crate::processing_queue::course_batch_policy_for_job(&job).map_err(AppError::Invalid)?
        {
            app.enable_course_batch_stages(policy)?;
            return crate::course_batch_pipeline::run(
                app,
                request,
                asr,
                &job,
                policy,
                &media_root,
                &source_media,
                now_ms,
                semantic_alignment.clone(),
            )
            .await;
        }
    }
    if matches!(execution, AudioExecution::ConfiguredTextServices) {
        if let Some(job) = app.active_processing_job()? {
            if crate::processing_queue::recorded_text_batch_for_job(&job)
                .map_err(AppError::Invalid)?
            {
                app.enable_course_batch_stages(
                    linewise_core::course_batches::CourseBatchPolicy::TenMinuteOriginalV1,
                )?;
                return crate::course_batch_pipeline::run_live_recorded(
                    app,
                    request,
                    asr,
                    &job,
                    None,
                    &media_root,
                    &source_media,
                    now_ms,
                    semantic_alignment.clone(),
                )
                .await;
            }
        }
    }
    if let Some(job) = app.active_processing_job()? {
        if (crate::processing_queue::audio_sentence_policy_for_job(&job)
            .map_err(AppError::Invalid)?
            .is_some()
            || crate::processing_queue::course_preparation_for_job(&job)
                .map_err(AppError::Invalid)?
                .is_some_and(|s| s.text_batch_recipe.is_some()))
            && !matches!(execution, AudioExecution::Offline(_))
        {
            app.enable_course_batch_stages(
                linewise_core::course_batches::CourseBatchPolicy::TenMinuteOriginalV1,
            )?;
            return crate::course_batch_pipeline::run_recorded(
                app,
                request,
                asr,
                &job,
                None,
                &media_root,
                &source_media,
                now_ms,
                semantic_alignment.clone(),
            )
            .await;
        }
    }
    let complete = |app: &App, result: &CommandResult| {
        crate::media::complete_audio_media(app, result, &path, &source_media, &media_root)
    };
    match execution {
        AudioExecution::Offline(execution) => {
            app.process_audio_offline_with_alignment_and_completion(
                request, asr, execution, now_ms, complete,
            )
            .await
        }
        AudioExecution::ConfiguredTextServices => {
            app.process_audio_with_configured_text_services_and_completion(
                request, asr, now_ms, complete,
            )
            .await
        }
        AudioExecution::Legacy => {
            app.process_audio_with_completion(request, asr, now_ms, complete)
                .await
        }
    }
}

#[cfg(test)]
mod cuda_runtime_identity_tests {
    use super::*;

    fn config(runtime: Option<WhisperRuntime>) -> WhisperConfig {
        WhisperConfig {
            offline_alignment: None,
            executable: "worker.exe".into(),
            ffmpeg: "ffmpeg.exe".into(),
            ffprobe_path: None,
            model_dir: "models".into(),
            model: "small.bin".into(),
            job_root: "nonexistent-jobs".into(),
            runtime,
        }
    }

    #[test]
    fn cuda_runtime_preserves_both_historical_identities() {
        let suffix = "14884695f0a4be2cb7f32b735436e5c1a775dd97e26b69b9cd5cc57e94350e98";
        for (runtime, prefix) in [
            (None, "local-whisper-python-v1"),
            (Some(WhisperRuntime::WhisperCppV1), "local-whisper-cpp-v1"),
            (
                Some(WhisperRuntime::WhisperCppCudaOfflineV1),
                "local-whisper-cpp:cuda-required-v1:english-offline-sentences-v1",
            ),
        ] {
            let provider = whisper_provider(config(runtime)).unwrap();
            assert_eq!(provider.identity(), format!("{prefix}:{suffix}"));
        }
    }

    #[test]
    fn cuda_runtime_serialization_is_explicit_and_legacy_bytes_round_trip() {
        for (runtime, name) in [
            (None, None),
            (Some(WhisperRuntime::WhisperCppV1), Some("whisper_cpp_v1")),
            (
                Some(WhisperRuntime::WhisperCppCudaV1),
                Some("whisper_cpp_cuda_v1"),
            ),
            (
                Some(WhisperRuntime::WhisperCppCudaOfflineV1),
                Some("whisper_cpp_cuda_offline_v1"),
            ),
        ] {
            let bytes = serde_json::to_vec(&config(runtime)).unwrap();
            if runtime.is_none() {
                assert_eq!(bytes, br#"{"executable":"worker.exe","ffmpeg":"ffmpeg.exe","ffprobe_path":null,"model_dir":"models","model":"small.bin","job_root":"nonexistent-jobs"}"#);
            } else if runtime == Some(WhisperRuntime::WhisperCppV1) {
                assert_eq!(bytes, br#"{"executable":"worker.exe","ffmpeg":"ffmpeg.exe","ffprobe_path":null,"model_dir":"models","model":"small.bin","job_root":"nonexistent-jobs","runtime":"whisper_cpp_v1"}"#);
            }
            let saved: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(
                saved.get("runtime").and_then(serde_json::Value::as_str),
                name
            );
            let restored: WhisperConfig = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(restored.runtime, runtime);
            assert_eq!(serde_json::to_vec(&restored).unwrap(), bytes);
        }
    }

    #[test]
    fn cuda_runtime_optional_ctc_changes_only_the_outer_processing_identity() {
        let mut input = config(Some(WhisperRuntime::WhisperCppCudaOfflineV1));
        let asr = whisper_provider(input.clone())
            .unwrap()
            .identity()
            .to_owned();
        let legacy_outer = offline_processing_identity(&input, &asr).unwrap().unwrap();
        assert_eq!(
            legacy_outer,
            OfflineAudioMode::EnglishSentencesV1.processing_identity(&asr)
        );
        input.offline_alignment = Some(crate::native_alignment::NativeCtcConfig {
            evaluation: None,
            model_path: "Z:/not-installed/ctc.onnx".into(),
            job_root: "Z:/not-installed/ctc-jobs".into(),
            decode: None,
            acoustic: None,
        });
        assert_eq!(whisper_provider(input.clone()).unwrap().identity(), asr);
        let with_ctc = offline_processing_identity(&input, &asr).unwrap().unwrap();
        assert!(with_ctc.starts_with(&format!(
            "{}:",
            linewise_app::offline_audio::OFFLINE_NATIVE_CTC_RECIPE
        )));
        assert_ne!(with_ctc, legacy_outer);
        input.offline_alignment.as_mut().unwrap().model_path = "Z:/different/ctc.onnx".into();
        assert_ne!(
            offline_processing_identity(&input, &asr).unwrap().unwrap(),
            with_ctc
        );
        assert_eq!(whisper_provider(input).unwrap().identity(), asr);
    }

    #[test]
    fn cuda_runtime_metadata_keeps_saved_response_decoding_compatible() {
        let legacy_raw =
            br#"{"language":"en","segments":[{"start":0.0,"end":1.0,"text":"Hello."}]}"#;
        let cuda_raw = br#"{"language":"en","segments":[{"start":0.0,"end":1.0,"text":"Hello."}],"runtime":{"complete":true,"backend":"cuda","backend_policy":"cuda-required-v1"}}"#;
        let expected = whisper_provider(config(None))
            .unwrap()
            .decode_response(legacy_raw)
            .unwrap();
        for runtime in [
            None,
            Some(WhisperRuntime::WhisperCppV1),
            Some(WhisperRuntime::WhisperCppCudaOfflineV1),
        ] {
            let provider = whisper_provider(config(runtime)).unwrap();
            assert_eq!(provider.decode_response(legacy_raw).unwrap(), expected);
            assert_eq!(provider.decode_response(cuda_raw).unwrap(), expected);
        }
    }

    #[test]
    fn configured_cuda_text_context_changes_only_outer_processing_identity() {
        let input = config(Some(WhisperRuntime::WhisperCppCudaV1));
        let asr = whisper_provider(input.clone()).unwrap();
        assert_eq!(asr.identity(),
            "local-whisper-cpp:cuda-required-v1:14884695f0a4be2cb7f32b735436e5c1a775dd97e26b69b9cd5cc57e94350e98");
        let first = audio_processing_identity(&input, asr.identity(), "text-registry-a")
            .unwrap()
            .unwrap();
        let second = audio_processing_identity(&input, asr.identity(), "text-registry-b")
            .unwrap()
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(
            first,
            linewise_app::audio_import::configured_text_audio_processing_identity(
                asr.identity(),
                "text-registry-a",
            )
        );
        assert_eq!(
            input.audio_text_policy(),
            AudioTextPolicy::ConfiguredTextServices
        );
        let bytes = serde_json::to_vec(&input).unwrap();
        let restored: WhisperConfig = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored.runtime, Some(WhisperRuntime::WhisperCppCudaV1));
        assert_eq!(serde_json::to_vec(&restored).unwrap(), bytes);
        for runtime in [
            None,
            Some(WhisperRuntime::WhisperCppV1),
            Some(WhisperRuntime::WhisperCppCudaOfflineV1),
        ] {
            let old = config(runtime);
            let old_asr = whisper_provider(old.clone()).unwrap();
            assert_eq!(
                audio_processing_identity(&old, old_asr.identity(), "text-registry-a").unwrap(),
                audio_processing_identity(&old, old_asr.identity(), "text-registry-b").unwrap(),
            );
        }
    }
}
