use linewise_core::playback::{PlaybackMode, PlaybackState};
const BOUNDS: &[(u64, u64)] = &[(100, 1000), (1500, 2000)];
#[test]
fn seek_preserves_exact_millisecond_and_mode_play_pause_state() {
    for mode in [PlaybackMode::Continuous, PlaybackMode::Intensive] {
        for playing in [false, true] {
            let mut s = PlaybackState::new();
            s.mode = mode;
            s.playing = playing;
            assert_eq!(s.seek(1789, 3000, BOUNDS).unwrap(), 1789);
            assert_eq!(s.position_ms, 1789);
            assert_eq!(s.sentence_index, 1);
            assert!(s.position_in_sentence(BOUNDS));
            assert_eq!(s.mode, mode);
            assert_eq!(s.playing, playing);
        }
    }
}
#[test]
fn seek_gaps_and_intro_keep_time_and_mark_no_sentence_membership() {
    for (position, index) in [(0, 0), (50, 0), (1000, 1), (1301, 1), (2000, 1), (2501, 1)] {
        let mut s = PlaybackState::new();
        s.seek(position, 3000, BOUNDS).unwrap();
        assert_eq!(s.position_ms, position);
        assert_eq!(s.sentence_index, index);
        assert!(!s.position_in_sentence(BOUNDS));
    }
}
#[test]
fn seek_into_sentence_preserves_its_tail_limit_and_gap_waits_for_next_sentence() {
    let mut s = PlaybackState::new();
    s.mode = PlaybackMode::Intensive;
    s.playing = true;
    s.seek(500, 3000, BOUNDS).unwrap();
    assert_eq!(s.play_until_ms_with_duration(BOUNDS, 3000), Some(1000));
    s.tick_with_duration(1001, BOUNDS, 3000);
    assert!(!s.playing);
    assert_eq!(s.position_ms, 1000);
    s.playing = true;
    s.seek(1250, 3000, BOUNDS).unwrap();
    assert_eq!(s.play_until_ms_with_duration(BOUNDS, 3000), Some(2000));
    s.tick_with_duration(1501, BOUNDS, 3000);
    assert!(s.playing);
    s.tick_with_duration(2001, BOUNDS, 3000);
    assert!(!s.playing);
    assert_eq!(s.position_ms, 2000);
}
#[test]
fn seek_outside_ab_clears_it_and_inside_preserves_it() {
    let mut s = PlaybackState::new();
    s.set_loop(Some((200, 800)), 100, 1000).unwrap();
    s.seek(456, 3000, BOUNDS).unwrap();
    assert_eq!(s.loop_ab, Some((200, 800)));
    s.seek(800, 3000, BOUNDS).unwrap();
    assert_eq!(s.loop_ab, None);
    s.set_loop(Some((200, 800)), 100, 1000).unwrap();
    s.seek(1300, 3000, BOUNDS).unwrap();
    assert_eq!(s.loop_ab, None);
}
#[test]
fn media_tail_uses_real_duration_without_weakening_last_sentence_stop() {
    for mode in [PlaybackMode::Continuous, PlaybackMode::Intensive] {
        let mut s = PlaybackState::new();
        s.mode = mode;
        s.playing = true;
        s.seek(2500, 3000, BOUNDS).unwrap();
        assert_eq!(s.play_until_ms_with_duration(BOUNDS, 3000), Some(3000));
        s.tick_with_duration(2999, BOUNDS, 3000);
        assert!(s.playing);
        s.tick_with_duration(3001, BOUNDS, 3000);
        assert!(!s.playing);
        assert_eq!(s.position_ms, 3000);
    }
    let mut s = PlaybackState::new();
    s.mode = PlaybackMode::Intensive;
    s.playing = true;
    s.seek(1900, 3000, BOUNDS).unwrap();
    s.tick_with_duration(2200, BOUNDS, 3000);
    assert!(!s.playing);
    assert_eq!(s.position_ms, 2000);
}
#[test]
fn seek_clamps_only_to_media_end_and_invalid_timeline_does_not_mutate_state() {
    let mut s = PlaybackState::new();
    s.seek(u64::MAX, 3000, BOUNDS).unwrap();
    assert_eq!(s.position_ms, 3000);
    let before = format!("{s:?}");
    for bounds in [&[][..], &[(3, 2)][..], &[(0, 4000)][..]] {
        assert!(s.seek(500, 3000, bounds).is_err());
        assert_eq!(format!("{s:?}"), before)
    }
    assert!(s.seek(0, 0, BOUNDS).is_err());
}
#[test]
fn new_sentence_evidence_refines_old_tail_without_moving_or_restarting_playback() {
    let mut s = PlaybackState::new();
    s.mode = PlaybackMode::Intensive;
    s.playing = true;
    s.seek(2700, 4000, BOUNDS).unwrap();
    assert_eq!(s.play_until_ms_with_duration(BOUNDS, 4000), Some(4000));
    let extended = &[(100, 1000), (1500, 2000), (2500, 3000)];
    s.extend_sentence_evidence(extended);
    assert_eq!(s.position_ms, 2700);
    assert!(s.playing);
    assert_eq!(s.mode, PlaybackMode::Intensive);
    assert_eq!(s.sentence_index, 2);
    assert_eq!(s.play_until_ms_with_duration(extended, 4000), Some(3000));
    s.tick_with_duration(3001, extended, 4000);
    assert!(!s.playing);
    assert_eq!(s.position_ms, 3000);
}
#[test]
fn overlapping_valid_subtitle_ranges_do_not_block_media_navigation() {
    let mut s = PlaybackState::new();
    let bounds = &[(100, 1200), (1000, 2000)];
    s.seek(1100, 3000, bounds).unwrap();
    assert_eq!(s.position_ms, 1100);
    assert!(s.position_in_sentence(bounds));
    assert_eq!(s.sentence_index, 0);
    s.seek(1500, 3000, bounds).unwrap();
    assert_eq!(s.sentence_index, 1);
}
