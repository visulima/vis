//! Putting back what a run that died took out of the working tree, and deciding when its backup can go
//! (`src/staged/recover.ts`; a change there is a change here).
//!
//! Everything here runs only in a run that holds the run lock of the worktree, before that run touches anything: no
//! other run is changing the repository, and none of this run's tasks exists yet.
//!
//! The rules that keep the user's work safe:
//!
//! 1. **A hidden edit is put back only into a file that still holds exactly what the run left there**, the staged
//!    content (the blob of that path in the tree of the backup's index, compared byte for byte, no filter applied).
//!    Such a file holds nothing that is not also in the backup, so writing over it loses nothing. A file that differs in
//!    any way (a task rewrote it, a filter changed its line endings, the user edited it, it is gone, it is no plain
//!    file, its mode changed) is reported and left as it is. A file that already holds the content the backup has for it
//!    needs nothing. A record is acted on once: the first run that is free to look at it settles every path it hid
//!    (`restoredPaths`, whatever became of the path), and a settled path is never put back later, so a file that holds
//!    the staged content again (the user removed the hunk, or settled it some other way) does not get an old hunk at
//!    every run.
//! 2. **The backup and its record are deleted only after two clean looks.** A *look* is one run that holds the lock
//!    comparing the tracked working tree and the index, as they stand when it starts (after it put hidden edits back),
//!    with the two trees of the backup. The look is *clean* when both pairs are equal, tree for tree. Two looks are two
//!    runs: the first leaves its count in the record (`cleanLooks`), the next run adds the second and deletes, and any
//!    look that is not clean sets the count back to 0.
//! 3. **Nothing is put back or deleted while a task process of the dead run may still be writing.** Every task's process
//!    group is recorded in the record (`taskGroups`) right after it is spawned. A run that finds one of them alive, in
//!    any leftover, does nothing at all but say so: a process that outlives a SIGKILLed run is not ours to signal (a
//!    group id is reused), but it is ours to wait for. (A task that is killed in the instant between its spawn and its
//!    record is the one thing this does not see.)
//! 4. **Leftovers are recovered newest first** (by `startedAt`), and a path that a newer leftover hid is never put back
//!    from an older one: it would be a stale edit over a newer one. A leftover of `--hide-all`, and a record that
//!    cannot be read, make the paths of every other one uncertain: nothing is put back while there is one.
//!
//! What a leftover of `--hide-all` holds is in a stash entry the record does not name, so it is only reported.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::git::{backup_trees, drop_backup, snapshot_trees, Backup, Failure, Git, Trees};
use super::state::{self, Look, Recovery, State, CLEAN_LOOKS_TO_DROP};

fn io_failure(error: &std::io::Error) -> Failure {
    Failure { message: error.to_string() }
}

/// The `(mode, sha)` entry `path` has in `tree`, if the tree has one.
fn tree_entry(git: &Git, tree: &str, path: &str) -> Result<Option<(String, String)>, Failure> {
    // `--literal-pathspecs`: a path with a `*` or a `:` in it is that file, not a pattern.
    let output = git.checked(&["--literal-pathspecs", "ls-tree", "-z", tree, "--", path], None)?;
    let suffix = format!("\t{path}");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();

    Ok(text.split('\0').find(|record| record.ends_with(&suffix)).and_then(|record| {
        let mut fields = record.split('\t').next()?.split(' ');
        let mode = fields.next()?;

        fields.next()?;

        Some((mode.to_owned(), fields.next()?.to_owned()))
    }))
}

/// The id git would give the file's bytes as they are on disk (`filters`: as a commit would store them, after the clean
/// filters and line-ending conversion), or `None` when it is not a plain file.
fn disk_blob(git: &Git, path: &str, filters: bool) -> Result<Option<String>, Failure> {
    if !fs::symlink_metadata(git.cwd().join(path)).is_ok_and(|metadata| metadata.is_file()) {
        return Ok(None);
    }

    let mut args = vec!["hash-object"];

    if !filters {
        args.push("--no-filters");
    }

    args.extend(["--", path]);
    git.out(&args).map(Some)
}

/// Whether the file's bytes, as they are or as a commit would store them, are the blob `sha`.
fn holds_blob(git: &Git, path: &str, sha: &str) -> Result<bool, Failure> {
    Ok(disk_blob(git, path, false)?.as_deref() == Some(sha) || disk_blob(git, path, true)?.as_deref() == Some(sha))
}

/// A name that is new, next to the target: the pid and six random hex digits.
fn temporary_name(target: &Path) -> PathBuf {
    let mut bytes = [0u8; 16];
    let _ = crate::js::fill_random(&mut bytes);
    let mut name = target.to_owned().into_os_string();

    name.push(format!(
        ".vis-staged-restore-{}-{:02x}{:02x}{:02x}{:02x}",
        std::process::id(),
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3]
    ));

    PathBuf::from(name)
}

/// Replaces the file with the content of `sha`, whole or not at all: a new file next to it (its name is new, so a file
/// of the user's is never overwritten or removed), flushed, then renamed over it. The file is looked at once more right
/// before the rename, so a save made while the content was being written is not replaced; the time between that look
/// and the rename is the one that stays. `false` when the file changed.
fn replace_file(git: &Git, path: &str, staged: &str, sha: &str) -> Result<bool, Failure> {
    let target = git.cwd().join(path);
    let temporary = temporary_name(&target);
    let content = git.checked(&["cat-file", "blob", sha], None)?;
    let permissions = fs::symlink_metadata(&target).map_err(|error| io_failure(&error))?.permissions().mode() & 0o777;
    // `create_new` fails on a name that exists, and then there is nothing of ours to remove.
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(permissions)
        .open(&temporary)
        .map_err(|error| io_failure(&error))?;
    let written = (|| -> Result<bool, Failure> {
        file.write_all(&content.stdout).map_err(|error| io_failure(&error))?;
        file.sync_all().map_err(|error| io_failure(&error))?;

        // The creation mode is cut by the umask; the file it replaces had these bits.
        fs::set_permissions(&temporary, fs::Permissions::from_mode(permissions)).map_err(|error| io_failure(&error))?;

        if disk_blob(git, path, false)?.as_deref() != Some(staged) {
            return Ok(false);
        }

        fs::rename(&temporary, &target).map_err(|error| io_failure(&error))?;

        Ok(true)
    })();

    if !matches!(written, Ok(true)) {
        let _ = fs::remove_file(&temporary);
    }

    written
}

/// What the other leftovers of the worktree say about this one.
pub(super) struct Context {
    /// A leftover of `--hide-all`, or a record that cannot be read, makes the paths of every other one uncertain.
    pub block_all: bool,
    /// The task process groups of every leftover that still exist: while there is one, no leftover is touched.
    pub blocked_by: Vec<i64>,
    /// The records that list one of them.
    pub blocked_records: Vec<String>,
    /// The paths that newer leftovers hid: an older leftover never puts back a stale edit over theirs.
    pub claimed: HashSet<String>,
}

impl Context {
    /// No other leftover: what the question "could this restore anything" asks about.
    fn alone() -> Self {
        Self { block_all: false, blocked_by: Vec::new(), blocked_records: Vec::new(), claimed: HashSet::new() }
    }
}

/// What recovery would do with a hidden path.
enum Plan {
    Left,
    Nothing,
    /// Put the blob back; the second is the staged one the file must hold.
    Restore(String, String),
}

fn plan_hidden(git: &Git, trees: &Trees, state: &State, path: &str, context: &Context) -> Result<Plan, Failure> {
    let staged = tree_entry(git, &trees.index, path)?;
    let original = tree_entry(git, &trees.worktree, path)?;
    let (Some(staged), Some(original)) = (staged, original) else { return Ok(Plan::Left) };

    // A change of mode, a symlink, a submodule: not something this puts back.
    if staged.0 != original.0 || !matches!(original.0.as_str(), "100644" | "100755") {
        return Ok(Plan::Left);
    }

    if holds_blob(git, path, &original.1)? {
        return Ok(Plan::Nothing);
    }

    // A hunk is put back once, and never after a clean look: a file that holds the staged content again then was changed
    // back on purpose.
    let may_restore = state.clean_looks == 0
        && !state.restored_paths.iter().any(|restored| restored == path)
        && !context.block_all
        && !context.claimed.contains(path);

    if may_restore && disk_blob(git, path, false)?.as_deref() == Some(staged.1.as_str()) {
        return Ok(Plan::Restore(original.1, staged.1));
    }

    Ok(Plan::Left)
}

fn changed_paths(git: &Git, from: &str, to: &str) -> Result<Vec<String>, Failure> {
    if from == to {
        return Ok(Vec::new());
    }

    let output = git.checked(&["diff-tree", "-r", "--name-only", "-z", "--no-renames", from, to], None)?;

    Ok(super::git::split_nul(&output.stdout))
}

fn backup_of(state: &State) -> Backup {
    Backup {
        foreign_index: state.foreign_index,
        index_tree: state.index_tree.clone(),
        reference: state.backup_ref.clone(),
        sha: state.backup_commit.clone(),
        unborn: state.unborn,
    }
}

/// True while the process group `group` has a member (one that cannot be signalled by us still counts).
fn group_exists(group: i64) -> bool {
    let Ok(group) = i32::try_from(group) else { return false };

    // SAFETY: `killpg` takes plain integers.
    unsafe { libc::killpg(group, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
}

/// The recorded task process groups that still exist.
pub(super) fn living_groups(state: &State) -> Vec<i64> {
    state.task_groups.iter().copied().filter(|group| *group > 1 && group_exists(*group)).collect()
}

/// The trees of the backup a record names, or `None` when its ref is gone or names another commit, or the record's index
/// tree is not the backup's: there is nothing to compare with, and nothing is put back.
fn find_backup(git: &Git, state: &State) -> Result<Option<Trees>, Failure> {
    let points_at = git
        .run(&["rev-parse", "--verify", "--quiet", &state.backup_ref], None)
        .is_some_and(|output| output.code == 0 && output.text() == state.backup_commit);

    if !points_at {
        return Ok(None);
    }

    let trees = backup_trees(git, &state.backup_commit)?;

    Ok((trees.index == state.index_tree).then_some(trees))
}

/// Whether recovering a leftover would put unstaged hunks back into a file this run reads the state of before it
/// recovers anything: for a run on the index the files it stages (`staged`, worktree-relative: the file would be
/// partially staged again after its shape was looked at, which the binary hands to Node), for a run on a range (`staged` is `None`) any file, because
/// the range is read from the working tree. Node must recover such a leftover before it reads anything, so the binary
/// declines before it has written anything. Reads only (but for the half-written temporary files of dead runs, which
/// finding the leftovers sweeps).
pub(super) fn restores_before_reading(git: &Git, git_directory: &Path, staged: Option<&[String]>) -> bool {
    state::find_leftovers(git_directory).is_ok_and(|leftovers| {
        // Whether anything is put back at all is known now: a leftover of `--hide-all` or one that cannot be read holds
        // every restore back. What the other leftovers claim is not: the question is whether this one could.
        let context = Context {
            block_all: leftovers.iter().any(|leftover| match &leftover.content {
                state::Content::State(state) => state.hide_all,
                _ => true,
            }),
            ..Context::alone()
        };

        leftovers.iter().any(|leftover| {
            let state::Content::State(state) = &leftover.content else { return false };

            if state.hide_all {
                return false;
            }

            // A leftover whose task group is still alive restores nothing now, but may by the time the run gets to it, and
            // one that cannot be evaluated may too: both go to Node, which looks again when it recovers.
            let trees = match find_backup(git, state) {
                Ok(Some(trees)) => trees,
                Ok(None) => return false,
                Err(_) => return true,
            };

            state
                .hidden_paths
                .iter()
                .filter(|path| staged.is_none_or(|staged| staged.contains(path)))
                .any(|path| !matches!(plan_hidden(git, &trees, state, path, &context), Ok(Plan::Left | Plan::Nothing)))
        })
    })
}

/// Recovers one leftover (see the rules above): puts back what may be put back, looks, and deletes the backup and the
/// record when this is the second clean look. An error is a git or file system failure before anything was put back;
/// the caller reports that once and the leftover stays as it is. A failure after that is part of the result.
pub(super) fn recover_leftover(
    git: &Git,
    git_directory: &Path,
    path: &Path,
    state: &State,
    context: &Context,
) -> Result<Recovery, Failure> {
    let none = |look: Look| Recovery { left: Vec::new(), look, restored: Vec::new() };

    if state.hide_all {
        return Ok(Recovery::untouched());
    }

    let Some(trees) = find_backup(git, state)? else { return Ok(none(Look::Missing)) };
    if !context.blocked_by.is_empty() {
        return Ok(none(Look::Busy { groups: context.blocked_by.clone(), records: context.blocked_records.clone() }));
    }

    let mut plans = Vec::new();

    for hidden in &state.hidden_paths {
        plans.push(plan_hidden(git, &trees, state, hidden, context)?);
    }

    let mut restored = Vec::new();
    let mut left = Vec::new();

    for (hidden, plan) in state.hidden_paths.iter().zip(&plans) {
        match plan {
            Plan::Left => left.push(hidden.clone()),
            // Already where the backup has it.
            Plan::Nothing => {}
            Plan::Restore(sha, staged) => {
                let put_back = replace_file(git, hidden, staged, sha).unwrap_or(false)
                    && disk_blob(git, hidden, false).ok().flatten().as_deref() == Some(sha.as_str());

                if put_back {
                    restored.push(hidden.clone());
                } else {
                    left.push(hidden.clone());
                }
            }
        }
    }

    // What is left to do can fail, and the files are already back by now: that is part of the report, not an error.
    let look =
        look(git, git_directory, path, state, &trees, context).unwrap_or_else(|failure| Look::Failed(failure.message));

    Ok(Recovery { left, look, restored })
}

/// The look at the working tree and the index, and what follows from it: the count in the record, or the deletion.
fn look(
    git: &Git,
    git_directory: &Path,
    path: &Path,
    state: &State,
    trees: &Trees,
    context: &Context,
) -> Result<Look, Failure> {
    // A record is acted on once: every path it hid is settled by the first run that was free to look at it (one that was
    // not held back by the other leftovers), whatever became of it, and is never put back later. Its task groups are all
    // gone.
    let mut restored_paths = state.restored_paths.clone();

    if !context.block_all {
        restored_paths
            .extend(state.hidden_paths.iter().filter(|hidden| !state.restored_paths.contains(hidden)).cloned());
    }

    let current = State { restored_paths, task_groups: Vec::new(), ..state.clone() };

    if current.restored_paths.len() != state.restored_paths.len() || !state.task_groups.is_empty() {
        state::write_to(path, &current).map_err(|error| io_failure(&error))?;
    }

    let now = snapshot_trees(git, git_directory)?;
    let clean = now.worktree == trees.worktree && now.index == trees.index;

    if !clean {
        let mut paths = BTreeSet::new();

        paths.extend(changed_paths(git, &trees.worktree, &now.worktree)?);
        paths.extend(changed_paths(git, &trees.index, &now.index)?);

        if current.clean_looks > 0 {
            state::write_to(path, &State { clean_looks: 0, ..current }).map_err(|error| io_failure(&error))?;
        }

        return Ok(Look::Dirty(paths.into_iter().collect()));
    }

    let looks = current.clean_looks + 1;
    let dropped = looks >= CLEAN_LOOKS_TO_DROP;

    if !dropped {
        state::write_to(path, &State { clean_looks: looks, ..current }).map_err(|error| io_failure(&error))?;

        return Ok(Look::Clean { looks, dropped, ref_error: None });
    }

    // The record first: a run that dies between the two leaves a ref without a record, never the other way round.
    state::remove(path).map_err(|error| io_failure(&error))?;

    Ok(Look::Clean {
        looks,
        dropped,
        ref_error: drop_backup(git, &backup_of(state)).err().map(|failure| failure.message),
    })
}

/// The report of a leftover after it was recovered: what was put back, what was not and what the look found. A state
/// that cannot be recovered (git or the file system failed) is one line, and stays as it is.
pub(super) fn report(git: &Git, git_directory: &Path, leftover: &state::Leftover, context: &Context) -> String {
    let state::Content::State(state) = &leftover.content else {
        return state::describe_leftover(leftover, &Recovery::untouched());
    };

    match recover_leftover(git, git_directory, Path::new(&leftover.path), state, context) {
        Ok(recovery) => state::describe_leftover(leftover, &recovery),
        Err(failure) => {
            format!("Cannot recover from the recovery state {} ({}); it was kept.", leftover.path, failure.message)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::super::git::create_backup;
    use super::*;

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    /// `recover_leftover` for a leftover that is alone in its worktree.
    fn recover_leftover(git: &Git, git_directory: &Path, path: &Path, state: &State) -> Result<Recovery, Failure> {
        super::recover_leftover(git, git_directory, path, state, &Context::alone())
    }

    /// A repository in a directory of its own, removed when it goes out of scope.
    struct Repository {
        directory: PathBuf,
    }

    impl Repository {
        fn new() -> Self {
            let directory = std::env::temp_dir().join(format!(
                "vis-staged-recover-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::SeqCst)
            ));

            let _ = fs::remove_dir_all(&directory);
            fs::create_dir_all(&directory).unwrap();

            let repository = Self { directory: fs::canonicalize(&directory).unwrap() };

            repository.git(&["init", "-q", "-b", "main"]);
            repository.git(&["config", "user.email", "t@example.com"]);
            repository.git(&["config", "user.name", "t"]);
            repository.git(&["config", "commit.gpgsign", "false"]);
            repository.git(&["config", "core.autocrlf", "false"]);

            repository
        }

        fn git(&self, args: &[&str]) -> String {
            let output = Command::new("git")
                .args(args)
                .current_dir(&self.directory)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null")
                .output()
                .unwrap();

            assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));

            String::from_utf8_lossy(&output.stdout).trim_end().to_owned()
        }

        fn write(&self, name: &str, content: &str) {
            fs::write(self.directory.join(name), content).unwrap();
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.directory.join(name)).unwrap()
        }

        fn run(&self) -> Git {
            Git::new(&self.directory, &std::env::var_os("PATH").unwrap())
        }

        fn git_directory(&self) -> PathBuf {
            self.directory.join(".git")
        }

        fn refs(&self) -> String {
            self.git(&["for-each-ref", "--format=%(refname)", "refs/worktree/vis-staged/"])
        }

        /// `a.txt` staged in part, backed up, and recorded as a run that hid its unstaged hunk and then died.
        fn killed_in_the_hide(&self) -> (PathBuf, State) {
            self.write("a.txt", "a\n");
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", "init"]);
            self.write("a.txt", "a\nstaged\n");
            self.git(&["add", "a.txt"]);
            self.write("a.txt", "a\nstaged\nunstaged\n");

            let backup = create_backup(&self.run(), &self.git_directory()).unwrap().unwrap();
            let state = State {
                backup_commit: backup.sha.clone(),
                backup_ref: backup.reference.clone(),
                clean_looks: 0,
                foreign_index: false,
                hide_all: false,
                hidden_paths: vec!["a.txt".to_owned()],
                index_tree: backup.index_tree.clone(),
                pid: 1,
                restored_paths: Vec::new(),
                started_at: 0,
                task_groups: Vec::new(),
                unborn: false,
                unstaged_paths: Vec::new(),
            };
            let path = state::write(&self.git_directory(), &state).unwrap();

            // What the hide did: the file is the staged content.
            self.git(&["checkout", "--force", "--", "a.txt"]);

            (path, state)
        }

        /// The state a run reads back from the file.
        fn read_state(&self, path: &Path) -> State {
            match state::parse(&fs::read_to_string(path).unwrap()) {
                state::Content::State(state) => state,
                other => panic!("not a state: {other:?}"),
            }
        }
    }

    impl Drop for Repository {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    #[test]
    fn a_file_that_holds_what_the_run_left_gets_its_hunks_back_and_the_backup_goes_after_two_clean_looks() {
        let repository = Repository::new();
        let (path, state) = repository.killed_in_the_hide();

        assert_eq!(repository.read("a.txt"), "a\nstaged\n");

        let first = recover_leftover(&repository.run(), &repository.git_directory(), &path, &state).unwrap();

        assert_eq!(
            first,
            Recovery {
                left: Vec::new(),
                look: Look::Clean { looks: 1, dropped: false, ref_error: None },
                restored: vec!["a.txt".to_owned()]
            }
        );
        assert_eq!(repository.read("a.txt"), "a\nstaged\nunstaged\n");
        assert_eq!(repository.read_state(&path).clean_looks, 1);
        assert!(!repository.refs().is_empty());

        // The second look is another run: it reads the record the first one left.
        let state = repository.read_state(&path);
        let second = recover_leftover(&repository.run(), &repository.git_directory(), &path, &state).unwrap();

        assert_eq!(
            second,
            Recovery {
                left: Vec::new(),
                look: Look::Clean { looks: 2, dropped: true, ref_error: None },
                restored: Vec::new()
            }
        );
        assert!(!path.exists());
        assert_eq!(repository.refs(), "");
        assert_eq!(repository.read("a.txt"), "a\nstaged\nunstaged\n");
    }

    #[test]
    fn a_file_that_differs_from_what_the_run_left_is_reported_and_never_touched() {
        let repository = Repository::new();
        let (path, state) = repository.killed_in_the_hide();

        // A task rewrote it, or the user edited it: any difference at all.
        repository.write("a.txt", "a\nstaged\nformatted\n");

        let outcome = recover_leftover(&repository.run(), &repository.git_directory(), &path, &state).unwrap();

        assert_eq!(outcome.left, vec!["a.txt".to_owned()]);
        assert!(outcome.restored.is_empty());
        assert_eq!(outcome.look, Look::Dirty(vec!["a.txt".to_owned()]));
        assert_eq!(repository.read("a.txt"), "a\nstaged\nformatted\n");
        assert!(path.exists());
        assert!(!repository.refs().is_empty());
    }

    #[test]
    fn a_look_that_is_not_clean_sets_the_count_back_and_nothing_is_put_back_after_a_clean_look() {
        let repository = Repository::new();
        let (path, state) = repository.killed_in_the_hide();

        repository.write("a.txt", "edited by the user\n");
        state::write_to(&path, &State { clean_looks: 1, ..state.clone() }).unwrap();

        let dirty =
            recover_leftover(&repository.run(), &repository.git_directory(), &path, &repository.read_state(&path))
                .unwrap();

        assert!(matches!(dirty.look, Look::Dirty(_)));
        assert_eq!(repository.read_state(&path).clean_looks, 0);

        // The file holds the staged content again with a clean look on record: it was changed back on purpose.
        repository.git(&["checkout", "--force", "--", "a.txt"]);
        state::write_to(&path, &State { clean_looks: 1, ..state }).unwrap();

        let again =
            recover_leftover(&repository.run(), &repository.git_directory(), &path, &repository.read_state(&path))
                .unwrap();

        assert!(again.restored.is_empty());
        assert_eq!(again.left, vec!["a.txt".to_owned()]);
        assert_eq!(repository.read("a.txt"), "a\nstaged\n");
    }

    #[test]
    fn a_missing_backup_and_a_hide_all_leftover_are_reported_and_nothing_else_happens() {
        let repository = Repository::new();
        let (path, state) = repository.killed_in_the_hide();
        let hide_all = recover_leftover(
            &repository.run(),
            &repository.git_directory(),
            &path,
            &State { hide_all: true, ..state.clone() },
        )
        .unwrap();

        assert_eq!(hide_all, Recovery::untouched());
        assert_eq!(repository.read("a.txt"), "a\nstaged\n");

        repository.git(&["update-ref", "-d", &state.backup_ref]);

        let missing = recover_leftover(&repository.run(), &repository.git_directory(), &path, &state).unwrap();

        assert_eq!(missing.look, Look::Missing);
        assert_eq!(repository.read("a.txt"), "a\nstaged\n");
        assert!(path.exists());
    }

    #[test]
    fn a_file_that_is_gone_has_nothing_to_compare_and_nothing_is_put_back() {
        let repository = Repository::new();
        let (path, state) = repository.killed_in_the_hide();

        // The file is gone: nothing on disk to compare, so nothing to put back (and none is created).
        fs::remove_file(repository.directory.join("a.txt")).unwrap();

        let outcome = recover_leftover(&repository.run(), &repository.git_directory(), &path, &state).unwrap();

        assert_eq!(outcome.left, vec!["a.txt".to_owned()]);
        assert!(!repository.directory.join("a.txt").exists());
    }

    #[test]
    fn the_hunks_of_a_path_with_a_glob_character_are_put_back_into_that_file_only() {
        let repository = Repository::new();

        repository.write("a*.txt", "a\n");
        repository.write("ab.txt", "ab\n");
        repository.git(&["add", "-A"]);
        repository.git(&["commit", "-q", "-m", "init"]);
        repository.write("a*.txt", "a\nstaged\n");
        repository.git(&["add", "a*.txt"]);
        repository.write("a*.txt", "a\nstaged\nunstaged\n");

        let backup = create_backup(&repository.run(), &repository.git_directory()).unwrap().unwrap();
        let state = State {
            backup_commit: backup.sha.clone(),
            backup_ref: backup.reference.clone(),
            clean_looks: 0,
            foreign_index: false,
            hide_all: false,
            hidden_paths: vec!["a*.txt".to_owned()],
            index_tree: backup.index_tree.clone(),
            pid: 1,
            restored_paths: Vec::new(),
            started_at: 0,
            task_groups: Vec::new(),
            unborn: false,
            unstaged_paths: Vec::new(),
        };
        let path = state::write(&repository.git_directory(), &state).unwrap();

        repository.git(&["checkout", "--force", "--", "a*.txt"]);

        let outcome = recover_leftover(&repository.run(), &repository.git_directory(), &path, &state).unwrap();

        assert_eq!(outcome.restored, vec!["a*.txt".to_owned()]);
        assert_eq!(repository.read("a*.txt"), "a\nstaged\nunstaged\n");
        assert_eq!(repository.read("ab.txt"), "ab\n");
    }

    #[test]
    fn nothing_is_put_back_or_deleted_while_a_task_group_of_the_dead_run_exists() {
        let repository = Repository::new();
        let (path, state) = repository.killed_in_the_hide();
        // A task that outlived the run, in a process group of its own.
        let mut orphan = {
            use std::os::unix::process::CommandExt;

            Command::new("sleep").arg("60").process_group(0).spawn().unwrap()
        };
        let group = i64::from(orphan.id());
        let state = State { task_groups: vec![group], ..state };

        state::write_to(&path, &state).unwrap();

        let bytes = fs::read_to_string(&path).unwrap();
        let blocked = Context {
            blocked_by: living_groups(&state),
            blocked_records: vec![path.to_string_lossy().into_owned()],
            ..Context::alone()
        };
        let waiting =
            super::recover_leftover(&repository.run(), &repository.git_directory(), &path, &state, &blocked).unwrap();

        assert_eq!(
            waiting,
            Recovery {
                left: Vec::new(),
                look: Look::Busy { groups: vec![group], records: vec![path.to_string_lossy().into_owned()] },
                restored: Vec::new()
            }
        );
        assert_eq!(repository.read("a.txt"), "a\nstaged\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
        assert!(!repository.refs().is_empty());

        // The group ends; a run only waits for processes that exist.
        orphan.kill().unwrap();
        orphan.wait().unwrap();

        assert!(living_groups(&state).is_empty());

        let done = recover_leftover(&repository.run(), &repository.git_directory(), &path, &state).unwrap();

        assert_eq!(done.restored, vec!["a.txt".to_owned()]);
        assert_eq!(repository.read("a.txt"), "a\nstaged\nunstaged\n");
    }

    #[test]
    fn a_path_is_put_back_once() {
        let repository = Repository::new();
        let (path, state) = repository.killed_in_the_hide();
        let first = recover_leftover(&repository.run(), &repository.git_directory(), &path, &state).unwrap();

        assert_eq!(first.restored, vec!["a.txt".to_owned()]);
        assert_eq!(first.look, Look::Clean { looks: 1, dropped: false, ref_error: None });
        assert_eq!(repository.read_state(&path).restored_paths, vec!["a.txt".to_owned()]);

        // The user does not want the hunk after all: the file holds the staged content again, and stays so.
        repository.git(&["checkout", "--force", "--", "a.txt"]);

        let again =
            recover_leftover(&repository.run(), &repository.git_directory(), &path, &repository.read_state(&path))
                .unwrap();

        assert!(again.restored.is_empty());
        assert_eq!(again.left, vec!["a.txt".to_owned()]);
        assert_eq!(repository.read("a.txt"), "a\nstaged\n");
    }

    #[test]
    fn a_hunk_that_is_already_in_place_counts_as_put_back() {
        let repository = Repository::new();
        let (path, state) = repository.killed_in_the_hide();

        // The run was killed before it hid the hunk, or the user put it back with the printed command.
        repository.write("a.txt", "a\nstaged\nunstaged\n");

        let first = recover_leftover(&repository.run(), &repository.git_directory(), &path, &state).unwrap();

        assert!(first.restored.is_empty());
        assert_eq!(repository.read_state(&path).restored_paths, vec!["a.txt".to_owned()]);

        // Removed again on purpose: not put back.
        repository.git(&["checkout", "--force", "--", "a.txt"]);

        let again =
            recover_leftover(&repository.run(), &repository.git_directory(), &path, &repository.read_state(&path))
                .unwrap();

        assert!(again.restored.is_empty());
        assert_eq!(repository.read("a.txt"), "a\nstaged\n");
    }

    #[test]
    fn a_path_that_a_newer_leftover_hid_or_an_unknown_leftover_is_never_put_back_from_this_one() {
        let repository = Repository::new();
        let (path, state) = repository.killed_in_the_hide();
        let newer = Context { claimed: HashSet::from(["a.txt".to_owned()]), ..Context::alone() };
        let outcome =
            super::recover_leftover(&repository.run(), &repository.git_directory(), &path, &state, &newer).unwrap();

        assert!(outcome.restored.is_empty());
        assert_eq!(outcome.left, vec!["a.txt".to_owned()]);
        assert_eq!(repository.read("a.txt"), "a\nstaged\n");

        let unknown = Context { block_all: true, ..Context::alone() };
        let outcome =
            super::recover_leftover(&repository.run(), &repository.git_directory(), &path, &state, &unknown).unwrap();

        assert!(outcome.restored.is_empty());
        assert_eq!(repository.read("a.txt"), "a\nstaged\n");
    }

    #[test]
    fn a_look_that_fails_after_the_files_came_back_is_part_of_the_report() {
        let repository = Repository::new();
        let (path, state) = repository.killed_in_the_hide();

        // The git directory the look builds its private index in does not exist, so the look fails once the file is back.
        let missing = std::env::temp_dir().join(format!("vis-staged-recover-missing-{}", std::process::id()));
        let recovery = recover_leftover(&repository.run(), &missing, &path, &state).unwrap();

        assert_eq!(recovery.restored, vec!["a.txt".to_owned()]);
        assert!(matches!(recovery.look, Look::Failed(_)), "{:?}", recovery.look);
        assert_eq!(repository.read("a.txt"), "a\nstaged\nunstaged\n");
    }

    #[test]
    fn the_new_file_beside_the_target_has_a_name_of_its_own_and_is_gone_afterwards() {
        let repository = Repository::new();
        let (path, state) = repository.killed_in_the_hide();

        repository.write("a.txt.vis-staged-restore", "the user's own file\n");

        let recovery = recover_leftover(&repository.run(), &repository.git_directory(), &path, &state).unwrap();

        assert_eq!(recovery.restored, vec!["a.txt".to_owned()]);
        assert_eq!(repository.read("a.txt.vis-staged-restore"), "the user's own file\n");

        let strays: Vec<String> = fs::read_dir(&repository.directory)
            .unwrap()
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.starts_with("a.txt.vis-staged-restore-"))
            .collect();

        assert!(strays.is_empty(), "{strays:?}");
    }
}
