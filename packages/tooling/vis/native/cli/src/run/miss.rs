//! Native `vis run <target>` for a run of one task that misses the cache (or skips it, `--no-cache`): the task runs
//! through the same runner the Node CLI starts it with (`task_runner_core::ConcurrentRunner`), and the cache entry,
//! `.vis/last-summary.json`, `.vis/last-failures/` and the output are what Node writes and prints.
//!
//! Starting the task is the point of no return: after that the run cannot go to Node, which would run it a second
//! time. So [`plan`] settles everything first and names the reason for anything it cannot reproduce, and
//! [`execute`] holds no hand-over once the header is printed. What it does after the task ends follows the Node run
//! step by step:
//!
//! 1. the output, collected like `OutputRingBuffer` (`output.rs`), and the exit code of the runner's result, which is
//!    `0` for a task stopped by SIGINT (a user interrupt is not a failure) and `128 + signal` for one a signal ended;
//! 2. for a task that exited 0 and was not interrupted, the inputs it changed while it ran (each file of its key read
//!    again, `#detectSelfModifiedInputs`), and when there are none, the cache entry (`write_entry`);
//! 3. the line of the task and its output, then `.vis/last-failures/<id>.json` for a failure with output;
//! 4. the footer, then `.vis/last-summary.json` unless a signal stopped the run, then the timing line;
//! 5. for a failure, the error the Node CLI ends with on stderr (`Some tasks failed.`) and exit 1.
//!
//! SIGINT and SIGTERM are this process's own while the Node run has a listener for them, and mean what they mean there:
//!
//! * from the header until the task ends, each stops the task (the core signals its process group) as soon as it has
//!   started: SIGINT then ends the run with the success form and exit 0, SIGTERM with the failure form (`exit 143`)
//!   and exit 1, as for Node. A signal that arrives while the task is being started cannot be told apart from one
//!   just before, so both stop it; Node lets a task that it had not started yet when the signal came run to its end;
//! * after the task has ended, a signal stops nothing (Node's runner listens only while the task runs) but marks the
//!   run as aborted (`#aborted` of the orchestrator): one that came before the task ended keeps the entry from being
//!   written, and any of them keeps the summary from being written;
//! * once the footer is due (the orchestrator removes its listener before `endCommand`), neither is caught any more,
//!   and a signal ends the process as it ends Node's. The one exception is a second copy of a signal already received
//!   within the last half second: a signal sent to the process group reaches this process directly and again through
//!   the launcher, which passes on what it receives, and the copy must not end a run that the signal itself did not.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::exit;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use task_runner_core::concurrent::types::{
    ConcurrentCommandConfig, ConcurrentRunnerOptions, ControlMessage, KillOthers, ProcessEvent, StdinMode,
};
use task_runner_core::{hash_file, write_entry, CacheEntry, CacheWriteError, ConcurrentRunner, RunProject, TaskKey};
use tokio::sync::mpsc;

use crate::collation::{collate, root_collation};
use crate::process::reason;

use super::child_env::child_environment;
use super::output::{error_tail, json_string, lossy, OutputBuffer};
use super::preflight::{decline, make_service_registry, nothing_to_sweep, Gates};
use super::summary_json::iso;
use super::wrap::fits_one_column;
use super::{probe_and_recheck, Answer, Finished, Status};

/// Tasks in flight at once when `--parallel` is not given: the `VIS_TASK_SLOTS` a child sees.
const DEFAULT_SLOTS: usize = 3;

/// One task of the run, settled before anything is printed or started.
struct Planned {
    script: String,
    /// The project directory relative to the root, as the failure log names it.
    project_root: String,
    directory: PathBuf,
    environment: std::collections::HashMap<String, String>,
}

/// A run whose tasks do not all hit, settled before anything is printed or started.
pub(super) struct Plan {
    answer: Answer,
    root: PathBuf,
    cache: PathBuf,
    /// The tasks in project order, as [`Answer::tasks`] holds them before the run.
    tasks: Vec<Planned>,
    /// The order Node starts them in: by `id.localeCompare`, the projects depending on nothing.
    start_order: Vec<usize>,
    clock: Instant,
    /// How long asking the pinned tools and Node took, which Node does before it starts the clock of the run.
    probes: Duration,
}

/// What the attempt settled about the run before it decided not every task hits.
pub(super) struct Context<'a> {
    pub(super) gates: &'a Gates,
    pub(super) target: &'a str,
    pub(super) projects: &'a [RunProject],
    /// Each task's key and the entry its lookup found, in project order.
    pub(super) tasks: Vec<(TaskKey, Option<CacheEntry>)>,
    pub(super) slots: Option<usize>,
    pub(super) started: SystemTime,
    pub(super) clock: Instant,
}

/// `access(path, W_OK)`: whether this process may create and replace entries in the directory `path`, or write the
/// file `path`.
fn is_writable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;

    let Ok(text) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };

    // SAFETY: `text` is a NUL-terminated path that lives for the call.
    unsafe { libc::access(text.as_ptr(), libc::W_OK) == 0 }
}

/// Whether `.vis/last-summary.json` under `root` can be written: `.vis` is a writable directory (or can be made in
/// the root) and the file is absent or a writable file.
fn summary_is_writable(root: &Path) -> bool {
    let directory = root.join(".vis");

    if !directory.exists() {
        return is_writable(root);
    }

    let summary = directory.join("last-summary.json");

    directory.is_dir() && is_writable(&directory) && (!summary.exists() || (summary.is_file() && is_writable(&summary)))
}

/// The order Node's scheduler starts the tasks with `ids` (project order) in, when every project depends on nothing:
/// by `id.localeCompare`, the sort keeping project order for ids that compare equal. `None` where this module cannot
/// tell that order: a locale with a collation of its own, or two ids that compare equal.
fn start_order(ids: &[&str]) -> Option<Vec<usize>> {
    if ids.len() > 1 && !root_collation() {
        return None;
    }

    let mut order: Vec<usize> = (0..ids.len()).collect();

    order.sort_by(|&a, &b| collate(ids[a], ids[b]));

    order.windows(2).all(|pair| collate(ids[pair[0]], ids[pair[1]]).is_lt()).then_some(order)
}

/// Settles the run of the tasks of `context`. `None` sends the run to Node, naming the reason where it is one of the
/// shapes this path does not answer.
pub(super) fn plan(context: Context<'_>) -> Option<Plan> {
    if !cfg!(unix) {
        return decline(reason::RUN_MISS_PLATFORM);
    }

    let gates = context.gates;

    // Tasks that run side by side, and a hit among the tasks of a run, are not answered yet.
    if context.tasks.len() > 1 || context.tasks.iter().any(|(_, entry)| entry.is_some()) {
        return None;
    }

    let ids: Vec<&str> = context.tasks.iter().map(|(key, _)| key.id.as_str()).collect();
    let Some(start_order) = start_order(&ids) else {
        return decline(reason::RUN_MISS_ORDER);
    };

    // The notice of a task that changes its own inputs names them, wrapped where the renderer wraps it.
    if !context
        .tasks
        .iter()
        .all(|(key, _)| fits_one_column(&key.id) && key.details.nodes.iter().all(|node| fits_one_column(&node[0])))
    {
        return decline(reason::RUN_MISS_INPUT_PATHS);
    }

    if !super::script_shell::is_certainly_unset(&gates.root) {
        return decline(reason::RUN_MISS_SCRIPT_SHELL);
    }

    let slots = context.slots.unwrap_or(DEFAULT_SLOTS);
    let mut tasks = Vec::with_capacity(context.tasks.len());

    for (key, _) in context.tasks {
        let project =
            context.projects.iter().find(|project| key.id == format!("{}:{}", project.name, context.target))?;
        // A task that hits now can miss once the tasks before it have run (see `execute`), so every task must be one
        // this path can start.
        let script = project.script.clone().filter(|script| !script.is_empty())?;
        let directory = gates.root.join(&project.root);
        let Some(environment) = child_environment(&gates.root, &directory, slots) else {
            return decline(reason::RUN_MISS_ENVIRONMENT);
        };

        tasks.push((Planned { script, project_root: project.root.clone(), directory, environment }, key));
    }

    if !summary_is_writable(&gates.root) {
        return decline(reason::RUN_MISS_NOT_WRITABLE);
    }

    let now = SystemTime::now();
    let (tasks, keys): (Vec<Planned>, Vec<TaskKey>) = tasks.into_iter().unzip();
    let finished: Vec<Finished> = keys
        .into_iter()
        .enumerate()
        .map(|(graph_index, key)| Finished {
            key,
            graph_index,
            status: Status::Success,
            code: 0,
            terminal_output: String::new(),
            self_modified: Vec::new(),
            started: now,
            ended: now,
            milliseconds: 0,
        })
        .collect();

    // The pinned tools, and Node's version for the summary; asking them can change the keys, which are checked again.
    let probed = probe_and_recheck(gates, context.target, context.projects, &finished)?;

    // Node makes the service registry and the cache directory on every run; the entries are written into the cache
    // after the tasks.
    if !make_service_registry(gates.services.as_deref()) {
        return None;
    }

    if fs::create_dir_all(&gates.cache).is_err() || !gates.cache.is_dir() || !is_writable(&gates.cache) {
        return decline(reason::RUN_MISS_NOT_WRITABLE);
    }

    // Node's background sweep would remove an expired entry while the tasks run; this path does not sweep.
    if !nothing_to_sweep(&gates.cache) {
        return None;
    }

    Some(Plan {
        answer: Answer {
            look: gates.look,
            tasks: finished,
            target: context.target.to_owned(),
            // Node's run starts after its startup checks.
            started: context.started + probed.took,
            ended: now,
            milliseconds: 0,
            arch: gates.arch,
            platform: gates.platform,
            node_version: probed.node_version,
        },
        root: gates.root.clone(),
        cache: gates.cache.clone(),
        tasks,
        start_order,
        clock: context.clock,
        probes: probed.took,
    })
}

/// What the task did.
struct Ran {
    /// The output as `OutputRingBuffer.toString()` holds it.
    output: Vec<u16>,
    /// The exit code of the runner's result: 1 when the command could not be started.
    code: i32,
}

/// The SIGINTs and SIGTERMs this process has received since [`catch_signals`].
static INTERRUPTS: AtomicU32 = AtomicU32::new(0);
static TERMINATIONS: AtomicU32 = AtomicU32::new(0);

/// The first of them (`SIGINT` or `SIGTERM`), 0 before any: it decides how the task is stopped.
static FIRST_SIGNAL: AtomicI32 = AtomicI32::new(0);

/// When the last SIGINT and SIGTERM arrived, in nanoseconds of the monotonic clock, 0 before any.
static LAST_INTERRUPT: AtomicU64 = AtomicU64::new(0);
static LAST_TERMINATION: AtomicU64 = AtomicU64::new(0);

/// How often the run looks at the counts while the task runs.
const SIGNAL_POLL: Duration = Duration::from_millis(10);

/// How long after a signal another of its kind is taken for a copy of it.
const DUPLICATE_WINDOW: Duration = Duration::from_millis(500);

/// The monotonic clock in nanoseconds; `clock_gettime` is safe in a signal handler.
fn monotonic_nanos() -> u64 {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };

    // SAFETY: `time` is a valid `timespec` for the call to fill in.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut time) };

    u64::try_from(time.tv_sec).unwrap_or(0) * 1_000_000_000 + u64::try_from(time.tv_nsec).unwrap_or(0)
}

/// The arrival time of the last signal of `signal`'s kind.
fn last_of(signal: libc::c_int) -> &'static AtomicU64 {
    if signal == libc::SIGINT {
        &LAST_INTERRUPT
    } else {
        &LAST_TERMINATION
    }
}

extern "C" fn count_signal(signal: libc::c_int) {
    // Atomics are safe in a signal handler.
    let _ = FIRST_SIGNAL.compare_exchange(0, signal, Ordering::SeqCst, Ordering::SeqCst);

    last_of(signal).store(monotonic_nanos().max(1), Ordering::SeqCst);

    if signal == libc::SIGINT {
        INTERRUPTS.fetch_add(1, Ordering::SeqCst);
    } else {
        TERMINATIONS.fetch_add(1, Ordering::SeqCst);
    }
}

/// Whether a signal at `now` is a copy of one of its kind that arrived at `last` (0 for none).
fn is_copy(last: u64, now: u64) -> bool {
    last != 0 && u128::from(now.saturating_sub(last)) < DUPLICATE_WINDOW.as_nanos()
}

/// After the footer is due: a copy of a signal already received is dropped, any other one takes its default action.
extern "C" fn end_on_signal(signal: libc::c_int) {
    if is_copy(last_of(signal).load(Ordering::SeqCst), monotonic_nanos()) {
        return;
    }

    // SAFETY: `signal` and `raise` are safe in a signal handler; the signal is blocked until this handler returns, and
    // then ends the process with its default action.
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

/// Puts `handler` in place for SIGINT and SIGTERM. False when the system refuses.
fn set_signal_handler(handler: libc::sighandler_t) -> bool {
    [libc::SIGINT, libc::SIGTERM].into_iter().all(|signal| {
        // SAFETY: a zeroed `sigaction` with an empty mask is a valid value; `handler` is `SIG_DFL` or a function that
        // only makes calls that are safe in a signal handler.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();

            action.sa_sigaction = handler;
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&raw mut action.sa_mask);

            libc::sigaction(signal, &raw const action, std::ptr::null_mut()) == 0
        }
    })
}

/// Counts SIGINT and SIGTERM instead of letting them end the process.
fn catch_signals() -> bool {
    set_signal_handler(count_signal as extern "C" fn(libc::c_int) as libc::sighandler_t)
}

/// Gives SIGINT and SIGTERM their default action back, past a copy of one already received.
fn release_signals() {
    set_signal_handler(end_on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
}

/// The SIGINTs and SIGTERMs received so far.
fn signal_counts() -> (u32, u32) {
    (INTERRUPTS.load(Ordering::SeqCst), TERMINATIONS.load(Ordering::SeqCst))
}

/// One event of the runner: each line of either stream goes into the buffer in the order it arrives.
fn take(buffer: &mut OutputBuffer, event: ProcessEvent) {
    match event {
        ProcessEvent::Stdout { text, .. } | ProcessEvent::Stderr { text, .. } => buffer.push_line(&text),
        ProcessEvent::Lines { text, .. } => text.split('\n').for_each(|line| buffer.push_line(line)),
        // A command that cannot be started closes with exit code 1; its error message is not output.
        ProcessEvent::Started { .. } | ProcessEvent::Close { .. } | ProcessEvent::Error { .. } => {}
    }
}

/// Runs `config` to its end. Once the task has started, a SIGINT received since [`catch_signals`] interrupts the run and
/// a SIGTERM terminates it, whichever came first, including one that arrived while the task was being started.
async fn run_task(config: ConcurrentCommandConfig) -> Ran {
    // The options `runConcurrently` gets from the executor: stop the others on a failure; the rest is the default.
    let runner = ConcurrentRunner::new(
        vec![config],
        &ConcurrentRunnerOptions { kill_others: vec![KillOthers::Failure], ..ConcurrentRunnerOptions::default() },
    );
    let (events, mut received) = mpsc::unbounded_channel();
    let (control, control_received) = mpsc::unbounded_channel();
    let mut buffer = OutputBuffer::default();
    let mut started = false;
    let mut stopped = false;
    let mut poll = tokio::time::interval(SIGNAL_POLL);
    // The run is stopped once, as soon as the task exists and a signal has come.
    let stop_if_signalled = |started: bool, stopped: &mut bool| {
        if started && !*stopped && signal_counts() != (0, 0) {
            *stopped = true;

            let _ =
                control.send(ControlMessage::Abort { graceful: FIRST_SIGNAL.load(Ordering::SeqCst) == libc::SIGINT });
        }
    };
    let run = runner.run(events, control_received);

    tokio::pin!(run);

    let result = loop {
        tokio::select! {
            result = &mut run => break result,
            Some(event) = received.recv() => {
                if matches!(event, ProcessEvent::Started { .. }) {
                    started = true;
                    stop_if_signalled(started, &mut stopped);
                }

                take(&mut buffer, event);
            }
            _ = poll.tick() => stop_if_signalled(started, &mut stopped),
        }
    };

    // Every event is queued before the run returns.
    while let Ok(event) = received.try_recv() {
        take(&mut buffer, event);
    }

    Ran { output: buffer.finish(), code: result.close_events.first().map_or(1, |close| close.exit_code) }
}

/// The inputs of `key` whose content changed since it was computed, by workspace-relative path in key order. A file
/// that can no longer be read does not count, as in Node.
fn changed_inputs(root: &Path, key: &TaskKey) -> Vec<String> {
    key.details
        .nodes
        .iter()
        .filter(|node| {
            root.join(&node[0]).to_str().and_then(|path| hash_file(path).ok()).is_some_and(|hash| hash != node[1])
        })
        .map(|node| node[0].clone())
        .collect()
}

/// `encodeURIComponent` of printable ASCII: everything but letters, digits and `-_.!~*'()` is escaped.
fn encode_uri_component(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// `.vis/last-failures/<id>.json` as `FailureLogLifeCycle` writes it (`JSON.stringify(entry, undefined, 2)` and a
/// line break; `exitCode` and `runId` are undefined and left out). Best effort, like Node's.
fn write_failure_log(root: &Path, planned: &Planned, task: &Finished, output: &[u16]) {
    let directory = root.join(".vis").join("last-failures");
    let text = format!(
        "{{\n  \"command\": {},\n  \"cwd\": {},\n  \"hash\": {},\n  \"status\": \"failure\",\n  \"taskId\": {},\n  \"terminalOutput\": {},\n  \"timestamp\": \"{}\"\n}}\n",
        crate::js::json_string(&planned.script),
        crate::js::json_string(&planned.project_root),
        crate::js::json_string(&task.key.hash),
        crate::js::json_string(&task.key.id),
        json_string(output),
        iso(SystemTime::now()),
    );

    if fs::create_dir_all(&directory).is_ok() {
        let _ = fs::write(directory.join(format!("{}.json", encode_uri_component(&task.key.id))), text);
    }
}

/// The error the Node CLI ends a failed run with (`reportRunOutcome`), as its error handler prints it.
fn failure_error(task: &Finished, output: &[u16]) -> String {
    let tail = lossy(&error_tail(output));
    let lines: Vec<String> = tail.split('\n').map(|line| format!("    {line}")).collect();

    format!("Some tasks failed.\n  {} (exit {}):\n{}\n", task.key.id, task.code, lines.join("\n"))
}

/// The line the Node run prints on stderr for a cache entry it could not write (`onWriteError` of the cache, through
/// `onDiagnostic`): the message of the file system error, as one plain line in every environment.
fn write_warning(error: &CacheWriteError) -> String {
    match error {
        CacheWriteError::Io { operation, path, from, source } => {
            format!("cache write failed: {}\n", super::node_error::message(source, operation, path, from.as_deref()))
        }
        CacheWriteError::InvalidHash(_) => format!("{error}\n"),
    }
}

/// `writeLastRunSummary`: `.vis` is made, then `last-summary.json` written; the message names the call that failed.
fn write_summary(root: &Path, summary: &str) -> Result<(), String> {
    let directory = root.join(".vis");
    let file = directory.join("last-summary.json");

    fs::create_dir_all(&directory).map_err(|error| super::node_error::message(&error, "mkdir", &directory, None))?;
    fs::write(&file, summary).map_err(|error| super::node_error::message(&error, "write", &file, None))
}

/// Raises the soft limit of open files the way the Node runtime does at startup (`PlatformInit` in `src/node.cc`), so
/// the task inherits the limit it would inherit from the Node CLI: the hard limit when there is one, else the highest
/// value up to 2^20 the system takes, found by halving the range.
fn raise_open_files_limit() {
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };

    // SAFETY: `limit` is a valid `rlimit` for the call to fill in.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) } != 0 || limit.rlim_cur == limit.rlim_max {
        return;
    }

    let (mut low, mut high) = if limit.rlim_max == libc::RLIM_INFINITY {
        (limit.rlim_cur, 1 << 20)
    } else {
        (limit.rlim_max, limit.rlim_max)
    };

    loop {
        limit.rlim_cur = low + (high - low) / 2;

        // SAFETY: `limit` is a valid `rlimit` for the call to read.
        if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit) } == 0 {
            low = limit.rlim_cur;
        } else {
            high = limit.rlim_cur;
        }

        if low + 1 >= high {
            break;
        }
    }
}

fn print(stream: &mut impl Write, text: &str) {
    let _ = stream.write_all(text.as_bytes()).and_then(|()| stream.flush());
}

/// Runs the task of `plan` and ends the process the way the Node run ends, printing each part where Node prints it.
/// Only the runtime and the signal handlers are set up before the header: a failure there still hands the run to
/// Node, as nothing has been printed.
pub(super) fn execute(mut plan: Plan, raw_args: &[std::ffi::OsString]) -> ! {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
        super::leave_to_node(raw_args)
    };

    if !catch_signals() {
        release_signals();
        super::leave_to_node(raw_args)
    }

    // The point of no return: from here on the run is this process's.
    let mut stdout = std::io::stdout().lock();
    let mut stderr = std::io::stderr().lock();
    // The one task of the run: the first, and only, to start.
    let index = plan.start_order[0];
    let id = plan.answer.tasks[index].key.id.clone();

    print(&mut stdout, &format!("{}{}", plan.answer.header(), plan.answer.look.start_line(&id)));

    let config = ConcurrentCommandConfig {
        command: plan.tasks[index].script.clone(),
        name: Some(id),
        cwd: Some(plan.tasks[index].directory.to_string_lossy().into_owned()),
        env: Some(std::mem::take(&mut plan.tasks[index].environment)),
        shell: None,
        stdin: StdinMode::Null,
        inherit_env: Some(false),
        pty_size: None,
    };
    raise_open_files_limit();

    let task_started = SystemTime::now();
    let task_clock = Instant::now();
    let ran = runtime.block_on(run_task(config));
    let text = lossy(&ran.output);
    let mut warnings = String::new();
    let mut written = None;
    // The orchestrator decides about the entry right after the task ends; a signal after that only reaches the summary.
    let aborted_before_entry = signal_counts() != (0, 0);

    {
        let task = &mut plan.answer.tasks[index];

        task.code = i64::from(ran.code);
        task.status = if ran.code == 0 { Status::Success } else { Status::Failure };
        task.terminal_output.clone_from(&text);
        task.started = task_started;
        task.ended = SystemTime::now();
        task.milliseconds = task_clock.elapsed().as_millis() as u64;

        if ran.code == 0 && !aborted_before_entry {
            task.self_modified = changed_inputs(&plan.root, &task.key);

            if task.self_modified.is_empty() {
                match write_entry(&plan.cache, &task.key.hash, 0, &text) {
                    Ok(entry) => written = Some(entry),
                    Err(error) => warnings.push_str(&write_warning(&error)),
                }
            }
        }
    }

    print(&mut stderr, &warnings);

    let task = &plan.answer.tasks[index];

    print(&mut stdout, &plan.answer.finished(task));

    if task.status == Status::Failure && !ran.output.is_empty() {
        write_failure_log(&plan.root, &plan.tasks[index], task, &ran.output);
    }

    // The orchestrator's listener goes before the footer: from here a signal ends the process.
    release_signals();

    let aborted = signal_counts() != (0, 0);

    plan.answer.milliseconds = plan.clock.elapsed().saturating_sub(plan.probes).as_millis() as u64;
    plan.answer.ended = SystemTime::now();
    print(&mut stdout, &plan.answer.footer_block());

    // `generateRunSummary` and `writeLastRunSummary`, skipped for a run a signal stopped.
    if !aborted {
        let written_summary = plan
            .answer
            .summary()
            .ok_or_else(|| "no run id could be made".to_owned())
            .and_then(|summary| write_summary(&plan.root, &summary));

        if let Err(reason) = written_summary {
            print(&mut stderr, &format!("[task-runner] Failed to persist run summary: {reason}\n"));
        }
    }

    print(&mut stdout, &plan.answer.timing_line());

    if let Some(entry) = written {
        entry.wait_for_cleanup();
    }

    if task.status == Status::Failure {
        print(&mut stderr, &failure_error(task, &ran.output));

        exit(1);
    }

    exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signal_within_half_a_second_of_one_of_its_kind_is_a_copy() {
        let second = 1_000_000_000;

        assert!(!is_copy(0, 5 * second));
        assert!(is_copy(5 * second, 5 * second));
        assert!(is_copy(5 * second, 5 * second + second / 2 - 1));
        assert!(!is_copy(5 * second, 5 * second + second / 2));
        assert!(!is_copy(5 * second, 7 * second));
    }

    #[test]
    fn tasks_start_in_collation_order_and_ids_that_sort_alike_are_not_ordered() {
        assert_eq!(start_order(&["z:build", "y:build", "a:build"]), Some(vec![2, 1, 0]));
        assert_eq!(start_order(&["b10:build", "b2:build", "B1:build"]), Some(vec![2, 0, 1]));
        assert_eq!(start_order(&["p1:build"]), Some(vec![0]));
        assert_eq!(start_order(&["a:build", "a:build"]), None);
    }

    #[test]
    fn task_ids_are_encoded_like_encode_uri_component() {
        assert_eq!(encode_uri_component("p1:build"), "p1%3Abuild");
        assert_eq!(encode_uri_component("@acme/app:test"), "%40acme%2Fapp%3Atest");
        assert_eq!(encode_uri_component("a-b_c.d!e~f*g'h(i)j"), "a-b_c.d!e~f*g'h(i)j");
        assert_eq!(encode_uri_component("a b+c"), "a%20b%2Bc");
    }

    fn finished(id: &str, code: i64) -> Finished {
        let now = SystemTime::now();

        Finished {
            key: TaskKey {
                id: id.to_owned(),
                hash: "0".repeat(32),
                keyed: true,
                details: task_runner_core::TaskHashDetails {
                    command: String::new(),
                    nodes: Vec::new(),
                    implicit_deps: None,
                    runtime: None,
                },
            },
            graph_index: 0,
            status: Status::Failure,
            code,
            terminal_output: String::new(),
            self_modified: Vec::new(),
            started: now,
            ended: now,
            milliseconds: 0,
        }
    }

    /// What the Node CLI printed on stderr for `echo out-line && echo err-line >&2 && exit 3`, and for a task that a
    /// signal ended with no output.
    #[test]
    fn the_failure_error_is_what_node_prints() {
        let output: Vec<u16> = "out-line\nerr-line\n".encode_utf16().collect();

        assert_eq!(
            failure_error(&finished("p1:build", 3), &output),
            "Some tasks failed.\n  p1:build (exit 3):\n    out-line\n    err-line\n    \n"
        );
        assert_eq!(
            failure_error(&finished("p1:build", 143), &[]),
            "Some tasks failed.\n  p1:build (exit 143):\n    \n"
        );

        let long: Vec<u16> = format!("{}\nend", "z".repeat(2100)).encode_utf16().collect();
        let error = failure_error(&finished("p1:build", 1), &long);

        assert!(error.starts_with(&format!(
            "Some tasks failed.\n  p1:build (exit 1):\n    \u{2026}{}\n    end\n",
            "z".repeat(1996)
        )));
    }
}
