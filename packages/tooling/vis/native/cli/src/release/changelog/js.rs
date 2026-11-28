//! The pieces of JavaScript string behaviour the formatter leans on, where Rust's own differs.

/// What `/\s/` matches and what `String.prototype.trim` strips: WhiteSpace and LineTerminator of the language. This is
/// not `char::is_whitespace`: Rust counts U+0085 and not U+FEFF, JavaScript the other way round. The corpus carries the
/// code points Node reports, and a test compares this function with them.
pub(crate) fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\u{9}'..='\u{d}'
            | ' '
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

/// `text.trim()`.
pub(crate) fn trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

/// `text.replaceAll(/\n{3,}/g, "\n\n")`: every run of three or more line feeds becomes two.
pub(crate) fn collapse_blank_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut run = 0usize;
    let kept = |run: usize| if run >= 3 { 2 } else { run };

    for c in text.chars() {
        if c == '\n' {
            run += 1;

            continue;
        }

        out.push_str(&"\n".repeat(kept(run)));
        run = 0;
        out.push(c);
    }

    out.push_str(&"\n".repeat(kept(run)));

    out
}

/// `text.toLowerCase()` for text the caller has already shown to be ASCII (Unicode lower-casing is not reproduced).
pub(crate) fn ascii_lower(text: &str) -> String {
    text.to_ascii_lowercase()
}
