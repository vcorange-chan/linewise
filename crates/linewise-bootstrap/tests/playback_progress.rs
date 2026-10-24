use linewise_app::playback::{PlaybackIntent, SavePlaybackRequest};
use linewise_bootstrap::{assemble, WiringSpec};
use linewise_core::{execution::Material, playback::PlaybackMode, Subtitle, SubtitleCue};
use linewise_providers::transport::UnconfiguredProvider;
use linewise_storage::SqliteStores;
use std::sync::Arc;

#[test]
fn bookmark_restores_paused_and_replays_without_overwriting_later_progress() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/playback-progress")
        .join(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                .to_string(),
        );
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("state.sqlite");
    let stores = SqliteStores::open(&path).unwrap();
    let learning = stores.learning.clone();
    let raw = Subtitle {
        lang: "en".into(),
        cues: (0..2)
            .map(|id| SubtitleCue {
                id,
                start_ms: id * 2000,
                end_ms: (id + 1) * 2000,
                end_estimated: false,
                text: "hello world".into(),
                words: vec![],
            })
            .collect(),
    };
    let material = Material {
        material_id: "c".into(),
        source_hash: "s".into(),
        processing_fingerprint: "p".into(),
        sentences: linewise_core::segment_cues(&raw.cues, &[vec![0], vec![1]]).unwrap(),
        raw: raw.clone(),
        linear: raw,
    };
    let ids = material.sentence_ids();
    stores.materials.put(&material).unwrap();
    let app = assemble(WiringSpec {
        stores,
        provider: Arc::new(UnconfiguredProvider),
    });
    assert!(
        !app.playback("c", PlaybackIntent::Snapshot {})
            .unwrap()
            .progress_dirty
    );
    assert!(
        app.playback(
            "c",
            PlaybackIntent::Select {
                sentence_id: ids[1].clone()
            }
        )
        .unwrap()
        .progress_dirty
    );
    assert!(
        app.playback("c", PlaybackIntent::Rate { rate: 1.25 })
            .unwrap()
            .progress_dirty
    );
    app.playback(
        "c",
        PlaybackIntent::Mode {
            mode: PlaybackMode::Intensive,
        },
    )
    .unwrap();
    let position = app
        .playback("c", PlaybackIntent::Tick { position_ms: 2750 })
        .unwrap();
    assert!(!position.progress_dirty);
    let request = SavePlaybackRequest {
        request_id: "019a0000-0000-7000-8000-000000000301".into(),
        material_id: "c".into(),
        sentence_id: position.sentence_id,
        position_ms: position.position_ms,
        mode: position.mode,
        pending_mode: Some(PlaybackMode::Continuous),
        rate: position.rate,
        now_ms: 200,
    };
    let first = app.save_playback(request.clone()).unwrap();
    assert_eq!(first.position_ms, 2750);
    assert_eq!(first.mode, PlaybackMode::Continuous);
    assert_eq!(first.pending_mode, None);
    let older = SavePlaybackRequest {
        request_id: "019a0000-0000-7000-8000-000000000302".into(),
        position_ms: 2200,
        now_ms: 199,
        ..request.clone()
    };
    assert_eq!(app.save_playback(older).unwrap(), first);
    let newer = SavePlaybackRequest {
        request_id: "019a0000-0000-7000-8000-000000000303".into(),
        position_ms: 2799,
        now_ms: 201,
        ..request.clone()
    };
    let latest = app.save_playback(newer.clone()).unwrap();
    assert_eq!(app.save_playback(request.clone()).unwrap(), first);
    assert_eq!(learning.bookmark("c").unwrap(), Some(latest.clone()));
    assert!(app
        .save_playback(SavePlaybackRequest {
            position_ms: 2300,
            ..request.clone()
        })
        .is_err());
    let failing = SavePlaybackRequest {
        request_id: "019a0000-0000-7000-8000-000000000304".into(),
        position_ms: 2800,
        now_ms: 202,
        ..request.clone()
    };
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute_batch(&format!("CREATE TRIGGER fail_bookmark BEFORE UPDATE ON idempotency_keys WHEN NEW.key='{}' BEGIN SELECT RAISE(ABORT,'bookmark rollback'); END;",failing.request_id)).unwrap();
    assert!(app.save_playback(failing.clone()).is_err());
    assert_eq!(learning.bookmark("c").unwrap(), Some(latest));
    connection
        .execute_batch("DROP TRIGGER fail_bookmark")
        .unwrap();
    app.save_playback(failing).unwrap();
    assert!(app
        .save_playback(SavePlaybackRequest {
            request_id: "019a0000-0000-7000-8000-000000000305".into(),
            sentence_id: "foreign".into(),
            ..request.clone()
        })
        .is_err());
    assert!(app
        .save_playback(SavePlaybackRequest {
            request_id: "019a0000-0000-7000-8000-000000000306".into(),
            rate: f64::NAN,
            ..request
        })
        .is_err());
    drop(connection);
    drop(learning);
    drop(app);
    let restarted = assemble(WiringSpec {
        stores: SqliteStores::open(&path).unwrap(),
        provider: Arc::new(UnconfiguredProvider),
    });
    let restored = restarted
        .playback("c", PlaybackIntent::Snapshot {})
        .unwrap();
    assert_eq!(restored.sentence_id, ids[1]);
    assert_eq!(restored.position_ms, 2800);
    assert_eq!(restored.mode, PlaybackMode::Continuous);
    assert_eq!(restored.pending_mode, None);
    assert_eq!(restored.rate, 1.25);
    assert!(!restored.playing);
    assert!(!restored.progress_dirty);
    assert_eq!(restarted.save_playback(newer).unwrap().position_ms, 2799);
    assert_eq!(
        restarted
            .playback("c", PlaybackIntent::Snapshot {})
            .unwrap()
            .position_ms,
        2800
    );
}
#[test]
fn precise_seek_gap_bookmark_survives_cold_reopen_without_snapping_to_sentence() {
    use linewise_core::{
        cachekey::content_hash,
        execution::MediaAssets,
        mute::{MuteSpans, ProcessedAudioContract},
    };
    let path = std::env::temp_dir().join(format!(
        "linewise-seek-bookmark-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let stores = SqliteStores::open(&path).unwrap();
    let raw = Subtitle {
        lang: "en".into(),
        cues: vec![
            SubtitleCue {
                id: 0,
                start_ms: 100,
                end_ms: 1000,
                end_estimated: false,
                text: "First complete sentence.".into(),
                words: vec![],
            },
            SubtitleCue {
                id: 1,
                start_ms: 1500,
                end_ms: 2000,
                end_estimated: false,
                text: "Second complete sentence.".into(),
                words: vec![],
            },
        ],
    };
    let material = Material {
        material_id: "seek-course".into(),
        source_hash: "source".into(),
        processing_fingerprint: "recipe".into(),
        sentences: linewise_core::segment_cues(&raw.cues, &[vec![0], vec![1]]).unwrap(),
        raw: raw.clone(),
        linear: raw,
    };
    stores.materials.put(&material).unwrap();
    stores
        .materials
        .save_media_assets(&MediaAssets {
            acoustic_media_identity: None,
            acoustic_boundaries: None,
            source_media_path: None,
            material_id: material.material_id.clone(),
            raw_audio_path: "raw.wav".into(),
            clean_audio_path: "raw.wav".into(),
            rendered_sha256: content_hash(b"pcm"),
            contract: ProcessedAudioContract {
                source_pcm_samples: 48000,
                rendered_pcm_samples: 48000,
                sample_rate_hz: 16000,
                mute_spans: MuteSpans::default(),
            },
        })
        .unwrap();
    let app = assemble(WiringSpec {
        stores,
        provider: Arc::new(UnconfiguredProvider),
    });
    let view = app
        .playback(
            &material.material_id,
            PlaybackIntent::Seek { position_ms: 1234 },
        )
        .unwrap();
    assert!(!view.playing);
    assert!(!view.position_in_sentence);
    assert_eq!(view.sentence_index, 1);
    let saved = app
        .save_playback(SavePlaybackRequest {
            request_id: "019a0000-0000-7000-8000-000000009901".into(),
            material_id: material.material_id.clone(),
            sentence_id: view.sentence_id,
            position_ms: view.position_ms,
            mode: PlaybackMode::Intensive,
            pending_mode: None,
            rate: 1.0,
            now_ms: 100,
        })
        .unwrap();
    assert_eq!(saved.position_ms, 1234);
    drop(app);
    let cold = assemble(WiringSpec {
        stores: SqliteStores::open(&path).unwrap(),
        provider: Arc::new(UnconfiguredProvider),
    });
    let restored = cold
        .playback(&material.material_id, PlaybackIntent::Snapshot {})
        .unwrap();
    assert_eq!(restored.position_ms, 1234);
    assert_eq!(restored.sentence_index, 1);
    assert!(!restored.position_in_sentence);
    assert_eq!(restored.mode, PlaybackMode::Intensive);
    assert!(!restored.playing);
}
