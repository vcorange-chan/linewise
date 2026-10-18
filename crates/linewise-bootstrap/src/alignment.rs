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
use std::{io::Read, path::PathBuf, sync::Arc};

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
    identity: String,
    model_hash: Option<String>,
}
fn missing(detail: &str) -> ProviderError {
    ProviderError::NotSent {
        cause: NotSentCause::InvalidInput {
            detail: detail.into(),
        },
    }
}
/// Historical identity/raw reader. Fresh execution uses NativeTextFile only.
pub fn ctc_provider(
    config: CtcAlignmentConfig,
    cancel: CancellationToken,
) -> Result<Arc<dyn RawProvider>, String> {
    provider_with_model_identity(config, cancel, None)
}
fn provider_with_model_identity(
    config: CtcAlignmentConfig,
    _cancel: CancellationToken,
    model_hash: Option<String>,
) -> Result<Arc<dyn RawProvider>, String> {
    if config.python_executable.as_os_str().is_empty()
        || config.model_path.as_os_str().is_empty()
        || config.job_root.as_os_str().is_empty()
    {
        return Err("local alignment configuration is incomplete".into());
    }
    let bytes = serde_json::to_vec(&(&config.python_executable, &config.model_path, &model_hash))
        .map_err(|_| "invalid alignment configuration")?;
    Ok(Arc::new(CtcProvider {
        config,
        model_hash,
        identity: format!(
            "local-ctc-en-v2:{}",
            linewise_core::cachekey::content_hash(&bytes)
        ),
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
    async fn send(&self, _task_id: &str, _bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        // Keep the original identity and saved-response decoder; do not silently
        // reinterpret an old UUID with a new model or start a Python runtime.
        Err(missing("legacy Python alignment is read-only; import an OMP ONNX model and submit native text alignment"))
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
        if let Some(expected) = &self.model_hash {
            let actual = file_sha256(&self.config.model_path, &ProcessControl::default())
                .map_err(|_| "alignment model identity cannot be verified")?;
            if &actual != expected {
                return Err("alignment model content changed".into());
            }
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
    import_text_with_factory(app, request, config, now_ms, |config, cancel, hash| {
        provider_with_model_identity(config, cancel, Some(hash)).ok()
    })
    .await
}

async fn import_text_with_factory<F>(
    app: &mut App,
    request: TextFileRequest,
    config: Option<CtcAlignmentConfig>,
    now_ms: i64,
    alignment_factory: F,
) -> Result<CommandResult, String>
where
    F: FnOnce(CtcAlignmentConfig, CancellationToken, String) -> Option<Arc<dyn RawProvider>>,
{
    app.check_cancelled().map_err(|e| e.to_string())?;
    if !linewise_core::execution::valid_request_id(&request.idempotency_key) {
        return Err("request UUID v7 required".into());
    }
    let mut accepted = crate::file_commands::accept(
        app,
        &request.idempotency_key,
        (
            linewise_core::processing_queue::ProcessingOperation::TextFile,
            "process_text_file",
        ),
        &request,
        &config,
        now_ms,
    )?;
    if let Some(result) = accepted.result.take() {
        // The import/raw response may have committed before local media IO
        // failed or shutdown interrupted it. Repair only that local tail; never
        // construct a model provider or redispatch the completed alignment.
        finish_text_media(app, &result, &mut accepted, &request, config.as_ref(), None)?;
        return Ok(result);
    }
    let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
    let worker_control = control.clone();
    let source = request.source_path.clone();
    let audio = request.audio_path.clone();
    let worker_config = config.clone();
    let language_supported = CtcAlignmentRuntime::supports_language(&request.language);
    let (tx, rx) = futures_channel::oneshot::channel();
    std::thread::Builder::new()
        .name("linewise-text-source".into())
        .spawn(move || {
            let result = (|| -> Result<_, String> {
                let source = accepted
                    .capture(
                        "text",
                        Some(&source),
                        Some(16 * 1024 * 1024),
                        &worker_control,
                    )?
                    .ok_or("text source missing")?;
                let owned_audio = accepted.capture(
                    "audio",
                    audio.as_deref().filter(|p| p.is_file()),
                    None,
                    &worker_control,
                )?;
                let audio = owned_audio.clone();
                let mut bytes = vec![];
                std::fs::File::open(&source)
                    .map_err(|_| "text source cannot be read")?
                    .take(16 * 1024 * 1024 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| "text source cannot be read")?;
                if bytes.len() > 16 * 1024 * 1024 {
                    return Err("text source exceeds size limit".into());
                }
                let model_hash = match (&audio, &worker_config) {
                    (Some(audio), Some(config))
                        if language_supported && audio.is_file() && config.model_path.is_file() =>
                    {
                        file_sha256(&config.model_path, &worker_control).ok()
                    }
                    _ => None,
                };
                let prepared = match (audio, worker_config) {
                    (Some(audio), Some(config)) if model_hash.is_some() => {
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
                Ok((accepted, bytes, prepared, model_hash, owned_audio))
            })();
            let _ = tx.send(result);
        })
        .map_err(|_| "cannot start text source worker".to_string())?;
    let (mut accepted, source, prepared, model_hash, owned_audio) = rx
        .await
        .map_err(|_| "text source worker interrupted".to_string())??;
    app.check_cancelled().map_err(|e| e.to_string())?;
    let _binding = accepted.bind(app)?;
    let alignment = model_hash.and_then(|hash| {
        config
            .clone()
            .and_then(|config| alignment_factory(config, app.cancellation_token(), hash))
    });
    let media_pcm = prepared
        .as_ref()
        .map(|(path, hash, _)| (path.clone(), hash.clone()));
    let (audio_path, audio_hash, audio_duration_ms) = match prepared {
        Some((path, hash, duration)) => (
            Some(path.to_string_lossy().into_owned()),
            Some(hash),
            Some(duration),
        ),
        None => (
            owned_audio
                .or_else(|| request.audio_path.clone())
                .map(|p| p.to_string_lossy().into_owned()),
            None,
            None,
        ),
    };
    let result = app
        .process_text_with_completion(
            ProcessTextRequest {
                idempotency_key: request.idempotency_key.clone(),
                source,
                language: request.language.clone(),
                audio_path,
                audio_hash,
                audio_duration_ms,
            },
            alignment,
            now_ms,
            |app, result| {
                finish_text_media(
                    app,
                    result,
                    &mut accepted,
                    &request,
                    config.as_ref(),
                    media_pcm,
                )
                .map_err(linewise_app::AppError::Invalid)
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(result)
}

fn finish_text_media(
    app: &App,
    result: &CommandResult,
    accepted: &mut crate::file_commands::AcceptedFiles,
    request: &TextFileRequest,
    config: Option<&CtcAlignmentConfig>,
    prepared: Option<(PathBuf, String)>,
) -> Result<(), String> {
    app.check_cancelled().map_err(|e| e.to_string())?;
    if app
        .course(&result.material_id)
        .map_err(|e| e.to_string())?
        .reading_only
    {
        return Ok(());
    }
    let config = config.ok_or("aligned text media configuration is unavailable")?;
    let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
    // AcceptedFiles resolves the sealed original even if its external path has
    // disappeared. Its stored digest is checked before any decode/copy.
    let owned = accepted
        .capture(
            "audio",
            request.audio_path.as_deref().filter(|p| p.is_file()),
            None,
            &control,
        )?
        .ok_or("aligned text has no sealed audio input")?;
    let (pcm, pcm_hash) = match prepared {
        Some(value) => value,
        None => {
            let decode = config.decode.clone().unwrap_or(SourceDecodeConfig {
                ffmpeg: PathBuf::new(),
                ffprobe: None,
                job_root: config.job_root.clone(),
            });
            let prepared = prepare_source(&owned, &decode, &control)?;
            let hash = file_sha256(&prepared.path, &control).map_err(|e| e.to_string())?;
            (prepared.path, hash)
        }
    };
    app.check_cancelled().map_err(|e| e.to_string())?;
    if file_sha256(&pcm, &control).map_err(|e| e.to_string())? != pcm_hash {
        return Err("aligned PCM content changed before media attachment".into());
    }
    attach_text_media(
        app,
        result,
        &pcm,
        &pcm_hash,
        &owned,
        &config.job_root.join("media"),
    )
}

/// Shared local tail for Python and native alignment. PCM is already decoded;
/// this helper never starts FFmpeg, a model, JNI or another semantic request.
pub(crate) fn attach_text_media(
    app: &App,
    result: &CommandResult,
    pcm: &std::path::Path,
    pcm_hash: &str,
    source: &std::path::Path,
    root: &std::path::Path,
) -> Result<(), String> {
    app.check_cancelled().map_err(|e| e.to_string())?;
    let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
    let info = wav::inspect(pcm).map_err(|e| e.to_string())?;
    let plan = app
        .audio_plan(&result.material_id)
        .map_err(|e| e.to_string())?;
    let previous = app
        .media_assets(&result.material_id)
        .map_err(|e| e.to_string())?;
    let acoustic_matches = match previous.as_ref() {
        Some(assets) if assets.acoustic_boundaries.is_some() => {
            assets.acoustic_media_identity.as_ref()
                == Some(&crate::media::acoustic_identity_with_pcm_hash(
                    app,
                    &result.material_id,
                    pcm_hash.to_owned(),
                )?)
        }
        _ => true,
    };
    let reusable = previous.as_ref().is_some_and(|assets| {
        acoustic_matches
            && assets.contract.source_pcm_samples == info.frames
            && assets.contract.sample_rate_hz == info.sample_rate_hz
            && assets.contract.mute_spans == plan
            && file_sha256(std::path::Path::new(&assets.raw_audio_path), &control)
                .ok()
                .as_deref()
                == Some(pcm_hash)
            && file_sha256(std::path::Path::new(&assets.clean_audio_path), &control)
                .ok()
                .as_deref()
                == Some(assets.rendered_sha256.as_str())
            && wav::verify_rendered(
                std::path::Path::new(&assets.clean_audio_path),
                &assets.contract,
                &control,
            )
            .is_ok()
    });
    let assets = if reusable {
        previous.ok_or("text media unexpectedly disappeared")?
    } else {
        crate::media::attach_pcm(app, &result.material_id, pcm, root, &control)?
    };
    app.check_cancelled().map_err(|e| e.to_string())?;
    if file_sha256(std::path::Path::new(&assets.raw_audio_path), &control)
        .map_err(|e| e.to_string())?
        != pcm_hash
    {
        return Err("attached text audio differs from aligned PCM".into());
    }
    let source_hash = file_sha256(source, &control).map_err(|e| e.to_string())?;
    let retained = assets.source_media_path.as_deref().is_some_and(|path| {
        file_sha256(std::path::Path::new(path), &control)
            .ok()
            .as_deref()
            == Some(source_hash.as_str())
    });
    if !retained {
        // Only the existing media adapter classifies video formats. For an
        // audio-only source it simply retains the audio assets without a video.
        let assets = crate::media::attach_video_source(app, &result.material_id, source, root)?;
        if let Some(path) = assets.source_media_path {
            if file_sha256(std::path::Path::new(&path), &control).map_err(|e| e.to_string())?
                != source_hash
            {
                return Err("retained text source media content changed".into());
            }
        }
    }
    app.check_cancelled().map_err(|e| e.to_string())
}

#[cfg(all(test, feature = "factory-sqlite"))]
#[path = "alignment_media_tests.rs"]
mod media_completion_tests;

#[cfg(test)]
mod identity_tests {
    use super::*;

    #[test]
    fn model_bytes_change_identity_without_turning_job_paths_into_business_identity() {
        let config = CtcAlignmentConfig {
            python_executable: "not-probed-python.exe".into(),
            model_path: "not-probed-model.pth".into(),
            job_root: "first-job-root".into(),
            decode: None,
        };
        let first = provider_with_model_identity(
            config.clone(),
            CancellationToken::default(),
            Some("a".repeat(64)),
        )
        .unwrap();
        let mut different_jobs = config.clone();
        different_jobs.job_root = "other-job-root".into();
        let same = provider_with_model_identity(
            different_jobs,
            CancellationToken::default(),
            Some("a".repeat(64)),
        )
        .unwrap();
        let changed = provider_with_model_identity(
            config,
            CancellationToken::default(),
            Some("b".repeat(64)),
        )
        .unwrap();
        assert_eq!(first.identity(), same.identity());
        assert_ne!(first.identity(), changed.identity());
    }
}
