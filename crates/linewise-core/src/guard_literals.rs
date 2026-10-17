//! Deterministic source ranges for links and explicitly written mathematics.
//! These are lexical protections, not a replacement for named-entity recognition.
use crate::edit_script::Span;

pub(super) fn protected_spans(source: &str) -> Vec<Span> {
    let chars: Vec<char> = source.chars().collect();
    let mut spans = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        if boundary(chars[start]) {
            start += 1;
            continue;
        }
        let mut end = start + 1;
        while end < chars.len() && !boundary(chars[end]) {
            end += 1;
        }
        let token: String = chars[start..end].iter().collect();
        let lower = token.to_ascii_lowercase();
        let link = ["https://", "http://", "ftp://", "www.", "mailto:"]
            .iter()
            .any(|prefix| lower.contains(prefix));
        let email = token.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty() && domain.contains('.') && !domain.ends_with('.')
        });
        if link || email {
            spans.push(span(start, end));
        }
        start = end;
    }
    // Paired TeX delimiters preserve their entire contents, including spaces
    // and punctuation. An unclosed delimiter never manufactures a closing one.
    for (open, close) in [("$$", "$$"), ("$", "$"), ("\\(", "\\)"), ("\\[", "\\]")] {
        let open: Vec<char> = open.chars().collect();
        let close: Vec<char> = close.chars().collect();
        let mut cursor = 0;
        while cursor + open.len() <= chars.len() {
            if chars[cursor..].starts_with(&open) {
                let content = cursor + open.len();
                if let Some(end) = (content..=chars.len().saturating_sub(close.len()))
                    .find(|&i| chars[i..].starts_with(&close))
                {
                    spans.push(span(cursor, end + close.len()));
                    cursor = end + close.len();
                    continue;
                }
            }
            cursor += 1;
        }
    }
    for (index, &c) in chars.iter().enumerate() {
        if matches!(c, '√' | '∑' | '∫') {
            if let Some(right) = right_operand(&chars, index + 1) {
                spans.push(span(index, right));
            }
        }
        if matches!(
            c,
            '+' | '-'
                | '−'
                | '*'
                | '×'
                | '/'
                | '÷'
                | '^'
                | '='
                | '≠'
                | '≤'
                | '≥'
                | '≈'
                | '±'
                | '∝'
                | '∈'
                | '∉'
                | '∩'
                | '∪'
                | '→'
                | '↔'
        ) {
            if let (Some(left), Some(right)) = (
                left_operand(&chars, index),
                right_operand(&chars, index + 1),
            ) {
                spans.push(span(left, right));
            }
        }
    }
    // Standalone conventional function notation, e.g. sin(x) and f(x), has no
    // infix operator. Longer natural-language words followed by a parenthesis
    // are not assumed to be mathematical functions.
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_alphabetic() {
            i += 1;
            continue;
        }
        let begin = i;
        while i < chars.len() && chars[i].is_alphabetic() {
            i += 1;
        }
        let word: String = chars[begin..i].iter().collect();
        if (word.chars().count() == 1
            || ["sin", "cos", "tan", "log", "ln", "exp", "sqrt"].contains(&word.as_str()))
            && chars.get(i) == Some(&'(')
        {
            if let Some(end) = right_operand(&chars, i) {
                spans.push(span(begin, end));
            }
        }
    }
    spans
}

fn span(start: usize, end: usize) -> Span {
    Span {
        start: start as u32,
        end: end as u32,
    }
}
fn boundary(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '<' | '>'
                | '"'
                | '“'
                | '”'
                | '‘'
                | '’'
                | '（'
                | '）'
                | '，'
                | '。'
                | '！'
                | '？'
                | '；'
                | '「'
                | '」'
        )
}
fn atom(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '′' | '″')
}
fn horizontal_space(c: char) -> bool {
    c.is_whitespace() && !matches!(c, '\n' | '\r')
}
fn left_operand(chars: &[char], end: usize) -> Option<usize> {
    let mut i = end;
    while i > 0 && horizontal_space(chars[i - 1]) {
        i -= 1;
    }
    if i == 0 {
        return None;
    }
    if matches!(chars[i - 1], ')' | ']' | '}') {
        let close = chars[i - 1];
        let open = match close {
            ')' => '(',
            ']' => '[',
            _ => '{',
        };
        let mut depth = 1;
        i -= 1;
        while i > 0 {
            i -= 1;
            if chars[i] == close {
                depth += 1;
            }
            if chars[i] == open {
                depth -= 1;
            }
            if depth == 0 {
                return Some(i);
            }
            if matches!(chars[i], '\n' | '\r') {
                return None;
            }
        }
        return None;
    }
    let last = i;
    while i > 0 && atom(chars[i - 1]) {
        i -= 1;
    }
    (i < last).then_some(i)
}
fn right_operand(chars: &[char], start: usize) -> Option<usize> {
    let mut i = start;
    while i < chars.len() && horizontal_space(chars[i]) {
        i += 1;
    }
    let first = *chars.get(i)?;
    if matches!(first, '(' | '[' | '{') {
        let close = match first {
            '(' => ')',
            '[' => ']',
            _ => '}',
        };
        let mut depth = 1;
        i += 1;
        while i < chars.len() {
            if chars[i] == first {
                depth += 1;
            }
            if chars[i] == close {
                depth -= 1;
            }
            if depth == 0 {
                return Some(i + 1);
            }
            if matches!(chars[i], '\n' | '\r') {
                return None;
            }
            i += 1;
        }
        return None;
    }
    let begin = i;
    while i < chars.len() && atom(chars[i]) {
        i += 1;
    }
    (i > begin).then_some(i)
}
