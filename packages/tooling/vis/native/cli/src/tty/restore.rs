//! Putting the terminal back: raw mode and the hidden cursor, on every way out of a live widget.
//!
//! A [`Session`] is the one place that knows what was changed. It is undone from three directions:
//!
//! - **Drop** (normal return, early `?`, and the unwind of a panic): raw mode off, cursor shown.
//! - **Panic hook**: the same undo, run *before* the panic message is printed, so the message is not drawn in raw mode
//!   (where `\n` does not return the carriage) and a `panic = "abort"` build restores too.
//! - **Signals**: a handler for SIGINT, SIGTERM and SIGHUP (unix), or a console control handler (Windows), that undoes the
//!   same state, then lets the default action end the process, so the shell still sees "killed by SIGINT".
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

static ACTIVE: AtomicBool = AtomicBool::new(false);
static HOOK: Once = Once::new();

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

        Ok(Session { raw })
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
    }
}

/// Runs the restore before the panic message prints, whatever the unwinding does afterwards.
fn install_panic_hook() {
    HOOK.call_once(|| {
        let previous = panic::take_hook();

        panic::set_hook(Box::new(move |info| {
            if ACTIVE.load(Ordering::Acquire) {
                platform::restore();
            }

            previous(info);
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

    use super::{Stream, SHOW_CURSOR};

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
            libc::sigemptyset(&mut new.sa_mask);

            if libc::sigaction(signal, &new, &mut old) == 0 {
                (*OLD[index].0.get()).write(old);
                INSTALLED[index].store(true, Ordering::Release);
            }
        }
    }

    /// Restores the terminal, then runs the signal's default action by re-raising it with the default disposition.
    /// Only async-signal-safe calls: `write`, `tcsetattr`, `signal`, `raise`.
    extern "C" fn handler(signal: c_int) {
        restore();

        // SAFETY: both are async-signal-safe; the default disposition ends the process once the handler returns.
        unsafe {
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
        }
    }

    /// Cursor shown, terminal settings back. Safe to call from a signal handler and more than once.
    pub fn restore() {
        if !READY.load(Ordering::Acquire) {
            return;
        }

        let stream = STREAM.load(Ordering::Acquire);
        let tty = TTY.load(Ordering::Acquire);

        // SAFETY: `write` and `tcsetattr` are async-signal-safe; the termios cell was initialised before `READY`.
        unsafe {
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
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    use windows_sys::core::BOOL;
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, GetStdHandle, SetConsoleCtrlHandler, SetConsoleMode, WriteConsoleA, STD_ERROR_HANDLE,
        STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };

    use super::{Stream, SHOW_CURSOR};

    static READY: AtomicBool = AtomicBool::new(false);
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
    }
}
