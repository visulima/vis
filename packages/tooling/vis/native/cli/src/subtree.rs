//! What `vis import` and `vis split` share of `src/util/git/subtree.ts`: the check that the workspace root is inside a git
//! working tree (`assertGitRepo`).
//!
//! The handler runs `git rev-parse --is-inside-work-tree` in the root and refuses unless it exits 0 and prints `true`. The
//! command only reads, so the binary runs the very same command in the same directory with the same environment and reaches
//! the same verdict, a repository git refuses to open (a directory owned by someone else) included. A `git` that cannot be
//! started is a plain `Error` in Node (`Failed to spawn git ...`, with a stack), not a user mistake, so that verdict is the
//! caller's to hand over.

use std::path::Path;
use std::process::{Command, Stdio};

/// What `git rev-parse --is-inside-work-tree` said.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Repository {
    /// It exited 0 and printed `true`.
    Inside,
    /// Anything else the handler reads as "not a git repository": a non-zero exit (or a signal), or output other than `true`.
    Outside,
    /// `git` could not be started, which Node reports as an error of its own.
    Unavailable,
}

/// Runs the check of `assertGitRepo` in `cwd`.
pub(crate) fn inside_work_tree(cwd: &Path) -> Repository {
    let output = match Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        Ok(output) => output,
        Err(_) => return Repository::Unavailable,
    };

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
