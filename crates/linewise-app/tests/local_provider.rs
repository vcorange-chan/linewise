//! Stable local dispatch identity with real App, durable SQLite and fake runtimes.
use async_trait::async_trait;
use linewise_app::{
    audio_import::{LocalAsrRequest, ProcessAudioRequest},
    executor,
    text_import::ProcessTextRequest,
    App,
};
use linewise_core::{
    cachekey::content_hash,
    file_command::{CapturedFile, FileInputManifest},
    ports::CheckpointRepo,
    Subtitle, SubtitleCue,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

const KEY: &str = "019a0000-0000-7000-8000-000000000137";
struct Grouping;
#[async_trait]
impl RawProvider for Grouping {
    fn identity(&self) -> &str {
        "local-path-group-fixture"
    }
    async fn send(&self, _: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let request: Value = serde_json::from_slice(request).unwrap();
        Ok(if let Some(text) = request.get("text") {
            serde_json::to_vec(&json!({"sentences":[text]})).unwrap()
        } else {
            br#"{"groups":[[0]]}"#.to_vec()
        })
    }
}
struct Runtime {
    journal: Arc<dyn CheckpointRepo>,
    sent: Mutex<Vec<(String, Vec<u8>)>>,
    decoded: Mutex<Vec<String>>,
    unknown: bool,
    invalid: bool,
    alignment: bool,
}
impl Runtime {
    fn new(journal: Arc<dyn CheckpointRepo>) -> Self {
        Self {
            journal,
            sent: Mutex::default(),
            decoded: Mutex::default(),
            unknown: false,
            invalid: false,
            alignment: false,
        }
    }
    fn calls(&self) -> usize {
        self.sent.lock().unwrap().len()
    }
}
#[async_trait]
impl RawProvider for Runtime {
    fn identity(&self) -> &str {
        "local-path-runtime-fixture-v1"
    }
    async fn send(&self, task: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let request: Value = serde_json::from_slice(bytes).unwrap();
        assert!(!request["audio_path"]
            .as_str()
            .unwrap()
            .starts_with("linewise-local"));
        self.sent
            .lock()
            .unwrap()
            .push((task.into(), bytes.to_vec()));
        if self.unknown {
            return Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            });
        }
        Ok(b"exact-local-runtime-envelope".to_vec())
    }
    fn decode_response_for(&self, bytes: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        let request: Value = serde_json::from_slice(bytes).unwrap();
        self.decoded
            .lock()
            .unwrap()
            .push(request["audio_path"].as_str().unwrap().into());
        let task = self.sent.lock().unwrap()[0].0.clone();
        assert_eq!(
            self.journal.raw_response(&task).unwrap().as_deref(),
            Some(raw)
        );
        assert_eq!(raw, b"exact-local-runtime-envelope");
        if self.invalid {
            return Err("fixture schema failure; raw must remain".into());
        }
        if self.alignment {
            return Ok(br#"{"status":"unsupported","subtitle":null,"reason":"fixture"}"#.to_vec());
        }
        serde_json::to_vec(&Subtitle {
            lang: "en".into(),
            cues: vec![SubtitleCue {
                id: 0,
                start_ms: 0,
                end_ms: 1000,
                end_estimated: false,
                text: "Hello.".into(),
                words: vec![],
            }],
        })
        .map_err(|e| e.to_string())
    }
}
fn request(path: &str) -> ProcessAudioRequest {
    ProcessAudioRequest {
        idempotency_key: KEY.into(),
        audio_path: path.into(),
        source_hash: content_hash(b"same-pcm"),
        origin_hash: None,
        language: "en".into(),
        media_duration_ms: 1000,
    }
}
fn execution_request(path: &str) -> Vec<u8> {
    serde_json::to_vec(&LocalAsrRequest {
        operation: "transcribe_audio".into(),
        audio_path: path.into(),
        source_hash: content_hash(b"same-pcm"),
        language: "en".into(),
    })
    .unwrap()
}
fn task(provider: &dyn RawProvider, bytes: &[u8]) -> String {
    content_hash(format!("{}:{}", provider.identity(), content_hash(bytes)).as_bytes())
}

struct ChunkRuntime {
    inner: Runtime,
    fresh: std::sync::atomic::AtomicUsize,
    continued: std::sync::atomic::AtomicUsize,
}
#[async_trait]
impl RawProvider for ChunkRuntime {
    fn identity(&self) -> &str {
        self.inner.identity()
    }
    fn capability(&self) -> linewise_providers::transport::DispatchCapability {
        linewise_providers::transport::DispatchCapability::LocalReadOnly
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("chunk runtime cannot fall back to whole-task send")
    }
    async fn preflight_fresh_local(&self, bytes: &[u8]) -> Result<(), ProviderError> {
        let request: LocalAsrRequest = serde_json::from_slice(bytes).unwrap();
        assert!(!request.audio_path.starts_with("linewise-local-v1:"));
        assert_eq!(request.audio_path, "original-physical.wav");
        Ok(())
    }
    async fn send_fresh_local(
        &self,
        task: &str,
        bytes: &[u8],
        proof: &linewise_core::asr_chunks::FreshLocalDispatchProof,
    ) -> Result<Vec<u8>, ProviderError> {
        let checkpoint = self.inner.journal.latest(task).unwrap().unwrap();
        assert_eq!(proof.task_id(), task);
        assert_eq!(proof.request_hash(), checkpoint.request_hash);
        // The proof binds logical bytes; only private IO receives today's path.
        assert_ne!(proof.request_hash(), content_hash(bytes));
        self.fresh.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.send(task, bytes).await?;
        Err(ProviderError::Ambiguous {
            task_ref: task.into(),
        })
    }
    async fn continue_local_chunks(
        &self,
        task: &str,
        bytes: &[u8],
    ) -> Option<Result<Vec<u8>, ProviderError>> {
        assert_eq!(self.inner.sent.lock().unwrap()[0].0, task);
        self.continued
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(self.inner.send(task, bytes).await)
    }
    fn decode_response_for(&self, bytes: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        self.inner.decode_response_for(bytes, raw)
    }
}

#[test]
fn app_cancellation_and_path_wrappers_preserve_local_chunk_entries_and_logical_proof() {
    futures::executor::block_on(async {
        let stores = SqliteStores::memory().unwrap();
        let runtime = Arc::new(ChunkRuntime {
            inner: Runtime::new(stores.checkpoints.clone()),
            fresh: std::sync::atomic::AtomicUsize::new(0),
            continued: std::sync::atomic::AtomicUsize::new(0),
        });
        let mut app = App::new(stores, Arc::new(Grouping));
        assert!(app
            .process_audio(request("original-physical.wav"), runtime.clone(), 100)
            .await
            .is_err());
        app.process_audio(request("recaptured-physical.wav"), runtime.clone(), 101)
            .await
            .unwrap();
        assert_eq!(runtime.fresh.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(
            runtime.continued.load(std::sync::atomic::Ordering::SeqCst),
            1
        );
        let received = runtime.inner.sent.lock().unwrap();
        assert_eq!(received[0].0, received[1].0);
        assert_eq!(
            serde_json::from_slice::<Value>(&received[0].1).unwrap()["audio_path"],
            "original-physical.wav"
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&received[1].1).unwrap()["audio_path"],
            "recaptured-physical.wav"
        );
    });
}

#[test]
fn unknown_logical_task_survives_new_execution_path_uuid_and_ttl_without_dispatch() {
    futures::executor::block_on(async {
        let stores = SqliteStores::memory().unwrap();
        let runtime = Arc::new(Runtime {
            unknown: true,
            ..Runtime::new(stores.checkpoints.clone())
        });
        let mut app = App::new(stores, Arc::new(Grouping));
        assert!(app
            .process_audio(request("snapshot-a.wav"), runtime.clone(), 100)
            .await
            .is_err());
        assert!(app
            .process_audio(request("snapshot-b.wav"), runtime.clone(), 101)
            .await
            .is_err());
        let mut other = request("snapshot-c.wav");
        other.idempotency_key = "019a0000-0000-7000-8000-000000000138".into();
        assert!(app
            .process_audio(other, runtime.clone(), 200_000_000)
            .await
            .is_err());
        assert_eq!(runtime.calls(), 1);
    });
}

#[test]
fn saved_logical_raw_is_reparsed_with_current_physical_path_without_resend() {
    futures::executor::block_on(async {
        let stores = SqliteStores::memory().unwrap();
        let journal = stores.checkpoints.clone();
        let runtime = Arc::new(Runtime {
            invalid: true,
            ..Runtime::new(journal.clone())
        });
        let mut app = App::new(stores, Arc::new(Grouping));
        for path in ["snapshot-a.wav", "snapshot-b.wav"] {
            assert!(app
                .process_audio(request(path), runtime.clone(), 100)
                .await
                .is_err());
        }
        assert_eq!(runtime.calls(), 1);
        assert_eq!(
            *runtime.decoded.lock().unwrap(),
            vec!["snapshot-a.wav", "snapshot-b.wav"]
        );
        let sent = runtime.sent.lock().unwrap();
        assert_ne!(
            journal.latest(&sent[0].0).unwrap().unwrap().request_hash,
            content_hash(&sent[0].1)
        );
        assert!(journal.raw_response(&sent[0].0).unwrap().is_some());
    });
}

#[test]
fn an_existing_actual_path_unknown_is_authoritative_and_cannot_become_a_new_task() {
    futures::executor::block_on(async {
        let stores = SqliteStores::memory().unwrap();
        let runtime = Arc::new(Runtime {
            unknown: true,
            ..Runtime::new(stores.checkpoints.clone())
        });
        let bytes = execution_request("old-original.wav");
        let old = task(&*runtime, &bytes);
        assert!(
            executor::execute::<Subtitle>(&*stores.checkpoints, &*runtime, &old, &bytes)
                .await
                .is_err()
        );
        let mut app = App::new(stores, Arc::new(Grouping));
        assert!(app
            .process_audio(request("old-original.wav"), runtime.clone(), 100)
            .await
            .is_err());
        assert_eq!(runtime.calls(), 1);
    });
}

#[test]
fn an_existing_actual_path_raw_is_reused_without_changing_old_bytes_or_dispatch_identity() {
    futures::executor::block_on(async {
        let stores = SqliteStores::memory().unwrap();
        let journal = stores.checkpoints.clone();
        let runtime = Arc::new(Runtime::new(journal.clone()));
        let bytes = execution_request("old-original.wav");
        let old = task(&*runtime, &bytes);
        executor::execute::<Subtitle>(&*journal, &*runtime, &old, &bytes)
            .await
            .unwrap();
        let mut app = App::new(stores, Arc::new(Grouping));
        app.process_audio(request("old-original.wav"), runtime.clone(), 100)
            .await
            .unwrap();
        assert_eq!(runtime.calls(), 1);
        assert_eq!(
            journal.latest(&old).unwrap().unwrap().request_hash,
            content_hash(&bytes)
        );
        assert_eq!(runtime.sent.lock().unwrap()[0].1, bytes);
    });
}

#[test]
fn legacy_unknown_cannot_use_a_newly_captured_path_even_when_business_fingerprint_matches() {
    futures::executor::block_on(async {
        let stores = SqliteStores::memory().unwrap();
        let runtime = Arc::new(Runtime {
            unknown: true,
            ..Runtime::new(stores.checkpoints.clone())
        });
        // Exact pre-intake business DTO order; no runtime path is in this fingerprint.
        let fingerprint=content_hash(format!("{{\"processing_version\":1,\"source_hash\":\"{}\",\"language\":\"en\",\"duration_ms\":1000,\"asr_identity\":\"{}\"}}",content_hash(b"same-pcm"),runtime.identity()).as_bytes());
        stores.idempotency.begin(KEY, &fingerprint, 100).unwrap();
        let bytes = execution_request("old-original.wav");
        assert!(executor::execute::<Subtitle>(
            &*stores.checkpoints,
            &*runtime,
            &task(&*runtime, &bytes),
            &bytes
        )
        .await
        .is_err());
        let mut app = App::new(stores, Arc::new(Grouping));
        let reader = app.file_command_reader();
        let envelope = content_hash(b"new-file-envelope");
        reader.accept(KEY, &envelope, 101).unwrap();
        let mut manifest = FileInputManifest {
            sealed: true,
            ..Default::default()
        };
        manifest.inputs.insert(
            "source".into(),
            Some(CapturedFile {
                path: "new-snapshot.wav".into(),
                sha256: content_hash(b"same-pcm"),
                size: 8,
            }),
        );
        reader.save_inputs(KEY, &envelope, None, &manifest).unwrap();
        let _binding = app.enter_file_command(KEY, &envelope).unwrap();
        assert!(app
            .process_audio(request("new-snapshot.wav"), runtime.clone(), 101)
            .await
            .is_err());
        assert_eq!(runtime.calls(), 1);
    });
}

#[test]
fn ctc_runtime_and_decoder_receive_physical_request_but_checkpoint_uses_logical_identity() {
    futures::executor::block_on(async {
        let stores = SqliteStores::memory().unwrap();
        let journal = stores.checkpoints.clone();
        let runtime = Arc::new(Runtime {
            alignment: true,
            ..Runtime::new(journal.clone())
        });
        let mut app = App::new(stores, Arc::new(Grouping));
        app.process_text(
            ProcessTextRequest {
                idempotency_key: KEY.into(),
                source: b"Hello.".to_vec(),
                language: "en".into(),
                audio_path: Some("physical-ctc.wav".into()),
                audio_hash: Some(content_hash(b"same-pcm")),
                audio_duration_ms: Some(1000),
            },
            Some(runtime.clone()),
            100,
        )
        .await
        .unwrap();
        assert_eq!(*runtime.decoded.lock().unwrap(), vec!["physical-ctc.wav"]);
        let sent = runtime.sent.lock().unwrap();
        let input: Value = serde_json::from_slice(&sent[0].1).unwrap();
        assert_eq!(input["audio_path"], "physical-ctc.wav");
        assert_ne!(
            journal.latest(&sent[0].0).unwrap().unwrap().request_hash,
            content_hash(&sent[0].1)
        );
    });
}
