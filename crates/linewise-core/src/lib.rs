//! # linewise-core
//!
//! L1 纯逻辑核心：逐句 (linewise) 的核心数据模型。
//!
//! 本 crate 零平台依赖（不含 IO / FFI / 异步运行时），仅定义
//! 字幕、词级时间戳、编辑脚本（EditOp v2）、文本轨、打分、任务状态、
//! FSRS 复习卡与调度器（[`fsrs`]）、练习事件流及其确定性折叠（[`practice`]、
//! [`mod@fold`]）、LWW 合并＋三策略路由（[`lww`]）、缓存键与句规范化哈希
//! （[`cache`]、[`cachekey`]）、同意状态与静音契约的纯数据结构，
//! 以及 LLM 输出/时间轴的边界校验器（[`validate`]）、三层护栏与听写
//! 判分引擎（[`guard`]、[`scoring`]）、字幕解析与编码探测（[`parse`]）、
//! 脏字幕线性化（[`linearize()`]）与无损切句/二次切分算法
//! （[`segmentation`]、[`resegment()`]），
//! 作为 Apache/MIT 双许可的开源基础层被各端复用。
//!
//! 契约依据：《契约变更单 U0》v2（ADR-U0-01…08，2026-10-17）。

#![forbid(unsafe_code)]

pub mod acoustic_boundary;
pub mod asr_chunks;
pub mod basic_cleanup;
pub mod batch_audio_seam;
pub mod cache;
pub mod cachekey;
pub mod consent;
pub mod course_batch_publication;
pub mod course_batches;
pub mod course_deletion;
pub mod dispatch_audit;
pub mod edit_script;
pub mod execution;
pub mod file_command;
pub mod fold;
pub mod fsrs;
pub mod guard;
pub mod learning;
pub mod linearize;
pub mod lww;
pub mod mute;
pub mod native_stage;
pub mod offline_sentences;
pub mod parse;
pub mod playback;
pub mod playback_text;
pub mod ports;
pub mod practice;
pub mod processed_text_batch;
pub mod processing_queue;
pub mod resegment;
pub mod scoring;
pub mod segmentation;
pub mod semantic_audio_identity;
pub mod sentence_boundary_v2;
pub mod sentence_playback_bounds;
pub mod sentence_timing_confirmation;
pub mod sentence_timing_course;
pub mod sentence_timing_review;
pub mod source_text_batch;
pub mod study;
pub mod subtitle;
pub mod task;
pub mod text_batch;
pub mod text_failure_resolution;
pub mod text_stream;
pub mod text_track;
pub mod timing;
pub mod validate;

pub use cache::{CacheEntryClass, TranslationCacheKey};
pub use cachekey::{normalize_sentence, public_cache_key, sentence_hash, NORMALIZE_ALGO_VERSION};
pub use consent::ConsentState;
pub use edit_script::{EditOp, EditOpKind, EditScript, Reason, Span, EDIT_SCRIPT_SCHEMA_VERSION};
pub use fold::{fold, fold_canonical_bytes, FoldPartitionView, FoldedSnapshot};
pub use fsrs::{
    build_daily_queue, bump_wrong_word, new_wrong_word, DailyQueue, DailyQuota, FsrsParams, Rating,
    ScheduledCard,
};
pub use guard::{
    adopt_ungrounded, apply_edit_script, enforce_rule_lock, guard_rewrite, token_diff,
    EquivalenceVerdict, GuardRule, GuardViolation, NoProperNouns, ProperNounLexicon,
    RewriteGuardOutcome, SemanticVerifier, TokenDiff,
};
pub use learning::{SentenceCard, WrongWordRecord};
pub use linearize::linearize;
pub use lww::{
    lww_merge, lww_merge_all, merge_revisions, pick_revision, CourseRevision, MergeStrategy,
    PreferenceRecord, SyncRecord,
};
pub use mute::{MuteReason, MuteSpan, MuteSpans, ProcessedAudioContract};
pub use parse::{
    decode_bytes, decode_bytes_with, parse_cues, LegacyCharset, SubtitleFormat, ENC_UTF_16BE,
    ENC_UTF_16LE, ENC_UTF_8, LRC_LAST_CUE_TAIL_MS,
};
pub use practice::{
    sort_for_fold, sort_for_fold_checked, FoldDuplicateKey, FoldInput, FoldPartitionKey,
    FoldSortKey, PracticeEvent,
};
pub use resegment::{
    resegment, ResegmentError, MAX_CJK_SCALARS, MAX_LATIN_SCALARS, MAX_SENTENCE_DURATION_MS,
};
pub use scoring::{
    exempt_words, score, EnNormalize, NormalizeRule, ScoreOutcome, ScoringResult, TokenScore,
    TokenVerdict, ZhNormalize,
};
pub use segmentation::{
    segment_cues, SegmentationCheck, SegmentationError, Sentence, SentenceId, SplitFidelity,
};
pub use subtitle::{Subtitle, SubtitleCue, TrackAlignment};
pub use task::{
    validate_dispatch_order, CancelSettlement, DispatchOrderError, DispatchStep, Stage,
    TaskLifecycle,
};
pub use text_track::TextTrack;
pub use timing::{WordSpan, WordSpanRange};
pub use validate::{
    validate_edit_script, validate_mute_spans, validate_subtitle, ValidationError, ValidationRule,
};
