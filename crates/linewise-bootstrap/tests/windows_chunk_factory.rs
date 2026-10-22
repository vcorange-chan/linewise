#![cfg(all(windows, feature = "factory-media", feature = "factory-sqlite"))]
#[path = "common/asr_fixture.rs"]
mod fixture;
use fixture::{encode, Fixture};
use linewise_app::{audio_import::LocalAsrRequest, executor, App};
use linewise_bootstrap::{
    asr_chunk_stage::ChunkManifestResponse,
    speech::{whisper_provider, WhisperConfig},
    windows_chunk_factory::provider,
};
use linewise_core::{cachekey::content_hash, Subtitle};
use linewise_providers::{transport::UnconfiguredProvider, ProviderError};
use std::sync::Arc;
fn context(
    f: &Fixture,
) -> (
    App,
    linewise_core::processing_queue::ProcessingJob,
    WhisperConfig,
    Vec<u8>,
) {
    let app = App::new(
        linewise_storage::SqliteStores::open(&f.path).unwrap(),
        Arc::new(UnconfiguredProvider),
    );
    let job = f.stores.queue.get(&f.key.request_id).unwrap().unwrap();
    let root = f.path.with_extension("missing-runtime");
    let config = WhisperConfig {
        offline_alignment: None,
        runtime: None,
        executable: root.join("Scripts/whisper.exe"),
        ffmpeg: root.join("ffmpeg.exe"),
        ffprobe_path: None,
        model_dir: root.join("models"),
        model: "small".into(),
        job_root: root.join("jobs"),
    };
    let request = serde_json::to_vec(&LocalAsrRequest {
        operation: "transcribe_audio".into(),
        audio_path: root.join("missing-pcm.wav").to_str().unwrap().into(),
        source_hash: f.plan.source_pcm_hash.clone(),
        language: f.plan.language.clone(),
    })
    .unwrap();
    (app, job, config, request)
}
#[test]
fn construction_is_zero_io_and_same_identity_and_missing_environment_has_no_intent() {
    let f = Fixture::new();
    let (app, job, config, request) = context(&f);
    let p = provider(&app, &job, &config).unwrap();
    assert_eq!(
        p.identity(),
        whisper_provider(config.clone()).unwrap().identity()
    );
    assert!(!config.job_root.exists());
    let task = content_hash(b"fresh-with-no-runtime");
    assert!(futures::executor::block_on(executor::execute::<Subtitle>(
        &*f.stores.checkpoints,
        &*p,
        &task,
        &request
    ))
    .is_err());
    assert!(f.stores.checkpoints.latest(&task).unwrap().is_none());
    assert!(f
        .stores
        .checkpoints
        .dispatch_audit(&task)
        .unwrap()
        .is_empty());
    assert!(matches!(
        futures::executor::block_on(p.send(&task, &request)),
        Err(ProviderError::Ambiguous { .. })
    ));
    assert!(!config.job_root.exists());
}
#[test]
fn complete_manifest_decode_uses_only_saved_journal_with_no_model_python_or_source() {
    let f = Fixture::with_language("en-US");
    let c = f.coordinator();
    let mut state = c.restore(&f.plan.id().unwrap()).unwrap();
    while let Some(window) = state.next_window().unwrap() {
        c.preserve_and_accept(&f.key, &mut state, &window, &encode(f.wire(window.index)))
            .unwrap();
    }
    let manifest = c.finish(&f.key, &state).unwrap();
    let raw = ChunkManifestResponse::encode(manifest).unwrap();
    let (app, job, config, request) = context(&f);
    let p = provider(&app, &job, &config).unwrap();
    let decoded = p.decode_response_for(&request, &raw).unwrap();
    let subtitle: Subtitle = serde_json::from_slice(&decoded).unwrap();
    assert_eq!(subtitle.lang, "en-US");
    assert_eq!(subtitle.cues.len(), 3);
    assert!(!config.job_root.exists());
    // Complete bytes do not certify that the original native domain stopped.
    let response =
        futures::executor::block_on(p.continue_local_chunks(&f.plan.parent_task_id, &request))
            .unwrap();
    assert!(matches!(response, Err(ProviderError::Ambiguous { .. })));
    let mut changed: LocalAsrRequest = serde_json::from_slice(&request).unwrap();
    changed.source_hash = content_hash(b"changed");
    assert!(p
        .decode_response_for(&serde_json::to_vec(&changed).unwrap(), &raw)
        .is_err());
}
#[test]
fn legacy_whisper_raw_keeps_original_decoder_without_runtime_probe() {
    let f = Fixture::new();
    let (app, job, config, request) = context(&f);
    let p = provider(&app, &job, &config).unwrap();
    let mut request: LocalAsrRequest = serde_json::from_slice(&request).unwrap();
    let pcm = f.path.with_extension("legacy-pcm");
    std::fs::write(&pcm, b"pcm").unwrap();
    request.audio_path = pcm.to_str().unwrap().into();
    let raw=br#"{"language":"en","segments":[{"start":0,"end":0.5,"text":"old","words":[{"word":"old","start":0,"end":0.5,"probability":0.95}]}]}"#;
    let decoded = p
        .decode_response_for(&serde_json::to_vec(&request).unwrap(), raw)
        .unwrap();
    let subtitle: Subtitle = serde_json::from_slice(&decoded).unwrap();
    assert_eq!(subtitle.cues[0].text, "old");
    assert!(!config.job_root.exists());
    assert!(p
        .decode_response_for(
            &serde_json::to_vec(&request).unwrap(),
            br#"{"format":"unknown","segments":[]}"#
        )
        .is_err());
}

#[test]
fn legacy_incomplete_chunks_do_not_silently_switch_to_native_recipe() {
    let f = Fixture::new();
    let (app, job, config, request) = context(&f);
    let old = provider(&app, &job, &config).unwrap();
    let outcome =
        futures::executor::block_on(old.continue_local_chunks(&f.plan.parent_task_id, &request))
            .unwrap();
    assert!(matches!(outcome, Err(ProviderError::NotSent { .. })));
    assert!(!config.job_root.exists());
    let mut native = config;
    native.runtime = Some(linewise_bootstrap::speech::WhisperRuntime::WhisperCppV1);
    native.model = "ggml-base-q5_1.bin".into();
    let fresh = provider(&app, &job, &native).unwrap();
    assert!(fresh.identity().starts_with("local-whisper-cpp-v1:"));
    assert_ne!(old.identity(), fresh.identity());
    // Saved completed raw still uses its original journal/decoder. A new runtime
    // is not an authorization to reinterpret or send an old incomplete plan.
    assert!(!native.job_root.exists());
}
