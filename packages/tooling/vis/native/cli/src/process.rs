//! Handing a run to the Node CLI, and the facts about the Node process the native commands share.

use std::env;
use std::ffi::{OsStr, OsString};
use std::process::{exit, Command, ExitStatus};

use crate::error::WrapperError;

/// `EX_SOFTWARE` from sysexits.h — the quiet "the binary declined this run" status the parity tests read.
const EX_SOFTWARE: i32 = 70;

/// Set to `1` by the parity tests: a run that cannot be handed to Node then ends silently with [`EX_SOFTWARE`], so a
/// declined invocation is told apart from a native answer. Nobody else sets it.
const PARITY_DECLINE: &str = "VIS_PARITY_DECLINE";

/// The Node executable the launcher named in `VIS_NODE`, or `node` from `PATH` when it is unset or empty (a binary run
/// directly, without the launcher).
pub(crate) fn node_program() -> OsString {
    node_program_from(env::var_os("VIS_NODE"))
}

fn node_program_from(value: Option<OsString>) -> OsString {
    value.filter(|value| !value.is_empty()).unwrap_or_else(|| OsString::from("node"))
}

/// [`delegate`], after naming the gate that declined the run on stderr when `VIS_DEBUG_DECLINE` is set (to
/// anything but `0` or the empty string). Nothing is printed otherwise, so the delegated run's stderr stays
/// Node's alone.
pub(crate) fn delegate_because<S: AsRef<OsStr>>(reason: &str, args: &[S]) -> ! {
    if env::var_os("VIS_DEBUG_DECLINE").is_some_and(|value| !value.is_empty() && value != "0") {
        eprintln!("vis: handing the run to Node: {reason}");
    }

    delegate(args)
}

/// Hand the full argv off to the Node CLI, inheriting stdio and forwarding the
/// child's exit status. Never returns.
pub(crate) fn delegate<S: AsRef<OsStr>>(args: &[S]) -> ! {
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
