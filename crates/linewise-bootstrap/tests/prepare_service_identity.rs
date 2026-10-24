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
        translation_recipe: None,
        request: PrepareCourseRequest {
            text_batch_recipe: None,
            batch_review: None,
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

#[test]
fn queued_text_and_saved_transcript_keep_identity_after_file_speech_changes() {
    use linewise_bootstrap::{
        alignment::{import_text, TextFileRequest},
        local_transcript::{import_local_transcript, LocalTranscriptRequest},
        processing_queue::{ProcessingWorker, QueueIngress},
    };
    let root = std::env::temp_dir().join(format!(
        "text-service-scope-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let source = root.join("text.txt");
    std::fs::write(&source, b"File reading without audio.").unwrap();
    let pcm = root.join("saved.wav");
    let mut wave = b"RIFF".to_vec();
    wave.extend(32036u32.to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16u32.to_le_bytes());
    wave.extend(1u16.to_le_bytes());
    wave.extend(1u16.to_le_bytes());
    wave.extend(16000u32.to_le_bytes());
    wave.extend(32000u32.to_le_bytes());
    wave.extend(2u16.to_le_bytes());
    wave.extend(16u16.to_le_bytes());
    wave.extend(b"data");
    wave.extend(32000u32.to_le_bytes());
    wave.resize(32044, 0);
    std::fs::write(&pcm, wave).unwrap();
    let raw = root.join("saved.json");
    std::fs::write(&raw, br#"{"language":"en","segments":[{"start":0.0,"end":0.5,"text":"Recorded speech.","words":[]}]}"#).unwrap();
    let model = root.join("model.fixture");
    std::fs::write(&model, b"saved response identity only; no inference").unwrap();
    let commands = [
        ProcessingCommand::Subtitle {
            request: ProcessSubtitleRequest {
                idempotency_key: "019a0000-0000-7000-8000-000000000861".into(),
                source: b"1\n00:00:00,000 --> 00:00:01,000\nSubtitle text.\n".to_vec(),
                format: SubtitleFormat::Srt,
                language: "en".into(),
                media_duration_ms: Some(1000),
            },
        },
        ProcessingCommand::Text {
            request: linewise_app::text_import::ProcessTextRequest {
                idempotency_key: "019a0000-0000-7000-8000-000000000862".into(),
                source: b"In-memory reading without audio.".to_vec(),
                language: "en".into(),
                audio_path: None,
                audio_hash: None,
                audio_duration_ms: None,
            },
        },
        ProcessingCommand::TextFile {
            request: TextFileRequest {
                idempotency_key: "019a0000-0000-7000-8000-000000000863".into(),
                source_path: source.clone(),
                language: "en".into(),
                audio_path: None,
            },
            config: None,
        },
        ProcessingCommand::LocalTranscript {
            request: LocalTranscriptRequest {
                idempotency_key: "019a0000-0000-7000-8000-000000000864".into(),
                pcm_path: pcm.clone(),
                source_path: None,
                language: "en".into(),
                raw_response_path: raw.clone(),
                model_path: model.clone(),
            },
        },
    ];
    let db = root.join("app.sqlite");
    let text = Arc::new(TextProvider {
        identity: "text-scope",
        calls: AtomicUsize::new(0),
    });
    let mut app = assemble(defaults::sqlite(&db, text.clone()).unwrap());
    app.replace_services(text.clone(), Some(Arc::new(UnusedSpeech("speech-before"))));
    let ingress = QueueIngress::from_app(&app);
    let admitted: Vec<_> = commands
        .iter()
        .enumerate()
        .map(|(index, command)| {
            let job = ingress
                .enqueue(
                    command.clone(),
                    100 + index as i64,
                    &ProcessControl::default(),
                )
                .unwrap();
            assert_eq!(job.command.service_identity, text.identity());
            job.command
        })
        .collect();
    drop(ingress);
    drop(app);

    // Execute the already accepted FIFO after a real SQLite close/reopen with
    // another speech service. Both file envelopes and business contexts agree.
    let mut app = assemble(defaults::sqlite(&db, text.clone()).unwrap());
    app.replace_services(text.clone(), Some(Arc::new(UnusedSpeech("speech-after"))));
    let ingress = QueueIngress::from_app(&app);
    let mut worker = ProcessingWorker::open(&ingress, "text-scope-reopen".into()).unwrap();
    let mut results = Vec::new();
    for expected in &admitted {
        let done = worker.run_next(&mut app).unwrap().unwrap();
        assert_eq!(done.command, *expected);
        assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
        results.push(done.result.unwrap());
    }
    assert!(worker.run_next(&mut app).unwrap().is_none());
    assert_eq!(text.calls.load(Ordering::SeqCst), 2); // subtitle + saved transcript
    drop(worker);
    drop(ingress);
    drop(app);
    let connection = rusqlite::Connection::open(&db).unwrap();
    for (command, result) in commands.iter().zip(&results) {
        let (context, receipt): (String, Vec<u8>) = connection
            .query_row(
                "SELECT context_hash,result FROM processing_commands WHERE request_id=?1",
                [command.request_id()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(context, content_hash(text.identity().as_bytes()));
        assert_eq!(&receipt, result);
    }
    drop(connection);
    for path in [source, pcm, raw, model] {
        std::fs::remove_file(path).unwrap();
    }

    let mut app = assemble(defaults::sqlite(&db, text.clone()).unwrap());
    app.replace_services(text.clone(), Some(Arc::new(UnusedSpeech("speech-third"))));
    let ingress = QueueIngress::from_app(&app);
    for (index, command) in commands.iter().enumerate() {
        let replay = ingress
            .enqueue(command.clone(), 300, &ProcessControl::default())
            .unwrap();
        assert_eq!(replay.state, TaskLifecycle::Completed);
        assert_eq!(replay.result.as_ref(), Some(&results[index]));
    }
    // The legacy direct entrances share the same envelope, without reopening
    // the now missing originals or acquiring a current ASR provider.
    if let ProcessingCommand::TextFile { request, config } = commands[2].clone() {
        let replay =
            futures::executor::block_on(import_text(&mut app, request, config, 400)).unwrap();
        assert_eq!(serde_json::to_vec(&replay).unwrap(), results[2]);
    }
    if let ProcessingCommand::LocalTranscript { request } = commands[3].clone() {
        let replay =
            futures::executor::block_on(import_local_transcript(&mut app, request, 400)).unwrap();
        assert_eq!(serde_json::to_vec(&replay).unwrap(), results[3]);
    }
    assert_eq!(text.calls.load(Ordering::SeqCst), 2);
    let changed_text = Arc::new(TextProvider {
        identity: "different-text-scope",
        calls: AtomicUsize::new(0),
    });
    app.replace_services(changed_text, Some(Arc::new(UnusedSpeech("speech-third"))));
    let changed = QueueIngress::from_app(&app);
    for command in commands {
        assert!(changed
            .enqueue(command, 500, &ProcessControl::default())
            .is_err());
    }
    drop(changed);
    drop(ingress);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(feature = "factory-http")]
#[test]
fn actual_split_registry_identity_excludes_file_and_realtime_speech_configuration() {
    use linewise_bootstrap::{
        http_provider,
        speech_services::{split_runtime_config, SpeechRuntime},
    };
    use linewise_providers::config::MemorySecrets;
    let config = |model: &str, dictation: bool| {
        json!({
            "profiles":[{"id":"chat","endpoint":"https://api.deepseek.com/chat/completions",
                "model":"text-model","credential_ref":"text-version","timeout_ms":1000}],
            "routes":{"group_fragments":"chat","rewrite_sentence":"chat","translate":"chat","verify_equivalence":null},
            "speech":{"schema_version":1,"profiles":[
                {"id":"file","provider_id":"elevenlabs","model":model,"credential_refs":{"api_key":"speech-version"}},
                {"id":"live","provider_id":"elevenlabs","model":"scribe_v2_realtime","credential_refs":{"api_key":"speech-version"}}
            ],"routes":{"file_asr":{"kind":"cloud","profile_id":"file"},
                "dictation_asr":if dictation {json!({"kind":"cloud","profile_id":"live"})} else {json!({"kind":"disabled"})}}}
        })
    };
    let build = |value| {
        let (chat, speech) = split_runtime_config(value).unwrap();
        let secrets = Arc::new(MemorySecrets::default()); // no credential resolution/network
        let text = http_provider(chat, secrets.clone()).unwrap();
        let speech = SpeechRuntime::build(speech, secrets).unwrap();
        (text, speech)
    };
    let (text_before, speech_before) = build(config("scribe_v1", false));
    let (text_after, speech_after) = build(config("scribe_v2", true));
    assert_eq!(text_before.identity(), text_after.identity());
    assert_ne!(
        speech_before.file_provider.as_ref().unwrap().identity(),
        speech_after.file_provider.as_ref().unwrap().identity()
    );
    assert!(speech_before.realtime_config.is_none());
    assert!(speech_after.realtime_config.is_some());
}
