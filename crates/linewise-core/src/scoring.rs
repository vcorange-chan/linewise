//! 听写判分引擎（LLD3 §14；04 §5 判分规则定稿口径）。
//!
//! 判分基准＝**清洗版**句（双基准总则；清洗句与原始句共享边界，由工序 3
//! 编辑脚本派生——无据修正（grounded=false）被
//! [`apply_edit_script`](crate::guard::apply_edit_script) 隔离，永不自动进
//! 判分基准，04 §6）；判分纯逻辑全部在 core，壳只发命令。数据流
//! （LLD3 §14.1）：组词闸门（`composition_active`）→ 免责词表
//! （[`exempt_words`]＝本句 EditScript 中**被应用**的 Delete 词，用户不为
//! 复述负责）→ 归一化插件（[`NormalizeRule`]，每语种 2–5 人日）→ 逐词
//! 对齐比对（[`score`]）→ [`TokenScore`]（判定＋词面/渲染锚点；
//! ADR-U0-05 Q15 冻结）。
//!
//! 渲染三分法语义随 [`TokenVerdict`] 枚举承载（Wrong 红＋原文词 /
//! Marked 黄＋原文词 / Correct 静默不渲染；颜色呈现属 ViewContract，core
//! 不实现）。多写词＝[`TokenVerdict::Extra`]：不计分、独立标注、触发
//! 复查（[`ScoringResult::needs_review`]）。
//!
//! 对齐裁定（相邻「多写＋漏写」合并，一环 §2.1/二环 §2.4 维持）：DP
//! 最小错词成本把**占据参考槽位**的错词配对为单个 Wrong（红显原文词，
//! 替换语义）；Q15 的 Extra 限定**无参考槽位**的多写词（独立标注＋触发
//! 复查），不因最优配对失效——见
//! `adjacent_extra_and_omission_merge_into_single_wrong`。
//!
//! 同名碰撞消解（06 §3.6 verify 侧）：`verify_equivalence` 的判定枚举
//! 定名 [`EquivalenceVerdict`](crate::guard::EquivalenceVerdict)
//! `{Pass, Mismatch{locations}}`，已随护栏② trait 批落地在
//! [`crate::guard`]——非本模块 [`TokenVerdict`]。

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::edit_script::{EditOpKind, EditScript, Span};
use crate::guard::{slice_span, word_segments, WordSegment};
use crate::segmentation::{Sentence, SentenceId};
use crate::task::split_tagged;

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

/// 单槽判定载荷：verdict＋词面与渲染锚点。Q15「Wrong/Marked 显示原文词、
/// Extra 独立标注」的词级映射与 [`crate::learning::WrongWordRecord::word`]
/// 均由本结构直接派生——消费方无需重跑对齐（`align` 私有）。
///
/// 词面承载规则（展开配对 1:k / k:1 时，单词一侧的词面只落在组内**首个**
/// 槽位，其余槽位对应侧为 `None`——两侧词各恰好出现一次，映射可重建）：
/// - [`TokenVerdict::Correct`]/[`TokenVerdict::Marked`]/[`TokenVerdict::Wrong`]：
///   `expected`＝清洗版参考词（红/黄显原文词）；`span`＝其在清洗版句内的
///   标量值区间（渲染锚点）；
/// - `actual`＝用户词：漏写（Wrong）槽位为 `None`；
/// - [`TokenVerdict::Extra`]：无参考槽位——`expected`/`span` 为 `None`，
///   `actual`＝多写的用户词。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenScore {
    /// 判定（Q15 四值闭集）
    pub verdict: TokenVerdict,
    /// 清洗版参考词（词面原形）；Extra/无参考词槽位为 `None`
    pub expected: Option<String>,
    /// 用户词（词面原形）；漏写（Wrong）槽位为 `None`
    pub actual: Option<String>,
    /// `expected` 在清洗版句内的标量值区间（渲染锚点）；无参考词槽位 `None`
    pub span: Option<Span>,
}

/// 打分结果（类图冻结面：删 `extra_words`，`tokens` 承载全部判定＋词面）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScoringResult {
    /// 所属句
    pub sentence_id: String,
    /// 与清洗版逐词对齐后的逐词判定（verdict＋词面/渲染锚点）；
    /// 位置即对齐位置（Extra＝用户多写词，占槽位，不设独立字段）
    pub tokens: Vec<TokenScore>,
}

impl ScoringResult {
    /// 复查标记（04 §5「多写词不计分、独立标注、触发复查」）：
    /// 对齐序列含任一 [`TokenVerdict::Extra`] 即置位。
    pub fn needs_review(&self) -> bool {
        self.tokens.iter().any(|t| t.verdict == TokenVerdict::Extra)
    }

    /// 含真错词（「错句自动入复习集」的派生式，LLD3 §14.1 SR → srs_records）。
    pub fn has_wrong(&self) -> bool {
        self.tokens.iter().any(|t| t.verdict == TokenVerdict::Wrong)
    }

    /// 错词词面（红显原文词＝清洗版参考词）：wrong_words 表
    /// [`crate::learning::WrongWordRecord::word`] 的派生源。
    pub fn wrong_words(&self) -> Vec<&str> {
        self.tokens
            .iter()
            .filter(|t| t.verdict == TokenVerdict::Wrong)
            .filter_map(|t| t.expected.as_deref())
            .collect()
    }
}

/// 判分结果（LLD3 §14.1 组词闸门的承载）：
/// [`ScoreOutcome::CompositionActive`]＝IME 组词中，core 闸门不判
/// （`compositionend` 后文本随命令再进）；命中时**不产生**判分结果。
///
/// 入站严格键集（serde 内部 tag 枚举的 `deny_unknown_fields` 官方无效，
/// 见 [`crate::task::CancelSettlement`] 注）：`Deserialize` 手写分派。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ScoreOutcome {
    /// 已判分（对齐完成）
    Scored(ScoringResult),
    /// IME 组词中（composition_active=true）：不判分
    CompositionActive,
}

impl<'de> Deserialize<'de> for ScoreOutcome {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ScoredFields {
            sentence_id: String,
            tokens: Vec<TokenScore>,
        }

        let value = serde_json::Value::deserialize(deserializer)?;
        let (outcome, fields) = split_tagged(value, "outcome").map_err(D::Error::custom)?;
        match outcome.as_str() {
            "scored" => {
                let f: ScoredFields = serde_json::from_value(fields).map_err(D::Error::custom)?;
                Ok(Self::Scored(ScoringResult {
                    sentence_id: f.sentence_id,
                    tokens: f.tokens,
                }))
            }
            "composition_active" => match fields.as_object() {
                Some(map) if map.is_empty() => Ok(Self::CompositionActive),
                Some(map) => Err(D::Error::custom(format!(
                    "variant `composition_active` 不携带字段，多余键: {:?}",
                    map.keys().collect::<Vec<_>>()
                ))),
                None => Err(D::Error::custom(
                    "variant `composition_active` 载荷必须为空对象",
                )),
            },
            other => Err(D::Error::custom(format!(
                "unknown variant `{other}`, expected `scored` or `composition_active`"
            ))),
        }
    }
}

/// 归一化插件（LLD3 §14.3；每语种 2–5 人日，母语者校核后才进 release
/// 支持列表）。
///
/// 三个判定域与 [`TokenVerdict`] 的对应：
/// - [`NormalizeRule::normalize`]：形态判等（大小写/全半角/标点等）——
///   归一后相等 ⇒ [`TokenVerdict::Correct`]（静默）；
/// - [`NormalizeRule::is_homophone`]：同音词 ⇒ [`TokenVerdict::Marked`]
///   （黄＋原文词，不判错）；
/// - [`NormalizeRule::expansion`]：缩写/口语快读展开（gonna＝going to、
///   I'm＝I am）⇒ [`TokenVerdict::Correct`]（静默；原形保留不规范化）。
pub trait NormalizeRule {
    /// 判等归一形态：大小写/全半角等形态层归一（标点已在词级切分时
    /// 丢弃，见 [`crate::guard::word_segments`] 口径）。
    fn normalize(&self, word: &str) -> String;
    /// 同音词判定（Marked 域）：两参数为原始词，实现内部自行归一；
    /// 完全同词不算同音（那是 Correct 域）。
    fn is_homophone(&self, a: &str, b: &str) -> bool;
    /// 缩写/口语快读的展开词组（Correct 域）：`gonna` → `["going","to"]`。
    /// 返回词组为归一形态；无展开返回 `None`。
    fn expansion(&self, word: &str) -> Option<Vec<String>>;
}

/// 形态归一共基底（两插件共用）：全角→半角（U+FF01–FF5E 偏移 0xFEE0；
/// 全角空格 U+3000 → 半角空格）＋ Unicode 小写。
fn normalize_form(word: &str) -> String {
    word.chars()
        .map(|c| match c {
            '！'..='～' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '　' => ' ',
            other => other,
        })
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// 英文同音词组（Marked 域；组内任意两异词互判同音）。表属语种插件
/// 数据，随母语者校核批次扩充。
const EN_HOMOPHONE_GROUPS: &[&[&str]] = &[
    &["their", "there", "they're"],
    &["to", "too", "two"],
    &["your", "you're"],
    &["its", "it's"],
    &["hear", "here"],
    &["know", "no"],
    &["write", "right"],
    &["see", "sea"],
    &["by", "buy", "bye"],
    &["weak", "week"],
    &["weather", "whether"],
    &["whole", "hole"],
    &["hour", "our"],
    &["brake", "break"],
];

/// 英文缩写/口语快读展开表（Correct 域；键/值均归一形态）。
/// 口语形式保留原形不规范化、无开关（决策 31）——本表只用于**判等**，
/// 不改写显示。
///
/// 对称性约束（一环 §2.2/二环 §1.4）：同音表收录的缩写（its/it's）其
/// 展开形（it's→it is）必须在本表——双向判等（1:k 与 k:1）均由
/// [`align`] 查本表达成。单键单展开限制下 can't 用熔接形 cannot 桥接
/// （can not 两词形经 cannot 传递可达；can't↔can not 直连不可达，
/// 随母语者校核批次裁定多展开）；i'd→i would（亦＝i had）为既定取舍。
const EN_EXPANSIONS: &[(&str, &[&str])] = &[
    ("gonna", &["going", "to"]),
    ("wanna", &["want", "to"]),
    ("gotta", &["got", "to"]),
    ("kinda", &["kind", "of"]),
    ("sorta", &["sort", "of"]),
    ("lemme", &["let", "me"]),
    ("gimme", &["give", "me"]),
    ("i'm", &["i", "am"]),
    ("i'll", &["i", "will"]),
    ("i'd", &["i", "would"]),
    ("i've", &["i", "have"]),
    ("it's", &["it", "is"]),
    ("he's", &["he", "is"]),
    ("she's", &["she", "is"]),
    ("that's", &["that", "is"]),
    ("what's", &["what", "is"]),
    ("there's", &["there", "is"]),
    ("let's", &["let", "us"]),
    ("you're", &["you", "are"]),
    ("we're", &["we", "are"]),
    ("they're", &["they", "are"]),
    ("we've", &["we", "have"]),
    ("they've", &["they", "have"]),
    ("you've", &["you", "have"]),
    ("don't", &["do", "not"]),
    ("doesn't", &["does", "not"]),
    ("didn't", &["did", "not"]),
    ("isn't", &["is", "not"]),
    ("aren't", &["are", "not"]),
    ("wasn't", &["was", "not"]),
    ("weren't", &["were", "not"]),
    ("won't", &["will", "not"]),
    ("can't", &["cannot"]),
    ("cannot", &["can", "not"]),
    ("couldn't", &["could", "not"]),
    ("shouldn't", &["should", "not"]),
    ("wouldn't", &["would", "not"]),
    ("hasn't", &["has", "not"]),
    ("haven't", &["have", "not"]),
    ("hadn't", &["had", "not"]),
];

/// 英文归一化插件：同音词表＋缩写/口语快读展开表＋大小写/标点忽略。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EnNormalize;

impl NormalizeRule for EnNormalize {
    fn normalize(&self, word: &str) -> String {
        normalize_form(word)
    }

    fn is_homophone(&self, a: &str, b: &str) -> bool {
        let (a, b) = (normalize_form(a), normalize_form(b));
        a != b
            && EN_HOMOPHONE_GROUPS
                .iter()
                .any(|group| group.contains(&a.as_str()) && group.contains(&b.as_str()))
    }

    fn expansion(&self, word: &str) -> Option<Vec<String>> {
        let normalized = normalize_form(word);
        EN_EXPANSIONS
            .iter()
            .find(|(key, _)| *key == normalized)
            .map(|(_, words)| words.iter().map(|w| w.to_string()).collect())
    }
}

/// 中文归一化插件：全半角＋标点忽略（13 §3.3 CJK 全半角要点）。
/// 同音词表（同音字/词）与快读展开属语种数据，随母语者校核批次落，
/// 当前空表＝不判 Marked、无展开。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ZhNormalize;

impl NormalizeRule for ZhNormalize {
    fn normalize(&self, word: &str) -> String {
        normalize_form(word)
    }

    fn is_homophone(&self, _a: &str, _b: &str) -> bool {
        false
    }

    fn expansion(&self, _word: &str) -> Option<Vec<String>> {
        None
    }
}

/// 免责词表（LLD3 §14.1 EXC）：本句 [`EditScript`] 中**被应用**的 Delete
/// 操作原文词集合（04 §5「被 delete 的词加入免责词表」；无据修正被
/// [`apply_edit_script`](crate::guard::apply_edit_script) 隔离、其词仍在
/// 清洗版内，故 `grounded == Some(false)` 的 Delete 不入免责表）。
///
/// 判分时免责词按**对齐位置**零成本豁免（[`align`] 免责跳过，非按词面
/// 全局预过滤——被删词与保留词同形时不误伤用户正确词，一环 §2.4）；
/// 被豁免的用户词无责丢弃（不计 Extra、不触发复查、不占判定槽位）；
/// 免责角标呈现是渲染层从原始轨取词，不在此。
pub fn exempt_words(source: &str, script: &EditScript) -> Vec<String> {
    exempt_words_selected(source,script,false)
}
/// 用户明确采纳时采用已应用 Delete；选择不改变脚本 grounded 证据。
pub fn exempt_words_selected(source:&str,script:&EditScript,adopted:bool)->Vec<String> {
    script
        .ops
        .iter()
        .filter(|op| op.op == EditOpKind::Delete && (adopted || op.grounded != Some(false)))
        .flat_map(|op| word_segments(&slice_span(source, op.src_span)))
        .map(|word| word.text)
        .collect()
}

/// 听写判分（纯函数；判分基准＝`reference` 清洗版句）。
///
/// - `reference`：**清洗版**句（判分锚清洗版，04 §5；清洗句与原始句
///   同构，由工序 3 编辑脚本派生，文本取 `raw_text` 字段承载——见
///   [`Sentence`] 类型文档「同构值承载」注）；
/// - `exempt`：免责词表（[`exempt_words`] 产物；用户听到并复述被删
///   结巴/语气词不担责——按对齐位置豁免，不预过滤用户词）；
/// - `composition_active`：IME 组词中（CJK/日文；04 §5「监听
///   compositionend，组词期间不判分」）——true 时闸门直返
///   [`ScoreOutcome::CompositionActive`]，不产生判分。
///
/// 对齐＝词级 DP（Needleman-Wunsch 族）：配对（Correct/Marked/Wrong）、
/// 漏写（用户未写 ⇒ Wrong＋红显原文词）、多写（⇒ Extra）、1:k/k:1
/// 展开配对（缩写/口语快读 ⇒ Correct）、免责跳过（零成本、无槽位）。
/// 空输入＝整句漏写（全 Wrong）。
pub fn score(
    sentence_id: &SentenceId,
    reference: &Sentence,
    user_input: &str,
    lang: &dyn NormalizeRule,
    exempt: &[String],
    composition_active: bool,
) -> ScoreOutcome {
    if composition_active {
        return ScoreOutcome::CompositionActive;
    }
    let exempt_norm: HashSet<String> = exempt.iter().map(|w| lang.normalize(w)).collect();
    let user: Vec<String> = word_segments(user_input)
        .into_iter()
        .map(|word| word.text)
        .collect();
    let reference_words = word_segments(&reference.raw_text);
    ScoreOutcome::Scored(ScoringResult {
        sentence_id: sentence_id.0.clone(),
        tokens: align(&user, &reference_words, lang, &exempt_norm),
    })
}

/// 词级对齐（归一判等＋同音/展开插件＋免责跳过；产出即对齐位置序的
/// 判定载荷序列——每槽位携词面与参考词渲染锚点）。
fn align(
    user: &[String],
    reference: &[WordSegment],
    lang: &dyn NormalizeRule,
    exempt_norm: &HashSet<String>,
) -> Vec<TokenScore> {
    let user_norm: Vec<String> = user.iter().map(|w| lang.normalize(w)).collect();
    let ref_norm: Vec<String> = reference.iter().map(|w| lang.normalize(&w.text)).collect();
    let user_exp: Vec<Option<Vec<String>>> = user.iter().map(|w| lang.expansion(w)).collect();
    let ref_exp: Vec<Option<Vec<String>>> = reference
        .iter()
        .map(|w| lang.expansion(&w.text))
        .collect();

    /// 单槽载荷构造：expected/actual/span 按 None 缺省、显式给值覆盖。
    fn slot(
        verdict: TokenVerdict,
        expected: Option<&WordSegment>,
        actual: Option<&str>,
    ) -> TokenScore {
        TokenScore {
            verdict,
            expected: expected.map(|word| word.text.clone()),
            actual: actual.map(str::to_string),
            span: expected.map(|word| word.span),
        }
    }

    let (n, m) = (user_norm.len(), ref_norm.len());
    const INF: u64 = u32::MAX as u64;
    // dp[i][j] ＝ 对齐 user[i..] 与 ref[j..] 的最小错词成本
    let mut dp = vec![vec![INF; m + 1]; n + 1];
    dp[n][m] = 0;

    /// 展开词组 `exp` 是否逐一等于 `norm_side[j..j+exp.len()]`。
    fn expansion_matches(exp: &[String], norm_side: &[String], j: usize) -> bool {
        exp.len() <= norm_side.len() - j && exp.iter().zip(&norm_side[j..]).all(|(a, b)| a == b)
    }

    for i in (0..=n).rev() {
        for j in (0..=m).rev() {
            if i == n && j == m {
                continue;
            }
            let mut best = INF;
            // 1:1 配对：Correct（同词）/ Marked（同音）成本 0，Wrong 成本 1
            if i < n && j < m {
                let cost =
                    if user_norm[i] == ref_norm[j] || lang.is_homophone(&user[i], &reference[j].text)
                    {
                        0
                    } else {
                        1
                    };
                best = best.min(dp[i + 1][j + 1].saturating_add(cost));
            }
            // 漏写（用户未写 ⇒ Wrong）
            if j < m {
                best = best.min(dp[i][j + 1].saturating_add(1));
            }
            // 多写（⇒ Extra）
            if i < n {
                best = best.min(dp[i + 1][j].saturating_add(1));
            }
            // 免责跳过（零成本、无槽位、不产 token——仅在能降低总成本
            // 时被 DP 选用，即用户词无处配对＝复述被删词的位置锚定语义）
            if i < n && exempt_norm.contains(&user_norm[i]) {
                best = best.min(dp[i + 1][j]);
            }
            // 1 用户词 : k 参考词（缩写/快读展开 ⇒ Correct；单词展开
            // 如 can't＝cannot 亦走本通道）
            if i < n && j < m {
                if let Some(exp) = user_exp[i].as_deref() {
                    if !exp.is_empty() && expansion_matches(exp, &ref_norm, j) {
                        best = best.min(dp[i + 1][j + exp.len()]);
                    }
                }
                // k 用户词 : 1 参考词（反方向：参考句保留口语原形）
                if let Some(exp) = ref_exp[j].as_deref() {
                    if !exp.is_empty() && expansion_matches(exp, &user_norm, i) {
                        best = best.min(dp[i + exp.len()][j + 1]);
                    }
                }
            }
            dp[i][j] = best;
        }
    }

    // 回溯（同成本时按「同词配对 > 展开 > 同音 > 免责跳过 > 错词配对 >
    // 漏写 > 多写」定序，保证确定性且错词优先与原文配对（红显原文词）
    // 而非双计；免责跳过排在配对之后——用户词能对上参考词时绝不豁免）。
    let mut verdicts = Vec::with_capacity(n + m);
    let (mut i, mut j) = (0usize, 0usize);
    while i < n || j < m {
        let d = dp[i][j];
        if i < n && j < m && user_norm[i] == ref_norm[j] && dp[i + 1][j + 1] == d {
            verdicts.push(slot(TokenVerdict::Correct, Some(&reference[j]), Some(&user[i])));
            i += 1;
            j += 1;
        } else if i < n
            && j < m
            && user_exp[i]
                .as_deref()
                .is_some_and(|exp| !exp.is_empty() && expansion_matches(exp, &ref_norm, j))
            && dp[i + 1][j + user_exp[i].as_ref().expect("已判 Some").len()] == d
        {
            let k = user_exp[i].as_ref().expect("已判 Some").len();
            for t in 0..k {
                verdicts.push(slot(
                    TokenVerdict::Correct,
                    Some(&reference[j + t]),
                    (t == 0).then_some(user[i].as_str()),
                ));
            }
            i += 1;
            j += k;
        } else if i < n
            && j < m
            && ref_exp[j]
                .as_deref()
                .is_some_and(|exp| !exp.is_empty() && expansion_matches(exp, &user_norm, i))
            && dp[i + ref_exp[j].as_ref().expect("已判 Some").len()][j + 1] == d
        {
            let k = ref_exp[j].as_ref().expect("已判 Some").len();
            for t in 0..k {
                verdicts.push(slot(
                    TokenVerdict::Correct,
                    (t == 0).then(|| reference[j].clone()).as_ref(),
                    Some(&user[i + t]),
                ));
            }
            i += k;
            j += 1;
        } else if i < n
            && j < m
            && lang.is_homophone(&user[i], &reference[j].text)
            && dp[i + 1][j + 1] == d
        {
            verdicts.push(slot(TokenVerdict::Marked, Some(&reference[j]), Some(&user[i])));
            i += 1;
            j += 1;
        } else if i < n && exempt_norm.contains(&user_norm[i]) && dp[i + 1][j] == d {
            // 免责跳过：用户词零成本豁免（复述被删词），不产槽位
            i += 1;
        } else if i < n && j < m && dp[i + 1][j + 1].saturating_add(1) == d {
            verdicts.push(slot(TokenVerdict::Wrong, Some(&reference[j]), Some(&user[i])));
            i += 1;
            j += 1;
        } else if j < m && dp[i][j + 1].saturating_add(1) == d {
            verdicts.push(slot(TokenVerdict::Wrong, Some(&reference[j]), None));
            j += 1;
        } else if i < n && dp[i + 1][j].saturating_add(1) == d {
            verdicts.push(slot(TokenVerdict::Extra, None, Some(&user[i])));
            i += 1;
        } else {
            unreachable!("dp 回溯不变量：每步必有候选达成 dp[i][j]（{i},{j}）");
        }
    }
    verdicts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit_script::{EditOp, Reason, Span, EDIT_SCRIPT_SCHEMA_VERSION};
    use crate::segmentation::SplitFidelity;

    // —— 测试夹具 ——

    /// 清洗版判分基准句（工序 3 产物；`raw_text` 字段承载清洗文本）。
    fn clean_sentence(text: &str) -> Sentence {
        Sentence {
            id: 0,
            first_cue_index: 0,
            last_cue_index: 0,
            start_ms: 0,
            end_ms: 1000,
            raw_text: text.to_string(),
            words: Vec::new(),
            fidelity: SplitFidelity::Evidenced,
        }
    }

    const SID: &str = "mat-0007:0-0:0";

    fn sid() -> SentenceId {
        SentenceId(SID.to_string())
    }

    fn scored(result: ScoreOutcome) -> ScoringResult {
        match result {
            ScoreOutcome::Scored(result) => result,
            ScoreOutcome::CompositionActive => panic!("期望已判分，got CompositionActive"),
        }
    }

    fn verdicts_of(result: &ScoringResult) -> Vec<TokenVerdict> {
        result.tokens.iter().map(|t| t.verdict).collect()
    }

    fn verdicts(text: &str, input: &str) -> Vec<TokenVerdict> {
        verdicts_of(&scored(score(
            &sid(),
            &clean_sentence(text),
            input,
            &EnNormalize,
            &[],
            false,
        )))
    }

    // —— 判分场景（LLD3 §14.2 表逐行；04 §5 判分规则） ——

    #[test]
    fn exact_match_is_all_correct() {
        assert_eq!(
            verdicts("hello world", "hello world"),
            vec![TokenVerdict::Correct, TokenVerdict::Correct]
        );
    }

    #[test]
    fn case_and_punctuation_are_silently_correct() {
        // 标点、大小写：Correct 静默判对（不渲染）
        assert_eq!(
            verdicts("Hello, World!", "hello world"),
            vec![TokenVerdict::Correct, TokenVerdict::Correct]
        );
    }

    #[test]
    fn homophone_is_marked_not_wrong() {
        // 同音词：黄＋显示原文词，不判错（决策 11）
        assert_eq!(verdicts("their", "there"), vec![TokenVerdict::Marked]);
        assert_eq!(verdicts("to", "too"), vec![TokenVerdict::Marked]);
        // 同词不算同音（Correct 域）
        assert_eq!(verdicts("their", "their"), vec![TokenVerdict::Correct]);
    }

    #[test]
    fn abbreviation_expansion_is_silent_correct() {
        // 缩写：I'm ＝ I am（1 用户词 : k 参考词——每参考词一槽）
        assert_eq!(
            verdicts("I am here", "I'm here"),
            vec![
                TokenVerdict::Correct,
                TokenVerdict::Correct,
                TokenVerdict::Correct
            ]
        );
        // 反方向（1 参考词 : k 用户词——每用户词一槽，两侧槽位数对称）
        assert_eq!(
            verdicts("I'm here", "I am here"),
            vec![
                TokenVerdict::Correct,
                TokenVerdict::Correct,
                TokenVerdict::Correct
            ]
        );
    }

    #[test]
    fn contraction_expansion_is_symmetric() {
        // it's＝it is 双向（一环 §2.2/二环 §1.4：与同音组 its/it's 对齐，
        // 曾双向均判错——[Wrong, Extra] 与 [Wrong, Wrong]）
        assert_eq!(
            verdicts("it is", "it's"),
            vec![TokenVerdict::Correct, TokenVerdict::Correct]
        );
        assert_eq!(
            verdicts("it's", "it is"),
            vec![TokenVerdict::Correct, TokenVerdict::Correct]
        );
        // can't＝cannot（单词展开通道）；cannot＝can not（两词展开通道）
        assert_eq!(verdicts("can't", "cannot"), vec![TokenVerdict::Correct]);
        assert_eq!(verdicts("cannot", "can't"), vec![TokenVerdict::Correct]);
        assert_eq!(
            verdicts("can not", "cannot"),
            vec![TokenVerdict::Correct, TokenVerdict::Correct]
        );
        assert_eq!(
            verdicts("cannot", "can not"),
            vec![TokenVerdict::Correct, TokenVerdict::Correct]
        );
        // 同族高频缩读（二环 §1.4 缺口族抽查）
        assert_eq!(
            verdicts("we have", "we've"),
            vec![TokenVerdict::Correct, TokenVerdict::Correct]
        );
        assert_eq!(
            verdicts("let us", "let's"),
            vec![TokenVerdict::Correct, TokenVerdict::Correct]
        );
        assert_eq!(
            verdicts("should not", "shouldn't"),
            vec![TokenVerdict::Correct, TokenVerdict::Correct]
        );
    }

    #[test]
    fn colloquial_fast_speech_is_silent_correct() {
        // 口语快读：gonna ＝ going to（原形保留不规范化、无开关）
        assert_eq!(
            verdicts("going to", "gonna"),
            vec![TokenVerdict::Correct, TokenVerdict::Correct]
        );
        assert_eq!(
            verdicts("gonna", "going to"),
            vec![TokenVerdict::Correct, TokenVerdict::Correct]
        );
        assert_eq!(
            verdicts("want to", "wanna"),
            vec![TokenVerdict::Correct, TokenVerdict::Correct]
        );
    }

    #[test]
    fn real_wrong_word_is_wrong() {
        assert_eq!(
            verdicts("the cat", "teh cat"),
            vec![TokenVerdict::Wrong, TokenVerdict::Correct]
        );
    }

    #[test]
    fn extra_words_do_not_score_but_flag_review() {
        let result = scored(score(
            &sid(),
            &clean_sentence("hello world"),
            "hello big world",
            &EnNormalize,
            &[],
            false,
        ));
        assert_eq!(
            verdicts_of(&result),
            vec![
                TokenVerdict::Correct,
                TokenVerdict::Extra,
                TokenVerdict::Correct
            ]
        );
        assert!(result.needs_review(), "多写触发复查标记");
        // 无多写不触发
        let clean = scored(score(
            &sid(),
            &clean_sentence("hello world"),
            "hello world",
            &EnNormalize,
            &[],
            false,
        ));
        assert!(!clean.needs_review());
    }

    #[test]
    fn mixed_sentence_alignment() {
        // ref "going to the store" / user "gonna teh shop now"
        // → gonna 展开=going to（CC）；teh≠the（W）；shop≠store（W）；now 多写（Extra）
        assert_eq!(
            verdicts("going to the store", "gonna teh shop now"),
            vec![
                TokenVerdict::Correct,
                TokenVerdict::Correct,
                TokenVerdict::Wrong,
                TokenVerdict::Wrong,
                TokenVerdict::Extra
            ]
        );
    }

    #[test]
    fn omitted_reference_words_are_wrong() {
        // 漏写＝红显原文词（Wrong）
        assert_eq!(
            verdicts("hello big world", "hello world"),
            vec![
                TokenVerdict::Correct,
                TokenVerdict::Wrong,
                TokenVerdict::Correct
            ]
        );
    }

    #[test]
    fn adjacent_extra_and_omission_merge_into_single_wrong() {
        // 裁定（模块头「对齐裁定」注，一环 §2.1/二环 §2.4 维持）：相邻的
        // 「多写＋漏写」以 1 错成本合并为单个 Wrong 配对——占据参考槽位的
        // 错词＝替换错误（红显原文词「42」、actual＝用户词「now」），不拆
        // 成 Extra＋漏写（2 错）；Q15 的 Extra 限定**无参考槽位**的多写词
        // （独立标注＋触发复查），不因 DP 最优配对失效。
        assert_eq!(
            verdicts("the answer is 42 ok", "the answer is now ok"),
            vec![
                TokenVerdict::Correct,
                TokenVerdict::Correct,
                TokenVerdict::Correct,
                TokenVerdict::Wrong,
                TokenVerdict::Correct
            ]
        );
    }

    #[test]
    fn cjk_punctuation_ignored_and_width_folded() {
        // 中文：标点忽略（判分锚清洗版，标点不判错）
        let result = scored(score(
            &sid(),
            &clean_sentence("你好，世界！"),
            "你好世界",
            &ZhNormalize,
            &[],
            false,
        ));
        assert_eq!(
            verdicts_of(&result),
            vec![
                TokenVerdict::Correct,
                TokenVerdict::Correct,
                TokenVerdict::Correct,
                TokenVerdict::Correct
            ]
        );

        // 全半角：ＡＢＣ计划 ＝ abc计划（13 §3.3 CJK 全半角要点）
        let result = scored(score(
            &sid(),
            &clean_sentence("ＡＢＣ计划"),
            "abc计划",
            &ZhNormalize,
            &[],
            false,
        ));
        assert_eq!(
            verdicts_of(&result),
            vec![
                TokenVerdict::Correct,
                TokenVerdict::Correct,
                TokenVerdict::Correct
            ]
        );
    }

    #[test]
    fn empty_input_marks_all_reference_wrong() {
        let result = scored(score(
            &sid(),
            &clean_sentence("hello world"),
            "",
            &EnNormalize,
            &[],
            false,
        ));
        assert_eq!(
            verdicts_of(&result),
            vec![TokenVerdict::Wrong, TokenVerdict::Wrong]
        );
        assert_eq!(result.sentence_id, SID);
    }

    #[test]
    fn ime_composition_gates_scoring() {
        // CJK/日文 IME 组词期间不判分（04 §5「监听 compositionend」）
        assert_eq!(
            score(
                &sid(),
                &clean_sentence("你好世界"),
                "你好世", // 组词未确认的中间态
                &ZhNormalize,
                &[],
                true
            ),
            ScoreOutcome::CompositionActive
        );
    }

    // —— 免责词表（对齐位置锚定，一环 §2.4/二环 §1.1） ——

    #[test]
    fn exempt_delete_words_are_dropped_without_penalty() {
        // 用户复述了被删的结巴/语气词：无责丢弃（不计 Extra、不触发复查）
        let result = scored(score(
            &sid(),
            &clean_sentence("hello world"),
            "uh hello world",
            &EnNormalize,
            &["uh".to_string()],
            false,
        ));
        assert_eq!(
            verdicts_of(&result),
            vec![TokenVerdict::Correct, TokenVerdict::Correct]
        );
        assert!(!result.needs_review());

        // 无免责表则计多写（对照）
        let result = scored(score(
            &sid(),
            &clean_sentence("hello world"),
            "uh hello world",
            &EnNormalize,
            &[],
            false,
        ));
        assert_eq!(
            verdicts_of(&result),
            vec![
                TokenVerdict::Extra,
                TokenVerdict::Correct,
                TokenVerdict::Correct
            ]
        );
    }

    #[test]
    fn exempt_words_do_not_drop_matching_reference_words() {
        // 一环 §2.4 探针回归：被删结巴词与保留词同形（"I"）时，用户正确
        // 写的 "I" 不得被词面预过滤误伤（曾判 [Wrong, Correct]）
        let result = scored(score(
            &sid(),
            &clean_sentence("I think"),
            "I think",
            &EnNormalize,
            &["I".to_string(), "uh".to_string()],
            false,
        ));
        assert_eq!(
            verdicts_of(&result),
            vec![TokenVerdict::Correct, TokenVerdict::Correct]
        );
        assert!(!result.needs_review());

        // 文档自家例句形态（"uh I-I think" 删 "I-"）：用户复述结巴——
        // 多出的 "I" 按对齐位置零成本豁免（无槽位、不触发复查）
        let result = scored(score(
            &sid(),
            &clean_sentence("I think"),
            "I I think",
            &EnNormalize,
            &["I".to_string()],
            false,
        ));
        assert_eq!(
            verdicts_of(&result),
            vec![TokenVerdict::Correct, TokenVerdict::Correct]
        );
        assert!(!result.needs_review());
    }

    #[test]
    fn exempt_words_collects_delete_source_words() {
        // "uh I-I think"：删 "uh"（Filler）与 "I-"（StutterRepeat 前段）
        let script = EditScript {
            ops: vec![
                EditOp {
                    op: crate::edit_script::EditOpKind::Delete,
                    src_span: Span { start: 0, end: 2 },
                    new_text: None,
                    ts: None,
                    grounded: Some(true),
                    reason: Some(Reason::Filler),
                },
                EditOp {
                    op: crate::edit_script::EditOpKind::Keep,
                    src_span: Span { start: 2, end: 4 },
                    new_text: None,
                    ts: None,
                    grounded: None,
                    reason: None,
                },
                EditOp {
                    op: crate::edit_script::EditOpKind::Delete,
                    src_span: Span { start: 4, end: 6 },
                    new_text: None,
                    ts: None,
                    grounded: Some(true),
                    reason: Some(Reason::StutterRepeat),
                },
                EditOp {
                    op: crate::edit_script::EditOpKind::Keep,
                    src_span: Span { start: 6, end: 12 },
                    new_text: None,
                    ts: None,
                    grounded: None,
                    reason: None,
                },
            ],
            schema_version: EDIT_SCRIPT_SCHEMA_VERSION,
        };
        assert_eq!(
            exempt_words("uh I I- think", &script),
            vec!["uh".to_string(), "I".to_string()]
        );

        // 无据（grounded=false）Delete 被 apply 隔离、词仍在清洗版内，
        // 不入免责表
        let ungrounded = EditScript {
            ops: vec![
                EditOp {
                    op: crate::edit_script::EditOpKind::Delete,
                    src_span: Span { start: 0, end: 2 },
                    new_text: None,
                    ts: None,
                    grounded: Some(false),
                    reason: Some(Reason::Filler),
                },
                EditOp {
                    op: crate::edit_script::EditOpKind::Keep,
                    src_span: Span { start: 2, end: 14 },
                    new_text: None,
                    ts: None,
                    grounded: None,
                    reason: None,
                },
            ],
            schema_version: EDIT_SCRIPT_SCHEMA_VERSION,
        };
        assert_eq!(exempt_words("uh hello world", &ungrounded), Vec::<String>::new());
    }

    // —— TokenScore 词面/span 映射（二环 §2.2） ——

    fn token(verdict: TokenVerdict, expected: Option<&str>, actual: Option<&str>, span: Option<Span>) -> TokenScore {
        TokenScore {
            verdict,
            expected: expected.map(str::to_string),
            actual: actual.map(str::to_string),
            span,
        }
    }

    #[test]
    fn tokens_carry_word_text_and_reference_span() {
        // WrongWordRecord.word 与 Q15「显示原文词」由 payload 直接派生：
        // "the cat sat" 词 span＝the[0,3) cat[4,7) sat[8,11)
        let result = scored(score(
            &sid(),
            &clean_sentence("the cat sat"),
            "teh cat",
            &EnNormalize,
            &[],
            false,
        ));
        assert_eq!(
            result.tokens,
            vec![
                token(
                    TokenVerdict::Wrong,
                    Some("the"),
                    Some("teh"),
                    Some(Span { start: 0, end: 3 })
                ),
                token(
                    TokenVerdict::Correct,
                    Some("cat"),
                    Some("cat"),
                    Some(Span { start: 4, end: 7 })
                ),
                token(
                    TokenVerdict::Wrong,
                    Some("sat"),
                    None,
                    Some(Span { start: 8, end: 11 })
                ),
            ]
        );
        assert_eq!(result.wrong_words(), vec!["the", "sat"]);
        assert!(result.has_wrong());

        // Marked 附原文词（黄显参考词、actual＝用户词）
        let result = scored(score(
            &sid(),
            &clean_sentence("their"),
            "there",
            &EnNormalize,
            &[],
            false,
        ));
        assert_eq!(
            result.tokens,
            vec![token(
                TokenVerdict::Marked,
                Some("their"),
                Some("there"),
                Some(Span { start: 0, end: 5 })
            )]
        );

        // Extra 无参考槽位：expected/span＝None、actual＝多写的用户词
        let result = scored(score(
            &sid(),
            &clean_sentence("hello world"),
            "hello big world",
            &EnNormalize,
            &[],
            false,
        ));
        assert_eq!(
            result.tokens[1],
            token(TokenVerdict::Extra, None, Some("big"), None)
        );
    }

    #[test]
    fn expansion_tokens_split_word_faces_by_slot() {
        // 1:k（用户 "gonna" 展开＝参考 going/to）：每参考词一槽，用户词
        // 只落首槽——两侧词面各恰好出现一次，映射可重建（二环 §2.2 探针 B）
        let result = scored(score(
            &sid(),
            &clean_sentence("going to school"),
            "gonna school",
            &EnNormalize,
            &[],
            false,
        ));
        assert_eq!(
            result.tokens,
            vec![
                token(
                    TokenVerdict::Correct,
                    Some("going"),
                    Some("gonna"),
                    Some(Span { start: 0, end: 5 })
                ),
                token(
                    TokenVerdict::Correct,
                    Some("to"),
                    None,
                    Some(Span { start: 6, end: 8 })
                ),
                token(
                    TokenVerdict::Correct,
                    Some("school"),
                    Some("school"),
                    Some(Span { start: 9, end: 15 })
                ),
            ]
        );

        // k:1（参考保留口语原形 "gonna"、用户写 going to）：每用户词一槽，
        // 参考词面只落首槽
        let result = scored(score(
            &sid(),
            &clean_sentence("gonna school"),
            "going to school",
            &EnNormalize,
            &[],
            false,
        ));
        assert_eq!(
            result.tokens,
            vec![
                token(
                    TokenVerdict::Correct,
                    Some("gonna"),
                    Some("going"),
                    Some(Span { start: 0, end: 5 })
                ),
                token(TokenVerdict::Correct, None, Some("to"), None),
                token(
                    TokenVerdict::Correct,
                    Some("school"),
                    Some("school"),
                    Some(Span { start: 6, end: 12 })
                ),
            ]
        );
    }

    // —— ScoreOutcome 严格反序列化 ——

    #[test]
    fn score_outcome_rejects_unknown_variants_and_fields() {
        assert!(
            serde_json::from_value::<ScoreOutcome>(serde_json::json!({"outcome": "pending"}))
                .is_err()
        );
        assert!(serde_json::from_value::<ScoreOutcome>(serde_json::json!({
            "outcome": "composition_active", "extra": 1
        }))
        .is_err());
        let ok: ScoreOutcome = serde_json::from_value(serde_json::json!({
            "outcome": "composition_active"
        }))
        .unwrap();
        assert_eq!(ok, ScoreOutcome::CompositionActive);
        // TokenScore 载荷往返（词面/锚点随判分结果外发）
        let ok: ScoreOutcome = serde_json::from_value(serde_json::json!({
            "outcome": "scored",
            "sentence_id": "s1",
            "tokens": [
                {"verdict": "correct", "expected": "the", "actual": "teh", "span": {"start": 0, "end": 3}},
                {"verdict": "extra", "expected": null, "actual": "big", "span": null}
            ]
        }))
        .unwrap();
        assert_eq!(
            ok,
            ScoreOutcome::Scored(ScoringResult {
                sentence_id: "s1".to_string(),
                tokens: vec![
                    token(
                        TokenVerdict::Correct,
                        Some("the"),
                        Some("teh"),
                        Some(Span { start: 0, end: 3 })
                    ),
                    token(TokenVerdict::Extra, None, Some("big"), None),
                ],
            })
        );
        // 旧形态（裸枚举数组）必拒——载荷结构是契约面
        assert!(serde_json::from_value::<ScoreOutcome>(serde_json::json!({
            "outcome": "scored", "sentence_id": "s1", "tokens": ["extra"]
        }))
        .is_err());
        // TokenScore 未知键必拒
        assert!(serde_json::from_value::<ScoreOutcome>(serde_json::json!({
            "outcome": "scored",
            "sentence_id": "s1",
            "tokens": [{"verdict": "correct", "expected": null, "actual": null, "span": null, "word": "x"}]
        }))
        .is_err());
    }
}
