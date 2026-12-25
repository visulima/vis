//! Terminal output on `ratatui` + `crossterm`: a one-line spinner and a y/N prompt (an inline spike), and the
//! full-screen [`Screen`] the native `vis run` live view draws on.
//!
//! The spinner and the prompt are a spike, not a feature: they prove the dependency (size, startup, Windows and musl
//! builds) and the terminal-restore behaviour, and nothing in the binary calls them; `examples/tty_spike.rs` drives
//! them for `tests/tty_pty.rs`. The [`Screen`] is used by the binary (unix only, see `src/run/live/`) and driven by
//! `examples/tty_screen.rs` for `tests/screen_pty.rs`.
//!
//! Rules the module holds to, and the live view needs too:
//!
//! - **No screen takeover, except by a [`Screen`].** The spinner and the prompt are an inline viewport
//!   (`Viewport::Inline`): the rows below the cursor, no alternate screen, no mouse capture. A [`Screen`] is the
//!   alternate screen, entered and left as Node's renderer does (see `screen.rs`), with no mouse capture either.
//! - **Terminal state is restored on every exit path.** [`restore::Session`] undoes raw mode and the hidden cursor on
//!   drop, in a panic hook, and from a signal handler (SIGINT, SIGTERM, SIGHUP, SIGQUIT on unix; Ctrl-C, Ctrl-Break
//!   and close on Windows) that restores, then lets the default action end the process, so the exit status is still
//!   the signal's (or, for a [`Screen`], SIGINT and SIGTERM end it with status 1, as Node's handler does). Not covered:
//!   SIGTSTP (a suspended job keeps its cursor hidden until resumed) and SIGKILL.
//! - **Not a terminal means plain text.** Output that is not a terminal, `TERM=dumb`, a background job, or (for the
//!   spinner; Node's prompts do not look at it) `CI` set, gets no escape sequences and no animation: a spinner prints
//!   its final line, a prompt reads a line from stdin.
//! - **Never ask the terminal on the wrong stream.** `crossterm::cursor::position()` (which the inline viewport calls)
//!   writes its query to stdout and waits 2 s for the answer. With a prompt on stderr and stdout redirected, that
//!   would write into the redirected data and stall. [`backend::StreamBackend`] asks on the stream it draws to and
//!   gives up after one second. Known limit: bytes typed before the reply arrives are read and dropped with it.

// A spike: the binary links none of this, so most of it is only reached from tests and the example.
#![allow(dead_code, unused_imports)]

mod ansi;
mod backend;
#[cfg(unix)]
pub mod children;
mod confirm;
mod input;
mod restore;
mod screen;
mod spinner;

use std::io::{self, IsTerminal, Write};

pub use ansi::AnsiBackend;
pub use confirm::{confirm, parse_answer, Answer};
pub use input::{Key, Name};
pub use restore::{with_signals_blocked, Session};
pub use screen::{Event, Screen};
pub use spinner::Spinner;

/// The standard stream a widget draws to. Node's spinner draws to stdout, its prompts to stderr.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stream {
    Stdout,
    Stderr,
}

impl Stream {
    pub fn is_terminal(self) -> bool {
        match self {
            Stream::Stdout => io::stdout().is_terminal(),
            Stream::Stderr => io::stderr().is_terminal(),
        }
    }

    #[cfg(unix)]
    fn fd(self) -> std::os::fd::RawFd {
        match self {
            Stream::Stdout => 1,
            Stream::Stderr => 2,
        }
    }

    fn writer(self) -> Out {
        match self {
            Stream::Stdout => Out::Stdout(io::stdout()),
            Stream::Stderr => Out::Stderr(io::stderr()),
        }
    }
}

/// A writer for one of the standard streams, so a backend can own it without a type parameter.
pub(crate) enum Out {
    Stdout(io::Stdout),
    Stderr(io::Stderr),
}

impl Write for Out {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        match self {
            Out::Stdout(stream) => stream.write(buffer),
            Out::Stderr(stream) => stream.write(buffer),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Out::Stdout(stream) => stream.flush(),
            Out::Stderr(stream) => stream.flush(),
        }
    }
}

/// Whether a stream with these facts gets live (escape-sequence) output. `term` and `ci` are the values of the
/// `TERM` and `CI` environment variables. A dumb terminal cannot move the cursor; `CI` is set where a log, not a
/// person, reads the output, whatever the stream claims to be (Node's spinner makes the same call).
pub fn decide_live(is_terminal: bool, term: Option<&str>, ci: Option<&str>) -> bool {
    is_terminal && term != Some("dumb") && ci.is_none_or(str::is_empty)
}

/// [`decide_live`] for a stream of this process, reading the environment, and requiring a terminal to ask for the
/// cursor position on (the controlling terminal; unix has `/dev/tty`, Windows has the console).
pub fn live_output(stream: Stream) -> bool {
    let term = std::env::var("TERM").ok();
    let ci = std::env::var("CI").ok();

    decide_live(stream.is_terminal(), term.as_deref(), ci.as_deref()) && restore::controlling_terminal()
}

#[cfg(test)]
mod tests;
