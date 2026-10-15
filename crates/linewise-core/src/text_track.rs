//! 文本轨模型：原始轨、清洗轨与编辑脚本的组合。

use crate::edit_script::EditScript;
use crate::subtitle::Subtitle;
use serde::{Deserialize, Serialize};

/// 一条文本轨：同一素材的原始与清洗两个版本及其变换记录。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextTrack {
    /// 原始轨（ASR 直出，永不覆盖）
    pub raw: Subtitle,
    /// 清洗轨（LLM 改写产物）
    pub cleaned: Subtitle,
    /// `raw → cleaned` 的编辑脚本
    pub edit_script: EditScript,
}
