//! What `vis import` and `vis split` share of `src/util/git/subtree.ts`: the check that the workspace root is inside a git
//! working tree (`assertGitRepo`).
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
    fn a_directory_that_does_not_exist_is_not_a_repository() {
        // A missing working directory makes the spawn fail, which is the "cannot start" verdict.
        assert_eq!(inside_work_tree(Path::new("/nonexistent-vis-subtree-dir")), Repository::Unavailable);
    }
}
