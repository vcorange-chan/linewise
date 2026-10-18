//! 两端共用的播放策略。模式只决定句末自动暂停，始终使用同一处理音轨。
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackMode {
    #[default]
    Continuous,
    Intensive,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioTrack {
    Raw,
    Clean,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaybackBookmark {
    pub material_id: String,
    pub sentence_id: String,
    pub position_ms: u64,
    pub mode: PlaybackMode,
    pub pending_mode: Option<PlaybackMode>,
    pub rate: f64,
    pub updated_at: i64,
}
#[derive(Debug, Clone)]
pub struct PlaybackState {
    pub mode: PlaybackMode,
    pub pending_mode: Option<PlaybackMode>,
    pub sentence_index: usize,
    pub playing: bool,
    pub position_ms: u64,
    pub rate: f64,
    pub loop_ab: Option<(u64, u64)>,
}
impl PlaybackState {
    pub fn new() -> Self {
        Self::default()
    }
    /// Resume position and preferences without starting a device or audio.
    pub fn restore(
        &mut self,
        bookmark: &PlaybackBookmark,
        index: usize,
        start: u64,
        end: u64,
    ) -> Result<(), &'static str> {
        if start >= end {
            return Err("invalid sentence bounds");
        }
        self.set_rate(bookmark.rate)?;
        self.select(index, start);
        self.position_ms = bookmark.position_ms.clamp(start, end);
        // Old bookmarks may carry the user's last, previously deferred choice.
        self.mode = bookmark.pending_mode.unwrap_or(bookmark.mode);
        self.pending_mode = None;
        self.playing = false;
        Ok(())
    }
    pub fn track(&self) -> AudioTrack {
        AudioTrack::Clean
    }
    pub fn set_mode(&mut self, mode: PlaybackMode, _start: u64, _end: u64) {
        self.mode = mode;
        self.pending_mode = None;
    }
    pub fn select(&mut self, index: usize, start: u64) {
        self.sentence_index = index;
        self.position_ms = start;
        self.playing = false;
        self.loop_ab = None;
        self.pending_mode = None;
    }
    pub fn set_rate(&mut self, rate: f64) -> Result<(), &'static str> {
        if !rate.is_finite() || !(0.5..=2.0).contains(&rate) {
            return Err("playback rate must be 0.5..2.0");
        }
        self.rate = rate;
        Ok(())
    }
    pub fn set_loop(
        &mut self,
        range: Option<(u64, u64)>,
        start: u64,
        end: u64,
    ) -> Result<(), &'static str> {
        if range.is_some_and(|(a, b)| a < start || a >= b || b > end) {
            return Err("AB loop must be inside current sentence");
        }
        self.loop_ab = range;
        Ok(())
    }
    /// Native range limit, independent of the platform's progress callback rate.
    /// Both modes keep the same processed timeline; only the stop limit differs.
    pub fn play_until_ms(&self, bounds: &[(u64, u64)]) -> Option<u64> {
        let (_, current_end) = *bounds.get(self.sentence_index)?;
        Some(if let Some((_, end)) = self.loop_ab {
            end
        } else if self.mode == PlaybackMode::Intensive {
            current_end
        } else {
            bounds.last()?.1
        })
    }
    /// 返回 Some(seek_ms) 时由壳执行定位。连续播放只跟随当前句，不换源。
    pub fn tick(&mut self, position: u64, bounds: &[(u64, u64)]) -> Option<u64> {
        self.position_ms = position;
        if !self.playing {
            return None;
        }
        if let Some((a, b)) = self.loop_ab {
            if position >= b {
                self.position_ms = a;
                return Some(a);
            }
        }
        let (_, end) = *bounds.get(self.sentence_index)?;
        if position < end {
            return None;
        }
        if self.mode == PlaybackMode::Intensive {
            self.playing = false;
            self.position_ms = end;
            return None;
        }
        while self.sentence_index + 1 < bounds.len() && position >= bounds[self.sentence_index].1 {
            self.sentence_index += 1;
        }
        if self.sentence_index + 1 >= bounds.len() && position >= bounds[self.sentence_index].1 {
            self.playing = false;
            self.position_ms = bounds[self.sentence_index].1;
        }
        None
    }
}
impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            mode: PlaybackMode::Continuous,
            pending_mode: None,
            sentence_index: 0,
            playing: false,
            position_ms: 0,
            rate: 1.0,
            loop_ab: None,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn immediate_mode_sentence_pause_and_ab_share_one_clean_state_machine() {
        let mut s = PlaybackState::new();
        s.playing = true;
        s.position_ms = 100;
        s.set_mode(PlaybackMode::Intensive, 0, 1000);
        assert_eq!(s.mode, PlaybackMode::Intensive);
        assert_eq!(s.pending_mode, None);
        assert_eq!(s.track(), AudioTrack::Clean);
        s.tick(999, &[(0, 1000), (1000, 2000)]);
        assert!(s.playing);
        s.tick(1001, &[(0, 1000), (1000, 2000)]);
        assert!(!s.playing);
        assert_eq!(s.position_ms, 1000);
        assert_eq!(s.track(), AudioTrack::Clean);
        s.select(1, 1000);
        s.playing = true;
        s.set_loop(Some((1100, 1500)), 1000, 2000).unwrap();
        assert_eq!(s.tick(1505, &[(0, 1000), (1000, 2000)]), Some(1100));
        assert!(s.set_loop(Some((0, 2500)), 1000, 2000).is_err());
        assert!(s.set_rate(f64::NAN).is_err());
    }
}
