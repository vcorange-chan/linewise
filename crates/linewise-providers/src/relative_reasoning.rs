//! Frozen text request mapping. No model discovery, retry or endpoint inference.
use crate::config::{RelativeJsonMode, RelativeReasoningLevel, RelativeReasoningMode};
use serde_json::{json, Value};

const LOW: &str = "Relative reasoning level: LOW. Use a concise direct approach and only the checks needed to satisfy this task faithfully. Preserve all required content and output fields. Do not output reasoning or a chain of thought. Return only the final JSON required by the task.";
const MEDIUM: &str = "Relative reasoning level: MEDIUM. Use a balanced amount of internal checking for meaning, evidence and completeness before answering. Preserve all required content and output fields. Do not output reasoning or a chain of thought. Return only the final JSON required by the task.";
pub(crate) const DEEPSEEK_LARGE_SOURCE_MAX_TOKENS: u32 = 131_072;

/// Frozen original v1 prompt/mapping bytes. New dialects bind an extra contract.
pub(crate) fn contract_identity() -> String {
    linewise_core::cachekey::content_hash(format!("relative-reasoning-v1;openai=low,medium;deepseek=enabled:low,high;deepseek-large-source-max-tokens={DEEPSEEK_LARGE_SOURCE_MAX_TOKENS};ark=enabled:low,medium;{LOW};{MEDIUM}").as_bytes())
}
/// Separate namespace: adding this mapping must not re-key historical v1 modes.
pub(crate) fn kimi_k26_contract_identity() -> String {
    linewise_core::cachekey::content_hash(format!("relative-reasoning-kimi-k26-v1;low=thinking:disabled;medium=thinking:enabled;no-effort-or-budget;{LOW};{MEDIUM}").as_bytes())
}
pub(crate) fn apply(
    payload: &mut Value,
    level: RelativeReasoningLevel,
    mode: RelativeReasoningMode,
    json_mode: RelativeJsonMode,
) {
    let instruction = match level {
        RelativeReasoningLevel::Low => LOW,
        RelativeReasoningLevel::Medium => MEDIUM,
    };
    let system = payload["messages"][0]["content"]
        .as_str()
        .expect("system message");
    payload["messages"][0]["content"] = json!(format!("{system}\n\n{instruction}"));
    if json_mode == RelativeJsonMode::PromptOnly {
        payload
            .as_object_mut()
            .expect("chat payload object")
            .remove("response_format");
    }
    let effort = match (mode, level) {
        (RelativeReasoningMode::Deepseek, RelativeReasoningLevel::Medium) => "high",
        (_, RelativeReasoningLevel::Low) => "low",
        (_, RelativeReasoningLevel::Medium) => "medium",
    };
    match mode {
        RelativeReasoningMode::Prompt => {}
        RelativeReasoningMode::Openai => {
            payload["reasoning_effort"] = json!(effort);
        }
        RelativeReasoningMode::Deepseek | RelativeReasoningMode::Ark => {
            payload["thinking"] = json!({"type":"enabled"});
            payload["reasoning_effort"] = json!(effort);
        }
        RelativeReasoningMode::KimiK26 => {
            // Moonshot's official API uses a switch, not a supported effort budget.
            // https://huggingface.co/moonshotai/Kimi-K2.6/blob/main/README.md
            payload["thinking"] = json!({"type": match level {
                RelativeReasoningLevel::Low => "disabled",
                RelativeReasoningLevel::Medium => "enabled",
            }});
        }
    }
}
