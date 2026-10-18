//! 原生媒体工厂：业务静音决策在 app/core，这里仅执行本地 IO 并回读验收。
use linewise_app::App;
use linewise_core::{cachekey::content_hash, execution::MediaAssets};
use linewise_media::{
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
    let Some(assets) = app.media_assets(&course.material_id)? else {
        // Subtitle-only and reading courses have no audio to manufacture.
        return Ok(());
    };
    let pcm = Path::new(&assets.raw_audio_path);
    let root = pcm
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| completion_error(app, "invalid retained media directory".into()))?;
    let source = assets
        .source_media_path
        .as_deref()
        .unwrap_or(&assets.raw_audio_path);
    complete_audio_media(
        app,
        &linewise_app::contract::CommandResult {
            material_id: course.material_id.clone(),
            sentence_count: course.sentences.len(),
        },
        pcm,
        Path::new(source),
        root,
    )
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
    let info = wav::inspect(pcm).map_err(message)?;
    if info.duration_ms() == 0 || info.duration_ms() > 14_400_000 {
        return Err("audio must be at most four hours".into());
    }
    let course = app.course(id).map_err(message)?;
    if course.reading_only {
        return Err("reading draft needs verified alignment before audio playback".into());
    }
    if course
        .sentences
        .iter()
        .any(|s| s.end_ms.is_none_or(|end| end > info.duration_ms()))
    {
        return Err("audio is shorter than subtitle timeline".into());
    }
    let spans = app.audio_plan(id).map_err(message)?;
    let folder = directory(root, id)?;
    let raw = folder.join("raw.wav");
    let clean = folder.join("clean.wav");
    // 自持副本，外部文件改名/权限回收不影响本地课程。
    let mut input = std::fs::File::open(pcm).map_err(message)?;
    let mut output = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&raw)
        .map_err(message)?;
    io::copy(&mut input, &mut output).map_err(message)?;
    output.flush().map_err(message)?;
    output.sync_all().map_err(message)?;
    drop(output);
    let report = PcmWavRenderer::render(&raw, &clean, &spans, 30, control).map_err(message)?;
    wav::verify_rendered(&clean, &report.contract, control).map_err(message)?;
    let assets = MediaAssets {
        source_media_path: None,
        material_id: id.into(),
        raw_audio_path: raw.to_string_lossy().into_owned(),
        clean_audio_path: clean.to_string_lossy().into_owned(),
        rendered_sha256: report.file_sha256,
        contract: report.contract,
    };
    app.register_media(&assets).map_err(message)?;
    Ok(assets)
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
