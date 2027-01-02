//! What the view remembers and what a key does to it, as one pure type: Node's `TaskStore` (the parts a finished, fully
//! cached run reaches) and the key handlers of `vis-task-runner-app.tsx` and `quit-dialog.tsx`, in the order Node tries
//! them. The frame is a function of this state (`draw.rs`); nothing here writes to a terminal or reads a clock but
//! through the `now` it is given.
//!
//! **The handlers of one read see the state as it was drawn.** Node's input layer hands the app the events of one read
//! one after the other in one tick, and React draws between ticks, so every handler of the read closes over the state of
//! the last frame: `j` then `Down` in one write move the selection once (both compute "the row after the one that was
//! selected"), and `e` then `Left` then `f` typed into the bar in one write leave `f` where `e` was. What a handler
//! writes goes to the store at once, so the last write wins. [`State::press_all`] is that: it takes the [`Seen`]
//! snapshot, and each [`State::press`] reads the snapshot and writes the state. (The popup's scroll is the one thing a
//! handler reads live: it moves an imperative scroll view, which keeps its own offset.)
//!
//! **Below the minimum size the dialogs are not mounted.** Node returns the notice before it builds them, so the quit
//! dialog has no countdown and no key handler, and the help popup's scroll view is gone, while the app's own handler keeps
//! running (it still opens and closes them, and ignores every key but `Ctrl-C` once the quit dialog is open). A dialog that is
//! open when the terminal grows again is mounted anew: the countdown starts from 3, the debounce from that moment, and
//! the popup at its top ([`State::set_small`]).
//!
//! The order of the handlers is the behaviour, quirks included: `?`, `q`, `r`, `R` and `F` are tried before the filter
//! bar gets a key, so the bar cannot take them as text; closing the bar drops its text; the list ignores the paging
//! keys. `r` and `R` are consumed only once the run is over (Node's `state.done`): while it goes they fall through, and the filter
//! bar takes them as text.
//!
//! **What a key asks of the outside world is an [`Effect`]**, collected in order and applied by the loop that owns the scheduler:
//! bytes for a task's terminal (the input mode, `i`), a rerun of every task (`r`), the retry of one (`R`). The state changes a
//! request makes to the store (`requestRerun`, `requestRetry`) are made here, at once, as Node's store makes them.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::pane::{Focus, Layouts, Pane, View};
use super::scene::Wrapped;
use crate::tty::{Key, Name};

/// The quit dialog counts down from this.
pub(super) const COUNTDOWN: Duration = Duration::from_secs(3);

/// `PgUp`, `PgDn`, `Ctrl-U` and `Ctrl-D` scroll the output panel by this many rows.
const PAGE: i64 = 12;

/// The quit dialog ignores keys this long after it opened (the `q` that opened it can reach it too).
pub(super) const DEBOUNCE: Duration = Duration::from_millis(200);

/// Where a task is: the statuses of Node's rows (`pending`, `running`, and the results `success`, `failure` and
/// `local-cache`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Pending,
    Running,
    Success,
    Failure,
    /// Its entry was in the cache (`local-cache`): the cache column says `Local`.
    Hit,
    /// It never started because a task it waits for failed (`skipped`): a dash, counted by nobody.
    Skipped,
}

impl Phase {
    /// A task that has a result.
    pub(super) fn is_finished(self) -> bool {
        !matches!(self, Phase::Pending | Phase::Running)
    }
}

/// One task row.
pub(super) struct Row {
    pub(super) id: String,
    pub(super) phase: Phase,
    /// How long the task took, once it has a result (`res.endTime - res.startTime`).
    pub(super) duration_ms: Option<u64>,
    /// When it started running, and how long that was at the last tick (`elapsed` of the row, which the store refreshes
    /// every 100 ms: a frame shows the value of the last tick, not of the moment it is drawn).
    pub(super) started: Option<Instant>,
    pub(super) elapsed_ms: u64,
    /// A long-lived task (a persistent target: a server, a watcher): a running one is drawn as a service that is up.
    pub(super) persistent: bool,
    /// The row says running and no process is behind it: what `R` leaves on a long-lived task (Node's retry finds the task in
    /// neither list it looks in and starts nothing). The run's counts do not count it as running.
    pub(super) ghost: bool,
    /// A task of the run that the table does not list: the tasks a `dependsOn` pulls in that are not of the target the run names. The
    /// store counts them (what ran, what failed, what is cached) and lists nothing of them.
    pub(super) hidden: bool,
}

impl Row {
    pub(super) fn pending(id: &str) -> Row {
        Row {
            id: id.to_owned(),
            phase: Phase::Pending,
            duration_ms: None,
            started: None,
            elapsed_ms: 0,
            persistent: false,
            ghost: false,
            hidden: false,
        }
    }

    /// A task the table does not list (see [`Row::hidden`]).
    pub(super) fn hidden(id: &str) -> Row {
        Row { hidden: true, ..Row::pending(id) }
    }

    /// A task that was a cache hit and took `milliseconds`.
    pub(super) fn hit(id: &str, milliseconds: u64) -> Row {
        Row { phase: Phase::Hit, duration_ms: Some(milliseconds), ..Row::pending(id) }
    }
}

/// `statusFilter` of the store: the `F` key cycles through these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum Status {
    #[default]
    All,
    Failed,
    Running,
    Passed,
}

impl Status {
    fn next(self) -> Status {
        match self {
            Status::All => Status::Failed,
            Status::Failed => Status::Running,
            Status::Running => Status::Passed,
            Status::Passed => Status::All,
        }
    }

    /// The label the status summary shows, `[failed]`, for every filter but `All`.
    pub(super) fn label(self) -> Option<&'static str> {
        match self {
            Status::All => None,
            Status::Failed => Some("[failed]"),
            Status::Running => Some("[running]"),
            Status::Passed => Some("[passed]"),
        }
    }

    /// Whether a row in this phase passes the filter: `running` takes the tasks that are not over, `passed` the ones that
    /// succeeded or hit the cache.
    fn shows(self, phase: Phase) -> bool {
        match self {
            Status::All => true,
            Status::Failed => phase == Phase::Failure,
            Status::Running => matches!(phase, Phase::Running | Phase::Pending),
            Status::Passed => matches!(phase, Phase::Success | Phase::Hit),
        }
    }
}

/// What a key asks the owner of the scheduler to do, in the order the keys came.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Effect {
    /// Bytes for the terminal of the task `row` (the input mode).
    Write { row: usize, bytes: Vec<u8> },
    /// Run every task again (`r`): the store was reset already.
    Rerun,
    /// Run the failed task `row` again, in place (`R`): its row was set to running already.
    Retry { row: usize },
}

/// How far a key got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Flow {
    Stay,
    /// The view is over: `Ctrl-C`, or `q` in the quit dialog.
    Leave,
}

/// The help popup's scroll movement a key asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scroll {
    By(i64),
    Top,
    Bottom,
}

/// What the handlers of one read see: the state as the last frame was drawn from it.
pub(super) struct Seen {
    quit: Option<Instant>,
    small: bool,
    help: bool,
    filter_active: bool,
    filter_text: String,
    status: Status,
    /// The rows that pass the filters, and the position of the selection in them.
    visible: Vec<usize>,
    selected: usize,
    view: View,
    focus: Focus,
    auto_scroll: bool,
    /// The task whose output the panel shows is running (`i` is its key then).
    output_running: bool,
    /// The row whose output the panel shows (`outputTaskId`): where the input mode sends its bytes.
    output_row: Option<usize>,
    /// The row the input mode is on, if it is (which of the two handlers is active).
    interactive: Option<usize>,
    /// All tasks are over (`state.done`): `r` and `R` act only then.
    done: bool,
    /// The selected row (in the filtered list), for `R`.
    selected_row: Option<usize>,
}

/// What the run is configured with that the view shows or acts on.
#[derive(Clone, Copy, Debug)]
pub(super) struct Settings {
    /// Tasks in flight at once (`--parallel`, default 3): the parallel-slot panel shows this many.
    pub(super) slots: usize,
    /// `tui.autoExit` as seconds: the quit dialog opens by itself after a clean run and counts down from this (0: it does not).
    pub(super) auto_exit_seconds: u32,
}

/// The state of the view.
pub(super) struct State {
    /// What the trees that were laid out remember, for the next layout call.
    pub(super) layouts: Layouts,
    /// `target build for 4 projects`: what the title says the run is.
    pub(super) description: String,
    /// The listed rows first, then the tasks the table does not list (see [`Row::hidden`]).
    pub(super) rows: Vec<Row>,
    /// `running` of the store: tasks started minus results received, never below 0. It counts what the table does not list and a
    /// skipped task's result takes one away, so it can say less than the rows that are running do.
    running_count: usize,
    pub(super) settings: Settings,
    /// The view was left with `Ctrl-C` typed as a key: an interrupt, whose exit status is its own and not the run's.
    pub(super) interrupted: bool,
    /// When the store was made (`startTime`): the exit summary's `Took` and the title's duration run from it.
    pub(super) started: Instant,
    /// All tasks have ended (`done`), and how long the run took when they did (`endTime - startTime`).
    pub(super) done: bool,
    pub(super) end_ms: u64,
    /// Position in the rows that pass the filters.
    pub(super) selected: usize,
    /// The task pinned to each of the two output slots, by row index.
    pub(super) pins: [Option<usize>; 2],
    pub(super) status: Status,
    /// The text filter bar is open.
    pub(super) filter_active: bool,
    pub(super) filter_text: String,
    /// The help popup is open: its scroll view, which keeps the window it measured (`Pane`) as the kit's does.
    pub(super) help: Option<Pane>,
    /// The quit dialog's scroll view (mounted while it is open), and the number it last showed.
    pub(super) quit_view: Option<Pane>,
    pub(super) quit_shown: Option<u64>,
    /// The quit dialog is open, since this moment (the moment it was mounted: see [`State::set_small`]).
    pub(super) quit: Option<Instant>,
    /// The terminal is below the minimum size: the notice is all there is, and the dialogs are not mounted.
    small: bool,
    /// Which frame of the spinner the running rows show.
    pub(super) frame: usize,
    /// The list alone, the list and the output panel, or the output panel alone, and which panel of the split has the keys.
    pub(super) view: View,
    pub(super) focus: Focus,
    /// `autoScroll` of the app: the output panel follows new output (`f` toggles it, scrolling by hand turns it off).
    pub(super) auto_scroll: bool,
    /// What each task printed so far, as its terminal buffer holds it, and how often that changed.
    texts: Vec<String>,
    versions: Vec<u64>,
    /// What Node's function made of a failed task's text (`failure-render.ts`): shown in the panel instead of the text while the
    /// row is failed. Node derives it from the status and the text; the answer comes later here, and goes with either changing.
    rendered: Vec<Option<String>>,
    /// The panel showing the row was mounted before the row failed: its block takes the place of the text in the mounted panel (the
    /// scroll view's own rule for new content), where a panel opened after the failure opens on the block, at its top.
    watching: Vec<bool>,
    /// The input mode is on, for this row's task (`interactiveMode`; the row is where `i` was pressed, which Node does not
    /// remember: see [`State::sync_interactive`]).
    pub(super) interactive: Option<usize>,
    /// The rows whose task has a process that is still there: Node's `stdinRegistry` (an entry from the task's start to its close).
    pub(super) writable: Vec<bool>,
    /// What the keys of the last read asked for, in order.
    effects: Vec<Effect>,
    /// The scroll view of the output panel while it is mounted, and the rows it shows.
    pub(super) pane: Option<Pane>,
    /// The text of the panel's task, parsed (a cache the layout fills: the task, its version, the wrapped rows by width).
    pub(super) wrapped: RefCell<Option<(usize, u64, Rc<Wrapped>)>>,
    /// The scroll view of the task list while the list is drawn.
    pub(super) list: Option<Pane>,
    /// Whether the split view was last laid out stacked (`None` while it is not drawn): the two layouts are different elements, so
    /// crossing the 100-column switch mounts both panels anew.
    pub(super) stacked: Option<bool>,
    /// The app rendered since the screen was last laid out (a key, a tick, a resize, a task's news): its scroll views render with it.
    pub(super) app_render: bool,
    /// `splitOutput`, `savedScrollRef.list` and `splitList` of the app: where the windows were when the view changed.
    saved_output: usize,
    saved_list: usize,
    saved_split_list: usize,
    /// A `scrollTo` the app made right after it mounted the panels (it runs on the next tick, so after the first measurement).
    restore: Option<usize>,
    restore_list: Option<usize>,
}

impl State {
    /// A run that has not started: `rows` as they are (pending, normally).
    pub(super) fn new(description: String, rows: Vec<Row>, settings: Settings, now: Instant) -> State {
        let count = rows.len();

        State {
            description,
            rows,
            running_count: 0,
            settings,
            interrupted: false,
            started: now,
            done: false,
            end_ms: 0,
            selected: 0,
            pins: [None, None],
            status: Status::All,
            filter_active: false,
            filter_text: String::new(),
            help: None,
            layouts: Layouts::default(),
            quit_view: None,
            quit_shown: None,
            quit: None,
            small: false,
            frame: 0,
            view: View::List,
            focus: Focus::Tasks,
            auto_scroll: true,
            texts: vec![String::new(); count],
            versions: vec![0; count],
            rendered: vec![None; count],
            watching: vec![false; count],
            interactive: None,
            writable: vec![false; count],
            effects: Vec::new(),
            pane: None,
            wrapped: RefCell::new(None),
            list: None,
            stacked: None,
            app_render: true,
            saved_output: 0,
            saved_list: 0,
            saved_split_list: 0,
            restore: None,
            restore_list: None,
        }
    }

    /// A run of cache hits that is over: `(id, how long the lookup took)` for each task, and how long the run took.
    #[cfg(test)]
    pub(super) fn hits(description: String, tasks: &[(String, u64)], milliseconds: u64, now: Instant) -> State {
        State::hits_with_hidden(description, tasks, &[], milliseconds, now)
    }

    /// A run of cache hits that is over, with tasks the table does not list after the ones it does.
    pub(super) fn hits_with_hidden(
        description: String,
        tasks: &[(String, u64)],
        hidden: &[(String, u64)],
        milliseconds: u64,
        now: Instant,
    ) -> State {
        let rows = tasks
            .iter()
            .map(|(id, took)| Row::hit(id, *took))
            .chain(hidden.iter().map(|(id, took)| Row { hidden: true, ..Row::hit(id, *took) }))
            .collect();
        let mut state = State::new(description, rows, Settings { slots: 3, auto_exit_seconds: 0 }, now);

        state.done = true;
        state.end_ms = milliseconds;

        state
    }

    /// `Running target build for 4 projects...` while tasks run, `Completed ... (1 s 20 ms)` once they are over.
    pub(super) fn title(&self) -> String {
        if self.done {
            format!("Completed {} ({})", self.description, super::super::duration::format_ms(self.end_ms))
        } else {
            format!("Running {}...", self.description)
        }
    }

    fn count(&self, phase: Phase) -> usize {
        self.rows.iter().filter(|row| row.phase == phase).count()
    }

    pub(super) fn succeeded(&self) -> usize {
        self.count(Phase::Success)
    }

    pub(super) fn cached(&self) -> usize {
        self.count(Phase::Hit)
    }

    pub(super) fn failed(&self) -> usize {
        self.count(Phase::Failure)
    }

    /// The tasks the store counts as running (`running`): what was started minus the results that came, as the store adds and takes
    /// them away (a row that `R` left running on a long-lived task was never started, a skipped task's result takes one away).
    pub(super) fn running(&self) -> usize {
        self.running_count
    }

    /// The rows the store's tick updates (every running row, one with no process behind it too).
    pub(super) fn ticking(&self) -> usize {
        self.rows.iter().filter(|row| row.phase == Phase::Running && !row.hidden).count()
    }

    /// Every task of the run, the ones the table does not list included (`totalTasks`).
    pub(super) fn total(&self) -> usize {
        self.rows.len()
    }

    /// `startTasks`: the rows start running, with an elapsed time of 0.
    pub(super) fn start_tasks(&mut self, indices: &[usize], now: Instant) {
        self.app_render = true;
        self.running_count += indices.len();

        for &index in indices {
            let row = &mut self.rows[index];

            row.phase = Phase::Running;
            row.started = Some(now);
            row.elapsed_ms = 0;
            row.ghost = false;
            self.shown_changed(index);
        }
    }

    /// `endTasks` for one task: its result, and the selection goes to the first failed row when this one failed.
    pub(super) fn end_task(&mut self, index: usize, phase: Phase, duration_ms: u64) {
        self.app_render = true;
        self.running_count = self.running_count.saturating_sub(1);

        let row = &mut self.rows[index];

        row.phase = phase;
        row.duration_ms = Some(duration_ms);
        row.started = None;
        self.shown_changed(index);

        if phase == Phase::Failure {
            self.note_failure(index);

            if let Some(first) = self.first_failed() {
                self.selected = first;
            }
        }
    }

    /// The first failed row the table lists.
    fn first_failed(&self) -> Option<usize> {
        self.rows.iter().position(|row| row.phase == Phase::Failure && !row.hidden)
    }

    /// `endTasks` for a task that never started because a task it waits for failed: its result is `skipped`, it took no time, and the
    /// store takes one from its running count as it does for any result.
    pub(super) fn skip_task(&mut self, index: usize) {
        self.app_render = true;
        self.running_count = self.running_count.saturating_sub(1);

        let row = &mut self.rows[index];

        row.phase = Phase::Skipped;
        row.duration_ms = Some(0);
        row.started = None;
        self.shown_changed(index);
    }

    /// The store's 100 ms tick: every running row takes the time since it started. Whether anything changed.
    pub(super) fn tick(&mut self, now: Instant) -> bool {
        let mut changed = false;

        // The store times the rows of the table; a task it does not list has no clock to tick.
        for row in self.rows.iter_mut().filter(|row| !row.hidden) {
            if let (Phase::Running, Some(started)) = (row.phase, row.started) {
                row.elapsed_ms = now.saturating_duration_since(started).as_millis() as u64;
                changed = true;
            }
        }

        changed
    }

    /// `markDone`: every task has a result. A clean run with auto-exit on opens the quit dialog by itself.
    pub(super) fn mark_done(&mut self, now: Instant) {
        self.app_render = true;
        self.done = true;
        self.end_ms = now.saturating_duration_since(self.started).as_millis() as u64;

        if self.settings.auto_exit_seconds > 0 && self.failed() == 0 && self.quit.is_none() {
            self.quit = Some(now);
        }
    }

    /// The exit status of the run once the view is closed (`viewExitCode`): 1 while a task is failed, as a run without a terminal ends,
    /// and 0 otherwise; closing with `Ctrl-C` typed as a key is an interrupt and keeps 0 whatever failed.
    pub(super) fn exit_code(&self) -> i32 {
        i32::from(!self.interrupted && self.failed() > 0)
    }

    /// How long the quit dialog counts down from (`autoExitSeconds || 3`).
    pub(super) fn countdown(&self) -> Duration {
        if self.settings.auto_exit_seconds > 0 {
            Duration::from_secs(u64::from(self.settings.auto_exit_seconds))
        } else {
            COUNTDOWN
        }
    }

    /// The rows that pass the status and text filters, as indices into `rows`, in order (`filteredRows`).
    pub(super) fn visible(&self) -> Vec<usize> {
        let lower = (!self.filter_text.is_empty()).then(|| self.filter_text.to_lowercase());

        (0..self.rows.len())
            .filter(|&index| {
                !self.rows[index].hidden
                    && self.status.shows(self.rows[index].phase)
                    && lower.as_ref().is_none_or(|needle| self.rows[index].id.to_lowercase().contains(needle.as_str()))
            })
            .collect()
    }

    /// What the quit dialog shows, in seconds: `3` when it opens, `1` for the last second, `0` once it is time to leave.
    pub(super) fn seconds_left(&self, now: Instant) -> Option<u64> {
        self.quit
            .filter(|_| !self.small)
            .map(|opened| self.countdown().as_secs().saturating_sub(now.saturating_duration_since(opened).as_secs()))
    }

    /// The terminal is (or is no longer) below the minimum size. Going below unmounts the dialogs; coming back mounts
    /// an open one anew, at `now`.
    pub(super) fn set_small(&mut self, small: bool, now: Instant) {
        if small == self.small {
            return;
        }

        self.small = small;

        if small {
            if self.help.is_some() {
                self.help = Some(Pane::default());
            }
        } else if self.quit.is_some() {
            self.quit = Some(now);
        }
    }

    /// The help popup moves, by the lines a key asks for (a popup that is not mounted does not). The scroll view clamps to what it
    /// measured, which a resize can leave behind.
    pub(super) fn scroll_help(&mut self, scroll: Scroll) {
        let Some(pane) = self.help.as_mut().filter(|_| !self.small) else { return };

        match scroll {
            Scroll::By(lines) => pane.scroll_by(lines),
            Scroll::Top => pane.scroll_to_top(),
            Scroll::Bottom => pane.scroll_to_bottom(),
        }
    }

    /// The row whose output the panel shows: the task pinned to the first slot, else the selected one (`outputTaskId`).
    pub(super) fn output_row(&self) -> Option<usize> {
        self.pins[0].or_else(|| self.visible().get(self.selected).copied())
    }

    /// What the panel shows for `row`: what it printed so far, as its terminal buffer holds it; for a failed task whose block has
    /// come (`failure-render.ts` puts it in front of the text), the block and the text.
    pub(super) fn text(&self, row: usize) -> &str {
        match &self.rendered[row] {
            Some(block) if self.rows[row].phase == Phase::Failure => block,
            _ => &self.texts[row],
        }
    }

    /// The row whose block is worth asking for: the one the panel would show, failed, with no block yet. Node renders the block
    /// of that task only (`outputTaskId`), whether the panel is open or not.
    pub(super) fn block_wanted(&self) -> Option<usize> {
        self.output_row().filter(|&row| self.rows[row].phase == Phase::Failure && self.rendered[row].is_none())
    }

    /// What the row printed, without a block.
    pub(super) fn raw_text(&self, row: usize) -> &str {
        &self.texts[row]
    }

    /// The block of a failed row's text has come. The panel that shows the row is mounted anew, as if it had been opened on the
    /// block (`scrollTo(0)` after the mount: a panel opens at its top). Whether something changed.
    pub(super) fn set_rendered(&mut self, row: usize, block: String) -> bool {
        if self.rows[row].phase != Phase::Failure || self.rendered[row].as_ref() == Some(&block) {
            return false;
        }

        self.rendered[row] = Some(block);
        self.shown_changed(row);

        if self.view != View::List && self.output_row() == Some(row) {
            if !self.watching[row] {
                self.pane = None;
                self.restore = Some(0);
            }

            return true;
        }

        false
    }

    /// The panel goes (the view changed): the next one is mounted after whatever has happened to its row.
    fn unmount_pane(&mut self) {
        self.pane = None;
        self.watching.fill(false);
    }

    /// A task has failed: whether the panel that shows it was mounted before.
    fn note_failure(&mut self, row: usize) {
        self.watching[row] = self.view != View::List && self.pane.is_some() && self.output_row() == Some(row);
    }

    /// What `text(row)` returns may have changed with the phase or the block: the layout's cache goes by the version.
    fn shown_changed(&mut self, row: usize) {
        if self.rendered[row].is_some() {
            self.versions[row] += 1;
            self.app_render = true;
        }
    }

    /// The terminal buffer of `row` now holds `text` (Node's `setOutput`, or the output a finished task leaves).
    pub(super) fn set_output(&mut self, row: usize, text: String) -> bool {
        if self.texts[row] == text {
            return false;
        }

        self.texts[row] = text;
        self.rendered[row] = None;
        self.versions[row] += 1;
        self.app_render = true;

        // Only the panel on screen has anything to redraw.
        self.view != View::List && self.output_row() == Some(row)
    }

    /// How often the text of `row` changed.
    pub(super) fn version(&self, row: usize) -> u64 {
        self.versions[row]
    }

    /// The calls the app makes a tick after it changed the view (`restoreScrollPositions`) and the scrolls of the keys: they run
    /// once the frame has settled, and the next render has what they set. Whether a state changed.
    pub(super) fn apply_restores(&mut self) -> bool {
        let mut applied = false;

        // The app's timer fires once: with no scroll view mounted (a task that has printed nothing shows a message) it does nothing.
        let (restore, restore_list) = (self.restore.take(), self.restore_list.take());

        if let (Some(offset), Some(pane)) = (restore, &mut self.pane) {
            pane.scroll_to(offset);
        }

        if let (Some(offset), Some(pane)) = (restore_list, &mut self.list) {
            pane.scroll_to(offset);
        }

        for pane in [self.pane.as_mut(), self.list.as_mut(), self.help.as_mut()].into_iter().flatten() {
            applied |= pane.flush();
        }

        applied
    }

    /// The terminal is below the minimum size: the app returns the notice before it builds any panel, so the scroll views are gone and
    /// come back mounted anew.
    pub(super) fn unmount_panels(&mut self) {
        self.unmount_pane();
        self.list = None;
        self.quit_view = None;
        self.stacked = None;
        self.restore = None;
        self.restore_list = None;
    }

    /// `scrollToSelected`: the list's window puts the selected row two rows from its top, as far as the content lets it.
    fn scroll_to_selected(&mut self) {
        let target = self.selected.saturating_sub(2);

        if let Some(pane) = &mut self.list {
            pane.scroll_to(target);
        }
    }

    /// The keys of the output panel (`f`, the scrolling keys): whether `key` was one of them.
    fn scroll_keys(&mut self, seen: &Seen, key: &Key) -> bool {
        let input = key.input.as_str();
        let name = key.name;
        let by = |state: &mut State, rows: i64| {
            state.auto_scroll = false;

            if let Some(pane) = &mut state.pane {
                pane.scroll_by(rows);
            }
        };

        if input == "f" {
            // The toggle reads the state of the last frame; what it does to the window is live.
            let enable = !seen.auto_scroll;

            self.auto_scroll = enable;

            if let (true, Some(pane)) = (enable, &mut self.pane) {
                pane.scroll_to_bottom();
            }
        } else if name == Name::Down || input == "j" {
            by(self, 1);
        } else if name == Name::Up || input == "k" {
            by(self, -1);
        } else if name == Name::PageDown || (key.ctrl && input == "d") {
            by(self, PAGE);
        } else if name == Name::PageUp || (key.ctrl && input == "u") {
            by(self, -PAGE);
        } else if name == Name::Home {
            self.auto_scroll = false;

            if let Some(pane) = &mut self.pane {
                pane.scroll_to_top();
            }
        } else if name == Name::End {
            self.auto_scroll = true;

            if let Some(pane) = &mut self.pane {
                pane.scroll_to_bottom();
            }
        } else {
            return false;
        }

        true
    }

    /// The handler of the input mode (`useInput` with `isActive: interactiveMode`): `Esc` leaves and is never forwarded; any other
    /// key is turned into the bytes a terminal would send and queued for the task of the row `started_on`.
    ///
    /// Node writes to `stdinRegistry.get(outputTaskId)` of the frame that was drawn. One thing differs on purpose: Node's mode
    /// goes on when the panel comes to show *another* running task (with the status filter on `running`, a task that ends
    /// leaves the list and the same position holds the next one), and what is typed then, a password for instance, would go to a
    /// task the person never chose. Here the mode ends instead, and the key is dropped.
    fn press_interactive(&mut self, seen: &Seen, started_on: usize, key: &Key) {
        if key.name == Name::Escape {
            self.interactive = None;

            return;
        }

        if seen.output_row != Some(started_on) || !self.writable[started_on] {
            self.interactive = None;

            return;
        }

        if let Some(bytes) = forwarded(key) {
            self.effects.push(Effect::Write { row: started_on, bytes });
        }
    }

    /// The effect of `useEffect` that ends the input mode when the task shown is not running any more (and, here, when the
    /// panel shows a task other than the one the mode began on). Run before a frame is drawn.
    pub(super) fn sync_interactive(&mut self) {
        let Some(row) = self.interactive else { return };

        if self.rows[row].phase != Phase::Running || self.output_row() != Some(row) {
            self.interactive = None;
            self.app_render = true;
        }
    }

    /// What the keys of the last read asked for.
    pub(super) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// `requestRerun`: every row is pending again, nothing has been printed, the clock starts over and the view is the list. What
    /// stays is what the store does not reset: the selection, the pins, both filters, which panel has the focus, the follow switch
    /// and where the windows were saved.
    fn request_rerun(&mut self, now: Instant) {
        self.app_render = true;

        for row in &mut self.rows {
            *row = Row { persistent: row.persistent, hidden: row.hidden, ..Row::pending(&row.id) };
        }

        for ((text, version), block) in self.texts.iter_mut().zip(&mut self.versions).zip(&mut self.rendered) {
            text.clear();
            *block = None;
            *version += 1;
        }

        *self.wrapped.borrow_mut() = None;
        self.started = now;
        self.done = false;
        self.end_ms = 0;
        self.running_count = 0;
        self.quit = None;
        self.interactive = None;

        // The list view stays where it is; the other views are replaced by it, and the panels come back mounted anew with no
        // `scrollTo` of the app's after them.
        if self.view != View::List {
            self.view = View::List;
            self.unmount_pane();
            self.list = None;
            self.stacked = None;
        }

        self.restore = None;
        self.restore_list = None;
    }

    /// `requestRetry`: the row runs again (its time starts from 0 and the duration it had stays until the task ends, which is what
    /// the panel's title shows meanwhile), the run is not done, the mode is off and the output stays until the task prints.
    fn request_retry(&mut self, row: usize, now: Instant) {
        self.app_render = true;

        let task = &mut self.rows[row];

        task.phase = Phase::Running;
        task.started = Some(now);
        task.elapsed_ms = 0;
        self.shown_changed(row);
        // Node derives the block again when the task fails again (it reads the files then): the one it had is gone.
        self.rendered[row] = None;
        self.watching[row] = false;
        self.done = false;
        self.end_ms = 0;
        self.quit = None;
        self.interactive = None;
    }

    /// `endTasks` for the retried task: its result with no times (the row has no duration), and the selection goes to the first
    /// failed row when it failed again.
    pub(super) fn end_retry(&mut self, index: usize, phase: Phase) {
        self.app_render = true;
        self.running_count = self.running_count.saturating_sub(1);

        let row = &mut self.rows[index];

        row.phase = phase;
        row.duration_ms = None;
        row.started = None;
        self.shown_changed(index);

        if phase == Phase::Failure {
            self.note_failure(index);

            if let Some(first) = self.first_failed() {
                self.selected = first;
            }
        }
    }

    /// What the handlers of the next read will see.
    fn seen(&self) -> Seen {
        Seen {
            quit: self.quit,
            small: self.small,
            help: self.help.is_some(),
            filter_active: self.filter_active,
            filter_text: self.filter_text.clone(),
            status: self.status,
            visible: self.visible(),
            selected: self.selected,
            view: self.view,
            focus: self.focus,
            auto_scroll: self.auto_scroll,
            output_running: self.output_row().is_some_and(|row| self.rows[row].phase == Phase::Running),
            output_row: self.output_row(),
            interactive: self.interactive,
            done: self.done,
            selected_row: self.visible().get(self.selected).copied(),
        }
    }

    /// The key presses of one read, one after the other, each against the state the read started from.
    pub(super) fn press_all(&mut self, keys: &[Key], now: Instant) -> Flow {
        let seen = self.seen();

        // The app renders when a key changes its state. The help popup's scroll keys (and the keys it swallows) move the scroll view
        // through its ref and change nothing of the app's own, so the popup's items are not measured again by them.
        let quiet = |key: &Key| {
            seen.help
                && seen.interactive.is_none()
                && seen.quit.is_none()
                && !key.is_ctrl_c()
                && key.name != Name::Escape
                && key.input != "?"
                && key.input != "q"
        };

        if !keys.iter().all(quiet) {
            self.app_render = true;
        }

        for key in keys {
            if self.press(&seen, key, now) == Flow::Leave {
                return Flow::Leave;
            }
        }

        Flow::Stay
    }

    /// One key press.
    fn press(&mut self, seen: &Seen, key: &Key, now: Instant) -> Flow {
        // While the input mode is on the app's own handler is switched off and the one that forwards keys is the only one: even
        // `Ctrl-C` is the task's then (a byte for its terminal), and it works below the minimum size too.
        if let Some(row) = seen.interactive {
            self.press_interactive(seen, row, key);

            return Flow::Stay;
        }

        // Ctrl-C leaves at once, whatever is open.
        if key.is_ctrl_c() {
            self.interrupted = true;

            return Flow::Leave;
        }

        // The quit dialog takes every key while it is open, and the keys inside its first 200 ms are ignored. (Not mounted
        // below the minimum size: the app's handler returns for it and nothing else listens.)
        if let Some(opened) = seen.quit {
            if seen.small {
                return Flow::Stay;
            }

            if now.saturating_duration_since(opened) < DEBOUNCE {
                return Flow::Stay;
            }

            if key.input == "q" {
                return Flow::Leave;
            }

            self.quit = None;

            return Flow::Stay;
        }

        let input = key.input.as_str();
        let name = key.name;

        // The help popup scrolls, closes, or hands over to the quit dialog; the keys it does not know are swallowed.
        if seen.help {
            if name == Name::Escape || input == "?" {
                self.help = None;
            } else if input == "q" {
                self.help = None;
                self.quit = Some(now);
            } else if name == Name::Down || input == "j" {
                self.scroll_help(Scroll::By(1));
            } else if name == Name::Up || input == "k" {
                self.scroll_help(Scroll::By(-1));
            } else if name == Name::PageDown {
                self.scroll_help(Scroll::By(5));
            } else if name == Name::PageUp {
                self.scroll_help(Scroll::By(-5));
            } else if name == Name::Home {
                self.scroll_help(Scroll::Top);
            } else if name == Name::End {
                self.scroll_help(Scroll::Bottom);
            }

            return Flow::Stay;
        }

        if input == "?" {
            self.help = Some(Pane::default());

            return Flow::Stay;
        }

        if input == "q" {
            self.quit = Some(now);

            return Flow::Stay;
        }

        // `r` reruns every task and `R` retries the selected failed one, once the run is over: while it goes they are not
        // taken, and fall through (to the bar, which then types them).
        // The keys are taken for the state the read began with (`seen`), and acted on only while the run is over *now*: a second request
        // in the same read (`R`, an arrow, `r`) finds the run started again by the first and is dropped, where Node would do it after
        // the first ends. Two requests would run one task twice.
        if input == "r" && seen.done {
            if self.done {
                self.request_rerun(now);
                self.effects.push(Effect::Rerun);
            }

            return Flow::Stay;
        }

        if input == "R" && seen.done {
            if let Some(row) = seen.selected_row.filter(|&row| self.done && self.rows[row].phase == Phase::Failure) {
                self.request_retry(row, now);

                // A long-lived task is found in neither list Node's retry looks it up in: nothing starts, the row stays running with no
                // process behind it, and the run is marked done again at once (a retry that is over).
                if self.rows[row].persistent {
                    self.rows[row].ghost = true;
                    self.mark_done(now);
                } else {
                    // The retry starts the task, which the store counts.
                    self.running_count += 1;
                    self.effects.push(Effect::Retry { row });
                }
            }

            return Flow::Stay;
        }

        if input == "F" && !seen.filter_active {
            self.status = seen.status.next();
            self.selected = 0;

            return Flow::Stay;
        }

        if seen.filter_active {
            if name == Name::Escape || name == Name::Return {
                // Closing the bar drops its text.
                self.filter_active = false;
                self.filter_text.clear();
                self.selected = 0;
            } else if name == Name::Backspace {
                let mut text = seen.filter_text.clone();

                text.pop();
                self.filter_text = text;
                self.selected = 0;
            } else if !input.is_empty() && !key.ctrl && !key.meta {
                self.filter_text = format!("{}{input}", seen.filter_text);
                self.selected = 0;
            }

            return Flow::Stay;
        }

        // `i` starts the input mode while the task of an output view runs.
        let in_output = seen.view == View::Fullscreen || (seen.view == View::Split && seen.focus == Focus::Output);

        if input == "i" && seen.output_running && in_output {
            self.interactive = seen.output_row;

            return Flow::Stay;
        }

        if seen.view == View::Fullscreen {
            if name == Name::Escape {
                // Back to the split view: both panels are mounted anew, and the app puts the windows back where they were (the list's
                // at the selected row when it was not scrolled).
                self.view = View::Split;
                self.unmount_pane();
                self.list = None;
                self.restore = Some(self.saved_output);
                self.restore_list = Some(if self.saved_split_list > 0 {
                    self.saved_split_list
                } else {
                    self.selected.saturating_sub(2)
                });
            } else {
                self.scroll_keys(seen, key);
            }

            return Flow::Stay;
        }

        if seen.view == View::Split {
            if name == Name::Tab {
                self.focus = if seen.focus == Focus::Tasks { Focus::Output } else { Focus::Tasks };

                return Flow::Stay;
            }

            if seen.focus == Focus::Output {
                if name == Name::Escape {
                    self.focus = Focus::Tasks;
                } else if name == Name::Return {
                    self.saved_output = self.pane.as_ref().map_or(0, |pane| pane.offset);
                    self.saved_split_list = self.list.as_ref().map_or(0, |pane| pane.offset);
                    self.view = View::Fullscreen;
                    self.unmount_pane();
                    self.list = None;
                } else {
                    self.scroll_keys(seen, key);
                }

                return Flow::Stay;
            }

            if name == Name::Escape {
                self.view = View::List;
                self.unmount_pane();
                self.list = None;
                self.restore_list = Some(self.saved_list);

                return Flow::Stay;
            }

            if name == Name::Return {
                self.focus = Focus::Output;

                return Flow::Stay;
            }
        }

        // The list: in the list view, and in the split view while the list has the focus.
        let last = seen.visible.len().saturating_sub(1);

        if name == Name::Down || input == "j" {
            self.selected = (seen.selected + 1).min(last);
            self.scroll_to_selected();
        } else if name == Name::Up || input == "k" {
            self.selected = seen.selected.saturating_sub(1);
            self.scroll_to_selected();
        } else if name == Name::Return && seen.view == View::List {
            // The split view opens whatever the size: side by side from 100 columns, stacked below.
            self.auto_scroll = true;
            self.saved_list = self.list.as_ref().map_or(0, |pane| pane.offset);
            self.saved_split_list = 0;
            self.saved_output = 0;
            self.view = View::Split;
            self.focus = Focus::Output;
            self.unmount_pane();
            self.list = None;
            self.restore = Some(0);
            self.restore_list = Some(self.selected.saturating_sub(2));
        } else if input == "/" {
            if !self.filter_active {
                self.filter_active = true;
                self.selected = 0;
            }
        } else if input == "1" || input == "2" {
            if let Some(&row) = seen.visible.get(seen.selected) {
                self.pins[usize::from(input == "2")] = Some(row);
            }
        } else if input == "0" {
            self.pins = [None, None];
        }

        Flow::Stay
    }
}

/// The bytes the input mode writes for a key, as the handler of `vis-task-runner-app.tsx` chooses them, first match first:
/// `Enter` is a carriage return, an arrow is `ESC [` and its letter whatever modifier it has, `Backspace` (and `Ctrl-H`) is
/// `DEL`, `Delete`, `Tab` (and `Shift-Tab`), `Home`, `End` and the paging keys their sequences; `Ctrl` and a letter is the
/// control byte (and `Ctrl` with anything else is dropped); any other key that has text is that text as it stands (an `Alt`
/// key loses its `ESC`, a paste or a run of keys read together is one write). A key with no text and no byte (a function
/// key) is nothing.
fn forwarded(key: &Key) -> Option<Vec<u8>> {
    let sequence: Option<&str> = match key.name {
        Name::Return => Some("\r"),
        Name::Up => Some("\x1b[A"),
        Name::Down => Some("\x1b[B"),
        Name::Right => Some("\x1b[C"),
        Name::Left => Some("\x1b[D"),
        Name::Backspace => Some("\x7f"),
        Name::Delete => Some("\x1b[3~"),
        Name::Tab => Some("\t"),
        Name::Home => Some("\x1b[H"),
        Name::End => Some("\x1b[F"),
        Name::PageUp => Some("\x1b[5~"),
        Name::PageDown => Some("\x1b[6~"),
        _ => None,
    };

    if let Some(sequence) = sequence {
        return Some(sequence.as_bytes().to_vec());
    }

    if key.ctrl && !key.input.is_empty() {
        // `toUpperCase().codePointAt(0)` between `A` and `Z`.
        let letter = key.input.chars().next()?.to_ascii_uppercase();

        return letter.is_ascii_uppercase().then(|| vec![letter as u8 - b'A' + 1]);
    }

    (!key.input.is_empty()).then(|| key.input.as_bytes().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> State {
        let task = |id: &str| (id.to_owned(), 5);

        State::hits(
            "target build for 4 projects".to_owned(),
            &[task("app:build"), task("core:build"), task("docs:build"), task("utils:build")],
            5,
            Instant::now(),
        )
    }

    fn text(input: &str) -> Key {
        Key::text(input)
    }

    /// One key in a read of its own.
    fn press(state: &mut State, key: &Key) -> Flow {
        state.press_all(std::slice::from_ref(key), Instant::now())
    }

    /// How far the help popup is scrolled (`None` when it is closed).
    fn help_offset(state: &State) -> Option<usize> {
        state.help.as_ref().map(|pane| pane.offset)
    }

    /// The popup as the scroll view has measured it: a window of six rows over eleven, which scrolls five.
    fn measure_help(state: &mut State) {
        let pane = state.help.as_mut().expect("the help is open");

        pane.content = 11;
        pane.viewport = 6;
    }

    fn type_text(state: &mut State, text: &str) {
        for character in text.chars() {
            press(state, &Key::text(&character.to_string()));
        }
    }

    #[test]
    fn the_selection_moves_with_j_k_and_the_arrows_and_stops_at_both_ends() {
        let mut state = fresh();

        press(&mut state, &text("j"));
        press(&mut state, &Key::named(Name::Down));
        assert_eq!(state.selected, 2);
        press(&mut state, &text("k"));
        press(&mut state, &Key::named(Name::Up));
        assert_eq!(state.selected, 0);

        for _ in 0..9 {
            press(&mut state, &text("j"));
        }

        assert_eq!(state.selected, 3);

        for _ in 0..9 {
            press(&mut state, &Key::named(Name::Up));
        }

        assert_eq!(state.selected, 0);
    }

    #[test]
    fn the_list_ignores_the_paging_keys_and_the_keys_it_does_not_know() {
        let mut state = fresh();

        press(&mut state, &text("j"));

        for name in [Name::PageDown, Name::PageUp, Name::Home, Name::End, Name::Left, Name::Right, Name::Delete] {
            press(&mut state, &Key::named(name));
        }

        press(&mut state, &text("x"));
        press(&mut state, &text("xyz"));
        press(&mut state, &Key::ctrl('d'));
        assert_eq!(state.selected, 1);
        assert!(!state.filter_active && state.help.is_none() && state.quit.is_none());
    }

    #[test]
    fn two_keys_of_one_read_are_one_input_that_nothing_acts_on() {
        let mut state = fresh();

        press(&mut state, &text("jj"));
        press(&mut state, &text("qq"));
        assert_eq!((state.selected, state.quit), (0, None));
    }

    #[test]
    fn pins_hold_a_row_per_slot_and_zero_clears_them() {
        let mut state = fresh();

        press(&mut state, &text("1"));
        press(&mut state, &text("j"));
        press(&mut state, &text("2"));
        assert_eq!(state.pins, [Some(0), Some(1)]);
        press(&mut state, &text("2"));
        press(&mut state, &text("0"));
        assert_eq!(state.pins, [None, None]);
    }

    #[test]
    fn the_status_filter_cycles_and_resets_the_selection() {
        let mut state = fresh();

        press(&mut state, &text("j"));
        press(&mut state, &text("F"));
        assert_eq!((state.status, state.selected, state.visible().len()), (Status::Failed, 0, 0));
        press(&mut state, &text("F"));
        assert_eq!((state.status, state.visible().len()), (Status::Running, 0));
        press(&mut state, &text("F"));
        assert_eq!((state.status, state.visible().len()), (Status::Passed, 4));
        press(&mut state, &text("F"));
        assert_eq!(state.status, Status::All);
        press(&mut state, &text("f"));
        assert_eq!(state.status, Status::All, "lower case f is not the filter");
    }

    #[test]
    fn the_text_filter_narrows_the_list_and_closing_the_bar_drops_the_text() {
        let mut state = fresh();

        press(&mut state, &text("/"));
        type_text(&mut state, "CO");
        assert_eq!(state.visible(), [1], "case does not matter");
        press(&mut state, &Key::named(Name::Backspace));
        press(&mut state, &Key::named(Name::Backspace));
        assert_eq!(state.visible().len(), 4);
        type_text(&mut state, "ut");
        assert_eq!(state.visible(), [3]);
        press(&mut state, &Key::named(Name::Return));
        assert!(!state.filter_active);
        assert_eq!((state.filter_text.as_str(), state.visible().len()), ("", 4));

        press(&mut state, &text("/"));
        type_text(&mut state, "ut");
        press(&mut state, &Key::named(Name::Escape));
        assert_eq!(state.filter_text, "");
    }

    #[test]
    fn the_filter_bar_cannot_take_q_question_mark_r_and_capital_r_but_takes_the_other_keys_as_text() {
        let mut state = fresh();

        press(&mut state, &text("/"));
        type_text(&mut state, "jk12F0 ");
        assert_eq!(state.filter_text, "jk12F0 ", "navigation keys, digits, F and space are text in the bar");
        assert_eq!(state.status, Status::All);
        assert_eq!(state.pins, [None, None]);

        // Once the run is over `r` and `R` are the keys that act on it (`r` reruns, `R` has no failed row selected here): the bar
        // does not take them. While the run goes they fall through and the bar types them.
        press(&mut state, &text("R"));
        assert_eq!(state.take_effects(), Vec::new());
        assert_eq!(state.filter_text, "jk12F0 ");
        press(&mut state, &text("r"));
        assert_eq!(state.take_effects(), vec![Effect::Rerun]);
        assert_eq!(state.filter_text, "jk12F0 ");
        assert!(!state.done, "the rerun started");
        press(&mut state, &text("r"));
        press(&mut state, &text("R"));
        assert_eq!(state.filter_text, "jk12F0 rR", "while the run goes the bar takes them");
        assert_eq!(state.take_effects(), Vec::new());
        press(&mut state, &text("?"));
        assert_eq!(help_offset(&state), Some(0), "? opens the help from the bar");
        press(&mut state, &Key::named(Name::Escape));
        assert!(state.filter_active, "the bar stays while the help closes");
        press(&mut state, &text("q"));
        assert!(state.quit.is_some());

        // Not text: the arrows, tab, paging, control and alt keys.
        let mut state = State::hits(String::new(), &[("a".to_owned(), 0)], 0, Instant::now());

        press(&mut state, &text("/"));

        for key in [
            Key::named(Name::Down),
            Key::named(Name::Tab),
            Key::named(Name::PageDown),
            Key::named(Name::Left),
            Key::ctrl('d'),
            Key { input: "x".into(), meta: true, ..Key::default() },
        ] {
            press(&mut state, &key);
        }

        assert_eq!(state.filter_text, "");
        press(&mut state, &text("ab"));
        assert_eq!(state.filter_text, "ab", "two keys of one read are typed as a whole");
    }

    #[test]
    fn the_status_filter_cannot_be_cycled_from_the_bar() {
        let mut state = fresh();

        press(&mut state, &text("/"));
        press(&mut state, &text("F"));
        assert_eq!((state.status, state.filter_text.as_str()), (Status::All, "F"));
    }

    #[test]
    fn the_help_popup_scrolls_closes_and_hands_q_to_the_quit_dialog() {
        let mut state = fresh();

        press(&mut state, &text("?"));
        measure_help(&mut state);
        assert_eq!(help_offset(&state), Some(0));

        press(&mut state, &text("j"));
        press(&mut state, &Key::named(Name::Down));
        assert_eq!(help_offset(&state), Some(2));
        press(&mut state, &Key::named(Name::PageDown));
        assert_eq!(help_offset(&state), Some(5), "the popup stops at its end (5 here)");
        press(&mut state, &Key::named(Name::PageUp));
        assert_eq!(help_offset(&state), Some(0));
        press(&mut state, &Key::named(Name::End));
        assert_eq!(help_offset(&state), Some(5));
        press(&mut state, &text("k"));
        assert_eq!(help_offset(&state), Some(4));
        press(&mut state, &Key::named(Name::Home));
        assert_eq!(help_offset(&state), Some(0));

        // What the popup swallows does not reach the list.
        for key in ["F", "/", "1", "x", "r"] {
            press(&mut state, &text(key));
        }

        press(&mut state, &Key::named(Name::Tab));
        press(&mut state, &Key::named(Name::Return));
        assert_eq!(
            (state.status, state.filter_active, state.pins, state.selected),
            (Status::All, false, [None, None], 0)
        );

        press(&mut state, &text("?"));
        assert_eq!(help_offset(&state), None);
        press(&mut state, &text("?"));
        press(&mut state, &Key::named(Name::Escape));
        assert_eq!(help_offset(&state), None);
        press(&mut state, &text("?"));
        press(&mut state, &Key::named(Name::Down));
        press(&mut state, &text("?"));
        press(&mut state, &text("?"));
        assert_eq!(help_offset(&state), Some(0), "it opens at the top again");

        press(&mut state, &text("q"));
        assert_eq!((state.help.is_some(), state.quit.is_some()), (false, true));
    }

    #[test]
    fn the_help_popups_scroll_keys_do_not_render_the_app_but_the_keys_that_close_it_do() {
        let mut state = fresh();

        press(&mut state, &text("?"));
        state.app_render = false;

        for key in [text("j"), Key::named(Name::End), Key::named(Name::Home), text("x"), Key::named(Name::PageDown)] {
            press(&mut state, &key);
            assert!(
                !state.app_render,
                "{key:?} moves the scroll view through its ref and changes nothing of the app's"
            );
        }

        for key in [Key::named(Name::Escape), text("?"), text("q")] {
            state.help = Some(Pane::default());
            state.app_render = false;
            press(&mut state, &key);
            assert!(state.app_render, "{key:?} changes the app's state");
        }
    }

    #[test]
    fn the_quit_dialog_ignores_keys_for_200_ms_and_then_q_leaves_and_anything_else_stays() {
        let mut state = fresh();
        let opened = Instant::now();

        assert_eq!(state.press_all(&[text("q")], opened), Flow::Stay);
        assert_eq!(state.seconds_left(opened), Some(3));
        assert_eq!(
            state.press_all(&[text("q")], opened + Duration::from_millis(199)),
            Flow::Stay,
            "inside the debounce"
        );
        assert!(state.quit.is_some());
        assert_eq!(state.press_all(&[text("x")], opened + Duration::from_millis(199)), Flow::Stay);
        assert!(state.quit.is_some(), "a key inside the debounce does not close the dialog either");
        assert_eq!(state.press_all(&[Key::named(Name::Left)], opened + Duration::from_millis(201)), Flow::Stay);
        assert!(state.quit.is_none(), "any key, named or not, cancels");

        state.press_all(&[text("q")], opened);
        assert_eq!(state.press_all(&[Key::ctrl('q')], opened + Duration::from_millis(250)), Flow::Leave, "Ctrl-Q is q");
        state.quit = Some(opened);
        assert_eq!(state.press_all(&[text("q")], opened + Duration::from_millis(250)), Flow::Leave);
        assert_eq!(state.seconds_left(opened + Duration::from_millis(2999)), Some(1));
        assert_eq!(state.seconds_left(opened + Duration::from_secs(3)), Some(0));
    }

    #[test]
    fn the_keys_of_one_read_all_see_the_state_the_read_started_from() {
        // `j` then Down in one write: both are "the row after the first".
        let mut state = fresh();

        state.press_all(&[text("j"), Key::named(Name::Down)], Instant::now());
        assert_eq!(state.selected, 1);

        // Text typed into the bar before an arrow and after it: the last write wins and starts from the first text.
        press(&mut state, &text("/"));
        type_text(&mut state, "ab");
        state.press_all(&[text("c"), Key::named(Name::Left), text("d")], Instant::now());
        assert_eq!(state.filter_text, "abd");

        // A `/` seen with the bar closed still finds it open, and does not reset what the first one did.
        let mut state = fresh();

        state.press_all(&[text("/"), Key::named(Name::Down), text("/")], Instant::now());
        assert!(state.filter_active);

        // The popup was closed when the read began: `?` opens it and `q`, which still sees no popup, opens the dialog as well.
        let mut state = fresh();

        state.press_all(&[text("?"), Key::named(Name::Left), text("q")], Instant::now());
        assert_eq!(
            (state.help.is_some(), state.quit.is_some()),
            (true, true),
            "both are open (the popup is painted over the dialog)"
        );

        // The dialog was open when the read began: its first key cancels it and the next, still seeing it open, is q.
        let mut state = fresh();
        let opened = Instant::now();

        state.quit = Some(opened);
        assert_eq!(
            state.press_all(&[Key::named(Name::Left), text("q")], opened + Duration::from_millis(300)),
            Flow::Leave
        );
    }

    #[test]
    fn below_the_minimum_size_the_dialogs_are_not_mounted_and_come_back_anew() {
        let start = Instant::now();
        let mut state = fresh();

        // An open popup, scrolled, goes when the notice comes and returns at the top.
        press(&mut state, &text("?"));
        measure_help(&mut state);
        press(&mut state, &text("j"));
        assert_eq!(help_offset(&state), Some(1));
        state.set_small(true, start);
        assert_eq!(help_offset(&state), Some(0));
        press(&mut state, &text("j"));
        assert_eq!(help_offset(&state), Some(0), "there is no scroll view to move");
        press(&mut state, &Key::named(Name::Escape));
        assert_eq!(help_offset(&state), None, "the app's own handler still closes it");
        press(&mut state, &text("?"));
        state.set_small(false, start);
        measure_help(&mut state);
        press(&mut state, &text("j"));
        assert_eq!(help_offset(&state), Some(1));
        press(&mut state, &text("?"));

        // A dialog opened by `q` below the minimum has no countdown and no handler, and ignores every key but Ctrl-C.
        state.set_small(true, start);
        state.press_all(&[text("q")], start);
        assert!(state.quit.is_some());
        assert_eq!(state.seconds_left(start + Duration::from_secs(10)), None, "not counting");
        assert_eq!(
            state.press_all(&[text("q")], start + Duration::from_secs(10)),
            Flow::Stay,
            "the app's handler returns for it"
        );
        assert_eq!(state.press_all(&[text("x")], start + Duration::from_secs(10)), Flow::Stay);
        assert!(state.quit.is_some(), "no key cancels it");
        assert_eq!(state.press_all(&[Key::ctrl('c')], start), Flow::Leave);

        // Grown again, it is mounted at that moment: three seconds from then, and keys inside 200 ms ignored.
        let grown = start + Duration::from_secs(12);

        state.set_small(false, grown);
        assert_eq!(state.seconds_left(grown), Some(3));
        assert_eq!(state.press_all(&[text("q")], grown + Duration::from_millis(100)), Flow::Stay);
        assert_eq!(state.press_all(&[text("q")], grown + Duration::from_millis(300)), Flow::Leave);
    }

    #[test]
    fn ctrl_c_leaves_from_everywhere_and_the_keys_that_find_nothing_to_act_on_do_nothing() {
        for setup in [0, 1, 2, 3] {
            let mut state = fresh();

            match setup {
                1 => state.help = Some(Pane::default()),
                2 => state.quit = Some(Instant::now()),
                3 => state.filter_active = true,
                _ => {}
            }

            assert_eq!(state.press_all(&[Key::ctrl('c')], Instant::now()), Flow::Leave, "{setup}");
        }

        let mut state = fresh();

        // `R` with no failed row selected, `i` outside an output view, Enter and Tab on a list: nothing happens, nothing is asked.
        for key in [Key::text("R"), Key::text("i"), Key::named(Name::Return), Key::named(Name::Tab)] {
            assert_eq!(press(&mut state, &key), Flow::Stay);
        }

        assert_eq!((state.selected, state.status, state.help.is_some(), state.quit), (0, Status::All, false, None));
        assert_eq!((state.take_effects(), state.interactive), (Vec::new(), None));
    }

    #[test]
    fn the_retry_of_a_long_lived_task_starts_nothing_and_leaves_a_running_row_with_no_process_behind_it() {
        let mut state = running(&["a:dev", "b:dev"], THREE_SLOTS);
        let begun = Instant::now();

        for row in &mut state.rows {
            row.persistent = true;
        }

        state.start_tasks(&[0, 1], begun);
        state.end_task(0, Phase::Success, 5);
        state.end_task(1, Phase::Failure, 5);
        state.mark_done(begun);
        state.selected = 1;

        assert_eq!(state.press_all(&[Key::text("R")], begun), Flow::Stay);

        // Node's retry finds the task in neither list it looks in: no effect for the scheduler, the row says running, and the run is
        // done again at once, with nothing counted as running or failed.
        assert_eq!(state.take_effects(), Vec::new());
        assert!(state.done && state.rows[1].phase == Phase::Running && state.rows[1].ghost);
        assert_eq!((state.running(), state.failed(), state.succeeded()), (0, 0, 1));
        assert_eq!(state.exit_code(), 0);

        // `r` starts everything again, ghost included; a regular task's retry is untouched.
        assert_eq!(state.press_all(&[Key::text("r")], begun), Flow::Stay);
        assert_eq!(state.take_effects(), [Effect::Rerun]);
        assert!(state.rows.iter().all(|row| row.persistent && !row.ghost && row.phase == Phase::Pending));
    }

    fn running(ids: &[&str], settings: Settings) -> State {
        State::new("target build".to_owned(), ids.iter().map(|id| Row::pending(id)).collect(), settings, Instant::now())
    }

    #[test]
    fn a_skipped_task_is_counted_by_nobody_and_takes_one_from_the_running_count_as_any_result_does() {
        let mut state = running(&["app:b", "core:b", "docs:b", "utils:b"], THREE_SLOTS);
        let begun = Instant::now();

        // `core` and `utils` run; `core` fails, and what waits for it (`app`) is skipped while `utils` still runs.
        state.start_tasks(&[1, 3], begun);
        assert_eq!(state.running(), 2);

        state.skip_task(0);
        state.end_task(1, Phase::Failure, 5);

        // The store counts what it started minus the results it got, and a skipped task's result is one of them: the count says
        // nothing is running while `utils` is.
        assert_eq!((state.running(), state.rows[3].phase), (0, Phase::Running));
        assert_eq!((state.failed(), state.succeeded(), state.cached(), state.total()), (1, 0, 0, 4));
        assert_eq!((state.rows[0].phase, state.rows[0].duration_ms), (Phase::Skipped, Some(0)));
        assert!(state.rows[0].phase.is_finished());

        // A status filter shows a skipped row only when it shows them all.
        assert_eq!(state.visible(), [0, 1, 2, 3]);
        state.status = Status::Failed;
        assert_eq!(state.visible(), [1]);
        state.status = Status::Running;
        assert_eq!(state.visible(), [2, 3]);
        state.status = Status::Passed;
        assert!(state.visible().is_empty());
    }

    #[test]
    fn a_task_the_table_does_not_list_is_counted_and_never_shown_or_selected() {
        let mut state = State::new(
            "target test".to_owned(),
            vec![Row::pending("a:test"), Row::pending("b:test"), Row::hidden("a:build"), Row::hidden("b:build")],
            THREE_SLOTS,
            Instant::now(),
        );
        let begun = Instant::now();

        state.start_tasks(&[2, 3], begun);
        state.end_task(2, Phase::Success, 5);
        state.end_task(3, Phase::Failure, 5);

        // Two listed rows, four tasks in the count, and a failure that is in the count and not in the table.
        assert_eq!(state.visible(), [0, 1]);
        assert_eq!((state.total(), state.succeeded(), state.failed(), state.exit_code()), (4, 1, 1, 1));
        assert_eq!(state.selected, 0, "the selection goes to a failed row of the table, and there is none");

        // A failed row of the table takes it; a later failure that is not listed takes it back to that row.
        state.start_tasks(&[1], begun);
        state.end_task(1, Phase::Failure, 5);
        assert_eq!(state.selected, 1);
        state.selected = 0;
        state.start_tasks(&[2], begun);
        state.end_task(2, Phase::Failure, 5);
        assert_eq!(state.selected, 1);

        // `r` makes every task pending again, the unlisted ones included, and keeps them unlisted.
        state.mark_done(begun);
        state.request_rerun(begun);
        assert!(state.rows.iter().all(|row| row.phase == Phase::Pending));
        assert_eq!((state.visible(), state.running(), state.failed()), (vec![0, 1], 0, 0));
    }

    #[test]
    fn the_exit_status_is_1_while_a_task_is_failed_and_0_after_an_interrupt() {
        let mut state = running(&["a:b", "c:d"], THREE_SLOTS);

        assert_eq!(state.exit_code(), 0);

        state.end_task(0, Phase::Success, 5);
        state.end_task(1, Phase::Failure, 5);
        assert_eq!(state.exit_code(), 1);

        // A retry that passes leaves nothing failed.
        state.end_retry(1, Phase::Success);
        assert_eq!(state.exit_code(), 0);

        state.end_retry(1, Phase::Failure);
        assert_eq!(state.exit_code(), 1);

        // Ctrl-C typed as a key keeps the status of an interrupt, even from the quit dialog.
        state.quit = Some(Instant::now());
        assert_eq!(state.press_all(&[Key::ctrl('c')], Instant::now()), Flow::Leave);
        assert_eq!(state.exit_code(), 0);
    }

    const THREE_SLOTS: Settings = Settings { slots: 3, auto_exit_seconds: 0 };

    #[test]
    fn a_task_starts_with_no_time_and_a_tick_gives_every_running_row_the_time_since_it_started() {
        let begun = Instant::now();
        let mut state = running(&["a", "b", "c"], THREE_SLOTS);

        state.start_tasks(&[0, 1], begun);
        assert_eq!((state.rows[0].phase, state.rows[0].elapsed_ms), (Phase::Running, 0));
        assert_eq!(state.rows[2].phase, Phase::Pending);
        assert_eq!((state.running(), state.total()), (2, 3));

        assert!(state.tick(begun + Duration::from_millis(250)));
        assert_eq!((state.rows[0].elapsed_ms, state.rows[1].elapsed_ms, state.rows[2].elapsed_ms), (250, 250, 0));

        state.end_task(0, Phase::Success, 260);
        assert!(state.tick(begun + Duration::from_millis(400)));
        assert_eq!((state.rows[0].elapsed_ms, state.rows[1].elapsed_ms), (250, 400), "a finished row keeps its time");
        assert_eq!((state.succeeded(), state.running()), (1, 1));

        state.end_task(1, Phase::Success, 410);
        assert!(!state.tick(begun + Duration::from_millis(500)), "nothing runs: nothing changes");
    }

    #[test]
    fn a_failure_puts_the_selection_on_the_first_failed_row_of_all_the_rows_filters_or_not() {
        let mut state = running(&["a", "b", "c", "d"], THREE_SLOTS);

        state.start_tasks(&[0, 1, 2], Instant::now());
        state.selected = 2;
        state.end_task(2, Phase::Failure, 5);
        assert_eq!(state.selected, 2);
        state.end_task(0, Phase::Success, 5);
        assert_eq!(state.selected, 2, "a success moves nothing");
        state.end_task(1, Phase::Failure, 5);
        assert_eq!(state.selected, 1, "the first failure of the list, as `findIndex` finds it");

        // The index is one of the full list: with the filter on the position it names is another row (Node's quirk).
        state.status = Status::Failed;
        state.start_tasks(&[3], Instant::now());
        state.end_task(3, Phase::Failure, 5);
        assert_eq!((state.selected, state.visible()), (1, vec![1, 2, 3]));
    }

    #[test]
    fn the_status_filters_take_the_rows_node_takes() {
        let mut state = running(&["pending", "running", "success", "failure", "hit"], THREE_SLOTS);

        state.start_tasks(&[1, 2, 3, 4], Instant::now());
        state.end_task(2, Phase::Success, 1);
        state.end_task(3, Phase::Failure, 1);
        state.end_task(4, Phase::Hit, 1);

        for (status, expected) in [
            (Status::All, vec![0, 1, 2, 3, 4]),
            (Status::Failed, vec![3]),
            (Status::Running, vec![0, 1]),
            (Status::Passed, vec![2, 4]),
        ] {
            state.status = status;
            assert_eq!(state.visible(), expected, "{status:?}");
        }
    }

    #[test]
    fn the_title_says_running_until_every_task_is_over_and_then_how_long_it_took() {
        let mut state = running(&["a"], THREE_SLOTS);
        let begun = state.started;

        assert_eq!(state.title(), "Running target build...");

        state.mark_done(begun + Duration::from_millis(1234));
        assert!(state.done);
        assert_eq!(state.title(), "Completed target build (1 s 234 ms)");
    }

    #[test]
    fn a_clean_run_with_auto_exit_opens_the_dialog_by_itself_and_counts_down_from_the_setting() {
        let begun = Instant::now();
        let mut state = running(&["a", "b"], Settings { slots: 3, auto_exit_seconds: 5 });

        state.start_tasks(&[0, 1], begun);
        state.end_task(0, Phase::Success, 1);
        state.end_task(1, Phase::Success, 1);
        state.mark_done(begun + Duration::from_millis(100));

        let opened = begun + Duration::from_millis(100);

        assert_eq!(state.quit, Some(opened));
        assert_eq!(state.seconds_left(opened), Some(5));
        assert_eq!(state.seconds_left(opened + Duration::from_millis(4999)), Some(1));
        assert_eq!(state.seconds_left(opened + Duration::from_secs(5)), Some(0));

        // A failure keeps the view open; the dialog a person opens counts from the same setting.
        let mut failed = running(&["a"], Settings { slots: 3, auto_exit_seconds: 5 });

        failed.start_tasks(&[0], begun);
        failed.end_task(0, Phase::Failure, 1);
        failed.mark_done(begun);
        assert_eq!(failed.quit, None);
        failed.press_all(&[Key::text("q")], begun);
        assert_eq!(failed.seconds_left(begun), Some(5));

        // No setting: nothing opens by itself, and the countdown is three seconds.
        let mut plain = running(&["a"], THREE_SLOTS);

        plain.start_tasks(&[0], begun);
        plain.end_task(0, Phase::Success, 1);
        plain.mark_done(begun);
        assert_eq!(plain.quit, None);
        plain.press_all(&[Key::text("q")], begun);
        assert_eq!(plain.seconds_left(begun), Some(3));
    }

    /// A finished run of four tasks on a wide terminal, `core` with eighty lines of output and the others with one.
    fn with_output() -> State {
        let mut state = fresh();
        let long: String = (1..=80).map(|n| format!("core: line {n:03}\n")).collect();

        state.set_output(0, "app: done\n".to_owned());
        state.set_output(1, long);
        state.set_output(2, "docs: done\n".to_owned());
        state.set_output(3, "utils: done\n".to_owned());

        state
    }

    /// What a frame does before it is drawn, for a panel 86 wide and 38 tall (a 120x40 terminal).
    fn frame(state: &mut State) {
        crate::run::live::scene::settle(state, 120, 40);
    }

    fn open(state: &mut State) {
        press(state, &text("j"));
        press(state, &Key::named(Name::Return));
        frame(state);
    }

    fn offset(state: &State) -> Option<usize> {
        state.pane.as_ref().map(|pane| pane.offset)
    }

    #[test]
    fn enter_opens_the_split_view_with_the_output_focused_at_any_width() {
        let mut state = with_output();

        press(&mut state, &Key::named(Name::Return));
        assert_eq!((state.view, state.focus), (View::Split, Focus::Output));

        // Below 100 columns the panels are stacked; the keys are the same.
        let mut narrow = fresh();

        press(&mut narrow, &Key::named(Name::Return));
        assert_eq!((narrow.view, narrow.focus), (View::Split, Focus::Output));
    }

    #[test]
    fn tab_moves_the_keys_between_the_panels_and_escape_walks_back_one_level_at_a_time() {
        let mut state = with_output();

        open(&mut state);
        press(&mut state, &Key::named(Name::Tab));
        assert_eq!((state.view, state.focus), (View::Split, Focus::Tasks));
        press(&mut state, &Key::named(Name::Tab));
        assert_eq!(state.focus, Focus::Output);
        press(&mut state, &Key::named(Name::Return));
        assert_eq!(state.view, View::Fullscreen);
        press(&mut state, &Key::named(Name::Escape));
        assert_eq!((state.view, state.focus), (View::Split, Focus::Output));
        press(&mut state, &Key::named(Name::Escape));
        assert_eq!((state.view, state.focus), (View::Split, Focus::Tasks));
        press(&mut state, &Key::named(Name::Escape));
        assert_eq!(state.view, View::List);
    }

    #[test]
    fn the_list_keys_work_while_the_list_of_the_split_view_has_the_focus_and_do_nothing_in_the_panel() {
        let mut state = with_output();

        open(&mut state);
        press(&mut state, &text("k"));
        assert_eq!(state.selected, 1, "k scrolls the panel, it does not move the selection");
        press(&mut state, &Key::named(Name::Tab));
        press(&mut state, &text("j"));
        assert_eq!(state.selected, 2);
        press(&mut state, &text("1"));
        assert_eq!(state.pins[0], Some(2));
        press(&mut state, &Key::named(Name::Tab));
        press(&mut state, &text("0"));
        assert_eq!(state.pins[0], Some(2), "0 is the list's key");
    }

    #[test]
    fn a_panel_opened_on_output_that_overflows_shows_its_top_and_later_output_does_not_move_it() {
        let mut state = with_output();

        open(&mut state);
        assert_eq!(offset(&state), Some(0), "the app puts the window back at the top right after it mounted the panel");
        assert!(state.auto_scroll);

        let more: String = (1..=120).map(|n| format!("core: line {n:03}\n")).collect();

        state.set_output(1, more);
        frame(&mut state);
        assert_eq!(offset(&state), Some(0));

        // Pressing `f` twice, or `End`, jumps to the bottom.
        press(&mut state, &text("f"));
        assert!(!state.auto_scroll);
        press(&mut state, &text("f"));
        assert!(state.auto_scroll);

        let pane = state.pane.as_ref().expect("mounted");

        assert_eq!(pane.offset, pane.bottom());
        assert_eq!(pane.content, 121);
    }

    #[test]
    fn output_that_does_not_overflow_yet_is_followed_when_it_does() {
        let mut state = with_output();

        state.set_output(1, "core: one\n".to_owned());
        open(&mut state);
        assert_eq!(offset(&state), Some(0));

        let grown: String = (1..=60).map(|n| format!("core: line {n:03}\n")).collect();

        state.set_output(1, grown);
        frame(&mut state);

        let pane = state.pane.as_ref().expect("mounted");

        assert_eq!((pane.offset, pane.content), (pane.bottom(), 61));
        assert!(pane.offset > 0);
    }

    #[test]
    fn scrolling_keys_move_by_one_and_by_twelve_and_turn_follow_off() {
        let mut state = with_output();

        open(&mut state);
        press(&mut state, &text("j"));
        assert_eq!((offset(&state), state.auto_scroll), (Some(1), false));
        press(&mut state, &Key::named(Name::PageDown));
        press(&mut state, &Key::ctrl('d'));
        assert_eq!(offset(&state), Some(25));
        press(&mut state, &Key::ctrl('u'));
        press(&mut state, &Key::named(Name::PageUp));
        press(&mut state, &Key::named(Name::Up));
        press(&mut state, &Key::named(Name::Up));
        assert_eq!(offset(&state), Some(0));
        press(&mut state, &Key::named(Name::End));
        assert!(state.auto_scroll);
        assert_eq!(offset(&state), state.pane.as_ref().map(Pane::bottom));
        press(&mut state, &Key::named(Name::Home));
        assert_eq!((offset(&state), state.auto_scroll), (Some(0), false));
        press(&mut state, &text("d"));
        press(&mut state, &text("u"));
        assert_eq!(offset(&state), Some(0), "without Ctrl they do nothing");
    }

    #[test]
    fn ctrl_and_alt_letters_scroll_as_the_letters_do_and_two_keys_of_one_read_scroll_twice() {
        let mut state = with_output();

        open(&mut state);
        press(&mut state, &Key::ctrl('j'));
        press(&mut state, &Key { input: "j".into(), meta: true, ..Key::default() });
        assert_eq!(offset(&state), Some(2));
        press(&mut state, &text("jj"));
        assert_eq!(offset(&state), Some(2), "`jj` in one read is one input");
        state.press_all(&[text("j"), Key::named(Name::Down)], Instant::now());
        assert_eq!(offset(&state), Some(4), "a window moves live: both keys of the read scroll");
    }

    #[test]
    fn fullscreen_remounts_the_panel_at_the_bottom_and_back_in_the_split_view_it_returns_to_where_it_was() {
        let mut state = with_output();

        open(&mut state);
        press(&mut state, &Key::named(Name::PageDown));
        assert_eq!(offset(&state), Some(12));
        press(&mut state, &Key::named(Name::Return));
        frame(&mut state);

        let pane = state.pane.as_ref().expect("mounted");

        assert!(!state.auto_scroll, "scrolling turned the follow off, and fullscreen keeps that");
        assert_eq!(pane.offset, 0, "a panel that does not follow starts at its top");

        press(&mut state, &text("f"));
        assert_eq!(offset(&state), state.pane.as_ref().map(Pane::bottom));
        press(&mut state, &Key::named(Name::Escape));
        frame(&mut state);
        assert_eq!((state.view, offset(&state)), (View::Split, Some(12)));
    }

    #[test]
    fn a_running_task_with_no_output_shows_a_waiting_message_and_no_scroll_view() {
        let mut state = running(&["a:b", "c:d"], Settings { slots: 2, auto_exit_seconds: 0 });

        state.start_tasks(&[0], Instant::now());
        press(&mut state, &Key::named(Name::Return));
        frame(&mut state);
        assert!(state.pane.is_none());
        state.set_output(0, "hello\n".to_owned());
        frame(&mut state);
        assert_eq!(offset(&state), Some(0), "mounted when the first output comes");
    }

    #[test]
    fn i_is_taken_in_an_output_view_while_the_task_runs() {
        let mut state = running(&["a:b"], Settings { slots: 1, auto_exit_seconds: 0 });

        state.start_tasks(&[0], Instant::now());
        press(&mut state, &Key::named(Name::Return));
        press(&mut state, &text("i"));
        assert_eq!((state.view, state.focus), (View::Split, Focus::Output));
        assert_eq!(state.interactive, Some(0));
    }

    #[test]
    fn output_that_ends_in_a_line_break_shows_its_blank_row_unless_it_wraps() {
        let mut state = with_output();

        state.set_output(1, "short\n".to_owned());
        open(&mut state);
        assert_eq!(state.pane.as_ref().map(|pane| pane.content), Some(2));

        state.set_output(1, format!("{}\n", "x".repeat(200)));
        frame(&mut state);
        assert_eq!(
            state.pane.as_ref().map(|pane| pane.content),
            Some(3),
            "the 200 columns wrap into three rows, with no blank one"
        );
    }

    // ------------------------------------------------------------------------------------------------ slice 6

    /// Four tasks of which `core:build` and `utils:build` run, the panel of `core:build` is open and focused.
    fn running_in_the_panel() -> State {
        let begun = Instant::now();
        let mut state = State::new(
            "target build for 4 projects".to_owned(),
            ["app:build", "core:build", "docs:build", "utils:build"].iter().map(|id| Row::pending(id)).collect(),
            Settings { slots: 3, auto_exit_seconds: 0 },
            begun,
        );

        state.start_tasks(&[0, 1, 2], begun);
        state.end_task(0, Phase::Success, 5);
        state.end_task(2, Phase::Failure, 7);
        state.selected = 1;
        state.view = View::Split;
        state.focus = Focus::Output;
        state.writable[1] = true;
        state.set_output(1, "core: your name? ".to_owned());

        state
    }

    fn written(state: &mut State) -> Vec<Vec<u8>> {
        state
            .take_effects()
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::Write { row: 1, bytes } => Some(bytes),
                Effect::Write { row, .. } => panic!("a write for row {row}"),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_bytes_each_key_is_forwarded_as() {
        let named = |name| forwarded(&Key::named(name));
        let bytes = |text: &str| Some(text.as_bytes().to_vec());

        assert_eq!(forwarded(&Key { input: "\r".into(), name: Name::Return, ..Key::default() }), bytes("\r"));
        assert_eq!(named(Name::Up), bytes("\x1b[A"));
        assert_eq!(named(Name::Down), bytes("\x1b[B"));
        assert_eq!(named(Name::Right), bytes("\x1b[C"));
        assert_eq!(named(Name::Left), bytes("\x1b[D"));
        assert_eq!(named(Name::Backspace), bytes("\x7f"));
        assert_eq!(named(Name::Delete), bytes("\x1b[3~"));
        assert_eq!(named(Name::Tab), bytes("\t"));
        assert_eq!(named(Name::Home), bytes("\x1b[H"));
        assert_eq!(named(Name::End), bytes("\x1b[F"));
        assert_eq!(named(Name::PageUp), bytes("\x1b[5~"));
        assert_eq!(named(Name::PageDown), bytes("\x1b[6~"));

        // An arrow is an arrow whatever its modifier; a key with no byte and no text is nothing.
        assert_eq!(forwarded(&Key { name: Name::Up, ctrl: true, meta: true, ..Key::default() }), bytes("\x1b[A"));
        assert_eq!(named(Name::Other), None);
        assert_eq!(forwarded(&Key::default()), None);

        // Ctrl and a letter is its control byte (Ctrl-C included); Ctrl and anything else is dropped.
        assert_eq!(forwarded(&Key::ctrl('a')), Some(vec![1]));
        assert_eq!(forwarded(&Key::ctrl('c')), Some(vec![3]));
        assert_eq!(forwarded(&Key::ctrl('z')), Some(vec![26]));
        assert_eq!(forwarded(&Key { input: "\\".into(), name: Name::Text, ctrl: true, meta: false }), None);
        assert_eq!(forwarded(&Key { input: " ".into(), name: Name::Text, ctrl: true, meta: false }), None);
        assert_eq!(forwarded(&Key { input: "]".into(), name: Name::Text, ctrl: true, meta: false }), None);

        // Text is written as it is: a letter, an Alt letter (its ESC is not text), a paste, a character beyond Latin-1.
        assert_eq!(forwarded(&Key::text("q")), bytes("q"));
        assert_eq!(forwarded(&Key { input: "j".into(), meta: true, ..Key::default() }), bytes("j"));
        assert_eq!(forwarded(&Key::text("paste me\nline two")), bytes("paste me\nline two"));
        assert_eq!(forwarded(&Key::text("\u{65e5}\u{672c}")), bytes("\u{65e5}\u{672c}"));
        assert_eq!(forwarded(&Key { input: "\n".into(), name: Name::Enter, ..Key::default() }), bytes("\n"));
        assert_eq!(forwarded(&Key { input: " ".into(), name: Name::Space, ..Key::default() }), bytes(" "));
    }

    #[test]
    fn i_starts_the_input_mode_only_on_a_running_task_in_an_output_view() {
        let mut state = running_in_the_panel();

        press(&mut state, &text("i"));
        assert_eq!(state.interactive, Some(1));

        // Not on a task that is not running (row 0 passed).
        let mut state = running_in_the_panel();

        state.selected = 0;
        press(&mut state, &text("i"));
        assert_eq!(state.interactive, None);

        // Not from the list: not in the list view, not in the split view with the list focused.
        let mut state = running_in_the_panel();

        state.focus = Focus::Tasks;
        press(&mut state, &text("i"));
        assert_eq!(state.interactive, None);
        state.view = View::List;
        press(&mut state, &text("i"));
        assert_eq!(state.interactive, None);

        // Fullscreen is an output view.
        state.view = View::Fullscreen;
        press(&mut state, &text("i"));
        assert_eq!(state.interactive, Some(1));

        // In the filter bar it is text; under the help popup and the quit dialog it is theirs.
        let mut state = running_in_the_panel();

        state.filter_active = true;
        press(&mut state, &text("i"));
        assert_eq!((state.interactive, state.filter_text.as_str()), (None, "i"));

        let mut state = running_in_the_panel();

        state.help = Some(Pane::default());
        press(&mut state, &text("i"));
        assert_eq!(state.interactive, None);
    }

    #[test]
    fn while_the_mode_is_on_every_key_but_esc_goes_to_the_task_and_nothing_else_acts() {
        let mut state = running_in_the_panel();

        press(&mut state, &text("i"));

        // The keys the app would take: q, ?, r, j, Tab, Enter, Ctrl-C, F, /.
        for key in [
            text("q"),
            text("?"),
            text("r"),
            text("j"),
            text("F"),
            text("/"),
            Key::named(Name::Tab),
            Key { input: "\r".into(), name: Name::Return, ..Key::default() },
            Key::ctrl('c'),
            Key::ctrl('d'),
        ] {
            assert_eq!(press(&mut state, &key), Flow::Stay, "{key:?} does not leave the view");
        }

        assert_eq!(
            written(&mut state),
            [&b"q"[..], b"?", b"r", b"j", b"F", b"/", b"\t", b"\r", &[3], &[4]].map(<[u8]>::to_vec),
        );
        assert_eq!(
            (
                state.view,
                state.help.is_some(),
                state.quit.is_some(),
                state.filter_active,
                state.selected,
                state.interactive
            ),
            (View::Split, false, false, false, 1, Some(1)),
            "the view is as it was"
        );

        // Esc leaves the mode and is not forwarded; then the app's keys work again.
        press(&mut state, &Key::named(Name::Escape));
        assert_eq!((state.interactive, written(&mut state)), (None, Vec::<Vec<u8>>::new()));
        press(&mut state, &text("q"));
        assert!(state.quit.is_some());
    }

    #[test]
    fn the_mode_works_below_the_minimum_size_and_forwards_alt_escape_as_an_escape_key_to_leave() {
        let mut state = running_in_the_panel();

        press(&mut state, &text("i"));
        state.set_small(true, Instant::now());
        press(&mut state, &text("x"));
        assert_eq!(written(&mut state), [b"x".to_vec()]);
        press(&mut state, &Key { input: "\u{1b}".into(), name: Name::Escape, meta: true, ctrl: false });
        assert_eq!(state.interactive, None, "Alt-Esc is the escape key as well");
    }

    #[test]
    fn the_keys_of_one_read_are_forwarded_by_the_handler_the_read_started_with() {
        // `Esc` then `x` in one read: the handler of the mode is the only one the read has, so `x` is still the task's.
        let mut state = running_in_the_panel();

        press(&mut state, &text("i"));
        state.press_all(&[Key::named(Name::Escape), text("x")], Instant::now());
        assert_eq!((state.interactive, written(&mut state)), (None, vec![b"x".to_vec()]));

        // `i` then `x` in one read: the app's handler has both, and `x` is nothing to it.
        let mut state = running_in_the_panel();

        state.press_all(&[text("i"), text("x")], Instant::now());
        assert_eq!((state.interactive, written(&mut state)), (Some(1), Vec::<Vec<u8>>::new()));
    }

    #[test]
    fn a_task_that_has_no_terminal_yet_or_any_more_ends_the_mode_and_gets_nothing() {
        let mut state = running_in_the_panel();

        press(&mut state, &text("i"));
        state.writable[1] = false;
        press(&mut state, &text("x"));
        assert_eq!((state.interactive, written(&mut state)), (None, Vec::<Vec<u8>>::new()));

        // The mode ends by itself when the task shown is over.
        let mut state = running_in_the_panel();

        press(&mut state, &text("i"));
        state.end_task(1, Phase::Success, 3);
        state.sync_interactive();
        assert_eq!(state.interactive, None);
    }

    #[test]
    fn keys_never_follow_the_panel_to_another_task() {
        // With the status filter on `running`, a task that ends leaves the list and the same position holds the next running one.
        let mut state = running_in_the_panel();

        state.rows[3].phase = Phase::Running;
        state.writable[3] = true;
        state.status = Status::Running;
        state.selected = 0;
        assert_eq!(state.output_row(), Some(1));

        press(&mut state, &text("i"));
        assert_eq!(state.interactive, Some(1));
        state.end_task(1, Phase::Success, 3);
        state.writable[1] = false;
        assert_eq!(state.output_row(), Some(3), "the panel shows the other running task now");
        state.sync_interactive();
        assert_eq!(state.interactive, None, "the mode ended with the task it began on");

        // And a key already read against the old frame is dropped as well, not typed into the other task.
        let mut state = running_in_the_panel();

        state.rows[3].phase = Phase::Running;
        state.writable[3] = true;
        state.status = Status::Running;
        state.selected = 0;
        press(&mut state, &text("i"));
        state.end_task(1, Phase::Success, 3);
        state.writable[1] = false;
        press(&mut state, &text("secret"));
        assert_eq!(state.take_effects(), Vec::new());
    }

    #[test]
    fn r_reruns_when_the_run_is_over_and_keeps_what_the_store_keeps() {
        let mut state = running_in_the_panel();

        // Nothing is over yet: `r` and `R` are not taken.
        press(&mut state, &text("r"));
        press(&mut state, &text("R"));
        assert_eq!(state.take_effects(), Vec::new());

        state.end_task(1, Phase::Success, 9);
        state.mark_done(Instant::now());
        state.pins = [Some(2), None];
        state.status = Status::All;
        state.filter_text = "o".to_owned();
        state.auto_scroll = false;
        state.selected = 1;
        state.set_output(0, "app: out".to_owned());

        let before = state.started;

        press(&mut state, &text("r"));
        assert_eq!(state.take_effects(), [Effect::Rerun]);
        assert!(state.rows.iter().all(|row| row.phase == Phase::Pending && row.duration_ms.is_none()));
        assert!(!state.done && state.end_ms == 0 && state.started > before);
        assert_eq!((0..4).map(|row| state.text(row).to_owned()).collect::<Vec<_>>(), ["", "", "", ""]);
        assert_eq!(state.view, View::List, "the view is the list again");
        assert!(state.pane.is_none() && state.list.is_none());
        // What stays.
        assert_eq!(
            (state.selected, state.pins, state.filter_text.as_str(), state.focus, state.auto_scroll),
            (1, [Some(2), None], "o", Focus::Output, false)
        );
    }

    #[test]
    fn r_works_from_the_bar_the_split_view_and_below_the_minimum_size_and_is_one_request_per_read() {
        let mut state = fresh();

        state.filter_active = true;
        press(&mut state, &text("r"));
        assert_eq!(state.take_effects(), [Effect::Rerun]);
        assert!(state.filter_active, "the bar stays open");

        let mut state = fresh();

        state.set_small(true, Instant::now());
        press(&mut state, &text("r"));
        assert_eq!(state.take_effects(), [Effect::Rerun]);

        // Two `r` in one read are one input, which no handler acts on.
        let mut state = fresh();

        press(&mut state, &text("rr"));
        assert_eq!(state.take_effects(), Vec::new());
    }

    #[test]
    fn capital_r_retries_the_selected_failed_task_in_place() {
        let mut state = running_in_the_panel();

        state.end_task(1, Phase::Success, 9);
        state.mark_done(Instant::now());
        state.selected = 2;
        assert_eq!(state.rows[2].phase, Phase::Failure);
        state.rows[2].elapsed_ms = 1234;
        state.set_output(2, "docs: failed\n".to_owned());

        // Not a failed row: nothing.
        state.selected = 0;
        press(&mut state, &text("R"));
        assert_eq!(state.take_effects(), Vec::new());
        assert!(state.done);

        state.selected = 2;
        press(&mut state, &text("R"));
        assert_eq!(state.take_effects(), [Effect::Retry { row: 2 }]);
        assert_eq!(state.rows[2].phase, Phase::Running);
        assert_eq!(
            (state.rows[2].elapsed_ms, state.rows[2].duration_ms),
            (0, Some(7)),
            "the old duration stays until it ends"
        );
        assert!(!state.done);
        assert_eq!(state.text(2), "docs: failed\n", "the text stays until the task prints");
        assert_eq!((state.failed(), state.succeeded(), state.running()), (0, 2, 1));

        // While it runs `r` and `R` are not taken.
        press(&mut state, &text("r"));
        press(&mut state, &text("R"));
        assert_eq!(state.take_effects(), Vec::new());

        // It fails again: no duration, the selection goes to the first failed row.
        state.selected = 3;
        state.end_retry(2, Phase::Failure);
        assert_eq!((state.rows[2].phase, state.rows[2].duration_ms, state.selected), (Phase::Failure, None, 2));
        state.mark_done(Instant::now());
        assert!(state.done);
    }

    #[test]
    fn a_second_request_in_the_read_of_the_first_is_dropped() {
        // `R`, an arrow and `r` in one read: all see the run as over, but only the first finds it so.
        let mut state = running_in_the_panel();

        state.end_task(1, Phase::Success, 9);
        state.mark_done(Instant::now());
        state.selected = 2;
        state.press_all(&[text("R"), Key::named(Name::Down), text("r")], Instant::now());
        assert_eq!(state.take_effects(), [Effect::Retry { row: 2 }]);
        assert_eq!(state.rows[2].phase, Phase::Running, "the retry is not undone by a rerun");
        assert_eq!(state.rows[0].phase, Phase::Success);

        // Two reruns in one read are one.
        let mut state = fresh();

        state.press_all(&[text("r"), Key::named(Name::Left), text("r")], Instant::now());
        assert_eq!(state.take_effects(), [Effect::Rerun]);

        // And the dropped key is not typed into an open bar either.
        let mut state = fresh();

        state.filter_active = true;
        state.press_all(&[text("r"), Key::named(Name::Left), text("R")], Instant::now());
        assert_eq!(state.take_effects(), vec![Effect::Rerun]);
        assert_eq!(state.filter_text, "");
    }

    #[test]
    fn a_retry_that_passes_ends_the_run_clean_and_opens_the_auto_exit_dialog_again() {
        let mut state = running_in_the_panel();

        state.settings.auto_exit_seconds = 2;
        state.end_task(1, Phase::Success, 9);
        state.mark_done(Instant::now());
        assert!(state.quit.is_none(), "a failed run does not count down");
        state.selected = 2;
        press(&mut state, &text("R"));
        state.end_retry(2, Phase::Success);
        state.mark_done(Instant::now());
        assert!(state.quit.is_some(), "a clean run does");
    }
}
