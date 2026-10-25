#![cfg(feature = "http")]
use base64::Engine as _;
use futures::executor::block_on;
use linewise_providers::{
    availability::{check, AvailabilityTarget, ServiceCheckStatus},
    cloud_asr::{CloudAsrConfig, CloudAsrKind},
    config::{ChatProfile, MemorySecrets},
    realtime_asr::{RealtimeAsrConfig, RealtimeAsrKind},
};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tungstenite::{
    handshake::server::{Request, Response},
    Message,
};

const KEY: &str = "synthetic-explicit-check-key";
const CHECK_PCM: &[u8] = include_bytes!("../assets/service-check-hello.pcm");
fn secrets() -> Arc<MemorySecrets> {
    let secrets = Arc::new(MemorySecrets::default());
    secrets.insert("version-1".into(), KEY.into()).unwrap();
    secrets
}
fn chat(endpoint: String, timeout_ms: u64) -> AvailabilityTarget {
    AvailabilityTarget::Chat(ChatProfile {
        id: "explicit-check".into(),
        endpoint,
        model: "configured-model".into(),
        credential_ref: "version-1".into(),
        timeout_ms,
        request_options: None,
        max_concurrency: None,
    })
}
fn request(socket: &mut TcpStream) -> Vec<u8> {
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut input = Vec::new();
    let mut bytes = [0; 8192];
    loop {
        let count = socket.read(&mut bytes).unwrap();
        assert!(count > 0);
        input.extend_from_slice(&bytes[..count]);
        if let Some(end) = input.windows(4).position(|part| part == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&input[..end]);
            let length = headers
                .lines()
                .find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .unwrap();
            if input.len() == end + 4 + length {
                return input;
            }
        }
        assert!(input.len() < 64_000);
    }
}
fn http(status: u16, body: Value, delay: Duration) -> (String, JoinHandle<Vec<u8>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/check", listener.local_addr().unwrap());
    let worker = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let input = request(&mut socket);
        thread::sleep(delay);
        let body = body.to_string();
        let _ = write!(socket, "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nX-Request-Id: explicit-check-request\r\nConnection: close\r\n\r\n{body}", body.len());
        input
    });
    (endpoint, worker)
}

#[test]
fn chat_check_uses_configured_model_and_actual_json_dialogue_not_model_catalog() {
    let (endpoint, server) = http(
        200,
        json!({"choices":[{"finish_reason":"stop","message":{"content":"{\"ok\":true}"}}]}),
        Duration::ZERO,
    );
    let outcome = block_on(check(chat(endpoint, 2000), secrets()));
    let wire = server.join().unwrap();
    let end = wire
        .windows(4)
        .position(|part| part == b"\r\n\r\n")
        .unwrap();
    let headers = String::from_utf8_lossy(&wire[..end]).to_ascii_lowercase();
    assert!(headers.starts_with("post /check "));
    assert!(headers.contains(&format!("authorization: bearer {KEY}")));
    let body: Value = serde_json::from_slice(&wire[end + 4..]).unwrap();
    assert_eq!(body["model"], "configured-model");
    assert_eq!(body["response_format"]["type"], "json_object");
    assert_eq!(body["stream"], false);
    assert_eq!(outcome.status, ServiceCheckStatus::Available);
    assert!(!serde_json::to_string(&outcome).unwrap().contains(KEY));
}

#[test]
fn bad_key_and_bad_model_preserve_redacted_vendor_reason_and_request_id() {
    for (status, code) in [(401, "invalid_api_key"), (404, "model_not_found")] {
        let (endpoint, server) = http(
            status,
            json!({"error":{"code":code,"message":format!("Rejected {KEY}")}}),
            Duration::ZERO,
        );
        let outcome = block_on(check(chat(endpoint, 2000), secrets()));
        server.join().unwrap();
        assert_eq!(outcome.status, ServiceCheckStatus::Failed);
        assert_eq!(outcome.code, "service_check.provider_rejected");
        assert_eq!(outcome.http_status, Some(status));
        assert_eq!(outcome.provider_code.as_deref(), Some(code));
        assert_eq!(
            outcome.request_id.as_deref(),
            Some("explicit-check-request")
        );
        assert!(!serde_json::to_string(&outcome).unwrap().contains(KEY));
    }
}

#[test]
fn timeout_returns_unknown_without_retry_and_joins_the_http_check_worker() {
    let (endpoint, server) = http(200, json!({}), Duration::from_millis(350));
    let started = Instant::now();
    let outcome = block_on(check(chat(endpoint, 80), secrets()));
    assert_eq!(
        outcome.status,
        ServiceCheckStatus::Unverified,
        "{outcome:?}"
    );
    assert_eq!(outcome.code, "service_check.result_unknown");
    assert_eq!(outcome.message, "等待文字服务响应超时；请求结果未知。");
    assert!(started.elapsed() < Duration::from_secs(2));
    server.join().unwrap();
}

#[test]
fn malformed_successful_chat_response_is_not_accepted_as_available() {
    let (endpoint, server) = http(
        200,
        json!({"choices":[{"finish_reason":"stop","message":{"content":"not JSON"}}]}),
        Duration::ZERO,
    );
    let outcome = block_on(check(chat(endpoint, 2000), secrets()));
    server.join().unwrap();
    assert_eq!(outcome.status, ServiceCheckStatus::Failed);
    assert_eq!(outcome.code, "service_check.invalid_chat_response");
}

#[test]
fn file_check_sends_own_pcm_and_empty_recognition_is_unverified_not_bad_key() {
    let (endpoint, server) = http(
        200,
        json!({"language":"english","segments":[],"words":[]}),
        Duration::ZERO,
    );
    let outcome = block_on(check(
        AvailabilityTarget::FileSpeech(CloudAsrConfig {
            provider: CloudAsrKind::OpenAiWhisper,
            endpoint,
            model: "whisper-1".into(),
            credential_ref: "version-1".into(),
            timeout_ms: 2000,
        }),
        secrets(),
    ));
    let wire = server.join().unwrap();
    let text = String::from_utf8_lossy(&wire);
    assert!(text.contains("filename=\"audio.wav\""));
    assert!(text.contains("RIFF"));
    assert!(text.contains("whisper-1"));
    assert_eq!(CHECK_PCM.len(), 32_000);
    assert!(wire.windows(CHECK_PCM.len()).any(|part| part == CHECK_PCM));
    assert_eq!(outcome.status, ServiceCheckStatus::Unverified);
    assert_eq!(outcome.code, "service_check.no_speech");
}

fn live_server(auth_error: bool, final_result: bool) -> (AvailabilityTarget, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}/live", listener.local_addr().unwrap());
    let worker = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(12)))
            .unwrap();
        #[allow(clippy::result_large_err)]
        let mut socket =
            tungstenite::accept_hdr(stream, |request: &Request, mut response: Response| {
                assert_eq!(request.headers()["xi-api-key"], KEY);
                assert!(request
                    .uri()
                    .query()
                    .unwrap()
                    .contains("model_id=scribe_v2_realtime"));
                response
                    .headers_mut()
                    .insert("x-request-id", "live-check-request".parse().unwrap());
                Ok(response)
            })
            .unwrap();
        if auth_error {
            socket.send(Message::Text(json!({"message_type":"auth_error","message":format!("Not authenticated {KEY}")}).to_string().into())).unwrap();
        }
        let mut received_pcm = Vec::new();
        while let Ok(message) = socket.read() {
            match message {
                Message::Text(text) => {
                    let value: Value = serde_json::from_str(&text).unwrap();
                    received_pcm.extend(
                        base64::engine::general_purpose::STANDARD
                            .decode(value["audio_base_64"].as_str().unwrap())
                            .unwrap(),
                    );
                    if !auth_error && value["commit"] == true {
                        assert_eq!(received_pcm, CHECK_PCM);
                    }
                    if value["commit"] == true && final_result {
                        socket
                            .send(Message::Text(
                                json!({"message_type":"committed_transcript","text":""})
                                    .to_string()
                                    .into(),
                            ))
                            .unwrap();
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    });
    (
        AvailabilityTarget::RealtimeSpeech(RealtimeAsrConfig {
            provider: RealtimeAsrKind::ElevenLabs,
            endpoint,
            model: "scribe_v2_realtime".into(),
            credential_ref: "version-1".into(),
            resource_id: None,
            sample_rate_hz: 16000,
        }),
        worker,
    )
}

#[test]
fn realtime_checks_actual_final_or_vendor_auth_failure_and_joins_actor() {
    for auth_error in [false, true] {
        let (target, server) = live_server(auth_error, !auth_error);
        let outcome = block_on(check(target, secrets()));
        server.join().unwrap();
        if auth_error {
            assert_eq!(outcome.status, ServiceCheckStatus::Failed);
            assert_eq!(outcome.provider_code.as_deref(), Some("auth_error"));
            assert_eq!(outcome.request_id.as_deref(), Some("live-check-request"));
        } else {
            assert_eq!(outcome.status, ServiceCheckStatus::Available);
        }
        assert!(!serde_json::to_string(&outcome).unwrap().contains(KEY));
    }
}

#[test]
fn websocket_upgrade_alone_never_claims_service_available() {
    let (target, server) = live_server(false, false);
    let outcome = block_on(check(target, secrets()));
    server.join().unwrap();
    assert_eq!(outcome.status, ServiceCheckStatus::Unverified);
    assert_eq!(outcome.code, "service_check.no_final_response");
}

#[test]
fn doubao_no_transcript_final_is_unverified_not_bad_configuration() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}/live", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        #[allow(clippy::result_large_err)]
        let mut socket =
            tungstenite::accept_hdr(stream, |request: &Request, mut response: Response| {
                assert_eq!(request.headers()["x-api-key"], KEY);
                response
                    .headers_mut()
                    .insert("x-tt-logid", "no-transcript-check".parse().unwrap());
                Ok(response)
            })
            .unwrap();
        let initial = socket.read().unwrap().into_data();
        assert_eq!(initial[1], 0x10);
        let mut received = Vec::new();
        while let Ok(Message::Binary(frame)) = socket.read() {
            received.extend_from_slice(&frame[8..]);
            if frame[1] & 2 != 0 {
                break;
            }
        }
        assert_eq!(received, CHECK_PCM);
        let payload = br#"{"audio_info":{"duration":1000},"result":{"utterances":[]}}"#;
        let mut frame = vec![0x11, 0x92, 0x10, 0];
        frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        frame.extend_from_slice(payload);
        socket.send(Message::Binary(frame.into())).unwrap();
        let _ = socket.read();
    });
    let outcome = block_on(check(
        AvailabilityTarget::RealtimeSpeech(RealtimeAsrConfig {
            provider: RealtimeAsrKind::Doubao,
            endpoint,
            model: "bigmodel".into(),
            credential_ref: "version-1".into(),
            resource_id: None,
            sample_rate_hz: 16000,
        }),
        secrets(),
    ));
    server.join().unwrap();
    assert_eq!(outcome.status, ServiceCheckStatus::Unverified);
    assert_eq!(outcome.code, "asr.no_transcript");
    assert_eq!(outcome.request_id.as_deref(), Some("no-transcript-check"));
    assert!(!serde_json::to_string(&outcome).unwrap().contains(KEY));
}

#[test]
fn explicit_chat_check_uses_the_same_deepseek_thinking_option_as_production() {
    for mode in [None, Some("disabled"), Some("enabled")] {
        let (endpoint, server) = http(
            200,
            json!({"choices":[{"finish_reason":"stop","message":{"content":"{\"ok\":true}"}}]}),
            Duration::ZERO,
        );
        let AvailabilityTarget::Chat(mut profile) = chat(endpoint, 2000) else {
            unreachable!()
        };
        profile.request_options = mode.map(|mode| {
            serde_json::from_value(json!({"dialect":"deepseek","thinking":mode})).unwrap()
        });
        let outcome = block_on(check(AvailabilityTarget::Chat(profile), secrets()));
        let wire = server.join().unwrap();
        let end = wire
            .windows(4)
            .position(|part| part == b"\r\n\r\n")
            .unwrap();
        let body: Value = serde_json::from_slice(&wire[end + 4..]).unwrap();
        if let Some(mode) = mode {
            assert_eq!(body["thinking"], json!({"type":mode}));
        } else {
            assert!(body.get("thinking").is_none());
        }
        assert!(body.get("extra_body").is_none());
        assert_eq!(outcome.status, ServiceCheckStatus::Available);
    }
}

#[test]
fn optional_batch_review_check_forces_only_explicit_deepseek_thinking_on() {
    for configured in [false, true] {
        let (endpoint, server) = http(
            200,
            json!({"choices":[{"finish_reason":"stop","message":{"content":"{\"ok\":true}"}}]}),
            Duration::ZERO,
        );
        let AvailabilityTarget::Chat(mut profile) = chat(endpoint, 2000) else {
            unreachable!()
        };
        if configured {
            profile.request_options =
                serde_json::from_value(json!({"dialect":"deepseek","thinking":"disabled"}))
                    .unwrap();
        }
        let outcome = block_on(check(AvailabilityTarget::BatchReview(profile), secrets()));
        let wire = server.join().unwrap();
        let end = wire.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let body: Value = serde_json::from_slice(&wire[end + 4..]).unwrap();
        if configured {
            assert_eq!(body["thinking"]["type"], "enabled");
        } else {
            assert!(body.get("thinking").is_none());
        }
        assert_eq!(outcome.status, ServiceCheckStatus::Available);
    }
}

#[test]
fn prompt_json_settings_check_uses_same_wire_and_still_rejects_non_json() {
    for review in [false, true] {
        for (content, expected) in [
            (r#"{"ok":true}"#, ServiceCheckStatus::Available),
            ("not JSON", ServiceCheckStatus::Failed),
        ] {
            let (endpoint, server) = http(
                200,
                json!({"choices":[{"finish_reason":"stop","message":{"content":content}}]}),
                Duration::ZERO,
            );
            let AvailabilityTarget::Chat(mut profile) = chat(endpoint, 2000) else {
                unreachable!()
            };
            profile.request_options =
                Some(linewise_providers::config::ChatRequestOptions::PromptJson);
            let target = if review {
                AvailabilityTarget::BatchReview(profile)
            } else {
                AvailabilityTarget::Chat(profile)
            };
            let outcome = block_on(check(target, secrets()));
            let bytes = server.join().unwrap();
            let end = bytes.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            let wire: Value = serde_json::from_slice(&bytes[end + 4..]).unwrap();
            assert!(wire.get("response_format").is_none());
            assert!(wire.get("thinking").is_none());
            assert_eq!(outcome.status, expected);
        }
    }
}
