//! `vis hook migrate` — the native fast path for the husky branch.
//!
//! The Node handler (`executeMigrate` in `src/commands/hook/handler.ts`, `migrateFromHusky` in `migrate.ts`) finds a husky
//! directory, writes the dispatcher `vis hook install` writes, copies the user's hooks into the hooks directory, runs
//! `<package manager> remove husky`, replaces the husky calls of the `package.json` scripts with `vis hook install`
//! and removes the husky directory. In a CI context it prints plain lines. This module does the same, in the same order,
//! and prints the same lines. The prek branch (YAML and TOML) is `prek/`.
//!
//! The two mistakes a user can make are `VisUserError`s, which the CLI prints as the message alone on stderr with
//! exit status 1: a husky directory and a prek config side by side, and neither. Both are answered here, by reading
//! the names of the files only.
//!
//! Everything is read and decided before the first effect, and the run goes to Node, before anything is printed or
//! written, whenever one of these holds:
//!
//! - the arguments are anything but `hook migrate` with at most one `--dry-run` and one plain `--hooks-dir` (see
//!   [`parse`]), or the context is not the one the other migrate flows answer in;
//! - a prek config is there and no husky directory (the prek branch), or the husky directory, the hooks it holds or the
//!   path of the hooks directory has a shape Node answers differently (a link, a file where a directory belongs, a
//!   file Node cannot read, a directory below `.git`, one that holds or is held by the husky directory);
//! - the repository is not one this module answers: the working directory is not its top level, it has another
//!   checkout, a `.vis-hooks` directory is there, or `core.hooksPath` holds a value Node arbitrates (anything but
//!   unset, the dispatcher itself, or the one husky value Node unsets, see [`plan_hooks_path`]);
//! - a `package.json` that [`crate::json`] does not read as `JSON.parse` does, or holds a script this module does not
//!   rewrite, or cannot be written; or a husky directory this process cannot remove;
//! - the package manager is not pnpm (the working directory is a pnpm workspace root, so it always is).
//!
//! The effects then follow Node's order: unset a husky `core.hooksPath`, write the dispatcher and set the
//! `core.hooksPath`, create the hooks directory, write the hooks, run the package manager, rewrite `package.json`, remove
//! the husky directory. A failure up to the hooks is handed to Node with the tree as it stands: every step is
//! idempotent, so Node's run over it ends in the tree it would have written itself. After the package manager has run
//! nothing can be handed over (Node would run it a second time and read a husky directory that may be half removed), so
//! a failure there is a write error with the lines printed so far, which Node words as an uncaught exception.
//!
//! The package manager is started as Node starts it (`spawnSync` with piped streams): the same arguments and working
//! directory, the environment of the run with what Node's own startup adds (`CEREBRO_OUTPUT_LEVEL` and
//! `VIS_MONOREPO_ROOT`; the launcher's own variables stay in it, as they do for every native command that runs a child),
//! and a closed standard input. It is waited for until it has exited and both pipes are at end of file, so a process it
//! left running in the background is waited for as well. At most one MiB of output between the two streams is kept: past
//! it the manager is ended with `SIGTERM` and the pipes are closed, as Node does (where exactly the captured text ends
//! depends on the size of the reads, which neither side fixes). The text of what it printed on stderr reaches the
//! output only when it fails.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{exit, Command, ExitStatus, Stdio};

use serde_json::Value;

use super::checkout::{git, hooks_path_entries, Git};
use super::common::{is_plain_directory, DEFAULT_HOOKS_DIRECTORY, STAGES};
use super::husky::{rewrite_script, transform_hook_script, Rewrite};
use super::install::{
    apply_dispatch, plan_dispatch, write_file, Dispatch, HUSKY_DIRECTORIES, LEGACY_HOOKS_DIRECTORY, PREK_CONFIG_FILES,
};
use crate::clap_tree::{self, Outcome};
use crate::implode::removable_directory;
use crate::js::{is_js_whitespace, is_truthy, trim};
use crate::json::{self, Json};
use crate::migrate::{accessible, document, indent_for, read_text, Declined};
use crate::node_context::{any_ancestor_has, ci_root_context, DENO_FILES};
use crate::output::{write_stdout, write_streams};
use crate::vis_config::{self, ConfigState};
use crate::{fs_write, migrate};

/// `VIS_HOOK_INSTALL`.
const VIS_HOOK_INSTALL: &str = "vis hook install";

/// What `spawnSync` keeps of a child's output, both streams together (`maxBuffer`): 1 MiB.
pub(super) const MAX_BUFFER: usize = 1024 * 1024;

const NO_CONFIGURATION: &str =
    "No husky (.husky/) or prek (.pre-commit-config.yaml / prek.toml) configuration found to migrate.";

/// The text of one run and its exit status.
pub(super) struct Reply {
    pub(super) stdout: String,
    pub(super) stderr: String,
    /// What Node prints on stdout after its warnings (the closing line of the migration), so a run that merges the two streams
    /// sees Node's order.
    pub(super) tail: String,
    pub(super) code: i32,
}

impl Reply {
    pub(super) fn said(stdout: String) -> Self {
        Self { stdout, stderr: String::new(), tail: String::new(), code: 0 }
    }

    /// A `VisUserError`: its message alone on stderr.
    pub(super) fn refused(message: &str) -> Self {
        Self::refused_after(String::new(), message)
    }

    /// A `VisUserError` thrown after the command printed `stdout`.
    pub(super) fn refused_after(stdout: String, message: &str) -> Self {
        Self { stdout, stderr: format!("{message}\n"), tail: String::new(), code: 1 }
    }
}

/// What the arguments ask for.
pub(super) struct Request {
    pub(super) directory: String,
    pub(super) dry_run: bool,
}

/// `hook migrate [--dry-run] [--hooks-dir <dir>]`, parsed by the tree `manifest.json` describes. Anything the tree does
/// not take as one of these two options is Node's, and so is an option given twice and a directory the handler would
/// read differently than it is typed.
fn parse(args: &[String]) -> Result<Request, Declined> {
    let tokens = match args {
        [command, name, tokens @ ..] if command == "hook" && name == "migrate" => tokens,
        _ => return Err("not a `hook migrate` invocation"),
    };
    let Outcome::Parsed(parsed) = clap_tree::parse(&["hook", "migrate"], tokens) else {
        return Err("arguments the native tree does not take");
    };
    let passed = parsed.passed();

    if passed.iter().any(|id| !matches!(*id, "dry-run" | "hooks-dir")) {
        return Err("an option `hook migrate` does not read natively");
    }

    // A repeated option keeps its last value in Node; a shape this module does not reproduce.
    let mentions = |name: &str| {
        tokens
            .iter()
            .filter(|token| token.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with('=')))
            .count()
    };

    if mentions("--dry-run") > 1 || mentions("--hooks-dir") > 1 {
        return Err("an option given twice");
    }

    let directory = if passed.contains(&"hooks-dir") {
        parsed.value("hooks-dir").ok_or("a --hooks-dir without a value")?.to_owned()
    } else {
        DEFAULT_HOOKS_DIRECTORY.to_owned()
    };

    // Node refuses any `..` in the directory, inside a segment included (`a..b`), which `is_plain_directory` lets through.
    if !is_plain_directory(&directory) || directory.contains("..") {
        return Err("a hooks directory the handler reads differently than it is typed");
    }

    Ok(Request { directory, dry_run: parsed.flag("dry-run") })
}

/// What the run needs to know about where it is.
pub(super) struct Context {
    pub(super) cwd: PathBuf,
    /// `visConfig?.editorconfig ?? true`.
    pub(super) use_editorconfig: bool,
}

/// The context of the run, when Node would reach the same answer from the working directory: a unix CI run off a terminal at
/// the root of a pnpm workspace with no Deno file and a `vis.config` that is a literal Node reads the same way.
fn context() -> Result<Context, Declined> {
    let cwd = env::current_dir().map_err(|_| "no working directory")?;

    if !ci_root_context(&cwd) || any_ancestor_has(&cwd, &DENO_FILES) || cwd.as_os_str().as_bytes().ends_with(b"/") {
        return Err("not a CI run at the root of a pnpm workspace Node would answer the same way");
    }

    if let Some(reason) = migrate::config_unreadable(&cwd) {
        return Err(reason);
    }

    let use_editorconfig = match vis_config::read(&cwd) {
        ConfigState::Static(Value::Object(config)) => match config.get("editorconfig") {
            None | Some(Value::Null) => true,
            Some(value @ Value::Bool(_)) => is_truthy(value),
            Some(_) => return Err("an `editorconfig` setting that is not a boolean"),
        },
        _ => true,
    };

    Ok(Context { cwd, use_editorconfig })
}

/// `detectHuskyDirectory`: the first of `.husky` and `.config/husky` that is a directory. A link on the way is Node's (it
/// follows it to read and removes only the link).
fn detect_husky(cwd: &Path) -> Result<Option<&'static str>, Declined> {
    for directory in HUSKY_DIRECTORIES {
        if directory.contains('/') {
            let parent = Path::new(directory)
                .parent()
                .map(|parent| cwd.join(parent))
                .ok_or("a husky directory with no parent")?;

            match fs::symlink_metadata(&parent) {
                Ok(metadata) if metadata.is_symlink() => return Err("a link on the way to the husky directory"),
                Ok(_) => {}
                Err(error) if is_missing(&error) => continue,
                Err(_) => return Err("a path that cannot be inspected"),
            }
        }

        match fs::symlink_metadata(cwd.join(directory)) {
            Ok(metadata) if metadata.is_symlink() => return Err("a husky directory that is a link"),
            Ok(metadata) if metadata.is_dir() => return Ok(Some(directory)),
            Ok(_) => {}
            Err(error) if is_missing(&error) => {}
            Err(_) => return Err("a path that cannot be inspected"),
        }
    }

    Ok(None)
}

/// A path that is not there, or has a file where a directory should be.
pub(super) fn is_missing(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

/// `detectPrekConfig`: the first of the three config files that is accessible.
fn detect_prek(cwd: &Path) -> Result<Option<&'static str>, Declined> {
    for file in PREK_CONFIG_FILES {
        match fs::metadata(cwd.join(file)) {
            Ok(_) => return Ok(Some(file)),
            Err(error) if is_missing(&error) => {}
            Err(_) => return Err("a path that cannot be inspected"),
        }
    }

    Ok(None)
}

/// One file of the husky directory that is migrated: a hook, or `common.sh`.
struct Hook {
    name: String,
    content: String,
}

/// `readHuskyHooks`: the hooks and `common.sh` of the husky directory, in the order `readdirSync` lists them (byte order).
/// A directory entry Node's `statSync` cannot read is an exception there; a link, a name that is not text and a file that is
/// not UTF-8 are not reproduced here.
fn read_husky_hooks(cwd: &Path, husky: &str) -> Result<Vec<Hook>, Declined> {
    let directory = cwd.join(husky);
    let mut names: Vec<OsString> = Vec::new();

    for entry in fs::read_dir(&directory).map_err(|_| "a husky directory that cannot be listed")? {
        names.push(entry.map_err(|_| "a husky directory that cannot be listed")?.file_name());
    }

    names.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));

    let mut hooks = Vec::new();

    for name in names {
        let name = name.into_string().map_err(|_| "a husky entry whose name is not text")?;

        if name == "_" || name == ".gitignore" || name.starts_with('.') {
            continue;
        }

        let path = directory.join(&name);

        if fs::symlink_metadata(&path).map_err(|_| "a husky entry that cannot be inspected")?.is_symlink() {
            return Err("a link in the husky directory");
        }

        // `statSync` throws for what it cannot reach; only a regular file goes on.
        if !fs::metadata(&path).map_err(|_| "a husky entry that cannot be inspected")?.is_file() {
            continue;
        }

        if !STAGES.contains(&name.as_str()) && name != "common.sh" {
            continue;
        }

        hooks.push(Hook { content: read_text(&path)?, name });
    }

    Ok(hooks)
}

/// `detectPackageManager` for a pnpm workspace root, which is the only one this module is asked in: Node looks for the pnpm
/// files first.
fn package_manager(cwd: &Path) -> Result<&'static str, Declined> {
    if accessible(&cwd.join("pnpm-lock.yaml"))? || accessible(&cwd.join("pnpm-workspace.yaml"))? {
        Ok("pnpm")
    } else {
        Err("a package manager other than pnpm")
    }
}

/// Whether two relative hooks directories are the same, or one holds the other.
fn overlaps(left: &str, right: &str) -> bool {
    let (left, right): (Vec<&str>, Vec<&str>) = (left.split('/').collect(), right.split('/').collect());

    left.iter().zip(&right).all(|(left, right)| left == right)
}

/// What `core.hooksPath` is before Node gets to it, and what is left of it when Node has run its first step.
#[derive(Debug, PartialEq, Eq)]
struct HooksPath {
    /// `git config --local --unset core.hooksPath`: a husky value, which husky itself set.
    unset: bool,
    /// What the repository's own scopes say once that is done.
    existing: String,
}

/// The first steps of Node on `core.hooksPath`, decided from what git lists. Node reads `git config --local
/// core.hooksPath` (`local`) and unsets it when it starts with `.husky`. `installHooks` then reads the value of the
/// repository's scopes and keeps it only when it is the dispatcher (`entries` is `git config --show-scope --get-all`).
///
/// Anything else is Node's: a value another tool set (Node leaves it and warns), a value the `--local` query does not
/// see (an included file), more than one value in the local file, and a value of the worktree scope.
fn plan_hooks_path(
    local: &str,
    entries: &[(String, String)],
    target: &str,
    arbitrate: bool,
    unset_when: fn(&str) -> bool,
) -> Result<HooksPath, Declined> {
    let in_local: Vec<&str> =
        entries.iter().filter(|(scope, _)| scope == "local").map(|(_, value)| value.as_str()).collect();

    // Node's own question and the listing must agree on what the repository's config file says.
    if in_local.len() > 1 || trim(in_local.last().copied().unwrap_or("")) != local {
        return Err("a core.hooksPath the `--local` query and the listing read differently");
    }

    let unset = unset_when(local);
    let existing = entries
        .iter()
        .rfind(|(scope, _)| !(unset && scope == "local"))
        .map(|(scope, value)| {
            if scope == "local" || scope == "worktree" {
                value.trim_end_matches(is_js_whitespace).to_owned()
            } else {
                String::new()
            }
        })
        .unwrap_or_default();

    if arbitrate && !existing.is_empty() && existing != target {
        return Err("a core.hooksPath another tool set, which Node arbitrates");
    }

    Ok(HooksPath { unset, existing })
}

/// `access(2)` of `path` for `mode`.
pub(super) fn may(path: &Path, mode: libc::c_int) -> bool {
    std::ffi::CString::new(path.as_os_str().as_bytes()).is_ok_and(|path| {
        // SAFETY: `path` is a NUL-terminated string that lives through the call.
        unsafe { libc::access(path.as_ptr(), mode) == 0 }
    })
}

/// Whether the hooks directory and the hooks in it take what Node writes: every directory on the way is a real one (or
/// not there yet, below one that takes new entries) and a hook already there is a regular file that can be written.
pub(super) fn check_target<'a>(
    cwd: &Path,
    directory: &str,
    names: impl IntoIterator<Item = &'a str>,
) -> Result<(), Declined> {
    let mut path = cwd.to_path_buf();
    let mut deepest = cwd.to_path_buf();
    let mut complete = true;

    for segment in directory.split('/') {
        path.push(segment);

        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => deepest.clone_from(&path),
            Ok(_) => return Err("a link or a file where the hooks directory belongs"),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                complete = false;

                break;
            }
            Err(_) => return Err("a path that cannot be inspected"),
        }
    }

    if !may(&deepest, libc::W_OK | libc::X_OK) {
        return Err("a hooks directory that takes no new files");
    }

    if !complete {
        return Ok(());
    }

    for name in names {
        let file = path.join(name);

        match fs::symlink_metadata(&file) {
            Ok(metadata) if metadata.is_file() && may(&file, libc::W_OK) => {}
            Ok(_) => return Err("a hook in the hooks directory that cannot be overwritten"),
            Err(error) if is_missing(&error) => {}
            Err(_) => return Err("a path that cannot be inspected"),
        }
    }

    Ok(())
}

/// The text of `package.json` once its scripts are cleaned, and what to print about it.
struct Cleaned {
    text: String,
    changes: Vec<String>,
}

/// `cleanPackageJsonScripts` over the text of a `package.json`. `None` when no script changes (the file is not written).
/// A document or a script this module does not read exactly as Node does is an `Err`.
fn clean_scripts(
    text: &str,
    use_editorconfig: bool,
    path: &Path,
    install_command: &str,
) -> Result<Option<Cleaned>, Declined> {
    let mut document_value =
        json::parse(text).ok_or("a package.json that JSON.parse may read differently, or that is not JSON")?;
    // `null` is a TypeError in Node and any other scalar has no scripts; the object is the shape this port reads.
    let Json::Object(fields) = &mut document_value else {
        return Err("a package.json that is not an object");
    };
    let mut changes = Vec::new();

    if let Some((_, scripts)) = fields.iter_mut().find(|(name, _)| name == "scripts") {
        match scripts {
            Json::Object(entries) => {
                for (name, value) in entries.iter_mut() {
                    let Json::Str(script) = value else { continue };

                    match rewrite_script(script, install_command) {
                        Rewrite::Unchanged => {}
                        Rewrite::Unsupported => return Err("a script that calls husky and installs through vis"),
                        Rewrite::Changed(rewritten) => {
                            changes.push(if script.contains(VIS_HOOK_INSTALL) {
                                format!("updated \"{name}\" script")
                            } else {
                                format!("replaced husky with \"{install_command}\" in \"{name}\" script")
                            });
                            *script = rewritten;
                        }
                    }
                }
            }
            // `if (scripts)`: absent or falsy values have no entries; any other value is indexed by position.
            Json::Null | Json::Bool(false) | Json::Int(0) => {}
            Json::Str(text) if text.is_empty() => {}
            _ => return Err("a `scripts` value that is not an object"),
        }
    }

    if changes.is_empty() {
        return Ok(None);
    }

    let indent = indent_for(path, Some(text), use_editorconfig)?;

    Ok(Some(Cleaned { text: document(&document_value, &indent), changes }))
}

/// The one thing `hook migrate` does to `package.json`, read before the package manager runs (which edits the file).
fn plan_package_json(cwd: &Path, context: &Context, install_command: &str) -> Result<(), Declined> {
    let path = cwd.join("package.json");

    if !accessible(&path)? {
        return Ok(());
    }

    let text = read_text(&path)?;

    if clean_scripts(&text, context.use_editorconfig, &path, install_command)?.is_some() {
        // The file is rewritten in place; a refused open leaves it as it is.
        fs_write::open_for_write(&path).map_err(|_| "a package.json that cannot be opened for writing")?;
    }

    Ok(())
}

/// What happened to `<package manager> remove husky`.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Removal {
    Removed,
    /// It failed; the trimmed text of its stderr, or `None` when there is none to read (it could not be started).
    Failed(Option<String>),
}

fn set_non_blocking(descriptor: libc::c_int) {
    // SAFETY: `fcntl` with these arguments only reads and sets the flags of an open descriptor.
    unsafe {
        let flags = libc::fcntl(descriptor, libc::F_GETFL);

        libc::fcntl(descriptor, libc::F_SETFL, flags | libc::O_NONBLOCK);
    }
}

/// Reads what a non-blocking pipe holds now, up to the chunk that takes `total` past `limit`. `false` once it is closed.
fn drain(pipe: &mut impl Read, keep: Option<&mut Vec<u8>>, total: &mut usize, limit: usize) -> bool {
    let mut buffer = [0_u8; 65536];
    let mut keep = keep;

    loop {
        match pipe.read(&mut buffer) {
            Ok(0) => return false,
            Ok(read) => {
                *total += read;

                if let Some(keep) = keep.as_deref_mut() {
                    keep.extend_from_slice(&buffer[..read]);
                }

                if *total > limit {
                    return true;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return true,
            Err(_) => return false,
        }
    }
}

/// `spawnSync(program, args, { cwd, encoding: "utf8", stdio: "pipe" })` and what `uninstallHuskyPackage` reads of it.
/// The child's output is read while it runs, so a full pipe never stops it, and kept up to [`MAX_BUFFER`] bytes: past
/// that Node ends the child with `SIGTERM`, as this does.
pub(super) fn spawn_captured(program: &str, args: &[&str], cwd: &Path, limit: usize) -> Removal {
    let mut command = Command::new(program);

    command
        .args(args)
        .current_dir(cwd)
        // What Node's own startup adds to the environment of everything it runs.
        .env("CEREBRO_OUTPUT_LEVEL", "32")
        .env("VIS_MONOREPO_ROOT", cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let Ok(mut child) = command.spawn() else { return Removal::Failed(None) };

    // `spawnSync` gives no input: the child reads end of file at once.
    drop(child.stdin.take());

    let (Some(mut stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();

        return Removal::Failed(None);
    };

    set_non_blocking(stdout.as_raw_fd());
    set_non_blocking(stderr.as_raw_fd());

    let mut kept = Vec::new();
    let mut total = 0;
    let mut open = [true, true];
    let mut exited: Option<Option<ExitStatus>> = None;

    // `spawnSync` is done when the child has exited and both pipes have reached end of file: a process the manager left
    // running in the background, which still holds them, is waited for as well.
    let status: Option<ExitStatus> = loop {
        if !open[0] && !open[1] {
            break match exited {
                Some(status) => status,
                None => child.wait().ok(),
            };
        }

        let mut descriptors = Vec::with_capacity(2);

        if open[0] {
            descriptors.push(libc::pollfd { fd: stdout.as_raw_fd(), events: libc::POLLIN, revents: 0 });
        }

        if open[1] {
            descriptors.push(libc::pollfd { fd: stderr.as_raw_fd(), events: libc::POLLIN, revents: 0 });
        }

        // SAFETY: `descriptors` is a valid array of `pollfd` of the length given.
        unsafe { libc::poll(descriptors.as_mut_ptr(), descriptors.len() as libc::nfds_t, 20) };

        open[0] = open[0] && drain(&mut stdout, None, &mut total, limit);
        open[1] = open[1] && drain(&mut stderr, Some(&mut kept), &mut total, limit);

        if total > limit {
            // Node ends the child with `SIGTERM` and closes both pipes: what has been read is what is kept.
            // SAFETY: the child is ours and has not been waited for; `kill` only sends the signal.
            unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };

            drop(stdout);
            drop(stderr);

            break child.wait().ok();
        }

        if exited.is_none() {
            exited = match child.try_wait() {
                Ok(Some(status)) => Some(Some(status)),
                Ok(None) => None,
                Err(_) => Some(None),
            };
        }
    };

    if status.is_some_and(|status| status.success()) {
        return Removal::Removed;
    }

    Removal::Failed(Some(trim(&String::from_utf8_lossy(&kept)).to_owned()))
}

/// What the repository around the run needs before the hooks directory is written: the line `installHooks` prints when it has
/// one, the `core.hooksPath` to unset, and the dispatcher to write.
pub(super) struct Repository {
    /// The line `installHooks` prints (`logger.info(message)`), when it has one.
    pub(super) install_note: Option<&'static str>,
    unset_hooks_path: bool,
    dispatch: Option<Dispatch>,
}

/// The steps of Node on the repository that the husky and the prek flow share (`core.hooksPath` first, then `installHooks`),
/// decided without writing anything. `unset_when` is the test each flow makes of the value `core.hooksPath` has before it:
/// when it holds, Node unsets it.
pub(super) fn plan_repository(
    cwd: &Path,
    directory: &str,
    unset_when: fn(&str) -> bool,
) -> Result<Repository, Declined> {
    if directory.split('/').next() == Some(".git") {
        return Err("a hooks directory below .git");
    }

    if directory == LEGACY_HOOKS_DIRECTORY || fs::symlink_metadata(cwd.join(LEGACY_HOOKS_DIRECTORY)).is_ok() {
        return Err("a pre-1.0 .vis-hooks directory, which Node moves");
    }

    let target = format!("{directory}/_");
    let hooks_disabled = env::var_os("VIS_GIT_HOOKS").is_some_and(|value| value == "0");
    let mut repository = Repository { install_note: None, unset_hooks_path: false, dispatch: None };

    match git(cwd, &["rev-parse", "--show-prefix"]).ok_or("git text that is not ASCII")? {
        Git::Unavailable => return Err("no git"),
        Git::Failed => {
            repository.install_note =
                Some(if hooks_disabled { SKIP_INSTALL } else { ".git directory not found (not a git repository)" });
        }
        Git::Text(prefix) if !prefix.is_empty() => {
            return Err("a working directory below the top level of the repository")
        }
        Git::Text(_) => {
            let local = match git(cwd, &["config", "--local", "core.hooksPath"]).ok_or("git text that is not ASCII")? {
                Git::Text(value) => value,
                Git::Failed => String::new(),
                Git::Unavailable => return Err("no git"),
            };
            let entries =
                hooks_path_entries(cwd).ok_or("a core.hooksPath git lists in a way this module does not read")?;
            let hooks_path = plan_hooks_path(&local, &entries, &target, !hooks_disabled, unset_when)?;

            repository.unset_hooks_path = hooks_path.unset;

            if hooks_disabled {
                repository.install_note = Some(SKIP_INSTALL);
            } else {
                repository.dispatch =
                    Some(plan_dispatch(cwd, directory, &hooks_path.existing).ok_or("a repository Node arbitrates")?);
            }
        }
    }

    Ok(repository)
}

/// The first two effects of both flows: unset the `core.hooksPath` that is another tool's, then write the dispatcher and
/// point `core.hooksPath` at it. A failure is a hand-over: both steps are idempotent, so Node's run over what is there ends in
/// the tree it would have written itself.
pub(super) fn apply_repository(repository: &Repository, cwd: &Path) -> Result<(), Declined> {
    if repository.unset_hooks_path {
        let unset = Command::new("git")
            .args(["config", "--local", "--unset", "core.hooksPath"])
            .current_dir(cwd)
            .stderr(Stdio::null())
            .status();

        if !unset.is_ok_and(|status| status.success()) {
            return Err("core.hooksPath could not be unset");
        }
    }

    if let Some(dispatch) = &repository.dispatch {
        apply_dispatch(dispatch, cwd).ok_or("the dispatcher could not be written, which only Node reports")?;
    }

    Ok(())
}

/// What is decided before the first effect.
struct Plan {
    husky: &'static str,
    directory: String,
    hooks: Vec<Hook>,
    repository: Repository,
    manager: &'static str,
}

/// Reads everything the effects depend on and decides what each of them is.
fn plan_effects(context: &Context, husky: &'static str, directory: &str, hooks: Vec<Hook>) -> Result<Plan, Declined> {
    let cwd = &context.cwd;

    if overlaps(directory, husky) {
        return Err("a hooks directory that holds the husky directory or is held by it");
    }

    let plan = Plan {
        husky,
        directory: directory.to_owned(),
        repository: plan_repository(cwd, directory, |value| value.starts_with(".husky"))?,
        hooks,
        manager: package_manager(cwd)?,
    };

    check_target(cwd, directory, plan.hooks.iter().map(|hook| hook.name.as_str()))?;

    let install_command = install_command(directory);

    plan_package_json(cwd, context, &install_command)?;

    let husky_path = cwd.join(husky);
    let parent = husky_path.parent().ok_or("a husky directory with no parent")?;

    if !removable_directory(&husky_path, parent) {
        return Err("a husky directory this process cannot remove");
    }

    Ok(plan)
}

/// `installHooks` when `VIS_GIT_HOOKS` is `0`.
const SKIP_INSTALL: &str = "skip install (git hooks disabled via VIS_GIT_HOOKS=0)";

/// A failure after the package manager has run, which cannot be handed to Node.
struct Late(String);

/// The step of Node after the package manager: `cleanPackageJsonScripts`, then the removal of the husky directory.
fn finish(context: &Context, plan: &Plan, out: &mut String) -> Result<(), Late> {
    let cwd = &context.cwd;
    let path = cwd.join("package.json");
    let install_command = install_command(&plan.directory);

    let late = |what: &str, reason: &dyn std::fmt::Display| {
        Late(format!("{what}: {reason} (the package manager has already run, and {}/ is still there)", plan.husky))
    };

    // The manager has just edited the file, so it is read again, with the same rules as before.
    if accessible(&path).map_err(|reason| late("package.json", &reason))? {
        let text = read_text(&path).map_err(|reason| late("package.json", &reason))?;
        let cleaned = clean_scripts(&text, context.use_editorconfig, &path, &install_command)
            .map_err(|reason| late("package.json", &reason))?;

        if let Some(cleaned) = cleaned {
            let mut file = fs_write::open_for_write(&path).map_err(|error| late("package.json", &error))?;

            fs_write::overwrite(&mut file, &cleaned.text).map_err(|error| late("package.json", &error))?;

            out.push_str("Updated package.json scripts:\n");

            for change in cleaned.changes {
                out.push_str(&format!("  {change}\n"));
            }
        }
    }

    // `rmSync(path, { force: true, recursive: true })`: a directory with all it holds, a file or a link on its own, nothing
    // when it is not there.
    let husky_path = cwd.join(plan.husky);
    let removed = match fs::symlink_metadata(&husky_path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(&husky_path),
        Ok(_) => fs::remove_file(&husky_path),
        Err(error) if is_missing(&error) => Ok(()),
        Err(error) => Err(error),
    };

    removed.map_err(|error| late(plan.husky, &error))?;

    out.push_str(&format!("Removed {}/\n", plan.husky));

    Ok(())
}

/// What replaces a husky call in a script: `vis hook install`, naming the directory when it is not the default.
fn install_command(directory: &str) -> String {
    if directory == DEFAULT_HOOKS_DIRECTORY {
        VIS_HOOK_INSTALL.to_owned()
    } else {
        format!("{VIS_HOOK_INSTALL} --hooks-dir {directory}")
    }
}

pub(super) fn hooks_count(count: usize) -> String {
    format!("{count} hook{}", if count == 1 { "" } else { "s" })
}

/// The dry run: what Node prints, with nothing written.
fn dry_run(husky: &str, directory: &str, hooks: &[Hook]) -> String {
    let mut out = String::from("(dry-run) no files will be written\n");

    out.push_str(&format!("Found husky at {husky}/\n"));

    if hooks.is_empty() {
        out.push_str("No user-defined hooks found in husky directory.\n");
    }

    for hook in hooks {
        out.push_str(&format!(
            "  ({}) {}\n",
            if hook.name == "common.sh" { "would copy" } else { "would migrate" },
            hook.name
        ));
    }

    out.push_str("  (would remove) husky npm package\n");
    out.push_str(&format!(
        "  (would replace) husky install calls in package.json scripts with \"{VIS_HOOK_INSTALL}\"\n"
    ));
    out.push_str(&format!("  (would remove) {husky}/ directory\n"));

    let migrated = hooks.iter().filter(|hook| hook.name != "common.sh").count();

    out.push_str(&format!("would migrate {} from {husky}/ to {directory}/\n", hooks_count(migrated)));

    out
}

/// Plans and carries out the migration. `Err` is a hand-over, and nothing the run printed or wrote is left undone by it
/// beyond what Node's own run repeats (see the module documentation).
fn answer(args: &[String]) -> Result<Reply, Declined> {
    let request = parse(args)?;
    let context = context()?;
    let cwd = &context.cwd;
    let husky = detect_husky(cwd)?;
    let prek = detect_prek(cwd)?;

    let husky = match (husky, prek) {
        (Some(husky), Some(prek)) => {
            return Ok(Reply::refused(&format!(
                "Found both husky ({husky}/) and prek ({prek}). Migrate one at a time \u{2014} rename or remove one before retrying."
            )));
        }
        (None, None) => return Ok(Reply::refused(NO_CONFIGURATION)),
        (None, Some(prek)) => return super::prek::answer(&request, &context, prek),
        (Some(husky), None) => husky,
    };

    let hooks = read_husky_hooks(cwd, husky)?;

    if request.dry_run {
        return Ok(Reply::said(dry_run(husky, &request.directory, &hooks)));
    }

    let plan = plan_effects(&context, husky, &request.directory, hooks)?;

    // Every decision is made. The effects are Node's, in Node's order.
    apply_repository(&plan.repository, cwd)?;

    let mut out = format!("Found husky at {husky}/\n");

    if plan.hooks.is_empty() {
        out.push_str("No user-defined hooks found in husky directory.\n");
    }

    if let Some(note) = plan.repository.install_note {
        out.push_str(note);
        out.push('\n');
    }

    let target = cwd.join(&plan.directory);

    fs::create_dir_all(&target).map_err(|_| "the hooks directory could not be created, which only Node reports")?;

    let has_common = plan.hooks.iter().any(|hook| hook.name == "common.sh");
    let mut migrated = 0;

    for hook in &plan.hooks {
        let common = hook.name == "common.sh";
        let content = if common { hook.content.clone() } else { transform_hook_script(&hook.content, has_common) };

        write_file(&target.join(&hook.name), &content, 0o755)
            .map_err(|_| "a hook could not be written, which only Node reports")?;

        if common {
            out.push_str("  Copied common.sh\n");
        } else {
            out.push_str(&format!("  Migrated {}\n", hook.name));
            migrated += 1;
        }
    }

    out.push_str(&format!("Removing husky package via {}...\n", plan.manager));

    // The point of no return: the manager is started once, and nothing after it is handed over.
    if let Removal::Failed(stderr) = spawn_captured(plan.manager, &["remove", "husky"], cwd, MAX_BUFFER) {
        out.push_str(&format!(
            "Warning: failed to remove husky via {} ({})\n",
            plan.manager,
            stderr.as_deref().unwrap_or("unknown error")
        ));
    }

    if let Err(Late(reason)) = finish(&context, &plan, &mut out) {
        write_streams("hook migrate", &out, "");
        crate::error::WrapperError::write("hook migrate", "the migration", io::Error::other(reason)).exit();
    }

    out.push_str(&format!(
        "Migration complete: {} migrated from {husky}/ to {}/\n",
        hooks_count(migrated),
        plan.directory
    ));

    Ok(Reply::said(out))
}

/// Answers `vis hook migrate` natively or hands the whole invocation to Node.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    match answer(args) {
        Ok(reply) => {
            write_streams("hook migrate", &reply.stdout, &reply.stderr);

            if !reply.tail.is_empty() {
                write_stdout("hook migrate", "the output", &reply.tail);
            }

            exit(reply.code);
        }
        Err(reason) => crate::process::delegate_because(reason, crate::process::Kind::of(reason), raw_args),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    /// A fresh directory holding `files`.
    fn workspace(files: &[(&str, &str)]) -> PathBuf {
        let root = env::temp_dir().join(format!(
            "vis-hook-migrate-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));

        let _ = fs::remove_dir_all(&root);

        for (name, content) in files {
            let path = root.join(name);

            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }

        fs::create_dir_all(&root).unwrap();

        root
    }

    fn words(args: &[&str]) -> Vec<String> {
        ["hook", "migrate"].iter().chain(args).map(|word| (*word).to_owned()).collect()
    }

    fn parsed(args: &[&str]) -> Option<(String, bool)> {
        parse(&words(args)).ok().map(|request| (request.directory, request.dry_run))
    }

    #[test]
    fn the_two_options_are_read_in_any_order_and_spelling() {
        assert_eq!(parsed(&[]), Some((".vis/hooks".into(), false)));
        assert_eq!(parsed(&["--dry-run"]), Some((".vis/hooks".into(), true)));
        assert_eq!(parsed(&["--hooks-dir", ".githooks"]), Some((".githooks".into(), false)));
        assert_eq!(parsed(&["--hooks-dir=ci/hooks", "--dry-run"]), Some(("ci/hooks".into(), true)));
        assert_eq!(parsed(&["--dry-run", "--hooks-dir", "a/b"]), Some(("a/b".into(), true)));
    }

    #[test]
    fn every_other_shape_is_nodes() {
        for rejected in [
            &["--force"][..],
            &["--bogus"],
            &["extra"],
            &["--quiet"],
            &["--verbose"],
            &["--no-color"],
            &["--cwd", "."],
            &["--help"],
            &["--version"],
            &["--dry-run", "--dry-run"],
            &["--dry-run=true"],
            &["--no-dry-run"],
            &["--hooks-dir"],
            &["--hooks-dir="],
            &["--hooks-dir", "a", "--hooks-dir", "b"],
            &["--hooks-dir=a", "--hooks-dir", "b"],
            &["--hooks-dir", "/abs"],
            &["--hooks-dir", "a/../b"],
            &["--hooks-dir", "a..b"],
            &["--hooks-dir", "..a"],
            &["--hooks-dir", "123"],
            &["--hooks-dir", "true"],
            &["--hooks-dir", "dir/"],
            &["--hooks-dir", "a b"],
            &["--hooks-dir", "caf\u{e9}"],
            &["--"],
        ] {
            assert!(parsed(rejected).is_none(), "{rejected:?}");
        }

        assert!(parse(&["hook".to_owned(), "install".to_owned()]).is_err());
        assert!(parse(&[]).is_err());
    }

    #[test]
    fn two_directories_overlap_when_one_holds_the_other() {
        assert!(overlaps(".husky", ".husky"));
        assert!(overlaps(".husky/inner", ".husky"));
        assert!(overlaps(".config", ".config/husky"));
        assert!(overlaps(".config/husky/x", ".config/husky"));
        assert!(!overlaps(".husky-vis", ".husky"));
        assert!(!overlaps(".vis/hooks", ".husky"));
        assert!(!overlaps(".config/other", ".config/husky"));
    }

    fn entries(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(scope, value)| ((*scope).to_owned(), (*value).to_owned())).collect()
    }

    fn hooks_path(local: &str, list: &[(&str, &str)], arbitrate: bool) -> Result<HooksPath, Declined> {
        plan_hooks_path(local, &entries(list), ".vis/hooks/_", arbitrate, |value| value.starts_with(".husky"))
    }

    #[test]
    fn a_hooks_path_is_unset_when_husky_set_it_and_kept_when_it_is_the_dispatcher() {
        assert_eq!(hooks_path("", &[], true), Ok(HooksPath { unset: false, existing: String::new() }));
        assert_eq!(
            hooks_path(".husky/_", &[("local", ".husky/_")], true),
            Ok(HooksPath { unset: true, existing: String::new() })
        );
        assert_eq!(
            hooks_path(".husky", &[("local", ".husky")], true),
            Ok(HooksPath { unset: true, existing: String::new() })
        );
        assert_eq!(
            hooks_path(".vis/hooks/_", &[("local", ".vis/hooks/_")], true),
            Ok(HooksPath { unset: false, existing: ".vis/hooks/_".into() })
        );
        // A value only the global configuration set is nobody's claim on the repository.
        assert_eq!(
            hooks_path("", &[("global", "/nowhere")], true),
            Ok(HooksPath { unset: false, existing: String::new() })
        );
        assert_eq!(
            hooks_path("", &[("local", ".vis/hooks/_"), ("command", "/x")], true),
            Err("a core.hooksPath the `--local` query and the listing read differently")
        );
    }

    #[test]
    fn a_husky_value_is_unset_before_the_install_is_skipped() {
        // `VIS_GIT_HOOKS=0` skips before the value is looked at, so another tool's value is not Node's business then.
        assert_eq!(
            hooks_path(".husky/_", &[("local", ".husky/_")], false),
            Ok(HooksPath { unset: true, existing: String::new() })
        );
        assert_eq!(hooks_path(".githooks", &[("local", ".githooks")], false).map(|plan| plan.unset), Ok(false));
        assert!(hooks_path(".githooks", &[("local", ".githooks")], true).is_err());
    }

    #[test]
    fn what_node_arbitrates_is_node_s() {
        for (local, list) in [
            ("", &[("worktree", ".husky/_")][..]),
            (".husky/_", &[("local", ".husky/_"), ("worktree", ".husky/_")]),
            (".husky/_", &[("local", ".husky/_"), ("local", ".husky/_")]),
            ("", &[("local", ".husky/_")]),
            (".husky/_", &[]),
            (".githooks", &[("local", ".githooks")]),
            (".vis/hooks", &[("local", ".vis/hooks")]),
            ("sub/.vis/hooks/_", &[("local", "sub/.vis/hooks/_")]),
        ] {
            assert!(hooks_path(local, list, true).is_err(), "{local:?} {list:?}");
        }
    }

    #[test]
    fn a_husky_directory_is_the_first_real_directory() {
        let root = workspace(&[(".husky/pre-commit", "x"), (".config/husky/pre-push", "y")]);

        assert_eq!(detect_husky(&root), Ok(Some(".husky")));

        fs::remove_dir_all(root.join(".husky")).unwrap();

        assert_eq!(detect_husky(&root), Ok(Some(".config/husky")));

        let file = workspace(&[(".husky", "a file")]);

        assert_eq!(detect_husky(&file), Ok(None));

        let none = workspace(&[]);

        assert_eq!(detect_husky(&none), Ok(None));
    }

    #[test]
    fn a_link_on_the_way_to_the_husky_directory_is_nodes() {
        let root = workspace(&[("other/pre-commit", "x")]);

        std::os::unix::fs::symlink("other", root.join(".husky")).unwrap();

        assert!(detect_husky(&root).is_err());

        let config = workspace(&[("other/husky/pre-commit", "x")]);

        std::os::unix::fs::symlink("other", config.join(".config")).unwrap();

        assert!(detect_husky(&config).is_err());
    }

    #[test]
    fn the_first_prek_file_is_the_one_named() {
        let root = workspace(&[(".pre-commit-config.yml", ""), ("prek.toml", "")]);

        assert_eq!(detect_prek(&root), Ok(Some(".pre-commit-config.yml")));
        assert_eq!(detect_prek(&workspace(&[])), Ok(None));
    }

    #[test]
    fn hooks_are_read_in_byte_order_and_the_rest_is_skipped() {
        let root = workspace(&[
            (".husky/pre-push", "c"),
            (".husky/common.sh", "b"),
            (".husky/commit-msg", "a"),
            (".husky/_/husky.sh", "x"),
            (".husky/.gitignore", "_"),
            (".husky/.hidden", "h"),
            (".husky/README.md", "r"),
            (".husky/custom", "c"),
            (".husky/sub/pre-commit", "n"),
        ]);
        let names: Vec<String> = read_husky_hooks(&root, ".husky").unwrap().into_iter().map(|hook| hook.name).collect();

        assert_eq!(names, ["commit-msg", "common.sh", "pre-push"]);
    }

    #[test]
    fn what_node_reads_differently_is_nodes() {
        let linked = workspace(&[(".husky/real", "x")]);

        std::os::unix::fs::symlink("real", linked.join(".husky/pre-commit")).unwrap();

        assert!(read_husky_hooks(&linked, ".husky").is_err());

        let dangling = workspace(&[(".husky/pre-commit", "x")]);

        std::os::unix::fs::symlink("missing", dangling.join(".husky/bad")).unwrap();

        assert!(read_husky_hooks(&dangling, ".husky").is_err(), "statSync throws for it in Node");

        let binary = workspace(&[]);

        fs::create_dir_all(binary.join(".husky")).unwrap();
        fs::write(binary.join(".husky/pre-commit"), [0x65, 0xff]).unwrap();

        assert!(read_husky_hooks(&binary, ".husky").is_err());
    }

    fn cleaned(text: &str, command: &str) -> Result<Option<(String, Vec<String>)>, Declined> {
        clean_scripts(text, false, Path::new("/nonexistent/package.json"), command)
            .map(|cleaned| cleaned.map(|cleaned| (cleaned.text, cleaned.changes)))
    }

    #[test]
    fn scripts_are_rewritten_in_place_and_reported_in_order() {
        let text = "{\n  \"name\": \"r\",\n  \"scripts\": {\n    \"a\": \"husky install\",\n    \"b\": \"echo\",\n    \"c\": \"vis hook install \",\n    \"d\": 1\n  }\n}\n";
        let (rewritten, changes) = cleaned(text, "vis hook install").unwrap().unwrap();

        assert_eq!(
            rewritten,
            "{\n  \"name\": \"r\",\n  \"scripts\": {\n    \"a\": \"vis hook install\",\n    \"b\": \"echo\",\n    \"c\": \"vis hook install\",\n    \"d\": 1\n  }\n}\n"
        );
        assert_eq!(changes, ["replaced husky with \"vis hook install\" in \"a\" script", "updated \"c\" script"]);
    }

    #[test]
    fn a_custom_directory_is_named_in_the_replacement() {
        let (rewritten, changes) =
            cleaned("{\"scripts\":{\"p\":\"husky\"}}", "vis hook install --hooks-dir .githooks").unwrap().unwrap();

        assert!(rewritten.contains("\"p\": \"vis hook install --hooks-dir .githooks\""));
        assert_eq!(changes, ["replaced husky with \"vis hook install --hooks-dir .githooks\" in \"p\" script"]);
    }

    #[test]
    fn a_document_without_a_change_is_not_written() {
        for text in [
            "{}",
            "{\"scripts\":{}}",
            "{\"scripts\":{\"a\":\"tsc\"}}",
            "{\"scripts\":null}",
            "{\"scripts\":\"\"}",
            "{\"scripts\":0}",
            "{\"scripts\":false}",
        ] {
            assert!(matches!(cleaned(text, "vis hook install"), Ok(None)), "{text}");
        }
    }

    #[test]
    fn a_document_or_script_this_port_does_not_read_is_nodes() {
        for text in [
            "{ nope",
            "null",
            "[]",
            "\"x\"",
            "{\"scripts\":\"husky\"}",
            "{\"scripts\":[\"husky\"]}",
            "{\"scripts\":{\"a\":\"husky && vis hook install\"}}",
            "{\"v\":1.5,\"scripts\":{\"a\":\"husky\"}}",
            "{\"2\":1,\"scripts\":{\"a\":\"husky\"}}",
            "{\"a\":1,\"a\":2}",
            "\u{feff}{}",
        ] {
            assert!(cleaned(text, "vis hook install").is_err(), "{text}");
        }
    }

    #[test]
    fn the_indent_is_the_first_indented_line_and_defaults_to_four_spaces() {
        let tab = cleaned("{\n\t\"scripts\": {\"p\": \"husky\"}\n}", "vis hook install").unwrap().unwrap().0;

        assert!(tab.starts_with("{\n\t\"scripts\": {\n\t\t\"p\""));

        let compact = cleaned("{\"scripts\":{\"p\":\"husky\"}}", "vis hook install").unwrap().unwrap().0;

        assert!(compact.starts_with("{\n    \"scripts\": {\n        \"p\""));
        assert!(compact.ends_with("}\n"));
    }

    #[test]
    fn the_hooks_directory_takes_what_node_writes_and_nothing_else() {
        let root = workspace(&[(".vis/hooks/pre-commit", "old")]);

        assert_eq!(check_target(&root, ".vis/hooks", ["pre-commit", "pre-push"]), Ok(()));
        assert_eq!(check_target(&root, "a/b/c", ["pre-commit"]), Ok(()), "a directory that is not there yet");

        fs::create_dir_all(root.join(".vis/hooks/pre-push")).unwrap();

        assert!(check_target(&root, ".vis/hooks", ["pre-push"]).is_err(), "a directory where a hook goes");

        let file = workspace(&[(".vis", "a file")]);

        assert!(check_target(&file, ".vis/hooks", []).is_err());

        let linked = workspace(&[("real/x", "")]);

        std::os::unix::fs::symlink("real", linked.join(".vis")).unwrap();

        assert!(check_target(&linked, ".vis/hooks", []).is_err());

        std::os::unix::fs::symlink("nowhere", root.join(".vis/hooks/pre-rebase")).unwrap();

        assert!(check_target(&root, ".vis/hooks", ["pre-rebase"]).is_err(), "a link is written through by Node");
    }

    #[test]
    fn the_dry_run_prints_what_it_would_do() {
        let hooks = vec![
            Hook { name: "commit-msg".into(), content: String::new() },
            Hook { name: "common.sh".into(), content: String::new() },
        ];

        assert_eq!(
            dry_run(".husky", ".vis/hooks", &hooks),
            "(dry-run) no files will be written\nFound husky at .husky/\n  (would migrate) commit-msg\n  (would copy) common.sh\n  (would remove) husky npm package\n  (would replace) husky install calls in package.json scripts with \"vis hook install\"\n  (would remove) .husky/ directory\nwould migrate 1 hook from .husky/ to .vis/hooks/\n"
        );
        assert!(dry_run(".config/husky", "x", &[]).contains("No user-defined hooks found in husky directory.\n"));
        assert!(dry_run(".config/husky", "x", &[]).ends_with("would migrate 0 hooks from .config/husky/ to x/\n"));
    }

    fn removal(script: &str, limit: usize) -> Removal {
        spawn_captured("sh", &["-c", script], &env::current_dir().unwrap(), limit)
    }

    #[test]
    fn a_package_manager_that_succeeds_is_silent() {
        assert_eq!(removal("exit 0", MAX_BUFFER), Removal::Removed);
        assert_eq!(removal("echo warn >&2; exit 0", MAX_BUFFER), Removal::Removed);
    }

    #[test]
    fn a_failing_package_manager_reports_its_trimmed_stderr() {
        assert_eq!(removal("exit 3", MAX_BUFFER), Removal::Failed(Some(String::new())));
        assert_eq!(removal("echo '  boom  ' >&2; exit 1", MAX_BUFFER), Removal::Failed(Some("boom".into())));
        assert_eq!(
            removal("printf '\\357\\273\\277x\\302\\205' >&2; exit 1", MAX_BUFFER),
            Removal::Failed(Some("x\u{85}".into())),
            "U+FEFF is trimmed, U+0085 is not"
        );
        assert_eq!(removal("printf 'a\\377b' >&2; exit 1", MAX_BUFFER), Removal::Failed(Some("a\u{fffd}b".into())));
        assert_eq!(removal("echo out; exit 1", MAX_BUFFER), Removal::Failed(Some(String::new())));
    }

    #[test]
    fn a_package_manager_that_cannot_be_started_has_no_text() {
        let cwd = env::current_dir().unwrap();

        assert_eq!(spawn_captured("/nonexistent/pnpm", &[], &cwd, MAX_BUFFER), Removal::Failed(None));
    }

    #[test]
    fn a_package_manager_that_prints_too_much_is_ended() {
        // 200 000 bytes against a limit of 1 000: the loop ends the child with SIGTERM, which is a failure.
        assert_eq!(removal("yes x | head -c 200000; sleep 5", 1000), Removal::Failed(Some(String::new())));
        // A child that is done before the signal counts as it ended.
        assert_eq!(removal("printf 'x' ; exit 0", 1000), Removal::Removed);
    }

    #[test]
    fn a_process_the_manager_left_running_is_waited_for() {
        assert_eq!(
            removal("(sleep 0.3; echo late >&2) & echo early >&2; exit 1", MAX_BUFFER),
            Removal::Failed(Some("early\nlate".into()))
        );
    }

    #[test]
    fn what_is_kept_ends_with_the_read_that_passed_the_limit() {
        let Removal::Failed(Some(text)) = removal("yes x | head -c 3000000 >&2", 1000) else {
            panic!("the manager is ended past the limit");
        };

        assert!(text.len() >= 1000 && text.len() <= 1000 + 65536, "{}", text.len());
    }

    #[test]
    fn the_package_manager_gets_node_s_environment_and_a_closed_stdin() {
        let dir = workspace(&[]);
        let script = "[ \"$CEREBRO_OUTPUT_LEVEL\" = 32 ] && [ \"$VIS_MONOREPO_ROOT\" = \"$PWD\" ] && [ -z \"$(cat)\" ] && exit 0; exit 9";

        assert_eq!(spawn_captured("sh", &["-c", script], &dir.canonicalize().unwrap(), MAX_BUFFER), Removal::Removed);
    }
}
