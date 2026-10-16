//! Golden ①：EditScript v2 全形态契约快照（06 §4.2 L0；ADR-U0-05 Q14）。
//!
//! 覆盖面＝四 op × reason 合法值全集（含缺省）× grounded `{None|true|false}`
//! × ts `{有|无}`，经 [`validate_edit_script`] 逐条全绿后快照。
//! 字段名、枚举字面量、Option 形态、字段规则矩阵（类图 06）任何漂移即红；
//! 矩阵的非法半区（Keep 带 ts、grounded=false 带 ts 等）由 `tests/mutation/`
//! 变异生成器承载必杀断言。

mod common;

use common::{assert_golden, json_of};
use linewise_core::{
    validate_edit_script, EditOp, EditOpKind, EditScript, Reason, Span, WordSpanRange,
    EDIT_SCRIPT_SCHEMA_VERSION,
};
use serde_json::json;

/// 单形态用例的公共原文：span `[0,5)` 覆盖 `hello`（ASCII，grapheme 边界安全）。
const CASE_SOURCE: &str = "hello world";

/// EditScript 包装层形态用例的原文。
const WRAP_SOURCE: &str = "um hello world";

/// 按「op / reason / grounded / ts」生成稳定用例 id。
fn case_id(
    op: EditOpKind,
    reason: Option<Reason>,
    grounded: Option<bool>,
    ts: Option<WordSpanRange>,
) -> String {
    let op_name = serde_json::to_string(&op).unwrap();
    let reason_name = match reason {
        Some(r) => serde_json::to_string(&r).unwrap(),
        None => "none".to_string(),
    };
    let grounded_name = match grounded {
        None => "none",
        Some(true) => "true",
        Some(false) => "false",
    };
    let ts_name = match ts {
        Some(t) => format!("{}-{}", t.from_word, t.to_word),
        None => "none".to_string(),
    };
    format!("{op_name}/{reason_name}/grounded={grounded_name}/ts={ts_name}")
}

/// 遍历四 op × reason 值域 × grounded 三态 × ts 两态，保留全部**合法**形态
/// （非法组合不出现在正例 golden——它们是变异负例的领地）。
fn legal_forms() -> Vec<(String, EditOp)> {
    let mut cases = Vec::new();
    let reasons_for = |kind: EditOpKind| -> Vec<Option<Reason>> {
        let all = [
            Reason::StutterRepeat,
            Reason::Filler,
            Reason::Interjection,
            Reason::NonSpeech,
            Reason::AsrError,
            Reason::SelfCorrection,
        ];
        let mut v: Vec<Option<Reason>> = vec![None];
        v.extend(
            all.iter()
                .copied()
                .filter(|r| r.is_legal_for(kind))
                .map(Some),
        );
        v
    };
    for kind in [
        EditOpKind::Keep,
        EditOpKind::Delete,
        EditOpKind::Substitute,
        EditOpKind::Strip,
    ] {
        for reason in reasons_for(kind) {
            for grounded in [None, Some(true), Some(false)] {
                for ts in [
                    None,
                    Some(WordSpanRange {
                        from_word: 0,
                        to_word: 3,
                    }),
                ] {
                    // 字段规则矩阵（类图 06）：Keep/Strip 免 ts；无据修正禁静音 ts
                    if matches!(kind, EditOpKind::Keep | EditOpKind::Strip) && ts.is_some() {
                        continue;
                    }
                    if grounded == Some(false) && ts.is_some() {
                        continue;
                    }
                    let op = EditOp {
                        op: kind,
                        src_span: Span { start: 0, end: 5 },
                        new_text: (kind == EditOpKind::Substitute).then(|| "hallo".to_string()),
                        ts,
                        grounded,
                        reason,
                    };
                    cases.push((case_id(kind, reason, grounded, ts), op));
                }
            }
        }
    }
    cases
}

/// EditScript 包装层代表形态：三 op 依序、全绿。
fn wrapper_script() -> EditScript {
    EditScript {
        ops: vec![
            EditOp {
                op: EditOpKind::Delete,
                src_span: Span { start: 0, end: 2 },
                new_text: None,
                ts: Some(WordSpanRange {
                    from_word: 0,
                    to_word: 1,
                }),
                grounded: Some(true),
                reason: Some(Reason::Filler),
            },
            EditOp {
                op: EditOpKind::Keep,
                src_span: Span { start: 3, end: 8 },
                new_text: None,
                ts: None,
                grounded: None,
                reason: None,
            },
            EditOp {
                op: EditOpKind::Substitute,
                src_span: Span { start: 9, end: 14 },
                new_text: Some("word".to_string()),
                ts: Some(WordSpanRange {
                    from_word: 3,
                    to_word: 4,
                }),
                grounded: Some(true),
                reason: Some(Reason::AsrError),
            },
        ],
        schema_version: EDIT_SCRIPT_SCHEMA_VERSION,
    }
}

#[test]
fn golden_edit_script_full_forms() {
    let forms = legal_forms();
    // 49 = Keep 3 ＋ Delete 25 ＋ Substitute 15 ＋ Strip 6（合法形态计数进快照注释位）
    assert_eq!(forms.len(), 49, "合法形态全集计数漂移");

    let mut entries = Vec::new();
    for (id, op) in &forms {
        // 正例铁律：golden 内每个形态必须校验全绿，否则快照在说谎
        let script = EditScript {
            ops: vec![op.clone()],
            schema_version: EDIT_SCRIPT_SCHEMA_VERSION,
        };
        validate_edit_script(CASE_SOURCE, &script)
            .unwrap_or_else(|errs| panic!("自称合法的形态 {id} 校验失败: {errs:?}"));
        // 序列化往返一致（serde 形态自洽）
        let json = json_of(op);
        let back: EditOp = serde_json::from_value(json.clone())
            .unwrap_or_else(|e| panic!("形态 {id} 反序列化失败: {e}"));
        assert_eq!(&back, op, "形态 {id} 往返不一致");
        entries.push(json!({ "id": id, "op": json }));
    }

    let wrapper = wrapper_script();
    validate_edit_script(WRAP_SOURCE, &wrapper)
        .unwrap_or_else(|errs| panic!("wrapper 形态校验失败: {errs:?}"));

    assert_golden(
        "edit_script_forms",
        &json!({
            "schema_version": EDIT_SCRIPT_SCHEMA_VERSION,
            "case_source": CASE_SOURCE,
            "case_src_span": json_of(&Span { start: 0, end: 5 }),
            "legal_forms": entries,
            "edit_script_wrapper": {
                "source": WRAP_SOURCE,
                "script": json_of(&wrapper),
                "validation": "ok",
            },
        }),
    );
}
