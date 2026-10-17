//! 变异套件：以 golden 输出为底生成全部变异体（06 §4.3）。
//!
//! - `edit_script`：底本＝Golden ① 全部合法 op 形态重张为互斥递增 span 的整脚本；
//! - `dto_catalog`：底本＝Golden ③ 各 DTO 全形态（适用性按注册表的类型级契约事实）；
//! - `vocab_enums`：底本＝Golden ④ 闭集枚举字面量全集（含越域/旧值种子）；
//! - `dispatch_order`：底本＝Golden ⑤ 全部合法 trace。
//!
//! 适用性铁律：只在**契约判其非法**的位点生成变异（如 grounded 翻转仅施加于
//! 携 ts 的 op——ts 缺位时翻转是合法语义变化，不得索取 kill）。

use serde_json::{json, Value};

use crate::common;
use crate::harness::{Mutant, Payload, DTO_SPECS};
use crate::rules;
use linewise_core::{validate_dispatch_order, validate_edit_script, DispatchStep, EditScript};

/// canonical 词表 golden 键 ↔ DTO 注册表类型名。
const VOCAB_ENUMS: &[(&str, &str)] = &[
    ("edit_op_kind", "EditOpKind"),
    ("reason", "Reason"),
    ("mute_reason", "MuteReason"),
    ("token_verdict", "TokenVerdict"),
    ("guard_rule", "GuardRule"),
    ("task_lifecycle", "TaskLifecycle"),
    ("dispatch_step", "DispatchStep"),
    ("cache_entry_class", "CacheEntryClass"),
    ("validation_rule", "ValidationRule"),
];

/// Golden ① → edit 变异底本：全部合法 op 形态、span 重张为 `[i, i+1)` 互斥递增，
/// 作用原文为等长 ASCII（grapheme 边界安全）。变异集随 golden 形态数自动扩展。
fn edit_baseline() -> (String, Value) {
    let golden = common::load_golden("edit_script_forms");
    let forms = golden["legal_forms"]
        .as_array()
        .expect("golden ① legal_forms");
    assert!(!forms.is_empty(), "golden ① 形态集为空");
    let count = forms.len();
    let source: String = (0..count + 15)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect();
    let ops: Vec<Value> = forms
        .iter()
        .enumerate()
        .map(|(i, case)| {
            let mut op = case["op"].clone();
            op["src_span"] = json!({ "start": i, "end": i + 1 });
            op
        })
        .collect();
    (
        source,
        json!({
            "ops": ops,
            "schema_version": golden["schema_version"].clone(),
        }),
    )
}

/// Golden ⑤ → 合法 trace 集（非空）。
fn ok_traces() -> Vec<Value> {
    let golden = common::load_golden("pipeline_dispatch_order");
    golden["order_cases"]
        .as_array()
        .expect("golden ⑤ order_cases")
        .iter()
        .filter(|case| case["outcome"] == json!("ok"))
        .map(|case| case["trace"].clone())
        .filter(|trace| !trace.as_array().is_some_and(|a| a.is_empty()))
        .collect()
}

/// 底本前置断言：变异底本本身必须全绿——否则 kill 断言失去意义。
pub fn assert_baselines_green() {
    let (source, baseline) = edit_baseline();
    let script: EditScript = serde_json::from_value(baseline).expect("edit 变异底本必须可解析");
    validate_edit_script(&source, &script)
        .unwrap_or_else(|errs| panic!("edit 变异底本必须校验全绿: {errs:?}"));
    for trace in ok_traces() {
        let log: Vec<DispatchStep> =
            serde_json::from_value(trace.clone()).expect("golden 合法 trace 必须可解析");
        validate_dispatch_order(&log)
            .unwrap_or_else(|e| panic!("golden 合法 trace {trace:?} 必须校验通过: {e}"));
    }
}

fn edit_script_mutants(out: &mut Vec<Mutant>) {
    let (source, baseline) = edit_baseline();
    let source_len = source.chars().count();
    let ops = baseline["ops"].as_array().expect("ops").clone();
    let push = |out: &mut Vec<Mutant>, rule: &'static str, id: String, json: Value| {
        out.push(Mutant {
            suite: "edit_script",
            rule,
            id,
            payload: Payload::EditScript {
                source: source.clone(),
                json,
            },
        });
    };

    // 脚本层：字段改名／删必填／加未知字段
    let mut unsupported = baseline.clone();
    unsupported["schema_version"] = json!(999);
    push(
        out,
        "unsupported_version",
        "script.schema_version=999".into(),
        unsupported,
    );
    for key in ["ops", "schema_version"] {
        if let Some(m) = rules::rename_key(&baseline, key, &format!("mutated_{key}")) {
            push(out, "rename_field", format!("script.{key}"), m);
        }
        if let Some(m) = rules::drop_key(&baseline, key) {
            push(out, "drop_required", format!("script.{key}"), m);
        }
    }
    if let Some(m) = rules::add_unknown(&baseline) {
        push(out, "add_unknown_field", "script 顶层未知键".to_string(), m);
    }

    for (i, op) in ops.iter().enumerate() {
        // 字段改名：op 层（Option 字段改名 → deny_unknown_fields 杀）
        for key in ["op", "src_span", "new_text", "ts", "grounded", "reason"] {
            if let Some(m) = rules::rename_key(op, key, &format!("mutated_{key}")) {
                push(
                    out,
                    "rename_field",
                    format!("op[{i}].{key}"),
                    rules::replace_op(&baseline, i, m),
                );
            }
        }
        // 字段改名：span 层
        for key in ["start", "end"] {
            if let Some(m) = rules::map_nested(op, "src_span", |span| {
                if let Some(value) = span.remove(key) {
                    span.insert(format!("mutated_{key}"), value);
                }
            }) {
                if m != *op {
                    push(
                        out,
                        "rename_field",
                        format!("op[{i}].src_span.{key}"),
                        rules::replace_op(&baseline, i, m),
                    );
                }
            }
        }
        // 删必填：op 层（ts/grounded/reason 缺省合法，不索取 kill）
        for key in ["op", "src_span"] {
            if let Some(m) = rules::drop_key(op, key) {
                push(
                    out,
                    "drop_required",
                    format!("op[{i}].{key}"),
                    rules::replace_op(&baseline, i, m),
                );
            }
        }
        // 删必填：new_text 仅 Substitute（其余 op 缺 new_text 合法——矩阵半区）
        if op["new_text"].is_string() {
            if let Some(m) = rules::drop_key(op, "new_text") {
                push(
                    out,
                    "drop_required",
                    format!("op[{i}].new_text(仅 Substitute 必携)"),
                    rules::replace_op(&baseline, i, m),
                );
            }
        }
        // 删必填：span 层
        for key in ["start", "end"] {
            if let Some(m) = rules::map_nested(op, "src_span", |span| {
                span.remove(key);
            }) {
                if m != *op {
                    push(
                        out,
                        "drop_required",
                        format!("op[{i}].src_span.{key}"),
                        rules::replace_op(&baseline, i, m),
                    );
                }
            }
        }
        // 删必填：ts 层
        if op["ts"].is_object() {
            for key in ["from_word", "to_word"] {
                if let Some(m) = rules::map_nested(op, "ts", |ts| {
                    ts.remove(key);
                }) {
                    if m != *op {
                        push(
                            out,
                            "drop_required",
                            format!("op[{i}].ts.{key}"),
                            rules::replace_op(&baseline, i, m),
                        );
                    }
                }
            }
        }
        // 枚举换值：op 未知字面量
        if let Some(m) = rules::set_key(op, "op", json!("modify")) {
            push(
                out,
                "enum_swap",
                format!("op[{i}].op=modify(未知字面量)"),
                rules::replace_op(&baseline, i, m),
            );
        }
        // 枚举换值：reason 未知字面量
        if op["reason"].is_string() {
            if let Some(m) = rules::set_key(op, "reason", json!("typo_value")) {
                push(
                    out,
                    "enum_swap",
                    format!("op[{i}].reason=typo_value(未知字面量)"),
                    rules::replace_op(&baseline, i, m),
                );
            }
        }
        // 枚举换值：reason 越域（合法字面量、非法 op 组合——ReasonOpCombination 杀；
        // 「Strip 带 AsrError」＝ADR-U0-05 Q14 变异种子）
        let cross_domain = match op["op"].as_str() {
            Some("delete") | Some("strip") => Some("asr_error"),
            Some("substitute") => Some("filler"),
            _ => None,
        };
        if let Some(literal) = cross_domain {
            if let Some(m) = rules::set_key(op, "reason", json!(literal)) {
                push(
                    out,
                    "enum_swap",
                    format!("op[{i}].reason={literal}(越域组合)"),
                    rules::replace_op(&baseline, i, m),
                );
            }
        }
        // 枚举换值：op 类别互换（字段形态矩阵杀——仅当在场字段使目标形态非法）
        let kind_swaps: &[(&str, &str)] = match op["op"].as_str() {
            Some("delete") if op["ts"].is_object() || op["reason"].is_string() => {
                &[("delete", "keep")]
            }
            Some("strip") => &[("strip", "substitute")],
            Some("substitute") => &[("substitute", "delete"), ("substitute", "strip")],
            _ => &[],
        };
        for (from, to) in kind_swaps {
            if let Some(m) = rules::set_key(op, "op", json!(to)) {
                push(
                    out,
                    "enum_swap",
                    format!("op[{i}].op={from}→{to}(形态矩阵)"),
                    rules::replace_op(&baseline, i, m),
                );
            }
        }
        // grounded 翻转：携 ts 的 op 置 grounded=false（UngroundedNoMute 杀；
        // ts 缺位时翻转合法，不索取 kill）
        if op["ts"].is_object() {
            let from = match &op["grounded"] {
                Value::Null => "null",
                Value::Bool(true) => "true",
                _ => "false",
            };
            if let Some(m) = rules::set_key(op, "grounded", json!(false)) {
                if m != *op {
                    push(
                        out,
                        "grounded_flip",
                        format!("op[{i}].grounded={from}→false(携 ts)"),
                        rules::replace_op(&baseline, i, m),
                    );
                }
            }
        }
        // ts 乱序：from/to 互换（词下标空区间杀）
        if op["ts"].is_object() {
            if let Some(m) = rules::map_nested(op, "ts", |ts| {
                let from_word = ts.get("from_word").cloned().unwrap_or(Value::Null);
                if let Some(to_word) = ts.get("to_word").cloned() {
                    ts.insert("from_word".to_string(), to_word);
                    ts.insert("to_word".to_string(), from_word);
                }
            }) {
                if m != *op {
                    push(
                        out,
                        "ts_reorder",
                        format!("op[{i}].ts from/to 互换(空词区间)"),
                        rules::replace_op(&baseline, i, m),
                    );
                }
            }
        }
        // 加未知字段：op 层／span 层／ts 层
        if let Some(m) = rules::add_unknown(op) {
            push(
                out,
                "add_unknown_field",
                format!("op[{i}] 顶层未知键"),
                rules::replace_op(&baseline, i, m),
            );
        }
        for field in ["src_span", "ts"] {
            if op[field].is_object() {
                if let Some(m) = rules::map_nested(op, field, |inner| {
                    inner.insert("mutated_unknown_field".to_string(), json!(true));
                }) {
                    push(
                        out,
                        "add_unknown_field",
                        format!("op[{i}].{field} 未知键"),
                        rules::replace_op(&baseline, i, m),
                    );
                }
            }
        }
        // span 越界：end 越出原文＋source_len（TrackCorrespondence 杀）
        if let Some(m) = rules::map_nested(op, "src_span", |span| {
            if let Some(end) = span.get("end").and_then(Value::as_u64) {
                span.insert("end".to_string(), json!(end + source_len as u64));
            }
        }) {
            if m != *op {
                push(
                    out,
                    "span_out_of_bounds",
                    format!("op[{i}].src_span.end+{source_len}(越出原文)"),
                    rules::replace_op(&baseline, i, m),
                );
            }
        }
        // span 越界：空区间 start=end（空区间无业务语义，杀）
        if let Some(m) = rules::map_nested(op, "src_span", |span| {
            if let Some(end) = span.get("end").cloned() {
                span.insert("start".to_string(), end);
            }
        }) {
            if m != *op {
                push(
                    out,
                    "span_out_of_bounds",
                    format!("op[{i}].src_span 空区间(start=end)"),
                    rules::replace_op(&baseline, i, m),
                );
            }
        }
    }

    // ts 乱序：相邻 op 互换（span 回退/重叠，TrackCorrespondence 杀）
    for i in 0..ops.len().saturating_sub(1) {
        if let Some(m) = rules::swap_adjacent_ops(&baseline, i) {
            push(
                out,
                "ts_reorder",
                format!("ops[{i}]↔ops[{}](span 回退)", i + 1),
                m,
            );
        }
    }
}

fn dto_catalog_mutants(out: &mut Vec<Mutant>) {
    let catalog = common::load_golden("dto_catalog");
    let catalog_map = catalog.as_object().expect("dto_catalog 为对象");
    for spec in DTO_SPECS {
        let Some(forms) = catalog_map.get(spec.name).and_then(Value::as_array) else {
            continue;
        };
        for (form_index, form) in forms.iter().enumerate() {
            let Some(obj) = form.as_object() else {
                continue;
            };
            // 必填键：tag 形态＝形态自身全部键；否则＝注册表必填 ∩ 在场键
            let required: Vec<String> = if spec.tagged() {
                obj.keys().cloned().collect()
            } else {
                spec.required
                    .iter()
                    .copied()
                    .filter(|key| obj.contains_key(*key))
                    .map(|key| key.to_string())
                    .collect()
            };
            for key in required {
                if let Some(m) = rules::rename_key(form, &key, &format!("mutated_{key}")) {
                    out.push(Mutant {
                        suite: "dto_catalog",
                        rule: "rename_field",
                        id: format!("{}[{form_index}].{key}", spec.name),
                        payload: Payload::Dto {
                            type_name: spec.name,
                            json: m,
                        },
                    });
                }
                if let Some(m) = rules::drop_key(form, &key) {
                    out.push(Mutant {
                        suite: "dto_catalog",
                        rule: "drop_required",
                        id: format!("{}[{form_index}].{key}", spec.name),
                        payload: Payload::Dto {
                            type_name: spec.name,
                            json: m,
                        },
                    });
                }
            }
            if spec.strict_top_level() {
                if let Some(m) = rules::add_unknown(form) {
                    out.push(Mutant {
                        suite: "dto_catalog",
                        rule: "add_unknown_field",
                        id: format!("{}[{form_index}] 顶层未知键", spec.name),
                        payload: Payload::Dto {
                            type_name: spec.name,
                            json: m,
                        },
                    });
                }
            }
        }
    }
}

fn vocab_enum_mutants(out: &mut Vec<Mutant>) {
    let vocab = common::load_golden("canonical_vocab");
    for (vocab_key, type_name) in VOCAB_ENUMS {
        let literals = vocab[vocab_key]["values"]
            .as_array()
            .unwrap_or_else(|| panic!("词表 {vocab_key} 缺 values"));
        for literal in literals {
            let Some(l) = literal.as_str() else { continue };
            out.push(Mutant {
                suite: "vocab_enums",
                rule: "enum_swap",
                id: format!("{type_name}:{l}→{l}_drift(未知字面量)"),
                payload: Payload::Dto {
                    type_name,
                    json: json!(format!("{l}_drift")),
                },
            });
        }
    }
    // 语义种子（06 §4.3 变异集来源）：越域字面量／旧值复活——闭集枚举必拒
    for (type_name, from, to, note) in [
        (
            "MuteReason",
            "filler",
            "asr_error",
            "Substitute 域越入静音域",
        ),
        ("TokenVerdict", "correct", "ok", "旧值复活"),
    ] {
        out.push(Mutant {
            suite: "vocab_enums",
            rule: "enum_swap",
            id: format!("{type_name}:{from}→{to}({note})"),
            payload: Payload::Dto {
                type_name,
                json: json!(to),
            },
        });
    }
}

fn dispatch_mutants(out: &mut Vec<Mutant>) {
    for trace in ok_traces() {
        let steps = trace.as_array().expect("trace 数组").clone();
        let trace_id = steps
            .iter()
            .map(|s| s.as_str().unwrap_or("?"))
            .collect::<Vec<_>>()
            .join(">");
        // 枚举换值：首步换未知字面量（闭集必拒）
        let mut drifted = steps.clone();
        drifted[0] = json!("state_advanced_drift");
        out.push(Mutant {
            suite: "dispatch_order",
            rule: "enum_swap",
            id: format!("[{trace_id}] 首步换未知字面量"),
            payload: Payload::Dispatch {
                json: Value::Array(drifted),
            },
        });
        // ts 乱序：相邻步互换（秩回退，OutOfOrder 杀）
        for i in 0..steps.len().saturating_sub(1) {
            let mut swapped = steps.clone();
            swapped.swap(i, i + 1);
            out.push(Mutant {
                suite: "dispatch_order",
                rule: "ts_reorder",
                id: format!("[{trace_id}] 步[{i}]↔步[{}](秩回退)", i + 1),
                payload: Payload::Dispatch {
                    json: Value::Array(swapped),
                },
            });
        }
        // ts 乱序：重复步（秩不增，OutOfOrder 杀）
        for i in 0..steps.len() {
            let mut duplicated = steps.clone();
            duplicated.insert(i + 1, steps[i].clone());
            out.push(Mutant {
                suite: "dispatch_order",
                rule: "ts_reorder",
                id: format!("[{trace_id}] 步[{i}]重复(秩不增)"),
                payload: Payload::Dispatch {
                    json: Value::Array(duplicated),
                },
            });
        }
        // 删必填：去首步 Dispatched（网络副作用先于意图落盘，MissingDispatched 杀）
        if steps.len() >= 2 {
            let mut dropped = steps.clone();
            dropped.remove(0);
            out.push(Mutant {
                suite: "dispatch_order",
                rule: "drop_required",
                id: format!("[{trace_id}] 去首步 Dispatched"),
                payload: Payload::Dispatch {
                    json: Value::Array(dropped),
                },
            });
        }
    }
}

/// 全部变异体（顺序确定：edit_script → dto_catalog → vocab_enums → dispatch_order）。
pub fn all_mutants() -> Vec<Mutant> {
    let mut out = Vec::new();
    edit_script_mutants(&mut out);
    dto_catalog_mutants(&mut out);
    vocab_enum_mutants(&mut out);
    dispatch_mutants(&mut out);
    out
}
