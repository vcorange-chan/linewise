//! 无损切句（工序 1）：LLM 碎片索引分组 → 整句（core 纯逻辑）。
//!
//! 依据：04-业务逻辑 §4 工序 1（语义分组 + min/max 回填，不重写）、
//! 05-工作流程 工序1（LLM 只输出碎片索引分组，JSON mode；失败重试 ≤2 → 人工）、
//! 06-技术架构 §3.6（三校验分界：格式校验＋词级 diff 在 core 纯逻辑，
//! 语义等价在 provider——能用代码判定的留 core）。
//!
//! 两道校验按序执行，命中即返回首个类型化失败（[`SegmentationError::check`]
//! 标明哪道校验，变体字段标明哪个索引/句）：
//! ① schema＝类型化分组形态（空组/索引越界；JSON 层 deny_unknown_fields
//!    在 provider 反序列化边界，不在此重复）；
//! ② partition 完整性＝每索引恰好一次、组内严格递增、组间有序。
//!
//! 词级一致性（05 工序1 所称「词级 diff」）在这两道之后是**构造自洽
//! 断言**而非对 LLM 输出的独立校验：LLM 只输出索引，partition 通过即
//! 蕴含重拼文本与碎片序列逐词一致（见 [`segment_cues`] 内 debug_assert）。
//! 对 LLM 输出的可判定校验＝①②两道；语义等价归 provider
//! verify_equivalence（06 §3.6）。
//!
//! 时间区间由 min/max 确定性回填（05 L1：LLM 不算时间）；
//! 碎片时间轴/词戳合法性由 [`crate::validate::validate_subtitle`] 前置保证。

use std::fmt;

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

use crate::subtitle::SubtitleCue;
use crate::timing::WordSpan;

/// 句块边界与完整性证据（新时间只来自既有证据，06 §3.5 口径延伸）。
///
/// - [`SplitFidelity::Evidenced`]：句边界落在碎片（cue）边界或词级时间戳
///   边界上——两者均为对齐证据；
/// - [`SplitFidelity::Degraded`]：没有足够证据继续细切，或语义接缝未确认，
///   保留原始范围粗块；可播放该范围，但不冒称完整句或精确逐词定位。
///   **不做均分或插值冒充精确**。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitFidelity {
    /// 边界全部有对齐证据（碎片戳/词戳）
    #[default]
    Evidenced,
    /// 待确认粗块：无可切证据或语义接缝不确定，保留原始范围
    Degraded,
}

/// 整句（Sentence，类图 06 / 08 术语表）：若干连续碎片合并后的完整句子。
///
/// 持久层只承载原始版（raw）——清洗版由工序 3 编辑脚本派生，两版共享
/// 句边界；派生的清洗句以**同构 Sentence 值**承载（`raw_text` 字段装载
/// 清洗文本，如判分基准 [`crate::scoring::score`] 的入参），不改类型
/// 形态。含 f32 置信度的词戳挂点，故不派生 `Eq`/`Hash`（值比较走
/// `PartialEq`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sentence {
    /// 句输出位置序号（切句 0..；二次切分按结果顺序重编号会漂移）。
    /// 仅作运行期索引；持久身份/跨端引用必须用 [`Sentence::stable_id`]。
    pub id: u64,
    /// 首碎片下标（含）
    pub first_cue_index: u32,
    /// 末碎片下标（含）
    pub last_cue_index: u32,
    /// 起始时间（毫秒）＝组内 cue.start 的 min（min/max 回填）
    pub start_ms: u64,
    /// 结束时间（毫秒）＝组内 cue.end 的 max（min/max 回填）
    pub end_ms: u64,
    /// 原始版文本：组内碎片文本无损拼接（空文本碎片不参与拼接；
    /// 连接符按脚本区分，见 `build_sentence`）
    pub raw_text: String,
    /// 词级时间戳：组内 cue.words 按出现序合并携带；旧数据可为空。
    ///
    /// 一致性不变量（全部产出路径强制）：`words` 非空时其文本词序列与
    /// `raw_text` 逐词一致，否则为空——不一致词戳不构成对齐证据，句构建
    /// 时即被丢弃（静音/判分按词戳消费前无须再以 fidelity 门禁）。
    #[serde(default)]
    pub words: Vec<WordSpan>,
    /// 句块证据：已确认碎片/词界为 Evidenced；待确认粗块为 Degraded
    #[serde(default)]
    pub fidelity: SplitFidelity,
}

/// 句稳定身份（类图 06 `SentenceId` newtype：string 单值，贯穿编辑脚本/
/// 判分/复习三表；下游 `ScoringResult`/`SentenceCard`/`PracticeEvent` 的
/// `sentence_id: String` 均承载本类型的字符串值）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SentenceId(pub String);

impl SentenceId {
    /// material 内稳定派生：`(material_id, cue 区间, 同区间序号)`。
    ///
    /// 不依赖输出位置——[`Sentence::id`] 在二次切分重编号后漂移，本派生
    /// 不受影响：未再切句的 cue 区间不变 ⇒ 身份不变；句的 cue 区间在
    /// material 内互不重叠（partition 校验保证），词边界再切产生的同
    /// 区间多块以 `ordinal`（块内序 0..）区分。字符串格式属实现细节，
    /// 仅承诺：纯函数确定、同 material 内唯一、跨重编号稳定。
    pub fn from_cue_range(
        material_id: &str,
        first_cue_index: u32,
        last_cue_index: u32,
        ordinal: u32,
    ) -> Self {
        Self(format!(
            "{material_id}:{first_cue_index}-{last_cue_index}:{ordinal}"
        ))
    }
}

impl Sentence {
    /// 本句在 material 内的稳定身份（派生规则见 [`SentenceId::from_cue_range`]）。
    ///
    /// `ordinal`：同 cue 区间输出块中的序号——未再切/碎片边界再切恒 0，
    /// 仅词边界再切产生的同 cue 多块按输出序取 0, 1, …。
    pub fn stable_id(&self, material_id: &str, ordinal: u32) -> SentenceId {
        SentenceId::from_cue_range(
            material_id,
            self.first_cue_index,
            self.last_cue_index,
            ordinal,
        )
    }
}

/// 两道校验分类（05 工序1；重试/转人工路由按道分路；词级一致性是
/// 构造自洽断言、非校验道，见模块文档）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentationCheck {
    /// ① schema：类型化分组形态
    Schema,
    /// ② partition 完整性
    Partition,
}

/// 无损切句校验失败：哪道校验（变体所属段位）＋哪个索引/句（结构化字段）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentationError {
    /// schema：分组为空（无碎片）
    EmptyGroup {
        /// 空分组在分组序列中的下标
        group: usize,
    },
    /// schema：碎片索引越出 `[0, cue_count)` 域
    IndexOutOfBounds {
        /// 所属分组下标
        group: usize,
        /// 越界索引
        index: usize,
        /// 碎片总数
        cue_count: usize,
    },
    /// partition：组内索引非严格递增
    GroupNotIncreasing {
        /// 所属分组下标
        group: usize,
        /// 组内位置
        position: usize,
        /// 违例索引
        index: usize,
        /// 前一索引
        prev_index: usize,
    },
    /// partition：组间乱序（本组首索引未在前组末索引之后）
    GroupOutOfOrder {
        /// 所属分组下标
        group: usize,
        /// 本组首索引
        first_index: usize,
        /// 前组末索引
        prev_last_index: usize,
    },
    /// partition：碎片索引跨组重复出现
    DuplicateIndex {
        /// 重复出现处的分组下标
        group: usize,
        /// 重复的碎片索引
        index: usize,
    },
    /// partition：碎片索引未被任何分组覆盖
    MissingIndex {
        /// 缺失的碎片索引
        index: usize,
    },
}

impl SegmentationError {
    /// 命中的校验道（05 工序1 两道校验；词级一致性见模块文档——
    /// partition 通过后由构造保证，不设校验道）。
    pub const fn check(&self) -> SegmentationCheck {
        match self {
            Self::EmptyGroup { .. } | Self::IndexOutOfBounds { .. } => SegmentationCheck::Schema,
            Self::GroupNotIncreasing { .. }
            | Self::GroupOutOfOrder { .. }
            | Self::DuplicateIndex { .. }
            | Self::MissingIndex { .. } => SegmentationCheck::Partition,
        }
    }
}

impl fmt::Display for SegmentationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyGroup { group } => write!(f, "schema 校验失败：分组 {group} 为空"),
            Self::IndexOutOfBounds {
                group,
                index,
                cue_count,
            } => write!(
                f,
                "schema 校验失败：分组 {group} 索引 {index} 越出碎片域 [0, {cue_count})"
            ),
            Self::GroupNotIncreasing {
                group,
                position,
                index,
                prev_index,
            } => write!(
                f,
                "partition 校验失败：分组 {group} 第 {position} 个索引 {index} 非严格递增（前值 {prev_index}）"
            ),
            Self::GroupOutOfOrder {
                group,
                first_index,
                prev_last_index,
            } => write!(
                f,
                "partition 校验失败：分组 {group} 首索引 {first_index} 未在前组末索引 {prev_last_index} 之后"
            ),
            Self::DuplicateIndex { group, index } => write!(
                f,
                "partition 校验失败：碎片索引 {index} 在分组 {group} 重复出现"
            ),
            Self::MissingIndex { index } => {
                write!(f, "partition 校验失败：碎片索引 {index} 未被任何分组覆盖")
            }
        }
    }
}

impl SegmentationError {
    /// Safe public field diagnostics: only locations and numeric index evidence,
    /// never source text, provider credentials or a fabricated JSON syntax line.
    pub fn diagnostic(&self, grouping: &[Vec<usize>], cue_count: usize) -> String {
        let location = |group: usize, index: usize| {
            grouping
                .get(group)
                .and_then(|indices| indices.iter().position(|value| *value == index))
                .map(|position| format!("groups[{group}][{position}]"))
                .unwrap_or_else(|| format!("groups[{group}]"))
        };
        match *self {
            Self::EmptyGroup{group}=>format!("groups[{group}]：应为非空索引数组，实际为空数组。"),
            Self::IndexOutOfBounds{group,index,cue_count}=>format!("{}：索引越界，实际为 {index}，允许范围为 [0, {cue_count})。",location(group,index)),
            Self::GroupNotIncreasing{group,position,index,prev_index}=>format!("groups[{group}][{position}]：索引应严格大于前值 {prev_index}，实际为 {index}（{}）。",if index==prev_index{"重复索引"}else{"组内乱序"}),
            Self::GroupOutOfOrder{group,first_index,prev_last_index}=>format!("groups[{group}][0]：索引应大于前一组末值 {prev_last_index}，实际为 {first_index}（组间乱序）。"),
            Self::DuplicateIndex{group,index}=>format!("{}：索引 {index} 重复；每个输入碎片只能出现一次。",location(group,index)),
            Self::MissingIndex{index}=>{
                for (group,indices) in grouping.iter().enumerate() {
                    if let Some((position,actual))=indices.iter().enumerate().find(|(_,value)|**value>index) {
                        let end=actual-1;
                        let missing=if index==end {index.to_string()} else {format!("{index}..{end}")};
                        return format!("groups[{group}][{position}]：预期索引 {index}，实际为 {actual}；缺少索引 {missing}。groups 必须逐个列出全部碎片索引，不能用起止索引代替中间内容。");
                    }
                }
                let end=cue_count.saturating_sub(1);
                let missing=if index>=end {index.to_string()} else {format!("{index}..{end}")};
                format!("groups：数组已结束，仍缺少索引 {missing}；输入共有 {cue_count} 个碎片，必须每个恰好覆盖一次。")
            }
        }
    }
}
impl std::error::Error for SegmentationError {}

/// 无损切句：碎片序列 + LLM 索引分组 → 整句序列。
///
/// 两道校验按 05 工序1 顺序执行（schema → partition），命中即返回首个
/// 类型化失败（单点定位足够驱动「重试 ≤2 → 人工」）。全部通过后按分组
/// 构建整句：min/max 回填时间区间、碎片文本无损拼接、词戳按序合并、
/// `fidelity` 恒为 [`SplitFidelity::Evidenced`]（工序 1 边界即碎片边界）。
/// 词级一致性（重拼 vs 碎片序列）在此由构造保证，仅留 debug_assert
/// 自洽断言（见模块文档）。
///
/// 空碎片序列 + 空分组 → 空句序列（Ok）。碎片时间轴/词戳合法性由
/// [`crate::validate::validate_subtitle`] 前置保证，本函数不重复校验。
pub fn segment_cues(
    cues: &[SubtitleCue],
    grouping: &[Vec<usize>],
) -> Result<Vec<Sentence>, SegmentationError> {
    // ① schema：类型化分组形态（空组/索引越界）
    for (group, indices) in grouping.iter().enumerate() {
        if indices.is_empty() {
            return Err(SegmentationError::EmptyGroup { group });
        }
        for &index in indices {
            if index >= cues.len() {
                return Err(SegmentationError::IndexOutOfBounds {
                    group,
                    index,
                    cue_count: cues.len(),
                });
            }
        }
    }

    // ② partition：每索引恰好一次、组内严格递增、组间有序
    let mut seen = vec![false; cues.len()];
    let mut prev_group_last: Option<usize> = None;
    for (group, indices) in grouping.iter().enumerate() {
        let mut prev_in_group: Option<usize> = None;
        for (position, &index) in indices.iter().enumerate() {
            if let Some(previous) = prev_in_group {
                if index <= previous {
                    return Err(SegmentationError::GroupNotIncreasing {
                        group,
                        position,
                        index,
                        prev_index: previous,
                    });
                }
            }
            prev_in_group = Some(index);
            if seen[index] {
                return Err(SegmentationError::DuplicateIndex { group, index });
            }
            seen[index] = true;
        }
        // 组间有序（组内非空已由 schema 保证）
        if let Some(previous) = prev_group_last {
            if indices[0] <= previous {
                return Err(SegmentationError::GroupOutOfOrder {
                    group,
                    first_index: indices[0],
                    prev_last_index: previous,
                });
            }
        }
        prev_group_last = prev_in_group;
    }
    if let Some(index) = seen.iter().position(|&covered| !covered) {
        return Err(SegmentationError::MissingIndex { index });
    }

    // ③ 构建；词级一致性自洽断言（partition 通过 ⇒ 重拼由构造逐词一致，
    // 非对 LLM 输出的独立校验——见模块文档）
    let mut sentences = Vec::with_capacity(grouping.len());
    for (ordinal, indices) in grouping.iter().enumerate() {
        let first_index = indices[0] as u32;
        let last_index = indices[indices.len() - 1] as u32;
        let sentence = build_sentence(
            indices.iter().map(|&index| &cues[index]),
            first_index,
            last_index,
        );
        debug_assert!(
            first_word_divergence(
                indices
                    .iter()
                    .map(|&index| cues[index].text.as_str())
                    .flat_map(|text| text.unicode_words()),
                sentence.raw_text.unicode_words(),
            )
            .is_none(),
            "构造自洽被破坏：分组 {ordinal} 重拼文本与碎片词序列不一致"
        );
        sentences.push(Sentence {
            id: ordinal as u64,
            ..sentence
        });
    }
    Ok(sentences)
}

/// 由一组碎片构建整句（min/max 回填＋无损拼接＋词戳一致性门禁）。
///
/// 拼接连接符按脚本区分（[`join_cue_texts`]）：CJK（含假名，无空格
/// 脚本）边界不插空格，其余插单空格——两种连接符都不增删词
/// （UAX#29 下空格恒为词边界），词序列与碎片序列恒逐词一致。
///
/// 词戳一致性门禁：合并后的 `words` 与 `raw_text` 词序列逐词比对，
/// 不一致即清空（不一致词戳不构成证据，不得随句外流——静音/判分
/// 消费方见 [`Sentence::words`] 不变量）。
///
/// 前置条件：`cues` 非空（schema/分块调用方保证）；`id` 置 0，由调用方编号。
pub(crate) fn build_sentence<'a>(
    cues: impl IntoIterator<Item = &'a SubtitleCue>,
    first_index: u32,
    last_index: u32,
) -> Sentence {
    let mut start_ms = u64::MAX;
    let mut end_ms = 0;
    let mut parts: Vec<&str> = Vec::new();
    let mut words: Vec<WordSpan> = Vec::new();
    let mut estimated = false;
    for cue in cues {
        estimated |= cue.end_estimated;
        start_ms = start_ms.min(cue.start_ms);
        end_ms = end_ms.max(cue.end_ms);
        if !cue.text.is_empty() {
            parts.push(cue.text.as_str());
        }
        words.extend(cue.words.iter().cloned());
    }
    let raw_text = join_cue_texts(&parts);
    if first_word_divergence(
        raw_text.unicode_words(),
        words.iter().flat_map(|word| word.text.unicode_words()),
    )
    .is_some()
    {
        words.clear();
    }
    Sentence {
        id: 0,
        first_cue_index: first_index,
        last_cue_index: last_index,
        start_ms,
        end_ms,
        raw_text,
        words,
        fidelity: if estimated {
            SplitFidelity::Degraded
        } else {
            SplitFidelity::Evidenced
        },
    }
}

/// CJK 判定（无空格脚本）：汉字（统一表意＋兼容区＋扩展 A–I 全区，
/// 含扩展 G/H U+30000–323AF）与平假名/片假名（中/日同用 CER 口径，
/// 08 术语表 §3.2）。计数域与拼接连接符共用。
pub(crate) const fn is_cjk(c: char) -> bool {
    matches!(
        c,
        '\u{3400}'..='\u{4DBF}'       // CJK 扩展 A
        | '\u{4E00}'..='\u{9FFF}'     // CJK 统一表意
        | '\u{F900}'..='\u{FAFF}'     // CJK 兼容表意
        | '\u{3040}'..='\u{309F}'     // 平假名
        | '\u{30A0}'..='\u{30FF}'     // 片假名
        | '\u{20000}'..='\u{2EE5F}'   // CJK 扩展 B–F＋I
        | '\u{30000}'..='\u{323AF}'   // CJK 扩展 G＋H
    )
}

/// 碎片文本无损拼接：连接符按脚本区分——相邻两侧边界任一侧为 CJK
/// （无空格脚本）或任一侧已有空白时不插连接符，其余插单空格（如 `"今天天气"+"很好"`
/// → `"今天天气很好"`、`"hello"+"world"` → `"hello world"`）。
/// 原片段内已有的空白/标点原样保留，不 trim 或合并空白。
/// UAX#29 下空格恒为词边界、不并词，两种连接符均保持词序列不变。
pub(crate) fn join_cue_texts(parts: &[&str]) -> String {
    let mut raw = String::new();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            let previous = parts[index - 1].chars().next_back();
            let next = part.chars().next();
            let boundary_has_separator =
                previous.is_some_and(char::is_whitespace) || next.is_some_and(char::is_whitespace);
            let boundary_has_cjk = previous.is_some_and(is_cjk) || next.is_some_and(is_cjk);
            if !boundary_has_separator && !boundary_has_cjk {
                raw.push(' ');
            }
        }
        raw.push_str(part);
    }
    raw
}

/// 词级比较（unicode 词切分，两侧同源）：返回首个分歧
/// （词序位置、期望词、实际词；多出/缺失侧为空串），逐词一致返回 `None`。
///
/// 工序 1 构造自洽断言、句构建词戳一致性门禁与工序 2 词戳证据完整性共用。
pub(crate) fn first_word_divergence<'a>(
    mut expected: impl Iterator<Item = &'a str>,
    mut actual: impl Iterator<Item = &'a str>,
) -> Option<(usize, String, String)> {
    let mut position = 0usize;
    loop {
        match (expected.next(), actual.next()) {
            (Some(e), Some(a)) if e == a => position += 1,
            (Some(e), Some(a)) => return Some((position, e.to_string(), a.to_string())),
            (Some(e), None) => return Some((position, e.to_string(), String::new())),
            (None, Some(a)) => return Some((position, String::new(), a.to_string())),
            (None, None) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(id: u64, start_ms: u64, end_ms: u64, text: &str) -> SubtitleCue {
        SubtitleCue {
            end_estimated: false,
            id,
            start_ms,
            end_ms,
            text: text.to_string(),
            words: Vec::new(),
        }
    }

    fn word_span(start_ms: u64, end_ms: u64, text: &str) -> WordSpan {
        WordSpan {
            start_ms,
            end_ms,
            text: text.to_string(),
            confidence: Some(0.9),
        }
    }

    #[test]
    fn empty_cues_and_grouping_yield_empty_sentences() {
        assert_eq!(segment_cues(&[], &[]), Ok(Vec::new()));
    }

    #[test]
    fn single_cue_single_group_builds_one_sentence() {
        let cues = vec![cue(1, 100, 900, "hello world")];
        let sentences = segment_cues(&cues, &[vec![0]]).expect("切句成功");
        assert_eq!(sentences.len(), 1);
        let sentence = &sentences[0];
        assert_eq!(
            (
                sentence.id,
                sentence.first_cue_index,
                sentence.last_cue_index
            ),
            (0, 0, 0)
        );
        assert_eq!((sentence.start_ms, sentence.end_ms), (100, 900));
        assert_eq!(sentence.raw_text, "hello world");
        assert_eq!(sentence.fidelity, SplitFidelity::Evidenced);
    }

    #[test]
    fn multi_group_merges_words_and_backfills_min_max() {
        let cues = vec![
            SubtitleCue {
                end_estimated: false,
                id: 1,
                start_ms: 0,
                end_ms: 1000,
                text: "Today".to_string(),
                words: vec![word_span(0, 500, "Today")],
            },
            SubtitleCue {
                end_estimated: false,
                id: 2,
                start_ms: 1000,
                end_ms: 2000,
                text: "is Friday".to_string(),
                words: vec![word_span(1000, 1200, "is"), word_span(1200, 2000, "Friday")],
            },
            SubtitleCue {
                end_estimated: false,
                id: 3,
                start_ms: 2000,
                end_ms: 3000,
                text: "again".to_string(),
                words: vec![word_span(2000, 3000, "again")],
            },
        ];
        let sentences = segment_cues(&cues, &[vec![0, 1], vec![2]]).expect("切句成功");
        assert_eq!(sentences.len(), 2);
        assert_eq!(sentences[0].raw_text, "Today is Friday");
        assert_eq!(sentences[0].words.len(), 3);
        assert_eq!((sentences[0].start_ms, sentences[0].end_ms), (0, 2000));
        assert_eq!(
            (sentences[0].first_cue_index, sentences[0].last_cue_index),
            (0, 1)
        );
        assert_eq!(sentences[1].raw_text, "again");
        assert_eq!((sentences[1].start_ms, sentences[1].end_ms), (2000, 3000));
        assert_eq!((sentences[1].id, sentences[1].first_cue_index), (1, 2));
    }

    #[test]
    fn time_backfill_is_literal_min_max() {
        // min/max 回填按字面取组内极值（时间轴合法性由 validate_subtitle 前置）
        let cues = vec![cue(1, 100, 200, "a"), cue(2, 50, 300, "b")];
        let sentences = segment_cues(&cues, &[vec![0, 1]]).expect("切句成功");
        assert_eq!((sentences[0].start_ms, sentences[0].end_ms), (50, 300));
    }

    #[test]
    fn empty_text_cue_contributes_nothing_to_join() {
        let cues = vec![
            cue(1, 0, 500, "hello"),
            cue(2, 500, 900, ""),
            cue(3, 900, 1200, "world"),
        ];
        let sentences = segment_cues(&cues, &[vec![0, 1, 2]]).expect("切句成功");
        assert_eq!(sentences[0].raw_text, "hello world");
    }

    #[test]
    fn cjk_cues_join_without_space_injection() {
        // 无空格脚本：跨碎片拼接不逐字/逐碎片插空格（旧版 `join(" ")` 会
        // 产出 "今天天气 很好"——词级虽无损，字面被改写，BLOCKER-1 同源）
        let cues = vec![cue(1, 0, 1000, "今天天气"), cue(2, 1000, 2000, "很好")];
        let sentences = segment_cues(&cues, &[vec![0, 1]]).expect("切句成功");
        assert_eq!(sentences[0].raw_text, "今天天气很好");
        assert!(first_word_divergence(
            cues.iter().flat_map(|cue| cue.text.unicode_words()),
            sentences[0].raw_text.unicode_words(),
        )
        .is_none());
    }

    #[test]
    fn cue_join_separator_is_script_aware() {
        // 空格脚本边界插空格；CJK 与拉丁混接边界不插
        assert_eq!(join_cue_texts(&["hello", "world"]), "hello world");
        assert_eq!(join_cue_texts(&["今天", "天气"]), "今天天气");
        assert_eq!(join_cue_texts(&["hello", "世界"]), "hello世界");
        assert_eq!(join_cue_texts(&["世界", "hello"]), "世界hello");
        // 词序列不变量：拼接产物逐词＝碎片词序列拼接（两种连接符均如此）
        for parts in [
            vec!["hello", "world"],
            vec!["今天", "天气"],
            vec!["hello", "世界", "again"],
        ] {
            let joined = join_cue_texts(&parts);
            assert!(first_word_divergence(
                parts.iter().flat_map(|text| text.unicode_words()),
                joined.unicode_words(),
            )
            .is_none());
        }
    }

    #[test]
    fn cue_join_preserves_existing_boundary_whitespace_and_punctuation() {
        assert_eq!(join_cue_texts(&["Hello ", "world."]), "Hello world.");
        assert_eq!(join_cue_texts(&["Hello", " world."]), "Hello world.");
        // Two source spaces stay two; this fixes only an injected separator.
        assert_eq!(join_cue_texts(&["Hello ", " world."]), "Hello  world.");
        assert_eq!(
            join_cue_texts(&["  Hello\t", "world.\n"]),
            "  Hello\tworld.\n"
        );
        assert_eq!(
            join_cue_texts(&["Hello\u{a0}", "world."]),
            "Hello\u{a0}world."
        );
        assert_eq!(join_cue_texts(&["你好\n", "world!"]), "你好\nworld!");
        assert_eq!(join_cue_texts(&["Hello,", "world!"]), "Hello, world!");
        assert_eq!(join_cue_texts(&["今天", "天气！"]), "今天天气！");
        for parts in [
            vec!["Hello ", "world."],
            vec!["Hello", " world."],
            vec!["Hello ", " world."],
            vec!["  Hello\t", "world.\n"],
            vec!["Hello\u{a0}", "world."],
            vec!["你好\n", "world!"],
        ] {
            assert!(first_word_divergence(
                parts.iter().flat_map(|text| text.unicode_words()),
                join_cue_texts(&parts).unicode_words(),
            )
            .is_none());
        }
    }

    #[test]
    fn inconsistent_word_stamps_are_dropped_not_carried() {
        // 词戳与碎片文本逐词不一致 ⇒ 不构成证据，句构建即清空（不外流）
        let cues = vec![SubtitleCue {
            end_estimated: false,
            id: 1,
            start_ms: 0,
            end_ms: 1000,
            text: "hello world".to_string(),
            words: vec![word_span(0, 500, "hallo"), word_span(500, 1000, "welt")],
        }];
        let sentences = segment_cues(&cues, &[vec![0]]).expect("切句成功");
        assert_eq!(sentences[0].raw_text, "hello world");
        assert!(sentences[0].words.is_empty(), "不一致词戳不得随句携带");
    }

    #[test]
    fn stable_id_is_position_independent_and_unique_per_chunk() {
        let cues = vec![cue(1, 0, 1000, "a"), cue(2, 1000, 2000, "b")];
        let sentence = &segment_cues(&cues, &[vec![0], vec![1]]).expect("切句成功")[0];
        // 纯函数确定；同区间不同 ordinal 区分词边界再切块
        assert_eq!(
            sentence.stable_id("m1", 0),
            SentenceId::from_cue_range("m1", 0, 0, 0)
        );
        assert_eq!(sentence.stable_id("m1", 0).0, sentence.stable_id("m1", 0).0);
        assert_ne!(sentence.stable_id("m1", 0), sentence.stable_id("m1", 1));
        assert_ne!(sentence.stable_id("m1", 0), sentence.stable_id("m2", 0));
        assert_eq!(
            sentence.stable_id("m1", 0).0.as_str(),
            "m1:0-0:0",
            "字符串格式属实现细节，断言仅锁定可读性"
        );
    }

    #[test]
    fn sentence_id_serde_is_transparent_string() {
        assert_eq!(
            serde_json::to_string(&SentenceId("m:0-0:0".to_string())).expect("serialize"),
            r#""m:0-0:0""#
        );
        let parsed: SentenceId = serde_json::from_str(r#""m:0-0:0""#).expect("deserialize");
        assert_eq!(parsed.0, "m:0-0:0");
    }

    #[test]
    fn negative_empty_group_reports_schema() {
        let cues = vec![cue(1, 0, 100, "a")];
        let error = segment_cues(&cues, &[vec![], vec![0]]).unwrap_err();
        assert_eq!(error, SegmentationError::EmptyGroup { group: 0 });
        assert_eq!(error.check(), SegmentationCheck::Schema);
    }

    #[test]
    fn negative_index_out_of_bounds_reports_schema() {
        let cues = vec![cue(1, 0, 100, "a"), cue(2, 100, 200, "b")];
        let error = segment_cues(&cues, &[vec![0], vec![2]]).unwrap_err();
        assert_eq!(
            error,
            SegmentationError::IndexOutOfBounds {
                group: 1,
                index: 2,
                cue_count: 2
            }
        );
        assert_eq!(error.check(), SegmentationCheck::Schema);
    }

    #[test]
    fn negative_intra_group_descent_reports_partition() {
        let cues = vec![cue(1, 0, 100, "a"), cue(2, 100, 200, "b")];
        let error = segment_cues(&cues, &[vec![1, 0]]).unwrap_err();
        assert_eq!(
            error,
            SegmentationError::GroupNotIncreasing {
                group: 0,
                position: 1,
                index: 0,
                prev_index: 1
            }
        );
        assert_eq!(error.check(), SegmentationCheck::Partition);
    }

    #[test]
    fn negative_duplicate_index_reports_partition() {
        let cues = vec![cue(1, 0, 100, "a"), cue(2, 100, 200, "b")];
        let error = segment_cues(&cues, &[vec![0], vec![0], vec![1]]).unwrap_err();
        assert_eq!(
            error,
            SegmentationError::DuplicateIndex { group: 1, index: 0 }
        );
        assert_eq!(error.check(), SegmentationCheck::Partition);
    }

    #[test]
    fn negative_group_out_of_order_reports_partition() {
        let cues = vec![cue(1, 0, 100, "a"), cue(2, 100, 200, "b")];
        let error = segment_cues(&cues, &[vec![1], vec![0]]).unwrap_err();
        assert_eq!(
            error,
            SegmentationError::GroupOutOfOrder {
                group: 1,
                first_index: 0,
                prev_last_index: 1
            }
        );
        assert_eq!(error.check(), SegmentationCheck::Partition);
    }

    #[test]
    fn negative_missing_index_reports_partition() {
        let cues = vec![cue(1, 0, 100, "a"), cue(2, 100, 200, "b")];
        let error = segment_cues(&cues, &[vec![1]]).unwrap_err();
        assert_eq!(error, SegmentationError::MissingIndex { index: 0 });
        assert_eq!(error.check(), SegmentationCheck::Partition);
    }

    #[test]
    fn word_divergence_helper_locates_first_mismatch() {
        // 公开路径下重拼按构造逐词一致；helper 直测词级 diff 判定本身
        let same = first_word_divergence(["a", "b"].into_iter(), ["a", "b"].into_iter());
        assert_eq!(same, None);
        let diff = first_word_divergence(["a", "b"].into_iter(), ["a", "c"].into_iter());
        assert_eq!(diff, Some((1, "b".to_string(), "c".to_string())));
        let missing = first_word_divergence(["a", "b"].into_iter(), ["a"].into_iter());
        assert_eq!(missing, Some((1, "b".to_string(), String::new())));
        let extra = first_word_divergence(["a"].into_iter(), ["a", "c"].into_iter());
        assert_eq!(extra, Some((1, String::new(), "c".to_string())));
    }

    #[test]
    fn sentence_serde_roundtrip_and_legacy_defaults() {
        let sentence = Sentence {
            id: 3,
            first_cue_index: 2,
            last_cue_index: 5,
            start_ms: 100,
            end_ms: 900,
            raw_text: "你好 world".to_string(),
            words: vec![word_span(100, 400, "你好")],
            fidelity: SplitFidelity::Degraded,
        };
        let json = serde_json::to_string(&sentence).expect("serialize");
        assert_eq!(
            serde_json::from_str::<Sentence>(&json).expect("deserialize"),
            sentence
        );
        // words/fidelity 为新增挂点：旧 JSON（无该字段）按默认解析
        let legacy = r#"{"id":0,"first_cue_index":0,"last_cue_index":0,"start_ms":0,"end_ms":9,"raw_text":"hi"}"#;
        let parsed: Sentence = serde_json::from_str(legacy).expect("legacy sentence");
        assert!(parsed.words.is_empty());
        assert_eq!(parsed.fidelity, SplitFidelity::Evidenced);
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    fn cues(count: usize) -> Vec<SubtitleCue> {
        (0..count)
            .map(|i| SubtitleCue {
                id: i as u64,
                start_ms: i as u64 * 1000,
                end_ms: i as u64 * 1000 + 900,
                end_estimated: false,
                text: format!("Fixture {i}."),
                words: vec![],
            })
            .collect()
    }
    #[test]
    fn range_shaped_arrays_are_rejected_with_the_first_exact_gap_location() {
        let groups = vec![vec![0, 18], vec![19, 32], vec![33, 41], vec![42, 50]];
        let error = segment_cues(&cues(51), &groups).unwrap_err();
        assert_eq!(error, SegmentationError::MissingIndex { index: 1 });
        let message = error.diagnostic(&groups, 51);
        assert!(message.contains("groups[0][1]"));
        assert!(message.contains("预期索引 1"));
        assert!(message.contains("实际为 18"));
        assert!(message.contains("1..17"));
        assert!(!message.contains("line"));
        assert!(!message.contains("Fixture"));
    }
    #[test]
    fn duplicate_out_of_bounds_and_order_failures_have_numeric_field_locations() {
        for (groups, expected) in [
            (vec![vec![0], vec![0, 1]], "groups[1][0]：索引 0 重复"),
            (vec![vec![0, 2]], "groups[0][1]：索引越界"),
            (
                vec![vec![1, 0]],
                "groups[0][1]：索引应严格大于前值 1，实际为 0",
            ),
            (
                vec![vec![1], vec![0]],
                "groups[1][0]：索引应大于前一组末值 1，实际为 0",
            ),
        ] {
            let error = segment_cues(&cues(2), &groups).unwrap_err();
            assert!(error.diagnostic(&groups, 2).contains(expected));
        }
    }
    #[test]
    fn empty_group_and_missing_tail_do_not_invent_a_syntax_line_or_existing_element() {
        let groups = vec![vec![], vec![0]];
        assert!(segment_cues(&cues(1), &groups)
            .unwrap_err()
            .diagnostic(&groups, 1)
            .contains("groups[0]"));
        let groups = vec![vec![0, 1]];
        let message = segment_cues(&cues(4), &groups)
            .unwrap_err()
            .diagnostic(&groups, 4);
        assert!(message.contains("groups：数组已结束"));
        assert!(message.contains("2..3"));
        assert!(!message.contains("groups[0][2]"));
    }
}
