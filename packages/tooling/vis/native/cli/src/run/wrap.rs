//! The one-line cache notice of the static renderer (`#printCacheNotice` in `src/tui/static-life-cycle.ts`), which
//! the terminal renderer of `@visulima/tui` lays out in the 80 columns it renders off a terminal.
//!
//! The renderer measures the text with `getStringWidth`, which counts the notice's two symbols (`ⓘ` and `—`) as two
//! columns each, and wraps it with `wordWrap` of `@visulima/string` (`BREAK_WORDS`, no trimming) at the same widths.
//! It draws a text of at most 80 code points unwrapped, though, so such a text that measures wider than 80 columns is
//! drawn on one line and followed by the empty line its measured height leaves. Each line is then dimmed, or has its
//! trailing white space cut where nothing is coloured.
//!
//! Only text made of printable ASCII and those two symbols is taken; the caller checks that before the task runs,
//! with [`fits_one_column`].

use crate::js::is_js_whitespace;

/// Columns the renderer wraps at off a terminal.
const WIDTH: usize = 80;

/// The symbol the notice starts with, and the dash it holds: `getStringWidth` counts each as two columns.
const SYMBOLS: [char; 2] = ['\u{24d8}', '\u{2014}'];

/// Whether `text` is made of characters whose width this module knows: printable ASCII, and the notice's own symbols.
#[cfg_attr(not(unix), allow(dead_code))]
pub(super) fn fits_one_column(text: &str) -> bool {
    text.chars().all(|c| (' '..='~').contains(&c) || SYMBOLS.contains(&c))
}

/// `getStringWidth` of text that [`fits_one_column`].
fn width_of(text: &str) -> usize {
    text.chars().map(|c| if SYMBOLS.contains(&c) { 2 } else { 1 }).sum()
}

/// The words and the single white space characters between them, in order (`/(?=\s)|(?<=\s)/`).
fn tokens(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut start = 0;

    for (index, c) in text.char_indices() {
        if c == ' ' {
            if start < index {
                tokens.push(&text[start..index]);
            }

            tokens.push(&text[index..=index]);
            start = index + 1;
        }
    }

    if start < text.len() {
        tokens.push(&text[start..]);
    }

    tokens
}

/// `BREAK_WORDS` without trimming: words go on the line until the next one does not fit; a word wider than the line
/// is cut into lines of exactly the width (`STRICT_WIDTH` of that word), its last piece starting the next line.
fn lines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut width = 0;

    for token in tokens(text) {
        let size = width_of(token);

        if size > WIDTH {
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }

            let characters: Vec<char> = token.chars().collect();
            let mut pieces: Vec<String> = characters.chunks(WIDTH).map(|chunk| chunk.iter().collect()).collect();

            line = pieces.pop().unwrap_or_default();
            width = width_of(&line);
            lines.extend(pieces);

            continue;
        }

        if width + size > WIDTH && width > 0 {
            lines.push(std::mem::take(&mut line));
            width = 0;
        }

        line.push_str(token);
        width += size;
    }

    if !line.is_empty() {
        lines.push(line);
    }

    lines
}

/// The notice `  ⓘ <message>` as the renderer prints it, each line followed by a line break.
pub(super) fn notice(message: &str, colour: bool) -> String {
    let text = format!("  \u{24d8} {message}");
    // The height the layout gives the text: one line when it measures no wider than the columns.
    let height = if width_of(&text) <= WIDTH { 1 } else { lines(&text).len() };
    // What is drawn: the text as it is when its code points fit the columns, else wrapped.
    let drawn = if text.chars().count() <= WIDTH { vec![text] } else { lines(&text) };
    let mut out = String::new();

    for line in &drawn {
        if colour {
            out.push_str(&format!("\u{1b}[2m{line}\u{1b}[22m\n"));
        } else {
            out.push_str(line.trim_end_matches(is_js_whitespace));
            out.push('\n');
        }
    }

    for _ in drawn.len()..height {
        out.push('\n');
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table in the fixture was printed by the renderer itself, plain and with colour.
    #[test]
    fn notices_wrap_like_the_renderer() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/notice-wrap.json")).expect("fixture parses");
        let cases = fixture["cases"].as_array().expect("cases");

        assert!(cases.len() > 40);

        for case in cases {
            let message = case["message"].as_str().expect("message");

            assert!(fits_one_column(message), "{message}");
            assert_eq!(notice(message, false), format!("{}\n", case["plain"].as_str().expect("plain")), "{message}");
            assert_eq!(notice(message, true), format!("{}\n", case["colour"].as_str().expect("colour")), "{message}");
        }
    }

    #[test]
    fn only_characters_of_a_known_width_are_taken() {
        assert!(fits_one_column("p1:build: caching skipped \u{2014} (a b.ts)"));
        assert!(!fits_one_column("p\u{e9}.ts"));
        assert!(!fits_one_column("tab\there"));
        assert!(!fits_one_column("\u{4e2d}"));
    }
}
