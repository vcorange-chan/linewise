use super::*;
use std::io::Write;
use std::{
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Instant,
};

struct LocalAudio {
    root: PathBuf,
    input: AudioRequest,
    wave: Vec<u8>,
}
impl LocalAudio {
    fn new(data_bytes: usize) -> Self {
        let root =
            std::env::temp_dir().join(format!("linewise-flash-http-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("controlled.wav");
        let mut wave = b"RIFF".to_vec();
        wave.extend((data_bytes as u32 + 36).to_le_bytes());
        wave.extend(b"WAVEfmt ");
        wave.extend(16u32.to_le_bytes());
        wave.extend(1u16.to_le_bytes());
        wave.extend(1u16.to_le_bytes());
        wave.extend(16000u32.to_le_bytes());
        wave.extend(32000u32.to_le_bytes());
        wave.extend(2u16.to_le_bytes());
        wave.extend(16u16.to_le_bytes());
        wave.extend(b"data");
        wave.extend((data_bytes as u32).to_le_bytes());
        wave.resize(data_bytes + 44, 17);
        std::fs::write(&path, &wave).unwrap();
        Self {
            input: AudioRequest {
                operation: "transcribe_audio".into(),
                audio_path: path.to_string_lossy().into_owned(),
                source_hash: content_hash(&wave),
                language: "en".into(),
            },
            root,
            wave,
        }
    }
}
impl Drop for LocalAudio {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
fn config(endpoint: String) -> CloudAsrConfig {
    CloudAsrConfig {
        provider: CloudAsrKind::DoubaoFileFlash,
        endpoint,
        model: "bigmodel".into(),
        credential_ref: "synthetic-not-production".into(),
        timeout_ms: 4000,
    }
}
fn request_head(stream: &mut TcpStream) -> (String, usize) {
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    let mut header = Vec::new();
    while !header.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        stream.read_exact(&mut byte).unwrap();
        header.push(byte[0]);
        assert!(header.len() < 16 * 1024);
    }
    let header = String::from_utf8(header).unwrap();
    let length = header
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().unwrap())
        })
        .unwrap();
    (header, length)
}
fn request_body(stream: &mut TcpStream, length: usize) -> Vec<u8> {
    let mut body = vec![0; length];
    stream.read_exact(&mut body).unwrap();
    body
}
fn success_wire() -> Vec<u8> {
    let mut words = Vec::new();
    for index in 0..12 {
        words.push(serde_json::json!({"text":format!("word{index}"),"start_time":index*200,"end_time":index*200+150}));
        if index < 11 {
            words.push(serde_json::json!({"text":" ","start_time":-1,"end_time":-1}));
        }
    }
    serde_json::to_vec(&serde_json::json!({"audio_info":{"duration":3000},"result":{"text":"controlled test result","utterances":[{"text":"controlled test result","start_time":0,"end_time":3000,"words":words}]}})).unwrap()
}
fn respond(stream: &mut TcpStream, status: u16, headers: &str, body: &[u8]) {
    write!(stream,"HTTP/1.1 {status} fixture\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n{headers}\r\n",body.len()).unwrap();
    stream.write_all(body).unwrap();
    stream.flush().unwrap();
}
#[test]
fn flash_upload_uses_one_unpaced_base64_body_and_returns_exact_raw_with_audio_progress() {
    let audio = LocalAudio::new(96000);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "http://{}/api/v3/auc/bigmodel/recognize/flash",
        listener.local_addr().unwrap()
    );
    let expected_raw = success_wire();
    let response_raw = expected_raw.clone();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let (head, length) = request_head(&mut stream);
        let body = request_body(&mut stream, length);
        respond(
            &mut stream,
            200,
            "X-Api-Status-Code: 20000000\r\nX-Api-Message: OK\r\n",
            &response_raw,
        );
        (head, body)
    });
    let progress = Arc::new(Mutex::new(Vec::new()));
    let received = progress.clone();
    let started = Instant::now();
    let raw = send_file_with_progress(
        &config(endpoint),
        Secret::new("synthetic-key".into()).unwrap(),
        &audio.input,
        "fixed-saved-request",
        &ProcessControl::default(),
        Some(Arc::new(move |done, total| {
            received.lock().unwrap().push((done, total))
        })),
    )
    .unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "A three-second recording must not be replayed at real-time upload pace"
    );
    let (head, body) = server.join().unwrap();
    let head = head.to_ascii_lowercase();
    assert!(head.starts_with("post /api/v3/auc/bigmodel/recognize/flash "));
    for expected in [
        "x-api-key: synthetic-key",
        "x-api-resource-id: volc.bigasr.auc_turbo",
        "x-api-request-id: fixed-saved-request",
        "x-api-sequence: -1",
    ] {
        assert!(head.contains(expected));
    }
    let request: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(request["audio"]["format"], "wav");
    assert_eq!(request["audio"]["language"], "en-US");
    assert_eq!(request["request"]["model_name"], "bigmodel");
    assert_eq!(request["request"]["show_utterances"], true);
    assert!(request["audio"].get("url").is_none());
    assert_eq!(
        STANDARD
            .decode(request["audio"]["data"].as_str().unwrap())
            .unwrap(),
        audio.wave
    );
    assert!(!String::from_utf8(body).unwrap().contains("synthetic-key"));
    assert_eq!(raw, expected_raw);
    let values = progress.lock().unwrap();
    assert_eq!(values.first(), Some(&(0, audio.wave.len() as u64)));
    assert_eq!(
        values.last(),
        Some(&(audio.wave.len() as u64, audio.wave.len() as u64))
    );
    assert!(
        values
            .windows(2)
            .all(|w| w[0].0 <= w[1].0 && w[0].1 == w[1].1)
    );
}

#[test]
fn flash_header_only_permissions_and_http200_business_failures_keep_vendor_diagnostics() {
    for (http, code, message) in [
        (403, "45000010", "permission denied"),
        (200, "45000002", "invalid recording"),
        (200, "55000031", "backend busy"),
        (200, "20000001", "not a synchronous final"),
    ] {
        let audio = LocalAudio::new(3200);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/flash", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let (_, length) = request_head(&mut socket);
            request_body(&mut socket, length);
            respond(
                &mut socket,
                http,
                &format!(
                    "X-Api-Status-Code: {code}\r\nX-Api-Message: {message}\r\nX-Tt-Logid: controlled-logid\r\n"
                ),
                b"{}",
            );
        });
        let failure = send_file(
            &config(endpoint),
            Secret::new("synthetic-key".into()).unwrap(),
            &audio.input,
            "same-request",
            &ProcessControl::default(),
        )
        .unwrap_err();
        server.join().unwrap();
        let details = failure.details.unwrap();
        assert_eq!(details.http_status, Some(http));
        assert_eq!(details.vendor_code.as_deref(), Some(code));
        assert_eq!(details.message, message);
        assert_eq!(details.request_id.as_deref(), Some("controlled-logid"));
        if http == 403 || code.starts_with("45") {
            assert!(matches!(
                failure.error,
                ProviderError::RejectedPermanent { .. }
            ));
        } else {
            assert!(matches!(failure.error, ProviderError::Ambiguous { .. }));
        }
    }
}

#[test]
fn flash_cancel_while_waiting_for_response_closes_actual_connection_without_resend() {
    let audio = LocalAudio::new(3200);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/flash", listener.local_addr().unwrap());
    let control = ProcessControl::default();
    let cancel = control.clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        seen.fetch_add(1, Ordering::SeqCst);
        let (_, length) = request_head(&mut socket);
        request_body(&mut socket, length);
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nX-Api-Status-Code: 20000000\r\n\r\n",
            )
            .unwrap();
        socket.flush().unwrap();
        cancel.cancel();
        let mut byte = [0];
        let observed = socket.read(&mut byte);
        listener.set_nonblocking(true).unwrap();
        let extra = listener.accept().is_ok();
        (observed, extra)
    });
    let started = Instant::now();
    let failure = send_file(
        &config(endpoint),
        Secret::new("synthetic-key".into()).unwrap(),
        &audio.input,
        "cancelled-file",
        &control,
    )
    .unwrap_err();
    let (exited, extra) = server.join().unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(matches!(exited, Ok(0)) || exited.is_err());
    assert!(!extra);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(matches!(failure.error, ProviderError::Ambiguous { .. }));
}

#[test]
fn flash_cancel_during_upload_stops_the_body_before_the_complete_recording() {
    let audio = LocalAudio::new(8 * 1024 * 1024);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/flash", listener.local_addr().unwrap());
    let control = ProcessControl::default();
    let cancel = control.clone();
    let (entered, receive) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let (_, length) = request_head(&mut socket);
        let mut first = [0; 128];
        socket.read_exact(&mut first).unwrap();
        cancel.cancel();
        entered.send(()).unwrap();
        let mut received = 128;
        let mut buffer = [0; 8192];
        loop {
            match socket.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => received += n,
            }
        }
        (received, length)
    });
    let started = Instant::now();
    let failure = send_file(
        &config(endpoint),
        Secret::new("synthetic-key".into()).unwrap(),
        &audio.input,
        "upload-cancel",
        &control,
    )
    .unwrap_err();
    receive.recv_timeout(Duration::from_secs(1)).unwrap();
    let (received, expected) = server.join().unwrap();
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(
        received < expected,
        "Cancelled upload must not continue emitting the entire recording"
    );
    assert!(matches!(failure.error, ProviderError::Ambiguous { .. }));
}

#[test]
fn flash_pre_send_cancellation_and_input_identity_failure_never_open_a_connection() {
    let mut audio = LocalAudio::new(3200);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/flash", listener.local_addr().unwrap());
    let control = ProcessControl::default();
    control.cancel();
    assert!(matches!(
        send_file(
            &config(endpoint.clone()),
            Secret::new("synthetic-key".into()).unwrap(),
            &audio.input,
            "before-send",
            &control
        )
        .unwrap_err()
        .error,
        ProviderError::Cancelled
    ));
    audio.input.source_hash = "0".repeat(64);
    assert!(matches!(
        send_file(
            &config(endpoint),
            Secret::new("synthetic-key".into()).unwrap(),
            &audio.input,
            "changed-source",
            &ProcessControl::default()
        )
        .unwrap_err()
        .error,
        ProviderError::NotSent { .. }
    ));
    listener.set_nonblocking(true).unwrap();
    assert!(listener.accept().is_err());
}

#[test]
fn flash_valid_http200_with_invalid_json_still_returns_raw_for_save_before_decode() {
    let audio = LocalAudio::new(3200);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/flash", listener.local_addr().unwrap());
    let expected = b"not-valid-json";
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let (_, length) = request_head(&mut socket);
        request_body(&mut socket, length);
        respond(
            &mut socket,
            200,
            "X-Api-Status-Code: 20000000\r\n",
            expected,
        );
    });
    let raw = send_file(
        &config(endpoint),
        Secret::new("synthetic-key".into()).unwrap(),
        &audio.input,
        "malformed-body",
        &ProcessControl::default(),
    )
    .unwrap();
    server.join().unwrap();
    assert_eq!(raw, expected);
}

#[test]
fn flash_business_error_diagnostics_redact_a_reflected_secret() {
    let audio = LocalAudio::new(3200);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/flash", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let (_, length) = request_head(&mut socket);
        request_body(&mut socket, length);
        respond(
            &mut socket,
            403,
            "X-Api-Status-Code: 45000010\r\nX-Api-Message: invalid synthetic-key\r\n",
            b"{}",
        );
    });
    let error = send_file(
        &config(endpoint),
        Secret::new("synthetic-key".into()).unwrap(),
        &audio.input,
        "bad-permission",
        &ProcessControl::default(),
    )
    .unwrap_err();
    server.join().unwrap();
    let message = error.details.unwrap().message;
    assert!(!message.contains("synthetic-key"));
    assert!(message.contains("[REDACTED]"));
}

#[test]
fn flash_bare_languages_map_at_the_wire_boundary_without_relabeling_the_request() {
    for (input, expected) in [
        ("en", "en-US"),
        ("zh", "zh-CN"),
        ("ja", "ja-JP"),
        ("fr", "fr-FR"),
        ("en-GB", "en-GB"),
        ("xx", "xx"),
    ] {
        let original = input.to_owned();
        let (prefix, suffix) = envelope("wav", &original, "bigmodel").unwrap();
        let value: Value = serde_json::from_slice(&[prefix, suffix].concat()).unwrap();
        assert_eq!(value["audio"]["language"], expected);
        assert_eq!(original, input);
    }
}

#[test]
fn flash_terminal_silence_saves_header_and_exact_body_and_decodes_without_audio() {
    for body in [
        b"".as_slice(),
        b"{}",
        br#"{"audio_info":{"duration":598267},"result":{"text":"","utterances":[]}}"#,
    ] {
        let audio = LocalAudio::new(3200);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/flash", listener.local_addr().unwrap());
        let wire = body.to_vec();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let (_, length) = request_head(&mut socket);
            request_body(&mut socket, length);
            respond(
                &mut socket,
                200,
                "X-Api-Status-Code: 20000003\r\nX-Api-Message: [Normal silence audio] no valid speech in audio\r\nX-Tt-Logid: silence-logid\r\n",
                &wire,
            );
            listener.set_nonblocking(true).unwrap();
            assert!(
                listener.accept().is_err(),
                "normal silence must not trigger retries"
            );
        });
        let raw = send_file(
            &config(endpoint),
            Secret::new("synthetic-key".into()).unwrap(),
            &audio.input,
            "last-chunk",
            &ProcessControl::default(),
        )
        .unwrap();
        server.join().unwrap();
        let receipt: SilenceReceipt = serde_json::from_slice(&raw).unwrap();
        assert_eq!(receipt.vendor_code, "20000003");
        assert_eq!(receipt.request_id.as_deref(), Some("silence-logid"));
        assert_eq!(STANDARD.decode(receipt.body_base64.unwrap()).unwrap(), body);
        drop(audio);
        let first = decode_silence_receipt(&raw, "en-US").unwrap().unwrap();
        assert!(first.cues.is_empty());
        assert_eq!(first.lang, "en-US");
        assert_eq!(
            decode_silence_receipt(&raw, "en-US").unwrap().unwrap(),
            first
        );
    }
}

#[test]
fn silence_receipt_does_not_hide_http_errors_other_codes_or_spoken_text() {
    let headers = ErrorResponseHeaders {
        status_code: Some("20000003".into()),
        ..Default::default()
    };
    for (status, code, body) in [
        (500, "20000003", b"{}".as_slice()),
        (200, "45000002", b"{}"),
        (200, "20000001", b"{}"),
        (
            200,
            "20000003",
            br#"{"result":{"text":"Preserve spoken text."}}"#,
        ),
        (
            200,
            "20000003",
            br#"{"result":{"utterances":[{"text":"Speech"}]}}"#,
        ),
    ] {
        let mut header = ErrorResponseHeaders {
            status_code: Some(code.into()),
            ..Default::default()
        };
        header.request_id = Some("same-recorded-request".into());
        let raw = encode_silence_receipt(status, &header, body).unwrap();
        assert!(decode_silence_receipt(&raw, "en").is_err());
    }
    assert!(decode_silence_receipt(b"{}", "en").unwrap().is_none());
    assert!(
        decode_silence_receipt(&encode_silence_receipt(200, &headers, b"{}").unwrap(), "en")
            .unwrap()
            .unwrap()
            .cues
            .is_empty()
    );
}


#[test]
fn old_recorded_silence_is_recoverable_without_fabricating_a_response_body() {
    let mut details = linewise_core::processing_queue::ProviderFailureDetails {
        http_status: Some(200), vendor_code: Some("20000003".into()),
        message: "[Normal silence audio] no valid speech in audio".into(),
        request_id: Some("recorded-silence-logid".into()), ws_message_type: None,
    };
    let raw = recover_silence_receipt(&details).unwrap().unwrap();
    let receipt: SilenceReceipt = serde_json::from_slice(&raw).unwrap();
    assert!(receipt.body_base64.is_none());
    assert_eq!(receipt.request_id.as_deref(), Some("recorded-silence-logid"));
    assert!(decode_silence_receipt(&raw, "en").unwrap().unwrap().cues.is_empty());
    for (http, code) in [(200,"45000002"),(500,"20000003"),(200,"20000001")] {
        details.http_status=Some(http);details.vendor_code=Some(code.into());
        assert!(recover_silence_receipt(&details).unwrap().is_none());
    }
}
