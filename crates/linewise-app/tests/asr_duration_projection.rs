//! Shared normalized ASR projection only: no real provider/model/SDK execution.
use async_trait::async_trait;
use linewise_app::{
    audio_import::{LocalAsrRequest, ProcessAudioRequest},
    App,
};
use linewise_core::{
    cachekey::content_hash, ports::CheckpointRepo, Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

struct SavedAsr {
    identity: &'static str,
    original: Vec<u8>,
    calls: AtomicUsize,
    task: Mutex<String>,
    journal: Arc<dyn CheckpointRepo>,
}
#[async_trait]
impl RawProvider for SavedAsr {
    fn identity(&self) -> &str {
        self.identity
    }
    async fn send(&self, task: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.task.lock().unwrap() = task.into();
        Ok(self.original.clone())
    }
    fn decode_response(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        assert_eq!(
            self.journal
                .raw_response(&self.task.lock().unwrap())
                .unwrap()
                .as_deref(),
            Some(raw)
        );
        Ok(raw.to_vec())
    }
}
struct Grouping;
#[async_trait]
impl RawProvider for Grouping {
    fn identity(&self) -> &str {
        "duration-grouping-fixture"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        Ok(br#"{"groups":[[0],[1]]}"#.to_vec())
    }
}
fn subtitle() -> Subtitle {
    Subtitle {
        lang: "en".into(),
        cues: vec![
            SubtitleCue {
                id: 0,
                start_ms: 0,
                end_ms: 1000,
                end_estimated: false,
                text: "Earlier.".into(),
                words: vec![WordSpan {
                    start_ms: 0,
                    end_ms: 1000,
                    text: "Earlier.".into(),
                    confidence: None,
                }],
            },
            SubtitleCue {
                id: 1,
                start_ms: 591450,
                end_ms: 600050,
                end_estimated: false,
                text: "The original ending.".into(),
                words: vec![WordSpan {
                    start_ms: 599930,
                    end_ms: 600050,
                    text: "ending.".into(),
                    confidence: None,
                }],
            },
        ],
    }
}
fn request() -> LocalAsrRequest {
    LocalAsrRequest {
        operation: "transcribe_audio".into(),
        audio_path: "fixture/source.wav".into(),
        source_hash: content_hash(b"unchanged source frames"),
        language: "en".into(),
    }
}
fn provider(
    stores: &linewise_core::ports::StoreBundle,
    identity: &'static str,
    value: serde_json::Value,
) -> Arc<SavedAsr> {
    Arc::new(SavedAsr {
        identity,
        original: serde_json::to_vec(&value).unwrap(),
        calls: AtomicUsize::new(0),
        task: Mutex::new(String::new()),
        journal: stores.checkpoints.clone(),
    })
}

#[test]
fn crossing_tail_is_bounded_once_for_multiple_normalized_providers_and_saved_replay() {
    for identity in [
        "doubao-file-fixture",
        "compatible-cloud-fixture",
        "native-whisper-fixture",
        "native-whisper-coarse-window-fixture",
    ] {
        let stores = SqliteStores::memory().unwrap();
        let journal = stores.checkpoints.clone();
        let original = subtitle();
        let mut wire = serde_json::to_value(&original).unwrap();
        if identity.starts_with("native-whisper") {
            let code = if identity == "native-whisper-fixture" {
                "asr.zero_width_segment_retained"
            } else {
                "asr.segment_timing_coarse_window"
            };
            wire["timing_degradations"] = serde_json::json!([{"cue_id":1,"code":code}]);
        }
        let asr = provider(&stores, identity, wire);
        let app = App::new(stores, Arc::new(Grouping));
        let transcriber = app.audio_batch_transcriber(asr.clone(), None);
        let first = futures::executor::block_on(transcriber.transcribe(request(), 600000)).unwrap();
        let replay =
            futures::executor::block_on(transcriber.replay_saved(request(), 600000)).unwrap();
        assert_eq!(first.subtitle, replay.subtitle);
        assert_eq!(first.evidence, replay.evidence);
        assert_eq!(first.degraded_ranges, vec![591450..600000]);
        assert_eq!(first.subtitle.cues[0], original.cues[0]);
        assert_eq!(first.subtitle.cues[1].id, original.cues[1].id);
        assert_eq!(first.subtitle.cues[1].text, original.cues[1].text);
        assert_eq!(first.subtitle.cues[1].start_ms, 591450);
        assert_eq!(first.subtitle.cues[1].end_ms, 600000);
        assert!(first.subtitle.cues[1].end_estimated);
        assert!(first.subtitle.cues[1].words.is_empty());
        assert!(linewise_core::validate_subtitle(&first.subtitle).is_ok());
        assert_eq!(
            journal.raw_response(&first.evidence.task_id).unwrap(),
            Some(asr.original.clone())
        );
        assert_eq!(first.evidence.response_hash, content_hash(&asr.original));
        assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn whole_file_uses_the_same_coarse_tail_projection_and_reuses_original() {
    let stores = SqliteStores::memory().unwrap();
    let journal = stores.checkpoints.clone();
    let original = subtitle();
    let asr = provider(
        &stores,
        "whole-file-fixture",
        serde_json::to_value(&original).unwrap(),
    );
    let mut app = App::new(stores, Arc::new(Grouping));
    let input = ProcessAudioRequest {
        idempotency_key: "019a0000-0000-7000-8000-000000000071".into(),
        audio_path: request().audio_path,
        source_hash: request().source_hash,
        origin_hash: Some(content_hash(b"unchanged original media")),
        language: "en".into(),
        media_duration_ms: 600000,
    };
    let result =
        futures::executor::block_on(app.process_audio(input.clone(), asr.clone(), 100)).unwrap();
    let material = app.material(&result.material_id).unwrap().unwrap();
    assert_eq!(material.raw.cues[0], original.cues[0]);
    assert_eq!(material.raw.cues[1].text, original.cues[1].text);
    assert_eq!(material.raw.cues[1].end_ms, 600000);
    assert!(material.raw.cues[1].end_estimated);
    assert!(material.raw.cues[1].words.is_empty());
    assert!(material.sentences.last().unwrap().words.is_empty());
    assert_eq!(
        journal.raw_response(&asr.task.lock().unwrap()).unwrap(),
        Some(asr.original.clone())
    );
    assert_eq!(
        futures::executor::block_on(app.process_audio(input, asr.clone(), 101)).unwrap(),
        result
    );
    assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn outside_empty_overlapping_or_wrong_language_still_reject_without_losing_raw_or_resending() {
    for invalid in 0..4 {
        let stores = SqliteStores::memory().unwrap();
        let journal = stores.checkpoints.clone();
        let mut value = subtitle();
        match invalid {
            0 => {
                value.cues[1].start_ms = 600000;
                value.cues[1].words.clear();
            }
            1 => {
                value.cues[1].end_ms = value.cues[1].start_ms;
                value.cues[1].words.clear();
            }
            2 => {
                value.cues[1].start_ms = 500;
                value.cues[1].words.clear();
            }
            _ => value.lang = "zh".into(),
        }
        let asr = provider(
            &stores,
            "invalid-timeline-fixture",
            serde_json::to_value(value).unwrap(),
        );
        let app = App::new(stores, Arc::new(Grouping));
        let transcriber = app.audio_batch_transcriber(asr.clone(), None);
        let error = futures::executor::block_on(transcriber.transcribe(request(), 600000))
            .err()
            .expect("invalid timeline must be rejected");
        if invalid == 0 {
            assert!(error
                .to_string()
                .contains("cue_id=1 start_ms=600000 end_ms=600050 duration_ms=600000"));
        }
        assert!(futures::executor::block_on(transcriber.replay_saved(request(), 600000)).is_err());
        assert_eq!(
            journal.raw_response(&asr.task.lock().unwrap()).unwrap(),
            Some(asr.original.clone())
        );
        assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn empty_slice_keeps_saved_original_and_replays_while_whole_file_reports_no_transcript() {
    for identity in [
        "empty-eleven-fixture",
        "empty-openai-fixture",
        "empty-doubao-fixture",
    ] {
        let stores = SqliteStores::memory().unwrap();
        let journal = stores.checkpoints.clone();
        let asr = provider(
            &stores,
            identity,
            serde_json::json!({"lang":"en","cues":[]}),
        );
        let mut app = App::new(stores, Arc::new(Grouping));
        let transcriber = app.audio_batch_transcriber(asr.clone(), None);
        let batch = futures::executor::block_on(transcriber.transcribe(request(), 600000)).unwrap();
        assert!(batch.subtitle.cues.is_empty());
        let replay =
            futures::executor::block_on(transcriber.replay_saved(request(), 600000)).unwrap();
        assert_eq!(replay.evidence, batch.evidence);
        assert_eq!(
            journal.raw_response(&batch.evidence.task_id).unwrap(),
            Some(asr.original.clone())
        );
        assert_eq!(batch.evidence.response_hash, content_hash(&asr.original));
        let input = request();
        let whole = ProcessAudioRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000009976".into(),
            audio_path: input.audio_path,
            source_hash: input.source_hash,
            origin_hash: None,
            language: input.language,
            media_duration_ms: 600000,
        };
        for _ in 0..2 {
            let error =
                futures::executor::block_on(app.process_audio(whole.clone(), asr.clone(), 100))
                    .err()
                    .unwrap();
            assert!(error.to_string().contains("asr.no_transcript"));
        }
        assert_eq!(asr.calls.load(Ordering::SeqCst), 1);
    }
}
