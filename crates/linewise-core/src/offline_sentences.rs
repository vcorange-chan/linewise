//! Deterministic English sentence candidates over one continuous transcript.
//!
//! This module does not consume subtitle rows or audio chunks. Callers must
//! assemble their original text first and keep its source mapping separately.
//! Output ranges partition the original UTF-8 bytes without normalization,
//! dropped whitespace, invented punctuation, timestamps or semantic rewriting.
//! A terminal mark is evidence of punctuation, not proof of grammatical or
//! semantic completeness. Ambiguous abbreviations are kept together unless a
//! recognizable sentence starter follows; missing punctuation remains a tail.

use serde::{Deserialize, Serialize};

pub const ENGLISH_OFFLINE_SENTENCE_RECIPE: &str = "english-offline-sentences-v1";

/// Explicit opt-in publication policy. It never rewrites already admitted
/// historical jobs and does not imply language-independent grammar detection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SentenceUnitPolicy {
    SentenceFirstV1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SentenceEnding {
    TerminalPunctuation,
    UnpunctuatedTail,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineSentenceSpan {
    pub start: usize,
    pub end: usize,
    pub ending: SentenceEnding,
}

/// Return contiguous original-byte ranges, including every space and newline.
/// Whitespace after a boundary belongs to the next span, except that final
/// whitespace stays with the preceding span. An all-whitespace input is one
/// unpunctuated span; empty input has no spans.
pub fn english_sentence_spans(text: &str) -> Vec<OfflineSentenceSpan> {
    let chars: Vec<_> = text.char_indices().collect();
    let mut spans = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < chars.len() {
        let (byte, ch) = chars[index];
        if !matches!(ch, '.' | '!' | '?') {
            index += 1;
            continue;
        }
        if ch == '.' && period_continues(text, &chars, index) {
            index += 1;
            continue;
        }
        let next = after_terminal(&chars, index);
        // A quoted sentence may be followed by a lower-case reporting clause:
        // `"Why?" she asked.` Keep that clause with its quote.
        let closed_quote = chars[index + 1..next]
            .iter()
            .any(|(_, c)| matches!(c, '"' | '\'' | '”' | '’' | '»'));
        if closed_quote
            && next_word(text, end_byte(text, &chars, next))
                .chars()
                .next()
                .is_some_and(char::is_lowercase)
        {
            index = next;
            continue;
        }
        let end = end_byte(text, &chars, next);
        // A punctuation-only prefix is still preserved as its own candidate;
        // downstream content validation decides whether it is useful speech.
        debug_assert!(byte >= start);
        spans.push(OfflineSentenceSpan {
            start,
            end,
            ending: SentenceEnding::TerminalPunctuation,
        });
        start = end;
        index = next;
    }
    if start < text.len() {
        if text[start..].trim().is_empty() && !spans.is_empty() {
            spans.last_mut().unwrap().end = text.len();
        } else {
            spans.push(OfflineSentenceSpan {
                start,
                end: text.len(),
                ending: SentenceEnding::UnpunctuatedTail,
            });
        }
    }
    spans
}

fn closing(ch: char) -> bool {
    matches!(ch, '"' | '\'' | ')' | ']' | '}' | '”' | '’' | '»')
}

fn after_terminal(chars: &[(usize, char)], mut index: usize) -> usize {
    while index < chars.len()
        && (matches!(chars[index].1, '.' | '!' | '?') || closing(chars[index].1))
    {
        index += 1;
    }
    index
}

fn end_byte(text: &str, chars: &[(usize, char)], index: usize) -> usize {
    chars.get(index).map_or(text.len(), |(byte, _)| *byte)
}

fn next_word(text: &str, from: usize) -> &str {
    let rest = text[from..].trim_start_matches(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '(' | '[' | '{' | '“' | '‘' | '«')
    });
    let end = rest
        .find(|c: char| !c.is_alphabetic())
        .unwrap_or(rest.len());
    &rest[..end]
}

fn sentence_starter(word: &str) -> bool {
    matches!(
        word,
        "I" | "We"
            | "You"
            | "He"
            | "She"
            | "They"
            | "It"
            | "The"
            | "This"
            | "That"
            | "These"
            | "Those"
            | "Then"
            | "Next"
            | "However"
            | "Finally"
            | "Now"
            | "Meanwhile"
            | "But"
            | "And"
            | "So"
    )
}

fn period_continues(text: &str, chars: &[(usize, char)], index: usize) -> bool {
    let previous = index.checked_sub(1).map(|i| chars[i].1);
    let following = chars.get(index + 1).map(|(_, c)| *c);
    if previous.is_some_and(|c| c.is_ascii_digit()) && following.is_some_and(|c| c.is_ascii_digit())
    {
        return true;
    }
    // Ellipses mark hesitation or omission rather than a certain sentence end.
    if previous == Some('.') || following == Some('.') {
        return true;
    }
    // Internal dots in domains, initials and dotted abbreviations.
    if following.is_some_and(|c| !c.is_whitespace() && !closing(c)) {
        return true;
    }
    let after = after_terminal(chars, index);
    let rest = &text[end_byte(text, chars, after)..];
    let next = next_word(text, end_byte(text, chars, after));
    if rest.trim().is_empty() {
        return false;
    }
    let byte = chars[index].0;
    let mut token_start = byte;
    // Abbreviation lookbehind is bounded. A longer token is not normalized or
    // truncated in output; only the small exception lookup is bounded.
    for (pos, ch) in text[..byte].char_indices().rev().take(64) {
        if ch.is_ascii_alphabetic() || ch == '.' {
            token_start = pos;
        } else {
            break;
        }
    }
    let token = &text[token_start..byte];
    let lower = token.to_ascii_lowercase();
    // `No. 7` is a numbered reference, whereas `No. It does not apply.`
    // contains a complete spoken answer. The following token may be numeric.
    if lower == "no" {
        return rest
            .trim_start()
            .starts_with(|ch: char| ch.is_ascii_digit());
    }
    if matches!(
        lower.as_str(),
        "mr" | "mrs"
            | "ms"
            | "dr"
            | "prof"
            | "sr"
            | "jr"
            | "st"
            | "vs"
            | "e.g"
            | "i.e"
            | "cf"
            | "fig"
            | "eq"
            | "sec"
            | "vol"
            | "dept"
    ) {
        return true;
    }
    let initial = token.len() == 1 && token.as_bytes()[0].is_ascii_uppercase();
    let acronym = token.contains('.')
        && token
            .split('.')
            .all(|part| part.len() == 1 && part.as_bytes()[0].is_ascii_alphabetic());
    let ambiguous = matches!(lower.as_str(), "etc" | "a.m" | "p.m" | "ph.d") || initial || acronym;
    if ambiguous {
        return !sentence_starter(next);
    }
    numbered_list_prefix(text, byte)
}

fn numbered_list_prefix(text: &str, period: usize) -> bool {
    // Do not rescan an entire newline-free transcript at every period. Only a
    // short line prefix can be a numbered-list marker; an exceptionally long
    // number/indent remains ambiguous and is conservatively not a list marker.
    let (mut digits, mut leading_whitespace) = (false, false);
    for (byte, ch) in text[..period].char_indices().rev().take(64) {
        if ch == '\n' {
            return digits;
        }
        if ch.is_ascii_digit() {
            if leading_whitespace {
                return false;
            }
            digits = true;
        } else if ch.is_whitespace() {
            if digits {
                leading_whitespace = true;
            }
        } else {
            return false;
        }
        if byte == 0 {
            return digits;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(text: &str) -> Vec<&str> {
        let spans = english_sentence_spans(text);
        let mut cursor = 0;
        for span in &spans {
            assert_eq!(span.start, cursor);
            assert!(span.end > span.start);
            assert!(text.is_char_boundary(span.start) && text.is_char_boundary(span.end));
            cursor = span.end;
        }
        assert_eq!(cursor, text.len());
        let result: Vec<_> = spans.iter().map(|s| &text[s.start..s.end]).collect();
        assert_eq!(result.concat(), text);
        result
    }

    #[test]
    fn ordinary_sentences_preserve_all_whitespace() {
        assert_eq!(
            split("  Hello world.\r\nNext sentence!  Is it ready?\t "),
            ["  Hello world.", "\r\nNext sentence!", "  Is it ready?\t "]
        );
    }

    #[test]
    fn subtitle_and_chunk_newlines_are_not_sentence_boundaries() {
        let text = "Today we are going to\ndiscuss matrices.\nFirst, let's review\nthe definition.";
        assert_eq!(
            split(text),
            [
                "Today we are going to\ndiscuss matrices.",
                "\nFirst, let's review\nthe definition.",
            ]
        );
    }

    #[test]
    fn titles_dotted_abbreviations_and_decimals_do_not_fragment_sentences() {
        let text = "Dr. Smith and Mr. Jones explain section 3.5, e.g. matrices, i.e. arrays. Next we practise.";
        assert_eq!(
            split(text),
            [
                "Dr. Smith and Mr. Jones explain section 3.5, e.g. matrices, i.e. arrays.",
                " Next we practise.",
            ]
        );
    }

    #[test]
    fn acronym_continuation_and_sentence_ending_abbreviation_are_distinguished() {
        assert_eq!(
            split("The U.S. Army arrived. We live in the U.S. Next we travel."),
            [
                "The U.S. Army arrived.",
                " We live in the U.S.",
                " Next we travel.",
            ]
        );
        assert_eq!(
            split("Bring pens, etc. Then start."),
            ["Bring pens, etc.", " Then start."]
        );
        // Unknown proper nouns following abbreviations are conservatively kept
        // together; the rule does not claim to resolve this semantic ambiguity.
        assert_eq!(
            split("We visited the U.S. Alice came too."),
            ["We visited the U.S. Alice came too."]
        );
    }

    #[test]
    fn names_with_initials_and_clock_abbreviations_are_preserved() {
        assert_eq!(
            split("J. R. Smith arrives at 3 p.m. today. He leaves at 5 p.m. Next we meet."),
            [
                "J. R. Smith arrives at 3 p.m. today.",
                " He leaves at 5 p.m.",
                " Next we meet.",
            ]
        );
    }

    #[test]
    fn quotes_brackets_and_repeated_terminal_marks_stay_with_the_sentence() {
        assert_eq!(
            split("He said, “Go!” Next we heard (really?!). Done."),
            ["He said, “Go!”", " Next we heard (really?!).", " Done.",]
        );
        assert_eq!(
            split("\"Why?\" she asked. \"Stop!\" he replied."),
            ["\"Why?\" she asked.", " \"Stop!\" he replied.",]
        );
    }

    #[test]
    fn ellipses_are_not_asserted_to_be_complete_sentences() {
        assert_eq!(
            split("Well... perhaps we can try. Wait..."),
            ["Well... perhaps we can try.", " Wait..."]
        );
        let spans = english_sentence_spans("Wait...");
        assert_eq!(spans[0].ending, SentenceEnding::UnpunctuatedTail);
    }

    #[test]
    fn unfinished_tail_and_long_unpunctuated_text_are_not_force_split() {
        let text = "One complete sentence. Then we are going to";
        assert_eq!(
            split(text),
            ["One complete sentence.", " Then we are going to"]
        );
        let spans = english_sentence_spans(text);
        assert_eq!(spans[1].ending, SentenceEnding::UnpunctuatedTail);
        let long = "without punctuation ".repeat(10_000);
        assert_eq!(split(&long).len(), 1);
    }

    #[test]
    fn unicode_boundaries_and_original_punctuation_are_preserved() {
        assert_eq!(
            split("Émile said ‘café.’ Next comes naïve text. 👋 unfinished"),
            [
                "Émile said ‘café.’",
                " Next comes naïve text.",
                " 👋 unfinished",
            ]
        );
    }

    #[test]
    fn urls_emails_and_numbered_list_markers_are_not_split_inside() {
        assert_eq!(
            split("1. Visit example.com or a.b@example.org.\n2. Start now."),
            [
                "1. Visit example.com or a.b@example.org.",
                "\n2. Start now.",
            ]
        );
    }

    #[test]
    fn numbered_references_differ_from_a_spoken_no() {
        assert_eq!(
            split("See Fig. 2 and Eq. 3.5 in No. 7. No. It does not apply."),
            [
                "See Fig. 2 and Eq. 3.5 in No. 7.",
                " No.",
                " It does not apply."
            ]
        );
    }

    #[test]
    fn long_newline_free_transcript_keeps_each_sentence_and_every_byte() {
        let text = "One complete sentence. ".repeat(20_000);
        let sentences = split(&text);
        assert_eq!(sentences.len(), 20_000);
        assert_eq!(sentences[0], "One complete sentence.");
        assert_eq!(sentences.last().unwrap(), &" One complete sentence. ");
    }

    #[test]
    fn bounded_list_prefix_preserves_indent_but_not_internal_spaces() {
        assert_eq!(
            split(" \t12 . First item.\n\u{2003}3. Next item."),
            [" \t12 . First item.", "\n\u{2003}3. Next item."]
        );
        assert!(!numbered_list_prefix("12 34", 5));
        assert!(!numbered_list_prefix("a long sentence 12", 18));
        assert!(numbered_list_prefix("12", 2));
        assert!(numbered_list_prefix("   12  ", 7));
        // Beyond the bounded recognition context, retain text without claiming
        // an arbitrarily long numeral is a numbered-list marker.
        let long_number = "1".repeat(65);
        assert!(!numbered_list_prefix(&long_number, long_number.len()));
    }

    #[test]
    fn empty_whitespace_and_punctuation_only_inputs_are_lossless() {
        assert!(split("").is_empty());
        assert_eq!(split(" \r\n\t"), [" \r\n\t"]);
        assert_eq!(split("?!"), ["?!"]);
    }

    #[test]
    fn punctuation_ranges_do_not_claim_semantic_completeness() {
        let spans = english_sentence_spans("Because. unfinished");
        assert_eq!(spans[0].ending, SentenceEnding::TerminalPunctuation);
        assert_eq!(spans[1].ending, SentenceEnding::UnpunctuatedTail);
        assert_eq!(
            ENGLISH_OFFLINE_SENTENCE_RECIPE,
            "english-offline-sentences-v1"
        );
    }
}
