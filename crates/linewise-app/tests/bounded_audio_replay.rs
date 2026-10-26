use async_trait::async_trait;
use linewise_app::{audio_import::LocalAsrRequest, App};
use linewise_core::{cachekey::content_hash, ports::CheckpointRepo};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

struct SourceBounded {
    sends: AtomicUsize,
    duration_calls: Mutex<Vec<u64>>,
    journal: Arc<dyn CheckpointRepo>,
    task: Mutex<String>,
    ambiguous: bool,
}
#[async_trait]
impl RawProvider for SourceBounded {
    fn identity(&self) -> &str {
        "bounded-audio-evidence-test"
    }
    async fn send(&self, task: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.sends.fetch_add(1, Ordering::SeqCst);
        *self.task.lock().unwrap() = task.into();
        if self.ambiguous {
            return Err(ProviderError::Ambiguous {
                task_ref: task.into(),
            });
        }
        Ok(b"saved-response-with-an-edge-zero-word".to_vec())
    }
    fn decode_response_for(&self, _: &[u8], _: &[u8]) -> Result<Vec<u8>, String> {
        Err("asr.invalid_timing".into())
    }
    fn decode_response_for_recorded_duration(
        &self,
        _: &[u8],
        raw: &[u8],
        duration_ms: u64,
    ) -> Result<Vec<u8>, String> {
        assert_eq!(
            self.journal
                .raw_response(&self.task.lock().unwrap())
                .unwrap()
                .as_deref(),
            Some(raw)
        );
        self.duration_calls.lock().unwrap().push(duration_ms);
        serde_json::to_vec(&serde_json::json!({
            "lang":"en", "cues":[{"id":0,"start_ms":0,"end_ms":duration_ms,
                "end_estimated":true,"text":"hello tail", "words":[
                    {"start_ms":100,"end_ms":500,"text":"hello","confidence":null}]}],
            "timing_degradations":[{"cue_id":0,"code":"asr.zero_width_segment_retained"}]
        }))
        .map_err(|e| e.to_string())
    }
}
fn setup(ambiguous: bool) -> (App, Arc<SourceBounded>, LocalAsrRequest) {
    let stores = SqliteStores::memory().unwrap();
    let provider = Arc::new(SourceBounded {
        sends: AtomicUsize::new(0),
        duration_calls: Mutex::new(vec![]),
        journal: stores.checkpoints.clone(),
        task: Mutex::new(String::new()),
        ambiguous,
    });
    let app = App::new(stores, provider.clone());
    let request = LocalAsrRequest {
        operation: "transcribe_audio".into(),
        audio_path: "actual-clip.wav".into(),
        source_hash: content_hash(b"clip"),
        language: "en".into(),
    };
    (app, provider, request)
}
#[test]
fn saved_rejected_response_gets_a_bounded_projection_without_new_dispatch() {
    let (app, p, request) = setup(false);
    let old = app.audio_batch_transcriber(p.clone(), None);
    assert!(futures::executor::block_on(old.transcribe(request.clone(), 1000)).is_err());
    let task = p.task.lock().unwrap().clone();
    let before = p.journal.latest(&task).unwrap().unwrap();
    let raw_before = p.journal.raw_response(&task).unwrap().unwrap();
    // Nested progress/cancellation guards must not swallow the context method.
    let bounded = old
        .clone()
        .with_recorded_duration_projection()
        .with_progress(None);
    let result = futures::executor::block_on(bounded.replay_saved(request.clone(), 1000)).unwrap();
    assert_eq!(result.evidence.task_id, task);
    assert_eq!(result.evidence.request_hash, before.request_hash);
    assert_eq!(result.evidence.response_hash, before.response_hash.unwrap());
    assert_eq!(result.subtitle.cues[0].text, "hello tail");
    assert_eq!(result.subtitle.cues[0].words.len(), 1);
    assert_eq!(result.degraded_ranges, vec![0..1000]);
    assert_eq!(p.journal.raw_response(&task).unwrap().unwrap(), raw_before);
    assert_eq!(p.sends.load(Ordering::SeqCst), 1);
    assert_eq!(*p.duration_calls.lock().unwrap(), vec![1000]);
    // A historical/default handle has not silently adopted this projection.
    assert!(futures::executor::block_on(old.replay_saved(request, 1000)).is_err());
    assert_eq!(p.sends.load(Ordering::SeqCst), 1);
}
#[test]
fn unknown_original_is_never_redispatched_by_bounded_projection() {
    let (app, p, request) = setup(true);
    let bounded = app
        .audio_batch_transcriber(p.clone(), None)
        .with_recorded_duration_projection();
    assert!(futures::executor::block_on(bounded.transcribe(request.clone(), 1000)).is_err());
    assert!(futures::executor::block_on(bounded.transcribe(request.clone(), 1000)).is_err());
    assert!(futures::executor::block_on(bounded.replay_saved(request, 1000)).is_err());
    assert_eq!(p.sends.load(Ordering::SeqCst), 1);
    assert!(p.duration_calls.lock().unwrap().is_empty());
}
#[test]
fn zero_duration_and_cancellation_do_not_dispatch() {
    let (app, p, request) = setup(false);
    let bounded = app
        .audio_batch_transcriber(p.clone(), None)
        .with_recorded_duration_projection();
    assert!(futures::executor::block_on(bounded.transcribe(request.clone(), 0)).is_err());
    app.cancellation_token().cancel();
    assert!(futures::executor::block_on(bounded.transcribe(request, 1000)).is_err());
    assert_eq!(p.sends.load(Ordering::SeqCst), 0);
}
