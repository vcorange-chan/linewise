//! # linewise-providers
//!
//! L2 能力适配层：定义 ASR / LLM / MT / 进度存储四类 provider trait。
//! 具体实现（本地运行时、云端服务）以 adapter 形式接入，
//! 上层按平台与语种路由到对应实现。
//!
//! 错误契约＝[`ProviderError`] 六态（ADR-U0-06）：变体名与重试分路属契约，
//! 变体 ↔ LW-PROV 码表映射随 adapter 落地。

#![forbid(unsafe_code)]

mod error;

pub use error::{NotSentCause, ProviderError, ProviderRetryPolicy, RetryClass};

use std::path::Path;

use async_trait::async_trait;
use linewise_core::edit_script::EditScript;
use linewise_core::subtitle::Subtitle;
use serde::{Deserialize, Serialize};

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
    async fn rewrite(&self, text: &str, opts: &RewriteOptions)
        -> Result<EditScript, ProviderError>;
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
