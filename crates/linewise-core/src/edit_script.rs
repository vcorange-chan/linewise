//! 编辑脚本模型：原始轨到清洗轨的可审计变换记录。

use serde::{Deserialize, Serialize};

/// 单个编辑操作。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum EditOp {
    /// 保留原文片段。
    Keep {
        /// 原文片段
        text: String,
    },
    /// 删除原文片段。
    Delete {
        /// 被删除的原文片段
        text: String,
    },
    /// 将原文片段替换为新文本。
    Substitute {
        /// 原文片段
        from: String,
        /// 替换后的文本
        to: String,
    },
}

/// 编辑脚本：原始轨 → 清洗轨 的操作序列。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EditScript {
    /// 依序应用的编辑操作
    pub ops: Vec<EditOp>,
    /// 是否已锚定（grounded）：每条编辑都能对应到原文片段。
    /// 未锚定的脚本不允许直接落盘覆盖原文。
    pub grounded: bool,
}
