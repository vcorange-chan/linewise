//! Native BYOK dictation. One actor owns one socket; no reconnect or audio replay.
//! The current adapter is ElevenLabs manual-commit PCM16, 16 kHz mono:
//! https://elevenlabs.io/docs/api-reference/speech-to-text/v-1-speech-to-text-realtime
//! Other provider kinds are configuration boundaries, not advertised adapters.
use crate::config::SecretResolver;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    io,
    net::{Shutdown, TcpStream, ToSocketAddrs},
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tungstenite::{
    Error as WsError, Message,
    client::IntoClientRequest,
    handshake::{HandshakeError, client::ClientHandshake},
    http::{Uri, header::HeaderValue},
    protocol::WebSocketConfig,
    stream::MaybeTlsStream,
};

const QUEUED_CHUNKS: usize = 64;
const MAX_CHUNK_BYTES: usize = 32_000;
const MAX_MESSAGE_BYTES: usize = 256 * 1024;
const MAX_TEXT_BYTES: usize = 64 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const FINAL_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RealtimeAsrKind {
    OpenAi,
    ElevenLabs,
    Doubao,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RealtimeAsrConfig {
    pub provider: RealtimeAsrKind,
    pub endpoint: String,
    pub model: String,
    pub credential_ref: String,
    pub resource_id: Option<String>,
    pub sample_rate_hz: u32,
}

/// Offline capability catalog. Only implemented adapters are selectable.
pub fn realtime_asr_presets() -> Vec<Value> {
    vec![json!({
        "provider": "eleven_labs",
        "provider_id": "elevenlabs",
        "label": "ElevenLabs 实时听写",
        "endpoint": "wss://api.elevenlabs.io/v1/speech-to-text/realtime",
        "model": "scribe_v2_realtime",
        "transport": "websocket",
        "sample_rate_hz": 16000,
        "commit_strategy": "manual",
        "credential_fields": ["api_key"],
        "notice": "边说边显示草稿，停止录音后确认最终文字；不会自动提交答案。"
    })]
}

/// Configuration validation never resolves a key or probes the service.
pub fn validate_config(config: &RealtimeAsrConfig) -> Result<(), String> {
    endpoint_uri(config).map(|_| ())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealtimeAsrEvent {
    pub seq: u64,
    #[serde(flatten)]
    pub event: RealtimeAsrEventKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RealtimeAsrEventKind {
    DraftReplace { text: String },
    Completed { text: String },
    Failed { code: String, message: String },
}

enum Command {
    Audio(Vec<u8>),
    Finish,
}

struct State {
    accepting: bool,
    cancelled: bool,
    terminal: bool,
    audio_received: bool,
    next_seq: u64,
    events: VecDeque<RealtimeAsrEvent>,
}
struct Shared {
    state: Mutex<State>,
    socket: Mutex<Option<TcpStream>>,
}

pub struct RealtimeAsrSession {
    commands: mpsc::SyncSender<Command>,
    shared: Arc<Shared>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

pub fn connect(
    config: RealtimeAsrConfig,
    secrets: Arc<dyn SecretResolver>,
) -> Result<RealtimeAsrSession, String> {
    RealtimeAsrSession::connect(config, secrets)
}

impl RealtimeAsrSession {
    /// Starts one connection attempt. Connection failures arrive as Failed;
    /// microphone admission remains bounded while that attempt is in flight.
    pub fn connect(
        config: RealtimeAsrConfig,
        secrets: Arc<dyn SecretResolver>,
    ) -> Result<Self, String> {
        validate_config(&config)?;
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                accepting: true,
                cancelled: false,
                terminal: false,
                audio_received: false,
                next_seq: 1,
                events: VecDeque::new(),
            }),
            socket: Mutex::new(None),
        });
        let (commands, receiver) = mpsc::sync_channel(QUEUED_CHUNKS);
        let actor_shared = shared.clone();
        let worker = thread::Builder::new()
            .name("linewise-live-asr".into())
            .spawn(move || {
                let failure = run(config, secrets, receiver, &actor_shared);
                if let Err(error) = failure {
                    actor_shared.emit(RealtimeAsrEventKind::Failed {
                        code: error.code,
                        message: error.message,
                    });
                }
                if let Ok(mut socket) = actor_shared.socket.lock() {
                    if let Some(socket) = socket.take() {
                        let _ = socket.shutdown(Shutdown::Both);
                    }
                }
            })
            .map_err(|_| "asr.worker_unavailable".to_string())?;
        Ok(Self {
            commands,
            shared,
            worker: Mutex::new(Some(worker)),
        })
    }

    /// PCM16 little-endian mono. Full queues return an error, never success
    /// after dropping audio. The caller still owns its recording on failure.
    pub fn append_pcm(&self, pcm: Vec<u8>) -> Result<(), String> {
        if pcm.is_empty() || pcm.len() > MAX_CHUNK_BYTES || !pcm.len().is_multiple_of(2) {
            return Err("asr.invalid_audio".into());
        }
        let mut state = self
            .shared
            .state
            .lock()
            .map_err(|_| "asr.session_unavailable")?;
        if !state.accepting {
            return Err("asr.input_finished".into());
        }
        self.commands
            .try_send(Command::Audio(pcm))
            .map_err(queue_error)?;
        state.audio_received = true;
        Ok(())
    }

    /// Stops input and requests the provider's final transcript. It does not
    /// submit or score the answer and is distinct from cancelling the session.
    pub fn finish_input(&self) -> Result<(), String> {
        let mut state = self
            .shared
            .state
            .lock()
            .map_err(|_| "asr.session_unavailable")?;
        if !state.accepting {
            return Err("asr.input_finished".into());
        }
        if !state.audio_received {
            return Err("asr.empty_audio".into());
        }
        self.commands
            .try_send(Command::Finish)
            .map_err(queue_error)?;
        state.accepting = false;
        Ok(())
    }

    /// Invalidates pending drafts before shutting down IO. Only wait_closed
    /// joins the actor and proves its exit; cancel's return is not that proof.
    pub fn cancel(&self) -> Result<(), String> {
        {
            let mut state = self
                .shared
                .state
                .lock()
                .map_err(|_| "asr.session_unavailable")?;
            if !state.terminal {
                state.cancelled = true;
                state.accepting = false;
                state.terminal = true;
                state.events.clear();
                let seq = state.next_seq;
                state.next_seq += 1;
                state.events.push_back(RealtimeAsrEvent {
                    seq,
                    event: RealtimeAsrEventKind::Failed {
                        code: "asr.cancelled".into(),
                        message: "录音会话已取消。".into(),
                    },
                });
            }
        }
        let socket = self
            .shared
            .socket
            .lock()
            .map_err(|_| "asr.session_unavailable")?;
        if let Some(socket) = socket.as_ref() {
            let _ = socket.shutdown(Shutdown::Both);
        }
        Ok(())
    }

    pub fn drain_events(&self) -> Result<Vec<RealtimeAsrEvent>, String> {
        let mut state = self
            .shared
            .state
            .lock()
            .map_err(|_| "asr.session_unavailable")?;
        Ok(state.events.drain(..).collect())
    }

    /// Ok means the actual actor was joined, not that transcription succeeded.
    /// The final event describes the latter. Concurrent waiters serialize here.
    pub fn wait_closed(&self) -> Result<(), String> {
        let mut worker = self.worker.lock().map_err(|_| "asr.session_unavailable")?;
        if let Some(worker) = worker.take() {
            worker.join().map_err(|_| "asr.worker_failed")?;
        }
        Ok(())
    }
}

impl Drop for RealtimeAsrSession {
    fn drop(&mut self) {
        let _ = self.cancel();
        let _ = self.wait_closed();
    }
}

fn queue_error(error: mpsc::TrySendError<Command>) -> String {
    match error {
        mpsc::TrySendError::Full(_) => "asr.audio_queue_full",
        mpsc::TrySendError::Disconnected(_) => "asr.session_closed",
    }
    .into()
}

impl Shared {
    fn cancelled(&self) -> bool {
        self.state.lock().map_or(true, |state| state.cancelled)
    }
    fn emit(&self, event: RealtimeAsrEventKind) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.cancelled || state.terminal {
            return;
        }
        let terminal = !matches!(&event, RealtimeAsrEventKind::DraftReplace { .. });
        // Every draft is a full replacement, so retain just the newest pending
        // draft rather than growing memory while the UI is not polling.
        if matches!(
            &event,
            RealtimeAsrEventKind::DraftReplace { .. } | RealtimeAsrEventKind::Completed { .. }
        ) && matches!(
            state.events.back().map(|e| &e.event),
            Some(RealtimeAsrEventKind::DraftReplace { .. })
        ) {
            state.events.pop_back();
        }
        let seq = state.next_seq;
        state.next_seq += 1;
        state.events.push_back(RealtimeAsrEvent { seq, event });
        if terminal {
            state.terminal = true;
            state.accepting = false;
        }
    }
}

fn endpoint_uri(config: &RealtimeAsrConfig) -> Result<Uri, String> {
    if config.provider != RealtimeAsrKind::ElevenLabs {
        return Err("asr.realtime_provider_not_implemented".into());
    }
    if config.model != "scribe_v2_realtime"
        || config.sample_rate_hz != 16_000
        || config.credential_ref.trim().is_empty()
    {
        return Err("asr.invalid_configuration".into());
    }
    let uri: Uri = config
        .endpoint
        .parse()
        .map_err(|_| "asr.invalid_endpoint")?;
    let host = uri.host().ok_or("asr.invalid_endpoint")?;
    if uri.authority().is_none_or(|a| a.as_str().contains('@'))
        || !matches!(uri.scheme_str(), Some("wss"))
            && !(uri.scheme_str() == Some("ws") && matches!(host, "127.0.0.1" | "[::1]" | "::1"))
        || uri.query().is_some()
    {
        return Err("asr.invalid_endpoint".into());
    }
    Ok(uri)
}

struct Failure {
    code: String,
    message: String,
}
impl Failure {
    fn local(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
    fn redacted(code: &str, message: &str, key: &str) -> Self {
        let redact = |value: &str, limit| {
            value
                .replace(key, "[REDACTED]")
                .chars()
                .take(limit)
                .collect()
        };
        Self {
            code: redact(code, 128),
            message: redact(message, 1200),
        }
    }
}

fn run(
    config: RealtimeAsrConfig,
    secrets: Arc<dyn SecretResolver>,
    receiver: mpsc::Receiver<Command>,
    shared: &Shared,
) -> Result<(), Failure> {
    let secret = secrets.resolve(&config.credential_ref).map_err(|_| {
        Failure::local(
            "asr.invalid_credential",
            "无法读取语音服务密钥，请在设置中检查。",
        )
    })?;
    let key = secret.expose();
    let uri =
        endpoint_uri(&config).map_err(|code| Failure::local(&code, "实时语音配置不可用。"))?;
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let host = uri
        .host()
        .ok_or_else(|| Failure::local("asr.invalid_endpoint", "语音服务地址缺少主机。"))?;
    let addresses = (
        host.trim_matches(['[', ']']),
        uri.port_u16()
            .unwrap_or(if uri.scheme_str() == Some("wss") {
                443
            } else {
                80
            }),
    )
        .to_socket_addrs()
        .map_err(|e| {
            Failure::local(
                "asr.connection_failed",
                format!("无法解析语音服务地址：{e}"),
            )
        })?;
    let mut connected = None;
    for address in addresses {
        if shared.cancelled() {
            return Ok(());
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        if let Ok(socket) = TcpStream::connect_timeout(&address, remaining) {
            connected = Some(socket);
            break;
        }
    }
    let socket = connected.ok_or_else(|| {
        Failure::local(
            "asr.connection_failed",
            "连接语音服务失败，请检查网络和地址。",
        )
    })?;
    let transport_error = |error: io::Error| {
        Failure::local("asr.connection_failed", format!("语音连接不可用：{error}"))
    };
    socket
        .set_read_timeout(Some(CONNECT_TIMEOUT))
        .map_err(transport_error)?;
    socket
        .set_write_timeout(Some(CONNECT_TIMEOUT))
        .map_err(transport_error)?;
    socket.set_nodelay(true).map_err(transport_error)?;
    let control = socket.try_clone().map_err(transport_error)?;
    *shared
        .socket
        .lock()
        .map_err(|_| Failure::local("asr.session_unavailable", "录音会话不可用。"))? =
        Some(control);
    if shared.cancelled() {
        return Ok(());
    }
    let url = format!(
        "{}?model_id=scribe_v2_realtime&audio_format=pcm_16000&commit_strategy=manual&include_timestamps=false",
        config.endpoint
    );
    let mut request = url
        .into_client_request()
        .map_err(|_| Failure::local("asr.invalid_endpoint", "语音服务地址不可用。"))?;
    request.headers_mut().insert(
        "xi-api-key",
        HeaderValue::from_str(key)
            .map_err(|_| Failure::local("asr.invalid_credential", "语音服务密钥格式不正确。"))?,
    );
    let websocket_config = WebSocketConfig::default()
        .write_buffer_size(0)
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES));
    let (mut socket, _) =
        tungstenite::client_tls_with_config(request, socket, Some(websocket_config), None)
            .map_err(|error| handshake_failure(error, key))?;
    {
        let control = shared
            .socket
            .lock()
            .map_err(|_| Failure::local("asr.session_unavailable", "录音会话不可用。"))?;
        control
            .as_ref()
            .ok_or_else(|| Failure::local("asr.session_unavailable", "录音会话不可用。"))?
            .set_read_timeout(Some(Duration::from_millis(20)))
            .map_err(transport_error)?;
    }
    let mut transcript = Transcript::default();
    let mut pending_audio: Option<Vec<u8>> = None;
    let mut finish_deadline = None;
    loop {
        if shared.cancelled() {
            return Ok(());
        }
        for _ in 0..QUEUED_CHUNKS {
            match receiver.try_recv() {
                Ok(Command::Audio(bytes)) => {
                    if let Some(previous) = pending_audio.replace(bytes) {
                        socket
                            .send(audio(previous, false))
                            .map_err(|e| wire_failure(e, key))?;
                    }
                }
                Ok(Command::Finish) => {
                    // Commit the actual last PCM packet once; no duplicate
                    // audio and no invented silence/empty final payload.
                    let last = pending_audio
                        .take()
                        .ok_or_else(|| Failure::local("asr.empty_audio", "尚未收到录音音频。"))?;
                    socket
                        .send(audio(last, true))
                        .map_err(|e| wire_failure(e, key))?;
                    finish_deadline = Some(Instant::now() + FINAL_TIMEOUT);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
            }
        }
        if finish_deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err(Failure::local(
                "asr.final_timeout",
                "服务尚未返回最终识别结果，已保留当前输入。",
            ));
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                let value: Value = serde_json::from_str(text.as_str()).map_err(|_| {
                    Failure::local("asr.invalid_response", "语音服务返回了无法读取的消息。")
                })?;
                let kind = value["message_type"].as_str().unwrap_or("");
                if let Some(failure) = provider_failure(&value, key) {
                    return Err(failure);
                }
                match kind {
                    "partial_transcript" => {
                        transcript.partial = text_field(&value)?;
                        shared.emit(RealtimeAsrEventKind::DraftReplace {
                            text: transcript.full()?,
                        });
                    }
                    "committed_transcript" => {
                        transcript.commit(&text_field(&value)?);
                        let full = transcript.full()?;
                        if finish_deadline.is_some() {
                            shared.emit(RealtimeAsrEventKind::Completed { text: full });
                            let _ = socket.close(None);
                            return Ok(());
                        }
                        shared.emit(RealtimeAsrEventKind::DraftReplace { text: full });
                    }
                    // Timestamp/enrichment events must not append a second
                    // copy of a segment. No such options are requested here.
                    _ => {}
                }
            }
            Ok(Message::Ping(_)) => socket.flush().map_err(|e| wire_failure(e, key))?,
            Ok(Message::Close(_)) => {
                return Err(Failure::local(
                    "asr.connection_closed",
                    "语音连接已关闭，尚未收到最终识别结果。",
                ));
            }
            Ok(_) => {}
            Err(WsError::Io(ref error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(error) => return Err(wire_failure(error, key)),
        }
    }
}

fn audio(pcm: Vec<u8>, commit: bool) -> Message {
    Message::Text(json!({"message_type":"input_audio_chunk","audio_base_64":STANDARD.encode(pcm),"commit":commit}).to_string().into())
}

#[derive(Default)]
struct Transcript {
    committed: String,
    partial: String,
}
impl Transcript {
    fn commit(&mut self, text: &str) {
        append_segment(&mut self.committed, text);
        self.partial.clear();
    }
    fn full(&self) -> Result<String, Failure> {
        if self.committed.len().saturating_add(self.partial.len()) > MAX_TEXT_BYTES {
            return Err(Failure::local(
                "asr.response_too_large",
                "语音服务返回的文字超过本次输入上限。",
            ));
        }
        let mut text = self.committed.clone();
        append_segment(&mut text, &self.partial);
        Ok(text)
    }
}
fn append_segment(output: &mut String, text: &str) {
    if let (Some(last), Some(first)) = (output.chars().last(), text.chars().next()) {
        if last.is_ascii()
            && first.is_ascii()
            && !last.is_whitespace()
            && !first.is_whitespace()
            && !",.!?:;)]}".contains(first)
            && !"([{".contains(last)
        {
            output.push(' ');
        }
    }
    output.push_str(text);
}
fn text_field(value: &Value) -> Result<String, Failure> {
    value["text"]
        .as_str()
        .filter(|text| text.len() <= MAX_TEXT_BYTES)
        .map(str::to_owned)
        .ok_or_else(|| Failure::local("asr.invalid_response", "语音服务返回的文字字段不可用。"))
}
fn provider_failure(value: &Value, key: &str) -> Option<Failure> {
    let kind = value["message_type"].as_str().unwrap_or("");
    if kind == "warning"
        || value.get("error").is_none()
            && !matches!(
                kind,
                "error"
                    | "auth_error"
                    | "input_error"
                    | "quota_exceeded"
                    | "rate_limited"
                    | "transcriber_error"
                    | "resource_exhausted"
                    | "session_time_limit_exceeded"
                    | "chunk_size_exceeded"
                    | "queue_overflow"
            )
    {
        return None;
    }
    let code = value["code"]
        .as_str()
        .or_else(|| value["error"]["code"].as_str())
        .unwrap_or(kind);
    let message = value["error"]
        .as_str()
        .or_else(|| value["message"].as_str())
        .or_else(|| value["error"]["message"].as_str())
        .unwrap_or("语音服务报告错误，未返回最终结果。");
    Some(Failure::redacted(code, message, key))
}
fn wire_failure(error: WsError, key: &str) -> Failure {
    Failure::redacted(
        "asr.connection_lost",
        &format!("语音连接中断：{error}"),
        key,
    )
}
fn handshake_failure(
    error: HandshakeError<ClientHandshake<MaybeTlsStream<TcpStream>>>,
    key: &str,
) -> Failure {
    if let HandshakeError::Failure(WsError::Http(response)) = &error {
        if let Some(value) = response
            .body()
            .as_ref()
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
        {
            let code = value["detail"]["status"]
                .as_str()
                .or_else(|| value["error"]["code"].as_str());
            let message = value["detail"]["message"]
                .as_str()
                .or_else(|| value["detail"].as_str())
                .or_else(|| value["error"]["message"].as_str())
                .or_else(|| value["message"].as_str());
            if let Some(message) = message {
                return Failure::redacted(code.unwrap_or("asr.provider_rejected"), message, key);
            }
        }
        if let Some(message) = response
            .body()
            .as_ref()
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .filter(|text| !text.trim().is_empty())
        {
            return Failure::redacted(
                &format!("http.{}", response.status().as_u16()),
                message,
                key,
            );
        }
        return Failure::redacted(
            &format!("http.{}", response.status().as_u16()),
            &format!("语音服务拒绝连接（HTTP {}）。", response.status().as_u16()),
            key,
        );
    }
    Failure::local(
        "asr.connection_failed",
        "语音服务连接或安全握手失败，请检查网络和服务地址。",
    )
}
