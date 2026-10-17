#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
//! Explicit private-source integration validation through the shared queue.
//! Semantic grouping is a bounded fixture, NOT a real LLM quality result.
use async_trait::async_trait;
use linewise_app::{contract::ProcessSubtitleRequest, App};
use linewise_bootstrap::{
    processing_queue::ProcessingCommand, processing_runtime::ProcessingRuntime,
};
use linewise_core::{
    cachekey::content_hash, decode_bytes, linearize, parse_cues, Subtitle, SubtitleFormat,
    TaskLifecycle,
};
use linewise_media::process::ProcessControl;
use linewise_providers::{transport::RawProvider, ProviderError};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};

#[derive(Default)]
struct BoundedGroupingFixture {
    requests: Mutex<Vec<Value>>,
}
#[async_trait]
impl RawProvider for BoundedGroupingFixture {
    fn identity(&self) -> &str {
        "downloaded-vtt-bounded-singleton-fixture-v1"
    }
    async fn send(&self, _: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        assert!(request.len() <= 32 * 1024);
        let value: Value = serde_json::from_slice(request).unwrap();
        assert_eq!(value["operation"], "group_fragments");
        let (response, fragments, characters) = match value["mode"].as_str().unwrap() {
            "bounded_cues" => {
                let cues = value["cues"].as_array().unwrap();
                assert!(!cues.is_empty() && cues.len() <= 64);
                assert_eq!(
                    value["window"]["end"].as_u64().unwrap()
                        - value["window"]["start"].as_u64().unwrap(),
                    cues.len() as u64
                );
                let characters = cues
                    .iter()
                    .map(|c| c["text"].as_str().unwrap().chars().count())
                    .sum::<usize>();
                assert!(characters <= 4096);
                assert!(cues
                    .iter()
                    .all(|c| !c["text"].as_str().unwrap().contains("<v ")));
                let groups = cues
                    .iter()
                    .enumerate()
                    .map(|(index, c)| {
                        assert_eq!(c["index"].as_u64().unwrap(), index as u64);
                        vec![index]
                    })
                    .collect::<Vec<_>>();
                (json!({"groups":groups}), cues.len(), characters)
            }
            "grouping_seam" => {
                let left = value["left_sentences"].as_array().unwrap();
                let right = value["right_sentences"].as_array().unwrap();
                assert!((1..=2).contains(&left.len()) && (1..=2).contains(&right.len()));
                let characters = left
                    .iter()
                    .chain(right)
                    .map(|s| s.as_str().unwrap().chars().count())
                    .sum::<usize>();
                assert!(characters <= 4096);
                (json!({"decision":"keep"}), 0, characters)
            }
            other => panic!("unexpected semantic fixture operation: {other}"),
        };
        self.requests.lock().unwrap().push(json!({
            "mode":value["mode"], "request_bytes":request.len(), "fragment_count":fragments,
            "characters":characters, "request_sha256":content_hash(request),
            "window":value.get("window"), "boundary":value.get("boundary")
        }));
        Ok(serde_json::to_vec(&response).unwrap())
    }
}

fn unique_root(root: &std::path::Path) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    root.join(format!(
        "{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}
fn wait(
    handle: &linewise_bootstrap::processing_runtime::ProcessingHandle,
    key: &str,
) -> linewise_core::processing_queue::ProcessingJob {
    let (send, receive) = mpsc::channel();
    let handle = handle.clone();
    let key = key.to_owned();
    std::thread::spawn(move || {
        let _ = send.send(futures::executor::block_on(handle.wait(&key)));
    });
    receive
        .recv_timeout(Duration::from_secs(60))
        .expect("bounded fixture course wait timed out")
        .unwrap()
}

#[test]
#[ignore = "requires explicit private VTT input paths; fixture semantic output, no models"]
fn downloaded_long_vtt_uses_shared_durable_queue_and_replays_without_dispatch() {
    let paths: Vec<PathBuf> =
        serde_json::from_str(&std::env::var("LINEWISE_VTT_INPUTS_JSON").unwrap()).unwrap();
    let proofs = PathBuf::from(std::env::var_os("LINEWISE_VTT_QUEUE_PROOF_DIR").unwrap());
    std::fs::create_dir_all(&proofs).unwrap();
    let parser_evidence: Value = serde_json::from_str(include_str!(
        "../../linewise-core/validation/vtt-downloads-20261018.json"
    ))
    .unwrap();
    let mut receipts = Vec::new();
    for (ordinal, source) in paths.into_iter().enumerate() {
        let bytes = std::fs::read(&source).unwrap();
        let hash = content_hash(&bytes);
        let expected = parser_evidence["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|receipt| receipt["source_sha256"] == hash)
            .expect("input differs from preserved actual VTT source proof");
        let (decoded, _) = decode_bytes(&bytes);
        let parsed = Subtitle {
            lang: "en".into(),
            cues: parse_cues(SubtitleFormat::Vtt, &decoded),
        };
        assert_eq!(
            parsed.cues.len() as u64,
            expected["raw_cues"].as_u64().unwrap()
        );
        assert_eq!(
            parsed.cues.last().unwrap().end_ms,
            expected["last_end_ms"].as_u64().unwrap()
        );
        let directory = unique_root(&proofs);
        std::fs::create_dir_all(&directory).unwrap();
        let database = directory.join("state.sqlite");
        let fixture = Arc::new(BoundedGroupingFixture::default());
        let stores = linewise_storage::SqliteStores::open(&database).unwrap();
        let mut runtime =
            ProcessingRuntime::start(App::new(stores, fixture.clone()), "vtt-first-worker".into())
                .unwrap();
        let handle = runtime.handle();
        let id = format!("019a0000-0000-7000-8000-{:012x}", 0x9a0 + ordinal);
        let request = ProcessSubtitleRequest {
            idempotency_key: id.clone(),
            source: bytes,
            format: SubtitleFormat::Vtt,
            language: "en".into(),
            media_duration_ms: None,
        };
        handle
            .enqueue(
                ProcessingCommand::Subtitle {
                    request: request.clone(),
                },
                1,
                &ProcessControl::default(),
            )
            .unwrap();
        let job = wait(&handle, &id);
        assert_eq!(job.state, TaskLifecycle::Completed, "{:?}", job.failure);
        let result: Value = serde_json::from_slice(job.result.as_deref().unwrap()).unwrap();
        let material_id = result["material_id"].as_str().unwrap();
        assert_eq!(material_id, hash);
        {
            let shared = handle.app();
            let app = futures::executor::block_on(shared.lock());
            let material = app.material(material_id).unwrap().unwrap();
            assert_eq!(material.source_hash, hash);
            assert_eq!(material.raw, parsed);
            assert_eq!(material.linear, linearize(&parsed).unwrap());
            assert_eq!(material.sentences.len(), parsed.cues.len());
            let course = app.course(material_id).unwrap();
            assert!(!course.reading_only);
            assert_eq!(course.sentences.len(), parsed.cues.len());
            for ((cue, sentence), view) in parsed
                .cues
                .iter()
                .zip(&material.sentences)
                .zip(&course.sentences)
            {
                assert_eq!(sentence.first_cue_index, cue.id as u32);
                assert_eq!(sentence.last_cue_index, cue.id as u32);
                assert_eq!(sentence.raw_text, cue.text);
                assert_eq!(
                    (sentence.start_ms, sentence.end_ms),
                    (cue.start_ms, cue.end_ms)
                );
                assert_eq!(view.raw_text, cue.text);
                assert_eq!(view.clean_text, cue.text);
                assert!(!view.raw_text.contains("<v "));
                assert_eq!(
                    (view.start_ms, view.end_ms),
                    (Some(cue.start_ms), Some(cue.end_ms))
                );
            }
        }
        let requests = fixture.requests.lock().unwrap().clone();
        assert!(requests.iter().any(|r| r["mode"] == "bounded_cues"));
        assert!(requests.iter().any(|r| r["mode"] == "grouping_seam"));
        let sends_before_restart = requests.len();
        runtime.shutdown().unwrap();
        drop(handle);
        drop(runtime);
        let stores = linewise_storage::SqliteStores::open(&database).unwrap();
        let mut reopened = ProcessingRuntime::start(
            App::new(stores, fixture.clone()),
            "vtt-reopened-worker".into(),
        )
        .unwrap();
        let handle = reopened.handle();
        let replay = handle
            .enqueue(
                ProcessingCommand::Subtitle {
                    request: request.clone(),
                },
                999,
                &ProcessControl::default(),
            )
            .unwrap();
        assert_eq!(replay.state, TaskLifecycle::Completed);
        assert_eq!(replay.result, job.result);
        let mut changed = request;
        changed.source.push(b'\n');
        assert!(handle
            .enqueue(
                ProcessingCommand::Subtitle { request: changed },
                1000,
                &ProcessControl::default()
            )
            .is_err());
        assert_eq!(fixture.requests.lock().unwrap().len(), sends_before_restart);
        reopened.shutdown().unwrap();
        receipts.push(json!({
            "source_name":source.file_name().unwrap().to_string_lossy(), "source_sha256":hash,
            "raw_cues":parsed.cues.len(), "sentences":result["sentence_count"],
            "last_end_ms":parsed.cues.last().unwrap().end_ms, "voice_tag_residue":0,
            "dispatches":requests.len(), "group_dispatches":requests.iter().filter(|r|r["mode"]=="bounded_cues").count(),
            "seam_dispatches":requests.iter().filter(|r|r["mode"]=="grouping_seam").count(),
            "max_request_bytes":requests.iter().map(|r|r["request_bytes"].as_u64().unwrap()).max(),
            "max_fragment_count":requests.iter().map(|r|r["fragment_count"].as_u64().unwrap()).max(),
            "max_characters":requests.iter().map(|r|r["characters"].as_u64().unwrap()).max(),
            "restart_extra_dispatches":0,"same_uuid_changed_input_conflicts":true,
            "source_byte_hash_preserved":true,"course_text_and_time_axis_exact":true
        }));
    }
    let evidence = json!({"scope":"actual original VTT through ProcessingRuntime durable queue, bounded singleton/keep semantic fixture, SQLite course+restart replay; NOT real LLM, ASR, audio rendering or UI acceptance", "files":receipts});
    std::fs::write(
        proofs.join("receipt.json"),
        serde_json::to_vec_pretty(&evidence).unwrap(),
    )
    .unwrap();
}
