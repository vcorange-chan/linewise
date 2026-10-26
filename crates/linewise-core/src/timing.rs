//! 词级时间戳模型。

use serde::{Deserialize, Serialize};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// Map retained word candidates to exact source bytes without inventing gaps.
/// A repeated word is usable only when earliest and latest monotonic mappings
/// agree. Returned indices always address the original supplied word array.
pub fn source_word_anchors(text: &str, words: &[WordSpan]) -> Vec<(usize, Range<usize>)> {
    let source = text.unicode_word_indices().collect::<Vec<_>>();
    let tokens = words
        .iter()
        .map(|word| word.text.unicode_words().collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let matches = |start: usize, word: &[&str]| {
        !word.is_empty()
            && source
                .get(start..start + word.len())
                .is_some_and(|slice| slice.iter().map(|(_, text)| *text).eq(word.iter().copied()))
    };
    let mut earliest = vec![None; words.len()];
    let mut cursor = 0;
    for (index, word) in tokens.iter().enumerate() {
        if let Some(start) = (cursor..source.len()).find(|start| matches(*start, word)) {
            earliest[index] = Some(start);
            cursor = start + word.len();
        }
    }
    let mut latest = vec![None; words.len()];
    cursor = source.len();
    for (index, word) in tokens.iter().enumerate().rev() {
        if let Some(start) = (0..cursor)
            .rev()
            .find(|start| *start + word.len() <= cursor && matches(*start, word))
        {
            latest[index] = Some(start);
            cursor = start;
        }
    }
    earliest
        .into_iter()
        .zip(latest)
        .enumerate()
        .filter_map(|(index, (first, last))| {
            let start = first.filter(|first| Some(*first) == last)?;
            let end = start + tokens[index].len() - 1;
            Some((index, source[start].0..source[end].0 + source[end].1.len()))
        })
        .collect()
}

/// 词级时间跨度：一个词在时间轴上的位置与识别置信度。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WordSpan {
    /// 起始时间（毫秒）
    pub start_ms: u64,
    /// 结束时间（毫秒）
    pub end_ms: u64,
    /// 词文本
    pub text: String,
    /// ASR 提供的识别置信度，已知值取 [0.0, 1.0]；None 表示服务未提供。
    /// 未知值序列化为 null，不以 0/1 或其他服务的分数代填。
    pub confidence: Option<f32>,
}

/// Retain complete word evidence only when every item is usable inside the
/// independently evidenced cue range. An adapter maps an unreadable field to
/// `None`; one unreliable item withdraws the whole list, never the cue text or
/// its audio range. No ordering, clipping, timestamp interpolation or partial
/// word-list repair is performed here.
pub fn word_evidence_within_cue(
    start_ms: u64,
    end_ms: u64,
    words: impl IntoIterator<Item = Option<WordSpan>>,
) -> Vec<WordSpan> {
    let mut retained = Vec::new();
    let mut previous = start_ms;
    for word in words {
        let Some(word) = word else {
            return Vec::new();
        };
        if word.start_ms < previous
            || word.start_ms >= word.end_ms
            || word.end_ms > end_ms
            || word.confidence.is_some_and(|confidence| {
                !confidence.is_finite() || !(0.0..=1.0).contains(&confidence)
            })
        {
            return Vec::new();
        }
        previous = word.end_ms;
        retained.push(word);
    }
    retained
}

/// New response recipe: retain independently usable candidates in their
/// original order. This is a partial list, not full source coverage. Consumers
/// must resolve exact source membership before using an index for cleanup.
pub fn reliable_word_evidence_within_cue(
    start_ms: u64,
    end_ms: u64,
    words: impl IntoIterator<Item = Option<WordSpan>>,
) -> Vec<WordSpan> {
    let mut previous = start_ms;
    words
        .into_iter()
        .flatten()
        .filter(|word| {
            if word.text.trim().is_empty()
                || word.start_ms < previous
                || word.start_ms >= word.end_ms
                || word.end_ms > end_ms
                || word
                    .confidence
                    .is_some_and(|p| !p.is_finite() || !(0.0..=1.0).contains(&p))
            {
                return false;
            }
            previous = word.end_ms;
            true
        })
        .collect()
}

/// 词下标区间：Delete/Substitute 的音频时间戳载体（EditOp v2 的 `ts`）。
///
/// 半开区间 `[from_word, to_word)`，指向**所属 `Sentence` 的合并 `words`
/// 序列**（工序 3 `rewrite_sentence(&Sentence)` 的输入粒度；跨 cue 句＝
/// 句内合并下标，非 cue 内下标——cue 定位经 `first_cue_index..last_cue_index`
/// 与 [`crate::segmentation::Sentence::words`] 的合并序换算）。
/// 下标基与 [`crate::edit_script::Span`] 同为**区间序数**口径：`src_span`
/// 按 `raw_text` 的 Unicode 标量值序数计，`ts` 按 `Sentence.words` 词序计，
/// 两轨可经词戳 `start_ms`/`end_ms` 对齐（静音预处理即按词级时间戳把
/// `ts` 展开为毫秒区间；Strip 免 ts 不静音）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WordSpanRange {
    /// 起始词下标（含）
    pub from_word: u32,
    /// 结束词下标（不含）；恒有 `from_word < to_word`
    pub to_word: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip<T: Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
        let json = serde_json::to_string(value).expect("serialize");
        serde_json::from_str(&json).expect("deserialize")
    }

    #[test]
    fn complete_word_evidence_is_preserved_without_repair() {
        let words = vec![
            WordSpan {
                start_ms: 100,
                end_ms: 300,
                text: " a".into(),
                confidence: Some(0.5),
            },
            WordSpan {
                start_ms: 400,
                end_ms: 700,
                text: " b".into(),
                confidence: None,
            },
        ];
        assert_eq!(
            word_evidence_within_cue(0, 1000, words.clone().into_iter().map(Some)),
            words
        );
    }

    #[test]
    fn unreliable_word_withdraws_entire_list_without_clipping_or_sorting() {
        let first = WordSpan {
            start_ms: 100,
            end_ms: 300,
            text: "a".into(),
            confidence: None,
        };
        let last = WordSpan {
            start_ms: 700,
            end_ms: 900,
            text: "c".into(),
            confidence: None,
        };
        let middle = WordSpan {
            start_ms: 400,
            end_ms: 600,
            text: "b".into(),
            confidence: None,
        };
        let mut bad = vec![None];
        for (start_ms, end_ms) in [(450, 450), (600, 400), (200, 500), (400, 1100)] {
            bad.push(Some(WordSpan {
                start_ms,
                end_ms,
                ..middle.clone()
            }));
        }
        for confidence in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
            bad.push(Some(WordSpan {
                confidence: Some(confidence),
                ..middle.clone()
            }));
        }
        for unreliable in bad {
            assert!(
                word_evidence_within_cue(
                    0,
                    1000,
                    [Some(first.clone()), unreliable, Some(last.clone())]
                )
                .is_empty()
            );
        }
        assert!(word_evidence_within_cue(200, 1000, [Some(first)]).is_empty());
    }

    #[test]
    fn word_span_serde_roundtrip() {
        let span = WordSpan {
            start_ms: 120,
            end_ms: 340,
            text: "hello".to_string(),
            confidence: Some(0.87),
        };
        assert_eq!(roundtrip(&span), span);
    }

    #[test]
    fn known_confidence_keeps_legacy_json_bytes() {
        let legacy = br#"{"start_ms":120,"end_ms":340,"text":"hello","confidence":0.9}"#;
        let span: WordSpan = serde_json::from_slice(legacy).unwrap();
        assert_eq!(span.confidence, Some(0.9));
        assert_eq!(serde_json::to_vec(&span).unwrap(), legacy);
    }

    #[test]
    fn unknown_confidence_keeps_times_and_serializes_explicit_null() {
        let unknown = br#"{"start_ms":120,"end_ms":340,"text":"hello","confidence":null}"#;
        let missing = br#"{"start_ms":120,"end_ms":340,"text":"hello"}"#;
        for bytes in [unknown.as_slice(), missing.as_slice()] {
            let span: WordSpan = serde_json::from_slice(bytes).unwrap();
            assert_eq!(span.confidence, None);
            assert_eq!(
                (span.start_ms, span.end_ms, span.text.as_str()),
                (120, 340, "hello")
            );
            assert_eq!(serde_json::to_vec(&span).unwrap(), unknown);
        }
    }

    #[test]
    fn word_span_range_serde_roundtrip() {
        let range = WordSpanRange {
            from_word: 2,
            to_word: 5,
        };
        assert_eq!(roundtrip(&range), range);
    }

    #[test]
    fn word_span_range_unknown_field_is_rejected() {
        let bad = r#"{"from_word":0,"to_word":1,"bogus":true}"#;
        assert!(serde_json::from_str::<WordSpanRange>(bad).is_err());
    }
}
