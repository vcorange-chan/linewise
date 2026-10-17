use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::{Child, ChildStdin, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

struct Client {
    child: Child,
    input: Option<ChildStdin>,
    output: mpsc::Receiver<Value>,
    next: u64,
}
impl Client {
    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let message = json!({"jsonrpc":"2.0","id":self.next,"method":method,"params":params});
        writeln!(self.input.as_mut().unwrap(), "{message}").unwrap();
        self.input.as_mut().unwrap().flush().unwrap();
        let reply = self
            .output
            .recv_timeout(Duration::from_secs(5))
            .expect("stdin response blocked while provider response was withheld");
        assert_eq!(reply["id"], self.next, "{reply}");
        reply
    }
    fn queue(&mut self, params: Value) -> Value {
        let reply = self.rpc("workspace_command", params);
        assert!(reply.get("error").is_none(), "{reply}");
        reply["result"].clone()
    }
    fn finish(mut self) {
        drop(self.input.take());
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success());
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "runtime did not join on stdin EOF"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn stdin_queue_ack_status_events_and_cancel_work_while_provider_is_blocked() {
    let root = std::env::temp_dir().join(format!(
        "linewise-queue-stdin-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!(
        "http://{}/v1/chat/completions",
        listener.local_addr().unwrap()
    );
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut incoming = Vec::new();
        let mut chunk = [0; 4096];
        loop {
            let n = socket.read(&mut chunk).unwrap();
            assert_ne!(n, 0);
            incoming.extend_from_slice(&chunk[..n]);
            if let Some(end) = incoming.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&incoming[..end]);
                let size = head
                    .lines()
                    .find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        key.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if incoming.len() >= end + 4 + size {
                    break;
                }
            }
        }
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(20)).unwrap();
        let body = json!({"choices":[{"finish_reason":"stop","message":{"content":"{\"groups\":[[0]]}"}}]}).to_string();
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
    });
    let config = root.join("config.json");
    std::fs::write(&config, json!({"profiles":[{"id":"local-contract","endpoint":endpoint,"model":"contract-model","credential_ref":"LINEWISE_STDIN_CONTRACT_KEY","timeout_ms":30000}],"routes":{"group_fragments":"local-contract","rewrite_sentence":null,"verify_equivalence":null,"translate":null}}).to_string()).unwrap();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_linewise-headless"))
        .arg("--db")
        .arg(root.join("state.sqlite"))
        .arg("--config")
        .arg(config)
        .env(
            "LINEWISE_STDIN_CONTRACT_KEY",
            "local-contract-value-not-a-real-key",
        )
        .env_remove("HTTP_PROXY")
        .env_remove("HTTPS_PROXY")
        .env_remove("ALL_PROXY")
        .env("NO_PROXY", "127.0.0.1,localhost")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let input = child.stdin.take();
    let stdout = child.stdout.take().unwrap();
    let (output_tx, output) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let line = line.unwrap();
            let value = serde_json::from_str(&line).unwrap();
            if output_tx.send(value).is_err() {
                break;
            }
        }
    });
    let mut client = Client {
        child,
        input,
        output,
        next: 0,
    };
    let first_id = "019a0000-0000-7000-8000-000000000902";
    let source = b"1\n00:00:00,000 --> 00:00:01,000\nOriginal blocked request.";
    let first_request = json!({"idempotency_key":first_id,"source":source.as_slice(),"format":"srt","language":"en","media_duration_ms":null});
    let acknowledged = client.queue(
        json!({"queue_submit":{"command":{"subtitle":{"request":first_request}},"now_ms":100}}),
    );
    assert_eq!(acknowledged["request_id"], first_id);
    assert_eq!(acknowledged["state"], "queued");
    assert!(acknowledged.get("payload").is_none());
    if entered_rx.recv_timeout(Duration::from_secs(5)).is_err() {
        let job = client.queue(json!({"queue_get":{"request_id":first_id}}));
        panic!("local provider did not receive a request: {job}");
    }
    let events = client.rpc("events_since", json!({"seq":0}));
    assert_eq!(events["result"][0]["event"]["kind"], "import_started");
    let overview = client.queue(json!({"queue_snapshot":{}}));
    assert_eq!(overview["jobs"][0]["state"], "active");
    assert!(overview["jobs"][0].get("payload").is_none());
    let second_id = "019a0000-0000-7000-8000-000000000903";
    let second = client.queue(json!({"queue_submit":{"command":{"text":{"request":{"idempotency_key":second_id,"source":b"Queued exact reading.".as_slice(),"language":"en","audio_path":null,"audio_hash":null,"audio_duration_ms":null}}},"now_ms":101}}));
    assert_eq!(second["state"], "queued");
    let cancelled = client.queue(
        json!({"queue_cancel":{"request_id":second_id,"expected_revision":second["revision"]}}),
    );
    assert_eq!(cancelled["state"], "cancelled");
    let queried = client.queue(json!({"queue_get":{"request_id":second_id}}));
    assert_eq!(queried["state"], "cancelled");
    let invalid = client.rpc(
        "workspace_command",
        json!({"queue_snapshot":{"extra":true}}),
    );
    assert_eq!(
        invalid["error"]["message"],
        "invalid processing queue command"
    );
    release_tx.send(()).unwrap();
    server.join().unwrap();
    let start = Instant::now();
    let completed = loop {
        let job = client.queue(json!({"queue_get":{"request_id":first_id}}));
        if job["state"] == "completed" {
            break job;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{job}");
        std::thread::sleep(Duration::from_millis(10));
    };
    let replayed = client.rpc("process_subtitle", first_request);
    assert_eq!(replayed["result"], completed["result"]);
    client.finish();
    reader.join().unwrap();
}
