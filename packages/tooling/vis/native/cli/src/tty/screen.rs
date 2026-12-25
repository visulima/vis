//! A full-screen view on the terminal's alternate screen: how it is entered and left, and how it waits for keys.
//!
//! What it writes is what the Node renderer writes, byte for byte where a replay compares bytes:
//!
//! - on entry: the window title (`ESC ] 0 ; <title> BEL`) when there is one, then `ESC [ ? 1049 h` (alternate screen),
//!   `ESC [ 1 ; 1 H` and `ESC [ ? 25 l` (cursor home, cursor hidden), then the colour queries Node's renderer sends for
//!   its palette (`OSC 10`, `11`, `12` and `OSC 4;0` to `OSC 4;15`, each `;?` and ended by `BEL`). Nothing is written
//!   between the queries and the first synchronised frame. The answers come back as input and [`input::Decoder`]
//!   swallows them; nothing here uses them.
//! - on leaving: `ESC [ ? 25 h`, the erase of the last frame's rows on the alternate screen (`ESC [ 2 K ESC [ 1 A` for
//!   each row but the first, `ESC [ 2 K`, `ESC [ G`), `ESC [ ? 25 h` and `ESC [ ? 1049 l`; the session's drop then
//!   shows the cursor once more, which is the last byte before the caller's own output on the normal screen.
//!
//! What the terminal looks like after any way out (quit, a signal, a panic) is [`restore::Session`]'s business; this
//! type only says to it when the alternate screen is on.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ratatui::layout::Size;
use ratatui::{Frame, Terminal};

use super::ansi::{write_all_retrying, AnsiBackend};
use super::input::{Key, Reader, Wake};
use super::restore::{self, Session};
use super::Stream;

/// The colour queries of Node's renderer: foreground, background and cursor colour, then palette entries 0 to 15.
fn colour_queries() -> String {
    let mut queries = String::from("\x1b]10;?\x07\x1b]11;?\x07\x1b]12;?\x07");

    for index in 0..16 {
        queries.push_str(&format!("\x1b]4;{index};?\x07"));
    }

    queries
}

/// Set by the SIGWINCH handler.
static RESIZED: AtomicBool = AtomicBool::new(false);
/// Set by the SIGCONT handler: the job was stopped and continued, so what is on the screen may be stale.
static CONTINUED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
mod signals {
    use std::sync::atomic::{AtomicI32, Ordering};

    use super::{CONTINUED, RESIZED};

    /// The write end of the pipe the handlers wake the wait through (`-1`: none).
    static WAKE: AtomicI32 = AtomicI32::new(-1);

    fn wake() {
        let fd = WAKE.load(Ordering::Acquire);

        if fd >= 0 {
            // SAFETY: `write` is async-signal-safe; a full pipe (`EAGAIN`) already holds a wake-up.
            unsafe { libc::write(fd, b"x".as_ptr().cast(), 1) };
        }
    }

    extern "C" fn on_resize(_: libc::c_int) {
        RESIZED.store(true, Ordering::Release);
        wake();
    }

    extern "C" fn on_continue(_: libc::c_int) {
        CONTINUED.store(true, Ordering::Release);
        wake();
    }

    /// The handlers of SIGWINCH and SIGCONT, installed for the life of this value. They set a flag and write a byte to a
    /// pipe, which the wait on the terminal polls too: a signal that arrives between the check of the flags and the wait
    /// cannot be missed, whatever thread the kernel runs the handler on.
    pub struct Watch {
        old: [libc::sigaction; 2],
        read: i32,
        write: i32,
    }

    impl Watch {
        pub fn install() -> Option<Watch> {
            let mut ends = [0_i32; 2];

            // SAFETY: `pipe` fills two descriptors on success; each is made non-blocking and close-on-exec.
            unsafe {
                if libc::pipe(ends.as_mut_ptr()) != 0 {
                    return None;
                }

                for fd in ends {
                    libc::fcntl(fd, libc::F_SETFL, libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK);
                    libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                }

                WAKE.store(ends[1], Ordering::Release);

                // Plain-data `sigaction`s, zeroed and filled; the old ones are kept to be put back.
                let mut old: [libc::sigaction; 2] = [std::mem::zeroed(), std::mem::zeroed()];

                for (index, (signal, handler)) in [
                    (libc::SIGWINCH, on_resize as extern "C" fn(libc::c_int)),
                    (libc::SIGCONT, on_continue as extern "C" fn(libc::c_int)),
                ]
                .into_iter()
                .enumerate()
                {
                    let mut new: libc::sigaction = std::mem::zeroed();

                    new.sa_sigaction = handler as usize;
                    libc::sigemptyset(&mut new.sa_mask);
                    libc::sigaction(signal, &new, &mut old[index]);
                }

                Some(Watch { old, read: ends[0], write: ends[1] })
            }
        }

        /// The descriptor that becomes readable when one of the signals arrived.
        pub fn wake_fd(&self) -> i32 {
            self.read
        }

        /// Empties the pipe: the flags say what happened.
        pub fn drain(&self) {
            let mut bytes = [0_u8; 64];

            // SAFETY: reads into a local buffer from a non-blocking descriptor this value owns.
            while unsafe { libc::read(self.read, bytes.as_mut_ptr().cast(), bytes.len()) } > 0 {}
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            // SAFETY: puts back what `install` replaced, then closes the pipe (no handler writes to it any more).
            unsafe {
                libc::sigaction(libc::SIGWINCH, &self.old[0], std::ptr::null_mut());
                libc::sigaction(libc::SIGCONT, &self.old[1], std::ptr::null_mut());
                WAKE.store(-1, Ordering::Release);
                libc::close(self.read);
                libc::close(self.write);
            }
        }
    }
}

/// An error once a thread of the run has panicked and the terminal was given back.
fn gone() -> io::Result<()> {
    if restore::panicked() {
        return Err(io::Error::other("a thread of the run panicked"));
    }

    Ok(())
}

/// What happened while waiting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Key(Key),
    /// The terminal changed size: draw again at the new size.
    Resize,
    /// The job was continued after a stop: clear and draw everything again.
    Redraw,
    /// The terminal is gone (end of input or a hang-up).
    Closed,
}

pub struct Screen {
    terminal: Terminal<AnsiBackend<io::Stdout>>,
    reader: Reader,
    #[cfg(unix)]
    signals: Option<signals::Watch>,
    /// A descriptor the owner of the screen wakes the wait through (see [`Screen::wake_on`]).
    extra_wake: Option<i32>,
    // Last: the session is dropped after the terminal, so raw mode is undone and the cursor shown at the very end.
    session: Session,
}

impl Screen {
    /// Puts the terminal in raw mode on the alternate screen, with the window `title` when there is one. `ask_colours`
    /// writes the colour queries with the head; without it [`Screen::ask_colours`] sends them later. (Node's app asks
    /// when it first draws a dialog's component, so a view that starts below the minimum size asks only once it has grown.)
    pub fn enter(title: Option<&str>, ask_colours: bool) -> io::Result<Screen> {
        let session = Session::enter(Stream::Stdout, true)?;

        // Node's handler for SIGINT and SIGTERM ends the process with status 1.
        session.exit_with_status_on_interrupt(1);

        // On from before the first byte, so a signal that arrives in the middle of the entry still leaves the screen.
        restore::mark_alt_screen(true);

        let mut head = String::new();

        if let Some(title) = title {
            head.push_str(&format!("\x1b]0;{title}\x07"));
        }

        head.push_str("\x1b[?1049h\x1b[1;1H\x1b[?25l");

        if ask_colours {
            head.push_str(&colour_queries());
        }

        let mut stdout = io::stdout();

        write_all_retrying(&mut stdout, head.as_bytes())?;
        stdout.flush()?;

        let terminal = Terminal::new(AnsiBackend::new(io::stdout()))?;

        Ok(Screen {
            terminal,
            reader: Reader::stdin(),
            #[cfg(unix)]
            signals: signals::Watch::install(),
            extra_wake: None,
            session,
        })
    }

    /// Asks the terminal for its colours (the answers come back as input and are swallowed).
    pub fn ask_colours(&mut self) -> io::Result<()> {
        let _drawing = restore::drawing()?;

        let writer = self.terminal.backend_mut().writer();

        write_all_retrying(writer, colour_queries().as_bytes())?;
        writer.flush()
    }

    /// Makes the wait return (with no event) when `fd` becomes readable: how another thread says something happened. The
    /// descriptor stays the caller's; it must outlive the screen.
    pub fn wake_on(&mut self, fd: i32) {
        self.extra_wake = Some(fd);
    }

    pub fn size(&self) -> io::Result<Size> {
        ratatui::backend::Backend::size(self.terminal.backend())
    }

    /// Draws one frame: only the cells that changed since the last one are written, in one synchronised block.
    pub fn draw(&mut self, paint: impl FnOnce(&mut Frame)) -> io::Result<()> {
        let _drawing = restore::drawing()?;

        self.terminal.draw(paint).map(|_| ())
    }

    /// Forgets what is on the screen and draws the next frame in full.
    pub fn clear(&mut self) -> io::Result<()> {
        let _drawing = restore::drawing()?;

        self.terminal.clear()
    }

    /// Waits up to `timeout` (`None`: for as long as it takes) for something to happen and says what. An empty list is a
    /// timeout, or bytes that were no key (a reply to the colour queries).
    pub fn wait(&mut self, timeout: Option<Duration>) -> Vec<Event> {
        let mut keys = Vec::new();
        let wake = if RESIZED.load(Ordering::Acquire) || CONTINUED.load(Ordering::Acquire) {
            Wake::Interrupted
        } else {
            #[cfg(unix)]
            let wake_fd = self.signals.as_ref().map(signals::Watch::wake_fd);
            #[cfg(not(unix))]
            let wake_fd = None;

            self.reader.wait(timeout, [wake_fd, self.extra_wake], &mut keys)
        };

        #[cfg(unix)]
        if let Some(signals) = &self.signals {
            signals.drain();
        }
        let mut events: Vec<Event> = keys.into_iter().map(Event::Key).collect();

        if wake == Wake::Closed {
            events.push(Event::Closed);
        }

        if RESIZED.swap(false, Ordering::AcqRel) {
            events.push(Event::Resize);
        }

        if CONTINUED.swap(false, Ordering::AcqRel) {
            events.push(Event::Redraw);
        }

        events
    }

    /// Leaves the alternate screen the way Node's renderer does and gives the terminal back: raw mode off, cursor shown.
    /// What the caller writes next goes to the normal screen, in cooked mode (`\n` returns the carriage).
    pub fn leave(mut self) -> io::Result<()> {
        // A thread of the run panicked: the terminal was given back by the hook, and writing to it again would undo that.
        if let Err(error) = gone() {
            drop(self);

            return Err(error);
        }

        let height = self.size().map_or(24, |size| size.height);
        let mut tail = String::from("\x1b[?25h");

        for _ in 1..height {
            tail.push_str("\x1b[2K\x1b[1A");
        }

        tail.push_str("\x1b[2K\x1b[G\x1b[?25h\x1b[?1049l");

        // The tail and the note that it was written must not be split by a signal: its handler would write `?1049l` a second
        // time. When the write failed the note is not made, and the drop of the session leaves the screen instead.
        let written = restore::with_signals_blocked(|| {
            let writer = self.terminal.backend_mut().writer();
            let written = write_all_retrying(writer, tail.as_bytes()).and_then(|()| writer.flush());

            if written.is_ok() {
                restore::mark_alt_screen(false);
            }

            written
        });

        // Dropping the session is what shows the cursor the last time; it is the byte Node writes after `?1049l`.
        drop(self);

        written
    }
}
