//! What the commands that run a package manager share. `install`, `add`, `info` and `dlx` share the gates that decide
//! whether the native path may run the manager, the notices Node prints first, and the start-up environment Node gives
//! the manager ([`ManagerRun`]); `exec`, `pm` and the pm family share [`run_resolved`].

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{exit, Command, Stdio};

use vis_core::detect::{detect_package_manager, DetectPackageManagerOptions};

use vis_core::resolve::ResolvedCommand;

use crate::clap_tree::{self, Outcome, Parsed};
use crate::error::WrapperError;
use crate::pail::Layout;
use crate::root_search::{self, read_json};
use crate::vis_config::{self, ConfigState};

/// Where Node finds the workspace root, as far as the native path needs to know.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Root {
    /// Node finds no monorepo root: it loads no config, runs no plugin, and installs in the working directory.
    None,
    /// The working directory is the monorepo root: Node loads the config there and its plugins run.
    Here,
}

/// What the gates settle for a native run, before the command's own flags and arguments come in.
pub(crate) struct Setup {
    pub(crate) cwd: PathBuf,
    /// The manager Node would pick for `cwd`, and its version (`latest` when unknown, `1.x` for a classic `yarn.lock`).
    pub(crate) manager: String,
    pub(crate) version: String,
    pub(crate) root: Root,
    pub(crate) layout: Layout,
    /// Node starts the manager as `corepack <manager> ...` (see [`Setup::command_line`]).
    pub(crate) corepack: bool,
    /// The line Node's config loader writes to stderr before the command where it finds no workspace root but a
    /// `vis.config.*` in the working directory (see [`vis_config::ignored_config_notice`]): the first line of the run's
    /// notices, which the command that answers prints.
    pub(crate) ignored_config: Option<String>,
}

impl Setup {
    /// The program and arguments Node starts for `bin` and `args` (what the resolver chose), as `applyCorepack` decides:
    /// `corepack <manager> args` when the run goes through Corepack and the command is the manager's own, the command
    /// itself otherwise (the resolver names another binary for some forms, such as the global `add` of pnpm, and Node
    /// starts that one unwrapped).
    pub(crate) fn command_line(&self, bin: String, mut args: Vec<String>) -> (String, Vec<String>) {
        if !self.corepack || bin != self.manager {
            return (bin, args);
        }

        args.insert(0, bin);

        ("corepack".to_owned(), args)
    }
}

/// How a command that is also answered outside CI stands to what Node prints there (plan 025, decision 1b: native output
/// without Node's notices; the one warning Node prints on stderr for a root with no config is left out).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OutsideCi {
    /// The command was typed as a name the security-enforcement plugin acts on (`install`, `add`, `update`, not their
    /// aliases `i` and `up`). Outside CI that plugin prints a summary of the security config before it, with an error
    /// for the defaults `vis` merges into every config, at a monorepo root: text only Node writes, so such a run at a
    /// root is Node's.
    pub(crate) security_summary: bool,
}

/// The gates `info` shares with the commands below (`update` and `check` also run outside CI, see [`OutsideCi`]): a
/// unix platform, valid UTF-8 arguments, a CI context, a working directory that is no root or the only root, a config
/// the native path can read, and a manager Node would pick the same way, with no `packageManager` pin anywhere (Node
/// runs a pinned manager through Corepack, which these do not). `None` delegates.
pub(crate) fn setup(args: &[String], raw: &[OsString]) -> Option<Setup> {
    setup_allowing(args, raw, &[])
}

/// [`setup`], with the `MARSHALL_*` variables named in `allowed` left to the command to read (they change nothing
/// the gates decide).
pub(crate) fn setup_allowing(args: &[String], raw: &[OsString], allowed: &[String]) -> Option<Setup> {
    gates(args, raw, allowed, false, None)
}

/// [`setup_allowing`] for a command that is also answered outside CI (see [`OutsideCi`]).
pub(crate) fn setup_allowing_outside_ci(
    args: &[String],
    raw: &[OsString],
    allowed: &[String],
    outside: OutsideCi,
) -> Option<Setup> {
    gates(args, raw, allowed, false, Some(outside))
}

/// [`setup`] for the commands that start the manager as Node does when a pin names it: through Corepack where
/// `corepack` is on `PATH`, directly where it is not (see [`crate::pm_detect::start_for`]), and that are also answered
/// outside CI (see [`OutsideCi`]). The `MARSHALL_*` variables named in `allowed` are left to the command to read (they
/// change nothing the gates decide).
pub(crate) fn setup_through_corepack_outside_ci(
    args: &[String],
    raw: &[OsString],
    allowed: &[String],
    outside: OutsideCi,
) -> Option<Setup> {
    gates(args, raw, allowed, true, Some(outside))
}

fn gates(
    args: &[String],
    raw: &[OsString],
    allowed: &[String],
    corepack: bool,
    outside_ci: Option<OutsideCi>,
) -> Option<Setup> {
    // Windows keeps the Node path: it runs the package manager through a shell there.
    if !cfg!(unix) || raw.iter().any(|argument| argument.to_str().is_none()) {
        return None;
    }

    if !context_allows_native(allowed, outside_ci.is_some()) {
        return None;
    }

    let layout = Layout::detect(args)?;
    let cwd = env::current_dir().ok()?;

    // A marker above the working directory could be the root Node installs in, or change what it
    // reads. Deno files and lerna or turbo roots change the workspace logic beyond what is ported.
    if cwd
        .ancestors()
        .skip(1)
        .any(|directory| crate::node_context::ROOT_MARKERS.iter().any(|name| directory.join(name).exists()))
        || ["lerna.json", "turbo.json"].iter().any(|name| cwd.join(name).exists())
        || crate::node_context::any_ancestor_has(&cwd, &crate::node_context::DENO_FILES)
        || (!corepack && crate::pm_detect::ancestor_pins_package_manager(&cwd))
    {
        return None;
    }

    let root = root_here(&cwd)?;

    if root == Root::Here && !config_allows_native(&cwd) {
        return None;
    }

    // Where Node finds no workspace it loads no config but says that it ignores the one it finds in the working directory.
    // Outside CI a config anywhere on the way up has handed the run over by now, so this is a run in CI.
    let ignored_config = if root == Root::None { vis_config::ignored_config_notice(&cwd)? } else { None };

    if let Some(outside) = outside_ci.filter(|_| !crate::node_context::in_ci()) {
        if !outside_ci_allows_native(outside, &root, &cwd) {
            return None;
        }
    }

    let detected = detect_package_manager(&cwd.to_string_lossy(), Some(DetectPackageManagerOptions::default()));
    let manager = detected.name;

    // Node runs bun when the nearest lockfile is bun's, whatever else names the manager.
    if has_bun_lockfile(&cwd) && manager != "bun" {
        return None;
    }

    let version = detected.version.filter(|version| !version.is_empty()).unwrap_or_else(|| "latest".to_owned());

    let through_corepack = corepack && {
        // The manifest of `cwd` is the only one (the markers above it have been ruled out), so it holds the only pin. A
        // lockfile of another manager than the pin names is left alone: which of the two Node's steps follow is not ported.
        let pinned = crate::pm_detect::manifest_pin(&cwd) != crate::pm_detect::Pin::Absent;

        if pinned && root_search::lockfile_managers(&cwd).iter().any(|found| found.name() != manager) {
            return None;
        }

        crate::pm_detect::start_for(&cwd, &manager)? == crate::pm_detect::Start::Corepack
    };

    Some(Setup { cwd, manager, version, root, layout, corepack: through_corepack, ignored_config })
}

/// What Node's config loader writes to stderr before a command run in `cwd` with the arguments `args` (see
/// [`vis_config::ignored_config_notice`]): `Some(Some(line))` where it surely finds no workspace root and a config it
/// ignores, `Some(None)` where it surely says nothing, and `None` where this crate cannot tell (a marker above `cwd` that
/// may hold the root, an inherited root, a `--config` that names the file it ignores, a root search it does not read, a
/// working directory that is no UTF-8 text): the command is Node's then, before it prints or runs anything. For a command
/// that does not go through [`setup`], which settles the same for the manager commands.
pub(crate) fn config_notice(cwd: &Path, args: &[String]) -> Option<Option<String>> {
    // Node's loader says nothing before a help or version flag, wherever in the arguments it stands.
    if args.iter().any(|argument| matches!(argument.as_str(), "--help" | "-h" | "--version" | "-V")) {
        return Some(None);
    }

    // `--config` names the file Node says it ignores, whether or not the directory holds one.
    if args.iter().any(|argument| argument == "--config" || argument.starts_with("--config=")) {
        return None;
    }

    let Some(line) = vis_config::ignored_config_notice(cwd)? else { return Some(None) };

    if env::var_os("VIS_MONOREPO_ROOT").is_some() {
        return None;
    }

    // A root Node finds, here or above, is where it loads the config from: it has nothing to say.
    if crate::root_search::config_root(cwd).is_some() {
        return Some(None);
    }

    let marker_above = cwd
        .ancestors()
        .skip(1)
        .any(|directory| crate::node_context::ROOT_MARKERS.iter().any(|name| directory.join(name).exists()));

    if marker_above || ["lerna.json", "turbo.json"].iter().any(|name| cwd.join(name).exists()) {
        return None;
    }

    match root_here(cwd)? {
        Root::None => Some(Some(line)),
        Root::Here => Some(None),
    }
}

/// Writes the notice [`config_notice`] named, if any, to stderr, ignoring a stderr that is closed as Node's logger does.
pub(crate) fn print_config_notice(notice: Option<String>) {
    if let Some(line) = notice {
        let _ = writeln!(io::stderr().lock(), "{line}");
    }
}

/// Whether `TERM` leaves the terminal unknown (unset, `dumb` or `mono`), the only environment in which the output of the
/// commands that print coloured text (`add`, the refusal of `update`) has been compared with Node's.
pub(crate) fn term_is_plain() -> bool {
    env::var("TERM").map_or(true, |term| {
        let term = term.to_lowercase();

        term.contains("dumb") || term.contains("mono")
    })
}

/// A `--filter` value: a non-empty word that is no flag.
pub(crate) fn filter_value(value: &str) -> Option<String> {
    (!value.is_empty() && !value.starts_with('-')).then(|| value.to_owned())
}

/// A flag of `install` or `add` the native answer reproduces: its name, and the letter of its short form.
pub(crate) type NativeFlag = (&'static str, Option<&'static str>);

/// A command line of `install` or `add` that the manifest's tree read and the native answer reproduces.
pub(crate) struct Read {
    /// What the tree read: the words of the positional (see [`crate::clap_tree::Parsed::positionals`]).
    pub(crate) parsed: Parsed,
    /// The `--filter` values, in order.
    pub(crate) filter: Vec<String>,
    given: Vec<&'static str>,
    /// Where the first `--filter` stands among the tokens.
    first_filter: Option<usize>,
}

impl Read {
    /// Whether the flag `name` was given.
    pub(crate) fn has(&self, name: &str) -> bool {
        self.given.contains(&name)
    }

    /// Whether every word the tree took for the positional stands before the first `--filter`. Node reads the words after
    /// one as filters too (`add react --filter app lodash`) until an option ends the list, which is a shape the native
    /// answer leaves to Node.
    pub(crate) fn words_come_before_the_filter(&self, tokens: &[String]) -> bool {
        let before = self.first_filter.map_or(tokens, |at| &tokens[..at]);

        self.parsed.positionals("packages").len() == before.iter().filter(|token| !token.starts_with('-')).count()
    }
}

/// Reads `tokens`, the arguments after the command at `path`, with the manifest's tree, for a command whose native answer
/// reproduces `flags` and `--filter` and nothing else. `None` is a hand-over to Node, before anything has happened:
///
/// - a token the tree does not take (an unknown option or word, a value that is missing, an option with a value that
///   Node reads differently; `install` and `add` take a positional, so Node's handler decides what the tree does not);
/// - a dash-led token that is not exactly one of the native flags (`--force=1`, `-Df`, `--exact`'s long alias `--E`, a
///   declared flag the native answer does not reproduce, a global option, `--`, a dash-led value or word);
/// - a flag given twice (Node's handler reads it as a list), and a `--filter` with no plain value of its own.
pub(crate) fn read_command(path: &[&str], tokens: &[String], flags: &[NativeFlag]) -> Option<Read> {
    // The manifest declares one positional, which Node's handler reads as the whole list of words (`packages` is an array).
    let Outcome::Parsed(parsed) = clap_tree::parse_variadic(path, tokens) else { return None };
    let mut given: Vec<&'static str> = Vec::new();
    let mut filters = 0;
    let mut first_filter = None;

    for (index, token) in tokens.iter().enumerate().filter(|(_, token)| token.starts_with('-')) {
        if matches!(token.as_str(), "-F" | "--filter") || token.starts_with("--filter=") {
            filters += 1;
            first_filter.get_or_insert(index);

            continue;
        }

        let (name, _) = *flags.iter().find(|(name, alias)| {
            token.strip_prefix("--") == Some(name)
                || alias.is_some_and(|letter| token.strip_prefix('-') == Some(letter))
        })?;

        if given.contains(&name) {
            return None;
        }

        given.push(name);
    }

    let values = parsed.values("filter");

    if values.len() != filters || !values.iter().all(|value| filter_value(value).is_some()) {
        return None;
    }

    Some(Read { filter: values.into_iter().map(str::to_owned).collect(), given, first_filter, parsed })
}

/// Whether a run outside CI is one Node answers with what a CI run prints but for the one first-run warning (see
/// [`OutsideCi`]).
fn outside_ci_allows_native(outside: OutsideCi, root: &Root, cwd: &Path) -> bool {
    match root {
        // Node finds no workspace, so it loads no config and never reaches its first-run prompt; it only says that it
        // ignores a config it finds, which a CI run says too and the native path does not.
        Root::None => !vis_config::has_vis_config(cwd),
        Root::Here => !outside.security_summary && crate::node_context::first_run_is_quiet(cwd),
    }
}

/// Whether the environment leaves Node's output and installer choice to what the native path knows. `outside_ci` is set
/// for a command that is also answered outside CI, which the caller then decides further ([`outside_ci_allows_native`]).
fn context_allows_native(allowed: &[String], outside_ci: bool) -> bool {
    // The peer hint is pail output, coloured by `Layout::detect`. The package manager itself gets a
    // forced colour on a terminal, which the native path does not reproduce.
    if !(outside_ci || crate::node_context::in_ci()) || io::stdout().is_terminal() || io::stderr().is_terminal() {
        return false;
    }

    if !crate::node_context::output_settings_are_default() {
        return false;
    }

    // `MARSHALL_*` switches off the typosquat scan and the security notice, `VIS_SECURITY_WARNINGS` turns
    // on a summary line in CI, and an inherited `VIS_MONOREPO_ROOT` replaces Node's own root search.
    let changes_node = env::vars_os().any(|(name, _)| {
        let name = name.to_string_lossy();

        name.starts_with("MARSHALL_") && !allowed.iter().any(|known| *known == name)
    }) || env::var_os("VIS_SECURITY_WARNINGS").is_some()
        || env::var_os("VIS_MONOREPO_ROOT").is_some();

    !changes_node && !crate::pm_detect::installer_selected_by_environment()
}

/// Where Node's root search lands for `cwd`, which holds the only root marker on the way up (the caller
/// has ruled out markers above it). `None` when the search ends in a state the native path does not read:
/// several lockfile managers, or a `package.json` it cannot parse.
fn root_here(cwd: &Path) -> Option<Root> {
    let managers = root_search::lockfile_managers(cwd);
    let manifest = cwd.join("package.json");

    // The search stops at the nearest directory that names a manager, so no lockfile here means no
    // root anywhere (nothing above holds a marker). Node reads `package.json` for a `packageManager`
    // pin then, and the native path leaves an unparsable one alone.
    let [manager] = managers.as_slice() else {
        if !managers.is_empty() || (manifest.exists() && read_json(&manifest).is_none()) {
            return None;
        }

        // A `packageManager` pin in this manifest is the marker the search stops at, and names the manager whose
        // workspace file or key makes this directory the root. (Only a caller that has accepted a pin gets here with
        // one; the others delegate before.)
        return match crate::pm_detect::manifest_pin(cwd) {
            crate::pm_detect::Pin::Exact(name) => {
                let pinned = [root_search::Manager::Npm, root_search::Manager::Yarn, root_search::Manager::Pnpm]
                    .into_iter()
                    .find(|manager| manager.name() == name);

                Some(if root_search::is_workspace_root(cwd, pinned)? { Root::Here } else { Root::None })
            }
            crate::pm_detect::Pin::Absent => Some(Root::None),
            crate::pm_detect::Pin::Other => None,
        };
    };

    Some(if root_search::is_workspace_root(cwd, Some(*manager))? { Root::Here } else { Root::None })
}

fn has_bun_lockfile(cwd: &Path) -> bool {
    cwd.ancestors().any(|directory| directory.join("bun.lock").exists() || directory.join("bun.lockb").exists())
}

/// Whether the config Node loads from the root leaves the run to the native path: none, or a literal
/// without a key whose evaluation Node owns (`requires_node`) and without any `install` key.
fn config_allows_native(cwd: &Path) -> bool {
    match vis_config::read(cwd) {
        ConfigState::Absent => true,
        ConfigState::Static(value) => {
            !vis_config::requires_node(&ConfigState::Static(value.clone())) && value.get("install").is_none()
        }
        ConfigState::Dynamic => false,
    }
}

/// The lines Node's security-enforcement plugin prints before an install in a monorepo root
/// (`enforceScriptSecurity` in `src/security/enforcement.ts`, with no allow list: the config has no
/// `security` key). `None` for the cases whose text depends on a regex over a file the native path
/// does not read.
pub(crate) fn security_notices(manager: &str, root: &Path) -> Option<Vec<String>> {
    let message = match manager {
        "pnpm" => {
            "pnpm blocks build scripts by default. Run 'vis approve-builds' to review packages that need scripts."
        }
        "npm" => {
            let npmrc = root.join(".npmrc");

            if npmrc.exists() {
                // `ignore-scripts=true` silences the notice, and the regex that finds it can span lines.
                if fs::read_to_string(&npmrc).ok()?.contains("ignore-scripts") {
                    return None;
                }
            }

            "npm does not block lifecycle scripts. Add 'ignore-scripts=true' to .npmrc and configure security.policies.installScripts.allow."
        }
        "yarn" => {
            let yarnrc = root.join(".yarnrc.yml");

            if !yarnrc.exists() {
                "yarn classic does not support blocking lifecycle scripts. Consider upgrading to yarn berry."
            } else if fs::read_to_string(&yarnrc).ok()?.contains("enableScripts") {
                return None;
            } else {
                "yarn berry supports enableScripts. Add 'enableScripts: false' to .yarnrc.yml."
            }
        }
        // bun blocks scripts by default and only warns about an allow list.
        _ => return Some(Vec::new()),
    };

    Some(vec![format!("security: {message}")])
}

/// Whether `bin` is an executable file in a directory of `PATH`, as `execvp` looks it up.
pub(crate) fn on_path(bin: &str) -> bool {
    #[cfg(unix)]
    fn executable(path: &Path) -> bool {
        use std::os::unix::fs::PermissionsExt;

        path.metadata().is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    }

    #[cfg(not(unix))]
    fn executable(path: &Path) -> bool {
        path.is_file()
    }

    env::var_os("PATH").is_some_and(|path| env::split_paths(&path).any(|directory| executable(&directory.join(bin))))
}

/// A package-manager command the native path has decided to run, and what Node does around it.
pub(crate) struct ManagerRun {
    pub(crate) bin: String,
    pub(crate) args: Vec<String>,
    pub(crate) cwd: PathBuf,
    /// Node puts the root it found into the environment of everything it runs.
    pub(crate) root: Option<PathBuf>,
    /// Lines for stderr, before the package manager starts: the security-enforcement notice and the resolver's warnings.
    pub(crate) notices: Vec<String>,
}

impl ManagerRun {
    /// The command, with the working directory, the inherited stdin and what Node's own startup adds to the
    /// environment of everything it runs: cerebro's default output level and the monorepo root it found, if any. (Any
    /// `CEREBRO_*` of the caller's has kept the command in Node.) The launcher's own variables (`VIS_NODE`,
    /// `VIS_FALLBACK_ENTRY`, `VIS_VERSION`, `VIS_LAUNCHER`) stay in the environment, as for every native command that
    /// runs a child. The caller chooses what stdout and stderr are.
    pub(crate) fn command(&self) -> Command {
        let mut command = Command::new(&self.bin);

        command.args(&self.args).current_dir(&self.cwd).stdin(Stdio::inherit()).env("CEREBRO_OUTPUT_LEVEL", "32");

        if let Some(root) = &self.root {
            command.env("VIS_MONOREPO_ROOT", root);
        }

        command
    }

    /// Runs the manager on the caller's own stdio and ends the process with `exit_code` of its status. The notices go
    /// out first, because the manager inherits the terminal. A manager that was found on `PATH` but cannot start is
    /// Node's to report while nothing has been printed; after a notice a second run in Node would print it twice.
    pub(crate) fn run_inherited(self, raw: &[OsString], exit_code: fn(i32) -> i32) -> ! {
        let mut stderr = io::stderr().lock();

        for notice in &self.notices {
            let _ = writeln!(stderr, "{notice}");
        }

        let _ = stderr.flush();

        drop(stderr);

        match self.command().stdout(Stdio::inherit()).stderr(Stdio::inherit()).status() {
            // Node reports a child without an exit code (a signal) as 1.
            Ok(status) => exit(exit_code(crate::process::node_exit_code(status))),
            Err(_) if self.notices.is_empty() => crate::process::delegate_because(
                "the package manager could not be started",
                crate::process::Kind::Parity,
                raw,
            ),
            Err(error) => {
                eprintln!("Error: Failed to execute '{}': {error}", self.bin);

                exit(1)
            }
        }
    }
}

/// Surfaces the resolver's warnings as `vis <verb>: <warning>`, runs the resolved command in `cwd` on the caller's own
/// stdio and returns the exit status to adopt (Node's: 1 for a child killed by a signal).
pub(crate) fn run_resolved(verb: &str, resolved: &ResolvedCommand, cwd: &Path) -> Result<i32, WrapperError> {
    for warning in &resolved.warnings {
        eprintln!("vis {verb}: {warning}");
    }

    Command::new(&resolved.bin)
        .args(&resolved.args)
        .current_dir(cwd)
        .status()
        .map(crate::process::node_exit_code)
        .map_err(|source| WrapperError::spawn(verb, &resolved.bin, source))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    fn run(root: Option<&str>) -> ManagerRun {
        ManagerRun {
            bin: "pnpm".to_owned(),
            args: vec!["install".to_owned()],
            cwd: PathBuf::from("/work"),
            root: root.map(PathBuf::from),
            notices: Vec::new(),
        }
    }

    fn env_of(command: &Command, name: &str) -> Option<String> {
        command
            .get_envs()
            .find(|(key, _)| *key == OsStr::new(name))
            .and_then(|(_, value)| value?.to_str().map(str::to_owned))
    }

    #[test]
    fn the_manager_gets_the_environment_node_gives_it() {
        let command = run(Some("/work")).command();

        assert_eq!(command.get_program(), "pnpm");
        assert_eq!(command.get_current_dir(), Some(Path::new("/work")));
        assert_eq!(env_of(&command, "CEREBRO_OUTPUT_LEVEL").as_deref(), Some("32"));
        assert_eq!(env_of(&command, "VIS_MONOREPO_ROOT").as_deref(), Some("/work"));
    }

    fn setup(manager: &str, corepack: bool) -> Setup {
        Setup {
            cwd: PathBuf::from("/work"),
            manager: manager.to_owned(),
            version: "latest".to_owned(),
            root: Root::None,
            layout: Layout { width: 80, colour: false },
            corepack,
            ignored_config: None,
        }
    }

    #[test]
    fn corepack_wraps_the_managers_own_command_and_nothing_else() {
        let args = || vec!["install".to_owned(), "--offline".to_owned()];

        assert_eq!(
            setup("pnpm", true).command_line("pnpm".to_owned(), args()),
            ("corepack".to_owned(), vec!["pnpm".to_owned(), "install".to_owned(), "--offline".to_owned()])
        );
        // The resolver names npm for the global add of pnpm, which Node starts as it is.
        assert_eq!(setup("pnpm", true).command_line("npm".to_owned(), args()), ("npm".to_owned(), args()));
        assert_eq!(setup("pnpm", false).command_line("pnpm".to_owned(), args()), ("pnpm".to_owned(), args()));
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("vis-pm-run-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        dir
    }

    #[test]
    fn outside_ci_the_typed_command_is_node_s_at_a_root_and_the_alias_is_not() {
        let dir = scratch("typed-or-alias");

        // The security summary comes before the typed name at a monorepo root and before no alias.
        assert!(!outside_ci_allows_native(OutsideCi { security_summary: true }, &Root::Here, &dir));
        // With a config in the root Node's first-run check has nothing to say, whatever stdin is.
        fs::write(dir.join("vis.config.ts"), "export default {};\n").unwrap();

        assert!(outside_ci_allows_native(OutsideCi { security_summary: false }, &Root::Here, &dir));
        assert!(!outside_ci_allows_native(OutsideCi { security_summary: true }, &Root::Here, &dir));
    }

    #[test]
    fn outside_ci_a_config_found_where_node_finds_no_workspace_is_node_s() {
        let dir = scratch("config-outside-root");

        assert!(outside_ci_allows_native(OutsideCi { security_summary: true }, &Root::None, &dir));

        fs::write(dir.join("vis.config.ts"), "export default {};\n").unwrap();

        assert!(!outside_ci_allows_native(OutsideCi { security_summary: true }, &Root::None, &dir));
        assert!(!outside_ci_allows_native(OutsideCi { security_summary: false }, &Root::None, &dir.join("below")));
    }

    #[test]
    fn no_root_found_means_no_root_in_the_environment() {
        let command = run(None).command();

        assert_eq!(env_of(&command, "CEREBRO_OUTPUT_LEVEL").as_deref(), Some("32"));
        assert_eq!(env_of(&command, "VIS_MONOREPO_ROOT"), None);
    }
}
