#![cfg(feature = "realtime")]

use base64::{Engine, engine::general_purpose::STANDARD};
use linewise_providers::{
    config::MemorySecrets,
    realtime_asr::{
        RealtimeAsrConfig, RealtimeAsrEvent, RealtimeAsrEventKind, RealtimeAsrKind,
        RealtimeAsrSession,
    },
};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tungstenite::{
    Message, WebSocket,
    handshake::server::{Request, Response},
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
    assert!(
        events
            .iter()
            .any(|event| matches!(&event.event, RealtimeAsrEventKind::Failed { .. }))
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(&event.event, RealtimeAsrEventKind::Completed { .. }))
    );
    server.join().unwrap();
}

#[test]
fn handshake_pending_queue_reports_full_and_cancellation_does_not_wait_for_a_reply() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}/realtime", listener.local_addr().unwrap());
    let (accepted, connected) = mpsc::channel();
    let (release, wait_release) = mpsc::channel();
    let server = thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        accepted.send(()).unwrap();
        wait_release.recv_timeout(Duration::from_secs(4)).unwrap();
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
    session.wait_closed().unwrap();
    release.send(()).unwrap();
    server.join().unwrap();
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
    for provider in [RealtimeAsrKind::OpenAi, RealtimeAsrKind::Doubao] {
        let mut config = config("ws://127.0.0.1:1/realtime".into());
        config.provider = provider;
        assert_eq!(
            RealtimeAsrSession::connect(config, Arc::new(MemorySecrets::default()))
                .err()
                .unwrap(),
            "asr.realtime_provider_not_implemented"
        );
    }
}
