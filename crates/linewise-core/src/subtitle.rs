//! 字幕数据模型：cue 序列 + 语言信息 + 词级时间戳挂点。

use crate::timing::WordSpan;
use serde::{Deserialize, Serialize};

/// 单条字幕：时间轴上的一段文本。
///
/// `words`＝词级时间戳挂点（06 §3.5 / 类图 06，骨架审计 M6「cue 缺词级挂点」补齐），
/// 按出现序排列；合法性（词序在 cue 内、时间单调不重叠）由
/// [`crate::validate::validate_subtitle`] 强制。
///
/// 注：挂点含 f32 置信度，故本类型不再派生 `Eq`/`Hash`（值比较走 `PartialEq`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleCue {
    /// 全局唯一 cue 标识（打分、编辑脚本均以它对齐）
    pub id: u64,
    /// 起始时间（毫秒）
    pub start_ms: u64,
    /// 结束时间（毫秒）
    pub end_ms: u64,
    /// 字幕文本
    pub text: String,
    /// 词级时间戳（按出现序；旧数据无此字段时视为空）
    #[serde(default)]
    pub words: Vec<WordSpan>,
}

/// 一条完整字幕轨。
///
/// cue 时间轴单调不重叠由 [`crate::validate::validate_subtitle`] 强制。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subtitle {
    /// 按时间升序排列的 cue 列表
    pub cues: Vec<SubtitleCue>,
    /// BCP-47 语言标签，如 `"zh-CN"`、`"en"`
    pub lang: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip<T: Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
        let json = serde_json::to_string(value).expect("serialize");
        serde_json::from_str(&json).expect("deserialize")
    }

    #[test]
    fn subtitle_serde_roundtrip_with_words() {
        let subtitle = Subtitle {
            cues: vec![SubtitleCue {
                id: 7,
                start_ms: 0,
                end_ms: 900,
                text: "hello world".to_string(),
                words: vec![WordSpan {
                    start_ms: 0,
                    end_ms: 400,
                    text: "hello".to_string(),
                    confidence: 0.9,
                }],
            }],
            lang: "en".to_string(),
        };
        assert_eq!(roundtrip(&subtitle), subtitle);
    }

    #[test]
    fn legacy_json_without_words_still_parses() {
        // words 为 M6 新增挂点：旧 JSON（无该字段）按空表解析
        let legacy = r#"{"id":1,"start_ms":0,"end_ms":9,"text":"hi"}"#;
        let cue: SubtitleCue = serde_json::from_str(legacy).expect("legacy cue");
        assert!(cue.words.is_empty());
    }
}
