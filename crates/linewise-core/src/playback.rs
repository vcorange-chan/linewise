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
    // Only an explicit seek/continuous clock into the media tail removes the
    // last sentence limit. An ordinary intensive overshoot must still pause.
    after_last_sentence: bool,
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
        self.after_last_sentence = false;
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
    /// Explicit navigation preserves milliseconds and play/mode state. Gaps
    /// use the next pending sentence index, never snap the actual position.
    pub fn seek(
        &mut self,
        position: u64,
        duration_ms: u64,
        bounds: &[(u64, u64)],
    ) -> Result<u64, &'static str> {
        if duration_ms == 0
            || bounds.is_empty()
            || bounds.iter().any(|&(a, b)| a >= b || b > duration_ms)
        {
            return Err("seek requires a valid media timeline");
        }
        let position = position.min(duration_ms);
        self.sentence_index = bounds
            .iter()
            .position(|&(start, end)| start <= position && position < end)
            .or_else(|| bounds.iter().position(|&(start, _)| position < start))
            .unwrap_or(bounds.len() - 1);
        self.after_last_sentence = position >= bounds.last().unwrap().1;
        if self
            .loop_ab
            .is_some_and(|(a, b)| position < a || position >= b)
        {
            self.loop_ab = None;
        }
        self.position_ms = position;
        Ok(position)
    }
    pub fn position_in_sentence(&self, bounds: &[(u64, u64)]) -> bool {
        bounds
            .get(self.sentence_index)
            .is_some_and(|&(a, b)| a <= self.position_ms && self.position_ms < b)
    }
    /// A newly published prefix can add sentence evidence around an absolute
    /// position that was previously in the unpublished tail. No transport intent
    /// or playback preference changes; only its sentence association is refined.
    pub fn extend_sentence_evidence(&mut self, bounds: &[(u64, u64)]) {
        if self.after_last_sentence && bounds.last().is_some_and(|b| self.position_ms < b.1) {
            if let Some(index) = bounds.iter().position(|b| self.position_ms < b.1) {
                self.sentence_index = index;
                self.after_last_sentence = false;
            }
        }
    }
    pub fn after_last_sentence(&self) -> bool {
        self.after_last_sentence
    }
    /// Native range limit; the media duration is an existing decoded contract,
    /// not inferred from a provider request or from the last subtitle sentence.
    pub fn play_until_ms_with_duration(
        &self,
        bounds: &[(u64, u64)],
        duration_ms: u64,
    ) -> Option<u64> {
        let (_, end) = *bounds.get(self.sentence_index)?;
        Some(if let Some((_, end)) = self.loop_ab {
            end
        } else if self.mode == PlaybackMode::Intensive && !self.after_last_sentence {
            end.min(duration_ms)
        } else {
            duration_ms
        })
    }
    pub fn play_until_ms(&self, bounds: &[(u64, u64)]) -> Option<u64> {
        self.play_until_ms_with_duration(bounds, bounds.last()?.1)
    }
    pub fn tick(&mut self, position: u64, bounds: &[(u64, u64)]) -> Option<u64> {
        self.tick_with_duration(position, bounds, bounds.last()?.1)
    }
    /// Platform clocks only report progress. End/loop decisions stay here.
    pub fn tick_with_duration(
        &mut self,
        position: u64,
        bounds: &[(u64, u64)],
        duration_ms: u64,
    ) -> Option<u64> {
        self.position_ms = position.min(duration_ms);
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
        if self.mode == PlaybackMode::Intensive && !self.after_last_sentence {
            if position >= end {
                self.playing = false;
                self.position_ms = end;
            }
            return None;
        }
        while self.sentence_index + 1 < bounds.len() && position >= bounds[self.sentence_index].1 {
            self.sentence_index += 1;
        }
        self.after_last_sentence = position >= bounds.last()?.1;
        if position >= duration_ms {
            self.playing = false;
            self.position_ms = duration_ms;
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
            after_last_sentence: false,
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
