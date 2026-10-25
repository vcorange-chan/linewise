//! Explicit user playback ranges; never word/ASR evidence or automatic acceptance.
use crate::{acoustic_boundary::TimeRange, cachekey::content_hash, Sentence};
use serde::{Deserialize, Serialize};
pub const USER_BOUNDARY_STEP_MS: u64 = 300;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundaryEdge {
    Start,
    End,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundaryDirection {
    Earlier,
    Later,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserPlaybackBounds {
    pub source_hash: String,
    pub source_text_hash: String,
    pub evidence: TimeRange,
    pub playback: TimeRange,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentencePlaybackBoundsReceipt {
    pub request_id: String,
    pub material_id: String,
    pub sentence_id: String,
    pub bounds: UserPlaybackBounds,
}
impl UserPlaybackBounds {
    pub fn matches(&self, source_hash: &str, sentence: &Sentence) -> bool {
        self.source_hash == source_hash
            && self.source_text_hash == content_hash(sentence.raw_text.as_bytes())
            && self.evidence
                == (TimeRange {
                    start_ms: sentence.start_ms,
                    end_ms: sentence.end_ms,
                })
            && self.playback.start_ms < self.playback.end_ms
    }
    pub fn validate(
        &self,
        source_hash: &str,
        sentence: &Sentence,
        duration_ms: u64,
    ) -> Result<(), &'static str> {
        if !self.matches(source_hash, sentence) {
            return Err("manual playback bounds source changed");
        }
        validate_range(self.playback, duration_ms)
    }
}
pub fn validate_range(range: TimeRange, duration_ms: u64) -> Result<(), &'static str> {
    if duration_ms == 0 || range.start_ms >= range.end_ms || range.end_ms > duration_ms {
        return Err("playback bounds must satisfy 0 <= start < end <= media duration");
    }
    Ok(())
}
pub fn adjusted(
    range: TimeRange,
    edge: BoundaryEdge,
    direction: BoundaryDirection,
    duration_ms: u64,
) -> Result<TimeRange, &'static str> {
    validate_range(range, duration_ms)?;
    let mut next = range;
    match (edge, direction) {
        (BoundaryEdge::Start, BoundaryDirection::Earlier) => {
            next.start_ms = range.start_ms.saturating_sub(USER_BOUNDARY_STEP_MS)
        }
        (BoundaryEdge::Start, BoundaryDirection::Later) => {
            let value = range
                .start_ms
                .checked_add(USER_BOUNDARY_STEP_MS)
                .ok_or("boundary step exceeds current end")?;
            if value >= range.end_ms {
                return Err("boundary step exceeds current end");
            }
            next.start_ms = value;
        }
        (BoundaryEdge::End, BoundaryDirection::Earlier) => {
            let value = range
                .end_ms
                .checked_sub(USER_BOUNDARY_STEP_MS)
                .ok_or("boundary step precedes current start")?;
            if value <= range.start_ms {
                return Err("boundary step precedes current start");
            }
            next.end_ms = value;
        }
        (BoundaryEdge::End, BoundaryDirection::Later) => {
            next.end_ms = range
                .end_ms
                .saturating_add(USER_BOUNDARY_STEP_MS)
                .min(duration_ms)
        }
    }
    Ok(next)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn steps_and_real_media_edges_do_not_need_word_times() {
        let r = TimeRange {
            start_ms: 100,
            end_ms: 800,
        };
        assert_eq!(
            adjusted(r, BoundaryEdge::Start, BoundaryDirection::Earlier, 1000)
                .unwrap()
                .start_ms,
            0
        );
        assert_eq!(
            adjusted(r, BoundaryEdge::End, BoundaryDirection::Later, 1000)
                .unwrap()
                .end_ms,
            1000
        );
        assert_eq!(
            adjusted(r, BoundaryEdge::Start, BoundaryDirection::Later, 1000)
                .unwrap()
                .start_ms,
            400
        );
        let short = TimeRange {
            start_ms: 100,
            end_ms: 350,
        };
        assert!(adjusted(short, BoundaryEdge::Start, BoundaryDirection::Later, 1000).is_err());
        assert!(adjusted(short, BoundaryEdge::End, BoundaryDirection::Earlier, 1000).is_err());
        assert!(validate_range(
            TimeRange {
                start_ms: 800,
                end_ms: 800
            },
            1000
        )
        .is_err());
        assert!(validate_range(
            TimeRange {
                start_ms: 0,
                end_ms: 1001
            },
            1000
        )
        .is_err());
    }
}
