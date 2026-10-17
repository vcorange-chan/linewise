#![cfg(feature = "factory-media")]
use linewise_app::playback::PlaybackIntent;
use linewise_bootstrap::{assemble, media, WiringSpec};
use linewise_core::{
    execution::Material,
    playback::{AudioTrack, PlaybackMode},
    Subtitle, SubtitleCue,
};
use linewise_providers::transport::UnconfiguredProvider;
use linewise_storage::SqliteStores;
use std::{io::Write, sync::Arc};
#[test]
fn owned_audio_render_and_shared_playback_survive_external_file_removal() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/media-learning")
        .join(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                .to_string(),
        );
    std::fs::create_dir_all(&root).unwrap();
    let source = root.join("chosen.wav");
    let bytes = 64000u32;
    let rate = 16000u32;
    let mut file = std::fs::File::create(&source).unwrap();
    for part in [
        b"RIFF".as_slice(),
        &(bytes + 36).to_le_bytes(),
        b"WAVEfmt ",
        &16u32.to_le_bytes(),
        &1u16.to_le_bytes(),
        &1u16.to_le_bytes(),
        &rate.to_le_bytes(),
        &(rate * 2).to_le_bytes(),
        &2u16.to_le_bytes(),
        &16u16.to_le_bytes(),
        b"data",
        &bytes.to_le_bytes(),
    ] {
        file.write_all(part).unwrap();
    }
    file.write_all(&vec![4; bytes as usize]).unwrap();
    drop(file);
    let stores = SqliteStores::open(root.join("state.sqlite")).unwrap();
    let raw = Subtitle {
        lang: "en".into(),
        cues: vec![SubtitleCue {
            id: 1,
            start_ms: 0,
            end_ms: 2000,
            end_estimated: false,
            text: "hello world".into(),
            words: vec![],
        }],
    };
    stores
        .materials
        .put(&Material {
            material_id: "c".into(),
            source_hash: "s".into(),
            processing_fingerprint: "p".into(),
            sentences: linewise_core::segment_cues(&raw.cues, &[vec![0]]).unwrap(),
            raw: raw.clone(),
            linear: raw,
        })
        .unwrap();
    let app = assemble(WiringSpec {
        stores,
        provider: Arc::new(UnconfiguredProvider),
    });
    let request = || media::AttachAudioRequest {
        request_id: "019a0000-0000-7000-8000-000000000021".into(),
        material_id: "c".into(),
        source_path: Some(source.to_string_lossy().into_owned()),
        workspace_dir: root.to_string_lossy().into_owned(),
        ffmpeg_path: None,
        ffprobe_path: None,
        source_media_path: None,
    };
    assert!(app
        .playback("c", PlaybackIntent::Snapshot {})
        .unwrap()
        .audio_path
        .is_none());
    let clock = app.playback_reader();
    let assets = media::attach_audio_request(&app, request(), 100).unwrap();
    assert!(clock
        .command_if_cached("c", PlaybackIntent::Snapshot {})
        .unwrap()
        .is_none());
    assert!(app
        .playback("c", PlaybackIntent::Snapshot {})
        .unwrap()
        .audio_path
        .is_some());
    assert_eq!(assets.contract.source_pcm_samples, 32000);
    assert!(assets.contract.verify_length_unchanged());
    std::fs::remove_file(&source).unwrap();
    assert_eq!(
        media::attach_audio_request(&app, request(), 101).unwrap(),
        assets
    );
    assert!(std::path::Path::new(&assets.raw_audio_path).is_file());
    let play = app.playback("c", PlaybackIntent::Play {}).unwrap();
    assert!(play.playing);
    assert_eq!(play.audio_track, AudioTrack::Raw);
    app.playback("c", PlaybackIntent::Tick { position_ms: 100 })
        .unwrap();
    let deferred = app
        .playback(
            "c",
            PlaybackIntent::Mode {
                mode: PlaybackMode::Intensive,
            },
        )
        .unwrap();
    assert_eq!(deferred.audio_track, AudioTrack::Raw);
    let paused = clock
        .command_if_cached("c", PlaybackIntent::Tick { position_ms: 2001 })
        .unwrap()
        .unwrap();
    assert!(!paused.playing);
    assert_eq!(paused.audio_track, AudioTrack::Clean);
    assert_eq!(
        paused.audio_path.as_deref(),
        Some(assets.clean_audio_path.as_str())
    );
    app.playback("c", PlaybackIntent::Play {}).unwrap();
    app.invalidate_playback("c").unwrap();
    let stopped = clock
        .command_if_cached("c", PlaybackIntent::Tick { position_ms: 1500 })
        .unwrap()
        .unwrap();
    assert!(!stopped.playing);
    // Snapshot must reload newly attached/rebuilt assets rather than perpetually
    // returning the paused pre-attachment cache (which may have no audio path).
    assert!(clock
        .command_if_cached("c", PlaybackIntent::Snapshot {})
        .unwrap()
        .is_none());
    assert!(clock
        .command_if_cached("c", PlaybackIntent::Play {})
        .unwrap()
        .is_none());
    assert!(app.playback("c", PlaybackIntent::Play {}).unwrap().playing);
}
