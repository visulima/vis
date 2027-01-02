//! Handing a run to the Node CLI, and the facts about the Node process the native commands share.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::io::Write;
use std::process::{exit, Command, ExitStatus};

use crate::error::WrapperError;

/// `EX_SOFTWARE` from sysexits.h — the quiet "the binary declined this run" status the parity tests read.
const EX_SOFTWARE: i32 = 70;

/// Set to `1` by the parity tests: a run that cannot be handed to Node then ends silently with [`EX_SOFTWARE`], so a
/// declined invocation is told apart from a native answer. Nobody else sets it.
const PARITY_DECLINE: &str = "VIS_PARITY_DECLINE";

/// A file path: every hand-over appends one `command<TAB>kind<TAB>reason` line to it (see [`log_decline`]). The decline
/// census sets it for the parity suites; nobody else does.
const DECLINE_LOG: &str = "VIS_DECLINE_LOG";

/// The Node executable the launcher named in `VIS_NODE`, or `node` from `PATH` when it is unset or empty (a binary run
/// directly, without the launcher).
pub(crate) fn node_program() -> OsString {
    node_program_from(env::var_os("VIS_NODE"))
}

fn node_program_from(value: Option<OsString>) -> OsString {
    value.filter(|value| !value.is_empty()).unwrap_or_else(|| OsString::from("node"))
}

/// Why a run goes to Node. Every hand-over names one, so the shapes still waiting for a native answer can be
/// told apart from the ones that never get one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `R`, ruled: Node owns the command for good (`fmt`, `lint`, `generate`, `release publish`, …).
    Ruled,
    /// `J`, user JavaScript or a terminal UI: a `vis.config` or plugin that is not a literal, a prompt. Node runs as
    /// a named helper.
    Js,
    /// `P`, parity fallback: a shape the binary does not answer natively yet. The only kind meant to go away.
    Parity,
}

/// The reasons of a hand-over that is not a parity gap, for the sites that carry the reason as text and name the
/// kind with [`Kind::of`]. Each is spelled once, where the decline is raised and where the kind is told.
pub(crate) mod reason {
    /// A `vis.config` that is not a literal: user JavaScript.
    pub(crate) const CONFIG_NEEDS_NODE: &str = "the config needs Node";
    /// A `vis.config` that only Node reads exactly: user JavaScript.
    pub(crate) const CONFIG_ONLY_NODE_READS: &str = "a vis.config that only Node reads exactly";
    /// A `vis.config` that Node must evaluate, or prints about: user JavaScript.
    pub(crate) const CONFIG_NODE_EVALUATES: &str = "a vis.config that Node must evaluate, or prints about";
    /// A literal `vis.config` that sets something only Node handles (a key it owns, a form or shape the native
    /// reader does not take): a parity gap, so [`Kind::of`] does not name it.
    pub(crate) const CONFIG_STATIC_NODE_ONLY: &str = "a literal vis.config with a setting or shape only Node handles";
    /// A literal `vis.config` for a cached `run` that sets a key outside the list of keys that cannot change such a run
    /// (or sets one with another shape, or sits above the root, or has a name whose loading depends on the package or is
    /// no load at all: `.json`, `.js`, `.cts`, `.cjs`): a parity gap, so [`Kind::of`] does not name it.
    pub(crate) const RUN_CONFIG_NOT_INERT: &str = "a vis.config with a setting that can change a cached run";
    /// A piped `run` outside CI in a project with no `vis.config`: Node prints a notice before the run. Those projects
    /// stay Node's for now, so a parity gap.
    pub(crate) const RUN_OUTSIDE_CI_NO_CONFIG: &str = "a piped run outside CI with no vis.config: Node prints a notice";
    /// The questions Node asks on a terminal when `init` is run by hand: a terminal UI.
    pub(crate) const INIT_PROMPT: &str = "stdin is a terminal: Node asks the questions";
    /// A prompt Node shows before it edits: a terminal UI.
    pub(crate) const PROMPT_BEFORE_EDIT: &str = "stdin is a terminal: Node asks before it edits";
    /// A changelog formatter other than the default: Node's for good.
    pub(crate) const CHANGELOG_FORMATTER: &str = "a changelog formatter other than the default";
    /// `attest verify`, whose one implementation is Node's.
    pub(crate) const ATTEST_VERIFY_LEAF: &str = "the subject is named like the `verify` leaf";
    /// A local `.bin` command on a platform where Node itself starts only a `.exe` shim directly: a parity gap.
    pub(crate) const EXEC_LOCAL_BIN_PLATFORM: &str = "a local `.bin` command on a platform other than unix";
    /// An `exec` whose arguments, working directory or `PATH` are not UTF-8, that has a `Path` variable beside
    /// `PATH`, or that has no readable working directory: Node decodes, rewrites or fails on them, which a parity
    /// gap leaves to it.
    pub(crate) const EXEC_LOCAL_BIN_TEXT: &str =
        "an `exec` with text, a `Path` variable or a working directory that Node reads differently";
    /// An `exec` with an option or word before the command that the command does not know, an option that changes
    /// what Node prints or sets for the program (`--verbose`, `--no-color`, ...), a value Node's parser reads
    /// differently, or a word after the command that it reads itself (`-v`, `--no-color`, `--`, ...): a parity gap.
    pub(crate) const EXEC_OPTION: &str = "an `exec` option or word that Node's parser reads";
    /// A local `.bin` file that cannot be started (no execute bit, a directory, a missing interpreter) or that has
    /// no interpreter line: Node prints its own error, a parity gap.
    pub(crate) const EXEC_LOCAL_BIN_START: &str = "a local `.bin` file that cannot be started";
    /// `install` with the lockfile check and a flag that lets the manager write the lockfile (`--no-frozen-lockfile`
    /// without `--ci`, `--lockfile-only`): Node checks the written lockfile after the install, and fails open only when a
    /// registry request throws. The binary reads fewer answers exactly than `fetch` does (a redirect, a byte-order mark,
    /// a publish time in another form), and after the install it can no longer hand over. A parity gap.
    pub(crate) const INSTALL_LOCKFILE_CHANGES: &str =
        "`install` lets the manager change the lockfile, which Node checks again after the install";
    /// `install` without `--offline` for a manager whose lockfile the binary does not read (npm, yarn and bun): Node
    /// checks that lockfile against the release-age and trust policies around the manager, and a hand-over after the
    /// manager started would install twice. A parity gap: only the pnpm lockfile is read natively.
    pub(crate) const INSTALL_LOCKFILE_UNREAD: &str =
        "`install` checks a lockfile the binary does not read against the release-age and trust policies";
    /// `add --save-types`, which reads the installed packages and asks the registry after the manager ran: Node's for good.
    pub(crate) const ADD_SAVE_TYPES: &str = "`add --save-types` reads the installed packages after the manager ran";
    /// A `NODE_OPTIONS` setting other than the heap sizes: the Node CLI runs a preload or a loader, reads an env file
    /// or prints in its own process, which the binary does not. A parity gap.
    pub(crate) const RUN_NODE_OPTIONS: &str = "a NODE_OPTIONS setting other than the heap sizes";
    /// A service registered for the workspace (`vis service`): the Node run reads the registry and may hand a task the
    /// service's variables or print about it. A parity gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_REGISTERED_SERVICES: &str = "a service registered for the workspace";
    /// A run of several tasks that does not only hit (or takes `--no-cache` or `--parallel`) in a workspace whose
    /// projects depend on each other in a way the binary does not read: a cycle in the project graph (Node's start order
    /// there depends on where its walk enters the cycle), a graph it cannot read, or a terminal run over projects that
    /// depend on each other. A parity gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_MISS_DEPENDENCIES: &str =
        "a run of several tasks that misses the cache or takes a flag, in a workspace whose projects depend on each other";
    /// A run of several tasks that all hit the cache, in a workspace whose project graph the binary does not read (a
    /// cycle, or a graph it cannot read): Node starts the projects that depend on others first and the binary cannot tell
    /// its order there. A parity gap.
    pub(crate) const RUN_HIT_DEPENDENCIES: &str =
        "a run of several cached tasks in a workspace whose projects depend on each other";
    /// A task graph the config builds that the binary does not answer: a cycle, a selector that matches no project (Node warns
    /// for each task that declares it), another warning, a script it cannot run as it is, a task it cannot key, or a target
    /// name Node reads as a project and a target. A parity gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_TASK_GRAPH: &str = "a task graph of the config that the binary does not answer";
    /// A run on a terminal of a long-lived target whose tasks depend on others: the view draws tasks that wait for each other, but
    /// not servers that do. A parity gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_TERMINAL_DEPENDENCIES: &str = "a terminal run of tasks that depend on each other";
    /// Task ids whose start order the binary cannot decide: a locale with a collation of its own, or two ids that
    /// compare equal. A parity gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_MISS_ORDER: &str = "task ids whose start order the binary cannot decide";
    /// A task that misses the cache on Windows: starting it has not been compared with Node there. A parity gap.
    pub(crate) const RUN_MISS_PLATFORM: &str = "a task that misses the cache on a platform other than unix";
    /// An npm `script-shell` setting, or a setting that moves npm's config files, that the binary cannot rule out: the
    /// task would start under another shell. A parity gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_MISS_SCRIPT_SHELL: &str = "an npm script-shell setting the binary cannot rule out";
    /// A run in which a task runs while another hits an entry that holds outputs: Node restores them between the
    /// hit's start line and its end line, beside the task that runs, which the binary does not order as Node does. A
    /// parity gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_OUTPUTS_HIT_BESIDE_MISS: &str =
        "a cache hit that restores outputs in a run that is not only hits, or that takes a flag";
    /// A declared task output of a form the binary cannot show to list what Node lists (an absolute path, a `..`, a
    /// negation, `{ auto: true }`, an extended glob, a class or brace form it does not read, a glob that starts at
    /// the workspace root), or outputs of one task that reach into another project in a run of several tasks. A parity
    /// gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_OUTPUTS_FORM: &str = "a declared task output the binary cannot resolve as Node does";
    /// A glob among the declared task outputs, on a Node whose `fs.glob` the binary does not follow (it follows 24.22
    /// and later 24.x, and 26.12 and later 26.x): the files a glob lists differ between Node versions. A parity gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_OUTPUTS_GLOB_NODE: &str =
        "a glob among the declared task outputs on a Node the binary does not follow";
    /// A hit whose outputs the binary cannot restore as Node does: a manifest it cannot read as paths, a path that is
    /// not a plain path below the workspace root or that reaches the cache or `.vis`, or, in a run of several tasks,
    /// a path outside its own project or projects inside each other, where one restore could change another task's
    /// key or race it. A parity gap.
    pub(crate) const RUN_OUTPUTS_RESTORE: &str = "a cache hit whose outputs the binary cannot restore as Node does";
    /// A hit whose outputs cannot be restored for want of a lock: another restore holds one, or the lock files cannot be
    /// made or taken. Node waits for the lock and, when it stays unavailable, runs the task instead of reporting a hit
    /// whose outputs are missing, which the binary does not do before the first restore. A parity gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_OUTPUTS_LOCKED: &str =
        "a cache hit whose outputs cannot be restored because a lock is not available";
    /// An environment the binary cannot hand the task as Node would: a variable that is not text, no `PATH` or
    /// `VIS_VERSION`, or a macOS text encoding variable the Node runtime rewrites. A parity gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_MISS_ENVIRONMENT: &str = "an environment the binary cannot hand a task the way Node does";
    /// A task id, input path or cache directory the notices of a run that misses would print in characters whose width the
    /// binary does not know. A parity gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_MISS_INPUT_PATHS: &str = "a task id or input path with characters the binary does not lay out";
    /// A cache directory or a `.vis` directory the binary cannot create or write: Node prints its own warning. A parity
    /// gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_MISS_NOT_WRITABLE: &str = "a cache or `.vis` directory the binary cannot write";
    /// A `run` on a terminal without `VIS_CLI_TEST`: Node prints a tip, the sponsor line, an upgrade notice or an MCP
    /// promo after the view (random or fetched over the network), which the native live view does not print. Until it
    /// does, only a run that sets the variable Node itself reads to print none is answered. A parity gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_TERMINAL_NOTICES: &str = "a run on a terminal: Node prints a tip or notice after the view";
    /// A `run` on a terminal whose environment the live view was not compared with (`TERM`, `COLORTERM`, `NO_COLOR`,
    /// `FORCE_COLOR`, streams that are not all terminals, a process that is not the foreground job). A parity gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_TERMINAL_ENVIRONMENT: &str = "a run on a terminal the native live view was not compared with";
    /// A `run` on a terminal that the live view does not run (a flag, a hit that holds outputs to restore): the views of
    /// `--parallel` and `--no-cache`, and of outputs, are later slices. A parity gap. (The text is the one the decline log
    /// and the tests have spelled since slice 1, when only a run of hits was answered.)
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_TERMINAL_RUN: &str = "a run on a terminal that is not only cache hits";
    /// A run on a terminal that the live view does not draw as Node does (a title or footer that wraps, a
    /// list that scrolls, a terminal too small, an output with escape sequences, a window title it will not write, a
    /// question Node asks first). A parity gap.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) const RUN_TERMINAL_VIEW: &str =
        "a run on a terminal that the native live view does not draw as Node does";
}

/// The reason a `vis.config` that `state` describes is handed to Node: `evaluated` (user JavaScript, `J`) when Node must
/// evaluate it, else `literal` for a static config the native path cannot answer for (`P`, unless the caller names a
/// reason that [`Kind::of`] maps otherwise).
pub(crate) fn config_reason(
    state: &crate::vis_config::ConfigState,
    evaluated: &'static str,
    literal: &'static str,
) -> &'static str {
    if matches!(state, crate::vis_config::ConfigState::Dynamic) {
        evaluated
    } else {
        literal
    }
}

impl Kind {
    /// The kind of a hand-over that carries its reason as text: a [`reason`] named above, else a parity gap.
    pub(crate) fn of(text: &str) -> Self {
        match text {
            reason::CONFIG_NEEDS_NODE
            | reason::CONFIG_ONLY_NODE_READS
            | reason::CONFIG_NODE_EVALUATES
            | reason::INIT_PROMPT
            | reason::PROMPT_BEFORE_EDIT => Self::Js,
            reason::CHANGELOG_FORMATTER | reason::ATTEST_VERIFY_LEAF | reason::ADD_SAVE_TYPES => Self::Ruled,
            _ => Self::Parity,
        }
    }

    /// The one letter `VIS_DEBUG_DECLINE` prints.
    pub(crate) const fn letter(self) -> char {
        match self {
            Self::Ruled => 'R',
            Self::Js => 'J',
            Self::Parity => 'P',
        }
    }
}

/// One line of the decline log: the command, the kind letter and the reason, tab separated. A tab or a line break in
/// the reason would split the line, so each becomes a space.
fn decline_line(command: &str, kind: Kind, reason: &str) -> String {
    let reason: String = reason.chars().map(|c| if matches!(c, '\t' | '\n' | '\r') { ' ' } else { c }).collect();

    format!("{command}\t{}\t{reason}\n", kind.letter())
}

/// Append the hand-over to the file `VIS_DECLINE_LOG` names, when it is set. The file is opened for append and the
/// line goes out in one write, so concurrent runs add whole lines; a failure to write is ignored, because the run is
/// about to go to Node and the log is only a measurement.
fn log_decline(reason: &str, kind: Kind) {
    let Some(path) = env::var_os(DECLINE_LOG).filter(|path| !path.is_empty()) else {
        return;
    };
    let args: Vec<String> = env::args_os().skip(1).map(|argument| argument.to_string_lossy().into_owned()).collect();
    let line = decline_line(&crate::route::command_label(&args), kind, reason);

    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
    }
}

/// Hand the run to Node, after naming the reason and its [`Kind`] on stderr when `VIS_DEBUG_DECLINE` is set (to
/// anything but `0` or the empty string). Nothing is printed otherwise, so the delegated run's stderr stays
/// Node's alone. When `VIS_DECLINE_LOG` names a file the hand-over is also appended there.
pub(crate) fn delegate_because<S: AsRef<OsStr>>(reason: &str, kind: Kind, args: &[S]) -> ! {
    if env::var_os("VIS_DEBUG_DECLINE").is_some_and(|value| !value.is_empty() && value != "0") {
        eprintln!("vis: handing the run to Node: [{}] {reason}", kind.letter());
    }

    log_decline(reason, kind);

    delegate(args)
}

/// Hand the full argv off to the Node CLI, inheriting stdio and forwarding the
/// child's exit status. Never returns.
fn delegate<S: AsRef<OsStr>>(args: &[S]) -> ! {
    let node = node_program();

    let entry = match env::var("VIS_FALLBACK_ENTRY") {
        Ok(path) => path,
        Err(_) => {
            cannot_delegate("the Node CLI entry is not set (VIS_FALLBACK_ENTRY)");
        }
    };

    // stdio is inherited by default, so the child shares the controlling
    // terminal and process group — Ctrl-C / SIGINT reach it directly.
    let mut command = Command::new(&node);

    command.arg(&entry).args(args);

    // The failure is the one thing the user acts on; the program path and the OS error stay out of the line.
    let _ = run_in_place(&mut command);

    cannot_delegate("Node could not be started. Install Node.js, or set VIS_NODE to its location");
}

/// End a run that has to go to Node but cannot: one named reason on stderr and exit 127, the status of the other
/// launch failures. Under [`PARITY_DECLINE`] it is the silent exit 70 instead.
fn cannot_delegate(reason: &str) -> ! {
    if env::var_os(PARITY_DECLINE).is_some_and(|value| value == "1") {
        exit(EX_SOFTWARE);
    }

    WrapperError::needs_node(reason).exit()
}

/// Run `command` so that its process is the one the caller is waiting on, and
/// never returns on success. On Unix this replaces this process with the child
/// (`exec`), so a timeout or signal sent to the `vis` PID reaches the Node CLI
/// itself; a parent that kills only the launcher would otherwise leave Node
/// running with the caller's output pipes open. Elsewhere the child is spawned,
/// waited for, and its status forwarded. Only returns the error if the child
/// could not be started.
pub(crate) fn run_in_place(command: &mut Command) -> std::io::Error {
    use std::io::Write;

    // `exec` skips Rust's stdio flush, so anything still buffered would be lost.
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;

        command.exec()
    }

    #[cfg(not(unix))]
    {
        match command.status() {
            Ok(status) => exit(node_exit_code(status)),
            Err(error) => error,
        }
    }
}

/// The exit code Node ends with for a child it ran with `spawnSync`: the child's own status, and 1 for one
/// that was killed by a signal (`result.status ?? 1`). The commands that mirror a Node handler use this.
pub(crate) fn node_exit_code(status: ExitStatus) -> i32 {
    status.code().unwrap_or(1)
}

#[cfg(test)]
mod kind_tests {
    use super::*;

    #[test]
    fn a_named_reason_has_its_kind_and_any_other_is_a_parity_gap() {
        assert_eq!(Kind::of(reason::CONFIG_NEEDS_NODE), Kind::Js);
        assert_eq!(Kind::of(reason::PROMPT_BEFORE_EDIT), Kind::Js);
        assert_eq!(Kind::of(reason::INIT_PROMPT), Kind::Js);
        assert_eq!(Kind::of(reason::CONFIG_STATIC_NODE_ONLY), Kind::Parity);
        assert_eq!(Kind::of(reason::RUN_CONFIG_NOT_INERT), Kind::Parity);
        assert_eq!(Kind::of(reason::RUN_OUTSIDE_CI_NO_CONFIG), Kind::Parity);
        assert_eq!(Kind::of(reason::CHANGELOG_FORMATTER), Kind::Ruled);
        assert_eq!(Kind::of(reason::ATTEST_VERIFY_LEAF), Kind::Ruled);
        assert_eq!(Kind::of(reason::ADD_SAVE_TYPES), Kind::Ruled);
        assert_eq!(Kind::of("a shape nobody named"), Kind::Parity);
    }

    #[test]
    fn a_config_is_user_javascript_only_when_node_must_evaluate_it() {
        use crate::vis_config::ConfigState;

        let literal = ConfigState::Static(serde_json::json!({ "security": {} }));

        let reason_of =
            |state: &ConfigState| config_reason(state, reason::CONFIG_NODE_EVALUATES, reason::CONFIG_STATIC_NODE_ONLY);

        assert_eq!(reason_of(&ConfigState::Dynamic), reason::CONFIG_NODE_EVALUATES);
        assert_eq!(Kind::of(reason_of(&ConfigState::Dynamic)), Kind::Js);
        assert_eq!(reason_of(&literal), reason::CONFIG_STATIC_NODE_ONLY);
        assert_eq!(Kind::of(reason_of(&literal)), Kind::Parity);
    }

    #[test]
    fn the_decline_line_keeps_one_reason_on_one_line() {
        assert_eq!(decline_line("list", Kind::Parity, "a shape"), "list\tP\ta shape\n");
        assert_eq!(
            decline_line("cache clean", Kind::Ruled, "two\nlines\tand a tab"),
            "cache clean\tR\ttwo lines and a tab\n"
        );
    }

    /// Every `reason` constant is classified here on purpose: a new one fails this test until it is listed with its kind,
    /// so a reason cannot join `Kind::of` (or fall to its `Parity` default) unnoticed.
    #[test]
    fn every_reason_constant_has_a_deliberate_kind() {
        macro_rules! classified {
            ($($name:ident => $kind:expr),* $(,)?) => {
                [$((stringify!($name), reason::$name, $kind)),*]
            };
        }

        let table = classified! {
            CONFIG_NEEDS_NODE => Kind::Js,
            CONFIG_ONLY_NODE_READS => Kind::Js,
            CONFIG_NODE_EVALUATES => Kind::Js,
            CONFIG_STATIC_NODE_ONLY => Kind::Parity,
            RUN_CONFIG_NOT_INERT => Kind::Parity,
            RUN_OUTSIDE_CI_NO_CONFIG => Kind::Parity,
            INIT_PROMPT => Kind::Js,
            PROMPT_BEFORE_EDIT => Kind::Js,
            CHANGELOG_FORMATTER => Kind::Ruled,
            ATTEST_VERIFY_LEAF => Kind::Ruled,
            EXEC_LOCAL_BIN_PLATFORM => Kind::Parity,
            EXEC_LOCAL_BIN_TEXT => Kind::Parity,
            EXEC_OPTION => Kind::Parity,
            EXEC_LOCAL_BIN_START => Kind::Parity,
            ADD_SAVE_TYPES => Kind::Ruled,
            INSTALL_LOCKFILE_CHANGES => Kind::Parity,
            INSTALL_LOCKFILE_UNREAD => Kind::Parity,
            RUN_NODE_OPTIONS => Kind::Parity,
            RUN_REGISTERED_SERVICES => Kind::Parity,
            RUN_MISS_DEPENDENCIES => Kind::Parity,
            RUN_HIT_DEPENDENCIES => Kind::Parity,
            RUN_TERMINAL_DEPENDENCIES => Kind::Parity,
            RUN_TASK_GRAPH => Kind::Parity,
            RUN_OUTPUTS_HIT_BESIDE_MISS => Kind::Parity,
            RUN_OUTPUTS_FORM => Kind::Parity,
            RUN_OUTPUTS_GLOB_NODE => Kind::Parity,
            RUN_OUTPUTS_RESTORE => Kind::Parity,
            RUN_OUTPUTS_LOCKED => Kind::Parity,
            RUN_MISS_ORDER => Kind::Parity,
            RUN_MISS_PLATFORM => Kind::Parity,
            RUN_MISS_SCRIPT_SHELL => Kind::Parity,
            RUN_MISS_ENVIRONMENT => Kind::Parity,
            RUN_MISS_INPUT_PATHS => Kind::Parity,
            RUN_MISS_NOT_WRITABLE => Kind::Parity,
            RUN_TERMINAL_NOTICES => Kind::Parity,
            RUN_TERMINAL_ENVIRONMENT => Kind::Parity,
            RUN_TERMINAL_RUN => Kind::Parity,
            RUN_TERMINAL_VIEW => Kind::Parity,
        };

        for (name, text, kind) in table {
            assert_eq!(Kind::of(text), kind, "{name}");
        }

        // A Windows checkout has CRLF line ends, which the module's closing brace is searched without.
        let source = include_str!("process.rs").replace("\r\n", "\n");
        let module = source
            .split("pub(crate) mod reason {")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .expect("the reason module");
        let mut declared: Vec<&str> = module
            .lines()
            .filter_map(|line| line.trim().strip_prefix("pub(crate) const ")?.split(':').next())
            .collect();
        let mut listed: Vec<&str> = table.iter().map(|(name, ..)| *name).collect();

        declared.sort_unstable();
        listed.sort_unstable();

        assert_eq!(declared, listed, "a `reason` constant is missing from, or only in, the table above");
    }

    #[test]
    fn the_letters_are_r_j_and_p() {
        assert_eq!([Kind::Ruled, Kind::Js, Kind::Parity].map(Kind::letter), ['R', 'J', 'P']);
    }
}

#[cfg(test)]
mod program_tests {
    use super::*;

    #[test]
    fn the_launchers_node_is_used_and_an_unset_or_empty_one_is_node_from_path() {
        assert_eq!(node_program_from(Some("/opt/node/bin/node".into())), "/opt/node/bin/node");
        assert_eq!(node_program_from(None), "node");
        assert_eq!(node_program_from(Some(OsString::new())), "node");
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_unicode_is_kept() {
        use std::os::unix::ffi::OsStringExt;

        let path = OsString::from_vec(b"/opt/n\xffde/node".to_vec());

        assert_eq!(node_program_from(Some(path.clone())), path);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    use super::*;

    #[test]
    fn a_child_ends_with_its_status_and_a_killed_child_with_one() {
        assert_eq!(node_exit_code(ExitStatus::from_raw(3 << 8)), 3);
        assert_eq!(node_exit_code(ExitStatus::from_raw(0)), 0);
        // Killed by SIGKILL: Node's `result.status` is null, which its handlers turn into 1.
        assert_eq!(node_exit_code(ExitStatus::from_raw(9)), 1);
    }
}
