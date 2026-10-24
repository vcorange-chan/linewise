//! Sentence-first acoustic planning, independent from strict word acceptance.
//! Callers must first validate the complete report, exact source-text mapping,
//! PCM identity and the provenance of any supplied coarse source ranges.
//! This pure planner never loads audio, accepts a course, or verifies a word.
use crate::{
    acoustic_boundary::{covered, observed_quiet_ranges, quiet_cut, TimeRange, VadFrame},
    sentence_timing_review::{self, ReviewSentence, ReviewWord, HISTORICAL_MIN_WORD_CONFIDENCE},
};
use serde::{Deserialize, Serialize};

pub const SENTENCE_BOUNDARY_RECIPE_V2: &str =
    "sentence-first-observed-quiet-neighbours-source-edges-v2";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceBoundaryPolicyV2 {
    /// Preference within actual quiet, not a fixed expansion or a minimum gate.
    pub preferred_margin_ms: u64,
    pub minimum_quiet_ms: u64,
    pub speech_threshold_milli: u16,
}
impl Default for SentenceBoundaryPolicyV2 {
    fn default() -> Self {
        Self {
            preferred_margin_ms: 100,
            minimum_quiet_ms: 32,
            speech_threshold_milli: 500,
        }
    }
}
impl SentenceBoundaryPolicyV2 {
    pub fn validate(self) -> Result<(), &'static str> {
        if self.minimum_quiet_ms == 0 || !(1..1000).contains(&self.speech_threshold_milli) {
            return Err("sentence_boundary_v2_invalid_policy");
        }
        Ok(())
    }
}
/// Only a trusted adapter may supply this after checking the saved original,
/// complete source-text membership and original PCM time axis. A hash string
/// alone is not a proof. Public UI JSON must never create this assertion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReliableCoarseRange {
    pub sentence_start: usize,
    pub sentence_end: usize,
    pub playback: TimeRange,
    pub source_sha256: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundaryBasisV2 {
    ObservedQuiet,
    ReliableCtc,
    ReliableCoarse,
    SourceBoundary,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundaryKindV2 {
    Acoustic,
    ReliableCtc,
    ReliableCoarse,
    Unresolved,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundaryIssueV2 {
    NoQuietStart,
    NoQuietEnd,
    MissingVadCoverage,
    SourceEdge,
    SourceMayBeTruncated,
    UnpunctuatedTail,
    UnresolvedInternalBoundary,
    CoarseRangeUnavailable,
    CoarseEvidenceConflict,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceBoundaryUnitV2 {
    /// Half-open indices into the exact original local-sentence plan.
    pub sentence_start: usize,
    pub sentence_end: usize,
    /// Original CTC word envelope, never replaced by the final playback range.
    pub ctc_evidence: TimeRange,
    pub playback: Option<TimeRange>,
    pub kind: BoundaryKindV2,
    pub start_basis: Option<BoundaryBasisV2>,
    pub end_basis: Option<BoundaryBasisV2>,
    pub low_word_indices: Vec<usize>,
    /// Index i denotes the unresolved boundary between original sentences i/i+1.
    pub unresolved_boundaries: Vec<usize>,
    pub issues: Vec<BoundaryIssueV2>,
    /// Present only when an externally verified exact coarse unit was used.
    pub coarse_source_sha256: Option<String>,
    /// Sentence usability never upgrades low-confidence words into word timing.
    pub word_timing_verified: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceBoundaryPlanV2 {
    pub recipe: String,
    pub policy: SentenceBoundaryPolicyV2,
    pub source_sentence_count: usize,
    pub word_count: usize,
    pub units: Vec<SentenceBoundaryUnitV2>,
}
#[derive(Clone, Copy)]
struct Edge {
    at: u64,
    basis: BoundaryBasisV2,
}
fn strong(word: &ReviewWord) -> bool {
    word.confidence >= HISTORICAL_MIN_WORD_CONFIDENCE
}
fn add(issues: &mut Vec<BoundaryIssueV2>, issue: BoundaryIssueV2) {
    if !issues.contains(&issue) {
        issues.push(issue);
    }
}
fn select_quiet(
    quiet: &[TimeRange],
    frames: &[VadFrame],
    low: u64,
    high: u64,
    preferred: u64,
    minimum: u64,
    left: bool,
) -> Option<Edge> {
    quiet_cut(quiet, low, high, preferred, minimum)
        .filter(|cut| {
            if left {
                covered(frames, low, *cut)
            } else {
                covered(frames, *cut, high)
            }
        })
        .map(|at| Edge {
            at,
            basis: BoundaryBasisV2::ObservedQuiet,
        })
}
fn validate_coarse(
    coarse: &[ReliableCoarseRange],
    count: usize,
    duration: u64,
) -> Result<(), &'static str> {
    if coarse.iter().any(|range| {
        range.sentence_start >= range.sentence_end
            || range.sentence_end > count
            || range.playback.start_ms >= range.playback.end_ms
            || range.playback.end_ms > duration
            || range.source_sha256.len() != 64
            || !range.source_sha256.bytes().all(|b| b.is_ascii_hexdigit())
    }) || coarse.windows(2).any(|pair| {
        pair[0].sentence_end > pair[1].sentence_start
            || pair[0].playback.end_ms > pair[1].playback.start_ms
    }) {
        return Err("sentence_boundary_v2_invalid_coarse_evidence");
    }
    Ok(())
}

/// Preserve reliable CTC boundaries even during uninterrupted speech. Quiet is
/// required only to recover an otherwise weak edge, not for every sentence.
/// The duration must describe the full supplied PCM, not a range within it.
/// Low-confidence raw clocks are not moved inward; if no outward evidence can
/// resolve a weak boundary, only that connected local unit becomes coarse or
/// unresolved. The real source exterior may instead retain all available audio
/// only when the local unit already has an independent reliable word/other edge.
/// This is coarse preservation, never an assertion that a clipped phoneme exists.
/// Reliable neighbouring sentences are never absorbed for a green result.
pub fn plan(
    sentences: &[ReviewSentence],
    words: &[ReviewWord],
    frames: &[VadFrame],
    coarse: &[ReliableCoarseRange],
    duration_ms: u64,
    policy: SentenceBoundaryPolicyV2,
) -> Result<SentenceBoundaryPlanV2, &'static str> {
    policy.validate()?;
    // Reuse the original structural/coverage checks, never its eligibility gate.
    let original = sentence_timing_review::evaluate(sentences, words, duration_ms)?;
    validate_coarse(coarse, sentences.len(), duration_ms)?;
    let quiet = observed_quiet_ranges(frames, duration_ms, policy.speech_threshold_milli)?;
    let count = sentences.len();
    let anchors: Vec<_> = original
        .sentences
        .iter()
        .map(|s| TimeRange {
            start_ms: s.start_ms,
            end_ms: s.end_ms,
        })
        .collect();
    let mut starts = vec![None; count];
    let mut ends = vec![None; count];
    let mut issues = vec![Vec::new(); count];
    let mut joined = vec![false; count.saturating_sub(1)];
    for (i, sentence) in sentences.iter().enumerate() {
        if sentence.ending == crate::offline_sentences::SentenceEnding::UnpunctuatedTail {
            add(&mut issues[i], BoundaryIssueV2::UnpunctuatedTail);
        }
    }
    let margin = policy.preferred_margin_ms;
    starts[0] = select_quiet(
        &quiet,
        frames,
        0,
        anchors[0].start_ms,
        anchors[0].start_ms.saturating_sub(margin),
        policy.minimum_quiet_ms,
        false,
    );
    if starts[0].is_none() {
        add(&mut issues[0], BoundaryIssueV2::NoQuietStart);
        if strong(&words[sentences[0].word_start]) {
            starts[0] = Some(Edge {
                at: anchors[0].start_ms,
                basis: BoundaryBasisV2::ReliableCtc,
            });
        }
    }
    if anchors[0].start_ms == 0 {
        add(&mut issues[0], BoundaryIssueV2::SourceEdge);
    }
    if !covered(frames, 0, anchors[0].start_ms) {
        add(&mut issues[0], BoundaryIssueV2::MissingVadCoverage);
    }
    for i in 0..count - 1 {
        let low = anchors[i].end_ms;
        let high = anchors[i + 1].start_ms;
        let mut left = select_quiet(
            &quiet,
            frames,
            low,
            high,
            low.saturating_add(margin),
            policy.minimum_quiet_ms,
            true,
        );
        let mut right = select_quiet(
            &quiet,
            frames,
            low,
            high,
            high.saturating_sub(margin),
            policy.minimum_quiet_ms,
            false,
        );
        if matches!((left,right),(Some(a),Some(b)) if a.at>b.at) {
            // Both preferences may cross in a short quiet run. One real cut
            // serves both sides, instead of clamping two fictitious positions.
            let common = select_quiet(
                &quiet,
                frames,
                low,
                high,
                low + (high - low) / 2,
                policy.minimum_quiet_ms,
                true,
            )
            .filter(|cut| covered(frames, cut.at, high));
            left = common;
            right = common;
        }
        let reliable = strong(&words[sentences[i].word_end - 1])
            && strong(&words[sentences[i + 1].word_start]);
        if left.is_none() {
            add(&mut issues[i], BoundaryIssueV2::NoQuietEnd);
            if reliable {
                left = Some(Edge {
                    at: low,
                    basis: BoundaryBasisV2::ReliableCtc,
                });
            }
        }
        if right.is_none() {
            add(&mut issues[i + 1], BoundaryIssueV2::NoQuietStart);
            if reliable {
                right = Some(Edge {
                    at: high,
                    basis: BoundaryBasisV2::ReliableCtc,
                });
            }
        }
        if !covered(frames, low, high) {
            add(&mut issues[i], BoundaryIssueV2::MissingVadCoverage);
            add(&mut issues[i + 1], BoundaryIssueV2::MissingVadCoverage);
        }
        if left.is_none() || right.is_none() {
            joined[i] = true;
            add(&mut issues[i], BoundaryIssueV2::UnresolvedInternalBoundary);
            add(
                &mut issues[i + 1],
                BoundaryIssueV2::UnresolvedInternalBoundary,
            );
        }
        ends[i] = left;
        starts[i + 1] = right;
    }
    let last = count - 1;
    ends[last] = select_quiet(
        &quiet,
        frames,
        anchors[last].end_ms,
        duration_ms,
        anchors[last].end_ms.saturating_add(margin),
        policy.minimum_quiet_ms,
        true,
    );
    if ends[last].is_none() {
        add(&mut issues[last], BoundaryIssueV2::NoQuietEnd);
        if strong(&words[sentences[last].word_end - 1]) {
            ends[last] = Some(Edge {
                at: anchors[last].end_ms,
                basis: BoundaryBasisV2::ReliableCtc,
            });
        }
    }
    if anchors[last].end_ms == duration_ms {
        add(&mut issues[last], BoundaryIssueV2::SourceEdge);
    }
    if !covered(frames, anchors[last].end_ms, duration_ms) {
        add(&mut issues[last], BoundaryIssueV2::MissingVadCoverage);
    }
    let mut units = Vec::new();
    let mut first = 0;
    while first < count {
        let mut end = first + 1;
        while end < count && joined[end - 1] {
            end += 1;
        }
        let mut unit_issues = Vec::new();
        for list in &issues[first..end] {
            for issue in list {
                add(&mut unit_issues, *issue);
            }
        }
        let envelope = TimeRange {
            start_ms: anchors[first].start_ms,
            end_ms: anchors[end - 1].end_ms,
        };
        let low_word_indices = words[sentences[first].word_start..sentences[end - 1].word_end]
            .iter()
            .filter(|w| !strong(w))
            .map(|w| w.word_index)
            .collect();
        let mut start = starts[first];
        let mut stop = ends[end - 1];
        let mut coarse_source = None;
        let mut playback = match (start, stop) {
            (Some(a), Some(b)) if a.at < b.at => Some(TimeRange {
                start_ms: a.at,
                end_ms: b.at,
            }),
            _ => None,
        };
        let mut kind = if playback.is_none() {
            BoundaryKindV2::Unresolved
        } else if end - first > 1 {
            BoundaryKindV2::ReliableCoarse
        } else if matches!((start,stop),(Some(a),Some(b)) if a.basis==BoundaryBasisV2::ReliableCtc && b.basis==BoundaryBasisV2::ReliableCtc)
        {
            BoundaryKindV2::ReliableCtc
        } else {
            BoundaryKindV2::Acoustic
        };
        if playback.is_none() {
            if let Some(saved) = coarse
                .iter()
                .find(|r| r.sentence_start == first && r.sentence_end == end)
            {
                let left_limit = first
                    .checked_sub(1)
                    .and_then(|i| ends[i])
                    .map_or(0, |edge| edge.at);
                let right_limit = starts
                    .get(end)
                    .copied()
                    .flatten()
                    .map_or(duration_ms, |edge| edge.at);
                let strong_words_fit = words
                    [sentences[first].word_start..sentences[end - 1].word_end]
                    .iter()
                    .filter(|word| strong(word))
                    .all(|word| {
                        word.start_ms >= saved.playback.start_ms
                            && word.end_ms <= saved.playback.end_ms
                    });
                if saved.playback.start_ms >= left_limit
                    && saved.playback.end_ms <= right_limit
                    && strong_words_fit
                {
                    playback = Some(saved.playback);
                    kind = BoundaryKindV2::ReliableCoarse;
                    coarse_source = Some(saved.source_sha256.clone());
                    start = Some(Edge {
                        at: saved.playback.start_ms,
                        basis: BoundaryBasisV2::ReliableCoarse,
                    });
                    stop = Some(Edge {
                        at: saved.playback.end_ms,
                        basis: BoundaryBasisV2::ReliableCoarse,
                    });
                } else {
                    add(&mut unit_issues, BoundaryIssueV2::CoarseEvidenceConflict);
                }
            } else {
                add(&mut unit_issues, BoundaryIssueV2::CoarseRangeUnavailable);
            }
        }
        // Only the real whole-source exterior can preserve the remaining audio.
        // Establish evidence BEFORE introducing either new source endpoint, so
        // two invented endpoints cannot become each other's alignment proof.
        if playback.is_none() {
            let has_existing_anchor = start.is_some()
                || stop.is_some()
                || words[sentences[first].word_start..sentences[end - 1].word_end]
                    .iter()
                    .any(strong);
            if has_existing_anchor {
                let source_start = (first == 0 && start.is_none()).then_some(Edge {
                    at: 0,
                    basis: BoundaryBasisV2::SourceBoundary,
                });
                let source_end = (end == count && stop.is_none()).then_some(Edge {
                    at: duration_ms,
                    basis: BoundaryBasisV2::SourceBoundary,
                });
                match (start.or(source_start), stop.or(source_end)) {
                    (Some(a), Some(b))
                        if (source_start.is_some() || source_end.is_some()) && a.at < b.at =>
                    {
                        start = Some(a);
                        stop = Some(b);
                        playback = Some(TimeRange {
                            start_ms: a.at,
                            end_ms: b.at,
                        });
                        // This preserves source content, not a precise word
                        // onset/offset or a newly resolved internal split.
                        kind = BoundaryKindV2::ReliableCoarse;
                        add(&mut unit_issues, BoundaryIssueV2::SourceEdge);
                        add(&mut unit_issues, BoundaryIssueV2::SourceMayBeTruncated);
                    }
                    _ => {}
                }
            }
        }

        units.push(SentenceBoundaryUnitV2 {
            sentence_start: first,
            sentence_end: end,
            ctc_evidence: envelope,
            playback,
            kind,
            start_basis: start.map(|e| e.basis),
            end_basis: stop.map(|e| e.basis),
            low_word_indices,
            unresolved_boundaries: (first..end.saturating_sub(1))
                .filter(|i| joined[*i])
                .collect(),
            issues: unit_issues,
            coarse_source_sha256: coarse_source,
            word_timing_verified: false,
        });
        first = end;
    }
    // A coarse assertion can never override a surviving neighbouring range.
    let mut previous = 0;
    for unit in &units {
        if let Some(range) = unit.playback {
            if range.start_ms >= range.end_ms
                || range.end_ms > duration_ms
                || range.start_ms < previous
            {
                return Err("sentence_boundary_v2_overlapping_playback");
            }
            previous = range.end_ms;
        }
    }
    Ok(SentenceBoundaryPlanV2 {
        recipe: SENTENCE_BOUNDARY_RECIPE_V2.into(),
        policy,
        source_sentence_count: count,
        word_count: words.len(),
        units,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::offline_sentences::SentenceEnding;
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
    fn words(values: &[(u64, u64, f64)]) -> Vec<ReviewWord> {
        values
            .iter()
            .enumerate()
            .map(|(word_index, (start_ms, end_ms, confidence))| ReviewWord {
                word_index,
                start_ms: *start_ms,
                end_ms: *end_ms,
                confidence: *confidence,
            })
            .collect()
    }
    fn sentences(ranges: &[(usize, usize)]) -> Vec<ReviewSentence> {
        ranges
            .iter()
            .enumerate()
            .map(|(i, (start, end))| {
                let text = ["Hello", "dear", "world"]
                    .into_iter()
                    .take(end - start)
                    .collect::<Vec<_>>()
                    .join(" ")
                    + ".";
                ReviewSentence {
                    source_sentence_index: i,
                    source_start: 0,
                    source_end: text.len(),
                    text,
                    ending: SentenceEnding::TerminalPunctuation,
                    word_start: *start,
                    word_end: *end,
                }
            })
            .collect()
    }
    #[test]
    fn weak_source_start_preserves_zero_with_an_existing_other_end() {
        let source = sentences(&[(0, 2), (2, 3)]);
        let facts = words(&[(100, 200, 0.1), (250, 300, 0.9), (500, 600, 0.9)]);
        let original = facts.clone();
        let planned = plan(&source, &facts, &[], &[], 800, ordinary()).unwrap();
        let first = &planned.units[0];
        assert_eq!(first.playback, Some(r(0, 300)));
        assert_eq!(first.ctc_evidence, r(100, 300));
        assert_eq!(first.start_basis, Some(BoundaryBasisV2::SourceBoundary));
        assert_eq!(first.end_basis, Some(BoundaryBasisV2::ReliableCtc));
        assert_eq!(first.kind, BoundaryKindV2::ReliableCoarse);
        assert_eq!(first.low_word_indices, [0]);
        assert!(first.issues.contains(&BoundaryIssueV2::SourceEdge));
        assert!(first
            .issues
            .contains(&BoundaryIssueV2::SourceMayBeTruncated));
        assert!(!first.word_timing_verified);
        assert_eq!(planned.units[1].playback, Some(r(500, 600)));
        assert_eq!(planned.units[1].kind, BoundaryKindV2::ReliableCtc);
        assert_eq!(facts, original);
    }

    #[test]
    fn weak_source_tail_preserves_actual_duration_without_extending_other_units() {
        let source = sentences(&[(0, 1), (1, 3)]);
        let facts = words(&[(100, 200, 0.9), (300, 400, 0.9), (450, 500, 0.1)]);
        let original = facts.clone();
        let planned = plan(&source, &facts, &[], &[], 900, ordinary()).unwrap();
        let last = &planned.units[1];
        assert_eq!(last.playback, Some(r(300, 900)));
        assert_eq!(last.ctc_evidence, r(300, 500));
        assert_eq!(last.start_basis, Some(BoundaryBasisV2::ReliableCtc));
        assert_eq!(last.end_basis, Some(BoundaryBasisV2::SourceBoundary));
        assert_eq!(last.kind, BoundaryKindV2::ReliableCoarse);
        assert!(last.issues.contains(&BoundaryIssueV2::SourceMayBeTruncated));
        assert_eq!(last.low_word_indices, [2]);
        assert!(!last.word_timing_verified);
        assert_eq!(planned.units[0].playback, Some(r(100, 200)));
        assert_eq!(planned.units[0].kind, BoundaryKindV2::ReliableCtc);
        assert_eq!(facts, original);
    }

    #[test]
    fn weak_both_source_edges_need_an_independent_reliable_lexical_kernel() {
        let source = sentences(&[(0, 3)]);
        let facts = words(&[(100, 200, 0.1), (250, 300, 0.9), (350, 400, 0.1)]);
        let planned = plan(&source, &facts, &[], &[], 500, ordinary()).unwrap();
        let unit = &planned.units[0];
        assert_eq!(unit.playback, Some(r(0, 500)));
        assert_eq!(unit.ctc_evidence, r(100, 400));
        assert_eq!(unit.start_basis, Some(BoundaryBasisV2::SourceBoundary));
        assert_eq!(unit.end_basis, Some(BoundaryBasisV2::SourceBoundary));
        assert_eq!(unit.kind, BoundaryKindV2::ReliableCoarse);
        assert_eq!(unit.low_word_indices, [0, 2]);
        assert!(!unit.word_timing_verified);
    }

    #[test]
    fn entirely_weak_unattributed_text_cannot_use_two_source_edges_as_proof() {
        for facts in [
            words(&[(100, 300, 0.1)]),
            words(&[(100, 200, 0.1), (250, 300, 0.1), (350, 400, 0.1)]),
        ] {
            let source = sentences(&[(0, facts.len())]);
            let planned = plan(&source, &facts, &[], &[], 500, ordinary()).unwrap();
            let unit = &planned.units[0];
            assert_eq!(unit.kind, BoundaryKindV2::Unresolved);
            assert!(unit.playback.is_none());
            assert!(unit.start_basis.is_none());
            assert!(unit.end_basis.is_none());
            assert!(!unit.issues.contains(&BoundaryIssueV2::SourceMayBeTruncated));
            assert!(!unit.word_timing_verified);
        }
    }

    #[test]
    fn source_preservation_does_not_resolve_internal_weak_sentence_splits() {
        let (source, mut facts) = grouping();
        facts[0].confidence = 0.1;
        let planned = plan(&source, &facts, &[], &[], 1000, ordinary()).unwrap();
        assert_eq!(planned.units.len(), 2);
        let local = &planned.units[0];
        assert_eq!((local.sentence_start, local.sentence_end), (0, 2));
        assert_eq!(local.playback, Some(r(0, 500)));
        assert_eq!(local.kind, BoundaryKindV2::ReliableCoarse);
        assert_eq!(local.unresolved_boundaries, [0]);
        assert_eq!(local.start_basis, Some(BoundaryBasisV2::SourceBoundary));
        assert!(local
            .issues
            .contains(&BoundaryIssueV2::UnresolvedInternalBoundary));
        assert_eq!(local.low_word_indices, [0, 1, 2]);
        assert_eq!(planned.units[1].playback, Some(r(700, 900)));
        assert_eq!(planned.units[1].kind, BoundaryKindV2::ReliableCtc);
        assert!(planned.units.iter().all(|unit| !unit.word_timing_verified));
    }

    #[test]
    fn observed_opposite_edge_can_anchor_one_weak_source_exterior() {
        let source = sentences(&[(0, 1)]);
        let facts = words(&[(200, 400, 0.1)]);
        for (frames, expected, start_basis, end_basis) in [
            (
                vec![f(0, 400, 0.9), f(400, 800, 0.0)],
                r(0, 500),
                BoundaryBasisV2::SourceBoundary,
                BoundaryBasisV2::ObservedQuiet,
            ),
            (
                vec![f(0, 200, 0.0), f(200, 800, 0.9)],
                r(100, 800),
                BoundaryBasisV2::ObservedQuiet,
                BoundaryBasisV2::SourceBoundary,
            ),
        ] {
            let planned = plan(&source, &facts, &frames, &[], 800, ordinary()).unwrap();
            let unit = &planned.units[0];
            assert_eq!(unit.playback, Some(expected));
            assert_eq!(unit.start_basis, Some(start_basis));
            assert_eq!(unit.end_basis, Some(end_basis));
            assert_eq!(unit.kind, BoundaryKindV2::ReliableCoarse);
            assert_eq!(unit.low_word_indices, [0]);
            assert!(!unit.word_timing_verified);
        }
    }

    fn ordinary() -> SentenceBoundaryPolicyV2 {
        SentenceBoundaryPolicyV2::default()
    }
    fn grouping() -> (Vec<ReviewSentence>, Vec<ReviewWord>) {
        (
            sentences(&[(0, 2), (2, 4), (4, 6)]),
            words(&[
                (100, 200, 0.9),
                (250, 300, 0.1),
                (350, 400, 0.1),
                (450, 500, 0.9),
                (700, 800, 0.9),
                (850, 900, 0.9),
            ]),
        )
    }
    #[test]
    fn continuous_speech_and_interior_weak_words_preserve_reliable_ctc_sentences() {
        let source = sentences(&[(0, 3), (3, 5)]);
        let facts = words(&[
            (0, 100, 0.9),
            (100, 200, 0.01),
            (200, 300, 0.9),
            (300, 400, 0.9),
            (400, 500, 0.9),
        ]);
        let before = facts.clone();
        let planned = plan(&source, &facts, &[], &[], 500, ordinary()).unwrap();
        assert_eq!(planned.units.len(), 2);
        assert_eq!(planned.units[0].playback, Some(r(0, 300)));
        assert_eq!(planned.units[1].playback, Some(r(300, 500)));
        assert!(planned
            .units
            .iter()
            .all(|unit| unit.kind == BoundaryKindV2::ReliableCtc && !unit.word_timing_verified));
        assert_eq!(planned.units[0].low_word_indices, [1]);
        assert!(planned.units[0]
            .issues
            .contains(&BoundaryIssueV2::SourceEdge));
        assert_eq!(facts, before);
    }
    #[test]
    fn weak_outer_and_neighbour_words_use_actual_quiet_with_variable_margins() {
        let source = sentences(&[(0, 1), (1, 2)]);
        let facts = words(&[(500, 700, 0.1), (1500, 1700, 0.2)]);
        let original = facts.clone();
        let frames = [
            f(0, 500, 0.0),
            f(500, 1000, 0.9),
            f(1000, 1100, 0.0),
            f(1100, 1700, 0.9),
            f(1700, 2200, 0.0),
        ];
        let planned = plan(&source, &facts, &frames, &[], 2200, ordinary()).unwrap();
        assert_eq!(planned.units[0].playback, Some(r(400, 1001)));
        assert_eq!(planned.units[1].playback, Some(r(1099, 1800)));
        assert_eq!(planned.units[0].ctc_evidence, r(500, 700));
        assert_eq!(planned.units[1].ctc_evidence, r(1500, 1700));
        assert!(planned
            .units
            .iter()
            .all(|unit| unit.kind == BoundaryKindV2::Acoustic
                && unit.start_basis == Some(BoundaryBasisV2::ObservedQuiet)
                && unit.end_basis == Some(BoundaryBasisV2::ObservedQuiet)
                && !unit.word_timing_verified));
        assert_eq!(facts, original);
        // The observed pause is >200ms from either CTC edge. No fixed 200ms is used.
        assert!(planned.units[0].playback.unwrap().end_ms - 700 > 200);
    }
    #[test]
    fn opposing_preferences_share_one_real_cut_in_a_short_quiet_gap() {
        let source = sentences(&[(0, 1), (1, 2)]);
        let facts = words(&[(100, 300, 0.1), (340, 500, 0.1)]);
        let frames = [
            f(0, 100, 0.0),
            f(100, 300, 0.9),
            f(300, 340, 0.0),
            f(340, 500, 0.9),
            f(500, 700, 0.0),
        ];
        let planned = plan(&source, &facts, &frames, &[], 700, ordinary()).unwrap();
        assert_eq!(planned.units.len(), 2);
        assert_eq!(planned.units[0].playback.unwrap().end_ms, 320);
        assert_eq!(planned.units[1].playback.unwrap().start_ms, 320);
    }
    #[test]
    fn unresolved_weak_internal_boundary_only_coarsens_its_minimal_connected_unit() {
        let (source, facts) = grouping();
        let planned = plan(&source, &facts, &[], &[], 1000, ordinary()).unwrap();
        assert_eq!(planned.units.len(), 2);
        let local = &planned.units[0];
        assert_eq!((local.sentence_start, local.sentence_end), (0, 2));
        assert_eq!(local.playback, Some(r(100, 500)));
        assert_eq!(local.kind, BoundaryKindV2::ReliableCoarse);
        assert_eq!(local.low_word_indices, [1, 2]);
        assert_eq!(local.unresolved_boundaries, [0]);
        assert!(local.coarse_source_sha256.is_none());
        assert_eq!(local.start_basis, Some(BoundaryBasisV2::ReliableCtc));
        assert_eq!(
            (
                planned.units[1].sentence_start,
                planned.units[1].sentence_end
            ),
            (2, 3)
        );
        assert_eq!(planned.units[1].kind, BoundaryKindV2::ReliableCtc);
    }
    #[test]
    fn source_retention_keeps_exact_coarse_priority_without_swallowing_good_neighbours() {
        let (source, mut facts) = grouping();
        facts[0].confidence = 0.1;
        let whole = ReliableCoarseRange {
            sentence_start: 0,
            sentence_end: 3,
            playback: r(0, 1000),
            source_sha256: "a".repeat(64),
        };
        let planned = plan(&source, &facts, &[], &[whole], 1000, ordinary()).unwrap();
        assert_eq!(planned.units[0].kind, BoundaryKindV2::ReliableCoarse);
        assert_eq!(planned.units[0].playback, Some(r(0, 500)));
        assert_eq!(
            planned.units[0].start_basis,
            Some(BoundaryBasisV2::SourceBoundary)
        );
        assert!(planned.units[0]
            .issues
            .contains(&BoundaryIssueV2::CoarseRangeUnavailable));
        assert_eq!(planned.units[1].kind, BoundaryKindV2::ReliableCtc);
        let local = ReliableCoarseRange {
            sentence_start: 0,
            sentence_end: 2,
            playback: r(50, 550),
            source_sha256: "b".repeat(64),
        };
        let resolved = plan(&source, &facts, &[], &[local], 1000, ordinary()).unwrap();
        assert_eq!(resolved.units[0].playback, Some(r(50, 550)));
        assert_eq!(resolved.units[0].coarse_source_sha256, Some("b".repeat(64)));
        assert_eq!(
            resolved.units[0].start_basis,
            Some(BoundaryBasisV2::ReliableCoarse)
        );
        assert!(!resolved.units[0].word_timing_verified);
    }
    #[test]
    fn conflicting_coarse_evidence_cannot_trim_a_strong_word_or_swallow_a_good_neighbour() {
        let (source, mut facts) = grouping();
        facts[0].confidence = 0.1;
        for range in [r(50, 480), r(50, 750)] {
            let local = ReliableCoarseRange {
                sentence_start: 0,
                sentence_end: 2,
                playback: range,
                source_sha256: "c".repeat(64),
            };
            let planned = plan(&source, &facts, &[], &[local], 1000, ordinary()).unwrap();
            assert_eq!(planned.units[0].playback, Some(r(0, 500)));
            assert_eq!(planned.units[0].kind, BoundaryKindV2::ReliableCoarse);
            assert_eq!(
                planned.units[0].start_basis,
                Some(BoundaryBasisV2::SourceBoundary)
            );
            assert!(planned.units[0]
                .issues
                .contains(&BoundaryIssueV2::CoarseEvidenceConflict));
            assert_eq!(planned.units[1].playback, Some(r(700, 900)));
        }
    }
    #[test]
    fn absent_vad_frames_are_never_invented_silence_between_weak_words() {
        let source = sentences(&[(0, 1), (1, 2)]);
        let facts = words(&[(100, 300, 0.1), (600, 800, 0.1)]);
        let frames = [
            f(0, 100, 0.0),
            f(100, 300, 0.9),
            f(400, 500, 0.0),
            f(600, 800, 0.9),
            f(800, 1000, 0.0),
        ];
        let planned = plan(&source, &facts, &frames, &[], 1000, ordinary()).unwrap();
        assert_eq!(planned.units.len(), 1);
        assert_eq!(planned.units[0].unresolved_boundaries, [0]);
        assert_eq!(planned.units[0].kind, BoundaryKindV2::ReliableCoarse);
        assert!(planned.units[0]
            .issues
            .contains(&BoundaryIssueV2::MissingVadCoverage));
    }
    #[test]
    fn hard_invalid_words_frames_coverage_and_coarse_metadata_return_no_plan() {
        let source = sentences(&[(0, 1), (1, 2)]);
        let facts = words(&[(100, 300, 0.9), (400, 600, 0.9)]);
        for bad in [
            words(&[(100, 100, 0.9), (400, 600, 0.9)]),
            words(&[(100, 500, 0.9), (400, 600, 0.9)]),
            words(&[(100, 300, f64::NAN), (400, 600, 0.9)]),
            words(&[(100, 300, 0.9), (400, 1100, 0.9)]),
        ] {
            assert!(plan(&source, &bad, &[], &[], 1000, ordinary()).is_err());
        }
        for frames in [
            vec![f(0, 100, f32::NAN)],
            vec![f(0, 500, 0.1), f(400, 600, 0.1)],
            vec![f(0, 1001, 0.1)],
        ] {
            assert!(plan(&source, &facts, &frames, &[], 1000, ordinary()).is_err());
        }
        let mut bad_source = source.clone();
        bad_source[1].word_start = 0;
        assert!(plan(&bad_source, &facts, &[], &[], 1000, ordinary()).is_err());
        for coarse in [
            ReliableCoarseRange {
                sentence_start: 0,
                sentence_end: 2,
                playback: r(50, 1100),
                source_sha256: "a".repeat(64),
            },
            ReliableCoarseRange {
                sentence_start: 0,
                sentence_end: 3,
                playback: r(50, 700),
                source_sha256: "a".repeat(64),
            },
            ReliableCoarseRange {
                sentence_start: 0,
                sentence_end: 2,
                playback: r(50, 700),
                source_sha256: "fake".into(),
            },
        ] {
            assert!(plan(&source, &facts, &[], &[coarse], 1000, ordinary()).is_err());
        }
    }
    #[test]
    fn unpunctuated_tail_remains_explicit_even_with_reliable_ctc_bounds() {
        let mut source = sentences(&[(0, 1)]);
        source[0].ending = SentenceEnding::UnpunctuatedTail;
        let facts = words(&[(100, 300, 0.9)]);
        let planned = plan(&source, &facts, &[], &[], 500, ordinary()).unwrap();
        assert_eq!(planned.units[0].kind, BoundaryKindV2::ReliableCtc);
        assert!(planned.units[0]
            .issues
            .contains(&BoundaryIssueV2::UnpunctuatedTail));
        assert_eq!(source[0].ending, SentenceEnding::UnpunctuatedTail);
    }
    #[test]
    fn new_planning_preserves_the_old_review_gate_and_original_facts() {
        let source = sentences(&[(0, 1), (1, 2)]);
        let facts = words(&[(100, 300, 0.1), (400, 600, 0.1)]);
        let old = sentence_timing_review::evaluate(&source, &facts, 1000).unwrap();
        assert!(old
            .sentences
            .iter()
            .all(|candidate| !candidate.eligible_for_listening_confirmation));
        let frames = [
            f(0, 100, 0.0),
            f(100, 300, 0.9),
            f(300, 400, 0.0),
            f(400, 600, 0.9),
            f(600, 1000, 0.0),
        ];
        let planned = plan(&source, &facts, &frames, &[], 1000, ordinary()).unwrap();
        assert!(planned.units.iter().all(|unit| unit.playback.is_some()));
        assert_eq!(
            old,
            sentence_timing_review::evaluate(&source, &facts, 1000).unwrap()
        );
        assert_eq!(planned.recipe, SENTENCE_BOUNDARY_RECIPE_V2);
        assert_ne!(planned.recipe, sentence_timing_review::REVIEW_RECIPE);
    }
}
