//! Official pre-recorded-file WS path; no public URL or OMP server required.
//! https://docs.volcengine.com/docs/DoubaoVoice/bidirectional-streaming-automatic-speech-recognition-websocket
//! The final binary response is returned intact. Payload JSON is decoded only
//! later, after the executor's raw-response transaction.
use super::*;
use crate::doubao_wire::{frame, payload, response};
use linewise_media::{ctc_pcm::Pcm16kReader, process::ProcessControl};
use std::{
    io,
    net::{TcpStream, ToSocketAddrs},
    time::Instant,
};
use tungstenite::{
    client::IntoClientRequest,
    handshake::{client::ClientHandshake, HandshakeError},
    http::HeaderValue,
    protocol::WebSocketConfig,
    stream::MaybeTlsStream,
    Error as WsError, Message,
};

const RESOURCE: &str = "volc.seedasr.sauc.duration";
const PACKET_MS: u64 = 200;

pub(super) fn file_audio_recipe() -> String {
    format!(
        "native16k-preserve-or-mono16k:{}:round-clamp-i16le-v1",
        linewise_media::ctc_pcm::RESAMPLER_RECIPE_ID
    )
}

pub(super) fn validate_endpoint(endpoint: &str) -> Result<(), String> {
    let mapped = endpoint
        .strip_prefix("wss://")
        .map(|tail| format!("https://{tail}"))
        .or_else(|| {
            endpoint
                .strip_prefix("ws://")
                .map(|tail| format!("http://{tail}"))
        })
        .ok_or("settings.invalid_endpoint")?;
    super::validate_endpoint(&mapped)
}

struct Wave {
    offset: u64,
    bytes: u64,
    channels: u16,
    rate: u32,
}
impl Wave {
    fn output_frames(&self) -> u64 {
        (self.bytes / (u64::from(self.channels) * 2) * 16_000).div_ceil(u64::from(self.rate))
    }
    fn output_channels(&self) -> u16 {
        if self.rate == 16_000 {
            self.channels
        } else {
            1
        }
    }
}
fn file_deadline_budget(wave: &Wave, response_timeout_ms: u64) -> Duration {
    // Local files are sent at real-time pace. The ordinary request timeout is
    // additional response/connection budget, not a one-hour audio-length cap.
    Duration::from_millis(wave.output_frames().div_ceil(16))
        .saturating_add(Duration::from_millis(response_timeout_ms))
}
fn inspect_wave(file: &mut File) -> Result<Wave, ProviderError> {
    let bad = || invalid("asr.requires_pcm16_wav_supported_rate");
    let mut header = [0; 12];
    file.read_exact(&mut header).map_err(|_| bad())?;
    let file_len = file.metadata().map_err(|_| bad())?.len();
    if &header[..4] != b"RIFF"
        || &header[8..] != b"WAVE"
        || u64::from(u32::from_le_bytes(
            header[4..8].try_into().map_err(|_| bad())?,
        )) + 8
            != file_len
    {
        return Err(bad());
    }
    let mut channels = None;
    let mut sample_rate = None;
    let mut data = None;
    while file.stream_position().map_err(|_| bad())?.saturating_add(8) <= file_len {
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk).map_err(|_| bad())?;
        let size = u64::from(u32::from_le_bytes(
            chunk[4..].try_into().map_err(|_| bad())?,
        ));
        let offset = file.stream_position().map_err(|_| bad())?;
        let end = offset
            .checked_add(size)
            .filter(|end| *end <= file_len)
            .ok_or_else(bad)?;
        if &chunk[..4] == b"fmt " {
            if size < 16 || channels.is_some() {
                return Err(bad());
            }
            let mut fmt = [0; 16];
            file.read_exact(&mut fmt).map_err(|_| bad())?;
            let encoding = u16::from_le_bytes([fmt[0], fmt[1]]);
            let channel = u16::from_le_bytes([fmt[2], fmt[3]]);
            let rate = u32::from_le_bytes(fmt[4..8].try_into().map_err(|_| bad())?);
            let byte_rate = u32::from_le_bytes(fmt[8..12].try_into().map_err(|_| bad())?);
            let block = u16::from_le_bytes([fmt[12], fmt[13]]);
            let bits = u16::from_le_bytes([fmt[14], fmt[15]]);
            if encoding != 1
                || !matches!(channel, 1 | 2)
                || !(8_000..=192_000).contains(&rate)
                || bits != 16
                || block != channel * 2
                || byte_rate != rate * u32::from(block)
            {
                return Err(bad());
            }
            channels = Some(channel);
            sample_rate = Some(rate);
        } else if &chunk[..4] == b"data" && data.replace((offset, size)).is_some() {
            return Err(bad());
        }
        file.seek(SeekFrom::Start(end + size % 2))
            .map_err(|_| bad())?;
    }
    let channels = channels.ok_or_else(bad)?;
    let rate = sample_rate.ok_or_else(bad)?;
    let (offset, bytes) = data.ok_or_else(bad)?;
    if bytes == 0
        || bytes % (u64::from(channels) * 2) != 0
        || bytes / (u64::from(channels) * 2) > u64::from(rate) * 14400
    {
        return Err(bad());
    }
    Ok(Wave {
        offset,
        bytes,
        channels,
        rate,
    })
}

pub(super) fn send_file(
    config: &CloudAsrConfig,
    secret: Secret,
    input: &AudioRequest,
    task: &str,
) -> Result<Vec<u8>, ProviderFailure> {
    send_file_with_context(
        config,
        secret,
        input,
        task,
        crate::transport::ProviderExecutionContext {
            cancelled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            progress: None,
        },
    )
}
pub(super) fn send_file_with_context(
    config: &CloudAsrConfig,
    secret: Secret,
    input: &AudioRequest,
    task: &str,
    context: crate::transport::ProviderExecutionContext,
) -> Result<Vec<u8>, ProviderFailure> {
    send_file_using_connector(
        config,
        secret,
        input,
        task,
        None,
        &ProcessControl::from_shared_cancel(context.cancelled),
        context.progress,
    )
}
fn send_file_using_connector(
    config: &CloudAsrConfig,
    secret: Secret,
    input: &AudioRequest,
    task: &str,
    connector: Option<tungstenite::Connector>,
    control: &ProcessControl,
    progress: Option<std::sync::Arc<dyn linewise_core::course_batches::StageProgressSink>>,
) -> Result<Vec<u8>, ProviderFailure> {
    if control.is_cancelled() {
        return Err(ProviderError::Cancelled.into());
    }
    let mut file = File::open(&input.audio_path).map_err(|_| invalid("asr.audio_unavailable"))?;
    let wave = inspect_wave(&mut file)?;
    file.seek(SeekFrom::Start(0))
        .map_err(|_| invalid("asr.audio_unavailable"))?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        if control.is_cancelled() {
            return Err(ProviderError::Cancelled.into());
        }
        let n = file
            .read(&mut buffer)
            .map_err(|_| invalid("asr.audio_unavailable"))?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    if format!("{:x}", hash.finalize()) != input.source_hash.to_ascii_lowercase() {
        return Err(invalid("asr.source_changed").into());
    }
    file.seek(SeekFrom::Start(wave.offset))
        .map_err(|_| invalid("asr.audio_unavailable"))?;
    // Consume the same verified file handle. Only non-native rates need the
    // existing bounded reader; source bytes/path/hash are never rewritten.
    let mut native_file = None;
    let mut resampled = None;
    if wave.rate == 16_000 {
        native_file = Some(file);
    } else {
        resampled = Some(
            Pcm16kReader::from_file(file).map_err(|_| invalid("asr.audio_preparation_failed"))?,
        );
    }
    if control.is_cancelled() {
        return Err(ProviderError::Cancelled.into());
    }
    let mut request = config
        .endpoint
        .as_str()
        .into_client_request()
        .map_err(|_| invalid("asr.invalid_endpoint"))?;
    for (key, value) in [
        ("X-Api-Key", secret.expose()),
        ("X-Api-Resource-Id", RESOURCE),
        ("X-Api-Request-Id", task),
    ] {
        request.headers_mut().insert(
            tungstenite::http::HeaderName::from_bytes(key.as_bytes())
                .map_err(|_| invalid("asr.invalid_request"))?,
            HeaderValue::from_str(value)
                .map_err(|_| invalid("asr.invalid_credential_or_request"))?,
        );
    }
    let uri = request.uri();
    let host = uri.host().ok_or_else(|| invalid("asr.invalid_endpoint"))?;
    let port = uri
        .port_u16()
        .unwrap_or(if uri.scheme_str() == Some("wss") {
            443
        } else {
            80
        });
    let connect_timeout = Duration::from_millis(config.timeout_ms.min(30_000));
    let deadline = Instant::now() + file_deadline_budget(&wave, config.timeout_ms);
    let addresses = (host.trim_matches(['[', ']']), port)
        .to_socket_addrs()
        .map_err(|_| before_send("asr.connection_failed"))?;
    let mut connection = None;
    for address in addresses {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        if let Ok(stream) = TcpStream::connect_timeout(&address, remaining.min(connect_timeout)) {
            connection = Some(stream);
            break;
        }
    }
    let stream = connection.ok_or_else(|| before_send("asr.connection_failed"))?;
    stream
        .set_read_timeout(Some(connect_timeout))
        .map_err(|_| before_send("asr.connection_failed"))?;
    stream
        .set_write_timeout(Some(connect_timeout))
        .map_err(|_| before_send("asr.connection_failed"))?;
    let ws_config = WebSocketConfig::default()
        .max_message_size(Some(MAX_RESPONSE_BYTES as usize))
        .max_frame_size(Some(MAX_RESPONSE_BYTES as usize));
    let (mut socket, _) =
        tungstenite::client_tls_with_config(request, stream, Some(ws_config), connector)
            .map_err(|error| handshake_failure(error, secret.expose(), task))?;
    // A separately cloned Windows socket can retain a different read timeout.
    // Keep polling on the actual WS/TLS IO handle so a quiet recognizer cannot
    // stall the next paced audio packet until the connection timeout expires.
    let transport = match socket.get_mut() {
        MaybeTlsStream::Plain(transport) => transport,
        MaybeTlsStream::Rustls(transport) => &mut transport.sock,
        _ => return Err(before_send("asr.connection_failed").into()),
    };
    transport
        .set_read_timeout(Some(Duration::from_millis(10)))
        .map_err(|_| before_send("asr.connection_failed"))?;
    let output_channels = wave.output_channels();
    let payload = serde_json::json!({"user":{"uid":"omp-client"},"audio":{"format":"pcm","codec":"raw","rate":16000,"bits":16,"channel":output_channels},"request":{"model_name":config.model,"show_utterances":true,"result_type":"full","enable_itn":true,"enable_punc":true}});
    if control.is_cancelled() {
        return Err(ProviderError::Cancelled.into());
    }
    socket
        .send(Message::Binary(
            frame(
                1,
                0,
                true,
                &serde_json::to_vec(&payload).map_err(|_| invalid("asr.invalid_request"))?,
            )
            .into(),
        ))
        .map_err(|_| ambiguous(task))?;
    let packet_bytes = (16000 * PACKET_MS / 1000 * u64::from(output_channels) * 2) as usize;
    let mut packet = vec![0; packet_bytes];
    let mut left = wave.output_frames() * u64::from(output_channels) * 2;
    let mut output_cursor = 0;
    let read_control = control;
    let mut next_send = Instant::now();
    let total_bytes = left;
    let total_duration_ms = wave.output_frames().div_ceil(16);
    if let Some(sink) = &progress {
        report_audio_upload(&**sink, 0, total_bytes, Some(total_duration_ms));
    }
    loop {
        // Observe a terminal response before cancellation: received raw must
        // survive a late stop. Otherwise dropping this socket ends actual IO.
        match socket.read() {
            Ok(Message::Binary(bytes)) => {
                let parsed =
                    response(&bytes, MAX_RESPONSE_BYTES as usize).map_err(|_| ambiguous(task))?;
                if parsed.terminal {
                    if left != 0 && parsed.error_code.is_none() {
                        return Err(ambiguous(task).into());
                    }
                    // Exact final wire frame, including final/error flags and
                    // gzip bytes. Interpretation belongs to post-save decode.
                    return Ok(bytes.to_vec());
                }
            }
            Ok(Message::Ping(_)) => socket.flush().map_err(|_| ambiguous(task))?,
            Ok(Message::Close(_)) => return Err(ambiguous(task).into()),
            Ok(_) => {}
            Err(WsError::Io(ref error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return Err(ambiguous(task).into()),
        }
        if control.is_cancelled() || Instant::now() >= deadline {
            return Err(ambiguous(task).into());
        }
        if left > 0 && Instant::now() >= next_send {
            let n = packet_bytes.min(left as usize);
            if let Some(file) = native_file.as_mut() {
                file.read_exact(&mut packet[..n])
                    .map_err(|_| ambiguous(task))?;
            } else {
                let end = output_cursor + n as u64 / 2;
                let samples = resampled
                    .as_mut()
                    .ok_or_else(|| ambiguous(task))?
                    .read_window(output_cursor, end, read_control)
                    .map_err(|_| ambiguous(task))?;
                for (sample, bytes) in samples.into_iter().zip(packet[..n].chunks_exact_mut(2)) {
                    let value = (sample * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
                    bytes.copy_from_slice(&value.to_le_bytes());
                }
                output_cursor = end;
            }
            left -= n as u64;
            socket
                .send(Message::Binary(
                    frame(2, if left == 0 { 2 } else { 0 }, false, &packet[..n]).into(),
                ))
                .map_err(|_| ambiguous(task))?;
            if let Some(sink) = &progress {
                report_audio_upload(
                    &**sink,
                    total_bytes - left,
                    total_bytes,
                    Some(total_duration_ms),
                );
            }
            next_send += Duration::from_millis(PACKET_MS);
        }
    }
}

#[cfg(test)]
#[path = "../../tests/support/doubao_file_tls.rs"]
mod file_tls_tests;

pub(super) fn decode(
    raw: &[u8],
    requested: &str,
    sensitive_values: &[&str],
    legacy_words: bool,
    partial_words: bool,
) -> Result<Subtitle, String> {
    decode_with_zero_width(
        raw,
        requested,
        sensitive_values,
        legacy_words,
        partial_words,
        false,
    )
}
pub(super) fn decode_with_zero_width(
    raw: &[u8],
    requested: &str,
    sensitive_values: &[&str],
    legacy_words: bool,
    partial_words: bool,
    allow_zero_width: bool,
) -> Result<Subtitle, String> {
    let frame = response(raw, MAX_RESPONSE_BYTES as usize)?;
    if !frame.terminal {
        return Err("asr.incomplete_response".into());
    }
    let payload = payload(&frame, MAX_RESPONSE_BYTES as usize)?;
    if let Some(code) = frame.error_code {
        let mut error = extract_error_projection(
            None,
            Some("15"),
            &payload,
            &ErrorResponseHeaders::default(),
            sensitive_values,
        );
        error.vendor_code = Some(code.to_string());
        // Failed wire is saved before reaching here. It is not a successful
        // transcript and does not authorize automatic replay of audio.
        return Err(serde_json::to_string(&error).map_err(|_| "asr.invalid_response")?);
    }
    let value: Value = serde_json::from_slice(&payload).map_err(|_| "asr.invalid_response")?;
    decode_json_result(
        &value,
        requested,
        legacy_words,
        true,
        partial_words,
        allow_zero_width,
    )
}
pub(super) fn decode_recording_json(
    raw: &[u8],
    requested: &str,
    partial_words: bool,
) -> Result<Subtitle, String> {
    let value: Value = serde_json::from_slice(raw).map_err(|_| "asr.invalid_response")?;
    decode_json_result(&value, requested, false, false, partial_words, false)
}
pub(super) fn decode_recording_json_with_zero_width(
    raw: &[u8],
    requested: &str,
    partial_words: bool,
) -> Result<Subtitle, String> {
    let value: Value = serde_json::from_slice(raw).map_err(|_| "asr.invalid_response")?;
    decode_json_result(&value, requested, false, false, partial_words, true)
}
fn decode_json_result(
    value: &Value,
    requested: &str,
    legacy_words: bool,
    require_definite: bool,
    partial_words: bool,
    allow_zero_width: bool,
) -> Result<Subtitle, String> {
    let result = match &value["result"] {
        Value::Array(items) if items.len() == 1 => &items[0],
        value if value.is_object() => value,
        _ => return Err("asr.invalid_response".into()),
    };
    let utterances = result["utterances"]
        .as_array()
        .ok_or("asr.invalid_response")?;
    let mut cues = Vec::new();
    for (index, utterance) in utterances.iter().enumerate() {
        if require_definite && utterance["definite"] != true {
            return Err("asr.incomplete_response".into());
        }
        let start_ms = utterance["start_time"]
            .as_u64()
            .ok_or("asr.invalid_timing")?;
        let end_ms = utterance["end_time"]
            .as_u64()
            .filter(|end| {
                *end <= 14_400_000 && (*end > start_ms || (allow_zero_width && *end == start_ms))
            })
            .ok_or("asr.invalid_timing")?;
        let text = utterance["text"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or("asr.invalid_response")?
            .to_owned();
        let words = project_words(
            start_ms,
            end_ms,
            utterance["words"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|word| {
                    // Protocol-only spacing placeholders carry no acoustic range.
                    // Preserve the utterance text; neither invent time nor advance
                    // the word cursor. Legacy response recipes retain old bytes.
                    if !legacy_words
                        && word["text"].as_str().is_some_and(|text| {
                            !text.is_empty() && text.chars().all(char::is_whitespace)
                        })
                        && word["start_time"].as_i64() == Some(-1)
                        && word["end_time"].as_i64() == Some(-1)
                    {
                        return None;
                    }
                    Some((|| {
                        let text = word["text"]
                            .as_str()
                            .filter(|text| !text.trim().is_empty())?;
                        Some(WordSpan {
                            start_ms: word["start_time"].as_u64()?,
                            end_ms: word["end_time"].as_u64()?,
                            text: text.into(),
                            confidence: None,
                        })
                    })())
                }),
            partial_words,
        );
        cues.push(SubtitleCue {
            id: index as u64,
            start_ms,
            end_ms,
            end_estimated: false,
            text,
            words,
        });
    }
    if cues.is_empty()
        && (require_definite
            || result.get("text").and_then(Value::as_str) != Some("")
            || result
                .get("words")
                .is_some_and(|words| words.as_array().is_none_or(|words| !words.is_empty())))
    {
        return Err("asr.empty_response".into());
    }
    // The streaming service may auto-detect language without a language field;
    // retain the requested label only for that documented absence, never
    // overwrite an explicit contradictory detection if one is returned.
    let lang = if let Some(actual) = result.get("language").and_then(Value::as_str) {
        language(actual, requested)?
    } else {
        requested.to_owned()
    };
    Ok(Subtitle { cues, lang })
}

fn handshake_failure(
    error: HandshakeError<ClientHandshake<MaybeTlsStream<TcpStream>>>,
    secret: &str,
    task: &str,
) -> ProviderFailure {
    if let HandshakeError::Failure(WsError::Http(response)) = error {
        let status = response.status().as_u16();
        let headers = ErrorResponseHeaders::capture(|name| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
        });
        let raw = response.body().as_deref().unwrap_or_default();
        let details = extract_error_with_headers(status, raw, &headers, &[secret]);
        let error = classify_http_failure(status, raw, &details, None, task, true);
        return ProviderFailure {
            error,
            details: Some(Box::new(details)),
        };
    }
    before_send("asr.websocket_handshake_failed").into()
}

#[cfg(test)]
mod deadline_tests {
    use super::*;

    #[test]
    fn paced_four_hour_file_keeps_response_budget_after_final_audio() {
        for channels in [1, 2] {
            let wave = Wave {
                offset: 44,
                bytes: 16_000 * 14_400 * u64::from(channels) * 2,
                channels,
                rate: 16_000,
            };
            assert_eq!(
                file_deadline_budget(&wave, 3_600_000),
                Duration::from_secs(18_000)
            );
        }
        let short = Wave {
            offset: 44,
            bytes: 32_000,
            channels: 1,
            rate: 16_000,
        };
        assert_eq!(file_deadline_budget(&short, 2_000), Duration::from_secs(3));
    }
}
