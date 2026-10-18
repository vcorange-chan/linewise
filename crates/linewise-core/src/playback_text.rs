//! Display follows the selected text track; timing only follows existing word evidence.
use crate::{
    edit_script::{EditOpKind, EditScript, Span},
    guard::{slice_span, word_segments},
    segmentation::Sentence,
};
use serde::{Deserialize, Serialize};

type Timing = Option<(u64, u64)>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimedTextSpan {
    pub text: String,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaybackTextSpan {
    pub text: String,
    pub active: bool,
}

struct SourceWord {
    span: Span,
    timing: (u64, u64),
    evidence_index: usize,
}

fn source_words(sentence: &Sentence) -> Vec<SourceWord> {
    let words = word_segments(&sentence.raw_text);
    let mut evidence = Vec::new();
    for (index, word) in sentence.words.iter().enumerate() {
        // A service may supply actual word times without a confidence score.
        // Display still checks exact text and time consistency; this does not
        // qualify unknown confidence for destructive audio editing.
        if word.start_ms >= word.end_ms
            || word.start_ms < sentence.start_ms
            || word.end_ms > sentence.end_ms
            || word
                .confidence
                .is_some_and(|value| !value.is_finite() || !(0.0..=1.0).contains(&value))
            || (index > 0 && sentence.words[index - 1].end_ms > word.start_ms)
        {
            return vec![];
        }
        for token in word_segments(&word.text) {
            evidence.push((token.text, (word.start_ms, word.end_ms), index));
        }
    }
    if words.len() != evidence.len() || words.iter().zip(&evidence).any(|(w, e)| w.text != e.0) {
        return vec![];
    }
    words
        .into_iter()
        .zip(evidence)
        .map(|(word, (_, timing, evidence_index))| SourceWord {
            span: word.span,
            timing,
            evidence_index,
        })
        .collect()
}

fn packed(text: &str, timings: &[Timing]) -> Vec<TimedTextSpan> {
    let mut output: Vec<TimedTextSpan> = vec![];
    for (character, timing) in text.chars().zip(timings) {
        let (start_ms, end_ms) = timing.map_or((None, None), |(a, b)| (Some(a), Some(b)));
        if let Some(last) = output.last_mut() {
            if last.start_ms == start_ms && last.end_ms == end_ms {
                last.text.push(character);
                continue;
            }
        }
        output.push(TimedTextSpan {
            text: character.to_string(),
            start_ms,
            end_ms,
        });
    }
    output
}

/// No guessed word timing: unmatched evidence or changed word counts stay unhighlighted.
/// Text parts preserve whitespace, punctuation and Unicode exactly, avoiding offset units
/// in shells. An explicitly adopted ungrounded replacement gains no acoustic evidence.
pub fn timed_text(
    sentence: &Sentence,
    displayed: &str,
    script: Option<&EditScript>,
    adopted: bool,
) -> Vec<TimedTextSpan> {
    let untimed = || {
        if displayed.is_empty() {
            vec![]
        } else {
            vec![TimedTextSpan {
                text: displayed.into(),
                start_ms: None,
                end_ms: None,
            }]
        }
    };
    // Cue-only subtitles need no character-sized timing buffer or token copies.
    if sentence.words.is_empty() {
        return untimed();
    }
    let words = source_words(sentence);
    if words.is_empty() {
        return untimed();
    }
    let count = sentence.raw_text.chars().count();
    let mut original = vec![None; count];
    for word in &words {
        original[word.span.start as usize..word.span.end as usize].fill(Some(word.timing));
    }
    if displayed == sentence.raw_text {
        return packed(displayed, &original);
    }
    let Some(script) = script else {
        return untimed();
    };
    if crate::validate::validate_edit_script(&sentence.raw_text, script).is_err() {
        return untimed();
    }
    let mut projected = String::new();
    let mut timings: Vec<Timing> = vec![];
    let mut cursor = 0;
    for op in &script.ops {
        if op.src_span.start > cursor {
            projected.push_str(&slice_span(
                &sentence.raw_text,
                Span {
                    start: cursor,
                    end: op.src_span.start,
                },
            ));
            timings.extend_from_slice(&original[cursor as usize..op.src_span.start as usize]);
        }
        if op.op == EditOpKind::Keep || (op.grounded == Some(false) && !adopted) {
            projected.push_str(&slice_span(&sentence.raw_text, op.src_span));
            timings
                .extend_from_slice(&original[op.src_span.start as usize..op.src_span.end as usize]);
        } else if op.op == EditOpKind::Substitute {
            let replacement = op.new_text.as_deref().unwrap_or("");
            let mut replacement_times = vec![None; replacement.chars().count()];
            if let Some(range) = op.ts.filter(|_| op.grounded == Some(true)) {
                let covered: Vec<_> = words
                    .iter()
                    .filter(|w| w.span.start >= op.src_span.start && w.span.end <= op.src_span.end)
                    .collect();
                let tokens = word_segments(replacement);
                let selected: Vec<_> = words
                    .iter()
                    .filter(|w| {
                        (range.from_word as usize..range.to_word as usize)
                            .contains(&w.evidence_index)
                    })
                    .collect();
                if range.from_word < range.to_word
                    && range.to_word as usize <= sentence.words.len()
                    && !covered.is_empty()
                    && covered.len() == selected.len()
                    && covered.iter().zip(selected).all(|(a, b)| a.span == b.span)
                    && covered.len() == tokens.len()
                {
                    for (token, source) in tokens.iter().zip(covered) {
                        replacement_times[token.span.start as usize..token.span.end as usize]
                            .fill(Some(source.timing));
                    }
                }
            }
            projected.push_str(replacement);
            timings.extend(replacement_times);
        }
        cursor = op.src_span.end;
    }
    if (cursor as usize) < count {
        projected.push_str(&slice_span(
            &sentence.raw_text,
            Span {
                start: cursor,
                end: count as u32,
            },
        ));
        timings.extend_from_slice(&original[cursor as usize..]);
    }
    // Selection semantics remain owned by the existing edit/review implementation.
    // If an old/stale projection differs, display its actual text without inventing a map.
    if projected != displayed {
        return untimed();
    }
    packed(displayed, &timings)
}

pub fn at_position(spans: &[TimedTextSpan], position_ms: u64) -> Vec<PlaybackTextSpan> {
    spans.iter().map(|span| PlaybackTextSpan {
        text: span.text.clone(),
        active: matches!((span.start_ms, span.end_ms), (Some(a), Some(b)) if a <= position_ms && position_ms < b),
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{timing::WordSpanRange, EditOp, Reason, WordSpan};

    fn sentence() -> Sentence {
        Sentence {
            id: 0,
            first_cue_index: 0,
            last_cue_index: 0,
            start_ms: 0,
            end_ms: 700,
            raw_text: "uh go go 🙂 home.".into(),
            words: [
                (0, 80, "uh"),
                (100, 180, "go"),
                (200, 280, "go"),
                (400, 600, "home"),
            ]
            .into_iter()
            .map(|(start_ms, end_ms, text)| WordSpan {
                start_ms,
                end_ms,
                text: text.into(),
                confidence: Some(0.9),
            })
            .collect(),
            fidelity: Default::default(),
        }
    }
    fn keep(start: u32, end: u32) -> EditOp {
        EditOp {
            op: EditOpKind::Keep,
            src_span: Span { start, end },
            new_text: None,
            ts: None,
            grounded: None,
            reason: None,
        }
    }
    fn replacement(text: &str, grounded: bool) -> EditScript {
        EditScript {
            ops: vec![
                keep(0, 11),
                EditOp {
                    op: EditOpKind::Substitute,
                    src_span: Span { start: 11, end: 15 },
                    new_text: Some(text.into()),
                    ts: grounded.then_some(WordSpanRange {
                        from_word: 3,
                        to_word: 4,
                    }),
                    grounded: Some(grounded),
                    reason: Some(Reason::AsrError),
                },
                keep(15, 16),
            ],
            ..EditScript::default()
        }
    }
    fn text(parts: &[TimedTextSpan]) -> String {
        parts.iter().map(|p| p.text.as_str()).collect()
    }
    fn active(parts: &[TimedTextSpan], at: u64) -> Vec<String> {
        at_position(parts, at)
            .into_iter()
            .filter(|p| p.active)
            .map(|p| p.text)
            .collect()
    }
    #[test]
    fn repeated_words_unicode_and_exact_half_open_audio_intervals() {
        let s = sentence();
        let spans = timed_text(&s, &s.raw_text, None, false);
        assert_eq!(text(&spans), s.raw_text);
        assert_eq!(active(&spans, 100), vec!["go"]);
        assert!(active(&spans, 180).is_empty());
        assert_eq!(active(&spans, 200), vec!["go"]);
        assert_eq!(active(&spans, 400), vec!["home"]);
        assert!(active(&spans, 600).is_empty());
        let first = at_position(&spans, 100)
            .iter()
            .position(|p| p.active)
            .unwrap();
        let second = at_position(&spans, 200)
            .iter()
            .position(|p| p.active)
            .unwrap();
        assert!(first < second);
    }
    #[test]
    fn unknown_confidence_uses_supplied_word_times_without_fabricating_a_score() {
        let mut s = sentence();
        for word in &mut s.words {
            word.confidence = None;
        }
        let original_words = s.words.clone();
        let spans = timed_text(&s, &s.raw_text, None, false);
        assert_eq!(text(&spans), s.raw_text);
        assert_eq!(active(&spans, 100), vec!["go"]);
        assert!(active(&spans, 180).is_empty());
        assert_eq!(active(&spans, 400), vec!["home"]);
        assert_eq!(s.words, original_words);

        s.words[1].start_ms = 50;
        assert!(active(&timed_text(&s, &s.raw_text, None, false), 100).is_empty());
    }
    #[test]
    fn clean_delete_does_not_shift_later_timestamps_or_remove_punctuation() {
        let s = sentence();
        let script = EditScript {
            ops: vec![
                EditOp {
                    op: EditOpKind::Delete,
                    src_span: Span { start: 0, end: 3 },
                    new_text: None,
                    ts: Some(WordSpanRange {
                        from_word: 0,
                        to_word: 1,
                    }),
                    grounded: Some(true),
                    reason: Some(Reason::Filler),
                },
                keep(3, 16),
            ],
            ..EditScript::default()
        };
        let clean = crate::guard::apply_edit_script(&s.raw_text, &script);
        let spans = timed_text(&s, &clean, Some(&script), false);
        assert_eq!(text(&spans), "go go 🙂 home.");
        assert!(active(&spans, 40).is_empty());
        assert_eq!(active(&spans, 200), vec!["go"]);
        // Restore/continuous track still uses the original words and timeline.
        let raw = timed_text(&s, &s.raw_text, Some(&script), false);
        assert_eq!(active(&raw, 40), vec!["uh"]);
    }
    #[test]
    fn evidenced_one_to_one_substitution_uses_existing_source_word_time() {
        let s = sentence();
        let script = replacement("house", true);
        let clean = crate::guard::apply_edit_script(&s.raw_text, &script);
        let spans = timed_text(&s, &clean, Some(&script), false);
        assert_eq!(text(&spans), clean);
        assert_eq!(active(&spans, 450), vec!["house"]);
    }
    #[test]
    fn extra_replacement_words_and_adoption_do_not_invent_word_times() {
        let s = sentence();
        for (script, adopted) in [
            (replacement("my house", true), false),
            (replacement("house", false), true),
        ] {
            let clean = if adopted {
                crate::guard::adopt_ungrounded(&script).apply(&s.raw_text)
            } else {
                crate::guard::apply_edit_script(&s.raw_text, &script)
            };
            let spans = timed_text(&s, &clean, Some(&script), adopted);
            assert_eq!(text(&spans), clean);
            assert!(active(&spans, 450).is_empty());
            assert_eq!(active(&spans, 200), vec!["go"]);
        }
        let pending = replacement("house", false);
        assert_eq!(
            active(&timed_text(&s, &s.raw_text, Some(&pending), false), 450),
            vec!["home"]
        );
    }
    #[test]
    fn missing_mismatched_overlapping_or_nonfinite_evidence_has_no_highlight() {
        let original = sentence();
        let mut cases = vec![];
        let mut s = original.clone();
        s.words.clear();
        cases.push(s);
        let mut s = original.clone();
        s.words[1].text = "wrong".into();
        cases.push(s);
        let mut s = original.clone();
        s.words[1].start_ms = 50;
        cases.push(s);
        let mut s = original.clone();
        s.words[1].confidence = Some(f32::NAN);
        cases.push(s);
        for s in cases {
            let spans = timed_text(&s, &s.raw_text, None, false);
            assert_eq!(text(&spans), s.raw_text);
            for at in [0, 100, 200, 400, 600] {
                assert!(active(&spans, at).is_empty());
            }
        }
    }
    #[test]
    fn stale_projection_and_wrong_repeated_word_range_are_not_retimed() {
        let s = sentence();
        let mut script = replacement("house", true);
        script.ops[1].ts = Some(WordSpanRange {
            from_word: 2,
            to_word: 3,
        });
        let spans = timed_text(&s, "uh go go 🙂 house.", Some(&script), false);
        assert_eq!(text(&spans), "uh go go 🙂 house.");
        assert!(active(&spans, 450).is_empty());
        let spans = timed_text(&s, "A different selected revision", Some(&script), false);
        assert_eq!(text(&spans), "A different selected revision");
        assert!(active(&spans, 100).is_empty());
    }
}
