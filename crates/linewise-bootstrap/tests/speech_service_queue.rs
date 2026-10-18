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
    drop(handle);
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
    drop(handle);
    drop(restarted);
    drop(runtime);
    std::fs::remove_dir_all(root).unwrap();
}

fn configured_cloud(model: &str) -> Arc<dyn RawProvider> {
    use linewise_providers::cloud_asr::{cloud_asr_provider, CloudAsrConfig, CloudAsrKind};
    cloud_asr_provider(
        CloudAsrConfig {
            provider: CloudAsrKind::ElevenLabs,
            endpoint: "https://api.elevenlabs.io/v1/speech-to-text".into(),
            model: model.into(),
            credential_ref: "test-key-version".into(),
            timeout_ms: 1_000,
        },
        Arc::new(MemorySecrets::default()),
    )
    .unwrap()
}

#[test]
fn cloud_admission_persists_provider_and_model_in_job_command() {
    use linewise_bootstrap::processing_queue::QueueIngress;
    let root = std::env::temp_dir().join(format!(
        "speech-identity-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let source = root.join("source.wav");
    std::fs::write(&source, b"admission-only fixture").unwrap();
    let text = Arc::new(Fixture {
        speech: false,
        calls: AtomicUsize::new(0),
    });
    let mut app = assemble(defaults::sqlite(root.join("app.sqlite"), text).unwrap());
    let speech = configured_cloud("scribe_v2");
    let speech_identity = speech.identity().to_owned();
    app.replace_services(
        Arc::new(Fixture {
            speech: false,
            calls: AtomicUsize::new(0),
        }),
        Some(speech),
    );
    let ingress = QueueIngress::from_app(&app);
    let job = ingress
        .enqueue(
            ProcessingCommand::AudioPcm {
                request: AudioFileRequest {
                    idempotency_key: "019a0000-0000-7000-8000-000000000801".into(),
                    pcm_path: source,
                    language: "en".into(),
                },
                config: WhisperConfig {
                    executable: "".into(),
                    ffmpeg: "".into(),
                    ffprobe_path: None,
                    model_dir: "".into(),
                    model: "".into(),
                    job_root: root.join("jobs"),
                },
            },
            100,
            &ProcessControl::default(),
        )
        .unwrap();
    assert!(job
        .command
        .service_identity
        .contains("elevenlabs:scribe_v2"));
    let payload: serde_json::Value = serde_json::from_slice(&job.command.payload).unwrap();
    assert_eq!(payload["file_speech"]["kind"], "cloud");
    assert_eq!(payload["file_speech"]["identity"], speech_identity);
    drop(ingress);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn replace_services_refreshes_admission_and_same_uuid_conflicts_after_switch() {
    let root = std::env::temp_dir().join(format!(
        "speech-switch-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let text = Arc::new(Fixture {
        speech: false,
        calls: AtomicUsize::new(0),
    });
    let mut runtime = ProcessingRuntime::start_suspended(
        assemble(defaults::sqlite(root.join("app.sqlite"), text.clone()).unwrap()),
        "speech-switch-owner".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    let publish = |model| {
        Arc::new(SpeechRuntime {
            settings: None,
            file_provider: Some(configured_cloud(model)),
            realtime_config: None,
            secrets: Arc::new(MemorySecrets::default()),
        })
    };
    futures::executor::block_on(handle.replace_services(text.clone(), publish("scribe_v1")))
        .unwrap();
    let source = root.join("source.wav");
    std::fs::write(&source, b"admission-only fixture").unwrap();
    let command = ProcessingCommand::AudioPcm {
        request: AudioFileRequest {
            idempotency_key: "019a0000-0000-7000-8000-000000000802".into(),
            pcm_path: source,
            language: "en".into(),
        },
        config: WhisperConfig {
            executable: "".into(),
            ffmpeg: "".into(),
            ffprobe_path: None,
            model_dir: "".into(),
            model: "".into(),
            job_root: root.join("jobs"),
        },
    };
    let admitted = handle
        .enqueue(command.clone(), 100, &ProcessControl::default())
        .unwrap();
    assert!(admitted
        .command
        .service_identity
        .contains("elevenlabs:scribe_v1"));
    let _ = futures::executor::block_on(handle.wait(command.request_id())).unwrap();
    futures::executor::block_on(handle.replace_services(text, publish("scribe_v2"))).unwrap();
    let error = match handle.enqueue(command.clone(), 200, &ProcessControl::default()) {
        Ok(_) => panic!("changed service must conflict"),
        Err(error) => error,
    };
    assert!(error.contains("conflicts"), "{error}");
    let mut next_command = command;
    if let ProcessingCommand::AudioPcm { request, .. } = &mut next_command {
        request.idempotency_key = "019a0000-0000-7000-8000-000000000803".into();
    }
    let next = handle
        .enqueue(next_command, 300, &ProcessControl::default())
        .unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&next.command.payload).unwrap();
    assert!(payload["file_speech"]["identity"]
        .as_str()
        .unwrap()
        .contains("elevenlabs:scribe_v2"));
    runtime.shutdown().unwrap();
    drop(handle);
    drop(runtime);
    std::fs::remove_dir_all(root).unwrap();
}
