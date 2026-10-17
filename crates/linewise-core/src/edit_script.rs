//! 编辑脚本模型（EditOp v2）：原始轨到清洗轨的可审计变换记录。
//!
//! 依据：06-技术架构 §3.5（EditOp v2）＋《契约变更单 U0》ADR-U0-05 Q14
//! （Reason 细分枚举冻结）＋ 类图 06「EditOp v2 字段规则矩阵」。
//!
//! Strip＝非语音标记（如 `[音乐]`、`♪`）：不静音、免音频 ts，保留 src_span 与 reason。
//! grounded 逐条判定（`Option<bool>`；None＝未判定）；`Some(false)`＝无据修正：
//! 仅角标、永不静音、永不自动进判分基准——免静音半边由
//! [`crate::validate::ValidationRule::UngroundedNoMute`] 强制（禁携 ts），
//! 「不自动应用/不入判分基准」半边由
//! [`crate::guard::apply_edit_script`] 隔离强制（按保留处理；采纳走
//! [`crate::guard::adopt_ungrounded`] 显式命令）。

use crate::timing::WordSpanRange;
use serde::{Deserialize, Serialize};

/// 当前 EditOp schema 版本。
///
/// EditOp 升级 → `domain_schema_version` +1 → 触发 storage 迁移（06 §3.4）。
/// v2＝四分类（Keep/Delete/Substitute/Strip）＋ src_span/ts/grounded/reason 字段面。
pub const EDIT_SCRIPT_SCHEMA_VERSION: u32 = 2;

/// 原文字符区间。
///
/// 单位＝**Unicode 标量值序数**（`char` 计数；非字节偏移、非 grapheme cluster 序数），
/// 半开区间 `[start, end)`；边界不得切开 grapheme cluster（由
/// [`crate::validate::ValidationRule::GraphemeBoundary`] 强制）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Span {
    /// 起始（含），Unicode 标量值序数
    pub start: u32,
    /// 结束（不含），Unicode 标量值序数；恒有 `start < end`（空区间无业务语义）
    pub end: u32,
}

/// 编辑操作四分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditOpKind {
    /// 保留原文片段。
    Keep,
    /// 删除原文片段（入免责词表，不进判分基准）。
    Delete,
    /// 替换为模型给出的新文本。
    Substitute,
    /// 非语音标记剥离：不静音、免音频 ts。
    Strip,
}

/// 修正原因细分枚举（ADR-U0-05 Q14 冻结；与 04-业务逻辑 §6 有据修正口径一一对应）。
///
/// 合法组合按 op 约束（由
/// [`crate::validate::ValidationRule::ReasonOpCombination`] 强制）：
/// - `Delete` → `StutterRepeat | Filler | Interjection | NonSpeech`
/// - `Substitute` → `AsrError | SelfCorrection`
/// - `Strip` → 仅 `NonSpeech`
/// - `Keep` → 无 reason
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// 结巴重复（Delete 域）
    StutterRepeat,
    /// 填充词（Delete 域）
    Filler,
    /// 语气插入词（Delete 域）
    Interjection,
    /// 非语音内容（Delete/Strip 域）
    NonSpeech,
    /// 明显 ASR 错字：音近/形近（Substitute 域）
    AsrError,
    /// 自我修正取后段（Substitute 域）
    SelfCorrection,
}

impl Reason {
    /// 该 reason 值对给定 op 是否合法（ADR-U0-05 Q14 组合矩阵；Keep 无 reason）。
    pub const fn is_legal_for(self, op: EditOpKind) -> bool {
        matches!(
            (op, self),
            (
                EditOpKind::Delete,
                Reason::StutterRepeat | Reason::Filler | Reason::Interjection | Reason::NonSpeech
            ) | (
                EditOpKind::Substitute,
                Reason::AsrError | Reason::SelfCorrection
            ) | (EditOpKind::Strip, Reason::NonSpeech)
        )
    }
}

/// 单个编辑操作（EditOp v2，06 §3.5 / 类图 06 字段规则矩阵）。
///
/// 字段形态由 [`crate::validate::ValidationRule::OpFieldShape`] 强制：
/// `new_text` 仅 Substitute 必携；`ts` 仅 Delete/Substitute 携带（Strip 免）；
/// Keep 不携 new_text/ts/reason。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditOp {
    /// 操作分类
    pub op: EditOpKind,
    /// 原文字符区间（Unicode 标量值序数）
    pub src_span: Span,
    /// 替换后的文本；仅 Substitute 携带
    pub new_text: Option<String>,
    /// 音频时间戳（词下标区间）；仅 Delete/Substitute 携带、Strip 免；静音预处理消费
    pub ts: Option<WordSpanRange>,
    /// 逐条锚定判定：None＝未判定；Some(false)＝无据修正（仅角标，永不静音）
    pub grounded: Option<bool>,
    /// 修正原因细分；合法值域按 [`Reason::is_legal_for`] 约束
    pub reason: Option<Reason>,
}

/// 编辑脚本：原始轨 → 清洗轨 的操作序列。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditScript {
    /// 依序应用的编辑操作
    pub ops: Vec<EditOp>,
    /// schema 版本（＝[`EDIT_SCRIPT_SCHEMA_VERSION`]；升级即 +1 触发 storage 迁移）
    pub schema_version: u32,
}

impl Default for EditScript {
    fn default() -> Self {
        Self {
            ops: Vec::new(),
            schema_version: EDIT_SCRIPT_SCHEMA_VERSION,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip<T: Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
        let json = serde_json::to_string(value).expect("serialize");
        serde_json::from_str(&json).expect("deserialize")
    }

    fn sample_op(op: EditOpKind) -> EditOp {
        EditOp {
            op,
            src_span: Span { start: 0, end: 3 },
            new_text: (op == EditOpKind::Substitute).then(|| "world".to_string()),
            ts: matches!(op, EditOpKind::Delete | EditOpKind::Substitute).then_some(
                WordSpanRange {
                    from_word: 0,
                    to_word: 1,
                },
            ),
            grounded: Some(true),
            reason: match op {
                EditOpKind::Delete => Some(Reason::Filler),
                EditOpKind::Substitute => Some(Reason::AsrError),
                EditOpKind::Strip => Some(Reason::NonSpeech),
                EditOpKind::Keep => None,
            },
        }
    }

    #[test]
    fn edit_script_serde_roundtrip_all_kinds() {
        let script = EditScript {
            ops: vec![
                sample_op(EditOpKind::Keep),
                sample_op(EditOpKind::Delete),
                sample_op(EditOpKind::Substitute),
                sample_op(EditOpKind::Strip),
            ],
            schema_version: EDIT_SCRIPT_SCHEMA_VERSION,
        };
        let json = serde_json::to_string(&script).expect("serialize");
        for kind in ["\"keep\"", "\"delete\"", "\"substitute\"", "\"strip\""] {
            assert!(json.contains(kind), "missing op tag {kind} in {json}");
        }
        assert_eq!(roundtrip(&script), script);
    }

    #[test]
    fn default_carries_current_schema_version() {
        assert_eq!(
            EditScript::default().schema_version,
            EDIT_SCRIPT_SCHEMA_VERSION
        );
        assert_eq!(EDIT_SCRIPT_SCHEMA_VERSION, 2);
    }

    #[test]
    fn unknown_reason_value_is_rejected() {
        // 变异负例（ADR-U0-05 Q14 验证条款）：未知 reason 值必拒
        let bad = r#"{"op":"delete","src_span":{"start":0,"end":3},"new_text":null,"ts":null,"grounded":true,"reason":"typo_value"}"#;
        assert!(serde_json::from_str::<EditOp>(bad).is_err());
    }

    #[test]
    fn unknown_op_kind_is_rejected() {
        let bad = r#"{"op":"merge","src_span":{"start":0,"end":3},"new_text":null,"ts":null,"grounded":null,"reason":null}"#;
        assert!(serde_json::from_str::<EditOp>(bad).is_err());
    }

    #[test]
    fn unknown_field_is_rejected() {
        // 变异负例：加未知字段必须被杀（deny_unknown_fields）
        let bad = r#"{"op":"keep","src_span":{"start":0,"end":3},"new_text":null,"ts":null,"grounded":null,"reason":null,"bogus":1}"#;
        assert!(serde_json::from_str::<EditOp>(bad).is_err());
    }

    #[test]
    fn missing_required_field_is_rejected() {
        // 变异负例：删必填字段（schema_version / src_span）必拒
        assert!(serde_json::from_str::<EditScript>(r#"{"ops":[]}"#).is_err());
        assert!(serde_json::from_str::<EditOp>(
            r#"{"op":"keep","new_text":null,"ts":null,"grounded":null,"reason":null}"#
        )
        .is_err());
    }

    #[test]
    fn reason_legality_matrix() {
        // Q14 组合矩阵：合法面
        assert!(Reason::Filler.is_legal_for(EditOpKind::Delete));
        assert!(Reason::NonSpeech.is_legal_for(EditOpKind::Strip));
        assert!(Reason::SelfCorrection.is_legal_for(EditOpKind::Substitute));
        // 非法面（负例种子在 validate 模块按规则整测）
        assert!(!Reason::AsrError.is_legal_for(EditOpKind::Strip));
        assert!(!Reason::AsrError.is_legal_for(EditOpKind::Delete));
        assert!(!Reason::Filler.is_legal_for(EditOpKind::Substitute));
        assert!(!Reason::Filler.is_legal_for(EditOpKind::Keep));
    }
}
