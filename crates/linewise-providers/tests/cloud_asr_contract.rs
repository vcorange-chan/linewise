#![cfg(feature = "http")]
use futures::executor::block_on;
use linewise_core::{cachekey::content_hash, Subtitle};
use linewise_providers::{
    cloud_asr::{
        cloud_asr_presets, cloud_asr_provider, extract_cloud_asr_error, CloudAsrConfig,
        CloudAsrKind,
    },
    config::MemorySecrets,
    transport::{DispatchCapability, RawProvider},
    ProviderError,
};
use serde_json::json;
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Audio {
    directory: PathBuf,
    path: PathBuf,
    bytes: Vec<u8>,
}
impl Audio {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!(
            "linewise-cloud-asr-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("private-local-course-name.wav");
        let bytes = b"RIFF-contract-fixture-WAVE-exact-PCM-bytes".to_vec();
        fs::write(&path, &bytes).unwrap();
        Self {
            directory,
            path,
            bytes,
        }
    }
    fn request(&self) -> Vec<u8> {
        serde_json::to_vec(
            &json!({"operation":"transcribe_audio","audio_path":self.path,
            "source_hash":content_hash(&self.bytes),"language":"en-US"}),
        )
        .unwrap()
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}
fn config(kind: CloudAsrKind, endpoint: String) -> CloudAsrConfig {
    CloudAsrConfig {
        provider: kind,
        endpoint,
        model: match kind {
            CloudAsrKind::OpenAiWhisper => "whisper-1",
            CloudAsrKind::ElevenLabs => "scribe_v2",
            CloudAsrKind::DoubaoStreamingFile | CloudAsrKind::DoubaoFileFlash => "bigmodel",
        }
        .into(),
        credential_ref: "immutable-key-version-1".into(),
        timeout_ms: 2000,
    }
}
fn provider(config: CloudAsrConfig) -> Arc<dyn RawProvider> {
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .insert(
            "immutable-key-version-1".into(),
            "contract-secret-only".into(),
        )
        .unwrap();
    cloud_asr_provider(config, secrets).unwrap()
}
fn server(
    status: u16,
    raw: &[u8],
    drop_reply: bool,
) -> (String, mpsc::Receiver<Vec<u8>>, std::thread::JoinHandle<()>) {
    server_with_headers(status, raw, drop_reply, "")
}
fn server_with_headers(
    status: u16,
    raw: &[u8],
    drop_reply: bool,
    headers: &str,
) -> (String, mpsc::Receiver<Vec<u8>>, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/transcriptions", listener.local_addr().unwrap());
    let raw = raw.to_vec();
    let headers = headers.to_owned();
    let (tx, rx) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut incoming = Vec::new();
        let mut buffer = [0u8; 8192];
        loop {
            let n = socket.read(&mut buffer).unwrap();
            assert_ne!(n, 0, "multipart must finish before socket closes");
            incoming.extend_from_slice(&buffer[..n]);
            if let Some(end) = incoming.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&incoming[..end]);
                let size = head
                    .lines()
                    .find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        key.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .expect("streaming multipart has known content length");
                if incoming.len() == end + 4 + size {
                    break;
                }
                assert!(incoming.len() < end + 4 + size);
            }
        }
        tx.send(incoming).unwrap();
        if !drop_reply {
            write!(socket, "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n{headers}\r\n", raw.len()).unwrap();
            socket.write_all(&raw).unwrap();
        }
        // A second dispatch would be an observable connection; this adapter
        // must return one outcome, never retry after reading a response/drop.
        drop(socket);
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    });
    (endpoint, rx, handle)
}
fn openai_raw() -> Vec<u8> {
    br#"{ "language":"english", "duration":1.5,"text":"Hello world.","segments":[{"start":0.1,"end":1.5,"text":"Hello world."}],"words":[{"start":0.1,"end":0.5,"word":"Hello"},{"start":0.6,"end":1.5,"word":"world."}] }"#.to_vec()
}
fn eleven_raw() -> Vec<u8> {
    br#"{"language_code":"eng","language_probability":0.99,"text":"Hello world.","words":[{"text":"Hello","start":0.1,"end":0.5,"type":"word","logprob":-0.2},{"text":" ","start":0.5,"end":0.6,"type":"spacing"},{"text":"world.","start":0.6,"end":1.5,"type":"word","logprob":-0.1}]}"#.to_vec()
}

#[test]
fn both_multipart_protocols_preserve_wire_before_request_bound_decode() {
    for (kind, raw) in [
        (CloudAsrKind::OpenAiWhisper, openai_raw()),
        (CloudAsrKind::ElevenLabs, eleven_raw()),
    ] {
        let audio = Audio::new();
        let input = audio.request();
        let (url, incoming, server) = server(200, &raw, false);
        let provider = provider(config(kind, url));
        assert_eq!(provider.capability(), DispatchCapability::External);
        let saved = block_on(provider.send("task-original", &input)).unwrap();
        assert_eq!(saved, raw); // Exact envelope, spacing and all; no early semantic parse.
        let wire = incoming.recv_timeout(Duration::from_secs(2)).unwrap();
        let header_end = wire.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let headers = String::from_utf8_lossy(&wire[..header_end]).to_ascii_lowercase();
        assert!(headers.starts_with("post /transcriptions http/1.1"));
        assert!(headers.contains("content-type: multipart/form-data; boundary="));
        let body = String::from_utf8_lossy(&wire[header_end + 4..]);
        assert!(body.contains("filename=\"audio.wav\""));
        assert!(!body.contains("private-local-course-name"));
        assert!(
            wire.windows(audio.bytes.len())
                .any(|part| part == audio.bytes)
        );
        match kind {
            CloudAsrKind::OpenAiWhisper => {
                assert!(headers.contains("authorization: bearer contract-secret-only"));
                assert!(!headers.contains("xi-api-key"));
                assert!(body.contains("name=\"model\"\r\n\r\nwhisper-1"));
                assert!(body.contains("name=\"response_format\"\r\n\r\nverbose_json"));
                assert_eq!(
                    body.matches("name=\"timestamp_granularities[]\"").count(),
                    2
                );
                assert!(body.contains("name=\"language\"\r\n\r\nen"));
            }
            CloudAsrKind::ElevenLabs => {
                assert!(headers.contains("xi-api-key: contract-secret-only"));
                assert!(!headers.contains("authorization:"));
                assert!(body.contains("name=\"model_id\"\r\n\r\nscribe_v2"));
                assert!(body.contains("name=\"timestamps_granularity\"\r\n\r\nword"));
                assert!(body.contains("name=\"webhook\"\r\n\r\nfalse"));
            }
            CloudAsrKind::DoubaoStreamingFile | CloudAsrKind::DoubaoFileFlash => {
                unreachable!("only multipart fixtures in this test")
            }
        }
        server.join().unwrap();
        fs::remove_file(&audio.path).unwrap(); // Replay cannot require the uploaded file.
        let subtitle: Subtitle =
            serde_json::from_slice(&provider.decode_response_for(&input, &saved).unwrap()).unwrap();
        assert_eq!(subtitle.lang, "en-US");
        assert_eq!(
            subtitle
                .cues
                .iter()
                .map(|c| c.text.as_str())
                .collect::<String>(),
            "Hello world."
        );
        let words = subtitle
            .cues
            .iter()
            .flat_map(|c| &c.words)
            .collect::<Vec<_>>();
        assert_eq!(words.len(), 2);
        assert_eq!((words[0].start_ms, words[1].end_ms), (100, 1500));
        assert!(words.iter().all(|w| w.confidence.is_none())); // logprob is NOT a probability.
    }
}

#[test]
fn invalid_success_body_is_saved_but_decode_rejects_without_a_second_send() {
    let audio = Audio::new();
    let raw = b"{bad-json-but-HTTP-success}";
    let (url, incoming, server) = server(200, raw, false);
    let provider = provider(config(CloudAsrKind::OpenAiWhisper, url));
    let input = audio.request();
    let saved = block_on(provider.send("raw-first", &input)).unwrap();
    assert_eq!(saved, raw);
    assert!(provider.decode_response_for(&input, &saved).is_err());
    incoming.recv_timeout(Duration::from_secs(2)).unwrap();
    server.join().unwrap();
}

#[test]
fn post_upload_unknowns_never_become_retryable_and_errors_are_redacted() {
    for (status, drop_reply) in [
        (503, false),
        (408, false),
        (499, false),
        (307, false),
        (200, true),
        (401, false),
        (429, false),
    ] {
        let audio = Audio::new();
        let (url, incoming, server) = server(
            status,
            b"provider-private-body contract-secret-only",
            drop_reply,
        );
        let provider = provider(config(CloudAsrKind::ElevenLabs, url));
        let error = block_on(provider.send("same-paid-task", &audio.request())).unwrap_err();
        match status {
            401 => assert!(matches!(
                error,
                ProviderError::RejectedPermanent { code: 401, .. }
            )),
            429 => assert!(matches!(error, ProviderError::RateLimited { .. })),
            _ => assert_eq!(
                error,
                ProviderError::Ambiguous {
                    task_ref: "same-paid-task".into()
                }
            ),
        }
        let display = format!("{error:?}");
        assert!(!display.contains("contract-secret-only"));
        if status == 401 {
            assert!(display.contains("provider-private-body"));
        }
        incoming.recv_timeout(Duration::from_secs(2)).unwrap();
        server.join().unwrap();
    }
}

#[test]
fn public_error_projection_preserves_vendor_reasons_and_redacts_only_credentials() {
    for (status, raw, code, message) in [
        (
            400,
            json!({"error":{"code":"model_not_found","message":"模型不存在","request_id":"req-model"}}),
            "model_not_found",
            "模型不存在",
        ),
        (
            429,
            json!({"detail":{"status":"quota_exceeded","message":"余额不足；请充值"}}),
            "quota_exceeded",
            "余额不足；请充值",
        ),
        (
            429,
            json!({"error":{"code":"rate_limit_exceeded","message":"请求频率过高"}}),
            "rate_limit_exceeded",
            "请求频率过高",
        ),
    ] {
        let details = extract_cloud_asr_error(
            status,
            &serde_json::to_vec(&raw).unwrap(),
            Some("header-request-id"),
            &[],
        );
        assert_eq!(details.http_status, Some(status));
        assert_eq!(details.vendor_code.as_deref(), Some(code));
        assert_eq!(details.message, message);
        assert_eq!(details.request_id.as_deref(), Some("header-request-id"));
    }
    let raw = json!({"error":{"code":"invalid_api_key","message":"Wrong contract-secret-only; Authorization: Bearer other-secret\nxi-api-key: third-secret\n余额不足","request_id":"req-clean"},"api_key":"never-copy-this-field"});
    let details = extract_cloud_asr_error(
        401,
        &serde_json::to_vec(&raw).unwrap(),
        None,
        &["contract-secret-only"],
    );
    let public = serde_json::to_string(&details).unwrap();
    for secret in [
        "contract-secret-only",
        "other-secret",
        "third-secret",
        "never-copy-this-field",
    ] {
        assert!(!public.contains(secret));
    }
    assert!(details.message.contains("余额不足"));
    assert_eq!(details.request_id.as_deref(), Some("req-clean"));
    let plain = extract_cloud_asr_error(502, b"Upstream unavailable", None, &[]);
    assert_eq!(plain.message, "Upstream unavailable");
    assert_eq!(plain.http_status, Some(502));
}

#[test]
fn detailed_send_keeps_quota_rejection_or_unknown_class_and_real_vendor_reason() {
    for status in [429, 503] {
        let audio = Audio::new();
        let raw = serde_json::to_vec(&json!({"detail":{"status":"quota_exceeded","message":"余额不足；contract-secret-only 不得显示"},"request_id":"service-original-id"})).unwrap();
        let (url, incoming, server) = server(status, &raw, false);
        let asr = provider(config(CloudAsrKind::ElevenLabs, url));
        let failure =
            block_on(asr.send_detailed("original-detailed-task", &audio.request())).unwrap_err();
        if status == 429 {
            assert!(matches!(
                failure.error,
                ProviderError::RejectedPermanent { code: 429, .. }
            ));
        } else {
            assert_eq!(
                failure.error,
                ProviderError::Ambiguous {
                    task_ref: "original-detailed-task".into()
                }
            );
        }
        let details = failure.details.unwrap();
        assert_eq!(details.http_status, Some(status));
        assert_eq!(details.vendor_code.as_deref(), Some("quota_exceeded"));
        assert!(details.message.contains("余额不足"));
        assert!(!details.message.contains("contract-secret-only"));
        assert_eq!(details.request_id.as_deref(), Some("service-original-id"));
        incoming.recv_timeout(Duration::from_secs(2)).unwrap();
        server.join().unwrap();
    }
}

#[test]
fn multipart_failure_uses_public_headers_without_losing_empty_body_reason() {
    let audio = Audio::new();
    let (url, incoming, server) = server_with_headers(
        401,
        b"",
        false,
        "X-Api-Status-Code: 45000010\r\nX-Api-Message: Invalid X-Api-Key\r\nX-Tt-Logid: asr-header-id\r\n",
    );
    let asr = provider(config(CloudAsrKind::ElevenLabs, url));
    let failure =
        block_on(asr.send_detailed("original-header-task", &audio.request())).unwrap_err();
    assert!(matches!(
        failure.error,
        ProviderError::RejectedPermanent { code: 401, .. }
    ));
    let details = failure.details.unwrap();
    assert_eq!(details.http_status, Some(401));
    assert_eq!(details.vendor_code.as_deref(), Some("45000010"));
    assert_eq!(details.message, "Invalid X-Api-Key");
    assert_eq!(details.request_id.as_deref(), Some("asr-header-id"));
    incoming.recv_timeout(Duration::from_secs(2)).unwrap();
    server.join().unwrap();
}

#[test]
fn unavailable_changed_oversized_audio_and_missing_key_are_not_sent() {
    let audio = Audio::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let spec = config(
        CloudAsrKind::OpenAiWhisper,
        format!("http://{}/upload", listener.local_addr().unwrap()),
    );
    let asr = provider(spec.clone());
    let input = audio.request();
    fs::write(&audio.path, b"changed").unwrap();
    assert!(matches!(
        block_on(asr.send("changed", &input)),
        Err(ProviderError::NotSent { .. })
    ));
    fs::File::create(&audio.path)
        .unwrap()
        .set_len(25_000_001)
        .unwrap();
    let too_large = block_on(asr.send("large", &input)).unwrap_err();
    assert!(format!("{too_large:?}").contains("asr.file_exceeds_upload_limit"));
    // The same 25 MB + 1 zero-filled local file is below Eleven's real bound.
    // Its intentionally wrong digest must be rejected after bounded streaming,
    // rather than reusing OpenAI's smaller upload limit or sending any bytes.
    let eleven = provider(config(
        CloudAsrKind::ElevenLabs,
        format!("http://{}/upload", listener.local_addr().unwrap()),
    ));
    let changed = block_on(eleven.send("eleven-changed", &input)).unwrap_err();
    assert!(format!("{changed:?}").contains("asr.source_changed"));
    fs::remove_file(&audio.path).unwrap();
    assert!(matches!(
        block_on(asr.send("missing", &input)),
        Err(ProviderError::NotSent { .. })
    ));
    let provider = cloud_asr_provider(spec, Arc::new(MemorySecrets::default())).unwrap();
    assert!(matches!(
        block_on(provider.send("no-key", &input)),
        Err(ProviderError::NotSent { .. })
    ));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn decoder_keeps_valid_segments_but_rejects_language_or_cue_boundary_corruption() {
    let audio = Audio::new();
    let provider = provider(config(
        CloudAsrKind::OpenAiWhisper,
        "https://example.invalid/upload".into(),
    ));
    let input = audio.request();
    let mut raw: serde_json::Value = serde_json::from_slice(&openai_raw()).unwrap();
    raw["words"][0]["start"] = json!(-0.2);
    let decoded = provider
        .decode_response_for(&input, &serde_json::to_vec(&raw).unwrap())
        .unwrap();
    let subtitle: Subtitle = serde_json::from_slice(&decoded).unwrap();
    assert_eq!(subtitle.cues[0].text, "Hello world.");
    assert_eq!(
        subtitle.cues[0]
            .words
            .iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>(),
        ["world."]
    );
    let legacy = provider
        .historical_response_versions()
        .into_iter()
        .next()
        .unwrap();
    let old: Subtitle = serde_json::from_slice(
        &legacy
            .decode_response_for(&input, &serde_json::to_vec(&raw).unwrap())
            .unwrap(),
    )
    .unwrap();
    assert!(old.cues[0].words.is_empty());
    raw["segments"][0]["end"] = json!(0.05);
    assert!(provider
        .decode_response_for(&input, &serde_json::to_vec(&raw).unwrap())
        .is_err());
    raw = serde_json::from_slice(&openai_raw()).unwrap();
    raw["language"] = json!("chinese");
    assert_eq!(
        provider
            .decode_response_for(&input, &serde_json::to_vec(&raw).unwrap())
            .unwrap_err(),
        "asr.language_mismatch"
    );
}

#[test]
fn constructor_is_offline_and_identity_binds_protocol_model_endpoint_and_key_reference() {
    let base = config(
        CloudAsrKind::ElevenLabs,
        "https://example.invalid/transcribe".into(),
    );
    let identity = provider(base.clone()).identity().to_owned();
    assert_eq!(provider(base.clone()).identity(), identity);
    for change in 0..3 {
        let mut config = base.clone();
        match change {
            0 => config.model = "scribe_v1".into(),
            1 => config.endpoint.push_str("/other"),
            _ => config.credential_ref = "new-version".into(),
        }
        assert_ne!(
            cloud_asr_provider(config, Arc::new(MemorySecrets::default()))
                .unwrap()
                .identity(),
            identity
        );
    }
    let mut bad = base;
    bad.endpoint = "http://example.invalid/insecure".into();
    assert!(cloud_asr_provider(bad, Arc::new(MemorySecrets::default())).is_err());
    assert!(!identity.contains("contract-secret-only"));
}

fn pcm_wave(audio: &mut Audio) {
    pcm_wave_packets(audio, 1);
}
fn pcm_wave_packets(audio: &mut Audio, packets: usize) {
    let pcm = vec![17u8; 6400 * packets]; // 200 ms per packet, synthetic input, no model.
    let mut wave = b"RIFF".to_vec();
    wave.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    wave.extend_from_slice(b"WAVEfmt ");
    wave.extend_from_slice(&16u32.to_le_bytes());
    wave.extend_from_slice(&1u16.to_le_bytes());
    wave.extend_from_slice(&1u16.to_le_bytes());
    wave.extend_from_slice(&16000u32.to_le_bytes());
    wave.extend_from_slice(&32000u32.to_le_bytes());
    wave.extend_from_slice(&2u16.to_le_bytes());
    wave.extend_from_slice(&16u16.to_le_bytes());
    wave.extend_from_slice(b"data");
    wave.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    wave.extend_from_slice(&pcm);
    fs::write(&audio.path, &wave).unwrap();
    audio.bytes = wave;
}

#[test]
fn doubao_non_16k_valid_pcm_is_resampled_before_actual_wire_send() {
    let mut failures = Vec::new();
    for (rate, channels) in [(22_050_u32, 1_u16), (48_000, 2), (16_000, 2)] {
        let mut audio = Audio::new();
        let input_frames = u64::from(rate / 2 + 7);
        let mut pcm = Vec::new();
        for frame in 0..input_frames {
            let sample = ((frame % 100) as i16 - 50) * 400;
            pcm.extend_from_slice(&sample.to_le_bytes());
            if channels == 2 {
                pcm.extend_from_slice(&(sample / 2).to_le_bytes());
            }
        }
        let mut wave = b"RIFF".to_vec();
        wave.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
        wave.extend_from_slice(b"WAVEfmt ");
        wave.extend_from_slice(&16_u32.to_le_bytes());
        wave.extend_from_slice(&1_u16.to_le_bytes());
        wave.extend_from_slice(&channels.to_le_bytes());
        wave.extend_from_slice(&rate.to_le_bytes());
        wave.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        wave.extend_from_slice(&(channels * 2).to_le_bytes());
        wave.extend_from_slice(&16_u16.to_le_bytes());
        wave.extend_from_slice(b"data");
        wave.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
        wave.extend_from_slice(&pcm);
        fs::write(&audio.path, &wave).unwrap();
        audio.bytes = wave;
        let original_hash = content_hash(&audio.bytes);
        let mut reference = linewise_media::ctc_pcm::Pcm16kReader::open(&audio.path).unwrap();
        let reference_frames = reference.frames();
        let mut expected_pcm = reference
            .read_window(
                0,
                reference_frames,
                &linewise_media::process::ProcessControl::default(),
            )
            .unwrap()
            .into_iter()
            .flat_map(|sample| {
                ((sample * 32768.0).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes()
            })
            .collect::<Vec<_>>();
        if rate == 16_000 {
            expected_pcm = audio.bytes[44..].to_vec();
        }
        let output_channels = if rate == 16_000 { channels } else { 1 };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("ws://{}/stream", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            let stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break Some(stream),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        if std::time::Instant::now() >= deadline {
                            break None;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("fixture accept: {error}"),
                }
            };
            let stream = stream?;
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let config = socket.read().unwrap().into_data();
            let config: serde_json::Value = serde_json::from_slice(&config[8..]).unwrap();
            assert_eq!(config["audio"]["rate"], 16000);
            assert_eq!(config["audio"]["channel"], output_channels);
            let mut received = Vec::new();
            let mut sizes = Vec::new();
            loop {
                let frame = socket.read().unwrap().into_data();
                assert_eq!(frame[1] >> 4, 2);
                let size = u32::from_be_bytes(frame[4..8].try_into().unwrap()) as usize;
                assert_eq!(size, frame.len() - 8);
                sizes.push(size);
                received.extend_from_slice(&frame[8..]);
                if frame[1] & 2 != 0 {
                    break;
                }
            }
            socket
                .send(tungstenite::Message::Binary(doubao_reply().into()))
                .unwrap();
            Some((received, sizes))
        });
        let asr = provider(config(CloudAsrKind::DoubaoStreamingFile, endpoint));
        let result = block_on(asr.send("non-16k-source", &audio.request()));
        let observed = server.join().unwrap();
        assert_eq!(content_hash(&fs::read(&audio.path).unwrap()), original_hash);
        if let (Ok(raw), Some((pcm, sizes))) = (&result, observed) {
            assert_eq!(*raw, doubao_reply());
            let frames = (input_frames * 16_000).div_ceil(u64::from(rate));
            assert_eq!(pcm.len() as u64, frames * u64::from(output_channels) * 2);
            assert_eq!(
                pcm, expected_pcm,
                "Global sample phase must survive packet boundaries"
            );
            assert!(
                sizes
                    .iter()
                    .all(|size| *size <= 6400 * usize::from(output_channels) && size % 2 == 0)
            );
            assert!(pcm.iter().any(|byte| *byte != 0));
        } else {
            failures.push(format!(
                "rate={rate}/channels={channels}: {result:?}; no successful wire"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn doubao_identity_versions_resampling_without_breaking_saved_raw_decoding() {
    let spec = config(
        CloudAsrKind::DoubaoStreamingFile,
        "ws://127.0.0.1:1/stream".into(),
    );
    let old_identity = format!(
        "cloud-file-asr-v1:doubao:{}:{}",
        spec.model,
        content_hash(&serde_json::to_vec(&spec).unwrap())
    );
    let reader = cloud_asr_provider(spec, Arc::new(MemorySecrets::default())).unwrap();
    assert_ne!(reader.identity(), old_identity);
    assert!(
        reader
            .identity()
            .starts_with("cloud-file-asr-v3:doubao:bigmodel:")
    );
    assert!(
        reader
            .identity()
            .contains(linewise_media::ctc_pcm::RESAMPLER_RECIPE_ID)
    );
    assert!(reader.identity().contains("round-clamp-i16le-v1"));
    let missing_source = json!({"operation":"transcribe_audio",
        "audio_path":"unavailable-old-source.wav","source_hash":"0".repeat(64),
        "language":"en-US"})
    .to_string()
    .into_bytes();
    let decoded = reader
        .decode_response_for(&missing_source, &doubao_reply())
        .unwrap();
    let subtitle: Subtitle = serde_json::from_slice(&decoded).unwrap();
    assert_eq!(subtitle.cues[0].text, "Hello.");
    let other = config(
        CloudAsrKind::ElevenLabs,
        "https://example.invalid/transcribe".into(),
    );
    let expected = format!(
        "cloud-file-asr-v1:elevenlabs:{}:{}",
        other.model,
        content_hash(&serde_json::to_vec(&other).unwrap())
    );
    let current = provider(other);
    assert_eq!(
        current.identity(),
        format!("{expected}:source-mapped-partial-words-v1")
    );
    assert_eq!(
        current.historical_response_versions()[0].identity(),
        expected
    );
}

#[test]
fn doubao_file_upload_continues_without_per_packet_server_responses() {
    let mut audio = Audio::new();
    pcm_wave_packets(&mut audio, 4);
    let expected_pcm = audio.bytes[44..].to_vec();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "ws://{}/api/v3/sauc/bigmodel_async",
        listener.local_addr().unwrap()
    );
    let reply = doubao_reply();
    let expected_reply = reply.clone();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut socket = tungstenite::accept(stream).unwrap();
        let tungstenite::Message::Binary(config) = socket.read().unwrap() else {
            panic!("binary configuration required");
        };
        assert_eq!(&config[..4], &[0x11, 0x10, 0x10, 0]);
        let mut packets = Vec::new();
        let mut received_pcm = Vec::new();
        let mut read_error = None;
        loop {
            match socket.read() {
                Ok(tungstenite::Message::Binary(packet)) => {
                    assert_eq!(packet[0], 0x11);
                    assert_eq!(packet[1] >> 4, 2);
                    assert_eq!(&packet[2..4], &[0, 0]);
                    let size = u32::from_be_bytes(packet[4..8].try_into().unwrap()) as usize;
                    assert_eq!(size, packet.len() - 8);
                    packets.push(packet[1] & 15);
                    received_pcm.extend_from_slice(&packet[8..]);
                    if packet[1] & 2 != 0 {
                        socket
                            .send(tungstenite::Message::Binary(reply.into()))
                            .unwrap();
                        break;
                    }
                    // Intentionally no partial/ack response: upload must not
                    // depend on a server message after every audio packet.
                }
                other => {
                    read_error = Some(format!("{other:?}"));
                    break;
                }
            }
        }
        (packets, received_pcm, read_error)
    });
    let asr = provider(config(CloudAsrKind::DoubaoStreamingFile, endpoint));
    let result = block_on(asr.send("paced-multiple-packets", &audio.request()));
    let (packets, received_pcm, read_error) = server.join().unwrap();
    assert_eq!(
        packets,
        vec![0, 0, 0, 2],
        "server read error: {read_error:?}; client: {result:?}"
    );
    assert_eq!(received_pcm, expected_pcm);
    assert!(read_error.is_none());
    assert_eq!(result.unwrap(), expected_reply);
}
fn doubao_reply() -> Vec<u8> {
    let payload = br#"{"audio_info":{"duration":200},"result":{"text":"Hello.","utterances":[{"text":"Hello.","start_time":0,"end_time":200,"definite":true,"words":[{"text":"Hello.","start_time":0,"end_time":200}]}]}}"#;
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(payload).unwrap();
    let compressed = gzip.finish().unwrap();
    let mut reply = vec![0x11, 0x93, 0x11, 0]; // full server / final+seq / JSON gzip
    reply.extend_from_slice(&(-1i32).to_be_bytes());
    reply.extend_from_slice(&(compressed.len() as u32).to_be_bytes());
    reply.extend_from_slice(&compressed);
    reply
}
#[test]
fn doubao_local_file_ws_sends_official_binary_frames_and_saves_exact_gzip_final() {
    use tungstenite::handshake::server::{Request, Response};
    let mut audio = Audio::new();
    pcm_wave(&mut audio);
    let input = audio.request();
    let pcm = audio.bytes[44..].to_vec();
    let reply = doubao_reply();
    let saved_reply = reply.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "ws://{}/api/v3/sauc/bigmodel_async",
        listener.local_addr().unwrap()
    );
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        // The callback's HTTP error type is fixed by tungstenite's public API.
        #[allow(clippy::result_large_err)]
        let mut ws = tungstenite::accept_hdr(stream, |request: &Request, response: Response| {
            assert_eq!(request.headers()["X-Api-Key"], "contract-secret-only");
            assert_eq!(
                request.headers()["X-Api-Resource-Id"],
                "volc.seedasr.sauc.duration"
            );
            assert_eq!(request.headers()["X-Api-Request-Id"], "original-file-task");
            Ok(response)
        })
        .unwrap();
        let tungstenite::Message::Binary(config) = ws.read().unwrap() else {
            panic!("binary full request required")
        };
        assert_eq!(&config[..4], &[0x11, 0x10, 0x10, 0]);
        let value: serde_json::Value = serde_json::from_slice(&config[8..]).unwrap();
        assert_eq!(
            value["audio"],
            json!({"format":"pcm","codec":"raw","rate":16000,"bits":16,"channel":1})
        );
        assert_eq!(value["request"]["model_name"], "bigmodel");
        assert_eq!(value["request"]["result_type"], "full");
        assert!(!String::from_utf8_lossy(&config).contains("private-local-course"));
        let tungstenite::Message::Binary(audio) = ws.read().unwrap() else {
            panic!("binary audio required")
        };
        assert_eq!(&audio[..4], &[0x11, 0x22, 0, 0]); // This is the actual last packet.
        assert_eq!(&audio[8..], pcm);
        ws.send(tungstenite::Message::Binary(reply.into())).unwrap();
    });
    let spec = config(CloudAsrKind::DoubaoStreamingFile, endpoint);
    let asr = provider(spec.clone());
    assert_eq!(asr.capability(), DispatchCapability::External);
    let raw = block_on(asr.send("original-file-task", &input)).unwrap();
    assert_eq!(raw, saved_reply);
    server.join().unwrap();
    fs::remove_file(&audio.path).unwrap();
    // Neither file nor key is required to replay a successful saved response.
    let reader = cloud_asr_provider(spec, Arc::new(MemorySecrets::default())).unwrap();
    let subtitle: Subtitle =
        serde_json::from_slice(&reader.decode_response_for(&input, &raw).unwrap()).unwrap();
    assert_eq!(subtitle.cues[0].text, "Hello.");
    assert_eq!(subtitle.cues[0].end_ms, 200);
    assert!(subtitle.cues[0].words[0].confidence.is_none());
    assert_eq!(subtitle.lang, "en-US");
}

#[test]
fn doubao_file_disconnect_is_unknown_and_catalog_contains_only_real_transports() {
    let mut audio = Audio::new();
    pcm_wave(&mut audio);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}/stream", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut socket = tungstenite::accept(stream).unwrap();
        socket.read().unwrap();
        socket.read().unwrap();
        socket.close(None).unwrap(); // EOF is NOT a successful final transcript.
    });
    let asr = provider(config(CloudAsrKind::DoubaoStreamingFile, endpoint));
    assert_eq!(
        block_on(asr.send("same-unknown", &audio.request())).unwrap_err(),
        ProviderError::Ambiguous {
            task_ref: "same-unknown".into()
        }
    );
    server.join().unwrap();
    let choices = cloud_asr_presets();
    assert_eq!(choices.len(), 5); // Four route identities; both supported Scribe file models.
    for choice in choices {
        assert!(matches!(
            choice.provider_id,
            "openai" | "elevenlabs" | "doubao" | "doubao_file"
        ));
        let built = cloud_asr_provider(
            CloudAsrConfig {
                provider: choice.provider,
                endpoint: choice.endpoint.into(),
                model: choice.model.into(),
                credential_ref: "later-key".into(),
                timeout_ms: 5000,
            },
            Arc::new(MemorySecrets::default()),
        );
        assert!(built.is_ok()); // Construction is offline, without a key.
        if choice.provider_id == "doubao" {
            assert_eq!(choice.transport, "paced_websocket_file");
            assert!(choice.max_file_bytes.is_none());
        }
    }
}

#[test]
fn doubao_upgrade_failure_keeps_details_and_sends_no_audio_or_fake_cancel() {
    for (status, code) in [
        (401, "45000010"),
        (429, "45000131"),
        (499, "RequestCanceled"),
        (503, "service_busy"),
    ] {
        let mut audio = Audio::new();
        pcm_wave(&mut audio);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("ws://{}/stream", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                socket.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
                assert!(request.len() < 16_384);
            }
            assert!(request.starts_with(b"GET /stream HTTP/1.1\r\n"));
            let body = serde_json::to_vec(
                &json!({"error":{"code":code,"message":"original refusal contract-secret-only"}}),
            )
            .unwrap();
            let mut response = format!(
                "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nX-Tt-Logid: ws-original-id\r\nConnection: close\r\n\r\n",
                body.len()
            ).into_bytes();
            response.extend_from_slice(&body);
            socket.write_all(&response).unwrap();
            let mut after_upgrade = Vec::new();
            socket.read_to_end(&mut after_upgrade).unwrap();
            assert!(
                after_upgrade.is_empty(),
                "Rejected upgrade must send no ASR frame"
            );
        });
        let asr = provider(config(CloudAsrKind::DoubaoStreamingFile, endpoint));
        let failure =
            block_on(asr.send_detailed("upgrade-no-inference", &audio.request())).unwrap_err();
        match status {
            401 => assert!(matches!(
                failure.error,
                ProviderError::RejectedPermanent { code: 401, .. }
            )),
            429 => assert!(matches!(failure.error, ProviderError::RateLimited { .. })),
            499 => assert_eq!(
                failure.error,
                ProviderError::Ambiguous {
                    task_ref: "upgrade-no-inference".into()
                }
            ),
            503 => assert!(matches!(failure.error, ProviderError::Unavailable { .. })),
            _ => unreachable!(),
        }
        let details = failure.details.unwrap();
        assert_eq!(details.http_status, Some(status));
        assert_eq!(details.vendor_code.as_deref(), Some(code));
        assert_eq!(details.request_id.as_deref(), Some("ws-original-id"));
        assert!(details.message.starts_with("original refusal"));
        assert!(!details.message.contains("contract-secret-only"));
        server.join().unwrap();
    }
}

#[test]
fn doubao_partial_then_error_returns_exact_terminal_wire_without_restarting() {
    let mut audio = Audio::new();
    pcm_wave(&mut audio);
    let input = audio.request();
    let payload = br#"{"message":"original processing error","reqid":"ws-frame-original"}"#;
    let mut final_frame = vec![0x11, 0xf0, 0x10, 0];
    final_frame.extend_from_slice(&55000031u32.to_be_bytes());
    final_frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    final_frame.extend_from_slice(payload);
    let expected = final_frame.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}/stream", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut socket = tungstenite::accept(stream).unwrap();
        socket.read().unwrap(); // configuration
        socket.read().unwrap(); // the fixture's entire short audio packet
        let partial = br#"{"result":{"text":"partial evidence"}}"#;
        let mut partial_frame = vec![0x11, 0x90, 0x10, 0];
        partial_frame.extend_from_slice(&(partial.len() as u32).to_be_bytes());
        partial_frame.extend_from_slice(partial);
        socket
            .send(tungstenite::Message::Binary(partial_frame.into()))
            .unwrap();
        socket
            .send(tungstenite::Message::Binary(final_frame.into()))
            .unwrap();
        drop(socket);
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    });
    let asr = provider(config(CloudAsrKind::DoubaoStreamingFile, endpoint));
    let raw = block_on(asr.send("original-partial-task", &input)).unwrap();
    assert_eq!(raw, expected); // The executor can persist this exact terminal frame.
    let error = asr.decode_response_for(&input, &raw).unwrap_err();
    let details: linewise_core::processing_queue::ProviderFailureDetails =
        serde_json::from_str(&error).unwrap();
    assert_eq!(details.http_status, None);
    assert_eq!(details.ws_message_type.as_deref(), Some("15"));
    assert!(
        serde_json::to_value(&details)
            .unwrap()
            .get("http_status")
            .is_none()
    );
    assert_eq!(details.vendor_code.as_deref(), Some("55000031"));
    assert_eq!(details.message, "original processing error");
    assert_eq!(details.request_id.as_deref(), Some("ws-frame-original"));
    // App/executor maps this typed post-save decode failure to Ambiguous. This
    // test does not claim the intermediate partial frame was durably saved.
    server.join().unwrap();
}

#[test]
fn doubao_spacing_recipe_keeps_acoustic_words_and_legacy_recipe_bytes() {
    let reader = provider(config(
        CloudAsrKind::DoubaoStreamingFile,
        "ws://127.0.0.1:1/stream".into(),
    ));
    let legacy = reader.historical_response_versions().pop().unwrap();
    assert!(
        legacy
            .identity()
            .starts_with("cloud-file-asr-v2:doubao:bigmodel:")
    );
    assert!(legacy.historical_response_versions().is_empty());
    let input = json!({"operation":"transcribe_audio", "audio_path":"missing.wav",
        "source_hash":"0".repeat(64), "language":"en"})
    .to_string()
    .into_bytes();
    let decode = |middle: serde_json::Value, provider: &dyn RawProvider| {
        let payload = json!({"result":{"utterances":[{"definite":true,"text":"Hello world.",
            "start_time":0,"end_time":900,"words":[
                {"text":"Hello","start_time":0,"end_time":300}, middle,
                {"text":"world.","start_time":400,"end_time":900}]}]}})
        .to_string();
        let mut frame = vec![0x11, 0x93, 0x10, 0];
        frame.extend_from_slice(&(-1i32).to_be_bytes());
        frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        frame.extend_from_slice(payload.as_bytes());
        let subtitle: Subtitle =
            serde_json::from_slice(&provider.decode_response_for(&input, &frame).unwrap()).unwrap();
        assert_eq!(subtitle.cues[0].text, "Hello world.");
        subtitle
    };
    for whitespace in [" ", "\t", "\u{2003}"] {
        let item = json!({"text":whitespace,"start_time":-1,"end_time":-1});
        let current = decode(item.clone(), &*reader);
        assert_eq!(current.cues[0].words.len(), 2);
        assert_eq!(current.cues[0].words[1].start_ms, 400);
        assert!(decode(item, &*legacy).cues[0].words.is_empty());
    }
    for bad in [
        json!({"text":"missing","start_time":-1,"end_time":-1}),
        json!({"text":"","start_time":-1,"end_time":-1}),
        json!({"text":null,"start_time":-1,"end_time":-1}),
        json!({"text":" ","start_time":-1,"end_time":0}),
        json!({"text":" ","start_time":-2,"end_time":-2}),
        json!({"text":"bad","start_time":200,"end_time":500}),
    ] {
        assert_eq!(decode(bad.clone(), &*reader).cues[0].words.len(), 2);
        let previous_spacing = reader
            .historical_response_versions()
            .into_iter()
            .find(|version| version.identity().starts_with("cloud-file-asr-v3:"))
            .unwrap();
        assert!(decode(bad, &*previous_spacing).cues[0].words.is_empty());
    }
    for kind in [CloudAsrKind::OpenAiWhisper, CloudAsrKind::ElevenLabs] {
        assert!(
            provider(config(kind, "https://example.invalid/transcribe".into()))
                .historical_response_versions()
                .len()
                == 1
        );
    }
}

#[test]
#[ignore = "requires explicitly supplied private saved wire; no network or inference"]
fn doubao_saved_private_spacing_wire_keeps_words_and_preserves_shared_coverage_fallback() {
    let path = std::env::var_os("LINEWISE_DOUBAO_SAVED_WIRE").expect("saved wire path required");
    let bytes = std::fs::read(&path).unwrap();
    let digest = content_hash(&bytes);
    let reader = provider(config(
        CloudAsrKind::DoubaoStreamingFile,
        "ws://127.0.0.1:1/stream".into(),
    ));
    let legacy = reader.historical_response_versions().pop().unwrap();
    let request = json!({"operation":"transcribe_audio","audio_path":"unavailable.wav",
        "source_hash":"0".repeat(64),"language":"en"})
    .to_string()
    .into_bytes();
    let current: Subtitle =
        serde_json::from_slice(&reader.decode_response_for(&request, &bytes).unwrap()).unwrap();
    let old: Subtitle =
        serde_json::from_slice(&legacy.decode_response_for(&request, &bytes).unwrap()).unwrap();
    assert_eq!(current.cues.len(), 2);
    assert_eq!(
        current.cues.iter().map(|c| c.words.len()).sum::<usize>(),
        49
    );
    assert_eq!(old.cues.iter().map(|c| c.words.len()).sum::<usize>(), 0);
    for (new, old) in current.cues.iter().zip(&old.cues) {
        assert_eq!(
            (&new.text, new.start_ms, new.end_ms),
            (&old.text, old.start_ms, old.end_ms)
        );
    }
    let groups: Vec<Vec<usize>> = (0..current.cues.len()).map(|i| vec![i]).collect();
    let grouped = linewise_core::segment_cues(&current.cues, &groups).unwrap();
    let sentences = linewise_core::resegment(&current.cues, &grouped).unwrap();
    let retained = sentences.iter().map(|s| s.words.len()).sum::<usize>();
    // This real source has one apostrophe contraction split into two timed
    // words. The existing exact lexical coverage check deliberately declines
    // that cue; spacing normalization must not weaken this separate gate.
    assert_eq!(retained, 17);
    assert!(
        sentences
            .iter()
            .any(|sentence| sentence.raw_text == current.cues[0].text && sentence.words.is_empty())
    );
    assert_eq!(
        sentences
            .iter()
            .filter(|sentence| sentence.words.is_empty())
            .count(),
        1
    );
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let report = json!({"wire_sha256":digest,"wire_bytes":bytes.len(),"cues":current.cues.len(),
        "legacy_words":0,"current_words":49,"shared_sentences":sentences.len(),
        "shared_words":retained,"shared_degraded_cues":1,
        "separate_mismatch_category":"apostrophe_contraction_split_into_two_words",
        "cue_text_and_times_unchanged":true,
        "wire_unchanged":true,"provider_requests":0,"model_inference":0});
    if let Some(output) = std::env::var_os("LINEWISE_DOUBAO_SAVED_PROOF") {
        std::fs::write(output, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    }
    println!("{}", report);
}

struct DecodeOnlySecrets;
impl linewise_providers::config::SecretResolver for DecodeOnlySecrets {
    fn resolve(&self, _: &str) -> Result<linewise_providers::config::Secret, ProviderError> {
        panic!("saved ASR decoding must not resolve credentials");
    }
}
fn eleven_saved_decoder() -> Arc<dyn RawProvider> {
    cloud_asr_provider(
        config(
            CloudAsrKind::ElevenLabs,
            "https://example.invalid/saved-only".into(),
        ),
        Arc::new(DecodeOnlySecrets),
    )
    .unwrap()
}
fn saved_decode_request() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "operation":"transcribe_audio", "audio_path":"not-present.wav",
        "source_hash":"a".repeat(64), "language":"en-US"
    }))
    .unwrap()
}
fn eleven_words(parts: &[(&str, f64, f64, &str)]) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "language_code":"eng",
        "text":parts.iter().map(|part| part.0).collect::<String>(),
        "words":parts.iter().map(|(text,start,end,kind)| {
            json!({"text":text,"start":start,"end":end,"type":kind})
        }).collect::<Vec<_>>()
    }))
    .unwrap()
}
fn decode_saved_eleven(raw: &[u8]) -> Subtitle {
    let normalized = eleven_saved_decoder()
        .decode_response_for(&saved_decode_request(), raw)
        .unwrap();
    let subtitle: Subtitle = serde_json::from_slice(&normalized).unwrap();
    linewise_core::validate_subtitle(&subtitle).unwrap();
    subtitle
}

#[test]
fn eleven_zero_word_keeps_all_text_and_spacing_with_only_bounded_coarse_evidence() {
    let raw = eleven_words(&[
        ("keep", 0.0, 0.1, "word"),
        ("\t", 0.1, 0.2, "spacing"),
        ("left", 0.2, 0.4, "word"),
        ("  ", 0.4, 0.45, "spacing"),
        ("um", 0.45, 0.45, "word"),
        ("\n", 0.45, 0.5, "spacing"),
        ("right", 0.5, 0.7, "word"),
        ("\t", 0.7, 0.8, "spacing"),
        ("tail", 0.8, 1.0, "word"),
    ]);
    let subtitle = decode_saved_eleven(&raw);
    assert_eq!(subtitle.cues.len(), 3);
    assert_eq!(
        subtitle
            .cues
            .iter()
            .map(|cue| cue.text.as_str())
            .collect::<String>(),
        "keep\tleft  um\nright\ttail"
    );
    let coarse = &subtitle.cues[1];
    assert_eq!((coarse.id, coarse.start_ms, coarse.end_ms), (2, 200, 700));
    assert_eq!(coarse.text, "left  um\nright\t");
    assert_eq!(
        coarse
            .words
            .iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>(),
        ["left", "right"]
    );
    assert!(!coarse.end_estimated);
    assert_eq!(subtitle.cues[0].text, "keep\t");
    assert_eq!(subtitle.cues[0].words[0].text, "keep");
    assert_eq!(
        (subtitle.cues[0].start_ms, subtitle.cues[0].end_ms),
        (0, 100)
    );
    assert_eq!(subtitle.cues[2].id, 8);
    assert_eq!(subtitle.cues[2].words[0].text, "tail");
    assert_eq!(
        (subtitle.cues[2].start_ms, subtitle.cues[2].end_ms),
        (800, 1000)
    );
}

#[test]
fn eleven_bounded_consecutive_zero_words_and_punctuation_keep_the_original_transcript() {
    let raw = eleven_words(&[
        ("left", 0.1, 0.3, "word"),
        (" ", 0.3, 0.35, "spacing"),
        ("uh", 0.35, 0.35, "word"),
        (" ", 0.35, 0.4, "spacing"),
        ("...", 0.4, 0.4, "word"),
        ("\n", 0.4, 0.5, "spacing"),
        ("right", 0.5, 0.7, "word"),
    ]);
    let subtitle = decode_saved_eleven(&raw);
    assert_eq!(subtitle.cues.len(), 1);
    assert_eq!(subtitle.cues[0].text, "left uh ...\nright");
    assert_eq!(
        (subtitle.cues[0].start_ms, subtitle.cues[0].end_ms),
        (100, 700)
    );
    assert_eq!(
        subtitle.cues[0]
            .words
            .iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>(),
        ["left", "right"]
    );
}

#[test]
fn eleven_shared_reliable_anchor_merges_ranges_without_duplicate_text_or_overlap() {
    let raw = eleven_words(&[
        ("left", 0.1, 0.5, "word"),
        (" ", 0.5, 0.5, "spacing"),
        ("!", 0.5, 0.5, "word"),
        (" ", 0.5, 0.5, "spacing"),
        ("anchor", 0.5, 1.0, "word"),
        ("\t", 1.0, 1.0, "spacing"),
        ("?", 1.0, 1.0, "word"),
        (" ", 1.0, 1.0, "spacing"),
        ("right", 1.0, 1.5, "word"),
    ]);
    let subtitle = decode_saved_eleven(&raw);
    assert_eq!(subtitle.cues.len(), 1);
    assert_eq!(subtitle.cues[0].text, "left ! anchor\t? right");
    assert_eq!(
        (subtitle.cues[0].start_ms, subtitle.cues[0].end_ms),
        (100, 1500)
    );
    assert_eq!(
        subtitle.cues[0]
            .words
            .iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>(),
        ["left", "anchor", "right"]
    );
}

#[test]
fn eleven_zero_without_both_anchors_and_inverted_or_unordered_clock_remain_rejected() {
    let cases = [
        vec![("zero", 0.1, 0.1, "word"), ("right", 0.2, 0.4, "word")],
        vec![("left", 0.1, 0.3, "word"), ("zero", 0.4, 0.4, "word")],
        vec![("zero", 0.1, 0.1, "word"), ("zero", 0.2, 0.2, "word")],
        vec![
            ("left", 0.1, 0.4, "word"),
            ("zero", 0.3, 0.3, "word"),
            ("right", 0.5, 0.7, "word"),
        ],
        vec![
            ("left", 0.1, 0.3, "word"),
            ("backward", 0.4, 0.35, "word"),
            ("right", 0.5, 0.7, "word"),
        ],
        vec![
            ("left", 0.1, 0.3, "word"),
            ("backward", 0.4004, 0.4003, "word"),
            ("right", 0.5, 0.7, "word"),
        ],
        vec![
            ("left", 0.1, 0.3, "word"),
            ("zero", 0.4, 0.4, "word"),
            ("right", 0.35, 0.7, "word"),
        ],
        vec![
            ("left", 0.1, 0.3, "word"),
            ("zero", 0.4, 0.4, "word"),
            ("right", 0.5, 0.7, "word"),
            ("overlap", 0.6, 0.8, "word"),
        ],
        vec![
            ("left", -0.1, 0.3, "word"),
            ("zero", 0.4, 0.4, "word"),
            ("right", 0.5, 0.7, "word"),
        ],
    ];
    for parts in cases {
        assert_eq!(
            eleven_saved_decoder()
                .decode_response_for(&saved_decode_request(), &eleven_words(&parts))
                .unwrap_err(),
            "asr.invalid_timing"
        );
    }
}

#[test]
fn eleven_previously_valid_normalized_bytes_remain_identical_without_credentials_or_audio() {
    let normalized = eleven_saved_decoder()
        .decode_response_for(&saved_decode_request(), &eleven_raw())
        .unwrap();
    assert_eq!(normalized,br#"{"cues":[{"id":0,"start_ms":100,"end_ms":500,"text":"Hello ","words":[{"start_ms":100,"end_ms":500,"text":"Hello","confidence":null}]},{"id":2,"start_ms":600,"end_ms":1500,"text":"world.","words":[{"start_ms":600,"end_ms":1500,"text":"world.","confidence":null}]}],"lang":"en-US"}"#);
}

fn bounded_cloud_raw(kind: CloudAsrKind, ranges: &[(f64, f64)]) -> Vec<u8> {
    let texts = ["left", "um", "right", "tail"];
    let segments = [(0.0, 1.0, "left um right"), (1.0, 1.6, "tail")];
    match kind {
        CloudAsrKind::OpenAiWhisper => serde_json::to_vec(&json!({
            "language":"english",
            "segments":segments.iter().map(|(start,end,text)| json!({"start":start,"end":end,"text":text})).collect::<Vec<_>>(),
            "words":ranges.iter().zip(texts).map(|((start,end),text)| json!({"start":start,"end":end,"word":text})).collect::<Vec<_>>()
        })).unwrap(),
        CloudAsrKind::DoubaoStreamingFile | CloudAsrKind::DoubaoFileFlash => {
            let payload = serde_json::to_vec(&json!({"result":{"language":"en","utterances":segments.iter().enumerate().map(|(i,(start,end,text))| {
                let indices = if i == 0 { 0..3 } else { 3..4 };
                json!({"start_time":(start * 1000.0_f64).round() as i64,"end_time":(end * 1000.0_f64).round() as i64,"text":text,"definite":true,
                    "words":indices.map(|i| json!({"start_time":(ranges[i].0 * 1000.0).round() as i64,"end_time":(ranges[i].1 * 1000.0).round() as i64,"text":texts[i]})).collect::<Vec<_>>()})
            }).collect::<Vec<_>>()}})).unwrap();
            if kind == CloudAsrKind::DoubaoFileFlash { return payload; }
            let mut frame = vec![0x11, 0x93, 0x10, 0];
            frame.extend_from_slice(&(-1i32).to_be_bytes());
            frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            frame.extend_from_slice(&payload);
            frame
        }
        CloudAsrKind::ElevenLabs => unreachable!("this endpoint has no independent cue range"),
    }
}
fn bounded_cloud_decoder(kind: CloudAsrKind) -> Arc<dyn RawProvider> {
    let endpoint = if kind == CloudAsrKind::DoubaoStreamingFile {
        "ws://127.0.0.1:1/saved-only"
    } else {
        "https://example.invalid/saved-only"
    };
    // Doubao's existing error-redaction path also looks up its reference on
    // decode. An empty in-memory resolver proves replay needs no stored key;
    // no OS credential store or user settings are touched by this fixture.
    cloud_asr_provider(
        config(kind, endpoint.into()),
        Arc::new(MemorySecrets::default()),
    )
    .unwrap()
}

#[test]
fn bounded_cloud_anomalies_withdraw_only_affected_word_evidence_and_keep_original_cues() {
    for kind in [
        CloudAsrKind::OpenAiWhisper,
        CloudAsrKind::DoubaoStreamingFile,
        CloudAsrKind::DoubaoFileFlash,
    ] {
        let decoder = bounded_cloud_decoder(kind);
        let valid = [(0.1, 0.3), (0.4, 0.5), (0.6, 0.9), (1.1, 1.5)];
        let valid_subtitle: Subtitle = serde_json::from_slice(
            &decoder
                .decode_response_for(&saved_decode_request(), &bounded_cloud_raw(kind, &valid))
                .unwrap(),
        )
        .unwrap();
        for (word, range) in [
            (1, (0.45, 0.45)),
            (1, (0.5, 0.4)),
            (1, (0.2, 0.5)),
            (1, (-0.1, 0.5)),
            (0, (0.1, 0.1)),
            (2, (0.9, 0.9)),
        ] {
            let mut ranges = valid;
            ranges[word] = range;
            let normalized = decoder
                .decode_response_for(&saved_decode_request(), &bounded_cloud_raw(kind, &ranges))
                .unwrap();
            let actual: Subtitle = serde_json::from_slice(&normalized).unwrap();
            linewise_core::validate_subtitle(&actual).unwrap();
            let mut expected = valid_subtitle.clone();
            expected.cues[0].words.remove(word);
            assert_eq!(actual, expected, "{kind:?} {word} {range:?}");
            assert_eq!(actual.cues[0].text, "left um right");
            assert_eq!((actual.cues[0].start_ms, actual.cues[0].end_ms), (0, 1000));
            assert_eq!(actual.cues[1].words.len(), 1);
            let legacy = decoder
                .historical_response_versions()
                .into_iter()
                .next()
                .unwrap();
            let old: Subtitle = serde_json::from_slice(
                &legacy
                    .decode_response_for(&saved_decode_request(), &bounded_cloud_raw(kind, &ranges))
                    .unwrap(),
            )
            .unwrap();
            let mut historical = valid_subtitle.clone();
            historical.cues[0].words.clear();
            assert_eq!(
                old, historical,
                "old decoder identity retains exact historical projection"
            );
        }
    }
}

#[test]
fn bounded_cloud_cue_corruption_is_not_hidden_by_dropping_words() {
    for kind in [
        CloudAsrKind::OpenAiWhisper,
        CloudAsrKind::DoubaoStreamingFile,
    ] {
        let decoder = bounded_cloud_decoder(kind);
        let valid = [(0.1, 0.3), (0.4, 0.5), (0.6, 0.9), (1.1, 1.5)];
        for (start, end) in [(0.0, 0.0), (0.8, 0.5), (0.0, 1.2), (-0.1, 1.0)] {
            let mut raw = bounded_cloud_raw(kind, &valid);
            if kind == CloudAsrKind::OpenAiWhisper {
                let mut value: serde_json::Value = serde_json::from_slice(&raw).unwrap();
                value["segments"][0]["start"] = json!(start);
                value["segments"][0]["end"] = json!(end);
                raw = serde_json::to_vec(&value).unwrap();
            } else {
                let mut value: serde_json::Value = serde_json::from_slice(&raw[12..]).unwrap();
                value["result"]["utterances"][0]["start_time"] =
                    json!((start * 1000.0_f64).round() as i64);
                value["result"]["utterances"][0]["end_time"] =
                    json!((end * 1000.0_f64).round() as i64);
                let payload = serde_json::to_vec(&value).unwrap();
                raw.truncate(8);
                raw.extend_from_slice(&(payload.len() as u32).to_be_bytes());
                raw.extend_from_slice(&payload);
            }
            assert!(
                decoder
                    .decode_response_for(&saved_decode_request(), &raw)
                    .is_err(),
                "{kind:?} {start}..{end}"
            );
        }
    }
}

#[test]
fn bounded_cloud_normalized_bytes_stay_unchanged_and_decode_without_credentials() {
    for kind in [
        CloudAsrKind::OpenAiWhisper,
        CloudAsrKind::DoubaoStreamingFile,
    ] {
        let normalized = bounded_cloud_decoder(kind)
            .decode_response_for(
                &saved_decode_request(),
                &bounded_cloud_raw(kind, &[(0.1, 0.3), (0.4, 0.5), (0.6, 0.9), (1.1, 1.5)]),
            )
            .unwrap();
        assert_eq!(normalized, br#"{"cues":[{"id":0,"start_ms":0,"end_ms":1000,"text":"left um right","words":[{"start_ms":100,"end_ms":300,"text":"left","confidence":null},{"start_ms":400,"end_ms":500,"text":"um","confidence":null},{"start_ms":600,"end_ms":900,"text":"right","confidence":null}]},{"id":1,"start_ms":1000,"end_ms":1600,"text":"tail","words":[{"start_ms":1100,"end_ms":1500,"text":"tail","confidence":null}]}],"lang":"en-US"}"#);
    }
}

#[test]
fn flash_file_decoder_accepts_recording_utterances_without_streaming_definite_flag() {
    let provider = provider(config(
        CloudAsrKind::DoubaoFileFlash,
        "https://example.invalid/file-only".into(),
    ));
    let raw = br#"{"result":{"utterances":[{"start_time":100,"end_time":1200,"text":"Hello world.","words":[{"start_time":100,"end_time":500,"text":"Hello"},{"start_time":-1,"end_time":-1,"text":" "},{"start_time":600,"end_time":1200,"text":"world."}]}]}}"#;
    let saved: Subtitle = serde_json::from_slice(
        &provider
            .decode_response_for(&saved_decode_request(), raw)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(saved.cues[0].text, "Hello world.");
    assert_eq!(saved.cues[0].words.len(), 2);
    assert!(provider.identity().contains("doubao_file:bigmodel"));
}

#[test]
fn http_file_adapters_declare_the_same_shared_batch_capability_without_network_probes() {
    use linewise_core::course_batches::CourseBatchPolicy;
    let mut kinds = std::collections::BTreeSet::new();
    for preset in cloud_asr_presets() {
        if preset.provider == CloudAsrKind::DoubaoStreamingFile {
            continue;
        }
        let adapter = provider(config(preset.provider, preset.endpoint.into()));
        assert_eq!(
            adapter.course_batch_policy(),
            Some(CourseBatchPolicy::TenMinuteOriginalV1)
        );
        kinds.insert(preset.provider_id);
    }
    assert!(kinds.contains("openai"));
    assert!(kinds.contains("elevenlabs"));
    assert!(kinds.contains("doubao_file"));
}

#[test]
fn explicit_empty_cloud_transcripts_decode_but_missing_or_contradictory_evidence_rejects() {
    for (kind, empty, inconsistent) in [
        (
            CloudAsrKind::OpenAiWhisper,
            json!({"language":"english","text":"","segments":[],"words":[]}),
            vec![
                json!({"language":"english","text":"Unlocated speech.","segments":[],"words":[]}),
                json!({"language":"english","segments":[],"words":[]}),
                json!({"language":"english","text":"","segments":[],"words":[{"start":0.0,"end":1.0,"word":"Speech"}]}),
            ],
        ),
        (
            CloudAsrKind::ElevenLabs,
            json!({"language_code":"en","text":"","words":[],"audio_duration":600}),
            vec![
                json!({"language_code":"en","text":"Unlocated speech.","words":[]}),
                json!({"language_code":"en","words":[]}),
            ],
        ),
        (
            CloudAsrKind::DoubaoFileFlash,
            json!({"result":{"language":"en","text":"","utterances":[]}}),
            vec![
                json!({"result":{"language":"en","text":"Unlocated speech.","utterances":[]}}),
                json!({"result":{"language":"en","utterances":[]}}),
                json!({"result":{"language":"en","text":"","utterances":[],"words":[{"text":"Speech"}]}}),
            ],
        ),
    ] {
        let decoder = bounded_cloud_decoder(kind);
        let raw = serde_json::to_vec(&empty).unwrap();
        let projected = decoder
            .decode_response_for(&saved_decode_request(), &raw)
            .unwrap();
        let subtitle: Subtitle = serde_json::from_slice(&projected).unwrap();
        assert_eq!(subtitle.lang, "en-US");
        assert!(subtitle.cues.is_empty());
        assert_eq!(
            decoder
                .decode_response_for(&saved_decode_request(), &raw)
                .unwrap(),
            projected
        );
        for bad in inconsistent {
            assert!(decoder
                .decode_response_for(&saved_decode_request(), &serde_json::to_vec(&bad).unwrap())
                .is_err());
        }
        assert!(decoder
            .decode_response_for(&saved_decode_request(), b"{broken")
            .is_err());
    }
}
