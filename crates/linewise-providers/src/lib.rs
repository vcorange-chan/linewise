//! # linewise-providers
//!
//! L2 能力适配层：定义 ASR / LLM / MT / 进度存储四类 provider trait。
//! 具体实现（本地运行时、云端服务）以 adapter 形式接入，
//! 上层按平台与语种路由到对应实现。

use std::path::Path;

use async_trait::async_trait;
use linewise_core::edit_script::EditScript;
use linewise_core::subtitle::Subtitle;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// 能力层统一错误类型。
#[derive(Debug, Error)]
pub enum ProviderError {
    /// 输入不合法（文件不存在、参数缺失等）。
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// 目标语言/语种路由不受支持。
    #[error("unsupported language: {0}")]
    UnsupportedLanguage(String),

    /// 底层服务或运行时失败。
    #[error("provider failed: {0}")]
    Backend(String),

    /// 适配器内部错误（anyhow 兜底）。
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

/// ASR 转写选项。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscribeOptions {
    /// 音频语言（BCP-47），`None` 表示自动检测
    pub language: Option<String>,
    /// 是否输出词级时间戳
    pub word_timestamps: bool,
}

/// LLM 改写选项。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RewriteOptions {
    /// 文本语言（BCP-47），`None` 表示自动检测
    pub language: Option<String>,
    /// 改写风格指令（如 "口语化转书面语"）
    pub style_hint: Option<String>,
}

/// 任务进度快照，供 [`ProgressStore`] 持久化。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskProgress {
    /// 阶段标识，如 `"asr"`、`"rewrite"`、`"export"`
    pub stage: String,
    /// 总体完成度 [0.0, 1.0]
    pub fraction: f32,
    /// 人类可读的进度说明
    pub message: String,
}

/// 语音识别 provider。
#[async_trait]
pub trait AsrProvider: Send + Sync {
    /// 将音频文件转写为字幕轨。
    async fn transcribe(
        &self,
        audio_path: &Path,
        opts: &TranscribeOptions,
    ) -> Result<Subtitle, ProviderError>;
}

/// 大模型改写 provider。
#[async_trait]
pub trait LlmProvider: Send + Sync {
    /// 对文本执行清洗改写，返回可审计的编辑脚本。
    async fn rewrite(&self, text: &str, opts: &RewriteOptions) -> Result<EditScript, ProviderError>;
}

/// 机器翻译 provider。
#[async_trait]
pub trait MtProvider: Send + Sync {
    /// 将文本从 `src_lang` 翻译为 `tgt_lang`（BCP-47）。
    async fn translate(
        &self,
        text: &str,
        src_lang: &str,
        tgt_lang: &str,
    ) -> Result<String, ProviderError>;
}

/// 进度存储 provider。
pub trait ProgressStore: Send + Sync {
    /// 保存进度快照。
    fn save(&self, key: &str, progress: &TaskProgress) -> Result<(), ProviderError>;

    /// 读取进度快照；无记录时返回 `None`。
    fn load(&self, key: &str) -> Result<Option<TaskProgress>, ProviderError>;
}
