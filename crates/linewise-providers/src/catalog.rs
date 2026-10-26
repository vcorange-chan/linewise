//! Explicit metadata discovery, separate from billable chat dispatch.
//! Reference choices never claim account access or a successful chat test.
use crate::{
    config::{
        ChatRequestOptions, RelativeJsonMode, RelativeReasoningLevel, RelativeReasoningMode, Secret,
    },
    http::validate_endpoint,
};
use reqwest::{blocking::Client, redirect::Policy, Url};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    io::Read,
    time::{Duration, Instant},
};

const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;
const MAX_MODEL_PAGES: usize = 10;
const CATALOG_TIMEOUT: Duration = Duration::from_secs(15);
const REFERENCE_NOTICE: &str = "官方参考模型（未验证本账号权限）。当前未确认官方在线模型列表接口，可选择参考模型或手填模型 ID；这不代表凭据或对话能力已验证。";
const SERVICE_NOTICE: &str =
    "列表由服务返回；列出模型不代表已验证本账号的 JSON 对话能力，是否可用以显式“保存并检查”结果为准；仍可手填模型 ID。";
const ARK_NOTICE: &str = "已核实的方舟模型列表管理接口仅支持 Access Key（AK/SK），不能使用这里的 API Key 查询。请到方舟控制台复制本账号已开通的 Model ID 或自建接入点 ep-*；此处未查询本账号权限或验证对话能力。";
const CLAUDE_NOTICE: &str = "列表由 Claude 官方服务返回。当前使用 OpenAI 兼容对话接口，保存时采用提示词 JSON 模式，不发送 response_format；JSON 能否使用以显式“保存并检查”结果为准；仍可手填已开通的模型 ID。请使用已限定工作区的 API Key。";

#[derive(Debug, Clone, Serialize)]
pub struct ServicePreset {
    pub id: &'static str,
    pub label: &'static str,
    pub chat_endpoint: &'static str,
    pub models_endpoint: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub console_url: Option<&'static str>,
    pub discovery_hint: &'static str,
    /// Wire defaults explicitly published by settings, never inferred at dispatch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_options: Option<ChatRequestOptions>,
    /// Only published by an explicit new selection; historical profiles stay frozen.
    pub relative_reasoning_default: ChatRequestOptions,
    /// Opt-in native contract. A preset never asserts all its models support it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relative_reasoning_native_option: Option<ChatRequestOptions>,
}

#[derive(Debug, Serialize)]
pub struct ModelCatalog {
    pub source: &'static str,
    pub notice: String,
    pub models: Vec<ModelChoice>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ModelChoice {
    pub id: String,
    pub name: Option<String>,
}

fn relative_default(
    mode: RelativeReasoningMode,
    json_mode: RelativeJsonMode,
) -> ChatRequestOptions {
    ChatRequestOptions::RelativeReasoningV1 {
        level: RelativeReasoningLevel::Low,
        mode,
        json_mode,
    }
}

pub fn service_presets() -> Vec<ServicePreset> {
    vec![
        ServicePreset {
            id: "openai",
            label: "OpenAI",
            chat_endpoint: "https://api.openai.com/v1/chat/completions",
            request_options: None,
            relative_reasoning_default: relative_default(RelativeReasoningMode::Prompt, RelativeJsonMode::JsonObject),
            relative_reasoning_native_option: None,
            models_endpoint: Some("https://api.openai.com/v1/models"),
            console_url: None,
            discovery_hint: "主动获取服务返回的模型列表。",
        },
        ServicePreset {
            id: "deepseek",
            label: "DeepSeek",
            chat_endpoint: "https://api.deepseek.com/chat/completions",
            request_options: None,
            relative_reasoning_default: relative_default(RelativeReasoningMode::Deepseek, RelativeJsonMode::JsonObject),
            relative_reasoning_native_option: None,
            models_endpoint: Some("https://api.deepseek.com/models"),
            console_url: None,
            discovery_hint: "主动获取服务返回的模型列表。",
        },
        ServicePreset {
            id: "ark",
            label: "火山方舟",
            chat_endpoint: "https://ark.cn-beijing.volces.com/api/v3/chat/completions",
            request_options: None,
            relative_reasoning_default: relative_default(RelativeReasoningMode::Ark, RelativeJsonMode::JsonObject),
            relative_reasoning_native_option: None,
            models_endpoint: None,
            console_url: Some("https://console.volcengine.com/ark/"),
            discovery_hint: "请从方舟控制台复制本账号已开通的 Model ID 或自建接入点 ep-*。当前 API Key 不用于已核实的模型列表管理接口，此处不会返回参考型号。",
        },
        ServicePreset {
            id: "claude",
            label: "Claude（官方 OpenAI 兼容）",
            chat_endpoint: "https://api.anthropic.com/v1/chat/completions",
            request_options: Some(ChatRequestOptions::PromptJson),
            relative_reasoning_default: relative_default(RelativeReasoningMode::Prompt, RelativeJsonMode::PromptOnly),
            relative_reasoning_native_option: None,
            models_endpoint: Some("https://api.anthropic.com/v1/models"),
            console_url: Some("https://platform.claude.com/settings/keys"),
            discovery_hint: "Claude 官方 OpenAI 兼容接口；可获取模型列表或手填已开通的模型 ID，无列表时请查控制台。保存时采用提示词 JSON 模式，不发送 response_format；JSON 能否使用以显式“保存并检查”结果为准；请使用已限定工作区的 API Key。",
        },
        ServicePreset {
            id: "glm",
            label: "GLM（国内标准 API）",
            chat_endpoint: "https://open.bigmodel.cn/api/paas/v4/chat/completions",
            request_options: None,
            relative_reasoning_default: relative_default(RelativeReasoningMode::Prompt, RelativeJsonMode::JsonObject),
            relative_reasoning_native_option: None,
            models_endpoint: None,
            console_url: None,
            discovery_hint: "官方参考模型未验证账号权限；请使用标准 API Key。",
        },
        ServicePreset {
            id: "kimi_cn",
            label: "Kimi（中国站）",
            chat_endpoint: "https://api.moonshot.cn/v1/chat/completions",
            request_options: None,
            relative_reasoning_default: relative_default(RelativeReasoningMode::Prompt, RelativeJsonMode::JsonObject),
            relative_reasoning_native_option: Some(relative_default(RelativeReasoningMode::KimiK26, RelativeJsonMode::JsonObject)),
            models_endpoint: Some("https://api.moonshot.cn/v1/models"),
            console_url: None,
            discovery_hint: "主动获取服务返回的模型列表；请使用对应站点的开放平台 Key。Kimi K2.6 可手选原生思考开关：Low 快速、不深度思考，Medium 开启思考但不是硬预算；其他型号请保留相对提示或先核对支持。",
        },
        ServicePreset {
            id: "kimi_global",
            label: "Kimi（国际站）",
            chat_endpoint: "https://api.moonshot.ai/v1/chat/completions",
            request_options: None,
            relative_reasoning_default: relative_default(RelativeReasoningMode::Prompt, RelativeJsonMode::JsonObject),
            relative_reasoning_native_option: Some(relative_default(RelativeReasoningMode::KimiK26, RelativeJsonMode::JsonObject)),
            models_endpoint: Some("https://api.moonshot.ai/v1/models"),
            console_url: None,
            discovery_hint: "主动获取服务返回的模型列表；请使用对应站点的开放平台 Key。Kimi K2.6 可手选原生思考开关：Low 快速、不深度思考，Medium 开启思考但不是硬预算；其他型号请保留相对提示或先核对支持。",
        },
        ServicePreset {
            id: "mistral",
            label: "Mistral",
            chat_endpoint: "https://api.mistral.ai/v1/chat/completions",
            request_options: None,
            relative_reasoning_default: relative_default(RelativeReasoningMode::Prompt, RelativeJsonMode::JsonObject),
            relative_reasoning_native_option: None,
            models_endpoint: Some("https://api.mistral.ai/v1/models"),
            console_url: None,
            discovery_hint: "主动获取服务返回的模型列表。",
        },
        ServicePreset {
            id: "solar",
            label: "Upstage Solar",
            chat_endpoint: "https://api.upstage.ai/v1/chat/completions",
            request_options: None,
            relative_reasoning_default: relative_default(RelativeReasoningMode::Prompt, RelativeJsonMode::JsonObject),
            relative_reasoning_native_option: None,
            models_endpoint: None,
            console_url: None,
            discovery_hint: "官方参考模型未验证账号权限；也可手填模型 ID。",
        },
    ]
}

pub async fn discover_models(
    chat_endpoint: String,
    api_key: String,
) -> Result<ModelCatalog, String> {
    validate_endpoint(&chat_endpoint).map_err(|_| "models.invalid_endpoint".to_owned())?;
    let preset = service_presets()
        .into_iter()
        .find(|preset| preset.chat_endpoint == chat_endpoint);
    let models_endpoint = match preset.as_ref() {
        Some(preset) => match preset.models_endpoint {
            Some(endpoint) => endpoint.to_owned(),
            None => return Ok(reference(preset.id)),
        },
        None => {
            let base = chat_endpoint
                .strip_suffix("/chat/completions")
                .ok_or("models.not_supported")?;
            format!("{base}/models")
        }
    };
    let notice = if preset.is_some_and(|preset| preset.id == "claude") {
        CLAUDE_NOTICE
    } else {
        SERVICE_NOTICE
    };
    let key = Secret::new(api_key).map_err(|_| "models.invalid_credential".to_owned())?;
    let (send, receive) = futures_channel::oneshot::channel();
    std::thread::Builder::new()
        .name("linewise-model-catalog".into())
        .spawn(move || {
            let result = discover_blocking(&models_endpoint, key, notice);
            let _ = send.send(result);
        })
        .map_err(|_| "models.network_unavailable".to_owned())?;
    receive
        .await
        .map_err(|_| "models.network_unavailable".to_owned())?
}

fn reference(provider: &str) -> ModelCatalog {
    // ListFoundationModels uses the AK/SK control plane, not this API Key.
    // https://docs.volcengine.com/docs/ark/list-foundation-models-api?lang=zh
    if provider == "ark" {
        return ModelCatalog {
            source: "console_required",
            notice: ARK_NOTICE.into(),
            models: Vec::new(),
        };
    }
    let ids: &[&str] = match provider {
        "glm" => &["glm-5.3", "glm-5.2"],
        "solar" => &["solar-pro4", "solar-mini4"],
        _ => &[],
    };
    ModelCatalog {
        source: "official_reference",
        notice: REFERENCE_NOTICE.into(),
        models: ids
            .iter()
            .map(|id| ModelChoice {
                id: (*id).into(),
                name: None,
            })
            .collect(),
    }
}

fn discover_blocking(endpoint: &str, key: Secret, notice: &str) -> Result<ModelCatalog, String> {
    // All blocking runtime construction, IO and destruction stay off async UI
    // executors. Errors expose only these fixed codes, never upstream details.
    let client = Client::builder()
        .redirect(Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(5))
        .timeout(CATALOG_TIMEOUT)
        .build()
        .map_err(|_| "models.network_unavailable")?;
    let base = Url::parse(endpoint).map_err(|_| "models.invalid_endpoint")?;
    let started = Instant::now();
    let mut after: Option<String> = None;
    let mut cursors = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut models = Vec::new();
    let mut total_bytes = 0;
    for _ in 0..MAX_MODEL_PAGES {
        let mut url = base.clone();
        if let Some(cursor) = &after {
            // Follow only a bounded opaque cursor on the original endpoint;
            // never send credentials to an upstream next-page URL.
            url.query_pairs_mut().append_pair("after_id", cursor);
        }
        let remaining_time = CATALOG_TIMEOUT
            .checked_sub(started.elapsed())
            .filter(|remaining| !remaining.is_zero())
            .ok_or("models.network_unavailable")?;
        let response = client
            .get(url)
            .bearer_auth(key.expose())
            .timeout(remaining_time)
            .send()
            .map_err(|_| "models.network_unavailable")?;
        match response.status().as_u16() {
            200..=299 => {}
            401 => return Err("models.authentication_failed".into()),
            403 => return Err("models.permission_denied".into()),
            429 => return Err("models.rate_limited".into()),
            404 | 405 | 501 => return Err("models.not_supported".into()),
            _ => return Err("models.network_unavailable".into()),
        }
        let mut bytes = Vec::new();
        response
            .take(MAX_RESPONSE_BYTES - total_bytes + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "models.network_unavailable")?;
        total_bytes += bytes.len() as u64;
        if total_bytes > MAX_RESPONSE_BYTES {
            return Err("models.response_too_large".into());
        }
        let (page, next) = parse_models(&bytes)?;
        for model in page {
            if seen.insert(model.id.clone()) {
                models.push(model);
            }
        }
        let Some(cursor) = next else {
            return Ok(ModelCatalog {
                source: "service",
                notice: notice.into(),
                models,
            });
        };
        if !cursors.insert(cursor.clone()) {
            return Err("models.invalid_response".into());
        }
        after = Some(cursor);
    }
    Err("models.response_too_large".into())
}

fn parse_models(bytes: &[u8]) -> Result<(Vec<ModelChoice>, Option<String>), String> {
    let body: Value = serde_json::from_slice(bytes).map_err(|_| "models.invalid_response")?;
    let entries = body
        .as_array()
        .or_else(|| body.get("data").and_then(Value::as_array))
        .ok_or("models.invalid_response")?;
    // Claude Models uses has_more/last_id, including when the final entry is
    // filtered from choices. Other providers keep their one-page behavior.
    // https://platform.claude.com/docs/en/api/models/list
    let after = match body.get("has_more") {
        None | Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) => {
            let cursor = body
                .get("last_id")
                .and_then(Value::as_str)
                .filter(|id| !id.trim().is_empty())
                .ok_or("models.invalid_response")?;
            if entries
                .last()
                .and_then(|entry| entry.get("id"))
                .and_then(Value::as_str)
                != Some(cursor)
            {
                return Err("models.invalid_response".into());
            }
            Some(cursor.to_owned())
        }
        _ => return Err("models.invalid_response".into()),
    };
    let mut models = Vec::new();
    for entry in entries {
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .ok_or("models.invalid_response")?;
        if entry.get("archived").and_then(Value::as_bool) == Some(true)
            || entry.get("lifecycle").and_then(Value::as_str) == Some("retired")
            || entry
                .get("capabilities")
                .and_then(|caps| caps.get("completion_chat"))
                .and_then(Value::as_bool)
                == Some(false)
        {
            continue;
        }
        let name = match entry.get("name").or_else(|| entry.get("display_name")) {
            None | Some(Value::Null) => None,
            Some(Value::String(name)) => Some(name.clone()),
            _ => return Err("models.invalid_response".into()),
        };
        models.push(ModelChoice {
            id: id.into(),
            name,
        });
    }
    Ok((models, after))
}
