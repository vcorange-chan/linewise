//! 查询通道骨架：core DTO 复用证明。
//!
//! 命令/查询 DTO 的载荷直接使用 core serde 类型（`Subtitle` 等），
//! 经 `#[frb(mirror(..))]` 做字段级原生映射成 Dart——FFI 面不另造
//! 平行类型（Q9 §9 DTO 单源；headless 的 JSON-RPC 面序列化同一单源）。
//! 本函数纯透传，零业务。
//!
//! 注意：会话契约 DTO 的正式宿主是 linewise-app 的 contract 模块
//!（Q9 §9），app crate 随第一个真实消费者落地时迁移；当前骨架以
//! ffi 内最小形态先验证「core 类型可过桥」这一传输面事实。

/// 公开再导出镜像目标：frb 生成物以 `crate::api::echo::<T>` 路径引用
/// core 类型（私有 use 会 E0603），故镜像目标须 pub 再导出。
pub use linewise_core::{Subtitle, SubtitleCue, WordSpan};

/// core [`Subtitle`] 的 frb 镜像：字段与 core serde 定义一一对应，
/// Dart 侧生成同名透明类（cues/lang）。
#[flutter_rust_bridge::frb(mirror(Subtitle))]
pub struct _SubtitleMirror {
    pub cues: Vec<SubtitleCue>,
    pub lang: String,
}

/// core [`SubtitleCue`] 的 frb 镜像（词级时间戳挂点随行）。
#[flutter_rust_bridge::frb(mirror(SubtitleCue))]
pub struct _SubtitleCueMirror {
    pub id: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub end_estimated: bool,
    pub text: String,
    pub words: Vec<WordSpan>,
}

/// core [`WordSpan`] 的 frb 镜像（可缺省的 f32 置信度原样过桥）。
#[flutter_rust_bridge::frb(mirror(WordSpan))]
pub struct _WordSpanMirror {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub confidence: Option<f32>,
}

/// 命令 DTO 骨架：载荷即 core `Subtitle`（serde 单源）。
pub struct EchoSubtitleRequest {
    pub subtitle: Subtitle,
}

/// 纯透传回传：Dart 构造 → frb 编码 → Rust 解码 → 原样返回。
pub fn echo_subtitle(req: EchoSubtitleRequest) -> Subtitle {
    req.subtitle
}
