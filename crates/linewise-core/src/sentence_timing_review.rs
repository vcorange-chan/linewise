//! Read-only sentence listening candidates from complete, legal word facts.
//! No tokenizer, timing repair, padding, IO, course mutation or acceptance occurs.
//! The caller must bind each original source slice and lexical mapping first.
use crate::offline_sentences::SentenceEnding;
use serde::{Deserialize, Serialize};

pub const REVIEW_RECIPE: &str = "sentence-timing-review-v1";
/// The historical word gate is reused only for the review issues below. This
/// does not change strict CTC acceptance or make interior low words trustworthy.
pub const HISTORICAL_MIN_WORD_CONFIDENCE: f64 = 0.5;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewWord {
    pub word_index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub confidence: f64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewSentence {
    pub source_sentence_index: usize,
    /// UTF-8 byte offsets within that original source sentence, not scalars.
    pub source_start: usize,
    pub source_end: usize,
    pub text: String,
    pub ending: SentenceEnding,
    pub word_start: usize,
    pub word_end: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SentenceTimingIssue {
    LowStartAnchor,
    LowEndAnchor,
    LowPreviousAnchor,
    LowNextAnchor,
    SourceEdge,
    UnpunctuatedTail,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceTimingCandidate {
    pub sentence_index: usize,
    pub source_sentence_index: usize,
    pub source_start: usize,
    pub source_end: usize,
    pub text: String,
    pub ending: SentenceEnding,
    pub word_start: usize,
    pub word_end: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub low_word_indices: Vec<usize>,
    pub issues: Vec<SentenceTimingIssue>,
    pub eligible_for_listening_confirmation: bool,
    /// Always false for this projection; no human decision has been supplied.
    pub production_accepted: bool,
    pub human_listening_performed: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentenceTimingReview {
    pub recipe: String,
    pub historical_min_word_confidence: f64,
    pub word_count: usize,
    pub low_word_count: usize,
    pub sentences: Vec<SentenceTimingCandidate>,
}

/// Partition all supplied words in source order and project their unchanged
/// outer times. Missing neighboring words are not weak anchors. Only an exact
/// start at zero or end at duration is a source-edge issue; no ms margin exists.
///
/// Source indices start at zero. Within each source sentence the byte ranges
/// start at zero and remain contiguous; moving to the next source resets the
/// byte offset. Actual source length/spelling and word-token correspondence are
/// the caller's responsibility because this pure input carries no source book.
/// A structurally invalid input returns no partial review or playable subtitle.
pub fn evaluate(
    sentences: &[ReviewSentence],
    words: &[ReviewWord],
    duration_ms: u64,
) -> Result<SentenceTimingReview, &'static str> {
    if duration_ms == 0 {
        return Err("sentence_timing_review_invalid_duration");
    }
    if words.is_empty() || sentences.is_empty() {
        return Err("sentence_timing_review_incomplete_coverage");
    }
    let mut previous_end = 0;
    for (index, word) in words.iter().enumerate() {
        if word.word_index != index
            || word.start_ms >= word.end_ms
            || word.end_ms > duration_ms
            || word.start_ms < previous_end
            || !word.confidence.is_finite()
            || !(0.0..=1.0).contains(&word.confidence)
        {
            return Err("sentence_timing_review_invalid_word_evidence");
        }
        previous_end = word.end_ms;
    }
    let mut next_word = 0;
    let mut source_index = 0;
    let mut source_end = 0;
    for (index, sentence) in sentences.iter().enumerate() {
        if sentence.word_start != next_word
            || sentence.word_end <= next_word
            || sentence.word_end > words.len()
        {
            return Err("sentence_timing_review_incomplete_coverage");
        }
        if sentence.text.is_empty()
            || sentence.source_end.checked_sub(sentence.source_start) != Some(sentence.text.len())
        {
            return Err("sentence_timing_review_invalid_source_range");
        }
        if index == 0 {
            if sentence.source_sentence_index != 0 || sentence.source_start != 0 {
                return Err("sentence_timing_review_invalid_source_range");
            }
        } else if sentence.source_sentence_index == source_index {
            if sentence.source_start != source_end {
                return Err("sentence_timing_review_invalid_source_range");
            }
        } else if Some(sentence.source_sentence_index) != source_index.checked_add(1)
            || sentence.source_start != 0
        {
            return Err("sentence_timing_review_invalid_source_range");
        }
        next_word = sentence.word_end;
        source_index = sentence.source_sentence_index;
        source_end = sentence.source_end;
    }
    if next_word != words.len() {
        return Err("sentence_timing_review_incomplete_coverage");
    }
    let candidates = sentences
        .iter()
        .enumerate()
        .map(|(index, sentence)| {
            let first = &words[sentence.word_start];
            let last = &words[sentence.word_end - 1];
            let mut issues = Vec::new();
            if first.confidence < HISTORICAL_MIN_WORD_CONFIDENCE {
                issues.push(SentenceTimingIssue::LowStartAnchor);
            }
            if last.confidence < HISTORICAL_MIN_WORD_CONFIDENCE {
                issues.push(SentenceTimingIssue::LowEndAnchor);
            }
            if sentence
                .word_start
                .checked_sub(1)
                .and_then(|previous| words.get(previous))
                .is_some_and(|word| word.confidence < HISTORICAL_MIN_WORD_CONFIDENCE)
            {
                issues.push(SentenceTimingIssue::LowPreviousAnchor);
            }
            if words
                .get(sentence.word_end)
                .is_some_and(|word| word.confidence < HISTORICAL_MIN_WORD_CONFIDENCE)
            {
                issues.push(SentenceTimingIssue::LowNextAnchor);
            }
            if first.start_ms == 0 || last.end_ms == duration_ms {
                issues.push(SentenceTimingIssue::SourceEdge);
            }
            if sentence.ending == SentenceEnding::UnpunctuatedTail {
                issues.push(SentenceTimingIssue::UnpunctuatedTail);
            }
            SentenceTimingCandidate {
                sentence_index: index,
                source_sentence_index: sentence.source_sentence_index,
                source_start: sentence.source_start,
                source_end: sentence.source_end,
                text: sentence.text.clone(),
                ending: sentence.ending,
                word_start: sentence.word_start,
                word_end: sentence.word_end,
                start_ms: first.start_ms,
                end_ms: last.end_ms,
                low_word_indices: words[sentence.word_start..sentence.word_end]
                    .iter()
                    .filter(|word| word.confidence < HISTORICAL_MIN_WORD_CONFIDENCE)
                    .map(|word| word.word_index)
                    .collect(),
                eligible_for_listening_confirmation: issues.is_empty(),
                issues,
                production_accepted: false,
                human_listening_performed: false,
            }
        })
        .collect();
    Ok(SentenceTimingReview {
        recipe: REVIEW_RECIPE.into(),
        historical_min_word_confidence: HISTORICAL_MIN_WORD_CONFIDENCE,
        word_count: words.len(),
        low_word_count: words
            .iter()
            .filter(|word| word.confidence < HISTORICAL_MIN_WORD_CONFIDENCE)
            .count(),
        sentences: candidates,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn word(index: usize, start: u64, end: u64, confidence: f64) -> ReviewWord {
        ReviewWord {
            word_index: index,
            start_ms: start,
            end_ms: end,
            confidence,
        }
    }
    fn sentence(text: &str, start: usize, word_start: usize, word_end: usize) -> ReviewSentence {
        ReviewSentence {
            source_sentence_index: 0,
            source_start: start,
            source_end: start + text.len(),
            text: text.into(),
            ending: SentenceEnding::TerminalPunctuation,
            word_start,
            word_end,
        }
    }
    #[test]
    fn interior_low_word_remains_untrusted_but_does_not_veto_listening_candidate() {
        let words = vec![
            word(0, 100, 200, 0.9),
            word(1, 250, 400, 0.2),
            word(2, 450, 700, 0.95),
        ];
        let source = vec![sentence(" A soft word.", 0, 0, 3)];
        let before = words.clone();
        let review = evaluate(&source, &words, 1000).unwrap();
        assert_eq!(words, before);
        assert_eq!(review.word_count, 3);
        assert_eq!(review.low_word_count, 1);
        let candidate = &review.sentences[0];
        assert_eq!((candidate.start_ms, candidate.end_ms), (100, 700));
        assert_eq!(candidate.low_word_indices, [1]);
        assert!(candidate.issues.is_empty());
        assert!(candidate.eligible_for_listening_confirmation);
        assert!(!candidate.production_accepted);
        assert!(!candidate.human_listening_performed);
    }
    #[test]
    fn both_neighboring_weak_anchors_are_reported_without_modifying_boundaries() {
        let source = vec![
            sentence("A.", 0, 0, 1),
            sentence(" B.", 2, 1, 2),
            sentence(" C.", 5, 2, 3),
        ];
        let words = vec![
            word(0, 20, 40, 0.2),
            word(1, 50, 70, 0.9),
            word(2, 80, 100, 0.3),
        ];
        let review = evaluate(&source, &words, 120).unwrap();
        assert_eq!(
            review.sentences[1].issues,
            [
                SentenceTimingIssue::LowPreviousAnchor,
                SentenceTimingIssue::LowNextAnchor
            ]
        );
        assert!(!review.sentences[1].eligible_for_listening_confirmation);
        assert_eq!(
            (review.sentences[1].start_ms, review.sentences[1].end_ms),
            (50, 70)
        );
        assert_eq!(
            review.sentences[0].issues,
            [
                SentenceTimingIssue::LowStartAnchor,
                SentenceTimingIssue::LowEndAnchor
            ]
        );
        assert_eq!(review.low_word_count, 2);
    }
    #[test]
    fn historical_half_threshold_is_inclusive_and_no_missing_neighbor_penalty_exists() {
        let words = [word(0, 1, 999, 0.5)];
        let review = evaluate(&[sentence("One.", 0, 0, 1)], &words, 1000).unwrap();
        assert_eq!(review.low_word_count, 0);
        assert!(review.sentences[0].issues.is_empty());
        assert!(review.sentences[0].eligible_for_listening_confirmation);
    }
    #[test]
    fn exact_source_edges_are_flagged_once_without_a_padding_heuristic() {
        for (start, end) in [(0, 999), (1, 1000), (0, 1000)] {
            let review = evaluate(
                &[sentence("One.", 0, 0, 1)],
                &[word(0, start, end, 0.9)],
                1000,
            )
            .unwrap();
            assert_eq!(
                review.sentences[0].issues,
                [SentenceTimingIssue::SourceEdge]
            );
            assert_eq!(
                (review.sentences[0].start_ms, review.sentences[0].end_ms),
                (start, end)
            );
            assert!(!review.sentences[0].eligible_for_listening_confirmation);
        }
    }
    #[test]
    fn unfinished_tail_is_preserved_and_never_claimed_as_a_confirmable_complete_sentence() {
        let mut source = sentence("  Then we are going to\t ", 0, 0, 1);
        source.ending = SentenceEnding::UnpunctuatedTail;
        let review = evaluate(&[source.clone()], &[word(0, 10, 100, 0.9)], 1000).unwrap();
        let candidate = &review.sentences[0];
        assert_eq!(candidate.text, source.text);
        assert_eq!(candidate.ending, source.ending);
        assert_eq!(candidate.issues, [SentenceTimingIssue::UnpunctuatedTail]);
        assert!(!candidate.eligible_for_listening_confirmation);
        assert!(!candidate.production_accepted);
    }
    #[test]
    fn invalid_word_indices_intervals_scores_order_and_duration_return_no_review() {
        let source = [sentence("A B.", 0, 0, 2)];
        let valid = vec![word(0, 100, 200, 0.9), word(1, 300, 400, 0.9)];
        for edit in [
            |words: &mut Vec<ReviewWord>| {
                words[1].word_index = 0;
            },
            |words: &mut Vec<ReviewWord>| {
                words[1].word_index = 2;
            },
            |words: &mut Vec<ReviewWord>| {
                words[1].end_ms = words[1].start_ms;
            },
            |words: &mut Vec<ReviewWord>| {
                words[1].end_ms = 1001;
            },
            |words: &mut Vec<ReviewWord>| {
                words[1].start_ms = 199;
            },
            |words: &mut Vec<ReviewWord>| {
                words[1].confidence = f64::NAN;
            },
            |words: &mut Vec<ReviewWord>| {
                words[1].confidence = f64::INFINITY;
            },
            |words: &mut Vec<ReviewWord>| {
                words[1].confidence = -0.1;
            },
            |words: &mut Vec<ReviewWord>| {
                words[1].confidence = 1.1;
            },
        ] {
            let mut invalid = valid.clone();
            edit(&mut invalid);
            assert_eq!(
                evaluate(&source, &invalid, 1000).unwrap_err(),
                "sentence_timing_review_invalid_word_evidence"
            );
        }
        assert!(evaluate(&source, &valid, 0).is_err());
        assert!(evaluate(&source, &[], 1000).is_err());
    }
    #[test]
    fn partial_overlapping_or_out_of_order_sentence_word_coverage_is_rejected() {
        let words = [word(0, 100, 200, 0.9), word(1, 300, 400, 0.9)];
        for source in [
            vec![],
            vec![sentence("A.", 0, 0, 1)],
            vec![sentence("A B.", 0, 1, 2)],
            vec![sentence("A B.", 0, 0, 3)],
            vec![sentence("A B.", 0, 0, 0)],
            vec![sentence("A.", 0, 0, 1), sentence(" B.", 2, 0, 2)],
        ] {
            assert_eq!(
                evaluate(&source, &words, 1000).unwrap_err(),
                "sentence_timing_review_incomplete_coverage"
            );
        }
    }
    #[test]
    fn source_ranges_are_contiguous_utf8_bytes_and_source_indices_are_complete() {
        let words = [word(0, 100, 200, 0.9), word(1, 300, 400, 0.9)];
        let first = sentence("É.", 0, 0, 1);
        let mut second = sentence(" Next!", 0, 1, 2);
        second.source_sentence_index = 1;
        let review = evaluate(&[first.clone(), second.clone()], &words, 1000).unwrap();
        assert_eq!(review.sentences[0].source_end, 3);
        assert_eq!(review.sentences[1].source_sentence_index, 1);
        assert_eq!(review.sentences[1].source_start, 0);
        for edit in [
            |sentences: &mut Vec<ReviewSentence>| {
                sentences[0].source_end = 2;
            },
            |sentences: &mut Vec<ReviewSentence>| {
                sentences[0].source_start = 1;
            },
            |sentences: &mut Vec<ReviewSentence>| {
                sentences[0].source_sentence_index = 1;
            },
            |sentences: &mut Vec<ReviewSentence>| {
                sentences[1].source_sentence_index = 2;
            },
            |sentences: &mut Vec<ReviewSentence>| {
                sentences[1].source_sentence_index = 0;
            },
            |sentences: &mut Vec<ReviewSentence>| {
                sentences[1].source_start = 1;
                sentences[1].source_end += 1;
            },
        ] {
            let mut invalid = vec![first.clone(), second.clone()];
            edit(&mut invalid);
            assert_eq!(
                evaluate(&invalid, &words, 1000).unwrap_err(),
                "sentence_timing_review_invalid_source_range"
            );
        }
    }
    #[test]
    fn serialized_review_is_explicitly_unaccepted_and_issue_names_are_stable() {
        let mut source = sentence("Wait", 0, 0, 1);
        source.ending = SentenceEnding::UnpunctuatedTail;
        let review = evaluate(&[source], &[word(0, 0, 100, 0.2)], 100).unwrap();
        let json = serde_json::to_value(&review).unwrap();
        assert_eq!(json["recipe"], REVIEW_RECIPE);
        assert_eq!(
            json["sentences"][0]["issues"],
            serde_json::json!([
                "low_start_anchor",
                "low_end_anchor",
                "source_edge",
                "unpunctuated_tail"
            ])
        );
        assert_eq!(json["sentences"][0]["production_accepted"], false);
        assert_eq!(json["sentences"][0]["human_listening_performed"], false);
        assert_eq!(
            serde_json::from_value::<SentenceTimingReview>(json).unwrap(),
            review
        );
    }
}
