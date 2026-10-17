//! 真实会话转发面，DTO 宿主在 app；无业务判断、无平行契约。
pub use linewise_app::contract::{CommandResult, ProcessSubtitleRequest};
pub use linewise_core::SubtitleFormat;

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
pub async fn close_session() {
    crate::bootstrap::close().await;
}
pub async fn process_subtitle(
    request: ProcessSubtitleRequest,
    now_ms: i64,
) -> anyhow::Result<CommandResult> {
    crate::bootstrap::process(request, now_ms).await
}
pub async fn get_material(material_id: String) -> anyhow::Result<Option<CommandResult>> {
    crate::bootstrap::material(material_id).await
}
