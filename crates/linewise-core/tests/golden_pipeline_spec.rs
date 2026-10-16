//! Golden ⑤：pipeline_spec 迁移表——派发偏序全组合期望输出（06 §4.2 L0）。
//!
//! 现有 pipeline_spec 承载面＝`DispatchStep`（秩）＋`validate_dispatch_order`
//! （首步必 Dispatched、秩严格递增；只查序不查完备性，R8-3）。
//! 全组合＝步骤集上长度 ≤3 的**全部** trace（含空 trace，共 5⁰+5¹+5²+5³=156 条）：
//! 首错即返语义下，MissingDispatched 由首位判定、OutOfOrder 由相邻对判定，
//! 长度 ≤3 已穷尽两类裁决的全部首次触发位。任务生命周期七值迁移表本体
//! 随 pipeline_spec 首版落 core 时并入本表。

mod common;

use common::{assert_golden, json_of};
use linewise_core::{validate_dispatch_order, DispatchOrderError, DispatchStep};
use serde_json::{json, Value};

fn all_steps() -> [DispatchStep; 5] {
    [
        DispatchStep::Dispatched,
        DispatchStep::Sent,
        DispatchStep::ResponsePersisted,
        DispatchStep::Parsed,
        DispatchStep::StateAdvanced,
    ]
}

/// 步骤集上长度 0..=max_len 的全部序列（笛卡尔积，声明序展开——顺序确定）。
fn all_sequences(max_len: usize) -> Vec<Vec<DispatchStep>> {
    let mut all = vec![Vec::new()];
    let mut frontier = vec![Vec::new()];
    for _ in 0..max_len {
        let mut next = Vec::new();
        for prefix in &frontier {
            for step in all_steps() {
                let mut extended = prefix.clone();
                extended.push(step);
                next.push(extended);
            }
        }
        all.extend(next.iter().cloned());
        frontier = next;
    }
    all
}

fn outcome_of(log: &[DispatchStep]) -> Value {
    match validate_dispatch_order(log) {
        Ok(()) => Value::String("ok".to_string()),
        Err(e @ DispatchOrderError::MissingDispatched { .. })
        | Err(e @ DispatchOrderError::OutOfOrder { .. }) => json!({ "error": json_of(&e) }),
    }
}

#[test]
fn golden_pipeline_dispatch_order() {
    let steps = all_steps();
    let step_entries: Vec<Value> = steps
        .iter()
        .map(|s| json!({ "value": json_of(s), "rank": s.rank() }))
        .collect();

    // 全组合期望输出（live 计算 → 快照；下轮 CI 反向回放比对）
    let cases = all_sequences(3);
    let case_entries: Vec<Value> = cases
        .iter()
        .map(|log| {
            json!({
                "trace": log.iter().map(json_of).collect::<Vec<Value>>(),
                "outcome": outcome_of(log),
            })
        })
        .collect();

    assert_eq!(cases.len(), 156, "长度 ≤3 全组合计数漂移（1+5+25+125）");

    assert_golden(
        "pipeline_dispatch_order",
        &json!({
            "steps": step_entries,
            "order_cases": case_entries,
        }),
    );
}

/// 快照反向回放：golden 里每条 trace 期望输出与当前实现逐条一致
/// （防止只改实现不审快照的静默漂移——快照与行为双向锁定）。
#[test]
fn golden_pipeline_dispatch_order_replay() {
    let path = common::golden_dir().join("pipeline_dispatch_order.json");
    if !path.exists() && std::env::var_os("UPDATE_GOLDEN").is_some() {
        // 首轮生成：快照测试可能并行尚未落盘，本轮跳过（下一轮起严格回放）
        return;
    }
    let golden = common::load_golden("pipeline_dispatch_order");
    let cases = golden["order_cases"].as_array().expect("order_cases");
    assert_eq!(cases.len(), 156, "回放条目计数漂移");
    for case in cases {
        let trace: Vec<DispatchStep> =
            serde_json::from_value(case["trace"].clone()).expect("golden trace 反序列化");
        let expected = &case["outcome"];
        let actual = outcome_of(&trace);
        assert_eq!(
            &actual, expected,
            "golden trace {trace:?} 期望输出与实现不一致"
        );
    }
}

/// 首错即返穷尽性：任意长 trace 的裁决由「首个违规前缀」完全决定——
/// 对长度 4 全枚举（625 条）断言 full(log) == full(裁决前缀)。
#[test]
fn dispatch_order_verdict_is_determined_by_shortest_erroring_prefix() {
    for log in all_sequences(4) {
        if log.is_empty() {
            continue;
        }
        let mut prefix = vec![log[0]];
        let determined = if log[0] != DispatchStep::Dispatched {
            true
        } else {
            let mut done = false;
            for at in 1..log.len() {
                if log[at].rank() <= log[at - 1].rank() {
                    prefix = log[..=at].to_vec();
                    done = true;
                    break;
                }
            }
            done
        };
        let full = outcome_of(&log);
        let short = outcome_of(&prefix);
        assert_eq!(
            full,
            if determined {
                short
            } else {
                Value::String("ok".to_string())
            },
            "trace {log:?} 裁决未被最短违规前缀决定"
        );
    }
}
