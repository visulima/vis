//! Native `vis run <target>` for a run in which every task is a local cache hit, and for a run whose tasks do not all
//! hit, which runs the ones that miss (`miss.rs`). On a terminal both are drawn by the live view (`live/`), which runs the
//! tasks that miss on ptys.
//!
//! Everything else is Node's. The native attempt reads the workspace, then keys each task and looks its key up in
//! the cache (the tasks side by side, a task's key reading only its own project's files and the global inputs) **before
//! it prints or writes anything**; the first thing that is not a clean hit
//! (a miss, a key it cannot reproduce, an entry that holds outputs for a task that declares none, an expired entry, a
//! stale install, a toolchain pin that is not met, ...) hands the whole invocation to the Node CLI untouched. Only when
//! every task hits does it restore the outputs the entries hold (`restore.rs`, after everything that can still hand the
//! run over has been settled), write `.vis/last-summary.json` and print what the Node static renderer prints for such a
//! run.
//!
//! What the answer covers:
//!
//! * the invocation `run <target>`, followed by `--no-cache` and `--parallel=<n>` (a positive whole number as Node prints
//!   it), each at most once; no other flag or argument. A run of several tasks with either flag is a run of `miss.rs`;
//! * a CI context (`CI` set, stderr and stdout not terminals), with the colour codes and the log grouping
//!   (GitHub Actions, GitLab CI, Buildkite, Azure Pipelines) the Node renderer prints for that environment;
//!   the Node version the summary records is the launcher's `process.version` (`VIS_NODE_VERSION`) when it started
//!   the binary, and otherwise the answer of `node --version` from the Node the run would be handed to;
//! * the same run outside CI (neither `CI` nor `CONTINUOUS_INTEGRATION` set) when both streams are pipes and the project
//!   has a config (see below), where Node prints the same lines (with no config it prints a notice first); not on Windows;
//! * fewer than 1000 project directories and fewer than 1000 tasks (a bigger one is Node's before its files are read);
//! * a pnpm workspace of script-only JS projects (`targets::script_targets`), no `vis.config` or a literal one in the
//!   root that sets only keys that cannot change such a run (`vis_config::INERT_RUN_KEYS`; not on Windows), a `tasks` block
//!   whose `dependsOn` is in a form this module reads (`run_edges`: the tasks then wait for each other, `schedule.rs`; the view draws them
//!   too, a task that waits for a failed one is skipped and never spawned), default inputs, no `cache: false`, and no outputs except the plain strings a `tasks` block of that
//!   config declares (`vis_config::RunConfig::Outputs`): the outputs are part of the task key, a hit restores them
//!   (`restore.rs`) and a task that runs stores the files they list (`miss.rs`, for the forms
//!   `task_runner_core::outputs_form` accepts; a glob also needs a Node whose `fs.glob` the binary follows);
//! * a workspace whose startup preflights print nothing: no toolchain pin, or one that every pinned tool meets
//!   (`toolchain.rs`), a lockfile that is fresh against `node_modules`, no legacy task-runner directory, no run
//!   history.
//!
//! Output order: Node prints the lines of tasks that run side by side in the order they happen to finish.
//! For a run of hits this module prints them in a fixed order (project order, three tasks in flight like the default
//! `--parallel`). The set of lines is the same; the order of the interleaved lines may differ. A run of `miss.rs`
//! prints each line when its task starts or ends.

use std::collections::HashMap;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::exit;
use std::time::{Duration, Instant, SystemTime};

use rayon::prelude::*;
#[cfg(unix)]
use task_runner_core::CacheEntry;
use task_runner_core::{
    build_configured_graph, lookup_entry, lookup_entry_with_outputs, run_graph_from_configured, Assumptions,
    CacheLookup, ConfigProject, DependsOn, DependsOnEntry, InferenceState, OutputEntry, RunProject, RunTask, Seeds,
    TaskConfig, TaskKey, TaskKeyer,
};
#[cfg(unix)]
use task_runner_core::{OUTPUTS_ARCHIVE_FILE, OUTPUTS_MANIFEST_FILE};

use crate::clap_tree::{self, Outcome};
use crate::process::reason;

use crate::collation::{collate, root_collation};
use crate::graph::project_graph_vetted_with_manifests;
use crate::targets::{script_targets_below, Targets};
use crate::text::is_ascii_graphic;
use crate::toolchain::{self, Versions};
use crate::vis_config::DeclaredOutputs;
use depth::ProjectDepths;

#[cfg(unix)]
pub(crate) mod child_env;
mod depth;
mod duration;
#[cfg(unix)]
mod live;
#[cfg(unix)]
mod miss;
#[cfg(unix)]
mod notices;
#[cfg(unix)]
mod output;
#[cfg(unix)]
mod post_command;
mod preflight;
mod render;
mod restore;
mod schedule;
#[cfg(unix)]
mod script_shell;
mod summary_json;
mod wrap;

#[cfg(test)]
use preflight::is_cerebro_variable;
use preflight::{
    decline, declined_reason, gates, lockfile_is_fresh, make_service_registry, node_version_text, nothing_to_sweep,
    Gates,
};
use render::{layout_fits, Look};
use restore::Restores;

/// Threads the workspace read, the keys and the lookups share. They are made of small file system calls that stop
/// scaling past a few threads (a 200-project workspace is answered faster on 4 threads than on 10, where the extra
/// threads wait on the file system or land on slow cores), so a many-core machine does not get more.
const MAX_THREADS: usize = 4;

/// A run of this many tasks or more is Node's: the summary line and the counts change layout.
const MAX_TASKS: usize = 1000;

/// The largest `--parallel` taken: a count Node prints as plain digits, far above any machine.
const MAX_SLOTS: usize = 100_000;

/// What `vis run` was asked for.
#[derive(Debug, PartialEq, Eq)]
struct Invocation<'a> {
    target: &'a str,
    /// `--no-cache`: the lookup is skipped, the entry is still written.
    no_cache: bool,
    /// `--parallel=<n>`.
    slots: Option<usize>,
    /// `--output-style=<style>` on a terminal run: whether the exit summary leaves the tasks' output out (`quiet`, in any case) or
    /// repeats it (any other value); the flag wins over `run.quietOnSuccess`.
    output_style: Option<bool>,
}

impl Invocation<'_> {
    fn has_flags(&self) -> bool {
        self.no_cache || self.slots.is_some()
    }
}

/// `<n>` of `--parallel=<n>` when it is a whole number from 1 to [`MAX_SLOTS`] written the way `String(n)` writes it
/// (no sign, no leading zero, no exponent); Node takes any number there, and the others stay its.
fn parse_slots(text: &str) -> Option<usize> {
    if text.is_empty() || text.starts_with('0') || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    text.parse().ok().filter(|slots| (1..=MAX_SLOTS).contains(slots))
}

/// Whether the arguments are `run <target>` with a plain target, followed by `--no-cache` and `--parallel=<n>`, each
/// at most once, in any order. They are read with the tree `manifest.json` describes (see [`crate::clap_tree`]): `run`
/// takes a positional, so a token the tree does not know (an unknown option, a second word) is Node's handler's, and so
/// is every declared option this module does not reproduce (`--filter`, `--cache`, a global option), a `--` (the
/// words after it are the task's) and a shape the two parsers read differently.
fn parse(args: &[String]) -> Option<Invocation<'_>> {
    let [command, tokens @ ..] = args else { return None };
    let target = tokens.first()?;

    // The target stands first: an option before it is a shape Node's parser reads in its own way.
    if command != "run" || !is_target_word(target) || tokens.iter().any(|token| token == "--") {
        return None;
    }

    let Outcome::Parsed(found) = clap_tree::parse(&["run"], tokens) else { return None };

    if !found.passed().iter().all(|id| matches!(*id, "no-cache" | "output-style" | "parallel" | "positional:target"))
        || found.positionals("target") != [target.as_str()]
    {
        return None;
    }

    // Only the two flags, spelled out and given once: a flag and its `--no-` twin override each other in the tree (the
    // last one wins), which Node refuses; `--parallel 2` and a repeated `--no-cache` (an array in Node) are not read here.
    let given = |prefix: &str| tokens[1..].iter().filter(|token| token.starts_with(prefix)).count();
    let no_cache = found.flag("no-cache");
    let slots = found.value("parallel");

    let style = found.value("output-style");

    if !tokens[1..]
        .iter()
        .all(|token| token == "--no-cache" || token.starts_with("--parallel=") || token.starts_with("--output-style="))
        || given("--no-cache") != usize::from(no_cache)
        || given("--parallel") != usize::from(slots.is_some())
        || given("--output-style") != usize::from(style.is_some())
    {
        return None;
    }

    // A style Node reads as a string and compares in lower case; one with a character the ASCII fold does not cover is its own.
    let output_style = match style {
        Some(text) if !text.is_empty() && is_ascii_graphic(text) => Some(text.eq_ignore_ascii_case("quiet")),
        Some(_) => return None,
        None => None,
    };

    Some(Invocation {
        target,
        no_cache,
        slots: match slots {
            Some(text) => Some(parse_slots(text)?),
            None => None,
        },
        output_style,
    })
}

/// A name that renders on one line and needs no escaping: printable ASCII, no space, not a flag.
fn is_target_word(text: &str) -> bool {
    !text.starts_with('-') && !text.is_empty() && is_ascii_graphic(text)
}

/// How a task of the run ended. Only a run of hits is answered off unix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(unix), allow(dead_code))]
enum Status {
    /// Its entry was in the cache.
    Hit,
    /// It ran and exited 0 (or was interrupted, which Node reports the same way).
    Success,
    /// It ran and exited with another code.
    Failure,
    /// A signal stopped the run before it started.
    Skipped,
    /// A task it depends on failed, so it never started: the run prints its end line and records it, and the footer does
    /// not list it.
    Blocked,
}

/// One task of the run as it ended: a hit with the times its lookup took, or a task that ran.
struct Finished {
    key: TaskKey,
    /// Position of the task in the task graph (project order).
    graph_index: usize,
    status: Status,
    /// The exit code: the stored one of a hit, the child's of a task that ran.
    code: i64,
    terminal_output: String,
    /// The inputs a task that ran changed while it ran, in the order of its key; its entry was not written.
    self_modified: Vec<String>,
    /// Why a task that hit the cache ran instead: its cached outputs could not be restored for want of a lock. Its entry
    /// was not written.
    restore_skipped: Option<String>,
    /// Why a task that hit the cache had its outputs left as they were: the restore was refused because a link above an
    /// output leaves the workspace. The hit is replayed all the same.
    restore_refused: Option<String>,
    /// Whether the task could have been cached (`task.cache !== false`). A task the terminal run executes is not: the
    /// executor turns the cache off for a task on a pty after the lookup, so its entry is never written.
    cacheable: bool,
    started: SystemTime,
    ended: SystemTime,
    milliseconds: u64,
}

/// The whole answer of a run of hits, built before anything is printed or written; for a task that runs, the parts
/// it prints as it goes.
struct Answer {
    look: Look,
    tasks: Vec<Finished>,
    target: String,
    started: SystemTime,
    ended: SystemTime,
    milliseconds: u64,
    arch: &'static str,
    platform: &'static str,
    node_version: String,
    /// The ids each task depends on, by graph index, in the order the graph lists them (an edge listed twice is listed
    /// twice); empty where no task depends on another.
    dependencies: Vec<Vec<String>>,
    /// For a run of hits: how many tasks start at first, and after each end, in the order [`Answer::tasks`] lists them.
    /// Empty for three at first and one after each end, the order of tasks that depend on nothing.
    batches: Vec<usize>,
}

/// Whether the order Node prints this run in is the order this module prints it in. Node starts tasks that do not
/// depend on each other by `id.localeCompare` and lists them in the order it finds the project directories, which is
/// the project order this module holds (the discovery reads each directory in the order Node's `readdir` gives it). The
/// two agree when the task ids are already in root-collation order along that project order; anything else stays
/// Node's. `ids` is the task ids in project order.
fn print_order_matches_node(ids: &[&str]) -> bool {
    root_collation() && ids.windows(2).all(|pair| collate(pair[0], pair[1]).is_lt())
}

/// Whether no project of the workspace depends on another (a peer dependency counts, as it does in Node's graph). The
/// gates have read the root's `vis.config` and found none of its keys can change the project set.
fn projects_are_independent(root: &Path) -> bool {
    project_graph_vetted_with_manifests(root, &[])
        .is_some_and(|(graph, _)| graph.projects.values().all(|project| project.edges.is_empty()))
}

/// Sets the size of the thread pool the parallel parts below run on. The first call wins; a pool that already exists
/// (an earlier call, or `RAYON_NUM_THREADS` read by a library) is left as it is.
///
/// On a terminal the workers block the signals the live view handles, so that a signal is always delivered to the thread
/// that draws: its handler leaves the alternate screen, and a worker running it while the main thread was in the middle of
/// a write would put the rest of that frame on the normal screen.
fn size_thread_pool(on_terminal: bool) {
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get).min(MAX_THREADS);
    let builder = rayon::ThreadPoolBuilder::new().num_threads(threads);

    #[cfg(unix)]
    let builder = if on_terminal {
        builder.start_handler(|_| {
            // SAFETY: a signal set filled and applied to this thread only.
            unsafe {
                let mut set: libc::sigset_t = std::mem::zeroed();

                libc::sigemptyset(&mut set);

                for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT, libc::SIGWINCH, libc::SIGCONT]
                {
                    libc::sigaddset(&mut set, signal);
                }

                libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
            }
        })
    } else {
        builder
    };
    #[cfg(not(unix))]
    let _ = on_terminal;

    let _ = builder.build_global();
}

/// The key of every task, in project order. A task is keyed once the tasks it depends on are, so the tasks of a layer of
/// the graph are keyed side by side. `None` for a key that cannot be reproduced.
pub(super) fn keys_in_order(keyer: &TaskKeyer) -> Option<Vec<TaskKey>> {
    let mut hashes: HashMap<String, String> = HashMap::new();
    let mut keys: Vec<Option<TaskKey>> = vec![None; keyer.tasks().len()];

    for layer in keyer.layers() {
        let keyed: Vec<(usize, TaskKey)> = layer
            .into_par_iter()
            .map(|index| keyer.key_with(index, &hashes).ok().map(|key| (index, key)))
            .collect::<Option<_>>()?;

        for (index, key) in keyed {
            hashes.insert(key.id.clone(), key.hash.clone());
            keys[index] = Some(key);
        }
    }

    keys.into_iter().collect()
}

/// The hash of every task, in project order (see [`keys_in_order`]).
fn keys_of(keyer: &TaskKeyer) -> Option<Vec<String>> {
    Some(keys_in_order(keyer)?.into_iter().map(|key| key.hash).collect())
}

/// Keys each task and looks its key up, in project order in the result. A task's key reads its own project's files, the
/// global inputs and the keys of the tasks it depends on, which are the declared keys: nothing has run, so no file has
/// changed since the keys were made. The tasks of a layer of the graph are worked on side by side and the first one that
/// is not a clean hit stops the rest, which is `None`. Nothing is printed or written before every task has hit.
fn look_up_all(keyer: &TaskKeyer, cache: &Path) -> Option<Vec<Finished>> {
    let mut hashes: HashMap<String, String> = HashMap::new();
    let mut found: Vec<Option<Finished>> = (0..keyer.tasks().len()).map(|_| None).collect();

    for layer in keyer.layers() {
        let hits: Vec<Finished> = layer
            .into_par_iter()
            .map(|graph_index| {
                let key = keyer.key_with(graph_index, &hashes).ok()?;
                let lookup_started = SystemTime::now();
                let lookup_clock = Instant::now();
                // An entry that holds outputs is a hit for a task that declares some; for any other it is not Node's
                // plain replay, and the run is Node's.
                let found = if keyer.tasks()[graph_index].outputs.is_empty() {
                    lookup_entry(cache, &key.hash)
                } else {
                    lookup_entry_with_outputs(cache, &key.hash)
                };
                let CacheLookup::Hit(entry) = found.ok()? else { return None };

                // A stored failure is a hit with exit 0 in Node; that is not reproduced.
                if entry.code != 0 {
                    return None;
                }

                Some(Finished {
                    key,
                    graph_index,
                    status: Status::Hit,
                    code: entry.code,
                    terminal_output: entry.terminal_output,
                    self_modified: Vec::new(),
                    restore_skipped: None,
                    restore_refused: None,
                    cacheable: true,
                    started: lookup_started,
                    ended: SystemTime::now(),
                    milliseconds: lookup_clock.elapsed().as_millis() as u64,
                })
            })
            .collect::<Option<_>>()?;

        for hit in hits {
            hashes.insert(hit.key.id.clone(), hit.key.hash.clone());

            let index = hit.graph_index;

            found[index] = Some(hit);
        }
    }

    found.into_iter().collect()
}

/// The ids each task depends on, by task: what the summary lists.
fn graph_ids(tasks: &[RunTask]) -> Vec<Vec<String>> {
    tasks.iter().map(|task| task.dependencies.clone()).collect()
}

/// Gives the tasks, in project order, the lookup times in the order the lookups began: the lookups ran side by side,
/// and the summary lists tasks by start time.
/// Gives the tasks, in project order, the lookup times of the order the lookups ran in: `rank[graph_index]` is where each task
/// comes in it. The rows of the view stay in project order; the summary file lists the tasks by these times.
fn give_times_by_rank(hits: &mut [Finished], rank: &[usize]) {
    let mut times: Vec<(SystemTime, SystemTime, u64)> =
        hits.iter().map(|hit| (hit.started, hit.ended, hit.milliseconds)).collect();

    times.sort_by_key(|time| time.0);

    for hit in hits.iter_mut() {
        (hit.started, hit.ended, hit.milliseconds) = times[rank[hit.graph_index]];
    }
}

fn sort_times(hits: &mut [Finished]) {
    let mut times: Vec<(SystemTime, SystemTime, u64)> =
        hits.iter().map(|hit| (hit.started, hit.ended, hit.milliseconds)).collect();

    times.sort_by_key(|time| time.0);

    for (hit, (started, ended, milliseconds)) in hits.iter_mut().zip(times) {
        (hit.started, hit.ended, hit.milliseconds) = (started, ended, milliseconds);
    }
}

/// The declared output `output` of the project `name` in the directory `directory`, as Node expands it
/// (`{projectRoot}` and `{projectName}`, plain text replacement). `None` when the result still holds a token, which
/// Node would replace again where it expands the outputs a second time.
fn expand_output(output: &str, directory: &str, name: &str) -> Option<String> {
    let expanded = output.replace("{projectRoot}", directory).replace("{projectName}", name);

    (!expanded.contains("{projectRoot}") && !expanded.contains("{projectName}")).then_some(expanded)
}

/// One run project for each project of the workspace, `None` when one of them is not a plain script project. A project
/// that has the target carries the outputs `declared` for it, expanded, and, when the target depends on the same target
/// of the projects a project depends on, the `edges` of the project graph.
fn projects(
    root: &Path,
    target: &str,
    declared: Option<&DeclaredOutputs>,
    edges: Option<&ProjectDepths>,
) -> Option<Vec<RunProject>> {
    // A run of `MAX_TASKS` tasks is Node's, so a workspace with that many projects is too, before its manifests are read.
    let Targets::Native(workspace) = script_targets_below(root, MAX_TASKS) else { return None };
    let mut projects = Vec::new();

    for project in workspace {
        if !is_target_word(&project.name) {
            return None;
        }

        let script = project.targets.get(target).cloned();
        let outputs = match (&script, declared.and_then(|declared| declared.get(target))) {
            (Some(_), Some(outputs)) => outputs
                .iter()
                .map(|output| expand_output(output, &project.directory, &project.name))
                .collect::<Option<Vec<_>>>()?,
            _ => Vec::new(),
        };

        projects.push(RunProject {
            dependencies: edges.map(|edges| edges.dependencies_of(&project.name)).unwrap_or_default(),
            name: project.name,
            root: project.directory,
            script,
            outputs,
            ..Default::default()
        });
    }

    Some(projects)
}

/// What the config says the run target waits for, in the shapes this module answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RunEdges {
    /// No `dependsOn`: no task waits for another.
    Nothing,
    /// `"^<target>"` or `{ target: "<target>", dependencies: true }` and nothing else: each task waits for the same target
    /// of the projects its project depends on.
    SameTarget,
    /// Any other mix of `"<target>"` (the same project), `"^<target>"`, `{ target, dependencies }` and `{ target, projects }`
    /// entries, on the run target and on the targets it reaches: the task graph the config builds.
    Config,
}

/// What the config says the run target depends on, in the shapes this module answers: every form of `dependsOn` the parser
/// reads (the graph refuses a selector that matches no project, a cycle and anything else Node warns about).
fn run_edges(config: &TaskConfig, target: &str) -> RunEdges {
    let entries = config
        .defaults
        .iter()
        .find(|(name, _)| name == target)
        .and_then(|(_, defaults)| defaults.depends_on.as_deref());

    match entries {
        None | Some([]) => RunEdges::Nothing,
        Some([DependsOnEntry::Dependencies(name)]) if name == target => RunEdges::SameTarget,
        Some(_) => RunEdges::Config,
    }
}

/// The keyer of the task graph the config builds for `target`: every task the run reaches, with its own target, command,
/// outputs and edges, in the order Node first visits them. `None` for a graph the run does not answer (a cycle, a warning,
/// a task the keyer cannot answer for), which is Node's.
fn configured_keyer(root: &Path, target: &str, config: &TaskConfig, depths: &ProjectDepths) -> Option<TaskKeyer> {
    let Targets::Native(workspace) = script_targets_below(root, MAX_TASKS) else { return None };
    let projects: Vec<ConfigProject> = workspace
        .into_iter()
        .map(|project| {
            is_target_word(&project.name).then(|| ConfigProject {
                dependencies: depths.dependencies_of(&project.name),
                name: project.name,
                root: project.directory,
                scripts: project.targets.into_iter().collect(),
            })
        })
        .collect::<Option<_>>()?;
    // The workspace is script-only (no `project.json`, no overlay, nothing inferred): `script_targets_below` answered for it.
    let checked = Assumptions { inference: InferenceState::NothingToInfer, no_project_files: true };
    let graph = build_configured_graph(&projects, config, Seeds::Target(target), checked).ok()?;

    let mut graph = run_graph_from_configured(&graph, target).ok()?;

    // The tasks of the target the run asked for are built by the run command, which only replaces the tokens of an output;
    // the tasks it reaches are rooted at their project first (`getTaskOutputs`), as the graph builder has done for all.
    for task in graph.tasks.iter_mut().filter(|task| task.target == target) {
        let declared =
            config.defaults.iter().find(|(name, _)| name == target).and_then(|(_, defaults)| defaults.outputs.as_ref());

        task.outputs = match declared {
            None => Vec::new(),
            Some(entries) => entries
                .iter()
                .map(|entry| match entry {
                    OutputEntry::Pattern(pattern) => expand_output(pattern, &task.root, &task.project),
                    OutputEntry::Auto => None,
                })
                .collect::<Option<_>>()?,
        };
    }

    TaskKeyer::from_graph(root.to_str()?, target, graph).ok()
}

/// Whether restoring the outputs of `task` can leave alone the key of any other task of its project: an output inside a
/// hidden path, or inside a directory the key's file walk skips (`dist`, `coverage`, `node_modules`, `.cache`, `.git`),
/// cannot change one. Anything else (a glob at the project root, a source directory, a `.` or `..` segment) can, and so can
/// a file or a link that only has the name of a skipped directory: the walk skips directories only. A run of hits keys every
/// task before it restores anything, where Node keys a task once the tasks started before it have ended and restored.
fn restore_leaves_keys_alone(root: &Path, task: &RunTask) -> bool {
    const SKIPPED: [&str; 5] = ["node_modules", ".git", "dist", "coverage", ".cache"];

    task.outputs.iter().all(|output| {
        let Some(below) = output.strip_prefix(&format!("{}/", task.root)) else { return false };
        let mut path = root.join(&task.root);

        for segment in below.split('/') {
            if segment.is_empty()
                || matches!(segment, "." | "..")
                || segment.contains(['*', '?', '[', '{', '(', '!', '\\'])
            {
                return false;
            }

            path.push(segment);

            if segment.starts_with('.') {
                return true;
            }

            if SKIPPED.contains(&segment) {
                return fs::symlink_metadata(&path).map_or(true, |found| found.is_dir());
            }
        }

        false
    })
}

/// Where the Node version of the summary comes from.
enum NodeVersion {
    /// `process.version` of the launcher that started the binary.
    Launcher(String),
    /// A start without the launcher asks the Node it would delegate to, with this command.
    Probe(PathBuf),
}

impl NodeVersion {
    fn launcher(&self) -> Option<&str> {
        match self {
            Self::Launcher(version) => Some(version),
            Self::Probe(_) => None,
        }
    }

    fn probe(&self) -> Option<&Path> {
        match self {
            Self::Launcher(_) => None,
            Self::Probe(command) => Some(command),
        }
    }
}

/// What the questions asked after the hits settled.
struct Probed {
    node_version: String,
    /// When the questions began, which is where the run ends.
    started: SystemTime,
    /// How long they took, which is not part of the run's duration.
    took: Duration,
}

/// Asks the pinned tools (and Node, for the summary) for their versions, which costs a process each, so it waits
/// until every task has hit (or, for a task that misses, until just before it starts); they are asked at the same time. Node asks before it starts the clock of the run, so the
/// time this takes is not part of the run's duration. Then checks that asking changed nothing the hits depended on.
fn probe_and_recheck(gates: &Gates, keyer: &TaskKeyer, hits: Option<&[Finished]>) -> Option<Probed> {
    let clock = Instant::now();
    let started = SystemTime::now();
    let pin_binaries = gates.pins.binaries()?;
    let node = match &gates.launcher_version {
        Some(version) => NodeVersion::Launcher(version.clone()),
        None => NodeVersion::Probe(toolchain::resolve_command(&crate::process::node_program().to_string_lossy())?),
    };
    let mut versions = Versions::with_launcher_node(env::var("VIS_NODE").ok().as_deref(), node.launcher());
    let wanted: Vec<PathBuf> = pin_binaries.iter().cloned().chain(node.probe().map(Path::to_path_buf)).collect();

    versions.fetch(&wanted);

    if !gates.pins.are_met(&pin_binaries, &mut versions) {
        return None;
    }

    // Node asks the pinned tools before it reads the lockfile and keys the tasks, and a tool may change files while
    // it answers (a pnpm that manages its own version records the pin in the lockfile the first time). The same
    // question here comes after the lookups, so the lockfile and the keys are checked again, and a run whose
    // answer moved them is Node's. Any executable asked after the hits can do that, the Node of a start without the
    // launcher included (a wrapper or a version manager's shim), so this does not depend on a pin.
    if !gates.pins.is_empty() || node.probe().is_some() {
        let again = keyer.refreshed().ok()?;
        let keys = keys_of(&again)?;

        // A run that keys nothing (long-lived tasks are never looked up) has only the lockfile to check.
        if !lockfile_is_fresh(&gates.root)
            || hits.is_some_and(|hits| {
                keys.len() != hits.len() || hits.iter().any(|hit| keys[hit.graph_index] != hit.key.hash)
            })
        {
            return None;
        }
    }

    let node_version = match node {
        NodeVersion::Launcher(version) => version,
        NodeVersion::Probe(command) => node_version_text(versions.output(&command)?.strip_suffix('\n')?)?,
    };

    Some(Probed { node_version, started, took: clock.elapsed() })
}

/// What the native path does with the run.
enum Decision {
    /// Every task hit: the whole answer, printed and written at once, the service registry to make, and the outputs to
    /// restore before it is written.
    Hit(Answer, Option<PathBuf>, Box<Restores>),
    /// Not every task hits, or a flag asks for a run: the tasks that miss run.
    #[cfg(unix)]
    Miss(Box<miss::Plan>),
    /// Every task hit and the run is on a terminal: the live view (`live.rs`) draws it, then the summary is written.
    #[cfg(unix)]
    View(Answer, Option<PathBuf>, Box<live::Plan>),
    /// Tasks that miss and the run is on a terminal: the live view runs them on ptys.
    #[cfg(unix)]
    Live(Box<live::Plan>),
}

/// The command the refresh of the upgrade cache runs as (`vis __upgrade-refresh`), which `main` hands to [`refresh_upgrade_cache`]
/// before anything else. It is no command of the CLI: nothing lists it, and a person has no reason to run it.
#[cfg(unix)]
pub(crate) const UPGRADE_REFRESH_COMMAND: &str = notices::upgrade::REFRESH_COMMAND;

/// Asks the registry for the latest version and writes the upgrade cache (see `notices/upgrade.rs`); ends the process.
#[cfg(unix)]
pub(crate) fn refresh_upgrade_cache() -> ! {
    notices::upgrade::run_refresh()
}

/// Reads the workspace, keys every task, and looks every key up. `None` means "Node answers".
fn attempt(args: &[String]) -> Option<Decision> {
    let started = SystemTime::now();
    let clock = Instant::now();
    let invocation = parse(args)?;
    let target = invocation.target.to_owned();

    // A flag has not been compared with Node on Windows.
    if cfg!(windows) && invocation.has_flags() {
        return None;
    }

    let gates = gates(args)?;

    // The output style of a run without a terminal is the static renderer's, which is Node's.
    if invocation.output_style.is_some() && gates.terminal.is_none() {
        return None;
    }

    #[cfg(unix)]
    let settings = crate::vis_config::LiveSettings {
        quiet_on_success: invocation.output_style.unwrap_or(gates.live.quiet_on_success),
        ..gates.live
    };

    // The view of a run that takes a flag is a later slice.
    if gates.terminal.is_some() && invocation.has_flags() {
        return decline(reason::RUN_TERMINAL_RUN);
    }

    // What follows the view when it ends the run (the notices Node prints after a command): remembered now, started later.
    #[cfg(unix)]
    if gates.terminal.is_some() {
        post_command::arm(args, &gates.live);
    }

    size_thread_pool(gates.terminal.is_some());

    // The config's `dependsOn` for the target, in the shapes this module answers. The view draws tasks that wait for each other
    // (a task starts after the tasks it waits for ended, one that waits for a failed task is skipped); a target made of long-lived
    // tasks that wait for others is Node's.
    let edges = run_edges(&gates.depends_on, &target);

    #[cfg(unix)]
    if edges != RunEdges::Nothing && gates.terminal.is_some() && gates.persistent.contains(&target) {
        return decline(reason::RUN_TERMINAL_DEPENDENCIES);
    }

    // Node starts the tasks of a deeper project first (`depth.rs`); `None` is a project graph that is not read. A target
    // whose tasks wait for others needs the project graph for its edges as well, so it is read first.
    let early = (edges != RunEdges::Nothing).then(|| ProjectDepths::read(&gates.root));

    if early.as_ref().is_some_and(Option::is_none) {
        return decline(reason::RUN_MISS_DEPENDENCIES);
    }

    let early_depths = early.as_ref().and_then(Option::as_ref);
    let (projects, keyer) = if edges == RunEdges::Config {
        let Some(keyer) = configured_keyer(&gates.root, &target, &gates.depends_on, early_depths?) else {
            return decline(reason::RUN_TASK_GRAPH);
        };

        (Vec::new(), keyer)
    } else {
        let projects = projects(&gates.root, &target, gates.declared.as_ref(), early_depths)?;
        let depends_on =
            if edges == RunEdges::SameTarget { DependsOn::DependenciesSameTarget } else { DependsOn::Nothing };
        let keyer = TaskKeyer::with_depends_on(gates.root.to_str()?, &target, &projects, depends_on).ok()?;

        (projects, keyer)
    };
    let ids: Vec<&str> = keyer.tasks().iter().map(|task| task.id.as_str()).collect();
    let run_tasks: Vec<&RunTask> = keyer.tasks().iter().filter(|task| task.target == target).collect();

    // What the answer could not print is known before a file is read.
    if !ids.iter().all(|id| is_target_word(id)) || !layout_fits(&target, &ids, run_tasks.len(), &run_tasks[0].project) {
        return None;
    }

    let depths = match early {
        Some(depths) => depths,
        None if ids.len() > 1 => ProjectDepths::read(&gates.root),
        None => Some(ProjectDepths::default()),
    };
    let Some(graph) = schedule::Graph::new(keyer.tasks()) else { return decline(reason::RUN_MISS_DEPENDENCIES) };

    // On Windows Node starts the tasks of a project that depends on others first, which this module does not read, so
    // a workspace whose projects depend on each other is Node's; it starts the others by id, so their ids must also
    // be in collation order along the project order (see `print_order_matches_node`).
    if cfg!(windows) && (!print_order_matches_node(&ids) || !projects_are_independent(&gates.root)) {
        return None;
    }

    // A target the config makes persistent is a run of long-lived tasks on a terminal: nothing of it is keyed or looked up.
    #[cfg(unix)]
    if gates.terminal.is_some() && gates.persistent.contains(&target) {
        return plan_persistent(&gates, &target, &settings, &projects, &keyer, started, clock);
    }

    // A run of hits prints its lines in a fixed order (see the module documentation), which is only Node's order for one
    // task or the default three in flight; `--no-cache` skips the lookup altogether.
    let answers_hits = !invocation.no_cache && (ids.len() == 1 || invocation.slots.is_none());
    let hits = if answers_hits && gates.cache.is_dir() { look_up_all(&keyer, &gates.cache) } else { None };
    let Some(mut hits) = hits else {
        if gates.terminal.is_some() {
            #[cfg(unix)]
            {
                // The order Node starts the tasks in needs the depth of every project (deeper ones first, what waits for a task after it).
                let Some(depths) = depths.as_ref() else { return decline(reason::RUN_MISS_DEPENDENCIES) };

                return plan_live(&gates, &invocation, &settings, &projects, &keyer, depths, (started, clock));
            }
            #[cfg(not(unix))]
            return decline(reason::RUN_TERMINAL_RUN);
        }

        return plan_run(&gates, &invocation, &projects, &keyer, depths.as_ref(), started, clock);
    };

    // A run of hits keys every task before it restores anything, where Node keys a task once the tasks started before it
    // have ended and restored: when a project has several tasks, one of them restoring into files another's key reads changes
    // that key. Nothing has been printed or written yet.
    let mut per_project: HashMap<&str, Vec<&RunTask>> = HashMap::new();

    for task in keyer.tasks() {
        per_project.entry(task.project.as_str()).or_default().push(task);
    }

    if per_project.values().any(|tasks| {
        tasks.len() > 1
            && tasks.iter().any(|task| !task.outputs.is_empty() && !restore_leaves_keys_alone(&gates.root, task))
    }) {
        return decline(reason::RUN_OUTPUTS_RESTORE);
    }

    // Node starts the tasks of a deeper project first, then by id, and prints the run in that order. The view draws the
    // order of tasks that depend on nothing only, in project order. Nothing has been printed or written yet; on Windows
    // the workspaces whose projects depend on each other were handed over above.
    let mut batches = Vec::new();

    // The view lists its rows in task order; the order of the lookups is the order of the summary file, which goes by start time.
    let mut ranked = false;

    if hits.len() > 1 {
        let Some(depths) = depths.as_ref() else { return decline(reason::RUN_HIT_DEPENDENCIES) };
        let depth: Vec<usize> = keyer.tasks().iter().map(|task| depths.of(&task.project)).collect();

        match depth::start_order(&ids, &depth, &graph.dependent_counts()) {
            Some(order) => {
                // Where each task comes in the order the lookups ran (which is also the order they started).
                let mut position = vec![0; order.len()];

                if graph.is_flat() {
                    for (at, index) in order.into_iter().enumerate() {
                        position[index] = at;
                    }
                } else {
                    let (sequence, listed) = graph.hit_schedule(&order, invocation.slots.unwrap_or(3));

                    for (at, index) in sequence.into_iter().enumerate() {
                        position[index] = at;
                    }

                    batches = listed;
                }

                if gates.terminal.is_none() {
                    hits.sort_by_key(|hit| position[hit.graph_index]);
                } else {
                    give_times_by_rank(&mut hits, &position);

                    ranked = true;
                }
            }
            // Where the collation is not the root one, or two ids compare equal, a run of hits has always been listed in
            // project order (which is Node's order for tasks that depend on nothing, compared as a set); deeper
            // projects first, or after the tasks they wait for, is an order this module cannot tell there.
            None if !depths.is_flat() || !graph.is_flat() => return decline(reason::RUN_HIT_DEPENDENCIES),
            None => {}
        }
    }

    if !ranked {
        sort_times(&mut hits);
    }

    if !nothing_to_sweep(&gates.cache) {
        return None;
    }

    let probed = probe_and_recheck(&gates, &keyer, Some(&hits))?;

    // The run ends where the questions began, which is after every task on this one timeline; a wall clock that was
    // set back in between must not put the end before a task's own end.
    let ended = hits.iter().map(|hit| hit.ended).fold(probed.started, SystemTime::max);
    let answer = Answer {
        look: gates.look,
        tasks: hits,
        target,
        started,
        ended,
        milliseconds: clock.elapsed().saturating_sub(probed.took).as_millis() as u64,
        arch: gates.arch,
        platform: gates.platform,
        node_version: probed.node_version,
        dependencies: graph_ids(keyer.tasks()),
        batches,
    };

    // The view prints the times it measured whatever they are; the static renderer's lines fit only below a second.
    if gates.terminal.is_none() && !answer.fits() {
        return None;
    }

    // The view restores nothing: an entry that holds outputs is Node's, settled before `Restores::plan` takes the locks of
    // the restores (which creates their directory).
    #[cfg(unix)]
    if gates.terminal.is_some()
        && answer.tasks.iter().any(|task| {
            let entry = gates.cache.join(&task.key.hash);

            entry.join(OUTPUTS_ARCHIVE_FILE).exists() || entry.join(OUTPUTS_MANIFEST_FILE).exists()
        })
    {
        return decline(reason::RUN_TERMINAL_RUN);
    }

    // The view of a run of hits can run its tasks again (`r`), and then it is a run that executes tasks that cannot be handed to
    // Node: everything such a run needs is settled now, before anything is written (a workspace whose tasks the binary could
    // not start is Node's from the first key).
    #[cfg(unix)]
    let rerun = if gates.terminal.is_some() {
        miss::settle_late_restores(keyer.tasks())?;

        Some(miss::prepare(&gates, &keyer, None, false, depths.as_ref()?)?)
    } else {
        None
    };

    // The restores pair each hit with its task by position, and the hits are listed in the order Node starts them in.
    let listed: Vec<RunTask> = answer.tasks.iter().map(|task| keyer.tasks()[task.graph_index].clone()).collect();
    let restores = Restores::plan(&gates, &listed, &answer.tasks)?;

    #[cfg(unix)]
    if let (Some(terminal), Some(rerun)) = (&gates.terminal, rerun) {
        let directories = project_directories(&gates.root, &projects)?;
        let directories: Vec<&str> = directories.iter().map(String::as_str).collect();
        let plan = live::plan(&gates.root, terminal, &answer, &directories, &settings)?;
        let plan = plan.with_rerun(miss::rerun_plan(&gates, &projects, &keyer, rerun, &answer));

        return Some(Decision::View(answer, gates.services, Box::new(plan)));
    }

    Some(Decision::Hit(answer, gates.services, Box::new(restores)))
}

/// Keys every task and looks its key up, in project order: the entry of a task that hits, `None` for one that misses
/// (or skips the lookup, `--no-cache`). The whole run is `None` when one task's key cannot be reproduced or its entry
/// cannot be replayed the way Node replays it (a traced one, one that is not text, one that holds outputs for a task
/// that declares none, and without `--no-cache` a stored failure, which Node replays as a hit). A hit whose entry
/// holds outputs to restore is Node's too, with a reason of its own: Node restores them beside the tasks that run.
/// With `--no-cache` an entry that holds outputs is no obstacle for a task that declares some: the task runs and its
/// entry is replaced.
#[cfg(unix)]
fn classify_all(keyer: &TaskKeyer, cache: &Path, no_cache: bool) -> Option<Vec<(TaskKey, Option<CacheEntry>)>> {
    // `decline` records its reason for this thread only, so the entries that hold outputs are counted here and the
    // reason is named once the lookups are done.
    let keys = keys_in_order(keyer)?;
    let classified: Option<Vec<(TaskKey, Option<CacheEntry>, bool)>> = keys
        .into_par_iter()
        .enumerate()
        .map(|(index, key)| {
            let declares_outputs = !keyer.tasks()[index].outputs.is_empty();
            let found = if declares_outputs {
                lookup_entry_with_outputs(cache, &key.hash)
            } else {
                lookup_entry(cache, &key.hash)
            };

            match found.ok()? {
                CacheLookup::Hit(_) if no_cache => Some((key, None, false)),
                CacheLookup::Hit(entry) if entry.code == 0 => {
                    let directory = cache.join(&key.hash);
                    let holds_outputs =
                        directory.join(OUTPUTS_ARCHIVE_FILE).exists() || directory.join(OUTPUTS_MANIFEST_FILE).exists();

                    // An entry that holds outputs for a task that declares none is not Node's plain replay.
                    if holds_outputs && !declares_outputs {
                        return None;
                    }

                    Some((key, Some(entry), holds_outputs))
                }
                CacheLookup::Hit(_) => None,
                CacheLookup::Miss => Some((key, None, false)),
            }
        })
        .collect();
    let classified = classified?;

    if classified.iter().any(|(_, _, holds_outputs)| *holds_outputs) {
        return decline(reason::RUN_OUTPUTS_HIT_BESIDE_MISS);
    }

    Some(classified.into_iter().map(|(key, entry, _)| (key, entry)).collect())
}

/// The run of the tasks of `keyer` when they do not all hit, or when a flag asks for a run of several (`--no-cache`,
/// `--parallel`): the ones that miss run, the others are replayed as they come. Tasks run side by side only where
/// Node starts them in an order this module reproduces (`depth.rs`, `schedule.rs`), which needs a project graph without a cycle.
#[cfg(unix)]
fn plan_run(
    gates: &Gates,
    invocation: &Invocation<'_>,
    projects: &[RunProject],
    keyer: &TaskKeyer,
    depths: Option<&ProjectDepths>,
    started: SystemTime,
    clock: Instant,
) -> Option<Decision> {
    // A task that runs stores the outputs it declares, so every form of every output must be one this module lists as
    // Node does, before anything starts.
    let has_glob = miss::settle_outputs(&gates.root, &gates.cache, keyer.tasks())?;

    // Node starts the tasks of a deeper project first; a project graph that is not read is Node's.
    let Some(depths) = depths else { return decline(reason::RUN_MISS_DEPENDENCIES) };

    // What no key decides is settled first: a run it hands to Node then reads no project's files.
    let prepared = miss::prepare(gates, keyer, invocation.slots, invocation.no_cache, depths)?;
    let tasks = classify_all(keyer, &gates.cache, invocation.no_cache)?;
    let context = miss::Context {
        gates,
        target: invocation.target,
        projects,
        keyer,
        prepared,
        tasks,
        no_cache: invocation.no_cache,
        has_glob,
        started,
        clock,
    };

    miss::plan(context).map(|plan| Decision::Miss(Box::new(plan)))
}

/// The ids of the tasks the table of the view lists (the tasks of the target the run names) and of the ones it does not (what a
/// `dependsOn` pulled in), each in task order.
#[cfg(unix)]
fn listed_ids<'a>(keyer: &'a TaskKeyer, target: &str) -> (Vec<&'a str>, Vec<&'a str>) {
    let (shown, hidden): (Vec<&RunTask>, Vec<&RunTask>) = keyer.tasks().iter().partition(|task| task.target == target);

    (shown.iter().map(|task| task.id.as_str()).collect(), hidden.iter().map(|task| task.id.as_str()).collect())
}

/// The directory of every project of the workspace, for the check of what Node asks before a run: the projects of a graph the
/// config builds are not kept, so the workspace is read again. `None` for a workspace this module does not read.
#[cfg(unix)]
fn project_directories(root: &Path, projects: &[RunProject]) -> Option<Vec<String>> {
    if !projects.is_empty() {
        return Some(projects.iter().map(|project| project.root.clone()).collect());
    }

    let Targets::Native(workspace) = script_targets_below(root, MAX_TASKS) else { return None };

    Some(workspace.into_iter().map(|project| project.directory).collect())
}

/// The run of the tasks of `keyer` on a terminal when they do not all hit: the live view runs the ones that miss on ptys
/// and replays the others. Every reason to hand the run to Node is settled before the service registry or the terminal is
/// touched: the shapes `plan_run` answers (tasks that depend on nothing), a layout the view draws as Node does, and a
/// config whose `tui` and `run` keys are the two it reads.
#[cfg(unix)]
fn plan_live(
    gates: &Gates,
    invocation: &Invocation<'_>,
    settings: &crate::vis_config::LiveSettings,
    projects: &[RunProject],
    keyer: &TaskKeyer,
    depths: &ProjectDepths,
    (started, clock): (SystemTime, Instant),
) -> Option<Decision> {
    let terminal = gates.terminal.as_ref()?;

    miss::settle_late_restores(keyer.tasks())?;

    let prepared = miss::prepare(gates, keyer, None, false, depths)?;
    let tasks = classify_all(keyer, &gates.cache, false)?;
    let (ids, hidden) = listed_ids(keyer, invocation.target);
    let directories = project_directories(&gates.root, projects)?;
    let directories: Vec<&str> = directories.iter().map(String::as_str).collect();
    let listing = live::Listing { target: invocation.target, ids: &ids, hidden: &hidden };
    let checked = live::check_run(&gates.root, terminal, &listing, prepared.slots(), settings, &directories)?;
    let context = miss::Context {
        gates,
        target: invocation.target,
        projects,
        keyer,
        prepared,
        tasks,
        no_cache: false,
        // A terminal run stores nothing, so the forms of the outputs it would store do not matter.
        has_glob: false,
        started,
        clock,
    };

    miss::plan(context).map(|plan| Decision::Live(Box::new(live::Plan::run(checked, plan))))
}

/// The run of long-lived tasks on a terminal (a target the config makes persistent): every task starts at once on a pty, none
/// is keyed or looked up, and no entry is ever written. As for any run, everything that hands it to Node is settled before the
/// service registry or the terminal is touched.
#[cfg(unix)]
fn plan_persistent(
    gates: &Gates,
    target: &str,
    settings: &crate::vis_config::LiveSettings,
    projects: &[RunProject],
    keyer: &TaskKeyer,
    started: SystemTime,
    clock: Instant,
) -> Option<Decision> {
    let terminal = gates.terminal.as_ref()?;
    let prepared = miss::prepare(gates, keyer, None, false, &ProjectDepths::default())?;
    let (ids, hidden) = listed_ids(keyer, target);
    let directories: Vec<&str> = projects.iter().map(|project| project.root.as_str()).collect();
    let listing = live::Listing { target, ids: &ids, hidden: &hidden };
    let checked = live::check_run(&gates.root, terminal, &listing, prepared.slots(), settings, &directories)?;
    let plan = miss::persistent_plan(miss::Context {
        gates,
        target,
        projects,
        keyer,
        prepared,
        tasks: Vec::new(),
        no_cache: false,
        has_glob: false,
        started,
        clock,
    })?;

    Some(Decision::Live(Box::new(live::Plan::persistent(checked, plan))))
}

#[cfg(not(unix))]
fn plan_run(
    _gates: &Gates,
    _invocation: &Invocation<'_>,
    _projects: &[RunProject],
    _keyer: &TaskKeyer,
    _depths: Option<&ProjectDepths>,
    _started: SystemTime,
    _clock: Instant,
) -> Option<Decision> {
    decline(reason::RUN_MISS_PLATFORM)
}

/// Writes `.vis/last-summary.json` exactly where and how a hit run does.
fn write_summary(answer: &Answer) -> Option<()> {
    let directory = env::current_dir().ok()?.join(".vis");

    fs::create_dir_all(&directory).ok()?;
    fs::write(directory.join("last-summary.json"), answer.summary()?).ok()
}

/// The status a run is handed back with: `EX_TEMPFAIL`, which a launcher that is not waiting for it shows as a
/// failure and never as success. The launcher (`HANDBACK_STATUS` in `bin/vis.mjs`) names this same value.
const HANDBACK_STATUS: i32 = 75;

/// Leaves the run to Node, with nothing printed or written. A binary started by the JS launcher, which is
/// already a Node process, gets the run back instead of starting a second Node: the launcher names
/// [`HANDBACK_STATUS`] in `VIS_HANDBACK_STATUS` and runs the Node CLI in its own process when the binary exits
/// with it. Any other value, or a start without the launcher, has the binary start Node itself, so a forged
/// variable cannot make a run that did not happen exit as if it had.
fn leave_to_node(raw_args: &[OsString]) -> ! {
    if env::var("VIS_HANDBACK_STATUS").is_ok_and(|text| text.parse() == Ok(HANDBACK_STATUS)) {
        exit(HANDBACK_STATUS);
    }

    // The gates name the reason when it is one worth telling apart (a config); any other is a miss or a shape.
    let reason = declined_reason().unwrap_or("a `run` the binary cannot answer from the cache");

    crate::process::delegate_because(reason, crate::process::Kind::of(reason), raw_args)
}

/// The live view of a run of hits: the registry and the summary file as for any run of hits (there is nothing to restore,
/// the plan declined those), then the view, then the end of the process. A terminal that cannot be taken over after
/// all hands the run to Node, which repeats the registry and the summary file.
#[cfg(unix)]
fn view(answer: Answer, services: Option<PathBuf>, plan: live::Plan, raw_args: &[OsString]) -> ! {
    if !make_service_registry(services.as_deref()) || write_summary(&answer).is_none() {
        leave_to_node(raw_args);
    }

    match live::execute(plan, &answer) {
        live::Outcome::Done => post_command::finish(0),
        live::Outcome::Broken => exit(1),
        live::Outcome::NotStarted => leave_to_node(raw_args),
    }
}

/// The live view of a run that executes tasks: the registry was made and the cache directory settled by the plan, the
/// terminal is taken over and the tasks start. The view ends the process itself; a terminal that cannot be taken over after
/// all hands the run to Node, which repeats the registry.
#[cfg(unix)]
fn live_run(plan: live::Plan, raw_args: &[OsString]) -> ! {
    match live::execute_run(plan) {
        live::Outcome::Done => exit(0),
        live::Outcome::Broken => exit(1),
        live::Outcome::NotStarted => leave_to_node(raw_args),
    }
}

/// Answers `vis run <target>` natively when every task hits or the run of the tasks that miss can be settled, or hands
/// the whole invocation to
/// Node.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let (mut answer, services, restores) = match attempt(args) {
        None => leave_to_node(raw_args),
        Some(Decision::Hit(answer, services, restores)) => (answer, services, restores),
        #[cfg(unix)]
        Some(Decision::Miss(plan)) => miss::execute(*plan, raw_args),
        #[cfg(unix)]
        Some(Decision::View(answer, services, plan)) => view(answer, services, *plan, raw_args),
        #[cfg(unix)]
        Some(Decision::Live(plan)) => live_run(*plan, raw_args),
    };

    // The service registry Node makes on every run is made first, then the outputs are restored (the one step with an
    // effect that cannot be handed back, which `Restores::plan` settled everything for, the locks of every restore
    // included: they are held from there to the end of the restores). The summary comes after: if it cannot be written,
    // Node reports that (on stderr) and this run has printed nothing.
    if !make_service_registry(services.as_deref()) {
        leave_to_node(raw_args);
    }

    restores.run(&mut answer);
    drop(restores);

    // The one hand-over after a restore: `Restores::plan` has checked that the summary can be written, so this only
    // fails when the disk does so in between.
    if write_summary(&answer).is_none() {
        leave_to_node(raw_args);
    }

    let mut stdout = std::io::stdout().lock();

    if stdout.write_all(answer.stdout().as_bytes()).and_then(|()| stdout.flush()).is_err() {
        exit(1);
    }

    exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(list: &[&str]) -> Vec<String> {
        list.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn only_run_with_a_plain_target_and_the_two_flags_is_parsed() {
        let plain = |target| Some(Invocation { target, no_cache: false, slots: None, output_style: None });

        assert_eq!(parse(&argv(&["run", "build"])), plain("build"));
        assert_eq!(parse(&argv(&["run", "build:ci"])), plain("build:ci"));
        assert_eq!(
            parse(&argv(&["run", "build", "--no-cache"])),
            Some(Invocation { target: "build", no_cache: true, slots: None, output_style: None })
        );
        assert_eq!(
            parse(&argv(&["run", "build", "--parallel=12", "--no-cache"])),
            Some(Invocation { target: "build", no_cache: true, slots: Some(12), output_style: None })
        );
        assert_eq!(
            parse(&argv(&["run", "build", "--parallel=100000"])),
            Some(Invocation { target: "build", no_cache: false, slots: Some(100_000), output_style: None })
        );

        // The output style is read as Node reads it: a string, compared in lower case, `quiet` or anything else.
        for (given, quiet) in
            [("quiet", true), ("QUIET", true), ("Quiet", true), ("normal", false), ("loud", false), ("quiet!", false)]
        {
            assert_eq!(
                parse(&argv(&["run", "build", &format!("--output-style={given}")])),
                Some(Invocation { target: "build", no_cache: false, slots: None, output_style: Some(quiet) }),
                "{given}"
            );
        }

        assert_eq!(
            parse(&argv(&["run", "build", "--no-cache", "--output-style=quiet"])),
            Some(Invocation { target: "build", no_cache: true, slots: None, output_style: Some(true) })
        );

        for shape in [
            &["run"][..],
            &["run", "build", "--output-style"],
            &["run", "build", "--output-style="],
            &["run", "build", "--output-style", "quiet"],
            &["run", "build", "--output-style=quiet", "--output-style=normal"],
            &["run", "build", "--output-style=qui et"],
            &["run", "build", "--output-style=qu\u{131}et"],
            &["run", "build", "extra"],
            &["run", "--parallel=2"],
            &["run", "--no-cache", "build"],
            &["run", "-x"],
            &["run", ""],
            &["run", "a b"],
            &["run", "bu\u{e9}"],
            &["run", "build", "--no-cache", "--no-cache"],
            &["run", "build", "--parallel=2", "--parallel=3"],
            &["run", "build", "--parallel", "2"],
            &["run", "build", "--parallel="],
            &["run", "build", "--parallel=0"],
            &["run", "build", "--parallel=05"],
            &["run", "build", "--parallel=-1"],
            &["run", "build", "--parallel=+4"],
            &["run", "build", "--parallel=1.5"],
            &["run", "build", "--parallel=1e1"],
            &["run", "build", "--parallel=100001"],
            &["run", "build", "--cache"],
            &["run", "build", "--cache", "--no-cache"],
            &["run", "build", "--no-cache", "--cache"],
            &["run", "build", "--cache", "--parallel=2", "--no-cache"],
            &["run", "build", "--frobnicate"],
            &["run", "build", "--no-chache"],
            &["run", "build", "-x"],
            &["run", "build", "--no-cache", "-x"],
            &["run", "--frobnicate", "build"],
            &["run", "build", "--filter", "a"],
            &["run", "build", "-F", "a"],
            &["run", "build", "--verbose"],
            &["run", "build", "--cwd", "."],
            &["run", "build", "--"],
            &["run", "build", "--", "--reporter=verbose"],
            &["run", "build", "--no-cache", "--", "x"],
            &["run", "build", "--no-cache=1"],
            &["run", "build", "--no-cache", "true"],
            &["run", "build", "--parallel=2", "--frobnicate"],
            &["list"],
        ] {
            assert_eq!(parse(&argv(shape)), None, "{shape:?}");
        }
    }

    #[test]
    fn only_heap_sizes_in_node_options_leave_the_run_native() {
        use std::ffi::OsStr;

        let inert = |text: &str| preflight::node_options_are_inert(Some(OsStr::new(text)));

        assert!(preflight::node_options_are_inert(None));
        assert!(inert(""));
        assert!(inert("--max-old-space-size=4096"));
        assert!(inert("  --max-old-space-size=4096 --max-semi-space-size=64 "));

        for text in [
            "--require=./preload.cjs",
            "--require ./preload.cjs",
            "-r ./preload.cjs",
            "--import=./preload.mjs",
            "--loader=./loader.mjs",
            "--experimental-loader ./loader.mjs",
            "--env-file=.env",
            "--inspect",
            "--max-old-space-size=",
            "--max-old-space-size=4g",
            "--max_old_space_size=4096",
            "--max-old-space-size=4096 --trace-warnings",
            "\"--max-old-space-size=4096\"",
        ] {
            assert!(!inert(text), "{text}");
        }
    }

    #[test]
    fn a_cerebro_variable_is_matched_up_to_case_only_where_the_platform_ignores_case() {
        assert!(is_cerebro_variable("CEREBRO_OUTPUT_LEVEL", false));
        assert!(!is_cerebro_variable("cerebro_output_level", false));
        assert!(is_cerebro_variable("cerebro_output_level", true));
        assert!(is_cerebro_variable("Cerebro_X", true));
        assert!(!is_cerebro_variable("CEREBRO", true));
        assert!(!is_cerebro_variable("XCEREBRO_X", true));
        // A multi-byte character inside the first eight bytes is not a boundary: no match, no panic.
        assert!(!is_cerebro_variable("CEREBR\u{e9}_X", true));
    }

    #[test]
    fn the_print_order_is_trusted_only_where_the_ids_rise_along_the_project_order() {
        let sorted = ["alpha:build", "b10:build", "b2:build"];

        assert!(print_order_matches_node(&sorted));
        assert!(print_order_matches_node(&sorted[..1]));
        assert!(print_order_matches_node(&[]));
        // Ids out of collation order: Node starts them by `id.localeCompare`.
        assert!(!print_order_matches_node(&["b:build", "a:build"]));
    }

    fn scratch(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("vis-run-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).expect("scratch directory");

        // A canonical Windows path is verbatim (`\\?\C:\…`), a root the keyer leaves to Node on purpose; the temp
        // directory is already an absolute drive-letter path there.
        if cfg!(windows) {
            directory
        } else {
            directory.canonicalize().expect("canonical")
        }
    }

    /// A workspace of `count` projects with one source file each, and a cache holding an entry for every task.
    fn cached_workspace(name: &str, count: usize) -> (PathBuf, PathBuf, Vec<RunProject>) {
        let root = scratch(name);
        let cache = root.join("cache");
        let mut projects = Vec::new();

        fs::create_dir_all(&cache).expect("cache");

        for index in 0..count {
            let directory = format!("packages/p{index}");

            fs::create_dir_all(root.join(&directory).join("src")).expect("project");
            fs::write(root.join(&directory).join("package.json"), "{}").expect("manifest");
            fs::write(root.join(&directory).join("src/index.ts"), format!("export const v = {index};"))
                .expect("source");
            projects.push(RunProject {
                name: format!("p{index}"),
                root: directory,
                script: Some("true".to_owned()),
                ..Default::default()
            });
        }

        let keyer = TaskKeyer::new(root.to_str().expect("utf-8"), "build", &projects).expect("keyer");

        for index in 0..count {
            let entry = cache.join(keyer.key(index).expect("key").hash);

            fs::create_dir_all(&entry).expect("entry");
            fs::write(entry.join(".commit"), "").expect("commit");
            fs::write(entry.join("code"), "0").expect("code");
            fs::write(entry.join("terminalOutput"), format!("out {index}\n")).expect("output");
        }

        (root, cache, projects)
    }

    fn look_up(root: &Path, cache: &Path, projects: &[RunProject]) -> Option<Vec<Finished>> {
        look_up_all(&TaskKeyer::new(root.to_str().expect("utf-8"), "build", projects).expect("keyer"), cache)
    }

    #[test]
    fn every_hit_is_listed_in_project_order_with_its_own_output() {
        let (root, cache, projects) = cached_workspace("order", 60);
        let hits = look_up(&root, &cache, &projects).expect("every task hits");

        assert_eq!(hits.len(), 60);

        for (index, hit) in hits.iter().enumerate() {
            assert_eq!(hit.graph_index, index);
            assert_eq!(hit.key.id, format!("p{index}:build"));
            assert_eq!(hit.terminal_output, format!("out {index}\n"));
        }
    }

    #[test]
    fn one_task_that_is_not_a_clean_hit_gives_no_answer_wherever_it_is() {
        for position in [0, 1, 30, 58, 59] {
            let (root, cache, projects) = cached_workspace(&format!("miss-{position}"), 60);

            // A source change gives the project another key, with no entry.
            fs::write(root.join(format!("packages/p{position}/src/index.ts")), "changed").expect("edit");
            assert!(look_up(&root, &cache, &projects).is_none(), "changed source at {position}");

            fs::write(root.join(format!("packages/p{position}/src/index.ts")), format!("export const v = {position};"))
                .expect("restore");
            assert!(look_up(&root, &cache, &projects).is_some(), "restored source at {position}");

            let hash = TaskKeyer::new(root.to_str().expect("utf-8"), "build", &projects)
                .expect("keyer")
                .key(position)
                .expect("key")
                .hash;
            let entry = cache.join(&hash);

            fs::remove_file(entry.join(".commit")).expect("remove");
            assert!(look_up(&root, &cache, &projects).is_none(), "half written entry at {position}");
            fs::write(entry.join(".commit"), "").expect("commit");

            fs::write(entry.join("code"), "1").expect("code");
            assert!(look_up(&root, &cache, &projects).is_none(), "stored failure at {position}");
            fs::write(entry.join("code"), "0").expect("code");

            fs::write(entry.join("outputs-manifest.json"), "{}").expect("manifest");
            assert!(look_up(&root, &cache, &projects).is_none(), "entry with outputs at {position}");
            fs::remove_file(entry.join("outputs-manifest.json")).expect("remove");

            fs::remove_dir_all(&entry).expect("remove entry");
            assert!(look_up(&root, &cache, &projects).is_none(), "missing entry at {position}");
        }
    }

    #[test]
    fn an_output_token_is_replaced_as_node_replaces_it() {
        assert_eq!(expand_output("{projectRoot}/dist/**", "packages/p1", "p1").as_deref(), Some("packages/p1/dist/**"));
        assert_eq!(
            expand_output("packages/{projectName}/dist", "packages/p1", "p1").as_deref(),
            Some("packages/p1/dist")
        );
        assert_eq!(expand_output("{projectRoot}/{projectRoot}/{projectName}", "a", "b").as_deref(), Some("a/a/b"));
        // Another brace name is a literal name.
        assert_eq!(expand_output("{workspaceRoot}/x", "a", "b").as_deref(), Some("{workspaceRoot}/x"));
        // The root is replaced first and the name second, as Node does it; a result that still holds a token is one
        // Node's second expansion of the outputs would change.
        assert_eq!(expand_output("{projectRoot}/x", "{projectName}", "b").as_deref(), Some("b/x"));
        assert_eq!(expand_output("{projectName}/x", "a", "{projectRoot}"), None);
    }

    /// `cached_workspace` with `outputs` declared by the projects, and an entry for every task that holds an archive and a
    /// manifest next to its files.
    fn workspace_with_outputs(name: &str, outputs: &[&[&str]]) -> (PathBuf, PathBuf, Vec<RunProject>) {
        let (root, cache, mut projects) = cached_workspace(name, outputs.len());

        for (project, declared) in projects.iter_mut().zip(outputs) {
            project.outputs = declared.iter().map(|text| (*text).to_owned()).collect();
        }

        let keyer = TaskKeyer::new(root.to_str().expect("utf-8"), "build", &projects).expect("keyer");

        for index in 0..projects.len() {
            let entry = cache.join(keyer.key(index).expect("key").hash);

            fs::create_dir_all(&entry).expect("entry");
            fs::write(entry.join(".commit"), "").expect("commit");
            fs::write(entry.join("code"), "0").expect("code");
            fs::write(entry.join("terminalOutput"), format!("out {index}\n")).expect("output");
            fs::write(entry.join("outputs.tar.br"), "").expect("archive");
            fs::write(entry.join("outputs-manifest.json"), "[]").expect("manifest");
        }

        (root, cache, projects)
    }

    #[cfg(unix)]
    #[test]
    fn a_miss_run_hands_a_hit_that_restores_outputs_to_node_and_runs_over_them_under_no_cache() {
        let (root, cache, projects) = workspace_with_outputs("classify-outputs", &[&["packages/p0/dist/**"]]);
        let keyer = TaskKeyer::new(root.to_str().expect("utf-8"), "build", &projects).expect("keyer");

        // The entry of `p0` holds outputs for a task that declares some: Node restores them beside a task that runs.
        assert!(classify_all(&keyer, &cache, false).is_none());
        assert_eq!(declined_reason(), Some(reason::RUN_OUTPUTS_HIT_BESIDE_MISS));

        // `--no-cache` ignores the entry: the tasks run and the entry is replaced.
        let classified = classify_all(&keyer, &cache, true).expect("classified");

        assert!(classified.iter().all(|(_, entry)| entry.is_none()));

        // An entry without an archive (the task wrote none of its outputs) replays like any hit.
        let entry = cache.join(keyer.key(0).expect("key").hash);

        fs::remove_file(entry.join("outputs.tar.br")).expect("archive");
        fs::remove_file(entry.join("outputs-manifest.json")).expect("manifest");

        let classified = classify_all(&keyer, &cache, false).expect("classified");

        assert!(classified[0].1.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn an_entry_that_holds_outputs_for_a_task_that_declares_none_is_not_a_hit() {
        let (root, cache, projects) = cached_workspace("classify-no-outputs", 1);
        let keyer = TaskKeyer::new(root.to_str().expect("utf-8"), "build", &projects).expect("keyer");
        let entry = cache.join(keyer.key(0).expect("key").hash);

        // A plain entry hits; once it holds an archive, it is not Node's plain replay.
        assert!(classify_all(&keyer, &cache, false).expect("classified")[0].1.is_some());

        fs::write(entry.join("outputs.tar.br"), "").expect("archive");

        assert!(classify_all(&keyer, &cache, false).is_none());
        // Not under `--no-cache` either: an entry Node would not replay as it is stays Node's.
        assert!(classify_all(&keyer, &cache, true).is_none());
    }

    #[test]
    fn a_task_that_declares_outputs_hits_an_entry_that_holds_them_and_one_that_declares_none_does_not() {
        let (root, cache, projects) =
            workspace_with_outputs("hit-outputs", &[&["packages/p0/dist/**"], &["packages/p1/dist"]]);
        let hits = look_up(&root, &cache, &projects).expect("every task hits");

        assert_eq!(
            hits.iter().map(|hit| hit.key.outputs.clone()).collect::<Vec<_>>(),
            [vec!["packages/p0/dist/**"], vec!["packages/p1/dist"]]
        );

        // The same entries under tasks that declare nothing have other keys, and an entry that holds outputs is
        // only a hit for a task that declares some: Node would restore it, which only a task with outputs may do here.
        let (root, cache, projects) = workspace_with_outputs("hit-no-outputs", &[&[], &[]]);

        assert!(look_up(&root, &cache, &projects).is_none());
    }

    #[test]
    fn the_declared_outputs_are_part_of_the_key_and_listed_in_the_summary_in_the_order_declared() {
        let (root, cache, projects) =
            workspace_with_outputs("summary-outputs", &[&["packages/p0/lib", "packages/p0/dist"], &[]]);
        let mut hits = look_up(&root, &cache, &projects[..1]).expect("the task hits");
        let now = SystemTime::now();

        sort_times(&mut hits);

        let answer = Answer {
            look: Look { colour: false, unicode: true, grouping: render::Grouping::Separators },
            tasks: hits,
            target: "build".to_owned(),
            started: now,
            ended: now,
            milliseconds: 12,
            arch: "arm64",
            platform: "darwin",
            node_version: "v22.0.0".to_owned(),
            dependencies: Vec::new(),
            batches: Vec::new(),
        };
        let value: serde_json::Value = serde_json::from_str(&answer.summary().expect("a run id")).expect("JSON");

        assert_eq!(value["tasks"][0]["outputs"], serde_json::json!(["packages/p0/lib", "packages/p0/dist"]));

        // Another list, another key; the same list in another order, the same key.
        let key = |outputs: &[&str]| {
            let mut projects = projects.clone();

            projects[0].outputs = outputs.iter().map(|text| (*text).to_owned()).collect();

            TaskKeyer::new(root.to_str().expect("utf-8"), "build", &projects).expect("keyer").key(0).expect("key").hash
        };

        assert_eq!(key(&["packages/p0/dist", "packages/p0/lib"]), key(&["packages/p0/lib", "packages/p0/dist"]));
        assert_ne!(key(&["packages/p0/dist"]), key(&[]));
        assert_ne!(key(&["packages/p0/dist"]), key(&["packages/p0/dist/"]));
    }

    #[test]
    fn a_project_without_input_files_gives_no_answer() {
        let (root, cache, projects) = cached_workspace("no-files", 8);

        fs::remove_dir_all(root.join("packages/p5")).expect("remove");
        fs::create_dir_all(root.join("packages/p5")).expect("recreate");
        fs::write(root.join("packages/p5/.hidden"), "x").expect("hidden");

        assert!(look_up(&root, &cache, &projects).is_none());
    }

    #[test]
    fn the_lookup_times_run_in_start_order_along_project_order() {
        let (root, cache, projects) = cached_workspace("times", 40);
        let mut hits = look_up(&root, &cache, &projects).expect("every task hits");

        // Lookups that ran side by side finish in any order.
        hits.reverse();
        hits.sort_by_key(|hit| hit.graph_index);

        let before: Vec<SystemTime> = hits.iter().map(|hit| hit.started).collect();

        sort_times(&mut hits);

        assert!(hits.windows(2).all(|pair| pair[0].started <= pair[1].started));
        assert_eq!(hits.iter().map(|hit| hit.graph_index).collect::<Vec<_>>(), (0..40).collect::<Vec<_>>());
        assert!(hits.iter().all(|hit| hit.ended >= hit.started));

        let mut sorted = before;

        sorted.sort();

        assert_eq!(hits.iter().map(|hit| hit.started).collect::<Vec<_>>(), sorted);
    }

    #[test]
    fn the_summary_is_written_like_json_stringify_with_the_hits_in_project_order() {
        let (root, cache, projects) = cached_workspace("summary", 3);
        let mut hits = look_up(&root, &cache, &projects).expect("every task hits");
        let now = SystemTime::now();

        // As `attempt` does: the lookups ran side by side, and the summary lists tasks by start time.
        sort_times(&mut hits);

        let answer = Answer {
            look: Look { colour: false, unicode: true, grouping: render::Grouping::Separators },
            tasks: hits,
            target: "build".to_owned(),
            started: now,
            ended: now,
            milliseconds: 12,
            arch: "arm64",
            platform: "darwin",
            node_version: "v22.0.0".to_owned(),
            dependencies: Vec::new(),
            batches: Vec::new(),
        };
        let text = answer.summary().expect("a run id");
        let value: serde_json::Value = serde_json::from_str(&text).expect("JSON");

        // `JSON.stringify(value, undefined, 2)`: two spaces, `[]` for an empty array, no trailing newline.
        assert!(text.starts_with("{\n  \"duration\": 12,\n  \"endTime\": \""));
        assert!(text.contains("      \"dependencies\": [],\n"));
        assert!(text.contains("\n    \"roots\": [\n      \"p0:build\","));
        assert!(text.ends_with("\n}"));
        assert_eq!(value["stats"]["cached"], 3);
        assert_eq!(value["taskGraph"]["roots"], serde_json::json!(["p0:build", "p1:build", "p2:build"]));
        assert_eq!(value["tasks"].as_array().map(Vec::len), Some(3));
        assert_eq!(value["tasks"][0]["hashDetails"]["layout"], 2);
        assert_eq!(value["tasks"][0]["target"]["project"], "p0");
    }

    /// One task of `cached_workspace` that ran, with fixed times.
    fn ran(name: &str, status: Status, code: i64, output: &str, self_modified: &[&str]) -> Answer {
        let (root, cache, projects) = cached_workspace(name, 1);
        let mut tasks = look_up(&root, &cache, &projects[..1]).expect("the task hits");
        let now = SystemTime::now();

        tasks[0].status = status;
        tasks[0].code = code;
        tasks[0].terminal_output = output.to_owned();
        tasks[0].self_modified = self_modified.iter().map(|path| (*path).to_owned()).collect();
        tasks[0].milliseconds = 22;

        Answer {
            look: Look { colour: false, unicode: true, grouping: render::Grouping::Separators },
            tasks,
            target: "build".to_owned(),
            started: now,
            ended: now,
            milliseconds: 71,
            arch: "arm64",
            platform: "darwin",
            node_version: "v22.0.0".to_owned(),
            dependencies: Vec::new(),
            batches: Vec::new(),
        }
    }

    /// The lines Node printed for a task that ran (`echo hello && echo world`, and `exit 3`), its durations fixed.
    #[test]
    fn a_task_that_ran_prints_what_node_prints() {
        let separator = "\u{2014}".repeat(80);
        let success = ran("ran-ok", Status::Success, 0, "hello\nworld\n", &[]);

        assert_eq!(
            success.header(),
            " VIS  \u{2022}  Running target build for project p0\n  With additional flags:\n    --visOptions={}\n\n"
        );
        assert_eq!(success.look.start_line("p0:build"), "> p0:build\n");
        assert_eq!(
            success.finished(&success.tasks[0]),
            format!("\u{2713}  p0:build (22 ms)\n{separator}\n\u{2713} p0:build\nhello\nworld\n{separator}\n")
        );
        assert_eq!(
            success.footer(),
            "\n VIS  \u{2022}  Successfully ran target build for project p0\n\n   \u{2713}  1 tasks completed  \u{b7}  Took 71 ms\n\n  1 succeeded \u{b7} 0.1s\n"
        );

        let failure = ran("ran-fail", Status::Failure, 3, "", &[]);

        assert_eq!(failure.finished(&failure.tasks[0]), "\u{2716}  p0:build (22 ms)\n");
        assert_eq!(
            failure.footer(),
            "\n VIS  \u{2022}  Ran target build for project p0\n\n   1 task failed:\n      \u{2716}  p0:build\n       Took 71 ms\n\n  1 failed \u{b7} 0.1s\n"
        );

        let coloured = Answer { look: Look { colour: true, ..failure.look }, ..failure };

        assert_eq!(
            coloured.footer(),
            "\n\u{1b}[1m\u{1b}[7m VIS \u{1b}[22m\u{1b}[27m \u{1b}[1m\u{1b}[31m\u{2022}\u{1b}[22m\u{1b}[39m  Ran target build for project p0\n\n   \u{1b}[31m1\u{1b}[39m task failed:\n      \u{1b}[31m\u{2716}\u{1b}[39m  p0:build\n   \u{1b}[2m    Took 71 ms\u{1b}[22m\n\n  1 failed \u{b7} 0.1s\n"
        );

        let changed = ran("ran-self", Status::Success, 0, "done\n", &["packages/p0/src/index.ts"]);

        assert!(changed.finished(&changed.tasks[0]).starts_with(
            "  \u{24d8} p0:build: caching skipped \u{2014} task modified its own input\n(packages/p0/src/index.ts)\n\u{2713}  p0:build (22 ms)\n"
        ));
    }

    #[test]
    fn the_summary_of_a_task_that_ran_is_a_miss() {
        let summary = |answer: &Answer| -> serde_json::Value {
            serde_json::from_str(&answer.summary().expect("a run id")).expect("JSON")
        };
        let success = summary(&ran("summary-ok", Status::Success, 0, "", &[]));

        assert_eq!(
            success["stats"],
            serde_json::json!({ "cached": 0, "failed": 0, "skipped": 0, "succeeded": 1, "total": 1 })
        );
        assert_eq!(success["tasks"][0]["cacheStatus"], "MISS");
        assert_eq!(success["tasks"][0]["exitCode"], 0);
        assert!(success["tasks"][0].get("cacheSkipReason").is_none());

        let failure = summary(&ran("summary-fail", Status::Failure, 3, "", &[]));

        assert_eq!(
            failure["stats"],
            serde_json::json!({ "cached": 0, "failed": 1, "skipped": 0, "succeeded": 0, "total": 1 })
        );
        assert_eq!(failure["tasks"][0]["exitCode"], 3);

        let changed = ran("summary-self", Status::Success, 0, "", &["packages/p0/src/index.ts"]);
        let text = changed.summary().expect("a run id");

        // The reason sits between `cacheable` and `cacheStatus`, where `generateRunSummary` puts it.
        assert!(text.contains(
            "\"cacheable\": true,\n      \"cacheSkipReason\": \"self-modified\",\n      \"cacheStatus\": \"MISS\","
        ));
    }

    /// Several tasks of `cached_workspace` that ran, in the order given, with fixed times and statuses.
    fn several(name: &str, statuses: &[Status]) -> Answer {
        let (root, cache, projects) = cached_workspace(name, statuses.len());
        let mut tasks = look_up(&root, &cache, &projects).expect("every task hits");
        let now = SystemTime::now();

        for (task, status) in tasks.iter_mut().zip(statuses) {
            task.status = *status;
            task.code = if *status == Status::Failure { 3 } else { 0 };
            task.started = now;
            task.milliseconds = 5;
        }

        Answer {
            look: Look { colour: false, unicode: true, grouping: render::Grouping::Separators },
            tasks,
            target: "build".to_owned(),
            started: now,
            ended: now,
            milliseconds: 388,
            arch: "arm64",
            platform: "darwin",
            node_version: "v22.0.0".to_owned(),
            dependencies: Vec::new(),
            batches: Vec::new(),
        }
    }

    /// What Node printed for five tasks, two of them stopped by SIGTERM and two not started yet.
    #[test]
    fn a_run_that_skipped_tasks_prints_them_before_the_failures_like_node() {
        let mut answer =
            several("skipped", &[Status::Success, Status::Failure, Status::Failure, Status::Skipped, Status::Skipped]);

        // The failures in the order they ended, the skipped tasks after them: listed in project order all the same.
        answer.tasks.swap(1, 2);
        answer.tasks.swap(3, 4);

        assert_eq!(
            answer.footer(),
            "\n VIS  \u{2022}  Ran target build for 5 projects\n\n   2 tasks skipped (dependency failed or --bail)\n      -  p3:build\n      -  p4:build\n   2 tasks failed:\n      \u{2716}  p2:build\n      \u{2716}  p1:build\n       Took 388 ms\n\n  1 succeeded \u{b7} 2 failed \u{b7} 0.4s\n"
        );

        let coloured = Answer { look: Look { colour: true, ..answer.look }, ..answer };

        assert!(coloured.footer_block().contains(
            "\n\n   \u{1b}[2m2 tasks skipped (dependency failed or --bail)\u{1b}[22m\n   \u{1b}[2m   -  p3:build\u{1b}[22m\n   \u{1b}[2m   -  p4:build\u{1b}[22m\n   \u{1b}[31m2\u{1b}[39m tasks failed:\n"
        ));

        // A run that SIGINT stopped: no failure, the skipped tasks alone.
        let interrupted = several("skipped-only", &[Status::Success, Status::Success, Status::Skipped]);

        assert_eq!(
            interrupted.footer(),
            "\n VIS  \u{2022}  Ran target build for 3 projects\n\n   1 task skipped (dependency failed or --bail)\n      -  p2:build\n       Took 388 ms\n\n  2 succeeded \u{b7} 0.4s\n"
        );
    }

    #[test]
    fn the_summary_lists_tasks_by_start_time_then_in_the_order_they_ended() {
        let mut answer = several("by-start", &[Status::Success, Status::Hit, Status::Failure]);
        let base = answer.started;

        // p2 started later; p0 and p1 in the same millisecond, p1 ended first.
        answer.tasks[2].started = base + Duration::from_millis(5);
        answer.tasks.swap(0, 1);

        let summary: serde_json::Value = serde_json::from_str(&answer.summary().expect("a run id")).expect("JSON");
        let ids: Vec<&str> = summary["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .map(|task| task["taskId"].as_str().expect("id"))
            .collect();

        assert_eq!(ids, ["p1:build", "p0:build", "p2:build"]);
        assert_eq!(summary["taskGraph"]["roots"], serde_json::json!(["p0:build", "p1:build", "p2:build"]));
        assert_eq!(
            summary["stats"],
            serde_json::json!({ "cached": 1, "failed": 1, "skipped": 0, "succeeded": 1, "total": 3 })
        );
        assert_eq!(summary["tasks"][0]["cacheStatus"], "HIT");
    }

    #[test]
    fn the_config_shapes_the_run_answers_are_read_as_the_parser_reads_them() {
        let edges = |tasks: serde_json::Value, target: &str| {
            let order: Vec<String> = tasks.as_object().map(|tasks| tasks.keys().cloned().collect()).unwrap_or_default();
            let config = TaskConfig::parse(&serde_json::json!({ "tasks": tasks }), &order).expect("config");

            run_edges(&config, target)
        };
        let caret = serde_json::json!({ "build": { "dependsOn": ["^build"] } });

        assert_eq!(edges(serde_json::json!({}), "build"), RunEdges::Nothing);
        assert_eq!(edges(serde_json::json!({ "build": { "dependsOn": [] } }), "build"), RunEdges::Nothing);
        assert_eq!(edges(caret.clone(), "build"), RunEdges::SameTarget);
        assert_eq!(edges(caret, "test"), RunEdges::Nothing);
        // Anything else on the run target, or more than one entry, is the graph the config builds.
        assert_eq!(edges(serde_json::json!({ "test": { "dependsOn": ["build"] } }), "test"), RunEdges::Config);
        assert_eq!(
            edges(serde_json::json!({ "build": { "dependsOn": ["^build", "^build"] } }), "build"),
            RunEdges::Config
        );
        assert_eq!(edges(serde_json::json!({ "build": { "dependsOn": ["^gen"] } }), "build"), RunEdges::Config);
        assert_eq!(
            edges(serde_json::json!({ "build": { "dependsOn": [{ "target": "gen", "projects": ["a"] }] } }), "build"),
            RunEdges::Config
        );
        // A selector on a target the run does not reach changes nothing of this run.
        assert_eq!(
            edges(serde_json::json!({ "lint": { "dependsOn": [{ "target": "gen", "projects": ["a"] }] } }), "build"),
            RunEdges::Nothing
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_restore_leaves_keys_alone_only_inside_a_directory_the_key_skips() {
        let root = std::env::temp_dir().join(format!("run-restore-keys-{}", std::process::id()));
        let task = |outputs: &[&str]| RunTask {
            id: "p:build".into(),
            project: "p".into(),
            target: "build".into(),
            root: "packages/p".into(),
            command: "true".into(),
            outputs: outputs.iter().map(|output| (*output).to_owned()).collect(),
            dependencies: Vec::new(),
        };

        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("packages/p/dist")).expect("dist");
        fs::create_dir_all(root.join("packages/p/coverage")).expect("coverage");
        fs::write(root.join("packages/p/node_modules"), "a file, not a directory").expect("file");
        #[cfg(unix)]
        std::os::unix::fs::symlink("dist", root.join("packages/p/.cache")).expect("link");

        for safe in [
            &["packages/p/dist"][..],
            &["packages/p/dist/**"],
            &["packages/p/coverage/lcov.info"],
            // The walk skips a directory of that name at any depth below the project.
            &["packages/p/src/dist"],
            &["packages/p/.hidden/out"],
            &["packages/p/.cache"],
            &["packages/p/dist", "packages/p/coverage"],
            &[],
        ] {
            assert!(restore_leaves_keys_alone(&root, &task(safe)), "{safe:?}");
        }

        for unsafe_outputs in [
            &["packages/p/generated"][..],
            &["packages/p/*.txt"],
            &["packages/p/./generated"],
            &["packages/p/../p/generated"],
            &["packages/p/node_modules"],
            &["other/dist"],
            &["packages/p/dist", "packages/p/generated"],
        ] {
            assert!(!restore_leaves_keys_alone(&root, &task(unsafe_outputs)), "{unsafe_outputs:?}");
        }

        let _ = fs::remove_dir_all(&root);
    }
}
