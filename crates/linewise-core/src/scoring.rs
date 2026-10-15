//! 打分模型：清洗字幕质量的逐条判定与汇总。

use serde::{Deserialize, Serialize};

/// 单条字幕的判定结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// 正确：无需修改
    Correct,
    /// 部分正确：存在可接受的少量差异
    Partial,
    /// 错误：需要修改
    Incorrect,
}

/// 单条字幕的打分明细。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScoreDetail {
    /// 对应的 cue 标识
    pub cue_id: u64,
    /// 判定结果
    pub verdict: Verdict,
}

/// 打分汇总结果。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScoringResult {
    /// 判定为正确的条数
    pub correct: u64,
    /// 判定为部分正确的条数
    pub partial: u64,
    /// 判定为错误的条数
    pub incorrect: u64,
    /// 逐条明细
    pub details: Vec<ScoreDetail>,
}
