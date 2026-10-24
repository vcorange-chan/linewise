//! Controlled App/provider tests only; these do not run a GPU, model or HTTP.
use async_trait::async_trait;
use linewise_app::{
    audio_import::{
        configured_text_audio_processing_identity, LocalAsrRequest, ProcessAudioRequest,
    },
    contract::Event,
    preparation::PrepareCourseRequest,
    App, AppError,
};
use linewise_core::{cachekey::content_hash, Subtitle, SubtitleCue};
use linewise_providers::{
    transport::{DispatchCapability, RawProvider},
    NotSentCause, ProviderError,
};
use linewise_storage::SqliteStores;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

struct Text {
    id: &'static str,
    operations: Mutex<Vec<String>>,
}
impl Text {
    fn new(id: &'static str) -> Arc<Self> {
        Arc::new(Self {
            id,
            operations: Mutex::new(Vec::new()),
        })
    }
}
#[async_trait]
impl RawProvider for Text {
    fn identity(&self) -> &str {
        self.id
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let input: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        let operation = input["operation"].as_str().unwrap();
        self.operations.lock().unwrap().push(operation.into());
        match operation {
            "group_fragments" => Ok(br#"{"groups":[[0]]}"#.to_vec()),
            "translate" => {
                Ok(serde_json::to_vec(&serde_json::json!({"translation":"你好。"})).unwrap())
            }
            "rewrite_sentence" => Err(ProviderError::NotSent {
                cause: NotSentCause::InvalidInput {
                    detail: "operation is not configured".into(),
                },
            }),
            other => panic!("unexpected text/provider operation: {other}"),
        }
    }
}
struct Asr {
    local: bool,
    calls: AtomicUsize,
    task: Mutex<String>,
    request: Mutex<Vec<u8>>,
    wire: Vec<u8>,
}
impl Asr {
    fn new(local: bool) -> Arc<Self> {
        Arc::new(Self {
            local,
            calls: AtomicUsize::new(0),
            task: Mutex::new(String::new()),
            request: Mutex::new(Vec::new()),
            wire: serde_json::to_vec(&Subtitle {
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
            .unwrap(),
        })
    }
}
#[async_trait]
impl RawProvider for Asr {
    fn identity(&self) -> &str {
        "controlled-local-cuda-v1"
    }
    fn capability(&self) -> DispatchCapability {
        if self.local {
            DispatchCapability::LocalReadOnly
        } else {
            DispatchCapability::External
        }
    }
    async fn send(&self, task: &str, request: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.task.lock().unwrap() = task.into();
        *self.request.lock().unwrap() = request.to_vec();
        Ok(self.wire.clone())
    }
}
fn request() -> ProcessAudioRequest {
    ProcessAudioRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000064".into(),
        audio_path: "private-controlled.wav".into(),
        source_hash: content_hash(b"controlled-audio"),
        origin_hash: None,
        language: "en".into(),
        media_duration_ms: 1000,
    }
}

#[test]
fn legacy_audio_fingerprint_stays_byte_compatible() {
    let text = Text::new("configured-text-a");
    let asr = Asr::new(true);
    let mut app = App::new(SqliteStores::memory().unwrap(), text);
    let input = request();
    let result = futures::executor::block_on(app.process_audio(input.clone(), asr, 100)).unwrap();
    let golden = format!(
        r#"{{"processing_version":1,"source_hash":"{}","language":"en","duration_ms":1000,"asr_identity":"controlled-local-cuda-v1"}}"#,
        input.source_hash,
    );
    assert_eq!(
        app.material(&result.material_id)
            .unwrap()
            .unwrap()
            .processing_fingerprint,
        content_hash(golden.as_bytes())
    );
}

#[test]
fn configured_media_failure_reopens_from_raw_and_excludes_current_cloud_asr_identity() {
    let root = std::env::temp_dir().join(format!(
        "linewise-configured-audio-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("state.sqlite");
    let text = Text::new("configured-text-a");
    let cloud = Text::new("selected-cloud-asr-must-not-run");
    let asr = Asr::new(true);
    let stores = SqliteStores::open(&path).unwrap();
    let journal = stores.checkpoints.clone();
    let mut app = App::new(stores, text.clone());
    app.replace_services(text.clone(), Some(cloud.clone()));
    let error = futures::executor::block_on(
        app.process_audio_with_configured_text_services_and_completion(
            request(),
            asr.clone(),
            100,
            |app, result| {
                assert_eq!(
                    app.material(&result.material_id)?.unwrap().raw.cues[0].text,
                    "Hello."
                );
                Err(AppError::Invalid("controlled media tail failed".into()))
            },
        ),
    )
    .unwrap_err();
    assert!(error.to_string().contains("controlled media tail failed"));
    assert_eq!(
        journal
            .raw_response(&asr.task.lock().unwrap())
            .unwrap()
            .unwrap(),
        asr.wire
    );
    assert!(!app
        .events_since(0)
        .iter()
        .any(|event| matches!(event.event, Event::MaterialReady { .. })));
    let original_request = asr.request.lock().unwrap().clone();
    assert_eq!(
        original_request,
        serde_json::to_vec(&LocalAsrRequest {
            operation: "transcribe_audio".into(),
            audio_path: request().audio_path,
            source_hash: request().source_hash,
            language: "en".into(),
        })
        .unwrap()
    );
    drop(journal);
    drop(app);

    let stores = SqliteStores::open(&path).unwrap();
    let mut app = App::new(stores, text.clone());
    let changed_text = Text::new("configured-text-b");
    app.replace_services(changed_text.clone(), Some(cloud.clone()));
    assert!(
        futures::executor::block_on(app.process_audio_with_configured_text_services(
            request(),
            asr.clone(),
            101,
        ))
        .is_err()
    );
    assert!(changed_text.operations.lock().unwrap().is_empty());
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);

    let changed_cloud = Text::new("different-current-cloud-asr");
    app.replace_services(text.clone(), Some(changed_cloud.clone()));
    let repaired = AtomicUsize::new(0);
    let result = futures::executor::block_on(
        app.process_audio_with_configured_text_services_and_completion(
            request(),
            asr.clone(),
            102,
            |_, _| {
                repaired.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        ),
    )
    .unwrap();
    assert_eq!(result.sentence_count, 1);
    assert_eq!(repaired.load(Ordering::SeqCst), 1);
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        text.operations.lock().unwrap().as_slice(),
        ["group_fragments"]
    );
    assert!(cloud.operations.lock().unwrap().is_empty());
    assert!(changed_cloud.operations.lock().unwrap().is_empty());
    assert_eq!(asr.request.lock().unwrap().as_slice(), original_request);
    assert_ne!(
        configured_text_audio_processing_identity(asr.identity(), text.identity()),
        configured_text_audio_processing_identity(asr.identity(), changed_text.identity())
    );
    futures::executor::block_on(
        app.process_audio_with_configured_text_services_and_completion(
            request(),
            asr,
            103,
            |_, _| panic!("finished receipt must not rerun the media tail"),
        ),
    )
    .unwrap();
    assert_eq!(repaired.load(Ordering::SeqCst), 1);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn one_text_model_can_group_and_translate_with_unconfigured_cleanup_preserving_original() {
    let text = Text::new("one-local-text-model");
    let asr = Asr::new(true);
    let mut app = App::new(SqliteStores::memory().unwrap(), text.clone());
    let result = futures::executor::block_on(app.process_audio_with_configured_text_services(
        request(),
        asr.clone(),
        100,
    ))
    .unwrap();
    let course = futures::executor::block_on(app.prepare_course(
        PrepareCourseRequest {
            request_id: "019a0000-0000-7000-8000-000000000065".into(),
            material_id: result.material_id,
            target_language: "zh".into(),
        },
        101,
    ))
    .unwrap();
    assert_eq!(course.sentences[0].raw_text, "Hello.");
    assert_eq!(course.sentences[0].clean_text, "Hello.");
    assert_eq!(course.sentences[0].translation.as_deref(), Some("你好。"));
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        text.operations.lock().unwrap().as_slice(),
        ["group_fragments", "rewrite_sentence", "translate"]
    );
}

#[test]
fn configured_local_entry_rejects_external_asr_without_dispatch() {
    let text = Text::new("configured-text");
    let asr = Asr::new(false);
    let mut app = App::new(SqliteStores::memory().unwrap(), text.clone());
    let error = futures::executor::block_on(app.process_audio_with_configured_text_services(
        request(),
        asr.clone(),
        100,
    ))
    .unwrap_err();
    assert!(error.to_string().contains("trusted local ASR"));
    assert_eq!(asr.calls.load(Ordering::SeqCst), 0);
    assert!(text.operations.lock().unwrap().is_empty());
}
