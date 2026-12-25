//! The ratatui backend of the full-screen views: it writes the cells ratatui hands it as plain ANSI, with the
//! colour codes the Node renderer writes, inside one synchronised-output block per frame.
//!
//! Why not `ratatui`'s crossterm backend: it writes every named colour as `ESC [ 38;5;N m` (`Color::Green` is
//! `38;5;2`, `Color::Gray` is `38;5;7`). A terminal draws that in the same palette slot as `ESC [ 32 m`, but a screen
//! decoder (the pty replay harness, or a terminal multiplexer that keeps its own model) sees a 256-colour index and not
//! the named colour, so a native frame would not compare equal to Node's. This backend writes the codes Node writes: `30`
//! to `37` for the named colours, `38;5;8` for the footer's gray (palette entry 8, the user's own gray), `38;2;r;g;b` only
//! for a true-colour request, and `1`, `2`, `7` for bold, dim and reverse.
//!
//! Every frame is wrapped in `ESC [ ? 2026 h` ... `ESC [ ? 2026 l` (synchronised output), as Node's renderer does, so a
//! terminal that supports it never paints half a frame (a resize clears and redraws inside the one block). The block
//! opens on the first write of a frame and closes in [`Backend::flush`], which ratatui calls once at the end of a draw.

use std::io::{self, Write};

use ratatui::backend::{Backend, ClearType, WindowSize};
use ratatui::buffer::Cell;
use ratatui::layout::{Position, Size};
use ratatui::style::{Color, Modifier};

/// `CSI ? 2026 h`: begin synchronised output.
pub const BEGIN_SYNC: &str = "\x1b[?2026h";
/// `CSI ? 2026 l`: end synchronised output.
pub const END_SYNC: &str = "\x1b[?2026l";

/// `write_all` that waits for room instead of failing when the terminal is non-blocking (another process that shares the
/// pty may have set `O_NONBLOCK`) and its buffer is full: a frame is tens of kilobytes. Gives up after about two seconds.
pub fn write_all_retrying(out: &mut impl Write, mut bytes: &[u8]) -> io::Result<()> {
    let mut waited = 0_u32;

    while !bytes.is_empty() {
        match out.write(bytes) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => bytes = &bytes[written..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock && waited < 1000 => {
                waited += 1;
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(error) => return Err(error),
        }
    }

    Ok(())
}

/// Where the backend gets the terminal's size from.
enum Measure {
    /// Ask the terminal (the process's own).
    Terminal,
    /// A fixed size, for tests that draw into a buffer.
    Fixed(Size),
}

pub struct AnsiBackend<W: Write> {
    out: W,
    /// What the current frame holds so far; written by `flush`.
    pending: Vec<u8>,
    measure: Measure,
    /// A synchronised block is open: closed by the next `flush`.
    in_frame: bool,
    cursor: Position,
    /// The terminal shows the cursor (the view hides it by hand when it enters, so it starts hidden).
    cursor_visible: bool,
}

impl<W: Write> AnsiBackend<W> {
    /// A backend that asks the terminal for its size.
    pub fn new(out: W) -> Self {
        AnsiBackend {
            out,
            pending: Vec::new(),
            measure: Measure::Terminal,
            in_frame: false,
            cursor: Position::ORIGIN,
            cursor_visible: false,
        }
    }

    /// A backend of a fixed size, which never asks a terminal.
    pub fn with_size(out: W, size: Size) -> Self {
        AnsiBackend {
            out,
            pending: Vec::new(),
            measure: Measure::Fixed(size),
            in_frame: false,
            cursor: Position::ORIGIN,
            cursor_visible: false,
        }
    }

    /// The writer, for what the view writes by hand around the frames (the leave sequence). Everything a frame wrote has
    /// reached it once `flush` returned.
    pub fn writer(&mut self) -> &mut W {
        &mut self.out
    }

    fn begin_frame(&mut self) {
        if !self.in_frame {
            self.in_frame = true;
            self.pending.extend_from_slice(BEGIN_SYNC.as_bytes());
        }
    }
}

/// The SGR parameters for a foreground colour, `None` for the terminal's default.
fn foreground(color: Color) -> Option<String> {
    Some(match color {
        Color::Reset => return None,
        Color::Black => "30".into(),
        Color::Red => "31".into(),
        Color::Green => "32".into(),
        Color::Yellow => "33".into(),
        Color::Blue => "34".into(),
        Color::Magenta => "35".into(),
        Color::Cyan => "36".into(),
        // ANSI "white" (37) is what Node's `white` and `gray` text colours write; ratatui calls it `Gray`.
        Color::Gray => "37".into(),
        Color::DarkGray => "90".into(),
        Color::LightRed => "91".into(),
        Color::LightGreen => "92".into(),
        Color::LightYellow => "93".into(),
        Color::LightBlue => "94".into(),
        Color::LightMagenta => "95".into(),
        Color::LightCyan => "96".into(),
        Color::White => "97".into(),
        Color::Indexed(index) => format!("38;5;{index}"),
        Color::Rgb(red, green, blue) => format!("38;2;{red};{green};{blue}"),
    })
}

/// The SGR parameters for a background colour, `None` for the terminal's default.
fn background(color: Color) -> Option<String> {
    Some(match color {
        Color::Reset => return None,
        Color::Black => "40".into(),
        Color::Red => "41".into(),
        Color::Green => "42".into(),
        Color::Yellow => "43".into(),
        Color::Blue => "44".into(),
        Color::Magenta => "45".into(),
        Color::Cyan => "46".into(),
        Color::Gray => "47".into(),
        Color::DarkGray => "100".into(),
        Color::LightRed => "101".into(),
        Color::LightGreen => "102".into(),
        Color::LightYellow => "103".into(),
        Color::LightBlue => "104".into(),
        Color::LightMagenta => "105".into(),
        Color::LightCyan => "106".into(),
        Color::White => "107".into(),
        Color::Indexed(index) => format!("48;5;{index}"),
        Color::Rgb(red, green, blue) => format!("48;2;{red};{green};{blue}"),
    })
}

/// One SGR sequence that sets exactly this style from the terminal's reset state.
fn sgr(foreground_color: Color, background_color: Color, modifier: Modifier) -> String {
    let mut parameters = vec!["0".to_owned()];

    for (flag, code) in [
        (Modifier::BOLD, "1"),
        (Modifier::DIM, "2"),
        (Modifier::ITALIC, "3"),
        (Modifier::UNDERLINED, "4"),
        (Modifier::SLOW_BLINK, "5"),
        (Modifier::RAPID_BLINK, "6"),
        (Modifier::REVERSED, "7"),
        (Modifier::HIDDEN, "8"),
        (Modifier::CROSSED_OUT, "9"),
    ] {
        if modifier.contains(flag) {
            parameters.push(code.to_owned());
        }
    }

    parameters.extend(foreground(foreground_color));
    parameters.extend(background(background_color));

    format!("\x1b[{}m", parameters.join(";"))
}

impl<W: Write> Backend for AnsiBackend<W> {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        let mut cells = content.peekable();

        if cells.peek().is_none() {
            return Ok(());
        }

        self.begin_frame();

        let mut style = (Color::Reset, Color::Reset, Modifier::empty());
        let mut last: Option<(u16, u16)> = None;
        let mut buffer = String::new();

        for (x, y, cell) in cells {
            // The cursor is already where this cell goes only right after the cell to its left.
            if !last.is_some_and(|(before, row)| row == y && before + 1 == x) {
                buffer.push_str(&format!("\x1b[{};{}H", y + 1, x + 1));
            }

            last = Some((x, y));

            let wanted = (cell.fg, cell.bg, cell.modifier);

            if wanted != style {
                buffer.push_str(&sgr(wanted.0, wanted.1, wanted.2));
                style = wanted;
            }

            buffer.push_str(cell.symbol());
        }

        if style != (Color::Reset, Color::Reset, Modifier::empty()) {
            buffer.push_str("\x1b[0m");
        }

        self.pending.extend_from_slice(buffer.as_bytes());

        Ok(())
    }

    fn append_lines(&mut self, n: u16) -> io::Result<()> {
        self.pending.extend_from_slice("\n".repeat(usize::from(n)).as_bytes());

        Ok(())
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        if self.cursor_visible {
            self.cursor_visible = false;
            self.pending.extend_from_slice(b"\x1b[?25l");
        }

        Ok(())
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        if !self.cursor_visible {
            self.cursor_visible = true;
            self.pending.extend_from_slice(b"\x1b[?25h");
        }

        Ok(())
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        Ok(self.cursor)
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        let position = position.into();

        self.cursor = position;
        self.pending.extend_from_slice(format!("\x1b[{};{}H", position.y + 1, position.x + 1).as_bytes());

        Ok(())
    }

    fn clear(&mut self) -> io::Result<()> {
        self.clear_region(ClearType::All)
    }

    fn clear_region(&mut self, clear_type: ClearType) -> io::Result<()> {
        self.begin_frame();

        let code: &[u8] = match clear_type {
            ClearType::All => b"\x1b[2J",
            ClearType::AfterCursor => b"\x1b[J",
            ClearType::BeforeCursor => b"\x1b[1J",
            ClearType::CurrentLine => b"\x1b[2K",
            ClearType::UntilNewLine => b"\x1b[K",
        };

        self.pending.extend_from_slice(code);

        Ok(())
    }

    fn size(&self) -> io::Result<Size> {
        match &self.measure {
            Measure::Fixed(size) => Ok(*size),
            Measure::Terminal => {
                let (width, height) = ratatui::crossterm::terminal::size()?;

                Ok(Size { width, height })
            }
        }
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        let columns_rows = self.size()?;

        Ok(WindowSize { columns_rows, pixels: Size { width: 0, height: 0 } })
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.in_frame {
            self.in_frame = false;
            self.pending.extend_from_slice(END_SYNC.as_bytes());
        }

        let written = write_all_retrying(&mut self.out, &self.pending);

        self.pending.clear();
        written?;

        self.out.flush()
    }
}

#[cfg(test)]
mod tests {
    use ratatui::style::Style;
    use ratatui::Terminal;

    use super::*;

    /// What a frame writes, drawn with `paint` onto a fresh terminal of this size.
    fn frame(width: u16, height: u16, paint: impl FnOnce(&mut ratatui::Frame)) -> String {
        let backend = AnsiBackend::with_size(Vec::new(), Size { width, height });
        let mut terminal = Terminal::new(backend).unwrap();

        terminal.draw(paint).unwrap();

        String::from_utf8(std::mem::take(terminal.backend_mut().writer())).unwrap()
    }

    #[test]
    fn named_colours_are_written_as_the_node_codes_and_not_as_palette_indexes() {
        let written = frame(3, 1, |frame| {
            let buffer = frame.buffer_mut();

            buffer[(0, 0)].set_symbol("a").set_style(Style::new().fg(Color::Green).add_modifier(Modifier::BOLD));
            buffer[(1, 0)].set_symbol("b").set_style(Style::new().fg(Color::Gray).add_modifier(Modifier::DIM));
            buffer[(2, 0)].set_symbol("c").set_style(Style::new().fg(Color::Indexed(8)).bg(Color::Rgb(30, 30, 30)));
        });

        assert!(written.starts_with("\x1b[?2026h\x1b[1;1H"), "the first cell moves the cursor too: {written:?}");
        assert!(written.contains("\x1b[0;1;32ma"), "{written:?}");
        assert!(written.contains("\x1b[0;2;37mb"), "{written:?}");
        assert!(written.contains("\x1b[0;38;5;8;48;2;30;30;30mc"), "{written:?}");
        assert!(!written.contains("38;5;2m") && !written.contains("38;5;7m"), "{written:?}");
        assert!(written.ends_with("\x1b[0m\x1b[?2026l"), "{written:?}");
    }

    #[test]
    fn an_unchanged_frame_writes_nothing_and_a_changed_cell_moves_the_cursor_once() {
        let backend = AnsiBackend::with_size(Vec::new(), Size { width: 10, height: 2 });
        let mut terminal = Terminal::new(backend).unwrap();

        terminal
            .draw(|frame| {
                frame.buffer_mut()[(0, 0)].set_symbol("x");
            })
            .unwrap();
        terminal.backend_mut().writer().clear();
        terminal
            .draw(|frame| {
                frame.buffer_mut()[(0, 0)].set_symbol("x");
            })
            .unwrap();

        assert_eq!(terminal.backend_mut().writer().len(), 0, "no sequence for a frame that did not change");

        terminal
            .draw(|frame| {
                frame.buffer_mut()[(4, 1)].set_symbol("y");
            })
            .unwrap();

        let written = String::from_utf8(terminal.backend_mut().writer().clone()).unwrap();

        assert!(written.contains("\x1b[2;5Hy"), "{written:?}");
    }
}
