#![cfg(feature = "http")]
use futures::executor::block_on;
use linewise_providers::{
    config::{ChatProfile, MemorySecrets, OperationRoutes, ProviderConfig},
    http::HttpRegistry,
    transport::{ProviderExecutionContext, RawProvider},
    ProviderError,
};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
// These contracts intentionally measure a process-wide network cap. Isolate
// their synthetic servers so the test runner's own parallelism cannot compete.
fn serial() -> std::sync::MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    SERIAL.lock().unwrap_or_else(|error| error.into_inner())
}
struct Server {
    url: String,
    calls: Arc<Mutex<Vec<(Instant, Value)>>>,
    peak: Arc<AtomicUsize>,
    incoming: mpsc::Receiver<()>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
fn read_request(socket: &mut TcpStream) -> Value {
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut bytes = Vec::new();
    let mut buf = [0; 8192];
    loop {
        let n = socket.read(&mut buf).unwrap();
        assert!(n > 0);
        bytes.extend_from_slice(&buf[..n]);
        if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            let length: usize = String::from_utf8_lossy(&bytes[..end])
                .lines()
                .find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse().unwrap())
                })
                .unwrap();
            if bytes.len() >= end + 4 + length {
                return serde_json::from_slice(&bytes[end + 4..end + 4 + length]).unwrap();
            }
        }
    }
}
impl Server {
    fn new(first_rate_limit: Option<&str>, delay_ms: u64) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/chat", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let peak = Arc::new(AtomicUsize::new(0));
        let active = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, incoming) = mpsc::channel();
        let worker_calls = calls.clone();
        let worker_peak = peak.clone();
        let worker_stop = stop.clone();
        let headers = first_rate_limit.map(str::to_owned);
        let worker = thread::spawn(move || {
            let mut handlers = Vec::new();
            while !worker_stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut socket, _)) => {
                        // Windows accepted sockets inherit the listener's nonblocking mode.
                        socket.set_nonblocking(false).unwrap();
                        let calls = worker_calls.clone();
                        let peak = worker_peak.clone();
                        let active = active.clone();
                        let tx = tx.clone();
                        let headers = headers.clone();
                        handlers.push(thread::spawn(move || {
                            let body = read_request(&mut socket);
                            let number = { let mut entries = calls.lock().unwrap(); entries.push((Instant::now(), body)); entries.len() };
                            let current = active.fetch_add(1, Ordering::AcqRel) + 1;
                            peak.fetch_max(current, Ordering::AcqRel); tx.send(()).unwrap();
                            thread::sleep(Duration::from_millis(delay_ms));
                            let limited = number == 1 && headers.is_some();
                            let (status, body) = if limited {(429, br#"{"error":{"type":"rate_limit_reached_error","message":"synthetic account busy"}}"#.to_vec())}
                                else {(200, br#"{"choices":[{"finish_reason":"stop","message":{"content":"{}"}}]}"#.to_vec())};
                            let header = if limited { headers.as_deref().unwrap_or("") } else { "" };
                            // Mark completion before exposing its terminal response.
                            active.fetch_sub(1, Ordering::AcqRel);
                            write!(socket, "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n{header}\r\n", body.len()).unwrap();
                            socket.write_all(&body).unwrap();
                        }));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1))
                    }
                    Err(error) => panic!("synthetic listener: {error}"),
                }
            }
            for handler in handlers {
                handler.join().unwrap();
            }
        });
        Self {
            url,
            calls,
            peak,
            incoming,
            stop,
            worker: Some(worker),
        }
    }
    fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let result = self.worker.take().unwrap().join();
        if !thread::panicking() {
            result.unwrap();
        }
    }
}
fn config(
    url: &str,
    limit: Option<u16>,
    other_limit: Option<u16>,
    other_credential: &str,
) -> ProviderConfig {
    ProviderConfig {
        profiles: vec![
            ChatProfile {
                id: "main".into(),
                endpoint: url.into(),
                model: "model-a".into(),
                credential_ref: "account-a".into(),
                timeout_ms: 2000,
                request_options: None,
                max_concurrency: limit,
            },
            ChatProfile {
                id: "other".into(),
                endpoint: url.into(),
                model: "model-b".into(),
                credential_ref: other_credential.into(),
                timeout_ms: 2000,
                request_options: None,
                max_concurrency: other_limit,
            },
        ],
        routes: OperationRoutes {
            text_processing: None,
            group_fragments: Some("main".into()),
            rewrite_sentence: Some("main".into()),
            verify_equivalence: Some("other".into()),
            translate: Some("other".into()),
        },
    }
}
fn registry(config: ProviderConfig) -> Arc<HttpRegistry> {
    let secrets = Arc::new(MemorySecrets::default());
    for credential in ["account-a", "account-b"] {
        secrets
            .insert(credential.into(), "synthetic-key".into())
            .unwrap();
    }
    Arc::new(HttpRegistry::new(config, secrets).unwrap())
}
fn request(operation: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"operation":operation,"text":"synthetic"})).unwrap()
}
#[test]
fn same_account_different_models_operations_and_registries_share_lowest_limit() {
    let _serial = serial();
    let server = Server::new(None, 50);
    let cfg = config(&server.url, Some(4), Some(1), "account-a");
    let first = registry(cfg.clone());
    let second = registry(cfg);
    let results = block_on(futures::future::join_all((0..6).map(|n| {
        let provider = if n % 2 == 0 {
            first.clone()
        } else {
            second.clone()
        };
        async move {
            provider
                .send(
                    &format!("task-{n}"),
                    &request(if n % 2 == 0 {
                        "group_fragments"
                    } else {
                        "translate"
                    }),
                )
                .await
        }
    })));
    assert!(results.iter().all(Result::is_ok));
    assert_eq!(server.count(), 6);
    assert_eq!(server.peak.load(Ordering::Acquire), 1);
    let calls = server.calls.lock().unwrap();
    assert!(calls.iter().any(|(_, body)| body["model"] == "model-a"));
    assert!(calls.iter().any(|(_, body)| body["model"] == "model-b"));
    assert!(calls
        .iter()
        .all(|(_, body)| body.get("max_concurrency").is_none()));
}
#[test]
fn different_credentials_on_same_endpoint_can_run_in_parallel() {
    let _serial = serial();
    let server = Server::new(None, 100);
    let provider = registry(config(&server.url, Some(1), Some(1), "account-b"));
    let group = request("group_fragments");
    let translate = request("translate");
    let (first, second) = block_on(async {
        futures::join!(provider.send("a", &group), provider.send("b", &translate))
    });
    assert!(first.is_ok() && second.is_ok());
    assert_eq!(server.count(), 2);
    assert_eq!(server.peak.load(Ordering::Acquire), 2);
}
#[test]
fn subsequent_tasks_observe_retry_after_or_default_cooldown_without_resending_failure() {
    let _serial = serial();
    for header in ["Retry-After: 1\r\n", ""] {
        let server = Server::new(Some(header), 0);
        let provider = registry(config(&server.url, Some(1), Some(1), "account-a"));
        let failure =
            block_on(provider.send_detailed("limited", &request("group_fragments"))).unwrap_err();
        assert_eq!(
            failure.error,
            ProviderError::RateLimited {
                retry_after: if header.is_empty() { None } else { Some(1000) }
            }
        );
        assert_eq!(failure.details.unwrap().http_status, Some(429));
        let after_failure = Instant::now();
        assert!(block_on(provider.send("different-task", &request("translate"))).is_ok());
        assert!(after_failure.elapsed() >= Duration::from_millis(950));
        assert_eq!(server.count(), 2); // The failed task was never retried.
    }
}
#[test]
fn cancelling_queued_context_is_not_sent_and_does_not_leak_the_account_permit() {
    let _serial = serial();
    let server = Server::new(None, 200);
    let provider = registry(config(&server.url, Some(1), Some(1), "account-a"));
    let active = provider.clone();
    let first = thread::spawn(move || block_on(active.send("active", &request("translate"))));
    server
        .incoming
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    let token = Arc::new(AtomicBool::new(false));
    let waiting_token = token.clone();
    let waiting = provider.clone();
    let queued = thread::spawn(move || {
        block_on(waiting.send_detailed_with_context(
            "cancelled",
            &request("group_fragments"),
            ProviderExecutionContext {
                cancelled: waiting_token,
                progress: None,
            },
        ))
    });
    thread::sleep(Duration::from_millis(40));
    token.store(true, Ordering::Release);
    assert!(matches!(
        queued.join().unwrap().unwrap_err().error,
        ProviderError::NotSent { .. }
    ));
    assert_eq!(server.count(), 1);
    assert!(first.join().unwrap().is_ok());
    assert!(block_on(provider.send("later", &request("translate"))).is_ok());
    assert_eq!(server.count(), 2);
}

#[test]
fn legacy_none_keeps_four_network_slots_and_fifth_request_waits_without_local_refusal() {
    let _serial = serial();
    let server = Server::new(None, 100);
    let provider = registry(config(&server.url, None, None, "account-a"));
    let results = block_on(futures::future::join_all((0..6).map(|n| {
        let provider = provider.clone();
        async move {
            provider
                .send(&format!("legacy-{n}"), &request("translate"))
                .await
        }
    })));
    assert!(results.iter().all(Result::is_ok));
    assert_eq!(server.count(), 6);
    assert_eq!(server.peak.load(Ordering::Acquire), 4);
}
