#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
//! No audio-chunk capability: record one original, then share text batching.
use async_trait::async_trait;
use linewise_app::App;
use linewise_bootstrap::{
    assemble, defaults,
    processing_queue::ProcessingCommand,
    processing_runtime::ProcessingRuntime,
    speech::{AudioFileRequest, WhisperConfig},
};
use linewise_core::{
    offline_sentences::SentenceUnitPolicy, Subtitle, SubtitleCue, TaskLifecycle, WordSpan,
};
use linewise_media::process::ProcessControl;
use linewise_providers::{transport::RawProvider, ProviderError};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};
const TEXT: &str = "This is a deliberately long complete sentence that keeps describing the same careful idea with several connected clauses and additional useful details so that students can listen to the complete thought without an arbitrary length rule cutting the statement into unrelated fragments.";
struct Speech(AtomicUsize);
#[async_trait]
impl RawProvider for Speech {
    fn identity(&self) -> &str {
        "sentence-first-whole-file-only-asr"
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let request: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(request["operation"], "transcribe_audio");
        assert!(
            request.get("sentence_policy").is_none(),
            "ASR wire must stay unchanged"
        );
        self.0.fetch_add(1, Ordering::SeqCst);
        let words = TEXT.split_whitespace().collect::<Vec<_>>();
        let n = words.len();
        let cues = (0..4)
            .map(|i| {
                let a = i * n / 4;
                let b = (i + 1) * n / 4;
                SubtitleCue {
                    id: i as u64,
                    start_ms: 100 + a as u64 * 13000 / n as u64,
                    end_ms: 100 + b as u64 * 13000 / n as u64,
                    end_estimated: false,
                    text: words[a..b].join(" "),
                    words: (a..b)
                        .map(|j| WordSpan {
                            text: words[j].into(),
                            start_ms: 100 + j as u64 * 13000 / n as u64,
                            end_ms: 100 + (j + 1) as u64 * 13000 / n as u64,
                            confidence: None,
                        })
                        .collect(),
                }
            })
            .collect();
        Ok(serde_json::to_vec(&Subtitle {
            lang: "en".into(),
            cues,
        })
        .unwrap())
    }
}
struct Text(AtomicUsize);
#[async_trait]
impl RawProvider for Text {
    fn identity(&self) -> &str {
        "sentence-first-text-fixture"
    }
    async fn send(&self, _: &str, bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
        let request: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(request["operation"], "group_fragments");
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(br#"{"groups":[[0,1,2,3]]}"#.to_vec())
    }
}
fn app(db: &Path, text: Arc<Text>, speech: Arc<Speech>) -> App {
    let mut app = assemble(defaults::sqlite(db, text.clone()).unwrap());
    app.replace_services(text, Some(speech));
    app
}
#[test]
fn whole_file_only_adapter_uses_frozen_sentence_first_recorded_chain_and_cold_replay() {
    let root = std::env::temp_dir().join(format!(
        "sentence-first-whole-file-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let pcm = root.join("whole.wav");
    let size = 14000u32 * 32;
    let mut header = b"RIFF".to_vec();
    header.extend_from_slice(&(size + 36).to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&16u32.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&16000u32.to_le_bytes());
    header.extend_from_slice(&32000u32.to_le_bytes());
    header.extend_from_slice(&2u16.to_le_bytes());
    header.extend_from_slice(&16u16.to_le_bytes());
    header.extend_from_slice(b"data");
    header.extend_from_slice(&size.to_le_bytes());
    header.resize(size as usize + 44, 0);
    std::fs::write(&pcm, header).unwrap();
    let speech = Arc::new(Speech(AtomicUsize::new(0)));
    let text = Arc::new(Text(AtomicUsize::new(0)));
    let db = root.join("state.sqlite");
    let mut runtime = ProcessingRuntime::start(
        app(&db, text.clone(), speech.clone()),
        "whole-file-sentence-fixture".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    let command = ProcessingCommand::AudioPcm {
        request: AudioFileRequest {
            sentence_policy: Some(SentenceUnitPolicy::SentenceFirstV1),
            preparation: None,
            idempotency_key: "019a0000-0000-7000-8000-000000009861".into(),
            pcm_path: pcm,
            language: "en".into(),
        },
        config: WhisperConfig {
            runtime: None,
            offline_alignment: None,
            executable: "".into(),
            ffmpeg: "".into(),
            ffprobe_path: None,
            model_dir: "".into(),
            model: "".into(),
            job_root: root.join("speech"),
        },
    };
    let admitted = handle
        .enqueue(command.clone(), 1, &ProcessControl::default())
        .unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&admitted.command.payload).unwrap();
    assert!(payload.get("course_batch_policy").is_none());
    assert_eq!(
        payload["recorded_text_batch_recipe"],
        linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE
    );
    let (tx, rx) = mpsc::channel();
    let waiting = handle.clone();
    let key = command.request_id().to_owned();
    std::thread::spawn(move || {
        let _ = tx.send(futures::executor::block_on(waiting.wait(&key)));
    });
    let job = rx.recv_timeout(Duration::from_secs(30)).unwrap().unwrap();
    assert_eq!(job.state, TaskLifecycle::Completed, "{:?}", job.failure);
    let result: serde_json::Value = serde_json::from_slice(job.result.as_ref().unwrap()).unwrap();
    assert_eq!(result["sentence_count"], 1);
    assert_eq!(speech.0.load(Ordering::SeqCst), 1);
    assert_eq!(text.0.load(Ordering::SeqCst), 1);
    runtime.shutdown().unwrap();
    drop(handle);
    drop(runtime);
    let stores = linewise_storage::SqliteStores::open(&db).unwrap();
    let id = result["material_id"].as_str().unwrap();
    let saved = stores.materials.get(id).unwrap().unwrap();
    assert_eq!(saved.sentences.len(), 1);
    assert_eq!(saved.sentences[0].raw_text, TEXT);
    let cursor = stores.materials.course_batch_cursor(id).unwrap().unwrap();
    assert_eq!(cursor.next_index, cursor.total_batches);
    let connection = rusqlite::Connection::open(&db).unwrap();
    let plan: String = connection
        .query_row(
            "SELECT plan_json FROM course_batch_production WHERE material_id=?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&plan).unwrap()["sentence_policy"],
        "sentence_first_v1"
    );
    drop(connection);
    drop(stores);
    let mut reopened = ProcessingRuntime::start(
        app(&db, text.clone(), speech.clone()),
        "whole-file-sentence-reopened".into(),
    )
    .unwrap();
    let handle = reopened.handle();
    let replay = handle
        .enqueue(command, 2, &ProcessControl::default())
        .unwrap();
    assert_eq!(replay.state, TaskLifecycle::Completed);
    assert_eq!(speech.0.load(Ordering::SeqCst), 1);
    assert_eq!(text.0.load(Ordering::SeqCst), 1);
    reopened.shutdown().unwrap();
}
