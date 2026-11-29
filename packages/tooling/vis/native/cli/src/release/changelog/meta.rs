//! What `parseChangeFile` does to the text after the frontmatter (`src/release/core/change-file.ts`): the trim of the body
//! (`splitFrontmatter`) and `extractMeta`, which takes the leading `pr:`, `commit:` and `author:` lines out of it and keeps
//! the rest as the body the formatter reads.
//!
//! The formatter reads two things from a change file: the body after the meta lines, and the `author`. The meta lines are
//! taken out even when the formatter does not credit authors, so this runs for every change file of a rendered release.
//!
//! `META_LINE_RE` is `^\s*(pr|commit|author)\s*:\s*(.+?)\s*$` with the `i` flag and no `u` flag: the keyword folds ASCII
//! letters only, `\s` is the language's set ([`super::js::is_js_space`]), and `.` stops at `\r`, U+2028 and U+2029. A line
//! whose value is only white space is a hand-over: the lazy capture then takes a white space character the match could
//! equally give to `\s*`, and nothing real depends on it.

use super::js::{is_js_space, trim};
use super::HandOver;

/// The keywords of `META_LINE_RE`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Author,
    Commit,
    Pr,
}

const KEYS: [(&str, Key); 3] = [("pr", Key::Pr), ("commit", Key::Commit), ("author", Key::Author)];

/// `body.split(/\r?\n/)`: a line break is `\n` with one `\r` before it taken along.
fn split_lines(body: &str) -> Vec<&str> {
    body.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line)).collect()
}

/// The key and value of a meta line, `None` when the line is not one, or a hand-over for the value the match reads oddly.
fn meta_line(line: &str) -> Result<Option<(Key, &str)>, HandOver> {
    let rest = line.trim_start_matches(is_js_space);
    let Some((name, key)) =
        KEYS.iter().find(|(name, _)| rest.get(..name.len()).is_some_and(|start| start.eq_ignore_ascii_case(name)))
    else {
        return Ok(None);
    };
    let after = rest[name.len()..].trim_start_matches(is_js_space);
    let Some(tail) = after.strip_prefix(':') else {
        return Ok(None);
    };
    // The value needs at least one character: `\s*` gives one back when the tail is all white space, which is the odd case.
    let value = trim(tail);

    if value.is_empty() {
        return if tail.is_empty() { Ok(None) } else { Err(HandOver::Meta) };
    }

    // `.` does not match a line terminator, and `\s*$` can only take them at the ends.
    if value.contains(['\r', '\u{2028}', '\u{2029}']) {
        return Ok(None);
    }

    Ok(Some((*key, value)))
}

/// The body the formatter reads and the author, from the text after the frontmatter (`ChangeFile.body` and
/// `ChangeFile.meta?.author`). `raw` is the second capture of `FRONTMATTER_RE`.
pub(crate) fn extract(raw: &str) -> Result<(String, Option<String>), HandOver> {
    let body = trim(raw);
    let lines = split_lines(body);
    let mut consumed = 0;
    let mut author = None;

    for line in &lines {
        if trim(line).is_empty() {
            consumed += 1;

            continue;
        }

        let Some((key, value)) = meta_line(line)? else {
            break;
        };

        // `pr` and `commit` are consumed and not read; `author` is the last one given, with an `@` in front.
        if key == Key::Author {
            author = Some(if value.starts_with('@') { value.to_owned() } else { format!("@{value}") });
        }

        consumed += 1;
    }

    Ok((trim(&lines[consumed..].join("\n")).to_owned(), author))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extracted(raw: &str) -> (String, Option<String>) {
        extract(raw).unwrap()
    }

    #[test]
    fn a_body_with_no_meta_line_is_the_trimmed_body() {
        assert_eq!(extracted("\n\n  Fix a bug.\n\nMore.\n"), ("Fix a bug.\n\nMore.".to_owned(), None));
        assert_eq!(extracted(""), (String::new(), None));
        assert_eq!(extracted(" \t\n "), (String::new(), None));
    }

    #[test]
    fn leading_meta_lines_are_taken_out_in_any_order_and_case() {
        let (body, author) = extracted("pr: 12\nCOMMIT: abc\n  Author : bob\n\nThe text.\n");

        assert_eq!(body, "The text.");
        assert_eq!(author.as_deref(), Some("@bob"));
    }

    #[test]
    fn an_author_keeps_its_at_sign_and_the_last_one_wins() {
        assert_eq!(extracted("author: @ann\nauthor: @bob\nText").1.as_deref(), Some("@bob"));
        assert_eq!(extracted("author:@ann\nText").1.as_deref(), Some("@ann"));
        assert_eq!(extracted("author: a b  \nText").1.as_deref(), Some("@a b"));
    }

    #[test]
    fn the_first_line_that_is_not_meta_ends_the_block() {
        let (body, author) = extracted("author: ann\nText\nauthor: bob\n");

        assert_eq!(body, "Text\nauthor: bob");
        assert_eq!(author.as_deref(), Some("@ann"));
    }

    #[test]
    fn a_line_that_only_looks_like_meta_is_text() {
        for text in ["authors: bob", "pr 12", "prefix: x", "commit", "author:", "author:\nbob", "note: author: x"] {
            assert_eq!(extracted(text).1, None, "{text:?}");
            assert_eq!(extracted(text).0, text, "{text:?}");
        }
    }

    #[test]
    fn the_keyword_folds_ascii_only() {
        // U+017F (long s) and U+212A (Kelvin sign) do not match `s` or `k` without the `u` flag, nor do they appear in a keyword.
        assert_eq!(extracted("\u{212a}: x").1, None);
        assert_eq!(extracted("commi\u{17f}: x").1, None);
        assert_eq!(extracted("AUTHOR: x").1.as_deref(), Some("@x"));
    }

    #[test]
    fn a_line_break_may_carry_a_carriage_return_and_a_lone_one_stays() {
        assert_eq!(extracted("author: ann\r\nText\r\nMore"), ("Text\nMore".to_owned(), Some("@ann".to_owned())));
        // The `\r` ends the value's white space at the end of the line and breaks `.` anywhere else.
        assert_eq!(extracted("author: ann\r").1.as_deref(), Some("@ann"));
        assert_eq!(extracted("author: a\rb\nText"), ("author: a\rb\nText".to_owned(), None));
        assert_eq!(extracted("author: a\u{2028}b").1, None);
        assert_eq!(extracted("author: a\u{2028}").1.as_deref(), Some("@a"));
    }

    #[test]
    fn a_value_of_white_space_only_is_a_hand_over() {
        assert_eq!(extract("author:   \nText"), Err(HandOver::Meta));
        assert_eq!(extract("pr:\t\nText"), Err(HandOver::Meta));
        // A bare keyword at the end of the body has nothing after the colon at all, so it is plain text.
        assert_eq!(extract("pr:\t"), Ok(("pr:".to_owned(), None)));
    }

    #[test]
    fn blank_lines_between_meta_lines_are_part_of_the_block() {
        assert_eq!(extracted("author: ann\n\n  \ncommit: x\nText"), ("Text".to_owned(), Some("@ann".to_owned())));
    }
}
