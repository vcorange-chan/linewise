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
    /// ASR 识别置信度，取值 [0.0, 1.0]
    pub confidence: f32,
}

/// 词下标区间：Delete/Substitute 的音频时间戳载体（EditOp v2 的 `ts`）。
///
/// 半开区间 `[from_word, to_word)`，指向所属 cue 的 `words` 挂点（类图 06
/// `WordSpanRange`）；静音预处理按词级时间戳展开为毫秒区间。Strip 免 ts（不静音）。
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
            confidence: 0.87,
        };
        assert_eq!(roundtrip(&span), span);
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
