//! The two text rewrites of the husky branch of `vis hook migrate`, with the JavaScript regular expressions they are made
//! of ported by hand: `transformHookScript` (`src/commands/hook/migrate.ts`) for a hook file and `rewriteHuskyScript`
//! (`src/commands/migrate/constants.ts`) for a `package.json` script.
//!
//! A port by hand because the `regex` crate has no look-behind, and because what the patterns call white space (`\s`,
//! `trim`) and a line start (`^` with the `m` flag) is JavaScript's, not Rust's. The cases of
//! `tests/fixtures/hook-migrate-scripts.json` are what Node returns for the same inputs.

use crate::js::{is_js_whitespace, trim};

/// `. "$(dirname "$0")/_/husky.sh"`: the line `HUSKY_SH_SOURCE_RE` matches the start of.
const HUSKY_SH_SOURCE: &str = ". \"$(dirname \"$0\")/_/husky.sh\"";

/// `. "$(dirname "$0")/common.sh"`: the line `COMMON_SH_SOURCE_RE` matches the start of.
const COMMON_SH_SOURCE: &str = ". \"$(dirname \"$0\")/common.sh\"";

/// What `rewriteHuskyScript` does to a script value.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Rewrite {
    Unchanged,
    Changed(String),
    /// A script this port does not reproduce (it calls husky and already installs through vis).
    Unsupported,
}

/// Whether `character` ends a line for the `m` flag: `^` matches after it.
fn is_line_terminator(character: char) -> bool {
    matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `text.replace(/^<source>\s*/m, "")`: the first line that starts with `source`, and the white space after it, which
/// runs on over line breaks and the indentation of the next line.
fn remove_source_line(text: &str, source: &str) -> String {
    let mut previous: Option<char> = None;

    for (start, character) in text.char_indices() {
        if previous.is_none_or(is_line_terminator) && text[start..].starts_with(source) {
            let after = start + source.len();
            let rest = &text[after..];
            let end = after + (rest.len() - rest.trim_start_matches(is_js_whitespace).len());

            return format!("{}{}", &text[..start], &text[end..]);
        }

        previous = Some(character);
    }

    text.to_owned()
}

/// `transformHookScript(content, keepCommonSh)`: husky's own `_/husky.sh` line goes, and so does the `common.sh` line
/// unless a copy of that file is written next to the hooks.
pub(super) fn transform_hook_script(content: &str, keep_common_sh: bool) -> String {
    let without_husky = remove_source_line(content, HUSKY_SH_SOURCE);

    if keep_common_sh {
        without_husky
    } else {
        remove_source_line(&without_husky, COMMON_SH_SOURCE)
    }
}

/// The look-behind of `HUSKY_CALL_RE`, `(?<=(?:^|[;&|(])\s*)`: before `position` there is only white space back to
/// the start of the text or to one of `;`, `&`, `|`, `(`.
fn in_command_position(text: &str, position: usize) -> bool {
    text[..position].trim_end_matches(is_js_whitespace).chars().next_back().is_none_or(|last| ";&|(".contains(last))
}

/// The look-ahead of `HUSKY_CALL_RE`, `(?=\s*(?:&&|\|\||;|\)|$))`: after `position` comes white space and then a
/// separator, a closing parenthesis or the end of the text.
fn at_command_end(text: &str, position: usize) -> bool {
    let rest = text[position..].trim_start_matches(is_js_whitespace);

    rest.is_empty()
        || rest.starts_with("&&")
        || rest.starts_with("||")
        || rest.starts_with(';')
        || rest.starts_with(')')
}

/// `\w`, `.`, `/` and `-`: the characters of the directory a call may name.
fn is_directory_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '.' | '/' | '-')
}

/// Where `(?:npx\s+)?husky(?:\s+install(?:\s+[\w./-]+)?)?` ends when it matches at the start of `text`, trying the
/// longest form first and falling back as the pattern's backtracking would: the call with its directory, with
/// `install`, and the bare word. `accepts` is the look-ahead.
fn call_end(text: &str, accepts: impl Fn(usize) -> bool) -> Option<usize> {
    let mut at = 0;

    if let Some(after_npx) = text.strip_prefix("npx") {
        let word = after_npx.trim_start_matches(is_js_whitespace);

        // `npx` is a prefix only when white space separates it from `husky`.
        if word.len() < after_npx.len() && word.starts_with("husky") {
            at = text.len() - word.len();
        }
    }

    let husky = text[at..].strip_prefix("husky").map(|_| at + "husky".len())?;
    let mut ends = Vec::with_capacity(3);
    let after_husky = &text[husky..];
    let word = after_husky.trim_start_matches(is_js_whitespace);

    if word.len() < after_husky.len() && word.starts_with("install") {
        let install = text.len() - word.len() + "install".len();
        let after_install = &text[install..];
        let directory = after_install.trim_start_matches(is_js_whitespace);

        if directory.len() < after_install.len() {
            let name = directory.len() - directory.trim_start_matches(is_directory_character).len();

            if name > 0 {
                ends.push(text.len() - directory.len() + name);
            }
        }

        ends.push(install);
    }

    ends.push(husky);

    ends.into_iter().find(|end| accepts(*end))
}

/// `text.replaceAll(HUSKY_CALL_RE, replacement)`: every husky install call in command position becomes `replacement`.
fn replace_husky_calls(text: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut position = 0;

    while position < text.len() {
        if text[position..].starts_with(['n', 'h']) && in_command_position(text, position) {
            if let Some(length) = call_end(&text[position..], |end| at_command_end(text, position + end)) {
                out.push_str(&text[copied..position]);
                out.push_str(replacement);

                position += length;
                copied = position;

                continue;
            }
        }

        position += text[position..].chars().next().map_or(1, char::len_utf8);
    }

    out.push_str(&text[copied..]);

    out
}

/// `rewriteHuskyScript(value, installCommand)` as `processScript` reads it: the new value, or none when the script is
/// left as it is. A script that already installs through vis only loses its husky call and is trimmed; one that does
/// both is not reproduced here.
pub(super) fn rewrite_script(value: &str, install_command: &str) -> Rewrite {
    let installs_through_vis = value.contains("vis hook install");
    let mentions_husky = value.contains("husky");

    let rewritten = if installs_through_vis {
        if mentions_husky {
            return Rewrite::Unsupported;
        }

        trim(value).to_owned()
    } else if mentions_husky {
        replace_husky_calls(value, install_command)
    } else {
        return Rewrite::Unchanged;
    };

    if rewritten == value {
        Rewrite::Unchanged
    } else {
        Rewrite::Changed(rewritten)
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Deserialize)]
    struct Fixture {
        rewrites: Vec<Rewrites>,
        transforms: Vec<Transforms>,
    }

    #[derive(Deserialize)]
    struct Rewrites {
        input: String,
        default: String,
        #[serde(rename = "customDirectory")]
        custom_directory: String,
    }

    #[derive(Deserialize)]
    struct Transforms {
        input: String,
        #[serde(rename = "dropCommon")]
        drop_common: String,
        #[serde(rename = "keepCommon")]
        keep_common: String,
    }

    fn fixture() -> Fixture {
        serde_json::from_str(include_str!("../../tests/fixtures/hook-migrate-scripts.json")).expect("fixture parses")
    }

    /// The value `rewriteHuskyScript` returns, `None` for a script this port hands over.
    fn rewritten(input: &str, command: &str) -> Option<String> {
        match rewrite_script(input, command) {
            Rewrite::Unchanged => Some(input.to_owned()),
            Rewrite::Changed(value) => Some(value),
            Rewrite::Unsupported => None,
        }
    }

    #[test]
    fn scripts_are_rewritten_as_node_rewrites_them() {
        for case in fixture().rewrites {
            // Only a script that calls husky and installs through vis is handed over; Node's answer is not compared.
            if case.input.contains("husky") && case.input.contains("vis hook install") {
                assert_eq!(rewrite_script(&case.input, "x"), Rewrite::Unsupported, "{:?}", case.input);

                continue;
            }

            assert_eq!(
                rewritten(&case.input, "vis hook install").as_deref(),
                Some(case.default.as_str()),
                "{:?}",
                case.input
            );
            assert_eq!(
                rewritten(&case.input, "vis hook install --hooks-dir .githooks").as_deref(),
                Some(case.custom_directory.as_str()),
                "{:?}",
                case.input
            );
        }
    }

    #[test]
    fn hook_files_are_transformed_as_node_transforms_them() {
        for case in fixture().transforms {
            assert_eq!(transform_hook_script(&case.input, false), case.drop_common, "{:?}", case.input);
            assert_eq!(transform_hook_script(&case.input, true), case.keep_common, "{:?}", case.input);
        }
    }

    #[test]
    fn a_call_needs_a_command_position_and_an_end() {
        assert_eq!(rewritten("husky install a b", "V").as_deref(), Some("husky install a b"));
        assert_eq!(rewritten("husky & x", "V").as_deref(), Some("husky & x"));
        assert_eq!(rewritten("x\nhusky", "V").as_deref(), Some("x\nhusky"));
        assert_eq!(rewritten("a && husky install --x", "V").as_deref(), Some("a && V"));
        assert_eq!(rewritten("(husky)", "V").as_deref(), Some("(V)"));
    }

    #[test]
    fn the_whole_library_of_white_space_is_javascripts() {
        // U+00A0 and U+FEFF are white space to JavaScript, U+0085 is not.
        assert_eq!(rewritten("npx\u{a0}husky", "V").as_deref(), Some("V"));
        assert_eq!(rewritten("\u{feff}husky", "V").as_deref(), Some("\u{feff}V"));
        assert_eq!(rewritten("\u{85}husky", "V").as_deref(), Some("\u{85}husky"));
        assert_eq!(rewritten("vis hook install\u{85}", "V").as_deref(), Some("vis hook install\u{85}"));
        assert_eq!(rewritten("\u{feff}vis hook install\u{a0}", "V").as_deref(), Some("vis hook install"));
    }

    #[test]
    fn the_source_line_must_start_a_line() {
        let line = format!("{HUSKY_SH_SOURCE}\nrest");

        assert_eq!(transform_hook_script(&line, true), "rest");
        assert_eq!(transform_hook_script(&format!("a\r{line}"), true), "a\rrest");
        assert_eq!(transform_hook_script(&format!("a\u{2028}{line}"), true), "a\u{2028}rest");
        assert_eq!(transform_hook_script(&format!(" {line}"), true), format!(" {line}"));
        assert_eq!(transform_hook_script(&format!("\u{feff}{line}"), true), format!("\u{feff}{line}"));
    }
}
