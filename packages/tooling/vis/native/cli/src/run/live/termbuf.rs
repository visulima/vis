//! What a task's output is once Node's terminal buffer has seen it (`TerminalBuffer` of `task-runner/src/terminal-buffer.ts`),
//! ported statement by statement.
//!
//! A task on a pty writes raw terminal bytes. Node does not store them: it plays them into a small virtual terminal that
//! knows carriage return, line feed, the cursor moves and the erases below, and keeps SGR sequences (colours) in the text.
//! The text that comes out is what the exit summary prints and what `.vis/last-failures/<id>.json` stores. It is a line
//! editor, not an emulator: no scrolling region, no alternate screen, no wide characters (a column is one UTF-16 unit,
//! which is what Node's strings count), and a sequence it does not know is skipped.
//!
//! The port works on UTF-16 units for that reason: `"\u{1F600}"` takes two columns here, as in Node, and a cursor move
//! counts units. Supported: `\r`, `\n`, `CSI n A B C D G`, `CSI r;c H|f`, `CSI J`, `CSI K` and `CSI ... m` (kept in the
//! text); `ESC (` and `ESC )` take two more bytes, any other `ESC x` is dropped with the byte after it.

use std::collections::VecDeque;

const ESC: u16 = 0x1b;
const LEFT_BRACKET: u16 = b'[' as u16;

/// The most a cursor move or a position moves it. A terminal clamps a move to its size; Node's string of that many spaces would
/// be a `RangeError` long before this, so no output a task can print means something else.
const MAX_MOVE: usize = 1 << 20;

/// The cap Node puts on the text it keeps (`MAX_OUTPUT_BYTES`): 256 KiB counted in UTF-16 units, a line break per line.
pub(super) const MAX_UNITS: usize = 256 * 1024;

fn is_letter(unit: u16) -> bool {
    (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) || (u16::from(b'a')..=u16::from(b'z')).contains(&unit)
}

/// `Number.parseInt(text, 10)`: the digits at the start, `None` when there are none (`NaN`).
fn parse_int(text: &[u16]) -> Option<usize> {
    let digits = text.iter().take_while(|unit| (u16::from(b'0')..=u16::from(b'9')).contains(unit)).count();

    if digits == 0 {
        return None;
    }

    // A number past `MAX_MOVE` is a cursor move far beyond any line: it is clamped.
    Some(
        text[..digits]
            .iter()
            .fold(0_usize, |sum, unit| sum.saturating_mul(10).saturating_add(usize::from(unit - u16::from(b'0'))))
            .min(MAX_MOVE),
    )
}

/// The index in `line` at which the visible column `column` starts, skipping escape sequences (zero width), and how many
/// visible units were passed before the line ended.
fn index_of_column(line: &[u16], column: usize) -> (usize, usize) {
    let mut index = 0;
    let mut visible = 0;

    while index < line.len() && visible < column {
        if line[index] == ESC && line.get(index + 1) == Some(&LEFT_BRACKET) {
            index = after_sequence(line, index);
        } else {
            index += 1;
            visible += 1;
        }
    }

    (index, visible)
}

/// The index after the escape sequence that starts at `start` (`ESC [`, anything up to a letter, the letter).
fn after_sequence(line: &[u16], start: usize) -> usize {
    let mut index = start + 2;

    while index < line.len() && !is_letter(line[index]) {
        index += 1;
    }

    if index < line.len() {
        index += 1;
    }

    index
}

/// Where the last line written to ends, so that more text at its end is appended without walking the line again: the
/// row, the number of visible units the line holds, and which edit of the buffer it is valid for.
#[derive(Clone, Copy)]
struct Tail {
    row: usize,
    visible: usize,
    epoch: u64,
}

pub(super) struct TerminalBuffer {
    lines: VecDeque<Vec<u16>>,
    /// The length of the text counted as the cap counts it: each line's units and a break.
    total: usize,
    row: usize,
    column: usize,
    max_units: usize,
    /// Changes whenever a line is edited anywhere but at its end.
    epoch: u64,
    tail: Option<Tail>,
    /// Tests only: never take the append shortcut, to compare it with the walk it saves.
    #[cfg(test)]
    walk_always: bool,
}

impl TerminalBuffer {
    pub(super) fn new(max_units: usize) -> TerminalBuffer {
        TerminalBuffer {
            lines: VecDeque::from([Vec::new()]),
            total: 1,
            row: 0,
            column: 0,
            max_units,
            epoch: 0,
            tail: None,
            #[cfg(test)]
            walk_always: false,
        }
    }

    /// Plays raw terminal output into the buffer.
    pub(super) fn write(&mut self, data: &str) {
        let data: Vec<u16> = data.encode_utf16().collect();
        let mut index = 0;

        while index < data.len() {
            let unit = data[index];

            if unit == ESC {
                // A lone ESC at the end of the data is dropped.
                if index + 1 >= data.len() {
                    index += 1;

                    continue;
                }

                if data[index + 1] == LEFT_BRACKET {
                    index = self.csi(&data, index + 2);

                    continue;
                }

                index += if data[index + 1] == u16::from(b'(') || data[index + 1] == u16::from(b')') { 3 } else { 2 };

                continue;
            }

            if unit == u16::from(b'\r') {
                self.column = 0;
                index += 1;

                continue;
            }

            if unit == u16::from(b'\n') {
                self.row += 1;
                self.column = 0;
                self.ensure_row(self.row);
                index += 1;

                continue;
            }

            let end = data[index..]
                .iter()
                .position(|&unit| unit == ESC || unit == u16::from(b'\r') || unit == u16::from(b'\n'))
                .map_or(data.len(), |offset| index + offset);

            self.ensure_row(self.row);
            self.put(&data[index..end]);
            index = end;
        }

        self.trim();
    }

    /// The text in UTF-16 units: the lines joined by `\n`.
    pub(super) fn units(&self) -> Vec<u16> {
        let mut units: Vec<u16> = Vec::with_capacity(self.total);

        for (index, line) in self.lines.iter().enumerate() {
            if index > 0 {
                units.push(u16::from(b'\n'));
            }

            units.extend_from_slice(line);
        }

        units
    }

    /// The text.
    #[cfg(test)]
    pub(super) fn text(&self) -> String {
        String::from_utf16_lossy(&self.units())
    }

    /// Replaces a line, keeping the count of the text and noting that an edit was made.
    fn set_line(&mut self, row: usize, line: Vec<u16>) {
        let old = self.lines[row].len();

        self.store_line(row, old, line);
    }

    /// The same for a line that was taken out of the buffer (`old` is its length then).
    fn store_line(&mut self, row: usize, old: usize, line: Vec<u16>) {
        self.total = self.total - old + line.len();
        self.lines[row] = line;
        self.epoch += 1;
    }

    /// One CSI sequence, `start` being the index after `ESC [`. Returns where to go on.
    fn csi(&mut self, data: &[u16], start: usize) -> usize {
        let mut end = start;

        while end < data.len()
            && ((u16::from(b'0')..=u16::from(b'9')).contains(&data[end]) || data[end] == u16::from(b';'))
        {
            end += 1;
        }

        // The command byte is missing: the parameters are dropped.
        if end >= data.len() {
            return end;
        }

        let params = &data[start..end];
        let command = data[end];
        let n = parse_int(params).filter(|&n| n != 0).unwrap_or(1);

        match u8::try_from(command).unwrap_or(0) {
            b'A' => self.row = self.row.saturating_sub(n),
            b'B' => self.row = (self.row.saturating_add(n)).min(self.lines.len() - 1),
            b'C' => self.column = self.column.saturating_add(n).min(MAX_MOVE),
            b'D' => self.column = self.column.saturating_sub(n),
            b'f' | b'H' => {
                let mut parts = params.split(|&unit| unit == u16::from(b';'));
                let place = |part: Option<&[u16]>| part.and_then(parse_int).filter(|&n| n != 0).unwrap_or(1) - 1;

                self.row = place(parts.next());
                self.column = place(parts.next());
                self.ensure_row(self.row);
            }
            b'G' => self.column = n - 1,
            b'J' => self.erase_display(parse_int(params).unwrap_or(0)),
            b'K' => self.erase_line(parse_int(params).unwrap_or(0)),
            b'm' => {
                let mut sequence = vec![ESC, LEFT_BRACKET];

                sequence.extend_from_slice(params);
                sequence.push(u16::from(b'm'));
                self.ensure_row(self.row);
                self.insert_at_cursor(&sequence);
            }
            _ => {}
        }

        end + 1
    }

    /// Writes a run of visible units at the cursor, over what is there, escape sequences in the line kept.
    fn put(&mut self, run: &[u16]) {
        if run.is_empty() {
            return;
        }

        let row = self.row;
        let start = self.column;

        // Text at the very end of the line that was last written to, which a task that prints a long line in pieces does.
        if let Some(tail) =
            self.tail.filter(|tail| tail.row == row && tail.epoch == self.epoch && start >= tail.visible)
        {
            let line = &mut self.lines[row];
            let before = line.len();

            line.extend(std::iter::repeat_n(u16::from(b' '), start - tail.visible));
            line.extend_from_slice(run);
            self.total += line.len() - before;
            self.column = start + run.len();
            self.tail = Some(Tail { visible: self.column, ..tail });

            return;
        }

        let line = std::mem::take(&mut self.lines[row]);
        let taken = line.len();
        let (index, visible) = index_of_column(&line, start);

        // The cursor is past the end of the line: pad with spaces.
        if visible < start {
            let mut grown = line;

            grown.extend(std::iter::repeat_n(u16::from(b' '), start - visible));
            grown.extend_from_slice(run);
            self.store_line(row, taken, grown);
            self.column = start + run.len();
            self.tail = Some(Tail { row, visible: self.column, epoch: self.epoch });

            return;
        }

        let mut end = index;
        let mut overwritten = 0;
        let mut rebuilt: Vec<u16> = Vec::with_capacity(run.len());

        while end < line.len() && overwritten < run.len() {
            if line[end] == ESC && line.get(end + 1) == Some(&LEFT_BRACKET) {
                let after = after_sequence(&line, end);

                rebuilt.extend_from_slice(&line[end..after]);
                end = after;
            } else {
                rebuilt.push(run[overwritten]);
                end += 1;
                overwritten += 1;
            }
        }

        if overwritten < run.len() {
            rebuilt.extend_from_slice(&run[overwritten..]);
        }

        // Everything of the line was walked when the overwrite reached its end: the text ends where the cursor will.
        let reached_end = end >= line.len();
        let mut next = Vec::with_capacity(index + rebuilt.len() + line.len() - end);

        next.extend_from_slice(&line[..index]);
        next.extend_from_slice(&rebuilt);
        next.extend_from_slice(&line[end..]);
        self.store_line(row, taken, next);
        self.column = start + run.len();
        self.tail = reached_end.then_some(Tail { row, visible: self.column, epoch: self.epoch });
    }

    /// A zero-width sequence at the cursor.
    fn insert_at_cursor(&mut self, sequence: &[u16]) {
        let mut line = std::mem::take(&mut self.lines[self.row]);
        let taken = line.len();
        let (index, _) = index_of_column(&line, self.column);

        line.splice(index..index, sequence.iter().copied());
        self.store_line(self.row, taken, line);
    }

    fn erase_display(&mut self, mode: usize) {
        match mode {
            0 => {
                self.ensure_row(self.row);
                self.truncate_line(self.row, self.column);

                while self.lines.len() > self.row + 1 {
                    if let Some(line) = self.lines.pop_back() {
                        self.total -= line.len() + 1;
                    }
                }

                self.epoch += 1;
            }
            1 => {
                for row in 0..self.row {
                    self.set_line(row, Vec::new());
                }

                self.ensure_row(self.row);
                self.fill_line(self.row, self.column);
            }
            2 => {
                self.lines = VecDeque::from([Vec::new()]);
                self.total = 1;
                self.row = 0;
                self.column = 0;
                self.epoch += 1;
            }
            _ => {}
        }
    }

    fn erase_line(&mut self, mode: usize) {
        self.ensure_row(self.row);

        match mode {
            0 => self.truncate_line(self.row, self.column),
            1 => self.fill_line(self.row, self.column),
            2 => self.set_line(self.row, Vec::new()),
            _ => {}
        }
    }

    fn truncate_line(&mut self, row: usize, column: usize) {
        let mut line = std::mem::take(&mut self.lines[row]);
        let taken = line.len();
        let (index, _) = index_of_column(&line, column);

        line.truncate(index);
        self.store_line(row, taken, line);
    }

    /// Spaces from the start of the line up to the column (the escape sequences before it go with what they replace).
    fn fill_line(&mut self, row: usize, column: usize) {
        let (index, _) = index_of_column(&self.lines[row], column);
        let mut filled: Vec<u16> = std::iter::repeat_n(u16::from(b' '), column).collect();

        filled.extend_from_slice(&self.lines[row][index..]);
        self.set_line(row, filled);
    }

    fn ensure_row(&mut self, row: usize) {
        while self.lines.len() <= row {
            self.lines.push_back(Vec::new());
            self.total += 1;
        }
    }

    /// Drops the oldest lines while the text is over the cap (`#trimToMaxBytes`): each line counts its units and a break.
    fn trim(&mut self) {
        let mut dropped = 0;

        while self.total > self.max_units && self.lines.len() - dropped > 1 {
            self.total -= self.lines[dropped].len() + 1;
            dropped += 1;
        }

        if dropped > 0 {
            self.lines.drain(..dropped);
            self.row = self.row.saturating_sub(dropped);
            self.epoch += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn played(chunks: &[&str]) -> String {
        let mut buffer = TerminalBuffer::new(MAX_UNITS);

        for chunk in chunks {
            buffer.write(chunk);
        }

        buffer.text()
    }

    #[test]
    fn lines_end_with_the_empty_line_after_the_last_break() {
        assert_eq!(played(&["a\r\nb\r\n"]), "a\nb\n");
        assert_eq!(played(&["a\nb"]), "a\nb");
        assert_eq!(played(&[""]), "");
    }

    #[test]
    fn a_carriage_return_overwrites_the_line() {
        assert_eq!(played(&["progress 10%\rprogress 99%\r\ndone\r\n"]), "progress 99%\ndone\n");
        assert_eq!(played(&["abcdef\rXY\r\n"]), "XYcdef\n");
    }

    #[test]
    fn colours_stay_in_the_text_and_are_stepped_over_when_overwriting() {
        assert_eq!(played(&["\x1b[31mred\x1b[39m ok\r\n"]), "\x1b[31mred\x1b[39m ok\n");
        // `ab` over `\x1b[31mxy`: the escape sequence at the start of the line is where the cursor is, so it stays in front.
        assert_eq!(played(&["\x1b[31mxyz\rab"]), "\x1b[31mabz");
    }

    #[test]
    fn the_cursor_moves_and_the_erases_edit_the_line_in_place() {
        assert_eq!(played(&["hello\x1b[3D\x1b[Kp"]), "hep");
        assert_eq!(played(&["one\ntwo\x1b[1A\rX"]), "Xne\ntwo");
        assert_eq!(played(&["abc\x1b[2K\rZ"]), "Z");
        assert_eq!(played(&["a\nb\nc\x1b[2;1H\x1b[J"]), "a\n");
        assert_eq!(played(&["a\nb\x1b[2Jx"]), "x");
        assert_eq!(played(&["abcdef\x1b[4G\x1b[1K"]), "   def");
        assert_eq!(played(&["ab\x1b[5Cc"]), "ab     c");
    }

    #[test]
    fn a_sequence_it_does_not_know_is_skipped_and_two_byte_escapes_take_their_byte() {
        // A private-mode sequence is not read as one (`?` is no parameter byte): its command is `?` and `25l` is text.
        assert_eq!(played(&["a\x1b[?25lb\x1b[2;3rc"]), "a25lbc");
        assert_eq!(played(&["a\x1b>b\x1b(Bc\x1b"]), "abc");
    }

    #[test]
    fn a_move_past_any_line_is_clamped_and_a_text_after_it_does_not_panic() {
        assert_eq!(played(&["\x1b[99999999999999999999Cx"]).len(), MAX_MOVE + 1);
        assert_eq!(played(&["ab\x1b[99999999999999999999D\x1b[99999999999999999999Ax"]), "xb");
        // A position that far down keeps the last lines the cap allows, with the text at the column the move named.
        assert_eq!(played(&["\x1b[99999999999999999999;99999999999999999999Hy"]).len(), MAX_MOVE);
    }

    #[test]
    fn a_sequence_cut_by_the_end_of_a_chunk_loses_its_parameters_and_the_rest_is_text() {
        assert_eq!(played(&["a\x1b[3", "1mb"]), "a1mb");
    }

    #[test]
    fn a_column_is_a_utf16_unit() {
        // U+1F600 is two units: `\r` then one unit overwrites half of it, as in Node.
        let text = played(&["\u{1F600}\rx"]);

        assert_eq!(text.chars().count(), 1 + 1, "{text:?}");
        assert!(text.starts_with('x'));
    }

    #[test]
    fn the_text_is_capped_by_dropping_the_oldest_lines() {
        let mut buffer = TerminalBuffer::new(20);

        buffer.write("aaaa\nbbbb\ncccc\ndddd\neeee\nffff\n");

        assert_eq!(buffer.text(), "dddd\neeee\nffff\n");
    }

    #[test]
    fn a_burst_of_short_lines_is_trimmed_in_one_pass() {
        let mut buffer = TerminalBuffer::new(MAX_UNITS);
        let chunk = "x\r\n".repeat(200_000);

        buffer.write(&chunk);
        buffer.write(&chunk);

        assert!(buffer.text().len() <= MAX_UNITS);
    }

    /// Fragments of what tasks write, in a mix no task would: the appends the shortcut takes and every edit that must
    /// stop it from being taken.
    const PIECES: [&str; 20] = [
        "a",
        "bc",
        "\r",
        "\n",
        "\x1b[31m",
        "\x1b[0m",
        "\x1b[2K",
        "\x1b[3D",
        "\x1b[1A",
        "\x1b[K",
        "xyz  ",
        "\u{e9}",
        "\u{1F600}",
        "\x1b[5C",
        "\x1b[2;3H",
        "\x1b[J",
        "\x1b[1K",
        "\x1b[4G",
        "\x1b[1B",
        "long-text-of-some-length",
    ];

    #[test]
    fn the_append_shortcut_gives_what_walking_the_line_gives() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;

            seed
        };

        for round in 0..4000 {
            let mut fast = TerminalBuffer::new(200);
            let mut slow = TerminalBuffer::new(200);

            slow.walk_always = true;

            for _ in 0..(1 + next() % 12) {
                // A write is several fragments, some of which cut a sequence short at its end.
                let mut chunk = String::new();

                for _ in 0..(1 + next() % 6) {
                    chunk.push_str(PIECES[(next() % PIECES.len() as u64) as usize]);
                }

                fast.write(&chunk);
                slow.write(&chunk);

                assert_eq!(fast.units(), slow.units(), "round {round}, after {chunk:?}");
                assert_eq!(fast.total, slow.total, "round {round}: the count of the text");
                assert_eq!(fast.total, fast.units().len() + 1, "round {round}: the count is the text and a break");
            }
        }
    }

    /// 400 sequences of writes (cut in the middle of a sequence, with colours, cursor moves, erases, wide characters, and a
    /// small cap on every fourth) and the UTF-16 units of the text Node's `TerminalBuffer.toString()` gave for each: this port
    /// must give the same. They were made by a script that fed a fixed-seed mix of the fragments of [`PIECES`] and a few more
    /// (`\x1b[2J`, `\x1b[?25l`, `\x1b(B`, `\x1b>`, `\x1b[1;32m`, `\x1b[10D`, `\x1b[0K`, `\x1b[2;1H`, `progress 50%\r`) to
    /// `new TerminalBuffer(max)` of `@visulima/task-runner`.
    #[test]
    fn the_port_gives_the_text_node_gives() {
        #[derive(serde::Deserialize)]
        struct Case {
            max: usize,
            chunks: Vec<String>,
            units: Vec<u16>,
        }

        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../../../tests/fixtures/terminal_buffer_corpus.json"))
                .expect("the corpus");

        assert_eq!(cases.len(), 400);

        for (index, case) in cases.iter().enumerate() {
            let mut buffer = TerminalBuffer::new(case.max);

            for chunk in &case.chunks {
                buffer.write(chunk);
            }

            assert_eq!(buffer.units(), case.units, "case {index}: {:?}", case.chunks);
        }
    }
}

#[cfg(test)]
mod chunking {
    use super::*;

    #[test]
    fn a_stream_of_crlf_lines_cut_at_any_byte_has_no_carriage_return_in_its_text() {
        let stream: String = (1..=80).map(|n| format!("core: line {n:03}\r\n")).collect();

        for cut in 1..stream.len() {
            let mut buffer = TerminalBuffer::new(MAX_UNITS);

            buffer.write(&stream[..cut]);
            buffer.write(&stream[cut..]);
            assert!(!buffer.text().contains('\r'), "cut at {cut}");
        }
    }
}
