#![cfg(feature = "http")]

use futures::executor::block_on;
use linewise_providers::catalog::{discover_models, service_presets};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::mpsc::{self, Receiver},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

fn server(status: u16, body: Vec<u8>) -> (String, Receiver<String>, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "http://{}/compatible/v1/chat/completions",
        listener.local_addr().unwrap()
    );
    listener.set_nonblocking(true).unwrap();
    let (send, receive) = mpsc::channel();
    let worker = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "catalog did not contact fixture");
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("fixture accept failed: {error}"),
            }
        };
        // Windows accepts inherit the listener's nonblocking mode. The request
        // reader below is deliberately blocking, bounded by its read timeout.
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
            assert!(request.len() <= 16 * 1024);
        }
        send.send(String::from_utf8(request).unwrap()).unwrap();
        let head = format!(
            "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        // A bounded reader may close once it has enough bytes to reject size.
        let _ = socket.write_all(head.as_bytes());
        let _ = socket.write_all(&body);
    });
    (endpoint, receive, worker)
}

#[test]
fn metadata_get_preserves_path_and_bearer_and_filters_without_name_guesses() {
    let body = br#"{"object":"list","data":[
        {"id":"embedding-looking-but-chat-unknown","name":"Visible"},
        {"id":"retired","archived":true},
        {"id":"not-chat","capabilities":{"completion_chat":false}},
        {"id":"chat","capabilities":{"completion_chat":true}},
        {"id":"chat","name":"Duplicate"},
        {"id":"no-capabilities","name":null}
    ]}"#;
    let (endpoint, incoming, worker) = server(200, body.to_vec());
    let result = block_on(discover_models(endpoint, "fixture-secret".into())).unwrap();
    let request = incoming.recv_timeout(Duration::from_secs(5)).unwrap();
    worker.join().unwrap();
    assert!(request.starts_with("GET /compatible/v1/models HTTP/1.1\r\n"));
    assert!(
        request
            .lines()
            .any(|line| line.eq_ignore_ascii_case("authorization: Bearer fixture-secret"))
    );
    assert!(!request.contains("chat/completions"));
    assert_eq!(result.source, "service");
    assert_eq!(
        result
            .models
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>(),
        [
            "embedding-looking-but-chat-unknown",
            "chat",
            "no-capabilities"
        ]
    );
    assert_eq!(result.models[0].name.as_deref(), Some("Visible"));
    assert!(result.notice.contains("JSON"));
}

#[test]
fn bare_array_catalog_is_accepted_and_empty_ids_are_not() {
    for (body, expected) in [
        (
            r#"[{"id":"mistral-style","name":"Named"}]"#,
            Ok("mistral-style"),
        ),
        (r#"{"data":[{"id":" "}]}"#, Err("models.invalid_response")),
        (r#"{"data":[{"id":7}]}"#, Err("models.invalid_response")),
        (
            r#"{"error":"fixture-private-response"}"#,
            Err("models.invalid_response"),
        ),
        (
            "not-json fixture-private-response",
            Err("models.invalid_response"),
        ),
    ] {
        let (endpoint, incoming, worker) = server(200, body.as_bytes().to_vec());
        let result = block_on(discover_models(endpoint, "fixture-secret".into()));
        let _ = incoming.recv_timeout(Duration::from_secs(5)).unwrap();
        worker.join().unwrap();
        match expected {
            Ok(id) => assert_eq!(result.unwrap().models[0].id, id),
            Err(code) => assert_eq!(result.unwrap_err(), code),
        }
    }
}

#[test]
fn upstream_errors_are_fixed_codes_without_body_key_or_url_details() {
    for (status, expected) in [
        (401, "models.authentication_failed"),
        (403, "models.permission_denied"),
        (429, "models.rate_limited"),
        (404, "models.not_supported"),
        (405, "models.not_supported"),
        (501, "models.not_supported"),
        (503, "models.network_unavailable"),
        (302, "models.network_unavailable"),
    ] {
        let (endpoint, incoming, worker) = server(status, b"fixture-secret private-body".to_vec());
        let result = block_on(discover_models(endpoint, "fixture-secret".into()));
        let _ = incoming.recv_timeout(Duration::from_secs(5)).unwrap();
        worker.join().unwrap();
        assert_eq!(result.unwrap_err(), expected);
    }
}

#[test]
fn response_is_bounded_before_json_decode() {
    let (endpoint, incoming, worker) = server(200, vec![b'x'; 1024 * 1024 + 1]);
    let result = block_on(discover_models(endpoint, "fixture-secret".into()));
    let _ = incoming.recv_timeout(Duration::from_secs(5)).unwrap();
    worker.join().unwrap();
    assert_eq!(result.unwrap_err(), "models.response_too_large");
}

#[test]
fn invalid_inputs_and_closed_connection_use_only_fixed_codes() {
    for endpoint in [
        "not a URL",
        "http://external.invalid/chat/completions",
        "https://example.invalid/chat/completions?key=fixture-secret",
        "https://user:fixture-secret@example.invalid/chat/completions",
    ] {
        assert_eq!(
            block_on(discover_models(endpoint.into(), "fixture-secret".into())).unwrap_err(),
            "models.invalid_endpoint"
        );
    }
    assert_eq!(
        block_on(discover_models(
            "https://example.invalid/custom".into(),
            "".into()
        ))
        .unwrap_err(),
        "models.not_supported"
    );
    assert_eq!(
        block_on(discover_models(
            "https://example.invalid/chat/completions".into(),
            "\n".into()
        ))
        .unwrap_err(),
        "models.invalid_credential"
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/chat/completions", listener.local_addr().unwrap());
    drop(listener);
    assert_eq!(
        block_on(discover_models(endpoint, "fixture-secret".into())).unwrap_err(),
        "models.network_unavailable"
    );
}

#[test]
fn official_reference_choices_need_no_key_and_are_not_account_discovery() {
    for (provider, ids) in [
        (
            "ark",
            ["doubao-seed-2-1-pro-260915", "doubao-seed-2-0-lite-260215"],
        ),
        ("glm", ["glm-5.3", "glm-5.2"]),
        ("solar", ["solar-pro4", "solar-mini4"]),
    ] {
        let preset = service_presets()
            .into_iter()
            .find(|p| p.id == provider)
            .unwrap();
        assert_eq!(preset.models_endpoint, None);
        // A network discovery branch would reject this credential before IO.
        let result = block_on(discover_models(preset.chat_endpoint.into(), "\n".into())).unwrap();
        assert_eq!(result.source, "official_reference");
        assert_eq!(
            result
                .models
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            ids
        );
        assert!(result.notice.contains("未验证本账号权限"));
    }
}

#[test]
fn eight_presets_keep_official_regions_and_metadata_endpoints_explicit() {
    let presets = service_presets();
    assert_eq!(presets.len(), 8);
    for (id, chat, models) in [
        (
            "openai",
            "https://api.openai.com/v1/chat/completions",
            Some("https://api.openai.com/v1/models"),
        ),
        (
            "deepseek",
            "https://api.deepseek.com/chat/completions",
            Some("https://api.deepseek.com/models"),
        ),
        (
            "ark",
            "https://ark.cn-beijing.volces.com/api/v3/chat/completions",
            None,
        ),
        (
            "glm",
            "https://open.bigmodel.cn/api/paas/v4/chat/completions",
            None,
        ),
        (
            "kimi_cn",
            "https://api.moonshot.cn/v1/chat/completions",
            Some("https://api.moonshot.cn/v1/models"),
        ),
        (
            "kimi_global",
            "https://api.moonshot.ai/v1/chat/completions",
            Some("https://api.moonshot.ai/v1/models"),
        ),
        (
            "mistral",
            "https://api.mistral.ai/v1/chat/completions",
            Some("https://api.mistral.ai/v1/models"),
        ),
        ("solar", "https://api.upstage.ai/v1/chat/completions", None),
    ] {
        let matching = presets
            .iter()
            .filter(|preset| preset.id == id)
            .collect::<Vec<_>>();
        assert_eq!(matching.len(), 1);
        assert_eq!(matching[0].chat_endpoint, chat);
        assert_eq!(matching[0].models_endpoint, models);
        assert!(!matching[0].discovery_hint.is_empty());
    }
}
