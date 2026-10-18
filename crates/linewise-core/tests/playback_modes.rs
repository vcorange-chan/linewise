use linewise_core::playback::{AudioTrack, PlaybackBookmark, PlaybackMode, PlaybackState};

#[test]
fn mode_is_immediate_and_keeps_position_play_state_and_explicit_ab() {
    let bounds = [(0, 1000), (1000, 2000), (2000, 3000)];
    for playing in [false, true] {
        let mut state = PlaybackState::new();
        state.select(1, 1000);
        state.position_ms = 1300;
        state.playing = playing;
        state.set_loop(Some((1200, 1800)), 1000, 2000).unwrap();
        for mode in [PlaybackMode::Intensive, PlaybackMode::Continuous] {
            state.set_mode(mode, 1000, 2000);
            assert_eq!(state.mode, mode);
            assert_eq!(state.pending_mode, None);
            assert_eq!(state.track(), AudioTrack::Clean);
            assert_eq!(state.sentence_index, 1);
            assert_eq!(state.position_ms, 1300);
            assert_eq!(state.playing, playing);
            assert_eq!(state.loop_ab, Some((1200, 1800)));
            assert_eq!(state.play_until_ms(&bounds), Some(1800));
        }
        state.set_loop(None, 1000, 2000).unwrap();
        assert_eq!(state.play_until_ms(&bounds), Some(3000));
        state.set_mode(PlaybackMode::Intensive, 1000, 2000);
        assert_eq!(state.play_until_ms(&bounds), Some(2000));
    }
}

#[test]
fn continuous_follows_the_current_sentence_then_intensive_stops_at_its_end() {
    let bounds = [(0, 1000), (1500, 2000), (2100, 3000)];
    let mut state = PlaybackState::new();
    state.playing = true;
    assert_eq!(state.tick(1600, &bounds), None);
    assert_eq!(state.sentence_index, 1);
    state.set_mode(PlaybackMode::Intensive, 1500, 2000);
    assert_eq!(state.mode, PlaybackMode::Intensive);
    assert_eq!(state.position_ms, 1600);
    assert!(state.playing);
    assert_eq!(state.tick(1999, &bounds), None);
    assert!(state.playing);
    assert_eq!(state.tick(2001, &bounds), None);
    assert!(!state.playing);
    assert_eq!(state.position_ms, 2000);
    assert_eq!(state.sentence_index, 1);
}

#[test]
fn old_pending_bookmark_restores_latest_intent_without_a_deferred_switch() {
    let bookmark: PlaybackBookmark = serde_json::from_value(serde_json::json!({
        "material_id":"course", "sentence_id":"sentence-2", "position_ms":1650,
        "mode":"intensive", "pending_mode":"continuous", "rate":1.25, "updated_at":5
    }))
    .unwrap();
    let mut state = PlaybackState::new();
    state.restore(&bookmark, 1, 1500, 2000).unwrap();
    assert_eq!(state.mode, PlaybackMode::Continuous);
    assert_eq!(state.pending_mode, None);
    assert_eq!(state.track(), AudioTrack::Clean);
    assert_eq!(state.position_ms, 1650);
    assert_eq!(state.rate, 1.25);
    assert!(!state.playing);
}
