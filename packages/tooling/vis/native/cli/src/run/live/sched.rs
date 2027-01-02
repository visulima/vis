//! The scheduler of a live run: it starts the tasks as Node's does (a batch fills the free slots in start order, the
//! next one starts when a task has ended), replays the ones that hit the cache, takes what the runner thread reports, and
//! keeps what the run leaves behind: the failure logs while it goes and `.vis/last-summary.json` when the last task is over.
//!
//! **A rerun is a new scheduler** ([`Sched::rerun`]): the plan is made again (every task keyed from the files as they are
//! then) and every task is looked up as it starts, as for a task that begins after the first batch, except a task that ran on a
//! pty before: Node turns the cache off for the task object itself (`task.cache = false`), so it is never looked up again. **A
//! retry** ([`Sched::retry`]) is no part of the run: one task is started again by the same command on a pty, nothing is looked up,
//! no failure log is written, the summary is left as it is and the row ends with no duration.
//!
//! **Tasks that wait for each other** (`schedule.rs`): a batch is the first tasks in the scheduler's order
//! whose dependencies all have a result (a hit, a run, or a skip), a task is keyed when it starts with the keys its dependencies had in
//! this run folded in, and a task that fails, or was stopped, gives every task that waits for it, directly or not, a `skipped` result
//! without spawning it (`#propagateFailure`). A retry is no part of the run: what it passes does not start what was skipped. The table
//! lists the tasks of the target the run names; the tasks a `dependsOn` pulled in have rows after them that are counted and not listed
//! (`row_of` and `task_of` go between a task's place in the plan and its place in the state).
//!
//! What a terminal run leaves differs from a static one in one thing, which is what makes it a separate scheduler: no
//! entry is ever written. The executor turns the cache off for a task on a pty after its lookup, so a task that ran
//! says `cacheable: false` in the summary and no self-modified inputs are looked for. The cache is still read, for the
//! tasks that hit.

use std::collections::{HashMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use task_runner_core::concurrent::types::{ControlMessage, KillSignal};
use task_runner_core::{
    lookup_entry, lookup_entry_with_outputs, CacheEntry, CacheLookup, TaskKey, OUTPUTS_ARCHIVE_FILE,
    OUTPUTS_MANIFEST_FILE,
};
use tokio::sync::mpsc::UnboundedSender;

use super::exec::{self, Closed, Executor, Message};
use super::failure_block::Renderer;
use super::state::{Phase, State};
use crate::run::miss::{self, Plan};
use crate::run::output::lossy;
use crate::run::schedule::row_order;
use crate::run::{Finished, Status};

/// How long the runner gives the others after it killed them for a failure (`KILL_GRACE` of the runner) before it sends SIGKILL.
const KILL_OTHERS_GRACE: Duration = Duration::from_secs(5);

/// How long the persistent runner gives a task after the view asked it to stop (`escalationTimer` of `runPersistentTasks`) before SIGKILL.
const STOP_GRACE: Duration = Duration::from_secs(2);

/// Past this the tail of a run of long-lived tasks stops waiting and ends the process groups itself: a server that survives
/// SIGKILL's turn (a process in an uninterruptible wait) must not keep the person's shell from coming back.
const STOP_LIMIT: Duration = Duration::from_secs(6);

/// What the lookup of a task that starts after the first batch found.
enum Found {
    /// The task runs.
    Run,
    /// A hit to replay at once.
    Hit(CacheEntry),
    /// A hit whose outputs are restored first: the workspace root and the entry directory the restore takes.
    Restore(CacheEntry, PathBuf, PathBuf),
}

/// The answer of the restore of an entry, for [`Message::Restored`]: `Ok` carries the reason a link above its outputs refused it, `Err`
/// the reason it could not take its locks. A restore that panics after the view is gone (while it is up, the panic hook ends the process) replays the hit with the tree as it is, as one that failed.
fn restore_result(root: &Path, entry: &Path) -> Result<Option<String>, String> {
    catch_unwind(AssertUnwindSafe(|| miss::restore_entry(root, entry).map_err(|error| error.reason())))
        .unwrap_or(Ok(None))
}

/// What a run of long-lived tasks (a persistent target) adds to the scheduler: they all start at once, none has a result
/// by itself, a failure stops the others, and leaving stops them all.
#[derive(Default)]
pub(super) struct Persist {
    /// The runner's kill-others fired: a task ended with a non-zero code and the others got SIGTERM.
    killing: bool,
    /// The view was left: the tasks were asked to stop.
    stopping: bool,
    /// A stop that came before a task's process was there to take it is asked again when the process starts.
    stop_on_start: bool,
    /// When what still goes gets SIGKILL.
    hard_at: Option<Instant>,
    /// When the tail gives up waiting.
    give_up_at: Option<Instant>,
}

pub(super) struct Sched {
    pub(super) plan: Plan,
    pending: VecDeque<usize>,
    running: usize,
    first_batch: bool,
    /// Tasks that ran (on a pty) in this pass or an earlier one: Node set their cache off for good.
    ran: Vec<bool>,
    /// The row of the task that is being retried, if one is.
    retrying: Option<usize>,
    started: Vec<(SystemTime, Instant)>,
    controls: Vec<Option<UnboundedSender<ControlMessage>>>,
    /// The task has a process (its `Started` message came) and no end yet.
    alive: Vec<bool>,
    /// The entry of a task whose cached outputs are being restored on a thread of its own (it holds its slot until that is
    /// over, and then it ends as a hit, or runs when the restore could not take its locks).
    restoring: Vec<Option<CacheEntry>>,
    /// What each task printed (as the exit summary dumps it), by row.
    pub(super) outputs: Vec<String>,
    /// The rows in the order their tasks ended.
    ended: Vec<usize>,
    /// The task has a result: it hit, ran, or never started because a task it waits for failed. What a dependent waits for.
    done: Vec<bool>,
    /// The task has a key of this run that its dependents can fold: not when it could not be made as the task started, or when one of
    /// the keys it folds could not.
    keyed: Vec<bool>,
    /// The key each task had when it last started, in this pass or an earlier one: what the summary entry of a task that is skipped
    /// keeps when it did start before (Node keeps the task objects from one pass to the next).
    last_key: Vec<Option<TaskKey>>,
    /// The row of each task (the table lists the tasks of the run's target first), and the task of each row.
    row_of: Vec<usize>,
    task_of: Vec<usize>,
    /// A signal stopped the run: nothing more starts, and the summary is not written.
    pub(super) aborted: bool,
    /// Every task is over and the summary is written.
    pub(super) complete: bool,
    /// Why the summary could not be written, for the message Node prints about it (`writeLastRunSummary`).
    pub(super) summary_error: Option<String>,
    /// Set for a run of long-lived tasks.
    pub(super) persistent: Option<Persist>,
    /// The blocks Node's function makes of the failed task the panel shows (`failure_block.rs`).
    renderer: Renderer,
}

impl Sched {
    pub(super) fn new(plan: Plan) -> Sched {
        let count = plan.tasks.len();

        Sched::with(plan, true, vec![false; count])
    }

    /// The scheduler of the run that a view of cache hits becomes at its first `r`: the plan it kept, made again like any rerun's.
    pub(super) fn after_hits(kit: Plan) -> Sched {
        let count = kit.tasks.len();
        let keys: Vec<Option<TaskKey>> = (0..count)
            .map(|index| kit.answer.tasks.iter().find(|task| task.graph_index == index).map(|task| task.key.clone()))
            .collect();
        let mut sched = Sched::with(kit.fresh(), false, vec![false; count]);

        // Every task of the view of hits was a hit: each started, with the key it has.
        sched.last_key = keys;

        sched
    }

    fn with(plan: Plan, first_batch: bool, ran: Vec<bool>) -> Sched {
        let count = plan.tasks.len();
        let task_of = row_order(plan.keyer.tasks(), &plan.answer.target);
        let mut row_of = vec![0; count];

        for (row, &task) in task_of.iter().enumerate() {
            row_of[task] = row;
        }

        Sched {
            pending: plan.start_order.iter().copied().collect(),
            plan,
            done: vec![false; count],
            keyed: vec![true; count],
            last_key: vec![None; count],
            row_of,
            task_of,
            running: 0,
            first_batch,
            ran,
            retrying: None,
            started: vec![(SystemTime::now(), Instant::now()); count],
            controls: (0..count).map(|_| None).collect(),
            alive: vec![false; count],
            restoring: (0..count).map(|_| None).collect(),
            outputs: vec![String::new(); count],
            ended: Vec::with_capacity(count),
            aborted: false,
            complete: false,
            summary_error: None,
            persistent: None,
            renderer: Renderer::new(count),
        }
    }

    /// The scheduler of a run of long-lived tasks (a persistent target): `plan` has no key and no result, and writes its summary
    /// (an empty one, Node's graph has no task) when the run starts, not when it ends.
    pub(super) fn persistent(plan: Plan) -> Sched {
        let count = plan.tasks.len();
        let mut sched = Sched::with(plan, false, vec![false; count]);

        sched.persistent = Some(Persist::default());

        sched
    }

    /// Whether this is a run of long-lived tasks.
    pub(super) fn is_persistent(&self) -> bool {
        self.persistent.is_some()
    }

    /// The summary of a run of long-lived tasks, which Node writes when its graph (empty) is done, before the servers start,
    /// and again at every start.
    pub(super) fn write_start_summary(&mut self) {
        match self.plan.answer.summary() {
            Some(summary) => self.summary_error = miss::write_summary(&self.plan.root, &summary).err(),
            None => self.summary_error = Some("no run id could be made".to_owned()),
        }
    }

    /// Every task has a result.
    pub(super) fn is_over(&self) -> bool {
        self.pending.is_empty() && self.running == 0
    }

    /// Starts the tasks the free slots allow (nothing after a signal): as Node's loop does, one batch of as many as there
    /// are slots free, its `startTasks` before any of them has a result. A batch whose tasks were all replayed from the
    /// cache has freed its slots again, and the next batch starts at once. Whether anything started.
    pub(super) fn schedule(&mut self, state: &mut State, executor: &Executor, now: Instant) -> bool {
        if self.persistent.is_some() {
            return self.start_all(state, executor, now);
        }

        let mut started_any = false;

        loop {
            let free = self.plan.slots.saturating_sub(self.running);

            if self.aborted || free == 0 {
                return started_any;
            }

            // The first tasks in the scheduler's order whose dependencies have all ended: a task never starts before they have.
            let batch = self.plan.graph.ready(self.pending.iter().copied(), &self.done, free);

            if batch.is_empty() {
                return started_any;
            }

            started_any = true;
            self.pending.retain(|index| !batch.contains(index));

            let (columns, rows) = exec::terminal_size();
            let mut hits = Vec::new();
            let listed: Vec<usize> = batch.iter().map(|&index| self.row_of[index]).collect();

            state.start_tasks(&listed, now);

            for index in batch {
                // Node takes a task's start as it begins to process it, one task of the batch after the other.
                self.started[index] = (SystemTime::now(), Instant::now());
                self.running += 1;

                // The first batch starts right after the plan keyed it, with nothing run in between.
                let found = if self.first_batch {
                    self.plan.tasks[index].entry.take().map_or(Found::Run, Found::Hit)
                } else if self.ran[index] {
                    // The executor of Node's run turned the cache off for this task when it ran it: no lookup, whatever is stored. The
                    // key is made again all the same (Node hashes a task as it starts it, and the summary records that hash).
                    self.key_again(index);

                    Found::Run
                } else {
                    self.look_up_again(index)
                };

                self.last_key[index] = Some(self.plan.answer.tasks[index].key.clone());

                match found {
                    Found::Hit(entry) => hits.push((index, entry)),
                    Found::Restore(entry, root, directory) => self.restore(index, entry, root, directory, executor),
                    Found::Run => self.start_on_pty(index, executor, columns, rows),
                }
            }

            self.first_batch = false;

            let replayed = !hits.is_empty();

            for (index, entry) in hits {
                self.finish_hit(state, index, entry);
            }

            if !replayed {
                return true;
            }
        }
    }

    /// Starts every long-lived task at once (the runner has no limit of its own), in row order, nothing looked up.
    fn start_all(&mut self, state: &mut State, executor: &Executor, now: Instant) -> bool {
        let stopping = self.persistent.as_ref().is_some_and(|persist| persist.stopping);

        if self.aborted || stopping || self.pending.is_empty() {
            return false;
        }

        let batch: Vec<usize> = self.pending.drain(..).collect();
        let (columns, rows) = exec::terminal_size();

        state.start_tasks(&batch.iter().map(|&index| self.row_of[index]).collect::<Vec<_>>(), now);

        for index in batch {
            self.started[index] = (SystemTime::now(), Instant::now());
            self.running += 1;

            let planned = &mut self.plan.tasks[index];
            let id = self.plan.keyer.tasks()[index].id.clone();
            let config =
                exec::command_of(&planned.script, &planned.directory, planned.environment.clone(), &id, columns, rows);

            self.controls[index] = Some(executor.start_long_lived(index, config));
        }

        true
    }

    /// Keys the task `index` again as it starts after the first batch and looks the key up, as Node keys a task when it
    /// starts it: the tasks that ran before it may have changed its files. A key that cannot be reproduced, or an entry
    /// Node would replay in a way this view does not (a stored failure, outputs for a task that declares none), makes the
    /// task run. An entry that holds outputs is a hit whose outputs Node restores between the task's start and its end
    /// (`#applyCachedResult`); the checks and the refusals are those of the run that prints lines (`miss.rs`): a manifest that
    /// names a path the run may not write is not restored, the hit is replayed with the tree as it is.
    fn look_up_again(&mut self, index: usize) -> Found {
        let Some(key) = self.key_with_dependencies(index) else {
            self.keyed[index] = false;

            return Found::Run;
        };
        let declares_outputs = !self.plan.tasks[index].outputs.is_empty();
        let found = if declares_outputs {
            lookup_entry_with_outputs(&self.plan.cache, &key.hash)
        } else {
            lookup_entry(&self.plan.cache, &key.hash)
        };
        let directory = self.plan.cache.join(&key.hash);
        let holds_outputs =
            directory.join(OUTPUTS_ARCHIVE_FILE).exists() || directory.join(OUTPUTS_MANIFEST_FILE).exists();

        self.plan.answer.tasks[index].key = key;

        match found {
            Ok(CacheLookup::Hit(entry)) if entry.code == 0 && !holds_outputs => Found::Hit(entry),
            // An entry that holds outputs for a task that declares none is not Node's plain replay.
            Ok(CacheLookup::Hit(entry)) if entry.code == 0 && declares_outputs => {
                if let Some((root, directory)) = miss::late_restore(&self.plan, index) {
                    return Found::Restore(entry, root, directory);
                }

                // No archive: Node's restore fails before it moves anything and the hit is replayed. A link above an output that leaves
                // the workspace: refused, with a notice. Any other manifest this run may not write to (the cache, `.vis`, another
                // project's tree) is a restore the binary cannot do as Node does, and nothing can hand the run over now: the task runs.
                let refusal = miss::late_refusal(&self.plan, index);

                if refusal.is_some() || !directory.join(OUTPUTS_ARCHIVE_FILE).exists() {
                    self.plan.answer.tasks[index].restore_refused = refusal;

                    Found::Hit(entry)
                } else {
                    Found::Run
                }
            }
            _ => Found::Run,
        }
    }

    /// Whether a restore of cached outputs is still going on a thread of its own.
    pub(super) fn is_restoring(&self) -> bool {
        self.restoring.iter().any(Option::is_some)
    }

    /// Starts the task `index` on a pty.
    fn start_on_pty(&mut self, index: usize, executor: &Executor, columns: u16, rows: u16) {
        let planned = &mut self.plan.tasks[index];
        let config = exec::command_of(
            &planned.script,
            &planned.directory,
            planned.environment.clone(),
            &self.plan.answer.tasks[index].key.id,
            columns,
            rows,
        );

        self.controls[index] = Some(executor.start(index, config));
    }

    /// Restores the outputs of the entry task `index` hit on a thread of its own, beside the tasks that run (the restore waits for a
    /// lock another restore holds, up to its limit, and the view does not wait for it). The task holds its slot until the
    /// answer comes (`Message::Restored`).
    fn restore(&mut self, index: usize, entry: CacheEntry, root: PathBuf, directory: PathBuf, executor: &Executor) {
        self.restoring[index] = Some(entry);

        let reporter = executor.reporter();
        let slot = Arc::new(Mutex::new(Some((root, directory))));
        let (worker_slot, worker_reporter) = (Arc::clone(&slot), reporter.clone());

        // The thread that draws handles the signals: the thread of a restore must not take one.
        let spawned = std::thread::Builder::new().name("vis-run-restore".to_owned()).spawn(move || {
            exec::block_view_signals();

            let job = worker_slot.lock().ok().and_then(|mut slot| slot.take());

            if let Some((root, directory)) = job {
                let _ = worker_reporter.send(Message::Restored { index, result: restore_result(&root, &directory) });
                exec::wake();
            }
        });

        if spawned.is_err() {
            // No thread: the restore runs here, which only delays the view as the restore of a task always did.
            let job = slot.lock().ok().and_then(|mut slot| slot.take());

            if let Some((root, directory)) = job {
                let _ = reporter.send(Message::Restored { index, result: restore_result(&root, &directory) });
                exec::wake();
            }
        }
    }

    /// The restore of task `index` is over: a hit with the tree as it is now (and the reason, when a link above an output that
    /// leaves the workspace refused it), or, when it could not take its locks, the task runs as Node's does instead of reporting
    /// a hit whose outputs are missing.
    fn restored(
        &mut self,
        state: &mut State,
        executor: &Executor,
        index: usize,
        result: Result<Option<String>, String>,
    ) {
        let Some(entry) = self.restoring[index].take() else { return };

        match result {
            Ok(refused) => {
                self.plan.answer.tasks[index].restore_refused = refused;
                self.finish_hit(state, index, entry);
            }
            Err(reason) => {
                self.plan.answer.tasks[index].restore_skipped = Some(reason);

                // A signal has stopped the run: nothing starts any more, the task stays as it was.
                if self.aborted {
                    self.running -= 1;
                } else {
                    let (columns, rows) = exec::terminal_size();

                    self.start_on_pty(index, executor, columns, rows);
                }
            }
        }
    }

    /// Keys the task `index` again as it starts, without looking anything up.
    fn key_again(&mut self, index: usize) {
        match self.key_with_dependencies(index) {
            Some(key) => self.plan.answer.tasks[index].key = key,
            None => self.keyed[index] = false,
        }
    }

    /// The key of the task `index` as it starts: the key of each task it waits for in this run is folded into it (the key a task
    /// had when it started, whether it hit, ran, or changed its own inputs). `None` for a key that cannot be made, or when one of the
    /// keys it folds could not be.
    fn key_with_dependencies(&self, index: usize) -> Option<TaskKey> {
        let dependencies = self.plan.graph.dependencies(index);

        if !dependencies.iter().all(|&dependency| self.keyed[dependency]) {
            return None;
        }

        let hashes: HashMap<String, String> = dependencies
            .iter()
            .map(|&dependency| {
                let key = &self.plan.answer.tasks[dependency].key;

                (key.id.clone(), key.hash.clone())
            })
            .collect();

        self.plan.keyer.key_with(index, &hashes).ok()
    }

    /// A task that hit the cache is replayed: its lookup was its run.
    fn finish_hit(&mut self, state: &mut State, index: usize, entry: CacheEntry) {
        let (started, clock) = self.started[index];
        let milliseconds = clock.elapsed().as_millis() as u64;
        let task = &mut self.plan.answer.tasks[index];

        task.status = Status::Hit;
        task.code = entry.code;
        task.started = started;
        task.ended = SystemTime::now();
        task.milliseconds = milliseconds;

        // A restore that was refused says so in the task's own text, after what it printed (the panel and the exit summary hold it).
        let mut text = entry.terminal_output;

        if let Some(reason) = &task.restore_refused {
            text.push_str(&format!(
                "\u{24d8} cache restore refused \u{2014} {reason}; the outputs were not restored\n"
            ));
        }

        let row = self.row_of[index];

        self.outputs[row] = text.clone();
        state.set_output(row, text.clone());
        task.terminal_output = text;
        self.running -= 1;
        self.done[index] = true;
        self.ended.push(index);
        state.end_task(row, Phase::Hit, milliseconds);
    }

    /// What the runner thread reported since the last look. Whether something changed.
    pub(super) fn receive(&mut self, state: &mut State, executor: &Executor) -> bool {
        let mut changed = false;

        while let Ok(message) = executor.messages.try_recv() {
            changed = true;

            match message {
                Message::Started { index } => {
                    self.alive[index] = true;
                    state.writable[self.row_of[index]] = true;

                    // A stop that came before this process was there is asked again now.
                    if self.persistent.as_ref().is_some_and(|persist| persist.stop_on_start) {
                        if let Some(control) = &self.controls[index] {
                            let _ = control.send(exec::terminate());
                        }
                    }
                }
                Message::Restored { index, result } => self.restored(state, executor, index, result),
                Message::Ended { index, code, closed, output, printed } => {
                    state.writable[self.row_of[index]] = false;

                    if self.persistent.is_some() {
                        self.finish_persistent(state, index, closed, &output);
                    } else if self.retrying == Some(index) {
                        self.finish_retry(state, index, code, &output, printed);
                    } else {
                        self.finish_run(state, index, code, &output);
                    }
                }
            }
        }

        // The text a running task handed over for the panel. Taken after the messages: a task that ended in this look is not
        // alive any more (its final text came with its end, and an older one must not replace it), and one that started and
        // printed since the last look has its text now, not a tick late.
        for (index, alive) in self.alive.iter().enumerate() {
            if !alive {
                continue;
            }

            if let Some(text) = executor.take_text(index) {
                changed |= state.set_output(self.row_of[index], text);
            }
        }

        changed
    }

    /// A long-lived task is over: it ended by itself, or was stopped (by the view, or by the runner for another task's failure).
    /// Node's row is a success when the process exited 0 or a signal ended it, a failure otherwise (`event.killed || exitCode === 0`); no
    /// failure log is written. A close with a non-zero code stops the others, as the runner's kill-others does.
    fn finish_persistent(&mut self, state: &mut State, index: usize, closed: Closed, output: &[u16]) {
        let (_, clock) = self.started[index];
        let milliseconds = clock.elapsed().as_millis() as u64;
        let text = lossy(output);
        let phase = if closed.killed || closed.code == 0 { Phase::Success } else { Phase::Failure };

        let row = self.row_of[index];

        self.alive[index] = false;
        self.controls[index] = None;
        self.running -= 1;
        state.set_output(row, text.clone());
        self.outputs[row] = text;
        state.end_task(row, phase, milliseconds);

        let Some(persist) = self.persistent.as_mut() else { return };

        if closed.code != 0 && !persist.killing && !persist.stopping {
            persist.killing = true;
            persist.stop_on_start = true;
            persist.hard_at = Some(Instant::now() + KILL_OTHERS_GRACE);

            for control in self.controls.iter().flatten() {
                let _ = control.send(exec::terminate());
            }
        }
    }

    /// When the scheduler next has something to do by itself (a SIGKILL that is due).
    pub(super) fn next_deadline(&self) -> Option<Instant> {
        self.persistent.as_ref().and_then(|persist| persist.hard_at)
    }

    /// Sends SIGKILL to what still goes once the time a stop was given is up.
    pub(super) fn escalate(&mut self, now: Instant) {
        let Some(persist) = self.persistent.as_mut() else { return };

        if persist.hard_at.is_some_and(|at| now >= at) {
            persist.hard_at = None;

            for (index, control) in self.controls.iter().enumerate() {
                if let (true, Some(control)) = (self.alive[index], control) {
                    let _ = control.send(ControlMessage::Kill { index: 0, signal: Some(KillSignal::Kill) });
                }
            }
        }
    }

    /// Whether the tail has waited long enough for the tasks to stop.
    pub(super) fn gave_up(&self, now: Instant) -> bool {
        self.persistent.as_ref().and_then(|persist| persist.give_up_at).is_some_and(|at| now >= at)
    }

    /// A task that ran is over: its result, and the log of a failure that has output.
    fn finish_run(&mut self, state: &mut State, index: usize, code: i32, output: &[u16]) {
        let (started, clock) = self.started[index];
        let milliseconds = clock.elapsed().as_millis() as u64;
        let text = lossy(output);
        let task = &mut self.plan.answer.tasks[index];

        task.code = i64::from(code);
        task.status = if code == 0 { Status::Success } else { Status::Failure };
        task.cacheable = false;
        self.ran[index] = true;
        task.terminal_output.clone_from(&text);
        task.started = started;
        task.ended = SystemTime::now();
        task.milliseconds = milliseconds;

        // A restore that could not take its locks says so after what the task printed, in the panel and in the exit summary (`endTasks`
        // adds it to the text of the view; the failure log keeps what the pty printed).
        let shown = match &task.restore_skipped {
            Some(reason) => format!("{text}\u{24d8} cache restore skipped \u{2014} {reason}; running the task\n"),
            None => text,
        };

        let row = self.row_of[index];

        state.set_output(row, shown.clone());
        self.outputs[row] = shown;
        self.alive[index] = false;
        self.controls[index] = None;
        self.running -= 1;
        self.done[index] = true;

        // What waits for a task that failed never starts (`#propagateFailure`): each is skipped, before the failed task's own result.
        if code != 0 {
            self.block_dependents(state, index);
        }

        self.ended.push(index);

        if code != 0 && !output.is_empty() {
            miss::write_failure_log(&self.plan.root, &self.plan.tasks[index], &self.plan.answer.tasks[index], output);
        }

        state.end_task(row, if code == 0 { Phase::Success } else { Phase::Failure }, milliseconds);
    }

    /// What `#propagateFailure` does when the task `failed` ends in failure: the tasks that wait for it, directly or through others, are
    /// never started. Each gets a result that says so (`Skipped: upstream dependency failed (<id>)`, no time), breadth first from the
    /// failed task; a task that has a result or is running keeps it.
    fn block_dependents(&mut self, state: &mut State, failed: usize) {
        let reason = format!("Skipped: upstream dependency failed ({})", self.plan.keyer.tasks()[failed].id);

        for index in self.plan.graph.blocked_by(failed) {
            if !self.pending.contains(&index) {
                continue;
            }

            self.pending.retain(|&waiting| waiting != index);

            let now = SystemTime::now();
            let task = &mut self.plan.answer.tasks[index];

            task.status = Status::Blocked;
            task.cacheable = !self.ran[index];

            // A task that started in an earlier pass keeps the key it had (its entry of the summary has the hash and what it was made of).
            if let Some(key) = &self.last_key[index] {
                task.key = key.clone();
                task.kept = true;
            }

            task.code = 0;
            task.started = now;
            task.ended = now;
            task.milliseconds = 0;
            task.terminal_output.clone_from(&reason);

            let row = self.row_of[index];

            self.done[index] = true;
            self.ended.push(index);
            self.outputs[row].clone_from(&reason);
            state.set_output(row, reason.clone());
            state.skip_task(row);
        }
    }

    /// The retried task is over: its result with no times, and its text as the buffer of the retry made it (a retry that printed
    /// nothing leaves the text of the attempt before). Nothing is recorded in the run's answer, no failure log is written.
    fn finish_retry(&mut self, state: &mut State, index: usize, code: i32, output: &[u16], printed: bool) {
        let row = self.row_of[index];

        self.retrying = None;
        self.alive[index] = false;
        self.controls[index] = None;
        self.running -= 1;

        if printed {
            let text = lossy(output);

            state.set_output(row, text.clone());
            self.outputs[row] = text;
        }

        state.end_retry(row, if code == 0 { Phase::Success } else { Phase::Failure });
    }

    /// `R`: the task of `row` runs again, in place (`handler.ts`: `runConcurrently` with `stdin: "pty"` and the size of the
    /// terminal, no cache, no retry budget): the same command, directory and environment as its first start.
    pub(super) fn retry(&mut self, executor: &Executor, row: usize) {
        let index = self.task_of[row];
        let (columns, rows) = exec::terminal_size();
        let planned = &self.plan.tasks[index];
        let config = exec::command_of(
            &planned.script,
            &planned.directory,
            planned.environment.clone(),
            &self.plan.keyer.tasks()[index].id,
            columns,
            rows,
        );

        self.retrying = Some(index);
        self.running += 1;
        self.controls[index] = Some(executor.start(index, config));
        self.renderer.forget(row);
    }

    /// The failed task the panel would show gets its block from Node's function, once, on a thread of its own: what has come is
    /// applied (when the row still holds the text it was made for), and the next is asked for. The view never waits for it.
    /// Whether the panel has to be drawn again.
    pub(super) fn render_failures(&mut self, state: &mut State) -> bool {
        let mut changed = false;

        for answer in self.renderer.answers() {
            if self.renderer.is_current(&answer) && state.raw_text(answer.row) == answer.raw {
                changed |= state.set_rendered(answer.row, answer.text);
            }
        }

        if let Some(row) = state.block_wanted() {
            if self.renderer.wants(row) {
                self.renderer.request(row, state.raw_text(row));
            }
        }

        changed
    }

    /// Stops the jobs that still run (the view is over).
    pub(super) fn cancel_renders(&self) {
        self.renderer.cancel();
    }

    /// The next pass over the run (`r`): see the module's note.
    pub(super) fn rerun(&self) -> Sched {
        if self.persistent.is_some() {
            let mut next = Sched::persistent(self.plan.fresh_persistent());

            // Node's runner ends its (empty) graph and writes the summary again before the servers start.
            next.write_start_summary();

            return next;
        }

        let mut next = Sched::with(self.plan.fresh(), false, self.ran.clone());

        next.last_key.clone_from(&self.last_key);

        next
    }

    /// Types `bytes` into the terminal of the task `row`, if it has a process.
    pub(super) fn write(&self, row: usize, bytes: Vec<u8>) {
        let index = self.task_of[row];

        if let (true, Some(control)) = (self.alive[index], &self.controls[index]) {
            let _ = control.send(exec::write(bytes));
        }
    }

    /// `endCommand`: every task is over. The run's summary is written (Node writes it when the runner ends, which is
    /// before the view is asked to leave), unless a signal stopped the run.
    pub(super) fn finish(&mut self) {
        if self.complete {
            return;
        }

        self.complete = true;

        // The summary of a run of long-lived tasks was written when it started.
        if self.aborted || self.persistent.is_some() {
            return;
        }

        // The tasks in the order they ended: the summary lists them by start time and keeps that order for ties.
        let mut tasks: Vec<Option<Finished>> =
            std::mem::take(&mut self.plan.answer.tasks).into_iter().map(Some).collect();

        for &index in &self.ended {
            self.plan.answer.tasks.extend(tasks[index].take());
        }

        self.plan.answer.milliseconds = self.plan.clock.elapsed().saturating_sub(self.plan.probes).as_millis() as u64;
        self.plan.answer.ended = SystemTime::now();

        // `generateRunSummary` and `writeLastRunSummary`; a failure to write it is reported, not the run's.
        match self.plan.answer.summary() {
            Some(summary) => self.summary_error = miss::write_summary(&self.plan.root, &summary).err(),
            None => self.summary_error = Some("no run id could be made".to_owned()),
        }
    }

    /// The message Node prints on stderr when the summary could not be written, once (after the screen is given back).
    pub(super) fn take_summary_error(&mut self) -> Option<String> {
        self.summary_error.take().map(|reason| format!("[task-runner] Failed to persist run summary: {reason}\n"))
    }

    /// Asks every task that has a process to stop, as Node's kill closure does (SIGTERM to its group). A task that has not
    /// started its process yet is left to start: Node's closure does not exist for it either.
    pub(super) fn terminate_running(&mut self) {
        if let Some(persist) = self.persistent.as_mut() {
            // Long-lived tasks are all stopped, and none starts any more: the ones that have no process yet are stopped when it
            // comes, and SIGKILL follows what ignores the first signal (`killAll` of `runPersistentTasks`).
            let now = Instant::now();

            persist.stopping = true;
            persist.stop_on_start = true;
            persist.hard_at = Some(persist.hard_at.map_or(now + STOP_GRACE, |at| at.min(now + STOP_GRACE)));
            persist.give_up_at = Some(now + STOP_LIMIT);
            self.pending.clear();

            for control in self.controls.iter().flatten() {
                let _ = control.send(exec::terminate());
            }

            return;
        }

        for (index, control) in self.controls.iter().enumerate() {
            if let (true, Some(control)) = (self.alive[index], control) {
                let _ = control.send(exec::terminate());
            }
        }
    }

    /// A signal stopped the run: every task that is going is aborted (SIGINT: they report success, a user interrupt is
    /// not a failure) and none starts any more.
    pub(super) fn abort(&mut self, interrupt: bool) {
        self.aborted = true;
        // The tasks that were waiting for a slot never start: Node's loop ends with the abort and waits for what runs.
        self.pending.clear();

        for control in self.controls.iter().flatten() {
            let _ = control.send(exec::abort(interrupt));
        }
    }

    /// The task `row`'s terminal takes this size, if it is running (Node resizes the pty of the task whose output is
    /// selected, whenever the selection or the terminal changes).
    pub(super) fn resize(&self, row: usize, columns: u16, rows: u16) {
        let index = self.task_of[row];

        if let (true, Some(control)) = (self.alive[index], &self.controls[index]) {
            let _ = control.send(exec::resize(columns, rows));
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("vis-sched-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).expect("scratch directory");

        directory
    }

    /// A workspace whose `packages/p/dist` was stored into an entry, and then overwritten.
    fn stored(name: &str) -> (PathBuf, PathBuf) {
        let root = scratch(name);
        let entry = root.join("node_modules/.cache/vis/0123456789abcdef0123456789abcdef");

        fs::create_dir_all(&entry).expect("entry");
        fs::create_dir_all(root.join("packages/p/dist")).expect("dist");
        fs::write(root.join("packages/p/dist/out.txt"), "built\n").expect("output");
        task_runner_core::write_outputs(&root, &entry, &["packages/p/dist".to_owned()]).expect("stored");
        fs::write(root.join("packages/p/dist/out.txt"), "stale\n").expect("overwritten");

        (root, entry)
    }

    #[test]
    fn a_restore_puts_the_stored_outputs_back() {
        let (root, entry) = stored("restores");

        assert_eq!(restore_result(&root, &entry), Ok(None));
        assert_eq!(fs::read_to_string(root.join("packages/p/dist/out.txt")).expect("restored"), "built\n");
    }

    #[test]
    fn a_restore_that_fails_replays_the_hit_and_leaves_the_outputs_as_they_were() {
        let (root, entry) = stored("corrupt");

        fs::write(entry.join(OUTPUTS_ARCHIVE_FILE), "not an archive").expect("corrupted");

        assert_eq!(restore_result(&root, &entry), Ok(None));
        assert_eq!(fs::read_to_string(root.join("packages/p/dist/out.txt")).expect("kept"), "stale\n");
    }

    #[test]
    fn a_restore_that_cannot_take_its_locks_makes_the_task_run_and_leaves_the_outputs_as_they_were() {
        let (root, entry) = stored("locks");

        // The directory the lock files live in is a file: none can be made.
        fs::write(root.join("node_modules/.cache/vis/.outputs-locks"), "in the way").expect("in the way");

        let result = restore_result(&root, &entry);

        assert!(result.is_err(), "{result:?}");
        assert_eq!(fs::read_to_string(root.join("packages/p/dist/out.txt")).expect("kept"), "stale\n");
    }

    #[test]
    fn a_restore_refused_for_a_link_out_of_the_workspace_says_why_and_touches_nothing() {
        let (root, entry) = stored("refused");
        let outside = scratch("refused-outside");

        // `packages/p` now leads out of the workspace, with the files behind it as they were.
        fs::create_dir_all(outside.join("p")).expect("outside");
        fs::rename(root.join("packages/p/dist"), outside.join("p/dist")).expect("moved");
        fs::remove_dir(root.join("packages/p")).expect("removed");
        std::os::unix::fs::symlink(outside.join("p"), root.join("packages/p")).expect("link");

        let result = restore_result(&root, &entry);

        assert!(matches!(&result, Ok(Some(reason)) if reason.contains("outside")), "{result:?}");
        assert_eq!(fs::read_to_string(outside.join("p/dist/out.txt")).expect("kept"), "stale\n");
    }
}
