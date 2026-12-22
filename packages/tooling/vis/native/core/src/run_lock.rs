//! The per-worktree run lock of `vis staged`.
//!
//! Two `vis staged` runs in one worktree would both back up, hide the unstaged hunks and restore, each undoing the
//! other's work. An exclusive OS file lock on `<git-dir>/vis-staged.lock` keeps them apart. The kernel drops the lock
//! when the holder exits, however it exits, so a crash leaves nothing stale behind: the lock file itself stays, empty,
//! and is of no consequence without the lock on it.
//!
//! The native CLI and the Node addon call the same functions, so both lock the same way. `std` opens the file with
//! close-on-exec on unix (and without handle inheritance on Windows), so the tasks of a run, which start after the lock
//! is taken, do not hold it.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// The file inside the git directory that carries the lock.
pub const LOCK_FILE: &str = "vis-staged.lock";

/// How long a run waits for another that is about to end before it gives up.
pub const WAIT: Duration = Duration::from_millis(500);

const POLL: Duration = Duration::from_millis(20);

/// The outcome of asking for the lock.
#[derive(Debug)]
pub enum Attempt {
    /// The lock is held for as long as the file lives.
    Acquired(File),
    /// Another run holds it.
    Busy,
    /// The file or the file system cannot lock (no OS locks, a read-only git directory, …). The reason is the error text.
    Unsupported(String),
}

/// The lock file of the git directory of a worktree.
pub fn lock_path(git_directory: &Path) -> PathBuf {
    git_directory.join(LOCK_FILE)
}

/// One try, without waiting.
pub fn try_acquire(path: &Path) -> Attempt {
    let file = match OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path) {
        Ok(file) => file,
        Err(error) => return Attempt::Unsupported(error.to_string()),
    };

    match file.try_lock() {
        Ok(()) => Attempt::Acquired(file),
        Err(TryLockError::WouldBlock) => Attempt::Busy,
        Err(TryLockError::Error(error)) => Attempt::Unsupported(error.to_string()),
    }
}

/// Tries until the lock is free or `wait` has passed, whichever comes first.
pub fn acquire(path: &Path, wait: Duration) -> Attempt {
    let start = Instant::now();

    loop {
        let attempt = try_acquire(path);

        if !matches!(attempt, Attempt::Busy) || start.elapsed() >= wait {
            return attempt;
        }

        sleep(POLL.min(wait.saturating_sub(start.elapsed())));
    }
}

/// The one-line error of a run that found the lock held.
pub fn busy_message(path: &Path) -> String {
    format!(
        "Another `vis staged` is running in this worktree (lock file {}). Wait for it to finish, then run again.",
        path.display()
    )
}

/// The one-line warning of a run that goes on without the lock.
pub fn unsupported_warning(path: &Path, reason: &str) -> String {
    format!("Cannot lock {} ({reason}); running without the run lock.", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard};

    /// The tests run one at a time: a command another test starts between `fork` and `exec` holds a copy of every
    /// descriptor of the process for that moment, which would show up here as a lock that is still held.
    static SERIAL: Mutex<()> = Mutex::new(());

    fn serial() -> MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn directory(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("vis-run-lock-{name}-{}", std::process::id()));

        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();

        path
    }

    #[test]
    fn a_second_holder_is_refused_until_the_first_lets_go() {
        let _serial = serial();
        let dir = directory("second");
        let path = lock_path(&dir);
        let Attempt::Acquired(first) = try_acquire(&path) else { panic!("the first run takes the lock") };

        assert!(matches!(try_acquire(&path), Attempt::Busy));

        drop(first);

        assert!(matches!(try_acquire(&path), Attempt::Acquired(_)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_wait_is_bounded_and_ends_early_once_the_lock_is_free() {
        let _serial = serial();
        let dir = directory("wait");
        let path = lock_path(&dir);
        let Attempt::Acquired(first) = try_acquire(&path) else { panic!("the first run takes the lock") };
        let start = Instant::now();

        assert!(matches!(acquire(&path, Duration::from_millis(120)), Attempt::Busy));
        assert!(start.elapsed() >= Duration::from_millis(120));
        assert!(start.elapsed() < Duration::from_secs(2));

        let releaser = std::thread::spawn(move || {
            sleep(Duration::from_millis(60));
            drop(first);
        });
        let waited = Instant::now();

        assert!(matches!(acquire(&path, Duration::from_secs(5)), Attempt::Acquired(_)));
        assert!(waited.elapsed() < Duration::from_secs(2));
        releaser.join().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_lock_file_that_nobody_holds_does_not_block() {
        let _serial = serial();
        let dir = directory("stale");
        let path = lock_path(&dir);

        std::fs::write(&path, "left behind by a run that was killed").unwrap();

        assert!(matches!(try_acquire(&path), Attempt::Acquired(_)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_directory_that_cannot_hold_the_file_fails_open() {
        let _serial = serial();
        let path = std::env::temp_dir().join("vis-run-lock-no-such-directory").join(LOCK_FILE);

        assert!(matches!(try_acquire(&path), Attempt::Unsupported(_)));
    }

    #[cfg(unix)]
    #[test]
    fn a_command_started_while_the_lock_is_held_does_not_keep_it_after_the_holder_lets_go() {
        let _serial = serial();
        let dir = directory("inherit");
        let path = lock_path(&dir);
        let Attempt::Acquired(first) = try_acquire(&path) else { panic!("the first run takes the lock") };
        let mut child = std::process::Command::new("sleep").arg("5").spawn().unwrap();

        drop(first);

        // A descriptor the child inherited would keep the lock held for as long as it lives.
        let free = matches!(try_acquire(&path), Attempt::Acquired(_));

        child.kill().unwrap();
        child.wait().unwrap();

        assert!(free);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_messages_name_the_file() {
        let _serial = serial();
        let path = Path::new("/repo/.git/vis-staged.lock");

        assert_eq!(
            busy_message(path),
            "Another `vis staged` is running in this worktree (lock file /repo/.git/vis-staged.lock). Wait for it to finish, then run again."
        );
        assert!(unsupported_warning(path, "Operation not supported").contains("/repo/.git/vis-staged.lock"));
    }
}
