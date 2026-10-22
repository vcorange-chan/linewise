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
