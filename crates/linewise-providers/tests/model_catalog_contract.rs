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
    sequence_server(vec![(status, body)])
}

fn sequence_server(responses: Vec<(u16, Vec<u8>)>) -> (String, Receiver<String>, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "http://{}/compatible/v1/chat/completions",
        listener.local_addr().unwrap()
    );
    listener.set_nonblocking(true).unwrap();
    let (send, receive) = mpsc::channel();
    let worker = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        for (status, body) in responses {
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
            // Windows accepts inherit the listener's nonblocking mode.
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
        }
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
    assert!(request
        .lines()
        .any(|line| line.eq_ignore_ascii_case("authorization: Bearer fixture-secret")));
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
fn nine_presets_keep_official_regions_and_metadata_endpoints_explicit() {
    let presets = service_presets();
    assert_eq!(presets.len(), 9);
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
            "claude",
            "https://api.anthropic.com/v1/chat/completions",
            Some("https://api.anthropic.com/v1/models"),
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

#[test]
fn ark_requires_console_input_and_never_returns_retired_reference_models_or_checks_the_key() {
    let preset = service_presets()
        .into_iter()
        .find(|p| p.id == "ark")
        .unwrap();
    assert_eq!(
        preset.console_url,
        Some("https://console.volcengine.com/ark/")
    );
    let catalog = block_on(discover_models(preset.chat_endpoint.into(), "\n".into())).unwrap();
    assert_eq!(catalog.source, "console_required");
    assert!(catalog.models.is_empty());
    assert!(catalog.notice.contains("AK/SK"));
    assert!(catalog.notice.contains("Model ID"));
    assert!(catalog.notice.contains("ep-*"));
    assert!(catalog.notice.contains("未查询本账号权限"));
}

#[test]
fn claude_preset_uses_official_compatibility_and_real_discovery_without_assuming_json_support() {
    let preset = service_presets()
        .into_iter()
        .find(|p| p.id == "claude")
        .unwrap();
    assert_eq!(
        preset.console_url,
        Some("https://platform.claude.com/settings/keys")
    );
    assert!(preset.discovery_hint.contains("OpenAI 兼容"));
    assert!(preset.discovery_hint.contains("不发送 response_format"));
    assert_eq!(
        serde_json::to_value(&preset).unwrap()["request_options"],
        serde_json::json!({"dialect":"prompt_json"})
    );
    assert!(preset.discovery_hint.contains("保存并检查"));
    assert!(preset.discovery_hint.contains("工作区"));
    // Invalid credentials prove this is an online discovery branch without IO.
    assert_eq!(
        block_on(discover_models(preset.chat_endpoint.into(), "\n".into())).unwrap_err(),
        "models.invalid_credential"
    );
    let serialized = serde_json::to_value(preset).unwrap();
    assert!(serialized.get("models").is_none());
}

#[test]
fn cursor_pages_keep_bearer_and_path_and_preserve_arbitrary_model_ids_and_display_names() {
    let pages = vec![
        (200, br#"{"data":[{"id":"any-account-model","display_name":"Account visible"},{"id":"cursor/+ ?","lifecycle":"retired"}],"has_more":true,"last_id":"cursor/+ ?"}"#.to_vec()),
        (200, br#"{"data":[{"id":"any-account-model","display_name":"Duplicate"},{"id":"user-specific-alias","display_name":"Alias"}],"has_more":false,"last_id":"user-specific-alias"}"#.to_vec()),
    ];
    let (endpoint, incoming, worker) = sequence_server(pages);
    let catalog = block_on(discover_models(endpoint, "fixture-secret".into())).unwrap();
    let first = incoming.recv_timeout(Duration::from_secs(5)).unwrap();
    let second = incoming.recv_timeout(Duration::from_secs(5)).unwrap();
    worker.join().unwrap();
    assert!(first.starts_with("GET /compatible/v1/models HTTP/1.1\r\n"));
    assert!(second.starts_with("GET /compatible/v1/models?after_id=cursor%2F%2B+%3F HTTP/1.1\r\n"));
    for request in [first, second] {
        assert!(request
            .lines()
            .any(|line| line.eq_ignore_ascii_case("authorization: Bearer fixture-secret")));
        assert!(!request.contains("chat/completions"));
    }
    assert_eq!(
        catalog
            .models
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>(),
        ["any-account-model", "user-specific-alias"]
    );
    assert_eq!(catalog.models[0].name.as_deref(), Some("Account visible"));
    assert_eq!(catalog.models[1].name.as_deref(), Some("Alias"));
    assert!(catalog.notice.contains("保存并检查"));
}

#[test]
fn malformed_or_repeated_cursors_fail_without_a_partial_catalog() {
    for body in [
        r#"{"data":[{"id":"one"}],"has_more":true}"#,
        r#"{"data":[{"id":"one"}],"has_more":true,"last_id":"different"}"#,
        r#"{"data":[],"has_more":true,"last_id":"one"}"#,
        r#"{"data":[{"id":"one"}],"has_more":"true","last_id":"one"}"#,
    ] {
        let (endpoint, incoming, worker) = server(200, body.as_bytes().to_vec());
        assert_eq!(
            block_on(discover_models(endpoint, "fixture-secret".into())).unwrap_err(),
            "models.invalid_response"
        );
        incoming.recv_timeout(Duration::from_secs(5)).unwrap();
        worker.join().unwrap();
    }
    let page = br#"{"data":[{"id":"one"}],"has_more":true,"last_id":"one"}"#.to_vec();
    let (endpoint, incoming, worker) = sequence_server(vec![(200, page.clone()), (200, page)]);
    assert_eq!(
        block_on(discover_models(endpoint, "fixture-secret".into())).unwrap_err(),
        "models.invalid_response"
    );
    incoming.recv_timeout(Duration::from_secs(5)).unwrap();
    incoming.recv_timeout(Duration::from_secs(5)).unwrap();
    worker.join().unwrap();
}

#[test]
fn later_page_errors_and_aggregate_response_limit_cannot_be_hidden_by_an_earlier_page() {
    let first = br#"{"data":[{"id":"one"}],"has_more":true,"last_id":"one"}"#.to_vec();
    for (status, body, expected) in [
        (
            403,
            b"fixture-secret private upstream body".to_vec(),
            "models.permission_denied",
        ),
        (200, vec![b' '; 1024 * 1024], "models.response_too_large"),
    ] {
        let (endpoint, incoming, worker) =
            sequence_server(vec![(200, first.clone()), (status, body)]);
        assert_eq!(
            block_on(discover_models(endpoint, "fixture-secret".into())).unwrap_err(),
            expected
        );
        incoming.recv_timeout(Duration::from_secs(5)).unwrap();
        incoming.recv_timeout(Duration::from_secs(5)).unwrap();
        worker.join().unwrap();
    }
}

#[test]
fn cursor_discovery_is_bounded_in_request_count() {
    let pages = (0..10)
        .map(|i| {
            let id = format!("account-model-{i}");
            (
                200,
                serde_json::to_vec(
                    &serde_json::json!({"data":[{"id":id}],"has_more":true,"last_id":id}),
                )
                .unwrap(),
            )
        })
        .collect();
    let (endpoint, incoming, worker) = sequence_server(pages);
    assert_eq!(
        block_on(discover_models(endpoint, "fixture-secret".into())).unwrap_err(),
        "models.response_too_large"
    );
    for _ in 0..10 {
        incoming.recv_timeout(Duration::from_secs(5)).unwrap();
    }
    worker.join().unwrap();
}
