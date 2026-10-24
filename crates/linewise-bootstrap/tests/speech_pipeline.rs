#![cfg(feature = "factory-media")]
use linewise_bootstrap::speech::{self, WhisperConfig, WhisperRuntime};
use linewise_providers::ProviderError;
fn config() -> WhisperConfig {
    WhisperConfig {
        offline_alignment: None,
        runtime: None,
        executable: "missing-whisper.exe".into(),
        ffmpeg: "missing-ffmpeg.exe".into(),
        ffprobe_path: None,
        model_dir: "missing-models".into(),
        model: "small".into(),
        job_root: "missing-jobs".into(),
    }
}
#[test]
fn speech_factory_never_checks_or_loads_missing_runtime_at_initialization() {
    let provider = speech::whisper_provider(config()).unwrap();
    assert!(provider.identity().starts_with("local-whisper-python-v1:"));
}
#[test]
fn legacy_bytes_and_identity_survive_but_legacy_execution_cannot_start() {
    let old = config();
    let bytes = serde_json::to_value(&old).unwrap();
    assert!(bytes.get("runtime").is_none());
    let replay: WhisperConfig = serde_json::from_value(bytes.clone()).unwrap();
    assert_eq!(serde_json::to_value(&replay).unwrap(), bytes);
    let legacy = speech::whisper_provider(replay).unwrap();
    assert!(matches!(
        futures::executor::block_on(legacy.send("not-dispatched", b"{}")),
        Err(ProviderError::NotSent { .. })
    ));
    let mut native = old;
    native.runtime = Some(WhisperRuntime::WhisperCppV1);
    let current = speech::whisper_provider(native).unwrap();
    assert!(current.identity().starts_with("local-whisper-cpp-v1:"));
    assert_ne!(current.identity(), legacy.identity());
}
