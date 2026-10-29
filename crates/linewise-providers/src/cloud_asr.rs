//! Direct BYOK file transcription. The send boundary returns exact wire bytes;
//! decoding is a separate, replayable operation after the executor stores them.
//! No redirects, transport retries, model probes, or automatic provider fallback.
use crate::{
    NotSentCause, ProviderError,
    config::{Secret, SecretResolver, invalid},
    http::validate_endpoint,
    transport::{ProviderFailure, RawProvider},
};
use async_trait::async_trait;
use linewise_core::{
    cachekey::content_hash,
    subtitle::{Subtitle, SubtitleCue},
    timing::{WordSpan, word_evidence_within_cue},
};
use reqwest::{
    blocking::{Client, multipart},
    redirect::Policy,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::Arc,
    time::Duration,
};
mod bounded_timing;
pub use bounded_timing::{BoundedAsrProjection, retain_zero_width_cues_within_duration};
mod doubao;
mod doubao_flash;

// Decimal limits from the official file-transcription capability pages.
// ElevenLabs documents 3 GB / 10 hours standard mode (the endpoint reference
// also mentions 5 GB; use the smaller documented bound). App's A-class duration
// guard is still four hours. OpenAI larger files need explicit shared chunking.
const OPENAI_MAX_FILE_BYTES: u64 = 25_000_000;
const ELEVEN_MAX_FILE_BYTES: u64 = 3_000_000_000;
const MAX_RESPONSE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_REQUEST_BYTES: usize = 64 * 1024;
const PARTIAL_WORD_RESPONSE_RECIPE: &str = ":source-mapped-partial-words-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudAsrKind {
    OpenAiWhisper,
    ElevenLabs,
    DoubaoStreamingFile,
    DoubaoFileFlash,
}

/// Only implemented file-ASR transports are advertised. Entry points display
/// this catalog and pass CloudAsrConfig to the factory, never branch on auth,
/// provider URLs or vendor JSON. Notices describe capabilities, not prompts.
#[derive(Debug, Clone, Serialize)]
pub struct CloudAsrPreset {
    pub provider_id: &'static str,
    pub provider: CloudAsrKind,
    pub label: &'static str,
    pub endpoint: &'static str,
    pub model: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_label: Option<&'static str>,
    pub transport: &'static str,
    pub max_file_bytes: Option<u64>,
    pub notice: &'static str,
}
pub fn cloud_asr_presets() -> Vec<CloudAsrPreset> {
    vec![
        CloudAsrPreset {
            provider_id: "openai",
            provider: CloudAsrKind::OpenAiWhisper,
            label: "OpenAI",
            endpoint: "https://api.openai.com/v1/audio/transcriptions",
            model: "whisper-1",
            model_label: Some("Whisper 1（文件识别）"),
            transport: "multipart_file",
            max_file_bytes: Some(OPENAI_MAX_FILE_BYTES),
            notice: "录音文件直传；最大 25 MB。",
        },
        CloudAsrPreset {
            provider_id: "elevenlabs",
            provider: CloudAsrKind::ElevenLabs,
            label: "ElevenLabs",
            endpoint: "https://api.elevenlabs.io/v1/speech-to-text",
            model: "scribe_v2",
            model_label: Some("Scribe v2（文件识别）"),
            transport: "multipart_file",
            max_file_bytes: Some(ELEVEN_MAX_FILE_BYTES),
            notice: "录音文件直传；采用官方较小限制 3 GB。",
        },
        CloudAsrPreset {
            provider_id: "elevenlabs",
            provider: CloudAsrKind::ElevenLabs,
            label: "ElevenLabs",
            endpoint: "https://api.elevenlabs.io/v1/speech-to-text",
            model: "scribe_v1",
            model_label: Some("Scribe v1（文件识别）"),
            transport: "multipart_file",
            max_file_bytes: Some(ELEVEN_MAX_FILE_BYTES),
            notice: "Scribe v1 录音文件直传；最大 3 GB。",
        },
        CloudAsrPreset {
            provider_id: "doubao_file",
            provider: CloudAsrKind::DoubaoFileFlash,
            label: "豆包录音文件识别（极速版）",
            endpoint: "https://openspeech.bytedance.com/api/v3/auc/bigmodel/recognize/flash",
            model: "bigmodel",
            model_label: Some("录音文件识别（极速版）"),
            transport: "base64_http_file",
            max_file_bytes: Some(doubao_flash::MAX_FILE_BYTES),
            notice: "本地文件直接上传；最多2小时/100MB。课程文件识别，与麦克风实时听写独立。",
        },
        CloudAsrPreset {
            provider_id: "doubao",
            provider: CloudAsrKind::DoubaoStreamingFile,
            label: "豆包语音",
            endpoint: "wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_async",
            model: "bigmodel",
            model_label: Some("豆包流式语音识别模型 2.0"),
            transport: "paced_websocket_file",
            max_file_bytes: None,
            notice: "16 kHz PCM16 WAV 本地文件分包直传；使用豆包流式语音识别 2.0，并非录音文件极速版 HTTP。",
        },
    ]
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudAsrConfig {
    pub provider: CloudAsrKind,
    pub endpoint: String,
    pub model: String,
    pub credential_ref: String,
    pub timeout_ms: u64,
}

/// Public, credential-redacted failure metadata. This is not a retry decision:
/// the transport's existing ProviderError variant continues to decide that.
pub use linewise_core::processing_queue::ProviderFailureDetails as CloudAsrErrorDetails;

/// Only public error headers are captured; no request/authentication headers.
#[derive(Default)]
pub(crate) struct ErrorResponseHeaders {
    status_code: Option<String>,
    message: Option<String>,
    request_id: Option<String>,
}
impl ErrorResponseHeaders {
    pub(crate) fn capture<'a>(mut get: impl FnMut(&str) -> Option<&'a str>) -> Self {
        let mut first = |names: &[&str]| {
            names.iter().find_map(|name| {
                get(name)
                    .filter(|value| !value.trim().is_empty())
                    .map(str::to_owned)
            })
        };
        Self {
            status_code: first(&["x-api-status-code"]),
            message: first(&["x-api-message"]),
            request_id: first(&[
                "x-tt-logid",
                "msh-request-id",
                "x-ds-trace-id",
                "x-request-id",
                "request-id",
                "xi-request-id",
                "x-correlation-id",
            ]),
        }
    }

    pub(crate) fn reports_failure(&self) -> bool {
        // 20000001/2 are async task states, not errors. This recognizes header
        // errors but does not implement an async submit/query transport.
        self.status_code
            .as_deref()
            .is_some_and(|code| !matches!(code, "20000000" | "20000001" | "20000002"))
    }
}

fn error_object(value: &Value) -> &Value {
    ["error", "detail", "header"]
        .into_iter()
        .find_map(|key| value.get(key).filter(|field| !field.is_null()))
        .unwrap_or(value)
}

fn message_request_id(message: &str) -> Option<String> {
    let lower = message.to_ascii_lowercase();
    ["request_id:", "request id:", "request-id:", "error_id:"]
        .into_iter()
        .find_map(|marker| {
            let start = lower.find(marker)? + marker.len();
            let value = message[start..].trim_start();
            let end = value
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, ')' | ']' | '}' | ',' | ';' | '\'' | '"')
                })
                .unwrap_or(value.len());
            (!value[..end].is_empty()).then(|| value[..end].to_owned())
        })
}

/// Extract only service error fields, not arbitrary request/configuration data.
/// `sensitive_values` contains credentials known to the caller, never logged or
/// retained here. Authentication-looking values are redacted even if a server
/// reflects a different key in the message. Raw storage remains the caller's
/// separate responsibility; this result is the public display projection.
pub fn extract_cloud_asr_error(
    http_status: u16,
    raw: &[u8],
    header_request_id: Option<&str>,
    sensitive_values: &[&str],
) -> CloudAsrErrorDetails {
    extract_error_with_headers(
        http_status,
        raw,
        &ErrorResponseHeaders {
            request_id: header_request_id.map(str::to_owned),
            ..Default::default()
        },
        sensitive_values,
    )
}

pub(crate) fn extract_error_with_headers(
    http_status: u16,
    raw: &[u8],
    headers: &ErrorResponseHeaders,
    sensitive_values: &[&str],
) -> CloudAsrErrorDetails {
    extract_error_projection(Some(http_status), None, raw, headers, sensitive_values)
}

pub(crate) fn extract_error_projection(
    http_status: Option<u16>,
    ws_message_type: Option<&str>,
    raw: &[u8],
    headers: &ErrorResponseHeaders,
    sensitive_values: &[&str],
) -> CloudAsrErrorDetails {
    let json: Option<Value> = serde_json::from_slice(raw).ok();
    let detail = json.as_ref().map(error_object);
    let scalar = |v: &Value| match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let field = |names: &[&str]| -> Option<String> {
        names
            .iter()
            .find_map(|key| detail.and_then(|v| v.get(*key)).and_then(scalar))
    };
    let vendor_code = headers
        .status_code
        .clone()
        .or_else(|| field(&["code", "status", "type"]))
        .map(|s| redact_public(&s, sensitive_values, 256));
    let message = headers
        .message
        .clone()
        .or_else(|| field(&["message", "error_description", "error"]))
        .or_else(|| detail.and_then(scalar))
        .or_else(|| {
            json.is_none()
                .then(|| String::from_utf8_lossy(raw).into_owned())
        })
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| match http_status {
            Some(status) => format!("HTTP {status}"),
            None => ws_message_type.map_or_else(
                || "Service error".into(),
                |kind| format!("WS message type {kind}"),
            ),
        });
    let request_id = headers
        .request_id
        .clone()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| field(&["request_id", "requestId", "reqid", "error_id"]))
        .or_else(|| {
            ["request_id", "requestId", "reqid", "error_id"]
                .into_iter()
                .find_map(|name| json.as_ref().and_then(|v| v.get(name)).and_then(scalar))
        })
        .or_else(|| message_request_id(&message))
        .map(|s| redact_public(&s, sensitive_values, 256));
    CloudAsrErrorDetails {
        http_status,
        ws_message_type: ws_message_type.map(str::to_owned),
        vendor_code,
        message: redact_public(&message, sensitive_values, 4096),
        request_id,
    }
}

fn permanent_business_code(code: &str) -> bool {
    let code = code.to_ascii_lowercase();
    matches!(
        code.as_str(),
        "1113"
            | "1308"
            | "1309"
            | "1310"
            | "1314"
            | "1315"
            | "1316"
            | "1317"
            | "1318"
            | "1319"
            | "1320"
            | "1321"
            | "quota_exceeded"
            | "insufficient_quota"
            | "exceeded_current_quota_error"
            | "accountquotaexceeded"
            | "modelaccounttpdratelimitexceeded"
            | "accountoverdueerror"
            | "operationdenied.serviceoverdue"
            | "billing_error"
    ) || code == "quotaexceeded"
        || code.starts_with("quotaexceeded.")
        || code == "setlimitexceeded"
        || code.starts_with("setlimitexceeded.")
}

/// A vendor's general retry advice cannot prove an already-sent POST did not
/// execute. Only an HTTP WS-upgrade refusal is known to precede audio/config.
pub(crate) fn classify_http_failure(
    status: u16,
    raw: &[u8],
    details: &CloudAsrErrorDetails,
    retry_after: Option<u64>,
    task: &str,
    before_audio: bool,
) -> ProviderError {
    let serialized = || serde_json::to_string(details).unwrap_or_else(|_| format!("HTTP {status}"));
    if status == 499 || (!before_audio && (status == 408 || status >= 500)) {
        return ambiguous(task);
    }
    let body: Option<Value> = serde_json::from_slice(raw).ok();
    let body_type = body
        .as_ref()
        .map(error_object)
        .and_then(|value| value.get("type"))
        .and_then(Value::as_str);
    let permanent = details.vendor_code.as_deref().is_some_and(|code| {
        permanent_business_code(code)
            || code == "20000003"
            || (code.starts_with("45") && code != "45000131")
    }) || body_type.is_some_and(permanent_business_code);
    if !permanent && (status == 429 || details.vendor_code.as_deref() == Some("45000131")) {
        return ProviderError::RateLimited { retry_after };
    }
    if permanent || ((400..500).contains(&status) && status != 408) {
        return ProviderError::RejectedPermanent {
            code: u32::from(status),
            detail: serialized(),
        };
    }
    if before_audio
        && ((500..600).contains(&status)
            || details
                .vendor_code
                .as_deref()
                .is_some_and(|code| code.starts_with("55")))
    {
        return ProviderError::Unavailable {
            source_detail: serialized(),
        };
    }
    if before_audio {
        return before_send(&serialized());
    }
    ambiguous(task)
}

fn redact_public(value: &str, sensitive_values: &[&str], max_chars: usize) -> String {
    let mut output = value.to_owned();
    for secret in sensitive_values.iter().filter(|s| !s.is_empty()) {
        output = output.replace(*secret, "[REDACTED]");
    }
    for marker in [
        "bearer ",
        "authorization:",
        "proxy-authorization:",
        "xi-api-key:",
        "x-api-key:",
        "api_key=",
        "api-key=",
        "api_key:",
    ] {
        let mut offset = 0;
        loop {
            let lowercase = output.to_ascii_lowercase();
            let Some(found) = lowercase[offset..].find(marker) else {
                break;
            };
            let start = offset + found + marker.len();
            let token_start = start
                + output[start..]
                    .chars()
                    .take_while(|c| c.is_whitespace() || matches!(*c, '\'' | '"'))
                    .map(char::len_utf8)
                    .sum::<usize>();
            let token_len = output[token_start..]
                .chars()
                .take_while(|c| {
                    !c.is_whitespace() && !matches!(*c, '\'' | '"' | ',' | ';' | '&' | '}' | ']')
                })
                .map(char::len_utf8)
                .sum::<usize>();
            if token_len == 0 {
                offset = token_start;
                if offset == output.len() {
                    break;
                }
                continue;
            }
            output.replace_range(token_start..token_start + token_len, "[REDACTED]");
            offset = token_start + "[REDACTED]".len();
        }
    }
    output
        .chars()
        .filter(|c| !c.is_control() || matches!(*c, '\n' | '\t'))
        .take(max_chars)
        .collect()
}

pub fn cloud_asr_provider(
    config: CloudAsrConfig,
    secrets: Arc<dyn SecretResolver>,
) -> Result<Arc<dyn RawProvider>, String> {
    match config.provider {
        CloudAsrKind::DoubaoStreamingFile => doubao::validate_endpoint(&config.endpoint)?,
        _ => validate_endpoint(&config.endpoint)?,
    }
    if config.credential_ref.trim().is_empty()
        || config.timeout_ms == 0
        || config.timeout_ms > 3_600_000
        || match config.provider {
            CloudAsrKind::OpenAiWhisper => config.model != "whisper-1",
            CloudAsrKind::ElevenLabs => !matches!(config.model.as_str(), "scribe_v1" | "scribe_v2"),
            CloudAsrKind::DoubaoStreamingFile | CloudAsrKind::DoubaoFileFlash => {
                config.model != "bigmodel"
            }
        }
    {
        return Err("settings.invalid_profile".into());
    }
    let bytes = serde_json::to_vec(&config).map_err(|_| "settings.invalid_configuration")?;
    let provider_id = match config.provider {
        CloudAsrKind::OpenAiWhisper => "openai",
        CloudAsrKind::ElevenLabs => "elevenlabs",
        CloudAsrKind::DoubaoStreamingFile => "doubao",
        CloudAsrKind::DoubaoFileFlash => "doubao_file",
    };
    let identity = if config.provider == CloudAsrKind::DoubaoStreamingFile {
        format!(
            "cloud-file-asr-v3:{provider_id}:{}:{}:{}:spacing-sentinel-v1",
            config.model,
            content_hash(&bytes),
            doubao::file_audio_recipe()
        )
    } else {
        format!(
            "cloud-file-asr-v1:{provider_id}:{}:{}",
            config.model,
            content_hash(&bytes)
        )
    };
    Ok(Arc::new(CloudAsrProvider {
        identity: format!("{identity}{PARTIAL_WORD_RESPONSE_RECIPE}"),
        config,
        secrets,
        legacy_doubao_words: false,
        partial_words: true,
    }))
}

struct CloudAsrProvider {
    config: CloudAsrConfig,
    secrets: Arc<dyn SecretResolver>,
    identity: String,
    legacy_doubao_words: bool,
    partial_words: bool,
}

// Same shape as App's LocalAsrRequest, without depending on the App crate.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AudioRequest {
    operation: String,
    audio_path: String,
    source_hash: String,
    language: String,
}
fn audio_request(bytes: &[u8]) -> Result<AudioRequest, String> {
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err("asr.invalid_request".into());
    }
    let input: AudioRequest = serde_json::from_slice(bytes).map_err(|_| "asr.invalid_request")?;
    if input.operation != "transcribe_audio"
        || input.audio_path.is_empty()
        || input.source_hash.len() != 64
        || !input.source_hash.bytes().all(|b| b.is_ascii_hexdigit())
        || input.language.is_empty()
        || input.language.len() > 64
        || !input
            .language
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err("asr.invalid_request".into());
    }
    Ok(input)
}

#[async_trait]
impl RawProvider for CloudAsrProvider {
    fn recover_recorded_response(
        &self,
        request: &[u8],
        details: &linewise_core::processing_queue::ProviderFailureDetails,
    ) -> Result<Option<Vec<u8>>, String> {
        audio_request(request)?;
        match self.config.provider {
            CloudAsrKind::DoubaoFileFlash => doubao_flash::recover_silence_receipt(details),
            _ => Ok(None),
        }
    }
    fn course_batch_policy(&self) -> Option<linewise_core::course_batches::CourseBatchPolicy> {
        // The shared queue consumes this trusted adapter capability; it never
        // branches on vendor names. Legacy websocket file mode is unchanged.
        matches!(
            self.config.provider,
            CloudAsrKind::OpenAiWhisper | CloudAsrKind::ElevenLabs | CloudAsrKind::DoubaoFileFlash
        )
        .then_some(linewise_core::course_batches::CourseBatchPolicy::TenMinuteOriginalV1)
    }
    fn identity(&self) -> &str {
        &self.identity
    }
    fn historical_response_versions(&self) -> Vec<Arc<dyn RawProvider>> {
        let mut versions: Vec<Arc<dyn RawProvider>> = Vec::new();
        if self.partial_words {
            versions.push(Arc::new(Self {
                identity: self
                    .identity
                    .strip_suffix(PARTIAL_WORD_RESPONSE_RECIPE)
                    .expect("current response recipe")
                    .into(),
                config: self.config.clone(),
                secrets: self.secrets.clone(),
                legacy_doubao_words: self.legacy_doubao_words,
                partial_words: false,
            }));
        }
        if self.config.provider != CloudAsrKind::DoubaoStreamingFile || self.legacy_doubao_words {
            return versions;
        }
        // The exact same config hash binds endpoint, model, credential reference
        // and timeout. A changed service cannot impersonate a historical recipe.
        let bytes = serde_json::to_vec(&self.config).expect("serializable ASR config");
        versions.push(Arc::new(Self {
            identity: format!(
                "cloud-file-asr-v2:doubao:{}:{}:{}",
                self.config.model,
                content_hash(&bytes),
                doubao::file_audio_recipe()
            ),
            config: self.config.clone(),
            secrets: self.secrets.clone(),
            legacy_doubao_words: true,
            partial_words: false,
        }));
        versions
    }
    async fn send(&self, task_id: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.send_detailed(task_id, request)
            .await
            .map_err(|failure| failure.error)
    }
    async fn send_detailed(
        &self,
        task_id: &str,
        request: &[u8],
    ) -> Result<Vec<u8>, ProviderFailure> {
        self.send_detailed_with_cancel(
            task_id,
            request,
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
        )
        .await
    }
    async fn send_detailed_with_cancel(
        &self,
        task_id: &str,
        request: &[u8],
        cancelled: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Vec<u8>, ProviderFailure> {
        self.send_detailed_with_context(
            task_id,
            request,
            crate::transport::ProviderExecutionContext {
                cancelled,
                progress: None,
            },
        )
        .await
    }
    async fn send_detailed_with_context(
        &self,
        task_id: &str,
        request: &[u8],
        context: crate::transport::ProviderExecutionContext,
    ) -> Result<Vec<u8>, ProviderFailure> {
        if context.cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Err(ProviderError::Cancelled.into());
        }
        let input = audio_request(request).map_err(|e| invalid(&e))?;
        let secret = self.secrets.resolve(&self.config.credential_ref)?;
        let config = self.config.clone();
        let task = task_id.to_owned();
        let interrupted = task.clone();
        let (tx, rx) = futures_channel::oneshot::channel();
        std::thread::Builder::new()
            .name("linewise-cloud-asr".into())
            .spawn(move || {
                let result = match config.provider {
                    CloudAsrKind::DoubaoStreamingFile => {
                        doubao::send_file_with_context(&config, secret, &input, &task, context)
                    }
                    CloudAsrKind::DoubaoFileFlash => {
                        let control = linewise_media::process::ProcessControl::from_shared_cancel(
                            context.cancelled,
                        );
                        let duration = linewise_media::wav::inspect(Path::new(&input.audio_path))
                            .ok()
                            .map(|info| info.duration_ms());
                        let sink = context.progress;
                        let progress = sink.map(|sink| {
                            Arc::new(move |sent, total| {
                                report_audio_upload(&*sink, sent, total, duration)
                            }) as Arc<dyn Fn(u64, u64) + Send + Sync>
                        });
                        doubao_flash::send_file_with_progress(
                            &config, secret, &input, &task, &control, progress,
                        )
                    }
                    _ => send_audio_blocking(config, secret, input, &task),
                };
                let _ = tx.send(result);
            })
            .map_err(|_| before_send("asr.worker_unavailable"))?;
        rx.await.map_err(|_| ambiguous(&interrupted))?
    }
    fn decode_response_for(&self, request: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        // File access belongs ONLY to send: saved raw remains readable after the
        // original audio/model/environment has disappeared.
        let input = audio_request(request)?;
        let subtitle = match self.config.provider {
            CloudAsrKind::OpenAiWhisper => decode_openai(raw, &input.language, self.partial_words)?,
            CloudAsrKind::ElevenLabs => decode_eleven(raw, &input.language, self.partial_words)?,
            CloudAsrKind::DoubaoFileFlash => {
                match doubao_flash::decode_silence_receipt(raw, &input.language)? {
                    Some(silence) => silence,
                    None => {
                        doubao::decode_recording_json(raw, &input.language, self.partial_words)?
                    }
                }
            }
            CloudAsrKind::DoubaoStreamingFile => {
                let secret = self.secrets.resolve(&self.config.credential_ref).ok();
                let known = secret
                    .as_ref()
                    .map(|s| vec![s.expose()])
                    .unwrap_or_default();
                doubao::decode(
                    raw,
                    &input.language,
                    &known,
                    self.legacy_doubao_words,
                    self.partial_words,
                )?
            }
        };
        linewise_core::validate::validate_subtitle(&subtitle).map_err(|_| "asr.invalid_timing")?;
        serde_json::to_vec(&subtitle).map_err(|_| "asr.invalid_response".into())
    }
    fn decode_response_for_recorded_duration(
        &self,
        request: &[u8],
        raw: &[u8],
        duration_ms: u64,
    ) -> Result<Vec<u8>, String> {
        // Existing valid bytes and all historical strict semantics stay exact.
        // A new frozen caller recipe, not this adapter, grants the projection.
        match self.decode_response_for(request, raw) {
            Ok(bytes) => return Ok(bytes),
            Err(error) if !self.partial_words => return Err(error),
            Err(error)
                if !matches!(error.as_str(), "asr.invalid_timing" | "asr.invalid_segment") =>
            {
                return Err(error);
            }
            Err(_) => {}
        }
        let input = audio_request(request)?;
        let subtitle = match self.config.provider {
            CloudAsrKind::ElevenLabs => decode_eleven_cues(raw, &input.language)?,
            CloudAsrKind::OpenAiWhisper => decode_openai_cues(raw, &input.language, true, true)?,
            CloudAsrKind::DoubaoFileFlash => {
                doubao::decode_recording_json_with_zero_width(raw, &input.language, true)?
            }
            CloudAsrKind::DoubaoStreamingFile => doubao::decode_with_zero_width(
                raw,
                &input.language,
                &[],
                self.legacy_doubao_words,
                true,
                true,
            )?,
        };
        let projection = retain_zero_width_cues_within_duration(subtitle, duration_ms)?;
        serde_json::to_vec(&projection).map_err(|_| "asr.invalid_response".into())
    }
    fn decode_response(&self, _: &[u8]) -> Result<Vec<u8>, String> {
        Err("asr.request_required".into())
    }
}

/// Explicit settings availability check only. Reuses the same input parser,
/// transport, vendor error extraction and timeout; never called by construction.
pub(crate) fn send_check_blocking(
    config: CloudAsrConfig,
    secret: Secret,
    request: &[u8],
    task: &str,
) -> Result<Vec<u8>, ProviderFailure> {
    let input = audio_request(request).map_err(|code| invalid(&code))?;
    send_audio_blocking(config, secret, input, task)
}

fn send_audio_blocking(
    config: CloudAsrConfig,
    secret: Secret,
    input: AudioRequest,
    task: &str,
) -> Result<Vec<u8>, ProviderFailure> {
    match config.provider {
        CloudAsrKind::DoubaoStreamingFile => doubao::send_file(&config, secret, &input, task),
        CloudAsrKind::DoubaoFileFlash => doubao_flash::send_file(
            &config,
            secret,
            &input,
            task,
            &linewise_media::process::ProcessControl::default(),
        ),
        _ => send_file(config, secret, input, task),
    }
}
fn report_audio_upload(
    sink: &dyn linewise_core::course_batches::StageProgressSink,
    sent: u64,
    total: u64,
    duration: Option<u64>,
) {
    use linewise_core::course_batches::*;
    let (unit, completed, total_units) = match duration.filter(|_| total > 0) {
        Some(duration) => (
            ProgressUnit::AudioMs,
            sent.saturating_mul(duration) / total,
            duration,
        ),
        None => (ProgressUnit::Bytes, sent, total),
    };
    sink.report(MeasuredStageProgress {
        stage: CourseBatchStage::Upload,
        status: if sent == total {
            StageActivity::Completed
        } else {
            StageActivity::Running
        },
        basis: ProgressBasis::WholeSource,
        unit,
        completed,
        total: Some(total_units),
        batch: None,
    });
    if sent == total {
        sink.report(MeasuredStageProgress {
            stage: CourseBatchStage::Asr,
            status: StageActivity::WaitingForProvider,
            basis: ProgressBasis::WholeSource,
            unit: ProgressUnit::AudioMs,
            completed: 0,
            total: None,
            batch: None,
        });
    }
}
fn before_send(detail: &str) -> ProviderError {
    ProviderError::NotSent {
        cause: NotSentCause::TransportBeforeSend {
            detail: detail.into(),
        },
    }
}
fn ambiguous(task: &str) -> ProviderError {
    ProviderError::Ambiguous {
        task_ref: task.into(),
    }
}

fn upload(input: &AudioRequest, kind: CloudAsrKind) -> Result<multipart::Part, ProviderError> {
    let max_file_bytes = match kind {
        CloudAsrKind::OpenAiWhisper => OPENAI_MAX_FILE_BYTES,
        CloudAsrKind::ElevenLabs => ELEVEN_MAX_FILE_BYTES,
        CloudAsrKind::DoubaoStreamingFile | CloudAsrKind::DoubaoFileFlash => {
            return Err(invalid("asr.invalid_transport"));
        }
    };
    let path = Path::new(&input.audio_path);
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mime = match extension.as_str() {
        "wav" => "audio/wav",
        "mp3" | "mpga" | "mpeg" => "audio/mpeg",
        "mp4" | "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        "ogg" => "audio/ogg",
        "webm" => "audio/webm",
        _ => return Err(invalid("asr.unsupported_audio_format")),
    };
    let mut file = File::open(path).map_err(|_| invalid("asr.audio_unavailable"))?;
    let metadata = file
        .metadata()
        .map_err(|_| invalid("asr.audio_unavailable"))?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(invalid("asr.invalid_audio"));
    }
    if metadata.len() > max_file_bytes {
        return Err(invalid("asr.file_exceeds_upload_limit"));
    }
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut count = 0u64;
    loop {
        let n = file
            .read(&mut buffer)
            .map_err(|_| invalid("asr.audio_unavailable"))?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > max_file_bytes {
            return Err(invalid("asr.file_exceeds_upload_limit"));
        }
        hash.update(&buffer[..n]);
    }
    if count != metadata.len()
        || format!("{:x}", hash.finalize()) != input.source_hash.to_ascii_lowercase()
    {
        return Err(invalid("asr.source_changed"));
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|_| invalid("asr.audio_unavailable"))?;
    // A handle-backed bounded reader; no whole-course Vec and no reopening by
    // pathname. Callers supply the already accepted immutable source envelope.
    multipart::Part::reader_with_length(file.take(count), count)
        .file_name(format!("audio.{extension}")) // Never disclose a local path/name.
        .mime_str(mime)
        .map_err(|_| invalid("asr.unsupported_audio_format"))
}
fn send_file(
    config: CloudAsrConfig,
    secret: Secret,
    input: AudioRequest,
    task: &str,
) -> Result<Vec<u8>, ProviderFailure> {
    let part = upload(&input, config.provider)?;
    let language = input
        .language
        .split('-')
        .next()
        .unwrap_or(&input.language)
        .to_ascii_lowercase();
    let form = multipart::Form::new().part("file", part);
    let form = match config.provider {
        CloudAsrKind::OpenAiWhisper => form
            .text("model", config.model)
            .text("response_format", "verbose_json")
            .text("timestamp_granularities[]", "word")
            .text("timestamp_granularities[]", "segment")
            .text("language", language),
        CloudAsrKind::ElevenLabs => form
            .text("model_id", config.model)
            .text("timestamps_granularity", "word")
            .text("tag_audio_events", "false")
            .text("diarize", "false")
            .text("webhook", "false")
            .text("language_code", language),
        CloudAsrKind::DoubaoStreamingFile | CloudAsrKind::DoubaoFileFlash => {
            return Err(invalid("asr.invalid_transport").into());
        }
    };
    let client = Client::builder()
        .redirect(Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_millis(config.timeout_ms.min(30_000)))
        .timeout(Duration::from_millis(config.timeout_ms))
        .build()
        .map_err(|_| before_send("asr.transport_unavailable"))?;
    let builder = client.post(&config.endpoint).multipart(form);
    let builder = match config.provider {
        CloudAsrKind::OpenAiWhisper => builder.bearer_auth(secret.expose()),
        CloudAsrKind::ElevenLabs => builder.header("xi-api-key", secret.expose()),
        CloudAsrKind::DoubaoStreamingFile | CloudAsrKind::DoubaoFileFlash => {
            return Err(invalid("asr.invalid_transport").into());
        }
    };
    let request = builder
        .build()
        .map_err(|_| invalid("asr.invalid_credential_or_request"))?;
    let response = client.execute(request).map_err(|e| {
        if e.is_connect() {
            before_send("asr.connection_failed")
        } else {
            ambiguous(task)
        }
    })?;
    let status = response.status().as_u16();
    let retry_after = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .map(|n| n.saturating_mul(1000));
    let error_headers = ErrorResponseHeaders::capture(|name| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
    });
    let mut raw = Vec::new();
    response
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|_| ambiguous(task))?;
    if raw.len() as u64 > MAX_RESPONSE_BYTES {
        return Err(ambiguous(task).into());
    }
    if !(200..300).contains(&status) || error_headers.reports_failure() {
        let detail = extract_error_with_headers(status, &raw, &error_headers, &[secret.expose()]);
        let error = classify_http_failure(status, &raw, &detail, retry_after, task, false);
        return Err(ProviderFailure {
            error,
            details: Some(Box::new(detail)),
        });
    }
    // A successful HTTP body is returned even if JSON/timing is invalid. Only
    // decode_response_for inspects it AFTER the executor's raw transaction.
    Ok(raw)
}

fn millis(value: f64) -> Result<u64, String> {
    if !value.is_finite() || !(0.0..=14400.0).contains(&value) {
        return Err("asr.invalid_timing".into());
    }
    Ok((value * 1000.0).round() as u64)
}
fn primary(value: &str) -> &str {
    value.split('-').next().unwrap_or(value)
}
fn language(actual: &str, requested: &str) -> Result<String, String> {
    // Whisper verbose_json names languages; Scribe reports ISO-639-1/3 codes.
    // Normalize recognized aliases, never relabel a mismatching detection with
    // the requested language. Other already-standard codes stay authoritative.
    let lower = actual.to_ascii_lowercase();
    let code = match lower.as_str() {
        "english" | "eng" => "en",
        "chinese" | "zho" | "cmn" | "chi" => "zh",
        "japanese" | "jpn" => "ja",
        "korean" | "kor" => "ko",
        "french" | "fra" | "fre" => "fr",
        "german" | "deu" | "ger" => "de",
        "spanish" | "spa" => "es",
        "portuguese" | "por" => "pt",
        "russian" | "rus" => "ru",
        "italian" | "ita" => "it",
        "arabic" | "ara" => "ar",
        "hindi" | "hin" => "hi",
        "dutch" | "nld" | "dut" => "nl",
        "turkish" | "tur" => "tr",
        "vietnamese" | "vie" => "vi",
        "indonesian" | "ind" => "id",
        "thai" | "tha" => "th",
        "polish" | "pol" => "pl",
        "ukrainian" | "ukr" => "uk",
        "cantonese" | "yue" => "yue",
        other
            if (2..=3).contains(&other.len()) && other.bytes().all(|b| b.is_ascii_lowercase()) =>
        {
            other
        }
        _ => return Err("asr.unsupported_response_language".into()),
    };
    if code != primary(requested).to_ascii_lowercase() {
        return Err("asr.language_mismatch".into());
    }
    Ok(requested.to_owned())
}
#[derive(Deserialize)]
struct OpenAiResponse {
    language: String,
    #[serde(default)]
    text: Option<String>,
    segments: Vec<Segment>,
    #[serde(default)]
    words: Vec<Word>,
}
#[derive(Deserialize)]
struct Segment {
    start: f64,
    end: f64,
    text: String,
}
#[derive(Deserialize)]
struct Word {
    start: f64,
    end: f64,
    word: String,
}
fn project_words(
    start_ms: u64,
    end_ms: u64,
    words: impl IntoIterator<Item = Option<WordSpan>>,
    partial: bool,
) -> Vec<WordSpan> {
    if partial {
        linewise_core::timing::reliable_word_evidence_within_cue(start_ms, end_ms, words)
    } else {
        word_evidence_within_cue(start_ms, end_ms, words)
    }
}
fn decode_openai(raw: &[u8], requested: &str, partial: bool) -> Result<Subtitle, String> {
    decode_openai_cues(raw, requested, partial, false)
}
fn decode_openai_cues(
    raw: &[u8],
    requested: &str,
    partial: bool,
    allow_zero_width: bool,
) -> Result<Subtitle, String> {
    let response: OpenAiResponse =
        serde_json::from_slice(raw).map_err(|_| "asr.invalid_response")?;
    let lang = language(&response.language, requested)?;
    let mut cues = Vec::new();
    for (index, segment) in response.segments.into_iter().enumerate() {
        let start_ms = millis(segment.start)?;
        let end_ms = millis(segment.end)?;
        if start_ms > end_ms
            || (!allow_zero_width && start_ms == end_ms)
            || segment.text.trim().is_empty()
        {
            return Err("asr.invalid_segment".into());
        }
        let words = project_words(
            start_ms,
            end_ms,
            response.words.iter().filter_map(|word| {
                // This endpoint returns one global list; only the overlapping
                // entries belong to this independently timed segment.
                if word.start >= segment.end || word.end <= segment.start {
                    return None;
                }
                Some((|| {
                    if word.word.trim().is_empty() {
                        return None;
                    }
                    Some(WordSpan {
                        start_ms: millis(word.start).ok()?,
                        end_ms: millis(word.end).ok()?,
                        text: word.word.clone(),
                        confidence: None,
                    })
                })())
            }),
            partial,
        );
        cues.push(SubtitleCue {
            id: index as u64,
            start_ms,
            end_ms,
            end_estimated: false,
            text: segment.text,
            words,
        });
    }
    if cues.is_empty() && !(response.text.as_deref() == Some("") && response.words.is_empty()) {
        return Err("asr.empty_response".into());
    }
    Ok(Subtitle { cues, lang })
}

#[derive(Deserialize)]
struct ElevenResponse {
    language_code: String,
    text: String,
    words: Vec<ElevenWord>,
}
#[derive(Deserialize)]
struct ElevenWord {
    text: String,
    start: f64,
    end: f64,
    #[serde(rename = "type")]
    kind: String,
}
fn decode_eleven(raw: &[u8], requested: &str, partial: bool) -> Result<Subtitle, String> {
    let subtitle = decode_eleven_cues(raw, requested)?;
    let cues = coarsen_zero_duration_word_cues(subtitle.cues, partial)?;
    Ok(Subtitle {
        cues,
        lang: subtitle.lang,
    })
}
fn decode_eleven_cues(raw: &[u8], requested: &str) -> Result<Subtitle, String> {
    let response: ElevenResponse =
        serde_json::from_slice(raw).map_err(|_| "asr.invalid_response")?;
    let lang = language(&response.language_code, requested)?;
    // A complete, self-consistent empty original is not a decoding error.
    if response.text.is_empty() && response.words.is_empty() {
        return Ok(Subtitle { cues: vec![], lang });
    }
    let mut cues: Vec<SubtitleCue> = Vec::new();
    let mut leading = String::new();
    for (index, word) in response.words.into_iter().enumerate() {
        if word.kind == "spacing" {
            if !word.text.chars().all(char::is_whitespace) {
                return Err("asr.invalid_spacing".into());
            }
            if let Some(cue) = cues.last_mut() {
                cue.text.push_str(&word.text);
            } else {
                leading.push_str(&word.text);
            }
            continue;
        }
        // Audio-event tags were explicitly disabled; do not turn a newly
        // introduced event type into spoken words or fabricated timing.
        if word.kind != "word" || word.text.trim().is_empty() {
            return Err("asr.unsupported_word_type".into());
        }
        let start_ms = millis(word.start)?;
        let end_ms = millis(word.end)?;
        if word.start > word.end {
            return Err("asr.invalid_timing".into());
        }
        let text = format!("{}{}", std::mem::take(&mut leading), word.text);
        cues.push(SubtitleCue {
            id: index as u64,
            start_ms,
            end_ms,
            end_estimated: false,
            text,
            words: vec![WordSpan {
                start_ms,
                end_ms,
                text: word.text,
                confidence: None,
            }],
        });
    }
    if cues.is_empty()
        || cues.iter().map(|cue| cue.text.as_str()).collect::<String>() != response.text
    {
        return Err("asr.transcript_evidence_mismatch".into());
    }
    Ok(Subtitle { cues, lang })
}

/// A zero-length word has no usable word clock. Only real, monotonic words on
/// both sides can bound a coarse cue. Keep exact text/spacing and never invent
/// a duration for the zero. The old response recipe removes the whole range's
/// word evidence; the new partial recipe retains usable neighboring words.
fn coarsen_zero_duration_word_cues(
    cues: Vec<SubtitleCue>,
    partial: bool,
) -> Result<Vec<SubtitleCue>, String> {
    if cues.iter().all(|cue| cue.start_ms < cue.end_ms) {
        return Ok(cues); // Preserve every previously valid response byte.
    }
    if cues
        .windows(2)
        .any(|pair| pair[1].start_ms < pair[0].end_ms)
    {
        return Err("asr.invalid_timing".into());
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut cursor = 0;
    while cursor < cues.len() {
        if cues[cursor].start_ms < cues[cursor].end_ms {
            cursor += 1;
            continue;
        }
        let first = cursor;
        while cursor < cues.len() && cues[cursor].start_ms == cues[cursor].end_ms {
            cursor += 1;
        }
        if first == 0 || cursor == cues.len() {
            return Err("asr.invalid_timing".into());
        }
        let left = first - 1;
        // Consecutive zero groups can share a reliable word. Consume that word
        // once by merging the ranges, rather than emitting overlapping cues.
        if let Some(last) = ranges.last_mut().filter(|last| left <= last.1) {
            last.1 = cursor;
        } else {
            ranges.push((left, cursor));
        }
    }
    let mut output = Vec::with_capacity(cues.len());
    let mut input = cues.into_iter();
    let mut index = 0;
    for (first, last) in ranges {
        while index < first {
            output.extend(input.next());
            index += 1;
        }
        let mut coarse = input.next().ok_or("asr.invalid_timing")?;
        index += 1;
        while index <= last {
            let next = input.next().ok_or("asr.invalid_timing")?;
            coarse.end_ms = next.end_ms;
            coarse.text.push_str(&next.text);
            coarse.words.extend(next.words);
            index += 1;
        }
        coarse.words = project_words(
            coarse.start_ms,
            coarse.end_ms,
            coarse.words.into_iter().map(Some),
            partial,
        );
        output.push(coarse);
    }
    output.extend(input);
    Ok(output)
}

#[cfg(test)]
mod vendor_error_tests {
    use super::*;
    use crate::{ProviderRetryPolicy, RetryClass};

    fn headers(values: &[(&str, &str)]) -> ErrorResponseHeaders {
        ErrorResponseHeaders::capture(|name| {
            values
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| *value)
        })
    }

    #[test]
    fn header_protocol_is_authoritative_and_empty_body_is_not_success() {
        let headers = headers(&[
            ("X-Api-Status-Code", "45000010"),
            ("X-Api-Message", "Invalid key synthetic-secret"),
            ("X-Tt-Logid", "original-log-id"),
        ]);
        assert!(headers.reports_failure());
        for raw in [
            b"".as_slice(),
            br#"{"header":{"code":55000031,"message":"wrong fallback","reqid":"body-id"}}"#
                .as_slice(),
        ] {
            let details = extract_error_with_headers(200, raw, &headers, &["synthetic-secret"]);
            assert_eq!(details.http_status, Some(200));
            assert_eq!(details.vendor_code.as_deref(), Some("45000010"));
            assert_eq!(details.message, "Invalid key [REDACTED]");
            assert_eq!(details.request_id.as_deref(), Some("original-log-id"));
        }
    }

    #[test]
    fn nested_file_header_and_body_or_message_ids_are_preserved() {
        let details = extract_cloud_asr_error(
            400,
            br#"{"header":{"code":45000000,"message":"invalid JSON","reqid":"file-req"}}"#,
            None,
            &[],
        );
        assert_eq!(details.vendor_code.as_deref(), Some("45000000"));
        assert_eq!(details.message, "invalid JSON");
        assert_eq!(details.request_id.as_deref(), Some("file-req"));
        for (raw, expected) in [
            (
                br#"{"error":{"code":"1234","message":"network failure","error_id":"glm-error"}}"#
                    .as_slice(),
                "glm-error",
            ),
            (
                br#"{"error":{"message":"Authentication Fails (request_id: ds-original)"}}"#
                    .as_slice(),
                "ds-original",
            ),
            (
                br#"{"error":{"message":"failure; Request ID: ark-original"}}"#.as_slice(),
                "ark-original",
            ),
        ] {
            assert_eq!(
                extract_cloud_asr_error(401, raw, None, &[])
                    .request_id
                    .as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn public_request_headers_cover_kimi_deepseek_and_voice_without_fabrication() {
        for name in [
            "Msh-Request-Id",
            "x-ds-trace-id",
            "X-Tt-Logid",
            "X-Request-Id",
            "xi-request-id",
        ] {
            let headers = headers(&[(name, "real-id")]);
            assert_eq!(
                extract_error_with_headers(401, b"Authentication Fails (governor)", &headers, &[])
                    .request_id
                    .as_deref(),
                Some("real-id")
            );
        }
        let absent = extract_cloud_asr_error(402, b"Insufficient balance", None, &[]);
        assert_eq!(absent.vendor_code, None);
        assert_eq!(absent.request_id, None);
        assert_eq!(absent.message, "Insufficient balance");
    }

    #[test]
    fn quota_and_subscription_codes_never_enter_429_backoff() {
        for code in [
            "1113",
            "1308",
            "1309",
            "1310",
            "1314",
            "1315",
            "1316",
            "1317",
            "1318",
            "1319",
            "1320",
            "1321",
            "QuotaExceeded",
            "QuotaExceeded.AgentPlanQuotaExceeded",
            "AccountQuotaExceeded",
            "SetLimitExceeded",
            "ModelAccountTpdRateLimitExceeded",
            "exceeded_current_quota_error",
            "insufficient_quota",
            "quota_exceeded",
        ] {
            let raw = serde_json::to_vec(&serde_json::json!({"error":{"code":code,"message":"original reason; next_flush_time=tomorrow"}})).unwrap();
            let details = extract_cloud_asr_error(429, &raw, None, &[]);
            let error = classify_http_failure(429, &raw, &details, Some(1000), "original", false);
            assert_eq!(
                ProviderRetryPolicy::default().classify(&error),
                RetryClass::NoRetry,
                "{code}"
            );
            assert_eq!(details.vendor_code.as_deref(), Some(code));
            assert_eq!(details.message, "original reason; next_flush_time=tomorrow");
        }
    }

    #[test]
    fn explicit_error_type_is_used_for_retry_when_code_is_different() {
        let raw = br#"{"error":{"code":"vendor-original-code","type":"exceeded_current_quota_error","message":"quota"}}"#;
        let details = extract_cloud_asr_error(429, raw, None, &[]);
        assert_eq!(details.vendor_code.as_deref(), Some("vendor-original-code"));
        assert!(matches!(
            classify_http_failure(429, raw, &details, None, "original", false),
            ProviderError::RejectedPermanent { code: 429, .. }
        ));
        // Message prose is display evidence, never an account/quota classifier.
        let raw = br#"{"error":{"code":"1302","message":"the literal words insufficient_quota are not a code"}}"#;
        let details = extract_cloud_asr_error(429, raw, None, &[]);
        assert!(matches!(
            classify_http_failure(429, raw, &details, Some(2000), "original", false),
            ProviderError::RateLimited {
                retry_after: Some(2000)
            }
        ));
    }

    #[test]
    fn rate_and_busy_429_remain_backoff_but_post_unknowns_and_remote_499_do_not() {
        for code in [
            "1302",
            "1305",
            "engine_overloaded_error",
            "rate_limit_reached_error",
            "RateLimitExceeded.EndpointTPMExceeded",
            "ServerOverloaded",
        ] {
            let raw = serde_json::to_vec(
                &serde_json::json!({"error":{"code":code,"message":"rate or busy"}}),
            )
            .unwrap();
            let details = extract_cloud_asr_error(429, &raw, None, &[]);
            assert!(matches!(
                classify_http_failure(429, &raw, &details, None, "original", false),
                ProviderError::RateLimited { retry_after: None }
            ));
        }
        for status in [408, 499, 500, 502, 503, 504] {
            let raw =
                br#"{"error":{"code":"QuotaExceeded","message":"request may have executed"}}"#;
            let details = extract_cloud_asr_error(status, raw, None, &[]);
            assert_eq!(
                classify_http_failure(status, raw, &details, None, "original", false),
                ambiguous("original")
            );
        }
        let details = extract_cloud_asr_error(503, b"Unavailable", None, &[]);
        assert!(matches!(
            classify_http_failure(503, b"Unavailable", &details, None, "original", true),
            ProviderError::Unavailable { .. }
        ));
        let details = extract_cloud_asr_error(499, b"RequestCanceled", None, &[]);
        assert_eq!(
            classify_http_failure(499, b"RequestCanceled", &details, None, "original", true),
            ambiguous("original")
        );
    }

    #[test]
    fn async_pending_headers_are_not_errors_and_voice_terminal_codes_keep_send_evidence() {
        for code in ["20000000", "20000001", "20000002"] {
            assert!(!headers(&[("x-api-status-code", code)]).reports_failure());
        }
        for (code, permanent) in [("20000003", true), ("45000002", true), ("55000031", false)] {
            let headers = headers(&[("x-api-status-code", code)]);
            let details = extract_error_with_headers(200, b"", &headers, &[]);
            let error = classify_http_failure(200, b"", &details, None, "original", false);
            if permanent {
                assert!(matches!(
                    error,
                    ProviderError::RejectedPermanent { code: 200, .. }
                ));
            } else {
                assert_eq!(error, ambiguous("original"));
            }
        }
    }
}
