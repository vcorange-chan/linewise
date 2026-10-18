#![cfg(feature = "factory-media")]
use linewise_app::playback::{PlaybackIntent, PlaybackView};
use linewise_bootstrap::{assemble, media, WiringSpec};
use linewise_core::{execution::Material, playback::PlaybackMode, Subtitle, SubtitleCue};
use linewise_providers::transport::UnconfiguredProvider;
use linewise_storage::SqliteStores;
use std::{path::Path, sync::Arc};

fn pcm(path: &Path) {
    let mut bytes = Vec::new();
    for part in [
        b"RIFF".as_slice(),
        &64036u32.to_le_bytes(),
        b"WAVEfmt ",
        &16u32.to_le_bytes(),
        &1u16.to_le_bytes(),
        &1u16.to_le_bytes(),
        &16000u32.to_le_bytes(),
        &32000u32.to_le_bytes(),
        &2u16.to_le_bytes(),
        &16u16.to_le_bytes(),
        b"data",
        &64000u32.to_le_bytes(),
    ] {
        bytes.extend(part);
    }
    bytes.resize(64044, 0);
    std::fs::write(path, bytes).unwrap();
}
fn app(first_end: u64) -> linewise_app::App {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/playback-ranges")
        .join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    std::fs::create_dir_all(&root).unwrap();
    let stores = SqliteStores::open(root.join("state.sqlite")).unwrap();
    let raw = Subtitle {
        lang: "en".into(),
        cues: [(0, first_end), (1500, 2000)]
            .into_iter()
            .enumerate()
            .map(|(id, (start_ms, end_ms))| SubtitleCue {
                id: id as u64,
                start_ms,
                end_ms,
                end_estimated: false,
                text: format!("sentence {id}"),
                words: vec![],
            })
            .collect(),
    };
    stores
        .materials
        .put(&Material {
            material_id: "c".into(),
            source_hash: "s".into(),
            processing_fingerprint: "p".into(),
            sentences: linewise_core::segment_cues(&raw.cues, &[vec![0], vec![1]]).unwrap(),
            raw: raw.clone(),
            linear: raw,
        })
        .unwrap();
    let app = assemble(WiringSpec {
        stores,
        provider: Arc::new(UnconfiguredProvider),
    });
    let source = root.join("input.wav");
    pcm(&source);
    media::attach_audio_request(
        &app,
        media::AttachAudioRequest {
            request_id: "019a0000-0000-7000-8000-000000000810".into(),
            material_id: "c".into(),
            source_path: Some(source.to_string_lossy().into_owned()),
            workspace_dir: root.to_string_lossy().into_owned(),
            ffmpeg_path: None,
            ffprobe_path: None,
            source_media_path: None,
        },
        100,
    )
    .unwrap();
    app
}
fn ended(view: &PlaybackView) -> PlaybackIntent {
    PlaybackIntent::Ended {
        generation: view.generation,
        play_until_ms: view.play_until_ms.unwrap(),
    }
}
#[test]
fn native_eof_without_a_final_clock_tick_stops_the_immediate_mode_once() {
    let app = app(1000);
    let raw = app.playback("c", PlaybackIntent::Play {}).unwrap();
    assert_eq!(raw.play_until_ms, Some(2000));
    let clock = app
        .playback(
            "c",
            PlaybackIntent::Clock {
                generation: raw.generation,
                position_ms: 100,
            },
        )
        .unwrap();
    assert_eq!(clock.generation, raw.generation);
    let deferred = app
        .playback(
            "c",
            PlaybackIntent::Mode {
                mode: PlaybackMode::Intensive,
            },
        )
        .unwrap();
    assert_eq!(deferred.play_until_ms, Some(1000));
    assert_ne!(deferred.generation, raw.generation);
    let stale = app.playback("c", ended(&raw)).unwrap();
    assert!(stale.playing && !stale.progress_dirty);
    assert_eq!(stale.position_ms, 100);
    let stale_clock = app
        .playback(
            "c",
            PlaybackIntent::Clock {
                generation: raw.generation,
                position_ms: 2000,
            },
        )
        .unwrap();
    assert_eq!(stale_clock.position_ms, 100);
    let wrong_limit = app
        .playback(
            "c",
            PlaybackIntent::Ended {
                generation: deferred.generation,
                play_until_ms: 2000,
            },
        )
        .unwrap();
    assert!(wrong_limit.playing && !wrong_limit.progress_dirty);
    let paused = app.playback("c", ended(&deferred)).unwrap();
    assert!(!paused.playing && paused.progress_dirty);
    assert_eq!(paused.position_ms, 1000);
    assert_eq!(paused.mode, PlaybackMode::Intensive);
    let duplicate = app.playback("c", ended(&deferred)).unwrap();
    assert!(!duplicate.progress_dirty);
    assert_eq!(duplicate.generation, paused.generation);
    let replay = app.playback("c", PlaybackIntent::Play {}).unwrap();
    assert_eq!(replay.seek_ms, Some(0));
    let stale = app.playback("c", ended(&deferred)).unwrap();
    assert!(stale.playing);
    assert_eq!(stale.generation, replay.generation);
}
#[test]
fn ab_eof_rearms_each_loop_and_continuous_transition_keeps_the_original_gap() {
    let app = app(1000);
    app.playback(
        "c",
        PlaybackIntent::Mode {
            mode: PlaybackMode::Intensive,
        },
    )
    .unwrap();
    app.playback(
        "c",
        PlaybackIntent::Loop {
            start_ms: Some(200),
            end_ms: Some(400),
        },
    )
    .unwrap();
    let play = app.playback("c", PlaybackIntent::Play {}).unwrap();
    assert_eq!(play.play_until_ms, Some(400));
    let looped = app.playback("c", ended(&play)).unwrap();
    assert!(looped.playing);
    assert_eq!(looped.seek_ms, Some(200));
    assert_ne!(looped.generation, play.generation);
    let duplicate = app.playback("c", ended(&play)).unwrap();
    assert_eq!(duplicate.seek_ms, None);
    assert_eq!(duplicate.generation, looped.generation);
    let switched = app
        .playback(
            "c",
            PlaybackIntent::Mode {
                mode: PlaybackMode::Continuous,
            },
        )
        .unwrap();
    assert!(switched.playing);
    assert_eq!(switched.position_ms, 200);
    assert_eq!(switched.play_until_ms, Some(400));
    assert_eq!(switched.seek_ms, None);
    let still_looping = app.playback("c", ended(&switched)).unwrap();
    assert!(still_looping.playing);
    assert_eq!(still_looping.seek_ms, Some(200));
    app.playback(
        "c",
        PlaybackIntent::Loop {
            start_ms: None,
            end_ms: None,
        },
    )
    .unwrap();
    let continuous = app
        .playback(
            "c",
            PlaybackIntent::Mode {
                mode: PlaybackMode::Continuous,
            },
        )
        .unwrap();
    assert_eq!(continuous.play_until_ms, Some(2000));
    assert_eq!(continuous.pending_mode, None);
    let old_sentence_end = app
        .playback(
            "c",
            PlaybackIntent::Ended {
                generation: continuous.generation,
                play_until_ms: 1000,
            },
        )
        .unwrap();
    assert!(old_sentence_end.playing);
    assert_eq!(old_sentence_end.position_ms, 200);
    let next = app
        .playback(
            "c",
            PlaybackIntent::Clock {
                generation: continuous.generation,
                position_ms: 1000,
            },
        )
        .unwrap();
    assert!(next.playing);
    assert_eq!(next.sentence_index, 1);
    assert_eq!(next.position_ms, 1000);
    assert_eq!(next.seek_ms, None); // Same stream keeps the 500ms gap without a jump.
    assert_eq!(next.play_until_ms, Some(2000));
    assert_eq!(next.mode, PlaybackMode::Continuous);
    let final_eof = app.playback("c", ended(&next)).unwrap();
    assert!(!final_eof.playing);
    assert_eq!(final_eof.position_ms, 2000);
}
#[test]
fn ultra_short_eof_and_invalidated_cache_do_not_depend_on_progress_polling() {
    let app = app(1);
    app.playback(
        "c",
        PlaybackIntent::Mode {
            mode: PlaybackMode::Intensive,
        },
    )
    .unwrap();
    let play = app.playback("c", PlaybackIntent::Play {}).unwrap();
    assert_eq!(play.play_until_ms, Some(1));
    let eof = app
        .playback_reader()
        .command_if_cached("c", ended(&play))
        .unwrap()
        .unwrap();
    assert!(!eof.playing);
    assert_eq!(eof.position_ms, 1);
    let playing = app.playback("c", PlaybackIntent::Play {}).unwrap();
    app.invalidate_playback("c").unwrap();
    let stopped = app
        .playback_reader()
        .command_if_cached("c", ended(&playing))
        .unwrap()
        .unwrap();
    assert!(!stopped.playing);
    let reloaded = app.playback("c", PlaybackIntent::Snapshot {}).unwrap();
    assert_ne!(reloaded.generation, playing.generation);
    let stale = app.playback("c", ended(&playing)).unwrap();
    assert!(!stale.playing && !stale.progress_dirty);
}

#[test]
fn continuous_final_eof_can_arrive_without_any_intermediate_clock_tick() {
    let app = app(1000);
    let play = app.playback("c", PlaybackIntent::Play {}).unwrap();
    let done = app.playback("c", ended(&play)).unwrap();
    assert!(!done.playing);
    assert_eq!(done.position_ms, 2000);
    assert_eq!(done.sentence_index, 1);
    assert_eq!(done.seek_ms, None);
    assert!(done.progress_dirty);
    let old = app.playback("c", ended(&play)).unwrap();
    assert!(!old.playing && !old.progress_dirty);
}
