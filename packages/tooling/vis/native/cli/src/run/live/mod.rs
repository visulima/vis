//! The terminal live view of `vis run`, for the one run it draws so far: every task a cache hit.
//!
//! On a terminal Node draws a full-screen view (`src/tui/`, a React renderer on the alternate screen) and prints the
//! summary of the run after it closes. This module is the native rebuild of that view, held to the pty replay of
//! `tests/run_tui/` (see `docs/run-tui-rebuild.md`): the same bytes where the replay compares bytes, the same screens
//! (text and style) where it compares those. Slice 1 draws a finished, fully cached run: the task list, the footer, and
//! the quit dialog; `q` opens the dialog, `q` again (or the three seconds running out) closes the view, and the exit
//! summary follows on the normal screen.
//!
//! **What is not here.** A key other than `q` and `Ctrl-C` does nothing (Node's navigation, filter, help and rerun keys
//! are slices 2 and 6), so the view only runs when a person cannot have asked for them: see the gate in `preflight.rs`.
//! Whatever the view does not draw as Node does is decided *before* it starts, by [`plan`], and hands the run to Node
//! with nothing written. A resize after the start draws the same frame at the new size, which differs from Node's where
//! its layout wraps (the title, the footer) or scrolls; those are the resize slice's rows.
//!
//! The order of effects for an answered run: the service registry, `.vis/last-summary.json` (Node writes it when the
//! runner ends, before the view waits for a key), then the terminal.

mod draw;
mod summary;

use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use crate::process::reason;
use crate::tty::{Event, Key, Screen};

use super::duration::format_ms;
use super::preflight::{decline, Terminal};
use super::render::describe;
use super::{print_order_matches_node, Answer, Status};
use draw::{fits, render, Model, Row};

/// How long the quit dialog counts down.
const COUNTDOWN: Duration = Duration::from_secs(3);

/// The quit dialog ignores keys this long after it opened (the `q` that opened it can reach it too).
const DEBOUNCE: Duration = Duration::from_millis(200);

/// A string in a package manifest that makes Node ask a question on a terminal before the run (the offer to alias the
/// vite client, `src/preflight/vite-client-override.ts`).
const VITE_CLIENT: &str = "@voidzero-dev/vite-task-client";

/// A run the view will draw: the first frame's model and the window title.
pub(super) struct Plan {
    model: Model,
    title: Option<String>,
}

/// How a started view ended.
pub(super) enum Outcome {
    /// The view ran and closed, and the summary was written.
    Done,
    /// The terminal could not be drawn on (a write failed) after the view started: it was left, nothing more was printed.
    Broken,
    /// The terminal could not be taken over (nothing was drawn).
    NotStarted,
}

/// What `package.json` of the root says the window title is: its `name` when that is a non-empty string, nothing when
/// it is absent or falsy as JavaScript sees it. `None` for a name this module will not write into an escape sequence.
fn window_title(root: &Path) -> Option<Option<String>> {
    let text = std::fs::read_to_string(root.join("package.json")).ok()?;
    let manifest: serde_json::Value = serde_json::from_str(&text).ok()?;

    match manifest.get("name") {
        None | Some(serde_json::Value::Null) | Some(serde_json::Value::Bool(false)) => Some(None),
        Some(serde_json::Value::String(name)) if name.is_empty() => Some(None),
        Some(serde_json::Value::String(name)) if name.chars().all(|c| !c.is_control()) => Some(Some(name.clone())),
        _ => None,
    }
}

/// Whether Node asks its question about aliasing that client: a manifest of the root or of a project names it, or it is
/// installed at the root (`detectViteClientOverride`).
fn asks_about_vite_client(root: &Path, directories: &[&str]) -> bool {
    root.join("node_modules/@voidzero-dev/vite-task-client").symlink_metadata().is_ok()
        || std::iter::once(root.to_path_buf()).chain(directories.iter().map(|directory| root.join(directory))).any(
            |directory| {
                std::fs::read_to_string(directory.join("package.json")).map_or(true, |text| text.contains(VITE_CLIENT))
            },
        )
}

/// Decides whether the view draws this answer exactly as Node does, with every reason to say no checked before
/// anything is written or started. `None` hands the run to Node.
pub(super) fn plan(root: &Path, terminal: &Terminal, answer: &Answer, directories: &[&str]) -> Option<Plan> {
    let ids: Vec<&str> = answer.tasks.iter().map(|task| task.key.id.as_str()).collect();

    if ids.is_empty() || answer.tasks.iter().any(|task| task.status != Status::Hit) {
        return decline(reason::RUN_TERMINAL_RUN);
    }

    // The rows are listed in task id order and printed in the order of the answer: they agree when the ids already
    // rise in the collation Node sorts them by.
    if !print_order_matches_node(&ids) {
        return decline(reason::RUN_TERMINAL_VIEW);
    }

    // An output is shown as stored: it must be text with nothing in it that Node's terminal buffer would interpret, and
    // small enough that Node's 256 KB cap on a task's output does not cut it.
    if answer.tasks.iter().any(|task| !summary::is_plain(&task.terminal_output) || task.terminal_output.len() > 200_000)
    {
        return decline(reason::RUN_TERMINAL_VIEW);
    }

    if answer.tasks.iter().any(|task| task.restore_skipped.is_some() || task.restore_refused.is_some()) {
        return decline(reason::RUN_TERMINAL_RUN);
    }

    let Some(title) = window_title(root) else { return decline(reason::RUN_TERMINAL_VIEW) };

    if asks_about_vite_client(root, directories) {
        return decline(reason::RUN_TERMINAL_VIEW);
    }

    let model = Model {
        title: format!(
            "Completed {} ({})",
            describe(&answer.target, ids.len(), ids[0]),
            format_ms(answer.milliseconds)
        ),
        rows: answer
            .tasks
            .iter()
            .map(|task| Row { id: task.key.id.clone(), duration: format_ms(task.milliseconds) })
            .collect(),
        cached: ids.len(),
        total: ids.len(),
        selected: 0,
        countdown: None,
    };

    if !fits(&model, terminal.columns, terminal.rows) || summary::widest_line(answer) > usize::from(terminal.columns) {
        return decline(reason::RUN_TERMINAL_VIEW);
    }

    Some(Plan { model, title })
}

/// Seconds the dialog shows: `3` when it opens, `1` for the last second, and `0` once it is time to leave.
fn seconds_left(opened: Instant) -> u64 {
    COUNTDOWN.as_secs().saturating_sub(opened.elapsed().as_secs())
}

/// Runs the view until the person closes it, then writes the summary on the normal screen.
pub(super) fn execute(plan: Plan, answer: &Answer) -> Outcome {
    let Plan { mut model, title } = plan;
    let Ok(mut screen) = Screen::enter(title.as_deref()) else { return Outcome::NotStarted };
    let mut dialog: Option<Instant> = None;
    let mut redraw = true;
    let mut clear = false;
    let mut broken = false;

    'view: loop {
        let shown = dialog.map(seconds_left);

        if shown == Some(0) {
            break;
        }

        if shown != model.countdown {
            model.countdown = shown;
            redraw = true;
        }

        if redraw {
            if clear {
                let _ = screen.clear();
                clear = false;
            }

            if screen.draw(|frame| render(&model, frame.area(), frame.buffer_mut())).is_err() {
                broken = true;

                break;
            }

            redraw = false;
        }

        // Wake when the dialog's number is due to change.
        let timeout = dialog.map(|opened| {
            let elapsed = opened.elapsed();

            Duration::from_secs(elapsed.as_secs() + 1).saturating_sub(elapsed) + Duration::from_millis(1)
        });

        for event in screen.wait(timeout) {
            match event {
                Event::Closed | Event::Key(Key::Ctrl('c')) => break 'view,
                Event::Resize => redraw = true,
                Event::Redraw => {
                    redraw = true;
                    clear = true;
                }
                Event::Key(key) => match dialog {
                    None if key == Key::Char('q') => {
                        dialog = Some(Instant::now());
                    }
                    Some(opened) if opened.elapsed() >= DEBOUNCE => {
                        if key == Key::Char('q') {
                            break 'view;
                        }

                        dialog = None;
                    }
                    _ => {}
                },
            }
        }
    }

    let took = SystemTime::now().duration_since(answer.started).map_or(0, |elapsed| elapsed.as_millis() as u64);
    let left = screen.leave();

    if broken || left.is_err() {
        return Outcome::Broken;
    }

    {
        use std::io::Write;

        let mut stdout = std::io::stdout().lock();

        let _ = stdout.write_all(summary::exit_summary(answer, took).as_bytes()).and_then(|()| stdout.flush());
    }

    Outcome::Done
}
