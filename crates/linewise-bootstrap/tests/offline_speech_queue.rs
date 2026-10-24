#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
use async_trait::async_trait;
use linewise_app::{offline_audio::OfflineAudioMode, App};
use linewise_bootstrap::{
    processing_queue::{ProcessingCommand, QueueIngress},
    speech::{whisper_provider, AudioFileRequest, WhisperConfig, WhisperRuntime},
};
use linewise_core::cachekey::content_hash;
use linewise_media::process::ProcessControl;
use linewise_providers::{transport::RawProvider, ProviderError};
use linewise_storage::SqliteStores;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

struct NeverSend {
    identity: &'static str,
    calls: AtomicUsize,
}
#[async_trait]
impl RawProvider for NeverSend {
    fn identity(&self) -> &str {
        self.identity
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        panic!("offline queue admission and replay cannot dispatch a cloud provider")
    }
}
fn provider(identity: &'static str) -> Arc<NeverSend> {
    Arc::new(NeverSend {
        identity,
        calls: AtomicUsize::new(0),
    })
}
struct Fixture {
    root: PathBuf,
    app: App,
    text: Arc<NeverSend>,
    cloud: Arc<NeverSend>,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "linewise-offline-queue-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&root).unwrap();
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&32036u32.to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&16000u32.to_le_bytes());
        wav.extend_from_slice(&32000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&32000u32.to_le_bytes());
        wav.resize(32044, 0);
        std::fs::write(root.join("source.wav"), wav).unwrap();
        let text = provider("selected-cloud-text-v1");
        let cloud = provider("selected-cloud-file-asr-v1");
        let mut app = App::new(
            SqliteStores::open(root.join("state.sqlite")).unwrap(),
            text.clone(),
        );
        app.replace_services(text.clone(), Some(cloud.clone()));
        Self {
            root,
            app,
            text,
            cloud,
        }
    }
    fn command(&self, pcm: bool) -> ProcessingCommand {
        let request = AudioFileRequest {
            sentence_policy: None,
            preparation: None,
            idempotency_key: "019a0000-0000-7000-8000-000000009401".into(),
            pcm_path: self.root.join("source.wav"),
            language: "en".into(),
        };
        // These are nonempty identity inputs, deliberately absent on disk.
        // Admission must not probe a worker, open a model or execute a process.
        let config = WhisperConfig {
            offline_alignment: None,
            runtime: Some(WhisperRuntime::WhisperCppCudaOfflineV1),
            executable: self.root.join("not-installed-worker.exe"),
            ffmpeg: self.root.join("not-installed-ffmpeg.exe"),
            ffprobe_path: None,
            model_dir: self.root.join("not-installed-models"),
            model: "english-tiny".into(),
            job_root: self.root.join("jobs"),
        };
        if pcm {
            ProcessingCommand::AudioPcm { request, config }
        } else {
            ProcessingCommand::AudioSource { request, config }
        }
    }
    fn cleanup(self) {
        let Self {
            root,
            app,
            text,
            cloud,
        } = self;
        drop(app);
        drop(text);
        drop(cloud);
        std::fs::remove_dir_all(root).unwrap();
    }
}
fn config(command: &ProcessingCommand) -> &WhisperConfig {
    match command {
        ProcessingCommand::AudioSource { config, .. }
        | ProcessingCommand::AudioPcm { config, .. } => config,
        _ => unreachable!(),
    }
}

#[test]
fn explicit_gpu_offline_persists_local_binding_despite_current_cloud_selection() {
    for pcm in [false, true] {
        let fixture = Fixture::new();
        let ingress = QueueIngress::from_app(&fixture.app);
        let command = fixture.command(pcm);
        let expected_asr = whisper_provider(config(&command).clone()).unwrap();
        let expected_service =
            OfflineAudioMode::EnglishSentencesV1.processing_identity(expected_asr.identity());
        let queued = ingress
            .enqueue(command.clone(), 100, &ProcessControl::default())
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&queued.command.payload).unwrap();
        assert_eq!(payload["file_speech"]["kind"], "local_whisper");
        assert_eq!(payload["file_speech"]["identity"], expected_asr.identity());
        assert_eq!(queued.command.service_identity, expected_service);
        // The file envelope must use precisely the same offline service identity.
        let (request, envelope_config, operation) = match &command {
            ProcessingCommand::AudioPcm { request, .. } => (
                request,
                serde_json::json!(expected_asr.identity()),
                "process_pcm_audio",
            ),
            ProcessingCommand::AudioSource { request, config } => {
                (request, serde_json::json!(config), "process_source_file")
            }
            _ => unreachable!(),
        };
        let expected_envelope = content_hash(
            &serde_json::to_vec(&serde_json::json!({
                "file_envelope_version":1, "operation":operation, "request":request,
                "config":envelope_config, "semantic_provider":expected_service,
            }))
            .unwrap(),
        );
        assert_eq!(
            queued.command.file_envelope.as_deref(),
            Some(expected_envelope.as_str())
        );
        assert_eq!(fixture.text.calls.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.cloud.calls.load(Ordering::SeqCst), 0);
        drop(ingress);
        fixture.cleanup();
    }
}

#[test]
fn changing_both_cloud_services_keeps_same_uuid_offline_replay_byte_identical() {
    for pcm in [false, true] {
        let mut fixture = Fixture::new();
        let command = fixture.command(pcm);
        let before = QueueIngress::from_app(&fixture.app)
            .enqueue(command.clone(), 100, &ProcessControl::default())
            .unwrap();
        let text = provider("different-cloud-text-v2");
        let speech = provider("different-cloud-file-asr-v2");
        fixture
            .app
            .replace_services(text.clone(), Some(speech.clone()));
        std::fs::remove_file(fixture.root.join("source.wav")).unwrap();
        let repeated = QueueIngress::from_app(&fixture.app)
            .enqueue(command, 200, &ProcessControl::default())
            .unwrap();
        assert_eq!(repeated, before);
        assert_eq!(text.calls.load(Ordering::SeqCst), 0);
        assert_eq!(speech.calls.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.text.calls.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.cloud.calls.load(Ordering::SeqCst), 0);
        fixture.cleanup();
    }
}

#[test]
fn changing_whisper_configuration_conflicts_with_the_original_offline_uuid() {
    for pcm in [false, true] {
        let fixture = Fixture::new();
        let mut command = fixture.command(pcm);
        let ingress = QueueIngress::from_app(&fixture.app);
        let before = ingress
            .enqueue(command.clone(), 100, &ProcessControl::default())
            .unwrap();
        match &mut command {
            ProcessingCommand::AudioPcm { config, .. }
            | ProcessingCommand::AudioSource { config, .. } => {
                config.model = "different-english-model".into()
            }
            _ => unreachable!(),
        }
        assert!(ingress
            .enqueue(command, 200, &ProcessControl::default())
            .unwrap_err()
            .contains("conflicts"));
        assert_eq!(
            ingress.get(&before.command.request_id).unwrap().unwrap(),
            before
        );
        assert_eq!(fixture.text.calls.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.cloud.calls.load(Ordering::SeqCst), 0);
        drop(ingress);
        fixture.cleanup();
    }
}

fn configured_gpu_command(fixture: &Fixture, pcm: bool) -> ProcessingCommand {
    let mut command = fixture.command(pcm);
    match &mut command {
        ProcessingCommand::AudioSource { config, .. }
        | ProcessingCommand::AudioPcm { config, .. } => {
            config.runtime = Some(WhisperRuntime::WhisperCppCudaV1)
        }
        _ => unreachable!(),
    }
    command
}

#[test]
fn configured_gpu_admission_uses_local_asr_and_one_text_bound_file_identity() {
    for pcm in [false, true] {
        let fixture = Fixture::new();
        let command = configured_gpu_command(&fixture, pcm);
        let asr = whisper_provider(config(&command).clone()).unwrap();
        let expected = linewise_app::audio_import::configured_text_audio_processing_identity(
            asr.identity(),
            fixture.text.identity(),
        );
        let queued = QueueIngress::from_app(&fixture.app)
            .enqueue(command.clone(), 100, &ProcessControl::default())
            .unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&queued.command.payload).unwrap();
        assert_eq!(saved["file_speech"]["kind"], "local_whisper");
        assert_eq!(saved["file_speech"]["identity"], asr.identity());
        assert_eq!(queued.command.service_identity, expected);
        let (request, envelope_config, operation) = match &command {
            ProcessingCommand::AudioPcm { request, .. } => (
                request,
                serde_json::json!(asr.identity()),
                "process_pcm_audio",
            ),
            ProcessingCommand::AudioSource { request, config } => {
                (request, serde_json::json!(config), "process_source_file")
            }
            _ => unreachable!(),
        };
        let envelope = content_hash(
            &serde_json::to_vec(&serde_json::json!({
                "file_envelope_version":1, "operation":operation, "request":request,
                "config":envelope_config, "semantic_provider":expected,
            }))
            .unwrap(),
        );
        assert_eq!(
            queued.command.file_envelope.as_deref(),
            Some(envelope.as_str())
        );
        assert_eq!(fixture.text.calls.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.cloud.calls.load(Ordering::SeqCst), 0);
        fixture.cleanup();
    }
}

#[test]
fn configured_gpu_same_uuid_replays_after_cloud_asr_change_without_original_file() {
    for pcm in [false, true] {
        let mut fixture = Fixture::new();
        let command = configured_gpu_command(&fixture, pcm);
        let before = QueueIngress::from_app(&fixture.app)
            .enqueue(command.clone(), 100, &ProcessControl::default())
            .unwrap();
        let other_asr = provider("cloud-asr-changed-with-same-text");
        fixture
            .app
            .replace_services(fixture.text.clone(), Some(other_asr.clone()));
        std::fs::remove_file(fixture.root.join("source.wav")).unwrap();
        let replay = QueueIngress::from_app(&fixture.app)
            .enqueue(command, 200, &ProcessControl::default())
            .unwrap();
        assert_eq!(replay, before);
        assert_eq!(other_asr.calls.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.text.calls.load(Ordering::SeqCst), 0);
        fixture.cleanup();
    }
}

#[test]
fn configured_gpu_changed_text_or_whisper_conflicts_without_dispatch() {
    for pcm in [false, true] {
        let mut fixture = Fixture::new();
        let mut command = configured_gpu_command(&fixture, pcm);
        let before = QueueIngress::from_app(&fixture.app)
            .enqueue(command.clone(), 100, &ProcessControl::default())
            .unwrap();
        let asr_id = whisper_provider(config(&command).clone())
            .unwrap()
            .identity()
            .to_owned();
        let other_text = provider("configured-text-changed");
        fixture
            .app
            .replace_services(other_text.clone(), Some(fixture.cloud.clone()));
        assert!(QueueIngress::from_app(&fixture.app)
            .enqueue(command.clone(), 200, &ProcessControl::default())
            .unwrap_err()
            .contains("conflicts"));
        assert_eq!(
            whisper_provider(config(&command).clone())
                .unwrap()
                .identity(),
            asr_id
        );
        fixture
            .app
            .replace_services(fixture.text.clone(), Some(fixture.cloud.clone()));
        match &mut command {
            ProcessingCommand::AudioSource { config, .. }
            | ProcessingCommand::AudioPcm { config, .. } => config.model = "other-model.bin".into(),
            _ => unreachable!(),
        }
        let ingress = QueueIngress::from_app(&fixture.app);
        assert!(ingress
            .enqueue(command, 300, &ProcessControl::default())
            .unwrap_err()
            .contains("conflicts"));
        assert_eq!(
            ingress.get(&before.command.request_id).unwrap().unwrap(),
            before
        );
        assert_eq!(other_text.calls.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.text.calls.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.cloud.calls.load(Ordering::SeqCst), 0);
        drop(ingress);
        fixture.cleanup();
    }
}

#[cfg(windows)]
#[test]
fn configured_gpu_worker_source_and_pcm_reach_local_asr_with_the_admitted_file_identity() {
    for pcm in [false, true] {
        let mut fixture = Fixture::new();
        let ingress = QueueIngress::from_app(&fixture.app);
        ingress
            .enqueue(
                configured_gpu_command(&fixture, pcm),
                100,
                &ProcessControl::default(),
            )
            .unwrap();
        let mut worker = linewise_bootstrap::processing_queue::ProcessingWorker::open(
            &ingress,
            "configured-gpu-controlled-worker".into(),
        )
        .unwrap();
        // The configured worker/model paths deliberately do not exist. Reaching
        // Asr proves the Source/PCM envelope and business identities agreed;
        // the native adapter must stop at preflight without any model or HTTP.
        let done = worker.run_next(&mut fixture.app).unwrap().unwrap();
        // A preflight NotSent remains retryable under the existing queue policy.
        assert_eq!(done.state, linewise_core::TaskLifecycle::AwaitingRetry);
        assert_eq!(done.stage, Some(linewise_core::Stage::Asr));
        let failure = done.failure.as_ref().unwrap();
        assert_eq!(
            failure.kind,
            linewise_core::processing_queue::FailureKind::Retryable
        );
        assert_eq!(failure.code, "provider_not_sent");
        assert_eq!(fixture.text.calls.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.cloud.calls.load(Ordering::SeqCst), 0);
        assert!(!fixture.root.join("jobs").exists());
        drop(worker);
        drop(ingress);
        fixture.cleanup();
    }
}

#[test]
fn configured_new_admission_freezes_recorded_batch_recipe_without_dispatch() {
    for pcm in [false, true] {
        let fixture = Fixture::new();
        let command = configured_gpu_command(&fixture, pcm);
        let queued = QueueIngress::from_app(&fixture.app)
            .enqueue(command.clone(), 100, &ProcessControl::default())
            .unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&queued.command.payload).unwrap();
        assert_eq!(
            saved["recorded_text_batch_recipe"],
            linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE
        );
        let replay = QueueIngress::from_app(&fixture.app)
            .enqueue(command, 101, &ProcessControl::default())
            .unwrap();
        assert_eq!(queued.command.payload, replay.command.payload);
        assert_eq!(fixture.text.calls.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.cloud.calls.load(Ordering::SeqCst), 0);
        fixture.cleanup();
    }
}
#[test]
fn old_configured_payload_without_batch_recipe_is_not_silently_upgraded() {
    let fixture = Fixture::new();
    let command = configured_gpu_command(&fixture, true);
    let first = QueueIngress::from_app(&fixture.app)
        .enqueue(command.clone(), 100, &ProcessControl::default())
        .unwrap();
    let mut old = first.command.clone();
    let mut payload: serde_json::Value = serde_json::from_slice(&old.payload).unwrap();
    payload
        .as_object_mut()
        .unwrap()
        .remove("recorded_text_batch_recipe");
    // Re-encode in the exact original Payload field order, not Value map order.
    let old_wire = format!(
        "{{\"version\":1,\"command\":{},\"file_speech\":{{\"kind\":\"local_whisper\",\"identity\":{}}}}}",
        serde_json::to_string(&command).unwrap(),
        serde_json::to_string(&payload["file_speech"]["identity"]).unwrap()
    );
    old.payload = old_wire.into_bytes();
    old.payload_hash = content_hash(&old.payload);
    let sql = rusqlite::Connection::open(fixture.root.join("state.sqlite")).unwrap();
    sql.execute(
        "UPDATE processing_jobs SET command=?2 WHERE request_id=?1",
        rusqlite::params![old.request_id, serde_json::to_vec(&old).unwrap()],
    )
    .unwrap();
    let replay = QueueIngress::from_app(&fixture.app)
        .enqueue(command, 101, &ProcessControl::default())
        .unwrap();
    assert_eq!(replay.command.payload, old.payload);
    let saved: serde_json::Value = serde_json::from_slice(&replay.command.payload).unwrap();
    assert!(saved.get("recorded_text_batch_recipe").is_none());
    drop(sql);
    fixture.cleanup();
}
