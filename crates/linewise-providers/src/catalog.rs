//! Explicit metadata discovery, separate from billable chat dispatch.
//! Reference choices never claim account access or a successful chat test.
use crate::{config::Secret, http::validate_endpoint};
use reqwest::{blocking::Client, redirect::Policy};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeSet, io::Read, time::Duration};

const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;
const REFERENCE_NOTICE: &str = "官方参考模型（未验证本账号权限）。当前未确认官方在线模型列表接口，可选择参考模型或手填模型 ID；这不代表凭据或对话能力已验证。";
const SERVICE_NOTICE: &str =
    "列表由服务返回；列出模型不代表已验证本账号的 JSON 对话能力，请按需要选择模型。";

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ServicePreset {
    pub id: &'static str,
    pub label: &'static str,
    pub chat_endpoint: &'static str,
    pub models_endpoint: Option<&'static str>,
    pub discovery_hint: &'static str,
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

pub fn service_presets() -> Vec<ServicePreset> {
    vec![
        ServicePreset {
            id: "openai",
            label: "OpenAI",
            chat_endpoint: "https://api.openai.com/v1/chat/completions",
            models_endpoint: Some("https://api.openai.com/v1/models"),
            discovery_hint: "主动获取服务返回的模型列表。",
        },
        ServicePreset {
            id: "deepseek",
            label: "DeepSeek",
            chat_endpoint: "https://api.deepseek.com/chat/completions",
            models_endpoint: Some("https://api.deepseek.com/models"),
            discovery_hint: "主动获取服务返回的模型列表。",
        },
        ServicePreset {
            id: "ark",
            label: "火山方舟",
            chat_endpoint: "https://ark.cn-beijing.volces.com/api/v3/chat/completions",
            models_endpoint: None,
            discovery_hint: "官方参考模型未验证账号权限；也可手填自建接入点 ep-*。",
        },
        ServicePreset {
            id: "glm",
            label: "GLM（国内标准 API）",
            chat_endpoint: "https://open.bigmodel.cn/api/paas/v4/chat/completions",
            models_endpoint: None,
            discovery_hint: "官方参考模型未验证账号权限；请使用标准 API Key。",
        },
        ServicePreset {
            id: "kimi_cn",
            label: "Kimi（中国站）",
            chat_endpoint: "https://api.moonshot.cn/v1/chat/completions",
            models_endpoint: Some("https://api.moonshot.cn/v1/models"),
            discovery_hint: "主动获取服务返回的模型列表；请使用对应站点的开放平台 Key。",
        },
        ServicePreset {
            id: "kimi_global",
            label: "Kimi（国际站）",
            chat_endpoint: "https://api.moonshot.ai/v1/chat/completions",
            models_endpoint: Some("https://api.moonshot.ai/v1/models"),
            discovery_hint: "主动获取服务返回的模型列表；请使用对应站点的开放平台 Key。",
        },
        ServicePreset {
            id: "mistral",
            label: "Mistral",
            chat_endpoint: "https://api.mistral.ai/v1/chat/completions",
            models_endpoint: Some("https://api.mistral.ai/v1/models"),
            discovery_hint: "主动获取服务返回的模型列表。",
        },
        ServicePreset {
            id: "solar",
            label: "Upstage Solar",
            chat_endpoint: "https://api.upstage.ai/v1/chat/completions",
            models_endpoint: None,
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
    let models_endpoint = match preset {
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
    let key = Secret::new(api_key).map_err(|_| "models.invalid_credential".to_owned())?;
    let (send, receive) = futures_channel::oneshot::channel();
    std::thread::Builder::new()
        .name("linewise-model-catalog".into())
        .spawn(move || {
            let result = discover_blocking(&models_endpoint, key);
            let _ = send.send(result);
        })
        .map_err(|_| "models.network_unavailable".to_owned())?;
    receive
        .await
        .map_err(|_| "models.network_unavailable".to_owned())?
}

fn reference(provider: &str) -> ModelCatalog {
    let ids: &[&str] = match provider {
        "ark" => &["doubao-seed-2-1-pro-260915", "doubao-seed-2-0-lite-260215"],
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

fn discover_blocking(endpoint: &str, key: Secret) -> Result<ModelCatalog, String> {
    // All blocking runtime construction, IO and destruction stay off async UI
    // executors. Errors expose only these fixed codes, never upstream details.
    let client = Client::builder()
        .redirect(Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "models.network_unavailable")?;
    let response = client
        .get(endpoint)
        .bearer_auth(key.expose())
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
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "models.network_unavailable")?;
    if bytes.len() as u64 > MAX_RESPONSE_BYTES {
        return Err("models.response_too_large".into());
    }
    parse_models(&bytes)
}

fn parse_models(bytes: &[u8]) -> Result<ModelCatalog, String> {
    let body: Value = serde_json::from_slice(bytes).map_err(|_| "models.invalid_response")?;
    let entries = body
        .as_array()
        .or_else(|| body.get("data").and_then(Value::as_array))
        .ok_or("models.invalid_response")?;
    let mut seen = BTreeSet::new();
    let mut models = Vec::new();
    for entry in entries {
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .ok_or("models.invalid_response")?;
        if entry.get("archived").and_then(Value::as_bool) == Some(true)
            || entry
                .get("capabilities")
                .and_then(|caps| caps.get("completion_chat"))
                .and_then(Value::as_bool)
                == Some(false)
        {
            continue;
        }
        let name = match entry.get("name") {
            None | Some(Value::Null) => None,
            Some(Value::String(name)) => Some(name.clone()),
            _ => return Err("models.invalid_response".into()),
        };
        if seen.insert(id.to_owned()) {
            models.push(ModelChoice {
                id: id.into(),
                name,
            });
        }
    }
    Ok(ModelCatalog {
        source: "service",
        notice: SERVICE_NOTICE.into(),
        models,
    })
}
