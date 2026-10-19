//! Native BYOK dictation. One actor owns one socket; no reconnect or audio replay.
//! ElevenLabs manual-commit and Doubao streaming 2.0 share one PCM16 actor:
//! https://elevenlabs.io/docs/api-reference/speech-to-text/v-1-speech-to-text-realtime
//! Doubao uses the same v3 binary codec as file ASR; no reconnect or replay.
use crate::config::SecretResolver;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io::{self, Read},
    net::{Shutdown, TcpStream, ToSocketAddrs},
    sync::{mpsc, Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tungstenite::{
    client::IntoClientRequest,
    handshake::HandshakeError,
    http::{header::HeaderValue, Uri},
    protocol::WebSocketConfig,
    stream::MaybeTlsStream,
    Error as WsError, Message,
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
    vec![
        json!({
            "provider": "eleven_labs",
            "provider_id": "elevenlabs",
            "label": "ElevenLabs",
            "endpoint": "wss://api.elevenlabs.io/v1/speech-to-text/realtime",
            "model": "scribe_v2_realtime",
            "model_label": "Scribe v2 Realtime（实时听写）",
            "transport": "websocket",
            "sample_rate_hz": 16000,
            "commit_strategy": "manual",
            "credential_fields": ["api_key"],
            "notice": "边说边显示草稿，停止录音后确认最终文字；不会自动提交答案。"
        }),
        json!({
            "provider": "doubao",
            "provider_id": "doubao",
            "label": "豆包语音",
            "endpoint": "wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_async",
            "model": "bigmodel",
            "model_label": "豆包流式语音识别模型 2.0",
            "transport": "websocket",
            "sample_rate_hz": 16000,
            "commit_strategy": "manual",
            "credential_fields": ["api_key"],
            "notice": "边说边显示草稿，停止录音后确认最终文字；不会自动提交答案。"
        }),
    ]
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
    DraftReplace {
        text: String,
    },
    Completed {
        text: String,
    },
    Failed {
        code: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        http_status: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ws_message_type: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ws_close_code: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request_id: Option<String>,
    },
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
                        http_status: error.http_status,
                        ws_message_type: error.ws_message_type,
                        ws_close_code: error.ws_close_code,
                        request_id: error.request_id,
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
                        http_status: None,
                        ws_message_type: None,
                        ws_close_code: None,
                        request_id: None,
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
    let expected_model = match config.provider {
        RealtimeAsrKind::ElevenLabs => "scribe_v2_realtime",
        RealtimeAsrKind::Doubao => "bigmodel",
        RealtimeAsrKind::OpenAi => return Err("asr.realtime_provider_not_implemented".into()),
    };
    if config.model != expected_model
        || config.sample_rate_hz != 16_000
        || config.provider == RealtimeAsrKind::Doubao
            && config.resource_id.as_deref().is_some_and(|resource| {
                !matches!(
                    resource,
                    "volc.seedasr.sauc.duration" | "volc.seedasr.sauc.concurrent"
                )
            })
        || config.credential_ref.trim().is_empty()
    {
        return Err("asr.invalid_configuration".into());
    }
    let uri: Uri = config
        .endpoint
        .parse()
        .map_err(|_| "asr.invalid_endpoint")?;
    let host = uri.host().ok_or("asr.invalid_endpoint")?;
    let allowed_transport = uri.scheme_str() == Some("wss")
        || uri.scheme_str() == Some("ws") && matches!(host, "127.0.0.1" | "[::1]" | "::1");
    if uri.authority().is_none_or(|a| a.as_str().contains('@'))
        || !allowed_transport
        || uri.query().is_some()
    {
        return Err("asr.invalid_endpoint".into());
    }
    Ok(uri)
}

struct Failure {
    code: String,
    message: String,
    http_status: Option<u16>,
    ws_message_type: Option<String>,
    ws_close_code: Option<u16>,
    request_id: Option<String>,
}
impl Failure {
    fn local(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            http_status: None,
            ws_message_type: None,
            ws_close_code: None,
            request_id: None,
        }
    }
    fn redacted(code: &str, message: &str, key: &str) -> Self {
        Self {
            code: redact_field(code, key, 128),
            message: redact_field(message, key, 1200),
            http_status: None,
            ws_message_type: None,
            ws_close_code: None,
            request_id: None,
        }
    }
}

fn redact_field(value: &str, key: &str, limit: usize) -> String {
    value
        .replace(key, "[REDACTED]")
        .chars()
        .take(limit)
        .collect()
}

fn scalar_field(value: &Value) -> Option<String> {
    match value {
        Value::String(value) => Some(value.clone()),
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

fn response_request_id(value: &Value) -> Option<String> {
    [value, &value["error"], &value["detail"]]
        .into_iter()
        .find_map(|object| {
            ["request_id", "requestId", "reqid"]
                .into_iter()
                .find_map(|field| scalar_field(&object[field]))
        })
}

fn header_request_id(headers: &tungstenite::http::HeaderMap) -> Option<String> {
    [
        "x-request-id",
        "request-id",
        "x-tt-logid",
        "msh-request-id",
        "x-ds-trace-id",
    ]
    .into_iter()
    .find_map(|name| headers.get(name).and_then(|value| value.to_str().ok()))
    .map(str::to_owned)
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
    // A control clone's shutdown need not wake a blocked handshake read on
    // every platform. Drive the library's retained handshake state instead.
    socket.set_nonblocking(true).map_err(transport_error)?;
    let control = socket.try_clone().map_err(transport_error)?;
    *shared
        .socket
        .lock()
        .map_err(|_| Failure::local("asr.session_unavailable", "录音会话不可用。"))? =
        Some(control);
    if shared.cancelled() {
        return Ok(());
    }
    let url = match config.provider {
        RealtimeAsrKind::ElevenLabs => format!(
            "{}?model_id=scribe_v2_realtime&audio_format=pcm_16000&commit_strategy=manual&include_timestamps=false",
            config.endpoint
        ),
        _ => config.endpoint.clone(),
    };
    let mut request = url
        .into_client_request()
        .map_err(|_| Failure::local("asr.invalid_endpoint", "语音服务地址不可用。"))?;
    let credential = HeaderValue::from_str(key)
        .map_err(|_| Failure::local("asr.invalid_credential", "语音服务密钥格式不正确。"))?;
    match config.provider {
        RealtimeAsrKind::ElevenLabs => {
            request.headers_mut().insert("xi-api-key", credential);
        }
        RealtimeAsrKind::Doubao => {
            request.headers_mut().insert("x-api-key", credential);
            request.headers_mut().insert(
                "x-api-resource-id",
                HeaderValue::from_str(
                    config
                        .resource_id
                        .as_deref()
                        .unwrap_or("volc.seedasr.sauc.duration"),
                )
                .map_err(|_| Failure::local("asr.invalid_configuration", "语音资源配置不可用。"))?,
            );
            request.headers_mut().insert(
                "x-api-request-id",
                HeaderValue::from_str(&uuid::Uuid::new_v4().to_string()).map_err(|_| {
                    Failure::local("asr.invalid_configuration", "录音会话标识不可用。")
                })?,
            );
        }
        RealtimeAsrKind::OpenAi => unreachable!("validated implemented provider"),
    }
    let websocket_config = WebSocketConfig::default()
        .write_buffer_size(0)
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES));
    // Borrow the transport for the upgrade, so a rejected upgrade cannot drop
    // the unread HTTP error body. TLS and WS verification remain library-owned.
    let mut transport = tls_transport(socket, host, uri.scheme_str() == Some("wss"))?;
    let mut handshake =
        tungstenite::client::client_with_config(request, &mut transport, Some(websocket_config));
    let mut error = loop {
        if shared.cancelled() {
            return Ok(());
        }
        match handshake {
            Ok((mut socket, response)) => {
                let request_id = header_request_id(response.headers());
                return run_connected(&mut socket, receiver, shared, key, &config).map_err(
                    |mut failure| {
                        if failure.request_id.is_none() {
                            failure.request_id =
                                request_id.map(|value| redact_field(&value, key, 256));
                        }
                        // A successful upgrade's 101 is not a later WS error status.
                        failure
                    },
                );
            }
            Err(HandshakeError::Interrupted(pending)) => {
                let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                    break WsError::Io(io::Error::from(io::ErrorKind::TimedOut));
                };
                thread::sleep(remaining.min(Duration::from_millis(20)));
                // The library retains its write cursor and response buffer;
                // this advances one connection, never resends a handshake.
                handshake = pending.handshake();
            }
            Err(HandshakeError::Failure(error)) => break error,
        }
    };
    if let WsError::Http(response) = &mut error {
        // Failure to obtain the complete bounded body retains the actual HTTP
        // status; never present truncated JSON as a reason.
        if complete_error_body(&mut transport, response, shared).is_err() {
            *response.body_mut() = None;
        }
    }
    Err(handshake_failure(error, key))
}

fn tls_transport(
    socket: TcpStream,
    host: &str,
    tls: bool,
) -> Result<MaybeTlsStream<TcpStream>, Failure> {
    if !tls {
        return Ok(MaybeTlsStream::Plain(socket));
    }
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let host = rustls::pki_types::ServerName::try_from(host.to_owned())
        .map_err(|_| Failure::local("asr.invalid_endpoint", "语音服务主机不可用。"))?;
    let connection = rustls::ClientConnection::new(Arc::new(config), host)
        .map_err(|_| Failure::local("asr.connection_failed", "语音安全连接不可用。"))?;
    Ok(MaybeTlsStream::Rustls(rustls::StreamOwned::new(
        connection, socket,
    )))
}

fn complete_error_body(
    transport: &mut MaybeTlsStream<TcpStream>,
    response: &mut tungstenite::http::Response<Option<Vec<u8>>>,
    shared: &Shared,
) -> io::Result<()> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    match &transport {
        MaybeTlsStream::Plain(tcp) => tcp,
        MaybeTlsStream::Rustls(tls) => &tls.sock,
        _ => return Err(io::Error::from(io::ErrorKind::Unsupported)),
    }
    .set_nonblocking(false)?;
    let length = response
        .headers()
        .get("content-length")
        .map(|value| {
            value
                .to_str()
                .map_err(|_| invalid())?
                .parse::<usize>()
                .map_err(|_| invalid())
        })
        .transpose()?;
    if length.is_some_and(|length| length > MAX_MESSAGE_BYTES) {
        return Err(invalid());
    }
    let chunked = response
        .headers()
        .get("transfer-encoding")
        .map(|value| {
            value
                .to_str()
                .map(|value| value.eq_ignore_ascii_case("chunked"))
        })
        .transpose()
        .map_err(|_| invalid())?
        .unwrap_or(false);
    let initial = response.body_mut().take().unwrap_or_default();
    if initial.len() > MAX_MESSAGE_BYTES {
        return Err(invalid());
    }
    let mut reader = ErrorBodyReader {
        initial: io::Cursor::new(initial),
        transport,
        deadline: Instant::now() + CONNECT_TIMEOUT,
        shared,
    };
    let mut body = Vec::new();
    if chunked {
        loop {
            let mut line = Vec::new();
            while !line.ends_with(b"\r\n") {
                if line.len() >= 128 {
                    return Err(invalid());
                }
                let mut byte = [0];
                reader.read_exact(&mut byte)?;
                line.push(byte[0]);
            }
            let length = std::str::from_utf8(&line[..line.len() - 2])
                .map_err(|_| invalid())?
                .split(';')
                .next()
                .ok_or_else(invalid)?;
            let length = usize::from_str_radix(length.trim(), 16).map_err(|_| invalid())?;
            if length == 0 {
                break;
            }
            if length > MAX_MESSAGE_BYTES - body.len() {
                return Err(invalid());
            }
            let offset = body.len();
            body.resize(offset + length, 0);
            reader.read_exact(&mut body[offset..])?;
            let mut ending = [0; 2];
            reader.read_exact(&mut ending)?;
            if ending != *b"\r\n" {
                return Err(invalid());
            }
        }
    } else if let Some(length) = length {
        body.resize(length, 0);
        reader.read_exact(&mut body)?;
    } else {
        reader
            .take(MAX_MESSAGE_BYTES as u64 + 1)
            .read_to_end(&mut body)?;
        if body.len() > MAX_MESSAGE_BYTES {
            return Err(invalid());
        }
    }
    *response.body_mut() = Some(body);
    Ok(())
}

struct ErrorBodyReader<'a> {
    initial: io::Cursor<Vec<u8>>,
    transport: &'a mut MaybeTlsStream<TcpStream>,
    deadline: Instant,
    shared: &'a Shared,
}
impl Read for ErrorBodyReader<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let count = self.initial.read(bytes)?;
        if count != 0 || bytes.is_empty() {
            return Ok(count);
        }
        loop {
            if self.shared.cancelled() {
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
            let remaining = self
                .deadline
                .checked_duration_since(Instant::now())
                .filter(|remaining| !remaining.is_zero())
                .ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))?;
            let tcp = match &self.transport {
                MaybeTlsStream::Plain(tcp) => tcp,
                MaybeTlsStream::Rustls(tls) => &tls.sock,
                _ => return Err(io::Error::from(io::ErrorKind::Unsupported)),
            };
            tcp.set_read_timeout(Some(remaining.min(Duration::from_millis(20))))?;
            match self.transport.read(bytes) {
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                result => return result,
            }
        }
    }
}

fn run_connected(
    socket: &mut tungstenite::WebSocket<&mut MaybeTlsStream<TcpStream>>,
    receiver: mpsc::Receiver<Command>,
    shared: &Shared,
    key: &str,
    config: &RealtimeAsrConfig,
) -> Result<(), Failure> {
    // Configure the actor's actual IO handle, rather than relying on socket
    // option propagation from the separately retained cancellation handle.
    let transport = match &mut **socket.get_mut() {
        MaybeTlsStream::Plain(transport) => transport,
        MaybeTlsStream::Rustls(transport) => &mut transport.sock,
        _ => {
            return Err(Failure::local(
                "asr.connection_failed",
                "语音连接类型不可用。",
            ));
        }
    };
    transport
        .set_nonblocking(false)
        .map_err(|_| Failure::local("asr.connection_failed", "语音连接不可用。"))?;
    transport
        .set_read_timeout(Some(Duration::from_millis(20)))
        .map_err(|_| Failure::local("asr.connection_failed", "语音连接不可用。"))?;
    let mut protocol = Protocol::new(config);
    if let Some(initial) = protocol.initial(config) {
        socket.send(initial).map_err(|e| wire_failure(e, key))?;
    }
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
                            .send(protocol.audio(previous, false))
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
                        .send(protocol.audio(last, true))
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
            Ok(message @ (Message::Text(_) | Message::Binary(_))) => {
                if let Some(event) = protocol.receive(message, key, finish_deadline.is_some())? {
                    let completed = matches!(&event, RealtimeAsrEventKind::Completed { .. });
                    shared.emit(event);
                    if completed {
                        let _ = socket.close(None);
                        return Ok(());
                    }
                }
            }
            Ok(Message::Ping(_)) => socket.flush().map_err(|e| wire_failure(e, key))?,
            Ok(Message::Close(frame)) => {
                let mut failure = Failure::local(
                    "asr.connection_closed",
                    "语音连接已关闭，尚未收到最终识别结果。",
                );
                if let Some(frame) = frame {
                    failure.ws_close_code = Some(u16::from(frame.code));
                    if !frame.reason.is_empty() {
                        failure.message = redact_field(frame.reason.as_str(), key, 1200);
                    }
                }
                return Err(failure);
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

enum Protocol {
    ElevenLabs(Transcript),
    Doubao,
}
impl Protocol {
    fn new(config: &RealtimeAsrConfig) -> Self {
        match config.provider {
            RealtimeAsrKind::ElevenLabs => Self::ElevenLabs(Transcript::default()),
            RealtimeAsrKind::Doubao => Self::Doubao,
            RealtimeAsrKind::OpenAi => unreachable!("validated implemented provider"),
        }
    }
    fn initial(&self, config: &RealtimeAsrConfig) -> Option<Message> {
        match self {
            Self::ElevenLabs(_) => None,
            Self::Doubao => {
                let value = json!({"user":{"uid":"omp-client"},"audio":{"format":"pcm","codec":"raw","rate":16000,"bits":16,"channel":1},"request":{"model_name":config.model,"result_type":"full","show_utterances":true,"enable_itn":true,"enable_punc":true}});
                Some(Message::Binary(
                    crate::doubao_wire::frame(1, 0, true, value.to_string().as_bytes()).into(),
                ))
            }
        }
    }
    fn audio(&self, pcm: Vec<u8>, final_packet: bool) -> Message {
        match self {
            Self::ElevenLabs(_) => audio(pcm, final_packet),
            Self::Doubao => Message::Binary(
                crate::doubao_wire::frame(2, if final_packet { 2 } else { 0 }, false, &pcm).into(),
            ),
        }
    }
    fn receive(
        &mut self,
        message: Message,
        key: &str,
        finishing: bool,
    ) -> Result<Option<RealtimeAsrEventKind>, Failure> {
        let invalid = || Failure::local("asr.invalid_response", "语音服务返回了无法读取的消息。");
        match self {
            Self::ElevenLabs(transcript) => {
                let Message::Text(text) = message else {
                    return Err(invalid());
                };
                let value: Value = serde_json::from_str(text.as_str()).map_err(|_| invalid())?;
                if let Some(error) = provider_failure(&value, key) {
                    return Err(error);
                }
                match value["message_type"].as_str().unwrap_or("") {
                    "partial_transcript" => {
                        transcript.partial = text_field(&value)?;
                        Ok(Some(RealtimeAsrEventKind::DraftReplace {
                            text: transcript.full()?,
                        }))
                    }
                    "committed_transcript" => {
                        transcript.commit(&text_field(&value)?);
                        let text = transcript.full()?;
                        Ok(Some(if finishing {
                            RealtimeAsrEventKind::Completed { text }
                        } else {
                            RealtimeAsrEventKind::DraftReplace { text }
                        }))
                    }
                    _ => Ok(None),
                }
            }
            Self::Doubao => {
                let invalid_structure = |reason: &str| {
                    Failure::local("asr.invalid_response", format!("豆包语音响应{reason}。"))
                };
                let Message::Binary(raw) = message else {
                    return Err(invalid_structure("不是二进制消息"));
                };
                let frame = crate::doubao_wire::response(&raw, MAX_MESSAGE_BYTES)
                    .map_err(|_| invalid_structure("的帧头或长度无效"))?;
                let payload =
                    crate::doubao_wire::payload(&frame, MAX_MESSAGE_BYTES).map_err(|code| {
                        Failure::local(&code, "豆包语音响应解压失败或超过长度限制。")
                    })?;
                let value = serde_json::from_slice::<Value>(&payload).ok();
                if let Some(code) = frame.error_code {
                    let message = value
                        .as_ref()
                        .and_then(|value| {
                            value["message"]
                                .as_str()
                                .or_else(|| value["error"]["message"].as_str())
                        })
                        .or_else(|| std::str::from_utf8(&payload).ok())
                        .unwrap_or("语音服务报告错误，未返回最终结果。");
                    let mut error = Failure::redacted(&code.to_string(), message, key);
                    error.ws_message_type = Some("15".into());
                    error.request_id = value
                        .as_ref()
                        .and_then(response_request_id)
                        .map(|value| redact_field(&value, key, 256));
                    return Err(error);
                }
                let value = value.ok_or_else(|| invalid_structure("不是可读取的JSON"))?;
                if !value.is_object() {
                    return Err(invalid_structure("JSON的顶层不是对象"));
                }
                let result = match &value["result"] {
                    Value::Null => None,
                    Value::Object(_) => Some(&value["result"]),
                    Value::Array(items) if items.is_empty() => None,
                    Value::Array(items) if items.len() == 1 => match &items[0] {
                        Value::Null => None,
                        result @ Value::Object(_) => Some(result),
                        _ => return Err(invalid_structure("的结果不是对象")),
                    },
                    _ => return Err(invalid_structure("的结果不是对象")),
                };
                // The protocol only supplies text after recognition. A valid
                // result may contain metadata/empty utterances before text.
                // Do not erase a draft or mistake missing text for bad JSON.
                let Some(text_value) = result.and_then(|result| result.get("text")) else {
                    if !frame.terminal {
                        return Ok(None);
                    }
                    if !finishing {
                        return Err(Failure::local(
                            "asr.incomplete_response",
                            "服务在录音结束前关闭了识别结果。",
                        ));
                    }
                    return Err(Failure::local(
                        "asr.no_transcript",
                        "服务已结束，但未返回识别文字；已保留当前输入。",
                    ));
                };
                let text = text_value
                    .as_str()
                    .ok_or_else(|| invalid_structure("的文字字段不是字符串"))?;
                if text.len() > MAX_TEXT_BYTES {
                    return Err(invalid_structure("的文字字段超过单次长度上限"));
                }
                let text = text.to_owned();
                if frame.terminal {
                    if !finishing {
                        return Err(Failure::local(
                            "asr.incomplete_response",
                            "服务在录音结束前关闭了识别结果。",
                        ));
                    }
                    Ok(Some(RealtimeAsrEventKind::Completed { text }))
                } else {
                    // result_type=full: replace the draft, never concatenate it.
                    Ok(Some(RealtimeAsrEventKind::DraftReplace { text }))
                }
            }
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
    let code = scalar_field(&value["code"])
        .or_else(|| scalar_field(&value["error"]["code"]))
        .unwrap_or_else(|| kind.to_owned());
    let message = value["error"]
        .as_str()
        .or_else(|| value["message"].as_str())
        .or_else(|| value["error"]["message"].as_str())
        .unwrap_or("语音服务报告错误，未返回最终结果。");
    let mut failure = Failure::redacted(&code, message, key);
    failure.ws_message_type = (!kind.is_empty()).then(|| redact_field(kind, key, 128));
    failure.request_id = response_request_id(value).map(|value| redact_field(&value, key, 256));
    Some(failure)
}
fn wire_failure(error: WsError, key: &str) -> Failure {
    Failure::redacted(
        "asr.connection_lost",
        &format!("语音连接中断：{error}"),
        key,
    )
}
fn handshake_failure(error: WsError, key: &str) -> Failure {
    if let WsError::Http(response) = &error {
        let value = response
            .body()
            .as_ref()
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok());
        let request_id = header_request_id(response.headers());
        let mut failure = if let Some(value) = &value {
            let code = scalar_field(&value["detail"]["status"])
                .or_else(|| scalar_field(&value["error"]["code"]));
            let message = value["detail"]["message"]
                .as_str()
                .or_else(|| value["detail"].as_str())
                .or_else(|| value["error"]["message"].as_str())
                .or_else(|| value["message"].as_str());
            message.map(|message| {
                Failure::redacted(
                    code.as_deref().unwrap_or("asr.provider_rejected"),
                    message,
                    key,
                )
            })
        } else {
            None
        }
        .unwrap_or_else(|| {
            if let Some(message) = response
                .body()
                .as_ref()
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .filter(|text| !text.trim().is_empty())
            {
                Failure::redacted(
                    &format!("http.{}", response.status().as_u16()),
                    message,
                    key,
                )
            } else {
                Failure::redacted(
                    &format!("http.{}", response.status().as_u16()),
                    &format!("语音服务拒绝连接（HTTP {}）。", response.status().as_u16()),
                    key,
                )
            }
        });
        // Doubao can reject the upgrade with its business error entirely in
        // headers. Preserve these fields independently of the HTTP status.
        let public_header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .filter(|value| !value.trim().is_empty())
        };
        if let Some(code) = public_header("x-api-status-code") {
            failure.code = redact_field(code, key, 128);
        }
        if let Some(message) = public_header("x-api-message") {
            failure.message = redact_field(message, key, 1200);
        }
        failure.http_status = Some(response.status().as_u16());
        failure.request_id = request_id
            .or_else(|| value.as_ref().and_then(response_request_id))
            .map(|value| redact_field(&value, key, 256));
        return failure;
    }
    Failure::local(
        "asr.connection_failed",
        "语音服务连接或安全握手失败，请检查网络和服务地址。",
    )
}
