//! Golden ②：ViewState 语义快照（06 §4.2 L0）。
//!
//! ViewState 全 schema 随其批落地；本快照冻结**已落核心分量**的语义全集：
//! `TaskLifecycle` 九值＋终态判定、`Stage` 八值、`ConsentState` 四组合
//! （`ViewState.consent` 投影源）、`CancelSettlement` 三态（终态事件载荷，
//! ADR-U0-03 手写严格键集），以及代表性 `(lifecycle, stage, consent,
//! settlement)` 语义组合。任何枚举字面量/终态语义/字段形态漂移即红。

mod common;

use common::{assert_golden, json_of};
use linewise_core::{CancelSettlement, ConsentState, Stage, TaskLifecycle};
use serde_json::{json, Value};

fn lifecycles() -> [TaskLifecycle; 9] {
    [
        TaskLifecycle::Queued,
        TaskLifecycle::Active,
        TaskLifecycle::AwaitingRetry,
        TaskLifecycle::NeedsManual,
        TaskLifecycle::Cancelling,
        TaskLifecycle::Interrupted,
        TaskLifecycle::Restoring,
        TaskLifecycle::Completed,
        TaskLifecycle::Cancelled,
    ]
}

fn stages() -> [Stage; 8] {
    [
        Stage::Asr,
        Stage::Segment,
        Stage::Refill,
        Stage::Resegment,
        Stage::Rewrite,
        Stage::Mute,
        Stage::Translate,
        Stage::Export,
    ]
}

fn settlements() -> [(String, CancelSettlement); 3] {
    [
        (
            "known_usage".to_string(),
            CancelSettlement::KnownUsage {
                billable_ms: 12_345,
                usage_proof: "provider-receipt:task-42".to_string(),
            },
        ),
        (
            "pending_settlement".to_string(),
            CancelSettlement::PendingSettlement {
                query_proof: "task-42:audit-trail".to_string(),
            },
        ),
        ("unknown".to_string(), CancelSettlement::Unknown),
    ]
}

/// 语义组合样本：`(id, 生命周期, 阶段, 同意状态, 结算索引)`。
type SemanticCombo = (
    &'static str,
    TaskLifecycle,
    Option<Stage>,
    ConsentState,
    Option<usize>,
);

/// 代表性语义组合（外层生命周期 × 工序阶段 × 同意状态 × 取消结算）。
fn semantic_states() -> Vec<Value> {
    let combos: Vec<SemanticCombo> = vec![
        (
            "initial_queued",
            TaskLifecycle::Queued,
            None,
            ConsentState {
                granted: false,
                prompt_pending: false,
            },
            None,
        ),
        (
            "consent_prompt_pending",
            TaskLifecycle::Queued,
            None,
            ConsentState {
                granted: false,
                prompt_pending: true,
            },
            None,
        ),
        (
            "active_rewrite",
            TaskLifecycle::Active,
            Some(Stage::Rewrite),
            ConsentState {
                granted: true,
                prompt_pending: false,
            },
            None,
        ),
        (
            "active_translate",
            TaskLifecycle::Active,
            Some(Stage::Translate),
            ConsentState {
                granted: true,
                prompt_pending: false,
            },
            None,
        ),
        (
            "awaiting_retry",
            TaskLifecycle::AwaitingRetry,
            Some(Stage::Translate),
            ConsentState {
                granted: true,
                prompt_pending: false,
            },
            None,
        ),
        (
            "needs_manual",
            TaskLifecycle::NeedsManual,
            Some(Stage::Segment),
            ConsentState {
                granted: true,
                prompt_pending: false,
            },
            None,
        ),
        (
            "cancelling_pending_settlement",
            TaskLifecycle::Cancelling,
            Some(Stage::Mute),
            ConsentState {
                granted: true,
                prompt_pending: false,
            },
            Some(1),
        ),
        (
            "interrupted",
            TaskLifecycle::Interrupted,
            Some(Stage::Asr),
            ConsentState {
                granted: true,
                prompt_pending: false,
            },
            None,
        ),
        (
            "restoring",
            TaskLifecycle::Restoring,
            Some(Stage::Refill),
            ConsentState {
                granted: true,
                prompt_pending: false,
            },
            None,
        ),
        (
            "completed_export",
            TaskLifecycle::Completed,
            Some(Stage::Export),
            ConsentState {
                granted: true,
                prompt_pending: false,
            },
            None,
        ),
        (
            "cancelled_known_usage",
            TaskLifecycle::Cancelled,
            Some(Stage::Export),
            ConsentState {
                granted: true,
                prompt_pending: false,
            },
            Some(0),
        ),
        (
            "cancelled_unknown",
            TaskLifecycle::Cancelled,
            Some(Stage::Mute),
            ConsentState {
                granted: true,
                prompt_pending: false,
            },
            Some(2),
        ),
    ];
    let settlements = settlements();
    combos
        .into_iter()
        .map(|(id, lifecycle, stage, consent, settlement_idx)| {
            json!({
                "id": id,
                "lifecycle": json_of(&lifecycle),
                "lifecycle_is_terminal": lifecycle.is_terminal(),
                "stage": stage.map(|s| json_of(&s)),
                "consent": json_of(&consent),
                "settlement": settlement_idx.map(|i| json_of(&settlements[i].1)),
            })
        })
        .collect()
}

#[test]
fn golden_view_state_semantics() {
    // 枚举字面量＋语义方法（is_terminal）同入快照：改语义与改字面量同罪
    let lifecycle_entries: Vec<Value> = lifecycles()
        .iter()
        .map(|v| json!({ "value": json_of(v), "is_terminal": v.is_terminal() }))
        .collect();
    let stage_entries: Vec<Value> = stages().iter().map(json_of).collect();
    let consent_entries: Vec<Value> = [
        ConsentState {
            granted: false,
            prompt_pending: false,
        },
        ConsentState {
            granted: false,
            prompt_pending: true,
        },
        ConsentState {
            granted: true,
            prompt_pending: false,
        },
        ConsentState {
            granted: true,
            prompt_pending: true,
        },
    ]
    .iter()
    .map(|c| {
        // 投影源形态自洽：往返一致
        let j = json_of(c);
        let back: ConsentState = serde_json::from_value(j.clone()).expect("consent roundtrip");
        assert_eq!(&back, c);
        j
    })
    .collect();
    let settlement_entries: Vec<Value> = settlements()
        .iter()
        .map(|(name, s)| {
            let j = json_of(s);
            let back: CancelSettlement = serde_json::from_value(j.clone())
                .unwrap_or_else(|e| panic!("settlement {name} 反序列化失败: {e}"));
            assert_eq!(&back, s, "settlement {name} 往返不一致");
            j
        })
        .collect();

    assert_golden(
        "view_state_semantics",
        &json!({
            "task_lifecycle": lifecycle_entries,
            "stage": stage_entries,
            "consent_states": consent_entries,
            "cancel_settlement": settlement_entries,
            "semantic_states": semantic_states(),
        }),
    );
}
