//! The git side of a `staged` run (`src/staged/git/`).
//!
//! The same commands, in the same order, with the same arguments as the Node workflow, because what a run leaves in
//! the index, the working tree and the backup ref is the contract. Every call runs `git` from the working tree root on
//! the `PATH` Node's `tinyexec` hands it ([`super::tasks::search_path`]).

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::js::fill_random;

/// What Node's `git()` wrapper throws for a command that fails.
#[derive(Debug)]
pub(super) struct Failure {
    pub message: String,
}

pub(super) struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Output {
    /// The standard output as Node reads it: UTF-8, trimmed.
    pub(super) fn text(&self) -> String {
        crate::js::trim(&String::from_utf8_lossy(&self.stdout)).to_owned()
    }
}

/// The `git` of one run.
pub(super) struct Git {
    cwd: PathBuf,
    search: OsString,
}

impl Git {
    pub(super) fn new(cwd: &Path, search: &OsStr) -> Self {
        Self { cwd: cwd.to_owned(), search: search.to_owned() }
    }

    /// The working tree root every command runs from.
    pub(super) fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// Runs `git args`, feeding `input` to its standard input; `None` when it cannot be started.
    pub(super) fn run(&self, args: &[&str], input: Option<&[u8]>) -> Option<Output> {
        self.run_with(args, input, &[])
    }

    /// [`Self::run`] with more variables in the environment of the command.
    pub(super) fn run_with(&self, args: &[&str], input: Option<&[u8]>, env: &[(&str, &OsStr)]) -> Option<Output> {
        let path = super::tasks::resolve("git", &self.search, &self.cwd)?;
        let mut child = Command::new(path)
            .arg0("git")
            .args(args)
            .current_dir(&self.cwd)
            .env("PATH", &self.search)
            .envs(env.iter().copied())
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .ok()?;

        // The input is small next to the pipe's buffer for the path lists this sends; a writer thread keeps a long
        // one from blocking on a child that is writing too.
        let writer = input.map(|bytes| {
            let mut stdin = child.stdin.take();
            let bytes = bytes.to_vec();

            std::thread::spawn(move || {
                if let Some(stdin) = stdin.as_mut() {
                    let _ = stdin.write_all(&bytes);
                }
            })
        });
        let output = child.wait_with_output().ok()?;

        if let Some(writer) = writer {
            let _ = writer.join();
        }

        Some(Output { code: output.status.code().unwrap_or(1), stdout: output.stdout, stderr: output.stderr })
    }

    /// `git()`: the output of a command that succeeded, the failure Node would throw otherwise.
    pub(super) fn checked(&self, args: &[&str], input: Option<&[u8]>) -> Result<Output, Failure> {
        self.checked_with(args, input, &[])
    }

    /// [`Self::checked`] with more variables in the environment of the command.
    pub(super) fn checked_with(
        &self,
        args: &[&str],
        input: Option<&[u8]>,
        env: &[(&str, &OsStr)],
    ) -> Result<Output, Failure> {
        let Some(output) = self.run_with(args, input, env) else {
            return Err(Failure {
                message: format!("git {} failed with exit code 1: spawn git ENOENT", args.join(" ")),
            });
        };

        if output.code != 0 {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let preview: String = if stderr.chars().count() > 2048 {
                format!("{}\u{2026}", stderr.chars().take(2048).collect::<String>())
            } else {
                stderr.into_owned()
            };

            return Err(Failure {
                message: format!(
                    "git {} failed with exit code {}: {}",
                    args.join(" "),
                    output.code,
                    crate::js::trim(&preview)
                ),
            });
        }

        Ok(output)
    }

    /// `gitOut()`: trimmed standard output of a command that succeeded.
    pub(super) fn out(&self, args: &[&str]) -> Result<String, Failure> {
        self.checked(args, None).map(|output| output.text())
    }

    /// [`Self::out`] with more variables in the environment of the command.
    fn out_with(&self, args: &[&str], env: &[(&str, &OsStr)]) -> Result<String, Failure> {
        self.checked_with(args, None, env).map(|output| output.text())
    }
}

/// `stdout.split("\u0000").filter((item) => item.length > 0)`.
pub(super) fn split_nul(bytes: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(bytes).split('\0').filter(|item| !item.is_empty()).map(str::to_owned).collect()
}

/// `getFiles`: the paths of the diff (the index against `HEAD`, or the range of `--diff`), relative to the working
/// tree. `None` when git rejects the range.
pub(super) fn staged_files(git: &Git, diff: Option<&str>) -> Option<Vec<Vec<u8>>> {
    let mut args = vec!["diff", "--name-only", "-z", "--diff-filter=ACMR"];

    args.push(diff.unwrap_or("--staged"));

    let output = git.run(&args, None)?;

    (output.code == 0)
        .then(|| output.stdout.split(|byte| *byte == 0).filter(|item| !item.is_empty()).map(<[u8]>::to_vec).collect())
}

/// Whether the index holds an unmerged entry (a conflict). Node's calls on such an index fail in ways it prints a
/// stack trace for.
pub(super) fn has_unmerged(git: &Git) -> Option<bool> {
    let output = git.run(&["ls-files", "-u", "-z"], None)?;

    (output.code == 0).then_some(!output.stdout.is_empty())
}

/// `getPartiallyStagedFiles`: the worktree-relative paths with both a staged and an unstaged change, with the two status
/// letters (staged, unstaged). Renames and copies use two records, whose second one holds the old path.
pub(super) fn partially_staged(git: &Git) -> Option<Vec<(String, char, char)>> {
    let output = git.run(&["status", "--porcelain=v1", "-z"], None)?;

    if output.code != 0 {
        return None;
    }

    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let records: Vec<&str> = text.split('\0').collect();
    let mut partial = Vec::new();
    let mut index = 0;

    while index < records.len() {
        let record = records[index];
        let characters: Vec<char> = record.chars().collect();

        if characters.len() >= 4 {
            let (staged, worktree) = (characters[0], characters[1]);
            let path: String = characters[3..].iter().collect();
            let consumes_next = matches!(staged, 'R' | 'C') || matches!(worktree, 'R' | 'C');

            if !matches!(staged, ' ' | '?') && !matches!(worktree, ' ' | '?') {
                partial.push((path, staged, worktree));
            }

            if consumes_next {
                index += 1;
            }
        }

        index += 1;
    }

    Some(partial)
}

/// Characters of a path the binary hides the unstaged part of: git reads the paths of the capture as patterns, and a path
/// with a pattern character, a quote or a non-ASCII letter would be read (and quoted in the patch) in ways this does not
/// reproduce.
fn plain_path(path: &str) -> bool {
    !path.is_empty() && path.bytes().all(|byte| byte.is_ascii_alphanumeric() || b" ._/-+@=,~%".contains(&byte))
}

/// Text that survives the trip through the patch unchanged: valid UTF-8 without a NUL (a binary file) or a carriage
/// return (a line-ending conversion), and of a size a patch handles quickly.
fn plain_text(bytes: &[u8]) -> bool {
    bytes.len() <= 1 << 20 && std::str::from_utf8(bytes).is_ok() && !bytes.contains(&0) && !bytes.contains(&b'\r')
}

/// The files of `candidates` (the partially staged files of the run, with their two status letters) whose unstaged
/// part the binary hides and puts back as Node does, or `None` when one of them is a shape the binary does not answer:
/// anything but a text file that is staged as a change or an addition and edited again, a mode change, a binary file, a
/// line-ending or filter setting, a sparse checkout, a submodule, a rename. Reads only.
pub(super) fn hidable(git: &Git, candidates: &[(String, char, char)]) -> Option<Vec<String>> {
    if candidates.is_empty() {
        return Some(Vec::new());
    }

    // Settings that make the working tree and the index hold different bytes for one content, or part of it absent.
    let settings =
        git.run(&["config", "--get-regexp", r"^core\.(autocrlf|eol|safecrlf|sparsecheckout|attributesfile)$"], None)?;

    if !settings.stdout.is_empty() {
        return None;
    }

    let file_mode = git.run(&["config", "--get", "core.filemode"], None)?;

    if file_mode.text().eq_ignore_ascii_case("false") {
        return None;
    }

    let mut paths = Vec::new();

    for (path, staged, worktree) in candidates {
        if !matches!(staged, 'M' | 'A') || *worktree != 'M' || !plain_path(path) {
            return None;
        }

        let entries = git.run(&["ls-files", "-s", "-z", "--", path], None)?;
        let entry = String::from_utf8_lossy(&entries.stdout).into_owned();
        let records: Vec<&str> = entry.split('\0').filter(|record| !record.is_empty()).collect();
        let [record] = records.as_slice() else { return None };
        let (head, name) = record.split_once('\t')?;
        let fields: Vec<&str> = head.split(' ').collect();

        if name != path || fields.len() != 3 || fields[2] != "0" || !matches!(fields[0], "100644" | "100755") {
            return None;
        }

        // Not skipped, not assumed unchanged.
        let flags = git.run(&["ls-files", "-v", "-z", "--", path], None)?;

        if !flags.stdout.starts_with(b"H ") {
            return None;
        }

        let on_disk = git.cwd().join(path);
        let metadata = std::fs::symlink_metadata(&on_disk).ok()?;

        if !metadata.is_file() || (metadata.permissions().mode() & 0o111 != 0) != (fields[0] == "100755") {
            return None;
        }

        let indexed = git.run(&["cat-file", "blob", fields[1]], None)?;

        if indexed.code != 0 || !plain_text(&indexed.stdout) || !plain_text(&std::fs::read(&on_disk).ok()?) {
            return None;
        }

        // Nothing that rewrites the content on its way in or out, or tells git to treat the file as something else.
        let attributes = git.run(
            &[
                "check-attr",
                "-z",
                "text",
                "eol",
                "filter",
                "ident",
                "working-tree-encoding",
                "diff",
                "merge",
                "--",
                path,
            ],
            None,
        )?;
        let tokens: Vec<&[u8]> = attributes.stdout.split(|byte| *byte == 0).filter(|token| !token.is_empty()).collect();

        if attributes.code != 0
            || !tokens.len().is_multiple_of(3)
            || tokens.chunks(3).any(|triple| triple[2] != b"unspecified")
        {
            return None;
        }

        paths.push(path.clone());
    }

    Some(paths)
}

/// `getIntentToAddPaths`: the paths marked with `git add -N`, which `git diff-files --raw` lists as an addition whose
/// new blob is all zeros.
pub(super) fn intent_to_add(git: &Git) -> Option<Vec<String>> {
    intent_to_add_in(git, &[])
}

/// [`intent_to_add`] against the index a variable names instead of the live one.
fn intent_to_add_in(git: &Git, env: &[(&str, &OsStr)]) -> Option<Vec<String>> {
    let output = git.run_with(&["diff-files", "--raw", "-z"], None, env)?;

    if output.code != 0 {
        return None;
    }

    let tokens = split_nul(&output.stdout);
    let mut paths = Vec::new();
    let mut index = 0;

    while index < tokens.len() {
        let header = &tokens[index];

        if let Some(fields) = header.strip_prefix(':') {
            let parts: Vec<&str> = fields.split(' ').collect();
            let path = tokens.get(index + 1);

            index += 1;

            if let (Some(destination), Some(status), Some(path)) = (parts.get(3), parts.get(4), path) {
                if *status == "A" && !destination.is_empty() && destination.bytes().all(|byte| byte == b'0') {
                    paths.push(path.clone());
                }
            }
        }

        index += 1;
    }

    Some(paths)
}

/// The id of a run's backup: `<pid>-<ms>-<6 hex digits>`. It is the tail of the message of the backup commit and of the
/// name of its ref.
fn backup_id() -> String {
    let mut bytes = [0u8; 16];
    let _ = fill_random(&mut bytes);
    let milliseconds =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis());

    format!("{}-{milliseconds}-{:02x}{:02x}{:02x}", std::process::id(), bytes[0], bytes[1], bytes[2])
}

/// The namespace of the backup refs. `refs/worktree/` is per worktree: no other checkout sees it and `git stash list`
/// never lists it.
const BACKUP_REF_PREFIX: &str = "refs/worktree/vis-staged";

/// The identity of the backup commits: `git commit-tree` fails without one, and the backup must not depend on the
/// user's config.
const BACKUP_IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_EMAIL", "vis-staged@localhost"),
    ("GIT_AUTHOR_NAME", "vis staged"),
    ("GIT_COMMITTER_EMAIL", "vis-staged@localhost"),
    ("GIT_COMMITTER_NAME", "vis staged"),
];

/// Commands that can touch a submodule must leave it alone: the backup knows nothing of a submodule's own state.
const NO_SUBMODULE_RECURSE: [&str; 2] = ["-c", "submodule.recurse=false"];

/// A backup of the index and the tracked working tree: a stash-shaped commit that a private ref points at.
#[derive(Clone)]
pub(super) struct Backup {
    /// The stash-shaped commit: its tree is the working tree, its second parent's tree the index.
    pub sha: String,
    /// The private per-worktree ref that keeps `sha` reachable.
    pub reference: String,
    /// The index it holds is not the index of the worktree: a commit hook's temporary index (`GIT_INDEX_FILE`).
    pub foreign_index: bool,
    /// The tree of the index the backup holds (its second parent's tree).
    pub index_tree: String,
    /// The repository had no commit yet, so the commit rests on an empty root commit.
    pub unborn: bool,
}

/// The two trees of a snapshot.
pub(super) struct Trees {
    pub index: String,
    pub worktree: String,
}

/// A private copy of the index, deleted when it goes out of scope.
struct PrivateIndex {
    path: PathBuf,
}

impl Drop for PrivateIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);

        let mut lock = self.path.clone().into_os_string();

        lock.push(".lock");
        let _ = std::fs::remove_file(lock);
    }
}

fn io_failure(what: &str, error: &std::io::Error) -> Failure {
    Failure { message: format!("{what}: {error}") }
}

/// Copies the live index to a private file in the git directory. The live index may itself be an inherited
/// `GIT_INDEX_FILE` (a `git commit -a` or `git commit <path>` hook gets a temporary index), and `git rev-parse
/// --git-path index` answers with whichever one the commit will read.
///
/// The copy keeps the modification time of the original: git calls an entry "racy" when it is not older than its index
/// file, and then compares content instead of trusting size and time. A fresh copy would be newer than every entry, so
/// an edit made in the same second as the last `git add`, with the same size, would look clean.
fn private_index(git: &Git, git_directory: &Path) -> Result<PrivateIndex, Failure> {
    let live = git.out(&["rev-parse", "--path-format=absolute", "--git-path", "index"])?;
    let copy = PrivateIndex { path: git_directory.join(format!("vis-staged-{}.index", backup_id())) };

    match std::fs::metadata(&live) {
        Ok(metadata) => {
            std::fs::copy(&live, &copy.path).map_err(|error| io_failure("could not copy the index", &error))?;

            if let Ok(modified) = metadata.modified() {
                // A microsecond earlier than the original: rounding may only ever make entries look *more* racy.
                let file = std::fs::OpenOptions::new()
                    .write(true)
                    .open(&copy.path)
                    .map_err(|error| io_failure("could not open the copy of the index", &error))?;

                file.set_modified(modified - std::time::Duration::from_micros(1))
                    .map_err(|error| io_failure("could not date the copy of the index", &error))?;
            }
        }
        // No index file yet is an empty index; git reads a missing file as one.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(io_failure("could not read the index", &error)),
    }

    Ok(copy)
}

/// The commit `HEAD` names, or `None` while the branch is unborn.
fn head_commit(git: &Git) -> Option<String> {
    let output = git.run(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"], None)?;
    let text = output.text();

    (output.code == 0 && !text.is_empty()).then_some(text)
}

/// The empty tree of this repository's hash algorithm (also writes it, so every command can resolve it).
fn empty_tree(git: &Git) -> Result<String, Failure> {
    git.checked(&["mktree"], Some(b"")).map(|output| output.text())
}

/// A directory that holds plain files now: a path git still has as a file (or lists as deleted) that was replaced by a
/// directory. `update-index --add` refuses it ("is a directory - add individual files instead"), and the files inside
/// are listed under their own names. A directory with its own `.git` is a submodule and stays.
fn is_plain_directory(cwd: &Path, path: &[u8]) -> bool {
    let target = cwd.join(OsStr::from_bytes(path));

    std::fs::symlink_metadata(&target).is_ok_and(|metadata| metadata.is_dir()) && !target.join(".git").exists()
}

/// `snapshotTrees`: the trees of the index and of the tracked working tree as they stand now, built in a private copy
/// of the index so neither the index nor the working tree is touched. What `git stash create` captures, without the
/// stash: the index as `write-tree` writes it, then every path that differs between `HEAD` and the working tree
/// (modifications and deletions, and a path that was unstaged but is still on disk) added to the copy. Untracked files
/// are not part of it. Intent-to-add entries are left out of both, as they cannot be written to a tree.
pub(super) fn snapshot_trees(git: &Git, git_directory: &Path) -> Result<Trees, Failure> {
    let index = private_index(git, git_directory)?;
    let env: [(&str, &OsStr); 1] = [("GIT_INDEX_FILE", index.path.as_os_str())];
    let intent_to_add = intent_to_add_in(git, &env).unwrap_or_default();

    if !intent_to_add.is_empty() {
        git.checked_with(
            &["update-index", "--force-remove", "-z", "--stdin"],
            Some(nul_terminated(&intent_to_add).as_bytes()),
            &env,
        )?;
    }

    let index_tree = git.out_with(&["write-tree"], &env)?;
    let head = match head_commit(git) {
        Some(head) => head,
        None => empty_tree(git)?,
    };
    let changed = git.checked_with(&["diff-index", "--name-only", "-z", &head, "--"], None, &env)?;

    let paths: Vec<&[u8]> = changed
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty() && !is_plain_directory(&git.cwd, path))
        .collect();

    // `--ignore-skip-worktree-entries`: a skip-worktree path is not in the working tree by design (sparse checkout, or
    // the user said so), and `--remove` would take its entry out of the snapshot, as if the user had deleted it.
    if !paths.is_empty() {
        let mut input = Vec::new();

        for path in paths {
            input.extend_from_slice(path);
            input.push(0);
        }

        git.checked_with(
            &["update-index", "--add", "--remove", "--ignore-skip-worktree-entries", "-z", "--stdin"],
            Some(&input),
            &env,
        )?;
    }

    Ok(Trees { index: index_tree, worktree: git.out_with(&["write-tree"], &env)? })
}

/// `createBackup`: writes the backup, a stash-shaped commit (the working tree as its tree, `HEAD` and a commit of the
/// index as its parents, so `git stash apply --index <sha>` restores it) and a private ref pointing at it. Neither the
/// index nor the working tree is touched, and the ref exists when this returns. `None` when the index and the working
/// tree both equal `HEAD` (nothing to lose). A repository without a commit has no `HEAD` to hang the commit on, so it
/// rests on an empty root commit.
pub(super) fn create_backup(git: &Git, git_directory: &Path) -> Result<Option<Backup>, Failure> {
    let trees = snapshot_trees(git, git_directory)?;
    let head = head_commit(git);
    let head_tree = match &head {
        Some(head) => git.out(&["rev-parse", &format!("{head}^{{tree}}")])?,
        None => empty_tree(git)?,
    };

    if trees.index == head_tree && trees.worktree == head_tree {
        return Ok(None);
    }

    let env: Vec<(&str, &OsStr)> = BACKUP_IDENTITY.iter().map(|(name, value)| (*name, OsStr::new(*value))).collect();
    let commit = |tree: &str, parents: &[&str], message: &str| -> Result<String, Failure> {
        let mut args = vec!["-c", "commit.gpgsign=false", "commit-tree", tree];

        for parent in parents {
            args.push("-p");
            args.push(parent);
        }

        args.push("-m");
        args.push(message);
        git.out_with(&args, &env)
    };

    let base = match &head {
        Some(head) => head.clone(),
        None => commit(&head_tree, &[], "vis staged: empty base of a repository without a commit")?,
    };
    let index_commit = commit(&trees.index, &[&base], "vis staged: index")?;
    let id = backup_id();
    let sha = commit(&trees.worktree, &[&base, &index_commit], &format!("vis_staged_automatic_backup-{id}"))?;
    let reference = format!("{BACKUP_REF_PREFIX}/{id}");

    // The empty old value makes git refuse to overwrite a ref that exists.
    git.checked(&["update-ref", &reference, &sha, ""], None)?;

    // `git commit -a` and `git commit <path>` run their hook on an index of their own; the real one holds more.
    let live = git.out(&["rev-parse", "--path-format=absolute", "--git-path", "index"])?;
    let foreign_index = Path::new(&live) != git_directory.join("index");

    Ok(Some(Backup { foreign_index, index_tree: trees.index, sha, reference, unborn: head.is_none() }))
}

/// `dropBackup`: deletes the backup ref, and with it the only reason to keep the commit. A ref that is already gone is
/// fine.
pub(super) fn drop_backup(git: &Git, backup: &Backup) -> Result<(), Failure> {
    let deleted =
        git.run(&["update-ref", "-d", &backup.reference, &backup.sha], None).is_some_and(|output| output.code == 0);

    if deleted {
        return Ok(());
    }

    let still_there = git
        .run(&["rev-parse", "--verify", "--quiet", &backup.reference], None)
        .is_some_and(|output| output.code == 0 && output.text() == backup.sha);

    if still_there {
        return Err(Failure {
            message: format!(
                "Could not delete the backup ref {0}. Delete it with: git update-ref -d {0}",
                backup.reference
            ),
        });
    }

    Ok(())
}

/// `describeBackup`: what to tell the user about a backup that was kept: where it is, how to restore it, how to get
/// rid of it.
pub(super) fn describe_backup(backup: &Backup) -> String {
    let base = if backup.unborn {
        " The repository has no commit yet, so the backup rests on an empty root commit."
    } else {
        ""
    };
    let head = format!(
        "Backup is preserved under {} (commit {}).{base}",
        backup.reference,
        &backup.sha[..backup.sha.len().min(7)]
    );
    let tail = format!("Delete it with: git update-ref -d {}", backup.reference);

    if backup.foreign_index {
        // `git reset --hard` would act on the real index, which holds what this commit leaves out.
        return format!(
            "{head} It was taken from the temporary index of a commit, so do not run git reset --hard (it would drop what is staged outside that commit). Restore a file with: git restore --source={} --worktree -- <path> (name the files: with '.' git would also delete every file the backup does not hold). {tail}",
            backup.sha
        );
    }

    format!(
        "{head} Restore with: git reset --hard && git stash apply --index {} (the reset discards uncommitted changes). {tail}",
        backup.sha
    )
}

/// `readBackupTrees`: the trees a backup holds: the working tree it was taken from, and the index (the second parent's
/// tree).
pub(super) fn backup_trees(git: &Git, sha: &str) -> Result<Trees, Failure> {
    let worktree = git.out(&["rev-parse", &format!("{sha}^{{tree}}")])?;
    let index = git.out(&["rev-parse", &format!("{sha}^2^{{tree}}")])?;

    Ok(Trees { index, worktree })
}

/// One record of `git diff-tree -r --raw -z`.
struct TreeChange {
    dst_mode: Vec<u8>,
    dst_sha: Vec<u8>,
    path: Vec<u8>,
    status: u8,
}

fn parse_tree_changes(output: &[u8]) -> Vec<TreeChange> {
    let tokens: Vec<&[u8]> = output.split(|byte| *byte == 0).collect();
    let mut changes = Vec::new();
    let mut index = 0;

    // `:<src mode> <dst mode> <src sha> <dst sha> <status>` then the path, each NUL-terminated.
    while index + 1 < tokens.len() {
        let (header, path) = (tokens[index], tokens[index + 1]);

        if let (Some(fields), false) = (header.strip_prefix(b":"), path.is_empty()) {
            let parts: Vec<&[u8]> = fields.split(|byte| *byte == b' ').collect();

            if let (Some(dst_mode), Some(dst_sha), Some(status)) = (parts.get(1), parts.get(3), parts.get(4)) {
                changes.push(TreeChange {
                    dst_mode: dst_mode.to_vec(),
                    dst_sha: dst_sha.to_vec(),
                    path: path.to_vec(),
                    status: status.first().copied().unwrap_or(b' '),
                });
            }
        }

        index += 2;
    }

    changes
}

/// `applyBackup`: puts the index and the tracked working tree back to what the backup holds, without `git reset
/// --hard` and without the stash. Untracked files are never touched, except that a file a task staged but the original
/// state did not track is unstaged and left on disk.
///
/// 1. Entries the tasks added to the index (and intent-to-add entries) that the backup's working tree does not hold are
///    taken out of the index, so the next step cannot delete their files.
/// 2. `git read-tree --reset -u <working tree>` makes the index and the files the working tree of the backup: this is
///    where the user's unstaged edits come back, in one step, and it re-applies sparse-checkout.
/// 3. Files the original state had deleted from the working tree (still in the index) are deleted again.
/// 4. The index entries that differ between the working tree and the index of the backup are set to the index's.
///
/// An interrupted rollback leaves the backup ref in place, and nothing runs before the files are back: after step 2
/// everything the user had is on disk, and only the index is not yet what it was.
pub(super) fn apply_backup(git: &Git, backup: &Backup, before_first_change: &dyn Fn()) -> Result<(), Failure> {
    let reachable = git
        .run(&["rev-parse", "--verify", "--quiet", &format!("{}^{{commit}}", backup.sha)], None)
        .is_some_and(|output| output.code == 0);

    if !reachable {
        return Err(Failure {
            message: format!("Backup {} is no longer reachable \u{2014} can't revert working tree.", backup.sha),
        });
    }

    let trees = backup_trees(git, &backup.sha)?;
    let added = git.checked(
        &["diff-index", "--cached", "--name-only", "--diff-filter=A", "-z", "--no-renames", &trees.worktree, "--"],
        None,
    )?;

    before_first_change();

    if !added.stdout.is_empty() {
        git.checked(&["update-index", "--force-remove", "-z", "--stdin"], Some(&added.stdout))?;
    }

    let mut read_tree = NO_SUBMODULE_RECURSE.to_vec();

    read_tree.extend(["read-tree", "--reset", "-u", &trees.worktree]);
    git.checked(&read_tree, None)?;

    let raw = git.checked(&["diff-tree", "-r", "--raw", "-z", "--no-renames", &trees.worktree, &trees.index], None)?;
    let changes = parse_tree_changes(&raw.stdout);

    for change in &changes {
        // In the index but not in the working tree: the user had deleted the file, and a task may have written it again.
        if change.status == b'A' && change.dst_mode != b"160000" {
            let target = git.cwd.join(OsStr::from_bytes(&change.path));

            if std::fs::symlink_metadata(&target).is_ok_and(|metadata| !metadata.is_dir()) {
                let _ = std::fs::remove_file(&target);
            }
        }
    }

    if !changes.is_empty() {
        // A removal is a record with mode 0 and the all-zero id, which `diff-tree` already prints for a deletion.
        let mut records = Vec::new();

        for change in &changes {
            records.extend_from_slice(&change.dst_mode);
            records.push(b' ');
            records.extend_from_slice(&change.dst_sha);
            records.extend_from_slice(b" 0\t");
            records.extend_from_slice(&change.path);
            records.push(0);
        }

        git.checked(&["update-index", "--add", "--replace", "-z", "--index-info"], Some(&records))?;
    }

    // Best effort: only makes the next `git status` quick again.
    let _ = git.run(&["update-index", "-q", "--refresh"], None);

    Ok(())
}

/// `readBackupTrees` and the snapshot of `releaseBackupIfRestored`: whether the working tree and the index hold exactly
/// what the backup holds.
pub(super) fn backup_is_restored(git: &Git, git_directory: &Path, backup: &Backup) -> Result<bool, Failure> {
    let backed_up = backup_trees(git, &backup.sha)?;
    // Sequential on purpose: two git commands at once fight over `index.lock`.
    let now = snapshot_trees(git, git_directory)?;

    Ok(now.worktree == backed_up.worktree && now.index == backed_up.index)
}

/// How many paths one `git diff` of the patch capture gets, to stay under the limit of a command line.
const PATCH_BATCH: usize = 500;

/// The lines of context around each hunk of the patch that places the hidden hunks by content.
pub(super) const EXACT_PATCH_CONTEXT: usize = 3;

/// `capturePatch`: the unstaged delta of `paths` as one patch (`git apply` takes it back), or `None` when there is none,
/// with `context` lines around each hunk. A newline ends it: `git apply` rejects a patch without one as corrupt.
pub(super) fn capture_patch(git: &Git, paths: &[String], context: usize) -> Result<Option<Vec<u8>>, Failure> {
    let mut patch = Vec::new();
    let unified = format!("--unified={context}");

    for batch in paths.chunks(PATCH_BATCH) {
        let mut args = vec![
            "diff",
            "--binary",
            unified.as_str(),
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--patch",
            "--submodule=short",
            "--",
        ];

        args.extend(batch.iter().map(String::as_str));
        patch.extend(git.checked(&args, None)?.stdout);
    }

    if patch.is_empty() {
        return Ok(None);
    }

    if patch.last() != Some(&b'\n') {
        patch.push(b'\n');
    }

    Ok(Some(patch))
}

/// `threeWayApply`: the hunks merged three ways into the working tree. `git apply --3way` implies `--index`: it merges
/// against the entries of the index and writes the result back to it, which would stage the unstaged edit (and leave
/// conflict entries behind when the merge fails). It runs on a private copy of the index instead, so the real one stays
/// what the tasks left there. The copy is told what the working tree holds for the hidden files first, because the merge
/// needs the two to match and a failed task may have changed a file without staging it.
pub(super) fn three_way_apply(git: &Git, git_directory: &Path, hidden: &[String], patch: &[u8]) -> Option<Output> {
    // A merge that fails writes conflict markers into the files, and nothing in the real index would say so: the files are
    // put back to what they held, and the hunks stay in the backup.
    let before: Vec<(PathBuf, Vec<u8>)> = hidden
        .iter()
        .filter_map(|path| {
            let target = git.cwd().join(path);

            std::fs::symlink_metadata(&target)
                .ok()
                .filter(std::fs::Metadata::is_file)
                .and_then(|_| std::fs::read(&target).ok())
                .map(|body| (target, body))
        })
        .collect();
    let outcome = merge_in_private_index(git, git_directory, hidden, patch);

    if !outcome.as_ref().is_some_and(|output| output.code == 0) {
        for (target, body) in &before {
            let _ = std::fs::write(target, body);
        }
    }

    outcome
}

fn merge_in_private_index(git: &Git, git_directory: &Path, hidden: &[String], patch: &[u8]) -> Option<Output> {
    let copy = private_index(git, git_directory).ok()?;
    let env: [(&str, &OsStr); 1] = [("GIT_INDEX_FILE", copy.path.as_os_str())];

    if !hidden.is_empty() {
        let refreshed = git.run_with(
            &["update-index", "--add", "--remove", "--ignore-skip-worktree-entries", "-z", "--stdin"],
            Some(nul_terminated(hidden).as_bytes()),
            &env,
        )?;

        if refreshed.code != 0 {
            return Some(refreshed);
        }
    }

    let mut args = APPLY.to_vec();

    args.push("--3way");

    git.run_with(&args, Some(patch), &env)
}

/// `splitPatchByFile`: the patch of each file in a patch made of several; every fragment starts with its own `diff --git`
/// header.
pub(super) fn split_patch_by_file(patch: &[u8]) -> Vec<&[u8]> {
    let mut starts: Vec<usize> = Vec::new();
    let mut offset = 0;

    for line in patch.split_inclusive(|byte| *byte == b'\n') {
        if line.starts_with(b"diff --git ") {
            starts.push(offset);
        }

        offset += line.len();
    }

    starts
        .iter()
        .enumerate()
        .map(|(index, start)| &patch[*start..starts.get(index + 1).copied().unwrap_or(patch.len())])
        .collect()
}

/// `hasInsertionOnlyHunk`: whether a patch holds a hunk that only inserts lines (`@@ -5,0 +6,2 @@`). With no line to find,
/// git places such a hunk by its line number alone, so it is only as right as the numbering of the file it is applied to.
pub(super) fn has_insertion_only_hunk(patch: &[u8]) -> bool {
    patch.split(|byte| *byte == b'\n').any(|line| {
        let Some(rest) = line.strip_prefix(b"@@ -") else { return false };
        let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();

        digits > 0 && rest[digits..].starts_with(b",0 ")
    })
}

/// The two line counts of a hunk header (`@@ -a[,b] +c[,d] @@`, a missing count is 1).
fn hunk_counts(line: &str) -> Option<(u64, u64)> {
    let rest = line.strip_prefix("@@ -")?;
    let (old, rest) = rest.split_once(' ')?;
    let new = rest.strip_prefix('+')?.split_once(' ')?.0;
    let count = |range: &str| -> Option<u64> {
        match range.split_once(',') {
            Some((_, count)) => count.parse().ok(),
            None => Some(1),
        }
    };

    Some((count(old)?, count(new)?))
}

/// `keepsLineNumbering`: whether the working tree holds, for every one of `paths`, a file whose lines are numbered as they
/// are in `tree`: no change between the two adds or removes a line. Anything git cannot show as lines counts as no.
pub(super) fn keeps_line_numbering(git: &Git, tree: &str, paths: &[String]) -> Result<bool, Failure> {
    for batch in paths.chunks(PATCH_BATCH) {
        let mut args = vec![
            "diff-index",
            "--unified=0",
            "--no-color",
            "--no-ext-diff",
            "--no-renames",
            "--submodule=short",
            tree,
            "--",
        ];

        args.extend(batch.iter().map(String::as_str));

        let output = git.checked(&args, None)?;
        let text = String::from_utf8_lossy(&output.stdout);

        for line in text.lines() {
            if line.starts_with("Binary files ")
                || line.starts_with("deleted file mode ")
                || line.starts_with("new file mode ")
            {
                return Ok(false);
            }

            if let Some((removed, added)) = hunk_counts(line) {
                if removed != added {
                    return Ok(false);
                }
            }
        }
    }

    Ok(true)
}

/// `checkoutPaths`: the working tree content of `paths` from the index.
pub(super) fn checkout_paths(git: &Git, paths: &[String]) -> Result<(), Failure> {
    if paths.is_empty() {
        return Ok(());
    }

    git.checked(
        &["checkout", "--force", "--pathspec-from-file=-", "--pathspec-file-nul", "--"],
        Some(nul_terminated(paths).as_bytes()),
    )
    .map(|_| ())
}

/// The arguments every `git apply` of the hidden patches takes.
pub(super) const APPLY: [&str; 4] = ["apply", "--whitespace=nowarn", "--recount", "--unidiff-zero"];

/// The arguments of the `git apply --check` that tells whether the hunks of a file are in it: without `--unidiff-zero`, a
/// hunk at the start or the end of a file must match there.
pub(super) const ANCHORED_APPLY: [&str; 3] = ["apply", "--whitespace=nowarn", "--recount"];

/// `updateIndexAgain`: `update-index --again` (a failure is fine: a deleted path falls through to `add -u`), then
/// `add -u` over the staged paths.
pub(super) fn update_index_again(git: &Git, paths: &[String]) -> Result<(), Failure> {
    let _ = git.run(&["update-index", "--again"], None);

    if paths.is_empty() {
        return Ok(());
    }

    let pathspec = nul_terminated(paths);

    git.checked(&["add", "-u", "--pathspec-from-file=-", "--pathspec-file-nul", "--"], Some(pathspec.as_bytes()))
        .map(|_| ())
}

pub(super) fn nul_terminated(paths: &[String]) -> String {
    format!("{}\0", paths.join("\0"))
}

/// The files git keeps in its directory while an operation is half done, as `snapshotMergeState` reads them: they say
/// which commit a `git commit` is about to finish.
pub(super) const MID_OPERATION_FILES: [&str; 6] =
    ["MERGE_HEAD", "MERGE_MODE", "MERGE_MSG", "CHERRY_PICK_HEAD", "REVERT_HEAD", "REBASE_HEAD"];

/// `restoreMergeState` for a run that started with none of the files: removes what the tasks left behind.
pub(super) fn remove_mid_operation_state(git_directory: &Path) {
    for name in MID_OPERATION_FILES {
        let _ = std::fs::remove_file(git_directory.join(name));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    /// A repository in a directory of its own, removed when it goes out of scope.
    struct Repository {
        directory: PathBuf,
    }

    impl Repository {
        fn new() -> Self {
            let directory = std::env::temp_dir().join(format!(
                "vis-staged-git-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::SeqCst)
            ));
            let _ = std::fs::remove_dir_all(&directory);
            std::fs::create_dir_all(&directory).unwrap();
            // The path as git prints it: a symlinked temporary directory (macOS) would not match otherwise.
            let directory = std::fs::canonicalize(&directory).unwrap();
            let repository = Self { directory };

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
            std::fs::write(self.directory.join(name), content).unwrap();
        }

        fn read(&self, name: &str) -> String {
            std::fs::read_to_string(self.directory.join(name)).unwrap()
        }

        fn commit_all(&self) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", "init"]);
        }

        fn run(&self) -> Git {
            Git::new(&self.directory, &std::env::var_os("PATH").unwrap())
        }

        fn git_directory(&self) -> PathBuf {
            self.directory.join(".git")
        }

        /// What a user can see of the repository: the index, `git status` and the tracked and untracked files.
        fn state(&self) -> String {
            let mut files: Vec<String> = std::fs::read_dir(&self.directory)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name() != ".git" && entry.path().is_file())
                .map(|entry| {
                    format!("{}={:?}", entry.file_name().to_string_lossy(), std::fs::read_to_string(entry.path()))
                })
                .collect();

            files.sort();

            format!(
                "{}\n--\n{}\n--\n{}",
                self.git(&["ls-files", "-s", "-t"]),
                self.git(&["status", "--porcelain=v1", "-uall"]),
                files.join("\n")
            )
        }

        fn refs(&self) -> String {
            self.git(&["for-each-ref", "--format=%(refname)", "refs/worktree/vis-staged/"])
        }
    }

    impl Drop for Repository {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    fn messy(repository: &Repository) {
        repository.write("a.txt", "a\n");
        repository.write("b.txt", "b\n");
        repository.write("c.txt", "c\n");
        repository.commit_all();
        repository.write("a.txt", "a staged\n");
        repository.git(&["add", "a.txt"]);
        repository.write("a.txt", "a staged\na unstaged\n");
        std::fs::remove_file(repository.directory.join("b.txt")).unwrap();
        repository.git(&["rm", "-q", "--cached", "c.txt"]);
        repository.write("u.txt", "untracked\n");
    }

    #[test]
    fn a_backup_is_a_stash_shaped_commit_under_a_private_ref_and_changes_nothing() {
        let repository = Repository::new();

        messy(&repository);

        let before = repository.state();
        let backup = create_backup(&repository.run(), &repository.git_directory()).unwrap().unwrap();

        assert!(backup.reference.starts_with("refs/worktree/vis-staged/"));
        assert!(!backup.unborn);
        assert_eq!(repository.git(&["rev-parse", &backup.reference]), backup.sha);
        assert_eq!(repository.state(), before);
        assert_eq!(repository.git(&["stash", "list"]), "");
        assert_eq!(repository.git(&["show", &format!("{}:a.txt", backup.sha)]), "a staged\na unstaged");
        assert_eq!(repository.git(&["show", &format!("{}^2:a.txt", backup.sha)]), "a staged");
        assert_eq!(
            repository.git(&["rev-parse", &format!("{}^1", backup.sha)]),
            repository.git(&["rev-parse", "HEAD"])
        );
    }

    #[test]
    fn nothing_is_backed_up_when_the_index_and_the_working_tree_equal_head() {
        let repository = Repository::new();

        repository.write("a.txt", "a\n");
        repository.commit_all();

        assert!(create_backup(&repository.run(), &repository.git_directory()).unwrap().is_none());
        assert_eq!(repository.refs(), "");
    }

    #[test]
    fn a_rollback_restores_unstaged_edits_deletions_and_the_index_and_unstages_what_a_task_added() {
        let repository = Repository::new();

        messy(&repository);

        let before = repository.state();
        let git = repository.run();
        let backup = create_backup(&git, &repository.git_directory()).unwrap().unwrap();

        // What a failing task leaves: its own write, a file it staged, and the deleted file put back.
        repository.write("a.txt", "task\n");
        repository.write("stray.txt", "stray\n");
        repository.git(&["add", "stray.txt"]);
        repository.write("b.txt", "b again\n");

        assert!(!backup_is_restored(&git, &repository.git_directory(), &backup).unwrap());

        apply_backup(&git, &backup, &|| {}).unwrap();

        // The staged file of the task stays on disk, untracked: nothing that is not the backup's is deleted.
        assert_eq!(repository.read("stray.txt"), "stray\n");
        std::fs::remove_file(repository.directory.join("stray.txt")).unwrap();
        assert_eq!(repository.state(), before);
        assert!(backup_is_restored(&git, &repository.git_directory(), &backup).unwrap());

        drop_backup(&git, &backup).unwrap();

        assert_eq!(repository.refs(), "");
    }

    #[test]
    fn the_commands_of_the_hint_restore_what_the_backup_holds() {
        let repository = Repository::new();

        messy(&repository);

        let before = repository.state();
        let backup = create_backup(&repository.run(), &repository.git_directory()).unwrap().unwrap();
        let hint = describe_backup(&backup);

        assert!(hint.starts_with(&format!(
            "Backup is preserved under {} (commit {}).",
            backup.reference,
            &backup.sha[..7]
        )));
        assert!(hint.contains(&format!(
            "Restore with: git reset --hard && git stash apply --index {} (the reset discards uncommitted changes).",
            backup.sha
        )));
        assert!(hint.ends_with(&format!("git update-ref -d {}", backup.reference)));

        repository.write("a.txt", "task\n");
        repository.git(&["reset", "--hard"]);
        repository.git(&["stash", "apply", "--index", &backup.sha]);

        assert_eq!(repository.state(), before);
    }

    #[test]
    fn a_repository_without_a_commit_is_backed_up_on_an_empty_root_commit() {
        let repository = Repository::new();

        repository.write("a.txt", "staged\n");
        repository.git(&["add", "a.txt"]);
        repository.write("a.txt", "staged\nunstaged\n");

        let before = repository.state();
        let git = repository.run();
        let backup = create_backup(&git, &repository.git_directory()).unwrap().unwrap();

        assert!(backup.unborn);
        assert!(describe_backup(&backup).contains("The repository has no commit yet"));
        assert_eq!(repository.git(&["show", &format!("{}:a.txt", backup.sha)]), "staged\nunstaged");

        repository.write("a.txt", "task\n");
        apply_backup(&git, &backup, &|| {}).unwrap();

        assert_eq!(repository.state(), before);
    }

    #[test]
    fn a_tree_that_cannot_be_built_leaves_no_ref_and_no_private_index() {
        let repository = Repository::new();

        repository.write("a.txt", "base\n");
        repository.commit_all();
        repository.git(&["checkout", "-q", "-b", "other"]);
        repository.write("a.txt", "other\n");
        repository.git(&["commit", "-q", "-am", "other"]);
        repository.git(&["checkout", "-q", "main"]);
        repository.write("a.txt", "main\n");
        repository.git(&["commit", "-q", "-am", "main"]);

        // The conflict leaves unmerged entries, which no tree can hold.
        let _ = Command::new("git").args(["merge", "other"]).current_dir(&repository.directory).output();

        let before = repository.state();
        let failure = create_backup(&repository.run(), &repository.git_directory()).err().unwrap();

        assert!(failure.message.contains("write-tree"), "{}", failure.message);
        assert_eq!(repository.refs(), "");
        assert_eq!(repository.state(), before);
        assert!(std::fs::read_dir(repository.git_directory())
            .unwrap()
            .filter_map(Result::ok)
            .all(|entry| !entry.file_name().to_string_lossy().starts_with("vis-staged-")));
    }

    #[test]
    fn an_intent_to_add_entry_stays_out_of_both_trees_and_in_the_index() {
        let repository = Repository::new();

        repository.write("a.txt", "a\n");
        repository.commit_all();
        repository.write("new.txt", "new\n");
        repository.git(&["add", "--intent-to-add", "new.txt"]);

        let trees = snapshot_trees(&repository.run(), &repository.git_directory()).unwrap();

        assert_eq!(repository.git(&["ls-tree", "-r", "--name-only", &trees.worktree]), "a.txt");
        assert_eq!(repository.git(&["ls-tree", "-r", "--name-only", &trees.index]), "a.txt");
        assert!(repository.git(&["status", "--porcelain=v1"]).contains(" A new.txt"));
    }

    #[test]
    fn the_copy_of_the_index_keeps_its_modification_time() {
        let repository = Repository::new();

        repository.write("a.txt", "a\n");
        repository.commit_all();

        let git = repository.run();
        let copy = private_index(&git, &repository.git_directory()).unwrap();
        let original = std::fs::metadata(repository.git_directory().join("index")).unwrap().modified().unwrap();
        let copied = std::fs::metadata(&copy.path).unwrap().modified().unwrap();

        // Never newer than the original, and within a few microseconds of it.
        assert!(copied <= original);
        assert!(original.duration_since(copied).unwrap() < std::time::Duration::from_millis(1));
    }

    #[test]
    fn a_skip_worktree_entry_stays_in_the_snapshot_as_the_index_holds_it() {
        let repository = Repository::new();

        repository.write("c.cfg", "v1\n");
        repository.commit_all();
        repository.write("c.cfg", "v2\n");
        repository.git(&["add", "c.cfg"]);
        repository.git(&["update-index", "--skip-worktree", "c.cfg"]);
        repository.write("c.cfg", "local edit\n");

        let trees = snapshot_trees(&repository.run(), &repository.git_directory()).unwrap();

        assert_eq!(repository.git(&["show", &format!("{}:c.cfg", trees.worktree)]), "v2");
        assert_eq!(repository.read("c.cfg"), "local edit\n");
    }

    #[test]
    fn a_file_replaced_by_a_directory_does_not_stop_the_snapshot() {
        let repository = Repository::new();

        repository.write("conf", "was a file\n");
        repository.commit_all();
        repository.git(&["rm", "-q", "conf"]);
        std::fs::create_dir(repository.directory.join("conf")).unwrap();
        repository.write("conf/a.txt", "now a directory\n");
        repository.git(&["add", "conf/a.txt"]);

        let trees = snapshot_trees(&repository.run(), &repository.git_directory()).unwrap();

        assert_eq!(repository.git(&["ls-tree", "-r", "--name-only", &trees.worktree]), "conf/a.txt");
        assert_eq!(repository.git(&["ls-tree", "-r", "--name-only", &trees.index]), "conf/a.txt");
    }

    #[test]
    fn the_hint_of_a_commit_hooks_temporary_index_never_suggests_a_reset() {
        let backup = Backup {
            foreign_index: true,
            index_tree: "f".repeat(40),
            reference: "refs/worktree/vis-staged/1-2-abcdef".to_owned(),
            sha: "0123456789abcdef".to_owned(),
            unborn: false,
        };
        let hint = describe_backup(&backup);

        assert!(hint.contains("do not run git reset --hard"));
        assert!(hint.contains("Restore a file with: git restore --source=0123456789abcdef --worktree -- <path>"));
        assert!(!hint.contains("Restore with: git reset --hard"));
        assert!(hint.ends_with("Delete it with: git update-ref -d refs/worktree/vis-staged/1-2-abcdef"));
    }

    #[test]
    fn tree_changes_are_read_from_the_raw_nul_separated_form() {
        let raw = b":100644 100644 aaaa bbbb M\0dir/file.txt\0:000000 100644 0000 cccc A\0new\0:100644 000000 dddd 0000 D\0gone\0";
        let changes = parse_tree_changes(raw);

        assert_eq!(changes.len(), 3);
        assert_eq!(
            (changes[0].status, changes[0].dst_mode.as_slice(), changes[0].path.as_slice()),
            (b'M', &b"100644"[..], &b"dir/file.txt"[..])
        );
        assert_eq!((changes[1].status, changes[1].dst_sha.as_slice()), (b'A', &b"cccc"[..]));
        assert_eq!((changes[2].status, changes[2].dst_mode.as_slice()), (b'D', &b"000000"[..]));
    }

    #[test]
    fn only_plain_paths_and_plain_text_are_hidden() {
        assert!(plain_path("src/a b-c_d.txt"));
        assert!(!plain_path("a[1].txt"));
        assert!(!plain_path("\u{e4}.txt"));
        assert!(!plain_path("a\"b.txt"));
        assert!(!plain_path(""));
        assert!(plain_text(b"a\nb\n"));
        assert!(!plain_text(b"a\0b\n"));
        assert!(!plain_text(b"a\r\nb\r\n"));
        assert!(!plain_text(&[0xfc, b'\n']));
    }

    #[test]
    fn the_unstaged_patch_of_a_file_is_captured_and_ends_with_a_newline() {
        let repository = Repository::new();

        repository.write("a.txt", "a\n");
        repository.commit_all();
        repository.write("a.txt", "a\nb\n");
        repository.git(&["add", "a.txt"]);
        repository.write("a.txt", "a\nb\nc\n");

        let git = repository.run();
        let patch = capture_patch(&git, &["a.txt".to_owned()], 0).unwrap().unwrap();

        assert!(patch.starts_with(b"diff --git a/a.txt b/a.txt"));
        assert_eq!(patch.last(), Some(&b'\n'));
        assert!(capture_patch(&git, &[], 0).unwrap().is_none());

        checkout_paths(&git, &["a.txt".to_owned()]).unwrap();

        assert_eq!(repository.read("a.txt"), "a\nb\n");
        assert!(git.run(&APPLY, Some(&patch)).is_some_and(|output| output.code == 0));
        assert_eq!(repository.read("a.txt"), "a\nb\nc\n");
    }

    #[test]
    fn a_hunk_that_only_inserts_lines_is_told_from_one_that_removes_some() {
        assert!(has_insertion_only_hunk(b"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -4,0 +5 @@ d\n+X\n"));
        assert!(has_insertion_only_hunk(b"@@ -0,0 +1,2 @@\n+a\n+b\n"));
        assert!(!has_insertion_only_hunk(b"@@ -3 +2,0 @@ b\n-c\n"));
        assert!(!has_insertion_only_hunk(b"@@ -3,2 +3,2 @@ b\n-c\n-d\n+C\n+D\n"));
        // A line of the file that looks like a header is not one: the marker is the first thing on the line.
        assert!(!has_insertion_only_hunk(b"+@@ -4,0 +5 @@\n"));
    }

    #[test]
    fn the_counts_of_a_hunk_header_default_to_one() {
        assert_eq!(hunk_counts("@@ -3 +2,0 @@ b"), Some((1, 0)));
        assert_eq!(hunk_counts("@@ -3,2 +3,2 @@"), Some((2, 2)));
        assert_eq!(hunk_counts("@@ -4,0 +5 @@ d"), Some((0, 1)));
        assert_eq!(hunk_counts("not a header"), None);
    }

    #[test]
    fn line_numbering_is_kept_unless_a_task_added_or_removed_a_line() {
        let repository = Repository::new();

        repository.write("a.txt", "a\nb\nc\n");
        repository.commit_all();
        repository.write("a.txt", "a1\nb\nc\n");
        repository.git(&["add", "a.txt"]);

        let git = repository.run();
        let tree = git.out(&["write-tree"]).unwrap();
        let paths = ["a.txt".to_owned()];

        assert!(keeps_line_numbering(&git, &tree, &paths).unwrap());

        repository.write("a.txt", "a2\nb\nc\n");

        assert!(keeps_line_numbering(&git, &tree, &paths).unwrap());

        repository.write("a.txt", "b\nc\n");

        assert!(!keeps_line_numbering(&git, &tree, &paths).unwrap());

        repository.write("a.txt", "a1\nb\nc\nd\n");

        assert!(!keeps_line_numbering(&git, &tree, &paths).unwrap());

        std::fs::remove_file(repository.directory.join("a.txt")).unwrap();

        assert!(!keeps_line_numbering(&git, &tree, &paths).unwrap());
    }

    #[test]
    fn a_patch_of_several_files_is_split_at_each_header() {
        let patch = b"diff --git a/a b/a\n@@ -1 +1 @@\n-x\n+y\ndiff --git a/b b/b\n@@ -1 +1 @@\n-diff --git no\n+z\n";
        let parts = split_patch_by_file(patch);

        assert_eq!(parts.len(), 2);
        assert!(parts[0].starts_with(b"diff --git a/a b/a"));
        assert!(parts[1].starts_with(b"diff --git a/b b/b"));
        assert_eq!(parts.concat(), patch.to_vec());
        assert!(split_patch_by_file(b"").is_empty());
    }
}
