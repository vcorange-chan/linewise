//! 变异体执行器与 DTO 注册表。
//!
//! kill 判定＝U0 边界校验器拒绝变异体：严格 serde 反序列化失败（deny_unknown_fields
//! /闭集枚举/缺必填）**或** `validate_edit_script`/`validate_dispatch_order` 报错。
//! 存活（解析成功且校验通过）＝契约漏洞，测试必红。
//!
//! DTO 注册表登记每个类型的**变异适用性**（严格键集/必填字段/tag 形态）——
//! 这些是类型级契约事实，不得由「杀不杀得死」反推（否则断言退化为同义反复）。

use linewise_core::{
    validate_dispatch_order, validate_edit_script, CacheEntryClass, CancelSettlement, ConsentState,
    DispatchOrderError, DispatchStep, EditOp, EditOpKind, EditScript, EquivalenceVerdict,
    FoldDuplicateKey, FoldPartitionKey, FoldSortKey, GuardRule, GuardViolation, MuteReason,
    MuteSpan, MuteSpans, PracticeEvent, ProcessedAudioContract, Reason, RewriteGuardOutcome,
    ScoringResult, ScoreOutcome, SentenceCard, Span, Stage, Subtitle, SubtitleCue, TaskLifecycle,
    TextTrack, TokenDiff, TokenVerdict, TranslationCacheKey, ValidationError, ValidationRule,
    WordSpan, WordSpanRange, WrongWordRecord,
};
use serde_json::Value;

/// 变异体载荷：指明由哪个边界校验器裁决。
pub enum Payload {
    /// EditScript 变异体（`source`＝作用原文）：解析＋`validate_edit_script`。
    EditScript { source: String, json: Value },
    /// DTO/枚举变异体：按类型名经注册表严格反序列化。
    Dto {
        type_name: &'static str,
        json: Value,
    },
    /// 派发 trace 变异体：解析 `Vec<DispatchStep>`＋`validate_dispatch_order`。
    Dispatch { json: Value },
}

/// 一个变异体：套件／规则／定位 id／载荷。
pub struct Mutant {
    pub suite: &'static str,
    pub rule: &'static str,
    pub id: String,
    pub payload: Payload,
}

/// 裁决结果：被杀死（附死因）或存活。
pub enum Verdict {
    Killed(String),
    Survived,
}

/// 执行变异体，返回边界校验器裁决。
pub fn execute(mutant: &Mutant) -> Verdict {
    match &mutant.payload {
        Payload::EditScript { source, json } => {
            match serde_json::from_value::<EditScript>(json.clone()) {
                Err(e) => Verdict::Killed(format!("serde 拒绝: {e}")),
                Ok(script) => match validate_edit_script(source, &script) {
                    Ok(()) => Verdict::Survived,
                    Err(errs) => Verdict::Killed(format!(
                        "validate_edit_script: {}",
                        errs.iter()
                            .map(|e| e.to_string())
                            .collect::<Vec<_>>()
                            .join("; ")
                    )),
                },
            }
        }
        Payload::Dto { type_name, json } => match parse_dto(type_name, json) {
            Ok(()) => Verdict::Survived,
            Err(e) => Verdict::Killed(format!("serde 拒绝: {e}")),
        },
        Payload::Dispatch { json } => {
            match serde_json::from_value::<Vec<DispatchStep>>(json.clone()) {
                Err(e) => Verdict::Killed(format!("serde 拒绝: {e}")),
                Ok(log) => match validate_dispatch_order(&log) {
                    Ok(()) => Verdict::Survived,
                    Err(e) => Verdict::Killed(format!("validate_dispatch_order: {e}")),
                },
            }
        }
    }
}

/// DTO 目录条目元数据。
pub struct DtoSpec {
    pub name: &'static str,
    /// 变异适用性标志：`strict`＝顶层未知字段必拒（deny_unknown_fields 或手写
    /// 严格键集）；`tagged`＝tag 枚举（必填键＝形态自身全部键）；`enum_only`
    /// ＝闭集纯枚举（形态＝字符串字面量）。
    pub flags: &'static [&'static str],
    /// 必填字段（非 Option、无 serde default）；tagged 形态忽略本列表。
    pub required: &'static [&'static str],
}

impl DtoSpec {
    /// 顶层未知字段必拒。
    pub fn strict_top_level(&self) -> bool {
        self.flags.contains(&"strict")
    }

    /// tag 枚举形态（必填键＝形态自身全部键，含 tag 键与载荷键）。
    pub fn tagged(&self) -> bool {
        self.flags.contains(&"tagged")
    }
}

/// 由类型清单生成 `DTO_SPECS` 元数据表与 `parse_dto` 严格反序列化分派。
///
/// 语法：`Type { required: [字段…], 标志… }`（required 前置避免 ident 省略号歧义）。
macro_rules! dto_registry {
    ( $( $ty:ident { required: [ $($req:ident),* $(,)? ] $(, $flag:ident)* } )* ) => {
        pub const DTO_SPECS: &[DtoSpec] = &[
            $( DtoSpec {
                name: stringify!($ty),
                flags: &[ $( stringify!($flag) ),* ],
                required: &[ $( stringify!($req) ),* ],
            } ),*
        ];

        pub fn parse_dto(name: &str, v: &Value) -> Result<(), String> {
            match name {
                $( stringify!($ty) => {
                    serde_json::from_value::<$ty>(v.clone()).map(|_| ()).map_err(|e| e.to_string())
                } )*
                other => Err(format!("DTO 注册表未登记类型: {other}")),
            }
        }
    };
}

dto_registry! {
    ValidationError { required: [rule, detail], strict }
    DispatchOrderError { required: [], strict, tagged }
    PracticeEvent { required: [event_id, device_id, local_seq, material_id, sentence_id, kind, payload, client_ts], strict }
    FoldPartitionKey { required: [material_id, sentence_id], strict }
    FoldSortKey { required: [device_id, local_seq, event_id], strict }
    FoldDuplicateKey { required: [at, event_id], lenient }
    SentenceCard { required: [sentence_id, due_at, stability, difficulty, reps, lapses, last_review_at, updated_at], strict }
    WrongWordRecord { required: [sentence_id, word, first_wrong_at, count], strict }
    TranslationCacheKey { required: [normalize_algo_version, src_lang, tgt_lang, sentence_hash], strict }
    ScoringResult { required: [sentence_id, tokens], strict }
    MuteSpan { required: [start_ms, end_ms, reason], strict }
    MuteSpans { required: [spans], strict }
    ProcessedAudioContract { required: [source_pcm_samples, rendered_pcm_samples, sample_rate_hz, mute_spans], strict }
    WordSpan { required: [start_ms, end_ms, text, confidence], lenient }
    WordSpanRange { required: [from_word, to_word], strict }
    Span { required: [start, end], strict }
    SubtitleCue { required: [id, start_ms, end_ms, text], lenient }
    Subtitle { required: [cues, lang], lenient }
    TextTrack { required: [raw, cleaned, edit_script], lenient }
    ConsentState { required: [granted, prompt_pending], strict }
    CancelSettlement { required: [], strict, tagged }
    EditOp { required: [op, src_span], strict }
    EditScript { required: [ops, schema_version], strict }
    GuardViolation { required: [rule, detail], strict }
    EquivalenceVerdict { required: [], strict, tagged }
    RewriteGuardOutcome { required: [], strict, tagged }
    TokenDiff { required: [], strict, tagged }
    ScoreOutcome { required: [], strict, tagged }
    // 闭集纯枚举（形态＝字符串字面量，来自 ④ canonical 词表 golden）
    EditOpKind { required: [], enum_only }
    Reason { required: [], enum_only }
    MuteReason { required: [], enum_only }
    TokenVerdict { required: [], enum_only }
    Stage { required: [], enum_only }
    TaskLifecycle { required: [], enum_only }
    DispatchStep { required: [], enum_only }
    CacheEntryClass { required: [], enum_only }
    GuardRule { required: [], enum_only }
    ValidationRule { required: [], enum_only }
}
