//! # linewise-core
//!
//! L1 纯逻辑核心：逐句 (linewise) 的核心数据模型。
//!
//! 本 crate 零平台依赖（不含 IO / FFI / 异步运行时），仅定义
//! 字幕、词级时间戳、编辑脚本（EditOp v2）、文本轨、打分、任务状态、
//! FSRS 复习卡、练习事件流、缓存键、同意状态与静音契约的纯数据结构，
//! 以及 LLM 输出/时间轴的边界校验器（[`validate`]），
//! 作为 Apache/MIT 双许可的开源基础层被各端复用。
//!
//! 契约依据：《契约变更单 U0》v2（ADR-U0-01…08，2026-10-17）。

#![forbid(unsafe_code)]

pub mod cache;
pub mod consent;
pub mod edit_script;
pub mod learning;
pub mod mute;
pub mod practice;
pub mod scoring;
pub mod subtitle;
pub mod task;
pub mod text_track;
pub mod timing;
pub mod validate;

pub use cache::{CacheEntryClass, TranslationCacheKey};
pub use consent::ConsentState;
pub use edit_script::{EditOp, EditOpKind, EditScript, Reason, Span, EDIT_SCRIPT_SCHEMA_VERSION};
pub use learning::{SentenceCard, WrongWordRecord};
pub use mute::{MuteReason, MuteSpan, MuteSpans, ProcessedAudioContract};
pub use practice::{
    sort_for_fold, sort_for_fold_checked, FoldDuplicateKey, FoldInput, FoldPartitionKey,
    FoldSortKey, PracticeEvent,
};
pub use scoring::{ScoringResult, TokenVerdict};
pub use subtitle::{Subtitle, SubtitleCue};
pub use task::{
    validate_dispatch_order, CancelSettlement, DispatchOrderError, DispatchStep, Stage,
    TaskLifecycle,
};
pub use text_track::TextTrack;
pub use timing::{WordSpan, WordSpanRange};
pub use validate::{
    validate_edit_script, validate_mute_spans, validate_subtitle, ValidationError, ValidationRule,
};
