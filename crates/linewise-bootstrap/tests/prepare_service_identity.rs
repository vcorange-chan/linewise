#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]

use async_trait::async_trait;
use linewise_app::{contract::ProcessSubtitleRequest, preparation::PrepareCourseRequest};
use linewise_bootstrap::{
    assemble, defaults, processing_queue::ProcessingCommand, processing_runtime::ProcessingRuntime,
};
use linewise_core::{cachekey::content_hash, SubtitleFormat, TaskLifecycle};
use linewise_media::process::ProcessControl;
use linewise_providers::{transport::RawProvider, ProviderError};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

struct TextProvider {
    identity: &'static str,
    calls: AtomicUsize,
}
#[async_trait]
impl RawProvider for TextProvider {
    fn identity(&self) -> &str {
        self.identity
    }
    async fn send(&self, _: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let request: Value = serde_json::from_slice(request).unwrap();
        let response = match request["operation"].as_str().unwrap() {
            "group_fragments" => json!({"groups":[[0]]}),
            "rewrite_sentence" => {
                let end = request["sentence"]["raw_text"]
                    .as_str()
                    .unwrap()
                    .chars()
                    .count();
                json!({"schema_version":2,"ops":[{"op":"keep","src_span":{"start":0,"end":end},"new_text":null,"ts":null,"grounded":null,"reason":null}]})
            }
            "translate" => json!({"translation":"你好。"}),
            other => panic!("unexpected operation: {other}"),
        };
        Ok(serde_json::to_vec(&response).unwrap())
    }
}
struct UnusedSpeech(&'static str);
#[async_trait]
impl RawProvider for UnusedSpeech {
    fn identity(&self) -> &str {
        self.0
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("preparation must not dispatch file ASR")
    }
}

#[test]
fn prepare_with_file_speech_uses_text_identity_and_replays_after_speech_change() {
    let root = std::env::temp_dir().join(format!(
        "prepare-services-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let db = root.join("app.sqlite");
    let text = Arc::new(TextProvider {
        identity: "prepare-text-one",
        calls: AtomicUsize::new(0),
    });
    let mut app = assemble(defaults::sqlite(&db, text.clone()).unwrap());
    app.replace_services(text.clone(), Some(Arc::new(UnusedSpeech("speech-one"))));
    assert_ne!(app.processing_provider_identity(), text.identity());
    let mut runtime = ProcessingRuntime::start(app, "prepare-original".into()).unwrap();
    let handle = runtime.handle();
    let import = ProcessingCommand::Subtitle {
        request: ProcessSubtitleRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000851".into(),
            source: b"1\n00:00:00,000 --> 00:00:01,000\nHello.\n".to_vec(),
            format: SubtitleFormat::Srt,
            language: "en".into(),
            media_duration_ms: Some(1000),
        },
    };
    handle
        .enqueue(import.clone(), 100, &ProcessControl::default())
        .unwrap();
    let imported = futures::executor::block_on(handle.wait(import.request_id())).unwrap();
    assert_eq!(imported.state, TaskLifecycle::Completed);
    let imported_result: Value = serde_json::from_slice(imported.result.as_ref().unwrap()).unwrap();
    let command = ProcessingCommand::Prepare {
        request: PrepareCourseRequest {
            request_id: "019a0000-0000-7000-8000-000000000852".into(),
            material_id: imported_result["material_id"].as_str().unwrap().into(),
            target_language: "zh".into(),
        },
    };
    let admitted = handle
        .enqueue(command.clone(), 200, &ProcessControl::default())
        .unwrap();
    assert_eq!(admitted.command.service_identity, text.identity());
    let prepared = futures::executor::block_on(handle.wait(command.request_id())).unwrap();
    assert_eq!(
        prepared.state,
        TaskLifecycle::Completed,
        "{:?}",
        prepared.failure
    );
    let result = prepared.result.unwrap();
    let course: Value = serde_json::from_slice(&result).unwrap();
    assert_eq!(course["sentences"][0]["translation"], "你好。");
    assert_eq!(text.calls.load(Ordering::SeqCst), 3);
    runtime.shutdown().unwrap();
    drop(handle);
    drop(runtime);

    let connection = rusqlite::Connection::open(&db).unwrap();
    let (context, receipt): (String, Vec<u8>) = connection
        .query_row(
            "SELECT context_hash,result FROM processing_commands WHERE request_id=?1",
            [command.request_id()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(context, content_hash(text.identity().as_bytes()));
    assert_eq!(receipt, result);
    drop(connection);

    let mut app = assemble(defaults::sqlite(&db, text.clone()).unwrap());
    app.replace_services(text.clone(), Some(Arc::new(UnusedSpeech("speech-two"))));
    let mut restarted = ProcessingRuntime::start(app, "prepare-reopen".into()).unwrap();
    let handle = restarted.handle();
    let replay = handle
        .enqueue(command.clone(), 300, &ProcessControl::default())
        .unwrap();
    assert_eq!(replay.state, TaskLifecycle::Completed);
    assert_eq!(replay.result.as_ref(), Some(&result));
    assert_eq!(text.calls.load(Ordering::SeqCst), 3);
    restarted.shutdown().unwrap();
    drop(handle);
    drop(restarted);

    let changed = Arc::new(TextProvider {
        identity: "prepare-text-two",
        calls: AtomicUsize::new(0),
    });
    let mut app = assemble(defaults::sqlite(&db, changed.clone()).unwrap());
    app.replace_services(changed.clone(), Some(Arc::new(UnusedSpeech("speech-two"))));
    let mut changed_runtime = ProcessingRuntime::start(app, "prepare-text-changed".into()).unwrap();
    let handle = changed_runtime.handle();
    assert!(handle
        .enqueue(command, 400, &ProcessControl::default())
        .is_err());
    assert_eq!(changed.calls.load(Ordering::SeqCst), 0);
    changed_runtime.shutdown().unwrap();
    drop(handle);
    drop(changed_runtime);
    std::fs::remove_dir_all(root).unwrap();
}
