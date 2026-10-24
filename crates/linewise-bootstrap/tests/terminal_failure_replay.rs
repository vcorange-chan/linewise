#![cfg(all(
    feature = "factory-http",
    feature = "factory-media",
    feature = "factory-sqlite"
))]
use linewise_app::contract::ProcessSubtitleRequest;
use linewise_bootstrap::{
    assemble, defaults,
    processing_queue::{ProcessingCommand, ProcessingWorker, QueueIngress},
};
use linewise_core::{SubtitleFormat, TaskLifecycle};
use linewise_media::process::ProcessControl;
use linewise_providers::{
    config::{ChatProfile, MemorySecrets, OperationRoutes, ProviderConfig},
    http::HttpRegistry,
};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

struct Peer {
    calls: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Drop for Peer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.worker.take().unwrap().join().unwrap();
    }
}

#[test]
fn permanent_http_failure_details_survive_same_uuid_resume_and_database_reopen_without_resend() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}/chat/completions", listener.local_addr().unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let (counter, stopping) = (calls.clone(), stop.clone());
    let worker = std::thread::spawn(move || {
        while !stopping.load(Ordering::SeqCst) {
            let mut stream = match listener.accept() {
                Ok((stream, _)) => stream,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Err(error) => panic!("loopback accept: {error}"),
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = vec![];
            let mut buffer = [0; 4096];
            loop {
                let read = stream.read(&mut buffer).unwrap();
                assert!(read > 0);
                request.extend_from_slice(&buffer[..read]);
                if let Some(end) = request.windows(4).position(|v| v == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..end]);
                    let length = headers
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap();
                    if request.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            counter.fetch_add(1, Ordering::SeqCst);
            let body = br#"{"error":{"code":"fixture_invalid_input","message":"Synthetic loopback fixture rejected this request intentionally."}}"#;
            write!(stream,"HTTP/1.1 400 Fixture\r\nContent-Length: {}\r\nConnection: close\r\nx-request-id: rejection-1\r\n\r\n",body.len()).unwrap();
            stream.write_all(body).unwrap();
        }
    });
    let _peer = Peer {
        calls: calls.clone(),
        stop,
        worker: Some(worker),
    };
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .insert("synthetic".into(), "loopback-only".into())
        .unwrap();
    let provider = Arc::new(
        HttpRegistry::new(
            ProviderConfig {
                profiles: vec![ChatProfile {
                    id: "fixture".into(),
                    endpoint,
                    model: "synthetic-model".into(),
                    credential_ref: "synthetic".into(),
                    timeout_ms: 5000,
                    request_options: None,
                    max_concurrency: None,
                }],
                routes: OperationRoutes {
                    group_fragments: Some("fixture".into()),
                    ..Default::default()
                },
            },
            secrets,
        )
        .unwrap(),
    );
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/terminal-failure-replay-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let db = root.join("state.sqlite");
    let mut app = assemble(defaults::sqlite(&db, provider.clone()).unwrap());
    let ingress = QueueIngress::from_app(&app);
    let id = "019a0000-0000-7000-8000-000000009902";
    ingress
        .enqueue(
            ProcessingCommand::Subtitle {
                request: ProcessSubtitleRequest {
                    idempotency_key: id.into(),
                    source: b"1\n00:00:00,000 --> 00:00:01,000\nTest sentence.\n".to_vec(),
                    format: SubtitleFormat::Srt,
                    language: "en".into(),
                    media_duration_ms: None,
                },
            },
            100,
            &ProcessControl::default(),
        )
        .unwrap();
    let mut owner = ProcessingWorker::open(&ingress, "first-owner".into()).unwrap();
    let first = owner.run_next(&mut app).unwrap().unwrap();
    assert_eq!(first.state, TaskLifecycle::NeedsManual);
    let failure = first.failure.as_ref().unwrap();
    let details = failure.details.as_ref().unwrap();
    assert_eq!(details.http_status, Some(400));
    assert_eq!(
        details.vendor_code.as_deref(),
        Some("fixture_invalid_input")
    );
    assert_eq!(
        details.message,
        "Synthetic loopback fixture rejected this request intentionally."
    );
    assert_eq!(details.request_id.as_deref(), Some("rejection-1"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    drop(owner);
    drop(ingress);
    drop(app);
    let mut app = assemble(defaults::sqlite(&db, provider).unwrap());
    let ingress = QueueIngress::from_app(&app);
    let mut owner = ProcessingWorker::open(&ingress, "reopened-owner".into()).unwrap();
    let saved = ingress.get(id).unwrap().unwrap();
    assert_eq!(saved.failure, first.failure);
    let resumed = owner.resume(&mut app, id, saved.revision).unwrap();
    assert_eq!(resumed.state, TaskLifecycle::NeedsManual);
    assert_eq!(resumed.command.request_id, id);
    assert_eq!(resumed.generation, first.generation + 1);
    assert_eq!(resumed.failure, first.failure);
    let again = owner.resume(&mut app, id, resumed.revision).unwrap();
    assert_eq!(again.failure, first.failure);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    drop(owner);
    drop(ingress);
    drop(app);
    let stores = linewise_storage::SqliteStores::open(&db).unwrap();
    assert_eq!(
        stores.queue.get(id).unwrap().unwrap().failure,
        first.failure
    );
    let connection = rusqlite::Connection::open(&db).unwrap();
    let (raw, attempts):(u64,u64)=connection.query_row("SELECT (SELECT COUNT(*) FROM raw_responses),(SELECT COUNT(*) FROM dispatch_attempt_audit)",[],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
    assert_eq!(
        raw, 0,
        "HTTP rejection is audit evidence, not a successful response body"
    );
    assert_eq!(
        attempts, 2,
        "one intent and one permanent rejection, no extra dispatch attempt"
    );
    assert_eq!(_peer.calls.load(Ordering::SeqCst), 1);
}
