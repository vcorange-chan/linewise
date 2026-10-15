//! # linewise-core
//!
//! L1 纯逻辑核心：逐句 (linewise) 的核心数据模型。
//!
//! 本 crate 零平台依赖（不含 IO / FFI / 异步运行时），仅定义
//! 字幕、词级时间戳、编辑脚本、文本轨与打分结果的纯数据结构，
//! 作为 Apache/MIT 双许可的开源基础层被各端复用。

pub mod edit_script;
pub mod scoring;
pub mod subtitle;
pub mod text_track;
pub mod timing;

pub use edit_script::{EditOp, EditScript};
pub use scoring::{ScoreDetail, ScoringResult, Verdict};
pub use subtitle::{Subtitle, SubtitleCue};
pub use text_track::TextTrack;
pub use timing::WordSpan;
