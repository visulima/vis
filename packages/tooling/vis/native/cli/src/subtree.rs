//! What `vis import` and `vis split` share of `src/util/git/subtree.ts`: the check that the workspace root is inside a git
//! working tree (`assertGitRepo`) and the check that it has no uncommitted change (`assertCleanWorktree`).
//!
//! The handler runs `git rev-parse --is-inside-work-tree` in the root and refuses unless it exits 0 and prints `true`. The
//! command only reads, so the binary runs the very same command in the same directory with the same environment and reaches
//! the same verdict for the `git` a machine has, a repository git refuses to open (a directory owned by someone else)
//! included. A `git` that cannot be started is a plain `Error` in Node (`Failed to spawn git ...`, with a stack), not a user
//! mistake, so that verdict is the caller's to hand over. So is a run that printed text other than plain ASCII: Node trims
//! more than a space. A `git` that is a script without a `#!` line starts under a shell fallback of the operating system
//! for the binary but fails to start in Node; real installations are not such files, and it is not told apart here.

use std::path::Path;
use std::process::{Command, Stdio};

/// What `git rev-parse --is-inside-work-tree` said.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Repository {
    /// It exited 0 and printed `true`.
    Inside,
    /// Anything else the handler reads as "not a git repository": a non-zero exit (or a signal), or output other than `true`.
    Outside,
    /// `git` could not be started, which Node reports as an error of its own, or it printed text the binary does not read the
    /// way Node does.
    Unavailable,
}

/// Runs the check of `assertGitRepo` in `cwd`.
pub(crate) fn inside_work_tree(cwd: &Path) -> Repository {
    let Ok(output) = Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return Repository::Unavailable;
    };

    // `trim()` in Node strips more than ASCII space; text with anything else in it is not told apart from a verdict here.
    if output.status.success() && !output.stdout.iter().all(|byte| matches!(byte, b'\n' | 0x20..=0x7e)) {
        return Repository::Unavailable;
    }

    if output.status.success() && output.stdout.trim_ascii() == b"true" {
        Repository::Inside
    } else {
        Repository::Outside
    }
}

/// What `git status --porcelain` said.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Worktree {
    /// It exited 0 and printed nothing (a run of whitespace, which `trim()` empties, reads as nothing).
    Clean,
    /// It exited 0 and printed a change.
    Dirty,
    /// `git` could not be started, exited non-zero (which is a plain `Error` with a stack in Node, not a user mistake), or
    /// printed more than the 64 MiB the handler lets a child print.
    Unavailable,
}

/// Node lets a child print this much to `spawnSync` before it fails with an error of its own (`GIT_MAX_BUFFER`).
const GIT_MAX_BUFFER: usize = 64 * 1024 * 1024;

/// Runs the check of `assertCleanWorktree` in `cwd`: the same `git status --porcelain` with the same environment, which
/// reads the working tree and may refresh the index exactly as it does under Node (the caller hands the run to Node after a
/// clean verdict, which runs it again).
pub(crate) fn worktree_state(cwd: &Path) -> Worktree {
    let Ok(output) = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return Worktree::Unavailable;
    };

    if !output.status.success() || output.stdout.len() > GIT_MAX_BUFFER {
        return Worktree::Unavailable;
    }

    // `trim()` in Node strips more than ASCII whitespace, but a change always prints its status letters and a path.
    if output.stdout.iter().all(u8::is_ascii_whitespace) {
        Worktree::Clean
    } else {
        Worktree::Dirty
    }
}

/// Whether the index holds a gitlink (a submodule), or `None` when `git` cannot say. A directory that appears where a
/// gitlink is recorded is a change `git status` reads, which is why the one run that makes a directory before it asks git
/// leaves a repository with a gitlink to Node.
pub(crate) fn has_gitlink(cwd: &Path) -> Option<bool> {
    let output = Command::new("git")
        .args(["ls-files", "--stage"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;

    output.status.success().then(|| output.stdout.split(|byte| *byte == b'\n').any(|line| line.starts_with(b"160000 ")))
}

/// The message of the `VisUserError` `assertCleanWorktree` throws, with its line end.
pub(crate) const DIRTY_WORKTREE: &str =
    "Working tree has uncommitted changes. Commit or stash them before running this command.\n";

/// The message of the `VisUserError` `assertGitRepo` throws, with its line end.
pub(crate) fn not_a_repository(cwd: &str) -> String {
    format!("Not a git repository: {cwd}. Run inside a git working tree.\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_names_the_directory() {
        assert_eq!(not_a_repository("/ws"), "Not a git repository: /ws. Run inside a git working tree.\n");
    }

    #[test]
    fn the_dirty_message_ends_with_a_line_end() {
        assert!(DIRTY_WORKTREE.starts_with("Working tree has uncommitted changes."));
        assert!(DIRTY_WORKTREE.ends_with("running this command.\n"));
    }

    #[test]
    fn a_directory_that_does_not_exist_cannot_be_asked_for_its_state() {
        assert_eq!(worktree_state(Path::new("/nonexistent-vis-subtree-dir")), Worktree::Unavailable);
    }

    #[test]
    fn a_directory_that_does_not_exist_is_not_a_repository() {
        // A missing working directory makes the spawn fail, which is the "cannot start" verdict.
        assert_eq!(inside_work_tree(Path::new("/nonexistent-vis-subtree-dir")), Repository::Unavailable);
    }
}
