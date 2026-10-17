//! Deterministic source ranges for links and explicitly written mathematics.
//! These are lexical protections, not a replacement for named-entity recognition.
use crate::edit_script::Span;
use unicode_segmentation::UnicodeSegmentation;

pub(super) fn protected_spans(source: &str) -> Vec<Span> {
    let chars: Vec<char> = source.chars().collect();
    // Treat combining marks as part of their source identifier, without
    // normalizing away the original scalar offsets.
    let atoms: Vec<bool> = source
        .graphemes(true)
        .flat_map(|g| {
            let is_atom = g.chars().any(atom);
            std::iter::repeat_n(is_atom, g.chars().count())
        })
        .collect();
    let (left, right) = operand_bounds(&chars, &atoms);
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
    // Scan each delimiter family once, including unmatched input. Repeated
    // unclosed openers must not repeatedly search the rest of a long source.
    for (open, close) in [("$$", "$$"), ("$", "$"), ("\\(", "\\)"), ("\\[", "\\]")] {
        let open: Vec<char> = open.chars().collect();
        let close: Vec<char> = close.chars().collect();
        let mut cursor = 0;
        let mut pending: Option<usize> = None;
        while cursor + open.len() <= chars.len() {
            let single_dollar = open == ['$'];
            if single_dollar
                && (chars.get(cursor.wrapping_sub(1)) == Some(&'$')
                    || chars.get(cursor + 1) == Some(&'$'))
            {
                cursor += 1;
                continue;
            }
            if pending.is_some() && chars[cursor..].starts_with(&close) {
                let begin = pending.take().unwrap();
                let content = &chars[begin + open.len()..cursor];
                let currency = single_dollar
                    && chars.get(begin + 1).is_some_and(|c| c.is_numeric())
                    && chars.get(cursor + 1).is_some_and(|c| c.is_numeric());
                if !currency && (!single_dollar || dollar_math(content)) {
                    spans.push(span(begin, cursor + close.len()));
                }
                cursor += close.len();
                continue;
            }
            if chars[cursor..].starts_with(&open) {
                pending.get_or_insert(cursor);
                cursor += open.len();
                continue;
            }
            cursor += 1;
        }
    }
    for (index, &c) in chars.iter().enumerate() {
        if matches!(c, '√' | '∑' | '∫') {
            if let Some(end) = right[index + 1] {
                spans.push(span(index, end));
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
                | '<'
                | '>'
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
            if let (Some(begin), Some(end)) = (left[index], right[index + 1]) {
                spans.push(span(begin, end));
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
        while i < chars.len() && atoms[i] {
            i += 1;
        }
        let word: String = chars[begin..i].iter().collect();
        if (word.graphemes(true).count() == 1
            || ["sin", "cos", "tan", "log", "ln", "exp", "sqrt"].contains(&word.as_str()))
            && chars.get(i) == Some(&'(')
        {
            if let Some(end) = right[i] {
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
fn dollar_math(content: &[char]) -> bool {
    if content.iter().any(|c| {
        matches!(
            c,
            '+' | '-' | '−' | '=' | '<' | '>' | '\\' | '^' | '×' | '÷' | '√'
        )
    }) {
        return true;
    }
    let text: String = content.iter().collect();
    let trimmed = text.trim();
    !trimmed.is_empty() && !trimmed.chars().any(char::is_whitespace)
}
fn unary(c: char) -> bool {
    matches!(c, '+' | '-' | '−' | '√' | '∑' | '∫')
}

/// Constant-time operand lookup after linear preprocessing. Balanced groups
/// and arbitrarily long unary chains must not cause repeated suffix scans.
fn operand_bounds(chars: &[char], atoms: &[bool]) -> (Vec<Option<usize>>, Vec<Option<usize>>) {
    let mut pairs = vec![None; chars.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (i, &c) in chars.iter().enumerate() {
        if matches!(c, '\n' | '\r') {
            stack.clear();
        }
        if matches!(c, '(' | '[' | '{') {
            stack.push(i);
        }
        if matches!(c, ')' | ']' | '}') {
            if let Some(open) = stack.pop() {
                if matches!((chars[open], c), ('(', ')') | ('[', ']') | ('{', '}')) {
                    pairs[open] = Some(i);
                    pairs[i] = Some(open);
                } else {
                    stack.clear();
                }
            }
        }
    }
    let mut prefix = vec![None; chars.len() + 1];
    for (i, &c) in chars.iter().enumerate() {
        prefix[i + 1] = if unary(c) {
            Some(prefix[i].unwrap_or(i))
        } else if horizontal_space(c) {
            prefix[i]
        } else {
            None
        };
    }
    let mut left = vec![None; chars.len() + 1];
    let mut right = vec![None; chars.len() + 1];
    for (i, &c) in chars.iter().enumerate() {
        left[i + 1] = if atoms[i] {
            if i > 0 && atoms[i - 1] {
                left[i]
            } else {
                Some(prefix[i].unwrap_or(i))
            }
        } else if matches!(c, ')' | ']' | '}') {
            pairs[i].map(|open| prefix[open].unwrap_or(open))
        } else if horizontal_space(c) {
            left[i]
        } else {
            None
        };
    }
    for i in (0..chars.len()).rev() {
        right[i] = if atoms[i] {
            if i + 1 < chars.len() && atoms[i + 1] {
                right[i + 1]
            } else {
                Some(i + 1)
            }
        } else if matches!(chars[i], '(' | '[' | '{') {
            pairs[i].map(|close| close + 1)
        } else if horizontal_space(chars[i]) || unary(chars[i]) {
            right[i + 1]
        } else {
            None
        };
    }
    (left, right)
}
