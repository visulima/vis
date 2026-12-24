//! A one-line spinner: a frame and a label that update in place, then a persisted result line or nothing.
//!
//! Node's spinner (`src/io/spinner.ts`, `@visulima/spinner` on an interactive manager) animates the `dots` set at
//! 80 ms on stdout, and on `succeed`/`failed` leaves one `✓ text` / `✖ text` line behind. This one does the same on
//! the stream it is given, and the animation is the caller's: [`Spinner::tick`] draws the next frame, so the live view's
//! own loop decides the cadence.
//!
//! Not a terminal (or `TERM=dumb`, or `CI` set): nothing is drawn while it runs, and a result prints its one plain line
//! (`✓ text`) with no escape sequence. [`Spinner::stop`] prints nothing in either mode.

use std::io::{self, Write};

use ratatui::backend::Backend;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::{Terminal, TerminalOptions, Viewport};

use super::backend::StreamBackend;
use super::restore::Session;
use super::{live_output, Stream};

/// The `dots` frames of `@visulima/spinner`.
const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub struct Spinner {
    stream: Stream,
    state: State,
}

enum State {
    /// Not drawn while running.
    Plain,
    Live(Box<Live>),
}

struct Live {
    // Field order is drop order: the terminal goes first, the session (raw mode, cursor) last.
    terminal: Terminal<StreamBackend>,
    label: String,
    frame: usize,
    session: Session,
}

impl Spinner {
    /// Starts a spinner. It never fails: if live output is not possible it falls back to plain, and a live spinner that
    /// cannot be set up (no controlling terminal, a terminal that does not answer the cursor query) does the same.
    pub fn start(stream: Stream, label: &str) -> Spinner {
        let state = if live_output(stream) {
            live(stream, label).map_or(State::Plain, |live| State::Live(Box::new(live)))
        } else {
            State::Plain
        };

        let mut spinner = Spinner { stream, state };

        // The first frame is on screen at once, like Node's.
        let _ = spinner.tick_frame(false);

        spinner
    }

    pub fn is_live(&self) -> bool {
        matches!(self.state, State::Live(_))
    }

    pub fn set_label(&mut self, label: &str) {
        if let State::Live(live) = &mut self.state {
            live.label = label.to_owned();
        }
    }

    /// Draws the next frame. A no-op when plain. An error means the terminal is gone; drop the spinner.
    pub fn tick(&mut self) -> io::Result<()> {
        self.tick_frame(true)
    }

    fn tick_frame(&mut self, advance: bool) -> io::Result<()> {
        let State::Live(live) = &mut self.state else { return Ok(()) };

        if advance {
            live.frame = (live.frame + 1) % FRAMES.len();
        }

        let line = Line::from(vec![
            Span::styled(FRAMES[live.frame], Style::new().fg(Color::Cyan)),
            Span::raw(format!(" {}", live.label)),
        ]);

        live.terminal.draw(|frame| frame.render_widget(Paragraph::new(line), frame.area()))?;

        Ok(())
    }

    /// Leaves `✓ text` behind.
    pub fn succeed(self, text: &str) -> io::Result<()> {
        self.finish(Some(("✓", Color::Green)), text)
    }

    /// Leaves `✖ text` behind.
    pub fn fail(self, text: &str) -> io::Result<()> {
        self.finish(Some(("✖", Color::Red)), text)
    }

    /// Removes the spinner line and leaves nothing.
    pub fn stop(self) -> io::Result<()> {
        self.finish(None, "")
    }

    fn finish(self, result: Option<(&str, Color)>, text: &str) -> io::Result<()> {
        match self.state {
            State::Plain => match result {
                Some((symbol, _)) => {
                    let mut out = self.stream.writer();

                    writeln!(out, "{symbol} {text}")?;
                    out.flush()
                }
                None => Ok(()),
            },
            State::Live(mut live) => {
                let outcome = persist(&mut live, result, text);

                // Dropping `live` restores the terminal even when the draw failed.
                drop(live);

                outcome
            }
        }
    }
}

fn live(stream: Stream, label: &str) -> io::Result<Live> {
    let session = Session::enter(stream, false)?;
    let terminal =
        Terminal::with_options(StreamBackend::new(stream), TerminalOptions { viewport: Viewport::Inline(1) })?;

    Ok(Live { terminal, label: label.to_owned(), frame: 0, session })
}

fn persist(live: &mut Live, result: Option<(&str, Color)>, text: &str) -> io::Result<()> {
    match result {
        Some((symbol, colour)) => {
            let line = Line::from(vec![
                Span::styled(symbol.to_owned(), Style::new().fg(colour)),
                Span::raw(format!(" {text}")),
            ]);

            live.terminal.draw(|frame| frame.render_widget(Paragraph::new(line), frame.area()))?;
            leave_below(&mut live.terminal)
        }
        None => {
            // Clears the viewport and puts the cursor back on its first row, so the next output starts there.
            live.terminal.clear()
        }
    }
}

/// Moves to the row below the viewport, so what is printed next does not overwrite the persisted line. The cursor
/// ends up in column 0 of a fresh row (a terminal not in raw mode turns `\n` into a return plus a line feed).
fn leave_below(terminal: &mut Terminal<StreamBackend>) -> io::Result<()> {
    let area: Rect = terminal.get_frame().area();

    terminal.set_cursor_position((0, area.bottom().saturating_sub(1)))?;
    terminal.backend_mut().append_lines(1)?;
    Backend::flush(terminal.backend_mut())
}
