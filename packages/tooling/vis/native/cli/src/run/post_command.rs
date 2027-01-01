//! What follows a `vis run` that the live view drew on a terminal: the notices Node prints after a command (an upgrade
//! notice, a tip, the sponsor line, the MCP promo) and the state files that rate-limit them.
//!
//! The binary prints them itself (`notices/`): it reads the same state files as Node, prints in Node's order with Node's
//! bytes, and writes the files the way Node does. Only what it does not reproduce is left to Node: a state file of
//! another shape, a version it cannot compare, an AI CLI config it cannot read, a registry query that would go through
//! a proxy. It then starts the Node CLI's internal entry (`vis __post-command <status> run ...`, `src/bin.ts`), which
//! runs the code of Node's own `afterCommand` and nothing else, and prints nothing natively before it.
//!
//! **When.** After the terminal is given back, the exit summary is printed, the tasks that were waiting are done and the
//! signal handlers of the run are released (see [`finish`]); never after a signal ended the run (Node's handler exits
//! without the step), a terminal that broke, or a panic. A run that Node answers has its own `afterCommand`.
//!
//! **What it never does.** It does not change the run's exit status: a step that cannot start, fails, hangs past
//! [`LIMIT`] or prints a stack is left alone and the process ends with the run's own status. Nothing waits for the
//! network: a stale upgrade cache is refreshed by a process the run starts and does not wait for, which ends itself
//! within seconds. When Node's entry is started it is waited for, killed at the limit and reaped; a SIGINT, SIGTERM,
//! SIGHUP or SIGQUIT that arrives during the step stops what it started and then ends this process by that signal, as
//! it ends Node's own process at that point (the shell sees an interrupted command and `vis run build && deploy` does
//! not deploy).
//!
//! **`VIS_CLI_TEST`** is Node's switch for printing none of the four, and the step honours it: nothing is printed,
//! written or started. `VIS_PARITY_NOTICES=1` (set by the parity tests, which have to reach a terminal run through the
//! route that still needs `VIS_CLI_TEST`) makes the step behave as if `VIS_CLI_TEST` were unset, also for the entry it
//! starts.

use std::env;
use std::ffi::{OsStr, OsString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::process::{exit, Child, Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::miss;
use super::notices::{self, Plan};
use crate::vis_config::LiveSettings;

/// How long Node's entry may take (a registry query of 500 ms and the start of Node are inside it) before it is stopped.
const LIMIT: Duration = Duration::from_millis(3000);

/// How often the wait looks at the entry and at the signal flag.
const POLL: Duration = Duration::from_millis(5);

/// What the run leaves for the step after it.
struct Armed {
    /// `process.argv.slice(2)` of the Node run: `run <target> [flags]`.
    args: Vec<String>,
    /// The literal config says `sponsor: { enabled: false }`.
    sponsor_off: bool,
    /// The literal config says `mcpPromote: { enabled: false }`.
    mcp_promote_off: bool,
}

static ARMED: OnceLock<Armed> = OnceLock::new();

/// Remembers what the step after this terminal run needs. No effect: a run that is handed to Node afterwards never
/// reaches [`finish`].
pub(super) fn arm(args: &[String], live: &LiveSettings) {
    let _ =
        ARMED.set(Armed { args: args.to_vec(), sponsor_off: live.sponsor_off, mcp_promote_off: live.mcp_promote_off });
}

/// Ends the process with `status`, the run's own, after the step that follows a terminal run.
pub(super) fn finish(status: i32) -> ! {
    // A signal that reached the run's tail ended the run as Node's handler does: with nothing after it.
    if let Some(armed) = ARMED.get().filter(|_| miss::signal_counts() == (0, 0)) {
        step(armed, status);
    }

    exit(status)
}

/// `VIS_PARITY_NOTICES=1`: see the module's documentation.
fn parity_notices() -> bool {
    env::var_os("VIS_PARITY_NOTICES").is_some_and(|value| value == "1")
}

/// Whether Node prints none of the four notices because of `VIS_CLI_TEST`.
fn silenced_by_test_switch() -> bool {
    !parity_notices() && env::var_os("VIS_CLI_TEST").is_some_and(|value| !value.is_empty())
}

/// The whole step: the notices, natively when it can, otherwise through Node's entry.
fn step(armed: &Armed, status: i32) {
    if silenced_by_test_switch() {
        return;
    }

    catch_signals();

    let run = notices::Run {
        args: &armed.args,
        sponsor_off: armed.sponsor_off,
        mcp_promote_off: armed.mcp_promote_off,
        success: status == 0,
    };

    // A panic in the notices is no reason to change the status or to write a message over the prompt.
    std::panic::set_hook(Box::new(|_| {}));

    let plan = catch_unwind(AssertUnwindSafe(|| notices::plan(&run))).unwrap_or(Plan::NeedsNode);

    match plan {
        Plan::Native { notices, directory, refresh } => {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                notices::execute(notices, &directory, refresh, &|| SIGNALLED.load(Ordering::SeqCst) != 0);
            }));
            end_on_signal();
        }
        Plan::NeedsNode => hand_off(armed, status),
    }
}

/// The first SIGINT, SIGTERM, SIGHUP or SIGQUIT that arrived while the entry runs, 0 before any.
static SIGNALLED: AtomicI32 = AtomicI32::new(0);

extern "C" fn note_signal(signal: libc::c_int) {
    let _ = SIGNALLED.compare_exchange(0, signal, Ordering::SeqCst, Ordering::SeqCst);
}

const SIGNALS: [libc::c_int; 4] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT];

/// Takes the four signals (a flag is all the handler does) and leaves one that was ignored on purpose (`nohup`, a
/// shell running a job in the background) ignored. Without `SA_RESTART`, so that a wait that a signal interrupts ends.
fn catch_signals() {
    for signal in SIGNALS {
        // SAFETY: a zeroed `sigaction` with an empty mask is valid; the handler only stores to an atomic.
        unsafe {
            let mut previous: libc::sigaction = std::mem::zeroed();

            if libc::sigaction(signal, std::ptr::null(), &raw mut previous) == 0
                && previous.sa_sigaction == libc::SIG_IGN
            {
                continue;
            }

            let mut action: libc::sigaction = std::mem::zeroed();

            action.sa_sigaction = note_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
            libc::sigemptyset(&raw mut action.sa_mask);
            libc::sigaction(signal, &raw const action, std::ptr::null_mut());
        }
    }
}

/// Starts the entry: `<node> <entry> __post-command <status> <the run's arguments>`, with no input, in this process's
/// group (a terminal's Ctrl-C reaches it too).
fn spawn(armed: &Armed, status: i32) -> Option<Child> {
    start(&crate::process::node_program(), env::var_os("VIS_FALLBACK_ENTRY")?, armed, status)
}

fn start(node: &OsStr, entry: OsString, armed: &Armed, status: i32) -> Option<Child> {
    if entry.is_empty() {
        return None;
    }

    let mut command = Command::new(node);

    command
        .arg(entry)
        .arg("__post-command")
        .arg(status.to_string())
        .args(armed.args.iter().map(OsString::from))
        .stdin(Stdio::null());

    // The entry is Node's step, which `VIS_CLI_TEST` would silence: the test that reached this far asked for the step.
    if parity_notices() {
        command.env_remove("VIS_CLI_TEST");
    }

    command.spawn().ok()
}

/// Stops the entry for good: killed, and reaped so that nothing is left behind.
fn put_down(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Runs the entry to its end (or to [`LIMIT`], or to a signal) and returns; a signal ends the process.
fn hand_off(armed: &Armed, status: i32) {
    if !(0..=255).contains(&status) {
        return;
    }

    catch_signals();

    // A signal before the start: nothing was begun that has to be undone.
    let Some(mut child) = (SIGNALLED.load(Ordering::SeqCst) == 0).then(|| spawn(armed, status)).flatten() else {
        end_on_signal();

        return;
    };
    let deadline = Instant::now() + LIMIT;

    while let Ok(None) = child.try_wait() {
        if SIGNALLED.load(Ordering::SeqCst) != 0 || Instant::now() >= deadline {
            put_down(&mut child);

            break;
        }

        std::thread::sleep(POLL);
    }

    end_on_signal();
}

/// Ends the process by the signal that arrived during the step, by its default action; returns when none did.
fn end_on_signal() {
    let signal = SIGNALLED.load(Ordering::SeqCst);

    if signal == 0 {
        return;
    }

    // SAFETY: the default action back, the signal unblocked, then the signal itself: the process ends as if it had
    // never handled it.
    unsafe {
        libc::signal(signal, libc::SIG_DFL);

        let mut set: libc::sigset_t = std::mem::zeroed();

        libc::sigemptyset(&raw mut set);
        libc::sigaddset(&raw mut set, signal);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &raw const set, std::ptr::null_mut());
        libc::raise(signal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_that_cannot_be_started_is_no_error() {
        let dir = env::temp_dir().join(format!("vis-post-command-{}-no-start", std::process::id()));

        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let entry = dir.join("entry.js");
        let armed = Armed { args: vec!["run".into(), "build".into()], sponsor_off: false, mcp_promote_off: false };

        std::fs::write(&entry, "").unwrap();

        // No Node to run, and no entry to run it with: nothing starts and nothing is said.
        assert!(start(dir.join("no-such-node").as_os_str(), entry.clone().into_os_string(), &armed, 0).is_none());
        assert!(start(OsStr::new("node"), OsString::new(), &armed, 0).is_none());
    }
}
