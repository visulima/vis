//! What Node would see around a command, as the native commands must reproduce it: whether the run is in CI, whether the
//! working directory is the workspace root Node's search would find, and whether Node would print anything extra
//! (config and Deno notices, tips on a terminal, log levels set from the environment).

use std::env;
use std::ffi::OsStr;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};

use crate::root_search::{is_workspace_root, lockfile_managers, nearest_manager, read_json, Manager, Nearest};
use crate::vis_config::has_vis_config;

/// Markers that Node's root search (`findMonorepoRootSync` in `@visulima/package`) reads in a
/// directory. Node stops at the nearest one, so any of them above the working directory means the
/// root may not be the working directory.
pub(crate) const ROOT_MARKERS: [&str; 10] = [
    "lerna.json",
    "turbo.json",
    "pnpm-workspace.yaml",
    "package.json",
    "pnpm-lock.yaml",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "bun.lock",
    "bun.lockb",
];

/// Whether an inherited `VIS_MONOREPO_ROOT` leaves `cwd` as the root: it is unset, empty or names `cwd`. Node reads it
/// as `process.env.VIS_MONOREPO_ROOT || process.cwd()`, so an empty value is no value.
pub(crate) fn inherited_root_allows(cwd: &Path, env_root: Option<&OsStr>) -> bool {
    env_root.is_none_or(|root| root.is_empty() || Path::new(root) == cwd)
}

/// Why Node would not reach the same answer from the working directory for a read-only command, or `None` when it
/// would: a unix CI run off a terminal at the root of a pnpm workspace, with none of the settings that change what
/// Node prints. Windows is Node's here; the commands whose output was compared with Node's on Windows ask
/// [`portable_context_decline`] instead.
pub(crate) fn context_decline() -> Option<&'static str> {
    context_decline_with(FirstRun::CiOnly)
}

/// [`context_decline`] for a command that is also answered outside CI (see [`FirstRun`]).
pub(crate) fn context_decline_with(first_run: FirstRun) -> Option<&'static str> {
    if !cfg!(unix) {
        return Some("not a unix platform");
    }

    portable_context_decline_with(first_run)
}

/// [`context_decline`] without the platform: the CI context a command needs on every platform. A command asks this
/// one only once its output has been compared with the Node CLI's on Windows too (`tests/windows_node_parity.rs`),
/// where Node paints colour, prints paths with `/` and a capital drive letter ([`printed_path`]) and has no pail clock
/// this crate reads.
pub(crate) fn portable_context_decline() -> Option<&'static str> {
    portable_context_decline_with(FirstRun::CiOnly)
}

/// [`portable_context_decline`] for a command that is also answered outside CI (see [`FirstRun`]).
pub(crate) fn portable_context_decline_with(first_run: FirstRun) -> Option<&'static str> {
    [
        (!output_settings_are_default(), "an output setting (NODE_ENV, DEBUG, PAIL_LOG_LEVEL, CEREBRO_*) is set"),
        (io::stdout().is_terminal(), "stdout is a terminal"),
        (!native_context_with(first_run), "not a run Node answers quietly (CI, or outside it where `FirstRun` allows) at the root of a pnpm workspace"),
    ]
    .into_iter()
    .find_map(|(declined, reason)| declined.then_some(reason))
}

/// Whether [`context_decline`] has nothing to say.
pub(crate) fn context_is_native() -> bool {
    context_decline().is_none()
}

/// [`context_is_native`] for a command that is also answered outside CI (see [`FirstRun`]).
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn context_is_native_with(first_run: FirstRun) -> bool {
    context_decline_with(first_run).is_none()
}

/// Whether [`portable_context_decline`] has nothing to say.
pub(crate) fn portable_context_is_native() -> bool {
    portable_context_decline().is_none()
}

/// [`portable_context_is_native`] for a command that is also answered outside CI (see [`FirstRun`]).
pub(crate) fn portable_context_is_native_with(first_run: FirstRun) -> bool {
    portable_context_decline_with(first_run).is_none()
}

/// `path` as Node prints it. On unix the path itself. On Windows `@visulima/path` has made it `/`-separated with a
/// capital drive letter (`c:\Users\a` is `C:/Users/a`) and nothing else about it changes, which this reproduces for a
/// drive path; a UNC or device path is `None`, because only Node can say what it prints.
pub(crate) fn printed_path(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();

    if cfg!(windows) {
        printed_windows_path(&text)
    } else {
        Some(text.into_owned())
    }
}

fn printed_windows_path(text: &str) -> Option<String> {
    let bytes = text.as_bytes();

    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || !matches!(bytes[2], b'\\' | b'/') {
        return None;
    }

    let rest = text[2..].replace('\\', "/");

    // Repeated separators and a trailing one are normalised away by Node; a path from the OS has neither.
    (!rest[1..].contains("//") && (rest.len() == 1 || !rest.ends_with('/')))
        .then(|| format!("{}:{rest}", char::from(bytes[0].to_ascii_uppercase())))
}

/// Whether Node would reach the same answer from the workspace root `cwd`: a unix CI run with no terminal on either
/// stream, none of the settings that change what Node prints ([`output_settings_are_default`]), `cwd` as the root of a
/// pnpm workspace and no inherited root for another directory. What a command still has to check for itself is its
/// config and Deno files, which differ between commands.
pub(crate) fn ci_root_context(cwd: &Path) -> bool {
    ci_root_context_with(cwd, FirstRun::CiOnly)
}

/// [`ci_root_context`] for a command that is also answered outside CI (see [`FirstRun`]).
pub(crate) fn ci_root_context_with(cwd: &Path, first_run: FirstRun) -> bool {
    ci_context_with(cwd, first_run) && monorepo_root(cwd).as_deref() == Some(cwd)
}

/// [`ci_root_context`] for a command whose workspace has a `turbo.json` (see [`monorepo_root_allowing_turbo`]).
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn ci_root_context_allowing_turbo(cwd: &Path) -> bool {
    ci_context(cwd) && monorepo_root_allowing_turbo(cwd).as_deref() == Some(cwd)
}

/// [`ci_root_context`] for a workspace root the caller has found (with [`monorepo_root`]), which may be above the working
/// directory: a unix CI run with no terminal on either stream, none of the settings that change what Node prints, and no
/// inherited root for a directory other than `root`.
pub(crate) fn ci_context(root: &Path) -> bool {
    ci_context_with(root, FirstRun::CiOnly)
}

/// [`ci_context`] for a command that is also answered outside CI (see [`FirstRun`]).
pub(crate) fn ci_context_with(root: &Path, first_run: FirstRun) -> bool {
    cfg!(unix)
        && first_run.allows(root)
        && !io::stdout().is_terminal()
        && !io::stderr().is_terminal()
        && !crate::term::node_warns_about_colour()
        && output_settings_are_default()
        && inherited_root_allows(root, env::var_os("VIS_MONOREPO_ROOT").as_deref())
}

/// Whether Node's root search would return `cwd` itself. Node walks up from `cwd` and stops at the
/// first marker, so `cwd` is the root only when it holds one and no ancestor does. `env_root` is the
/// inherited `VIS_MONOREPO_ROOT`: it is never trusted to name the root, only to delegate when it
/// names another directory, since a parent process may have computed it for its own working directory.
pub(crate) fn native_root_is_cwd(cwd: &Path, env_root: Option<&OsStr>) -> bool {
    if !inherited_root_allows(cwd, env_root) {
        return false;
    }

    let holds_marker = |directory: &Path| ROOT_MARKERS.iter().any(|name| directory.join(name).exists());

    holds_marker(cwd) && !cwd.ancestors().skip(1).any(holds_marker)
}

/// The workspace root Node picks for `cwd`: `findMonorepoRootSync` in `@visulima/package`, which
/// takes the nearest lockfile (or `packageManager` manifest) and, for pnpm, the directory holding
/// `pnpm-workspace.yaml`. Anything else, including a lerna or turbo marker, another lockfile or a
/// `packageManager` field, delegates, because the outcome then depends on details this path skips.
pub(crate) fn monorepo_root(cwd: &Path) -> Option<PathBuf> {
    pnpm_root(cwd, false)
}

/// [`monorepo_root`] for a command that runs in a workspace that has a `turbo.json`: `findMonorepoRootSync` only turns the
/// `strategy` it reports into `"turbo"` for that marker and returns the same `path`, which is all the Node CLI reads. A
/// lerna marker still delegates, because it can name the root itself.
#[cfg_attr(not(unix), allow(dead_code))]
fn monorepo_root_allowing_turbo(cwd: &Path) -> Option<PathBuf> {
    pnpm_root(cwd, true)
}

fn pnpm_root(cwd: &Path, allow_turbo: bool) -> Option<PathBuf> {
    if cwd.ancestors().any(|dir| dir.join("lerna.json").exists() || (!allow_turbo && dir.join("turbo.json").exists())) {
        return None;
    }

    for dir in cwd.ancestors() {
        if dir.join("pnpm-lock.yaml").is_file() {
            return dir.join("pnpm-workspace.yaml").is_file().then(|| dir.to_path_buf());
        }

        if lockfile_managers(dir).iter().any(|manager| *manager != Manager::Pnpm) {
            return None;
        }

        let manifest = dir.join("package.json");

        if manifest.exists() && read_json(&manifest)?.get("packageManager").is_some() {
            return None;
        }
    }

    None
}

/// The workspace root Node picks for `cwd` and the manager whose marker names it, for a pnpm, npm or yarn workspace:
/// `findMonorepoRootSync` in `@visulima/package`, which takes the directory nearest to `cwd` that holds a lockfile (or a
/// `package.json` with a `packageManager` field) and calls it the root when it is a workspace root of that manager (the
/// `workspaces` key of an npm or yarn manifest, the `pnpm-workspace.yaml` of pnpm). Unlike [`monorepo_root`] it does not
/// need a pnpm lockfile, so an npm or yarn workspace, and a pnpm workspace pinned by `packageManager` alone, have a root.
///
/// `None` delegates: a lerna or turbo marker above `cwd`, no root (which Node reports as an error), a bun root, which Node
/// has no workspace marker for, a manifest that is not strict JSON, and a directory that holds the lockfiles of two managers,
/// where which one Node reads first is a detail of its table this crate does not rely on.
pub(crate) fn workspace_root(cwd: &Path) -> Option<(PathBuf, Manager)> {
    if cwd.ancestors().any(|dir| dir.join("lerna.json").exists() || dir.join("turbo.json").exists()) {
        return None;
    }

    let Nearest { directory, manager } = nearest_manager(cwd)?;
    let manager = manager.filter(|manager| *manager != Manager::Bun)?;

    if lockfile_managers(directory).len() > 1 {
        return None;
    }

    is_workspace_root(directory, Some(manager))?.then(|| (directory.to_path_buf(), manager))
}

/// Whether Node would reach the same answer without a workspace search or any config notice.
///
/// Node resolves the workspace root with `@visulima/package`'s search. This crate reproduces it
/// only for the working directory being the root ([`native_root_is_cwd`]); any other root delegates.
/// Node also warns about a missing `vis.config` and about Deno files, but only outside CI, and it
/// prints tips and notices on a terminal. So the native path needs CI (or, for a command that is also
/// answered outside CI, a run [`FirstRun`] allows), a non-terminal stderr, and no config or Deno file
/// at or above the working directory.
pub(crate) fn native_context() -> bool {
    native_context_with(FirstRun::CiOnly)
}

/// [`native_context`] for a command that is also answered outside CI (see [`FirstRun`]).
pub(crate) fn native_context_with(first_run: FirstRun) -> bool {
    let Some(cwd) = env::current_dir().ok() else {
        return false;
    };

    // Node fails here when its search finds no root ("Could not determine workspace root"), so the
    // root must resolve to the working directory, not merely hold a marker.
    cwd_is_pnpm_root(&cwd) && quiet_context_with(&cwd, &cwd, first_run)
}

/// Whether Node would print nothing to stderr for a command run from `cwd` under the workspace
/// root `root`: CI, a non-terminal stderr, no runtime warning about the colour variables, and no config or
/// Deno file at or above either one.
pub(crate) fn quiet_context(cwd: &Path, root: &Path) -> bool {
    quiet_context_with(cwd, root, FirstRun::CiOnly)
}

/// [`quiet_context`] for a command that is also answered outside CI (see [`FirstRun`]).
pub(crate) fn quiet_context_with(cwd: &Path, root: &Path, first_run: FirstRun) -> bool {
    quiet_environment_with(cwd, root, first_run) && [cwd, root].iter().all(|directory| !has_vis_config(directory))
}

/// [`quiet_context`] without the config check: CI, a non-terminal stderr, no runtime warning about the colour
/// variables, and no Deno file at or above `cwd` or `root`. A command that reads the config itself asks this one.
pub(crate) fn quiet_environment(cwd: &Path, root: &Path) -> bool {
    quiet_environment_with(cwd, root, FirstRun::CiOnly)
}

/// [`quiet_environment`] for a command that is also answered outside CI (see [`FirstRun`]).
fn quiet_environment_with(cwd: &Path, root: &Path, first_run: FirstRun) -> bool {
    first_run.allows(root) && quiet_streams_and_files(cwd, root)
}

/// [`quiet_environment`] without the CI requirement: a non-terminal stderr, no runtime warning about the colour variables,
/// and no Deno file at or above `cwd` or `root`. The `run` answer asks this one, and the CI question itself.
pub(crate) fn quiet_streams_and_files(cwd: &Path, root: &Path) -> bool {
    !io::stderr().is_terminal() && quiet_warnings_and_files(cwd, root)
}

/// [`quiet_streams_and_files`] without the question about stderr, for a run on a terminal (where it is one on purpose).
pub(crate) fn quiet_warnings_and_files(cwd: &Path, root: &Path) -> bool {
    if crate::term::node_warns_about_colour() {
        return false;
    }

    [cwd, root].iter().all(|directory| !any_ancestor_has(directory, &DENO_FILES))
}

/// Whether the working directory is the root of a pnpm workspace as Node's search finds it (see [`native_context`]).
pub(crate) fn cwd_is_pnpm_root(cwd: &Path) -> bool {
    native_root_is_cwd(cwd, env::var_os("VIS_MONOREPO_ROOT").as_deref()) && monorepo_root(cwd).as_deref() == Some(cwd)
}

/// [`portable_context_decline`] for a command that reads a `vis.config` of the workspace root itself: a unix CI run off
/// a terminal at the root of a pnpm workspace, with none of the settings that change what Node prints, and with a
/// config allowed. Whether that config is one the command can use is the command's to check.
pub(crate) fn config_context_is_native() -> bool {
    let Ok(cwd) = env::current_dir() else {
        return false;
    };

    cfg!(unix)
        && output_settings_are_default()
        && !io::stdout().is_terminal()
        && native_root_is_cwd(&cwd, env::var_os("VIS_MONOREPO_ROOT").as_deref())
        && monorepo_root(&cwd).as_deref() == Some(cwd.as_path())
        && quiet_environment(&cwd, &cwd)
}

/// `is-in-ci`: `CI` or `CONTINUOUS_INTEGRATION` set to anything but `0` or `false`.
pub(crate) fn in_ci() -> bool {
    ["CI", "CONTINUOUS_INTEGRATION"]
        .iter()
        .any(|key| env::var_os(key).is_some_and(|value| value != "0" && value != "false"))
}

/// The config files the Node loader reads (`CONFIG_FILES` in `src/config/config.ts`). `vis.config.json`, which
/// [`crate::vis_config::NAMES`] lists as well, is not one of them.
const NODE_CONFIG_FILES: [&str; 6] =
    ["vis.config.ts", "vis.config.mts", "vis.config.cts", "vis.config.js", "vis.config.mjs", "vis.config.cjs"];

/// Whether Node, started in this context, passes its first-run check without a prompt (`config-loader.ts`): the check is
/// skipped in CI, and outside CI it asks to create a `vis.config.ts` only when stdin is a terminal and the workspace
/// `root` holds none. Everything else outside CI prints what a CI run prints, except that a root without a config gets one
/// warning on stderr ("No vis.config.ts found. Run 'vis init' ..."), which the native commands leave out (plan 025, decision
/// 1b: native output without Node's notices). A command that asks this instead of [`in_ci`] runs outside CI too.
pub(crate) fn first_run_is_quiet(root: &Path) -> bool {
    in_ci() || NODE_CONFIG_FILES.iter().any(|name| root.join(name).exists()) || !io::stdin().is_terminal()
}

/// How a command stands to the first-run check above, which decides whether the command is also answered outside CI.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FirstRun {
    /// The command is answered in CI only.
    CiOnly,
    /// Node's first-run check applies to the command: it is answered outside CI where [`first_run_is_quiet`] says Node does not
    /// stop at a prompt.
    Checked,
    /// The command is on the skip list of Node's first-run check (`implode`): nothing is printed or asked outside CI either.
    #[cfg_attr(not(unix), allow(dead_code))]
    Skipped,
}

impl FirstRun {
    /// Whether a run of this command in `root` is one the command answers, as far as CI and the first-run check go.
    pub(crate) fn allows(self, root: &Path) -> bool {
        match self {
            Self::CiOnly => in_ci(),
            Self::Checked => first_run_is_quiet(root),
            Self::Skipped => true,
        }
    }
}

/// Whether none of the settings that change what Node prints for a run are in the environment: pail's level
/// (`NODE_ENV` of `test` or `debug`, `DEBUG`, `PAIL_LOG_LEVEL`) and cerebro's output level (`CEREBRO_*`). A run with
/// any of them goes to Node. The launcher keeps the same list in `outputSettingsAreDefault` (`bin/route.mjs`);
/// the shared cases of `native/cli/tests/fixtures/routing.json` run both halves for each variable and fail when
/// the two differ.
pub(crate) fn output_settings_are_default() -> bool {
    debug_output_is_default()
        && !env::var_os("NODE_ENV").is_some_and(|value| value == "test" || value == "debug")
        && env::var_os("PAIL_LOG_LEVEL").is_none()
}

/// Whether neither `DEBUG` nor a `CEREBRO_*` variable is in the environment: the part of
/// [`output_settings_are_default`] that makes Node trace the command (`DEBUG`, cerebro's debug output level) around the
/// output it prints. A command whose own output goes through no logger, such as `exec`, `hook run` or the package-manager
/// commands, needs only this part: `NODE_ENV` and `PAIL_LOG_LEVEL` change what pail prints, and these print none of it.
pub(crate) fn debug_output_is_default() -> bool {
    env::var_os("DEBUG").is_none() && !env::vars_os().any(|(name, _)| name.to_string_lossy().starts_with("CEREBRO_"))
}

pub(crate) const DENO_FILES: [&str; 3] = ["deno.json", "deno.jsonc", "deno.lock"];

/// Whether `directory` or one of its ancestors holds a file named in `names`.
pub(crate) fn any_ancestor_has(directory: &Path, names: &[&str]) -> bool {
    directory.ancestors().any(|ancestor| names.iter().any(|name| ancestor.join(name).exists()))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// `<temp>/vis-root-gate-<name>/app`, with a `package.json` in `app` and, when asked, in its parent.
    fn root_fixture(name: &str, marker_above: bool) -> PathBuf {
        let base = env::temp_dir().join(format!("vis-root-gate-{name}-{}", std::process::id()));
        let app = base.join("app");

        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("package.json"), "{}").unwrap();

        if marker_above {
            fs::write(base.join("package.json"), "{}").unwrap();
        }

        app
    }

    #[test]
    fn a_windows_drive_path_prints_with_slashes_and_a_capital_drive_letter() {
        // What the Node CLI printed for each of these working directories on Windows (`deps --format json`).
        for (given, shown) in [
            ("C:\\Users\\vis\\ws\\empty", "C:/Users/vis/ws/empty"),
            ("c:\\Users\\vis\\ws\\empty", "C:/Users/vis/ws/empty"),
            ("C:\\users\\VIS\\Vis-Gates\\ws\\EMPTY", "C:/users/VIS/Vis-Gates/ws/EMPTY"),
            ("c:/Users/vis/ws/empty", "C:/Users/vis/ws/empty"),
            ("C:\\", "C:/"),
        ] {
            assert_eq!(printed_windows_path(given).as_deref(), Some(shown), "{given}");
        }

        for other in ["\\\\server\\share\\a", "\\\\?\\C:\\a", "relative\\a", "C:a", "C:\\a\\\\b", "C:\\a\\", ""] {
            assert_eq!(printed_windows_path(other), None, "{other}");
        }
    }

    #[test]
    fn an_inherited_root_is_only_a_reason_to_delegate_when_it_names_another_directory() {
        let cwd = Path::new("/work/app");

        assert!(inherited_root_allows(cwd, None));
        assert!(inherited_root_allows(cwd, Some(OsStr::new(""))), "Node reads `VIS_MONOREPO_ROOT || cwd`");
        assert!(inherited_root_allows(cwd, Some(OsStr::new("/work/app"))));
        assert!(!inherited_root_allows(cwd, Some(OsStr::new("/work"))));
    }

    #[test]
    fn root_gate_answers_when_the_working_directory_is_the_only_marked_directory() {
        let app = root_fixture("alone", false);

        assert!(native_root_is_cwd(&app, None));
        assert!(native_root_is_cwd(&app, Some(OsStr::new(""))));
        assert!(native_root_is_cwd(&app, Some(app.as_os_str())));
    }

    #[test]
    fn root_gate_delegates_when_an_ancestor_holds_a_marker() {
        let app = root_fixture("ancestor", true);

        assert!(!native_root_is_cwd(&app, None));
        assert!(!native_root_is_cwd(&app, Some(app.as_os_str())));
    }

    #[test]
    fn root_gate_delegates_when_the_inherited_root_is_another_directory() {
        let app = root_fixture("stale", false);
        let parent = app.parent().unwrap();

        assert!(!native_root_is_cwd(&app, Some(parent.as_os_str())));
    }

    #[test]
    fn workspace_root_resolves_to_cwd_only_for_a_pnpm_workspace() {
        let app = root_fixture("resolves", false);

        // A bare package.json is a marker but not a workspace: Node's search finds no root there.
        assert_eq!(monorepo_root(&app), None);

        fs::write(app.join("pnpm-lock.yaml"), "").unwrap();
        fs::write(app.join("pnpm-workspace.yaml"), "").unwrap();

        assert_eq!(monorepo_root(&app), Some(app.clone()));
    }

    /// `<temp>/vis-workspace-root-<name>` holding `files`, and the directory `below` it that the search starts from.
    fn workspace_fixture(name: &str, files: &[(&str, &str)], below: &str) -> (PathBuf, PathBuf) {
        let base = env::temp_dir().join(format!("vis-workspace-root-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join(below)).unwrap();

        for (file, content) in files {
            fs::write(base.join(file), content).unwrap();
        }

        (base.clone(), base.join(below))
    }

    #[test]
    fn the_workspace_root_is_the_nearest_marker_that_is_a_workspace_of_its_manager() {
        let workspaces = r#"{"name":"r","workspaces":["packages/*"]}"#;

        for (name, files, manager) in [
            ("npm", vec![("package.json", workspaces), ("package-lock.json", "{}")], Manager::Npm),
            ("shrinkwrap", vec![("package.json", workspaces), ("npm-shrinkwrap.json", "{}")], Manager::Npm),
            ("yarn", vec![("package.json", r#"{"workspaces":{"packages":["a"]}}"#), ("yarn.lock", "")], Manager::Yarn),
            ("pnpm", vec![("package.json", "{}"), ("pnpm-lock.yaml", ""), ("pnpm-workspace.yaml", "")], Manager::Pnpm),
            ("pin", vec![("package.json", r#"{"packageManager":"npm@10.0.0","workspaces":[]}"#)], Manager::Npm),
            (
                "pnpm-pin",
                vec![("package.json", r#"{"packageManager":"pnpm@9.0.0"}"#), ("pnpm-workspace.yaml", "")],
                Manager::Pnpm,
            ),
        ] {
            let (base, deep) = workspace_fixture(name, &files, "packages/a/src");

            assert_eq!(workspace_root(&deep), Some((base.clone(), manager)), "{name}");
            assert_eq!(workspace_root(&base), Some((base.clone(), manager)), "{name}");
        }
    }

    #[test]
    fn a_marker_that_is_no_workspace_root_ends_the_search_without_a_root() {
        for (name, files) in [
            // An npm project without `workspaces`: Node stops at its lockfile and fails.
            ("npm-project", vec![("package.json", "{}"), ("package-lock.json", "{}")]),
            ("workspaces-null", vec![("package.json", r#"{"workspaces":null}"#), ("package-lock.json", "{}")]),
            ("yarn-project", vec![("package.json", "{}"), ("yarn.lock", "")]),
            ("pnpm-without-yaml", vec![("package.json", "{}"), ("pnpm-lock.yaml", "")]),
            // A bun root has no workspace marker Node reads.
            ("bun", vec![("package.json", r#"{"workspaces":["a"]}"#), ("bun.lock", "{}")]),
            ("unknown-pin", vec![("package.json", r#"{"packageManager":"deno@1","workspaces":["a"]}"#)]),
            ("not-json", vec![("package.json", "{ not json"), ("package-lock.json", "{}")]),
        ] {
            let (_, deep) = workspace_fixture(name, &files, "packages/a");

            assert_eq!(workspace_root(&deep), None, "{name}");
        }
    }

    #[test]
    fn two_lockfiles_or_a_lerna_or_turbo_marker_leave_the_root_to_node() {
        let workspaces = r#"{"workspaces":["packages/*"]}"#;

        for (name, extra) in
            [("mixed", ("yarn.lock", "")), ("lerna", ("lerna.json", "{}")), ("turbo", ("turbo.json", "{}"))]
        {
            let (_, deep) = workspace_fixture(
                name,
                &[("package.json", workspaces), ("package-lock.json", "{}"), extra],
                "packages/a",
            );

            assert_eq!(workspace_root(&deep), None, "{name}");
        }
    }

    #[test]
    fn a_turbo_marker_leaves_the_pnpm_root_where_it_is_but_a_lerna_marker_does_not() {
        let pnpm = [("package.json", "{}"), ("pnpm-lock.yaml", ""), ("pnpm-workspace.yaml", "")];

        for (name, extra, root_known, root_allowing_turbo) in [
            ("plain", None, true, true),
            ("turbo", Some(("turbo.json", "{}")), false, true),
            ("lerna", Some(("lerna.json", "{}")), false, false),
        ] {
            let files: Vec<(&str, &str)> = pnpm.iter().copied().chain(extra).collect();
            let (base, _) = workspace_fixture(&format!("turbo-{name}"), &files, "packages/a");

            assert_eq!(monorepo_root(&base).is_some(), root_known, "{name}");
            assert_eq!(
                monorepo_root_allowing_turbo(&base).as_deref(),
                root_allowing_turbo.then_some(base.as_path()),
                "{name}"
            );
        }
    }

    #[test]
    fn a_project_with_its_own_lockfile_is_the_nearest_marker() {
        let (_, deep) = workspace_fixture(
            "nested",
            &[
                ("package.json", r#"{"workspaces":["packages/*"]}"#),
                ("package-lock.json", "{}"),
                ("packages/a/package.json", "{}"),
            ],
            "packages/a",
        );

        assert!(workspace_root(&deep).is_some());

        fs::write(deep.join("yarn.lock"), "").unwrap();

        assert_eq!(workspace_root(&deep), None);
    }

    #[test]
    fn root_gate_delegates_when_the_working_directory_holds_no_marker() {
        let base = env::temp_dir().join(format!("vis-root-gate-unmarked-{}", std::process::id()));

        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        assert!(!native_root_is_cwd(&base, Some(base.as_os_str())));
        assert!(!native_root_is_cwd(&base, None));
    }
}
