//! 真实会话转发面，DTO 宿主在 app；无业务判断、无平行契约。
use crate::api::echo::{Subtitle, WordSpan};
pub use linewise_app::contract::{CommandResult, ProcessSubtitleRequest};
pub use linewise_core::execution::Material;
pub use linewise_core::{Sentence, SplitFidelity, SubtitleFormat};

/// The complete shared material, matching headless get_material. CommandResult
/// is an import receipt and must not stand in for this query projection.
#[flutter_rust_bridge::frb(mirror(Material))]
pub struct _MaterialMirror {
    pub material_id: String,
    pub source_hash: String,
    pub processing_fingerprint: String,
    pub raw: Subtitle,
    pub linear: Subtitle,
    pub sentences: Vec<Sentence>,
}
#[flutter_rust_bridge::frb(mirror(Sentence))]
pub struct _SentenceMirror {
    pub id: u64,
    pub first_cue_index: u32,
    pub last_cue_index: u32,
    pub start_ms: u64,
    pub end_ms: u64,
    pub raw_text: String,
    pub words: Vec<WordSpan>,
    pub fidelity: SplitFidelity,
}
#[flutter_rust_bridge::frb(mirror(SplitFidelity))]
pub enum _SplitFidelityMirror {
    Evidenced,
    Degraded,
}

#[flutter_rust_bridge::frb(mirror(ProcessSubtitleRequest))]
pub struct _ProcessSubtitleRequestMirror {
    pub idempotency_key: String,
    pub source: Vec<u8>,
    pub format: SubtitleFormat,
    pub language: String,
    pub media_duration_ms: Option<u64>,
}
#[flutter_rust_bridge::frb(mirror(CommandResult))]
pub struct _CommandResultMirror {
    pub material_id: String,
    pub sentence_count: usize,
}
#[flutter_rust_bridge::frb(mirror(SubtitleFormat))]
pub enum _SubtitleFormatMirror {
    Srt,
    Vtt,
    Ass,
    Lrc,
    Txt,
}

/// 打开本地会话。无 Key/无网络也能成功，不加载模型。
pub async fn open_session(db_path: String) -> anyhow::Result<()> {
    crate::bootstrap::open(db_path).await
}
pub async fn close_session() -> anyhow::Result<()> {
    crate::bootstrap::close().await
}
pub async fn cancel_current() -> anyhow::Result<()> {
    crate::bootstrap::cancel_current()
}
/// 一次用户动作开始时调用一次；Native→Rust连续工序之间不能重置取消。
pub async fn begin_operation(request_id: String) -> anyhow::Result<()> {
    crate::bootstrap::begin_operation(request_id)
}
pub async fn process_subtitle(
    request: ProcessSubtitleRequest,
    now_ms: i64,
) -> anyhow::Result<CommandResult> {
    crate::bootstrap::process(request, now_ms).await
}
pub async fn get_material(material_id: String) -> anyhow::Result<Option<Material>> {
    crate::bootstrap::material(material_id).await
}

/// JSON 仅为传输编码；业务 schema 在 app::workspace，队列 schema 在 bootstrap。
pub async fn workspace_command(command_json: String) -> anyhow::Result<String> {
    crate::bootstrap::workspace_command(command_json).await
}
/// 凭据由原生安全存储读取注入；不写入 SQLite、不返回凭据。
pub async fn configure_services(config_json: String, secrets_json: String) -> anyhow::Result<()> {
    crate::bootstrap::configure_services(config_json, secrets_json).await
}
/// Offline service presets. No key, model load, provider replacement or network.
pub async fn service_presets() -> anyhow::Result<String> {
    Ok(serde_json::to_string(
        &linewise_providers::catalog::service_presets(),
    )?)
}
/// Shared offline file and realtime speech capabilities; no account probe.
pub async fn speech_service_presets() -> anyhow::Result<String> {
    let presets = linewise_bootstrap::speech_services::speech_service_presets()
        .map_err(anyhow::Error::msg)?;
    Ok(serde_json::to_string(&presets)?)
}
pub async fn start_dictation() -> anyhow::Result<String> {
    crate::bootstrap::start_dictation()
}
pub async fn append_dictation_audio(session_id: String, pcm: Vec<u8>) -> anyhow::Result<()> {
    crate::bootstrap::append_dictation_audio(session_id, pcm)
}
pub async fn finish_dictation(session_id: String) -> anyhow::Result<()> {
    crate::bootstrap::finish_dictation(session_id)
}
pub async fn cancel_dictation(session_id: String) -> anyhow::Result<()> {
    crate::bootstrap::cancel_dictation(session_id)
}
pub async fn dictation_events(session_id: String) -> anyhow::Result<String> {
    crate::bootstrap::dictation_events(session_id)
}
/// Explicit settings metadata request. Credentials stay transient and the active
/// processing configuration is not changed by discovery.
pub async fn discover_service_models(
    chat_endpoint: String,
    api_key: String,
) -> anyhow::Result<String> {
    let models = linewise_providers::catalog::discover_models(chat_endpoint, api_key)
        .await
        .map_err(anyhow::Error::msg)?;
    Ok(serde_json::to_string(&models)?)
}
pub async fn prepare_course(request_json: String, now_ms: i64) -> anyhow::Result<String> {
    crate::bootstrap::prepare_course(request_json, now_ms).await
}
/// Android 传系统解码后的 PCM WAV；Windows 可传配置的本地 FFmpeg 路径。
pub async fn attach_audio(request_json: String, now_ms: i64) -> anyhow::Result<String> {
    crate::bootstrap::attach_audio(request_json, now_ms).await
}
pub async fn process_audio(
    request_json: String,
    whisper_config_json: String,
    now_ms: i64,
) -> anyhow::Result<CommandResult> {
    crate::bootstrap::process_audio(request_json, whisper_config_json, now_ms).await
}
pub async fn import_local_transcript(
    request_json: String,
    now_ms: i64,
) -> anyhow::Result<CommandResult> {
    crate::bootstrap::import_local_transcript(request_json, now_ms).await
}
pub async fn process_text(
    request_json: String,
    alignment_config_json: Option<String>,
    now_ms: i64,
) -> anyhow::Result<CommandResult> {
    crate::bootstrap::process_text(request_json, alignment_config_json, now_ms).await
}
