//! 真实回环HTTP + SQLite执行器；不使用录制provider替代transport。
use futures::executor::block_on;
use linewise_app::{AppError, executor};
use linewise_core::dispatch_audit::DispatchAuditEvent;
use linewise_providers::{
    ProviderError,
    config::{ChatProfile, MemorySecrets, OperationRoutes, ProviderConfig},
    http::HttpRegistry,
};
use linewise_storage::SqliteStores;
use serde_json::json;
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
const REQUEST: &[u8] = br#"{"operation":"group_fragments","cues":[]}"#;
fn fixture(
    responses: Vec<(u16, &'static str, Vec<u8>)>,
) -> (HttpRegistry, Arc<AtomicUsize>, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "http://{}/v1/chat/completions",
        listener.local_addr().unwrap()
    );
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let worker = std::thread::spawn(move || {
        for (status, headers, body) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut incoming = vec![];
            let mut buf = [0; 4096];
            loop {
                let n = stream.read(&mut buf).unwrap();
                assert!(n > 0);
                incoming.extend_from_slice(&buf[..n]);
                if let Some(end) = incoming.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&incoming[..end]);
                    let length = head
                        .lines()
                        .find_map(|s| {
                            let (k, v) = s.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    if incoming.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            counter.fetch_add(1, Ordering::SeqCst);
            let head = format!(
                "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
        }
    });
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .insert("test".into(), "fixture-only-not-a-real-key".into())
        .unwrap();
    let provider = HttpRegistry::new(
        ProviderConfig {
            profiles: vec![ChatProfile {
                id: "p".into(),
                endpoint,
                model: "fixture-model".into(),
                credential_ref: "test".into(),
                timeout_ms: 5000,
                request_options: None,
                max_concurrency: None,
            }],
            routes: OperationRoutes {
                group_fragments: Some("p".into()),
                ..Default::default()
            },
        },
        secrets,
    )
    .unwrap();
    (provider, calls, worker)
}
fn path() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/http-dispatch-tests");
    std::fs::create_dir_all(&root).unwrap();
    root.join(format!(
        "{}-{nonce}-{}.sqlite",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}
#[test]
fn explicit_429_receipt_survives_restart_and_user_retry_persists_wire_original() {
    let wire = serde_json::to_vec(
        &json!({"choices":[{"finish_reason":"stop","message":{"content":"{\"groups\":[[0]]}"}}]}),
    )
    .unwrap();
    let (provider, calls, server) = fixture(vec![
        (429, "Retry-After: 0\r\n", b"rate limit".to_vec()),
        (200, "", wire.clone()),
    ]);
    let file = path();
    let stores = SqliteStores::open(&file).unwrap();
    let result: Result<serde_json::Value, _> = block_on(executor::execute(
        &*stores.checkpoints,
        &provider,
        "task-http",
        REQUEST,
    ));
    let Err(AppError::ProviderDetailed(failure)) = result else {
        panic!("rate-limit response must retain its public vendor details: {result:?}");
    };
    assert!(matches!(failure.error, ProviderError::RateLimited { .. }));
    let details = failure.details.unwrap();
    assert_eq!(details.http_status, Some(429));
    assert_eq!(details.message, "rate limit");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(
        stores
            .checkpoints
            .raw_response("task-http")
            .unwrap()
            .is_none()
    );
    drop(stores);
    let stores = SqliteStores::open(&file).unwrap();
    let result: serde_json::Value = block_on(executor::execute(
        &*stores.checkpoints,
        &provider,
        "task-http",
        REQUEST,
    ))
    .unwrap();
    assert_eq!(result, json!({"groups":[[0]]}));
    assert_eq!(
        stores.checkpoints.raw_response("task-http").unwrap(),
        Some(wire)
    );
    assert_eq!(
        stores
            .checkpoints
            .dispatch_audit("task-http")
            .unwrap()
            .len(),
        4
    );
    let _: serde_json::Value = block_on(executor::execute(
        &*stores.checkpoints,
        &provider,
        "task-http",
        REQUEST,
    ))
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    server.join().unwrap();
}
#[test]
fn unknown_http_result_and_saved_bad_envelope_never_resend_after_restart() {
    for (status, body) in [
        (503, b"unknown backend result".to_vec()),
        (200, b"{bad wire envelope".to_vec()),
    ] {
        let (provider, calls, server) = fixture(vec![(status, "", body.clone())]);
        let file = path();
        let stores = SqliteStores::open(&file).unwrap();
        let result: Result<serde_json::Value, _> = block_on(executor::execute(
            &*stores.checkpoints,
            &provider,
            "task-unknown",
            REQUEST,
        ));
        assert!(result.is_err());
        drop(stores);
        let stores = SqliteStores::open(&file).unwrap();
        let result: Result<serde_json::Value, _> = block_on(executor::execute(
            &*stores.checkpoints,
            &provider,
            "task-unknown",
            REQUEST,
        ));
        assert!(result.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        if status == 200 {
            assert_eq!(
                stores.checkpoints.raw_response("task-unknown").unwrap(),
                Some(body)
            );
            assert!(matches!(
                stores
                    .checkpoints
                    .dispatch_audit("task-unknown")
                    .unwrap()
                    .last()
                    .unwrap()
                    .event,
                DispatchAuditEvent::ResponsePersisted { .. }
            ));
        } else {
            assert!(
                stores
                    .checkpoints
                    .raw_response("task-unknown")
                    .unwrap()
                    .is_none()
            );
        }
        server.join().unwrap();
    }
}
