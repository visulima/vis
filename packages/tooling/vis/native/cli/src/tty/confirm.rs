//! A y/N prompt that answers like the Node CLI's.
//!
//! Node asks with `node:readline` (`rl.question`), on stderr (`vis hook` asks on stdout), as `<question> (y/N) `:
//!
//! - the answer is a **line**: nothing happens until Enter;
//! - the line is trimmed and lower-cased; `y` and `yes` are Yes, an empty line is the default (No for `(y/N)`, Yes for
//!   `(Y/n)`), anything else is No;
//! - Ctrl-C, Ctrl-D on an empty line, and end of input never answer: readline closes, the promise never settles and Node
//!   exits 0 without a word. A partial last line with no newline at the end of a pipe is the same as end of input.
//!
//! Here those are [`Answer::Interrupted`] (Ctrl-C) and [`Answer::Eof`] (the other two), for the route that uses the prompt to decide the
//! exit (silence and 0 to match Node, or 130 for an interrupt as a native tool would).
//!
//! When both stdin and the prompt's stream are terminals, the line is edited inside an inline viewport in raw mode
//! (typed characters and backspace; no history or cursor keys, which readline provides). Otherwise it is the plain
//! path: the question is written with no newline after it, and one line is read from stdin, which is Node's non-terminal
//! behaviour exactly.

use std::io::{self, BufRead, IsTerminal, Write};

use std::time::Duration;

use ratatui::backend::Backend;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::Position;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::{Terminal, TerminalOptions, Viewport};

use super::backend::StreamBackend;
use super::restore::{self, Session};
use super::{decide_live, Stream};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    Yes,
    No,
    /// End of input: stdin closed before a full line, or Ctrl-D on an empty line.
    Eof,
    /// Ctrl-C.
    Interrupted,
}

/// What JavaScript's `String.prototype.trim` removes: the Unicode white space, plus the byte-order mark, but not U+0085.
fn is_js_space(character: char) -> bool {
    character == '\u{feff}' || (character.is_whitespace() && character != '\u{85}')
}

/// The answer a typed line means: `y`/`yes` (trimmed, any case) is Yes, empty is `default_yes`, the rest No.
pub fn parse_answer(line: &str, default_yes: bool) -> bool {
    let answer = line.trim_matches(is_js_space);

    if answer.is_empty() {
        return default_yes;
    }

    let answer = answer.to_lowercase();

    answer == "y" || answer == "yes"
}

fn question_text(question: &str, default_yes: bool) -> String {
    format!("{question} {} ", if default_yes { "(Y/n)" } else { "(y/N)" })
}

/// Asks `question` on `stream` and reads the answer from stdin.
///
/// The live prompt is tried only when both are terminals and the window is wide enough for the question; if its setup
/// fails (no controlling terminal, a terminal that does not report the cursor position in time) the plain prompt takes
/// over. A failure after the question is on screen is an error, not a second question.
pub fn confirm(question: &str, default_yes: bool, stream: Stream) -> io::Result<Answer> {
    let text = question_text(question, default_yes);
    let term = std::env::var("TERM").ok();
    let interactive = io::stdin().is_terminal() && decide_live(stream.is_terminal(), term.as_deref(), None);

    if interactive {
        if let Ok(prompt) = Live::start(&text, stream) {
            return prompt.run(&text, default_yes);
        }
    }

    ask_plain(&text, default_yes, &mut stream.writer(), &mut io::stdin().lock())
}

/// The non-terminal path, with the input passed in so a test can feed it.
pub(super) fn ask_plain(
    text: &str,
    default_yes: bool,
    out: &mut impl Write,
    input: &mut impl BufRead,
) -> io::Result<Answer> {
    out.write_all(text.as_bytes())?;
    out.flush()?;

    // Bytes, decoded lossily: Node decodes a bad byte to U+FFFD and answers No, it does not fail.
    let mut bytes = Vec::new();
    let read = input.read_until(b'\n', &mut bytes)?;

    if read == 0 || !bytes.ends_with(b"\n") {
        return Ok(Answer::Eof);
    }

    let line = String::from_utf8_lossy(&bytes);
    let line = line.trim_end_matches(['\n', '\r']);

    Ok(if parse_answer(line, default_yes) { Answer::Yes } else { Answer::No })
}

/// The live prompt: an inline row in raw mode. Field order is drop order: the terminal, then the session.
struct Live {
    terminal: Terminal<StreamBackend>,
    session: Session,
}

impl Live {
    /// Everything that can fail before the question is drawn.
    fn start(text: &str, stream: Stream) -> io::Result<Live> {
        // One row without wrapping: with less room than the question and a short answer, the plain prompt reads better.
        let (columns, rows) = ratatui::crossterm::terminal::size()?;

        if rows == 0 || usize::from(columns) < Line::raw(text).width() + 12 {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "the terminal is too small for an inline row"));
        }

        let session = Session::enter(stream, true)?;
        let terminal =
            Terminal::with_options(StreamBackend::new(stream), TerminalOptions { viewport: Viewport::Inline(1) })?;

        Ok(Live { terminal, session })
    }

    fn run(mut self, text: &str, default_yes: bool) -> io::Result<Answer> {
        let mut typed = String::new();

        let answer = loop {
            let line = Line::raw(format!("{text}{typed}"));
            let width = u16::try_from(line.width()).unwrap_or(u16::MAX);

            self.terminal.draw(|frame| {
                let area = frame.area();

                frame.set_cursor_position(Position::new(width.min(area.right().saturating_sub(1)), area.y));
                frame.render_widget(Paragraph::new(line), area);
            })?;

            // A bounded wait, so a terminal that has gone away (a closed window while SIGHUP is ignored) is noticed.
            if !event::poll(Duration::from_millis(250))? {
                if !restore::terminal_alive() {
                    break Answer::Eof;
                }

                continue;
            }

            let Event::Key(key) = event::read()? else { continue };

            if key.kind == KeyEventKind::Release {
                continue;
            }

            let control = key.modifiers.contains(KeyModifiers::CONTROL);

            match key.code {
                // Raw mode turns Enter into a carriage return, but a line feed (`y\n` typed by a script) is Ctrl-J.
                KeyCode::Enter => break answer_of(&typed, default_yes),
                KeyCode::Char('j' | 'm') if control => break answer_of(&typed, default_yes),
                KeyCode::Char('c') if control => break Answer::Interrupted,
                KeyCode::Char('d') if control && typed.is_empty() => break Answer::Eof,
                KeyCode::Char('h') if control => {
                    typed.pop();
                }
                KeyCode::Char(character) if !control => typed.push(character),
                KeyCode::Backspace => {
                    typed.pop();
                }
                _ => {}
            }
        };

        // Leave the question and what was typed on screen, on a row of its own, then the cursor on the next one.
        let row = self.terminal.get_frame().area().y;

        self.terminal.set_cursor_position((0, row))?;
        self.terminal.backend_mut().append_lines(1)?;
        Backend::flush(self.terminal.backend_mut())?;

        Ok(answer)
    }
}

fn answer_of(typed: &str, default_yes: bool) -> Answer {
    if parse_answer(typed, default_yes) {
        Answer::Yes
    } else {
        Answer::No
    }
}
