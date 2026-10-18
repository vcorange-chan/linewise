//! Direct BYOK file transcription. The send boundary returns exact wire bytes;
//! decoding is a separate, replayable operation after the executor stores them.
//! No redirects, transport retries, model probes, or automatic provider fallback.
use crate::{
    config::{invalid, Secret, SecretResolver},
    http::validate_endpoint,
    transport::{ProviderFailure, RawProvider},
    NotSentCause, ProviderError,
};
use async_trait::async_trait;
use linewise_core::{
    cachekey::content_hash,
    subtitle::{Subtitle, SubtitleCue},
    timing::WordSpan,
};
use reqwest::{
    blocking::{multipart, Client},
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
mod doubao;

// Decimal limits from the official file-transcription capability pages.
// ElevenLabs documents 3 GB / 10 hours standard mode (the endpoint reference
// also mentions 5 GB; use the smaller documented bound). App's A-class duration
// guard is still four hours. OpenAI larger files need explicit shared chunking.
const OPENAI_MAX_FILE_BYTES: u64 = 25_000_000;
const ELEVEN_MAX_FILE_BYTES: u64 = 3_000_000_000;
const MAX_RESPONSE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_REQUEST_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudAsrKind {
    OpenAiWhisper,
    ElevenLabs,
    DoubaoStreamingFile,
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
    pub transport: &'static str,
    pub max_file_bytes: Option<u64>,
    pub notice: &'static str,
}
pub fn cloud_asr_presets() -> Vec<CloudAsrPreset> {
    vec![
        CloudAsrPreset { provider_id: "openai", provider: CloudAsrKind::OpenAiWhisper, label: "OpenAI Whisper", endpoint: "https://api.openai.com/v1/audio/transcriptions", model: "whisper-1", transport: "multipart_file", max_file_bytes: Some(OPENAI_MAX_FILE_BYTES), notice: "录音文件直传；最大 25 MB。" },
        CloudAsrPreset { provider_id: "elevenlabs", provider: CloudAsrKind::ElevenLabs, label: "ElevenLabs Scribe", endpoint: "https://api.elevenlabs.io/v1/speech-to-text", model: "scribe_v2", transport: "multipart_file", max_file_bytes: Some(ELEVEN_MAX_FILE_BYTES), notice: "录音文件直传；采用官方较小限制 3 GB。" },
        CloudAsrPreset { provider_id: "elevenlabs", provider: CloudAsrKind::ElevenLabs, label: "ElevenLabs Scribe v1", endpoint: "https://api.elevenlabs.io/v1/speech-to-text", model: "scribe_v1", transport: "multipart_file", max_file_bytes: Some(ELEVEN_MAX_FILE_BYTES), notice: "Scribe v1 录音文件直传；最大 3 GB。" },
        CloudAsrPreset { provider_id: "doubao", provider: CloudAsrKind::DoubaoStreamingFile, label: "豆包·本地文件流式识别", endpoint: "wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_async", model: "bigmodel", transport: "paced_websocket_file", max_file_bytes: None, notice: "16 kHz PCM16 WAV 本地文件分包直传；使用豆包流式语音识别 2.0，并非录音文件极速版 HTTP。" },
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
    let json: Option<Value> = serde_json::from_slice(raw).ok();
    let detail = json
        .as_ref()
        .and_then(|v| v.get("error").or_else(|| v.get("detail")))
        .or(json.as_ref());
    let scalar = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let field = |names: &[&str]| -> Option<String> {
        names
            .iter()
            .find_map(|key| detail.and_then(|v| v.get(*key)).and_then(scalar))
    };
    let vendor_code =
        field(&["code", "status", "type"]).map(|s| redact_public(&s, sensitive_values, 256));
    let message = field(&["message", "error_description", "error"])
        .or_else(|| detail.and_then(scalar))
        .or_else(|| {
            json.is_none()
                .then(|| String::from_utf8_lossy(raw).into_owned())
        })
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("HTTP {http_status}"));
    let request_id = header_request_id
        .map(str::to_owned)
        .or_else(|| field(&["request_id", "requestId"]))
        .or_else(|| {
            json.as_ref()
                .and_then(|v| v.get("request_id"))
                .and_then(scalar)
        })
        .map(|s| redact_public(&s, sensitive_values, 256));
    CloudAsrErrorDetails {
        http_status,
        vendor_code,
        message: redact_public(&message, sensitive_values, 4096),
        request_id,
    }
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
            CloudAsrKind::DoubaoStreamingFile => config.model != "bigmodel",
        }
    {
        return Err("settings.invalid_profile".into());
    }
    let bytes = serde_json::to_vec(&config).map_err(|_| "settings.invalid_configuration")?;
    let provider_id = match config.provider {
        CloudAsrKind::OpenAiWhisper => "openai",
        CloudAsrKind::ElevenLabs => "elevenlabs",
        CloudAsrKind::DoubaoStreamingFile => "doubao",
    };
    Ok(Arc::new(CloudAsrProvider {
        identity: format!(
            "cloud-file-asr-v1:{provider_id}:{}:{}",
            config.model,
            content_hash(&bytes)
        ),
        config,
        secrets,
    }))
}

struct CloudAsrProvider {
    config: CloudAsrConfig,
    secrets: Arc<dyn SecretResolver>,
    identity: String,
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
    fn identity(&self) -> &str {
        &self.identity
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
                        doubao::send_file(&config, secret, &input, &task)
                            .map_err(ProviderFailure::from)
                    }
                    _ => send_file(config, secret, input, &task),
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
            CloudAsrKind::OpenAiWhisper => decode_openai(raw, &input.language)?,
            CloudAsrKind::ElevenLabs => decode_eleven(raw, &input.language)?,
            CloudAsrKind::DoubaoStreamingFile => {
                let secret = self.secrets.resolve(&self.config.credential_ref).ok();
                let known = secret
                    .as_ref()
                    .map(|s| vec![s.expose()])
                    .unwrap_or_default();
                doubao::decode(raw, &input.language, &known)?
            }
        };
        linewise_core::validate::validate_subtitle(&subtitle).map_err(|_| "asr.invalid_timing")?;
        serde_json::to_vec(&subtitle).map_err(|_| "asr.invalid_response".into())
    }
    fn decode_response(&self, _: &[u8]) -> Result<Vec<u8>, String> {
        Err("asr.request_required".into())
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
        CloudAsrKind::DoubaoStreamingFile => return Err(invalid("asr.invalid_transport")),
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
        CloudAsrKind::DoubaoStreamingFile => return Err(invalid("asr.invalid_transport").into()),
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
        CloudAsrKind::DoubaoStreamingFile => return Err(invalid("asr.invalid_transport").into()),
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
    let request_id = [
        "x-request-id",
        "request-id",
        "xi-request-id",
        "x-correlation-id",
    ]
    .iter()
    .find_map(|name| response.headers().get(*name).and_then(|v| v.to_str().ok()))
    .map(str::to_owned);
    let mut raw = Vec::new();
    response
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|_| ambiguous(task))?;
    if raw.len() as u64 > MAX_RESPONSE_BYTES {
        return Err(ambiguous(task).into());
    }
    if !(200..300).contains(&status) {
        let detail =
            extract_cloud_asr_error(status, &raw, request_id.as_deref(), &[secret.expose()]);
        let error = if status == 429 {
            ProviderError::RateLimited { retry_after }
        } else if (400..500).contains(&status) && status != 408 {
            ProviderError::RejectedPermanent {
                code: u32::from(status),
                detail: serde_json::to_string(&detail).unwrap_or_else(|_| format!("HTTP {status}")),
            }
        } else {
            ambiguous(task)
        };
        return Err(ProviderFailure {
            error,
            details: Some(detail),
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
fn decode_openai(raw: &[u8], requested: &str) -> Result<Subtitle, String> {
    let response: OpenAiResponse =
        serde_json::from_slice(raw).map_err(|_| "asr.invalid_response")?;
    let lang = language(&response.language, requested)?;
    let mut cues = Vec::new();
    for (index, segment) in response.segments.into_iter().enumerate() {
        let start_ms = millis(segment.start)?;
        let end_ms = millis(segment.end)?;
        if start_ms >= end_ms || segment.text.trim().is_empty() {
            return Err("asr.invalid_segment".into());
        }
        let mut words = Vec::new();
        let mut previous = start_ms;
        for word in &response.words {
            if word.start >= segment.end || word.end <= segment.start {
                continue;
            }
            let pair =
                millis(word.start).and_then(|start| millis(word.end).map(|end| (start, end)));
            if let Ok((start, end)) = pair {
                if start >= previous
                    && start < end
                    && start >= start_ms
                    && end <= end_ms
                    && !word.word.trim().is_empty()
                {
                    words.push(WordSpan {
                        start_ms: start,
                        end_ms: end,
                        text: word.word.clone(),
                        confidence: None,
                    });
                    previous = end;
                    continue;
                }
            }
            // Valid segment survives an unreliable word list, as with local
            // ASR. No invented timestamps or numeric confidence are emitted.
            words.clear();
            break;
        }
        cues.push(SubtitleCue {
            id: index as u64,
            start_ms,
            end_ms,
            end_estimated: false,
            text: segment.text,
            words,
        });
    }
    if cues.is_empty() {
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
fn decode_eleven(raw: &[u8], requested: &str) -> Result<Subtitle, String> {
    let response: ElevenResponse =
        serde_json::from_slice(raw).map_err(|_| "asr.invalid_response")?;
    let lang = language(&response.language_code, requested)?;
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
        if start_ms >= end_ms {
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
