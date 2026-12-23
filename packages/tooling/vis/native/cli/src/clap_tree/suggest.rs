//! The text the Node CLI prints for the tokens its argument parser does not know, and the did-you-mean it adds.
//!
//! cerebro (`cs` in its command runner) turns every token from the first unknown one to the end of the argument
//! list into one line: `Found unknown option "--x"` for a token that starts with `--`, `Found unknown argument "x"`
//! for any other, and for an option the closest declared option names when there are any. The names are the
//! command's own options, not the global ones.

use crate::surface::distance;

/// Whether `name` is close enough to what was typed to be offered: the typed text contains it, or the two differ in
/// length by no more than half the name and in at most a third of the name's length of edits. Both are lowercased,
/// and cerebro compares lengths in UTF-16 units, so the caller keeps non-ASCII text out.
fn is_close(name: &str, typed: &str) -> bool {
    typed.contains(name)
        || (name.len().abs_diff(typed.len()) * 2 <= name.len() && distance(name, typed) * 3 <= name.len())
}

/// `, did you mean --a?` / `, did you mean --a or --b, --c?` for the options near `typed`, or nothing.
fn hint(typed: &str, names: &[&str]) -> String {
    let typed = typed.to_ascii_lowercase();
    let near: Vec<String> = names
        .iter()
        .filter(|name| is_close(&name.to_ascii_lowercase(), &typed))
        .map(|name| format!("--{name}"))
        .collect();

    match near.split_first() {
        None => String::new(),
        Some((first, [])) => format!(", did you mean {first}?"),
        Some((first, rest)) => format!(", did you mean {first} or {}?", rest.join(", ")),
    }
}

/// The lines (without the final newline) cerebro prints for `tokens`, the arguments from the first unknown one on,
/// or `None` when this module cannot reproduce them: a non-ASCII option (the closeness is measured in UTF-16
/// units, and lowercased the way JavaScript does).
pub(super) fn unknown_tokens(tokens: &[String], names: &[&str]) -> Option<String> {
    let mut lines = Vec::with_capacity(tokens.len());

    for token in tokens {
        match token.strip_prefix("--") {
            Some(typed) => {
                if !token.is_ascii() {
                    return None;
                }

                lines.push(format!("Found unknown option \"{token}\"{}", hint(typed, names)));
            }
            None => lines.push(format!("Found unknown argument \"{token}\"")),
        }
    }

    Some(lines.join("\n"))
}
