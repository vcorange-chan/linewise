//! Golden ④：canonical 词表快照（06 §4.2 L0；§2.6 注 8「统一词表 golden」）。
//!
//! 冻结全部**闭集枚举的字面量全集**及可由代码判定的语义位：听写判分
//! 四值（TokenVerdict 渲染三分法）、Reason×op 合法组合矩阵（ADR-U0-05
//! Q14）、静音原因域（Delete 域四值闭集）、任务生命周期终态、派发步骤秩。
//! 「模式」`Mode(continuous|intensive)` 尚无 Rust 类型（随 ViewState schema 批
//! 落地），以 doc-frozen 条目先行锁名——Rust 类型落地时其字面量必须与此相等。

mod common;

use common::{assert_golden, json_of};
use linewise_core::{
    CacheEntryClass, DispatchStep, EditOpKind, GuardRule, MuteReason, Reason, Stage, TaskLifecycle,
    TokenVerdict, ValidationRule,
};
use serde_json::{json, Map, Value};

fn literals<T: serde::Serialize>(values: &[T]) -> Vec<Value> {
    values.iter().map(json_of).collect()
}

#[test]
fn golden_canonical_vocab() {
    let mut vocab = Map::new();

    // 模式：doc-frozen（06 §2.6 注 8）——无 Rust 类型，锁名先行
    vocab.insert(
        "mode".to_string(),
        json!({
            "status": "doc_frozen",
            "values": ["continuous", "intensive"],
            "source": "06-技术架构 §2.6 注 8 Mode(continuous|intensive)；Rust 类型随 ViewState schema 批落地，届时字面量必须与本条目相等",
        }),
    );

    // 听写判分四值（Q15 冻结；渲染三分法语义随值承载，呈现实现属 ViewContract）
    vocab.insert(
        "token_verdict".to_string(),
        json!({
            "values": literals(&[
                TokenVerdict::Correct,
                TokenVerdict::Marked,
                TokenVerdict::Wrong,
                TokenVerdict::Extra,
            ]),
            "rendering": {
                "correct": "静默判对不渲染（含缩写/大小写/口语快读）",
                "marked": "黄＋显示原文词（同音词，不判错但标注）",
                "wrong": "红＋显示原文词（真错词）",
                "extra": "独立标注不计分、触发复查（占对齐槽位）",
            },
        }),
    );

    // Reason 六值＋合法 op 组合矩阵（代码判定：is_legal_for 全积）
    let reasons = [
        Reason::StutterRepeat,
        Reason::Filler,
        Reason::Interjection,
        Reason::NonSpeech,
        Reason::AsrError,
        Reason::SelfCorrection,
    ];
    let kinds = [
        EditOpKind::Keep,
        EditOpKind::Delete,
        EditOpKind::Substitute,
        EditOpKind::Strip,
    ];
    let mut legal_for = Map::new();
    for reason in &reasons {
        let mut row = Map::new();
        for kind in &kinds {
            row.insert(
                serde_json::to_string(kind).unwrap(),
                Value::Bool(reason.is_legal_for(*kind)),
            );
        }
        legal_for.insert(serde_json::to_string(reason).unwrap(), Value::Object(row));
    }
    vocab.insert(
        "reason".to_string(),
        json!({
            "values": literals(&reasons),
            "legal_for": Value::Object(legal_for),
        }),
    );

    vocab.insert(
        "edit_op_kind".to_string(),
        json!({ "values": literals(&kinds) }),
    );

    // 静音原因域：Delete 域四值闭集（越域字面量 serde 必拒，负例在 mutation 生成器）
    vocab.insert(
        "mute_reason".to_string(),
        json!({
            "values": literals(&[
                MuteReason::StutterRepeat,
                MuteReason::Filler,
                MuteReason::Interjection,
                MuteReason::NonSpeech,
            ]),
            "domain": "Delete 域四值闭集（asr_error/self_correction 不触发静音、serde 越域必拒）",
        }),
    );

    vocab.insert(
        "stage".to_string(),
        json!({
            "values": literals(&[
                Stage::Asr,
                Stage::Segment,
                Stage::Refill,
                Stage::Resegment,
                Stage::Rewrite,
                Stage::Mute,
                Stage::Translate,
                Stage::Export,
            ]),
        }),
    );

    let lifecycles = [
        TaskLifecycle::Queued,
        TaskLifecycle::Active,
        TaskLifecycle::AwaitingRetry,
        TaskLifecycle::NeedsManual,
        TaskLifecycle::Cancelling,
        TaskLifecycle::Interrupted,
        TaskLifecycle::Restoring,
        TaskLifecycle::Completed,
        TaskLifecycle::Cancelled,
    ];
    vocab.insert(
        "task_lifecycle".to_string(),
        json!({
            "values": literals(&lifecycles),
            "terminal": lifecycles
                .iter()
                .filter(|v| v.is_terminal())
                .map(json_of)
                .collect::<Vec<Value>>(),
        }),
    );

    let steps = [
        DispatchStep::Dispatched,
        DispatchStep::Sent,
        DispatchStep::ResponsePersisted,
        DispatchStep::Parsed,
        DispatchStep::StateAdvanced,
    ];
    let mut ranks = Map::new();
    for step in &steps {
        ranks.insert(
            serde_json::to_string(step).unwrap(),
            Value::from(step.rank()),
        );
    }
    vocab.insert(
        "dispatch_step".to_string(),
        json!({
            "values": literals(&steps),
            "rank": Value::Object(ranks),
        }),
    );

    vocab.insert(
        "cache_entry_class".to_string(),
        json!({
            "values": literals(&[CacheEntryClass::Public, CacheEntryClass::PrivateNeverPublic]),
        }),
    );

    vocab.insert(
        "validation_rule".to_string(),
        json!({
            "values": literals(&[
                ValidationRule::TimeMonotonicNonOverlapping,
                ValidationRule::WordSpansWithinCue,
                ValidationRule::SchemaVersion,
                ValidationRule::TrackCorrespondence,
                ValidationRule::UngroundedNoMute,
                ValidationRule::GraphemeBoundary,
                ValidationRule::ReasonOpCombination,
                ValidationRule::OpFieldShape,
                ValidationRule::MuteReasonDomain,
            ]),
        }),
    );

    // 护栏①规则锁四规则（04 §3 层一；护栏②＝EquivalenceVerdict 协议、
    // 护栏③＝TokenDiff 清单，均为 DTO 目录面、非规则枚举）
    vocab.insert(
        "guard_rule".to_string(),
        json!({
            "values": literals(&[
                GuardRule::ReasonWhitelist,
                GuardRule::ImmutableToken,
                GuardRule::SentenceBoundary,
                GuardRule::ChangeRate,
            ]),
            "layer": "护栏①规则锁（enforce_rule_lock）；命中即整句回退原文",
        }),
    );

    assert_golden("canonical_vocab", &Value::Object(vocab));
}
