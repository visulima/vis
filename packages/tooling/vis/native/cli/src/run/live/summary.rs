//! What Node prints on the normal screen after the live view closes (`printExitSummary` of `dynamic-life-cycle.ts`):
//! the status line of every task, the banner, and each task's output below it. For a run of hits that is all one text,
//! built here and written by the caller after the terminal has been given back.
//!
//! Unlike the static renderer's text (`render.rs`) there is no log grouping and no separator: the lines are the ones
//! the captures show (`tests/run_tui/captures/cached-view`, step `confirm-quit`). The colour codes are written
//! unconditionally: the view only runs where Node's renderer draws in colour (see `preflight.rs`).

use crate::js::is_js_whitespace;

use super::super::duration::format_ms;
use super::super::render::describe;
use super::super::Answer;

/// The widest a `Took` text can be before the summary's lines would be wider than a terminal of the size the view was
/// started on (`99 h 59 m` is 9 cells; the margin is for a longer one).
const TOOK_ROOM: usize = 14;

/// The text of a task's output as Node's summary prints it: `trim()`med, then each line indented by five spaces. `None`
/// when nothing is left (Node prints no header for an empty output).
fn indented(output: &str) -> Option<String> {
    let trimmed = output.trim_matches(is_js_whitespace);

    if trimmed.is_empty() {
        return None;
    }

    Some(trimmed.split('\n').map(|line| format!("     {line}\n")).collect())
}

/// Whether an output is text this module prints as it stands: nothing but printable characters, tabs and newlines. An
/// escape sequence is normalised to the screen it makes by Node's terminal buffer before it is printed, and a carriage
/// return is not a line break there; neither is reproduced.
pub(super) fn is_plain(output: &str) -> bool {
    output.chars().all(|character| character == '\n' || character == '\t' || !character.is_control())
}

/// The widest line the summary prints, with a `Took` as wide as [`TOOK_ROOM`] allows: the lines of Node's summary wrap
/// at the width of the terminal when it ends, and this module does not wrap.
pub(super) fn widest_line(answer: &Answer) -> usize {
    let description = describe(&answer.target, answer.tasks.len(), &answer.tasks[0].key.id);
    let ids = answer.tasks.iter().map(|task| task.key.id.chars().count()).max().unwrap_or(0);
    // `   ✓  vis run <id>   [local cache]`
    let status = 3 + 1 + 2 + "vis run ".len() + ids + "   [local cache]".len();
    // ` VIS  •  Successfully ran <description>`
    let banner = " VIS  •  Successfully ran ".chars().count() + description.chars().count();
    // `   ✓  <n> tasks completed (<n> read from cache)  ·  Took <time>`
    let count = answer.tasks.len().to_string().len();
    let completed =
        3 + 1 + 2 + count + " tasks completed (".len() + count + " read from cache)  ·  Took ".len() + TOOK_ROOM;

    status.max(banner).max(completed)
}

/// The whole text, for a run of hits that took `took_ms` from its start to the end of the view.
pub(super) fn exit_summary(answer: &Answer, took_ms: u64) -> String {
    let description = describe(&answer.target, answer.tasks.len(), &answer.tasks[0].key.id);
    let count = answer.tasks.len();
    let mut out = String::from("\n");

    for task in &answer.tasks {
        out.push_str(&format!("   \x1b[32m\u{2713}\x1b[39m  vis run {}\x1b[2m   [local cache]\x1b[22m\n", task.key.id));
    }

    out.push('\n');
    out.push_str(&format!(
        "\x1b[1m\x1b[7m VIS \x1b[22m\x1b[27m \x1b[1m\x1b[32m\u{2022}\x1b[22m\x1b[39m  Successfully ran {description}\n\n   \
         \x1b[32m\u{2713}\x1b[39m  {count} tasks completed\x1b[2m ({count} read from cache)  \u{b7}  Took {}\x1b[22m\n",
        format_ms(took_ms)
    ));

    // Successes first, then failures; a run of hits has no failure.
    for task in &answer.tasks {
        let Some(lines) = indented(&task.terminal_output) else { continue };

        out.push_str(&format!("\n\x1b[1m\x1b[32m  \u{2713}  vis run {}\x1b[22m\x1b[39m\n\n{lines}", task.key.id));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_output_is_trimmed_and_every_line_indented() {
        assert_eq!(indented("app: bundling\napp: done\n").as_deref(), Some("     app: bundling\n     app: done\n"));
        assert_eq!(indented("  \n\t").as_deref(), None);
        assert_eq!(
            indented("\n\n a\n\n b \n").as_deref(),
            Some("     a\n     \n      b\n"),
            "every line is indented, the blank one too, and only the ends of the whole text are trimmed"
        );
    }

    #[test]
    fn only_plain_text_is_taken_as_it_stands() {
        assert!(is_plain("a\n\tb\n"));
        assert!(is_plain("caf\u{e9} \u{2713}"));
        assert!(!is_plain("\x1b[32mgreen\x1b[39m"));
        assert!(!is_plain("a\r\nb"));
        assert!(!is_plain("a\x07"));
    }
}
