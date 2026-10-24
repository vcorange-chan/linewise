//! 原生媒体工厂：业务静音决策在 app/core，这里仅执行本地 IO 并回读验收。
use linewise_app::App;
use linewise_core::{
    cachekey::content_hash,
    execution::{AcousticMediaIdentity, MediaAssets},
};
use linewise_media::{
    checksum::file_sha256,
    process::ProcessControl,
    runtime::MediaRuntime,
    wav::{self, PcmWavRenderer},
};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};
fn message(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn completion_error(app: &App, _error: String) -> linewise_app::AppError {
    if app.cancellation_token().is_cancelled() {
        linewise_app::AppError::Cancelled
    } else {
        linewise_app::AppError::Invalid("media.preparation_failed".into())
    }
}
/// Reuse the existing verified PCM completion path. No decoder, ASR or text
/// service is invoked here; assets are durable before the caller's receipt.
pub(crate) fn complete_audio_media(
    app: &App,
    result: &linewise_app::contract::CommandResult,
    pcm: &Path,
    source: &Path,
    root: &Path,
) -> Result<(), linewise_app::AppError> {
    let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
    let hash = linewise_media::checksum::file_sha256(pcm, &control)
        .map_err(|e| completion_error(app, e.to_string()))?;
    crate::alignment::attach_text_media(app, result, pcm, &hash, source, root)
        .map_err(|error| completion_error(app, error))
}
pub(crate) fn complete_prepared_media(
    app: &App,
    course: &linewise_app::workspace::CourseView,
) -> Result<(), linewise_app::AppError> {
    complete_prepared_media_with(app, course, render_pcm_assets)
}
fn complete_prepared_media_with<F>(
    app: &App,
    course: &linewise_app::workspace::CourseView,
    render: F,
) -> Result<(), linewise_app::AppError>
where
    F: FnOnce(
        &App,
        &str,
        &Path,
        &Path,
        &ProcessControl,
    ) -> Result<MediaAssets, PreparedMediaFailure>,
{
    let Some(assets) = app.media_assets(&course.material_id)? else {
        // Subtitle-only and reading courses have no audio to manufacture.
        return Ok(());
    };
    let original = verified_original_media(app, &assets)?;
    let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
    let plan = app.audio_plan(&course.material_id)?;
    if assets.contract.mute_spans == plan
        && file_sha256(Path::new(&assets.clean_audio_path), &control)
            .ok()
            .as_deref()
            == Some(assets.rendered_sha256.as_str())
        && wav::verify_rendered(
            Path::new(&assets.clean_audio_path),
            &assets.contract,
            &control,
        )
        .is_ok()
    {
        app.check_cancelled()?;
        return Ok(());
    }
    let pcm = Path::new(&assets.raw_audio_path);
    let root = pcm
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| completion_error(app, "invalid retained media directory".into()))?;
    let rendered =
        render(app, &course.material_id, pcm, root, &control).and_then(|mut rendered| {
            let hash = file_sha256(Path::new(&rendered.raw_audio_path), &control)
                .map_err(|error| optional_media_failure(app, error))?;
            if hash != original.rendered_sha256 {
                return Err(optional_media_failure(app, "copied original PCM changed"));
            }
            rendered.source_media_path = assets.source_media_path.clone();
            Ok(rendered)
        });
    match rendered {
        Ok(rendered) => {
            app.check_cancelled()?;
            // A storage error is never an optional manufacturing failure.
            app.register_media(&rendered)
        }
        Err(PreparedMediaFailure::Required(error)) => Err(error),
        Err(PreparedMediaFailure::Optional(_)) => {
            app.check_cancelled()?;
            if verified_original_media(app, &assets)? != original {
                return Err(completion_error(
                    app,
                    "retained original PCM changed".into(),
                ));
            }
            app.retain_original_prepared_media(&assets, &original)
        }
    }
}

/// The existing audio parent owns all final text/media work. Candidates do
/// not change live course rows until the matching immutable media is verified.
pub(crate) async fn complete_automatic_preparation(
    app: &mut App,
    result: &linewise_app::contract::CommandResult,
    spec: &linewise_core::course_batches::CoursePreparationSpec,
    job: &linewise_core::processing_queue::ProcessingJob,
) -> Result<(), linewise_app::AppError> {
    use linewise_app::AppError;
    use linewise_core::{course_batches::*, execution::PreparedCourseMutation};
    let report = |app: &App, status, completed| {
        if let Some(sink) = app.processing_progress_sink() {
            sink.report(MeasuredStageProgress {
                stage: CourseBatchStage::Media,
                status,
                basis: ProgressBasis::ReceivedInput,
                unit: ProgressUnit::Items,
                completed,
                total: Some(1),
                batch: None,
            });
        }
    };
    app.check_cancelled()?;
    let expected_media = app
        .media_assets(&result.material_id)?
        .ok_or_else(|| AppError::Invalid("media.not_prepared".into()))?;
    // Validating the retained original is mandatory. Optional manufacturing
    // failure may fall back to it, while corruption/cancellation may not.
    let original = verified_original_media(app, &expected_media)?;
    if expected_media.raw_audio_path == expected_media.clean_audio_path
        && expected_media.contract.mute_spans.spans.is_empty()
        && original.rendered_sha256 != expected_media.rendered_sha256
    {
        return Err(AppError::Invalid(
            "retained original PCM checksum differs".into(),
        ));
    }
    let mut candidate = app
        .prepare_course_candidate(&result.material_id, spec)
        .await?;
    report(app, StageActivity::Running, 0);
    let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
    let media = if candidate.mute_spans == expected_media.contract.mute_spans
        && file_sha256(Path::new(&expected_media.clean_audio_path), &control)
            .ok()
            .as_deref()
            == Some(expected_media.rendered_sha256.as_str())
        && wav::verify_rendered(
            Path::new(&expected_media.clean_audio_path),
            &expected_media.contract,
            &control,
        )
        .is_ok()
    {
        Ok(expected_media.clone())
    } else {
        let pcm = Path::new(&expected_media.raw_audio_path);
        let root = pcm
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| AppError::Invalid("invalid retained media directory".into()))?;
        render_pcm_assets_with_plan(
            app,
            &result.material_id,
            pcm,
            root,
            &control,
            &candidate.course,
            &candidate.mute_spans,
            OriginalPcmHandling::ReuseSealed,
        )
        .and_then(|mut media| {
            let hash = file_sha256(Path::new(&media.raw_audio_path), &control)
                .map_err(|error| optional_media_failure(app, error))?;
            if hash != original.rendered_sha256 {
                return Err(optional_media_failure(app, "copied original PCM changed"));
            }
            media.source_media_path = expected_media.source_media_path.clone();
            Ok(media)
        })
    };
    let (next_media, media_fallback) = match media {
        Ok(media) => (media, false),
        Err(PreparedMediaFailure::Required(error)) => return Err(error),
        Err(PreparedMediaFailure::Optional(_)) => {
            app.check_cancelled()?;
            if verified_original_media(app, &expected_media)? != original {
                return Err(AppError::Invalid(
                    "retained original PCM changed during preparation".into(),
                ));
            }
            candidate =
                candidate.original_fallback("处理音轨未完成：已保留原文原声，可继续学习")?;
            (original, true)
        }
    };
    app.check_cancelled()?;
    let mutation = PreparedCourseMutation {
        parent_request_id: job.command.request_id.clone(),
        worker: job
            .worker
            .clone()
            .ok_or_else(|| AppError::Invalid("preparation parent has no owner".into()))?,
        generation: job.generation,
        expected: candidate.expected,
        expected_media,
        analyses: candidate.analyses,
        next_media,
    };
    match app.publish_prepared_course(&mutation) {
        Ok(()) => {
            report(
                app,
                if media_fallback {
                    StageActivity::Failed
                } else {
                    StageActivity::Completed
                },
                1,
            );
        }
        Err(AppError::Storage(linewise_core::ports::StorageError::Conflict(code)))
            if matches!(
                code.as_str(),
                "prepared_course.snapshot_changed"
                    | "prepared_course.media_changed"
                    | "prepared_course.learning_changed"
            ) =>
        {
            // A newer learner decision wins. The saved original/translation
            // remains usable; optional enhancement never overwrites that choice.
            report(app, StageActivity::Failed, 0);
        }
        Err(error) => return Err(error),
    }
    Ok(())
}

fn verified_original_media(
    app: &App,
    assets: &MediaAssets,
) -> Result<MediaAssets, linewise_app::AppError> {
    app.check_cancelled()?;
    let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
    let pcm = Path::new(&assets.raw_audio_path);
    let info = wav::inspect(pcm).map_err(|error| completion_error(app, error.to_string()))?;
    if info.frames != assets.contract.source_pcm_samples
        || info.sample_rate_hz != assets.contract.sample_rate_hz
        || !assets.contract.verify_length_unchanged()
        || !assets.contract.verify_mute_spans()
        || info.duration_ms() == 0
        || info.duration_ms() > 14_400_000
        || app
            .course(&assets.material_id)?
            .sentences
            .iter()
            .any(|sentence| sentence.end_ms.is_none_or(|end| end > info.duration_ms()))
    {
        return Err(completion_error(
            app,
            "retained original media timeline differs".into(),
        ));
    }
    let hash =
        file_sha256(pcm, &control).map_err(|error| completion_error(app, error.to_string()))?;
    if let Some(identity) = &assets.acoustic_media_identity {
        let expected = acoustic_identity_with_pcm_hash(app, &assets.material_id, hash.clone())
            .map_err(|error| completion_error(app, error))?;
        if identity != &expected {
            return Err(completion_error(
                app,
                "retained original media evidence differs".into(),
            ));
        }
    }
    let mut original = assets.clone();
    original.clean_audio_path = original.raw_audio_path.clone();
    original.rendered_sha256 = hash;
    original.contract.mute_spans.spans.clear();
    // inspect checked the complete PCM container/frames and the hash read the
    // entire file. With no mute spans there are no processed samples to verify.
    app.check_cancelled()?;
    Ok(original)
}

enum PreparedMediaFailure {
    Required(linewise_app::AppError),
    Optional(String),
}
impl PreparedMediaFailure {
    fn message(self) -> String {
        match self {
            Self::Required(error) => error.to_string(),
            Self::Optional(message) => message,
        }
    }
}
fn optional_media_failure(app: &App, error: impl std::fmt::Display) -> PreparedMediaFailure {
    if app.cancellation_token().is_cancelled() {
        PreparedMediaFailure::Required(linewise_app::AppError::Cancelled)
    } else {
        PreparedMediaFailure::Optional(error.to_string())
    }
}
fn directory(root: &Path, id: &str) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(message)?
        .as_nanos();
    let path = root.join(format!("{}-{stamp}", content_hash(id.as_bytes())));
    std::fs::create_dir_all(&path).map_err(message)?;
    Ok(path)
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttachAudioRequest {
    pub request_id: String,
    pub material_id: String,
    pub source_path: Option<String>,
    pub workspace_dir: String,
    #[serde(default)]
    pub ffmpeg_path: Option<String>,
    #[serde(default)]
    pub ffprobe_path: Option<String>,
    #[serde(default)]
    pub source_media_path: Option<String>,
}
pub fn attach_audio_request(
    app: &App,
    mut request: AttachAudioRequest,
    now: i64,
) -> Result<MediaAssets, String> {
    let key = std::mem::take(&mut request.request_id);
    let plan = app.audio_plan(&request.material_id).map_err(message)?;
    let fingerprint = content_hash(&serde_json::to_vec(&(&request, &plan)).map_err(message)?);
    if let Some(assets) = app
        .begin_media_command(&key, &fingerprint, now)
        .map_err(message)?
    {
        return Ok(assets);
    }
    let previous = app.media_assets(&request.material_id).map_err(message)?;
    let source = request
        .source_path
        .as_deref()
        .or_else(|| previous.as_ref().map(|a| a.raw_audio_path.as_str()))
        .ok_or("choose a media file first")?;
    let rebuilding = request.source_path.is_none();
    let mut assets = attach_audio(
        app,
        &request.material_id,
        Path::new(source),
        Path::new(&request.workspace_dir),
        if rebuilding {
            None
        } else {
            request.ffmpeg_path.map(Into::into)
        },
        if rebuilding {
            None
        } else {
            request.ffprobe_path.map(Into::into)
        },
    )?;
    if let Some(source) = request.source_media_path {
        assets = attach_video_source(
            app,
            &request.material_id,
            Path::new(&source),
            Path::new(&request.workspace_dir),
        )?;
    }
    if rebuilding && assets.source_media_path.is_none() {
        assets.source_media_path = previous.and_then(|a| a.source_media_path);
        app.register_media(&assets).map_err(message)?;
    }
    app.finish_media_command(&key, &fingerprint, &assets)
        .map_err(message)?;
    Ok(assets)
}
pub fn attach_audio(
    app: &App,
    id: &str,
    source: &Path,
    root: &Path,
    ffmpeg: Option<PathBuf>,
    ffprobe: Option<PathBuf>,
) -> Result<MediaAssets, String> {
    let control = ProcessControl::from_shared_cancel(app.cancellation_token().shared_flag());
    match (ffmpeg, ffprobe) {
        (Some(ffmpeg), Some(ffprobe)) => attach_media(
            app,
            id,
            source,
            root,
            &linewise_media::runtime::FfmpegRuntime { ffmpeg, ffprobe },
            &control,
        ),
        (None, None) => attach_pcm(app, id, source, root, &control),
        _ => Err("both media runtime executables are required".into()),
    }
}
/// PCM 是平台解码后的私有文件；Windows/Android 共用相同渲染和验证路径。
pub fn attach_pcm(
    app: &App,
    id: &str,
    pcm: &Path,
    root: &Path,
    control: &ProcessControl,
) -> Result<MediaAssets, String> {
    let assets =
        render_pcm_assets(app, id, pcm, root, control).map_err(PreparedMediaFailure::message)?;
    app.register_media(&assets).map_err(message)?;
    Ok(assets)
}
#[derive(Clone, Copy)]
enum OriginalPcmHandling {
    Copy,
    ReuseSealed,
}

fn render_pcm_assets(
    app: &App,
    id: &str,
    pcm: &Path,
    root: &Path,
    control: &ProcessControl,
) -> Result<MediaAssets, PreparedMediaFailure> {
    let course = app.course(id).map_err(PreparedMediaFailure::Required)?;
    let spans = app.audio_plan(id).map_err(PreparedMediaFailure::Required)?;
    render_pcm_assets_with_plan(
        app,
        id,
        pcm,
        root,
        control,
        &course,
        &spans,
        OriginalPcmHandling::Copy,
    )
}
#[allow(clippy::too_many_arguments)]
fn render_pcm_assets_with_plan(
    app: &App,
    id: &str,
    pcm: &Path,
    root: &Path,
    control: &ProcessControl,
    course: &linewise_app::workspace::CourseView,
    spans: &linewise_core::mute::MuteSpans,
    original_pcm_handling: OriginalPcmHandling,
) -> Result<MediaAssets, PreparedMediaFailure> {
    use linewise_app::AppError;
    use PreparedMediaFailure::Required;
    app.check_cancelled().map_err(Required)?;
    let info =
        wav::inspect(pcm).map_err(|error| Required(completion_error(app, error.to_string())))?;
    if info.duration_ms() == 0 || info.duration_ms() > 14_400_000 {
        return Err(Required(AppError::Invalid(
            "audio must be at most four hours".into(),
        )));
    }
    if course.reading_only {
        return Err(Required(AppError::Invalid(
            "reading draft needs verified alignment before audio playback".into(),
        )));
    }
    if course
        .sentences
        .iter()
        .any(|s| s.end_ms.is_none_or(|end| end > info.duration_ms()))
    {
        return Err(Required(AppError::Invalid(
            "audio is shorter than subtitle timeline".into(),
        )));
    }
    let folder = directory(root, id).map_err(|error| optional_media_failure(app, error))?;
    let clean = folder.join("clean.wav");
    let raw = match original_pcm_handling {
        OriginalPcmHandling::ReuseSealed => pcm.to_path_buf(),
        OriginalPcmHandling::Copy => {
            // Legacy callers may still import an external source. New automatic
            // preparation already owns a sealed PCM and never duplicates it.
            let raw = folder.join("raw.wav");
            let mut input =
                std::fs::File::open(pcm).map_err(|error| optional_media_failure(app, error))?;
            let mut output = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&raw)
                .map_err(|error| optional_media_failure(app, error))?;
            io::copy(&mut input, &mut output)
                .map_err(|error| optional_media_failure(app, error))?;
            output
                .flush()
                .map_err(|error| optional_media_failure(app, error))?;
            output
                .sync_all()
                .map_err(|error| optional_media_failure(app, error))?;
            raw
        }
    };
    let report = PcmWavRenderer::render(&raw, &clean, spans, 30, control)
        .map_err(|error| optional_media_failure(app, error))?;
    wav::verify_rendered(&clean, &report.contract, control)
        .map_err(|error| optional_media_failure(app, error))?;
    let previous = app.media_assets(id).map_err(Required)?;
    let identity = previous
        .as_ref()
        .filter(|previous| {
            previous.acoustic_boundaries.is_some() && previous.acoustic_media_identity.is_some()
        })
        .map(|_| acoustic_media_identity(app, id, &raw, control))
        .transpose()
        .map_err(|error| Required(completion_error(app, error)))?;
    let retained = previous.as_ref().filter(|previous| {
        identity.is_some()
            && previous.acoustic_media_identity == identity
            && previous.contract.sample_rate_hz == report.contract.sample_rate_hz
            && previous.contract.source_pcm_samples == report.contract.source_pcm_samples
            && previous.contract.verify_length_unchanged()
            && previous.acoustic_boundaries.as_ref().is_some_and(|ranges| {
                ranges
                    .validate(
                        report
                            .contract
                            .source_pcm_samples
                            .saturating_mul(1000)
                            .div_ceil(u64::from(report.contract.sample_rate_hz)),
                    )
                    .is_ok()
            })
    });
    let assets = MediaAssets {
        acoustic_media_identity: retained.and(identity),
        acoustic_boundaries: retained.and_then(|previous| previous.acoustic_boundaries.clone()),
        source_media_path: None,
        material_id: id.into(),
        raw_audio_path: raw.to_string_lossy().into_owned(),
        clean_audio_path: clean.to_string_lossy().into_owned(),
        rendered_sha256: report.file_sha256,
        contract: report.contract,
    };
    Ok(assets)
}

/// Bind the owned original PCM and immutable original material, excluding the
/// mutable analyses/choices/mute plan. Re-rendering silence keeps this identity;
/// a different source, word clock or sentence mapping does not.
pub(crate) fn acoustic_media_identity(
    app: &App,
    id: &str,
    pcm: &Path,
    control: &ProcessControl,
) -> Result<AcousticMediaIdentity, String> {
    acoustic_identity_with_pcm_hash(app, id, file_sha256(pcm, control).map_err(message)?)
}
pub(crate) fn acoustic_identity_with_pcm_hash(
    app: &App,
    id: &str,
    pcm_sha256: String,
) -> Result<AcousticMediaIdentity, String> {
    let material = app
        .material(id)
        .map_err(message)?
        .ok_or("material missing")?;
    Ok(AcousticMediaIdentity {
        pcm_sha256,
        material_evidence_hash: content_hash(&serde_json::to_vec(&material).map_err(message)?),
    })
}
pub fn attach_media(
    app: &App,
    id: &str,
    source: &Path,
    root: &Path,
    runtime: &dyn MediaRuntime,
    control: &ProcessControl,
) -> Result<MediaAssets, String> {
    let folder = directory(root, id)?;
    let pcm = folder.join("decoded.wav");
    runtime
        .extract_pcm(source, &pcm, control)
        .map_err(message)?;
    let result = attach_pcm(app, id, &pcm, root, control)
        .and_then(|_| attach_video_source(app, id, source, root));
    // 仅清理本函数独占的新建中间文件，不递归删除调用方目录。
    let _ = std::fs::remove_file(pcm);
    let _ = std::fs::remove_dir(folder);
    result
}
pub fn attach_video_source(
    app: &App,
    id: &str,
    source: &Path,
    root: &Path,
) -> Result<MediaAssets, String> {
    let mut assets = app
        .media_assets(id)
        .map_err(message)?
        .ok_or("attach audio before video")?;
    let extension = source
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !["mp4", "mkv", "webm", "mov", "avi", "m4v"].contains(&extension.as_str()) {
        return Ok(assets);
    }
    let folder = directory(root, id)?;
    let target = folder.join(format!("source.{extension}"));
    let mut input = std::fs::File::open(source).map_err(message)?;
    let mut output = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&target)
        .map_err(message)?;
    io::copy(&mut input, &mut output).map_err(message)?;
    output.flush().map_err(message)?;
    output.sync_all().map_err(message)?;
    assets.source_media_path = Some(target.to_string_lossy().into_owned());
    app.register_media(&assets).map_err(message)?;
    Ok(assets)
}

#[cfg(all(test, feature = "factory-sqlite"))]
#[path = "media_acoustic_tests.rs"]
mod acoustic_tests;

#[cfg(all(test, feature = "factory-sqlite"))]
#[path = "media_fallback_tests.rs"]
mod fallback_tests;
