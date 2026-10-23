//! Playback ranges derived from acoustic evidence. Word clocks remain immutable.
//! These ranges use the original course timeline; no samples are removed.
use serde::{Deserialize, Serialize};

pub const BOUNDARY_RECIPE: &str = "word-anchors-silero-quiet-neighbour-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeRange {
    pub start_ms: u64,
    pub end_ms: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VadFrame {
    pub start_ms: u64,
    pub end_ms: u64,
    pub speech_probability: f32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoundaryPolicy {
    pub minimum_padding_ms: u64,
    pub preferred_padding_ms: u64,
    pub maximum_padding_ms: u64,
    pub minimum_quiet_ms: u64,
    pub speech_threshold_milli: u16,
}
impl Default for BoundaryPolicy {
    fn default() -> Self {
        Self {
            minimum_padding_ms: 50,
            preferred_padding_ms: 100,
            maximum_padding_ms: 150,
            minimum_quiet_ms: 32,
            speech_threshold_milli: 500,
        }
    }
}
impl BoundaryPolicy {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.minimum_padding_ms > self.preferred_padding_ms
            || self.preferred_padding_ms > self.maximum_padding_ms
            || self.maximum_padding_ms > 1_000
            || self.minimum_quiet_ms == 0
            || !(1..1_000).contains(&self.speech_threshold_milli)
        {
            return Err("invalid acoustic boundary policy");
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundaryIssue {
    NoQuietStart,
    NoQuietEnd,
    NeighbourLimited,
    MissingVadCoverage,
    AcousticUnavailable,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentencePlaybackRange {
    /// Input cue/word envelope, retained for checking the derived range.
    pub evidence: TimeRange,
    pub playback: TimeRange,
    pub issues: Vec<BoundaryIssue>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcousticBoundaries {
    pub recipe: String,
    pub model_sha256: String,
    pub policy: BoundaryPolicy,
    /// Order is the unchanged aligned subtitle cue order.
    pub sentences: Vec<SentencePlaybackRange>,
}
impl AcousticBoundaries {
    pub fn validate(&self, duration_ms: u64) -> Result<(), &'static str> {
        self.policy.validate()?;
        if self.recipe.is_empty()
            || self.model_sha256.len() != 64
            || !self.model_sha256.bytes().all(|b| b.is_ascii_hexdigit())
            || self.sentences.iter().any(|s| {
                s.evidence.start_ms >= s.evidence.end_ms
                    || s.playback.start_ms > s.evidence.start_ms
                    || s.playback.end_ms < s.evidence.end_ms
                    || s.playback.end_ms > duration_ms
                    || s.evidence.start_ms - s.playback.start_ms > self.policy.maximum_padding_ms
                    || s.playback.end_ms - s.evidence.end_ms > self.policy.maximum_padding_ms
            })
            || self
                .sentences
                .windows(2)
                .any(|p| p[0].playback.end_ms > p[1].playback.start_ms)
        {
            return Err("invalid acoustic playback ranges");
        }
        Ok(())
    }
    pub fn playback_for(&self, evidence: TimeRange) -> TimeRange {
        let index = self
            .sentences
            .partition_point(|s| s.evidence.start_ms < evidence.start_ms);
        self.sentences
            .get(index)
            .filter(|s| s.evidence == evidence)
            .map_or(evidence, |s| s.playback)
    }
}

/// Reject overlapping word envelopes instead of trimming somebody else's word.
/// A missing safe cut keeps the original evidence edge and flags it for review.
pub fn refine(
    anchors: &[TimeRange],
    frames: &[VadFrame],
    duration_ms: u64,
    policy: BoundaryPolicy,
) -> Result<Vec<SentencePlaybackRange>, &'static str> {
    policy.validate()?;
    if anchors
        .iter()
        .any(|a| a.start_ms >= a.end_ms || a.end_ms > duration_ms)
        || anchors.windows(2).any(|p| p[0].end_ms > p[1].start_ms)
    {
        return Err("invalid acoustic boundary evidence");
    }
    let quiet = observed_quiet_ranges(frames, duration_ms, policy.speech_threshold_milli)?;
    Ok(anchors
        .iter()
        .enumerate()
        .map(|(index, anchor)| {
            // Both neighbours choose within disjoint halves of the inter-word gap.
            let left_limit = if index == 0 {
                0
            } else {
                let previous = anchors[index - 1].end_ms;
                previous + (anchor.start_ms - previous) / 2
            };
            let right_limit = anchors.get(index + 1).map_or(duration_ms, |next| {
                anchor.end_ms + (next.start_ms - anchor.end_ms) / 2
            });
            let left = anchor
                .start_ms
                .saturating_sub(policy.maximum_padding_ms)
                .max(left_limit);
            let right = anchor
                .end_ms
                .saturating_add(policy.maximum_padding_ms)
                .min(right_limit);
            let mut issues = Vec::new();
            if anchor.start_ms - left < policy.minimum_padding_ms
                || right - anchor.end_ms < policy.minimum_padding_ms
            {
                issues.push(BoundaryIssue::NeighbourLimited);
            }
            let start_max = anchor.start_ms.saturating_sub(policy.minimum_padding_ms);
            let end_min = anchor.end_ms.saturating_add(policy.minimum_padding_ms);
            let start = quiet_cut(
                &quiet,
                left,
                start_max,
                anchor.start_ms.saturating_sub(policy.preferred_padding_ms),
                policy.minimum_quiet_ms,
            )
            .filter(|cut| covered(frames, *cut, anchor.start_ms));
            let end = quiet_cut(
                &quiet,
                end_min,
                right,
                anchor.end_ms.saturating_add(policy.preferred_padding_ms),
                policy.minimum_quiet_ms,
            )
            .filter(|cut| covered(frames, anchor.end_ms, *cut));
            if start.is_none() {
                issues.push(BoundaryIssue::NoQuietStart);
            }
            if end.is_none() {
                issues.push(BoundaryIssue::NoQuietEnd);
            }
            if !covered(frames, left, anchor.start_ms) || !covered(frames, anchor.end_ms, right) {
                issues.push(BoundaryIssue::MissingVadCoverage);
            }
            SentencePlaybackRange {
                evidence: *anchor,
                playback: TimeRange {
                    start_ms: start.unwrap_or(anchor.start_ms),
                    end_ms: end.unwrap_or(anchor.end_ms),
                },
                issues,
            }
        })
        .collect())
}

pub(crate) fn observed_quiet_ranges(
    frames: &[VadFrame],
    duration_ms: u64,
    threshold_milli: u16,
) -> Result<Vec<TimeRange>, &'static str> {
    if frames.iter().any(|f| {
        f.start_ms >= f.end_ms
            || f.end_ms > duration_ms
            || !f.speech_probability.is_finite()
            || !(0.0..=1.0).contains(&f.speech_probability)
    }) || frames.windows(2).any(|p| p[0].end_ms > p[1].start_ms)
    {
        return Err("invalid acoustic boundary evidence");
    }
    // Merge only contiguous observed quiet frames. An unobserved gap is never silence.
    let mut quiet: Vec<TimeRange> = Vec::new();
    for frame in frames
        .iter()
        .filter(|f| f.speech_probability < f32::from(threshold_milli) / 1_000.0)
    {
        if let Some(last) = quiet.last_mut().filter(|r| r.end_ms == frame.start_ms) {
            last.end_ms = frame.end_ms;
        } else {
            quiet.push(TimeRange {
                start_ms: frame.start_ms,
                end_ms: frame.end_ms,
            });
        }
    }
    Ok(quiet)
}

pub(crate) fn quiet_cut(
    quiet: &[TimeRange],
    low: u64,
    high: u64,
    preferred: u64,
    minimum: u64,
) -> Option<u64> {
    if low > high {
        return None;
    }
    let first = quiet.partition_point(|r| r.end_ms <= low);
    quiet[first..]
        .iter()
        .take_while(|r| r.start_ms <= high)
        .filter(|r| r.end_ms - r.start_ms >= minimum)
        .filter_map(|r| {
            // Cut strictly inside observed quiet, including on an exact frame boundary.
            let lo = low.max(r.start_ms.saturating_add(1));
            let hi = high.min(r.end_ms.saturating_sub(1));
            (lo <= hi).then(|| preferred.clamp(lo, hi))
        })
        .min_by_key(|cut| cut.abs_diff(preferred))
}

pub(crate) fn covered(frames: &[VadFrame], start: u64, end: u64) -> bool {
    let mut cursor = start;
    let first = frames.partition_point(|f| f.end_ms <= start);
    for f in frames[first..].iter().take_while(|f| f.start_ms < end) {
        if f.start_ms > cursor {
            return false;
        }
        cursor = cursor.max(f.end_ms);
    }
    cursor >= end
}

#[cfg(test)]
mod tests {
    use super::*;
    fn r(start_ms: u64, end_ms: u64) -> TimeRange {
        TimeRange { start_ms, end_ms }
    }
    fn f(start_ms: u64, end_ms: u64, speech_probability: f32) -> VadFrame {
        VadFrame {
            start_ms,
            end_ms,
            speech_probability,
        }
    }
    #[test]
    fn quiet_padding_preserves_original_and_absolute_timeline() {
        let anchors = [r(1_000, 1_500), r(2_000, 2_500)];
        let frames = [
            f(800, 1_000, 0.0),
            f(1_000, 1_500, 0.9),
            f(1_500, 2_000, 0.0),
            f(2_000, 2_500, 0.9),
            f(2_500, 2_700, 0.0),
        ];
        let refined = refine(&anchors, &frames, 3_000, BoundaryPolicy::default()).unwrap();
        assert_eq!(refined[0].evidence, anchors[0]);
        assert_eq!(refined[0].playback, r(900, 1_600));
        assert_eq!(refined[1].playback, r(1_900, 2_600));
        assert!(refined.iter().all(|v| v.issues.is_empty()));
    }
    #[test]
    fn weak_tail_is_not_trimmed_by_vad() {
        let anchors = [r(1_000, 1_500)];
        let refined = refine(
            &anchors,
            &[f(850, 1_650, 0.01)],
            2_000,
            BoundaryPolicy::default(),
        )
        .unwrap();
        assert!(refined[0].playback.start_ms < 1_000);
        assert!(refined[0].playback.end_ms > 1_500);
        assert_eq!(refined[0].evidence, anchors[0]);
    }
    #[test]
    fn continuous_speech_is_flagged_without_fixed_expansion() {
        let anchors = [r(200, 800), r(800, 1_300)];
        let result = refine(
            &anchors,
            &[f(0, 1_500, 0.99)],
            1_500,
            BoundaryPolicy::default(),
        )
        .unwrap();
        assert_eq!(result[0].playback, anchors[0]);
        assert_eq!(result[1].playback, anchors[1]);
        assert!(result[0].issues.contains(&BoundaryIssue::NoQuietEnd));
        assert!(result[0].issues.contains(&BoundaryIssue::NeighbourLimited));
    }
    #[test]
    fn short_gap_never_overlaps_or_trims_a_neighbour() {
        let anchors = [r(100, 500), r(580, 900)];
        let result = refine(
            &anchors,
            &[f(0, 1_000, 0.0)],
            1_000,
            BoundaryPolicy::default(),
        )
        .unwrap();
        assert!(result[0].playback.end_ms <= result[1].playback.start_ms);
        assert_eq!(result[0].playback.end_ms, 500);
        assert_eq!(result[1].playback.start_ms, 580);
    }
    #[test]
    fn missing_frames_are_not_invented_silence() {
        let anchors = [r(500, 1_000)];
        let result = refine(&anchors, &[], 2_000, BoundaryPolicy::default()).unwrap();
        assert_eq!(result[0].playback, anchors[0]);
        assert!(result[0]
            .issues
            .contains(&BoundaryIssue::MissingVadCoverage));
    }
    #[test]
    fn invalid_or_overlapping_evidence_is_rejected() {
        assert!(refine(
            &[r(100, 300), r(200, 400)],
            &[],
            500,
            BoundaryPolicy::default()
        )
        .is_err());
        assert!(refine(
            &[r(100, 300)],
            &[f(0, 500, f32::NAN)],
            500,
            BoundaryPolicy::default()
        )
        .is_err());
        assert!(refine(
            &[r(100, 300)],
            &[f(0, 50, 0.0), f(40, 100, 0.0)],
            500,
            BoundaryPolicy::default()
        )
        .is_err());
    }
}
