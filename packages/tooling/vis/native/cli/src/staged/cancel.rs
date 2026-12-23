//! Cancelling a run (`src/staged/tasks/process-group.ts` and the signal handling of `src/staged/index.ts`).
//!
//! Every task runs in a process group of its own, so a cancel reaches what the task started (a package-manager wrapper,
//! `sh -c`, the workers of a type checker) and not only the direct child. A descendant that calls `setsid` or `setpgid`
//! itself leaves the group and is out of reach, as in Node.
//!
//! The groups are tracked from the spawn of a task until its leader has closed with nothing left in the group, so a
//! leader that exits while a grandchild keeps running stays tracked and can still be ended before the working tree is
//! rolled back. Every way out of a run that did not succeed ends them: a signal, a failed task, an error, a rollback.
//!
//! The first SIGINT, SIGTERM or SIGHUP is only recorded here; the run notices it where it can print and act (between
//! two polls of the running task), prints Node's warning, sends the signal to every group (Node forwards what the
//! terminal would have delivered), and goes through its usual failure path with the groups dead before it rolls
//! anything back. The second one ends the groups with SIGKILL from the handler itself, so that nothing may outlive the
//! process even while it waits for `git`, and then takes the signal's default action.

use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// How long a group gets between the polite signal and SIGKILL.
const GRACE: Duration = Duration::from_secs(2);

/// How long to wait for a group that was just sent SIGKILL to disappear from the process table.
const SETTLE: Duration = Duration::from_millis(250);

/// How often a group is looked at while it is being ended.
const POLL: Duration = Duration::from_millis(25);

/// The signals that cancel a run. SIGHUP is the terminal closing under a running commit.
const CANCELLING: [libc::c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];

/// The groups that exist, by the pid of their leader (0 is a free slot). A fixed table of atomics, so the handler of
/// the second signal can end them without taking a lock.
const SLOTS: usize = 256;
static GROUPS: [AtomicI32; SLOTS] = [const { AtomicI32::new(0) }; SLOTS];

/// The first cancelling signal received since [`install`], 0 before any.
static FIRST: AtomicI32 = AtomicI32::new(0);

/// How many cancelling signals were received.
static RECEIVED: AtomicU32 = AtomicU32::new(0);

/// `SIGKILL` to every tracked group. Async-signal-safe: atomics and `killpg` only.
fn kill_all_now() {
    for slot in &GROUPS {
        let group = slot.load(Ordering::SeqCst);

        if group > 0 {
            // SAFETY: `killpg` takes plain integers.
            unsafe { libc::killpg(group, libc::SIGKILL) };
        }
    }
}

extern "C" fn on_signal(signal: libc::c_int) {
    // The signal is stored before it is counted, so a reader that sees one has its number.
    let _ = FIRST.compare_exchange(0, signal, Ordering::SeqCst, Ordering::SeqCst);

    if RECEIVED.fetch_add(1, Ordering::SeqCst) == 0 {
        return;
    }

    // Second signal: nothing may outlive the process, and there is no time for a grace period.
    kill_all_now();

    // SAFETY: `signal` and `raise` are safe in a signal handler; the signal is blocked until this handler returns, and
    // then ends the process with its default action.
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

fn set_handlers(handler: libc::sighandler_t) -> bool {
    CANCELLING.into_iter().all(|signal| {
        // SAFETY: a zeroed `sigaction` with an empty mask is a valid value; `handler` is `SIG_DFL` or a function that
        // only makes calls that are safe in a signal handler.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();

            action.sa_sigaction = handler;
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&raw mut action.sa_mask);

            libc::sigaction(signal, &raw const action, std::ptr::null_mut()) == 0
        }
    })
}

/// Takes SIGINT, SIGTERM and SIGHUP over from their default action. False when the system refuses.
pub(super) fn install() -> bool {
    set_handlers(on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t)
}

/// Gives the three signals their default action back: from here a signal ends the process, as it does in Node once the
/// listeners are removed.
pub(super) fn release() {
    set_handlers(libc::SIG_DFL);
}

/// The first cancelling signal received, if any.
pub(super) fn received() -> Option<libc::c_int> {
    Some(FIRST.load(Ordering::SeqCst)).filter(|signal| *signal != 0)
}

fn send(group: i32, signal: libc::c_int) -> bool {
    // SAFETY: `killpg` takes plain integers.
    unsafe { libc::killpg(group, signal) == 0 }
}

/// True while the group still has a member (a zombie that nobody reaped yet counts as one).
pub(super) fn group_exists(group: i32) -> bool {
    send(group, 0)
}

fn tracked() -> Vec<i32> {
    GROUPS.iter().map(|slot| slot.load(Ordering::SeqCst)).filter(|group| *group > 0).collect()
}

/// Stops tracking `group`.
pub(super) fn untrack(group: i32) {
    for slot in &GROUPS {
        let _ = slot.compare_exchange(group, 0, Ordering::SeqCst, Ordering::SeqCst);
    }
}

/// Starts tracking the group `group` leads. The table holds hundreds of groups; when it is full, the groups that
/// outlived their task are ended to make room, which only a run whose tasks leave that many daemons behind sees.
pub(super) fn track(group: i32) {
    loop {
        for slot in &GROUPS {
            if slot.compare_exchange(0, group, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                return;
            }
        }

        for earlier in tracked() {
            if !group_exists(earlier) {
                untrack(earlier);
            }
        }

        if tracked().len() >= SLOTS {
            terminate_all(libc::SIGTERM, &mut || {});
        }
    }
}

/// Called once the leader has closed and its output is read: stops tracking a group that is empty, keeps one that
/// still has members, so that a failed run can still end it before it rolls anything back.
pub(super) fn settle(group: i32) {
    if !group_exists(group) {
        untrack(group);
    }
}

/// Forgets every group without signalling any of them: the run succeeded, and what its tasks left behind is theirs.
pub(super) fn forget() {
    for slot in &GROUPS {
        slot.store(0, Ordering::SeqCst);
    }
}

/// Waits until none of `groups` has a member, at most `timeout`; the ones that are still there.
fn wait_until_gone(mut groups: Vec<i32>, timeout: Duration, reap: &mut dyn FnMut()) -> Vec<i32> {
    let deadline = Instant::now() + timeout;

    loop {
        reap();
        groups.retain(|group| group_exists(*group));

        if groups.is_empty() || Instant::now() >= deadline {
            return groups;
        }

        sleep(POLL);
    }
}

/// Sends `signal` to every tracked group, then SIGKILL to the ones that are still there once the grace period is over.
/// Returns when they are gone. `reap` is called while it waits, for a leader that is a child of this process: a
/// zombie that nobody reaps keeps its group alive.
pub(super) fn terminate_all(signal: libc::c_int, reap: &mut dyn FnMut()) {
    let all = tracked();
    // ESRCH: the group is empty. EPERM: only zombies are left. Either way there is nothing to signal.
    let live: Vec<i32> = all.iter().copied().filter(|group| send(*group, signal)).collect();
    let mut remaining = live.clone();

    if signal != libc::SIGKILL {
        remaining = wait_until_gone(remaining, GRACE, reap);

        for group in &remaining {
            send(*group, libc::SIGKILL);
        }
    } else {
        reap();
    }

    // A killed process counts as gone once it is reaped, which takes a moment. Do not wait for a zombie nobody reaps.
    if !remaining.is_empty() || signal == libc::SIGKILL {
        wait_until_gone(live, SETTLE, reap);
    }

    for group in all {
        untrack(group);
    }
}

/// Ends whatever a task left running. Before anything rolls the working tree back, and for good on a failed run.
pub(super) fn stop_groups(signal: libc::c_int) {
    terminate_all(signal, &mut || {});
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::Mutex;

    use super::*;

    /// The table is the process's: the tests that fill it take turns.
    static TABLE: Mutex<()> = Mutex::new(());

    /// A leader that starts a grandchild in its own group, and prints the grandchild's pid.
    fn spawn_tree(script: &str) -> (Child, i32, i32) {
        let mut child =
            Command::new("sh").args(["-c", script]).stdout(Stdio::piped()).process_group(0).spawn().unwrap();
        let mut line = String::new();

        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();

        let group = i32::try_from(child.id()).unwrap();
        let grandchild = line.trim().parse().unwrap();

        (child, group, grandchild)
    }

    fn alive(pid: i32) -> bool {
        // SAFETY: `kill` takes plain integers.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    fn gone(pid: i32) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);

        while alive(pid) && Instant::now() < deadline {
            sleep(Duration::from_millis(10));
        }

        !alive(pid)
    }

    #[test]
    fn a_grandchild_dies_with_the_group_it_started_in() {
        let _turn = TABLE.lock().unwrap();
        let (mut leader, group, grandchild) = spawn_tree("sleep 60 & echo $!; wait");

        track(group);
        terminate_all(libc::SIGTERM, &mut || {
            let _ = leader.try_wait();
        });

        assert!(!group_exists(group));
        assert!(gone(grandchild));
        assert!(tracked().is_empty());
    }

    #[test]
    fn a_group_that_ignores_the_polite_signal_is_killed_after_the_grace_period() {
        let _turn = TABLE.lock().unwrap();
        // The ignored disposition is inherited by `sleep`, so only SIGKILL ends the tree.
        let (mut leader, group, grandchild) = spawn_tree("trap '' TERM; sleep 60 & echo $!; wait");
        let started = Instant::now();

        track(group);
        terminate_all(libc::SIGTERM, &mut || {
            let _ = leader.try_wait();
        });

        assert!(started.elapsed() >= GRACE);
        assert!(!group_exists(group));
        assert!(gone(grandchild));
    }

    #[test]
    fn a_group_whose_leader_left_is_still_found_and_ended() {
        let _turn = TABLE.lock().unwrap();
        // The leader exits at once; the grandchild keeps the group alive.
        let (mut leader, group, grandchild) = spawn_tree("sleep 60 & echo $!");

        track(group);
        let _ = leader.wait();
        settle(group);

        assert_eq!(tracked(), [group]);

        stop_groups(libc::SIGTERM);

        assert!(gone(grandchild));
        assert!(tracked().is_empty());
    }

    #[test]
    fn a_settled_group_with_no_member_is_forgotten() {
        let _turn = TABLE.lock().unwrap();
        let (mut leader, group, _) = spawn_tree("sleep 60 & echo $!; kill $!");

        track(group);
        let _ = leader.wait();

        // The killed grandchild is reaped by whoever adopted it, which takes a moment.
        let deadline = Instant::now() + Duration::from_secs(2);

        while group_exists(group) && Instant::now() < deadline {
            sleep(Duration::from_millis(10));
        }

        settle(group);

        assert!(tracked().is_empty());
    }

    #[test]
    fn the_second_signal_ends_every_group_at_once() {
        let _turn = TABLE.lock().unwrap();
        let (mut leader, group, grandchild) = spawn_tree("trap '' TERM; sleep 60 & echo $!; wait");

        track(group);
        kill_all_now();
        let _ = leader.wait();

        assert!(gone(grandchild));

        untrack(group);
    }

    #[test]
    fn a_full_table_makes_room_by_ending_the_groups_that_outlived_their_tasks() {
        let _turn = TABLE.lock().unwrap();
        let (mut leader, group, grandchild) = spawn_tree("sleep 60 & echo $!");

        let _ = leader.wait();

        // Fake leaders: pids that name no group, which `track` finds dead and drops, plus one real survivor.
        for (index, slot) in GROUPS.iter().enumerate() {
            slot.store(i32::try_from(4_000_000 + index).unwrap(), Ordering::SeqCst);
        }

        GROUPS[7].store(group, Ordering::SeqCst);
        track(1_000_000);

        assert!(tracked().contains(&1_000_000));
        assert!(tracked().contains(&group), "a live group is not dropped while a dead one can make room");
        assert_eq!(tracked().len(), 2);

        stop_groups(libc::SIGTERM);

        assert!(gone(grandchild));
        forget();
    }
}
