//! 字幕数据模型：cue 序列 + 语言信息。

use serde::{Deserialize, Serialize};

/// 单条字幕：时间轴上的一段文本。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SubtitleCue {
    /// 全局唯一 cue 标识（打分、编辑脚本均以它对齐）
    pub id: u64,
    /// 起始时间（毫秒）
    pub start_ms: u64,
    /// 结束时间（毫秒）
    pub end_ms: u64,
    /// 字幕文本
    pub text: String,
}

/// 一条完整字幕轨。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subtitle {
    /// 按时间升序排列的 cue 列表
    pub cues: Vec<SubtitleCue>,
    /// BCP-47 语言标签，如 `"zh-CN"`、`"en"`
    pub lang: String,
}
