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
                text_batch_recipe: None,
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

struct BatchCapable(std::sync::atomic::AtomicBool);
#[async_trait]
impl RawProvider for BatchCapable {
    fn identity(&self) -> &str {
        "batch-text-admission-capability-v1"
    }
    fn text_batch_capability(
        &self,
        include_translation: bool,
    ) -> Option<linewise_core::text_batch::TextBatchCapability> {
        self.0.load(std::sync::atomic::Ordering::Acquire).then_some(
            linewise_core::text_batch::TextBatchCapability {
                joint: true,
                rewrite: true,
                translate: include_translation,
            },
        )
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("admission must not dispatch")
    }
}
fn batch_app(root: &Path, enabled: bool) -> (linewise_app::App, Arc<BatchCapable>) {
    let provider = Arc::new(BatchCapable(std::sync::atomic::AtomicBool::new(enabled)));
    let mut app = assemble(defaults::sqlite(root.join("state.sqlite"), provider.clone()).unwrap());
    app.replace_services(provider.clone(), Some(Arc::new(WholeFileOnly)));
    (app, provider)
}
#[test]
fn batch_text_freezes_all_audio_shells_and_explicit_prepare_without_required_review() {
    use linewise_app::preparation::PrepareCourseRequest;
    for kind in 0..4 {
        let root = root();
        let (app, _) = batch_app(&root, true);
        let (request, mut config) = match command(&root, Some("zh")) {
            ProcessingCommand::AudioPcm { request, config } => (request, config),
            _ => unreachable!(),
        };
        // Admission only checks configured tools here; no process is executed.
        config.ffmpeg = root.join("ffmpeg-test.exe");
        config.ffprobe_path = Some(root.join("ffprobe-test.exe"));
        let input = match kind {
            0 => ProcessingCommand::AudioPcm { request, config },
            1 => ProcessingCommand::AudioSource { request, config },
            2 => ProcessingCommand::NativeAudioSource {
                request,
                config: linewise_bootstrap::native_audio::NativeAudioConfig {
                    offline_alignment: None,
                    model_path: PathBuf::new(),
                    job_root: root.join("native"),
                },
            },
            _ => ProcessingCommand::Prepare {
                request: PrepareCourseRequest {
                    request_id: request.idempotency_key,
                    material_id: "existing-course".into(),
                    target_language: "zh".into(),
                    batch_review: None,
                    text_batch_recipe: None,
                },
                translation_recipe: None,
            },
        };
        let ingress = QueueIngress::from_app(&app);
        let accepted = ingress
            .enqueue(input.clone(), 1, &ProcessControl::default())
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&accepted.command.payload).unwrap();
        let variants = payload["command"].as_object().unwrap();
        let body = variants.values().next().unwrap();
        let selection = if kind == 3 {
            &body["request"]
        } else {
            &body["request"]["preparation"]
        };
        assert_eq!(selection["text_batch_recipe"], "cue_groups_and_text_v4");
        assert!(selection["batch_review"].is_null());
        if kind != 3 {
            assert_eq!(
                payload["recorded_text_batch_recipe"],
                linewise_core::text_failure_resolution::TEXT_FAILURE_RECIPE
            );
        }
        assert_eq!(
            ingress
                .enqueue(input, 2, &ProcessControl::default())
                .unwrap()
                .command,
            accepted.command,
            "outbox None replays the recipe frozen on first admission"
        );
    }
}
#[test]
fn batch_text_old_none_never_upgrades_after_capability_update_and_uuid_change_is_rejected() {
    let root = root();
    let (app, provider) = batch_app(&root, false);
    let input = command(&root, Some("zh"));
    let old = QueueIngress::from_app(&app)
        .enqueue(input.clone(), 1, &ProcessControl::default())
        .unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&old.command.payload).unwrap();
    assert!(payload["command"]["audio_pcm"]["request"]["preparation"]
        .get("text_batch_recipe")
        .is_none());
    provider.0.store(true, std::sync::atomic::Ordering::Release);
    let ingress = QueueIngress::from_app(&app);
    assert_eq!(
        ingress
            .enqueue(input.clone(), 2, &ProcessControl::default())
            .unwrap()
            .command,
        old.command
    );
    let mut changed = input;
    if let ProcessingCommand::AudioPcm { request, .. } = &mut changed {
        request.preparation.as_mut().unwrap().text_batch_recipe =
            Some(linewise_core::text_batch::BatchTextRecipe::CueGroupsAndTextV1);
    }
    assert!(ingress
        .enqueue(changed, 3, &ProcessControl::default())
        .unwrap_err()
        .contains("conflict"));
}
#[test]
fn batch_text_source_only_is_explicit_but_no_spec_and_pure_offline_do_not_enable_it() {
    let root = root();
    let (app, _) = batch_app(&root, true);
    let ingress = QueueIngress::from_app(&app);
    let accepted = ingress
        .enqueue(command(&root, Some("")), 1, &ProcessControl::default())
        .unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&accepted.command.payload).unwrap();
    assert_eq!(
        payload["command"]["audio_pcm"]["request"]["preparation"]["text_batch_recipe"],
        "cue_groups_and_text_v4"
    );
    let root2 = self::root();
    let (app2, _) = batch_app(&root2, true);
    let ingress2 = QueueIngress::from_app(&app2);
    let no_spec = ingress2
        .enqueue(command(&root2, None), 1, &ProcessControl::default())
        .unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&no_spec.command.payload).unwrap();
    assert!(payload["command"]["audio_pcm"]["request"]
        .get("preparation")
        .is_none());
    let mut offline = command(&root2, Some("zh"));
    if let ProcessingCommand::AudioPcm { request, config } = &mut offline {
        request.idempotency_key = "019a0000-0000-7000-8000-000000008302".into();
        config.runtime = Some(WhisperRuntime::WhisperCppCudaOfflineV1);
    }
    assert!(ingress2
        .enqueue(offline, 2, &ProcessControl::default())
        .unwrap_err()
        .contains("offline original audio"));
}

#[test]
fn batch_text_v1_v2_v3_frozen_tasks_replay_original_recipe_while_new_intent_defaults_to_v4() {
    use linewise_core::text_batch::BatchTextRecipe;
    for historical in [
        BatchTextRecipe::CueGroupsAndTextV1,
        BatchTextRecipe::CueGroupsAndTextV2,
        BatchTextRecipe::CueGroupsAndTextV3,
    ] {
        let root = root();
        let (app, _) = batch_app(&root, true);
        let ingress = QueueIngress::from_app(&app);
        let original = command(&root, Some("zh"));
        let mut explicit_v1 = original.clone();
        if let ProcessingCommand::AudioPcm { request, .. } = &mut explicit_v1 {
            request.preparation.as_mut().unwrap().text_batch_recipe = Some(historical);
        }
        let old = ingress
            .enqueue(explicit_v1, 1, &ProcessControl::default())
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&old.command.payload).unwrap();
        assert_eq!(
            payload["command"]["audio_pcm"]["request"]["preparation"]["text_batch_recipe"],
            serde_json::to_value(historical).unwrap()
        );
        assert_eq!(
            ingress
                .enqueue(original.clone(), 2, &ProcessControl::default())
                .unwrap()
                .command,
            old.command,
            "outbox replay restores its admitted historical recipe instead of applying new default"
        );
        let mut wrong_upgrade = original.clone();
        if let ProcessingCommand::AudioPcm { request, .. } = &mut wrong_upgrade {
            request.preparation.as_mut().unwrap().text_batch_recipe =
                Some(BatchTextRecipe::CueGroupsAndTextV4);
        }
        assert!(ingress
            .enqueue(wrong_upgrade, 3, &ProcessControl::default())
            .unwrap_err()
            .contains("conflict"));
        let mut new_intent = original;
        if let ProcessingCommand::AudioPcm { request, .. } = &mut new_intent {
            request.idempotency_key = "019a0000-0000-7000-8000-000000008302".into();
        }
        let new = ingress
            .enqueue(new_intent, 4, &ProcessControl::default())
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&new.command.payload).unwrap();
        assert_eq!(
            payload["command"]["audio_pcm"]["request"]["preparation"]["text_batch_recipe"],
            "cue_groups_and_text_v4"
        );
    }
}

struct SemanticCapable;
#[async_trait]
impl RawProvider for SemanticCapable {
    fn identity(&self) -> &str {
        "semantic-v5-admission"
    }
    fn supports_source_text_batch(&self, _: bool) -> bool {
        true
    }
    fn text_batch_capability(
        &self,
        mt: bool,
    ) -> Option<linewise_core::text_batch::TextBatchCapability> {
        Some(linewise_core::text_batch::TextBatchCapability {
            joint: true,
            rewrite: true,
            translate: mt,
        })
    }
    async fn send(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, ProviderError> {
        panic!("admission must not dispatch")
    }
}

#[test]
fn semantic_source_capability_freezes_v6_for_new_audio_but_never_upgrades_old_recipe() {
    let root = root();
    let mut app =
        assemble(defaults::sqlite(root.join("state.sqlite"), Arc::new(SemanticCapable)).unwrap());
    app.replace_services(Arc::new(SemanticCapable), Some(Arc::new(WholeFileOnly)));
    let ingress = QueueIngress::from_app(&app);
    let input = command(&root, Some("zh"));
    let accepted = ingress
        .enqueue(input.clone(), 1, &ProcessControl::default())
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&accepted.command.payload).unwrap();
    assert_eq!(
        body["command"]["audio_pcm"]["request"]["preparation"]["text_batch_recipe"],
        "referenced_processed_text_v6"
    );
    assert_eq!(
        accepted.command,
        ingress
            .enqueue(input, 2, &ProcessControl::default())
            .unwrap()
            .command
    );
    let old_root = self::root();
    let (mut old_app, _) = batch_app(&old_root, true);
    let old_input = command(&old_root, Some("zh"));
    let old = QueueIngress::from_app(&old_app)
        .enqueue(old_input.clone(), 1, &ProcessControl::default())
        .unwrap();
    old_app.replace_services(Arc::new(SemanticCapable), Some(Arc::new(WholeFileOnly)));
    // Identity changes are rejected, never used as permission to upgrade an old UUID.
    assert!(QueueIngress::from_app(&old_app)
        .enqueue(old_input, 2, &ProcessControl::default())
        .is_err());
    let body: serde_json::Value = serde_json::from_slice(&old.command.payload).unwrap();
    assert_eq!(
        body["command"]["audio_pcm"]["request"]["preparation"]["text_batch_recipe"],
        "cue_groups_and_text_v4"
    );
}

#[test]
fn an_old_joint_adapter_cannot_claim_the_new_source_protocol() {
    let root = root();
    let (app, _) = batch_app(&root, true);
    let mut input = command(&root, Some("zh"));
    if let ProcessingCommand::AudioPcm { request, .. } = &mut input {
        request.preparation.as_mut().unwrap().text_batch_recipe =
            Some(linewise_core::text_batch::BatchTextRecipe::SemanticTextFirstV5);
    }
    assert!(QueueIngress::from_app(&app)
        .enqueue(input, 1, &ProcessControl::default())
        .unwrap_err()
        .contains("semantic source batches"));
}

#[test]
fn semantic_tail_selection_freezes_new_audio_and_replays_legacy_missing_field_exactly() {
    for kind in 0..3 {
        let root = root();
        let mut app = assemble(
            defaults::sqlite(root.join("state.sqlite"), Arc::new(SemanticCapable)).unwrap(),
        );
        app.replace_services(Arc::new(SemanticCapable), Some(Arc::new(WholeFileOnly)));
        let (request, mut config) = match command(&root, Some("zh")) {
            ProcessingCommand::AudioPcm { request, config } => (request, config),
            _ => unreachable!(),
        };
        config.ffmpeg = root.join("ffmpeg-test.exe");
        config.ffprobe_path = Some(root.join("ffprobe-test.exe"));
        let original = match kind {
            0 => ProcessingCommand::AudioPcm { request, config },
            1 => ProcessingCommand::AudioSource { request, config },
            _ => ProcessingCommand::NativeAudioSource {
                request,
                config: linewise_bootstrap::native_audio::NativeAudioConfig {
                    offline_alignment: None,
                    model_path: PathBuf::new(),
                    job_root: root.join("native"),
                },
            },
        };
        let ingress = QueueIngress::from_app(&app);
        let accepted = ingress
            .enqueue(original.clone(), 1, &ProcessControl::default())
            .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&accepted.command.payload).unwrap();
        assert_eq!(payload["semantic_tail_recipe"], "hold_last_group_v1");
        assert_eq!(
            ingress
                .enqueue(original.clone(), 2, &ProcessControl::default())
                .unwrap()
                .command,
            accepted.command
        );
        // Establish a historical missing-tail admission in this private fixture. No worker
        // runs and no original response/unknown request is rewritten.
        let mut old = accepted.command;
        let wire = String::from_utf8(old.payload.clone()).unwrap();
        let field = ",\"semantic_tail_recipe\":\"hold_last_group_v1\"";
        assert_eq!(wire.matches(field).count(), 1);
        old.payload = wire.replacen(field, "", 1).into_bytes();
        old.payload_hash = linewise_core::cachekey::content_hash(&old.payload);
        let connection = rusqlite::Connection::open(root.join("state.sqlite")).unwrap();
        connection
            .execute(
                "UPDATE processing_jobs SET command=?2 WHERE request_id=?1",
                rusqlite::params![old.request_id, serde_json::to_vec(&old).unwrap()],
            )
            .unwrap();
        drop(connection);
        let replay = ingress
            .enqueue(original, 3, &ProcessControl::default())
            .unwrap();
        assert_eq!(
            replay.command, old,
            "old missing field must remain absent for every audio shell"
        );
        assert!(
            serde_json::from_slice::<serde_json::Value>(&replay.command.payload)
                .unwrap()
                .get("semantic_tail_recipe")
                .is_none()
        );
    }
}

#[test]
fn explicit_legacy_v5_audio_retries_without_becoming_the_new_v6_default() {
    let root = root();
    let mut app =
        assemble(defaults::sqlite(root.join("state.sqlite"), Arc::new(SemanticCapable)).unwrap());
    app.replace_services(Arc::new(SemanticCapable), Some(Arc::new(WholeFileOnly)));
    let ingress = QueueIngress::from_app(&app);
    let mut legacy = command(&root, Some("zh"));
    if let ProcessingCommand::AudioPcm { request, .. } = &mut legacy {
        request.preparation.as_mut().unwrap().text_batch_recipe =
            Some(linewise_core::text_batch::BatchTextRecipe::SemanticTextFirstV5);
    }
    let accepted = ingress
        .enqueue(legacy.clone(), 1, &ProcessControl::default())
        .unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&accepted.command.payload).unwrap();
    assert_eq!(
        payload["command"]["audio_pcm"]["request"]["preparation"]["text_batch_recipe"],
        "semantic_text_first_v5"
    );
    if let ProcessingCommand::AudioPcm { request, .. } = &mut legacy {
        request.preparation.as_mut().unwrap().text_batch_recipe = None;
    }
    let replay = ingress
        .enqueue(legacy, 2, &ProcessControl::default())
        .unwrap();
    assert_eq!(accepted.command, replay.command);
}
