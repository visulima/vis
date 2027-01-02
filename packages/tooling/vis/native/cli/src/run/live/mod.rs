//! The terminal live view of `vis run`: a run that is all cache hits, and a run that executes tasks.
//!
//! On a terminal Node draws a full-screen view (`src/tui/`, a React renderer on the alternate screen) and prints the
//! summary of the run after it closes. This module is the native rebuild of that view, held to the pty replay of
//! `tests/run_tui/` (see `docs/run-tui-rebuild.md`): the same bytes where the replay compares bytes, the same screens
//! (text and style) where it compares those. It draws the task list with its selection, pins, status filter and text
//! filter bar, the rows' live states (a spinner and the time so far for a running task, a tick, a cross, `Local`), the
//! panel of the running slots, the footer with the counts, the help popup and the quit dialog; `q` opens the dialog, `q`
//! again (or the countdown running out) closes the view, and the exit summary follows on the normal screen.
//!
//! **A run that executes tasks** ([`Plan::run`], [`execute_run`]) runs each on a pty through the same runner Node uses
//! (`exec.rs`), schedules them as Node does (`sched.rs`) and leaves what Node leaves: the failure logs, the run summary,
//! and no cache entry (see `sched.rs`). Leaving the view while tasks still go (`q q`, Ctrl-C, the countdown) stops the
//! running tasks with SIGTERM, prints the summary as the rows stood, and then goes on like Node does: tasks that were
//! waiting for a slot still start, and the process exits when they are done. A signal sent to the process stops the tasks
//! and ends it with status 1, with nothing more printed.
//!
//! **The keys that act on the run** (slice 6): `i` puts the view in the input mode, where every key is typed into the terminal of
//! the task shown (`state.rs`); `r` runs every task again and `R` runs the failed task selected again, in place (`sched.rs`). The
//! view cannot hand the run to Node in the middle, so a view of cache hits keeps what a rerun needs (a [`miss::Plan`]) and
//! becomes a run that executes tasks at its first `r`: the plan checked that every task can start before anything was written. A
//! run that was started again prints its exit summary once more for each start, as Node does (see [`drive`]).
//!
//! **What decides before the start.** Whatever the view does not draw as Node does is decided *before* it starts, by [`plan`] and
//! [`Plan::run`], and hands the run to Node with nothing written. The layout is no part of that decision: every size from 40x10 up
//! is laid out by `scene.rs`, and a resize or `Enter` can reach any of them.
//!
//! The order of effects for an answered run of hits: the service registry, `.vis/last-summary.json` (Node writes it
//! when the runner ends, before the view waits for a key), then the terminal. For a run that executes tasks: the service
//! registry, the terminal, the tasks, the summary when the last one ends.

mod draw;
mod exec;
mod failure_block;
mod flex;
mod nodewidth;
mod outpanel;
mod pane;
mod rich;
mod scene;
mod sched;
mod state;
mod summary;
mod termbuf;

use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use crate::process::reason;
use crate::tty::{children, Event, Screen};
use crate::vis_config::LiveSettings;

use super::miss;
use super::preflight::{decline, Terminal};
use super::render::describe;
use super::{print_order_matches_node, Answer, Finished, Status};
use draw::{is_too_small, render, SPLIT_MIN_COLUMNS};
use exec::Executor;

/// The width the exit summary is laid out for: the terminal's at this moment (`process.stdout.columns || 80`).
fn summary_columns() -> u16 {
    match exec::terminal_size().0 {
        0 => 80,
        columns => columns,
    }
}
use pane::View;
use sched::Sched;
use state::{Effect, Flow, Row, Settings, State};

/// A string in a package manifest that makes Node ask a question on a terminal before the run (the offer to alias the
/// vite client, `src/preflight/vite-client-override.ts`).
const VITE_CLIENT: &str = "@voidzero-dev/vite-task-client";

/// How often the running rows' times and the spinner move (the store's tick).
const TICK: Duration = Duration::from_millis(100);

/// How long a view that cannot be used any more (its terminal is gone) waits for a restore of cached outputs to finish before the process ends.
const RESTORE_GRACE: Duration = Duration::from_secs(5);

/// A run the view will draw: the first frame's model and the window title.
pub(super) struct Plan {
    state: State,
    title: Option<String>,
    /// The terminal is below the minimum size when the view starts: it shows the notice, and Node asks for the colours
    /// only once something else is drawn.
    started_small: bool,
    /// What the run executes; `None` for a run of cache hits, which is over before the view starts.
    sched: Option<Box<Sched>>,
    /// `run.quietOnSuccess`: the exit summary leaves out the tasks' output.
    quiet: bool,
    /// What a view of cache hits needs to run the tasks again (`r`); a run that executes tasks has it in its scheduler.
    rerun: Option<Box<miss::Plan>>,
}

impl Plan {
    /// The view of a run of hits can run the tasks again: `plan` is what that takes.
    pub(super) fn with_rerun(mut self, plan: miss::Plan) -> Plan {
        self.rerun = Some(Box::new(plan));

        self
    }
}

/// How a started view ended.
pub(super) enum Outcome {
    /// The view ran and closed, and the summary was written.
    Done,
    /// The terminal could not be drawn on (a write failed) after the view started: it was left, nothing more was printed.
    Broken,
    /// The terminal could not be taken over (nothing was drawn, nothing started).
    NotStarted,
}

/// The tasks of a run of hits in the order the table lists them: the ones of the run's target first, then the ones a `dependsOn` pulled
/// in, each group in task order.
fn rows_of(answer: &Answer) -> Vec<&Finished> {
    let mut tasks: Vec<&Finished> = answer.tasks.iter().collect();

    // The hits are listed in the order they started (the summary file's); the table lists them in task order.
    tasks.sort_by_key(|task| (task.key.target != answer.target, task.graph_index));

    tasks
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

/// What the entry checks of both kinds of run settle: the window title and the settings of the environment (every check that
/// needs no knowledge of how the run goes). The size of the terminal is no part of it: every size from 40x10 up is a start.
fn common_checks(root: &Path, terminal: &Terminal, directories: &[&str]) -> Option<Option<String>> {
    let Some(title) = window_title(root) else { return decline(reason::RUN_TERMINAL_VIEW) };

    if asks_about_vite_client(root, directories) {
        return decline(reason::RUN_TERMINAL_VIEW);
    }

    // A terminal that reports no size at all is one Node asks something else for (and draws at 80x24).
    if terminal.columns == 0 || terminal.rows == 0 {
        return decline(reason::RUN_TERMINAL_VIEW);
    }

    Some(title)
}

/// Decides whether the view draws this answer (every task a hit) exactly as Node does, with every reason to say no checked
/// before anything is written or started. `None` hands the run to Node.
pub(super) fn plan(
    root: &Path,
    terminal: &Terminal,
    answer: &Answer,
    directories: &[&str],
    settings: &LiveSettings,
) -> Option<Plan> {
    // The table lists the tasks of the run's target; the tasks a `dependsOn` pulled in are counted and not listed, after them.
    let listed = rows_of(answer);
    let ids: Vec<&str> =
        listed.iter().filter(|task| task.key.target == answer.target).map(|task| task.key.id.as_str()).collect();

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

    let title = common_checks(root, terminal, directories)?;
    let (shown, hidden): (Vec<_>, Vec<_>) = listed.iter().partition(|task| task.key.target == answer.target);
    let took = |tasks: &[&&Finished]| -> Vec<(String, u64)> {
        tasks.iter().map(|task| (task.key.id.clone(), task.milliseconds)).collect()
    };
    let mut state = State::hits_with_hidden(
        describe(&answer.target, ids.len(), ids[0]),
        &took(&shown.iter().collect::<Vec<_>>()),
        &took(&hidden.iter().collect::<Vec<_>>()),
        answer.milliseconds,
        Instant::now(),
    );

    state.settings.auto_exit_seconds = settings.auto_exit_seconds;

    for (row, task) in listed.iter().enumerate() {
        state.set_output(row, task.terminal_output.clone());
    }

    // The summary's lines wrap at the width of the terminal when the view ends, which only a terminal that is on screen
    // at its size can promise: one below the minimum shows a notice and is waiting to be resized.
    let every_id: Vec<&str> = listed.iter().map(|task| task.key.id.as_str()).collect();

    if !is_too_small(terminal.columns, terminal.rows)
        && summary::widest_line(&state.description, &every_id) > usize::from(terminal.columns)
    {
        return decline(reason::RUN_TERMINAL_VIEW);
    }

    Some(Plan {
        state,
        title,
        started_small: is_too_small(terminal.columns, terminal.rows),
        sched: None,
        quiet: settings.quiet_on_success,
        rerun: None,
    })
}

/// What the entry checks of a run that executes tasks settled, before the tasks are keyed for good: the first frame and the
/// window title. Nothing has been written or started.
pub(super) struct Checked {
    state: State,
    title: Option<String>,
    started_small: bool,
    quiet: bool,
}

/// The tasks of a run as the table lists them: the run's `target`, the ids of its tasks, and the ids of the tasks a `dependsOn`
/// pulled in, which the store counts and the table does not list.
#[derive(Clone, Copy)]
pub(super) struct Listing<'a> {
    pub(super) target: &'a str,
    pub(super) ids: &'a [&'a str],
    pub(super) hidden: &'a [&'a str],
}

/// The entry checks of a run that executes the tasks with these `ids` (in the order the rows are listed), `slots` at a
/// time, and the `hidden` ones the table does not list (what a `dependsOn` pulled in): the layout Node draws must be the layout this
/// module draws, whatever the tasks do. `None` hands the run to Node.
pub(super) fn check_run(
    root: &Path,
    terminal: &Terminal,
    listing: &Listing<'_>,
    slots: usize,
    settings: &LiveSettings,
    directories: &[&str],
) -> Option<Checked> {
    let Listing { target, ids, hidden } = *listing;

    if ids.is_empty() || !print_order_matches_node(ids) {
        return decline(reason::RUN_TERMINAL_VIEW);
    }

    let title = common_checks(root, terminal, directories)?;
    let description = describe(target, ids.len(), ids[0]);
    let state = State::new(
        description,
        ids.iter().map(|id| Row::pending(id)).chain(hidden.iter().map(|id| Row::hidden(id))).collect(),
        Settings { slots, auto_exit_seconds: settings.auto_exit_seconds },
        Instant::now(),
    );
    let every_id: Vec<&str> = ids.iter().chain(hidden).copied().collect();

    if !is_too_small(terminal.columns, terminal.rows)
        && summary::widest_line(&state.description, &every_id) > usize::from(terminal.columns)
    {
        return decline(reason::RUN_TERMINAL_VIEW);
    }

    Some(Checked {
        state,
        title,
        started_small: is_too_small(terminal.columns, terminal.rows),
        quiet: settings.quiet_on_success,
    })
}

impl Plan {
    /// The view of a run of long-lived tasks (a persistent target): every row is one, and the scheduler starts them all at once.
    pub(super) fn persistent(checked: Checked, plan: miss::Plan) -> Plan {
        let Checked { mut state, title, started_small, quiet } = checked;

        for row in &mut state.rows {
            row.persistent = true;
        }

        Plan { state, title, started_small, sched: Some(Box::new(Sched::persistent(plan))), quiet, rerun: None }
    }

    /// The view of a run that executes the tasks of `plan` (settled by `miss::plan`).
    pub(super) fn run(checked: Checked, plan: miss::Plan) -> Plan {
        let Checked { state, title, started_small, quiet } = checked;

        Plan { state, title, started_small, sched: Some(Box::new(Sched::new(plan))), quiet, rerun: None }
    }
}

/// Whether the terminal is below the size Node draws a list in now.
fn is_small(screen: &Screen) -> bool {
    screen.size().is_ok_and(|size| is_too_small(size.width, size.height))
}

/// What the app does between two frames: the screen is laid out, the scroll views measure it and the panels are mounted, laid out
/// again and measured until their sizes stay (`scene::settle`). Below the minimum size there is nothing to lay out.
fn prepare(state: &mut State, screen: &Screen) {
    let (columns, rows) = screen.size().map_or((80, 24), |size| (size.width, size.height));

    if is_too_small(columns, rows) {
        state.unmount_panels();
    } else {
        scene::settle(state, columns, rows);
    }
}

/// What the quit dialog needs the loop to wake for: when its number is due to change.
fn dialog_timeout(state: &State) -> Option<Duration> {
    state.quit.map(|opened| {
        let elapsed = opened.elapsed();

        Duration::from_secs(elapsed.as_secs() + 1).saturating_sub(elapsed) + Duration::from_millis(1)
    })
}

/// Draws the frame when it is due: below the minimum size only the notice, the colour queries with the first frame that
/// is more than that. `false` when the terminal could not be drawn on.
struct Painter {
    asked: bool,
    shown: Option<u64>,
    redraw: bool,
    clear: bool,
}

impl Painter {
    fn new(started_small: bool) -> Painter {
        // Node asks for the colours when it first draws more than the notice (see `Screen::enter`).
        Painter { asked: !started_small, shown: None, redraw: true, clear: false }
    }

    /// The seconds the quit dialog shows now (a change of it is a reason to draw).
    fn note_seconds(&mut self, seconds: Option<u64>) {
        if seconds != self.shown {
            self.shown = seconds;
            self.redraw = true;
        }
    }

    fn paint(&mut self, screen: &mut Screen, state: &State) -> bool {
        if !self.redraw {
            return true;
        }

        if self.clear {
            let _ = screen.clear();
            self.clear = false;
        }

        if !self.asked && !is_small(screen) {
            self.asked = true;

            if screen.ask_colours().is_err() {
                return false;
            }
        }

        if screen.draw(|frame| render(state, self.shown, frame.area(), frame.buffer_mut())).is_err() {
            return false;
        }

        self.redraw = false;

        true
    }

    fn event(&mut self, event: &Event, keys: &mut Vec<crate::tty::Key>, closed: &mut bool) {
        match event {
            Event::Closed => *closed = true,
            // A resize clears the screen and draws it whole, even when the size is what it was: a terminal that was made smaller and
            // larger again in between (a window being dragged) has lost what lay outside the smaller one, and the diff of two equal
            // frames would draw nothing over the gaps.
            Event::Resize | Event::Redraw => {
                self.redraw = true;
                self.clear = true;
            }
            Event::Key(key) => keys.push(key.clone()),
        }
    }
}

/// Runs the view of a run of hits until the person closes it, then writes the summary on the normal screen. `r` runs the tasks again:
/// the view then goes on as the view of a run that executes tasks ([`drive`]), which ends the process itself.
pub(super) fn execute(plan: Plan, answer: &Answer) -> Outcome {
    let Plan { mut state, title, started_small, mut rerun, quiet, .. } = plan;
    // The thread that runs tasks is made before the terminal is taken over: once it is, there is no handing the run to Node.
    let mut executor = match &rerun {
        Some(kit) => match Executor::spawn(kit.tasks.len()) {
            Some(executor) => Some(executor),
            None => return Outcome::NotStarted,
        },
        None => None,
    };
    let Ok(mut screen) = Screen::enter(title.as_deref(), !started_small) else { return Outcome::NotStarted };
    let mut painter = Painter::new(started_small);
    let mut broken = false;

    // `tui.autoExit`: the run is over before the view is, so the dialog opens with the first frame (the app's effect on `done`).
    if state.settings.auto_exit_seconds > 0 {
        state.quit = Some(Instant::now());
    }

    loop {
        // Below the minimum size the dialogs are not mounted.
        state.set_small(is_small(&screen), Instant::now());

        let seconds = state.seconds_left(Instant::now());

        if seconds == Some(0) {
            break;
        }

        painter.note_seconds(seconds);
        prepare(&mut state, &screen);
        // A resize across the layout switch mounts the dialog anew there: the countdown is at its start now.
        painter.note_seconds(state.seconds_left(Instant::now()));

        if !painter.paint(&mut screen, &state) {
            broken = true;

            break;
        }

        // The keys of one read are handled together, each against the state the read started from.
        let mut keys = Vec::new();
        let mut closed = false;

        for event in screen.wait(dialog_timeout(&state)) {
            if matches!(event, Event::Resize | Event::Redraw) {
                state.app_render = true;
            }

            painter.event(&event, &mut keys, &mut closed);
        }

        let mut leave = closed;

        if !keys.is_empty() {
            state.set_small(is_small(&screen), Instant::now());

            leave |= state.press_all(&keys, Instant::now()) == Flow::Leave;
            painter.redraw = true;
        }

        // `r`: nothing runs yet, so the view goes on as a run that executes tasks, with every task looked up again.
        if state.take_effects().contains(&Effect::Rerun) {
            if let (Some(kit), Some(executor)) = (rerun.take(), executor.take()) {
                screen.wake_on(executor.wake_fd());
                miss::raise_open_files_limit();
                painter.redraw = true;

                drive(
                    Drive {
                        sched: Sched::after_hits(*kit),
                        state,
                        screen,
                        painter,
                        executor,
                        quiet,
                        reruns: 1,
                        carried_errors: Vec::new(),
                    },
                    leave,
                );
            }
        }

        if leave {
            break;
        }
    }

    let took = SystemTime::now().duration_since(answer.started).map_or(0, |elapsed| elapsed.as_millis() as u64);
    let left = screen.leave();

    if broken || left.is_err() {
        return Outcome::Broken;
    }

    let outputs: Vec<String> = rows_of(answer).iter().map(|task| task.terminal_output.clone()).collect();

    write_summary_text(&summary::exit_summary(&state, &outputs, took, quiet, summary_columns()));

    Outcome::Done
}

fn write_summary_text(text: &str) {
    use std::io::Write;

    let mut stdout = std::io::stdout().lock();

    let _ = stdout.write_all(text.as_bytes()).and_then(|()| stdout.flush());
}

/// What Node prints on stderr about a run summary it could not write.
fn write_error_text(text: Option<String>) {
    use std::io::Write;

    if let Some(text) = text {
        let _ = std::io::stderr().write_all(text.as_bytes());
    }
}

/// Which task's output the view shows and the size its terminal takes: what Node resizes a running pty to when the task, the
/// terminal or the layout changes (the output panel's size, from an approximation of it: `vis-task-runner-app.tsx`).
fn output_target(state: &State, screen: &Screen) -> (Option<usize>, u16, u16) {
    let row = state.output_row();
    let (columns, rows) = screen.size().map_or((80, 24), |size| (size.width, size.height));
    let width = match state.view {
        View::Split if columns >= SPLIT_MIN_COLUMNS => columns - (f32::from(columns) * 0.4).floor() as u16 - 2,
        View::Split | View::Fullscreen => columns.saturating_sub(2),
        View::List => columns,
    };

    (row, width, rows.saturating_sub(4).max(1))
}

/// Runs the view of a run that executes tasks: the tasks start as soon as the terminal is taken over, and the view is
/// left as the person asks. Ends the process itself once it has started the tasks.
pub(super) fn execute_run(plan: Plan) -> Outcome {
    let Plan { mut state, title, started_small, sched, quiet, .. } = plan;
    let Some(mut sched) = sched else { return Outcome::NotStarted };
    let Some(executor) = Executor::spawn(sched.plan.tasks.len()) else { return Outcome::NotStarted };
    let Ok(mut screen) = Screen::enter(title.as_deref(), !started_small) else { return Outcome::NotStarted };

    screen.wake_on(executor.wake_fd());
    // The store's `startTime`: what `Took` and the title's duration run from.
    state.started = Instant::now();
    miss::raise_open_files_limit();

    // Node's runner ends its graph before it starts the long-lived tasks, and writes the run's summary then.
    if sched.is_persistent() {
        sched.write_start_summary();
    }

    let painter = Painter::new(started_small);

    drive(
        Drive { state, screen, painter, executor, sched: *sched, quiet, reruns: 0, carried_errors: Vec::new() },
        false,
    )
}

/// What the loop of a run that executes tasks owns.
struct Drive {
    state: State,
    screen: Screen,
    painter: Painter,
    executor: Executor,
    sched: Sched,
    quiet: bool,
    /// How often the run was started again (`r`).
    reruns: usize,
    /// What the passes that a rerun replaced could not write (the run summary), for the message Node prints about it.
    carried_errors: Vec<String>,
}

impl Drive {
    /// What the keys of the last read asked for, in the order they came: bytes for a task's terminal, a task to run again, every
    /// task to run again.
    fn apply_effects(&mut self) {
        for effect in self.state.take_effects() {
            match effect {
                Effect::Write { row, bytes } => self.sched.write(row, bytes),
                Effect::Retry { row } => self.sched.retry(&self.executor, row),
                Effect::Rerun => {
                    let next = self.sched.rerun();

                    self.carried_errors.extend(self.sched.take_summary_error());
                    self.sched = next;
                    self.reruns += 1;
                }
            }
        }
    }
}

/// The loop of a run that executes tasks: the view, the scheduler and the keys, until the person closes the view; then the exit
/// summary, the tail of the run without a view, and the end of the process.
///
/// **The exit summary is printed once for every start of the run.** Node's runner calls `startCommand` at each start, which renders
/// the app again (the same instance: the state of the view stays) and subscribes the printing of the summary to the end of that
/// instance once more, so after `r` it is printed twice, after two of them three times, each with the time of its own printing.
/// A retry starts no run and prints nothing more.
fn drive(mut d: Drive, leave_first: bool) -> ! {
    let mut next_tick = Instant::now() + TICK;
    let mut synced = output_target(&d.state, &d.screen);
    let mut broken = false;
    let mut abandoned = false;
    let mut leave = leave_first;

    while !leave {
        let now = Instant::now();

        d.state.set_small(is_small(&d.screen), now);

        if d.executor.is_dead() {
            broken = true;

            break;
        }

        // Take what has ended since the last look, then start what the free slots allow. (The wake-up pipe is emptied
        // first: a message sent after this look wakes the next wait.)
        d.executor.drain();

        let received = d.sched.receive(&mut d.state, &d.executor);
        let started = d.sched.schedule(&mut d.state, &d.executor, now);
        let rendered = d.sched.render_failures(&mut d.state);

        d.sched.escalate(now);

        if received || started || rendered {
            d.painter.redraw = true;
            d.state.app_render = true;
        }

        if d.sched.is_over() && !d.state.done {
            d.sched.finish();
            d.state.mark_done(now);
            d.painter.redraw = true;
            d.state.app_render = true;
        }

        // The effect that ends the input mode when the task shown has ended runs after the render that showed it.
        d.state.sync_interactive();

        if now >= next_tick {
            while next_tick <= now {
                next_tick += TICK;
            }

            d.state.frame = (now.saturating_duration_since(d.state.started).as_millis() / TICK.as_millis()) as usize;

            if d.state.tick(now) {
                d.painter.redraw = true;
                d.state.app_render = true;
            }
        }

        let seconds = d.state.seconds_left(now);

        if seconds == Some(0) {
            break;
        }

        d.painter.note_seconds(seconds);
        prepare(&mut d.state, &d.screen);
        d.painter.note_seconds(d.state.seconds_left(Instant::now()));

        if !d.painter.paint(&mut d.screen, &d.state) {
            broken = true;

            break;
        }

        let tick = (d.state.ticking() > 0)
            .then(|| next_tick.saturating_duration_since(Instant::now()) + Duration::from_millis(1));
        let kill =
            d.sched.next_deadline().map(|at| at.saturating_duration_since(Instant::now()) + Duration::from_millis(1));
        let timeout = [dialog_timeout(&d.state), tick, kill].into_iter().flatten().min();
        let mut keys = Vec::new();
        let mut closed = false;

        for event in d.screen.wait(timeout) {
            if matches!(event, Event::Resize | Event::Redraw) {
                d.state.app_render = true;
            }

            d.painter.event(&event, &mut keys, &mut closed);
        }

        if closed {
            abandoned = true;

            break;
        }

        if !keys.is_empty() {
            d.state.set_small(is_small(&d.screen), Instant::now());

            leave = d.state.press_all(&keys, Instant::now()) == Flow::Leave;
            d.painter.redraw = true;
        }

        // What the keys asked for is done even when the same read closes the view: Node's loop has the request by then.
        d.apply_effects();

        // The pty of the task whose output the view would show takes the panel's size when the task or the terminal changes.
        let target = output_target(&d.state, &d.screen);

        if target != synced {
            synced = target;

            if let (Some(row), columns, rows) = target {
                d.sched.resize(row, columns, rows);
            }
        }
    }

    let Drive { mut state, screen, executor, mut sched, quiet, reruns, mut carried_errors, .. } = d;

    if broken || abandoned {
        // The terminal cannot be used (a failed write, or it is gone): nothing is printed, nothing is left running.
        let _ = screen.leave();

        let_restores_finish(&mut sched, &mut state, &executor);

        children::terminate_all();
        std::process::exit(1);
    }

    // The blocks that are still being made are not wanted: nothing is left of Node's entry when the view is gone.
    sched.cancel_renders();

    // A task whose process has started since the last look must be asked to stop too.
    executor.drain();
    sched.receive(&mut state, &executor);

    // The exit summary shows the rows as they stand now: tasks that are still going are skipped in it.
    let text = |state: &State, sched: &Sched| {
        summary::exit_summary(
            state,
            &sched.outputs,
            state.started.elapsed().as_millis() as u64,
            quiet,
            exec::terminal_size().0,
        )
    };

    sched.terminate_running();

    // Long-lived tasks are swept too, so that what a server left behind in its group (the leader may be gone, its children not)
    // is stopped as well: SIGKILL after the grace period. The servers were asked to stop above, once: a second SIGTERM would reach
    // one that treats it as a request to quit at once.
    let sweep = sched.is_persistent().then(children::hold);

    // The handlers of the view go with the screen and the ones for the tail of the run come in: no signal is let through
    // between them.
    let mut tail = None;
    let left = crate::tty::with_signals_blocked(|| {
        let left = screen.leave();

        miss::catch_signals();
        tail = Some(children::SweepOnSignal::install());

        left
    });

    if left.is_err() {
        let_restores_finish(&mut sched, &mut state, &executor);
        children::terminate_all();
        std::process::exit(1);
    }

    for _ in 0..=reruns {
        write_summary_text(&text(&state, &sched));
    }

    for error in carried_errors.drain(..) {
        write_error_text(Some(error));
    }

    write_error_text(sched.take_summary_error());

    finish_headless(&mut sched, &mut state, &executor);
    write_error_text(sched.take_summary_error());

    if let Some(sweep) = &sweep {
        children::finish(sweep);
    }

    drop(tail);
    miss::release_signals();

    // The terminal is back and everything the run owed it is printed: Node's notices come last, and the status stays the run's.
    super::post_command::finish(state.exit_code())
}

/// A restore of cached outputs that is swapping a tree is let finish, for a moment, before the process ends without the tail of the run
/// (a terminal that is gone, a runner that is dead): the files are the person's, and a process that ends between two renames of the
/// restore leaves `dist` missing. Nothing more starts.
fn let_restores_finish(sched: &mut Sched, state: &mut State, executor: &Executor) {
    sched.abort(false);

    let end = Instant::now() + RESTORE_GRACE;

    while sched.is_restoring() && Instant::now() < end {
        executor.wait(Duration::from_millis(10));
        executor.drain();
        sched.receive(state, executor);
    }
}

/// What Node's run does once the view is gone: the tasks that were waiting for a slot still start, the ones that end are
/// recorded, and the process ends when the last one has (with the summary written, unless a signal stopped the run). A
/// SIGINT or SIGTERM aborts what runs and starts nothing more, as the runner of the Node run does.
fn finish_headless(sched: &mut Sched, state: &mut State, executor: &Executor) {
    loop {
        if miss::signal_counts() != (0, 0) && !sched.aborted {
            sched.abort(miss::FIRST_SIGNAL.load(std::sync::atomic::Ordering::SeqCst) == libc::SIGINT);
        }

        executor.drain();
        sched.receive(state, executor);
        sched.schedule(state, executor, Instant::now());
        sched.escalate(Instant::now());

        if sched.is_over() {
            break;
        }

        // A long-lived task that outlives SIGKILL's turn must not keep the shell from coming back.
        if sched.gave_up(Instant::now()) {
            children::terminate_all();

            break;
        }

        if executor.is_dead() {
            let_restores_finish(sched, state, executor);
            children::terminate_all();
            std::process::exit(1);
        }

        executor.wait(Duration::from_millis(10));
    }

    sched.finish();
}
