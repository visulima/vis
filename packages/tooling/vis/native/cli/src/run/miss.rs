//! Native `vis run <target>` for a run whose tasks do not all hit the cache (or skip it, `--no-cache`): each task that
//! misses runs through the same runner the Node CLI starts it with (`task_runner_core::ConcurrentRunner`, one runner
//! per task as the Node executor makes one), each hit is replayed, and the cache entries, `.vis/last-summary.json`,
//! `.vis/last-failures/` and the output are what Node writes and prints.
//!
//! Starting the first task is the point of no return: after that the run cannot go to Node, which would run it a
//! second time. So [`plan`] settles everything first and names the reason for anything it cannot reproduce, and
//! [`execute`] holds no hand-over once the header is printed. The tasks start in the order of Node's scheduler for
//! tasks that wait for nothing, and for the others once the tasks they wait for ended (`depth.rs`: the tasks the most others
//! wait for first, then the deepest project, then `id.localeCompare`; as many at once as `--parallel` grants); each line is printed when
//! its task starts or ends, so with more than one slot the order of the lines is the order the tasks happen to end in,
//! in Node too. What happens after a task ends follows the Node run step by step:
//!
//! 1. the output, collected like `OutputRingBuffer` (`output.rs`), and the exit code of the runner's result, which is
//!    `0` for a task stopped by SIGINT (a user interrupt is not a failure) and `128 + signal` for one a signal ended;
//! 2. for a task that exited 0 while no signal had come, the inputs it changed while it ran (each file of its key read
//!    again, `#detectSelfModifiedInputs`), and when there are none, the cache entry (`store_entry`: the entry's code
//!    and output, and the files the task's declared outputs list, archived; see [`settle_outputs`] for the outputs
//!    this module answers);
//! 3. the line of the task and its output, then `.vis/last-failures/<id>.json` for a failure with output.
//!
//! A failed task stops nothing; the others run to their end. After the last task: the footer (the failed tasks in the
//! order they ended, and the ones a signal kept from starting), `.vis/last-summary.json` unless a signal came, the
//! timing line, and for a run with a failure the error the Node CLI ends with on stderr (`Some tasks failed.`) and
//! exit 1.
//!
//! A task that starts after the first batch is keyed and looked up again as it starts, as Node keys a task when it
//! starts it: a task that ran before it may have changed its files. Its key then decides its entry and its summary.
//!
//! SIGINT and SIGTERM are this process's own while the Node run has a listener for them, and mean what they mean there:
//!
//! * from the header until the last task ends, each stops every task that has started (the core signals each task's
//!   process group) and keeps the ones that have not from starting, which the footer lists as skipped. A task SIGINT
//!   stopped reports success, one SIGTERM stopped the failure `exit 143`, as for Node. A signal that arrives while a
//!   task is being started cannot be told apart from one just before, so both stop it; Node lets a task whose start
//!   line was printed before the signal came, but which it had not started yet, run to its end;
//! * a signal stops nothing that has ended (Node's runner listens only while a task runs) but marks the run as
//!   aborted (`#aborted` of the orchestrator): a task that ends after it gets no entry, and the summary is not written;
//! * once the footer is due (the orchestrator removes its listener before `endCommand`), neither is caught any more,
//!   and a signal ends the process as it ends Node's. The one exception is a second copy of a signal already received
//!   within the last half second: a signal sent to the process group reaches this process directly and again through
//!   the launcher, which passes on what it receives, and the copy must not end a run that the signal itself did not.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::exit;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use task_runner_core::concurrent::types::{
    ConcurrentCommandConfig, ConcurrentRunnerOptions, ControlMessage, KillOthers, ProcessEvent, StdinMode,
};
use task_runner_core::{
    glob_behaviour_proven, hash_file, lookup_entry, lookup_entry_with_outputs, outputs_form, put_entry,
    resolve_outputs, restore_outputs, static_prefix, CacheEntry, CacheLookup, CacheWriteError, ConcurrentRunner,
    EntryContents, RestoreOptions, RunProject, RunTask, TaskKey, TaskKeyer, WrittenEntry, OUTPUTS_ARCHIVE_FILE,
};
use tokio::sync::mpsc;

use crate::process::reason;

use super::child_env::child_environment;
use super::depth::{start_order, ProjectDepths};
use super::output::{error_tail, json_string, lossy, OutputBuffer};
use super::preflight::{decline, make_service_registry, nothing_to_sweep, Gates};
use super::schedule::Graph;
use super::summary_json::iso;
use super::wrap::fits_one_column;
use super::{probe_and_recheck, Answer, Finished, Status};

/// Tasks in flight at once when `--parallel` is not given: the `VIS_TASK_SLOTS` a child sees.
const DEFAULT_SLOTS: usize = 3;

/// One task of the run, settled before anything is printed or started.
pub(super) struct Planned {
    pub(super) script: String,
    /// The project directory relative to the root, as the failure log names it.
    pub(super) project_root: String,
    pub(super) directory: PathBuf,
    pub(super) environment: std::collections::HashMap<String, String>,
    /// The outputs the task declares, `{projectRoot}` and `{projectName}` expanded: what its entry stores once it
    /// ran. Every form was checked before the run began (see [`settle_outputs`]).
    pub(super) outputs: Vec<String>,
    /// The entry the lookup of the plan found for a task of the first batch to start, `None` for a miss (or under
    /// `--no-cache`). A later task is looked up again when it starts.
    pub(super) entry: Option<CacheEntry>,
}

impl Planned {
    /// The same task for another pass over the run: nothing is known about its entry until it is looked up again.
    fn again(&self) -> Planned {
        Planned {
            script: self.script.clone(),
            project_root: self.project_root.clone(),
            directory: self.directory.clone(),
            environment: self.environment.clone(),
            outputs: self.outputs.clone(),
            entry: None,
        }
    }
}

/// A run whose tasks do not all hit, settled before anything is printed or started.
pub(super) struct Plan {
    pub(super) answer: Answer,
    pub(super) root: PathBuf,
    pub(super) cache: PathBuf,
    /// The tasks in project order, as [`Answer::tasks`] holds them before the run.
    pub(super) tasks: Vec<Planned>,
    /// The order Node's scheduler prefers the tasks in (`#sortByPriority`): the tasks the most others wait for, then the
    /// deepest project, then `id.localeCompare`. A task starts when its dependencies ended and it is the first of the
    /// waiting ones in this order.
    pub(super) start_order: Vec<usize>,
    /// What each task waits for and what waits for it.
    pub(super) graph: Graph,
    /// Tasks in flight at once (`--parallel`, default 3).
    pub(super) slots: usize,
    /// What keys a task again when it starts after the first batch.
    pub(super) keyer: TaskKeyer,
    pub(super) no_cache: bool,
    pub(super) clock: Instant,
    /// How long asking the pinned tools and Node took, which Node does before it starts the clock of the run.
    pub(super) probes: Duration,
    /// The projects the keyer was made from: a rerun makes a new one (Node's runner hashes the lockfiles, the compiler
    /// settings and the environment files once for each start of the run).
    pub(super) projects: Vec<RunProject>,
}

impl Plan {
    /// The plan of the next pass over the run (`r`): the same tasks, every one keyed from the files as they are now (a task
    /// whose key cannot be made again keeps its old one, and runs, for want of a lookup) and looked up when it starts. The
    /// answer is a new one: its own start time and no result yet.
    pub(super) fn fresh(&self) -> Plan {
        let keyer = self
            .root
            .to_str()
            .and_then(|_| self.keyer.refreshed().ok())
            .filter(|again| again.tasks().len() == self.tasks.len())
            .unwrap_or_else(|| self.keyer.clone());
        let now = SystemTime::now();
        // A task that waits for others has the keys of the tasks it waits for folded into its own, so the keys are made layer by layer.
        let mut keyed = super::keys_in_order(&keyer).map(|keys| keys.into_iter().map(Some).collect::<Vec<_>>());
        let tasks = (0..self.tasks.len())
            .map(|index| {
                let key = keyed.as_mut().and_then(|keys| keys[index].take()).or_else(|| {
                    self.answer.tasks.iter().find(|task| task.graph_index == index).map(|task| task.key.clone())
                });

                key.map(|key| Finished {
                    key,
                    graph_index: index,
                    status: Status::Success,
                    code: 0,
                    terminal_output: String::new(),
                    self_modified: Vec::new(),
                    restore_skipped: None,
                    restore_refused: None,
                    cacheable: true,
                    kept: false,
                    started: now,
                    ended: now,
                    milliseconds: 0,
                })
            })
            .collect::<Option<Vec<Finished>>>()
            .unwrap_or_default();

        Plan {
            answer: Answer {
                look: self.answer.look,
                tasks,
                target: self.answer.target.clone(),
                started: now,
                ended: now,
                milliseconds: 0,
                arch: self.answer.arch,
                platform: self.answer.platform,
                node_version: self.answer.node_version.clone(),
                dependencies: self.answer.dependencies.clone(),
                batches: Vec::new(),
            },
            root: self.root.clone(),
            cache: self.cache.clone(),
            tasks: self.tasks.iter().map(Planned::again).collect(),
            start_order: self.start_order.clone(),
            graph: self.graph.clone(),
            slots: self.slots,
            keyer,
            no_cache: self.no_cache,
            clock: Instant::now(),
            probes: Duration::ZERO,
            projects: self.projects.clone(),
        }
    }
}

/// The plan a view of a run of hits keeps for the rerun (`r`): what [`plan`] settles for a run that executes tasks, made from what
/// the run of hits has already settled (the keys it found, the tool versions it asked for). Nothing is written or started.
pub(super) fn rerun_plan(
    gates: &Gates,
    projects: &[RunProject],
    keyer: &TaskKeyer,
    prepared: Prepared,
    answer: &Answer,
) -> Plan {
    let Prepared { tasks, start_order, graph, slots } = prepared;
    let now = SystemTime::now();

    Plan {
        answer: Answer {
            look: answer.look,
            tasks: answer
                .tasks
                .iter()
                .map(|task| Finished {
                    key: task.key.clone(),
                    graph_index: task.graph_index,
                    status: Status::Success,
                    code: 0,
                    terminal_output: String::new(),
                    self_modified: Vec::new(),
                    restore_skipped: None,
                    restore_refused: None,
                    cacheable: true,
                    kept: false,
                    started: now,
                    ended: now,
                    milliseconds: 0,
                })
                .collect(),
            target: answer.target.clone(),
            started: now,
            ended: now,
            milliseconds: 0,
            arch: answer.arch,
            platform: answer.platform,
            node_version: answer.node_version.clone(),
            dependencies: answer.dependencies.clone(),
            batches: Vec::new(),
        },
        root: gates.root.clone(),
        cache: gates.cache.clone(),
        tasks,
        start_order,
        graph,
        slots,
        keyer: keyer.clone(),
        no_cache: false,
        clock: Instant::now(),
        probes: Duration::ZERO,
        projects: projects.to_vec(),
    }
}

/// What [`prepare`] settles before any task is keyed, so a run it hands to Node costs no file of a project.
pub(super) struct Prepared {
    /// The tasks in project order, their entries not looked up yet.
    tasks: Vec<Planned>,
    start_order: Vec<usize>,
    graph: Graph,
    slots: usize,
}

impl Prepared {
    /// Tasks in flight at once.
    pub(super) fn slots(&self) -> usize {
        self.slots
    }
}

/// What the attempt settled about the run before it decided not every task hits.
pub(super) struct Context<'a> {
    pub(super) gates: &'a Gates,
    pub(super) target: &'a str,
    pub(super) projects: &'a [RunProject],
    pub(super) keyer: &'a TaskKeyer,
    pub(super) prepared: Prepared,
    /// Each task's key and the entry its lookup found, in project order.
    pub(super) tasks: Vec<(TaskKey, Option<CacheEntry>)>,
    pub(super) no_cache: bool,
    /// Whether any task declares a glob among its outputs, which only a Node whose `fs.glob` the binary follows can
    /// run (see [`settle_outputs`]).
    pub(super) has_glob: bool,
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
pub(super) fn summary_is_writable(root: &Path) -> bool {
    let directory = root.join(".vis");

    if !directory.exists() {
        return is_writable(root);
    }

    let summary = directory.join("last-summary.json");

    directory.is_dir() && is_writable(&directory) && (!summary.exists() || (summary.is_file() && is_writable(&summary)))
}

/// Settles what the run of the tasks of `keyer` needs that no key decides: the start order, the shell, each task's
/// script, directory and environment, and that the summary can be written. `None` sends the run to Node, naming the
/// reason where it is one of the shapes this path does not answer.
pub(super) fn prepare(
    gates: &Gates,
    keyer: &TaskKeyer,
    slots: Option<usize>,
    no_cache: bool,
    depths: &ProjectDepths,
) -> Option<Prepared> {
    if !cfg!(unix) {
        return decline(reason::RUN_MISS_PLATFORM);
    }

    let ids: Vec<&str> = keyer.tasks().iter().map(|task| task.id.as_str()).collect();
    let depth: Vec<usize> = keyer.tasks().iter().map(|task| depths.of(&task.project)).collect();
    let Some(graph) = Graph::new(keyer.tasks()) else { return decline(reason::RUN_MISS_DEPENDENCIES) };
    let Some(start_order) = start_order(&ids, &depth, &graph.dependent_counts()) else {
        return decline(reason::RUN_MISS_ORDER);
    };

    // The notice of a task that changes its own inputs names it, wrapped where the renderer wraps it.
    if !ids.iter().all(|id| fits_one_column(id)) {
        return decline(reason::RUN_MISS_INPUT_PATHS);
    }

    // So is the notice of a restore that cannot use its locks, which names the lock directory in the cache. Only a task
    // that starts after the first batch is looked up again and restored here (a hit with outputs in the first batch is
    // Node's), so a run that starts every task at once, or looks nothing up, cannot print it.
    let later_batch = !no_cache && (ids.len() > slots.unwrap_or(DEFAULT_SLOTS) || !graph.is_flat());

    if later_batch
        && keyer.tasks().iter().any(|task| !task.outputs.is_empty())
        && !fits_one_column(&gates.cache.to_string_lossy())
    {
        return decline(reason::RUN_MISS_INPUT_PATHS);
    }

    if !super::script_shell::is_certainly_unset(&gates.root) {
        return decline(reason::RUN_MISS_SCRIPT_SHELL);
    }

    let slots = slots.unwrap_or(DEFAULT_SLOTS);
    let mut tasks = Vec::with_capacity(ids.len());

    for task in keyer.tasks() {
        // A task that hits now can miss once the tasks before it have run (see `execute`), so every task must be one
        // this path can start.
        if task.command.is_empty() {
            return None;
        }

        let directory = gates.root.join(&task.root);
        let Some(environment) = child_environment(&gates.root, &directory, slots) else {
            return decline(reason::RUN_MISS_ENVIRONMENT);
        };

        tasks.push(Planned {
            script: task.command.clone(),
            project_root: task.root.clone(),
            directory,
            environment,
            outputs: task.outputs.clone(),
            entry: None,
        });
    }

    if !summary_is_writable(&gates.root) {
        return decline(reason::RUN_MISS_NOT_WRITABLE);
    }

    Some(Prepared { tasks, start_order, graph, slots })
}

/// Whether this file system folds case (macOS, whose default volumes do): `.VIS` is `.vis` there.
const FOLDS_CASE: bool = cfg!(target_os = "macos");

/// `path` with the part of it that exists resolved through links, and the rest as written.
fn resolved(path: &Path) -> PathBuf {
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut base = path.to_path_buf();

    loop {
        if let Ok(mut real) = fs::canonicalize(&base) {
            real.extend(rest.iter().rev());

            return real;
        }

        match (base.file_name().map(std::ffi::OsStr::to_os_string), base.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                base = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// `path` as the guards compare it: resolved through links, and in lower case where the file system folds case.
fn comparable(path: &Path) -> PathBuf {
    let real = resolved(path);

    if FOLDS_CASE {
        PathBuf::from(real.to_string_lossy().to_lowercase())
    } else {
        real
    }
}

/// Whether the directory `inner` is the directory `outer`, or inside it, wherever links and case say each of them is.
fn is_within(inner: &Path, outer: &Path) -> bool {
    comparable(inner).starts_with(comparable(outer))
}

/// Whether `inner` is a project directory inside the project directory `outer` (the root project, `.`, has every other
/// project inside it), both as the task graph writes them.
fn is_inside_project(inner: &str, outer: &str) -> bool {
    if outer == "." || outer.is_empty() {
        return inner != "." && !inner.is_empty();
    }

    super::restore::is_below(inner, outer)
}

/// Whether the binary may list `output` of a task as Node does, from where it starts: not the cache directory, `.vis`
/// or anything above them, and, for a task of a run of several (`project` is its directory), strictly inside its own
/// project. Everything is compared where links and case put it, now, so a link made by the task before it is listed
/// is seen too.
fn output_is_allowed(root: &Path, cache: &Path, project: Option<&str>, output: &str) -> bool {
    let start = root.join(static_prefix(output));
    let reaches = |keep: &Path| is_within(&start, keep) || is_within(keep, &start);

    if reaches(&root.join(".vis")) || reaches(cache) {
        return false;
    }

    project.is_none_or(|project| {
        let own = comparable(&root.join(project));
        let start = comparable(&start);

        start != own && start.starts_with(own)
    })
}

/// The check of a terminal run that can restore the outputs of a hit found after its plan (a task that starts after the first batch, a
/// rerun): nothing can hand the run to Node by then, so the projects must not lie inside each other, as `settle_outputs` requires of a
/// run that stores outputs. `None` hands the run over, naming the reason.
pub(super) fn settle_late_restores(tasks: &[RunTask]) -> Option<()> {
    if outputs_nest(tasks) {
        return decline(reason::RUN_OUTPUTS_FORM);
    }

    Some(())
}

/// Whether a run of several tasks, some of which declare outputs, has a project directory inside another (the root project has all
/// of them inside it). A restore or a store of one task could then reach the files of another that is running, which
/// Node's own order of starts decides; the run is Node's.
fn outputs_nest(tasks: &[RunTask]) -> bool {
    tasks.len() > 1
        && tasks.iter().any(|task| !task.outputs.is_empty())
        && tasks
            .iter()
            .any(|task| tasks.iter().any(|other| task.id != other.id && is_inside_project(&task.root, &other.root)))
}

/// Whether the outputs of the tasks of the run are ones the binary stores as Node does: the form of every declared
/// output of every task, since any task can end up running (a hit that finds its entry gone when it starts runs it).
/// `Some(true)` when one of them is a glob, which also needs a Node the binary follows (checked once Node's version
/// is known); `None` hands the run to Node, naming the reason.
///
/// An output is stored after its task ended, while other tasks of the run may still be writing, and Node's own store
/// then lists whatever those wrote. So, as for a restore (`restore.rs`), in a run of several tasks every output must
/// lie strictly inside its own task's project directory (an output that is the project directory itself, and so a
/// glob such as `{projectRoot}/*.js` or `{projectRoot}/{dist,lib}/**`, is Node's), and no project directory may lie
/// inside another (the root project has all of them inside it). Nothing the output can list may be the cache
/// directory or `.vis` (the summary is written there): its leading names are not inside, nor above, either of them,
/// which also keeps an output that starts at the workspace root (`**`) on Node. See [`output_is_allowed`].
pub(super) fn settle_outputs(root: &Path, cache: &Path, tasks: &[RunTask]) -> Option<bool> {
    let several = tasks.len() > 1;
    let mut has_glob = false;

    if outputs_nest(tasks) {
        return decline(reason::RUN_OUTPUTS_FORM);
    }

    for task in tasks {
        if task.outputs.is_empty() {
            continue;
        }

        let Some(form) = outputs_form(&task.outputs) else { return decline(reason::RUN_OUTPUTS_FORM) };

        has_glob |= form.has_glob;

        let project = several.then_some(task.root.as_str());

        if !task.outputs.iter().all(|output| output_is_allowed(root, cache, project, output)) {
            return decline(reason::RUN_OUTPUTS_FORM);
        }
    }

    Some(has_glob)
}

/// Settles the run of the tasks of `context`, now keyed and looked up. `None` sends the run to Node, naming the reason
/// where it is one of the shapes this path does not answer.
pub(super) fn plan(context: Context<'_>) -> Option<Plan> {
    let gates = context.gates;
    let Prepared { mut tasks, start_order, graph, slots } = context.prepared;

    // The notice of a task that changes its own inputs names them, wrapped where the renderer wraps it.
    if !context.tasks.iter().all(|(key, _)| key.details.nodes.iter().all(|node| fits_one_column(&node[0]))) {
        return decline(reason::RUN_MISS_INPUT_PATHS);
    }

    let mut keys = Vec::with_capacity(tasks.len());

    for (planned, (key, entry)) in tasks.iter_mut().zip(context.tasks) {
        planned.entry = entry;
        keys.push(key);
    }

    let now = SystemTime::now();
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
            restore_skipped: None,
            restore_refused: None,
            cacheable: true,
            kept: false,
            started: now,
            ended: now,
            milliseconds: 0,
        })
        .collect();

    // The pinned tools, and Node's version for the summary; asking them can change the keys, which are checked again.
    let probed = probe_and_recheck(gates, context.keyer, Some(&finished))?;

    // The files a glob lists depend on the Node that lists them; the binary follows only the versions it was compared
    // with (`glob_behaviour_proven`), and a run that stores a glob's files on any other is Node's.
    if context.has_glob && !glob_behaviour_proven(&probed.node_version) {
        return decline(reason::RUN_OUTPUTS_GLOB_NODE);
    }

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
            dependencies: super::graph_ids(context.keyer.tasks()),
            batches: Vec::new(),
        },
        root: gates.root.clone(),
        cache: gates.cache.clone(),
        tasks,
        start_order,
        graph,
        slots,
        keyer: context.keyer.clone(),
        no_cache: context.no_cache,
        clock: context.clock,
        probes: probed.took,
        projects: context.projects.to_vec(),
    })
}

/// The plan of a run of long-lived tasks (a target the config makes persistent): the same settled tasks, and no key, entry or
/// result: Node's runner has an empty graph for them (its summary says so) and the persistent runner starts them all.
pub(super) fn persistent_plan(context: Context<'_>) -> Option<Plan> {
    let gates = context.gates;
    let Prepared { tasks, start_order, graph, slots } = context.prepared;
    let now = SystemTime::now();
    // The pinned tools, and Node's version for the summary. No key is made, so none can move.
    let probed = probe_and_recheck(gates, context.keyer, None)?;

    // Node makes the service registry and the cache directory on every run.
    if !make_service_registry(gates.services.as_deref()) {
        return None;
    }

    if fs::create_dir_all(&gates.cache).is_err() || !gates.cache.is_dir() || !is_writable(&gates.cache) {
        return decline(reason::RUN_MISS_NOT_WRITABLE);
    }

    // Node's background sweep would remove an expired entry while the servers run: a cache that has one is Node's. (The two things
    // above are what Node does on every run, so a hand-over after them leaves nothing Node would not leave.)
    if !nothing_to_sweep(&gates.cache) {
        return None;
    }

    Some(Plan {
        answer: Answer {
            look: gates.look,
            tasks: Vec::new(),
            target: context.target.to_owned(),
            started: context.started + probed.took,
            ended: now,
            milliseconds: 0,
            arch: gates.arch,
            platform: gates.platform,
            node_version: probed.node_version,
            dependencies: super::graph_ids(context.keyer.tasks()),
            batches: Vec::new(),
        },
        root: gates.root.clone(),
        cache: gates.cache.clone(),
        tasks,
        start_order,
        graph,
        slots,
        keyer: context.keyer.clone(),
        no_cache: false,
        clock: context.clock,
        probes: probed.took,
        projects: context.projects.to_vec(),
    })
}

impl Plan {
    /// The plan of the next start of a run of long-lived tasks (`r`): the same tasks, nothing keyed.
    pub(super) fn fresh_persistent(&self) -> Plan {
        let now = SystemTime::now();

        Plan {
            answer: Answer {
                look: self.answer.look,
                tasks: Vec::new(),
                target: self.answer.target.clone(),
                started: now,
                ended: now,
                milliseconds: 0,
                arch: self.answer.arch,
                platform: self.answer.platform,
                node_version: self.answer.node_version.clone(),
                dependencies: self.answer.dependencies.clone(),
                batches: Vec::new(),
            },
            root: self.root.clone(),
            cache: self.cache.clone(),
            tasks: self.tasks.iter().map(Planned::again).collect(),
            start_order: self.start_order.clone(),
            graph: self.graph.clone(),
            slots: self.slots,
            keyer: self.keyer.clone(),
            no_cache: false,
            clock: Instant::now(),
            probes: Duration::ZERO,
            projects: self.projects.clone(),
        }
    }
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
pub(super) static FIRST_SIGNAL: AtomicI32 = AtomicI32::new(0);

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
pub(super) fn catch_signals() -> bool {
    set_signal_handler(count_signal as extern "C" fn(libc::c_int) as libc::sighandler_t)
}

/// Gives SIGINT and SIGTERM their default action back, past a copy of one already received.
pub(super) fn release_signals() {
    set_signal_handler(end_on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
}

/// The SIGINTs and SIGTERMs received so far.
pub(super) fn signal_counts() -> (u32, u32) {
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
pub(super) fn write_failure_log(root: &Path, planned: &Planned, task: &Finished, output: &[u16]) {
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

/// The error the Node CLI ends a failed run with (`reportRunOutcome`), as its error handler prints it: each failed
/// task with the end of its output, in the order the tasks ended.
fn failure_error(failures: &[(&Finished, &[u16])]) -> String {
    let details: Vec<String> = failures
        .iter()
        .map(|(task, output)| {
            let tail = lossy(&error_tail(output));
            let lines: Vec<String> = tail.split('\n').map(|line| format!("    {line}")).collect();

            format!("  {} (exit {}):\n{}", task.key.id, task.code, lines.join("\n"))
        })
        .collect();

    format!("Some tasks failed.\n{}\n", details.join("\n"))
}

/// The line the Node run prints on stderr for a cache entry it could not write (`onWriteError` of the cache, through
/// `onDiagnostic`): the message of the file system error, as one plain line in every environment.
fn write_warning(error: &CacheWriteError) -> String {
    format!("{error}\n")
}

/// `writeLastRunSummary`: `.vis` is made, then `last-summary.json` written; the message names the call that failed.
pub(super) fn write_summary(root: &Path, summary: &str) -> Result<(), String> {
    let directory = root.join(".vis");
    let file = directory.join("last-summary.json");

    fs::create_dir_all(&directory)
        .map_err(|error| task_runner_core::node_error::message(&error, "mkdir", &directory, None))?;
    fs::write(&file, summary).map_err(|error| task_runner_core::node_error::message(&error, "write", &file, None))
}

/// Raises the soft limit of open files the way the Node runtime does at startup (`PlatformInit` in `src/node.cc`), so
/// the task inherits the limit it would inherit from the Node CLI: the hard limit when there is one, else the highest
/// value up to 2^20 the system takes, found by halving the range.
pub(super) fn raise_open_files_limit() {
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

/// What reaches the scheduler: a task that ended, the entry of one that ended being written, or the outputs of a late
/// hit being restored. One channel carries all of them, so the scheduler wakes for any at once and never polls for one
/// while it waits for another.
enum Event {
    Ran(usize, Ran),
    Stored(usize, Stored),
    /// The outputs of a late hit are restored, or the restore could not take its locks.
    Restored(usize, CacheEntry, Result<Option<String>, task_runner_core::RestoreError>),
}

/// A task the runtime thread starts.
struct Start {
    index: usize,
    config: ConcurrentCommandConfig,
}

/// Starts the thread that runs the tasks, each through a runner of its own as the Node executor starts each task
/// (`runConcurrently` with one command), and sends back what each did with its index. The thread keeps running the
/// tasks while this one hashes, writes and prints, as the runner of the Node addon keeps reading a task's pipes while
/// the Node thread is busy. The thread is returned too: it only ends with the process, so one that has finished is one
/// that died. `None` when the runtime or the thread cannot be made.
fn start_runner_thread(
    done: std_mpsc::Sender<Event>,
) -> Option<(mpsc::UnboundedSender<Start>, std::thread::JoinHandle<()>)> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
    let (starter, mut starts) = mpsc::unbounded_channel::<Start>();

    let thread = std::thread::Builder::new()
        .name("vis-run-tasks".to_owned())
        .spawn(move || {
            runtime.block_on(async move {
                while let Some(start) = starts.recv().await {
                    let done = done.clone();

                    tokio::spawn(async move {
                        // A panic inside the task is caught by the runtime and would leave the run waiting for a
                        // result that never comes (this thread keeps a sender alive), so it ends the run the way a
                        // lost runtime thread does.
                        match tokio::spawn(run_task(start.config)).await {
                            Ok(ran) => {
                                let _ = done.send(Event::Ran(start.index, ran));
                            }
                            Err(_) => exit(1),
                        }
                    });
                }

                // The tasks run on until the process ends, which is how this thread ends.
                std::future::pending::<()>().await;
            });
        })
        .ok()?;

    Some((starter, thread))
}

/// The command a task runs with: its script under `/bin/sh`, in its project directory, with its own environment.
fn command_of(planned: &mut Planned, id: &str) -> ConcurrentCommandConfig {
    ConcurrentCommandConfig {
        command: planned.script.clone(),
        name: Some(id.to_owned()),
        cwd: Some(planned.directory.to_string_lossy().into_owned()),
        env: Some(std::mem::take(&mut planned.environment)),
        shell: None,
        stdin: StdinMode::Null,
        inherit_env: Some(false),
        pty_size: None,
    }
}

/// The run as it goes: what each task found and did, and which ended in what order.
struct Progress {
    /// When each task started, by project order index; set as its batch starts it.
    started: Vec<(SystemTime, Instant)>,
    /// Whether a task's entry may be written: not when its key, computed again as it started, cannot be reproduced
    /// or names an entry Node would replay in a way this module does not.
    storable: Vec<bool>,
    /// Whether a task has a key of this run that its dependents can fold: not when its key could not be made as it started,
    /// or one of the keys it folds could not.
    keyed: Vec<bool>,
    /// The tasks that ended, in the order they did.
    ended: Vec<usize>,
    /// Whether a task has ended (its end line is printed), or will never start because a task it depends on failed.
    done: Vec<bool>,
    /// The output of each failed task, in the order they ended.
    failures: Vec<(usize, Vec<u16>)>,
    /// The entries written, whose replaced copies are still being removed.
    written: Vec<WrittenEntry>,
    /// The result of a task whose entry is being written, until the writing is done.
    parked: Vec<Option<Ran>>,
}

/// Keys the task `index` of `plan` again as it starts and looks the key up, as Node keys a task when it starts it:
/// the tasks that ran before it may have changed its files. The entry of a hit, `None` for a task that runs. A key
/// that cannot be reproduced, or an entry Node would replay in a way this module does not (a stored failure, a traced
/// one, one with outputs for a task that declares none), can no longer send the run to Node: the task runs and its
/// entry is not written.
fn look_up_again(plan: &mut Plan, index: usize, progress: &mut Progress) -> Option<CacheEntry> {
    // The key of a task that waits for others folds the keys they had in this run: declared before they ran, and unchanged
    // whether they hit, ran, or changed their own inputs.
    let hashes: HashMap<String, String> = plan
        .graph
        .dependencies(index)
        .iter()
        .map(|&dependency| {
            let key = &plan.answer.tasks[dependency].key;

            (key.id.clone(), key.hash.clone())
        })
        .collect();
    let key = plan
        .graph
        .dependencies(index)
        .iter()
        .all(|&dependency| progress.keyed[dependency])
        .then(|| plan.keyer.key_with(index, &hashes).ok())
        .flatten();
    let Some(key) = key else {
        progress.storable[index] = false;
        progress.keyed[index] = false;

        return None;
    };
    let found = if plan.no_cache {
        Ok(CacheLookup::Miss)
    } else if plan.tasks[index].outputs.is_empty() {
        lookup_entry(&plan.cache, &key.hash)
    } else {
        // An entry that holds outputs is a hit for a task that declares some, and `finish_hit` restores them.
        lookup_entry_with_outputs(&plan.cache, &key.hash)
    };

    plan.answer.tasks[index].key = key;

    match found {
        Ok(CacheLookup::Hit(entry)) if entry.code == 0 => Some(entry),
        Ok(CacheLookup::Miss) => None,
        Ok(CacheLookup::Hit(_)) | Err(_) => {
            progress.storable[index] = false;

            None
        }
    }
}

/// The restore of the outputs of the entry a task that started after the first batch hit, between its start line and its
/// end line as Node does (`#applyCachedResult`): `None` when it restores nothing. The first batch is looked up before
/// anything starts and a hit that holds outputs there is Node's; a later one cannot be handed over, because earlier tasks
/// have run. A manifest that is not plain paths this run may write (the cache, `.vis`, another project's tree) is not
/// restored at all, which is the one place this differs from Node, whose restore would write there.
pub(super) fn late_restore(plan: &Plan, index: usize) -> Option<(PathBuf, PathBuf)> {
    if plan.tasks[index].outputs.is_empty() {
        return None;
    }

    let entry = plan.cache.join(&plan.answer.tasks[index].key.hash);

    if !entry.join(OUTPUTS_ARCHIVE_FILE).exists() {
        return None;
    }

    let project = (plan.tasks.len() > 1).then_some(plan.tasks[index].project_root.as_str());
    let allowed = |path: &str| output_is_allowed(&plan.root, &plan.cache, project, path);

    super::restore::manifest_is_allowed(&entry, allowed).then(|| (plan.root.clone(), entry))
}

/// Why Node's restore of the entry of a late hit that [`late_restore`] does not restore would be refused: a link above one
/// of its outputs leaves the workspace. Node prints a notice for it, and the hit is replayed with the tree as it is, so
/// the binary does the same. An entry the binary does not restore for another reason (a path it may not write) says
/// nothing, which is the difference [`late_restore`] describes. The entry is not locked or extracted to know it, so an
/// entry whose archive is unusable, or whose lock another restore holds, says the same as one that is only refused
/// (Node's restore says nothing, or runs the task, for those).
pub(super) fn late_refusal(plan: &Plan, index: usize) -> Option<String> {
    if plan.tasks[index].outputs.is_empty() {
        return None;
    }

    task_runner_core::restore_refusal(&plan.root, &plan.cache.join(&plan.answer.tasks[index].key.hash))
}

/// Runs the restore [`late_restore`] named, waiting for a lock another restore holds as Node does. A restore that fails
/// leaves the tree and the cached output is replayed, as in Node, but for a failure to take a lock (another restore held
/// one past the wait, or the lock files cannot be used): that is no hit, and the error is returned for the scheduler to
/// run the task. A restore refused for a link that leaves the workspace is replayed with the reason, for the notice.
pub(super) fn restore_entry(root: &Path, entry: &Path) -> Result<Option<String>, task_runner_core::RestoreError> {
    match restore_outputs(root, entry, RestoreOptions::default()) {
        Err(error) if error.stage() == task_runner_core::RestoreStage::Lock => Err(error),
        Err(error) if error.is_refused() => Ok(Some(error.reason())),
        _ => Ok(None),
    }
}

/// Restores the outputs of a late hit on a thread of its own and sends the result to the scheduler. When no thread can
/// be made the restore runs here, which only delays the scheduler as the restore of a task always did.
fn restore_in_thread(
    index: usize,
    entry: CacheEntry,
    root: PathBuf,
    directory: PathBuf,
    events: &std_mpsc::Sender<Event>,
) {
    let slot = Arc::new(Mutex::new(Some((entry, root, directory))));
    let (worker_slot, sender) = (Arc::clone(&slot), events.clone());

    let spawned = std::thread::Builder::new().name("vis-run-restore".to_owned()).spawn(move || {
        let job = worker_slot.lock().ok().and_then(|mut slot| slot.take());

        if let Some((entry, root, directory)) = job {
            // A panic in the restore must still answer, or the run would wait for it for ever.
            let restored = catch_unwind(AssertUnwindSafe(|| restore_entry(&root, &directory))).unwrap_or(Ok(None));

            let _ = sender.send(Event::Restored(index, entry, restored));
        }
    });

    if spawned.is_err() {
        let job = slot.lock().ok().and_then(|mut slot| slot.take());

        if let Some((entry, root, directory)) = job {
            let restored = restore_entry(&root, &directory);

            let _ = events.send(Event::Restored(index, entry, restored));
        }
    }
}

/// Records the hit of task `index` and prints it, as the static renderer prints a task its lookup answered.
fn finish_hit(plan: &mut Plan, index: usize, entry: CacheEntry, progress: &mut Progress, stdout: &mut impl Write) {
    let (started, clock) = progress.started[index];
    let task = &mut plan.answer.tasks[index];

    task.status = Status::Hit;
    task.code = entry.code;
    task.terminal_output = entry.terminal_output;
    task.started = started;
    task.ended = SystemTime::now();
    task.milliseconds = clock.elapsed().as_millis() as u64;

    print(stdout, &plan.answer.finished(&plan.answer.tasks[index]));
    progress.done[index] = true;
    progress.ended.push(index);
}

/// `Cache.put` of a task that exited 0: the declared `outputs` are listed after the task ended, and what they name is
/// archived into the entry with its exit code and output. An output the task did not create names nothing, and the
/// entry is stored without it; paths that lie inside each other, or are written twice, are archived once.
///
/// An output is checked again before it is listed: the task may have made `dist` a link into the cache or into another
/// project since the run was settled, and such an output is left out (`project` is the task's directory in a run of
/// several tasks).
fn store_entry(
    root: &Path,
    cache: &Path,
    project: Option<&str>,
    hash: &str,
    outputs: &[String],
    terminal_output: &str,
) -> Result<WrittenEntry, CacheWriteError> {
    let allowed: Vec<String> =
        outputs.iter().filter(|output| output_is_allowed(root, cache, project, output)).cloned().collect();
    let resolved = if allowed.is_empty() { Some(Vec::new()) } else { resolve_outputs(root, &allowed) };

    // `settle_outputs` and the resolver accept the same forms; a form only one of them takes is a defect to see in tests.
    debug_assert!(resolved.is_some(), "an output the run was settled for is a form the resolver refuses: {allowed:?}");

    let resolved = resolved.unwrap_or_default();
    let contents = EntryContents { code: 0, terminal_output, fingerprint: None, outputs: Some((root, &resolved)) };

    put_entry(cache, hash, &contents)
}

/// What the entry of a task that ended is written from, owned, so that a thread of its own can write it.
struct StoreJob {
    root: PathBuf,
    cache: PathBuf,
    project: Option<String>,
    key: TaskKey,
    outputs: Vec<String>,
    text: String,
}

/// What writing the entry of a task found.
#[derive(Default)]
struct Stored {
    /// The inputs the task changed while it ran (its entry is not written then).
    self_modified: Vec<String>,
    entry: Option<WrittenEntry>,
    /// What Node prints on stderr for an entry it could not write.
    warning: String,
}

impl StoreJob {
    /// The steps the Node run takes after a task exited 0: the inputs it changed, and then the entry.
    fn run(self) -> Stored {
        let self_modified = changed_inputs(&self.root, &self.key);

        if !self_modified.is_empty() {
            return Stored { self_modified, ..Stored::default() };
        }

        match store_entry(&self.root, &self.cache, self.project.as_deref(), &self.key.hash, &self.outputs, &self.text) {
            Ok(entry) => Stored { entry: Some(entry), ..Stored::default() },
            Err(error) => Stored { warning: write_warning(&error), ..Stored::default() },
        }
    }
}

/// Records what task `index` did once it ended, and starts the writing of its entry when it exited 0 and no signal has
/// come. Node does the same work for each task as its own promise, so another task that ends meanwhile is taken up and
/// its slot filled; the writing runs on a thread of its own and its result comes back on `events`, while the slot of
/// the task stays taken until then. The output of the task is returned when it is over, `None` when it waits for that
/// result in `progress.parked`.
fn end_run(
    plan: &mut Plan,
    index: usize,
    ran: Ran,
    progress: &mut Progress,
    events: &std_mpsc::Sender<Event>,
) -> Option<Ran> {
    let (started, clock) = progress.started[index];
    let text = lossy(&ran.output);
    // The orchestrator decides about the entry right after the task ends; a signal after that only reaches the summary.
    let aborted_before_entry = signal_counts() != (0, 0);
    let task = &mut plan.answer.tasks[index];

    task.code = i64::from(ran.code);
    task.status = if ran.code == 0 { Status::Success } else { Status::Failure };
    task.terminal_output.clone_from(&text);
    task.started = started;
    task.ended = SystemTime::now();
    task.milliseconds = clock.elapsed().as_millis() as u64;

    if ran.code != 0 || aborted_before_entry || !progress.storable[index] {
        return Some(ran);
    }

    let job = StoreJob {
        root: plan.root.clone(),
        cache: plan.cache.clone(),
        project: (plan.tasks.len() > 1).then(|| plan.tasks[index].project_root.clone()),
        key: task.key.clone(),
        outputs: plan.tasks[index].outputs.clone(),
        text,
    };
    // The job is taken by whoever runs it: the thread, or this one when no thread can be made.
    let slot = Arc::new(Mutex::new(Some(job)));
    let (worker_slot, sender) = (Arc::clone(&slot), events.clone());

    progress.parked[index] = Some(ran);

    let spawned = std::thread::Builder::new().name("vis-run-store".to_owned()).spawn(move || {
        let job = worker_slot.lock().ok().and_then(|mut slot| slot.take());

        if let Some(job) = job {
            // A panic in the writing must still answer, or the run would wait for it for ever.
            let result = catch_unwind(AssertUnwindSafe(|| job.run())).unwrap_or_default();

            let _ = sender.send(Event::Stored(index, result));
        }
    });

    if spawned.is_err() {
        let job = slot.lock().ok().and_then(|mut slot| slot.take());

        if let Some(job) = job {
            let _ = events.send(Event::Stored(index, job.run()));
        }
    }

    None
}

/// The rest of a task's end, once its entry is written (or was not to be): the line and the output, the failure log.
fn finish_run(
    plan: &mut Plan,
    index: usize,
    ran: Ran,
    stored: Stored,
    progress: &mut Progress,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) {
    let task = &mut plan.answer.tasks[index];

    task.self_modified = stored.self_modified;
    progress.written.extend(stored.entry);

    print(stderr, &stored.warning);

    let task = &plan.answer.tasks[index];

    print(stdout, &plan.answer.finished(task));

    if task.status == Status::Failure {
        if !ran.output.is_empty() {
            write_failure_log(&plan.root, &plan.tasks[index], task, &ran.output);
        }

        progress.failures.push((index, ran.output));
    }

    progress.done[index] = true;
    progress.ended.push(index);
}

/// What `#propagateFailure` does when the task `failed` ends in failure: the tasks that wait for it, directly or through
/// others, are never started. Each gets its end line, printed before the failed task's own, and a result that says so;
/// a task that has a result or is running keeps it. Breadth first from the failed task, as Node walks its forward lookup.
fn block_dependents(
    plan: &mut Plan,
    failed: usize,
    pending: &mut std::collections::VecDeque<usize>,
    progress: &mut Progress,
    stdout: &mut impl Write,
) {
    for index in plan.graph.blocked_by(failed) {
        if !pending.contains(&index) {
            continue;
        }

        pending.retain(|&waiting| waiting != index);

        let now = SystemTime::now();
        let task = &mut plan.answer.tasks[index];

        task.status = Status::Blocked;
        task.code = 0;
        task.started = now;
        task.ended = now;
        task.milliseconds = 0;

        print(stdout, &plan.answer.finished(&plan.answer.tasks[index]));
        progress.done[index] = true;
        progress.ended.push(index);
    }
}

/// Runs the tasks of `plan` and ends the process the way the Node run ends, printing each part where Node prints it.
///
/// The tasks start the way Node's scheduler starts them: a task waits for the tasks it depends on, a batch fills the free slots in the
/// start order, its `> <id>` lines are printed together, and the next batch starts once a task has ended. A hit is
/// replayed as it starts (its lookup ends before any task that runs could); a task that runs is handed to the runtime
/// thread. A failure stops nothing: the other tasks run to their end, as in Node, where each task has a runner of its
/// own. Once a signal has come no task starts any more, and the ones that did not start are listed as skipped.
///
/// Only the runtime, its thread and the signal handlers are set up before the header: a failure there still hands the
/// run to Node, as nothing has been printed.
pub(super) fn execute(mut plan: Plan, raw_args: &[std::ffi::OsString]) -> ! {
    let (events_sender, events) = std_mpsc::channel();
    let Some((starter, runner)) = start_runner_thread(events_sender.clone()) else { super::leave_to_node(raw_args) };

    if !catch_signals() {
        release_signals();
        super::leave_to_node(raw_args)
    }

    // The point of no return: from here on the run is this process's.
    let mut stdout = std::io::stdout().lock();
    let mut stderr = std::io::stderr().lock();
    let count = plan.tasks.len();
    let mut pending: std::collections::VecDeque<usize> = plan.start_order.iter().copied().collect();
    // The hits of the tasks that started, in the order they started, waiting to end.
    let mut resolved: std::collections::VecDeque<(usize, CacheEntry)> = std::collections::VecDeque::new();
    let mut progress = Progress {
        started: vec![(SystemTime::now(), Instant::now()); count],
        storable: vec![true; count],
        keyed: vec![true; count],
        ended: Vec::with_capacity(count),
        done: vec![false; count],
        failures: Vec::new(),
        written: Vec::new(),
        parked: (0..count).map(|_| None).collect(),
    };
    let mut running = 0;
    let mut first_batch = true;

    print(&mut stdout, &plan.answer.header());
    raise_open_files_limit();

    loop {
        // Node's loop starts no batch once a signal has come (`#aborted`). The batch is the first tasks in the scheduler's
        // order that are ready: every task they wait for has ended.
        let free = plan.slots.saturating_sub(running);
        let batch: Vec<usize> = if free > 0 && signal_counts() == (0, 0) {
            plan.graph.ready(pending.iter().copied(), &progress.done, free)
        } else {
            Vec::new()
        };

        if !batch.is_empty() {
            pending.retain(|index| !batch.contains(index));

            let lines: String =
                batch.iter().map(|&index| plan.answer.look.start_line(&plan.answer.tasks[index].key.id)).collect();
            let mut hits = Vec::new();

            print(&mut stdout, &lines);

            for index in batch {
                // Node takes a task's start as it begins to process it, one task of the batch after the other.
                progress.started[index] = (SystemTime::now(), Instant::now());
                running += 1;

                // The first batch starts right after the plan keyed it, with nothing run in between.
                let entry = if first_batch {
                    plan.tasks[index].entry.take()
                } else {
                    look_up_again(&mut plan, index, &mut progress)
                };

                match entry {
                    Some(entry) => hits.push((index, entry)),
                    None => {
                        let config = command_of(&mut plan.tasks[index], &plan.answer.tasks[index].key.id);

                        // The thread only ends with the process.
                        let _ = starter.send(Start { index, config });
                    }
                }
            }

            first_batch = false;

            resolved.extend(hits);

            continue;
        }

        // A hit ends on its own, one at a time, and the slot it frees is filled before the next end line, as in Node's loop.
        if let Some((index, entry)) = resolved.pop_front() {
            match late_restore(&plan, index) {
                None => {
                    running -= 1;
                    plan.answer.tasks[index].restore_refused = late_refusal(&plan, index);
                    finish_hit(&mut plan, index, entry, &mut progress, &mut stdout);
                }
                // The restore waits for a lock another restore holds, as Node's does, and runs beside the tasks that
                // run, so that the waits of several hits do not add up. Its event ends the hit, or starts the task.
                Some((root, directory)) => restore_in_thread(index, entry, root, directory, &events_sender),
            }

            continue;
        }

        if running == 0 {
            break;
        }

        match events.recv_timeout(SIGNAL_POLL) {
            Ok(Event::Ran(index, ran)) => {
                if let Some(ran) = end_run(&mut plan, index, ran, &mut progress, &events_sender) {
                    running -= 1;

                    if plan.answer.tasks[index].status == Status::Failure {
                        block_dependents(&mut plan, index, &mut pending, &mut progress, &mut stdout);
                    }

                    finish_run(&mut plan, index, ran, Stored::default(), &mut progress, &mut stdout, &mut stderr);
                }
            }
            // The outputs of a late hit are restored: the hit is over. A lock that stayed out of reach makes this no hit: the
            // task runs, and its entry is not written over.
            Ok(Event::Restored(index, entry, restored)) => match restored {
                Ok(refused) => {
                    running -= 1;
                    plan.answer.tasks[index].restore_refused = refused;
                    finish_hit(&mut plan, index, entry, &mut progress, &mut stdout);
                }
                Err(error) => {
                    progress.storable[index] = false;
                    plan.answer.tasks[index].restore_skipped = Some(error.reason());

                    let config = command_of(&mut plan.tasks[index], &plan.answer.tasks[index].key.id);

                    // The thread only ends with the process.
                    let _ = starter.send(Start { index, config });
                }
            },
            // The entry of a task is written: the task is over.
            Ok(Event::Stored(index, result)) => {
                if let Some(ran) = progress.parked[index].take() {
                    running -= 1;
                    finish_run(&mut plan, index, ran, result, &mut progress, &mut stdout, &mut stderr);
                }
            }
            // Nothing came within the poll: a signal is looked at at the top of the loop, and the runtime thread, which
            // only ends with the process, is still there (it panicked if not: the tasks it ran cannot be told about).
            Err(std_mpsc::RecvTimeoutError::Timeout) => {
                if runner.is_finished() {
                    exit(1);
                }
            }
            // This function holds a sender itself, so the channel does not close.
            Err(std_mpsc::RecvTimeoutError::Disconnected) => exit(1),
        }
    }

    // The orchestrator's listener goes before the footer: from here a signal ends the process.
    release_signals();

    let aborted = signal_counts() != (0, 0);

    // The tasks in the order they ended, then the ones a signal kept from starting.
    let mut tasks: Vec<Option<Finished>> = std::mem::take(&mut plan.answer.tasks).into_iter().map(Some).collect();

    for index in progress.ended.iter().copied() {
        plan.answer.tasks.extend(tasks[index].take());
    }

    for index in pending {
        plan.answer.tasks.extend(tasks[index].take().map(|task| Finished { status: Status::Skipped, ..task }));
    }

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

    for entry in progress.written {
        entry.wait_for_cleanup();
    }

    if !progress.failures.is_empty() {
        let failed: Vec<(&Finished, &[u16])> = progress
            .failures
            .iter()
            .filter_map(|(index, output)| {
                plan.answer.tasks.iter().find(|task| task.graph_index == *index).map(|task| (task, output.as_slice()))
            })
            .collect();

        print(&mut stderr, &failure_error(&failed));

        exit(1);
    }

    exit(0);
}

#[cfg(test)]
mod tests {
    use task_runner_core::{restore_outputs, RestoreOptions, OUTPUTS_ARCHIVE_FILE, OUTPUTS_MANIFEST_FILE};

    use super::*;

    #[test]
    fn projects_inside_each_other_that_declare_outputs_are_node_s_before_anything_is_touched() {
        let outputs = ["packages/a/dist"];

        // Side by side, or one task alone: nothing to interfere with.
        assert!(!outputs_nest(&[run_task("a:build", "packages/a", &outputs), run_task("b:build", "packages/b", &[])]));
        assert!(!outputs_nest(&[run_task("a:build", "packages/a", &outputs)]));

        // One inside the other, or the root project that has all of them inside it.
        assert!(outputs_nest(&[run_task("a:build", "packages/a", &outputs), run_task("b:build", "packages/a/b", &[])]));
        assert!(outputs_nest(&[run_task("a:build", "packages/a", &outputs), run_task("r:build", ".", &[])]));

        // No outputs declared anywhere: a restore never happens.
        assert!(!outputs_nest(&[run_task("a:build", "packages/a", &[]), run_task("b:build", "packages/a/b", &[])]));
    }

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
    fn task_ids_are_encoded_like_encode_uri_component() {
        assert_eq!(encode_uri_component("p1:build"), "p1%3Abuild");
        assert_eq!(encode_uri_component("@acme/app:test"), "%40acme%2Fapp%3Atest");
        assert_eq!(encode_uri_component("a-b_c.d!e~f*g'h(i)j"), "a-b_c.d!e~f*g'h(i)j");
        assert_eq!(encode_uri_component("a b+c"), "a%20b%2Bc");
    }

    fn run_task(project: &str, root: &str, outputs: &[&str]) -> RunTask {
        RunTask {
            id: format!("{project}:build"),
            project: project.to_owned(),
            target: "build".to_owned(),
            root: root.to_owned(),
            command: "true".to_owned(),
            outputs: outputs.iter().map(|output| (*output).to_owned()).collect(),
            dependencies: Vec::new(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("vis-miss-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).expect("scratch directory");

        directory
    }

    /// What `settle_outputs` says of the run of `tasks` in a workspace whose cache is `node_modules/.cache/vis`: the
    /// answer, and the reason when it hands the run over.
    fn settled(tasks: &[RunTask]) -> (Option<bool>, Option<&'static str>) {
        let root = Path::new("/workspace");
        let cache = root.join("node_modules/.cache/vis");
        let answer = settle_outputs(root, &cache, tasks);

        (answer, super::super::preflight::declined_reason())
    }

    #[test]
    fn the_outputs_of_one_task_are_taken_in_every_form_the_resolver_proves() {
        assert_eq!(settled(&[run_task("p", "packages/p", &[])]).0, Some(false));
        assert_eq!(settled(&[run_task("p", "packages/p", &["packages/p/dist"])]).0, Some(false));
        assert_eq!(settled(&[run_task("p", "packages/p", &["./packages/p/dist/", "packages/p/dist"])]).0, Some(false));
        assert_eq!(settled(&[run_task("p", "packages/p", &["packages/p/dist/**"])]).0, Some(true));
        assert_eq!(
            settled(&[run_task("p", "packages/p", &["packages/p/dist", "packages/p/lib/**/*.{js,ts}"])]).0,
            Some(true)
        );
        // A single task has nothing to race with: it may store what lies outside its own project.
        assert_eq!(settled(&[run_task("p", "packages/p", &["shared/dist/**"])]).0, Some(true));
        assert_eq!(settled(&[run_task("root", ".", &["dist/**"])]).0, Some(true));
    }

    #[test]
    fn an_output_the_resolver_cannot_prove_goes_to_node_with_a_reason() {
        for output in [
            "/abs/dist",
            "../outside/dist",
            "packages/p/../p/dist",
            "packages/p/dist/*(a|b)",
            "packages/p/dist/{1..3}.js",
            "packages/p/dist/[[:alpha:]]*",
            "packages/p/dist\\a.js",
            "**/dist/**",
            "**",
            "*/dist",
            ".",
            "{packages/p,packages/q}/dist/**",
            ".vis/**",
            "node_modules/.cache/vis/**",
            "node_modules/.cache",
            "node_modules",
        ] {
            let (answer, reason) = settled(&[run_task("p", "packages/p", &[output])]);

            assert_eq!(answer, None, "{output}");
            assert_eq!(reason, Some(reason::RUN_OUTPUTS_FORM), "{output}");
        }
    }

    #[test]
    fn in_a_run_of_several_tasks_each_output_stays_inside_its_own_project() {
        let inside = |tasks: &[RunTask]| settled(tasks).0;
        let p = |outputs: &[&str]| run_task("p", "packages/p", outputs);
        let q = |outputs: &[&str]| run_task("q", "packages/q", outputs);

        assert_eq!(inside(&[p(&["packages/p/dist/**"]), q(&["packages/q/dist"])]), Some(true));
        assert_eq!(inside(&[p(&[]), q(&[])]), Some(false));
        // Into another project, to the project directory itself, or to somewhere outside every project.
        assert_eq!(inside(&[p(&["packages/q/dist/**"]), q(&[])]), None);
        assert_eq!(inside(&[p(&["packages/p"]), q(&[])]), None);
        assert_eq!(inside(&[p(&["shared/dist"]), q(&[])]), None);
        assert_eq!(inside(&[p(&["packages/**"]), q(&[])]), None);
        // Projects inside one another, when one of them stores something.
        assert_eq!(
            inside(&[
                run_task("outer", "packages/o", &["packages/o/dist"]),
                run_task("inner", "packages/o/inner", &[])
            ]),
            None
        );
        assert_eq!(
            inside(&[run_task("outer", "packages/o", &[]), run_task("inner", "packages/o/inner", &[])]),
            Some(false)
        );
        // The root project has every other project inside it.
        assert_eq!(inside(&[run_task("root", ".", &["dist"]), q(&[])]), None);
    }

    #[test]
    fn the_root_project_beside_a_project_that_stores_is_nodes_even_when_it_stores_nothing() {
        let p = |outputs: &[&str]| run_task("p", "packages/p", outputs);
        let root = |outputs: &[&str]| run_task("root", ".", outputs);

        // The root task may write into the tree of `p` while its outputs are listed.
        assert_eq!(settled(&[root(&[]), p(&["packages/p/dist"])]).0, None);
        assert_eq!(settled(&[p(&["packages/p/dist"]), root(&[])]).0, None);
        assert_eq!(settled(&[root(&[]), p(&[])]).0, Some(false));
        assert_eq!(settled(&[root(&["dist"])]).0, Some(false));
    }

    #[test]
    fn a_glob_that_starts_at_the_project_directory_is_nodes_in_a_run_of_several_tasks() {
        let p = |outputs: &[&str]| run_task("p", "packages/p", outputs);
        let q = || run_task("q", "packages/q", &[]);

        for output in ["packages/p/*.js", "packages/p/{dist,lib}/**", "packages/p", "packages/p/*"] {
            assert_eq!(settled(&[p(&[output])]).0, Some(output.contains(['*', '{'])), "{output} alone");
            assert_eq!(settled(&[p(&[output]), q()]).0, None, "{output} beside another project");
        }
    }

    #[test]
    fn the_cache_and_summary_guard_follows_the_case_the_file_system_folds() {
        let cache = |output: &str| settled(&[run_task("p", "packages/p", &[output])]).0;

        // A different case names another directory where the file system keeps it apart, and the same one where it folds.
        let folded = if cfg!(target_os = "macos") { None } else { Some(true) };

        assert_eq!(cache(".VIS/**"), folded);
        assert_eq!(cache("Node_Modules/.Cache/Vis/**"), folded);
        assert_eq!(cache(".vis/**"), None);
        assert_eq!(cache("node_modules/.cache/vis/**"), None);
    }

    #[test]
    fn an_output_directory_that_is_a_link_is_judged_where_it_leads() {
        let root = scratch("link-guard");
        let cache = root.join("node_modules/.cache/vis");

        fs::create_dir_all(&cache).expect("cache");
        fs::create_dir_all(root.join(".vis")).expect("summary directory");
        fs::create_dir_all(root.join("packages/p")).expect("p");
        fs::create_dir_all(root.join("packages/q/dist")).expect("q");
        std::os::unix::fs::symlink(&cache, root.join("packages/p/to-cache")).expect("link to the cache");
        std::os::unix::fs::symlink("../../.vis", root.join("packages/p/to-summary")).expect("link to .vis");
        std::os::unix::fs::symlink("../q", root.join("packages/p/to-q")).expect("link to another project");

        let one = |output: &str| settle_outputs(&root, &cache, &[run_task("p", "packages/p", &[output])]);
        let two = |output: &str| {
            settle_outputs(&root, &cache, &[run_task("p", "packages/p", &[output]), run_task("q", "packages/q", &[])])
        };

        assert_eq!(one("packages/p/to-cache/**"), None);
        assert_eq!(one("packages/p/to-summary"), None);
        assert_eq!(one("packages/p/to-q/dist/**"), Some(true));
        // Lexically inside `p`, but it leads into `q`.
        assert_eq!(two("packages/p/to-q/dist/**"), None);
        assert_eq!(two("packages/p/dist/**"), Some(true));
    }

    #[test]
    fn an_output_that_became_a_link_into_the_cache_after_the_run_was_settled_is_not_stored() {
        let root = scratch("link-store");
        let cache = root.join("cache");

        fs::create_dir_all(&cache).expect("cache");
        write_file(&cache, "other-entry/secret", "s");
        write_file(&root, "lib/l.js", "l");
        std::os::unix::fs::symlink(&cache, root.join("dist")).expect("link to the cache");

        let outputs = ["dist/**".to_owned(), "lib".to_owned()];

        store_entry(&root, &cache, None, HASH, &outputs, "built\n").expect("stored").wait_for_cleanup();

        // `lib` is stored, what `dist` leads to is not.
        assert_eq!(manifest(&cache), Some(vec!["lib".to_owned()]));
    }

    fn write_file(root: &Path, path: &str, content: &str) {
        let file = root.join(path);

        fs::create_dir_all(file.parent().expect("parent")).expect("parent directory");
        fs::write(file, content).expect("file");
    }

    const HASH: &str = "0bf3560be734757197a4fee351196867";

    fn manifest(cache: &Path) -> Option<Vec<String>> {
        let text = fs::read_to_string(cache.join(HASH).join(OUTPUTS_MANIFEST_FILE)).ok()?;

        serde_json::from_str(&text).ok()
    }

    fn stored(root: &Path, cache: &Path, outputs: &[&str]) {
        let outputs: Vec<String> = outputs.iter().map(|output| (*output).to_owned()).collect();

        store_entry(root, cache, None, HASH, &outputs, "built\n").expect("stored").wait_for_cleanup();
    }

    #[test]
    fn a_task_that_ran_stores_the_files_its_outputs_name_and_they_restore() {
        let root = scratch("store");
        let cache = root.join("cache");

        write_file(&root, "packages/p/dist/a.js", "a");
        write_file(&root, "packages/p/dist/sub/b.js", "b");
        write_file(&root, "packages/p/dist/.hidden", "h");
        write_file(&root, "packages/p/src/x.ts", "x");
        stored(&root, &cache, &["packages/p/dist/**"]);

        assert_eq!(fs::read_to_string(cache.join(HASH).join("code")).expect("code"), "0");
        assert_eq!(fs::read_to_string(cache.join(HASH).join("terminalOutput")).expect("output"), "built\n");
        assert_eq!(
            manifest(&cache),
            Some(vec!["packages/p/dist/a.js".to_owned(), "packages/p/dist/sub/b.js".to_owned()])
        );

        // Restored into a clean tree, the files come back and the dotfile (which `**` skips) does not.
        let other = scratch("store-restore");

        restore_outputs(&other, &cache.join(HASH), RestoreOptions::default()).expect("restored");

        assert_eq!(fs::read_to_string(other.join("packages/p/dist/sub/b.js")).expect("b"), "b");
        assert!(!other.join("packages/p/dist/.hidden").exists());
        assert!(!other.join("packages/p/src").exists());
    }

    #[test]
    fn a_literal_directory_stores_its_empty_files_and_empty_directories_and_a_restore_brings_them_back() {
        let root = scratch("store-empty-items");
        let cache = root.join("cache");

        write_file(&root, "packages/p/dist/a.js", "a");
        write_file(&root, "packages/p/dist/.nojekyll", "");
        write_file(&root, "packages/p/dist/sub/py.typed", "");
        fs::create_dir_all(root.join("packages/p/dist/cache/deeper")).expect("empty directories");
        stored(&root, &cache, &["packages/p/dist"]);

        assert_eq!(manifest(&cache), Some(vec!["packages/p/dist".to_owned()]));

        // A workspace whose `dist` holds a stale file and none of the markers: the swap replaces it whole.
        let other = scratch("store-empty-items-restore");

        write_file(&other, "packages/p/dist/stale.js", "stale");
        restore_outputs(&other, &cache.join(HASH), RestoreOptions::default()).expect("restored");

        let dist = other.join("packages/p/dist");

        assert_eq!(fs::read_to_string(dist.join("a.js")).expect("a"), "a");
        assert_eq!(fs::metadata(dist.join(".nojekyll")).expect(".nojekyll").len(), 0);
        assert_eq!(fs::metadata(dist.join("sub/py.typed")).expect("py.typed").len(), 0);
        assert!(dist.join("cache/deeper").is_dir());
        assert!(!dist.join("stale.js").exists());
    }

    #[test]
    fn a_glob_stores_an_empty_file_it_lists_and_no_empty_directory() {
        let root = scratch("store-empty-glob");
        let cache = root.join("cache");

        write_file(&root, "packages/p/dist/a.js", "a");
        write_file(&root, "packages/p/dist/py.typed", "");
        fs::create_dir_all(root.join("packages/p/dist/hollow")).expect("empty directory");
        stored(&root, &cache, &["packages/p/dist/**"]);

        assert_eq!(
            manifest(&cache),
            Some(vec!["packages/p/dist/a.js".to_owned(), "packages/p/dist/py.typed".to_owned()])
        );

        let other = scratch("store-empty-glob-restore");

        restore_outputs(&other, &cache.join(HASH), RestoreOptions::default()).expect("restored");

        assert_eq!(fs::metadata(other.join("packages/p/dist/py.typed")).expect("py.typed").len(), 0);
        assert!(!other.join("packages/p/dist/hollow").exists());
    }

    #[test]
    fn an_output_the_task_did_not_create_stores_nothing_but_the_entry() {
        let root = scratch("store-missing");
        let cache = root.join("cache");

        stored(&root, &cache, &["packages/p/dist/**", "packages/p/lib", "packages/p/*.js"]);

        let entry = cache.join(HASH);

        assert_eq!(fs::read_to_string(entry.join("code")).expect("code"), "0");
        assert!(entry.join(".commit").exists());
        assert!(!entry.join(OUTPUTS_ARCHIVE_FILE).exists());
        assert!(!entry.join(OUTPUTS_MANIFEST_FILE).exists());
    }

    #[test]
    fn outputs_inside_one_another_and_repeated_spellings_are_stored_once() {
        let root = scratch("store-overlap");
        let cache = root.join("cache");

        write_file(&root, "packages/p/dist/a.js", "a");
        write_file(&root, "packages/p/dist/sub/b.js", "b");
        stored(&root, &cache, &["packages/p/dist/sub", "packages/p/dist", "./packages/p/dist/", "packages/p/dist/"]);

        assert_eq!(manifest(&cache), Some(vec!["packages/p/dist".to_owned()]));

        let other = scratch("store-overlap-restore");

        restore_outputs(&other, &cache.join(HASH), RestoreOptions::default()).expect("restored");

        assert_eq!(fs::read_to_string(other.join("packages/p/dist/sub/b.js")).expect("b"), "b");
        assert_eq!(fs::read_to_string(other.join("packages/p/dist/a.js")).expect("a"), "a");
    }

    #[test]
    fn a_second_store_replaces_the_entry() {
        let root = scratch("store-replace");
        let cache = root.join("cache");

        write_file(&root, "dist/a.js", "one");
        stored(&root, &cache, &["dist/**"]);
        write_file(&root, "dist/a.js", "two");
        stored(&root, &cache, &["dist/**"]);

        let other = scratch("store-replace-restore");

        restore_outputs(&other, &cache.join(HASH), RestoreOptions::default()).expect("restored");

        assert_eq!(fs::read_to_string(other.join("dist/a.js")).expect("a"), "two");
    }

    fn finished(id: &str, code: i64) -> Finished {
        let now = SystemTime::now();

        Finished {
            key: TaskKey {
                id: id.to_owned(),
                target: "build".to_owned(),
                hash: "0".repeat(32),
                keyed: true,
                details: task_runner_core::TaskHashDetails {
                    command: String::new(),
                    nodes: Vec::new(),
                    implicit_deps: None,
                    runtime: None,
                },
                outputs: Vec::new(),
            },
            graph_index: 0,
            status: Status::Failure,
            code,
            terminal_output: String::new(),
            self_modified: Vec::new(),
            restore_skipped: None,
            restore_refused: None,
            cacheable: true,
            kept: false,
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
            failure_error(&[(&finished("p1:build", 3), &output)]),
            "Some tasks failed.\n  p1:build (exit 3):\n    out-line\n    err-line\n    \n"
        );
        assert_eq!(
            failure_error(&[(&finished("p1:build", 143), &[])]),
            "Some tasks failed.\n  p1:build (exit 143):\n    \n"
        );

        let long: Vec<u16> = format!("{}\nend", "z".repeat(2100)).encode_utf16().collect();
        let error = failure_error(&[(&finished("p1:build", 1), &long)]);

        assert!(error.starts_with(&format!(
            "Some tasks failed.\n  p1:build (exit 1):\n    \u{2026}{}\n    end\n",
            "z".repeat(1996)
        )));

        // Two failures, in the order they ended (`p2` then `p4`), as Node printed them.
        let (two, four): (Vec<u16>, Vec<u16>) = ("two\n".encode_utf16().collect(), "four\n".encode_utf16().collect());

        assert_eq!(
            failure_error(&[(&finished("p2:build", 3), &two), (&finished("p4:build", 5), &four)]),
            "Some tasks failed.\n  p2:build (exit 3):\n    two\n    \n  p4:build (exit 5):\n    four\n    \n"
        );
    }
}
