//! Numbered cloze parser (`{{c1::answer}}` / `{{c1::answer::hint}}`) extracted
//! from Tessera v1 `card_text.rs`, without outline card operators.

use std::borrow::Cow;
use std::collections::HashSet;

use crate::error::{Result, validation};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClozeUnit {
    /// Stable unit key: `c1`, `c2`, ...
    pub key: String,
    /// Prompt with target group replaced by `[…]` or `[hint]` and other groups revealed.
    pub front: String,
    /// Full revealed text with every cloze expanded to its answer.
    pub back: String,
}

struct ClozeSpan<'a> {
    start: usize,
    end: usize,
    id: &'a str,
    answer_start: usize,
    answer_end: usize,
    hint_start: Option<usize>,
}

fn escape_end(text: &str, at: usize) -> Option<usize> {
    if text.as_bytes()[at] != b'\\' {
        return None;
    }
    let rest = &text[at + 1..];
    if let Some(token) = ["{{", "}}", "::"].iter().find(|&&t| rest.starts_with(t)) {
        return Some(at + 1 + token.len());
    }
    if rest
        .as_bytes()
        .first()
        .is_some_and(|ch| b"\\`~{}:".contains(ch))
    {
        return Some(at + 2);
    }
    None
}

fn run_end(text: &str, at: usize, marker: u8) -> usize {
    let mut end = at;
    while text.as_bytes().get(end) == Some(&marker) {
        end += 1;
    }
    end
}

fn line_prefix(text: &str, at: usize) -> bool {
    for (offset, &ch) in text.as_bytes()[..at].iter().rev().take(4).enumerate() {
        if ch == b'\n' {
            return true;
        }
        if ch != b' ' || offset == 3 {
            return false;
        }
    }
    true
}

fn protected_end(text: &str, at: usize) -> Option<usize> {
    let marker = text.as_bytes()[at];
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let fence_start = line_prefix(text, at);
    if marker == b'~' && !fence_start {
        return None;
    }
    let opening_end = run_end(text, at, marker);
    let count = opening_end - at;
    let opening_line_end = (count >= 3 && fence_start).then(|| {
        text[opening_end..]
            .find('\n')
            .map_or(text.len(), |idx| opening_end + idx)
    });
    if let Some(end) =
        opening_line_end.filter(|&end| marker == b'~' || !text[opening_end..end].contains('`'))
    {
        let mut line = end.saturating_add(1).min(text.len());
        while line < text.len() {
            let line_end = text[line..].find('\n').map_or(text.len(), |idx| line + idx);
            let mut first = line;
            while first < line_end && first - line < 3 && text.as_bytes()[first] == b' ' {
                first += 1;
            }
            let closing_end = run_end(text, first, marker);
            if closing_end - first >= count
                && text.as_bytes()[closing_end..line_end]
                    .iter()
                    .all(|ch| matches!(ch, b' ' | b'\t' | b'\r'))
            {
                return Some(line_end);
            }
            line = line_end.saturating_add(1);
        }
        return Some(text.len());
    }
    if marker == b'~' {
        return None;
    }
    let mut cursor = opening_end;
    while let Some(next) = text[cursor..].find('`') {
        let start = cursor + next;
        cursor = run_end(text, start, b'`');
        if cursor - start == count {
            return Some(cursor);
        }
    }
    Some(text.len())
}

fn literal(text: &str, start: usize, end: usize) -> Cow<'_, str> {
    let mut output: Option<String> = None;
    let mut copied = start;
    let mut cursor = start;
    while cursor < end {
        if let Some(escaped) = escape_end(text, cursor) {
            let out = output.get_or_insert_with(|| String::with_capacity(end - start));
            out.push_str(&text[copied..cursor]);
            out.push_str(&text[cursor + 1..escaped]);
            copied = escaped;
            cursor = escaped;
        } else if let Some(protected) = protected_end(text, cursor) {
            cursor = protected;
        } else {
            cursor += text[cursor..].chars().next().expect("in bounds").len_utf8();
        }
    }
    match output {
        Some(mut out) => {
            out.push_str(&text[copied..end]);
            Cow::Owned(out)
        }
        None => Cow::Borrowed(&text[start..end]),
    }
}

fn parse_one_cloze(text: &str, start: usize) -> (usize, Result<ClozeSpan<'_>>) {
    let mut cursor = start + 2;
    let mut depth = 1_usize;
    let mut nested = false;
    let mut first_sep = None;
    let mut second_sep = None;
    let mut extra_sep = false;
    while cursor < text.len() {
        if let Some(end) = escape_end(text, cursor).or_else(|| protected_end(text, cursor)) {
            cursor = end;
        } else if text[cursor..].starts_with("{{") {
            nested = true;
            depth += 1;
            cursor += 2;
        } else if text[cursor..].starts_with("}}") {
            depth -= 1;
            if depth != 0 {
                cursor += 2;
                continue;
            }
            let end = cursor + 2;
            if nested {
                return (end, Err(validation("Clozes cannot be nested.")));
            }
            let Some(sep) = first_sep else {
                return (end, Err(validation("Use {{c1::answer}} for a cloze.")));
            };
            let header = &text[start + 2..sep];
            let Some(digits) = header.strip_prefix('c') else {
                return (end, Err(validation("Cloze IDs must be positive numbers.")));
            };
            let id = digits.trim_start_matches('0');
            if id.is_empty() || !digits.bytes().all(|ch| ch.is_ascii_digit()) {
                return (end, Err(validation("Cloze IDs must be positive numbers.")));
            }
            if extra_sep {
                return (end, Err(validation("A cloze can have only one hint.")));
            }
            let answer_start = sep + 2;
            let answer_end = second_sep.unwrap_or(cursor);
            let hint_start = second_sep.map(|s| s + 2);
            if text[answer_start..answer_end].trim().is_empty() {
                return (end, Err(validation("Cloze answers cannot be empty.")));
            }
            if hint_start.is_some_and(|h| text[h..cursor].trim().is_empty()) {
                return (end, Err(validation("Cloze hints cannot be empty.")));
            }
            return (
                end,
                Ok(ClozeSpan {
                    start,
                    end,
                    id,
                    answer_start,
                    answer_end,
                    hint_start,
                }),
            );
        } else if depth == 1 && text[cursor..].starts_with("::") {
            if first_sep.is_none() {
                first_sep = Some(cursor);
            } else if second_sep.is_none() {
                second_sep = Some(cursor);
            } else {
                extra_sep = true;
            }
            cursor += 2;
        } else {
            cursor += text[cursor..].chars().next().expect("in bounds").len_utf8();
        }
    }
    (text.len(), Err(validation("Close the cloze with }}.")))
}

/// Parses a cloze card template into one deterministic unit per distinct cloze ID.
pub fn parse_cloze_units(text: &str) -> Result<Vec<ClozeUnit>> {
    let mut clozes = Vec::new();
    let mut cursor = 0;
    while cursor < text.len() {
        if let Some(end) = escape_end(text, cursor).or_else(|| protected_end(text, cursor)) {
            cursor = end;
        } else if text[cursor..].starts_with("{{") {
            let (end, parsed) = parse_one_cloze(text, cursor);
            clozes.push(parsed?);
            cursor = end;
        } else {
            cursor += text[cursor..].chars().next().expect("in bounds").len_utf8();
        }
    }
    if clozes.is_empty() {
        return Err(validation(
            "Cloze card must contain at least one {{c1::answer}} deletion.",
        ));
    }

    let mut pieces = Vec::with_capacity(clozes.len());
    let mut back = String::with_capacity(text.len());
    let mut previous = 0;
    for span in &clozes {
        let before = literal(text, previous, span.start);
        let answer = literal(text, span.answer_start, span.answer_end);
        let hint = match span.hint_start {
            Some(start) => Cow::Owned(format!("[{}]", literal(text, start, span.end - 2).trim())),
            None => Cow::Borrowed("[…]"),
        };
        back.push_str(&before);
        back.push_str(&answer);
        pieces.push((before, answer, hint));
        previous = span.end;
    }
    let suffix = literal(text, previous, text.len());
    back.push_str(&suffix);
    let back = back.trim().to_owned();

    let mut seen = HashSet::with_capacity(clozes.len());
    let mut units = Vec::new();
    for group in &clozes {
        if !seen.insert(group.id) {
            continue;
        }
        let mut front = String::with_capacity(text.len());
        for (span, (before, answer, hint)) in clozes.iter().zip(&pieces) {
            front.push_str(before);
            front.push_str(if span.id == group.id { hint } else { answer });
        }
        front.push_str(&suffix);
        units.push(ClozeUnit {
            key: format!("c{}", group.id),
            front: front.trim().to_owned(),
            back: back.clone(),
        });
    }
    Ok(units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_clozes_hints_and_shared_groups() {
        let units = parse_cloze_units(
            "Polybius's {{c1::anacyclosis::cycle}} links {{c2::monarchy}} and {{c1::ochlocracy}}.",
        )
        .unwrap();
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].key, "c1");
        assert_eq!(units[0].front, "Polybius's [cycle] links monarchy and […].");
        assert_eq!(
            units[0].back,
            "Polybius's anacyclosis links monarchy and ochlocracy."
        );
        assert_eq!(units[1].key, "c2");
        assert_eq!(
            units[1].front,
            "Polybius's anacyclosis links […] and ochlocracy."
        );
    }

    #[test]
    fn respects_code_spans_and_escapes() {
        let units =
            parse_cloze_units("Use `{{not_a_cloze}}` and \\{{literal}} with {{c01::answer}}.")
                .unwrap();
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].key, "c1");
        assert_eq!(
            units[0].front,
            "Use `{{not_a_cloze}}` and {{literal}} with […]."
        );
        assert_eq!(
            units[0].back,
            "Use `{{not_a_cloze}}` and {{literal}} with answer."
        );
    }

    #[test]
    fn rejects_malformed_clozes() {
        for bad in [
            "plain text without cloze",
            "{{c0::zero}}",
            "{{x1::bad}}",
            "{{c1::}}",
            "{{c1::ans:: }}",
            "{{c1::a::b::c}}",
            "{{c1::{{c2::nested}}}}",
            "{{c1::unclosed",
        ] {
            assert!(parse_cloze_units(bad).is_err(), "{bad}");
        }
    }
}
