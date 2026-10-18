//! Official pre-recorded-file WS path; no public URL or OMP server required.
//! https://docs.volcengine.com/docs/DoubaoVoice/bidirectional-streaming-automatic-speech-recognition-websocket
//! The final binary response is returned intact. Payload JSON is decoded only
//! later, after the executor's raw-response transaction.
use super::*;
use flate2::read::GzDecoder;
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
}
fn file_deadline_budget(wave: &Wave, response_timeout_ms: u64) -> Duration {
    // Local files are sent at real-time pace. The ordinary request timeout is
    // additional response/connection budget, not a one-hour audio-length cap.
    let frames = wave.bytes / (u64::from(wave.channels) * 2);
    Duration::from_millis(frames.div_ceil(16))
        .saturating_add(Duration::from_millis(response_timeout_ms))
}
fn inspect_wave(file: &mut File) -> Result<Wave, ProviderError> {
    let bad = || invalid("asr.requires_16khz_pcm16_wav");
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
                || rate != 16000
                || bits != 16
                || block != channel * 2
                || byte_rate != rate * u32::from(block)
            {
                return Err(bad());
            }
            channels = Some(channel);
        } else if &chunk[..4] == b"data" && data.replace((offset, size)).is_some() {
            return Err(bad());
        }
        file.seek(SeekFrom::Start(end + size % 2))
            .map_err(|_| bad())?;
    }
    let channels = channels.ok_or_else(bad)?;
    let (offset, bytes) = data.ok_or_else(bad)?;
    if bytes == 0
        || bytes % (u64::from(channels) * 2) != 0
        || bytes / (u64::from(channels) * 2) > 16000 * 14400
    {
        return Err(bad());
    }
    Ok(Wave {
        offset,
        bytes,
        channels,
    })
}

fn frame(kind: u8, flags: u8, json: bool, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x11, kind << 4 | flags, u8::from(json) << 4, 0];
    bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes
}
struct Response<'a> {
    terminal: bool,
    error_code: Option<u32>,
    compression: u8,
    payload: &'a [u8],
}
fn response(raw: &[u8]) -> Result<Response<'_>, String> {
    if raw.len() < 8 || raw.len() as u64 > MAX_RESPONSE_BYTES || raw[0] >> 4 != 1 {
        return Err("asr.invalid_response".into());
    }
    let header = usize::from(raw[0] & 15) * 4;
    let kind = raw[1] >> 4;
    let flags = raw[1] & 15;
    let compression = raw[2] & 15;
    if header < 4 || header > raw.len() || compression > 1 || flags > 3 || !matches!(kind, 9 | 15) {
        return Err("asr.invalid_response".into());
    }
    let mut offset = header;
    let error_code = if kind == 15 {
        let code = raw.get(offset..offset + 4).ok_or("asr.invalid_response")?;
        offset += 4;
        Some(u32::from_be_bytes(
            code.try_into().map_err(|_| "asr.invalid_response")?,
        ))
    } else {
        if flags & 1 != 0 {
            offset += 4;
        }
        None
    };
    let size = raw.get(offset..offset + 4).ok_or("asr.invalid_response")?;
    let size = u32::from_be_bytes(size.try_into().map_err(|_| "asr.invalid_response")?) as usize;
    offset += 4;
    if size != raw.len().saturating_sub(offset) {
        return Err("asr.invalid_response".into());
    }
    Ok(Response {
        terminal: flags & 2 != 0 || kind == 15,
        error_code,
        compression,
        payload: &raw[offset..],
    })
}

pub(super) fn send_file(
    config: &CloudAsrConfig,
    secret: Secret,
    input: &AudioRequest,
    task: &str,
) -> Result<Vec<u8>, ProviderError> {
    let mut file = File::open(&input.audio_path).map_err(|_| invalid("asr.audio_unavailable"))?;
    let wave = inspect_wave(&mut file)?;
    file.seek(SeekFrom::Start(0))
        .map_err(|_| invalid("asr.audio_unavailable"))?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let n = file
            .read(&mut buffer)
            .map_err(|_| invalid("asr.audio_unavailable"))?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    if format!("{:x}", hash.finalize()) != input.source_hash.to_ascii_lowercase() {
        return Err(invalid("asr.source_changed"));
    }
    file.seek(SeekFrom::Start(wave.offset))
        .map_err(|_| invalid("asr.audio_unavailable"))?;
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
    let control = stream
        .try_clone()
        .map_err(|_| before_send("asr.connection_failed"))?;
    let ws_config = WebSocketConfig::default()
        .max_message_size(Some(MAX_RESPONSE_BYTES as usize))
        .max_frame_size(Some(MAX_RESPONSE_BYTES as usize));
    let (mut socket, _) =
        tungstenite::client_tls_with_config(request, stream, Some(ws_config), None)
            .map_err(|error| handshake_failure(error, secret.expose()))?;
    control
        .set_read_timeout(Some(Duration::from_millis(10)))
        .map_err(|_| before_send("asr.connection_failed"))?;
    let payload = serde_json::json!({"user":{"uid":"omp-client"},"audio":{"format":"pcm","codec":"raw","rate":16000,"bits":16,"channel":wave.channels},"request":{"model_name":config.model,"show_utterances":true,"result_type":"full","enable_itn":true,"enable_punc":true}});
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
    let packet_bytes = (16000 * PACKET_MS / 1000 * u64::from(wave.channels) * 2) as usize;
    let mut packet = vec![0; packet_bytes];
    let mut left = wave.bytes;
    let mut next_send = Instant::now();
    loop {
        if Instant::now() >= deadline {
            return Err(ambiguous(task));
        }
        if left > 0 && Instant::now() >= next_send {
            let n = packet_bytes.min(left as usize);
            file.read_exact(&mut packet[..n])
                .map_err(|_| ambiguous(task))?;
            left -= n as u64;
            socket
                .send(Message::Binary(
                    frame(2, if left == 0 { 2 } else { 0 }, false, &packet[..n]).into(),
                ))
                .map_err(|_| ambiguous(task))?;
            next_send += Duration::from_millis(PACKET_MS);
        }
        match socket.read() {
            Ok(Message::Binary(bytes)) => {
                let parsed = response(&bytes).map_err(|_| ambiguous(task))?;
                if parsed.terminal {
                    if left != 0 && parsed.error_code.is_none() {
                        return Err(ambiguous(task));
                    }
                    // Exact final wire frame, including final/error flags and
                    // gzip bytes. Interpretation belongs to post-save decode.
                    return Ok(bytes.to_vec());
                }
            }
            Ok(Message::Ping(_)) => socket.flush().map_err(|_| ambiguous(task))?,
            Ok(Message::Close(_)) => return Err(ambiguous(task)),
            Ok(_) => {}
            Err(WsError::Io(ref error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return Err(ambiguous(task)),
        }
    }
}

pub(super) fn decode(
    raw: &[u8],
    requested: &str,
    sensitive_values: &[&str],
) -> Result<Subtitle, String> {
    let frame = response(raw)?;
    if !frame.terminal {
        return Err("asr.incomplete_response".into());
    }
    let payload = if frame.compression == 1 {
        let mut output = Vec::new();
        GzDecoder::new(frame.payload)
            .take(MAX_RESPONSE_BYTES + 1)
            .read_to_end(&mut output)
            .map_err(|_| "asr.invalid_response")?;
        if output.len() as u64 > MAX_RESPONSE_BYTES {
            return Err("asr.response_too_large".into());
        }
        output
    } else {
        frame.payload.to_vec()
    };
    if let Some(code) = frame.error_code {
        let mut error = extract_cloud_asr_error(101, &payload, None, sensitive_values);
        error.vendor_code = Some(code.to_string());
        // Failed wire is saved before reaching here. It is not a successful
        // transcript and does not authorize automatic replay of audio.
        return Err(serde_json::to_string(&error).map_err(|_| "asr.invalid_response")?);
    }
    let value: Value = serde_json::from_slice(&payload).map_err(|_| "asr.invalid_response")?;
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
        if utterance["definite"] != true {
            return Err("asr.incomplete_response".into());
        }
        let start_ms = utterance["start_time"]
            .as_u64()
            .ok_or("asr.invalid_timing")?;
        let end_ms = utterance["end_time"]
            .as_u64()
            .filter(|end| *end <= 14_400_000 && *end > start_ms)
            .ok_or("asr.invalid_timing")?;
        let text = utterance["text"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or("asr.invalid_response")?
            .to_owned();
        let mut words = Vec::new();
        let mut previous = start_ms;
        for word in utterance["words"].as_array().into_iter().flatten() {
            let valid = word["start_time"]
                .as_u64()
                .zip(word["end_time"].as_u64())
                .zip(word["text"].as_str());
            if let Some(((start, end), text)) = valid.filter(|((start, end), text)| {
                *start >= previous && *start < *end && *end <= end_ms && !text.trim().is_empty()
            }) {
                words.push(WordSpan {
                    start_ms: start,
                    end_ms: end,
                    text: text.into(),
                    confidence: None,
                });
                previous = end;
            } else {
                words.clear();
                break;
            }
        }
        cues.push(SubtitleCue {
            id: index as u64,
            start_ms,
            end_ms,
            end_estimated: false,
            text,
            words,
        });
    }
    if cues.is_empty() {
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
) -> ProviderError {
    if let HandshakeError::Failure(WsError::Http(response)) = error {
        let status = response.status().as_u16();
        let request_id = response
            .headers()
            .get("x-tt-logid")
            .and_then(|v| v.to_str().ok());
        let details = extract_cloud_asr_error(
            status,
            response.body().as_deref().unwrap_or_default(),
            request_id,
            &[secret],
        );
        let detail = serde_json::to_string(&details).unwrap_or_else(|_| format!("HTTP {status}"));
        if status == 429 {
            return ProviderError::RateLimited { retry_after: None };
        }
        if (400..500).contains(&status) {
            return ProviderError::RejectedPermanent {
                code: u32::from(status),
                detail,
            };
        }
        if (500..600).contains(&status) {
            // The upgrade was rejected before any ASR configuration or audio
            // frame was sent. Unlike POST 5xx, this proves no inference ran.
            return ProviderError::Unavailable {
                source_detail: detail,
            };
        }
        // No full-client config/audio was sent when the WS upgrade failed.
        return before_send(&detail);
    }
    before_send("asr.websocket_handshake_failed")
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
        };
        assert_eq!(file_deadline_budget(&short, 2_000), Duration::from_secs(3));
    }
}
