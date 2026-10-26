#![cfg(feature = "http")]
use futures::executor::block_on;
use linewise_core::{
    course_batches::{MeasuredStageProgress, StageProgressSink},
    text_stream::{TextStreamPhase, TextStreamUpdate},
};
use linewise_providers::{
    config::{ChatProfile, MemorySecrets, OperationRoutes, ProviderConfig},
    http::{decode_chat_response, HttpRegistry},
    transport::{ProviderExecutionContext, RawProvider},
    ProviderError,
};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
#[derive(Default)]
struct Sink {
    events: Mutex<Vec<TextStreamUpdate>>,
    cancel_on_sentence: Option<Arc<AtomicBool>>,
}
impl StageProgressSink for Sink {
    fn report(&self, _: MeasuredStageProgress) {}
    fn report_text_stream(&self, u: TextStreamUpdate) {
        if u.snapshot.received_sentences > 0 {
            if let Some(flag) = &self.cancel_on_sentence {
                flag.store(true, Ordering::Release);
            }
        }
        self.events.lock().unwrap().push(u);
    }
}
fn frame(content: &str) -> Vec<u8> {
    format!("data: {}\n\n",json!({"model":"account-model","choices":[{"index":0,"delta":{"content":content},"finish_reason":null}]})).into_bytes()
}
fn end(reason: &str) -> Vec<u8> {
    format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({"choices":[{"index":0,"delta":{},"finish_reason":reason}]})
    )
    .into_bytes()
}
fn provider(url: String) -> HttpRegistry {
    let profile = ChatProfile {
        id: "main".into(),
        endpoint: url,
        model: "account-model".into(),
        credential_ref: "key".into(),
        timeout_ms: 80,
        request_options: None,
        max_concurrency: Some(1),
    };
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .insert("key".into(), "synthetic-key".into())
        .unwrap();
    HttpRegistry::new(
        ProviderConfig {
            profiles: vec![profile],
            routes: OperationRoutes {
                text_processing: Some("main".into()),
                ..Default::default()
            },
        },
        secrets,
    )
    .unwrap()
}
fn input() -> Vec<u8> {
    serde_json::to_vec(&json!({"operation":"process_source_text_batch_v1","recipe":"semantic_text_first_v5","schema_version":1,"language":"en","target_language":"", "window":{"parent_request_hash":"parent","source_complete":true,"budget_recipe":"twenty_minute_joint_stream_v1"},"context_before":[],"context_after":[],"source_text":"First sentence. Second sentence."})).unwrap()
}
fn run_input(
    parts: Vec<(Vec<u8>, u64)>,
    cancel_on_sentence: bool,
    request: Vec<u8>,
) -> (
    Result<Vec<u8>, linewise_providers::transport::ProviderFailure>,
    Arc<Sink>,
    Value,
    Duration,
) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/chat/completions", listener.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut wire = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let n = socket.read(&mut buffer).unwrap();
            assert!(n > 0);
            wire.extend_from_slice(&buffer[..n]);
            if let Some(end) = wire.windows(4).position(|v| v == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&wire[..end]);
                let size = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                if wire.len() >= end + 4 + size {
                    break;
                }
            }
        }
        let at = wire.windows(4).position(|v| v == b"\r\n\r\n").unwrap();
        let body: Value = serde_json::from_slice(&wire[at + 4..]).unwrap();
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        for (bytes, delay) in parts {
            std::thread::sleep(Duration::from_millis(delay));
            if socket
                .write_all(&bytes)
                .and_then(|_| socket.flush())
                .is_err()
            {
                break;
            }
        }
        body
    });
    let cancelled = Arc::new(AtomicBool::new(false));
    let sink = Arc::new(Sink {
        cancel_on_sentence: cancel_on_sentence.then(|| cancelled.clone()),
        ..Default::default()
    });
    let provider = provider(url);
    let started = Instant::now();
    let result = block_on(provider.send_detailed_with_context(
        "stream-task",
        &request,
        ProviderExecutionContext {
            cancelled,
            progress: Some(sink.clone()),
        },
    ));
    let duration = started.elapsed();
    let wire = worker.join().unwrap();
    (result, sink, wire, duration)
}
fn run(
    parts: Vec<(Vec<u8>, u64)>,
    cancel_on_sentence: bool,
) -> (
    Result<Vec<u8>, linewise_providers::transport::ProviderFailure>,
    Arc<Sink>,
    Value,
    Duration,
) {
    run_input(parts, cancel_on_sentence, input())
}
#[test]
fn v6_stream_preserves_raw_and_counts_objects_while_bad_mt_stays_local() {
    use linewise_core::{
        processed_text_batch::{
            validate_referenced_text_response, ReferencedTextBatchResponse, ReferencedTextPlan,
        },
        source_text_batch::SourceTextPlan,
    };
    let plan = ReferencedTextPlan::from_source_plan(&SourceTextPlan::from_text(
        "First sentence. Second sentence.",
    ));
    let cut = plan
        .units
        .iter()
        .position(|unit| unit.text.starts_with("Second"))
        .unwrap();
    let binding = plan.source_binding("parent");
    let mut request: Value = serde_json::from_slice(&input()).unwrap();
    request.as_object_mut().unwrap().remove("source_text");
    request["operation"] = json!("process_referenced_text_batch_v1");
    request["recipe"] = json!("referenced_processed_text_v6");
    request["target_language"] = json!("zh");
    request["source_binding"] = json!(binding);
    request["source_units"] = serde_json::to_value(&plan.units).unwrap();
    let response=json!({
        "schema_version":1,"source_binding":binding,
        "sentences":[
            {"source_range":{"start":0,"end":cut},"processed_text":"FIRST SENTENCE!",
                "deleted_ranges":[],"translation":{"text":"invalid MT shape"}},
            {"source_range":{"start":cut,"end":plan.units.len()},"processed_text":"Second sentence.",
                "deleted_ranges":[],"translation":"保留译文"}
        ],"pending_tail":null
    }).to_string();
    let raw = [frame(&response), end("stop")].concat();
    let (received, sink, wire, _) = run_input(
        vec![(raw.clone(), 0)],
        false,
        serde_json::to_vec(&request).unwrap(),
    );
    let saved = received.unwrap();
    assert_eq!(saved, raw);
    assert_eq!(wire["stream"], true);
    assert!(wire["messages"][0]["content"]
        .as_str()
        .unwrap()
        .contains("referenced_processed_text_v6"));
    let decoded = decode_chat_response(&saved).unwrap();
    assert_eq!(decoded, response.as_bytes());
    let response: ReferencedTextBatchResponse = serde_json::from_slice(&decoded).unwrap();
    let adopted =
        validate_referenced_text_response(&plan, &response, true, "zh", &binding, "en").unwrap();
    assert_eq!(adopted.sentences[0].processed_text, "FIRST SENTENCE!");
    assert!(adopted.sentences[0].script.is_some());
    assert!(adopted.sentences[0].translation.is_none());
    assert!(!adopted.sentences[0].diagnostics.is_empty());
    assert_eq!(
        adopted.sentences[1].translation.as_deref(),
        Some("保留译文")
    );
    assert!(adopted.sentences[1].diagnostics.is_empty());
    let events = sink.events.lock().unwrap();
    assert_eq!(events.last().unwrap().snapshot.received_sentences, 2);
    assert_eq!(
        events
            .iter()
            .map(|event| event.sentences.len())
            .sum::<usize>(),
        2
    );
    assert_eq!(
        events
            .iter()
            .flat_map(|event| event.raw.clone())
            .collect::<Vec<_>>(),
        raw
    );
}
#[test]
fn one_request_streams_complete_objects_and_preserves_original_wire_before_decode() {
    let content = r#"{"schema_version":1,"sentences":[{"source_text":"First sentence.","edit_script":null,"translation":null},{"source_text":"Second sentence.","edit_script":null,"translation":null}]}"#;
    let raw = [frame(&content[..98]), frame(&content[98..]), end("stop")].concat();
    let (result, sink, wire, _) = run(vec![(raw.clone(), 0)], false);
    let saved = result.unwrap();
    assert_eq!(saved, raw);
    assert_eq!(wire["stream"], true);
    assert_eq!(decode_chat_response(&saved).unwrap(), content.as_bytes());
    let events = sink.events.lock().unwrap();
    assert_eq!(
        events.last().unwrap().snapshot.phase,
        TextStreamPhase::Received
    );
    assert_eq!(events.last().unwrap().snapshot.received_sentences, 2);
    assert_eq!(
        events
            .iter()
            .flat_map(|e| e.raw.clone())
            .collect::<Vec<_>>(),
        raw
    );
    assert_eq!(events.iter().map(|e| e.sentences.len()).sum::<usize>(), 2);
}
#[test]
fn flowing_data_survives_old_total_timeout_and_reasoning_is_observed_not_invented() {
    let thinking = format!(
        "data: {}\n\n",
        json!({"choices":[{"index":0,"delta":{"reasoning_content":"observed"}}]})
    )
    .into_bytes();
    let (result, sink, _, elapsed) = run(
        vec![
            (thinking.clone(), 40),
            (thinking.clone(), 40),
            (thinking, 40),
            (
                frame(r#"{"sentences":[{"source_text":"First sentence."}]}"#),
                40,
            ),
            (end("stop"), 40),
        ],
        false,
    );
    assert!(result.is_ok(), "{result:?}");
    assert!(elapsed > Duration::from_millis(160));
    assert!(sink
        .events
        .lock()
        .unwrap()
        .iter()
        .any(|e| e.snapshot.phase == TextStreamPhase::Thinking));
}
#[test]
fn idle_timeout_retains_complete_prefix_without_retry_or_success() {
    let prefix = frame(r#"{"sentences":[{"source_text":"First sentence."},"#);
    let (result, sink, _, elapsed) = run(vec![(prefix.clone(), 0), (Vec::new(), 500)], false);
    assert!(matches!(
        result.unwrap_err().error,
        ProviderError::Ambiguous { .. }
    ));
    assert!(elapsed < Duration::from_secs(2));
    let events = sink.events.lock().unwrap();
    let last = events.last().unwrap();
    assert_eq!(last.snapshot.phase, TextStreamPhase::Failed);
    assert_eq!(last.snapshot.received_sentences, 1);
    assert!(last.snapshot.error.as_ref().unwrap().contains("超时"));
    assert_eq!(
        events
            .iter()
            .flat_map(|e| e.raw.clone())
            .collect::<Vec<_>>(),
        prefix
    );
}
#[test]
fn cancellation_aborts_owned_stream_after_saving_prefix_and_returns_exit() {
    let (result, sink, _, elapsed) = run(
        vec![
            (
                frame(r#"{"sentences":[{"source_text":"First sentence."},"#),
                0,
            ),
            (Vec::new(), 500),
        ],
        true,
    );
    assert!(matches!(
        result.unwrap_err().error,
        ProviderError::Cancelled
    ));
    assert!(elapsed < Duration::from_secs(2));
    let events = sink.events.lock().unwrap();
    assert_eq!(
        events.last().unwrap().snapshot.phase,
        TextStreamPhase::Stopped
    );
    assert_eq!(events.iter().map(|e| e.sentences.len()).sum::<usize>(), 1);
}
#[test]
fn output_length_finish_never_looks_like_a_complete_batch() {
    let raw = [
        frame(r#"{"sentences":[{"source_text":"First sentence."},"#),
        end("length"),
    ]
    .concat();
    let (result, sink, _, _) = run(vec![(raw.clone(), 0)], false);
    assert_eq!(result.unwrap(), raw);
    assert!(decode_chat_response(&raw).is_err());
    assert_eq!(
        sink.events.lock().unwrap().last().unwrap().snapshot.phase,
        TextStreamPhase::Failed
    );
}
#[test]
fn nonstream_review_reports_its_actual_model_while_waiting_without_inventing_thinking() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/chat/completions", listener.local_addr().unwrap());
    let (seen_tx, seen_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut wire = Vec::new();
        let mut buffer = [0; 4096];
        let body = loop {
            let n = socket.read(&mut buffer).unwrap();
            assert!(n > 0);
            wire.extend_from_slice(&buffer[..n]);
            if let Some(at) = wire.windows(4).position(|x| x == b"\r\n\r\n") {
                let length = String::from_utf8_lossy(&wire[..at])
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                if wire.len() >= at + 4 + length {
                    break serde_json::from_slice::<Value>(&wire[at + 4..]).unwrap();
                }
            }
        };
        seen_tx.send(body).unwrap();
        release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let response = json!({"choices":[{"finish_reason":"stop","message":{"content":"{\"schema_version\":1,\"sentences\":[]}"}}]}).to_string();
        write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",response.len(),response).unwrap();
    });
    let mut config = provider(url).config().clone();
    config.profiles[0].timeout_ms = 5000;
    let mut reviewer = config.profiles[0].clone();
    reviewer.id = "reviewer".into();
    reviewer.model = "independent-review-model".into();
    config.profiles.push(reviewer);
    config.routes.verify_equivalence = Some("reviewer".into());
    let secrets = Arc::new(MemorySecrets::default());
    secrets
        .insert("key".into(), "synthetic-key".into())
        .unwrap();
    let provider = HttpRegistry::new(config, secrets).unwrap();
    let mut request: Value = serde_json::from_slice(&input()).unwrap();
    request["operation"] = json!("review_source_text_batch_v1");
    request["review_recipe"] = json!("source_text_review_v1");
    request["thinking_recipe"] = json!("enabled_v1");
    request["processor_plan"] =
        json!([{ "source_text":request["source_text"],"edit_script":null,"translation":null}]);
    let sink = Arc::new(Sink::default());
    let worker_sink = sink.clone();
    let worker = std::thread::spawn(move || {
        block_on(provider.send_detailed_with_context(
            "review-task",
            &serde_json::to_vec(&request).unwrap(),
            ProviderExecutionContext {
                cancelled: Arc::new(AtomicBool::new(false)),
                progress: Some(worker_sink),
            },
        ))
    });
    let body = seen_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_ne!(body["stream"], true);
    {
        let events = sink.events.lock().unwrap();
        let last = &events.last().unwrap().snapshot;
        assert_eq!(
            last.stage,
            linewise_core::course_batches::CourseBatchStage::Verification
        );
        assert_eq!(last.model, "independent-review-model");
        assert_eq!(last.phase, TextStreamPhase::Waiting);
        assert!(events
            .iter()
            .all(|e| e.snapshot.phase != TextStreamPhase::Thinking));
    }
    release_tx.send(()).unwrap();
    assert!(worker.join().unwrap().is_ok());
    server.join().unwrap();
    let events = sink.events.lock().unwrap();
    assert_eq!(
        events.last().unwrap().snapshot.phase,
        TextStreamPhase::Received
    );
    assert!(events
        .iter()
        .all(|e| e.raw.is_empty() && e.sentences.is_empty()));
}

#[test]
fn endpoint_v7_stream_preserves_sse_and_emits_only_complete_endpoint_objects() {
    endpoint_stream_preserves_sse("endpoint_processed_text_v7");
}
#[test]
fn endpoint_v8_stream_preserves_sse_and_emits_only_complete_endpoint_objects() {
    endpoint_stream_preserves_sse("endpoint_processed_text_v8");
}
fn endpoint_stream_preserves_sse(recipe: &str) {
    use linewise_core::{
        processed_text_batch::ReferencedTextPlan, source_text_batch::SourceTextPlan,
    };
    let plan = ReferencedTextPlan::from_source_plan(&SourceTextPlan::from_text(
        "First sentence. Second sentence.",
    ));
    let cut = plan
        .units
        .iter()
        .position(|u| u.text.starts_with("Second"))
        .unwrap();
    let mut request: Value = serde_json::from_slice(&input()).unwrap();
    request.as_object_mut().unwrap().remove("source_text");
    request["operation"] = json!("process_referenced_text_batch_v1");
    request["recipe"] = json!(recipe);
    request["schema_version"] = json!(2);
    request["source_binding"] = json!(plan.source_binding("parent"));
    request["source_units"] = serde_json::to_value(&plan.units).unwrap();
    let mut response=json!({"schema_version":2,"source_binding":plan.source_binding("parent"),"sentences":[
        {"source_end":cut,"processed_text":"First sentence.","deleted_ranges":[],"translation":null},
        {"source_end":plan.units.len(),"processed_text":"Second sentence.","deleted_ranges":[],"translation":null}
    ],"pending_tail":false});
    if recipe == "endpoint_processed_text_v8" {
        for sentence in response["sentences"].as_array_mut().unwrap() {
            sentence.as_object_mut().unwrap().remove("source_end");
            sentence.as_object_mut().unwrap().remove("deleted_ranges");
        }
    }
    let response = response.to_string();
    let split = response.find("translation").unwrap();
    let a = frame(&response[..split]);
    let b = frame(&response[split..]);
    let c = end("stop");
    let raw = [a.clone(), b.clone(), c.clone()].concat();
    let (result, sink, wire, _) = run_input(
        vec![(a, 0), (b, 5), (c, 0)],
        false,
        serde_json::to_vec(&request).unwrap(),
    );
    let saved = result.unwrap();
    assert_eq!(saved, raw);
    assert_eq!(decode_chat_response(&saved).unwrap(), response.as_bytes());
    assert_eq!(wire["stream"], true);
    assert!(wire["messages"][0]["content"]
        .as_str()
        .unwrap()
        .contains(recipe));
    assert_eq!(
        serde_json::from_str::<Value>(wire["messages"][1]["content"].as_str().unwrap()).unwrap(),
        request
    );
    let events = sink.events.lock().unwrap();
    assert_eq!(events.last().unwrap().snapshot.received_sentences, 2);
    let objects = events
        .iter()
        .flat_map(|e| e.sentences.iter())
        .collect::<Vec<_>>();
    assert_eq!(objects.len(), 2);
    if recipe == "endpoint_processed_text_v8" {
        assert!(objects[0].get("source_end").is_none());
        assert!(objects[0].get("deleted_ranges").is_none());
        assert_eq!(objects[0]["processed_text"], "First sentence.");
    } else {
        assert_eq!(objects[0]["source_end"], cut);
    }
    assert!(objects[0].get("source_range").is_none());
    assert_eq!(
        events
            .iter()
            .flat_map(|e| e.raw.clone())
            .collect::<Vec<_>>(),
        raw
    );
}

#[test]
fn endpoint_v7_incomplete_coverage_is_saved_without_inventing_a_tail() {
    use linewise_core::{
        processed_text_batch::ReferencedTextPlan, source_text_batch::SourceTextPlan,
    };
    let plan = ReferencedTextPlan::from_source_plan(&SourceTextPlan::from_text(
        "First sentence. Second sentence.",
    ));
    let mut request: Value = serde_json::from_slice(&input()).unwrap();
    request.as_object_mut().unwrap().remove("source_text");
    request["operation"] = json!("process_referenced_text_batch_v1");
    request["recipe"] = json!("endpoint_processed_text_v7");
    request["schema_version"] = json!(2);
    request["source_binding"] = json!(plan.source_binding("parent"));
    request["source_units"] = serde_json::to_value(&plan.units).unwrap();
    assert!(plan.units.len() > 1);
    let response = json!({"schema_version":2,"source_binding":plan.source_binding("parent"),
        "sentences":[{"source_end":1,"processed_text":"First","deleted_ranges":[],"translation":null}],
        "pending_tail":false}).to_string();
    let frames = vec![(frame(&response), 0), (end("stop"), 0)];
    let raw = frames
        .iter()
        .flat_map(|(bytes, _)| bytes.clone())
        .collect::<Vec<_>>();
    let (result, sink, _, _) = run_input(frames, false, serde_json::to_vec(&request).unwrap());
    let saved = result.unwrap();
    assert_eq!(saved, raw);
    assert_eq!(decode_chat_response(&saved).unwrap(), response.as_bytes());
    let decoded: Value = serde_json::from_slice(&decode_chat_response(&saved).unwrap()).unwrap();
    assert_eq!(decoded["sentences"].as_array().unwrap().len(), 1);
    assert_eq!(decoded["sentences"][0]["source_end"], 1);
    assert_eq!(decoded["pending_tail"], false);
    // Coverage validation belongs to Core/App after saving this original response.
    let events = sink.events.lock().unwrap();
    assert_eq!(events.last().unwrap().snapshot.received_sentences, 1);
}
