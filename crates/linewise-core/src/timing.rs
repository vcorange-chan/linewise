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
