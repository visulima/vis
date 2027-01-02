//! What Node prints on the normal screen after the live view closes (`printExitSummary` of `dynamic-life-cycle.ts`):
//! the status line of every task, the banner, and each task's output below it. For a run of hits that is all one text,
//! built here and written by the caller after the terminal has been given back.
//!
//! Unlike the static renderer's text (`render.rs`) there is no log grouping and no separator: the lines are the ones
//! the captures show (`tests/run_tui/captures/cached-view`, step `confirm-quit`). The colour codes are written
//! unconditionally: the view only runs where Node's renderer draws in colour (see `preflight.rs`).

use crate::js::is_js_whitespace;

use super::super::duration::format_ms;
use super::state::{Phase, State};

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
/// at the width of the terminal when it ends, and this module does not wrap. Every kind of line a run can print counts: a
/// task's status line with the longest label, the banner of a failed or a clean run, a failed task's line and the count.
pub(super) fn widest_line(description: &str, ids: &[&str]) -> usize {
    let longest = ids.iter().map(|id| id.chars().count()).max().unwrap_or(0);
    // `   ✓  vis run <id>   [local cache]`
    let status = 3 + 1 + 2 + "vis run ".len() + longest + "   [local cache]".len();
    // ` VIS  •  Successfully ran <description>`
    let banner = " VIS  •  Successfully ran ".chars().count() + description.chars().count();
    // `      ✖  <id>` in the list of failed tasks
    let failed = 6 + 1 + 2 + longest;
    // `   ✓  <n> tasks completed (<n> read from cache)  ·  Took <time>`
    let count = ids.len().to_string().len();
    let completed =
        3 + 1 + 2 + count + " tasks completed (".len() + count + " read from cache)  ·  Took ".len() + TOOK_ROOM;

    status.max(banner).max(failed).max(completed)
}

/// The banner and the count (or the failed tasks) of the summary, wrapped for a terminal of `columns` as Node's renderer does.
fn head(
    columns: u16,
    failed: &[&str],
    failed_count: usize,
    completed: usize,
    cached: usize,
    description: &str,
    took: &str,
) -> String {
    if failed_count == 0 {
        let note = if cached > 0 { format!(" ({cached} read from cache)") } else { String::new() };
        let count =
            format!("\x1b[32m\u{2713}\x1b[39m  {completed} tasks completed\x1b[2m{note}  \u{b7}  Took {took}\x1b[22m");

        return super::scene::summary_block(
            columns,
            ratatui::style::Color::Green,
            &format!("Successfully ran {description}"),
            &[count],
        );
    }

    // The count is the store's, the list is the table's rows: a task the table does not list is counted and not named.
    let mut body =
        vec![format!("\x1b[31m{failed_count}\x1b[39m task{} failed:", if failed_count == 1 { "" } else { "s" })];

    for id in failed {
        body.push(format!("   \x1b[31m\u{2716}\x1b[39m  {id}"));
    }

    body.push(format!("\x1b[2m    Took {took}\x1b[22m"));

    super::scene::summary_block(columns, ratatui::style::Color::Red, &format!("Ran {description}"), &body)
}

/// The text Node prints on the normal screen after the view closes, from the rows as they were when it closed and each
/// task's output (`outputs`, by row), for a run that took `took_ms` from the start of the store to the end of the view.
/// `quiet` leaves out the dump of the outputs (`run.quietOnSuccess`). Rows that were still going are `[skipped]`. The banner and the
/// count are laid out for a terminal of `columns` (the width it has when the view ends): Node's renderer wraps them there.
pub(super) fn exit_summary(state: &State, outputs: &[String], took_ms: u64, quiet: bool, columns: u16) -> String {
    let mut out = String::from("\n");

    for row in state.rows.iter().filter(|row| !row.hidden) {
        let line = match row.phase {
            Phase::Hit => format!("   \x1b[32m\u{2713}\x1b[39m  vis run {}\x1b[2m   [local cache]\x1b[22m\n", row.id),
            Phase::Success => format!("   \x1b[32m\u{2713}\x1b[39m  vis run {}\n", row.id),
            Phase::Failure => format!("   \x1b[31m\u{2716}\x1b[39m  vis run {}\n", row.id),
            Phase::Skipped => {
                format!("   \x1b[38;5;8m\u{2014}\x1b[39m  vis run {}\x1b[2m   [skipped]\x1b[22m\n", row.id)
            }
            // A long-lived task that was still going was alive and well, then asked to stop.
            Phase::Pending | Phase::Running if row.persistent => {
                format!("   \x1b[38;5;8m\u{25a0}\x1b[39m  vis run {}\x1b[2m   [stopped]\x1b[22m\n", row.id)
            }
            Phase::Pending | Phase::Running => {
                format!("   \x1b[38;5;8m?\x1b[39m  vis run {}\x1b[2m   [skipped]\x1b[22m\n", row.id)
            }
        };

        out.push_str(&line);
    }

    out.push('\n');

    let (completed, cached) = (state.succeeded() + state.cached(), state.cached());
    let took = format_ms(took_ms);
    let description = &state.description;

    let failed_ids: Vec<&str> =
        state.rows.iter().filter(|row| row.phase == Phase::Failure && !row.hidden).map(|row| row.id.as_str()).collect();

    out.push_str(&head(columns, &failed_ids, state.failed(), completed, cached, description, &took));

    if quiet {
        return out;
    }

    // Successes first, then failures, so what a person came to read is nearest the prompt. A task still going has no output
    // to dump.
    let listed = || state.rows.iter().enumerate().filter(|(_, row)| !row.hidden);
    let order = listed()
        .filter(|(_, row)| row.phase != Phase::Failure)
        .chain(listed().filter(|(_, row)| row.phase == Phase::Failure));

    for (index, row) in order {
        if !row.phase.is_finished() {
            continue;
        }

        let Some(lines) = indented(&outputs[index]) else { continue };
        let (colour, icon) = match row.phase {
            Phase::Failure => ("31", "\u{2716}"),
            Phase::Skipped => ("38;5;8", "\u{2014}"),
            _ => ("32", "\u{2713}"),
        };

        out.push_str(&format!("\n\x1b[1m\x1b[{colour}m  {icon}  vis run {}\x1b[22m\x1b[39m\n\n{lines}", row.id));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The banner and the count of the summary Node printed at 27 widths from 40 to 80 columns (a view started there), a clean run of hits
    /// and a run with a failed task: every byte, the styles and the wraps included.
    #[test]
    fn the_banner_and_the_count_are_wrapped_as_node_wraps_them() {
        #[derive(serde::Deserialize)]
        struct Case {
            kind: String,
            width: u16,
            took: String,
            block: String,
        }

        let cases: Vec<Case> = serde_json::from_str(include_str!("../../../tests/fixtures/summary_width_corpus.json"))
            .expect("the corpus");

        assert_eq!(cases.len(), 27);

        let wrong: Vec<String> = cases
            .iter()
            .filter_map(|case| {
                let text = if case.kind == "success" {
                    head(case.width, &[], 0, 4, 4, "target build for 4 projects", &case.took)
                } else {
                    head(case.width, &["docs:build"], 1, 3, 0, "target build for 4 projects", &case.took)
                };
                let text = text.trim_end_matches('\n');

                (text != case.block).then(|| {
                    format!("{} {} {}:\n  node {:?}\n  here {:?}", case.kind, case.width, case.took, case.block, text)
                })
            })
            .collect();

        assert!(wrong.is_empty(), "{} of 27 differ:\n{}", wrong.len(), wrong.join("\n"));
    }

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

    use super::super::state::{Row, Settings};

    fn finished(rows: &[(&str, Phase)], outputs: &[&str]) -> (State, Vec<String>) {
        let begun = std::time::Instant::now();
        let mut state = State::new(
            "target build for 3 projects".to_owned(),
            rows.iter().map(|(id, _)| Row::pending(id)).collect(),
            Settings { slots: 3, auto_exit_seconds: 0 },
            begun,
        );

        for (index, (_, phase)) in rows.iter().enumerate() {
            if phase.is_finished() {
                state.start_tasks(&[index], begun);
                state.end_task(index, *phase, 1);
            } else if *phase == Phase::Running {
                state.start_tasks(&[index], begun);
            }
        }

        (state, outputs.iter().map(|text| (*text).to_owned()).collect())
    }

    #[test]
    fn a_run_with_a_failure_lists_the_failed_tasks_in_row_order_and_dumps_the_failures_last() {
        let (state, outputs) = finished(
            &[("a:build", Phase::Failure), ("b:build", Phase::Success), ("c:build", Phase::Failure)],
            &["a: boom\n", "b: fine\n", ""],
        );
        let text = exit_summary(&state, &outputs, 9727, false, 200);

        assert_eq!(
            text,
            "\n   \x1b[31m\u{2716}\x1b[39m  vis run a:build\n   \x1b[32m\u{2713}\x1b[39m  vis run b:build\n   \x1b[31m\u{2716}\x1b[39m  vis run c:build\n\n\
             \x1b[1m\x1b[7m VIS \x1b[22m\x1b[27m \x1b[1m\x1b[31m\u{2022}\x1b[22m\x1b[39m  Ran target build for 3 projects\n\n   \x1b[31m2\x1b[39m tasks failed:\n      \
             \x1b[31m\u{2716}\x1b[39m  a:build\n      \x1b[31m\u{2716}\x1b[39m  c:build\n   \x1b[2m    Took 9 s 727 ms\x1b[22m\n\
             \n\x1b[1m\x1b[32m  \u{2713}  vis run b:build\x1b[22m\x1b[39m\n\n     b: fine\n\
             \n\x1b[1m\x1b[31m  \u{2716}  vis run a:build\x1b[22m\x1b[39m\n\n     a: boom\n"
        );
    }

    #[test]
    fn rows_that_were_still_going_are_skipped_and_do_not_make_the_run_a_failure() {
        let (state, outputs) =
            finished(&[("a:build", Phase::Running), ("b:build", Phase::Pending)], &["partial\n", ""]);
        let text = exit_summary(&state, &outputs, 1597, false, 200);

        assert_eq!(
            text,
            "\n   \x1b[38;5;8m?\x1b[39m  vis run a:build\x1b[2m   [skipped]\x1b[22m\n   \x1b[38;5;8m?\x1b[39m  vis run b:build\x1b[2m   [skipped]\x1b[22m\n\n\
             \x1b[1m\x1b[7m VIS \x1b[22m\x1b[27m \x1b[1m\x1b[32m\u{2022}\x1b[22m\x1b[39m  Successfully ran target build for 3 projects\n\n   \
             \x1b[32m\u{2713}\x1b[39m  0 tasks completed\x1b[2m  \u{b7}  Took 1 s 597 ms\x1b[22m\n"
        );
    }

    #[test]
    fn a_long_lived_task_still_going_is_stopped_and_one_that_ended_is_listed_like_any_task() {
        let mut state = State::new(
            "target dev for 2 projects".to_owned(),
            vec![Row::pending("a:dev"), Row::pending("b:dev")],
            Settings { slots: 3, auto_exit_seconds: 0 },
            std::time::Instant::now(),
        );

        for row in &mut state.rows {
            row.persistent = true;
        }

        state.start_tasks(&[0, 1], std::time::Instant::now());
        state.end_task(0, Phase::Success, 40);

        let text = exit_summary(&state, &["a: up\n".to_owned(), String::new()], 1000, false, 200);

        assert!(text.contains("\u{2713}\x1b[39m  vis run a:dev\n"), "{text:?}");
        assert!(text.contains("\x1b[38;5;8m\u{25a0}\x1b[39m  vis run b:dev\x1b[2m   [stopped]\x1b[22m\n"), "{text:?}");
        assert!(text.contains("1 tasks completed"), "only what ended counts: {text:?}");
        assert!(!text.contains("[skipped]"));
    }

    #[test]
    fn a_skipped_task_has_a_dash_and_its_reason_and_a_failure_the_table_does_not_list_is_counted_and_not_named() {
        let begun = std::time::Instant::now();
        let mut state = State::new(
            "target build for 2 projects".to_owned(),
            vec![Row::pending("a:build"), Row::pending("b:build"), Row::hidden("a:lint")],
            Settings { slots: 3, auto_exit_seconds: 0 },
            begun,
        );

        state.start_tasks(&[2], begun);
        state.skip_task(0);
        state.skip_task(1);
        state.end_task(2, Phase::Failure, 1);

        let reason = "Skipped: upstream dependency failed (a:lint)\n".to_owned();
        let text = exit_summary(&state, &[reason.clone(), reason, "lint broke\n".to_owned()], 2000, false, 200);

        assert_eq!(
            text,
            "\n   \x1b[38;5;8m\u{2014}\x1b[39m  vis run a:build\x1b[2m   [skipped]\x1b[22m\n   \x1b[38;5;8m\u{2014}\x1b[39m  vis run b:build\x1b[2m   [skipped]\x1b[22m\n\n\
             \x1b[1m\x1b[7m VIS \x1b[22m\x1b[27m \x1b[1m\x1b[31m\u{2022}\x1b[22m\x1b[39m  Ran target build for 2 projects\n\n   \x1b[31m1\x1b[39m task failed:\n   \x1b[2m    Took 2 s\x1b[22m\n\
             \n\x1b[1m\x1b[38;5;8m  \u{2014}  vis run a:build\x1b[22m\x1b[39m\n\n     Skipped: upstream dependency failed (a:lint)\n\
             \n\x1b[1m\x1b[38;5;8m  \u{2014}  vis run b:build\x1b[22m\x1b[39m\n\n     Skipped: upstream dependency failed (a:lint)\n"
        );
    }

    #[test]
    fn quiet_leaves_out_the_outputs_and_the_cache_is_named_in_the_count() {
        let (state, outputs) =
            finished(&[("a:build", Phase::Hit), ("b:build", Phase::Success)], &["cached out\n", "ran out\n"]);
        let quiet = exit_summary(&state, &outputs, 3520, true, 200);

        assert!(
            quiet.ends_with("2 tasks completed\x1b[2m (1 read from cache)  \u{b7}  Took 3 s 520 ms\x1b[22m\n"),
            "{quiet:?}"
        );
        assert!(quiet.contains("vis run a:build\x1b[2m   [local cache]\x1b[22m\n"));
        assert!(!quiet.contains("cached out") && !quiet.contains("ran out"));
        assert!(exit_summary(&state, &outputs, 3520, false, 200).contains("     ran out\n"));
    }

    #[test]
    fn every_line_of_a_summary_is_counted_when_the_terminal_must_hold_it() {
        let ids = ["a:build", "bb:build"];

        // The widest of the status line with the longest label, the banner, a failed task's line and the count (`Took` as
        // wide as it may be, and the middle dot counted by its bytes: one cell more than it takes).
        let status = "   \u{2713}  vis run bb:build   [local cache]".chars().count();
        let count = "   \u{2713}  2 tasks completed (2 read from cache)  \u{b7}  Took ".chars().count() + TOOK_ROOM;

        assert!(widest_line("target build for 2 projects", &ids) >= status.max(count));
        assert!(widest_line("target build for 2 projects", &ids) <= status.max(count) + 1);
    }
}
