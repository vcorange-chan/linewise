#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
use async_trait::async_trait;
use linewise_bootstrap::{
    assemble, defaults,
    processing_queue::{ProcessingCommand, QueueIngress},
    speech::{AudioFileRequest, WhisperConfig, WhisperRuntime},
};
use linewise_core::course_batches::{
    CourseBatchPolicy, CoursePreparationSpec, PreparationTranslationRecipe,
};
use linewise_media::process::ProcessControl;
use linewise_providers::{transport::RawProvider, ProviderError};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
struct Never;
#[async_trait]
impl RawProvider for Never {
    fn identity(&self) -> &str {
        "audio-preparation-no-dispatch-v1"
    }
    fn course_batch_policy(&self) -> Option<CourseBatchPolicy> {
        Some(CourseBatchPolicy::TenMinuteOriginalV1)
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("admission must not dispatch")
    }
}
fn root() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "linewise-auto-prep-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(path.join("source.wav"), b"immutable admission fixture").unwrap();
    path
}
fn command(root: &Path, target: Option<&str>) -> ProcessingCommand {
    ProcessingCommand::AudioPcm {
        request: AudioFileRequest {
            sentence_policy: None,
            preparation: target.map(|target| CoursePreparationSpec {
                batch_review: None,
                target_language: target.into(),
                translation_recipe: PreparationTranslationRecipe::NeighborContextV1,
            }),
            idempotency_key: "019a0000-0000-7000-8000-000000008301".into(),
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
#[test]
fn selection_is_saved_and_same_uuid_cannot_change_target_or_remove_preparation() {
    let root = root();
    let mut app = assemble(defaults::sqlite(root.join("state.sqlite"), Arc::new(Never)).unwrap());
    app.replace_services(Arc::new(Never), Some(Arc::new(Never)));
    let ingress = QueueIngress::from_app(&app);
    let command = command(&root, Some("zh"));
    let accepted = ingress
        .enqueue(command.clone(), 1, &ProcessControl::default())
        .unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&accepted.command.payload).unwrap();
    assert_eq!(
        payload["command"]["audio_pcm"]["request"]["preparation"]["target_language"],
        "zh"
    );
    assert_eq!(
        payload["command"]["audio_pcm"]["request"]["preparation"]["translation_recipe"],
        "neighbor_context_v1"
    );
    let replay = ingress
        .enqueue(command.clone(), 2, &ProcessControl::default())
        .unwrap();
    assert_eq!(replay.command.payload, accepted.command.payload);
    let mut changed = command.clone();
    if let ProcessingCommand::AudioPcm { request, .. } = &mut changed {
        request.preparation.as_mut().unwrap().target_language = "en".into();
    }
    assert!(ingress
        .enqueue(changed, 3, &ProcessControl::default())
        .unwrap_err()
        .contains("conflict"));
    let mut removed = command;
    if let ProcessingCommand::AudioPcm { request, .. } = &mut removed {
        request.preparation = None;
    }
    assert!(ingress
        .enqueue(removed, 4, &ProcessControl::default())
        .unwrap_err()
        .contains("conflict"));
    drop(ingress);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn old_request_has_no_preparation_field_and_retry_never_adds_a_default() {
    let root = root();
    let mut app = assemble(defaults::sqlite(root.join("state.sqlite"), Arc::new(Never)).unwrap());
    app.replace_services(Arc::new(Never), Some(Arc::new(Never)));
    let ingress = QueueIngress::from_app(&app);
    let command = command(&root, None);
    let wire = serde_json::to_value(&command).unwrap();
    assert!(wire["audio_pcm"]["request"].get("preparation").is_none());
    assert!(wire["audio_pcm"]["request"]
        .get("sentence_policy")
        .is_none());
    let first = ingress
        .enqueue(command.clone(), 1, &ProcessControl::default())
        .unwrap();
    let second = ingress
        .enqueue(command.clone(), 2, &ProcessControl::default())
        .unwrap();
    assert_eq!(first.command.payload, second.command.payload);
    let mut upgrade = command;
    if let ProcessingCommand::AudioPcm { request, .. } = &mut upgrade {
        request.sentence_policy =
            Some(linewise_core::offline_sentences::SentenceUnitPolicy::SentenceFirstV1);
    }
    assert!(ingress
        .enqueue(upgrade, 3, &ProcessControl::default())
        .unwrap_err()
        .contains("conflict"));
    drop(ingress);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn blank_target_and_original_only_offline_mode_fail_before_file_or_provider_work() {
    let root = root();
    let mut app = assemble(defaults::sqlite(root.join("state.sqlite"), Arc::new(Never)).unwrap());
    app.replace_services(Arc::new(Never), Some(Arc::new(Never)));
    let ingress = QueueIngress::from_app(&app);
    let blank = command(&root, Some(" "));
    assert!(ingress
        .enqueue(blank, 1, &ProcessControl::default())
        .unwrap_err()
        .contains("target language"));
    let mut offline = command(&root, Some("zh"));
    if let ProcessingCommand::AudioPcm { config, .. } = &mut offline {
        config.runtime = Some(WhisperRuntime::WhisperCppCudaOfflineV1);
    }
    assert!(ingress
        .enqueue(offline, 2, &ProcessControl::default())
        .unwrap_err()
        .contains("offline original"));
    assert!(ingress
        .get("019a0000-0000-7000-8000-000000008301")
        .unwrap()
        .is_none());
    drop(ingress);
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn legacy_direct_entry_cannot_silently_ignore_the_new_automatic_option() {
    let root = root();
    let mut app = assemble(defaults::sqlite(root.join("state.sqlite"), Arc::new(Never)).unwrap());
    let request = match command(&root, Some("zh")) {
        ProcessingCommand::AudioPcm { request, .. } => request,
        _ => unreachable!(),
    };
    let error = futures::executor::block_on(linewise_bootstrap::speech::process_audio_typed(
        &mut app,
        request,
        Arc::new(Never),
        1,
    ))
    .unwrap_err();
    assert!(
        matches!(error,linewise_app::AppError::Invalid(message) if message.contains("queue_submit"))
    );
    assert!(
        !root.join("jobs").exists(),
        "no file capture or provider work before the explicit route error"
    );
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

struct WholeFileOnly;
#[async_trait]
impl RawProvider for WholeFileOnly {
    fn identity(&self) -> &str {
        "whole-file-no-chunk-capability"
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("admission must never send ASR or text")
    }
}
#[test]
fn sentence_policy_is_frozen_independently_and_admits_shared_recorded_text_without_asr_chunks() {
    use linewise_core::offline_sentences::SentenceUnitPolicy;
    let root = root();
    let mut app = assemble(defaults::sqlite(root.join("state.sqlite"), Arc::new(Never)).unwrap());
    app.replace_services(Arc::new(Never), Some(Arc::new(WholeFileOnly)));
    let ingress = QueueIngress::from_app(&app);
    let mut request = command(&root, None);
    if let ProcessingCommand::AudioPcm { request, .. } = &mut request {
        request.sentence_policy = Some(SentenceUnitPolicy::SentenceFirstV1);
    }
    let saved = ingress
        .enqueue(request.clone(), 1, &ProcessControl::default())
        .unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&saved.command.payload).unwrap();
    assert_eq!(
        payload["command"]["audio_pcm"]["request"]["sentence_policy"],
        "sentence_first_v1"
    );
    assert!(payload["command"]["audio_pcm"]["request"]
        .get("preparation")
        .is_none());
    assert_eq!(
        payload["recorded_text_batch_recipe"],
        linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE
    );
    assert!(
        payload.get("course_batch_policy").is_none(),
        "no invented ASR chunk capability"
    );
    let replay = ingress
        .enqueue(request.clone(), 2, &ProcessControl::default())
        .unwrap();
    assert_eq!(saved.command.payload, replay.command.payload);
    if let ProcessingCommand::AudioPcm { request, .. } = &mut request {
        request.sentence_policy = None;
    }
    assert!(ingress
        .enqueue(request, 3, &ProcessControl::default())
        .unwrap_err()
        .contains("conflict"));
}
#[test]
fn explicit_sentence_policy_direct_entry_cannot_silently_use_legacy_resegmentation() {
    let root = root();
    let mut app = assemble(defaults::sqlite(root.join("state.sqlite"), Arc::new(Never)).unwrap());
    let mut request = match command(&root, None) {
        ProcessingCommand::AudioPcm { request, .. } => request,
        _ => unreachable!(),
    };
    request.sentence_policy =
        Some(linewise_core::offline_sentences::SentenceUnitPolicy::SentenceFirstV1);
    let error = futures::executor::block_on(linewise_bootstrap::speech::process_audio_typed(
        &mut app,
        request,
        Arc::new(Never),
        1,
    ))
    .unwrap_err();
    assert!(
        matches!(error,linewise_app::AppError::Invalid(message) if message.contains("queue_submit"))
    );
    assert!(!root.join("jobs").exists());
}
