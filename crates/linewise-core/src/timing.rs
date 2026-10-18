//! 词级时间戳模型。

use serde::{Deserialize, Serialize};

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
