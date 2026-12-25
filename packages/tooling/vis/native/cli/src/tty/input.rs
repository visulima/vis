//! Keys from a terminal in raw mode: a byte decoder, and a reader that waits on file descriptor 0 with `poll`.
//!
//! Why not `crossterm`'s event reader. A full-screen view asks the terminal for its colours when it starts (OSC 10, 11,
//! 12 and 4), and a terminal answers on the input as `ESC ] ... BEL` (or `ESC \`): bytes that are not keys and must not
//! become keys, because in the quit dialog "any other key" stays in the view. `crossterm` reports such a reply as an
//! `Esc`-modified `]` followed by plain characters, which only a guess can tell from typing, and it loops on a zero-byte
//! read or an `EIO` from a hung-up terminal. This decoder is a small state machine (the one every terminal keeps for
//! its input): it swallows strings (OSC, DCS, APC, PM and SOS) until `BEL` or `ST` however the reads split them, turns
//! one control sequence (an arrow key, a function key, a mouse report) into one [`Key::Other`], and reports a read that
//! fails or returns nothing as [`Wake::Closed`], never as a busy loop.
//!
//! Each key of a read is decoded separately: `qq` in one read is two presses of `q`. (Node's renderer hands the bytes
//! of one read to the app as one string, so a paste or a script that writes two keys at once does nothing there; typing
//! cannot do that. See `docs/run-tui-rebuild.md`, section 4.)

use std::io;
use std::time::{Duration, Instant};

/// One key press, as far as the live views tell them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// A printable character (a character typed with Alt/Meta held is [`Key::Other`]).
    Char(char),
    /// A control character: `Ctrl-C` is `Ctrl('c')`. `Tab`, `Enter` and `Backspace` are [`Key::Other`], as are the lone
    /// `Esc` and everything that is a sequence (arrows, function keys, ...).
    Ctrl(char),
    Other,
}

/// What a string sequence may hold before the decoder gives up on it (a terminal that never ends one).
const MAX_STRING: usize = 4096;

/// How long a lone `ESC` waits for the rest of a sequence before it is the `Esc` key.
pub const ESCAPE_WAIT: Duration = Duration::from_millis(30);

/// How long the rest of a control sequence, or of a string, may take to arrive before the decoder gives up on it. Only an
/// `Alt` key (`ESC` and a byte that opens a string) or a cut-off reply leaves one open, and until it closes every key
/// would be swallowed, `Ctrl-C` included.
pub const SEQUENCE_WAIT: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum State {
    #[default]
    Ground,
    /// After `ESC`.
    Escape,
    /// In a control sequence (`ESC [`), before its final byte.
    Csi,
    /// After `ESC O`: one byte more.
    Ss3,
    /// In a string (`ESC ]`, `P`, `_`, `^`, `X`): until `BEL` or `ESC \`.
    Text,
    /// In a string, after an `ESC`.
    TextEscape,
}

#[derive(Default)]
pub struct Decoder {
    state: State,
    /// Bytes of a UTF-8 character begun and not yet complete, and how many it still needs.
    partial: Vec<u8>,
    needs: usize,
    string_length: usize,
}

impl Decoder {
    pub fn feed(&mut self, bytes: &[u8], keys: &mut Vec<Key>) {
        for byte in bytes {
            self.step(*byte, keys);
        }
    }

    /// How long the reader may wait for the rest of what it has read: `None` in the middle of nothing.
    pub fn pending_wait(&self) -> Option<Duration> {
        match self.state {
            State::Ground => None,
            State::Escape => Some(ESCAPE_WAIT),
            _ => Some(SEQUENCE_WAIT),
        }
    }

    /// The wait for the rest of a sequence is over: a lone `ESC` is the `Esc` key, a control sequence is one key, and a
    /// string that never ended is dropped.
    pub fn timed_out(&mut self, keys: &mut Vec<Key>) {
        match self.state {
            State::Ground => {}
            State::Text | State::TextEscape => self.state = State::Ground,
            State::Escape | State::Csi | State::Ss3 => {
                self.state = State::Ground;
                keys.push(Key::Other);
            }
        }
    }

    fn step(&mut self, byte: u8, keys: &mut Vec<Key>) {
        // `Ctrl-C` ends whatever is open and is a key: a sequence the terminal never finished must not make it dead.
        if byte == 0x03 && self.state != State::Ground {
            self.state = State::Ground;
            keys.push(Key::Ctrl('c'));

            return;
        }

        match self.state {
            State::Ground => self.ground(byte, keys),
            State::Escape => match byte {
                b'[' => self.state = State::Csi,
                b'O' => self.state = State::Ss3,
                b']' | b'P' | b'_' | b'^' | b'X' => {
                    self.state = State::Text;
                    self.string_length = 0;
                }
                0x1b => keys.push(Key::Other),
                _ => {
                    // `ESC` and a key: Alt (Meta) with it.
                    self.state = State::Ground;
                    keys.push(Key::Other);
                }
            },
            State::Csi => match byte {
                0x20..=0x3f => {}
                0x40..=0x7e => {
                    self.state = State::Ground;
                    keys.push(Key::Other);
                }
                0x1b => {
                    // A sequence cut off by a new one.
                    self.state = State::Escape;
                    keys.push(Key::Other);
                }
                _ => {
                    self.state = State::Ground;
                    keys.push(Key::Other);
                }
            },
            State::Ss3 => {
                self.state = State::Ground;
                keys.push(Key::Other);
            }
            State::Text => match byte {
                0x07 | 0x18 | 0x1a => self.state = State::Ground,
                0x1b => self.state = State::TextEscape,
                _ => {
                    self.string_length += 1;

                    if self.string_length > MAX_STRING {
                        self.state = State::Ground;
                    }
                }
            },
            State::TextEscape => {
                if byte == b'\\' {
                    self.state = State::Ground;
                } else {
                    // The string ended without its terminator and a new sequence began.
                    self.state = State::Escape;
                    self.step(byte, keys);
                }
            }
        }
    }

    fn ground(&mut self, byte: u8, keys: &mut Vec<Key>) {
        if self.needs > 0 {
            if byte & 0xc0 == 0x80 {
                self.partial.push(byte);
                self.needs -= 1;

                if self.needs == 0 {
                    keys.push(
                        std::str::from_utf8(&self.partial)
                            .ok()
                            .and_then(|text| text.chars().next())
                            .map_or(Key::Other, Key::Char),
                    );
                    self.partial.clear();
                }

                return;
            }

            // Not a continuation: the character was cut short.
            self.partial.clear();
            self.needs = 0;
            keys.push(Key::Other);
        }

        match byte {
            0x1b => self.state = State::Escape,
            0x01..=0x08 | 0x0b | 0x0c | 0x0e..=0x1a => keys.push(Key::Ctrl(char::from(byte + 0x60))),
            0x00 | 0x09 | 0x0a | 0x0d | 0x1c..=0x1f | 0x7f => keys.push(Key::Other),
            0x20..=0x7e => keys.push(Key::Char(char::from(byte))),
            0xc2..=0xdf => self.begin_character(byte, 1),
            0xe0..=0xef => self.begin_character(byte, 2),
            0xf0..=0xf4 => self.begin_character(byte, 3),
            _ => keys.push(Key::Other),
        }
    }

    fn begin_character(&mut self, lead: u8, continuation: usize) {
        self.partial.clear();
        self.partial.push(lead);
        self.needs = continuation;
    }
}

/// Why a wait on the terminal ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    /// Bytes were read; the keys they hold (possibly none, for a swallowed reply) were appended.
    Read,
    /// The time ran out.
    Timeout,
    /// A signal interrupted the wait (a resize, a continue): the caller looks at what it was.
    Interrupted,
    /// The terminal is gone: end of input, a hang-up or an I/O error.
    Closed,
}

/// The input side of the terminal: standard input's descriptor and the decoder over it.
pub struct Reader {
    fd: i32,
    decoder: Decoder,
}

impl Reader {
    /// A reader on standard input.
    pub fn stdin() -> Self {
        Reader { fd: 0, decoder: Decoder::default() }
    }

    /// Waits up to `timeout` (`None`: until something happens) for input and decodes what arrives into `keys`. `wake` is
    /// a descriptor that signal handlers write to: when it becomes readable the wait ends with [`Wake::Interrupted`].
    #[cfg(unix)]
    pub fn wait(&mut self, timeout: Option<Duration>, wake: Option<i32>, keys: &mut Vec<Key>) -> Wake {
        // A lone `ESC` is the `Esc` key unless the rest of its sequence arrives at once, and a sequence left open is dropped:
        // the decoder's own limit and the caller's are separate deadlines.
        let now = Instant::now();
        let caller_deadline = timeout.map(|limit| now + limit);
        let decoder_deadline = self.decoder.pending_wait().map(|wait| now + wait);
        let deadline = match (caller_deadline, decoder_deadline) {
            (Some(caller), Some(decoder)) => Some(caller.min(decoder)),
            (caller, decoder) => caller.or(decoder),
        };

        loop {
            let millis = deadline.map_or(-1, |end| {
                let left = end.saturating_duration_since(Instant::now());

                // Round up, so a wait never returns a hair early and spins.
                i32::try_from(left.as_millis() + u128::from(left.subsec_nanos() % 1_000_000 != 0)).unwrap_or(i32::MAX)
            });
            let mut polls = [
                libc::pollfd { fd: self.fd, events: libc::POLLIN, revents: 0 },
                libc::pollfd { fd: wake.unwrap_or(-1), events: libc::POLLIN, revents: 0 },
            ];

            // SAFETY: two valid `pollfd`s (a negative descriptor is ignored by `poll`).
            let ready = unsafe { libc::poll(polls.as_mut_ptr(), 2, millis) };

            if ready < 0 {
                return if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    Wake::Interrupted
                } else {
                    Wake::Closed
                };
            }

            if polls[1].revents & libc::POLLIN != 0 {
                return Wake::Interrupted;
            }

            // A descriptor that cannot be polled (`POLLNVAL`, as `/dev/tty` is on some systems) would make the `read` below
            // block with no timeout: end the view instead.
            if polls[0].revents & libc::POLLNVAL != 0 {
                return Wake::Closed;
            }

            if ready == 0 {
                // Only the decoder's own limit ends an open sequence; an earlier limit of the caller is a plain timeout.
                if decoder_deadline.is_some_and(|end| Instant::now() >= end) {
                    self.decoder.timed_out(keys);

                    return Wake::Read;
                }

                return Wake::Timeout;
            }

            let mut bytes = [0_u8; 1024];

            // SAFETY: reads at most `bytes.len()` bytes into `bytes`.
            let read = unsafe { libc::read(self.fd, bytes.as_mut_ptr().cast(), bytes.len()) };

            if read < 0 {
                match io::Error::last_os_error().kind() {
                    io::ErrorKind::Interrupted => return Wake::Interrupted,
                    io::ErrorKind::WouldBlock => continue,
                    _ => return Wake::Closed,
                }
            }

            if read == 0 {
                return Wake::Closed;
            }

            self.decoder.feed(&bytes[..read as usize], keys);

            return Wake::Read;
        }
    }

    /// Windows has no live view yet: its input is always "closed".
    #[cfg(not(unix))]
    pub fn wait(&mut self, _timeout: Option<Duration>, _wake: Option<i32>, _keys: &mut Vec<Key>) -> Wake {
        Wake::Closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(chunks: &[&[u8]]) -> Vec<Key> {
        let mut decoder = Decoder::default();
        let mut keys = Vec::new();

        for chunk in chunks {
            decoder.feed(chunk, &mut keys);
        }

        keys
    }

    #[test]
    fn printable_and_control_bytes_are_keys() {
        assert_eq!(decode(&[b"q"]), [Key::Char('q')]);
        assert_eq!(decode(&[b"qq"]), [Key::Char('q'), Key::Char('q')], "each key of a read is its own press");
        assert_eq!(decode(&[b"\x03"]), [Key::Ctrl('c')]);
        assert_eq!(decode(&[b"\x15\x04"]), [Key::Ctrl('u'), Key::Ctrl('d')]);
        assert_eq!(decode(&[b"\r\t\x7f"]), [Key::Other, Key::Other, Key::Other]);
        assert_eq!(decode(&["é€".as_bytes()]), [Key::Char('é'), Key::Char('€')]);
        assert_eq!(decode(&[&"é".as_bytes()[..1], &"é".as_bytes()[1..]]), [Key::Char('é')], "split inside a character");
    }

    #[test]
    fn a_control_sequence_is_one_key_whatever_its_length() {
        assert_eq!(decode(&[b"\x1b[A"]), [Key::Other], "an arrow");
        assert_eq!(decode(&[b"\x1b[1;5C"]), [Key::Other], "Ctrl with an arrow");
        assert_eq!(decode(&[b"\x1b[5~j"]), [Key::Other, Key::Char('j')]);
        assert_eq!(decode(&[b"\x1bOP"]), [Key::Other], "a function key");
        assert_eq!(decode(&[b"\x1b[<0;10;5M"]), [Key::Other], "a mouse report");
        assert_eq!(decode(&[b"\x1b", b"[", b"B", b"q"]), [Key::Other, Key::Char('q')], "split at every byte");
        assert_eq!(decode(&[b"\x1bq"]), [Key::Other], "Alt-q is not q");
    }

    #[test]
    fn a_colour_reply_is_no_key_however_it_is_cut_or_ended() {
        let reply = b"\x1b]10;rgb:cccc/cccc/cccc\x07";
        let reply_st = b"\x1b]4;8;rgb:7f7f/7f7f/7f7f\x1b\\";

        assert_eq!(decode(&[reply]), []);
        assert_eq!(decode(&[reply_st]), []);

        for split in 1..reply.len() {
            assert_eq!(decode(&[&reply[..split], &reply[split..]]), [], "BEL form cut at {split}");
        }

        for split in 1..reply_st.len() {
            assert_eq!(decode(&[&reply_st[..split], &reply_st[split..]]), [], "ST form cut at {split}");
        }

        // Keys typed around and between replies are still keys.
        let mut mixed = b"q".to_vec();

        mixed.extend_from_slice(reply);
        mixed.extend_from_slice(b"x");
        mixed.extend_from_slice(reply_st);

        assert_eq!(decode(&[&mixed]), [Key::Char('q'), Key::Char('x')]);
    }

    #[test]
    fn a_string_that_never_ends_is_given_up_on() {
        let mut bytes = b"\x1b]0;".to_vec();

        bytes.extend(std::iter::repeat_n(b'a', MAX_STRING + 10));
        bytes.push(b'q');

        let keys = decode(&[&bytes]);

        assert_eq!(keys.last(), Some(&Key::Char('q')), "what follows the limit is typing again");
        assert!(keys.len() > 1, "the characters past the limit are keys");
    }

    #[test]
    fn ctrl_c_ends_whatever_is_open_and_is_a_key() {
        assert_eq!(decode(&[b"\x1b]q\x03"]), [Key::Ctrl('c')], "an Alt-] that opened a string");
        assert_eq!(decode(&[b"\x1b]0;title\x1b\x03"]), [Key::Ctrl('c')], "inside a string, after an ESC");
        assert_eq!(decode(&[b"\x1b[1;\x03"]), [Key::Ctrl('c')], "inside a control sequence");
        assert_eq!(decode(&[b"\x1bO\x03"]), [Key::Ctrl('c')], "after ESC O");
        assert_eq!(decode(&[b"\x1b\x03"]), [Key::Ctrl('c')], "after a lone ESC");
        assert_eq!(decode(&[b"\x1b]q\x03q"]), [Key::Ctrl('c'), Key::Char('q')], "and the next key is a key again");
    }

    #[test]
    fn a_sequence_left_open_is_given_up_on_after_the_wait() {
        let mut decoder = Decoder::default();
        let mut keys = Vec::new();

        decoder.feed(b"\x1b]q", &mut keys);

        assert_eq!(decoder.pending_wait(), Some(SEQUENCE_WAIT));

        decoder.timed_out(&mut keys);

        assert_eq!(keys, [], "a dropped string is no key");
        assert_eq!(decoder.pending_wait(), None);

        decoder.feed(b"\x1b[1;", &mut keys);
        decoder.timed_out(&mut keys);

        assert_eq!(keys, [Key::Other], "a cut-off control sequence is one key");
    }

    #[test]
    fn a_lone_escape_is_the_escape_key_after_the_wait() {
        let mut decoder = Decoder::default();
        let mut keys = Vec::new();

        decoder.feed(b"\x1b", &mut keys);

        assert_eq!(decoder.pending_wait(), Some(ESCAPE_WAIT));
        assert_eq!(keys, []);

        decoder.timed_out(&mut keys);

        assert_eq!(keys, [Key::Other]);
        assert_eq!(decoder.pending_wait(), None);
    }
}
