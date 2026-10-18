#![cfg(all(
    feature = "factory-media",
    feature = "factory-http",
    feature = "factory-sqlite"
))]
use async_trait::async_trait;
use linewise_bootstrap::{
    assemble, defaults,
    processing_queue::ProcessingCommand,
    processing_runtime::ProcessingRuntime,
    speech::{AudioFileRequest, WhisperConfig},
    speech_services::SpeechRuntime,
};
use linewise_core::TaskLifecycle;
use linewise_media::process::ProcessControl;
use linewise_providers::{config::MemorySecrets, transport::RawProvider, ProviderError};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

struct Fixture {
    speech: bool,
    calls: AtomicUsize,
}
#[async_trait]
impl RawProvider for Fixture {
    fn identity(&self) -> &str {
        if self.speech {
            "cloud-output-fixture"
        } else {
            "group-fixture"
        }
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(if self.speech {
            br#"{"cues":[{"id":1,"start_ms":0,"end_ms":500,"text":"Hello.","words":[{"start_ms":0,"end_ms":500,"text":"Hello.","confidence":null}]}],"lang":"en"}"#.to_vec()
        } else {
            br#"{"groups":[[0]]}"#.to_vec()
        })
    }
}

#[test]
fn selected_speech_uses_existing_queue_without_local_model_and_replays_without_dispatch() {
    let root = std::env::temp_dir().join(format!(
        "linewise-speech-route-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let pcm = root.join("input.wav");
    let mut wave = b"RIFF".to_vec();
    wave.extend_from_slice(&32036u32.to_le_bytes());
    wave.extend_from_slice(b"WAVEfmt ");
    wave.extend_from_slice(&16u32.to_le_bytes());
    wave.extend_from_slice(&1u16.to_le_bytes());
    wave.extend_from_slice(&1u16.to_le_bytes());
    wave.extend_from_slice(&16000u32.to_le_bytes());
    wave.extend_from_slice(&32000u32.to_le_bytes());
    wave.extend_from_slice(&2u16.to_le_bytes());
    wave.extend_from_slice(&16u16.to_le_bytes());
    wave.extend_from_slice(b"data");
    wave.extend_from_slice(&32000u32.to_le_bytes());
    wave.resize(32044, 0);
    std::fs::write(&pcm, wave).unwrap();
    let db = root.join("app.sqlite");
    let text = Arc::new(Fixture {
        speech: false,
        calls: AtomicUsize::new(0),
    });
    let speech = Arc::new(Fixture {
        speech: true,
        calls: AtomicUsize::new(0),
    });
    let runtime_speech = Arc::new(SpeechRuntime {
        settings: None,
        file_provider: Some(speech.clone()),
        realtime_config: None,
        secrets: Arc::new(MemorySecrets::default()),
    });
    let mut runtime = ProcessingRuntime::start_suspended(
        assemble(defaults::sqlite(&db, text.clone()).unwrap()),
        "speech-route-owner".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    futures::executor::block_on(handle.replace_services(text.clone(), runtime_speech.clone()))
        .unwrap();
    let command = ProcessingCommand::AudioSource {
        request: AudioFileRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000761".into(),
            pcm_path: pcm.clone(),
            language: "en".into(),
        },
        config: WhisperConfig {
            executable: "missing-python".into(),
            ffmpeg: "missing-ffmpeg".into(),
            ffprobe_path: None,
            model_dir: "missing-whisper-model".into(),
            model: "small".into(),
            job_root: root.join("jobs"),
        },
    };
    handle
        .enqueue(command.clone(), 100, &ProcessControl::default())
        .unwrap();
    let result = futures::executor::block_on(handle.wait(command.request_id())).unwrap();
    assert_eq!(
        result.state,
        TaskLifecycle::Completed,
        "{:?}",
        result.failure
    );
    let receipt: serde_json::Value =
        serde_json::from_slice(result.result.as_ref().unwrap()).unwrap();
    let material_id = receipt["material_id"].as_str().unwrap();
    let material = futures::executor::block_on(async {
        handle
            .lock_app()
            .await
            .unwrap()
            .material(material_id)
            .unwrap()
            .unwrap()
    });
    assert_eq!(material.raw.cues[0].words[0].confidence, None);
    assert_eq!(material.sentences[0].raw_text, "Hello.");
    assert_eq!(speech.calls.load(Ordering::SeqCst), 1);
    assert_eq!(text.calls.load(Ordering::SeqCst), 1);
    runtime.shutdown().unwrap();
    std::fs::remove_file(pcm).unwrap();
    let mut restarted = ProcessingRuntime::start_suspended(
        assemble(defaults::sqlite(&db, text.clone()).unwrap()),
        "speech-route-restart".into(),
    )
    .unwrap();
    let handle = restarted.handle();
    futures::executor::block_on(handle.replace_services(text.clone(), runtime_speech)).unwrap();
    let replay = handle
        .enqueue(command, 200, &ProcessControl::default())
        .unwrap();
    assert_eq!(replay.result, result.result);
    assert_eq!(speech.calls.load(Ordering::SeqCst), 1);
    assert_eq!(text.calls.load(Ordering::SeqCst), 1);
    restarted.shutdown().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
