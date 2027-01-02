//! The process groups of the tasks a live view started, so that no way out of the view leaves one behind.
//!
//! A task on a pty is a session leader: its process group has the pid of the command it was started as. The scheduler
//! records the group when the task starts ([`register`]) and forgets it when the task has ended ([`unregister`]); a
//! signal handler or the panic hook that ends the process calls [`terminate_all`] first (as [`terminate`] and [`finish`]), which asks every recorded
//! group to stop (SIGTERM, as Node's handler does with each task's kill closure) and, unlike Node's, makes sure of it: a
//! group that is still there after a grace period gets SIGKILL. Everything `terminate_all` does is async-signal-safe
//! (atomics, `kill`, `nanosleep`).
//!
//! Once `terminate_all` has started, [`register`] refuses: a task that was being started while the sweep ran is killed
//! by whoever registers it, so the window between "spawned" and "recorded" does not let a group live on. (A group that
//! is spawned and never recorded dies with its pty anyway: the terminal's controlling process gets SIGHUP when the master
//! closes at exit.)

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

/// The most groups recorded at once. A run answers fewer than 1000 tasks.
const CAPACITY: usize = 1024;

/// How long a group is given to stop after SIGTERM, and how often it is looked at meanwhile.
const GRACE_MS: u32 = 1500;
const STEP_MS: u32 = 10;

static GROUPS: [AtomicI32; CAPACITY] = [const { AtomicI32::new(0) }; CAPACITY];
static TERMINATING: AtomicBool = AtomicBool::new(false);

/// Records the process group `pid` (a pty child leads its own). `false` when the sweep has started: the caller must
/// kill the group itself ([`kill_group`]).
pub fn register(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else { return false };

    if pid <= 1 || TERMINATING.load(Ordering::Acquire) {
        return false;
    }

    for slot in &GROUPS {
        if slot.compare_exchange(0, pid, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            // The sweep may have begun between the check above and the store: it would have missed this slot.
            return !TERMINATING.load(Ordering::Acquire) || {
                slot.store(0, Ordering::Release);

                false
            };
        }
    }

    false
}

/// Forgets the group `pid`, once its task has ended (and been reaped, so the number can mean nothing else).
pub fn unregister(pid: u32) {
    let Ok(pid) = i32::try_from(pid) else { return };

    for slot in &GROUPS {
        if slot.compare_exchange(pid, 0, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            return;
        }
    }
}

/// Whether any group is recorded.
pub fn any() -> bool {
    GROUPS.iter().any(|slot| slot.load(Ordering::Acquire) != 0)
}

/// Sends SIGKILL to a group that must not live (a task whose start raced the sweep).
pub fn kill_group(pid: u32) {
    if let Ok(pid) = i32::try_from(pid) {
        if pid > 1 {
            // SAFETY: `kill` with a negative pid signals the group; async-signal-safe.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
    }
}

/// Milliseconds on the monotonic clock.
fn now_ms() -> u64 {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };

    // SAFETY: a valid `timespec` to fill; `clock_gettime` is async-signal-safe.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };

    (time.tv_sec as u64) * 1000 + (time.tv_nsec as u64) / 1_000_000
}

fn sleep_ms(millis: u32) {
    let time = libc::timespec { tv_sec: 0, tv_nsec: (i64::from(millis) * 1_000_000) as libc::c_long };

    // SAFETY: a valid `timespec`; an interrupted sleep just ends early. Async-signal-safe.
    unsafe { libc::nanosleep(&time, std::ptr::null_mut()) };
}

/// Whether the group is still there: `kill(-pgid, 0)` finds a member (a zombie counts until it is reaped, which the
/// task's own waiter thread does while this waits).
fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks; async-signal-safe.
    unsafe { libc::kill(-pid, 0) == 0 }
}

/// The groups [`terminate`] asked to stop, so that [`finish`] looks at the same ones: a task that has ended is forgotten
/// by [`unregister`] as soon as its leader is gone, and members of its group may still be alive.
pub struct Sweep {
    groups: [i32; CAPACITY],
}

/// Begins the sweep: [`register`] refuses from now on, and every recorded group gets SIGTERM (and is remembered). Safe to call
/// from a signal handler, and more than once.
pub fn terminate() -> Sweep {
    sweep(true)
}

/// Begins a sweep like [`terminate`] but sends nothing: the groups are remembered and no new one is recorded, for a caller that has
/// asked the tasks to stop itself and only wants [`finish`] to make sure of it (a second SIGTERM can count as "force quit" to a server).
pub fn hold() -> Sweep {
    sweep(false)
}

fn sweep(signal: bool) -> Sweep {
    TERMINATING.store(true, Ordering::SeqCst);

    let mut groups = [0_i32; CAPACITY];

    for (index, slot) in GROUPS.iter().enumerate() {
        let pid = slot.load(Ordering::SeqCst);

        if pid > 1 {
            groups[index] = pid;

            if signal {
                // SAFETY: as in `kill_group`.
                unsafe { libc::kill(-pid, libc::SIGTERM) };
            }
        }
    }

    Sweep { groups }
}

/// Ends the sweep: waits for the groups to be gone for up to the grace period, and sends SIGKILL to the ones that are not.
pub fn finish(sweep: &Sweep) {
    if sweep.groups.iter().all(|&pid| pid <= 1) {
        return;
    }

    // The grace is measured on the clock: a sleep that takes longer than asked (as they do on a loaded macOS runner) must not
    // stretch it.
    let deadline = now_ms() + u64::from(GRACE_MS);

    while now_ms() < deadline {
        if !sweep.groups.iter().any(|&pid| pid > 1 && alive(pid)) {
            return;
        }

        sleep_ms(STEP_MS);
    }

    for &pid in &sweep.groups {
        if pid > 1 && alive(pid) {
            // SAFETY: as above.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
    }
}

/// Stops every recorded group: SIGTERM at once, then SIGKILL for the ones still there after the grace period.
pub fn terminate_all() {
    finish(&terminate());
}

#[cfg(test)]
fn reset() {
    TERMINATING.store(false, Ordering::Release);

    for slot in &GROUPS {
        slot.store(0, Ordering::Release);
    }
}

/// The handlers that keep the groups from outliving the process once the view is gone but tasks still run (the tail of a
/// run whose view was closed with `q` or Ctrl-C): SIGHUP and SIGQUIT sweep the groups and then take their default action
/// (SIGINT and SIGTERM abort the run instead, as Node's runner does: see `run/live`). Dropping the guard puts the old handlers back.
pub struct SweepOnSignal {
    old: [libc::sigaction; 2],
}

const SIGNALS: [libc::c_int; 2] = [libc::SIGHUP, libc::SIGQUIT];

extern "C" fn sweep_then_die(signal: libc::c_int) {
    terminate_all();

    // SAFETY: both are async-signal-safe; the default disposition ends the process once the handler returns.
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

impl SweepOnSignal {
    pub fn install() -> SweepOnSignal {
        // SAFETY: plain-data `sigaction`s, zeroed and filled; the old ones are kept to be put back.
        unsafe {
            let mut old: [libc::sigaction; 2] = std::mem::zeroed();

            for (index, signal) in SIGNALS.into_iter().enumerate() {
                let mut previous: libc::sigaction = std::mem::zeroed();

                // A signal that is ignored on purpose (`nohup`) stays ignored.
                if libc::sigaction(signal, std::ptr::null(), &mut previous) == 0
                    && previous.sa_sigaction == libc::SIG_IGN
                {
                    old[index] = previous;

                    continue;
                }

                let mut new: libc::sigaction = std::mem::zeroed();

                new.sa_sigaction = sweep_then_die as extern "C" fn(libc::c_int) as usize;
                libc::sigemptyset(&mut new.sa_mask);
                libc::sigaction(signal, &new, &mut old[index]);
            }

            SweepOnSignal { old }
        }
    }
}

impl Drop for SweepOnSignal {
    fn drop(&mut self) {
        for (index, signal) in SIGNALS.into_iter().enumerate() {
            // SAFETY: puts back what `install` replaced (or what it found ignored).
            unsafe { libc::sigaction(signal, &self.old[index], std::ptr::null_mut()) };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};
    use std::sync::Mutex;

    use super::*;

    /// The registry is process-wide: the tests that use it run one at a time.
    static SERIAL: Mutex<()> = Mutex::new(());

    fn lead_a_group(script: &str) -> std::process::Child {
        use std::os::unix::process::CommandExt;

        let mut command = Command::new("/bin/sh");

        command.args(["-c", script]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());

        // SAFETY: `setsid` in the child between fork and exec, as a pty child is its own session leader.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();

                Ok(())
            });
        }

        command.spawn().expect("sh starts")
    }

    #[test]
    fn a_group_is_stopped_with_its_children_and_a_late_registration_is_refused() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

        reset();

        let mut leader = lead_a_group("sleep 30 & sleep 30 & wait");
        let pid = leader.id();

        assert!(register(pid));
        assert!(any());

        // The waiter thread of a task reaps it as it ends; a zombie would count as alive.
        let waiter = std::thread::spawn(move || leader.wait());

        terminate_all();

        let status = waiter.join().expect("joined").expect("reaped");

        assert!(!status.success());
        assert!(!alive(i32::try_from(pid).expect("pid")), "no member of the group is left");
        assert!(!register(pid), "the sweep has begun");
        unregister(pid);
        reset();
    }

    #[test]
    fn a_group_that_ignores_sigterm_is_killed_after_the_grace_period() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

        reset();

        let mut leader = lead_a_group("trap '' TERM; while :; do sleep 1; done");
        let pid = leader.id();

        // Let the shell install its trap.
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(register(pid));

        let began = std::time::Instant::now();
        let waiter = std::thread::spawn(move || leader.wait());

        terminate_all();

        let status = waiter.join().expect("joined").expect("reaped");

        assert!(std::os::unix::process::ExitStatusExt::signal(&status) == Some(libc::SIGKILL));
        assert!(began.elapsed() >= std::time::Duration::from_millis(u64::from(GRACE_MS)));
        reset();
    }

    #[test]
    fn a_held_sweep_sends_nothing_refuses_late_registrations_and_still_ends_what_ignores_the_stop() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

        reset();

        // A task that treats a second SIGTERM as "quit now" must get one signal only: the caller's own.
        let mut leader = lead_a_group("trap '' TERM; while :; do sleep 1; done");
        let pid = leader.id();

        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(register(pid));

        let waiter = std::thread::spawn(move || leader.wait());
        let sweep = hold();

        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(alive(i32::try_from(pid).expect("pid")), "holding signals nothing");
        assert!(!register(pid + 1), "the sweep has begun");

        finish(&sweep);

        let status = waiter.join().expect("joined").expect("reaped");

        assert!(std::os::unix::process::ExitStatusExt::signal(&status) == Some(libc::SIGKILL));
        reset();
    }

    #[test]
    fn nothing_registered_is_nothing_to_wait_for() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

        reset();

        let began = std::time::Instant::now();

        terminate_all();

        assert!(began.elapsed() < std::time::Duration::from_millis(100));
        reset();
    }

    #[test]
    fn a_member_of_a_group_whose_leader_is_gone_and_whose_slot_is_cleared_is_still_stopped() {
        let _serial = SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

        reset();

        // The shell leaves a background process that ignores SIGTERM and exits itself.
        let ready = std::env::temp_dir().join(format!("vis-children-ready-{}", std::process::id()));
        let _ = std::fs::remove_file(&ready);

        let mut leader = lead_a_group(&format!(
            "(trap '' TERM; echo ready > '{}'; while :; do sleep 1; done) & wait",
            ready.display()
        ));
        let pid = leader.id();

        // The member has to be there, and ignoring SIGTERM, before the sweep begins.
        for _ in 0..100 {
            if ready.exists() {
                break;
            }

            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        assert!(ready.exists(), "the member started");

        assert!(register(pid));

        let waiter = std::thread::spawn(move || leader.wait());

        // Terminate first, as a handler does, and let the task end and be forgotten meanwhile.
        let sweep = terminate();

        waiter.join().expect("joined").expect("reaped");
        unregister(pid);
        assert!(alive(i32::try_from(pid).expect("pid")), "a member of the group is still there");
        finish(&sweep);

        // SIGKILL is delivered at once; the process is gone when its parent (init, by now) has collected it.
        for _ in 0..100 {
            if !alive(i32::try_from(pid).expect("pid")) {
                break;
            }

            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        assert!(!alive(i32::try_from(pid).expect("pid")), "SIGKILL reached it");
        let _ = std::fs::remove_file(&ready);
        reset();
    }
}
