//! The scheduler of a live run: it starts the tasks as Node's does (a batch fills the free slots in start order, the
//! next one starts when a task has ended), replays the ones that hit the cache, takes what the runner thread reports, and
//! keeps what the run leaves behind: the failure logs while it goes and `.vis/last-summary.json` when the last task is over.
//!
//! What a terminal run leaves differs from a static one in one thing, which is what makes it a separate scheduler: no
//! entry is ever written. The executor turns the cache off for a task on a pty after its lookup, so a task that ran
//! says `cacheable: false` in the summary and no self-modified inputs are looked for. The cache is still read, for the
//! tasks that hit.

use std::collections::VecDeque;
use std::time::{Instant, SystemTime};

use task_runner_core::concurrent::types::ControlMessage;
use task_runner_core::{
    lookup_entry, lookup_entry_with_outputs, CacheEntry, CacheLookup, OUTPUTS_ARCHIVE_FILE, OUTPUTS_MANIFEST_FILE,
};
use tokio::sync::mpsc::UnboundedSender;

use super::exec::{self, Executor, Message};
use super::state::{Phase, State};
use crate::run::miss::{self, Plan};
use crate::run::output::lossy;
use crate::run::{Finished, Status};

pub(super) struct Sched {
    pub(super) plan: Plan,
    pending: VecDeque<usize>,
    running: usize,
    first_batch: bool,
    started: Vec<(SystemTime, Instant)>,
    controls: Vec<Option<UnboundedSender<ControlMessage>>>,
    /// The task has a process (its `Started` message came) and no end yet.
    alive: Vec<bool>,
    /// What each task printed (as the exit summary dumps it), by row.
    pub(super) outputs: Vec<String>,
    /// The rows in the order their tasks ended.
    ended: Vec<usize>,
    /// A signal stopped the run: nothing more starts, and the summary is not written.
    pub(super) aborted: bool,
    /// Every task is over and the summary is written.
    pub(super) complete: bool,
    /// Why the summary could not be written, for the message Node prints about it (`writeLastRunSummary`).
    pub(super) summary_error: Option<String>,
}

impl Sched {
    pub(super) fn new(plan: Plan) -> Sched {
        let count = plan.tasks.len();

        Sched {
            pending: plan.start_order.iter().copied().collect(),
            plan,
            running: 0,
            first_batch: true,
            started: vec![(SystemTime::now(), Instant::now()); count],
            controls: (0..count).map(|_| None).collect(),
            alive: vec![false; count],
            outputs: vec![String::new(); count],
            ended: Vec::with_capacity(count),
            aborted: false,
            complete: false,
            summary_error: None,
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
        let mut started_any = false;

        loop {
            let free = self.plan.slots.saturating_sub(self.running).min(self.pending.len());

            if self.aborted || free == 0 {
                return started_any;
            }

            started_any = true;

            let batch: Vec<usize> = self.pending.drain(..free).collect();
            let (columns, rows) = exec::terminal_size();
            let mut hits = Vec::new();

            state.start_tasks(&batch, now);

            for index in batch {
                // Node takes a task's start as it begins to process it, one task of the batch after the other.
                self.started[index] = (SystemTime::now(), Instant::now());
                self.running += 1;

                // The first batch starts right after the plan keyed it, with nothing run in between.
                let entry =
                    if self.first_batch { self.plan.tasks[index].entry.take() } else { self.look_up_again(index) };

                match entry {
                    Some(entry) => hits.push((index, entry)),
                    None => {
                        let planned = &mut self.plan.tasks[index];
                        let config = exec::command_of(
                            &planned.script,
                            &planned.directory,
                            std::mem::take(&mut planned.environment),
                            &self.plan.answer.tasks[index].key.id,
                            columns,
                            rows,
                        );

                        self.controls[index] = Some(executor.start(index, config));
                    }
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

    /// Keys the task `index` again as it starts after the first batch and looks the key up, as Node keys a task when it
    /// starts it: the tasks that ran before it may have changed its files. A key that cannot be reproduced, an entry Node
    /// would replay in a way this view does not (a stored failure, one with outputs to restore) makes the task run.
    fn look_up_again(&mut self, index: usize) -> Option<CacheEntry> {
        let key = self.plan.keyer.key(index).ok()?;
        let found = if self.plan.tasks[index].outputs.is_empty() {
            lookup_entry(&self.plan.cache, &key.hash)
        } else {
            lookup_entry_with_outputs(&self.plan.cache, &key.hash)
        };
        let directory = self.plan.cache.join(&key.hash);
        let holds_outputs =
            directory.join(OUTPUTS_ARCHIVE_FILE).exists() || directory.join(OUTPUTS_MANIFEST_FILE).exists();

        self.plan.answer.tasks[index].key = key;

        match found {
            Ok(CacheLookup::Hit(entry)) if entry.code == 0 && !holds_outputs => Some(entry),
            _ => None,
        }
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
        self.outputs[index] = entry.terminal_output.clone();
        state.set_output(index, entry.terminal_output.clone());
        task.terminal_output = entry.terminal_output;
        self.running -= 1;
        self.ended.push(index);
        state.end_task(index, Phase::Hit, milliseconds);
    }

    /// What the runner thread reported since the last look. Whether something changed.
    pub(super) fn receive(&mut self, state: &mut State, executor: &Executor) -> bool {
        let mut changed = false;

        while let Ok(message) = executor.messages.try_recv() {
            changed = true;

            match message {
                Message::Started { index } => self.alive[index] = true,
                Message::Ended { index, code, output } => self.finish_run(state, index, code, &output),
            }
        }

        // The text a running task handed over for the panel. Taken after the messages: a task that ended in this look is not
        // alive any more (its final text came with its end, and an older one must not replace it), and one that started and
        // printed since the last look has its text now, not a tick late.
        for (row, alive) in self.alive.iter().enumerate() {
            if !alive {
                continue;
            }

            if let Some(text) = executor.take_text(row) {
                changed |= state.set_output(row, text);
            }
        }

        changed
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
        task.terminal_output.clone_from(&text);
        state.set_output(index, text.clone());
        task.started = started;
        task.ended = SystemTime::now();
        task.milliseconds = milliseconds;
        self.outputs[index] = text;
        self.alive[index] = false;
        self.controls[index] = None;
        self.running -= 1;
        self.ended.push(index);

        if code != 0 && !output.is_empty() {
            miss::write_failure_log(&self.plan.root, &self.plan.tasks[index], &self.plan.answer.tasks[index], output);
        }

        state.end_task(index, if code == 0 { Phase::Success } else { Phase::Failure }, milliseconds);
    }

    /// `endCommand`: every task is over. The run's summary is written (Node writes it when the runner ends, which is
    /// before the view is asked to leave), unless a signal stopped the run.
    pub(super) fn finish(&mut self) {
        if self.complete {
            return;
        }

        self.complete = true;

        if self.aborted {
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
    pub(super) fn terminate_running(&self) {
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
        if let (true, Some(control)) = (self.alive[row], &self.controls[row]) {
            let _ = control.send(exec::resize(columns, rows));
        }
    }
}
