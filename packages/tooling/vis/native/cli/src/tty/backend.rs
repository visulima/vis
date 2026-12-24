//! The ratatui backend the widgets draw with: crossterm's, with the cursor-position query done on the stream being drawn
//! to and bounded in time.
//!
//! `ratatui-crossterm` asks `crossterm::cursor::position()`, which on unix writes `ESC [ 6 n` to **stdout** whatever
//! writer the backend has, then waits up to 2 s. The inline viewport asks when it is created and on every resize.
//! With the widget on stderr and stdout redirected (`vis ... > out.txt`, the case a prompt exists for) that writes the
//! query into the redirected file and then stalls for two seconds. Here the query goes to the stream the widget draws
//! to, is read back from the controlling terminal, and times out after [`QUERY_TIMEOUT`].
//!
//! On Windows the console API answers (`crossterm` reads the screen buffer, not a stream), so nothing is overridden.

use std::io;
use std::time::Duration;

use ratatui::backend::{Backend, ClearType, CrosstermBackend, WindowSize};
use ratatui::buffer::Cell;
use ratatui::layout::{Position, Size};

use super::{Out, Stream};

/// A real terminal answers in well under a millisecond; this only bounds a terminal that never does.
pub const QUERY_TIMEOUT: Duration = Duration::from_millis(1000);

pub struct StreamBackend {
    inner: CrosstermBackend<Out>,
    stream: Stream,
}

impl StreamBackend {
    pub fn new(stream: Stream) -> Self {
        StreamBackend { inner: CrosstermBackend::new(stream.writer()), stream }
    }
}

/// Reads the last `ESC [ row ; column R` in `reply` as a zero-based `(column, row)`.
pub(super) fn parse_cursor_report(reply: &[u8]) -> Option<(u16, u16)> {
    let end = reply.iter().rposition(|byte| *byte == b'R')?;
    let start = reply[..end].windows(2).rposition(|pair| pair == b"\x1b[")? + 2;
    let body = std::str::from_utf8(&reply[start..end]).ok()?;
    let (row, column) = body.split_once(';')?;

    Some((column.parse::<u16>().ok()?.checked_sub(1)?, row.parse::<u16>().ok()?.checked_sub(1)?))
}

impl Backend for StreamBackend {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        self.inner.draw(content)
    }

    fn append_lines(&mut self, n: u16) -> io::Result<()> {
        self.inner.append_lines(n)
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        self.inner.hide_cursor()
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        self.inner.show_cursor()
    }

    #[cfg(unix)]
    fn get_cursor_position(&mut self) -> io::Result<Position> {
        // The terminal answers a query as input, which a cooked terminal would echo onto the screen.
        let raw_before = ratatui::crossterm::terminal::is_raw_mode_enabled()?;

        if !raw_before {
            super::restore::mark_raw(true);

            if let Err(error) = ratatui::crossterm::terminal::enable_raw_mode() {
                super::restore::mark_raw(false);

                return Err(error);
            }
        }

        let answer = super::restore::query_cursor(&mut self.stream.writer(), QUERY_TIMEOUT);

        if !raw_before {
            let _ = ratatui::crossterm::terminal::disable_raw_mode();

            super::restore::mark_raw(false);
        }

        answer.map(|(x, y)| Position { x, y })
    }

    #[cfg(not(unix))]
    fn get_cursor_position(&mut self) -> io::Result<Position> {
        self.inner.get_cursor_position()
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        self.inner.set_cursor_position(position)
    }

    fn clear(&mut self) -> io::Result<()> {
        self.inner.clear()
    }

    fn clear_region(&mut self, clear_type: ClearType) -> io::Result<()> {
        self.inner.clear_region(clear_type)
    }

    fn size(&self) -> io::Result<Size> {
        self.inner.size()
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        self.inner.window_size()
    }

    fn flush(&mut self) -> io::Result<()> {
        Backend::flush(&mut self.inner)
    }
}
