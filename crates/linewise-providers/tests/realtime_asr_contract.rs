#![cfg(feature = "realtime")]

use base64::{engine::general_purpose::STANDARD, Engine};
use linewise_providers::{
    config::MemorySecrets,
    realtime_asr::{
        RealtimeAsrConfig, RealtimeAsrEvent, RealtimeAsrEventKind, RealtimeAsrKind,
        RealtimeAsrSession,
    },
};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{mpsc, Arc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tungstenite::{
    handshake::server::{Request, Response},
    Message, WebSocket,
};

const KEY: &str = "controlled-synthetic-key";

fn config(endpoint: String) -> RealtimeAsrConfig {
    RealtimeAsrConfig {
        provider: RealtimeAsrKind::ElevenLabs,
        endpoint,
        model: "scribe_v2_realtime".into(),
        credential_ref: "test-key".into(),
        resource_id: None,
        sample_rate_hz: 16_000,
    }
}
fn session(endpoint: String) -> RealtimeAsrSession {
    let secrets = Arc::new(MemorySecrets::default());
    secrets.insert("test-key".into(), KEY.into()).unwrap();
    RealtimeAsrSession::connect(config(endpoint), secrets).unwrap()
}
fn server(run: impl FnOnce(WebSocket<TcpStream>) + Send + 'static) -> (String, JoinHandle<()>) {
    server_with_request_id(None, run)
}
fn server_with_request_id(
    request_id: Option<&'static str>,
    run: impl FnOnce(WebSocket<TcpStream>) + Send + 'static,
) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}/realtime", listener.local_addr().unwrap());
    let worker = thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        // The callback's HTTP error type is fixed by tungstenite's public API.
        #[allow(clippy::result_large_err)]
        let socket =
            tungstenite::accept_hdr(socket, |request: &Request, mut response: Response| {
                assert_eq!(request.headers()["xi-api-key"], KEY);
                let query = request.uri().query().unwrap();
                assert!(query.contains("model_id=scribe_v2_realtime"));
                assert!(query.contains("audio_format=pcm_16000"));
                assert!(query.contains("commit_strategy=manual"));
                assert!(query.contains("include_timestamps=false"));
                assert!(!request.uri().to_string().contains(KEY));
                if let Some(request_id) = request_id {
                    response
                        .headers_mut()
                        .insert("x-request-id", request_id.parse().unwrap());
                }
                Ok(response)
            })
            .unwrap();
        run(socket);
    });
    (endpoint, worker)
}
fn receive_audio(socket: &mut WebSocket<TcpStream>) -> (Vec<u8>, bool) {
    let text = socket.read().unwrap().into_text().unwrap();
    let value: Value = serde_json::from_str(text.as_str()).unwrap();
    assert_eq!(value["message_type"], "input_audio_chunk");
    (
        STANDARD
            .decode(value["audio_base_64"].as_str().unwrap())
            .unwrap(),
        value["commit"].as_bool().unwrap(),
    )
}
fn send(socket: &mut WebSocket<TcpStream>, value: Value) {
    socket
        .send(Message::Text(value.to_string().into()))
        .unwrap();
}
fn wait_for(
    session: &RealtimeAsrSession,
    matches: impl Fn(&RealtimeAsrEventKind) -> bool,
) -> Vec<RealtimeAsrEvent> {
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut observed = vec![];
    while Instant::now() < deadline {
        observed.extend(session.drain_events().unwrap());
        if observed.iter().any(|event| matches(&event.event)) {
            return observed;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("Expected realtime event was not observed: {observed:?}");
}

#[test]
fn manual_finish_sends_real_audio_once_and_partial_replaces_the_whole_answer() {
    let (endpoint, server) = server(|mut socket| {
        assert_eq!(receive_audio(&mut socket), (vec![1, 0, 2, 0], false));
        send(
            &mut socket,
            json!({"message_type":"partial_transcript","text":"hel"}),
        );
        send(
            &mut socket,
            json!({"message_type":"partial_transcript","text":"hello"}),
        );
        assert_eq!(receive_audio(&mut socket), (vec![3, 0, 4, 0], true));
        send(
            &mut socket,
            json!({"message_type":"committed_transcript","text":"Hello."}),
        );
        assert!(matches!(socket.read().unwrap(), Message::Close(_)));
    });
    let session = session(endpoint);
    session.append_pcm(vec![1, 0, 2, 0]).unwrap();
    session.append_pcm(vec![3, 0, 4, 0]).unwrap();
    let drafts = wait_for(
        &session,
        |event| matches!(event, RealtimeAsrEventKind::DraftReplace { text } if text == "hello"),
    );
    assert!(!drafts.iter().any(|event| matches!(&event.event, RealtimeAsrEventKind::DraftReplace { text } if text == "helhello")));
    session.finish_input().unwrap();
    assert_eq!(
        session.append_pcm(vec![5, 0]).unwrap_err(),
        "asr.input_finished"
    );
    session.wait_closed().unwrap();
    let final_events = session.drain_events().unwrap();
    assert!(
        matches!(&final_events.last().unwrap().event, RealtimeAsrEventKind::Completed { text } if text == "Hello."),
        "Actual final events: {final_events:?}"
    );
    assert!(final_events.last().unwrap().seq > drafts.last().unwrap().seq);
    server.join().unwrap();
}

#[test]
fn committed_prefix_and_replaced_partial_ignore_delayed_timestamp_duplicates() {
    let (endpoint, server) = server(|mut socket| {
        let _ = receive_audio(&mut socket);
        send(
            &mut socket,
            json!({"message_type":"committed_transcript","text":"Hello."}),
        );
        send(
            &mut socket,
            json!({"message_type":"partial_transcript","text":"wor"}),
        );
        send(
            &mut socket,
            json!({"message_type":"committed_transcript_with_timestamps","text":"Hello."}),
        );
        send(
            &mut socket,
            json!({"message_type":"partial_transcript","text":"world"}),
        );
        let (_, committed) = receive_audio(&mut socket);
        assert!(committed);
        send(
            &mut socket,
            json!({"message_type":"committed_transcript","text":"world!"}),
        );
        let _ = socket.read();
    });
    let session = session(endpoint);
    session.append_pcm(vec![1, 0]).unwrap();
    session.append_pcm(vec![2, 0]).unwrap();
    wait_for(
        &session,
        |event| matches!(event, RealtimeAsrEventKind::DraftReplace { text } if text == "Hello. world"),
    );
    session.finish_input().unwrap();
    session.wait_closed().unwrap();
    let final_events = session.drain_events().unwrap();
    assert!(final_events.iter().any(|event| matches!(&event.event, RealtimeAsrEventKind::Completed { text } if text == "Hello. world!")), "Actual final events: {final_events:?}");
    server.join().unwrap();
}

#[test]
fn cancellation_invalidates_old_drafts_and_wait_closed_joins_the_actor() {
    let (release, wait_release) = mpsc::channel();
    let (endpoint, server) = server(move |mut socket| {
        let _ = receive_audio(&mut socket);
        send(
            &mut socket,
            json!({"message_type":"partial_transcript","text":"old draft"}),
        );
        wait_release.recv_timeout(Duration::from_secs(4)).unwrap();
        let _ = socket.send(Message::Text(
            json!({"message_type":"committed_transcript","text":"stale final"})
                .to_string()
                .into(),
        ));
    });
    let session = session(endpoint);
    session.append_pcm(vec![1, 0]).unwrap();
    session.append_pcm(vec![2, 0]).unwrap();
    let old = wait_for(&session, |event| {
        matches!(event, RealtimeAsrEventKind::DraftReplace { .. })
    });
    session.cancel().unwrap();
    release.send(()).unwrap();
    session.wait_closed().unwrap();
    let events = session.drain_events().unwrap();
    assert_eq!(events.len(), 1);
    assert!(
        matches!(&events[0].event, RealtimeAsrEventKind::Failed { code, .. } if code == "asr.cancelled")
    );
    assert!(events[0].seq > old.last().unwrap().seq);
    session.wait_closed().unwrap();
    server.join().unwrap();
}

#[test]
fn server_error_preserves_vendor_code_and_message_but_redacts_the_current_key() {
    let (endpoint, server) = server(|mut socket| {
        send(
            &mut socket,
            json!({"message_type":"auth_error","code":"invalid_api_key","error":format!("Account rejected credential {KEY}"),"request_id":format!("trace-{KEY}")}),
        );
        let _ = socket.read();
    });
    let session = session(endpoint);
    session.wait_closed().unwrap();
    let events = session.drain_events().unwrap();
    assert!(
        matches!(&events[0].event, RealtimeAsrEventKind::Failed { code, message, .. }
        if code == "invalid_api_key" && message.contains("Account rejected credential") && message.contains("[REDACTED]") && !message.contains(KEY))
    );
    let wire = serde_json::to_value(&events[0]).unwrap();
    assert_eq!(wire["ws_message_type"], "auth_error");
    assert_eq!(wire["request_id"], "trace-[REDACTED]");
    assert!(wire.get("http_status").is_none());
    assert!(wire.get("ws_close_code").is_none());
    server.join().unwrap();
}

#[test]
fn numeric_business_code_and_upgrade_request_id_stay_distinct_from_websocket_status() {
    let (endpoint, server) = server_with_request_id(Some("upgrade-trace"), |mut socket| {
        send(
            &mut socket,
            json!({"message_type":"error","code":1234,"message":"Original reason"}),
        );
        let _ = socket.read();
    });
    let session = session(endpoint);
    session.wait_closed().unwrap();
    let events = session.drain_events().unwrap();
    let wire = serde_json::to_value(&events[0]).unwrap();
    assert_eq!(wire["code"], "1234");
    assert_eq!(wire["message"], "Original reason");
    assert_eq!(wire["ws_message_type"], "error");
    assert!(wire.get("http_status").is_none());
    assert_eq!(wire["request_id"], "upgrade-trace");
    server.join().unwrap();
}

#[test]
fn close_frame_preserves_actual_close_code_and_redacted_reason() {
    let (endpoint, server) = server(|mut socket| {
        socket
            .close(Some(tungstenite::protocol::CloseFrame {
                code: tungstenite::protocol::frame::coding::CloseCode::Policy,
                reason: format!("Policy denied {KEY}").into(),
            }))
            .unwrap();
    });
    let session = session(endpoint);
    session.wait_closed().unwrap();
    let events = session.drain_events().unwrap();
    let wire = serde_json::to_value(&events[0]).unwrap();
    assert_eq!(wire["ws_close_code"], 1008);
    assert_eq!(wire["message"], "Policy denied [REDACTED]");
    assert_eq!(wire["code"], "asr.connection_closed");
    assert!(wire.get("http_status").is_none());
    assert!(wire.get("ws_message_type").is_none());
    server.join().unwrap();
}

#[test]
fn close_without_final_never_promotes_a_partial_to_completed() {
    let (endpoint, server) = server(|mut socket| {
        let _ = receive_audio(&mut socket);
        send(
            &mut socket,
            json!({"message_type":"partial_transcript","text":"unfinished"}),
        );
        socket.close(None).unwrap();
    });
    let session = session(endpoint);
    session.append_pcm(vec![1, 0]).unwrap();
    session.append_pcm(vec![2, 0]).unwrap();
    session.wait_closed().unwrap();
    let events = session.drain_events().unwrap();
    assert!(events.iter().any(|event| matches!(&event.event, RealtimeAsrEventKind::DraftReplace { text } if text == "unfinished")));
    assert!(events
        .iter()
        .any(|event| matches!(&event.event, RealtimeAsrEventKind::Failed { .. })));
    assert!(!events
        .iter()
        .any(|event| matches!(&event.event, RealtimeAsrEventKind::Completed { .. })));
    server.join().unwrap();
}

#[test]
fn handshake_pending_queue_reports_full_and_cancellation_does_not_wait_for_a_reply() {
    for tls in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!(
            "{}://{}/realtime",
            if tls { "wss" } else { "ws" },
            listener.local_addr().unwrap()
        );
        let (accepted, connected) = mpsc::channel();
        let (release, wait_release) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            if tls {
                let mut header = [0; 5];
                socket.read_exact(&mut header).unwrap();
                assert_eq!(header[0], 22); // Actual TLS handshake record.
                let length = usize::from(u16::from_be_bytes([header[3], header[4]]));
                assert!((1..=16_384).contains(&length));
                let mut hello = vec![0; length];
                socket.read_exact(&mut hello).unwrap();
                assert_eq!(hello[0], 1); // ClientHello; no server TLS reply.
            } else {
                let mut request = Vec::new();
                let mut byte = [0];
                while !request.ends_with(b"\r\n\r\n") {
                    socket.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                    assert!(request.len() < 16_384);
                }
            }
            // The actor has sent the real TLS/HTTP handshake. Keep the peer
            // open without a reply until main explicitly releases it.
            accepted.send(()).unwrap();
            let _ = wait_release.recv();
            drop(socket);
        });
        let session = session(endpoint);
        connected.recv_timeout(Duration::from_secs(4)).unwrap();
        let mut accepted_audio = 0;
        loop {
            match session.append_pcm(vec![1, 0]) {
                Ok(()) => accepted_audio += 1,
                Err(code) => {
                    assert_eq!(code, "asr.audio_queue_full");
                    break;
                }
            }
            assert!(accepted_audio <= 64, "Audio queue must be bounded");
        }
        assert_eq!(accepted_audio, 64);
        session.cancel().unwrap();
        let (joined, completion) = mpsc::channel();
        let waiter = thread::spawn(move || {
            let result = session.wait_closed();
            let _ = joined.send(result);
        });
        let completed_while_peer_open = completion.recv_timeout(Duration::from_secs(4));
        // Failed cancellation must first release the peer and collect both
        // threads, and never count peer closure as successful cancellation.
        let released = release.send(());
        let server_result = server.join();
        let waiter_result = waiter.join();
        released.unwrap();
        server_result.unwrap();
        waiter_result.unwrap();
        assert!(
            completed_while_peer_open.is_ok(),
            "cancel must join the actor while the unresponsive peer is open; tls={tls}"
        );
        completed_while_peer_open.unwrap().unwrap();
    }
}

#[test]
fn rejected_handshake_exposes_the_service_error_instead_of_a_generic_failure() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}/realtime", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut request = vec![];
        let mut byte = [0];
        while !request.ends_with(b"\r\n\r\n") {
            socket.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
            assert!(request.len() < 16_384);
        }
        let body =
            json!({"detail":{"status":"quota_exceeded","message":format!("No credits for {KEY}")}})
                .to_string();
        let head = format!(
            "HTTP/1.1 429 Too Many Requests\r\nContent-Length: {}\r\nX-Request-Id: trace-{KEY}\r\nConnection: close\r\n\r\n",
            body.len(),
        );
        socket.write_all(head.as_bytes()).unwrap();
        // An HTTP response body need not share a TCP read with its headers.
        thread::sleep(Duration::from_millis(20));
        socket.write_all(body.as_bytes()).unwrap();
    });
    let session = session(endpoint);
    session.wait_closed().unwrap();
    let events = session.drain_events().unwrap();
    assert!(
        matches!(&events[0].event, RealtimeAsrEventKind::Failed { code, message, .. }
        if code == "quota_exceeded" && message.contains("No credits") && !message.contains(KEY)),
        "Actual rejection events: {events:?}"
    );
    let wire = serde_json::to_value(&events[0]).unwrap();
    assert_eq!(wire["http_status"], 429);
    assert_eq!(wire["request_id"], "trace-[REDACTED]");
    assert!(wire.get("ws_message_type").is_none());
    assert!(wire.get("ws_close_code").is_none());
    server.join().unwrap();
}

#[test]
fn old_failed_event_json_roundtrips_without_inventing_transport_fields() {
    let old = r#"{"seq":1,"kind":"failed","code":"asr.cancelled","message":"cancelled"}"#;
    let event: RealtimeAsrEvent = serde_json::from_str(old).unwrap();
    assert_eq!(serde_json::to_string(&event).unwrap(), old);
}

#[test]
fn unimplemented_providers_are_not_presented_as_working_connections() {
    let mut config = config("ws://127.0.0.1:1/realtime".into());
    config.provider = RealtimeAsrKind::OpenAi;
    assert_eq!(
        RealtimeAsrSession::connect(config, Arc::new(MemorySecrets::default()))
            .err()
            .unwrap(),
        "asr.realtime_provider_not_implemented"
    );
}

fn doubao_config(endpoint: String) -> RealtimeAsrConfig {
    RealtimeAsrConfig {
        provider: RealtimeAsrKind::Doubao,
        model: "bigmodel".into(),
        ..config(endpoint)
    }
}
fn doubao_session(endpoint: String) -> RealtimeAsrSession {
    let secrets = Arc::new(MemorySecrets::default());
    secrets.insert("test-key".into(), KEY.into()).unwrap();
    RealtimeAsrSession::connect(doubao_config(endpoint), secrets).unwrap()
}
fn doubao_server(
    run: impl FnOnce(WebSocket<TcpStream>) + Send + 'static,
) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "ws://{}/sauc/bigmodel_async",
        listener.local_addr().unwrap()
    );
    let worker = thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        #[allow(clippy::result_large_err)]
        let mut socket =
            tungstenite::accept_hdr(socket, |request: &Request, mut response: Response| {
                assert_eq!(request.headers()["x-api-key"], KEY);
                assert_eq!(
                    request.headers()["x-api-resource-id"],
                    "volc.seedasr.sauc.duration"
                );
                assert!(!request.headers()["x-api-request-id"].is_empty());
                assert!(request.headers().get("xi-api-key").is_none());
                assert!(request.uri().query().is_none());
                response
                    .headers_mut()
                    .insert("x-tt-logid", "doubao-upgrade-trace".parse().unwrap());
                Ok(response)
            })
            .unwrap();
        let message = socket.read().unwrap().into_data();
        assert_eq!(&message[..4], &[0x11, 0x10, 0x10, 0]);
        assert_eq!(
            u32::from_be_bytes(message[4..8].try_into().unwrap()) as usize,
            message.len() - 8
        );
        let value: Value = serde_json::from_slice(&message[8..]).unwrap();
        assert_eq!(
            value["audio"],
            json!({"format":"pcm","codec":"raw","rate":16000,"bits":16,"channel":1})
        );
        assert_eq!(value["request"]["model_name"], "bigmodel");
        assert_eq!(value["request"]["result_type"], "full");
        assert!(!message
            .windows(KEY.len())
            .any(|part| part == KEY.as_bytes()));
        run(socket);
    });
    (endpoint, worker)
}
fn doubao_audio(socket: &mut WebSocket<TcpStream>) -> (Vec<u8>, bool) {
    let frame = socket.read().unwrap().into_data();
    assert_eq!(frame[0], 0x11);
    assert!(matches!(frame[1], 0x20 | 0x22));
    assert_eq!(&frame[2..4], &[0, 0]);
    assert_eq!(
        u32::from_be_bytes(frame[4..8].try_into().unwrap()) as usize,
        frame.len() - 8
    );
    (frame[8..].to_vec(), frame[1] == 0x22)
}
fn doubao_response_bytes(value: Value, terminal: bool) -> Vec<u8> {
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(value.to_string().as_bytes()).unwrap();
    let payload = gzip.finish().unwrap();
    let mut frame = vec![0x11, if terminal { 0x93 } else { 0x91 }, 0x11, 0];
    frame.extend_from_slice(&(if terminal { -2i32 } else { 1i32 }).to_be_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(&payload);
    frame
}
fn doubao_response(socket: &mut WebSocket<TcpStream>, value: Value, terminal: bool) {
    socket
        .send(Message::Binary(
            doubao_response_bytes(value, terminal).into(),
        ))
        .unwrap();
}

#[test]
fn doubao_full_drafts_replace_and_manual_finish_sends_last_real_packet_once() {
    let (endpoint, server) = doubao_server(|mut socket| {
        assert_eq!(doubao_audio(&mut socket), (vec![1, 0, 2, 0], false));
        doubao_response(&mut socket, json!({"result":{"text":"你"}}), false);
        doubao_response(&mut socket, json!({"result":{"text":"你好"}}), false);
        assert_eq!(doubao_audio(&mut socket), (vec![3, 0, 4, 0], true));
        doubao_response(&mut socket, json!({"result":{"text":"你好世界"}}), true);
        assert!(matches!(socket.read().unwrap(), Message::Close(_)));
    });
    let session = doubao_session(endpoint);
    session.append_pcm(vec![1, 0, 2, 0]).unwrap();
    session.append_pcm(vec![3, 0, 4, 0]).unwrap();
    let drafts = wait_for(
        &session,
        |event| matches!(event,RealtimeAsrEventKind::DraftReplace{text} if text=="你好"),
    );
    assert!(!drafts.iter().any(
        |event| matches!(&event.event,RealtimeAsrEventKind::DraftReplace{text} if text=="你你好")
    ));
    session.finish_input().unwrap();
    session.wait_closed().unwrap();
    let events = session.drain_events().unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event.event, RealtimeAsrEventKind::Completed { .. }))
            .count(),
        1
    );
    assert!(
        matches!(&events.last().unwrap().event,RealtimeAsrEventKind::Completed{text} if text=="你好世界")
    );
    assert!(events.last().unwrap().seq > drafts.last().unwrap().seq);
    server.join().unwrap();
}

#[test]
fn doubao_empty_nonterminal_results_wait_for_real_transcript() {
    let (endpoint, server) = doubao_server(|mut socket| {
        for value in [
            json!({"audio_info":{"duration":0}}),
            json!({"result":null}),
            json!({"result":{}}),
            json!({"result":[]}),
            json!({"result":[{}]}),
            json!({"result":{"utterances":[]}}),
            json!({"result":{"duration":0}}),
        ] {
            if socket
                .send(Message::Binary(doubao_response_bytes(value, false).into()))
                .is_err()
            {
                return;
            }
        }
        if matches!(socket.read(), Ok(Message::Binary(_))) {
            if socket
                .send(Message::Binary(
                    doubao_response_bytes(json!({"result":{"text":"真实草稿"}}), false).into(),
                ))
                .is_err()
            {
                return;
            }
            if socket
                .send(Message::Binary(
                    doubao_response_bytes(json!({"result":{}}), false).into(),
                ))
                .is_err()
            {
                return;
            }
            if !matches!(socket.read(), Ok(Message::Binary(_))) {
                return;
            }
            let _ = socket.send(Message::Binary(
                doubao_response_bytes(json!({"result":{"text":"真实最终文字"}}), true).into(),
            ));
            let _ = socket.read();
        }
    });
    let session = doubao_session(endpoint);
    session.append_pcm(vec![1, 0, 2, 0]).unwrap();
    session.append_pcm(vec![3, 0, 4, 0]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut seen = Vec::new();
    loop {
        seen.extend(session.drain_events().unwrap());
        if seen.iter().any(|event| {
            matches!(&event.event, RealtimeAsrEventKind::DraftReplace { text } if text == "真实草稿")
                || matches!(&event.event, RealtimeAsrEventKind::Failed { .. })
        }) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "No draft or failure from fixture"
        );
        thread::sleep(Duration::from_millis(5));
    }
    if !seen
        .iter()
        .any(|event| matches!(event.event, RealtimeAsrEventKind::Failed { .. }))
    {
        session.finish_input().unwrap();
    }
    session.wait_closed().unwrap();
    seen.extend(session.drain_events().unwrap());
    server.join().unwrap();
    assert!(
        !seen
            .iter()
            .any(|event| matches!(event.event, RealtimeAsrEventKind::Failed { .. })),
        "Nonterminal no-text acknowledgement must not fail: {seen:?}"
    );
    assert!(seen.iter().any(|event| {
        matches!(&event.event, RealtimeAsrEventKind::Completed { text } if text == "真实最终文字")
    }));
    assert!(!seen.iter().any(|event| {
        matches!(&event.event, RealtimeAsrEventKind::DraftReplace { text } if text.is_empty())
    }));
}

#[test]
fn doubao_invalid_structure_remains_failure_without_payload_logging() {
    let malformed_json = format!("not-json-{KEY}").into_bytes();
    let mut json_frame = vec![0x11, 0x90, 0x10, 0];
    json_frame.extend_from_slice(&(malformed_json.len() as u32).to_be_bytes());
    json_frame.extend_from_slice(&malformed_json);
    let cases = [
        (
            Message::Text(format!("not-binary-{KEY}").into()),
            "不是二进制",
        ),
        (
            Message::Binary(vec![0x11, 0xb0, 0, 0, 0, 0, 0, 0].into()),
            "帧头或长度",
        ),
        (Message::Binary(json_frame.into()), "可读取的JSON"),
        (
            Message::Binary(doubao_response_bytes(json!(true), false).into()),
            "顶层不是对象",
        ),
        (
            Message::Binary(doubao_response_bytes(json!({"result":{"text":42}}), false).into()),
            "不是字符串",
        ),
        (
            Message::Binary(doubao_response_bytes(json!({"result":42}), false).into()),
            "结果不是对象",
        ),
        (
            Message::Binary(doubao_response_bytes(json!({"result":[{},{}]}), false).into()),
            "结果不是对象",
        ),
    ];
    for (response, reason) in cases {
        let (endpoint, server) = doubao_server(move |mut socket| {
            socket.send(response).unwrap();
            let _ = socket.read();
        });
        let session = doubao_session(endpoint);
        session.wait_closed().unwrap();
        let events = session.drain_events().unwrap();
        server.join().unwrap();
        assert_eq!(events.len(), 1, "Unexpected events for {reason}");
        let event = serde_json::to_value(&events[0]).unwrap();
        assert_eq!(event["code"], "asr.invalid_response");
        assert!(
            event["message"].as_str().unwrap().contains(reason),
            "{event}"
        );
        assert_eq!(event["request_id"], "doubao-upgrade-trace");
        assert!(!event.to_string().contains(KEY));
    }
}

#[test]
fn doubao_final_without_text_preserves_draft_and_reports_no_transcript() {
    for value in [
        json!({"audio_info":{"duration":200}}),
        json!({"result":{}}),
        json!({"result":null}),
        json!({"result":[]}),
        json!({"result":{"utterances":[]}}),
    ] {
        let (endpoint, server) = doubao_server(move |mut socket| {
            assert!(!doubao_audio(&mut socket).1);
            doubao_response(&mut socket, json!({"result":{"text":"保留草稿"}}), false);
            assert!(doubao_audio(&mut socket).1);
            doubao_response(&mut socket, value, true);
            let _ = socket.read();
        });
        let session = doubao_session(endpoint);
        session.append_pcm(vec![1, 0, 2, 0]).unwrap();
        session.append_pcm(vec![3, 0, 4, 0]).unwrap();
        session.finish_input().unwrap();
        session.wait_closed().unwrap();
        let events = session.drain_events().unwrap();
        server.join().unwrap();
        assert!(events.iter().any(|event| matches!(
            &event.event, RealtimeAsrEventKind::DraftReplace { text } if text == "保留草稿"
        )));
        assert!(matches!(
            &events.last().unwrap().event,
            RealtimeAsrEventKind::Failed { code, request_id, .. }
            if code == "asr.no_transcript" && request_id.as_deref() == Some("doubao-upgrade-trace")
        ));
        assert!(!events
            .iter()
            .any(|event| matches!(event.event, RealtimeAsrEventKind::Completed { .. })));
        assert!(!serde_json::to_string(&events).unwrap().contains(KEY));
    }
}

#[test]
fn doubao_binary_error_keeps_code_message_and_request_id_without_audio_replay() {
    let (endpoint, server) = doubao_server(|mut socket| {
        let payload =
            json!({"message":format!("Quota rejected {KEY}"),"request_id":format!("trace-{KEY}")})
                .to_string();
        let mut error = vec![0x11, 0xf0, 0x10, 0];
        error.extend_from_slice(&45000131u32.to_be_bytes());
        error.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        error.extend_from_slice(payload.as_bytes());
        socket.send(Message::Binary(error.into())).unwrap();
        let _ = socket.read();
    });
    let session = doubao_session(endpoint);
    session.wait_closed().unwrap();
    let events = session.drain_events().unwrap();
    assert_eq!(events.len(), 1);
    let event = serde_json::to_value(&events[0]).unwrap();
    assert_eq!(event["kind"], "failed");
    assert_eq!(event["code"], "45000131");
    assert_eq!(event["message"], "Quota rejected [REDACTED]");
    assert_eq!(event["request_id"], "trace-[REDACTED]");
    assert_eq!(event["ws_message_type"], "15");
    assert!(event.get("http_status").is_none());
    assert!(!event.to_string().contains(KEY));
    server.join().unwrap();
}

#[test]
fn doubao_rejected_upgrade_keeps_header_only_vendor_reason_and_actual_http_status() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "ws://{}/sauc/bigmodel_async",
        listener.local_addr().unwrap()
    );
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut request = Vec::new();
        let mut byte = [0];
        while !request.ends_with(b"\r\n\r\n") {
            socket.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
            assert!(request.len() < 16_384);
        }
        let response = format!(
            "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nX-Api-Status-Code: 45000001\r\nX-Api-Message: Invalid credential {KEY}\r\nX-Tt-Logid: trace-{KEY}\r\nConnection: close\r\n\r\n"
        );
        socket.write_all(response.as_bytes()).unwrap();
        // No WebSocket upgrade means no binary configuration/audio follows.
        assert_eq!(socket.read(&mut byte).unwrap(), 0);
    });
    let session = doubao_session(endpoint);
    session.wait_closed().unwrap();
    let events = session.drain_events().unwrap();
    assert_eq!(events.len(), 1);
    let event = serde_json::to_value(&events[0]).unwrap();
    assert_eq!(event["kind"], "failed");
    assert_eq!(event["code"], "45000001");
    assert_eq!(event["message"], "Invalid credential [REDACTED]");
    assert_eq!(event["http_status"], 403);
    assert_eq!(event["request_id"], "trace-[REDACTED]");
    assert!(event.get("ws_message_type").is_none());
    assert!(event.get("ws_close_code").is_none());
    assert!(!event.to_string().contains(KEY));
    server.join().unwrap();
}

#[test]
fn doubao_cancel_discards_late_binary_final_and_joins_the_same_actor() {
    let (release, wait_release) = mpsc::channel();
    let (endpoint, server) = doubao_server(move |mut socket| {
        let _ = doubao_audio(&mut socket);
        doubao_response(&mut socket, json!({"result":{"text":"旧草稿"}}), false);
        wait_release.recv_timeout(Duration::from_secs(4)).unwrap();
        let _ = socket.send(Message::Binary(
            doubao_response_bytes(json!({"result":{"text":"迟到的旧结果"}}), true).into(),
        ));
    });
    let session = doubao_session(endpoint);
    session.append_pcm(vec![1, 0]).unwrap();
    session.append_pcm(vec![2, 0]).unwrap();
    wait_for(&session, |event| {
        matches!(event, RealtimeAsrEventKind::DraftReplace { .. })
    });
    session.cancel().unwrap();
    release.send(()).unwrap();
    session.wait_closed().unwrap();
    let events = session.drain_events().unwrap();
    assert_eq!(events.len(), 1);
    assert!(
        matches!(&events[0].event,RealtimeAsrEventKind::Failed{code,..} if code=="asr.cancelled")
    );
    server.join().unwrap();
    let mut config = doubao_config("ws://127.0.0.1:1/sauc/bigmodel_async".into());
    config.resource_id = Some("volc.seedasr.sauc.concurrent".into());
    assert!(linewise_providers::realtime_asr::validate_config(&config).is_ok());
    config.resource_id = Some("unconsumed-resource".into());
    assert!(linewise_providers::realtime_asr::validate_config(&config).is_err());
}
