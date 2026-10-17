//! 过长句二次切分（工序 2）：仍无损，仅拆边界（04-业务逻辑 §4 工序 2、
//! 05-工作流程 工序2、07-验收 1.1-3「过长句 100% 触发」）。
//!
//! 阈值（用户拍板值）：句时长 >25s、CJK >24 字、拉丁 >180 字符——字符计数
//! ＝Unicode 标量值口径（06 §3.5 Span 同口径）；`>` 严格比较，恰好等于
//! 阈值不触发。
//!
//! 新时间只来自对齐证据：碎片（cue）时间戳与词级时间戳是仅有的两级证据。
//! 超限句只在碎片边界贪心重组（每块满足全部三项阈值）；单碎片自身超限且
//! 词戳可用→词边界再切（词戳即证据，且词文本须与碎片文本逐词一致——证据
//! 完整性）；无证据可切→保留粗块并标 [`SplitFidelity::Degraded`]
//! （对齐降级语义，不做均分冒充精确）。
//!
//! 无损不变量（文本不改写）：全部输出句 `raw_text` 的词序列＝输入句
//! `raw_text` 的词序列，且每块 `raw_text` 是原 cue 文本的连续切片——
//! 词块文本按词边界从 `cue.text` 原串切取（保留词间标点与无空格脚本
//! 原貌），不以词戳文本重拼（重拼会向无空格脚本逐词注入空格、吞失
//! 词间标点）；跨碎片拼接的连接符按脚本区分（见
//! `crate::segmentation::join_cue_texts`）。输出句时间轴单调不重叠
//! （继承 [`crate::validate::validate_subtitle`] 对碎片/词戳的前置保证）。

use std::fmt;

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

use crate::segmentation::{build_sentence, first_word_divergence, is_cjk, Sentence, SplitFidelity};
use crate::subtitle::SubtitleCue;

/// 句时长阈值（毫秒）：超过即触发二次切分（>25s）。
pub const MAX_SENTENCE_DURATION_MS: u64 = 25_000;
/// CJK 字数阈值（Unicode 标量值）：超过即触发（>24 字）。
pub const MAX_CJK_SCALARS: usize = 24;
/// 拉丁字符数阈值（Unicode 标量值）：超过即触发（>180 字符）。
pub const MAX_LATIN_SCALARS: usize = 180;

/// 拉丁计数域：拉丁字母——基本拉丁/拉丁-1 补充字母/扩展-A/扩展-B（含
/// 越南语 `ơ`/`ư`）/扩展-C/扩展-D/扩展附加（覆盖法/西/葡/越变音字母）。
/// 其他文字（西里尔/希腊/阿拉伯/天城体等）不计数，仅由时长阈值兜底——
/// 规格只定义了 CJK 与拉丁两档字符阈值。
///
/// 边界（文档化）：组合变音符号（U+0300–036F）**不**计数——组合形式
/// （NFD `e`+U+0301）与预组合形式（NFC `é`）的桶计数由此保持一致，
/// 阈值判定不随归一化形态抖动；更小的扩展区（E/F 等）同样不计数。
/// 字符区间下标（[`crate::edit_script::Span`]）按标量值计、天然区分
/// 两种形态。
const fn is_latin(c: char) -> bool {
    c.is_ascii_alphabetic()
        || matches!(
            c,
            '\u{00C0}'..='\u{00D6}'     // 拉丁-1 补充字母（÷ 除外）
            | '\u{00D8}'..='\u{00F6}'   // 拉丁-1 补充字母（× 除外）
            | '\u{00F8}'..='\u{00FF}'
            | '\u{0100}'..='\u{017F}'   // 拉丁扩展-A
            | '\u{0180}'..='\u{024F}'   // 拉丁扩展-B（越南语 ơ/ư）
            | '\u{2C60}'..='\u{2C7F}'   // 拉丁扩展-C
            | '\u{A720}'..='\u{A7FF}'   // 拉丁扩展-D
            | '\u{1E00}'..='\u{1EFF}'   // 拉丁扩展附加
        )
}

/// 文本的 (CJK, 拉丁) Unicode 标量值计数（数字/标点/空白不计数）。
/// 谚文（韩）按空格分词脚本不计入 CJK——仅由时长阈值兜底，避免 24 字
/// 阈值把正常韩语句全体打碎。
fn char_counts(text: &str) -> (usize, usize) {
    let mut cjk = 0;
    let mut latin = 0;
    for c in text.chars() {
        if is_cjk(c) {
            cjk += 1;
        } else if is_latin(c) {
            latin += 1;
        }
    }
    (cjk, latin)
}

/// 是否超过任一阈值（`>` 严格比较：恰好等于阈值不触发）。
fn exceeds(duration_ms: u64, cjk: usize, latin: usize) -> bool {
    duration_ms > MAX_SENTENCE_DURATION_MS || cjk > MAX_CJK_SCALARS || latin > MAX_LATIN_SCALARS
}

/// 二次切分前置校验失败：`sentences` 非切句产物（句碎片区间与 `cues`
/// 不对应）。pub 面不 panic——与 [`crate::segmentation::segment_cues`]
/// 的 `Result` 对称（本 crate 经 FFI 被各端复用，panic 跨 FFI 即中止）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResegmentError {
    /// 句碎片区间倒挂：first_cue_index > last_cue_index
    InvertedCueRange {
        /// 违规句在输入序列中的下标
        sentence: usize,
        /// 句首碎片下标
        first_cue_index: u32,
        /// 句末碎片下标
        last_cue_index: u32,
    },
    /// 句末碎片下标越出 `[0, cue_count)` 域
    CueIndexOutOfBounds {
        /// 违规句在输入序列中的下标
        sentence: usize,
        /// 越界下标
        index: u32,
        /// 碎片总数
        cue_count: usize,
    },
}

impl fmt::Display for ResegmentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvertedCueRange {
                sentence,
                first_cue_index,
                last_cue_index,
            } => write!(
                f,
                "前置校验失败：句 {sentence} 碎片区间倒挂（first={first_cue_index} > last={last_cue_index}）"
            ),
            Self::CueIndexOutOfBounds {
                sentence,
                index,
                cue_count,
            } => write!(
                f,
                "前置校验失败：句 {sentence} 末碎片下标 {index} 越出碎片域 [0, {cue_count})"
            ),
        }
    }
}

impl std::error::Error for ResegmentError {}

/// 二次切分：对切句产物逐句检查阈值，超限句仅在证据边界拆分。
///
/// - 不超限句原样保留（无损：不合并、不改写、时间轴不动）；
/// - 超限句在碎片边界贪心重组，每块满足全部三项阈值（碎片时间戳＝对齐证据）；
/// - 单碎片超限且词戳证据完整→词边界再切（块时间＝词戳区间，块文本＝
///   按词边界从 cue 文本切取的原串切片）；
/// - 无证据可切（词戳缺失/与碎片文本不一致/单词即超限）→保留粗块，
///   标 [`SplitFidelity::Degraded`]（粗块不携带词戳）。
///
/// 输出句 `id` 按结果顺序统一重编号（拆分会增加句数）；持久身份用
/// [`Sentence::stable_id`]，不受重编号影响。
///
/// 前置条件：`sentences` 为 [`crate::segmentation::segment_cues`] 产物
/// （`first_cue_index..=last_cue_index` 合法且按序覆盖 `cues`）。违反返回
/// [`ResegmentError`]（pub 面不 panic，与 `segment_cues` 的 Result 对称）。
pub fn resegment(
    cues: &[SubtitleCue],
    sentences: &[Sentence],
) -> Result<Vec<Sentence>, ResegmentError> {
    for (sentence, input) in sentences.iter().enumerate() {
        if input.first_cue_index > input.last_cue_index {
            return Err(ResegmentError::InvertedCueRange {
                sentence,
                first_cue_index: input.first_cue_index,
                last_cue_index: input.last_cue_index,
            });
        }
        if input.last_cue_index as usize >= cues.len() {
            return Err(ResegmentError::CueIndexOutOfBounds {
                sentence,
                index: input.last_cue_index,
                cue_count: cues.len(),
            });
        }
    }
    let mut out = Vec::new();
    for sentence in sentences {
        if !sentence_exceeds(sentence) {
            out.push(sentence.clone());
        } else {
            let first = sentence.first_cue_index as usize;
            let last = sentence.last_cue_index as usize;
            split_at_cue_boundaries(&cues[first..=last], sentence.first_cue_index, &mut out);
        }
    }
    for (id, sentence) in out.iter_mut().enumerate() {
        sentence.id = id as u64;
    }
    Ok(out)
}

/// 句是否超过任一阈值（时长按 `end - start` 饱和减，防脏数据下溢）。
fn sentence_exceeds(sentence: &Sentence) -> bool {
    let (cjk, latin) = char_counts(&sentence.raw_text);
    exceeds(
        sentence.end_ms.saturating_sub(sentence.start_ms),
        cjk,
        latin,
    )
}

/// 碎片边界贪心分块：首碎片无条件入块（进度保证——单碎片超限在
/// [`emit_chunk`] 走词边界/降级），此后逐片吸纳直至将越任一阈值即封块。
fn split_at_cue_boundaries(span: &[SubtitleCue], base_index: u32, out: &mut Vec<Sentence>) {
    let mut i = 0usize;
    while i < span.len() {
        let mut j = i + 1;
        let (mut start, mut end, mut cjk, mut latin) = {
            let cue = &span[i];
            let (cjk, latin) = char_counts(&cue.text);
            (cue.start_ms, cue.end_ms, cjk, latin)
        };
        while j < span.len() {
            let cue = &span[j];
            let (cue_cjk, cue_latin) = char_counts(&cue.text);
            let duration = cue.end_ms.max(end).saturating_sub(start.min(cue.start_ms));
            if exceeds(duration, cjk + cue_cjk, latin + cue_latin) {
                break;
            }
            start = start.min(cue.start_ms);
            end = end.max(cue.end_ms);
            cjk += cue_cjk;
            latin += cue_latin;
            j += 1;
        }
        emit_chunk(&span[i..j], base_index + i as u32, out);
        i = j;
    }
}

/// 分块成句：单碎片且自身超限→词边界再切（无证据则降级粗块）；
/// 多碎片块由贪心保证不超限，直接以碎片时间戳成句。
fn emit_chunk(chunk: &[SubtitleCue], first_index: u32, out: &mut Vec<Sentence>) {
    if let [cue] = chunk {
        let (cjk, latin) = char_counts(&cue.text);
        if exceeds(cue.end_ms.saturating_sub(cue.start_ms), cjk, latin) {
            split_at_word_boundaries(cue, first_index, out);
            return;
        }
    }
    let last_index = first_index + chunk.len() as u32 - 1;
    out.push(build_sentence(chunk.iter(), first_index, last_index));
}

/// 词边界再切（词戳即证据）。证据完整性：每个词戳文本含至少一个词且
/// 词戳文本与碎片文本逐词一致（0 增删改）——零词词戳（如纯标点戳）无法
/// 在碎片文本中定位，不构成证据；任一不满足→视为无证据→粗块降级
/// （粗块不携带词戳）。词为最小证据粒度：单词成块仍超限→该块降级
/// （不做均分冒充精确）。
///
/// 块文本按词边界从 `cue.text` 切取原串切片（不重拼）：首块含前导非词
/// 前缀（如引号），各块吞并末词后紧邻的标点/符号（非空白、非字母数字，
/// 至空白或文本末尾止）；切点处隔空格的悬空标点丢弃（词级无损不受影响）。
fn split_at_word_boundaries(cue: &SubtitleCue, cue_index: u32, out: &mut Vec<Sentence>) {
    if cue.words.is_empty() || !word_evidence_usable(cue) {
        let mut coarse = build_sentence([cue], cue_index, cue_index);
        coarse.fidelity = SplitFidelity::Degraded;
        coarse.words.clear();
        out.push(coarse);
        return;
    }
    // cue.text 词段及其字节区间（与 unicode_words() 同一定义：UAX#29 词
    // 边界段中含字母/数字者；等价性由单元测试锁定）
    let segments: Vec<(usize, &str)> = cue
        .text
        .split_word_bound_indices()
        .filter(|(_, segment)| segment.chars().any(char::is_alphanumeric))
        .collect();
    // 词戳 → 其覆盖的首个词段下标（证据一致 ⇒ 词段被恰好完整覆盖）
    let mut span_word_start: Vec<usize> = Vec::with_capacity(cue.words.len());
    let mut cursor = 0usize;
    for word in &cue.words {
        span_word_start.push(cursor);
        cursor += word.text.unicode_words().count();
    }
    debug_assert_eq!(cursor, segments.len(), "证据一致 ⇒ 覆盖恰好完整");

    // 与碎片级同型的贪心（首词无条件入块）
    let words = &cue.words;
    let mut i = 0usize;
    while i < words.len() {
        let mut j = i + 1;
        let (mut start, mut end, mut cjk, mut latin) = {
            let word = &words[i];
            let (cjk, latin) = char_counts(&word.text);
            (word.start_ms, word.end_ms, cjk, latin)
        };
        while j < words.len() {
            let word = &words[j];
            let (word_cjk, word_latin) = char_counts(&word.text);
            let duration = word
                .end_ms
                .max(end)
                .saturating_sub(start.min(word.start_ms));
            if exceeds(duration, cjk + word_cjk, latin + word_latin) {
                break;
            }
            start = start.min(word.start_ms);
            end = end.max(word.end_ms);
            cjk += word_cjk;
            latin += word_latin;
            j += 1;
        }
        out.push(word_chunk_sentence(
            cue,
            &segments,
            &span_word_start,
            i,
            j - 1,
            cue_index,
        ));
        i = j;
    }
}

/// 证据完整性：每个词戳文本含至少一个词（零词词戳无法在碎片文本中
/// 定位），且词戳文本逐词覆盖碎片文本（词级 0 增删改）。
fn word_evidence_usable(cue: &SubtitleCue) -> bool {
    cue.words
        .iter()
        .all(|word| word.text.unicode_words().next().is_some())
        && first_word_divergence(
            cue.text.unicode_words(),
            cue.words.iter().flat_map(|word| word.text.unicode_words()),
        )
        .is_none()
}

/// 词块成句：时间＝词戳区间（词戳即证据）；文本＝按词边界从 cue 文本
/// 切取的原串切片（`first_span..=last_span` 词戳覆盖的词段范围；切取
/// 规则见 [`split_at_word_boundaries`]），词戳随块携带且与文本逐词一致。
fn word_chunk_sentence(
    cue: &SubtitleCue,
    segments: &[(usize, &str)],
    span_word_start: &[usize],
    first_span: usize,
    last_span: usize,
    cue_index: u32,
) -> Sentence {
    let group = &cue.words[first_span..=last_span];
    let first_word = span_word_start[first_span];
    let last_word =
        span_word_start[last_span] + cue.words[last_span].text.unicode_words().count() - 1;
    let start = if first_span == 0 {
        0
    } else {
        segments[first_word].0
    };
    let word_end = segments[last_word].0 + segments[last_word].1.len();
    let end = word_end
        + cue.text[word_end..]
            .chars()
            .take_while(|&c| !c.is_whitespace() && !c.is_alphanumeric())
            .map(char::len_utf8)
            .sum::<usize>();
    let raw_text = cue.text[start..end].to_string();
    let (cjk, latin) = char_counts(&raw_text);
    let duration = group[group.len() - 1]
        .end_ms
        .saturating_sub(group[0].start_ms);
    Sentence {
        id: 0, // resegment 统一重编号
        first_cue_index: cue_index,
        last_cue_index: cue_index,
        start_ms: group[0].start_ms,
        end_ms: group[group.len() - 1].end_ms,
        fidelity: if exceeds(duration, cjk, latin) {
            SplitFidelity::Degraded
        } else {
            SplitFidelity::Evidenced
        },
        raw_text,
        words: group.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::segmentation::segment_cues;
    use crate::timing::WordSpan;

    fn cue(id: u64, start_ms: u64, end_ms: u64, text: &str) -> SubtitleCue {
        SubtitleCue {
            id,
            start_ms,
            end_ms,
            text: text.to_string(),
            words: Vec::new(),
        }
    }

    fn cue_with_words(
        id: u64,
        start_ms: u64,
        end_ms: u64,
        text: &str,
        words: &[(u64, u64, &str)],
    ) -> SubtitleCue {
        SubtitleCue {
            id,
            start_ms,
            end_ms,
            text: text.to_string(),
            words: words
                .iter()
                .map(|(start, end, text)| WordSpan {
                    start_ms: *start,
                    end_ms: *end,
                    text: text.to_string(),
                    confidence: 0.9,
                })
                .collect(),
        }
    }

    /// 经工序 1 公开路径构建整句（前置条件即 stage-1 产物）。
    fn stage1(cues: &[SubtitleCue], grouping: &[Vec<usize>]) -> Vec<Sentence> {
        segment_cues(cues, grouping).expect("切句成功")
    }

    /// 词级无损断言用：句序列的词序列。
    fn word_seq(sentences: &[Sentence]) -> Vec<String> {
        sentences
            .iter()
            .flat_map(|sentence| sentence.raw_text.unicode_words().map(str::to_string))
            .collect()
    }

    /// 测试内沿用 `resegment(...)` 调用形态：pub 面已改 `Result`，前置
    /// 校验失败＝测试失败（错误路径用 `super::resegment` 直测）。
    fn resegment(cues: &[SubtitleCue], sentences: &[Sentence]) -> Vec<Sentence> {
        super::resegment(cues, sentences).expect("二次切分前置校验通过")
    }

    #[test]
    fn empty_input_yields_empty_output() {
        assert!(resegment(&[], &[]).is_empty());
    }

    #[test]
    fn sentence_under_threshold_passes_through_unchanged() {
        let cues = vec![cue(1, 0, 2000, "hello world"), cue(2, 2000, 4000, "again")];
        let input = stage1(&cues, &[vec![0, 1]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].raw_text, "hello world again");
        assert_eq!((out[0].start_ms, out[0].end_ms), (0, 4000));
        assert_eq!((out[0].first_cue_index, out[0].last_cue_index), (0, 1));
        assert_eq!(out[0].id, 0);
        assert_eq!(out[0].fidelity, SplitFidelity::Evidenced);
    }

    #[test]
    fn exactly_at_threshold_is_not_split() {
        // 时长恰 25000ms、CJK 恰 24 字、拉丁恰 180 字符：`>` 严格比较均不触发；
        // 若误触发会走无词戳降级路径——fidelity 断言可分辨
        let duration = vec![cue(1, 0, MAX_SENTENCE_DURATION_MS, "ok")];
        let cjk = vec![cue(2, 0, 1000, &"字".repeat(MAX_CJK_SCALARS))];
        let latin = vec![cue(3, 0, 1000, &"a".repeat(MAX_LATIN_SCALARS))];
        for (cues, label) in [
            (duration, "时长恰 25s"),
            (cjk, "CJK 恰 24 字"),
            (latin, "拉丁恰 180 字符"),
        ] {
            let input = stage1(&cues, &[vec![0]]);
            let out = resegment(&cues, &input);
            assert_eq!(out.len(), 1, "{label} 不应触发二次切分");
            assert_eq!(out[0].fidelity, SplitFidelity::Evidenced, "{label}");
        }
    }

    #[test]
    fn oversize_duration_splits_at_cue_boundaries() {
        let cues = vec![
            cue(1, 0, 13_000, "part one"),
            cue(2, 13_000, 26_100, "part two"),
        ];
        let input = stage1(&cues, &[vec![0, 1]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].raw_text, "part one");
        assert_eq!((out[0].start_ms, out[0].end_ms), (0, 13_000));
        assert_eq!((out[0].first_cue_index, out[0].last_cue_index), (0, 0));
        assert_eq!(out[1].raw_text, "part two");
        assert_eq!((out[1].start_ms, out[1].end_ms), (13_000, 26_100));
        assert_eq!((out[1].first_cue_index, out[1].last_cue_index), (1, 1));
        assert!(out.iter().all(|s| s.fidelity == SplitFidelity::Evidenced));
        assert_eq!(out.iter().map(|s| s.id).collect::<Vec<_>>(), vec![0, 1]);
        // 词级无损：输出词序列＝输入词序列
        assert_eq!(word_seq(&out), word_seq(&input));
    }

    #[test]
    fn oversize_cjk_splits_at_cue_boundaries() {
        // 13＋12＝25 字 > 24；单碎片各 ≤24 → 恰在碎片边界拆
        let cues = vec![
            cue(1, 0, 1000, &"字".repeat(13)),
            cue(2, 1000, 2000, &"字".repeat(12)),
        ];
        let input = stage1(&cues, &[vec![0, 1]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|s| s.fidelity == SplitFidelity::Evidenced));
        assert_eq!(word_seq(&out), word_seq(&input));
    }

    #[test]
    fn oversize_latin_splits_at_cue_boundaries() {
        // 91＋90＝181 > 180；单碎片各 ≤180
        let cues = vec![
            cue(1, 0, 1000, &"a".repeat(91)),
            cue(2, 1000, 2000, &"b".repeat(90)),
        ];
        let input = stage1(&cues, &[vec![0, 1]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|s| s.fidelity == SplitFidelity::Evidenced));
        assert_eq!(word_seq(&out), word_seq(&input));
    }

    #[test]
    fn mixed_script_counts_each_bucket_independently() {
        // CJK 与拉丁各自计数、独立触发：每碎片单独达标，仅 CJK 合计超限
        let cues = vec![
            cue(1, 0, 1000, &format!("{} mixed", "字".repeat(20))),
            cue(2, 1000, 2000, &format!("{} script", "字".repeat(10))),
        ];
        let input = stage1(&cues, &[vec![0, 1]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 2); // CJK 合计 30 > 24
        assert_eq!(word_seq(&out), word_seq(&input));
    }

    #[test]
    fn single_oversize_cue_with_word_stamps_splits_at_word_boundaries() {
        let cues = vec![cue_with_words(
            1,
            0,
            30_000,
            "alpha beta gamma",
            &[
                (0, 10_000, "alpha"),
                (10_000, 20_000, "beta"),
                (20_000, 30_000, "gamma"),
            ],
        )];
        let input = stage1(&cues, &[vec![0]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 2);
        // 词级贪心：[alpha beta]（0–20s）｜[gamma]（20–30s），均 ≤25s
        assert_eq!(out[0].raw_text, "alpha beta");
        assert_eq!((out[0].start_ms, out[0].end_ms), (0, 20_000));
        assert_eq!(out[0].words.len(), 2);
        assert_eq!(out[1].raw_text, "gamma");
        assert_eq!((out[1].start_ms, out[1].end_ms), (20_000, 30_000));
        assert_eq!((out[0].first_cue_index, out[0].last_cue_index), (0, 0));
        assert!(out.iter().all(|s| s.fidelity == SplitFidelity::Evidenced));
        assert_eq!(word_seq(&out), word_seq(&input));
    }

    #[test]
    fn single_oversize_cue_without_word_stamps_degrades_to_coarse_block() {
        // 无词戳（无证据）→保留粗块并标记；不均分冒充精确
        let cues = vec![cue(1, 0, 30_000, &"字".repeat(30))]; // 时长与字数双超限
        let input = stage1(&cues, &[vec![0]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 1, "无证据不得均分冒充精确");
        assert_eq!(out[0].fidelity, SplitFidelity::Degraded);
        assert_eq!(out[0].raw_text, cues[0].text);
        assert_eq!((out[0].start_ms, out[0].end_ms), (0, 30_000));
        assert_eq!(word_seq(&out), word_seq(&input));
    }

    #[test]
    fn word_stamps_mismatching_cue_text_degrade_to_coarse_block() {
        // 证据完整性：词戳文本与碎片文本逐词不一致 → 视为无证据
        // （时长不超限，隔离「字数超限」单一触发因素）
        let cues = vec![cue_with_words(
            1,
            0,
            1000,
            &"字".repeat(30),
            &[(0, 500, "完全不同的词"), (500, 1000, "文本")],
        )];
        let input = stage1(&cues, &[vec![0]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].fidelity, SplitFidelity::Degraded);
        assert_eq!(out[0].raw_text, cues[0].text);
    }

    #[test]
    fn single_word_oversize_degrades_that_chunk() {
        // 词为最小证据粒度：单词成块仍超限 → 该块降级，其余块正常
        let long_word = "字".repeat(25); // 单词 25 字 > 24
        let cues = vec![cue_with_words(
            1,
            0,
            10_000,
            &format!("{long_word} 尾"),
            &[(0, 5_000, &long_word), (5_000, 10_000, "尾")],
        )];
        let input = stage1(&cues, &[vec![0]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].fidelity, SplitFidelity::Degraded); // 单词块超限
        assert_eq!(out[0].words.len(), 1);
        assert_eq!(out[1].fidelity, SplitFidelity::Evidenced);
        assert_eq!(word_seq(&out), word_seq(&input));
    }

    #[test]
    fn output_ids_are_renumbered_sequentially() {
        let cues = vec![
            cue(1, 0, 1000, "short"),  // 不触发
            cue(2, 1000, 14_000, "a"), // 与下条合计 27s → 拆
            cue(3, 14_000, 28_000, "b"),
        ];
        let input = stage1(&cues, &[vec![0], vec![1, 2]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 3);
        assert_eq!(out.iter().map(|s| s.id).collect::<Vec<_>>(), vec![0, 1, 2]);
    }

    #[test]
    fn output_timeline_is_monotonic_and_non_overlapping() {
        // 混合证据路径：碎片 1 词级再切（30s 超限）＋碎片 2 整块，时间轴仍单调
        let cues = vec![
            cue_with_words(
                1,
                0,
                30_000,
                "alpha beta gamma",
                &[
                    (0, 10_000, "alpha"),
                    (10_000, 20_000, "beta"),
                    (20_000, 30_000, "gamma"),
                ],
            ),
            cue(2, 30_000, 43_000, "tail"),
        ];
        let input = stage1(&cues, &[vec![0, 1]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 3);
        for pair in out.windows(2) {
            assert!(
                pair[1].start_ms >= pair[0].end_ms,
                "句时间轴必须单调不重叠：{:?}",
                out.iter()
                    .map(|s| (s.start_ms, s.end_ms))
                    .collect::<Vec<_>>()
            );
        }
        assert_eq!(word_seq(&out), word_seq(&input));
    }

    #[test]
    fn char_counts_classify_cjk_kana_and_latin() {
        assert_eq!(char_counts("你好"), (2, 0));
        assert_eq!(char_counts("ひらがな"), (4, 0)); // 仮名计入 CJK
        assert_eq!(char_counts("café"), (0, 4)); // 变音拉丁字母计入
        assert_eq!(char_counts("한글"), (0, 0)); // 谚文不计数（时长兜底）
        assert_eq!(char_counts("Привет"), (0, 0)); // 西里尔不计数（时长兜底）
        assert_eq!(char_counts("a 你1!"), (1, 1)); // 数字/标点/空白不计数
                                                   // 越南语：扩展-B（ơ/ư）与扩展附加（ả）计入拉丁桶
        assert_eq!(char_counts("cảm ơn"), (0, 5));
        assert_eq!(char_counts("tư vấn"), (0, 5));
        // NFC/NFD 桶计数一致（组合变音不计数，阈值不随归一化形态抖动）
        assert_eq!(char_counts("é"), char_counts("e\u{0301}"));
        assert_eq!(char_counts("e\u{0301}"), (0, 1));
    }

    #[test]
    fn word_segments_filter_matches_unicode_words() {
        // 切片实现的等价性前提：UAX#29 词边界段中含字母/数字者 ≡ unicode_words()
        for text in [
            "hello, world",
            "今天天气很好。",
            "「你好，世界。」",
            "café au lait 123!",
            "e\u{0301}le\u{0300}ve",
            "abc def",
        ] {
            let segments: Vec<&str> = text
                .split_word_bound_indices()
                .filter(|(_, segment)| segment.chars().any(char::is_alphanumeric))
                .map(|(_, segment)| segment)
                .collect();
            assert_eq!(
                segments,
                text.unicode_words().collect::<Vec<_>>(),
                "词段过滤与 unicode_words 定义漂移：{text:?}"
            );
        }
    }

    #[test]
    fn cjk_word_resplit_slices_original_text_without_space_injection() {
        // BLOCKER-1 复现例：32 字 CJK 单碎片＋逐字词戳。旧版以词戳文本
        // 重拼（join(" ")）会产出 "今 天 天 气 …"；现按词边界切原串。
        let text: String = "今天天气很好一二三四五六七八九十".repeat(2); // 32 字
        let words: Vec<WordSpan> = text
            .chars()
            .enumerate()
            .map(|(i, c)| WordSpan {
                start_ms: i as u64 * 100,
                end_ms: i as u64 * 100 + 100,
                text: c.to_string(),
                confidence: 0.9,
            })
            .collect();
        let cues = vec![SubtitleCue {
            id: 1,
            start_ms: 0,
            end_ms: 3200,
            text: text.clone(),
            words,
        }];
        let input = stage1(&cues, &[vec![0]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 2); // 24＋8：CJK 桶贪心
        assert_eq!(out[0].raw_text, text.chars().take(24).collect::<String>());
        assert_eq!(out[1].raw_text, text.chars().skip(24).collect::<String>());
        assert!(!out[0].raw_text.contains(' '), "无空格脚本不得注入空格");
        assert!(out.iter().all(|s| s.fidelity == SplitFidelity::Evidenced));
        assert_eq!(out[0].words.len(), 24);
        assert_eq!(out[1].words.len(), 8);
        assert_eq!(word_seq(&out), word_seq(&input));
    }

    #[test]
    fn latin_word_resplit_keeps_punctuation_from_original_text() {
        // BLOCKER-1 拉丁面：旧版重拼吞失 "hello, world" 的逗号；现按原串
        // 切片，逗号随首块保留
        let cues = vec![cue_with_words(
            1,
            0,
            30_000,
            "hello, world",
            &[(0, 10_000, "hello"), (10_000, 30_000, "world")],
        )];
        let input = stage1(&cues, &[vec![0]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 2); // 时长贪心：[hello]｜[world]（0–30s 越限）
        assert_eq!(out[0].raw_text, "hello,");
        assert_eq!(out[1].raw_text, "world");
        assert!(out.iter().all(|s| s.fidelity == SplitFidelity::Evidenced));
        assert_eq!(word_seq(&out), word_seq(&input));
    }

    #[test]
    fn word_resplit_keeps_leading_quote_and_trailing_punctuation() {
        // 首块吞前导前缀（「），各块吞末词后紧邻标点（，」。）——均按原串切取
        let cues = vec![cue_with_words(
            1,
            0,
            30_000,
            "「你好，世界。」",
            &[(0, 15_000, "你好"), (15_000, 30_000, "世界")],
        )];
        let input = stage1(&cues, &[vec![0]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].raw_text, "「你好，");
        assert_eq!(out[1].raw_text, "世界。」");
        assert_eq!(word_seq(&out), word_seq(&input));
    }

    #[test]
    fn degraded_coarse_block_carries_no_word_stamps() {
        // 证据不成立的词戳与 raw_text 逐词不一致：随降级粗块外流会被静音/
        // 判分误消费（DS 建议-4）——降级块清空 words
        let cues = vec![cue_with_words(
            1,
            0,
            1000,
            &"字".repeat(30),
            &[(0, 500, "完全不同的词"), (500, 1000, "文本")],
        )];
        let input = stage1(&cues, &[vec![0]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].fidelity, SplitFidelity::Degraded);
        assert_eq!(out[0].raw_text, cues[0].text);
        assert!(out[0].words.is_empty(), "降级粗块不得携带不一致词戳");
    }

    #[test]
    fn foreign_sentence_indices_return_typed_errors() {
        // pub 面不 panic：区间倒挂/越界返回类型化错误（与 segment_cues 对称）
        let cues = vec![cue(1, 0, 1000, "a"), cue(2, 1000, 2000, "b")];
        let inverted = Sentence {
            id: 0,
            first_cue_index: 3,
            last_cue_index: 1,
            start_ms: 0,
            end_ms: 1000,
            raw_text: "a".to_string(),
            words: Vec::new(),
            fidelity: SplitFidelity::Evidenced,
        };
        assert_eq!(
            super::resegment(&cues, &[inverted]),
            Err(ResegmentError::InvertedCueRange {
                sentence: 0,
                first_cue_index: 3,
                last_cue_index: 1
            })
        );
        let out_of_bounds = Sentence {
            id: 0,
            first_cue_index: 0,
            last_cue_index: 5,
            start_ms: 0,
            end_ms: 1000,
            raw_text: "a".to_string(),
            words: Vec::new(),
            fidelity: SplitFidelity::Evidenced,
        };
        assert_eq!(
            super::resegment(&cues, &[out_of_bounds]),
            Err(ResegmentError::CueIndexOutOfBounds {
                sentence: 0,
                index: 5,
                cue_count: 2
            })
        );
    }

    #[test]
    fn stable_id_survives_renumbering() {
        // 句 2（cue 2）在句 1 拆分重编号后 id 1→2，cue 区间不变 ⇒ 稳定身份不变
        let cues = vec![
            cue(1, 0, 14_000, "a"),
            cue(2, 14_000, 28_000, "b"),
            cue(3, 28_000, 29_000, "tail"),
        ];
        let input = stage1(&cues, &[vec![0, 1], vec![2]]);
        let out = resegment(&cues, &input);
        assert_eq!(out.len(), 3);
        assert_eq!(out[2].id, 2);
        assert_eq!(input[1].id, 1);
        assert_eq!(
            out[2].stable_id("mat", 0),
            input[1].stable_id("mat", 0),
            "重编号不得漂移持久身份"
        );
    }
}
