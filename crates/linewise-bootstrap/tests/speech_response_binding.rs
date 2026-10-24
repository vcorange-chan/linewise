#![cfg(feature = "factory-media")]
use async_trait::async_trait;
use linewise_app::{audio_import::LocalAsrRequest, executor, AppError};
use linewise_bootstrap::speech::{whisper_provider, WhisperConfig};
use linewise_core::{cachekey::content_hash, Subtitle};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
struct Received {
    decoder: Arc<dyn RawProvider>,
    source: PathBuf,
    raw: Vec<u8>,
    calls: AtomicUsize,
}
#[async_trait]
impl RawProvider for Received {
    fn identity(&self) -> &str {
        "received-local-response"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        std::fs::write(&self.source, b"changed-source-content").unwrap();
        Ok(self.raw.clone())
    }
    fn decode_response_for(&self, request: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        self.decoder.decode_response_for(request, raw)
    }
}
#[test]
fn complete_asr_original_is_saved_before_source_hash_revalidation() {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/speech-response-binding/{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let source = root.join("source.bin");
    let original = b"original-source-content";
    std::fs::write(&source, original).unwrap();
    let decoder = whisper_provider(WhisperConfig {
        offline_alignment: None,
        runtime: None,
        executable: "unused.exe".into(),
        ffmpeg: "unused-ffmpeg.exe".into(),
        ffprobe_path: None,
        model_dir: "unused-model".into(),
        model: "small".into(),
        job_root: root.join("jobs"),
    })
    .unwrap();
    let raw=br#"{"language":"en","segments":[{"start":0.0,"end":1.0,"text":"Hello","words":[{"start":0.0,"end":1.0,"word":"Hello","probability":0.9}]}]}"#.to_vec();
    let provider = Received {
        decoder,
        source: source.clone(),
        raw: raw.clone(),
        calls: AtomicUsize::new(0),
    };
    let request = serde_json::to_vec(&LocalAsrRequest {
        operation: "transcribe_audio".into(),
        audio_path: source.to_string_lossy().into_owned(),
        source_hash: content_hash(original),
        language: "en".into(),
    })
    .unwrap();
    let stores = SqliteStores::memory().unwrap();
    let result: Result<Subtitle, _> = futures::executor::block_on(executor::execute(
        &*stores.checkpoints,
        &provider,
        "binding-task",
        &request,
    ));
    assert!(matches!(result, Err(AppError::ResponseFormat(_))));
    assert_eq!(
        stores.checkpoints.raw_response("binding-task").unwrap(),
        Some(raw)
    );
    std::fs::write(&source, original).unwrap();
    let parsed: Subtitle = futures::executor::block_on(executor::execute(
        &*stores.checkpoints,
        &provider,
        "binding-task",
        &request,
    ))
    .unwrap();
    assert_eq!(parsed.cues[0].text, "Hello");
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
}
