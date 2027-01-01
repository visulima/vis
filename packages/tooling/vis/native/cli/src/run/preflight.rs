//! What `vis run` settles before it reads a workspace file or keys a task: the process environment, the working
//! directory, the lockfile and the pins, and (after every task has hit) whether Node's background sweep would
//! delete anything. Each check that cannot be decided sends the run to Node.

use std::cell::Cell;
use std::env;
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::cache::dirs::default_task_cache_directory;
use crate::cache::entries::{is_sweep_candidate, DEFAULT_MAX_CACHE_AGE};
use crate::node_context::{cwd_is_pnpm_root, in_ci, quiet_streams_and_files, quiet_warnings_and_files};
use crate::process::reason;
use crate::term;
use crate::toolchain::Pins;
use crate::vis_config::{DeclaredDependsOn, DeclaredOutputs, LiveSettings, Persistent, RunConfig};

use super::render::{Grouping, Look};

/// An entry this close to the sweep window is treated as expired: the native answer never depends on the
/// edge of a race with the sweep.
const SWEEP_MARGIN: Duration = Duration::from_secs(60 * 60);

/// Variables that change what Node does for `run`: remote cache, cache location, selection, runtime
/// choice, concurrency, logging. Any of them set sends the run to Node.
const NODE_ONLY_VARIABLES: [&str; 14] = [
    "CACHE_TOKEN",
    "DEBUG",
    "PAIL_LOG_LEVEL",
    "TURBO_API",
    "TURBO_TEAM",
    "TURBO_TOKEN",
    "VIS_AFFECTED_FILES",
    "VIS_CACHE_DIRECTORY",
    "VIS_CLI_TEST",
    "VIS_PARTITION",
    "VIS_POLYFILL",
    "VIS_RUNNER_TAGS",
    "VIS_RUNTIME",
    "VIS_RUN_CONCURRENCY_LIMIT",
];

/// Lockfiles of the other package managers; the lockfile preflight looks at the first one it finds.
const OTHER_LOCKFILES: [&str; 6] =
    ["aube-lock.yaml", "bun.lock", "bun.lockb", "npm-shrinkwrap.json", "package-lock.json", "yarn.lock"];

/// `MTIME_SKEW_MS` of the lockfile preflight.
const MTIME_SKEW_MS: f64 = 1000.0;

/// `CI` itself is set to something other than `0`, `false` or nothing. Parts of the Node run read
/// `process.env.CI` directly while the CI check (`is-in-ci`) also accepts `CONTINUOUS_INTEGRATION`, so
/// only the case where both agree is answered here.
fn ci_variable() -> bool {
    env::var("CI").is_ok_and(|value| !value.is_empty() && value != "0" && value != "false")
}

fn variable_set(name: &str) -> bool {
    env::var_os(name).is_some()
}

/// A `CEREBRO_*` variable (cerebro's output settings), up to case where the platform ignores it.
pub(super) fn is_cerebro_variable(name: &str, ignore_case: bool) -> bool {
    const PREFIX: &str = "CEREBRO_";

    if ignore_case {
        name.get(..PREFIX.len()).is_some_and(|start| start.eq_ignore_ascii_case(PREFIX))
    } else {
        name.starts_with(PREFIX)
    }
}

/// Whether a `NODE_OPTIONS` value changes nothing a run shows or hands its task: unset, or only the heap sizes
/// (`--max-old-space-size=<n>`, `--max-semi-space-size=<n>`). Every other option is the Node process's own: a preload
/// (`--require`, `--import`) or a loader runs code that can print or set variables the task then inherits, an
/// `--env-file` sets variables, an inspector prints, and so on.
pub(super) fn node_options_are_inert(value: Option<&std::ffi::OsStr>) -> bool {
    let Some(value) = value else { return true };
    let Some(text) = value.to_str() else { return false };

    text.split_ascii_whitespace().all(|option| {
        ["--max-old-space-size=", "--max-semi-space-size="].iter().any(|prefix| {
            option
                .strip_prefix(prefix)
                .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        })
    })
}

/// Where the run happens, as far as what Node prints depends on it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Setting {
    /// `CI` is set (and so is the CI check of Node's `is-in-ci`).
    Ci,
    /// Neither `CI` nor `CONTINUOUS_INTEGRATION` is set. Node then prints the same lines as in CI, except a notice that
    /// names a missing config, which only a project with a config avoids.
    OutsideCi,
}

/// The [`Setting`] of this process, `None` for the environments only Node answers: `CI` or `CONTINUOUS_INTEGRATION` set
/// to a value that is no clear yes (`0`, `false`, empty) or only the second one, where parts of the Node run read
/// `process.env.CI` directly and the CI check reads both; and every environment outside CI on Windows, where the
/// output has not been compared with Node's.
fn setting() -> Option<Setting> {
    if in_ci() && ci_variable() {
        return Some(Setting::Ci);
    }

    (!cfg!(windows) && !variable_set("CI") && !variable_set("CONTINUOUS_INTEGRATION")).then_some(Setting::OutsideCi)
}

/// A terminal that the live view will be drawn on, as the process found it.
#[cfg_attr(not(unix), allow(dead_code))]
pub(super) struct Terminal {
    pub(super) columns: u16,
    pub(super) rows: u16,
}

/// Whether `poll` accepts standard input (it rejects a few kinds of terminal descriptor with `POLLNVAL`).
#[cfg(unix)]
fn stdin_can_be_polled() -> bool {
    let mut probe = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };

    // SAFETY: one valid `pollfd`, no wait.
    let ready = unsafe { libc::poll(&mut probe, 1, 0) };

    ready >= 0 && probe.revents & libc::POLLNVAL == 0
}

/// The environment of a `run` on a terminal, up to the facts the live view was compared with (`TERM=xterm-256color`
/// and true colour, as in `tests/run_tui/`), or `None` when Node answers: the reason is recorded.
///
/// `VIS_CLI_TEST` is required here, where for a piped run it sends the run to Node. It is the variable Node itself reads
/// to print no tip, sponsor line, upgrade notice or MCP promo after a run; the native view writes none of them, so
/// without it the output would differ from Node's, and the run is Node's.
#[cfg(unix)]
fn terminal_facts(setting: Setting) -> Option<Terminal> {
    if setting != Setting::OutsideCi
        || !(std::io::stdin().is_terminal() && std::io::stdout().is_terminal() && std::io::stderr().is_terminal())
    {
        return decline(reason::RUN_TERMINAL_ENVIRONMENT);
    }

    if env::var_os("VIS_CLI_TEST").is_none_or(|value| value.is_empty()) {
        return decline(reason::RUN_TERMINAL_NOTICES);
    }

    // The colour level Node's renderer finds (it writes the dialog background `#1e1e1e` as true colour only at level 3, and
    // as a 256-colour or 16-colour code, or not at all, below it), the screen-reader mode that draws another view, and a
    // standard input that cannot be polled (`/dev/tty` on some systems), which the key reader would block on.
    let colour_terminal = env::var("TERM").is_ok_and(|term| term == "xterm-256color")
        && crate::term::terminal_stdout_colour_level() == Some(3)
        && !variable_set("NO_COLOR")
        && !variable_set("FORCE_COLOR")
        && !variable_set("NODE_DISABLE_COLORS")
        && !variable_set("INK_SCREEN_READER")
        && stdin_can_be_polled();

    // The foreground job of a terminal it can open: a background one that touched the terminal would be stopped.
    if !colour_terminal || !crate::tty::live_output(crate::tty::Stream::Stdout) {
        return decline(reason::RUN_TERMINAL_ENVIRONMENT);
    }

    let (columns, rows) = ratatui::crossterm::terminal::size().ok()?;

    Some(Terminal { columns, rows })
}

/// The part of the context only the process knows: where the output goes, which variables are set,
/// who started the binary. The workspace is looked at later. `None` means "Node answers".
fn environment_look(args: &[String]) -> Option<(Look, Setting, Option<Terminal>)> {
    let setting = setting()?;
    let on_terminal = std::io::stdout().is_terminal() || std::io::stderr().is_terminal();

    #[cfg(unix)]
    let terminal = if on_terminal { Some(terminal_facts(setting)?) } else { None };
    #[cfg(not(unix))]
    let terminal: Option<Terminal> = if on_terminal { return None } else { None };

    // `VIS_CLI_TEST` is Node's own "print no notice" switch: a piped run leaves it to Node, a terminal run needs it.
    if NODE_ONLY_VARIABLES.iter().any(|name| variable_set(name) && !(terminal.is_some() && *name == "VIS_CLI_TEST")) {
        return None;
    }

    if !node_options_are_inert(env::var_os("NODE_OPTIONS").as_deref()) {
        return decline(reason::RUN_NODE_OPTIONS);
    }

    // Windows names its variables without regard to case, and Node reads `process.env.CEREBRO_*` the same way.
    if env::vars_os().any(|(key, _)| key.to_str().is_some_and(|key| is_cerebro_variable(key, cfg!(windows)))) {
        return None;
    }

    if matches!(env::var("NODE_ENV").as_deref(), Ok("debug" | "test")) {
        return None;
    }

    // The renderer's colour follows the same detection as pail's: any level above 0 prints the same
    // sixteen-colour codes, `None` is a case only Node can decide. The run prints no pail header and so no pail
    // clock, which is the one thing `piped_colour_level` leaves to Node on Windows for; off Windows the two are the
    // same call. The live view of a terminal draws in colour whatever this says (its own gate is `terminal_facts`).
    let colour = terminal.is_some() || term::piped_stdout_colour_level(args)? > 0;

    Some((Look { colour, unicode: crate::term::unicode_symbols(), grouping: Grouping::detect() }, setting, terminal))
}

thread_local! {
    /// The reason the attempt gave up for, when it knows one worth naming: the hand-over to Node names it.
    static DECLINED: Cell<Option<&'static str>> = const { Cell::new(None) };
}

/// Gives up on the native answer and remembers why, for [`declined_reason`].
pub(super) fn decline<T>(reason: &'static str) -> Option<T> {
    DECLINED.set(Some(reason));

    None
}

/// The reason [`gates`] gave up for, when it named one.
pub(super) fn declined_reason() -> Option<&'static str> {
    DECLINED.get()
}

/// `process.arch` and `process.platform` as Node names them; anything else is Node's.
fn node_environment() -> Option<(&'static str, &'static str)> {
    let arch = match env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => return None,
    };
    let platform = match env::consts::OS {
        "macos" => "darwin",
        "linux" => "linux",
        "windows" => "win32",
        _ => return None,
    };

    Some((arch, platform))
}

/// `process.version` as a recorded value: `v22.1.0` style, nothing that would need escaping.
pub(super) fn node_version_text(version: &str) -> Option<String> {
    let digits = version.strip_prefix('v')?;

    (!digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+')))
    .then(|| version.to_owned())
}

/// `process.version` of the Node that runs the launcher, `v22.1.0` style. The launcher hand-off sets it
/// (`node_contract::init` drops it for any other start), so a binary started on its own has none and asks the
/// Node it would delegate to (see [`super::probe_and_recheck`]).
fn launcher_node_version() -> Option<String> {
    node_version_text(&env::var("VIS_NODE_VERSION").ok()?)
}

fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn modified_ms(path: &Path) -> Option<f64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;

    Some(modified.duration_since(UNIX_EPOCH).ok()?.as_secs_f64() * 1000.0)
}

/// `checkLockfileFreshness` for a pnpm workspace, answering only "passes": every other outcome (an
/// uninitialised install, a lockfile newer than the install) is an error Node reports with a stack
/// trace, and goes to Node.
pub(super) fn lockfile_is_fresh(root: &Path) -> bool {
    if OTHER_LOCKFILES.iter().any(|name| exists(&root.join(name))) {
        return false;
    }

    let lockfile = root.join("pnpm-lock.yaml");
    let copy = root.join("node_modules/.pnpm/lock.yaml");
    let markers = [
        root.join("node_modules/.modules.yaml"),
        copy.clone(),
        root.join("node_modules/.pnpm-workspace-state-v1.json"),
    ];
    let freshest =
        markers.iter().filter(|marker| marker.exists()).filter_map(|marker| modified_ms(marker)).reduce(f64::max);

    let Some(freshest) = freshest else { return false };

    // Byte equality with the copy pnpm keeps proves the install matches, whatever the times say.
    if let (Ok(lock), Ok(installed)) = (fs::read(&lockfile), fs::read(&copy)) {
        if lock == installed {
            return true;
        }
    }

    let Some(lockfile_ms) = modified_ms(&lockfile) else { return false };

    // One millisecond of margin towards Node, which compares floating point times.
    lockfile_ms <= freshest + MTIME_SKEW_MS - 1.0
}

/// Whether Node's background sweep (`Cache.removeOldEntries`) would delete anything: a top-level entry
/// other than a dot file or the `v2` store whose modification time is older than the window. Node removes
/// them while it runs, so a run that skipped that would leave a different cache behind, and an expired
/// entry it looks up is a hit or a miss depending on a race.
pub(super) fn nothing_to_sweep(cache: &Path) -> bool {
    let Ok(entries) = fs::read_dir(cache) else { return false };
    let limit = DEFAULT_MAX_CACHE_AGE.saturating_sub(SWEEP_MARGIN);

    for entry in entries {
        let Ok(entry) = entry else { return false };
        if !is_sweep_candidate(&entry.file_name()) {
            continue;
        }

        // `stat` follows links, as Node's does; an entry that cannot be read is skipped by Node.
        let Ok(modified) = fs::metadata(entry.path()).and_then(|metadata| metadata.modified()) else { continue };

        if SystemTime::now().duration_since(modified).is_ok_and(|age| age > limit) {
            return false;
        }
    }

    true
}

/// The directory `vis service` registers the workspace at `root`'s services in, which the Node run reads, and makes, on
/// every run (`getRegistryDir`): `<home>/.vis/workspaces/<the first 12 hex digits of the SHA-256 of the root>/services`.
/// `None` without a `HOME` to put it under.
#[cfg(unix)]
fn service_registry(root: &Path) -> Option<PathBuf> {
    use sha2::{Digest, Sha256};

    let home = env::var_os("HOME").filter(|home| !home.is_empty())?;
    let digest = Sha256::digest(root.to_str()?.as_bytes());
    let bucket: String = digest.iter().take(6).map(|byte| format!("{byte:02x}")).collect();

    Some(Path::new(&home).join(".vis").join("workspaces").join(bucket).join("services"))
}

/// Whether no service is registered in `registry`: it does not exist yet, or it is a directory with no `*.json` entry.
/// Anything else (an entry, or a path Node could not make a directory of) is Node's.
#[cfg(unix)]
fn no_registered_services(registry: &Path) -> bool {
    match fs::read_dir(registry) {
        Ok(entries) => entries
            .into_iter()
            .all(|entry| entry.is_ok_and(|entry| !entry.file_name().to_string_lossy().ends_with(".json"))),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Makes the service registry as Node does on every run. False when it cannot be made, which Node reports.
pub(super) fn make_service_registry(registry: Option<&Path>) -> bool {
    registry.is_none_or(|registry| fs::create_dir_all(registry).is_ok())
}

/// What the process and the working directory settle before any workspace file is read.
pub(super) struct Gates {
    pub(super) look: Look,
    /// The terminal the live view would be drawn on, for a run that is on one; `None` for a piped run.
    pub(super) terminal: Option<Terminal>,
    pub(super) arch: &'static str,
    pub(super) platform: &'static str,
    /// `process.version` of the launcher that started the binary. A start without one asks the Node it would
    /// delegate to, after the hits.
    pub(super) launcher_version: Option<String>,
    pub(super) root: PathBuf,
    pub(super) pins: Pins,
    pub(super) cache: PathBuf,
    /// The workspace's service registry, which an answered run makes; `None` on Windows, where it is not looked at.
    pub(super) services: Option<PathBuf>,
    /// The outputs the config's `tasks` block declares, by target; `None` for a config without one. A run with this
    /// set answers only when every task hits.
    pub(super) declared: Option<DeclaredOutputs>,
    /// The `dependsOn` the config declares for each target, as the parser reads it.
    pub(super) depends_on: DeclaredDependsOn,
    /// The keys of the config the live view reads; the defaults for a piped run.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(super) live: LiveSettings,
    /// The targets the config makes persistent (a terminal run only; empty for a piped one).
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(super) persistent: Persistent,
}

/// The checks `vis run` makes before it reads the workspace: the environment, a root that is the working directory with
/// no Deno file at or above it and a config that cannot change the run (or none, in CI), a fresh lockfile, and no
/// legacy task-runner directory or run history. The cache directory need not exist: a run of tasks that miss creates
/// it, as Node does. `None` means "Node answers".
pub(super) fn gates(args: &[String]) -> Option<Gates> {
    let (look, setting, terminal) = environment_look(args)?;
    let (arch, platform) = node_environment()?;
    let launcher_version = match env::var_os("VIS_NODE_VERSION") {
        Some(_) => Some(launcher_node_version()?),
        None => None,
    };

    // The root is the working directory, with no Deno file at or above it.
    let root = env::current_dir().ok()?;

    let quiet =
        if terminal.is_some() { quiet_warnings_and_files(&root, &root) } else { quiet_streams_and_files(&root, &root) };

    if !cwd_is_pnpm_root(&root) || !quiet {
        return None;
    }

    // Windows is answered only without a config: what a config adds has not been compared with Node's there.
    let (config, live, persistent) = match crate::vis_config::read_run_config(&root, terminal.is_some()) {
        (RunConfig::Declined(reason), ..) => return decline(reason),
        (RunConfig::Inert | RunConfig::Outputs(_) | RunConfig::Edges(..), ..) if cfg!(windows) => {
            return decline(reason::RUN_CONFIG_NOT_INERT)
        }
        found => found,
    };

    // Outside CI Node names a missing config in a notice, which no answer here reproduces.
    if setting == Setting::OutsideCi && config == RunConfig::Absent {
        return decline(reason::RUN_OUTSIDE_CI_NO_CONFIG);
    }

    if [".task-runner", ".task-runner-cache", ".vis/runs"].iter().any(|name| exists(&root.join(name)))
        || !lockfile_is_fresh(&root)
    {
        return None;
    }

    // The pins Node's toolchain preflight reads; the ones this module cannot decide send the run to Node.
    let pins = Pins::read(&root)?;

    // Windows is answered only where nothing is asked of a process. A pinned tool is found by splitting `PATH` on `:`
    // and by an executable bit, and Node's own version is asked of `node` the same way, which on Windows (a `;`
    // separated `PATH`, `.cmd` shims, version managers) is not the lookup Node makes and has never been compared with
    // it. So a workspace with a pin, and a start without the launcher (which supplies Node's version), stay in Node.
    if cfg!(windows) && (!pins.is_empty() || launcher_version.is_none()) {
        return None;
    }

    let cache = default_task_cache_directory(&root)?;

    // A registered service can put variables into a task's environment and print about its state.
    #[cfg(unix)]
    let services = {
        let registry = service_registry(&root)?;

        if !no_registered_services(&registry) {
            return decline(reason::RUN_REGISTERED_SERVICES);
        }

        Some(registry)
    };
    #[cfg(not(unix))]
    let services = None;

    let (declared, depends_on) = match config {
        RunConfig::Outputs(declared) => (Some(declared), DeclaredDependsOn::default()),
        RunConfig::Edges(declared, depends_on) => (Some(declared), depends_on),
        _ => (None, DeclaredDependsOn::default()),
    };

    Some(Gates {
        look,
        terminal,
        arch,
        platform,
        launcher_version,
        root,
        pins,
        cache,
        services,
        declared,
        depends_on,
        live,
        persistent,
    })
}
