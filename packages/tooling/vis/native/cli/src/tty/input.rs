//! Keys from a terminal in raw mode, read the way Node's renderer reads them: what its app's `useInput` is handed.
//!
//! Two layers over file descriptor 0 (read with `poll`):
//!
//! 1. **Strings are swallowed.** A full-screen view asks the terminal for its colours when it starts (OSC 10, 11, 12 and
//!    4), and a terminal answers on the input as `ESC ] ... BEL` (or `ESC \`). Node's parser takes such a reply for an
//!    `Alt-]` followed by text; here it is dropped (the one deliberate difference of this module, and the reason the
//!    reader is not `crossterm`'s, which makes the same guess and also loops on a zero-byte read or an `EIO` from a
//!    hung-up terminal). The same goes for DCS, APC, PM and SOS strings. `Ctrl-C` ends whatever is open, and a string
//!    that never ends is given up on after [`SEQUENCE_WAIT`] or [`MAX_STRING`] bytes.
//! 2. **The renderer's input parser** (`packages/terminal/tui/src/ink/input-parser.ts` and `parse-keypress.ts`, ported):
//!    the bytes of one read are cut into events, each escape sequence is one event, and the text between them is one
//!    event as well, except that `0x7f`, `0x08` and `0x03` are always events of their own. Each event is one key press.
//!    **Several keys that arrive in one read are therefore one input** (`jj` is the text `jj`, not two presses of `j`):
//!    a person typing cannot do that, a paste or a script can, and Node's app does nothing for such an input unless it
//!    is typing into its filter bar. A lone `ESC` waits [`ESCAPE_WAIT`] for the rest of a sequence before it is `Esc`.
//!
//! The key a press is: the `input` string and the flags Node's `useInput` hands its callback (see [`Key`]), nothing more.

use std::io;
use std::time::{Duration, Instant};

/// The keys that have a name in Node's key parser, as far as the live views tell them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Name {
    /// No name: typed text, or an `Alt` key that is not a letter or a digit.
    #[default]
    None,
    /// A letter, a digit or a control letter: named, and its text is the input.
    Text,
    /// `\r`.
    Return,
    /// `\n`, which Node names `enter` and does not count as `return`.
    Enter,
    Tab,
    Space,
    Backspace,
    Escape,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// Any other key with a name (insert, a function key, clear): it is a key press, and nothing acts on it.
    Other,
}

/// One key press: Node's `useInput` callback arguments, `(input, key)`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Key {
    /// What the press types: the text itself, the letter of a control key (`d` for `Ctrl-D`), nothing for a named key
    /// such as an arrow.
    pub input: String,
    pub name: Name,
    pub ctrl: bool,
    /// `Alt`: set for `ESC` and a letter or a digit, for a modified function key, and for `ESC` before a named key.
    pub meta: bool,
}

impl Key {
    /// Typed text with no modifier.
    pub fn text(input: &str) -> Key {
        Key { input: input.to_owned(), ..Key::default() }
    }

    /// A named key with no text.
    pub fn named(name: Name) -> Key {
        Key { name, ..Key::default() }
    }

    /// `Ctrl` and a letter.
    pub fn ctrl(letter: char) -> Key {
        Key { input: letter.to_string(), name: Name::Text, ctrl: true, meta: false }
    }

    /// The press the app exits on at once.
    pub fn is_ctrl_c(&self) -> bool {
        self.ctrl && self.input == "c"
    }
}

/// How much text a bracketed paste may hold before the decoder gives up on its end (a terminal that never sends it).
const MAX_PASTE: usize = 1 << 20;

/// What a string sequence may hold before the decoder gives up on it (a terminal that never ends one).
const MAX_STRING: usize = 4096;

/// How long a lone `ESC`, or the start of a control sequence, waits for the rest before it is a key of its own
/// (`pendingInputFlushDelayMilliseconds` of the renderer).
pub const ESCAPE_WAIT: Duration = Duration::from_millis(20);

/// How long text that starts above U+00FF is held back, each piece restarting the wait (`imeTimeout` of Node's `useInput`).
pub const IME_WAIT: Duration = Duration::from_millis(50);

/// How long the rest of a string may take to arrive before the decoder gives up on it. Only an `Alt` key (`ESC` and a
/// byte that opens a string) or a cut-off reply leaves one open, and until it closes every key would be swallowed,
/// `Ctrl-C` included.
pub const SEQUENCE_WAIT: Duration = Duration::from_millis(300);

const ESC: char = '\u{1b}';

// ---------------------------------------------------------------------------------------------------- the parser

fn is_csi_final(character: char) -> bool {
    ('\u{40}'..='\u{7e}').contains(&character)
}

fn is_csi_parameter_or_intermediate(character: char) -> bool {
    ('\u{20}'..='\u{3f}').contains(&character)
}

/// How far a sequence got.
enum Parsed {
    /// More input is needed.
    Pending,
    /// Not a sequence of this kind.
    No,
    /// The sequence ends before this index.
    Ends(usize),
}

fn parse_csi(input: &[char], start: usize, prefix: usize) -> Parsed {
    let payload = start + prefix + 1;
    let mut index = payload;

    // A bare `CSI M` opens a legacy (X10) mouse report: three raw bytes follow, whatever they are.
    if prefix == 1 && input.get(payload) == Some(&'M') {
        return if input.len() < payload + 4 { Parsed::Pending } else { Parsed::Ends(payload + 4) };
    }

    while let Some(&character) = input.get(index) {
        // Preserve legacy terminal function-key sequences like `ESC [ [ A` and `ESC [ [ 5 ~`.
        if character == '[' && index == payload {
            index += 1;

            continue;
        }

        // Shifted editing keys in rxvt end in `$`, which is normally a CSI intermediate byte.
        let rxvt_shift = character == '$' && index == payload + 1 && "235678".contains(input[payload]);

        if is_csi_final(character) || rxvt_shift {
            return Parsed::Ends(index + 1);
        }

        if !is_csi_parameter_or_intermediate(character) {
            return Parsed::No;
        }

        index += 1;
    }

    Parsed::Pending
}

fn parse_ss3(input: &[char], start: usize, prefix: usize) -> Parsed {
    for (offset, &character) in input[start + prefix + 1..].iter().enumerate() {
        if is_csi_final(character) {
            return Parsed::Ends(start + prefix + 1 + offset + 1);
        }

        // Modified SS3 keys (`ESC O 1 ; 5 A`) carry numbers separated by semicolons.
        if !character.is_ascii_digit() && character != ';' {
            return Parsed::No;
        }
    }

    Parsed::Pending
}

fn parse_control_sequence(input: &[char], start: usize, prefix: usize) -> Parsed {
    match input.get(start + prefix) {
        None => Parsed::Pending,
        Some('[') => parse_csi(input, start, prefix),
        Some('O') => parse_ss3(input, start, prefix),
        Some(_) => Parsed::No,
    }
}

/// The end of the sequence that starts with the `ESC` at `at`, or that more input is needed.
fn parse_escape_sequence(input: &[char], at: usize) -> Parsed {
    if at == input.len() - 1 {
        return Parsed::Pending;
    }

    if input[at + 1] == ESC {
        if at + 2 >= input.len() {
            return Parsed::Pending;
        }

        return match parse_control_sequence(input, at, 2) {
            Parsed::No => Parsed::Ends(at + 2),
            other => other,
        };
    }

    match parse_control_sequence(input, at, 1) {
        // `ESC` and one character: `Alt` with it.
        Parsed::No => Parsed::Ends(at + 2),
        other => other,
    }
}

/// Text with the characters `0x7f`, `0x08` and `0x03` cut out as events of their own.
fn split_control_bytes(text: &[char], events: &mut Vec<String>) {
    let mut start = 0;

    for (index, character) in text.iter().enumerate() {
        if matches!(character, '\u{7f}' | '\u{8}' | '\u{3}') {
            if index > start {
                events.push(text[start..index].iter().collect());
            }

            events.push(character.to_string());
            start = index + 1;
        }
    }

    if start < text.len() {
        events.push(text[start..].iter().collect());
    }
}

const PASTE_START: [char; 6] = [ESC, '[', '2', '0', '0', '~'];
const PASTE_END: [char; 6] = [ESC, '[', '2', '0', '1', '~'];

/// The events of `input` and what is left over because its end may be the start of a sequence. A bracketed paste is one event
/// of its own (its text, whole), which the caller reads as it reads any other text: `{ paste }` of the renderer's parser,
/// which its app hands to `useInput` when no `usePaste` is active.
fn parse_events(input: &[char]) -> (Vec<String>, String) {
    let mut events = Vec::new();
    let mut index = 0;

    while index < input.len() {
        let Some(offset) = input[index..].iter().position(|&character| character == ESC) else {
            split_control_bytes(&input[index..], &mut events);

            return (events, String::new());
        };
        let escape = index + offset;

        split_control_bytes(&input[index..escape], &mut events);

        match parse_escape_sequence(input, escape) {
            Parsed::Pending => return (events, input[escape..].iter().collect()),
            Parsed::Ends(end) => {
                if input[escape..end] == PASTE_START {
                    // Until the end marker arrives the paste is held back, with no wait of its own.
                    let Some(length) = input[end..].windows(PASTE_END.len()).position(|window| window == PASTE_END)
                    else {
                        // A paste that has not ended is over at a `Ctrl-C` in it (what follows is input again); otherwise it waits.
                        if let Some(at) = input[end..].iter().position(|&character| character == '\u{3}') {
                            index = end + at;

                            continue;
                        }

                        return (events, input[escape..].iter().collect());
                    };

                    events.push(input[end..end + length].iter().collect());
                    index = end + length + PASTE_END.len();

                    continue;
                }

                // A legacy mouse report is no input at all.
                if !input[escape..end].starts_with(&[ESC, '[', 'M']) {
                    events.push(input[escape..end].iter().collect());
                }

                index = end;
            }
            Parsed::No => unreachable!("an escape sequence always ends or waits"),
        }
    }

    (events, String::new())
}

/// The name of a key code such as `[A` (`keyName` of the renderer's parser).
fn key_name(code: &str) -> Name {
    match code {
        "[1~" | "[7~" | "[7$" | "[7^" | "[H" | "OH" => Name::Home,
        "[4~" | "[8~" | "[8$" | "[8^" | "[F" | "OF" => Name::End,
        "[5~" | "[5$" | "[5^" | "[[5~" => Name::PageUp,
        "[6~" | "[6$" | "[6^" | "[[6~" => Name::PageDown,
        "[3~" | "[3$" | "[3^" => Name::Delete,
        "[A" | "[a" | "OA" | "Oa" => Name::Up,
        "[B" | "[b" | "OB" | "Ob" => Name::Down,
        "[C" | "[c" | "OC" | "Oc" => Name::Right,
        "[D" | "[d" | "OD" | "Od" => Name::Left,
        "[Z" => Name::Tab,
        // insert, clear and the function keys
        "[2$" | "[2^" | "[2~" | "[E" | "[e" | "OE" | "Oe" | "[11~" | "[12~" | "[13~" | "[14~" | "[15~" | "[17~"
        | "[18~" | "[19~" | "[20~" | "[21~" | "[23~" | "[24~" | "[[A" | "[[B" | "[[C" | "[[D" | "[[E" | "[P" | "[Q"
        | "[R" | "[S" | "OP" | "OQ" | "OR" | "OS" => Name::Other,
        _ => Name::None,
    }
}

fn is_ctrl_code(code: &str) -> bool {
    matches!(code, "[2^" | "[3^" | "[5^" | "[6^" | "[7^" | "[8^" | "Oa" | "Ob" | "Oc" | "Od" | "Oe")
}

/// `functionKeyRe` of the renderer's parser on a whole event: the key code and the modifier number (`1` for none).
fn function_key(event: &[char]) -> Option<(String, u32)> {
    let mut index = 0;

    while event.get(index) == Some(&ESC) {
        index += 1;
    }

    if index == 0 {
        return None;
    }

    let attempt = |prefix: &str, from: usize| -> Option<(String, u32)> {
        let digits = |at: usize| event[at..].iter().take_while(|character| character.is_ascii_digit()).count();
        let number = |at: usize, length: usize| event[at..at + length].iter().collect::<String>().parse().unwrap_or(0);
        let first = digits(from);

        // `<digits>[;<digits>]` then `~`, `^` or `$`.
        if first > 0 {
            let mut at = from + first;
            let mut modifier = 1;

            if event.get(at) == Some(&';') {
                let second = digits(at + 1);

                if second > 0 {
                    modifier = number(at + 1, second);
                    at += 1 + second;
                }
            }

            if let Some(&punctuation) = event.get(at).filter(|character| matches!(character, '~' | '^' | '$')) {
                let code: String = event[from..from + first].iter().collect();

                return Some((format!("{prefix}{code}{punctuation}"), modifier));
            }
        }

        // `[1;]<digits>?` then a letter.
        let mut letter_at = Vec::new();

        if event.get(from) == Some(&'1') && event.get(from + 1) == Some(&';') {
            letter_at.push(from + 2);
        }

        letter_at.push(from);

        for start in letter_at {
            let length = digits(start);
            let at = start + length;

            if let Some(&letter) = event.get(at).filter(|character| character.is_ascii_alphabetic()) {
                let modifier = if length > 0 { number(start, length) } else { 1 };

                return Some((format!("{prefix}{letter}"), modifier));
            }
        }

        None
    };

    let first = *event.get(index)?;

    if matches!(first, 'O' | 'N' | '[') {
        if let Some(found) = attempt(&first.to_string(), index + 1) {
            return Some(found);
        }

        if first == '[' && event.get(index + 1) == Some(&'[') {
            return attempt("[[", index + 2);
        }
    }

    None
}

/// `controlSequenceRe`: `ESC` or `ESC ESC`, then `[` or `O`, then at least one more character.
fn is_control_sequence(characters: &[char]) -> bool {
    let escapes = characters.iter().take_while(|&&character| character == ESC).count();

    (1..=2).contains(&escapes) && matches!(characters.get(escapes), Some('[' | 'O')) && characters.len() > escapes + 1
}

/// Kitty keyboard protocol modifier bits (`kittyModifiers`), as the protocol sends them (the field minus one).
const KITTY_SHIFT_ALT: u32 = 2;
const KITTY_CTRL: u32 = 4;
const KITTY_META: u32 = 32;

/// The name of a kitty functional key with a number of its own (`kittyCodepointNames` of the renderer, the ones its app tells apart).
fn kitty_codepoint_name(codepoint: u32) -> Option<Name> {
    Some(match codepoint {
        9 => Name::Tab,
        27 => Name::Escape,
        127 => Name::Backspace,
        57_417 => Name::Left,
        57_418 => Name::Right,
        57_419 => Name::Up,
        57_420 => Name::Down,
        57_421 => Name::PageUp,
        57_422 => Name::PageDown,
        57_423 => Name::Home,
        57_424 => Name::End,
        57_426 => Name::Delete,
        // the lock keys, function keys beyond F12, the keypad, media keys, bare modifiers
        57_358..=57_363 | 57_376..=57_416 | 57_425 | 57_427..=57_454 => Name::Other,
        _ => return None,
    })
}

/// `parseKittyKeypress` and `parseKittySpecialKey` with the translation of `useInput`: `None` when the event is not a kitty one,
/// `Some(None)` when it is and nothing is typed or pressed (a key with no name and no text, an invalid code point).
fn kitty_key(event: &str) -> Option<Option<Key>> {
    let body = event.strip_prefix("\u{1b}[")?;

    // `CSI code[:shifted[:base]] [; modifiers[:type] [; text]] u`
    if let Some(body) = body.strip_suffix('u') {
        let mut fields = body.splitn(3, ';');
        let code = fields.next()?;
        let (number, rest) = code.split_once(':').map_or((code, None), |(number, rest)| (number, Some(rest)));

        if number.is_empty()
            || !number.bytes().all(|byte| byte.is_ascii_digit())
            || rest.is_some_and(|rest| !rest.bytes().all(|byte| byte.is_ascii_digit() || byte == b':'))
        {
            return None;
        }

        let modifier_field = fields.next();
        let text_field = fields.next();
        let (modifiers, type_ok) = match modifier_field {
            None => (None, true),
            Some(field) => {
                let (digits, kind) = field.split_once(':').map_or((field, None), |(digits, kind)| (digits, Some(kind)));

                (
                    Some(digits),
                    digits.bytes().all(|byte| byte.is_ascii_digit())
                        && kind.is_none_or(|kind| !kind.is_empty() && kind.bytes().all(|byte| byte.is_ascii_digit())),
                )
            }
        };

        if !type_ok
            || text_field.is_some_and(|text| text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit() || b == b':'))
        {
            return None;
        }

        let valid = |codepoint: u32| codepoint <= 0x10_ffff && !(0xd800..=0xdfff).contains(&codepoint);
        let mut codepoint: u32 = number.parse().unwrap_or(u32::MAX);

        // Keypad Enter is Return.
        if codepoint == 57_414 {
            codepoint = 13;
        }

        if !valid(codepoint) {
            return Some(None);
        }

        let modifiers =
            modifiers.and_then(|digits| digits.parse::<u32>().ok()).map_or(0, |value| value.saturating_sub(1));
        let text: Option<String> = text_field.map(|field| {
            field
                .split(':')
                .map(|part| part.parse::<u32>().ok().filter(|&cp| valid(cp)).and_then(char::from_u32).unwrap_or('?'))
                .collect()
        });
        let character = char::from_u32(codepoint).unwrap_or('?');
        let (name, printable) = if codepoint == 32 {
            (Name::Space, true)
        } else if codepoint == 13 {
            (Name::Return, true)
        } else if let Some(name) = kitty_codepoint_name(codepoint) {
            (name, false)
        } else if codepoint < 32 || (127..=159).contains(&codepoint) || (57_344..=63_743).contains(&codepoint) {
            // Control codes and reserved functional keys identify no printable character (`Ctrl-a` is `97` with the modifier).
            (Name::None, false)
        } else if character.is_ascii_alphanumeric() {
            (Name::Text, true)
        } else {
            (Name::None, true)
        };
        let text =
            if printable && text.as_deref().is_none_or(str::is_empty) { Some(character.to_string()) } else { text };
        let typed = if printable || text.is_some() { text.unwrap_or_default() } else { String::new() };
        // Only a key that has a name or types something is pressed.
        let has_name = name != Name::None || printable;

        if !has_name && typed.is_empty() {
            return Some(None);
        }

        let mut key = Key {
            input: typed,
            name,
            ctrl: modifiers & KITTY_CTRL != 0,
            meta: modifiers & (KITTY_SHIFT_ALT | KITTY_META) != 0,
        };

        if matches!(name, Name::Return) {
            key.input = "\r".to_owned();
        }

        return Some(Some(key));
    }

    // `CSI number [; modifiers [: type]] {letter|~}`: a functional key with kitty's modifier bits.
    let terminator = body.chars().last().filter(|c| c.is_ascii_alphabetic() || *c == '~')?;
    let inner = &body[..body.len() - 1];
    let (number, rest) = inner.split_once(';').map_or((inner, None), |(number, rest)| (number, Some(rest)));

    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    let modifiers = match rest {
        None => 0,
        Some(field) => {
            let (digits, kind) = field.split_once(':').map_or((field, None), |(digits, kind)| (digits, Some(kind)));

            if digits.is_empty()
                || !digits.bytes().all(|byte| byte.is_ascii_digit())
                || kind.is_some_and(|kind| kind.is_empty() || !kind.bytes().all(|byte| byte.is_ascii_digit()))
            {
                return None;
            }

            digits.parse::<u32>().unwrap_or(1).saturating_sub(1)
        }
    };
    let number: u32 = number.parse().ok()?;
    let name = if terminator == '~' {
        match number {
            3 => Name::Delete,
            5 => Name::PageUp,
            6 => Name::PageDown,
            7 => Name::Home,
            8 => Name::End,
            2 | 11..=15 | 17..=21 | 23 | 24 | 57_427 => Name::Other,
            _ => return None,
        }
    } else if number == 1 {
        match terminator {
            'A' => Name::Up,
            'B' => Name::Down,
            'C' => Name::Right,
            'D' => Name::Left,
            'F' => Name::End,
            'H' => Name::Home,
            'E' | 'P' | 'Q' | 'S' => Name::Other,
            _ => return None,
        }
    } else {
        return None;
    };

    Some(Some(Key {
        input: String::new(),
        name,
        ctrl: modifiers & KITTY_CTRL != 0,
        meta: modifiers & (KITTY_SHIFT_ALT | KITTY_META) != 0,
    }))
}

/// `parseKeypress` and the translation of `useInput` for one event: `None` for an event that is not delivered to the
/// app (a terminal's report with no key name, such as a focus change).
fn keypress(event: &str) -> Option<Key> {
    // The kitty keyboard protocol is read before the legacy forms.
    if let Some(key) = kitty_key(event) {
        return key;
    }

    let characters: Vec<char> = event.chars().collect();
    let alt = characters.first() == Some(&ESC) && characters.len() == 2;
    let mut key = Key { input: event.to_owned(), ..Key::default() };

    match event {
        "\r" | "\u{1b}\r" => key.name = Name::Return,
        "\u{1b}OM" => {
            key.name = Name::Return;
            key.input = "\r".to_owned();
        }
        "\n" => key.name = Name::Enter,
        "\t" | "\u{1b}\t" => {
            key.name = Name::Tab;
            key.meta = alt;
        }
        " " | "\u{1b} " => {
            key.name = Name::Space;
            key.meta = alt;
        }
        "\u{8}" | "\u{1b}\u{8}" | "\u{7f}" | "\u{1b}\u{7f}" => {
            key.name = Name::Backspace;
            key.meta = alt;
        }
        "\u{1b}" | "\u{1b}\u{1b}" => {
            key.name = Name::Escape;
            key.meta = alt;
        }
        _ => {
            let last = *characters.last()?;

            if characters.len() <= 2 && last <= '\u{1f}' && (characters.len() == 1 || characters[0] == ESC) {
                // Ctrl and a letter, or punctuation (`0x1c` to `0x1f`), or Ctrl-Space (`NUL`); `ESC` before it is Alt.
                let code = last as u32;
                let letter = char::from_u32(if code <= 26 { code + 96 } else { code + 64 }).unwrap_or(' ');

                key.name = Name::Text;
                key.ctrl = true;
                key.meta = alt;
                key.input = if code == 0 { " ".to_owned() } else { letter.to_string() };
            } else if characters.len() == 1 && (last.is_ascii_alphanumeric()) {
                key.name = Name::Text;
            } else if alt && characters[1].is_ascii_alphanumeric() {
                key.meta = true;
            } else if let Some((code, modifier)) = function_key(&characters) {
                let modifier = modifier.saturating_sub(1);

                key.ctrl = modifier & 4 != 0 || is_ctrl_code(&code);
                key.meta = modifier & 10 != 0;
                key.name = key_name(&code);
            }
        }
    }

    // `nonAlphanumericKeys`: a key with one of these names types nothing (`Tab` is one, `Return` and `Space` are not).
    if matches!(
        key.name,
        Name::Tab
            | Name::Backspace
            | Name::Delete
            | Name::Up
            | Name::Down
            | Name::Left
            | Name::Right
            | Name::Home
            | Name::End
            | Name::PageUp
            | Name::PageDown
            | Name::Other
    ) {
        key.input.clear();
    }

    // The `ESC` that begins an `Alt` key is not text.
    if key.input.starts_with(ESC) {
        key.input.remove(0);
    }

    if key.name == Name::None && (is_control_sequence(&characters) || key.input.is_empty()) {
        // A report the terminal sent (focus in or out, a cursor position, a mouse report) has no key name and is not typing.
        return None;
    }

    Some(key)
}

/// The renderer's parser: bytes of reads in, key presses out, with what may be the start of a sequence kept back.
#[derive(Default)]
struct Parser {
    pending: String,
    /// Text that starts above U+00FF, held back for [`IME_WAIT`] (Node's `IMECompositionBuffer`: an input method's composition comes in
    /// pieces), and when the last piece came.
    ime: String,
    ime_since: Option<Instant>,
}

impl Parser {
    fn push(&mut self, text: &str, keys: &mut Vec<Key>) {
        let mut text = text;

        // A paste that has not ended is held back with no wait of its own, so `Ctrl-C` ends it (what follows it is input again), and
        // one that grows past [`MAX_PASTE`] is given up on: a terminal that never closes one must not make every key dead. (Node keeps
        // such a paste for ever: a deliberate difference.)
        if self.pending.starts_with("\u{1b}[200~") {
            let ends = format!("{}{text}", self.pending).contains("\u{1b}[201~");

            if let Some(at) = text.find('\u{3}').filter(|_| !ends) {
                self.pending.clear();
                text = &text[at..];
            } else if self.pending.len() + text.len() > MAX_PASTE {
                self.pending.clear();

                return;
            }
        }

        let input: Vec<char> = std::mem::take(&mut self.pending).chars().chain(text.chars()).collect();
        let (events, pending) = parse_events(&input);

        self.pending = pending;

        for event in &events {
            // `isIMEInput`: the first character decides, and a first character above U+00FF makes the whole event composition.
            if event.chars().next().is_some_and(|first| u32::from(first) > 0xff) {
                self.ime.push_str(event);
                self.ime_since = Some(Instant::now());

                continue;
            }

            // Anything else flushes what was held back first, and is looked at with it in the same turn.
            self.flush_ime(keys);
            keys.extend(keypress(event));
        }
    }

    /// What was held back as composition is typed, as one input with no key flags.
    fn flush_ime(&mut self, keys: &mut Vec<Key>) {
        self.ime_since = None;

        if !self.ime.is_empty() {
            keys.push(Key::text(&std::mem::take(&mut self.ime)));
        }
    }

    fn has_pending(&self) -> bool {
        // Not while the marker of a paste is being assembled (`ESC [ 2 0 0` and then `~`) or the end of one awaited: no wait.
        self.pending.starts_with(ESC) && !self.pending.starts_with("\u{1b}[200~") && self.pending != "\u{1b}[200"
    }

    /// The wait is over: what was kept back is a key (a lone `ESC` is `Esc`).
    fn flush(&mut self, keys: &mut Vec<Key>) {
        if self.has_pending() {
            // The text held back as composition goes first: Node's flush of the `ESC` goes through the same input as any other.
            self.flush_ime(keys);

            let pending = std::mem::take(&mut self.pending);

            // A cut-off mouse report is dropped, as the rest of one is.
            if !pending.starts_with("\u{1b}[M") {
                keys.extend(keypress(&pending));
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------ the decoder

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Filter {
    #[default]
    Ground,
    /// An `ESC` is held back: it may open a string.
    Escape,
    /// In a string (`ESC ]`, `P`, `_`, `^`, `X`): until `BEL` or `ESC \`.
    Text,
    /// In a string, after an `ESC`.
    TextEscape,
}

#[derive(Default)]
pub struct Decoder {
    filter: Filter,
    string_length: usize,
    /// The byte after the `ESC` that opened the string being swallowed (`]`, `P`, `_`, `^` or `X`).
    opener: u8,
    /// Bytes of a UTF-8 character begun and not yet complete.
    partial: Vec<u8>,
    parser: Parser,
}

impl Decoder {
    /// Decodes one read.
    pub fn feed(&mut self, bytes: &[u8], keys: &mut Vec<Key>) {
        let mut clean = Vec::with_capacity(bytes.len());

        for &byte in bytes {
            self.filter_byte(byte, &mut clean);
        }

        self.push(&clean, keys);
    }

    fn filter_byte(&mut self, byte: u8, clean: &mut Vec<u8>) {
        // `Ctrl-C` ends whatever is open and is a key: a string the terminal never finished must not make it dead.
        if byte == 0x03 && matches!(self.filter, Filter::Text | Filter::TextEscape) {
            self.filter = Filter::Ground;
            clean.push(byte);

            return;
        }

        match self.filter {
            Filter::Ground => {
                if byte == 0x1b {
                    self.filter = Filter::Escape;
                } else {
                    clean.push(byte);
                }
            }
            Filter::Escape => match byte {
                b']' | b'P' | b'_' | b'^' | b'X' => {
                    self.filter = Filter::Text;
                    self.string_length = 0;
                    self.opener = byte;
                }
                _ => {
                    clean.push(0x1b);
                    self.filter = Filter::Ground;
                    self.filter_byte(byte, clean);
                }
            },
            Filter::Text => match byte {
                0x07 | 0x18 | 0x1a => self.filter = Filter::Ground,
                0x1b => self.filter = Filter::TextEscape,
                _ => {
                    self.string_length += 1;

                    if self.string_length > MAX_STRING {
                        self.filter = Filter::Ground;
                    }
                }
            },
            Filter::TextEscape => {
                if byte == b'\\' {
                    self.filter = Filter::Ground;
                } else {
                    // The string ended without its terminator and a new sequence began.
                    self.filter = Filter::Escape;
                    self.filter_byte(byte, clean);
                }
            }
        }
    }

    /// Text from bytes, keeping the start of a character a read cut in two for the next one.
    fn push(&mut self, bytes: &[u8], keys: &mut Vec<Key>) {
        self.partial.extend_from_slice(bytes);

        let mut text = String::new();
        let mut rest = std::mem::take(&mut self.partial);

        loop {
            match std::str::from_utf8(&rest) {
                Ok(valid) => {
                    text.push_str(valid);

                    break;
                }
                Err(error) => {
                    let (valid, tail) = rest.split_at(error.valid_up_to());

                    text.push_str(std::str::from_utf8(valid).unwrap_or_default());

                    match error.error_len() {
                        // The end of the read is the start of a character.
                        None => {
                            self.partial = tail.to_vec();

                            break;
                        }
                        Some(length) => {
                            text.push('\u{fffd}');
                            rest = tail[length..].to_vec();
                        }
                    }
                }
            }
        }

        if !text.is_empty() {
            self.parser.push(&text, keys);
        }
    }

    /// When the text held back as composition is typed if nothing else comes first.
    pub fn ime_deadline(&self) -> Option<Instant> {
        self.parser.ime_since.map(|since| since + IME_WAIT)
    }

    /// The composition wait is over.
    pub fn flush_ime(&mut self, keys: &mut Vec<Key>) {
        self.parser.flush_ime(keys);
    }

    /// How long the reader may wait for the rest of what it has read: `None` in the middle of nothing.
    pub fn pending_wait(&self) -> Option<Duration> {
        match self.filter {
            Filter::Text | Filter::TextEscape => Some(SEQUENCE_WAIT),
            Filter::Escape => Some(ESCAPE_WAIT),
            Filter::Ground if self.parser.has_pending() => Some(ESCAPE_WAIT),
            Filter::Ground => None,
        }
    }

    /// Bytes arrive after the wait of a held-back `ESC` ran out: Node's timer has run by then, so the `ESC` is a key of its own before these
    /// bytes. Not for what this decoder swallows (the tail of a string that a terminal's reply left open stays swallowed, and an `ESC`
    /// before a byte that opens a string stays, as such a reply's start may have been cut by a stalled loop).
    pub fn expire_before(&mut self, next: &[u8], keys: &mut Vec<Key>) {
        match self.filter {
            Filter::Ground if self.parser.has_pending() => self.timed_out(keys),
            Filter::Escape if !matches!(next.first(), Some(b']' | b'P' | b'_' | b'^' | b'X')) => self.timed_out(keys),
            _ => {}
        }
    }

    /// The wait for the rest of a sequence is over: a lone `ESC` is the `Esc` key, the start of a control sequence is
    /// what it is, and a string that never ended is dropped (unless nothing followed its opener: that was an `Alt` key,
    /// `Alt-]` for instance, and Node types the character).
    pub fn timed_out(&mut self, keys: &mut Vec<Key>) {
        match self.filter {
            Filter::Text if self.string_length == 0 => {
                self.filter = Filter::Ground;
                self.push(&[0x1b, self.opener], keys);
                self.parser.flush(keys);
            }
            Filter::Text | Filter::TextEscape => self.filter = Filter::Ground,
            Filter::Escape => {
                self.filter = Filter::Ground;
                self.push(&[0x1b], keys);
                self.parser.flush(keys);
            }
            Filter::Ground => self.parser.flush(keys),
        }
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
    /// When the bytes the decoder is holding back arrived: the wait for the rest of a sequence is counted from there, not
    /// from the start of each call of [`Reader::wait`] (a call that a task's output wakes every few milliseconds would
    /// otherwise start the 20 ms wait of a lone `ESC` anew every time and the `Esc` key would never come).
    #[cfg_attr(not(unix), allow(dead_code))]
    pending_since: Option<Instant>,
    /// Bytes that were read in the same wake as an overdue `ESC` or composition: Node's timer and its next read are two turns, so the
    /// bytes are decoded by the next call, after the keys of the timer were looked at.
    #[cfg_attr(not(unix), allow(dead_code))]
    stash: Vec<u8>,
}

impl Reader {
    /// A reader on standard input.
    pub fn stdin() -> Self {
        Reader { fd: 0, decoder: Decoder::default(), pending_since: None, stash: Vec::new() }
    }

    /// Waits up to `timeout` (`None`: until something happens) for input and decodes what arrives into `keys`. `wake` are
    /// descriptors that signal handlers (and the thread that runs the tasks) write to: when one becomes readable the wait ends
    /// with [`Wake::Interrupted`].
    #[cfg(unix)]
    pub fn wait(&mut self, timeout: Option<Duration>, wake: [Option<i32>; 2], keys: &mut Vec<Key>) -> Wake {
        // What came with an overdue timer is decoded now, in a turn of its own.
        if !self.stash.is_empty() {
            let bytes = std::mem::take(&mut self.stash);

            self.decoder.feed(&bytes, keys);
            self.note_pending();

            return Wake::Read;
        }

        // A lone `ESC` is the `Esc` key unless the rest of its sequence arrives at once, and a sequence left open is dropped:
        // the decoder's own limit and the caller's are separate deadlines.
        let caller_deadline = timeout.map(|limit| Instant::now() + limit);
        let escape_deadline = self.decoder_deadline();
        let ime_deadline = self.decoder.ime_deadline();
        let decoder_deadline = match (escape_deadline, ime_deadline) {
            (Some(escape), Some(ime)) => Some(escape.min(ime)),
            (escape, ime) => escape.or(ime),
        };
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
                libc::pollfd { fd: wake[0].unwrap_or(-1), events: libc::POLLIN, revents: 0 },
                libc::pollfd { fd: wake[1].unwrap_or(-1), events: libc::POLLIN, revents: 0 },
            ];

            // SAFETY: three valid `pollfd`s (a negative descriptor is ignored by `poll`).
            let ready = unsafe { libc::poll(polls.as_mut_ptr(), 3, millis) };

            if ready < 0 {
                return if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    Wake::Interrupted
                } else {
                    Wake::Closed
                };
            }

            // A descriptor that cannot be polled (`POLLNVAL`, as `/dev/tty` is on some systems) would make the `read` below
            // block with no timeout: end the view instead.
            if polls[0].revents & libc::POLLNVAL != 0 {
                return Wake::Closed;
            }

            // What the terminal sent is read before anything else is looked at: a task that prints all the time makes the
            // wake-up descriptors readable at every call, and keys that wait behind them (a `Ctrl-C` among them) would starve.
            if polls[0].revents != 0 {
                let mut bytes = [0_u8; 65536];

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

                // A held-back `ESC` whose wait is already over is a key of its own before these bytes: the timer of Node's loop runs
                // before its reads, so an `ESC` and a key that arrives a moment after the wait are two keys, not an `Alt` key.
                let before = keys.len();

                if ime_deadline.is_some_and(|end| Instant::now() >= end) {
                    self.decoder.flush_ime(keys);
                }

                if escape_deadline.is_some_and(|end| Instant::now() >= end) {
                    self.decoder.expire_before(&bytes[..read as usize], keys);
                }

                // The keys of the timer are a turn of their own: the bytes are decoded by the next call.
                if keys.len() > before {
                    self.stash = bytes[..read as usize].to_vec();
                    self.note_pending();

                    return Wake::Read;
                }

                self.decoder.feed(&bytes[..read as usize], keys);
                self.note_pending();

                return Wake::Read;
            }

            // The time a held-back `ESC` or an open sequence may wait is over, however often the wait was woken meanwhile.
            let now = Instant::now();
            let mut fired = false;

            if ime_deadline.is_some_and(|end| now >= end) {
                self.decoder.flush_ime(keys);
                fired = true;
            }

            if escape_deadline.is_some_and(|end| now >= end) {
                self.decoder.timed_out(keys);
                self.note_pending();
                fired = true;
            }

            if fired {
                return Wake::Read;
            }

            if (polls[1].revents | polls[2].revents) & libc::POLLIN != 0 {
                return Wake::Interrupted;
            }

            if ready == 0 {
                // An earlier limit of the caller is a plain timeout.
                return Wake::Timeout;
            }
        }
    }

    /// When the decoder's own wait for the rest of a sequence ends, if it is waiting.
    #[cfg(unix)]
    fn decoder_deadline(&self) -> Option<Instant> {
        let wait = self.decoder.pending_wait()?;

        Some(self.pending_since.unwrap_or_else(Instant::now) + wait)
    }

    /// Notes when what the decoder holds back arrived: now if it holds something, nothing otherwise.
    #[cfg(unix)]
    fn note_pending(&mut self) {
        self.pending_since = self.decoder.pending_wait().map(|_| Instant::now());
    }

    /// Windows has no live view yet: its input is always "closed".
    #[cfg(not(unix))]
    pub fn wait(&mut self, _timeout: Option<Duration>, _wake: [Option<i32>; 2], _keys: &mut Vec<Key>) -> Wake {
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

    fn named(name: Name) -> Key {
        Key::named(name)
    }

    #[test]
    fn a_bracketed_paste_is_one_input_of_its_text_whole() {
        // The text, newline and escape sequences in it included; a key that is in it is no key.
        assert_eq!(decode(&[b"\x1b[200~hello world\x1b[201~"]), [Key::text("hello world")]);
        assert_eq!(decode(&[b"\x1b[200~x\ny\x1b[201~"]), [Key::text("x\ny")]);
        assert_eq!(decode(&[b"\x1b[200~aqb?rRc\x1b[201~"]), [Key::text("aqb?rRc")]);
        assert_eq!(decode(&[b"\x1b[200~p\x1b[Aq\x1b[201~"]), [Key::text("p\u{1b}[Aq")]);
        // A single character is the key it is, as `useInput` gets it; nothing at all is no input.
        assert_eq!(decode(&[b"\x1b[200~q\x1b[201~"]), [Key { input: "q".into(), name: Name::Text, ..Key::default() }]);
        assert_eq!(decode(&[b"\x1b[200~\x1b[201~"]), []);
        // Keys before and after it are theirs.
        assert_eq!(
            decode(&[b"a\x1b[200~bc\x1b[201~\x1b[A"]),
            [Key { input: "a".into(), name: Name::Text, ..Key::default() }, Key::text("bc"), named(Name::Up)]
        );
    }

    #[test]
    fn a_paste_cut_across_reads_waits_for_its_end_and_no_wait_of_an_escape_runs() {
        let mut decoder = Decoder::default();
        let mut keys = Vec::new();

        for chunk in [&b"\x1b[20"[..], b"0~first ", b"second", b"\x1b[20", b"1~"] {
            decoder.feed(chunk, &mut keys);
        }

        assert_eq!(keys, [Key::text("first second")]);

        // While the paste is open (or its marker is being written) no `ESC` wait is running.
        let mut decoder = Decoder::default();
        let mut keys = Vec::new();

        decoder.feed(b"\x1b[200~abc", &mut keys);

        assert!(keys.is_empty());
        assert_eq!(decoder.pending_wait(), None);
    }

    #[test]
    fn kitty_keys_are_read_as_the_renderer_reads_them() {
        let text = |text: &str, name| Key { input: text.into(), name, ..Key::default() };

        // Printable keys: the text is the character (or the associated text), the modifiers are the protocol's.
        assert_eq!(decode(&[b"\x1b[106u"]), [text("j", Name::Text)]);
        assert_eq!(decode(&[b"\x1b[47u"]), [text("/", Name::None)]);
        assert_eq!(decode(&[b"\x1b[106;2u"]), [text("j", Name::Text)], "shift is not the character's case");
        assert_eq!(decode(&[b"\x1b[97;5u"]), [Key { input: "a".into(), name: Name::Text, ctrl: true, meta: false }]);
        assert_eq!(decode(&[b"\x1b[97;3u"]), [Key { input: "a".into(), name: Name::Text, ctrl: false, meta: true }]);
        assert_eq!(decode(&[b"\x1b[97;1;98:99u"]), [text("bc", Name::Text)]);
        assert_eq!(decode(&[b"\x1b[32u"]), [text(" ", Name::Space)]);
        assert_eq!(decode(&[b"\x1b[13u"]), [text("\r", Name::Return)]);
        assert_eq!(decode(&[b"\x1b[57414u"]), [text("\r", Name::Return)], "keypad enter");
        // Named keys type nothing.
        assert_eq!(decode(&[b"\x1b[27u"]), [named(Name::Escape)]);
        assert_eq!(decode(&[b"\x1b[9u"]), [named(Name::Tab)]);
        assert_eq!(decode(&[b"\x1b[127u"]), [named(Name::Backspace)]);
        assert_eq!(decode(&[b"\x1b[57419u"]), [named(Name::Up)]);
        assert_eq!(decode(&[b"\x1b[1;1:1A"]), [named(Name::Up)]);
        assert_eq!(decode(&[b"\x1b[3;1:3~"]), [named(Name::Delete)]);
        assert_eq!(decode(&[b"\x1b[1;5A"]), [Key { ctrl: true, ..named(Name::Up) }]);
        // No name and no text: nothing is pressed (a control code, a code point that is none).
        assert_eq!(decode(&[b"\x1b[1u"]), []);
        assert_eq!(decode(&[b"\x1b[1114112u"]), []);
        assert_eq!(decode(&[b"\x1b[55296u"]), []);
        // A reply to the terminal query is no key; `CSI 1 ; 5 R` is not a kitty key either (`R` is not one of its letters), and the
        // legacy table reads it as Ctrl-F3, as Node's does.
        assert_eq!(decode(&[b"\x1b[?0u"]), []);
        assert_eq!(decode(&[b"\x1b[1;5R"]), [Key { ctrl: true, ..named(Name::Other) }]);
    }

    #[test]
    fn ctrl_c_ends_an_open_paste_and_a_paste_that_never_ends_is_given_up_on() {
        let mut decoder = Decoder::default();
        let mut keys = Vec::new();

        decoder.feed(b"\x1b[200~abc", &mut keys);
        decoder.feed(b"\x03", &mut keys);

        assert_eq!(keys, [Key::ctrl('c')], "the paste is over and Ctrl-C is a key");

        let mut keys = Vec::new();

        decoder.feed(b"j", &mut keys);

        assert_eq!(keys, [Key { input: "j".into(), name: Name::Text, ..Key::default() }], "input is input again");

        let mut decoder = Decoder::default();
        let mut keys = Vec::new();

        decoder.feed(b"\x1b[200~", &mut keys);

        // Sixteen reads of 64 KiB are the limit; what comes after them is input again.
        for _ in 0..16 {
            decoder.feed(&[b'x'; 65_536], &mut keys);
        }

        assert!(keys.is_empty(), "the paste is still open at the limit");

        decoder.feed(&[b'x'; 65_536], &mut keys);
        keys.clear();
        decoder.feed(b"j", &mut keys);

        assert_eq!(keys, [Key { input: "j".into(), name: Name::Text, ..Key::default() }]);
    }

    #[test]
    fn text_above_latin_1_is_held_back_as_one_input_until_something_else_comes_or_the_wait_is_over() {
        let mut decoder = Decoder::default();
        let mut keys = Vec::new();

        // Pieces of a composition are kept, with the wait running.
        decoder.feed("日".as_bytes(), &mut keys);
        decoder.feed("本".as_bytes(), &mut keys);

        assert!(keys.is_empty());
        assert!(decoder.ime_deadline().is_some());

        // Another input flushes them first, as one input, and is read in the same turn: the order is the order typed.
        decoder.feed(b"x", &mut keys);

        assert_eq!(keys, [Key::text("日本"), Key { input: "x".into(), name: Name::Text, ..Key::default() }]);
        assert!(decoder.ime_deadline().is_none());

        // The event's first character decides: text that starts below is no composition, whatever follows.
        let mut keys = Vec::new();

        decoder.feed("x日".as_bytes(), &mut keys);

        assert_eq!(keys, [Key::text("x日")]);

        // A composition that starts high takes the ASCII behind it with it.
        let mut keys = Vec::new();

        decoder.feed("日x".as_bytes(), &mut keys);
        decoder.flush_ime(&mut keys);

        assert_eq!(keys, [Key::text("日x")]);
        assert!(decoder.ime_deadline().is_none());

        // Latin-1 (`Option` on a Mac) is no composition.
        let mut keys = Vec::new();

        decoder.feed("é".as_bytes(), &mut keys);

        assert_eq!(keys, [Key::text("é")]);
    }

    #[cfg(unix)]
    #[test]
    fn a_composition_is_typed_when_its_wait_is_over_and_before_a_key_that_comes_after_it() {
        let mut fds = [0_i32; 2];

        // SAFETY: `pipe` fills two descriptors on success.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);

        let mut reader = Reader { fd: fds[0], decoder: Decoder::default(), pending_since: None, stash: Vec::new() };
        let mut keys = Vec::new();
        let write = |bytes: &[u8]| {
            // SAFETY: writes bytes to the pipe this test owns.
            unsafe { libc::write(fds[1], bytes.as_ptr().cast(), bytes.len()) };
        };

        write("日".as_bytes());
        assert_eq!(reader.wait(Some(Duration::from_millis(500)), [None, None], &mut keys), Wake::Read);
        assert!(keys.is_empty());

        // Nothing else comes: the wait ends it.
        assert_eq!(reader.wait(Some(Duration::from_millis(500)), [None, None], &mut keys), Wake::Read);
        assert_eq!(keys, [Key::text("日")]);

        // A key that comes after the wait finds the composition typed already, and is a key of its own.
        keys.clear();
        write("本".as_bytes());
        assert_eq!(reader.wait(Some(Duration::from_millis(500)), [None, None], &mut keys), Wake::Read);
        std::thread::sleep(IME_WAIT + Duration::from_millis(30));
        write(b"x");
        assert_eq!(reader.wait(Some(Duration::from_millis(500)), [None, None], &mut keys), Wake::Read);
        assert_eq!(keys, [Key::text("本")], "the composition is typed in a turn of its own");
        assert_eq!(reader.wait(Some(Duration::from_millis(500)), [None, None], &mut keys), Wake::Read);
        assert_eq!(keys, [Key::text("本"), Key { input: "x".into(), name: Name::Text, ..Key::default() }]);

        // SAFETY: closes the descriptors this test made.
        unsafe {
            libc::close(fds[0]);
            libc::close(fds[1]);
        }
    }

    #[test]
    fn a_timed_out_escape_comes_after_the_composition_typed_ahead_of_it() {
        let mut decoder = Decoder::default();
        let mut keys = Vec::new();

        decoder.feed("日".as_bytes(), &mut keys);
        decoder.feed(b"\x1b", &mut keys);
        decoder.timed_out(&mut keys);

        assert_eq!(keys, [Key::text("日"), named(Name::Escape)]);
    }

    #[test]
    fn a_ctrl_c_ends_a_paste_that_has_no_end_in_the_same_read_and_is_text_inside_one_that_has() {
        let mut decoder = Decoder::default();
        let mut keys = Vec::new();

        decoder.feed(b"\x1b[200~abc\x03", &mut keys);

        assert_eq!(keys, [Key::ctrl('c')]);

        // A terminated paste that spans reads keeps its `Ctrl-C` as text.
        let mut decoder = Decoder::default();
        let mut keys = Vec::new();

        decoder.feed(b"\x1b[200~ab", &mut keys);
        decoder.feed(b"\x03c\x1b[201~", &mut keys);

        assert_eq!(keys, [Key::text("ab\u{3}c")]);
    }

    #[cfg(unix)]
    #[test]
    fn an_overdue_escape_that_a_string_reply_began_is_not_a_key() {
        // The start of a colour reply (`ESC ] 11 ; ...`) cut across reads by a loop that stalled past the wait stays swallowed.
        let mut decoder = Decoder::default();
        let mut keys = Vec::new();

        decoder.feed(b"\x1b", &mut keys);
        decoder.expire_before(b"]11;rgb:0000/0000/0000\x07", &mut keys);
        decoder.feed(b"]11;rgb:0000/0000/0000\x07", &mut keys);

        assert!(keys.is_empty(), "{keys:?}");

        // A string whose tail is still coming in stays swallowed too.
        let mut decoder = Decoder::default();

        decoder.feed(b"\x1b]11;rgb:0000", &mut keys);
        decoder.expire_before(b"/0000/0000\x07", &mut keys);
        decoder.feed(b"/0000/0000\x07", &mut keys);

        assert!(keys.is_empty(), "{keys:?}");

        // Any other byte after an overdue `ESC`: the `ESC` is `Esc`.
        let mut decoder = Decoder::default();

        decoder.feed(b"\x1b", &mut keys);
        decoder.expire_before(b"j", &mut keys);
        decoder.feed(b"j", &mut keys);

        assert_eq!(keys, [named(Name::Escape), Key { input: "j".into(), name: Name::Text, ..Key::default() }]);
    }

    #[cfg(unix)]
    #[test]
    fn an_escape_whose_wait_is_over_is_a_key_before_bytes_that_arrive_after_it() {
        let mut fds = [0_i32; 2];

        // SAFETY: `pipe` fills two descriptors on success.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);

        let mut reader = Reader { fd: fds[0], decoder: Decoder::default(), pending_since: None, stash: Vec::new() };
        let mut keys = Vec::new();

        // SAFETY: writes bytes to the pipe this test owns.
        unsafe { libc::write(fds[1], b"\x1b".as_ptr().cast(), 1) };
        assert_eq!(reader.wait(Some(Duration::from_millis(500)), [None, None], &mut keys), Wake::Read);
        assert!(keys.is_empty(), "the ESC is held back");

        // The wait of the ESC runs out and only then does the next key arrive, both ready when the reader looks.
        std::thread::sleep(ESCAPE_WAIT + Duration::from_millis(30));
        // SAFETY: as above.
        unsafe { libc::write(fds[1], b"j".as_ptr().cast(), 1) };
        assert_eq!(reader.wait(Some(Duration::from_millis(500)), [None, None], &mut keys), Wake::Read);
        assert_eq!(keys, [named(Name::Escape)], "the timer's key is a turn of its own");
        assert_eq!(reader.wait(Some(Duration::from_millis(500)), [None, None], &mut keys), Wake::Read);
        assert_eq!(
            keys,
            [Key { meta: false, ..named(Name::Escape) }, Key { input: "j".into(), name: Name::Text, ..Key::default() }],
            "Esc and j, not Alt-j"
        );

        // SAFETY: closes the descriptors this test made.
        unsafe {
            libc::close(fds[0]);
            libc::close(fds[1]);
        }
    }

    #[test]
    fn printable_and_control_bytes_are_keys() {
        assert_eq!(decode(&[b"q"]), [Key { input: "q".into(), name: Name::Text, ..Key::default() }]);
        assert_eq!(decode(&[b"Q"])[0].input, "Q");
        assert_eq!(decode(&[b"\x03"]), [Key::ctrl('c')]);
        assert!(decode(&[b"\x03"])[0].is_ctrl_c());
        assert_eq!(decode(&[b"\x15"]), [Key::ctrl('u')]);
        assert_eq!(decode(&[b"\x04"]), [Key::ctrl('d')]);
        assert_eq!(decode(&[b"\r"]), [Key { input: "\r".into(), name: Name::Return, ..Key::default() }]);
        assert_eq!(decode(&[b"\n"]), [Key { input: "\n".into(), name: Name::Enter, ..Key::default() }]);
        assert_eq!(decode(&[b"\t"]), [named(Name::Tab)], "Tab is one of the keys that type nothing");
        assert_eq!(decode(&[b" "]), [Key { input: " ".into(), name: Name::Space, ..Key::default() }]);
        assert_eq!(decode(&[b"\x7f"]), [named(Name::Backspace)], "a named key types nothing");
        assert_eq!(decode(&[b"\x08"]), [named(Name::Backspace)]);
        assert_eq!(decode(&["é".as_bytes()])[0].input, "é");
        assert_eq!(decode(&[&"é".as_bytes()[..1], &"é".as_bytes()[1..]])[0].input, "é", "split inside a character");
    }

    #[test]
    fn the_bytes_of_one_read_are_one_input_but_for_the_control_bytes_that_are_always_alone() {
        let keys = decode(&[b"qq"]);

        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].input, "qq", "two keys in one read are the text `qq`, as in Node");
        assert_eq!(decode(&[b"j", b"j"]).len(), 2, "two reads are two keys");

        let keys = decode(&[b"ab\x7fcd\x03e"]);

        assert_eq!(
            keys.iter().map(|key| key.input.as_str()).collect::<Vec<_>>(),
            ["ab", "", "cd", "c", "e"],
            "0x7f and 0x03 are events of their own"
        );
        assert_eq!(decode(&[b"j\x1b[Bk"]).len(), 3, "a sequence ends the text on both sides");
    }

    #[test]
    fn a_control_sequence_is_one_key_whatever_its_length() {
        assert_eq!(decode(&[b"\x1b[A"]), [named(Name::Up)]);
        assert_eq!(decode(&[b"\x1b[B"]), [named(Name::Down)]);
        assert_eq!(decode(&[b"\x1bOB"]), [named(Name::Down)], "application mode arrows");
        assert_eq!(decode(&[b"\x1b[H"]), [named(Name::Home)]);
        assert_eq!(decode(&[b"\x1b[F"]), [named(Name::End)]);
        assert_eq!(decode(&[b"\x1b[1~"]), [named(Name::Home)]);
        assert_eq!(decode(&[b"\x1b[4~"]), [named(Name::End)]);
        assert_eq!(decode(&[b"\x1b[5~"]), [named(Name::PageUp)]);
        assert_eq!(decode(&[b"\x1b[6~"]), [named(Name::PageDown)]);
        assert_eq!(decode(&[b"\x1b[3~"]), [named(Name::Delete)]);
        assert_eq!(decode(&[b"\x1b[Z"]), [named(Name::Tab)], "shift-tab is tab");
        assert_eq!(decode(&[b"\x1b[C"]), [named(Name::Right)]);
        assert_eq!(decode(&[b"\x1b[D"]), [named(Name::Left)]);
        assert_eq!(decode(&[b"\x1b[15~"]), [named(Name::Other)], "F5 is a key with no action");
        assert_eq!(decode(&[b"\x1bOP"]), [named(Name::Other)], "F1");

        let ctrl_right = decode(&[b"\x1b[1;5C"]);

        assert_eq!(
            (ctrl_right[0].name, ctrl_right[0].ctrl),
            (Name::Right, true),
            "the modifier is a flag, not another key"
        );
        assert_eq!(decode(&[b"\x1b[5~j"]).len(), 2);
        assert_eq!(
            decode(&[b"\x1b", b"[", b"B", b"j"]).iter().map(|key| key.name).collect::<Vec<_>>(),
            [Name::Down, Name::Text],
            "split at every byte"
        );
    }

    #[test]
    fn reports_with_no_key_name_are_not_input() {
        assert_eq!(decode(&[b"\x1b[I"]), [], "focus in");
        assert_eq!(decode(&[b"\x1b[<0;10;5M"]), [], "a mouse report");
        assert_eq!(decode(&[b"\x1b[24;80R"]), [], "a cursor position");
        assert_eq!(decode(&[b"\x1b[?62;c"]), [], "a device-attributes answer");
        assert_eq!(decode(&[b"\x1b[200~"]), []);
        // A legacy mouse report is `ESC [ M` and three bytes, which may be any character; none of it is input.
        assert_eq!(decode(&[b"\x1b[M !!"]), []);
        assert_eq!(decode(&[b"\x1b[M", b" !", b"!x"]).len(), 1, "cut across reads, and the key after it is a key");
    }

    #[test]
    fn an_escape_and_a_character_is_alt_and_acts_as_the_character() {
        let alt_q = decode(&[b"\x1bq"]);

        assert_eq!((alt_q[0].input.as_str(), alt_q[0].meta, alt_q[0].ctrl), ("q", true, false));

        let alt_question = decode(&[b"\x1b?"]);

        assert_eq!(
            (alt_question[0].input.as_str(), alt_question[0].meta),
            ("?", false),
            "only a letter or a digit sets meta"
        );

        let alt_arrow = decode(&[b"\x1b\x1b[A"]);

        assert_eq!(alt_arrow[0].name, Name::Up);

        let mut decoder = Decoder::default();
        let mut keys = Vec::new();

        decoder.feed(b"\x1b\x1b", &mut keys);
        decoder.timed_out(&mut keys);
        assert_eq!(
            keys,
            [Key { input: "\u{1b}".into(), name: Name::Escape, meta: true, ctrl: false }],
            "a double escape is the escape key"
        );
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

        // Keys typed between replies are still keys.
        let mut mixed = b"q".to_vec();

        mixed.extend_from_slice(reply);
        mixed.extend_from_slice(b"x");
        mixed.extend_from_slice(reply_st);

        let keys = decode(&[&mixed]);

        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].input, "qx", "what is left is one read's text");
        assert_eq!(decode(&[reply, b"x"])[0].input, "x");
    }

    #[test]
    fn a_string_that_never_ends_is_given_up_on() {
        let mut bytes = b"\x1b]0;".to_vec();

        bytes.extend(std::iter::repeat_n(b'a', MAX_STRING + 10));
        bytes.push(b'q');

        let keys = decode(&[&bytes]);

        assert!(keys.last().unwrap().input.ends_with('q'), "what follows the limit is typing again");
        assert!(!keys.is_empty());
    }

    #[test]
    fn ctrl_c_ends_whatever_is_open_and_is_a_key() {
        assert_eq!(decode(&[b"\x1b]q\x03"]), [Key::ctrl('c')], "an Alt-] that opened a string");
        assert_eq!(decode(&[b"\x1b]0;title\x1b\x03"]), [Key::ctrl('c')], "inside a string, after an ESC");
        assert!(decode(&[b"\x1b[1;\x03"]).iter().any(Key::is_ctrl_c), "inside a control sequence");
        assert!(decode(&[b"\x1bO\x03"]).iter().any(Key::is_ctrl_c), "after ESC O");
        assert!(decode(&[b"\x1b\x03"]).iter().any(Key::is_ctrl_c), "after a lone ESC");
        assert!(decode(&[b"\x1b]q\x03", b"q"]).len() == 2, "and the next key is a key again");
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

        assert_eq!(decoder.pending_wait(), Some(ESCAPE_WAIT));

        decoder.timed_out(&mut keys);

        assert_eq!(keys, [], "a cut-off control sequence has no key name and is not input");
        assert_eq!(decoder.pending_wait(), None);
    }

    #[test]
    fn a_lone_escape_is_the_escape_key_after_the_wait() {
        let mut decoder = Decoder::default();
        let mut keys = Vec::new();

        decoder.feed(b"\x1b", &mut keys);

        assert_eq!(decoder.pending_wait(), Some(ESCAPE_WAIT));
        assert_eq!(keys, []);

        decoder.timed_out(&mut keys);

        assert_eq!(keys, [named(Name::Escape)]);
        assert_eq!(decoder.pending_wait(), None);

        // `ESC` and then the rest of an arrow, in two reads.
        decoder.feed(b"\x1b", &mut keys);
        decoder.feed(b"[A", &mut keys);

        assert_eq!(keys.last(), Some(&named(Name::Up)));
    }

    #[test]
    fn an_alt_key_that_opens_a_string_is_typed_when_nothing_follows_it() {
        let mut decoder = Decoder::default();
        let mut keys = Vec::new();

        decoder.feed(b"\x1b]", &mut keys);
        assert_eq!(keys, []);
        decoder.timed_out(&mut keys);
        assert_eq!(keys.iter().map(|key| key.input.as_str()).collect::<Vec<_>>(), ["]"], "Alt-] is the character");

        keys.clear();
        decoder.feed(b"\x1bP", &mut keys);
        decoder.timed_out(&mut keys);
        assert_eq!(keys.iter().map(|key| key.input.as_str()).collect::<Vec<_>>(), ["P"]);
    }

    #[cfg(unix)]
    mod fds {
        use super::*;

        fn pipe() -> (i32, i32) {
            let mut ends = [0_i32; 2];

            // SAFETY: `pipe` fills two descriptors on success.
            assert_eq!(unsafe { libc::pipe(ends.as_mut_ptr()) }, 0);

            (ends[0], ends[1])
        }

        fn write(fd: i32, bytes: &[u8]) {
            // SAFETY: a write of a live slice to a pipe this test owns.
            assert_eq!(unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) }, bytes.len() as isize);
        }

        #[test]
        fn a_lone_escape_is_the_escape_key_even_when_the_wait_is_woken_all_the_time() {
            let (input, typed) = pipe();
            let (wake, wake_write) = pipe();
            let mut reader = Reader { fd: input, decoder: Decoder::default(), pending_since: None, stash: Vec::new() };
            let mut keys = Vec::new();

            write(typed, b"\x1b");
            // A task that prints all the time keeps the wake-up descriptor readable: it must not be what the wait hears.
            write(wake_write, b"x");

            assert_eq!(reader.wait(Some(Duration::from_secs(5)), [Some(wake), None], &mut keys), Wake::Read);
            assert_eq!(keys, [], "the ESC is held back for the rest of a sequence");

            let begun = Instant::now();
            let mut woken = 0;

            while keys.is_empty() && begun.elapsed() < Duration::from_secs(2) {
                match reader.wait(Some(Duration::from_secs(5)), [Some(wake), None], &mut keys) {
                    Wake::Interrupted => {
                        woken += 1;
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Wake::Read => {}
                    other => panic!("{other:?}"),
                }
            }

            assert_eq!(keys, [named(Name::Escape)], "after {woken} wake-ups");
            assert!(
                begun.elapsed() < Duration::from_millis(500),
                "the wait of 20 ms is not started anew by each wake-up"
            );
        }

        #[test]
        fn what_the_terminal_sent_is_read_before_the_wake_up_descriptor_is_looked_at() {
            let (input, typed) = pipe();
            let (wake, wake_write) = pipe();
            let mut reader = Reader { fd: input, decoder: Decoder::default(), pending_since: None, stash: Vec::new() };
            let mut keys = Vec::new();

            write(wake_write, b"x");
            write(typed, b"\x03");

            assert_eq!(reader.wait(Some(Duration::from_secs(5)), [Some(wake), None], &mut keys), Wake::Read);
            assert!(keys.iter().any(Key::is_ctrl_c), "{keys:?}");
            assert_eq!(reader.wait(Some(Duration::from_secs(5)), [Some(wake), None], &mut keys), Wake::Interrupted);
        }
    }

    #[test]
    fn control_keys_type_their_letter_and_a_few_have_a_name_of_their_own() {
        assert_eq!(decode(&[b"\x11"]), [Key::ctrl('q')], "Ctrl-Q is `q` with ctrl, which the app takes for q");
        assert_eq!(decode(&[b"\x00"])[0].input, " ", "Ctrl-Space");
        assert_eq!(decode(&[b"\x1c"])[0].input, "\\");
    }
}
