//! 三层护栏（工序 3「句内受限重写」的校验与回退，04 §3 / 05 工序3）。
//!
//! - 护栏① [`enforce_rule_lock`]（规则锁，04 层一）：白名单编辑类型
//!   （[`Reason`] 枚举即白名单——非 Keep 操作必携合法 reason）、
//!   不可变 token 硬锁（数字/日期/金额字符类检测＋英文数字词＋
//!   [`ProperNounLexicon`] 专名接口，以及链接/显式公式的完整源区间）、句边界不可变（操作序列必须恰好
//!   铺满 `[0, len)`）、单句改动率 >20% 整句回退（token 口径＝非 Keep
//!   （含 Strip）操作覆盖的词数/句词总数，04 §3「token 占比」）。
//! - 护栏② [`SemanticVerifier`]（语义保真交叉校验，04 层二）：
//!   core 只定义**协议类型**（[`EquivalenceVerdict`]）与**调用时机**
//!   （[`guard_rewrite`]：护栏①全过才调用，命中即不花语义校验成本）；
//!   实现归 provider 侧 verify_equivalence（06 §3.6 三校验分界）。
//! - 护栏③ [`token_diff`]（diff 可视化，04 层三）：词级删/改/增清单
//!   （[`TokenDiff`]）供 UI 逐句展示与一键还原；原始版永久保留由
//!   双轨模型承担，本模块零删除。
//!
//! [`apply_edit_script`] 派生清洗文本（＝判分基准）时**隔离无据修正**
//! （`grounded == Some(false)` 按保留处理——04 §6 三源「默认不应用、
//! 永不自动进判分基准」，仅角标/待采纳语义；采纳走 [`adopt_ungrounded`]
//! 显式命令，[`token_diff`] 仍列全量 diff 供待采纳呈现）。
//!
//! 前置：编辑脚本已通过 [`crate::validate::validate_edit_script`]
//! （格式层，06 §3.3 边界④）；本模块只裁**业务规则**，不重复格式校验。

use std::fmt;

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

use crate::edit_script::{EditOpKind, EditScript, Span};
use crate::task::split_tagged;

#[path = "guard_literals.rs"]
mod literals;

/// 护栏①规则清单（规则 ↔ 负例一一对应，13 §1.2 夹具行「不可变 token」
/// 「大改句」即后两行规则的负例来源）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuardRule {
    /// 白名单编辑类型：非 Keep 操作必携 reason 且组合合法
    /// （[`Reason::is_legal_for`]；Reason 枚举即白名单，越权编辑零容忍）。
    ReasonWhitelist,
    /// 不可变 token 硬锁：数字/日期/金额（span 字符类检测——含数字或
    /// 货币符即不可变；日期/金额必含数字，一并覆盖；英文数字词
    /// 「three/first…」以词面判，见 [`EN_NUMBER_WORDS`]。CJK 数字词
    /// 「一/二/百」与日常词同形、词面不可判，归后续语种插件）与
    /// 专名（[`ProperNounLexicon`]）、链接与显式公式被删/改/剥即回退。
    ImmutableToken,
    /// 句边界不可变：操作序列必须恰好铺满句文本 `[0, len)`——首起 0、
    /// 无缝衔接、尾收 len；缺口/越界＝动了句边界。
    SentenceBoundary,
    /// 单句改动率 >20% 整句回退（token 口径＝非 Keep（含 Strip——剥除
    /// 非语音标记同样改变 token 序列，保守计满）操作覆盖的词数/句词
    /// 总数；04 §3「token 占比」）。
    ChangeRate,
}

/// 单条护栏①命中：命中规则＋定位描述。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuardViolation {
    /// 命中的规则
    pub rule: GuardRule,
    /// 定位与差异描述（op 下标/词/区间）
    pub detail: String,
}

impl fmt::Display for GuardViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "guard rule lock failed [{:?}]: {}",
            self.rule, self.detail
        )
    }
}

impl std::error::Error for GuardViolation {}

fn violation(rule: GuardRule, detail: String) -> GuardViolation {
    GuardViolation { rule, detail }
}

/// 专名词典接口（不可变 token 的专名半边）。
///
/// 字符类检测覆盖数字/日期/金额，结构化源区间覆盖显式公式/URL。
/// 人名/专有名词无可靠字符类特征，经本接口注入——实现归 L2
/// （NER 结果或用户词表），core 只定
/// 协议。[`NoProperNouns`] 为空词典兜底（全部放行）。
pub trait ProperNounLexicon {
    /// 该词是否为专名（不可变）。
    fn is_proper_noun(&self, word: &str) -> bool;
}

/// 空专名词典：全部放行（本批无专名数据；接入后替换注入）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoProperNouns;

impl ProperNounLexicon for NoProperNouns {
    fn is_proper_noun(&self, _word: &str) -> bool {
        false
    }
}

/// 不可变字符类：ASCII/全角数字（日期与金额必含数字，一并覆盖）＋
/// 常用货币符。
const fn is_immutable_scalar(c: char) -> bool {
    c.is_ascii_digit()
        || matches!(
            c,
            '０'..='９' | '$' | '＄' | '€' | '£' | '￡' | '¥' | '￥' | '₹' | '₩'
        )
}

/// 英文数字词（基数/序数，小写词面）：数字的英文书写形式与字符类检测
/// 一并覆盖「数字」不可变半边（04 §3 未按书写形式豁免——「three」→
/// 「four」与「3」→「4」同属数字被改；命中即回退，方向保守）。
/// 「one」等兼作日常词的成员保留在锁内：误锁的代价＝整句回退原文
/// （安全方向），漏锁的代价＝数字被无据改写。罗马数字等其余书写系统
/// 归后续语种插件（同 CJK 数字词口径）。
pub(crate) const EN_NUMBER_WORDS: &[&str] = &[
    // 基数
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
    "thirty",
    "forty",
    "fifty",
    "sixty",
    "seventy",
    "eighty",
    "ninety",
    "hundred",
    "thousand",
    "million",
    "billion",
    "trillion",
    // 序数
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "eleventh",
    "twelfth",
    "thirteenth",
    "fourteenth",
    "fifteenth",
    "sixteenth",
    "seventeenth",
    "eighteenth",
    "nineteenth",
    "twentieth",
    "thirtieth",
    "fortieth",
    "fiftieth",
    "sixtieth",
    "seventieth",
    "eightieth",
    "ninetieth",
    "hundredth",
    "thousandth",
    "millionth",
    "billionth",
];

/// 按 Unicode 标量值序数切片（`Span` 单位约定，[`crate::edit_script::Span`]）。
pub(crate) fn slice_span(source: &str, span: Span) -> String {
    source
        .chars()
        .skip(span.start as usize)
        .take((span.end - span.start) as usize)
        .collect()
}

/// 词级切分单元：词文本＋在所属文本内的标量值区间。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WordSegment {
    pub span: Span,
    pub text: String,
}

/// UAX#29 词边界切分（标点自成一段）：丢弃纯标点/空白段——判分与
/// diff 共用的词粒度口径（标点忽略，04 §5）。
pub(crate) fn word_segments(text: &str) -> Vec<WordSegment> {
    let mut offset = 0u32;
    text.split_word_bounds()
        .filter_map(|segment| {
            let start = offset;
            offset += segment.chars().count() as u32;
            segment
                .chars()
                .any(char::is_alphanumeric)
                .then(|| WordSegment {
                    span: Span { start, end: offset },
                    text: segment.to_string(),
                })
        })
        .collect()
}

/// 护栏①规则锁：任一规则命中即失败（一次报全，供诊断与夹具断言）；
/// 命中 ⇒ 调用方整句回退原文（04 层一「改动即回退」）。
///
/// 改动率＝被非 Keep（含 Strip）操作触及的词数 / 句词总数
/// （[`word_segments`] 词粒度＝04 §3「token 占比」口径；部分覆盖的词按
/// 整词计），整数比较（`changed * 5 > total`）避免浮点；恰 20% 不回退
/// （口径＝「>20%」，04 §3 层一）。
pub fn enforce_rule_lock(
    source: &str,
    script: &EditScript,
    lexicon: &dyn ProperNounLexicon,
) -> Result<(), Vec<GuardViolation>> {
    let mut violations = Vec::new();
    let char_len = source.chars().count() as u32;

    // 规则：句边界不可变（恰好铺满 [0, len)）
    let mut cursor = 0u32;
    for (index, op) in script.ops.iter().enumerate() {
        if op.src_span.start != cursor {
            violations.push(violation(
                GuardRule::SentenceBoundary,
                format!(
                    "op[{index}] src_span 未衔接前段（start={} ≠ 期望 {}）——操作序列必须恰好铺满 [0, {char_len}）",
                    op.src_span.start, cursor,
                ),
            ));
        }
        cursor = op.src_span.end;
    }
    if cursor != char_len {
        violations.push(violation(
            GuardRule::SentenceBoundary,
            format!("操作序列尾端 {cursor} ≠ 句长 {char_len}（缺口或越界＝动句边界）"),
        ));
    }

    // 先在完整原文建立保护范围；局部编辑不能改变词典看到的词面。
    let mut protected: Vec<Span> = word_segments(source)
        .into_iter()
        .filter(|word| {
            word.text.chars().any(is_immutable_scalar)
                || EN_NUMBER_WORDS.contains(&word.text.to_lowercase().as_str())
                || lexicon.is_proper_noun(&word.text)
        })
        .map(|word| word.span)
        .collect();
    // Structured literals include punctuation: a word-only dictionary cannot
    // protect a URL slash, an equation operator, or a formula's delimiters.
    protected.extend(literals::protected_spans(source));
    // 数字的符号、小数点、日期分隔符、金额符同属整个数值。
    let chars: Vec<char> = source.chars().collect();
    let numeric = |c: char| {
        is_immutable_scalar(c)
            || matches!(
                c,
                '+' | '-' | '−' | '－' | '.' | '．' | ',' | '/' | ':' | '%'
            )
    };
    let mut i = 0;
    while i < chars.len() {
        if !numeric(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && numeric(chars[i]) {
            i += 1;
        }
        if chars[start..i].iter().copied().any(is_immutable_scalar) {
            protected.push(Span {
                start: start as u32,
                end: i as u32,
            });
        }
    }

    // 规则：白名单编辑类型＋不可变 token（逐非 Keep 操作）
    for (index, op) in script.ops.iter().enumerate() {
        let span = op.src_span;
        let span_text = slice_span(source, span);

        // 白名单：Reason 枚举即白名单
        match op.reason {
            None if op.op != EditOpKind::Keep => violations.push(violation(
                GuardRule::ReasonWhitelist,
                format!(
                    "op[{index}] {span_text:?} 越权编辑：非 Keep 操作必携 reason（Reason 枚举即白名单）"
                ),
            )),
            Some(reason) if !reason.is_legal_for(op.op) => violations.push(violation(
                GuardRule::ReasonWhitelist,
                format!(
                    "op[{index}] {span_text:?} 越权编辑：reason {reason:?} 与 op {:?} 组合非法",
                    op.op
                ),
            )),
            _ => {}
        }

        // 不可变 token：字符类（数字/日期/金额）＋英文数字词＋专名词典，逐词判
        if op.op != EditOpKind::Keep {
            if span_text.chars().any(is_immutable_scalar) {
                violations.push(violation(
                    GuardRule::ImmutableToken,
                    format!(
                        "op[{index}] 不可变 token（数字/日期/金额）被改动: {span_text:?} {span:?}"
                    ),
                ));
            }
            if protected
                .iter()
                .any(|p| span.start < p.end && p.start < span.end)
            {
                violations.push(violation(
                    GuardRule::ImmutableToken,
                    format!("op[{index}] intersects protected source token: {span:?}"),
                ));
            }
        }
    }

    // 规则：单句改动率 >20% 整句回退（token 口径；13 §1.2「大改句：
    // 单句改动 token >20%」——被非 Keep（含 Strip）操作触及的词数/句词
    // 总数，部分覆盖按整词计）
    let words = word_segments(source);
    let total_tokens = words.len() as u64;
    let changed_tokens = words
        .iter()
        .filter(|word| {
            script.ops.iter().any(|op| {
                op.op != EditOpKind::Keep
                    && op.src_span.start < word.span.end
                    && word.span.start < op.src_span.end
            })
        })
        .count() as u64;
    if changed_tokens * 5 > total_tokens {
        violations.push(violation(
            GuardRule::ChangeRate,
            format!(
                "单句改动率 {changed_tokens}/{total_tokens} token > 20%（非 Keep（含 Strip）操作覆盖词数/句词总数）"
            ),
        ));
    }

    if violations.is_empty() {
        Ok(())
    } else {
        Err(violations)
    }
}

/// 应用编辑脚本派生清洗文本（raw → clean；护栏②的校验对象＝判分基准）。
///
/// Delete/Strip 段移除、Substitute 段换入 `new_text`、Keep 段保留；
/// **无据修正隔离**（04 §6 三源、LLD3 §14.2 第 8 行）：`grounded ==
/// Some(false)` 的操作按保留原文处理——默认不应用、永不自动进判分
/// 基准，仅角标/待采纳语义；采纳走 [`adopt_ungrounded`] 显式命令。
/// `grounded == None`（未判定）不属无据修正，按可应用处理（与
/// [`crate::validate::ValidationRule::UngroundedNoMute`] 同只对
/// `Some(false)` 强制）。
/// 缝隙（未铺满段）按保留兜底——确定性、零信息丢失；缝隙本身已由
/// 护栏① [`GuardRule::SentenceBoundary`] 命中回退，不达此处。
pub fn apply_edit_script(source: &str, script: &EditScript) -> String {
    apply_selected_script(source, script, false)
}

fn apply_selected_script(source: &str, script: &EditScript, adopted: bool) -> String {
    let char_len = source.chars().count() as u32;
    let mut out = String::new();
    let mut cursor = 0u32;
    for op in &script.ops {
        if op.src_span.start > cursor {
            out.push_str(&slice_span(
                source,
                Span {
                    start: cursor,
                    end: op.src_span.start,
                },
            ));
        }
        if op.grounded == Some(false) && !adopted {
            // 无据修正隔离：按保留处理，不写入清洗版/判分基准
            out.push_str(&slice_span(source, op.src_span));
        } else {
            match op.op {
                EditOpKind::Keep => out.push_str(&slice_span(source, op.src_span)),
                EditOpKind::Delete | EditOpKind::Strip => {}
                EditOpKind::Substitute => out.push_str(op.new_text.as_deref().unwrap_or("")),
            }
        }
        cursor = op.src_span.end;
    }
    if cursor < char_len {
        out.push_str(&slice_span(
            source,
            Span {
                start: cursor,
                end: char_len,
            },
        ));
    }
    out
}

/// 显式采纳无据修正（04 §6「默认不应用，用户逐句采纳才生效」）：
/// 采纳是文字应用选择，不能制造音频证据。返回独立选择记录。
pub fn adopt_ungrounded(script: &EditScript) -> AdoptedEditScript {
    AdoptedEditScript {
        script: script.clone(),
    }
}

/// 用户显式采纳的脚本。原证据逐条保留，静音只能消费原脚本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdoptedEditScript {
    script: EditScript,
}

impl AdoptedEditScript {
    /// 原证据，用户同意不改变 grounded。
    pub fn script(&self) -> &EditScript {
        &self.script
    }

    /// 把采纳选择应用到文字。
    pub fn apply(&self, source: &str) -> String {
        apply_selected_script(source, &self.script, true)
    }
}

/// 护栏②语义交叉校验协议（04 层二；06 §3.6 三校验分界——语义等价在
/// provider）。
///
/// core 只定义协议与调用时机（[`guard_rewrite`]）；实现归 L2 独立 LLM
/// （异构厂商模型）的 verify_equivalence——判定与执行分离：只出判定、
/// 不出改写稿。偏离 ⇒ 回退原文＋人工复核标记。
pub trait SemanticVerifier {
    /// 命题/事实/意图等价判定：`original`＝句原文，`edited`＝脚本派生
    /// 清洗文本（[`apply_edit_script`] 产物）。
    fn verify_equivalence(&self, original: &str, edited: &str) -> EquivalenceVerdict;
}

/// 护栏②判定（06 §3.6 定名：`EquivalenceVerdict{Pass, Mismatch{locations}}`，
///
/// 入站严格键集（serde 内部 tag 枚举的 `deny_unknown_fields` 官方无效，
/// 见 [`crate::task::CancelSettlement`] 注）：`Deserialize` 手写——先收
/// 全量、按 `verdict` 白名单分派到 `deny_unknown_fields` 载荷结构。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum EquivalenceVerdict {
    /// 语义等价（命题/事实/意图无损）
    Pass,
    /// 语义偏离：定位描述，驱动整句回退＋人工复核标记
    Mismatch {
        /// 偏离定位（provider 侧给出；人工复核的导航信息）
        locations: Vec<String>,
    },
}

impl<'de> Deserialize<'de> for EquivalenceVerdict {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct MismatchFields {
            locations: Vec<String>,
        }

        let value = serde_json::Value::deserialize(deserializer)?;
        let (verdict, fields) = split_tagged(value, "verdict").map_err(D::Error::custom)?;
        match verdict.as_str() {
            "pass" => {
                reject_payload("pass", &fields).map_err(D::Error::custom)?;
                Ok(Self::Pass)
            }
            "mismatch" => {
                let f: MismatchFields = serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(Self::Mismatch {
                    locations: f.locations,
                })
            }
            other => Err(D::Error::custom(format!(
                "unknown variant `{other}`, expected `pass` or `mismatch`"
            ))),
        }
    }
}

/// 单位变体不携带任何载荷字段（多余键必拒）。
fn reject_payload(variant: &str, fields: &serde_json::Value) -> Result<(), String> {
    match fields.as_object() {
        Some(map) if map.is_empty() => Ok(()),
        Some(map) => Err(format!(
            "variant `{variant}` 不携带字段，多余键: {:?}",
            map.keys().collect::<Vec<_>>()
        )),
        None => Err(format!("variant `{variant}` 载荷必须为空对象")),
    }
}

/// 三层护栏编排结果（护栏①②的裁决；护栏③ [`token_diff`] 由 UI 直接
/// 消费，不经本类型）。
///
/// 入站严格键集：`Deserialize` 手写分派（同 [`EquivalenceVerdict`] 注）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum RewriteGuardOutcome {
    /// 护栏①②全过：脚本生效，清洗文本可派生入库
    Accept,
    /// 护栏①规则锁命中：整句回退原文（一次报全命中规则）
    RuleRollback {
        /// 命中的规则锁违规清单
        violations: Vec<GuardViolation>,
    },
    /// 护栏②语义交叉校验偏离：整句回退原文＋人工复核标记（04 层二）
    SemanticRollback {
        /// 语义偏离定位（`EquivalenceVerdict::Mismatch` 的 locations 透传）
        locations: Vec<String>,
    },
}

impl<'de> Deserialize<'de> for RewriteGuardOutcome {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RuleRollbackFields {
            violations: Vec<GuardViolation>,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct SemanticRollbackFields {
            locations: Vec<String>,
        }

        let value = serde_json::Value::deserialize(deserializer)?;
        let (outcome, fields) = split_tagged(value, "outcome").map_err(D::Error::custom)?;
        match outcome.as_str() {
            "accept" => {
                reject_payload("accept", &fields).map_err(D::Error::custom)?;
                Ok(Self::Accept)
            }
            "rule_rollback" => {
                let f: RuleRollbackFields =
                    serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(Self::RuleRollback { violations: f.violations })
            }
            "semantic_rollback" => {
                let f: SemanticRollbackFields =
                    serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(Self::SemanticRollback { locations: f.locations })
            }
            other => Err(D::Error::custom(format!(
                "unknown variant `{other}`, expected `accept` | `rule_rollback` | `semantic_rollback`"
            ))),
        }
    }
}

/// 三层护栏编排（05 工序3 顺序）：护栏① → （全过才调）护栏②。
///
/// 调用时机铁律：护栏② [`SemanticVerifier::verify_equivalence`] 仅在
/// 护栏①全过后调用——规则锁命中即整句回退，不为必死的脚本花语义
/// 校验成本（异构 LLM 调用）。护栏②以（原文, 清洗文本）对判定：
/// [`EquivalenceVerdict::Pass`] ⇒ [`RewriteGuardOutcome::Accept`]；
/// [`EquivalenceVerdict::Mismatch`] ⇒ 回退＋人工复核标记。清洗文本取
/// [`apply_edit_script`] 产物＝无据修正被隔离后的基准（Accept 语义＝
/// **有据**清洗版可派生入库；无据修正仍以角标/待采纳呈现，采纳走
/// [`adopt_ungrounded`]）。
pub fn guard_rewrite(
    source: &str,
    script: &EditScript,
    lexicon: &dyn ProperNounLexicon,
    verifier: &dyn SemanticVerifier,
) -> RewriteGuardOutcome {
    if let Err(violations) = enforce_rule_lock(source, script, lexicon) {
        return RewriteGuardOutcome::RuleRollback { violations };
    }
    match verifier.verify_equivalence(source, &apply_edit_script(source, script)) {
        EquivalenceVerdict::Pass => RewriteGuardOutcome::Accept,
        EquivalenceVerdict::Mismatch { locations } => {
            RewriteGuardOutcome::SemanticRollback { locations }
        }
    }
}

/// 护栏③词级 diff 条目（删/改/增三类，04 层三）：只列**改动**，Keep 段
/// 不出清单；UI 逐句展示＋一键还原的渲染底料。
///
/// 入站严格键集：`Deserialize` 手写分派（同 [`EquivalenceVerdict`] 注）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TokenDiff {
    /// 删：原文词被 Delete/Strip 移除
    Removed {
        /// 被删原文词
        word: String,
        /// 词在句原文的标量值区间
        src_span: Span,
    },
    /// 改：原文词被 Substitute 换新（源/新按词序 1:1 对齐）
    Replaced {
        /// 原文词
        original: String,
        /// 替换词
        replacement: String,
        /// 原文词在句原文的标量值区间
        src_span: Span,
    },
    /// 增：Substitute 新文本多于原词数的多出词（锚点＝所属操作 src_span）
    Inserted {
        /// 增出的新词
        word: String,
        /// 所属 Substitute 操作的 src_span（插入锚点）
        src_span: Span,
    },
}

impl<'de> Deserialize<'de> for TokenDiff {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RemovedFields {
            word: String,
            src_span: Span,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ReplacedFields {
            original: String,
            replacement: String,
            src_span: Span,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct InsertedFields {
            word: String,
            src_span: Span,
        }

        let value = serde_json::Value::deserialize(deserializer)?;
        let (kind, fields) = split_tagged(value, "kind").map_err(D::Error::custom)?;
        match kind.as_str() {
            "removed" => {
                let f: RemovedFields = serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(Self::Removed {
                    word: f.word,
                    src_span: f.src_span,
                })
            }
            "replaced" => {
                let f: ReplacedFields = serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(Self::Replaced {
                    original: f.original,
                    replacement: f.replacement,
                    src_span: f.src_span,
                })
            }
            "inserted" => {
                let f: InsertedFields = serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(Self::Inserted {
                    word: f.word,
                    src_span: f.src_span,
                })
            }
            other => Err(D::Error::custom(format!(
                "unknown variant `{other}`, expected `removed` | `replaced` | `inserted`"
            ))),
        }
    }
}

/// 护栏③：编辑脚本 → 词级 diff 清单（[`EditScript`] → `Vec<TokenDiff>`）。
///
/// Delete/Strip 的每个源词 → [`TokenDiff::Removed`]；Substitute 的源词与
/// 新词按词序 1:1 对齐 → [`TokenDiff::Replaced`]，多出的源词 →
/// [`TokenDiff::Removed`]、多出的新词 → [`TokenDiff::Inserted`]（词级
/// 切分与判分共用 [`word_segments`] 口径：UAX#29＋纯标点段丢弃）。
/// 无论护栏①②裁决如何都可生成（回退时 UI 展示「将被回退的改动」）。
pub fn token_diff(source: &str, script: &EditScript) -> Vec<TokenDiff> {
    let mut out = Vec::new();
    for op in &script.ops {
        let base = op.src_span.start;
        let shift = |mut span: Span| {
            span.start += base;
            span.end += base;
            span
        };
        match op.op {
            EditOpKind::Keep => {}
            EditOpKind::Delete | EditOpKind::Strip => {
                for word in word_segments(&slice_span(source, op.src_span)) {
                    out.push(TokenDiff::Removed {
                        word: word.text,
                        src_span: shift(word.span),
                    });
                }
            }
            EditOpKind::Substitute => {
                let original = word_segments(&slice_span(source, op.src_span));
                let replacement = word_segments(op.new_text.as_deref().unwrap_or(""));
                for k in 0..original.len().max(replacement.len()) {
                    match (original.get(k), replacement.get(k)) {
                        (Some(o), Some(r)) => out.push(TokenDiff::Replaced {
                            original: o.text.clone(),
                            replacement: r.text.clone(),
                            src_span: shift(o.span),
                        }),
                        (Some(o), None) => out.push(TokenDiff::Removed {
                            word: o.text.clone(),
                            src_span: shift(o.span),
                        }),
                        (None, Some(r)) => out.push(TokenDiff::Inserted {
                            word: r.text.clone(),
                            src_span: op.src_span,
                        }),
                        (None, None) => unreachable!("k < max(len) 保证至少一侧有值"),
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit_script::{EditOp, Reason, EDIT_SCRIPT_SCHEMA_VERSION};

    // —— 测试夹具 ——

    fn op(kind: EditOpKind, start: u32, end: u32) -> EditOp {
        EditOp {
            op: kind,
            src_span: Span { start, end },
            new_text: None,
            ts: None,
            grounded: None,
            reason: None,
        }
    }

    fn with_reason(mut op: EditOp, reason: Reason) -> EditOp {
        op.reason = Some(reason);
        op
    }

    fn with_text(mut op: EditOp, text: &str) -> EditOp {
        op.new_text = Some(text.to_string());
        op
    }

    fn with_grounded(mut op: EditOp, grounded: Option<bool>) -> EditOp {
        op.grounded = grounded;
        op
    }

    fn script(ops: Vec<EditOp>) -> EditScript {
        EditScript {
            ops,
            schema_version: EDIT_SCRIPT_SCHEMA_VERSION,
        }
    }

    /// 铺满整句的脚本：`changed` 的非 Keep 操作按区间升序嵌入，其余
    /// 文本全部 Keep（满足句边界规则，测试聚焦目标规则）。
    fn tiling_script(len: u32, changed: Vec<EditOp>) -> EditScript {
        let mut changed = changed;
        changed.sort_by_key(|changed| changed.src_span.start);
        let mut ops = Vec::new();
        let mut cursor = 0u32;
        for changed in changed {
            if cursor < changed.src_span.start {
                ops.push(op(EditOpKind::Keep, cursor, changed.src_span.start));
            }
            ops.push(changed);
            cursor = ops.last().expect("非空").src_span.end;
        }
        if cursor < len {
            ops.push(op(EditOpKind::Keep, cursor, len));
        }
        script(ops)
    }

    /// 子串在 source 内的标量值区间（测试定位用）。
    fn span_of(source: &str, needle: &str) -> Span {
        let hay: Vec<char> = source.chars().collect();
        let pat: Vec<char> = needle.chars().collect();
        let start = hay
            .windows(pat.len())
            .position(|window| window == pat.as_slice())
            .unwrap_or_else(|| panic!("{needle:?} 必须在 {source:?} 内"));
        Span {
            start: start as u32,
            end: (start + pat.len()) as u32,
        }
    }

    fn assert_hits(violations: Vec<GuardViolation>, rule: GuardRule) {
        assert!(
            violations.iter().any(|v| v.rule == rule),
            "expected rule {rule:?}, got {violations:?}"
        );
    }

    struct PanicVerifier;
    impl SemanticVerifier for PanicVerifier {
        fn verify_equivalence(&self, _: &str, _: &str) -> EquivalenceVerdict {
            panic!("护栏②不得在护栏①命中时被调用（调用时机铁律）")
        }
    }

    struct PassVerifier;
    impl SemanticVerifier for PassVerifier {
        fn verify_equivalence(&self, _: &str, _: &str) -> EquivalenceVerdict {
            EquivalenceVerdict::Pass
        }
    }

    struct MismatchVerifier;
    impl SemanticVerifier for MismatchVerifier {
        fn verify_equivalence(&self, _: &str, _: &str) -> EquivalenceVerdict {
            EquivalenceVerdict::Mismatch {
                locations: vec!["op[1] 数字 12 → 13".to_string()],
            }
        }
    }

    struct LondonLexicon;
    impl ProperNounLexicon for LondonLexicon {
        fn is_proper_noun(&self, word: &str) -> bool {
            word == "London"
        }
    }

    // —— 护栏① 负例：越权编辑（白名单） ——

    #[test]
    fn rule_lock_rejects_delete_without_reason() {
        // "uh well hello world ok"（5 token，len 22）：Delete[0,2) 无 reason
        //（1/5＝恰 20%，不触 ChangeRate——隔离本规则）
        let s = tiling_script(22, vec![op(EditOpKind::Delete, 0, 2)]);
        let errs = enforce_rule_lock("uh well hello world ok", &s, &NoProperNouns).unwrap_err();
        assert_hits(errs, GuardRule::ReasonWhitelist);
    }

    #[test]
    fn rule_lock_rejects_substitute_without_reason() {
        let s = tiling_script(7, vec![with_text(op(EditOpKind::Substitute, 0, 3), "the")]);
        let errs = enforce_rule_lock("teh cat", &s, &NoProperNouns).unwrap_err();
        assert_hits(errs, GuardRule::ReasonWhitelist);
    }

    #[test]
    fn rule_lock_rejects_cross_domain_reason() {
        // Delete 带 AsrError（Substitute 域）——白名单组合越域
        let s = tiling_script(
            22,
            vec![with_reason(op(EditOpKind::Delete, 0, 2), Reason::AsrError)],
        );
        let errs = enforce_rule_lock("uh well hello world ok", &s, &NoProperNouns).unwrap_err();
        assert_hits(errs, GuardRule::ReasonWhitelist);
    }

    // —— 护栏① 负例：不可变 token ——

    #[test]
    fn rule_lock_rejects_digit_edit() {
        // "meet at 10 am ok"（5 token，len 16）：删数字 10 → [8,10)
        //（1/5＝恰 20%，不触 ChangeRate——隔离本规则）
        let s = tiling_script(
            16,
            vec![with_reason(op(EditOpKind::Delete, 8, 10), Reason::Filler)],
        );
        let errs = enforce_rule_lock("meet at 10 am ok", &s, &NoProperNouns).unwrap_err();
        assert!(
            errs.iter().all(|v| v.rule == GuardRule::ImmutableToken),
            "{errs:?}"
        );
    }

    #[test]
    fn rule_lock_rejects_english_number_word_edit() {
        // 英文数字词（一环 §1.2 探针回归）："three"→"four" 属数字被改，
        // 长句下不再依赖改动率偶然兜底（1/7 ≈ 14% < 20%，隔离本规则）
        let source = "we will definitely meet at three ok";
        let s = tiling_script(
            source.chars().count() as u32,
            vec![with_text(
                with_reason(
                    op(
                        EditOpKind::Substitute,
                        span_of(source, "three").start,
                        span_of(source, "three").end,
                    ),
                    Reason::AsrError,
                ),
                "four",
            )],
        );
        let errs = enforce_rule_lock(source, &s, &NoProperNouns).unwrap_err();
        assert!(
            errs.iter().all(|v| v.rule == GuardRule::ImmutableToken),
            "{errs:?}"
        );
        // 序数词同锁
        let source = "she was the first one to arrive here ok";
        let s = tiling_script(
            source.chars().count() as u32,
            vec![with_text(
                with_reason(
                    op(
                        EditOpKind::Substitute,
                        span_of(source, "first").start,
                        span_of(source, "first").end,
                    ),
                    Reason::AsrError,
                ),
                "second",
            )],
        );
        let errs = enforce_rule_lock(source, &s, &NoProperNouns).unwrap_err();
        assert!(
            errs.iter().all(|v| v.rule == GuardRule::ImmutableToken),
            "{errs:?}"
        );
    }

    #[test]
    fn rule_lock_rejects_date_and_amount_edits() {
        // 日期（含数字即不可变）；"2026-10-17" 词切分为 2026/10/17 三词
        //（3/15＝恰 20%，不触 ChangeRate——隔离本规则）
        let date_src = "we will definitely all meet on 2026-10-17 at the usual place downtown ok";
        let s = tiling_script(
            date_src.chars().count() as u32,
            vec![with_reason(
                op(
                    EditOpKind::Delete,
                    span_of(date_src, "2026-10-17").start,
                    span_of(date_src, "2026-10-17").end,
                ),
                Reason::Filler,
            )],
        );
        let errs = enforce_rule_lock(date_src, &s, &NoProperNouns).unwrap_err();
        assert!(
            errs.iter().all(|v| v.rule == GuardRule::ImmutableToken),
            "{errs:?}"
        );

        // 金额（货币符＋数字；1/10 < 20%）
        let amount_src = "it costs $50 now and we can all go home";
        let s = tiling_script(
            amount_src.chars().count() as u32,
            vec![with_text(
                with_reason(
                    op(
                        EditOpKind::Substitute,
                        span_of(amount_src, "$50").start,
                        span_of(amount_src, "$50").end,
                    ),
                    Reason::AsrError,
                ),
                "sixty",
            )],
        );
        let errs = enforce_rule_lock(amount_src, &s, &NoProperNouns).unwrap_err();
        assert!(
            errs.iter().all(|v| v.rule == GuardRule::ImmutableToken),
            "{errs:?}"
        );
    }

    #[test]
    fn rule_lock_rejects_proper_noun_edit_via_lexicon() {
        // 专名硬锁（词典注入）；London 6/41 < 20%，隔离本规则
        let source = "to London now and then we all go home";
        let s = tiling_script(
            source.chars().count() as u32,
            vec![with_text(
                with_reason(
                    op(
                        EditOpKind::Substitute,
                        span_of(source, "London").start,
                        span_of(source, "London").end,
                    ),
                    Reason::AsrError,
                ),
                "Paris",
            )],
        );
        let errs = enforce_rule_lock(source, &s, &LondonLexicon).unwrap_err();
        assert!(
            errs.iter().all(|v| v.rule == GuardRule::ImmutableToken),
            "{errs:?}"
        );
        // 空词典放行同一编辑（专名半边可插拔）
        assert_eq!(enforce_rule_lock(source, &s, &NoProperNouns), Ok(()));
    }

    // —— 护栏① 负例：句边界 ——

    #[test]
    fn rule_lock_rejects_uncovered_head_tail_and_gap() {
        // 首端缺口：Keep[2,6)
        let errs = enforce_rule_lock(
            "abcdef",
            &script(vec![op(EditOpKind::Keep, 2, 6)]),
            &NoProperNouns,
        )
        .unwrap_err();
        assert!(
            errs.iter().all(|v| v.rule == GuardRule::SentenceBoundary),
            "{errs:?}"
        );

        // 尾端缺口：Keep[0,3)
        let errs = enforce_rule_lock(
            "abcdef",
            &script(vec![op(EditOpKind::Keep, 0, 3)]),
            &NoProperNouns,
        )
        .unwrap_err();
        assert!(
            errs.iter().all(|v| v.rule == GuardRule::SentenceBoundary),
            "{errs:?}"
        );

        // 中段缺口：Keep[0,2)+Keep[3,6)
        let errs = enforce_rule_lock(
            "abcdef",
            &script(vec![op(EditOpKind::Keep, 0, 2), op(EditOpKind::Keep, 3, 6)]),
            &NoProperNouns,
        )
        .unwrap_err();
        assert!(
            errs.iter().all(|v| v.rule == GuardRule::SentenceBoundary),
            "{errs:?}"
        );
    }

    // —— 护栏① 负例：改动率（token 口径，04 §3/13 §1.2） ——

    #[test]
    fn rule_lock_rejects_over_20pct_change_rate() {
        // "aa bb cc dd ee"（5 token，len 14）：删 aa+bb（2/5＝40%）→ 回退
        let s = tiling_script(
            14,
            vec![
                with_reason(op(EditOpKind::Delete, 0, 2), Reason::Filler),
                with_reason(op(EditOpKind::Delete, 3, 5), Reason::Filler),
            ],
        );
        let errs = enforce_rule_lock("aa bb cc dd ee", &s, &NoProperNouns).unwrap_err();
        assert!(
            errs.iter().all(|v| v.rule == GuardRule::ChangeRate),
            "{errs:?}"
        );

        // 恰 20%（删 1/5）不回退（口径「>20%」）
        let s = tiling_script(
            14,
            vec![with_reason(op(EditOpKind::Delete, 0, 2), Reason::Filler)],
        );
        assert_eq!(
            enforce_rule_lock("aa bb cc dd ee", &s, &NoProperNouns),
            Ok(())
        );
    }

    #[test]
    fn change_rate_counts_tokens_not_scalars() {
        // 一环 §1.3 探针回归："uh hello world"（3 token）删 "uh"——
        // 词口径 1/3 ≈ 33% > 20% 应回退（字符口径曾以 2/14 ≈ 14% 放行）
        let s = tiling_script(
            14,
            vec![with_reason(op(EditOpKind::Delete, 0, 2), Reason::Filler)],
        );
        let errs = enforce_rule_lock("uh hello world", &s, &NoProperNouns).unwrap_err();
        assert!(
            errs.iter().all(|v| v.rule == GuardRule::ChangeRate),
            "{errs:?}"
        );
    }

    // —— 护栏① 正例 ——

    #[test]
    fn rule_lock_passes_whitelisted_small_edit() {
        // "uh well hello world ok"：删填充词 1/5＝恰 20% ≤ 20% → 放行
        let s = tiling_script(
            22,
            vec![with_reason(op(EditOpKind::Delete, 0, 2), Reason::Filler)],
        );
        assert_eq!(
            enforce_rule_lock("uh well hello world ok", &s, &NoProperNouns),
            Ok(())
        );
    }

    // —— 护栏② 编排与调用时机 ——

    #[test]
    fn guard_rewrite_rule_rollback_skips_semantic_verifier() {
        // 护栏①命中（无 reason 越权）→ RuleRollback；护栏②不得被调用
        let s = tiling_script(22, vec![op(EditOpKind::Delete, 0, 2)]);
        match guard_rewrite("uh well hello world ok", &s, &NoProperNouns, &PanicVerifier) {
            RewriteGuardOutcome::RuleRollback { violations } => {
                assert_hits(violations, GuardRule::ReasonWhitelist)
            }
            other => panic!("期望 RuleRollback，got {other:?}"),
        }
    }

    #[test]
    fn guard_rewrite_accept_and_semantic_rollback() {
        let s = tiling_script(
            22,
            vec![with_reason(op(EditOpKind::Delete, 0, 2), Reason::Filler)],
        );
        assert_eq!(
            guard_rewrite("uh well hello world ok", &s, &NoProperNouns, &PassVerifier),
            RewriteGuardOutcome::Accept
        );
        match guard_rewrite(
            "uh well hello world ok",
            &s,
            &NoProperNouns,
            &MismatchVerifier,
        ) {
            RewriteGuardOutcome::SemanticRollback { locations } => {
                assert_eq!(locations, vec!["op[1] 数字 12 → 13".to_string()])
            }
            other => panic!("期望 SemanticRollback，got {other:?}"),
        }
    }

    #[test]
    fn guard_rewrite_verifies_grounded_only_clean_text() {
        // 二环 §2.1 探针 A 回归：护栏②的校验对象＝无据修正被隔离后的
        // 清洗文本（无据修正不进判分基准，LLD3 §14.2 第 8 行）
        struct Capture(std::cell::RefCell<String>);
        impl SemanticVerifier for Capture {
            fn verify_equivalence(&self, _: &str, edited: &str) -> EquivalenceVerdict {
                *self.0.borrow_mut() = edited.to_string();
                EquivalenceVerdict::Pass
            }
        }
        let src = "teh cat sat on the mat very quietly ok"; // 9 token，1 改 ≈ 11%
        let s = script(vec![
            with_grounded(
                with_text(
                    with_reason(op(EditOpKind::Substitute, 0, 3), Reason::AsrError),
                    "the",
                ),
                Some(false),
            ),
            op(EditOpKind::Keep, 3, src.chars().count() as u32),
        ]);
        let capture = Capture(std::cell::RefCell::new(String::new()));
        assert_eq!(
            guard_rewrite(src, &s, &NoProperNouns, &capture),
            RewriteGuardOutcome::Accept
        );
        // 无据 "teh→the" 未进护栏②校验对象（原文保留）
        assert_eq!(*capture.0.borrow(), src);
    }

    // —— 无据修正隔离与显式采纳（04 §6；LLD3 §14.2 第 8 行） ——

    #[test]
    fn apply_edit_script_isolates_ungrounded_and_adopt_applies() {
        let src = "teh cat sat on the mat very quietly ok";
        let substitution = |grounded: Option<bool>| {
            with_grounded(
                with_text(
                    with_reason(op(EditOpKind::Substitute, 0, 3), Reason::AsrError),
                    "the",
                ),
                grounded,
            )
        };
        let full = |first: EditOp| {
            script(vec![
                first,
                op(EditOpKind::Keep, 3, src.chars().count() as u32),
            ])
        };
        let clean = "the cat sat on the mat very quietly ok";
        // 有据（grounded=true）：直接应用（04 §6）
        assert_eq!(
            apply_edit_script(src, &full(substitution(Some(true)))),
            clean
        );
        // 无据（grounded=false）：隔离——原文保留，永不自动进清洗版/判分基准
        assert_eq!(
            apply_edit_script(src, &full(substitution(Some(false)))),
            src
        );
        // 未判定（None）：不属无据修正，按可应用处理（validate 同口径）
        assert_eq!(apply_edit_script(src, &full(substitution(None))), clean);
        // 显式采纳（adopt_ungrounded）后写入；原脚本不变（采纳是新脚本）
        let pending = full(substitution(Some(false)));
        assert_eq!(adopt_ungrounded(&pending).apply(src), clean);
        assert_eq!(apply_edit_script(src, &pending), src);

        // 无据 Delete 同样隔离；采纳后生效
        let del_pending = script(vec![
            with_grounded(
                with_reason(op(EditOpKind::Delete, 0, 2), Reason::Filler),
                Some(false),
            ),
            op(EditOpKind::Keep, 2, 22),
        ]);
        assert_eq!(
            apply_edit_script("uh well hello world ok", &del_pending),
            "uh well hello world ok"
        );
        assert_eq!(
            adopt_ungrounded(&del_pending).apply("uh well hello world ok"),
            " well hello world ok"
        );
    }

    // —— clean 派生 ——

    #[test]
    fn apply_edit_script_derives_clean_text() {
        // "teh uh cat"（len 10）：修正 teh→the、删 uh → "the  cat"
        let s = script(vec![
            with_text(
                with_reason(op(EditOpKind::Substitute, 0, 3), Reason::AsrError),
                "the",
            ),
            op(EditOpKind::Keep, 3, 4),
            with_reason(op(EditOpKind::Delete, 4, 6), Reason::Filler),
            op(EditOpKind::Keep, 6, 10),
        ]);
        assert_eq!(apply_edit_script("teh uh cat", &s), "the  cat");

        // 缝隙兜底按保留（未铺满段不丢字）
        let gap = script(vec![with_text(
            with_reason(op(EditOpKind::Substitute, 0, 3), Reason::AsrError),
            "the",
        )]);
        assert_eq!(apply_edit_script("teh cat", &gap), "the cat");

        // Strip 剥离非语音标记："hi [mus] bye"（len 12）
        let strip = script(vec![
            op(EditOpKind::Keep, 0, 3),
            with_reason(op(EditOpKind::Strip, 3, 9), Reason::NonSpeech),
            op(EditOpKind::Keep, 9, 12),
        ]);
        assert_eq!(apply_edit_script("hi [mus] bye", &strip), "hi bye");
    }

    // —— 护栏③ diff ——

    #[test]
    fn token_diff_lists_removed_replaced_inserted() {
        // "a xyz b"（len 7）：Substitute[2,5) "xyz" → "the one"
        //（改 1:1 对齐 xyz→the，多出的 one 为增）
        let s = script(vec![
            op(EditOpKind::Keep, 0, 2),
            with_text(
                with_reason(op(EditOpKind::Substitute, 2, 5), Reason::SelfCorrection),
                "the one",
            ),
            op(EditOpKind::Keep, 5, 7),
        ]);
        assert_eq!(
            token_diff("a xyz b", &s),
            vec![
                TokenDiff::Replaced {
                    original: "xyz".to_string(),
                    replacement: "the".to_string(),
                    src_span: Span { start: 2, end: 5 },
                },
                TokenDiff::Inserted {
                    word: "one".to_string(),
                    src_span: Span { start: 2, end: 5 },
                },
            ]
        );

        // 删填充词 → Removed（词级 span）；"uh hello"（len 8）
        let del = script(vec![
            with_reason(op(EditOpKind::Delete, 0, 2), Reason::Filler),
            op(EditOpKind::Keep, 2, 8),
        ]);
        assert_eq!(
            token_diff("uh hello", &del),
            vec![TokenDiff::Removed {
                word: "uh".to_string(),
                src_span: Span { start: 0, end: 2 },
            }]
        );
    }

    // —— tagged 枚举严格反序列化 ——

    #[test]
    fn tagged_enums_reject_unknown_fields_and_variants() {
        // EquivalenceVerdict：未知变体／单位变体多余键必拒；合法形态往返
        assert!(serde_json::from_value::<EquivalenceVerdict>(
            serde_json::json!({"verdict": "drift"})
        )
        .is_err());
        assert!(serde_json::from_value::<EquivalenceVerdict>(
            serde_json::json!({"verdict": "pass", "extra": true})
        )
        .is_err());
        assert_eq!(
            serde_json::from_value::<EquivalenceVerdict>(serde_json::json!({"verdict": "pass"}))
                .unwrap(),
            EquivalenceVerdict::Pass
        );
        assert_eq!(
            serde_json::from_value::<EquivalenceVerdict>(serde_json::json!({
                "verdict": "mismatch", "locations": ["数字 12 → 13"]
            }))
            .unwrap(),
            EquivalenceVerdict::Mismatch {
                locations: vec!["数字 12 → 13".to_string()]
            }
        );

        // RewriteGuardOutcome / TokenDiff 同口径
        assert!(serde_json::from_value::<RewriteGuardOutcome>(
            serde_json::json!({"outcome": "accept", "extra": 1})
        )
        .is_err());
        assert!(serde_json::from_value::<RewriteGuardOutcome>(
            serde_json::json!({"outcome": "rule_rollback", "violations": []})
        )
        .is_ok());
        assert!(serde_json::from_value::<TokenDiff>(serde_json::json!({"kind": "added"})).is_err());
        assert!(serde_json::from_value::<TokenDiff>(serde_json::json!({
            "kind": "removed", "word": "uh", "src_span": {"start": 0, "end": 2}, "x": 1
        }))
        .is_err());
    }
}
