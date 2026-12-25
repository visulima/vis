//! `vis staged` — the native path for a plain-command config.
//!
//! The Node command (`src/commands/staged/handler.ts`, `src/staged/`) takes the staged files, matches them against the
//! patterns of the `staged` block of `vis.config`, makes a backup (a stash-shaped commit under a private per-worktree
//! ref, never a stash entry), runs each pattern's commands over its files, re-stages what the commands changed, and
//! drops the backup (or keeps it, and says so, when the run failed). Its output is the plain renderer's lines on
//! stderr, and its result is the exit status plus the state of the index, the working tree and the backup ref.
//!
//! The binary answers a run only when it can reproduce all of that, and it decides before it changes anything: the
//! whole of [`prepare`] reads and never writes, and a `None` from it hands the invocation to Node untouched. What it
//! answers (everything else is Node's):
//!
//! - unix, a CI run off a terminal at the root of a pnpm workspace that is also the root of the git repository, with none
//!   of the settings that change what Node prints (`config_context_is_native`);
//! - the options of [`args`], which also require `--diff <range>` or `--quiet`, because an emptied commit makes Node
//!   print a stack trace (`ApplyEmptyCommitError`) that names the files of its bundle, and only those two runs cannot
//!   reach it;
//! - a `vis.config` that is a literal holding nothing but `staged` and keys no staged run reads, whose `staged` block
//!   maps patterns of the subset [`glob`] matches to command strings (or lists of them), with the keys in plain order;
//! - commands that split into words, whose program exists on the search path and runs without a shell ([`tasks`]);
//! - one effective worker: one matching pattern, or `--concurrent false` / `1`. Node prints the patterns of a run with
//!   several workers in the order the config declares them, which is the order this path runs them in, but starting
//!   them side by side needs a way to end the others when one fails, which this path does not have yet;
//! - files that are valid UTF-8, no intent-to-add entry, no conflict, no operation in progress (a merge, a
//!   cherry-pick, a revert or a rebase) and a repository with a commit;
//! - files staged in part, when each is a text file that is staged as a change or an addition and edited again ([`git::hidable`]):
//!   Node takes the unstaged hunks out of the file with a patch and `git checkout` before the tasks run and applies the
//!   patch again afterwards (a three-way apply when the plain one fails), on every way out of the run, and so does
//!   this path. A binary file, a file with Windows line endings or in another encoding, a mode change, a rename, a
//!   path with a pattern character or a letter outside ASCII, a line-ending setting or attribute, and a run on a range
//!   or without a backup next to such a file are Node's.
//!
//! The run holds the exclusive lock on `<git-dir>/vis-staged.lock` ([`vis_core::run_lock`]) from before it reads the
//! state of the repository until it ends, as Node does, so two runs in one worktree take turns (the second waits half
//! a second, then prints one line and exits 1) while sibling worktrees do not wait for each other. A run it hands to
//! Node gives the lock up first, and Node takes it again.
//!
//! A run that makes a backup also records itself in a state file of the git directory ([`state`]), before it changes
//! anything, and removes it together with the backup ref. A run that was killed leaves it behind, and the next run that
//! holds the lock recovers it ([`recover`]) and reports it with the text Node prints: the unstaged changes the dead run
//! took out of a file are put back when the file still holds exactly what the run left, a file that differs is only
//! reported, and the backup is deleted after two clean looks in two runs. What the run hid is recorded as hidden. A
//! leftover whose hunks would have to be put back into a file this run stages (or, for a run on a range, into any file)
//! goes to Node untouched, as the binary reads the repository before it recovers anything, and the hunks would leave
//! a partially staged file whose shape it has not looked at.
//!
//! A run without a backup (`--no-stash`, `--diff`) that hides a hunk keeps it in a patch file of the git directory until
//! the hunk is back in its file, which only Node does: this path never hides a hunk without a backup (the run goes to
//! Node, see above), so it has no such window of its own. A run that finds a patch file like that in the git directory
//! while it holds the lock goes to Node untouched, which reports the file ([`state::has_hidden_patch`]).
//!
//! A SIGINT, SIGTERM or SIGHUP cancels the run as it does in Node ([`cancel`]): the warning line, the signal sent to the
//! whole process group of every task, then the usual failure path (the rollback of `--revert`, the cleanup and the
//! hint about the backup) once the groups are gone, and exit status 1. A second signal ends every group with SIGKILL
//! and then the process with that signal. Every way out of a run that did not succeed ends the groups before it rolls
//! anything back. A task's descendant that makes a session or group of its own is out of reach, in both.
//!
//! What it does not reproduce, and where it differs from Node:
//!
//! - an error the git commands raise in the middle of a `--diff` run that is not quiet (they only fail on a broken
//!   repository): Node prints the message and a stack trace, the binary prints the message in red and exits 1. A quiet
//!   run prints the message alone in both;
//! - `�` where a task's output holds a multi-byte character that Node's stream decoder splits across two chunks.

mod args;
mod cancel;
mod git;
mod glob;
mod recover;
mod render;
mod state;
mod tasks;

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::env;
use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::exit;

use oxc_ast::ast::Expression;
use serde_json::Value;
use vis_core::run_lock;

use crate::config_workspace::{module_config, INERT};
use crate::js::{is_index_like, trim};
use crate::node_context::config_context_is_native;
use crate::process::Kind;
use crate::term::piped_stdout_colour_level;
use crate::vis_config::{convert_default_export, object_properties, ConfigState};
use args::{Concurrency, Options};
use git::{Backup, Failure, Git};
use render::{Renderer, Status};
use state::State;

/// The variable Node reads the concurrency from when `--concurrent` is not given.
const CONCURRENT_ENV_VAR: &str = "VIS_STAGED_CONCURRENT";

/// The oldest git the Node workflow accepts.
const MIN_GIT: (u32, u32) = (2, 32);

/// One command of a pattern.
struct Task {
    title: String,
    words: Vec<String>,
}

/// A pattern of the config that matched at least one file.
struct Pattern {
    title: String,
    /// The files as the commands get them: absolute, or relative with `--relative`.
    files: Vec<String>,
    tasks: Vec<Task>,
}

/// A run the binary answers, with everything it read.
struct Plan {
    options: Options,
    cwd: PathBuf,
    search: OsString,
    git_directory: PathBuf,
    /// The paths of the run, relative to the working tree.
    staged: Vec<String>,
    /// The staged files that are staged in part: their unstaged hunks are taken out of the working tree for the run.
    hidden: Vec<String>,
    patterns: Vec<Pattern>,
    colour: bool,
    /// The run lock of the worktree, held until the process ends. Nothing reads it: dropping it is what lets go.
    _lock: Option<File>,
    /// The warning of a run that goes on without the lock because the file system cannot lock.
    lock_warning: Option<String>,
}

/// The `staged` entries of the config in the order the file lists them, with the commands of each: `None` for any
/// shape that is not a literal Node reads the same way.
fn staged_entries(path: &Path, config: &Value) -> Option<Vec<(String, Vec<String>)>> {
    let object = config.as_object()?;

    if !object.keys().all(|key| key == "staged" || key == "$schema" || INERT.contains(&key.as_str())) {
        return None;
    }

    let blocks = object.get("staged")?.as_object()?;

    let order: Vec<String> = convert_default_export(path, |config| {
        let Expression::ObjectExpression(config) = config else { return None };
        let properties = object_properties(config)?;
        let names: HashSet<&String> = properties.iter().map(|(name, _)| name).collect();

        // A key that is listed twice is read once by Node, at the position of its first listing and with its last value.
        if names.len() != properties.len() {
            return None;
        }

        let (_, staged) = properties.into_iter().find(|(name, _)| name == "staged")?;
        let Expression::ObjectExpression(staged) = staged else { return None };

        Some(object_properties(staged)?.into_iter().map(|(name, _)| name).collect())
    })?;

    if order.is_empty() || order.len() != blocks.len() || order.iter().collect::<HashSet<_>>().len() != order.len() {
        return None;
    }

    order
        .into_iter()
        .map(|pattern| {
            if is_index_like(&pattern) || trim(&pattern).is_empty() {
                return None;
            }

            let mut commands = Vec::new();

            collect_commands(blocks.get(&pattern)?, &mut commands)?;

            Some((pattern, commands))
        })
        .collect()
}

/// The command strings of a task: a string, or a list of tasks. An object or a function (which a literal config
/// cannot hold anyway) and a blank string or an empty list, which Node rejects as a configuration error, are `None`.
fn collect_commands(task: &Value, commands: &mut Vec<String>) -> Option<()> {
    match task {
        Value::String(command) if !trim(command).is_empty() => commands.push(command.clone()),
        Value::Array(items) if !items.is_empty() => {
            for item in items {
                collect_commands(item, commands)?;
            }
        }
        _ => return None,
    }

    Some(())
}

/// `isFsCaseSensitive`: whether the working directory is on a file system that tells `/A` from `/a`. It asks whether the
/// path with every letter's case inverted exists. `None` where Node would write a probe file instead (no letter in
/// the path) or the path is not ASCII.
fn is_case_sensitive(cwd: &Path) -> Option<bool> {
    let text = cwd.to_str().filter(|text| text.is_ascii())?;
    let inverted: String = text
        .chars()
        .map(|character| {
            if character.is_ascii_uppercase() {
                character.to_ascii_lowercase()
            } else {
                character.to_ascii_uppercase()
            }
        })
        .collect();

    (inverted != text && cwd.exists()).then(|| !Path::new(&inverted).exists())
}

/// `(major, minor)` of `git --version`, as `parseGitVersion` reads it.
fn git_version(text: &str) -> Option<(u32, u32)> {
    let rest = text.split("git version ").nth(1)?;
    let mut numbers = rest.split(|character: char| !character.is_ascii_digit());
    let major = numbers.next()?.parse().ok()?;
    let minor = numbers.next()?.parse().ok()?;

    Some((major, minor))
}

/// Why a run that [`prepare`] declines goes to Node, and its kind.
type Handover = (&'static str, Kind);

/// The hand-over for an unsupported `staged` shape or config: a parity gap.
const UNSUPPORTED_SHAPE: Handover = ("a `staged` shape or config the binary does not answer", Kind::Parity);

/// The hand-over of a run whose config could not be read as a literal: user JavaScript when Node must evaluate the
/// config, else the unsupported shape.
fn config_handover(config: &ConfigState) -> Handover {
    if *config == ConfigState::Dynamic {
        (crate::process::reason::CONFIG_NEEDS_NODE, Kind::Js)
    } else {
        UNSUPPORTED_SHAPE
    }
}

/// The config file of `cwd` and its value, or the hand-over for a config the binary cannot read as a literal.
fn config_of(cwd: &Path) -> Result<(PathBuf, Value), Handover> {
    module_config(cwd).ok_or_else(|| config_handover(&crate::vis_config::read(cwd)))
}

/// Everything the run needs, read without changing anything, or `None` when Node must answer. `why` names the
/// hand-over for a `None`: it stays the unsupported shape unless the config is what Node has to evaluate.
fn prepare(args: &[String], why: &mut Handover) -> Option<Plan> {
    let options = args::parse(args)?;

    if env::var_os(CONCURRENT_ENV_VAR).is_some() || !config_context_is_native() {
        return None;
    }

    let colour = piped_stdout_colour_level(args)? > 0;
    let cwd = env::current_dir().ok()?;
    let (path, config) = match config_of(&cwd) {
        Ok(found) => found,
        Err(handover) => {
            *why = handover;

            return None;
        }
    };
    let entries = staged_entries(&path, &config)?;
    let search = tasks::search_path(&cwd)?;
    let git = Git::new(&cwd, &search);

    let inside = git.run(&["rev-parse", "--is-inside-work-tree"], None)?;

    if inside.code != 0 || inside.text() != "true" || git_version(&git.out(&["--version"]).ok()?)? < MIN_GIT {
        return None;
    }

    // The commands below run from the repository root, and the matching, the paths and the file view all take the
    // working directory for it.
    if git.out(&["rev-parse", "--show-toplevel"]).ok()? != cwd.to_str()? {
        return None;
    }

    let git_directory = PathBuf::from(git.out(&["rev-parse", "--absolute-git-dir"]).ok()?);

    // The lock comes before anything below reads the state of the repository: a run that is hiding unstaged hunks
    // would show this one a tree that is not the user's. A hand-over to Node drops the lock with this function's
    // frame (and the `exec` closes the descriptor anyway), and Node takes it again.
    let lock_path = run_lock::lock_path(&git_directory);
    let (lock, lock_warning) = match run_lock::acquire(&lock_path, run_lock::WAIT) {
        run_lock::Attempt::Acquired(file) => (Some(file), None),
        run_lock::Attempt::Busy => {
            Renderer::new(options.quiet, options.verbose, colour).error(&run_lock::busy_message(&lock_path));

            exit(1)
        }
        run_lock::Attempt::Unsupported(reason) => (None, Some(run_lock::unsupported_warning(&lock_path, &reason))),
    };

    // A patch file of unstaged changes that a run without a backup did not put back is reported by every run that holds the
    // lock, and the binary does not know how: Node answers, before anything has changed.
    if lock.is_some() && state::has_hidden_patch(&git_directory) {
        return None;
    }

    // No commit yet: `git stash create` and `git diff HEAD` fail.
    if git.run(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"], None)?.code != 0 {
        return None;
    }

    let staged: Vec<String> = git::staged_files(&git, options.diff.as_deref())?
        .into_iter()
        .map(|path| String::from_utf8(path).ok())
        .collect::<Option<_>>()?;
    let partial: Vec<(String, char, char)> = if staged.is_empty() { Vec::new() } else { git::partially_staged(&git)? };

    if git::MID_OPERATION_FILES.iter().any(|name| git_directory.join(name).exists())
        || git::has_unmerged(&git)?
        || !git::intent_to_add(&git)?.is_empty()
    {
        return None;
    }

    // Recovering a leftover that hid a staged file's unstaged hunks would make the file partially staged again, after the
    // shape of the files was looked at, and a range is read from the working tree that the recovery changes: Node recovers
    // such a leftover before it reads anything, and the binary has written nothing yet.
    let scope = options.diff.is_none().then_some(staged.as_slice());

    if lock.is_some() && recover::restores_before_reading(&git, &git_directory, scope) {
        return None;
    }

    // Node hides the unstaged part of a partially staged file before the tasks run, and warns when it makes no backup
    // (`--no-stash`, or a `--diff` run) next to one: those runs are Node's. So is any file of a shape the binary does not
    // put back as Node does (`git::hidable`).
    let makes_backup = !options.no_stash && options.diff.is_none();

    if !makes_backup && !partial.is_empty() {
        return None;
    }

    let candidates: Vec<(String, char, char)> =
        partial.into_iter().filter(|(path, ..)| staged.contains(path)).collect();
    let hidden = git::hidable(&git, &candidates)?;

    let fold_case = !is_case_sensitive(&cwd)?;

    if fold_case && !staged.iter().all(|path| path.is_ascii()) {
        return None;
    }

    let mut patterns = Vec::new();

    for (pattern, commands) in entries {
        let glob = glob::compile(&pattern, fold_case)?;
        let matched: Vec<&String> = staged
            .iter()
            .filter(|path| {
                let candidate = if glob.basename { path.rsplit('/').next().unwrap_or(path) } else { path.as_str() };

                if fold_case {
                    glob.is_match(&candidate.to_ascii_lowercase())
                } else {
                    glob.is_match(candidate)
                }
            })
            .collect();

        if matched.is_empty() {
            continue;
        }

        let files = matched
            .iter()
            .map(
                |path| {
                    if options.relative {
                        Some((*path).clone())
                    } else {
                        cwd.join(path).to_str().map(str::to_owned)
                    }
                },
            )
            .collect::<Option<Vec<_>>>()?;
        let mut tasks = Vec::new();

        for command in commands {
            let words = tasks::split_command(&command).filter(|words| !words.is_empty())?;

            // A program that is not there now may be made by an earlier task; Node handles that run.
            tasks::resolve(&words[0], &search, &cwd)?;
            tasks.push(Task { title: command, words });
        }

        let count = matched.len();

        patterns.push(Pattern {
            title: format!("{pattern} \u{2014} {count} file{}", if count == 1 { "" } else { "s" }),
            files,
            tasks,
        });
    }

    // Several workers print in declaration order in Node, like this path does, but they need the others to be ended
    // when one fails (and the access ordering Node applies to patterns that share a file), which this path does not do.
    if patterns.len() > 1 && !matches!(options.concurrency, Concurrency::Serial | Concurrency::Limit(1)) {
        return None;
    }

    Some(Plan { options, cwd, search, git_directory, staged, hidden, patterns, colour, _lock: lock, lock_warning })
}

/// The state of a run.
struct Run<'a> {
    plan: &'a Plan,
    git: Git,
    renderer: Renderer,
    /// The backup, while it exists.
    backup: Option<Backup>,
    /// The recovery state this run wrote and where, until it is removed together with the backup.
    recorded: RefCell<Option<(PathBuf, State)>>,
    /// Whether the warning about a task process group that could not be recorded was given.
    group_warning: Cell<bool>,
    /// The unstaged hunks of the hidden files, without context lines, until they are put back.
    patch: Option<Vec<u8>>,
    /// The same hunks with the lines around them, which pin each to its place by content.
    exact_patch: Option<Vec<u8>>,
    /// The tree of the index as the tasks start, when a hidden hunk only inserts lines (empty otherwise, or before the tasks).
    pre_task_tree: String,
    /// The message of a restore that failed. The merge of a failed restore leaves conflict markers in the files, and a
    /// second attempt would merge into those, so the run reports the first failure again and touches nothing.
    restore_failure: Option<String>,
    /// True once the hidden hunks were put back.
    patch_applied: bool,
    /// True once the index was refreshed after the tasks: from then on the tree differs from the backup on purpose.
    modifications_applied: bool,
    /// True from the moment the hunks start being taken out of the files: that may fail with some of them already out.
    hide_in_flight: bool,
    /// True once a rollback has begun writing: it may already have put the hidden hunks back with the rest.
    rollback_started: Cell<bool>,
    revert_applied: bool,
    /// Whether the warning about a signal has been printed.
    warned: Cell<bool>,
}

impl Run<'_> {
    /// The signal that cancelled the run, if one came. The first sight of it prints Node's warning, which is why the
    /// run looks at it from the places where it can print.
    fn observe(&self) -> Option<i32> {
        let signal = cancel::received()?;

        if !self.warned.replace(true) {
            let name = tasks::signal_name(signal).map_or_else(|| signal.to_string(), str::to_owned);

            self.renderer.warn(&format!(
                "Received {name} \u{2014} cancelling staged tasks and restoring state. Press Ctrl+C again to abort."
            ));
        }

        Some(signal)
    }

    /// `revert`: the index and the working tree back from the backup, which is then dropped. Nothing to do without one.
    fn revert(&mut self) -> Result<(), Failure> {
        let Some(backup) = self.backup.clone() else { return Ok(()) };

        git::apply_backup(&self.git, &backup, &|| self.rollback_started.set(true)).map_err(|_| Failure {
            message: format!("Revert failed while restoring the backup. {}", git::describe_backup(&backup)),
        })?;
        self.drop_backup(&backup)?;
        self.revert_applied = true;

        Ok(())
    }

    /// `hideUnstagedChanges`: the unstaged hunks of the partially staged files are captured as a patch and taken out of
    /// the working tree (`git checkout` from the index). Nothing is changed when there is no hunk.
    fn hide(&mut self) -> Result<(), Failure> {
        if self.plan.hidden.is_empty() {
            return Ok(());
        }

        let Some(patch) = git::capture_patch(&self.git, &self.plan.hidden, 0)? else { return Ok(()) };
        let exact_patch = git::capture_patch(&self.git, &self.plan.hidden, git::EXACT_PATCH_CONTEXT)?;

        // Only the checkout changes the files: a failure before it leaves nothing to put back.
        self.patch = Some(patch);
        self.exact_patch = exact_patch;
        self.hide_in_flight = true;
        git::checkout_paths(&self.git, &self.plan.hidden)?;
        self.hide_in_flight = false;

        Ok(())
    }

    /// `restoreUnstagedChanges`: puts the hidden hunks back, with a three-way apply when the plain one fails. Nothing
    /// to do once a rollback has restored the tree from the backup, which holds them.
    fn restore_unstaged(&mut self) -> Result<(), Failure> {
        let Some(mut patch) = self.patch.clone().filter(|_| !self.revert_applied) else { return Ok(()) };

        if let Some(message) = &self.restore_failure {
            return Err(Failure { message: message.clone() });
        }

        let mut exact = self.exact_patch.clone().unwrap_or_else(|| patch.clone());

        self.patch_applied = true;

        // A rollback that was cut off may already have put the hidden hunks of some files back with the rest of the working
        // tree, and a hide that failed may not have taken them out of some; applying them again would duplicate them. A
        // file has its hunks when its patch can be taken out again: the context lines make the check one of content, where
        // a hunk of removed lines alone would be taken out of any file. It is made file by file, so that a file that still
        // needs its hunks does not hide that the others have them.
        if self.rollback_started.get() || self.hide_in_flight {
            let numbered = git::split_patch_by_file(&patch);
            let exact_parts = git::split_patch_by_file(&exact);
            let mut check = git::ANCHORED_APPLY.to_vec();

            check.extend(["--reverse", "--check"]);

            let wanted: Vec<usize> = (0..exact_parts.len())
                .filter(|index| !self.git.run(&check, Some(exact_parts[*index])).is_some_and(|output| output.code == 0))
                .collect();

            if wanted.is_empty() && !exact_parts.is_empty() {
                self.patch = None;
                self.exact_patch = None;

                return Ok(());
            }

            // The two patches list the same files in the same order; when they do not, nothing is taken out.
            if numbered.len() == exact_parts.len() {
                let kept: Vec<u8> = wanted.iter().flat_map(|index| numbered[*index].iter().copied()).collect();
                let kept_exact: Vec<u8> = wanted.iter().flat_map(|index| exact_parts[*index].iter().copied()).collect();

                patch = kept;
                exact = kept_exact;
            }
        }

        // A hunk that only inserts lines is placed by its line number, so it goes where it was written only when no task
        // added or removed a line of the file. Otherwise it is placed by the lines around it.
        //
        // KNOWN LIMIT (the same as Node's): a hunk that replaces or deletes lines is anchored by its old lines, searched
        // outward from its old line number (zero context). When a task added or removed lines above it, an identical line
        // that sits nearer to that number than the line the user changed takes the hunk, silently. Trying the context patch
        // first (as for an insertion) fixes that and breaks another case: in a file with identical blocks, where a task
        // changed a line next to the hunk, the context of a block the user never touched matches. A merge first
        // (`git apply --3way`) places both, but conflicts where a formatter appends right after the user's last-line edit,
        // so it needs a fallback that is a guess again. The placement stays as it was.
        let by_number = !git::has_insertion_only_hunk(&patch) || self.tasks_kept_line_numbering();
        let first = self.git.run(&git::APPLY, Some(if by_number { &patch } else { &exact }));

        if first.as_ref().is_some_and(|output| output.code == 0) {
            self.patch = None;
            self.exact_patch = None;

            return Ok(());
        }

        let first_error = first.map(|output| String::from_utf8_lossy(&output.stderr).into_owned()).unwrap_or_default();
        let mut three_way = git::APPLY.to_vec();

        three_way.push("--3way");

        let second = git::three_way_apply(&self.git, &self.plan.git_directory, &self.plan.hidden, &exact);

        if second.as_ref().is_some_and(|output| output.code == 0) {
            self.patch = None;
            self.exact_patch = None;

            return Ok(());
        }

        let stderr =
            second.as_ref().map(|output| String::from_utf8_lossy(&output.stderr).into_owned()).unwrap_or_default();
        let detail = if stderr.is_empty() {
            let code = second.as_ref().map_or(1, |output| output.code);

            format!("GitError: git {} failed with exit code {code}: ", three_way.join(" "))
        } else {
            stderr
        };
        let described = self.backup.as_ref().map(git::describe_backup).unwrap_or_default();

        let message = format!(
            "Failed to re-apply unstaged changes after running tasks. Original changes remain in the backup. {described}\nFirst attempt: {first_error}\nSecond attempt: {detail}"
        );

        self.restore_failure = Some(message.clone());

        Err(Failure { message })
    }

    /// Whether no task added or removed a line of a hidden file, so a line number from before the tasks still names the
    /// same place. Not knowing is the same as a task that moved lines.
    fn tasks_kept_line_numbering(&self) -> bool {
        // The tree is taken as the tasks start: without it no task has run.
        self.pre_task_tree.is_empty()
            || git::keeps_line_numbering(&self.git, &self.pre_task_tree, &self.plan.hidden).unwrap_or(false)
    }

    /// Writes the record of this run next to the backup, before anything is changed. It fails open: when the record
    /// cannot be written the run goes on with one warning and without it, because the backup ref protects the user's
    /// changes either way and a commit is never refused for this.
    fn record_state(&mut self, backup: &Backup) {
        let attempt = (|| -> Result<(PathBuf, State), String> {
            let unstaged = self
                .git
                .checked(&["diff", "--name-only", "--no-relative", "-z"], None)
                .map_err(|failure| failure.message)?;
            let unstaged_paths = unstaged
                .stdout
                .split(|byte| *byte == 0)
                .filter(|path| !path.is_empty())
                .map(|path| String::from_utf8_lossy(path).into_owned())
                .filter(|path| !self.plan.hidden.contains(path))
                .collect();
            let started_at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(0));

            let state = State {
                backup_commit: backup.sha.clone(),
                backup_ref: backup.reference.clone(),
                clean_looks: 0,
                foreign_index: backup.foreign_index,
                hide_all: false,
                hidden_paths: self.plan.hidden.clone(),
                index_tree: backup.index_tree.clone(),
                pid: i64::from(std::process::id()),
                restored_paths: Vec::new(),
                started_at,
                task_groups: Vec::new(),
                unborn: backup.unborn,
                unstaged_paths,
            };

            state::write(&self.plan.git_directory, &state).map(|path| (path, state)).map_err(|error| error.to_string())
        })();

        match attempt {
            Ok(recorded) => *self.recorded.borrow_mut() = Some(recorded),
            Err(detail) => self.renderer.warn(&format!(
                "Cannot record the recovery state in {} ({detail}); continuing without it.",
                self.plan.git_directory.display()
            )),
        }
    }

    /// Records the process group of a task in the state file, the moment the task is spawned: a run that is killed
    /// leaves its tasks running, and the next run waits for the groups before it puts anything back. Fails open, with
    /// one warning.
    fn record_group(&self, group: i32) {
        let mut recorded = self.recorded.borrow_mut();
        let Some((path, state)) = recorded.as_mut() else { return };

        state.task_groups.push(i64::from(group));

        // The group stays in memory when the write fails, so that the next write carries it.
        if let Err(error) = state::write_to(path, state) {
            if !self.group_warning.replace(true) {
                self.renderer.warn(&format!(
                    "Cannot record a task process group in the recovery state ({error}); continuing without it."
                ));
            }
        }
    }

    /// Deletes the state file and the backup ref, and forgets the backup. The file goes first: a run that dies between
    /// the two leaves a ref without a record (what it always was), never a record that points at a ref that is gone.
    fn drop_backup(&mut self, backup: &Backup) -> Result<(), Failure> {
        if let Some((path, _)) = self.recorded.take() {
            if let Err(error) = state::remove(&path) {
                self.renderer.warn(&format!(
                    "Cannot remove the recovery state {} ({error}); the next run will report it. Delete it with: rm {}",
                    path.display(),
                    path.display()
                ));
            }
        }

        git::drop_backup(&self.git, backup)?;
        self.backup = None;

        Ok(())
    }

    /// `runTasks` for one worker: the patterns one after the other, their commands in order, and once a command has
    /// failed every later one is shown as skipped. Whether the run succeeded.
    fn run_tasks(&self) -> bool {
        let mut cancelled = false;
        let observe = || self.observe();

        for pattern in &self.plan.patterns {
            cancelled = cancelled || observe().is_some();

            if cancelled {
                for task in &pattern.tasks {
                    self.renderer.command_end(&task.title, Status::Skipped, 0, None, None);
                }

                self.renderer.pattern_end(&pattern.title, Status::Skipped);

                continue;
            }

            self.renderer.pattern_start(&pattern.title);

            let mut status = Status::Success;

            for task in &pattern.tasks {
                cancelled = cancelled || observe().is_some();

                if cancelled {
                    self.renderer.command_end(&task.title, Status::Skipped, 0, None, None);

                    if status == Status::Success {
                        status = Status::Skipped;
                    }

                    continue;
                }

                self.renderer.command_start(&task.title);

                let outcome =
                    tasks::run(&task.words, &pattern.files, &self.plan.cwd, &self.plan.search, &observe, &|group| {
                        self.record_group(group);
                    });

                // A command the cancel reached counts as skipped, not failed: the cause is the signal, and the
                // command's own exit status says nothing.
                if outcome.cancelled {
                    self.renderer.command_end(&task.title, Status::Skipped, outcome.duration_ms, None, None);

                    cancelled = true;

                    if status == Status::Success {
                        status = Status::Skipped;
                    }

                    break;
                }

                if outcome.failed {
                    // Only a command that ran and ended badly has its message printed twice: as the error and as the output.
                    let output = outcome.task_error.then_some(outcome.text.as_str());

                    self.renderer.command_end(
                        &task.title,
                        Status::Failed,
                        outcome.duration_ms,
                        Some(&outcome.text),
                        output,
                    );

                    cancelled = true;
                    status = Status::Failed;

                    break;
                }

                let output = self.plan.options.verbose.then_some(outcome.text.as_str());

                self.renderer.command_end(&task.title, Status::Success, outcome.duration_ms, None, output);
            }

            self.renderer.pattern_end(&pattern.title, status);
        }

        // A signal counts as a failure of the run even when no command failed.
        !cancelled && observe().is_none()
    }

    /// What follows the tasks: for a run on the index, `applyModifications` and the empty-commit check; on a failed
    /// run, the `--revert` option. Returns whether the run succeeded.
    fn finish_tasks(&mut self, ran_ok: bool, head_tree: &str) -> Result<bool, Failure> {
        if !ran_ok {
            if self.plan.options.revert {
                self.renderer.info("Reverting working tree from backup stash.");
                self.revert()?;
            }

            return Ok(false);
        }

        // A range has no index to refresh and no commit to empty.
        if self.plan.options.diff.is_some() {
            return Ok(true);
        }

        self.modifications_applied = true;
        git::update_index_again(&self.git, &self.plan.staged)?;

        let post_tree = self.git.out(&["write-tree"])?;

        if !post_tree.is_empty() && !head_tree.is_empty() && post_tree == head_tree {
            // The commit would be empty and is aborted: the original changes go back from the backup first, and nothing
            // a task left running may write over them.
            cancel::stop_groups(libc::SIGTERM);
            self.revert()?;
            self.renderer
                .error("All staged changes were reverted by tasks. Re-stage changes or rerun with --allow-empty.");

            return Ok(false);
        }

        Ok(true)
    }

    /// `cleanup`: the operation files the tasks left behind are removed, and the backup is dropped when the run went
    /// well, or when the repository holds exactly what it holds.
    fn cleanup(&mut self, success: bool) -> Result<(), Failure> {
        git::remove_mid_operation_state(&self.plan.git_directory);

        // A run that threw, or that ended before its tasks (nothing matched), never reached the restore at the end of its
        // body, so the hidden hunks are still held: they are put back on every way out, and a failure to do so is raised
        // once the rest is done.
        self.restore_unstaged()?;

        if self.revert_applied {
            return Ok(());
        }

        let Some(backup) = self.backup.clone() else { return Ok(()) };
        // Hunks put back by a run whose tasks never changed anything (nothing matched) come from a patch with nothing in
        // between, so the tree must equal the backup, or the backup stays.
        let verify = !success || (self.patch_applied && !self.modifications_applied);

        if !verify || git::backup_is_restored(&self.git, &self.plan.git_directory, &backup)? {
            self.drop_backup(&backup)?;
        } else {
            self.finish_record();
        }

        Ok(())
    }

    /// A run that ends normally and keeps its backup leaves a record that tells the truth about the run: its tasks are
    /// gone (their group ids may be reused), and the hunks it hid are back, so the next run does not take them for a
    /// killed run's. Fails open, with a warning.
    fn finish_record(&self) {
        let mut recorded = self.recorded.borrow_mut();
        let Some((path, state)) = recorded.as_mut() else { return };

        state.task_groups.clear();

        if self.patch.is_none() {
            let mut settled = state.restored_paths.clone();

            settled.extend(state.hidden_paths.iter().filter(|path| !state.restored_paths.contains(path)).cloned());
            state.restored_paths = settled;
        }

        if let Err(error) = state::write_to(path, state) {
            self.renderer.warn(&format!(
                "Cannot update the recovery state {} ({error}); the next run will take it for one of a run that was killed.",
                path.display()
            ));
        }
    }
}

/// The run, from the backup to the cleanup. The exit status.
fn execute(plan: &Plan) -> i32 {
    let options = &plan.options;
    let renderer = Renderer::new(options.quiet, options.verbose, plan.colour);
    let mut run = Run {
        plan,
        git: Git::new(&plan.cwd, &plan.search),
        renderer,
        backup: None,
        recorded: RefCell::new(None),
        group_warning: Cell::new(false),
        patch: None,
        exact_patch: None,
        pre_task_tree: String::new(),
        restore_failure: None,
        patch_applied: false,
        modifications_applied: false,
        hide_in_flight: false,
        rollback_started: Cell::new(false),
        revert_applied: false,
        warned: Cell::new(false),
    };

    if let Some(warning) = &plan.lock_warning {
        run.renderer.warn(warning);
    }

    // Only under the lock: a state file of a run that holds it is live, and not ours to read or to report.
    let holds_lock = plan._lock.is_some();

    if holds_lock {
        match state::find_leftovers(&plan.git_directory) {
            Ok(leftovers) => {
                // What the leftovers say about each other: a task process of any of them still writing, or a leftover
                // whose paths are not known, holds every restore back.
                let living: Vec<Vec<i64>> = leftovers
                    .iter()
                    .map(|leftover| match &leftover.content {
                        state::Content::State(state) => recover::living_groups(state),
                        _ => Vec::new(),
                    })
                    .collect();
                let mut blocked_by: Vec<i64> = living.iter().flatten().copied().collect();
                let blocked_records: Vec<String> = leftovers
                    .iter()
                    .zip(&living)
                    .filter(|(_, groups)| !groups.is_empty())
                    .map(|(leftover, _)| leftover.path.clone())
                    .collect();

                blocked_by.sort_unstable();
                blocked_by.dedup();

                let block_all = leftovers.iter().any(|leftover| match &leftover.content {
                    state::Content::State(state) => state.hide_all,
                    _ => true,
                });
                let mut context = recover::Context { block_all, blocked_by, blocked_records, claimed: HashSet::new() };

                for leftover in &leftovers {
                    let report = recover::report(&run.git, &plan.git_directory, leftover, &context);

                    run.renderer.warn(&report);

                    // The newest leftover goes first: what it hid is not for an older one to put back.
                    if let state::Content::State(state) = &leftover.content {
                        context.claimed.extend(state.hidden_paths.iter().cloned());
                    }
                }
            }
            Err(error) => run
                .renderer
                .warn(&format!("Cannot look for recovery state in {} ({error}).", plan.git_directory.display())),
        }
    }

    // From the first change on (the backup), a signal cancels the run and does not end it half done. Before it the
    // run has changed nothing of its own, and the default action is the right one. The recovery above is the one thing
    // that writes: every file it replaces is replaced whole (renamed over), so a signal there leaves at worst a file
    // `<name>.vis-staged-restore-*` next to its target and a record that the next run recovers.
    cancel::install();

    // `prepare()`: the backup comes first, and is the first thing that changes anything.
    let started = (|| -> Result<String, Failure> {
        if !options.no_stash && options.diff.is_none() {
            run.backup = git::create_backup(&run.git, &plan.git_directory)?;

            // The record follows the backup and comes before the first change: the tasks.
            if let Some(backup) = run.backup.clone().filter(|_| holds_lock) {
                run.record_state(&backup);
            }
        }

        // The unstaged hunks of partially staged files leave the working tree once the backup holds them.
        run.hide()?;

        if run.patch.as_deref().is_some_and(git::has_insertion_only_hunk) {
            run.pre_task_tree = run.git.out(&["write-tree"])?;
        }

        let head = run.git.run(&["rev-parse", "HEAD^{tree}"], None);

        Ok(head.filter(|output| output.code == 0).map(|output| output.text()).unwrap_or_default())
    })();

    // A run whose preparation failed does no cleanup, as in Node, where the failure ends it: the backup and its record
    // stay, and the hint says where the backup is. What it already hid is put back.
    let head_tree = match started {
        Ok(tree) => tree,
        Err(failure) => {
            run.renderer.error(&failure.message);

            if let Err(problem) = run.restore_unstaged() {
                run.renderer.error(&problem.message);
            }

            // The record says the hunks are back, or the next run would put them over a later change of the user's.
            run.finish_record();

            if let Some(backup) = &run.backup {
                run.renderer.warn(&git::describe_backup(backup));
            }

            return 1;
        }
    };

    let body = (|| -> Result<bool, Failure> {
        if plan.staged.is_empty() {
            run.renderer.info("No staged files found.");

            return Ok(true);
        }

        run.renderer.start(&plan.patterns);

        if plan.patterns.is_empty() {
            run.renderer.info("No staged files matched any pattern.");
            // What the run hid is put back now, so that a failure to do so fails the run.
            run.restore_unstaged()?;

            return Ok(true);
        }

        let ran_ok = run.run_tasks();

        if !ran_ok {
            // A failed or cancelled task may have left grandchildren behind; they must not write after the rollback.
            cancel::stop_groups(libc::SIGTERM);
        }

        let success = run.finish_tasks(ran_ok, &head_tree)?;

        run.restore_unstaged()?;

        Ok(success)
    })();
    let success = match &body {
        Ok(success) => *success,
        Err(failure) => {
            run.renderer.error(&failure.message);

            false
        }
    };

    // The groups of a run that did not succeed are ended whatever ended it (an error included) before the cleanup
    // restores anything. A successful run leaves what its tasks started to them, as it always did.
    let signalled = run.observe();

    if success && signalled.is_none() {
        cancel::forget();
    } else {
        cancel::stop_groups(signalled.unwrap_or(libc::SIGTERM));
    }

    // Only now: a signal during the cleanup takes its default action, as in Node, where the listeners are gone by then.
    cancel::release();

    if run.cleanup(success).is_err() {
        run.renderer.error("Cleanup failed.");
    }

    // Only a backup that is still there after the cleanup needs pointing out.
    if let Some(backup) = &run.backup {
        run.renderer.warn(&git::describe_backup(backup));
    }

    i32::from(!success)
}

/// Answers `vis staged …` natively or hands the whole invocation to Node.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let mut why = UNSUPPORTED_SHAPE;
    let Some(plan) = prepare(args, &mut why) else { crate::process::delegate_because(why.0, why.1, raw_args) };

    exit(execute(&plan))
}

#[cfg(test)]
mod handover_tests {
    use super::*;

    #[test]
    fn a_config_node_evaluates_is_user_javascript_and_every_other_decline_is_a_parity_gap() {
        assert_eq!(config_handover(&ConfigState::Dynamic), (crate::process::reason::CONFIG_NEEDS_NODE, Kind::Js));
        assert_eq!(config_handover(&ConfigState::Absent), UNSUPPORTED_SHAPE);
        assert_eq!(config_handover(&ConfigState::Static(serde_json::json!({ "staged": {} }))), UNSUPPORTED_SHAPE);
        assert_eq!(UNSUPPORTED_SHAPE.1, Kind::Parity);
    }

    #[test]
    fn the_config_step_names_the_config_only_when_it_could_not_read_one() {
        let directory = env::temp_dir().join(format!("vis-staged-handover-{}", std::process::id()));

        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();

        let handover = |config: &str| {
            std::fs::write(directory.join("vis.config.ts"), config).unwrap();

            config_of(&directory).unwrap_err()
        };

        let dynamic = handover("import base from './base.js';\nexport default base;\n");

        // A literal the native path reads is no hand-over at all; a `.json` beside it is the unsupported shape.
        std::fs::write(directory.join("vis.config.ts"), "export default { staged: {} };\n").unwrap();
        let read = config_of(&directory).is_ok();
        std::fs::write(directory.join("vis.config.json"), "{}").unwrap();
        let beside_json = config_of(&directory).unwrap_err();
        let _ = std::fs::remove_dir_all(&directory);

        assert_eq!(dynamic, (crate::process::reason::CONFIG_NEEDS_NODE, Kind::Js));
        assert!(read);
        assert_eq!(beside_json, UNSUPPORTED_SHAPE);
    }
}
