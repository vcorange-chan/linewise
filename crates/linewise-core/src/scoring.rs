//! 打分模型（ADR-U0-05 Q15 冻结）：`TokenVerdict` 逐词判定。
//!
//! score 纯函数本体（判分算法＋LLD3 §14.2 八情形 golden）依赖 normalizer
//! 插件（每语种 2–5 人日）与免责词表/grounded 输入，登记 LLD3/score 批
//! 落地，本批只冻类型面＋serde 判据，不写占位 stub。
//!
//! 同名碰撞消解（06 §3.6 verify 侧）：`verify_equivalence` 的判定枚举
//! 定名 `EquivalenceVerdict{Pass, Mismatch{locations}}`（非本模块
//! `TokenVerdict`、非旧三值 `Verdict`），随 trait 批（K2）落地——本批
//! 预占定名、不落类型，防后批抢名。

use serde::{Deserialize, Serialize};

/// 逐词判定（ADR-U0-05 Q15 冻结；渲染三分法语义随枚举承载，颜色呈现属
/// ViewContract，core 不实现）。
///
/// 渲染三分法（LLD3 §14.2 表，逐值对应）：
/// - [`TokenVerdict::Correct`]：**静默判对、不渲染**——含缩写/日常快读
///   （I am/I'm、want to/wanna、going to/gonna，保留原形不规范化、无开关）、
///   标点、大小写；
/// - [`TokenVerdict::Marked`]：黄＋显示原文词（同音词，不判错但标注）；
/// - [`TokenVerdict::Wrong`]：红＋显示原文词（真错词）；
/// - [`TokenVerdict::Extra`]：用户多写词——不计分、独立标注、触发复查。
///
/// 旧值 `ok / same_pronounce / abbreviation / punct_case`（及旧三值
/// `partial / incorrect`）序列化必拒（枚举闭集默认拒未知值，负例锁定）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenVerdict {
    /// 正确（静默判对、不渲染；含缩写/大小写/口语快读）
    Correct,
    /// 同音词（黄＋显示原文词，不判错但标注）
    Marked,
    /// 真错词（红＋显示原文词）
    Wrong,
    /// 多写词（不计分、独立标注、触发复查；占对齐槽位）
    Extra,
}

/// 打分结果（类图冻结面：删 `extra_words`，`tokens` 承载全部）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScoringResult {
    /// 所属句
    pub sentence_id: String,
    /// 与清洗版逐词对齐后的逐词判定；位置即对齐位置
    /// （Extra＝用户多写词，占槽位，不设独立字段）
    pub tokens: Vec<TokenVerdict>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_verdict_serde_literals_are_frozen() {
        // Q15 冻结字面量＝snake_case 四值（canonical 枚举 golden）
        assert_eq!(
            serde_json::to_string(&TokenVerdict::Correct).unwrap(),
            r#""correct""#
        );
        assert_eq!(
            serde_json::to_string(&TokenVerdict::Marked).unwrap(),
            r#""marked""#
        );
        assert_eq!(
            serde_json::to_string(&TokenVerdict::Wrong).unwrap(),
            r#""wrong""#
        );
        assert_eq!(
            serde_json::to_string(&TokenVerdict::Extra).unwrap(),
            r#""extra""#
        );
        for literal in ["\"correct\"", "\"marked\"", "\"wrong\"", "\"extra\""] {
            let verdict: TokenVerdict = serde_json::from_str(literal).expect(literal);
            assert_eq!(
                serde_json::to_string(&verdict).unwrap(),
                literal,
                "roundtrip {literal}"
            );
        }
    }

    #[test]
    fn token_verdict_legacy_values_are_rejected() {
        // 变异负例：旧值必拒（枚举改名＝schema 演进，旧字面量不得复活）
        for legacy in [
            "\"ok\"",
            "\"same_pronounce\"",
            "\"abbreviation\"",
            "\"punct_case\"",
            "\"partial\"",
            "\"incorrect\"",
        ] {
            assert!(
                serde_json::from_str::<TokenVerdict>(legacy).is_err(),
                "legacy literal {legacy} must be rejected"
            );
        }
    }

    #[test]
    fn scoring_result_carries_extra_in_tokens() {
        // 结构断言：多写词＝Extra 进 tokens，不设独立字段（类图冻结面）
        let result = ScoringResult {
            sentence_id: "sent-042".to_string(),
            tokens: vec![
                TokenVerdict::Correct,
                TokenVerdict::Wrong,
                TokenVerdict::Extra,
                TokenVerdict::Marked,
            ],
        };
        let json = serde_json::to_string(&result).unwrap();
        assert_eq!(
            json,
            r#"{"sentence_id":"sent-042","tokens":["correct","wrong","extra","marked"]}"#
        );
        let back: ScoringResult = serde_json::from_str(&json).unwrap();
        assert_eq!(back, result);
    }

    #[test]
    fn scoring_result_unknown_field_is_rejected() {
        // 变异负例：字段集冻结（extra_words 旧字段名必拒，不得旁加）
        let bad = r#"{"sentence_id":"s","tokens":[],"extra_words":["a"]}"#;
        assert!(serde_json::from_str::<ScoringResult>(bad).is_err());
    }
}
