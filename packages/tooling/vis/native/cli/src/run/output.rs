//! The captured output of a task, kept the way the Node executor keeps it (`OutputRingBuffer` in
//! `src/commands/run/output.ts`): each line the runner reports with a `\n` after it, the last 256K of it measured in
//! UTF-16 code units (a JavaScript string's length), and a notice in front once something was cut.
//!
//! The text is held as UTF-16 because the cut can fall between the two halves of a surrogate pair: JavaScript then
//! keeps a lone low surrogate, which the cache entry, the log and the stderr tail each write in their own way (a
//! replacement character as UTF-8, a `\udxxx` escape in JSON).

/// `MAX_OUTPUT_BYTES`: 256K code units.
const MAX_UNITS: usize = 256 * 1024;

/// What `toString()` puts in front of output that was cut (`Math.round(256 * 1024 / 1024)` is 256).
const TRUNCATED: &str = "[...output truncated, showing last 256KB...]\n";

/// The last [`MAX_UNITS`] code units of everything appended, and whether anything was cut.
#[derive(Default)]
pub(super) struct OutputBuffer {
    units: Vec<u16>,
    truncated: bool,
}

impl OutputBuffer {
    /// Appends one line of output and the `\n` after it.
    pub(super) fn push_line(&mut self, line: &str) {
        self.units.extend(line.encode_utf16());
        self.units.push(u16::from(b'\n'));

        // Cut once the buffer holds twice what it keeps, so a long run of lines moves each unit at most once more.
        if self.units.len() > 2 * MAX_UNITS {
            self.trim();
        }
    }

    fn trim(&mut self) {
        if self.units.len() > MAX_UNITS {
            self.units.drain(..self.units.len() - MAX_UNITS);
            self.truncated = true;
        }
    }

    /// `toString()`: the kept text, after the notice when something was cut, as UTF-16.
    pub(super) fn finish(mut self) -> Vec<u16> {
        self.trim();

        if self.truncated {
            let mut text: Vec<u16> = TRUNCATED.encode_utf16().collect();

            text.extend(self.units);

            return text;
        }

        self.units
    }
}

/// The text a JavaScript string becomes when it is written as UTF-8 (`writeFile`, `process.stdout.write`): a lone
/// surrogate turns into U+FFFD.
pub(super) fn lossy(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// The tail of a failed task's output in the error Node throws (`reportRunOutcome`): the last 2000 code units after
/// `…`, or the whole output when it is no longer.
pub(super) fn error_tail(units: &[u16]) -> Vec<u16> {
    const TAIL_UNITS: usize = 2000;

    if units.len() <= TAIL_UNITS {
        return units.to_vec();
    }

    let mut tail = vec![0x2026];

    tail.extend_from_slice(&units[units.len() - TAIL_UNITS..]);

    tail
}

/// `JSON.stringify` of a string: the short escapes, `\u00xx` for another control character, and `\udxxx` for a
/// lone surrogate (lower-case hex, as V8 writes them).
pub(super) fn json_string(units: &[u16]) -> String {
    let mut out = String::with_capacity(units.len() + 2);

    out.push('"');

    for item in char::decode_utf16(units.iter().copied()) {
        match item {
            Ok('"') => out.push_str("\\\""),
            Ok('\\') => out.push_str("\\\\"),
            Ok('\u{8}') => out.push_str("\\b"),
            Ok('\u{c}') => out.push_str("\\f"),
            Ok('\n') => out.push_str("\\n"),
            Ok('\r') => out.push_str("\\r"),
            Ok('\t') => out.push_str("\\t"),
            Ok(c) if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            Ok(c) => out.push(c),
            Err(error) => out.push_str(&format!("\\u{:04x}", error.unpaired_surrogate())),
        }
    }

    out.push('"');

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(units: &[u16]) -> String {
        lossy(units)
    }

    #[test]
    fn each_line_ends_with_a_line_break_and_nothing_is_cut_below_the_limit() {
        let mut buffer = OutputBuffer::default();

        buffer.push_line("one");
        buffer.push_line("");
        buffer.push_line("caf\u{e9}");

        assert_eq!(text(&buffer.finish()), "one\n\ncaf\u{e9}\n");
    }

    #[test]
    fn the_last_256k_code_units_are_kept_after_the_notice() {
        let mut buffer = OutputBuffer::default();
        let line = "x".repeat(1023);

        // 300 lines of 1024 units: 300K, of which the last 256K are kept.
        for _ in 0..300 {
            buffer.push_line(&line);
        }

        let kept = buffer.finish();
        let notice: Vec<u16> = TRUNCATED.encode_utf16().collect();

        assert_eq!(kept.len(), notice.len() + MAX_UNITS);
        assert!(kept.starts_with(&notice));
        assert_eq!(text(&kept[notice.len()..]), format!("{line}\n").repeat(256));
    }

    #[test]
    fn a_cut_between_the_halves_of_a_pair_keeps_the_low_surrogate() {
        let mut buffer = OutputBuffer::default();
        // `a`, the pair of U+1F600 and a line break are four units; the next line and its break are two units short of
        // the limit, so the cut drops `a` and the high surrogate.
        let filler = "b".repeat(MAX_UNITS - 3);

        buffer.push_line("a\u{1f600}");
        buffer.push_line(&filler);

        let kept = buffer.finish();
        let body = &kept[TRUNCATED.encode_utf16().count()..];

        assert_eq!(body[0], 0xde00);
        assert_eq!(body.len(), MAX_UNITS);
        assert!(text(body).starts_with("\u{fffd}\nbbb"));
        assert!(json_string(&body[..3]).starts_with("\"\\ude00\\nb"));
    }

    #[test]
    fn the_error_tail_is_the_last_2000_units_after_an_ellipsis() {
        let short: Vec<u16> = "out\n".encode_utf16().collect();
        let long: Vec<u16> = "y".repeat(2500).encode_utf16().collect();

        assert_eq!(error_tail(&short), short);
        assert_eq!(text(&error_tail(&long)), format!("\u{2026}{}", "y".repeat(2000)));
    }

    #[test]
    fn json_strings_escape_like_json_stringify() {
        let units: Vec<u16> = "a\"b\\c\u{8}\u{c}\n\r\t\u{1}\u{7f}\u{e9}\u{1f600}".encode_utf16().collect();

        assert_eq!(json_string(&units), "\"a\\\"b\\\\c\\b\\f\\n\\r\\t\\u0001\u{7f}\u{e9}\u{1f600}\"");
        assert_eq!(json_string(&[0xd800, 0x41]), "\"\\ud800A\"");
    }
}
