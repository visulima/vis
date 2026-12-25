//! Putting the terminal back: raw mode, the hidden cursor and the alternate screen, on every way out of a live widget.
//!
//! A [`Session`] is the one place that knows what was changed. It is undone from three directions:
//!
//! - **Drop** (normal return, early `?`, and the unwind of a panic): raw mode off, cursor shown.
//! - **Panic hook**: the same undo, run *before* the panic message is printed, so the message is not drawn in raw mode
//!   (where `\n` does not return the carriage), not on an alternate screen that is thrown away, and a `panic = "abort"`
//!   build restores too.
//! - **Signals**: a handler for SIGINT, SIGTERM, SIGHUP and SIGQUIT (unix; the handler first stops the task groups of
//!   [`super::children`]), or a console control handler (Windows), that
//!   undoes the same state, then lets the default action end the process, so the shell still sees "killed by SIGINT".
//!   A session may ask for [`Session::exit_with_status_on_interrupt`]: SIGINT and SIGTERM then end the process with that
//!   status instead (Node's handler of the live `run` view calls `process.exit(1)`).
//!
//! The alternate screen is undone at most once: [`mark_alt_screen`] says it is on, and the first restore that finds the
//! mark set writes `ESC [ ? 1049 l` (after the bytes that end a frame cut short, see `LEAVE_ALT_SCREEN`) and clears it. A
//! second write would make a terminal restore the saved cursor again.
//!
//! Raw mode itself is crossterm's (it also holds the termios to go back to), but a signal handler may only call
//! async-signal-safe functions and crossterm keeps its copy behind a mutex. The session therefore keeps its own snapshot
//! of the terminal settings in a static the handler reads with `tcsetattr`.
//!
//! One session at a time: a second [`Session::enter`] while one is alive fails, and the caller draws plain text.

use std::io;
use std::panic;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;

use super::Stream;

/// `CSI ? 25 h`: show the cursor. Harmless when it is already shown.
const SHOW_CURSOR: &[u8] = b"\x1b[?25h";

/// What the restore writes to leave the alternate screen: `CAN` (which a terminal takes as the end of any escape sequence
/// it is in the middle of: a frame cut short by a signal can stop inside one), `SGR 0` and the end of a synchronised
/// block (so the rest of the session is not held back or coloured), then `CSI ? 1049 l` (leave the alternate screen and
/// restore the cursor saved when it was entered).
const LEAVE_ALT_SCREEN: &[u8] = b"\x18\x1b[0m\x1b[?2026l\x1b[?1049l";

static ACTIVE: AtomicBool = AtomicBool::new(false);
static HOOK: Once = Once::new();
/// A thread other than the session's panicked: the terminal was given back and the process is ending, so the thread that
/// draws must not draw again.
static PANICKED: AtomicBool = AtomicBool::new(false);
/// The thread that entered the session (the one that draws).
static OWNER: std::sync::Mutex<Option<std::thread::ThreadId>> = std::sync::Mutex::new(None);

/// A frame is being written. The panic hook waits for it to end before it gives the terminal back, and a frame that has not
/// begun by then is never written (see [`drawing`]).
static DRAWING: AtomicBool = AtomicBool::new(false);

/// Whether the process is ending because a thread of the run panicked: nothing may be drawn or written to the terminal.
pub fn panicked() -> bool {
    PANICKED.load(Ordering::SeqCst)
}

/// Held while the screen is written to.
pub struct DrawGuard;

impl Drop for DrawGuard {
    fn drop(&mut self) {
        DRAWING.store(false, Ordering::SeqCst);
    }
}

/// Says a write to the screen begins, unless a thread has panicked (then it must not). With the hook's wait for [`DRAWING`] this
/// keeps a frame from being written after the terminal was given back: either the hook sees the frame under way and waits for it,
/// or the frame sees the panic and is not written.
pub fn drawing() -> io::Result<DrawGuard> {
    DRAWING.store(true, Ordering::SeqCst);

    if PANICKED.load(Ordering::SeqCst) {
        DRAWING.store(false, Ordering::SeqCst);

        return Err(io::Error::other("a thread of the run panicked"));
    }

    Ok(DrawGuard)
}

fn is_owner_thread() -> bool {
    OWNER.try_lock().ok().and_then(|owner| *owner).is_none_or(|owner| owner == std::thread::current().id())
}

/// What a live widget changed on the terminal, and the undo for it.
pub struct Session {
    raw: bool,
}

impl Session {
    /// Starts a session on `stream`. With `raw`, the terminal is put in raw mode for the session's lifetime;
    /// either way the cursor is shown again at the end. Fails (and changes nothing) when there is no terminal
    /// to snapshot or another session is alive.
    pub fn enter(stream: Stream, raw: bool) -> io::Result<Session> {
        if ACTIVE.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "a terminal session is already active"));
        }

        install_panic_hook();

        if let Err(error) = platform::arm(stream, raw) {
            ACTIVE.store(false, Ordering::Release);

            return Err(error);
        }

        if raw {
            if let Err(error) = ratatui::crossterm::terminal::enable_raw_mode() {
                platform::disarm();
                ACTIVE.store(false, Ordering::Release);

                return Err(error);
            }
        }

        if let Ok(mut owner) = OWNER.lock() {
            *owner = Some(std::thread::current().id());
        }

        PANICKED.store(false, Ordering::SeqCst);

        Ok(Session { raw })
    }

    /// From now on SIGINT and SIGTERM (and a console Ctrl-C or close on Windows) end the process with `status` after the
    /// restore, instead of with the signal itself. SIGHUP and SIGQUIT still end it by the signal.
    pub fn exit_with_status_on_interrupt(&self, status: u8) {
        platform::set_interrupt_status(Some(status));
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.raw {
            let _ = ratatui::crossterm::terminal::disable_raw_mode();
        }

        platform::restore();
        platform::disarm();
        ACTIVE.store(false, Ordering::Release);

        if let Ok(mut owner) = OWNER.lock() {
            *owner = None;
        }
    }
}

/// Runs the restore before the panic message prints, whatever the unwinding does afterwards.
fn install_panic_hook() {
    HOOK.call_once(|| {
        let previous = panic::take_hook();

        panic::set_hook(Box::new(move |info| {
            let active = ACTIVE.load(Ordering::Acquire);
            let elsewhere = active && !is_owner_thread();

            if active {
                // The tasks are told first (a terminal that has stopped reading must not hold that up), then what draws is told
                // to stop, and the terminal is given back once they are gone.
                #[cfg(unix)]
                let sweep = super::children::terminate();

                PANICKED.store(true, Ordering::SeqCst);

                // A frame that is being written is let finish (a write of a few kilobytes, and no frame is begun after this).
                for _ in 0..400 {
                    if !DRAWING.load(Ordering::SeqCst) || is_owner_thread() {
                        break;
                    }

                    std::thread::sleep(std::time::Duration::from_millis(1));
                }

                #[cfg(unix)]
                super::children::finish(&sweep);

                platform::restore();
            }

            previous(info);

            // A panic on another thread than the one that draws (the runtime that runs the tasks, a reader of a pty) would
            // leave a view that goes on drawing on a terminal that was just given back, and the tasks stopped: end the process.
            #[cfg(unix)]
            if elsewhere {
                // SAFETY: `_exit` does not return and runs no destructors; the message has been written.
                unsafe { libc::_exit(101) };
            }

            #[cfg(not(unix))]
            let _ = elsewhere;
        }));
    });
}

/// Whether there is a terminal to ask the cursor position on and to snapshot.
pub fn controlling_terminal() -> bool {
    platform::controlling_terminal()
}

/// Tells the signal handler whether the terminal is in raw mode right now (the cursor query turns it on briefly inside a
/// session that is not raw), so that it knows whether the settings need writing back.
pub fn mark_raw(on: bool) {
    platform::mark_raw(on);
}

/// Tells the restore that the alternate screen is on (`true`, just before `ESC [ ? 1049 h` is written) or that it was left
/// by hand (`false`, once `ESC [ ? 1049 l` has been written), so that exactly one `ESC [ ? 1049 l` is ever written.
pub fn mark_alt_screen(on: bool) {
    platform::mark_alt_screen(on);
}

/// Runs `f` with the signals the session handles blocked (a signal that arrives meanwhile is delivered after): for the two
/// steps that must not be split, writing the leave of the alternate screen and saying it was written.
pub fn with_signals_blocked<T>(f: impl FnOnce() -> T) -> T {
    platform::with_signals_blocked(f)
}

/// Whether the terminal is still attached (a closed terminal window is not).
pub fn terminal_alive() -> bool {
    platform::terminal_alive()
}

/// Asks the terminal for the cursor position `(column, row)`, zero-based, through `out`, waiting `timeout`.
#[cfg(unix)]
pub fn query_cursor(out: &mut impl io::Write, timeout: std::time::Duration) -> io::Result<(u16, u16)> {
    platform::query_cursor(out, timeout)
}

#[cfg(unix)]
mod platform {
    use std::cell::UnsafeCell;
    use std::ffi::c_int;
    use std::io::{self, Write};
    use std::mem::MaybeUninit;
    use std::os::fd::RawFd;
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    use std::time::{Duration, Instant};

    use super::{Stream, LEAVE_ALT_SCREEN, SHOW_CURSOR};

    /// A static written once before it is published and read after (by a signal handler too).
    struct Cell<T>(UnsafeCell<MaybeUninit<T>>);

    // SAFETY: access is ordered by the `READY`/`INSTALLED` flags: written before the flag is set, read after.
    unsafe impl<T> Sync for Cell<T> {}

    impl<T> Cell<T> {
        const fn new() -> Self {
            Cell(UnsafeCell::new(MaybeUninit::uninit()))
        }
    }

    // SIGQUIT (Ctrl-\) ends a cooked-mode process like SIGINT does. SIGTSTP (Ctrl-Z) is not handled: a suspended spinner
    // keeps its cursor hidden until it is resumed.
    const SIGNALS: [c_int; 4] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT];

    static TERMIOS: Cell<libc::termios> = Cell::new();
    static READY: AtomicBool = AtomicBool::new(false);
    static TTY: AtomicI32 = AtomicI32::new(-1);
    static STREAM: AtomicI32 = AtomicI32::new(-1);
    static OLD: [Cell<libc::sigaction>; 4] = [Cell::new(), Cell::new(), Cell::new(), Cell::new()];
    static INSTALLED: [AtomicBool; 4] =
        [AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false)];
    /// Raw mode is on, so the terminal settings have something to be restored from. Writing them back otherwise would
    /// stop a background process (SIGTTOU) for nothing.
    static RAW: AtomicBool = AtomicBool::new(false);
    /// The alternate screen is on and has not been left yet.
    static ALT: AtomicBool = AtomicBool::new(false);
    /// The status SIGINT and SIGTERM end the process with, or a negative number for "the signal's own".
    static INTERRUPT_STATUS: AtomicI32 = AtomicI32::new(-1);
    /// A handler is running: the first signal does the restore and the sweep, a later one only waits for the end.
    static HANDLING: AtomicBool = AtomicBool::new(false);

    pub fn mark_alt_screen(on: bool) {
        ALT.store(on, Ordering::Release);
    }

    pub fn set_interrupt_status(status: Option<u8>) {
        INTERRUPT_STATUS.store(status.map_or(-1, i32::from), Ordering::Release);
    }

    fn open_tty() -> io::Result<RawFd> {
        // SAFETY: a NUL-terminated path and plain flags; the result is checked.
        let fd = unsafe { libc::open(c"/dev/tty".as_ptr(), libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC) };

        if fd < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(fd)
        }
    }

    /// A controlling terminal this process may draw on: one it can open and that this process group is in the foreground
    /// of (a background job writing terminal settings is stopped by SIGTTOU).
    pub fn controlling_terminal() -> bool {
        match open_tty() {
            Ok(fd) => {
                // SAFETY: `fd` was just opened and is closed once.
                let foreground = unsafe { libc::tcgetpgrp(fd) == libc::getpgrp() };

                // SAFETY: as above.
                unsafe { libc::close(fd) };

                foreground
            }
            Err(_) => false,
        }
    }

    pub fn mark_raw(on: bool) {
        RAW.store(on, Ordering::Release);
    }

    pub fn with_signals_blocked<T>(f: impl FnOnce() -> T) -> T {
        // SAFETY: a signal set filled and applied to this thread, and the old mask put back afterwards.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            let mut old: libc::sigset_t = std::mem::zeroed();

            libc::sigemptyset(&mut set);

            for signal in SIGNALS {
                libc::sigaddset(&mut set, signal);
            }

            libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut old);

            let result = f();

            libc::pthread_sigmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());

            result
        }
    }

    /// Whether the terminal is still there: a hung-up terminal fails `tcgetattr`.
    pub fn terminal_alive() -> bool {
        let tty = TTY.load(Ordering::Acquire);
        let mut settings = MaybeUninit::<libc::termios>::uninit();

        // SAFETY: `settings` is written by the call and not read.
        tty < 0 || unsafe { libc::tcgetattr(tty, settings.as_mut_ptr()) } == 0
    }

    /// Snapshots the terminal settings and installs the signal handlers.
    pub fn arm(stream: Stream, raw: bool) -> io::Result<()> {
        // The terminal crossterm puts in raw mode is stdin's when stdin is one, else the controlling terminal: snapshot
        // that same one.
        // SAFETY: `isatty` and `dup` on fd 0; the duplicate is owned here and closed by `disarm`.
        let tty = if unsafe { libc::isatty(0) } == 1 {
            let duplicate = unsafe { libc::dup(0) };

            if duplicate < 0 {
                return Err(io::Error::last_os_error());
            }

            duplicate
        } else {
            open_tty()?
        };
        let mut settings = MaybeUninit::<libc::termios>::uninit();

        // SAFETY: `tty` is open; `settings` is written by a successful call and only then read.
        if unsafe { libc::tcgetattr(tty, settings.as_mut_ptr()) } != 0 {
            let error = io::Error::last_os_error();

            // SAFETY: `tty` is open and closed once.
            unsafe { libc::close(tty) };

            return Err(error);
        }

        // SAFETY: no handler is installed and no other session is alive (the caller holds `ACTIVE`), so nothing
        // reads the cell until `READY` is set below.
        unsafe { (*TERMIOS.0.get()).write(settings.assume_init()) };
        TTY.store(tty, Ordering::Release);
        STREAM.store(stream.fd(), Ordering::Release);
        RAW.store(raw, Ordering::Release);
        READY.store(true, Ordering::Release);

        for (index, signal) in SIGNALS.iter().enumerate() {
            install(index, *signal);
        }

        Ok(())
    }

    fn install(index: usize, signal: c_int) {
        // SAFETY: `sigaction` is plain data, zeroed then filled; `OLD[index]` is written here only, before
        // `INSTALLED[index]` is published.
        unsafe {
            let mut old: libc::sigaction = std::mem::zeroed();

            if libc::sigaction(signal, std::ptr::null(), &mut old) != 0 || old.sa_sigaction == libc::SIG_IGN {
                // Ignored on purpose (a `nohup` run ignores SIGHUP): leave it ignored.
                return;
            }

            let mut new: libc::sigaction = std::mem::zeroed();

            new.sa_sigaction = handler as extern "C" fn(c_int) as usize;
            // While one of them is handled the others wait: a second signal (the launcher passes on what it receives, so
            // copies are usual) must not cut the sweep of the task groups short.
            libc::sigemptyset(&mut new.sa_mask);

            for other in SIGNALS {
                libc::sigaddset(&mut new.sa_mask, other);
            }

            if libc::sigaction(signal, &new, &mut old) == 0 {
                (*OLD[index].0.get()).write(old);
                INSTALLED[index].store(true, Ordering::Release);
            }
        }
    }

    /// Restores the terminal, then runs the signal's default action by re-raising it with the default disposition.
    /// Only async-signal-safe calls: `write`, `tcsetattr`, `signal`, `raise`.
    extern "C" fn handler(signal: c_int) {
        // A signal that arrives on another thread while this one is handled has nothing to add.
        if HANDLING.swap(true, Ordering::AcqRel) {
            return;
        }

        // The tasks of a live view must not outlive it: their groups are stopped before the process ends, and before the
        // terminal is written to (a terminal that has stopped reading would hold the write up for good).
        crate::tty::children::terminate_all();
        restore();

        let status = INTERRUPT_STATUS.load(Ordering::Acquire);

        if status >= 0 && (signal == libc::SIGINT || signal == libc::SIGTERM) {
            // SAFETY: `_exit` is async-signal-safe and does not run the destructors a handler must not run.
            unsafe { libc::_exit(status) };
        }

        // SAFETY: both are async-signal-safe; the default disposition ends the process once the handler returns.
        unsafe {
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
        }
    }

    /// Alternate screen left (once), cursor shown, terminal settings back. Safe to call from a signal handler and more
    /// than once.
    pub fn restore() {
        if !READY.load(Ordering::Acquire) {
            return;
        }

        let stream = STREAM.load(Ordering::Acquire);
        let tty = TTY.load(Ordering::Acquire);

        // SAFETY: `write` and `tcsetattr` are async-signal-safe; the termios cell was initialised before `READY`.
        unsafe {
            if ALT.swap(false, Ordering::AcqRel) {
                libc::write(stream, LEAVE_ALT_SCREEN.as_ptr().cast(), LEAVE_ALT_SCREEN.len());
            }

            libc::write(stream, SHOW_CURSOR.as_ptr().cast(), SHOW_CURSOR.len());

            if RAW.load(Ordering::Acquire) {
                libc::tcsetattr(tty, libc::TCSANOW, (*TERMIOS.0.get()).as_ptr());
            }
        }
    }

    pub fn disarm() {
        for (index, signal) in SIGNALS.iter().enumerate() {
            if INSTALLED[index].swap(false, Ordering::AcqRel) {
                // SAFETY: the old action was stored by `install` before the flag was set.
                unsafe { libc::sigaction(*signal, (*OLD[index].0.get()).as_ptr(), std::ptr::null_mut()) };
            }
        }

        READY.store(false, Ordering::Release);
        ALT.store(false, Ordering::Release);
        INTERRUPT_STATUS.store(-1, Ordering::Release);
        HANDLING.store(false, Ordering::Release);

        let tty = TTY.swap(-1, Ordering::AcqRel);

        if tty >= 0 {
            // SAFETY: opened by `arm`, closed once.
            unsafe { libc::close(tty) };
        }
    }

    /// `ESC [ 6 n`, then reads `ESC [ row ; column R` from the controlling terminal, ignoring other bytes.
    pub fn query_cursor(out: &mut impl Write, timeout: Duration) -> io::Result<(u16, u16)> {
        let tty = open_tty()?;
        let result = ask(tty, out, timeout);

        // SAFETY: `tty` was opened above and is closed once.
        unsafe { libc::close(tty) };

        result
    }

    fn ask(tty: RawFd, out: &mut impl Write, timeout: Duration) -> io::Result<(u16, u16)> {
        out.write_all(b"\x1b[6n")?;
        out.flush()?;

        let deadline = Instant::now() + timeout;
        let mut reply = Vec::with_capacity(16);

        loop {
            let left = deadline.saturating_duration_since(Instant::now());

            if left.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "the terminal did not report the cursor position"));
            }

            let mut poll = libc::pollfd { fd: tty, events: libc::POLLIN, revents: 0 };
            let millis = c_int::try_from(left.as_millis().max(1)).unwrap_or(c_int::MAX);

            // SAFETY: one valid `pollfd`.
            let ready = unsafe { libc::poll(&mut poll, 1, millis) };

            if ready < 0 {
                let error = io::Error::last_os_error();

                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }

                return Err(error);
            }

            if ready == 0 {
                continue;
            }

            let mut byte = 0_u8;

            // SAFETY: reads at most one byte into `byte`.
            let read = unsafe { libc::read(tty, (&mut byte as *mut u8).cast(), 1) };

            if read < 0 {
                let error = io::Error::last_os_error();

                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }

                return Err(error);
            }

            if read == 0 {
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
            }

            reply.push(byte);

            if byte == b'R' {
                if let Some(position) = super::super::backend::parse_cursor_report(&reply) {
                    return Ok(position);
                }
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::io;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};

    use windows_sys::core::BOOL;
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, GetStdHandle, SetConsoleCtrlHandler, SetConsoleMode, WriteConsoleA, STD_ERROR_HANDLE,
        STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };

    use super::{Stream, LEAVE_ALT_SCREEN, SHOW_CURSOR};

    static READY: AtomicBool = AtomicBool::new(false);
    static ALT: AtomicBool = AtomicBool::new(false);
    static INTERRUPT_STATUS: AtomicI32 = AtomicI32::new(-1);
    static INPUT_MODE: AtomicU32 = AtomicU32::new(0);
    static STREAM: AtomicU32 = AtomicU32::new(STD_OUTPUT_HANDLE);

    pub fn controlling_terminal() -> bool {
        // SAFETY: a standard handle query and a console-mode read into a local.
        unsafe {
            let handle = GetStdHandle(STD_INPUT_HANDLE);
            let mut mode = 0_u32;

            !handle.is_null() && GetConsoleMode(handle, &mut mode) != 0
        }
    }

    pub fn terminal_alive() -> bool {
        true
    }

    pub fn mark_raw(_on: bool) {}

    pub fn with_signals_blocked<T>(f: impl FnOnce() -> T) -> T {
        f()
    }

    pub fn mark_alt_screen(on: bool) {
        ALT.store(on, Ordering::Release);
    }

    pub fn set_interrupt_status(status: Option<u8>) {
        INTERRUPT_STATUS.store(status.map_or(-1, i32::from), Ordering::Release);
    }

    pub fn arm(stream: Stream, _raw: bool) -> io::Result<()> {
        // SAFETY: as above; the handler is a plain `extern "system"` function that lives for the whole process.
        unsafe {
            let handle = GetStdHandle(STD_INPUT_HANDLE);
            let mut mode = 0_u32;

            if handle.is_null() || GetConsoleMode(handle, &mut mode) == 0 {
                return Err(io::Error::last_os_error());
            }

            INPUT_MODE.store(mode, Ordering::Release);
            STREAM.store(
                match stream {
                    Stream::Stdout => STD_OUTPUT_HANDLE,
                    Stream::Stderr => STD_ERROR_HANDLE,
                },
                Ordering::Release,
            );
            READY.store(true, Ordering::Release);

            if SetConsoleCtrlHandler(Some(handler), 1) == 0 {
                READY.store(false, Ordering::Release);

                return Err(io::Error::last_os_error());
            }
        }

        Ok(())
    }

    /// Runs on a thread the system starts for Ctrl-C, Ctrl-Break and a closing console. Returning `0` passes the
    /// event on, so the default handler still ends the process.
    unsafe extern "system" fn handler(_event: u32) -> BOOL {
        restore();

        let status = INTERRUPT_STATUS.load(Ordering::Acquire);

        if status >= 0 {
            std::process::exit(status);
        }

        0
    }

    pub fn restore() {
        if !READY.load(Ordering::Acquire) {
            return;
        }

        // SAFETY: console calls on the standard handles with a local buffer.
        unsafe {
            SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), INPUT_MODE.load(Ordering::Acquire));

            let mut written = 0_u32;

            if ALT.swap(false, Ordering::AcqRel) {
                WriteConsoleA(
                    GetStdHandle(STREAM.load(Ordering::Acquire)),
                    LEAVE_ALT_SCREEN.as_ptr().cast(),
                    LEAVE_ALT_SCREEN.len() as u32,
                    &mut written,
                    std::ptr::null(),
                );
            }

            WriteConsoleA(
                GetStdHandle(STREAM.load(Ordering::Acquire)),
                SHOW_CURSOR.as_ptr().cast(),
                SHOW_CURSOR.len() as u32,
                &mut written,
                std::ptr::null(),
            );
        }
    }

    pub fn disarm() {
        // SAFETY: removes the handler `arm` added.
        unsafe { SetConsoleCtrlHandler(Some(handler), 0) };
        READY.store(false, Ordering::Release);
        ALT.store(false, Ordering::Release);
        INTERRUPT_STATUS.store(-1, Ordering::Release);
    }
}
