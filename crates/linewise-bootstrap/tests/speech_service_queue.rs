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
            sentence_policy: None,
            preparation: None,
            idempotency_key: "019a0000-0000-7000-8000-000000000761".into(),
            pcm_path: pcm.clone(),
            language: "en".into(),
        },
        config: WhisperConfig {
            offline_alignment: None,
            runtime: None,
            executable: "".into(),
            ffmpeg: "".into(),
            ffprobe_path: Some("".into()),
            model_dir: "".into(),
            model: "".into(),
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
                    sentence_policy: None,
                    preparation: None,
                    idempotency_key: "019a0000-0000-7000-8000-000000000801".into(),
                    pcm_path: source,
                    language: "en".into(),
                },
                config: WhisperConfig {
                    offline_alignment: None,
                    runtime: None,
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
            sentence_policy: None,
            preparation: None,
            idempotency_key: "019a0000-0000-7000-8000-000000000802".into(),
            pcm_path: source,
            language: "en".into(),
        },
        config: WhisperConfig {
            offline_alignment: None,
            runtime: None,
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

#[cfg(windows)]
mod decode_admission {
    use super::*;
    use linewise_bootstrap::{
        native_audio::NativeAudioConfig,
        processing_queue::{ProcessingWorker, QueueIngress},
    };
    use linewise_core::cachekey::content_hash;
    use std::path::{Path, PathBuf};

    fn setup() -> (PathBuf, linewise_app::App, Arc<Fixture>, Arc<Fixture>) {
        let root = std::env::temp_dir().join(format!(
            "media-decode-admission-{}-{}",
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
        let speech = Arc::new(Fixture {
            speech: true,
            calls: AtomicUsize::new(0),
        });
        let mut app = assemble(defaults::sqlite(root.join("app.sqlite"), text.clone()).unwrap());
        app.replace_services(text.clone(), Some(speech.clone()));
        (root, app, text, speech)
    }

    fn config(root: &Path) -> WhisperConfig {
        WhisperConfig {
            offline_alignment: None,
            runtime: None,
            executable: "".into(),
            ffmpeg: "".into(),
            ffprobe_path: Some("".into()),
            model_dir: "".into(),
            model: "".into(),
            job_root: root.join("jobs"),
        }
    }

    fn request(root: &Path, n: u32) -> AudioFileRequest {
        AudioFileRequest {
            sentence_policy: None,
            preparation: None,
            idempotency_key: format!("019a0000-0000-7000-8000-{n:012}"),
            pcm_path: root.join("source.mp4"),
            language: "en".into(),
        }
    }

    #[test]
    fn missing_tools_reject_before_queue_and_do_not_block_other_input_routes() {
        let (root, mut app, text, speech) = setup();
        std::fs::write(root.join("source.mp4"), b"non-PCM container fixture").unwrap();
        let ingress = QueueIngress::from_app(&app);
        for (n, ffmpeg, ffprobe, expected) in [
            (901, "", Some(""), "media.ffmpeg_not_configured"),
            (
                902,
                "configured-ffmpeg",
                None,
                "media.ffprobe_not_configured",
            ),
            (
                903,
                "configured-ffmpeg",
                Some(""),
                "media.ffprobe_not_configured",
            ),
        ] {
            let mut config = config(&root);
            config.ffmpeg = ffmpeg.into();
            config.ffprobe_path = ffprobe.map(Into::into);
            let error = ingress
                .enqueue(
                    ProcessingCommand::AudioSource {
                        request: request(&root, n),
                        config,
                    },
                    100,
                    &ProcessControl::default(),
                )
                .unwrap_err();
            assert_eq!(error, expected);
            assert!(ingress.snapshot().unwrap().jobs.is_empty());
            assert_eq!(text.calls.load(Ordering::SeqCst), 0);
            assert_eq!(speech.calls.load(Ordering::SeqCst), 0);
        }
        ingress
            .enqueue(
                ProcessingCommand::Subtitle {
                    request: linewise_app::contract::ProcessSubtitleRequest {
                        idempotency_key: "019a0000-0000-7000-8000-000000000904".into(),
                        source: b"1\n00:00:00,000 --> 00:00:00,500\nHello.\n".to_vec(),
                        format: linewise_core::SubtitleFormat::Srt,
                        language: "en".into(),
                        media_duration_ms: Some(1000),
                    },
                },
                100,
                &ProcessControl::default(),
            )
            .unwrap();
        let mut worker = ProcessingWorker::open(&ingress, "media-decode-owner".into()).unwrap();
        assert_eq!(
            worker.run_next(&mut app).unwrap().unwrap().state,
            TaskLifecycle::Completed
        );
        // These routes have their own decoder/runtime and must not acquire the
        // Windows source-tool requirement merely because the cloud is selected.
        for command in [
            ProcessingCommand::AudioPcm {
                request: request(&root, 905),
                config: config(&root),
            },
            ProcessingCommand::NativeAudioSource {
                request: request(&root, 906),
                config: NativeAudioConfig {
                    offline_alignment: None,
                    model_path: "".into(),
                    job_root: root.join("native-jobs"),
                },
            },
        ] {
            assert_eq!(
                ingress
                    .enqueue(command, 100, &ProcessControl::default())
                    .unwrap()
                    .state,
                TaskLifecycle::Queued
            );
        }
        assert_eq!(text.calls.load(Ordering::SeqCst), 1);
        assert_eq!(speech.calls.load(Ordering::SeqCst), 0);
        drop(worker);
        drop(ingress);
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn verified_decode_cache_works_without_tools_and_replay_keeps_original_identity() {
        let (root, mut app, text, speech) = setup();
        let source = b"non-PCM source represented by an already verified decode";
        std::fs::write(root.join("source.mp4"), source).unwrap();
        let cache = root.join("jobs/imports").join(content_hash(source));
        std::fs::create_dir_all(&cache).unwrap();
        let pcm = cache.join("decoded.wav");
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
        std::fs::write(&pcm, &wave).unwrap();
        let mut manifest = serde_json::json!({
            "version":1,"source_hash":content_hash(source),
            "pcm_hash":"not-the-decoded-file-hash","duration_ms":1000
        });
        let manifest_path = cache.join("source.json");
        std::fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        let ingress = QueueIngress::from_app(&app);
        let command = ProcessingCommand::AudioSource {
            request: request(&root, 907),
            config: config(&root),
        };
        assert_eq!(
            ingress
                .enqueue(command.clone(), 100, &ProcessControl::default())
                .unwrap_err(),
            "media.ffmpeg_not_configured"
        );
        assert!(ingress.snapshot().unwrap().jobs.is_empty());
        manifest["pcm_hash"] = serde_json::json!(content_hash(&wave));
        std::fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        let accepted = ingress
            .enqueue(command.clone(), 100, &ProcessControl::default())
            .unwrap();
        let mut worker = ProcessingWorker::open(&ingress, "decode-cache-owner".into()).unwrap();
        let done = worker.run_next(&mut app).unwrap().unwrap();
        assert_eq!(done.state, TaskLifecycle::Completed, "{:?}", done.failure);
        assert_eq!(speech.calls.load(Ordering::SeqCst), 1);
        assert_eq!(text.calls.load(Ordering::SeqCst), 1);
        std::fs::remove_file(root.join("source.mp4")).unwrap();
        std::fs::remove_file(&pcm).unwrap();
        let replay = ingress
            .enqueue(command.clone(), 200, &ProcessControl::default())
            .unwrap();
        assert_eq!(replay.result, done.result);
        let mut changed = command;
        if let ProcessingCommand::AudioSource { config, .. } = &mut changed {
            config.ffmpeg = "new-tool-setting".into();
        }
        let error = ingress
            .enqueue(changed, 300, &ProcessControl::default())
            .unwrap_err();
        assert!(error.contains("conflicts"), "{error}");
        let saved = ingress.get(&accepted.command.request_id).unwrap().unwrap();
        assert_eq!(saved.command, accepted.command);
        assert_eq!(saved.result, done.result);
        assert_eq!(speech.calls.load(Ordering::SeqCst), 1);
        assert_eq!(text.calls.load(Ordering::SeqCst), 1);
        drop(worker);
        drop(ingress);
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }
}

mod doubao_recipe_recovery {
    use super::*;
    use linewise_bootstrap::processing_queue::{ProcessingWorker, QueueIngress};
    use linewise_core::dispatch_audit::{DispatchAuditEntry, DispatchAuditEvent};
    use linewise_core::ports::CheckpointRepo;
    use linewise_core::{cachekey::content_hash, execution::Checkpoint, DispatchStep, Subtitle};
    use linewise_providers::cloud_asr::{cloud_asr_provider, CloudAsrConfig, CloudAsrKind};
    use serde_json::json;
    use std::path::{Path, PathBuf};

    struct NoSend(Arc<dyn RawProvider>, Arc<AtomicUsize>);
    #[async_trait]
    impl RawProvider for NoSend {
        fn identity(&self) -> &str {
            self.0.identity()
        }
        fn historical_response_versions(&self) -> Vec<Arc<dyn RawProvider>> {
            self.0
                .historical_response_versions()
                .into_iter()
                .map(|p| Arc::new(NoSend(p, self.1.clone())) as Arc<dyn RawProvider>)
                .collect()
        }
        async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
            self.1.fetch_add(1, Ordering::SeqCst);
            panic!("saved or unknown response must not dispatch")
        }
        fn decode_response_for(&self, request: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
            self.0.decode_response_for(request, raw)
        }
    }
    struct TextNoSend(Arc<AtomicUsize>);
    #[async_trait]
    impl RawProvider for TextNoSend {
        fn identity(&self) -> &str {
            "doubao-recipe-group-fixture"
        }
        async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            panic!("historical semantic request must not be replaced")
        }
    }
    fn cloud(endpoint: &str, reference: &str) -> Arc<dyn RawProvider> {
        cloud_asr_provider(
            CloudAsrConfig {
                provider: CloudAsrKind::DoubaoStreamingFile,
                endpoint: endpoint.into(),
                model: "bigmodel".into(),
                credential_ref: reference.into(),
                timeout_ms: 1000,
            },
            Arc::new(MemorySecrets::default()),
        )
        .unwrap()
    }
    fn raw() -> Vec<u8> {
        let payload = json!({"result":{"utterances":[{"definite":true,"text":"Hello world.",
            "start_time":0,"end_time":900,"words":[
            {"text":"Hello","start_time":0,"end_time":300},
            {"text":" ","start_time":-1,"end_time":-1},
            {"text":"world.","start_time":400,"end_time":900}]}]}})
        .to_string();
        let mut bytes = vec![0x11, 0x93, 0x10, 0];
        bytes.extend_from_slice(&(-1i32).to_be_bytes());
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        bytes.extend_from_slice(payload.as_bytes());
        bytes
    }
    fn wave(path: &Path) -> Vec<u8> {
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&32036u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&16000u32.to_le_bytes());
        bytes.extend_from_slice(&32000u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&32000u32.to_le_bytes());
        bytes.resize(32044, 0);
        std::fs::write(path, &bytes).unwrap();
        bytes
    }
    fn root() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "doubao-recipe-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }
    fn command(root: &Path, n: u32) -> ProcessingCommand {
        ProcessingCommand::AudioPcm {
            request: AudioFileRequest {
                sentence_policy: None,
                preparation: None,
                idempotency_key: format!("019a0000-0000-7000-8000-{n:012}"),
                pcm_path: root.join("source.wav"),
                language: "en".into(),
            },
            config: WhisperConfig {
                offline_alignment: None,
                runtime: None,
                executable: "".into(),
                ffmpeg: "".into(),
                ffprobe_path: None,
                model_dir: "".into(),
                model: "".into(),
                job_root: root.join("jobs"),
            },
        }
    }
    fn seed(
        repo: &dyn CheckpointRepo,
        provider: &str,
        bytes: &[u8],
        response: Option<&[u8]>,
    ) -> String {
        let request_hash = content_hash(bytes);
        let task = content_hash(format!("{provider}:{request_hash}").as_bytes());
        let mut cp = Checkpoint {
            task_id: task.clone(),
            request_hash: request_hash.clone(),
            step: DispatchStep::Dispatched,
            response_hash: None,
        };
        repo.save(&cp).unwrap();
        cp.step = DispatchStep::Sent;
        repo.save(&cp).unwrap();
        repo.append_dispatch_audit(&DispatchAuditEntry {
            task_id: task.clone(),
            request_hash,
            attempt: 1,
            event: DispatchAuditEvent::Intent,
        })
        .unwrap();
        if let Some(raw) = response {
            cp.step = DispatchStep::ResponsePersisted;
            cp.response_hash = Some(content_hash(raw));
            repo.save_response(&cp, raw).unwrap();
        }
        task
    }
    #[test]
    fn old_raw_and_semantic_replay_keep_original_recipe_and_unknown_never_resends() {
        for unknown in [false, true] {
            let root = root();
            let wave = wave(&root.join("source.wav"));
            let db = root.join("state.sqlite");
            let text_calls = Arc::new(AtomicUsize::new(0));
            let speech_calls = Arc::new(AtomicUsize::new(0));
            let text = Arc::new(TextNoSend(text_calls.clone()));
            let current = cloud("ws://127.0.0.1:1/stream", "immutable-key-reference");
            let old = current.historical_response_versions().pop().unwrap();
            let old_identity = old.identity().to_owned();
            let stores = linewise_storage::SqliteStores::open(&db).unwrap();
            let checkpoints = stores.checkpoints.clone();
            let mut app = linewise_app::App::new(stores, text.clone());
            app.replace_services(
                text.clone(),
                Some(Arc::new(NoSend(old.clone(), speech_calls.clone()))),
            );
            let cmd = command(&root, 9301);
            let old_ingress = QueueIngress::from_app(&app);
            let admitted = old_ingress
                .enqueue(cmd.clone(), 100, &ProcessControl::default())
                .unwrap();
            // Exact historical logical ASR request and original empty-word cue
            // JSON. The response and Sent evidence predate the software upgrade.
            let request=json!({"operation":"transcribe_audio","audio_path":format!("linewise-local-v1:sha256:{}",content_hash(&wave)),
                "source_hash":content_hash(&wave),"language":"en"}).to_string().into_bytes();
            let wire = raw();
            let asr_task = seed(&*checkpoints, &old_identity, &request, Some(&wire));
            let subtitle: Subtitle =
                serde_json::from_slice(&old.decode_response_for(&request, &wire).unwrap()).unwrap();
            assert!(subtitle.cues[0].words.is_empty());
            let group=format!(r#"{{"operation":"group_fragments","processing_version":1,"language":"en","cues":{}}}"#,
                serde_json::to_string(&subtitle.cues).unwrap()).into_bytes();
            let semantic = seed(
                &*checkpoints,
                text.identity(),
                &group,
                if unknown {
                    None
                } else {
                    Some(br#"{"groups":[[0]]}"#)
                },
            );
            // In the unknown branch, the original version also began its
            // business receipt before interruption. Upgrade must retain that
            // provider binding, not just the file acceptance envelope.
            let prior_revision = if unknown {
                let mut old_worker =
                    ProcessingWorker::open(&old_ingress, "recipe-old-worker".into()).unwrap();
                let original = old_worker.run_next(&mut app).unwrap().unwrap();
                assert_eq!(original.state, TaskLifecycle::NeedsManual);
                Some(original.revision)
            } else {
                None
            };
            app.replace_services(
                text.clone(),
                Some(Arc::new(NoSend(current.clone(), speech_calls.clone()))),
            );
            let current_identity = app.processing_provider_identity().to_owned();
            let ingress = QueueIngress::from_app(&app);
            let repeated = ingress
                .enqueue(cmd.clone(), 200, &ProcessControl::default())
                .unwrap();
            assert_eq!(repeated.command, admitted.command);
            let mut worker =
                ProcessingWorker::open(&ingress, "recipe-upgraded-worker".into()).unwrap();
            let result = if let Some(revision) = prior_revision {
                worker.resume(&mut app, cmd.request_id(), revision).unwrap()
            } else {
                worker.run_next(&mut app).unwrap().unwrap()
            };
            assert_eq!(app.processing_provider_identity(), current_identity);
            assert_eq!(
                app.configured_file_speech().unwrap().identity(),
                current.identity()
            );
            if unknown {
                assert_eq!(
                    result.state,
                    TaskLifecycle::NeedsManual,
                    "{:?}",
                    result.failure
                );
                assert_eq!(
                    result.failure.as_ref().unwrap().kind,
                    linewise_core::processing_queue::FailureKind::Ambiguous
                );
                let retried = worker
                    .resume(&mut app, cmd.request_id(), result.revision)
                    .unwrap();
                assert_eq!(retried.state, TaskLifecycle::NeedsManual);
                assert_eq!(
                    checkpoints.latest(&semantic).unwrap().unwrap().step,
                    DispatchStep::Sent
                );
                assert!(checkpoints.raw_response(&semantic).unwrap().is_none());
            } else {
                assert_eq!(
                    result.state,
                    TaskLifecycle::Completed,
                    "{:?}",
                    result.failure
                );
                let receipt: serde_json::Value =
                    serde_json::from_slice(result.result.as_ref().unwrap()).unwrap();
                let material = app
                    .material(receipt["material_id"].as_str().unwrap())
                    .unwrap()
                    .unwrap();
                assert!(material.raw.cues[0].words.is_empty());
                assert_eq!(material.raw.cues[0].text, "Hello world.");
                assert_eq!(
                    ingress
                        .enqueue(cmd.clone(), 300, &ProcessControl::default())
                        .unwrap()
                        .command,
                    admitted.command
                );
            }
            assert_eq!(checkpoints.raw_response(&asr_task).unwrap(), Some(wire));
            assert_eq!(speech_calls.load(Ordering::SeqCst), 0);
            assert_eq!(text_calls.load(Ordering::SeqCst), 0);
            // New UUID chooses v3, never the historical recipe.
            let new = ingress
                .enqueue(command(&root, 9302), 300, &ProcessControl::default())
                .unwrap();
            let payload: serde_json::Value = serde_json::from_slice(&new.command.payload).unwrap();
            assert_eq!(payload["file_speech"]["identity"], current.identity());
            assert!(new
                .command
                .service_identity
                .contains("cloud-file-asr-v3:doubao"));
            drop(worker);
            drop(ingress);
            drop(app);
            // Normal cold reopen retains both original receipt/envelope and
            // current route. Re-enqueue remains byte-identical with no source IO.
            let mut reopened = assemble(defaults::sqlite(&db, text.clone()).unwrap());
            reopened.replace_services(
                text.clone(),
                Some(Arc::new(NoSend(current, speech_calls.clone()))),
            );
            assert_eq!(
                QueueIngress::from_app(&reopened)
                    .enqueue(cmd.clone(), 400, &ProcessControl::default())
                    .unwrap()
                    .command,
                admitted.command
            );
            // Changing endpoint or credential reference is not recipe compatibility.
            for (endpoint, reference) in [
                ("ws://127.0.0.1:2/stream", "immutable-key-reference"),
                ("ws://127.0.0.1:1/stream", "new-key-reference"),
            ] {
                reopened.replace_services(text.clone(), Some(cloud(endpoint, reference)));
                assert!(QueueIngress::from_app(&reopened)
                    .enqueue(cmd.clone(), 500, &ProcessControl::default())
                    .is_err());
            }
            assert_eq!(speech_calls.load(Ordering::SeqCst), 0);
            assert_eq!(text_calls.load(Ordering::SeqCst), 0);
            drop(reopened);
            drop(checkpoints);
            drop(old_ingress);
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}

// The real TLS adapter is exercised in providers. This verifies that the same
// task-owned flag reaches a provider through the public queue, and that close
// joins execution instead of waiting for an unrelated full recording duration.
struct CooperativeCloud {
    entered: std::sync::mpsc::Sender<()>,
    exited: Arc<std::sync::atomic::AtomicBool>,
}
#[async_trait]
impl RawProvider for CooperativeCloud {
    fn identity(&self) -> &str {
        "cooperative-cloud-queue-fixture"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("task-owned cooperative dispatch required")
    }
    async fn send_detailed_with_cancel(
        &self,
        task: &str,
        _: &[u8],
        cancelled: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Vec<u8>, linewise_providers::transport::ProviderFailure> {
        self.entered.send(()).unwrap();
        let started = std::time::Instant::now();
        while !cancelled.load(Ordering::Acquire) {
            if started.elapsed() > std::time::Duration::from_secs(5) {
                panic!("queue did not deliver task cancellation")
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.exited.store(true, Ordering::Release);
        Err(ProviderError::Ambiguous {
            task_ref: task.into(),
        }
        .into())
    }
}
#[test]
fn cloud_file_stop_waits_for_actual_exit_then_completes_the_follower() {
    cooperative_cloud_queue(false);
}
#[test]
fn cloud_file_close_signals_transport_and_joins_the_actual_execution() {
    cooperative_cloud_queue(true);
}
fn cooperative_cloud_queue(close: bool) {
    use std::{
        sync::{atomic::AtomicBool, mpsc},
        time::{Duration, Instant},
    };
    let root = std::env::temp_dir().join(format!(
        "linewise-cooperative-cloud-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let pcm = root.join("synthetic.wav");
    let mut wav = b"RIFF".to_vec();
    wav.extend(320036u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(16000u32.to_le_bytes());
    wav.extend(32000u32.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(320000u32.to_le_bytes());
    wav.resize(320044, 0);
    std::fs::write(&pcm, wav).unwrap();
    let text = Arc::new(Fixture {
        speech: false,
        calls: AtomicUsize::new(0),
    });
    let (entered, receive) = mpsc::channel();
    let exited = Arc::new(AtomicBool::new(false));
    let speech = Arc::new(CooperativeCloud {
        entered,
        exited: exited.clone(),
    });
    let services = Arc::new(SpeechRuntime {
        settings: None,
        file_provider: Some(speech),
        realtime_config: None,
        secrets: Arc::new(MemorySecrets::default()),
    });
    let mut runtime = ProcessingRuntime::start_suspended(
        assemble(defaults::sqlite(root.join("state.sqlite"), text.clone()).unwrap()),
        "cooperative-owner".into(),
    )
    .unwrap();
    let handle = runtime.handle();
    futures::executor::block_on(handle.replace_services(text.clone(), services)).unwrap();
    let id = "019a0000-0000-7000-8000-000000009851";
    handle
        .enqueue(
            ProcessingCommand::AudioSource {
                request: AudioFileRequest {
                    sentence_policy: None,
                    preparation: None,
                    idempotency_key: id.into(),
                    pcm_path: pcm,
                    language: "en".into(),
                },
                config: WhisperConfig {
                    offline_alignment: None,
                    runtime: None,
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
    receive.recv_timeout(Duration::from_secs(3)).unwrap();
    let started = Instant::now();
    if close {
        let (done, wait) = mpsc::channel();
        std::thread::spawn(move || {
            let result = runtime.shutdown();
            done.send((result, runtime.shutdown_completed())).unwrap();
        });
        let (result, completed) = wait
            .recv_timeout(Duration::from_secs(3))
            .expect("close must join cancelled cloud execution");
        result.unwrap();
        assert!(completed);
        assert!(exited.load(Ordering::Acquire));
    } else {
        let follower = "019a0000-0000-7000-8000-000000009852";
        handle
            .enqueue(
                ProcessingCommand::Subtitle {
                    request: linewise_app::contract::ProcessSubtitleRequest {
                        idempotency_key: follower.into(),
                        source: b"1\n00:00:00,000 --> 00:00:01,000\nFollower.\n".to_vec(),
                        format: linewise_core::SubtitleFormat::Srt,
                        language: "en".into(),
                        media_duration_ms: None,
                    },
                },
                101,
                &ProcessControl::default(),
            )
            .unwrap();
        handle.cancel_request(id).unwrap();
        let worker = handle.clone();
        let (done, wait) = mpsc::channel();
        std::thread::spawn(move || {
            let first = futures::executor::block_on(worker.wait(id));
            let second = futures::executor::block_on(worker.wait(follower));
            done.send((first, second)).unwrap();
        });
        let (first, second) = wait
            .recv_timeout(Duration::from_secs(3))
            .expect("cancel must settle and release the FIFO slot");
        assert_eq!(first.unwrap().state, TaskLifecycle::Cancelled);
        assert!(exited.load(Ordering::Acquire));
        assert_eq!(second.unwrap().state, TaskLifecycle::Completed);
        assert_eq!(text.calls.load(Ordering::SeqCst), 1);
        runtime.shutdown().unwrap();
    }
    assert!(started.elapsed() < Duration::from_secs(3));
    drop(handle);
}
