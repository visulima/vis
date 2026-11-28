//! The conventional-commit header grammar of `conventional-header.ts`: the list marker, the optional `:shortcode:`
//! prefix and `type(scope)!: subject`.
//!
//! The header regex is `/^([a-z][\w-]*)(?:\(([^()]*)\))?(!)?:[ \t](.*)$/i` without the `u` flag. In that mode the `i` flag
//! folds case through `toUpperCase` and never lets a non-ASCII character match an ASCII one, so `ſ` (U+017F) and the
//! Kelvin sign (U+212A) are not letters of a type; only `A-Za-z0-9_-` are. `.` stops at `\n`, `\r`, U+2028 and U+2029,
//! and with no `m` flag `$` is the end of the text, so a subject with one of those in it does not match at all.
//!
//! The emoji arm of the prefix regex needs the Unicode emoji tables, which this module does not carry. No ASCII
//! character is in those tables, so a text that starts with one cannot have an emoji prefix; a text that starts with
//! anything else is handed over, because it may.

use super::js::{ascii_lower, is_js_space, trim};
use super::HandOver;

/// A parsed header line (`ParsedConventionalHeader`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Parsed {
    pub(crate) breaking_marker: bool,
    pub(crate) breaking_note: bool,
    pub(crate) scope: Option<String>,
    pub(crate) subject: String,
    /// The lower-cased type.
    pub(crate) kind: String,
}

/// `/^[*+-]\s+/.test(line)`.
pub(crate) fn has_bullet_marker(line: &str) -> bool {
    let mut chars = line.chars();

    matches!(chars.next(), Some('*' | '+' | '-')) && chars.next().is_some_and(is_js_space)
}

/// `line.replace(/^[*+-]\s+/, "").trim()`.
pub(crate) fn strip_bullet_marker(line: &str) -> &str {
    if has_bullet_marker(line) {
        trim(line[1..].trim_start_matches(is_js_space))
    } else {
        trim(line)
    }
}

/// `text.replace(/^:\w+:\s+/u, "")`, the shortcode arm of the prefix regex (`\w` is ASCII here: there is no `i` flag).
fn strip_shortcode(text: &str) -> &str {
    let Some(rest) = text.strip_prefix(':') else {
        return text;
    };
    let word = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len());

    if word == 0 {
        return text;
    }

    let Some(after) = rest[word..].strip_prefix(':') else {
        return text;
    };
    let spaces = after.len() - after.trim_start_matches(is_js_space).len();

    if spaces == 0 {
        text
    } else {
        &after[spaces..]
    }
}

/// `.` of a regular expression without the `s` flag.
fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// The match of the header regex on `text`: type, scope, bang, subject.
fn match_header(text: &str) -> Option<(&str, Option<&str>, bool, &str)> {
    let first = text.chars().next()?;

    if !first.is_ascii_alphabetic() {
        return None;
    }

    let type_end = text.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(text.len());
    let kind = &text[..type_end];
    let mut rest = &text[type_end..];
    let mut scope = None;

    if let Some(inner) = rest.strip_prefix('(') {
        // `[^()]*` then `\)`: the first parenthesis after the opening one has to close it.
        let close = inner.find(['(', ')'])?;

        if !inner[close..].starts_with(')') {
            return None;
        }

        scope = Some(&inner[..close]);
        rest = &inner[close + 1..];
    }

    let bang = rest.starts_with('!');

    if bang {
        rest = &rest[1..];
    }

    rest = rest.strip_prefix(':')?;

    let mut chars = rest.chars();

    if !matches!(chars.next(), Some(' ' | '\t')) {
        return None;
    }

    let subject = chars.as_str();

    if subject.chars().any(is_line_terminator) {
        return None;
    }

    Some((kind, scope, bang, subject))
}

/// `parseConventionalHeader`. `Err` when the line starts with a character that may be an emoji prefix.
pub(crate) fn parse_conventional_header(line: &str) -> Result<Option<Parsed>, HandOver> {
    let stripped = strip_bullet_marker(line);

    if stripped.chars().next().is_some_and(|c| !c.is_ascii()) {
        return Err(HandOver::EmojiPrefix);
    }

    let text = strip_shortcode(stripped);

    Ok(match_header(text).map(|(kind, scope, bang, subject)| {
        let scope = scope.map(trim).filter(|scope| !scope.is_empty()).map(str::to_owned);

        Parsed {
            breaking_marker: bang,
            breaking_note: text.contains("BREAKING CHANGE") || text.contains("BREAKING-CHANGE"),
            scope,
            subject: trim(subject).to_owned(),
            kind: ascii_lower(kind),
        }
    }))
}

/// `isBreakingChange`.
pub(crate) fn is_breaking_change(parsed: &Parsed) -> bool {
    parsed.breaking_marker || parsed.breaking_note
}
