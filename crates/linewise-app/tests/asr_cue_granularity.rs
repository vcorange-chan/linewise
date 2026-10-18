//! Declared ASR structures exercise the shared App/executor/SQLite chain;
//! this is not a cloud recognition-quality or provider-wire test.
use async_trait::async_trait;
use linewise_app::{audio_import::ProcessAudioRequest, App};
use linewise_core::{
    cachekey::content_hash, ports::CheckpointRepo, Subtitle, SubtitleCue, WordSpan,
};
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct GroupAll(Mutex<Vec<Vec<u8>>>);
#[async_trait]
impl RawProvider for GroupAll {
    fn identity(&self) -> &str {
        "declared-cue-grouping-v1"
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.0.lock().unwrap().push(bytes.to_vec());
        let input: Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(input["operation"], "group_fragments");
        assert_eq!(input["processing_version"], 1);
        let indices: Vec<usize> = (0..input["cues"].as_array().unwrap().len()).collect();
        Ok(serde_json::to_vec(&json!({"groups": [indices]})).unwrap())
    }
}

struct DeclaredAsr {
    subtitle: Subtitle,
    calls: Mutex<Vec<String>>,
    journal: Arc<dyn CheckpointRepo>,
}
#[async_trait]
impl RawProvider for DeclaredAsr {
    fn identity(&self) -> &str {
        "declared-asr-structure-v1"
    }
    async fn send(&self, task: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.lock().unwrap().push(task.to_owned());
        Ok(serde_json::to_vec(&self.subtitle).unwrap())
    }
    fn decode_response(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        let calls = self.calls.lock().unwrap();
        assert_eq!(
            self.journal.raw_response(calls.last().unwrap()).unwrap(),
            Some(raw.to_vec())
        );
        Ok(raw.to_vec())
    }
}

fn cue(id: u64, start: u64, end: u64, text: &str, words: Vec<WordSpan>) -> SubtitleCue {
    SubtitleCue {
        id,
        start_ms: start,
        end_ms: end,
        end_estimated: false,
        text: text.into(),
        words,
    }
}

#[test]
fn segment_and_word_cues_share_sentence_text_without_changing_source_or_word_evidence() {
    let words = vec![
        WordSpan {
            start_ms: 100,
            end_ms: 500,
            text: "Hello".into(),
            confidence: None,
        },
        WordSpan {
            start_ms: 600,
            end_ms: 1500,
            text: "world.".into(),
            confidence: None,
        },
    ];
    let segment_cues = vec![cue(0, 100, 1500, "Hello world.", words.clone())];
    // Eleven's spacing item is kept in the preceding word cue; its source
    // response index also remains sparse rather than being renumbered here.
    let word_cues = vec![
        cue(0, 100, 500, "Hello ", vec![words[0].clone()]),
        cue(2, 600, 1500, "world.", vec![words[1].clone()]),
    ];
    for cues in [segment_cues, word_cues] {
        let raw = Subtitle {
            lang: "en".into(),
            cues,
        };
        let raw_bytes = serde_json::to_vec(&raw).unwrap();
        let stores = SqliteStores::memory().unwrap();
        let journal = stores.checkpoints.clone();
        let asr = Arc::new(DeclaredAsr {
            subtitle: raw.clone(),
            calls: Mutex::default(),
            journal: journal.clone(),
        });
        let grouping = Arc::new(GroupAll::default());
        let mut app = App::new(stores, grouping.clone());
        let request = ProcessAudioRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000071".into(),
            audio_path: "declared-no-file-read.wav".into(),
            source_hash: content_hash(b"declared-identical-pcm-identity"),
            origin_hash: None,
            language: "en".into(),
            media_duration_ms: 1500,
        };
        let result =
            futures::executor::block_on(app.process_audio(request.clone(), asr.clone(), 100))
                .unwrap();
        let material = app.material(&result.material_id).unwrap().unwrap();
        assert_eq!(material.raw, raw);
        assert_eq!(material.linear.cues, material.raw.cues);
        assert_eq!(material.sentences.len(), 1);
        let sentence = &material.sentences[0];
        assert_eq!(sentence.raw_text, "Hello world.");
        assert_eq!((sentence.start_ms, sentence.end_ms), (100, 1500));
        assert_eq!(sentence.words, words);
        let requests = grouping.0.lock().unwrap().clone();
        assert_eq!(requests.len(), 1);
        let sent: Value = serde_json::from_slice(&requests[0]).unwrap();
        assert_eq!(
            sent["cues"],
            serde_json::to_value(&material.raw.cues).unwrap()
        );
        let asr_task = asr.calls.lock().unwrap()[0].clone();
        assert_eq!(
            journal.raw_response(&asr_task).unwrap(),
            Some(raw_bytes.clone())
        );

        let replay =
            futures::executor::block_on(app.process_audio(request, asr.clone(), 101)).unwrap();
        assert_eq!(replay, result);
        assert_eq!(
            app.material(&result.material_id).unwrap().unwrap(),
            material
        );
        assert_eq!(asr.calls.lock().unwrap().len(), 1);
        assert_eq!(*grouping.0.lock().unwrap(), requests);
        assert_eq!(journal.raw_response(&asr_task).unwrap(), Some(raw_bytes));
    }
}
