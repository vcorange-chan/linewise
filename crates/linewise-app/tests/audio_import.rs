use async_trait::async_trait;
use linewise_app::{audio_import::ProcessAudioRequest, contract::Event, App};
use linewise_core::{
    cachekey::content_hash, ports::CheckpointRepo, Stage, Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
struct Grouping(AtomicUsize);
#[async_trait]
impl RawProvider for Grouping {
    fn identity(&self) -> &str {
        "groups"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(br#"{"groups":[[0]]}"#.to_vec())
    }
}
struct Asr {
    calls: AtomicUsize,
    journal: Arc<dyn CheckpointRepo>,
    task: Mutex<String>,
    invalid: bool,
}
#[async_trait]
impl RawProvider for Asr {
    fn identity(&self) -> &str {
        "asr-test"
    }
    async fn send(&self, task: &str, input: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let input: linewise_app::audio_import::LocalAsrRequest =
            serde_json::from_slice(input).unwrap();
        assert_eq!(input.source_hash, content_hash(b"audio-content"));
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.task.lock().unwrap() = task.into();
        Ok(b"original-whisper-envelope".to_vec())
    }
    fn decode_response(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        assert_eq!(
            self.journal
                .raw_response(&self.task.lock().unwrap())
                .unwrap()
                .as_deref(),
            Some(raw)
        );
        if self.invalid {
            return Err("invalid recorded words".into());
        }
        let subtitle = Subtitle {
            lang: "en".into(),
            cues: vec![SubtitleCue {
                id: 0,
                start_ms: 0,
                end_ms: 1000,
                end_estimated: false,
                text: "Hello world.".into(),
                words: vec![
                    WordSpan {
                        start_ms: 0,
                        end_ms: 400,
                        text: "Hello".into(),
                        confidence: Some(0.9),
                    },
                    WordSpan {
                        start_ms: 400,
                        end_ms: 1000,
                        text: " world.".into(),
                        confidence: Some(0.95),
                    },
                ],
            }],
        };
        serde_json::to_vec(&subtitle).map_err(|e| e.to_string())
    }
}

#[test]
fn video_identity_and_pcm_evidence_are_separate_and_both_enter_fingerprint() {
    let stores = SqliteStores::memory().unwrap();
    let journal = stores.checkpoints.clone();
    let grouping = Arc::new(Grouping(AtomicUsize::new(0)));
    let asr = Arc::new(Asr {
        calls: AtomicUsize::new(0),
        journal,
        task: Mutex::new(String::new()),
        invalid: false,
    });
    let mut app = App::new(stores, grouping);
    let mut input = request();
    let origin = content_hash(b"original-video-content");
    input.origin_hash = Some(origin.clone());
    let result =
        futures::executor::block_on(app.process_audio(input.clone(), asr.clone(), 100)).unwrap();
    assert_eq!(result.material_id, origin);
    assert_eq!(app.material(&origin).unwrap().unwrap().source_hash, origin);
    input.source_hash = content_hash(b"modified-decoded-pcm");
    assert!(futures::executor::block_on(app.process_audio(input, asr.clone(), 101)).is_err());
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
}
fn request() -> ProcessAudioRequest {
    ProcessAudioRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000031".into(),
        audio_path: "private.wav".into(),
        source_hash: content_hash(b"audio-content"),
        origin_hash: None,
        language: "en".into(),
        media_duration_ms: 1000,
    }
}
#[test]
fn audio_records_before_decode_then_reuses_common_grouping_and_content_dedup() {
    let stores = SqliteStores::memory().unwrap();
    let journal = stores.checkpoints.clone();
    let grouping = Arc::new(Grouping(AtomicUsize::new(0)));
    let asr = Arc::new(Asr {
        calls: AtomicUsize::new(0),
        journal,
        task: Mutex::new(String::new()),
        invalid: false,
    });
    let mut app = App::new(stores, grouping.clone());
    let log = app.event_log();
    let result =
        futures::executor::block_on(app.process_audio(request(), asr.clone(), 100)).unwrap();
    let material = app.material(&result.material_id).unwrap().unwrap();
    assert_eq!(material.sentences[0].raw_text, "Hello world.");
    assert_eq!(material.raw.cues[0].words, material.sentences[0].words);
    assert!(log.since(0).iter().any(|e| e.event
        == Event::TaskStageChanged {
            stage: Stage::Asr,
            percent: 100
        }));
    let events = log.since(0);
    assert_eq!(
        futures::executor::block_on(app.process_audio(request(), asr.clone(), 101)).unwrap(),
        result
    );
    assert_eq!(log.since(0), events);
    let mut moved = request();
    moved.idempotency_key = "019a0000-0000-7000-8000-000000000032".into();
    moved.audio_path = "moved-same-content.wav".into();
    assert_eq!(
        futures::executor::block_on(app.process_audio(moved, asr.clone(), 102)).unwrap(),
        result
    );
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(grouping.0.load(Ordering::SeqCst), 1);
}
#[test]
fn malformed_saved_asr_never_triggers_grouping_or_second_inference() {
    let stores = SqliteStores::memory().unwrap();
    let journal = stores.checkpoints.clone();
    let grouping = Arc::new(Grouping(AtomicUsize::new(0)));
    let asr = Arc::new(Asr {
        calls: AtomicUsize::new(0),
        journal,
        task: Mutex::new(String::new()),
        invalid: true,
    });
    let mut app = App::new(stores, grouping.clone());
    for now in [100, 101] {
        assert!(
            futures::executor::block_on(app.process_audio(request(), asr.clone(), now)).is_err()
        );
    }
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    assert_eq!(grouping.0.load(Ordering::SeqCst), 0);
}
