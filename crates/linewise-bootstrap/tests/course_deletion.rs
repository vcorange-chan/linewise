#![cfg(all(feature = "factory-media", feature = "factory-sqlite"))]
//! Controlled App/runtime behavior over actual private SQLite. No player/model.
use linewise_app::{playback::PlaybackIntent, preparation::PrepareCourseRequest};
use linewise_bootstrap::{
    assemble, defaults, processing_api, processing_queue::ProcessingCommand,
    processing_runtime::ProcessingRuntime,
};
use linewise_core::{
    cachekey::content_hash,
    execution::{Material, MediaAssets},
    mute::{MuteSpans, ProcessedAudioContract},
    ports::MaterialRepo,
    Subtitle, SubtitleCue,
};
use linewise_media::process::ProcessControl;
use linewise_providers::transport::UnconfiguredProvider;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

fn material(label: &str) -> Material {
    let raw = Subtitle {
        lang: "en".into(),
        cues: vec![SubtitleCue {
            id: 0,
            start_ms: 100,
            end_ms: 900,
            end_estimated: false,
            text: format!("{label} sentence."),
            words: vec![],
        }],
    };
    Material {
        material_id: content_hash(label.as_bytes()),
        source_hash: content_hash(label.as_bytes()),
        processing_fingerprint: content_hash(b"controlled course"),
        sentences: linewise_core::segment_cues(&raw.cues, &[vec![0]]).unwrap(),
        raw: raw.clone(),
        linear: raw,
    }
}
struct Fixture {
    runtime: ProcessingRuntime,
    materials: Arc<dyn MaterialRepo>,
    target: Material,
    other: Material,
    media: MediaAssets,
    original: PathBuf,
    database: PathBuf,
}
fn fixture() -> Fixture {
    let root = std::env::temp_dir().join(format!(
        "linewise-course-api-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let database = root.join("state.sqlite");
    let wiring = defaults::sqlite(&database, Arc::new(UnconfiguredProvider)).unwrap();
    let materials = wiring.stores.materials.clone();
    let target = material("Target");
    let other = material("Other");
    materials.put(&target).unwrap();
    materials.put(&other).unwrap();
    let original = root.join("borrowed-original.wav");
    std::fs::write(&original, b"original outside app-owned job directories").unwrap();
    let media = MediaAssets {
        material_id: target.material_id.clone(),
        raw_audio_path: original.to_string_lossy().into(),
        clean_audio_path: original.to_string_lossy().into(),
        source_media_path: None,
        rendered_sha256: content_hash(b"controlled pcm"),
        contract: ProcessedAudioContract {
            source_pcm_samples: 16_000,
            rendered_pcm_samples: 16_000,
            sample_rate_hz: 16_000,
            mute_spans: MuteSpans::default(),
        },
        acoustic_boundaries: None,
        acoustic_media_identity: None,
    };
    materials.save_media_assets(&media).unwrap();
    let runtime = ProcessingRuntime::start(assemble(wiring), "course-remove-api".into()).unwrap();
    Fixture {
        runtime,
        materials,
        target,
        other,
        media,
        original,
        database,
    }
}
fn remove_request(id: &str, material: &str) -> Value {
    json!({"remove_course":{"request_id":id,"material_id":material,"now_ms":100}})
}
fn invoke(
    handle: &linewise_bootstrap::processing_runtime::ProcessingHandle,
    request: &Value,
) -> Result<Value, String> {
    serde_json::from_str(
        &processing_api::command(handle, &request.to_string())?
            .ok_or("shared command not recognized")?,
    )
    .map_err(|error| error.to_string())
}
#[test]
fn shared_removal_does_not_wait_for_app_and_old_replay_preserves_new_playback() {
    let mut f = fixture();
    let handle = f.runtime.handle();
    let held = futures::executor::block_on(handle.lock_app()).unwrap();
    let playing = held
        .playback(&f.target.material_id, PlaybackIntent::Play {})
        .unwrap();
    assert!(playing.playing);
    let reader = held.playback_reader();
    let request = remove_request(
        "019a0000-0000-7000-8000-000000009101",
        &f.target.material_id,
    );
    let removal = invoke(&handle, &request).unwrap();
    assert_eq!(removal["effect"], "deleted_local");
    assert_eq!(removal["replayed"], false);
    assert_eq!(removal["cleanup_pending"], 0);
    assert!(!removal.to_string().contains("borrowed-original.wav"));
    assert!(f.materials.get(&f.target.material_id).unwrap().is_none());
    assert!(f.materials.get(&f.other.material_id).unwrap().is_some());
    let late = reader
        .command_if_cached(
            &f.target.material_id,
            PlaybackIntent::Clock {
                position_ms: 500,
                generation: playing.generation,
            },
        )
        .unwrap()
        .unwrap();
    assert!(!late.playing);
    assert!(reader
        .command_if_cached(&f.target.material_id, PlaybackIntent::Play {})
        .unwrap()
        .is_none());
    assert!(held
        .playback(&f.target.material_id, PlaybackIntent::Play {})
        .is_err());
    assert!(f.original.is_file());
    // Simulate an independently authorized new import using the normal store port.
    // Storage's UUID reimport semantics are separately covered by course_deletion.
    f.materials.put(&f.target).unwrap();
    f.materials.save_media_assets(&f.media).unwrap();
    let fresh = held
        .playback(&f.target.material_id, PlaybackIntent::Play {})
        .unwrap();
    assert!(fresh.playing);
    let replay = invoke(&handle, &request).unwrap();
    assert_eq!(replay["replayed"], true);
    let after = reader
        .command_if_cached(&f.target.material_id, PlaybackIntent::Snapshot {})
        .unwrap()
        .unwrap();
    assert!(after.playing);
    assert_eq!(after.generation, fresh.generation);
    drop(held);
    f.runtime.shutdown().unwrap();
    let wiring = defaults::sqlite(&f.database, Arc::new(UnconfiguredProvider)).unwrap();
    let mut cold = ProcessingRuntime::start(assemble(wiring), "course-remove-cold".into()).unwrap();
    assert_eq!(invoke(&cold.handle(), &request).unwrap()["replayed"], true);
    let held = futures::executor::block_on(cold.handle().lock_app()).unwrap();
    assert_eq!(held.library().unwrap().len(), 2);
    drop(held);
    cold.shutdown().unwrap();
}
#[test]
fn typed_prepare_blocks_removal_without_invalidating_course_or_running_a_service() {
    let mut f = fixture();
    let handle = f.runtime.handle();
    let held = futures::executor::block_on(handle.lock_app()).unwrap();
    let playing = held
        .playback(&f.target.material_id, PlaybackIntent::Play {})
        .unwrap();
    let job_id = "019a0000-0000-7000-8000-000000009110";
    handle
        .enqueue(
            ProcessingCommand::Prepare {
                translation_recipe: None,
                request: PrepareCourseRequest {
                    text_batch_recipe: None,
                    batch_review: None,
                    request_id: job_id.into(),
                    material_id: f.target.material_id.clone(),
                    target_language: "zh".into(),
                },
            },
            100,
            &ProcessControl::default(),
        )
        .unwrap();
    let result = invoke(
        &handle,
        &remove_request(
            "019a0000-0000-7000-8000-000000009111",
            &f.target.material_id,
        ),
    );
    assert!(result.is_err());
    assert!(f.materials.get(&f.target.material_id).unwrap().is_some());
    let snapshot = held
        .playback_reader()
        .command_if_cached(&f.target.material_id, PlaybackIntent::Snapshot {})
        .unwrap()
        .unwrap();
    assert!(snapshot.playing);
    assert_eq!(snapshot.generation, playing.generation);
    let pending = handle.get(job_id).unwrap().unwrap();
    handle.cancel(job_id, pending.revision).unwrap();
    drop(held);
    assert_eq!(
        futures::executor::block_on(handle.wait(job_id))
            .unwrap()
            .state,
        linewise_core::TaskLifecycle::Cancelled
    );
    let removed = invoke(
        &handle,
        &remove_request(
            "019a0000-0000-7000-8000-000000009112",
            &f.target.material_id,
        ),
    )
    .unwrap();
    assert_eq!(removed["effect"], "deleted_local");
    assert!(removed["retired_request_ids"]
        .as_array()
        .unwrap()
        .iter()
        .any(|id| id == job_id));
    f.runtime.shutdown().unwrap();
}
#[test]
fn direct_app_workspace_entry_shares_removal_and_rejects_client_retention_assertions() {
    let mut f = fixture();
    let handle = f.runtime.handle();
    let held = futures::executor::block_on(handle.lock_app()).unwrap();
    let request = remove_request(
        "019a0000-0000-7000-8000-000000009120",
        &f.target.material_id,
    );
    let removed: Value =
        serde_json::from_str(&held.workspace_command(&request.to_string()).unwrap()).unwrap();
    assert_eq!(removed["effect"], "deleted_local");
    assert_eq!(held.library().unwrap().len(), 1);
    assert_eq!(invoke(&handle, &request).unwrap()["replayed"], true);
    let mut bad = remove_request("019a0000-0000-7000-8000-000000009121", &f.other.material_id);
    bad["remove_course"]["delete_server_content"] = true.into();
    assert!(invoke(&handle, &bad).is_err());
    assert!(held.workspace_command(&bad.to_string()).is_err());
    assert!(f.materials.get(&f.other.material_id).unwrap().is_some());
    drop(held);
    f.runtime.shutdown().unwrap();
}
