//! The pnpm lockfile pruner of `vis docker scaffold` (`prunePnpmLockfile` in `src/util/docker-lockfile/pnpm.ts`).
//!
//! Node parses `pnpm-lock.yaml` with `@visulima/yaml`, keeps the importers of the focus closure and what they reach in
//! `packages` and `snapshots`, and writes the result back with `stringify(result, { lineWidth: 0 })`. The output is not the
//! input with lines removed: the stringifier rewrites every scalar, flow collection and indent in its own style
//! (`resolution: {integrity: x}` becomes a block mapping, `'@a/b'` becomes `"@a/b"`, `'9.0'` becomes `"9.0"`). This module
//! reads the plain subset of YAML a lockfile is written in, prunes it the way Node does, and writes it the way the
//! stringifier does. Everything the reader or the writer does not take is `None`, which hands the run to Node whole.
//!
//! The reader takes, as printable ASCII with `\n` line ends:
//!
//! - block mappings and block sequences of spaces, a sequence at the indentation of its key included;
//! - plain, `'single'` and `"double"` quoted scalars on one line (a double-quoted one with no escape);
//! - flow mappings and flow sequences on one line, nested;
//! - plain scalars that the YAML 1.2 core schema reads as text, booleans and the integers and decimals JavaScript prints
//!   back as they were written (`9`, `5.4`).
//!
//! It does not take a comment, a tab, an anchor, an alias, a tag, a block scalar, a multi-line scalar, a document marker,
//! a null, any other number, a duplicate key, a key `__proto__` or a key JavaScript sorts as an array index. The
//! stringifier's rules for a scalar are ported as they are (`plain_safe`, `resolves_to_text`, `scalar_text`) and checked
//! against the library on the corpus in `tests/fixtures/docker-scaffold-prune-corpus.json`, which the tests replay: the
//! lockfile, the importers kept, and the text and message Node produced for them.

use std::collections::{HashMap, HashSet, VecDeque};

/// What was read: the part of `parse` of `@visulima/yaml` the pruner looks at, with JavaScript's types kept apart.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Bool(bool),
    /// A number, as the text JavaScript prints it as (the reader only takes numbers that print as they were written).
    Num(String),
    Str(String),
    Seq(Vec<Value>),
    /// The pairs in file order. Keys are unique: a reader that meets a duplicate hands the file to Node, which rejects it.
    Map(Vec<(String, Value)>),
}

fn get<'a>(pairs: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    pairs.iter().find(|(name, _)| name == key).map(|(_, value)| value)
}

/// Deeper documents are Node's: the reader recurses once per level.
const MAX_DEPTH: usize = 48;

/// The first characters that start something other than a plain scalar (`xn` of the stringifier, which also quotes them).
const INDICATORS: &[u8] = b"!\"#%&'*,-:>?@[\\]`{|}";

/// Whether `key` is a property name JavaScript lists before the others (an array index), one that is no plain property, or
/// the merge key `<<`, which the parser and the stringifier leave out.
fn is_unordinary_key(key: &str) -> bool {
    matches!(key, "__proto__" | "<<")
        || (!key.is_empty()
            && key.bytes().all(|byte| byte.is_ascii_digit())
            && (key == "0" || !key.starts_with('0'))
            && (key.len() < 10 || (key.len() == 10 && key < "4294967295")))
}

// ---------------------------------------------------------------------------------------------------------------------
// Scalars
// ---------------------------------------------------------------------------------------------------------------------

/// `X` of the library: whether the stringifier's resolver reads `text` as text, not as `null`, a boolean or a number.
/// A scalar it resolves otherwise is quoted when written, and a plain scalar of the reader is resolved the same way.
fn resolves_to_text(text: &str) -> bool {
    let bytes = text.as_bytes();

    let Some(&first) = bytes.first() else { return false };

    if first.is_ascii_alphabetic() || first == b'~' {
        return match bytes.len() {
            1 => first != b'~',
            4 => !matches!(text, "null" | "Null" | "NULL" | "~" | "true" | "True" | "TRUE"),
            5 => !matches!(text, "false" | "False" | "FALSE"),
            _ => true,
        };
    }

    if first.is_ascii_digit() || matches!(first, b'+' | b'-' | b'.') {
        if is_decimal_integer(text) {
            return false;
        }

        if first == b'0' {
            if let Some(digits) = text.strip_prefix("0x") {
                if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return false;
                }
            }

            if let Some(digits) = text.strip_prefix("0o") {
                if !digits.is_empty() && digits.bytes().all(|byte| matches!(byte, b'0'..=b'7')) {
                    return false;
                }
            }
        }

        if matches!(first, b'.' | b'+' | b'-') {
            let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);

            if matches!(unsigned, ".inf" | ".Inf" | ".INF") || matches!(text, ".nan" | ".NaN" | ".NAN") {
                return false;
            }
        }

        return !is_float(text);
    }

    true
}

/// `^[-+]?\d+$`
fn is_decimal_integer(text: &str) -> bool {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);

    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

/// `^[-+]?(?:\.\d+|\d+(?:\.\d*)?)(?:e[-+]?\d+)?$`, case-insensitive.
fn is_float(text: &str) -> bool {
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text).as_bytes();
    let digits = |from: usize| unsigned[from..].iter().take_while(|byte| byte.is_ascii_digit()).count();
    let mut at = digits(0);

    if at > 0 {
        if unsigned.get(at) == Some(&b'.') {
            at += 1;
            at += digits(at);
        }
    } else if unsigned.first() == Some(&b'.') {
        let fraction = digits(1);

        if fraction == 0 {
            return false;
        }

        at = 1 + fraction;
    } else {
        return false;
    }

    if matches!(unsigned.get(at), Some(b'e' | b'E')) {
        at += 1;

        if matches!(unsigned.get(at), Some(b'+' | b'-')) {
            at += 1;
        }

        let exponent = digits(at);

        if exponent == 0 {
            return false;
        }

        at += exponent;
    }

    at == unsigned.len()
}

/// A number that JavaScript prints back as it was written: no sign, no leading zero, no trailing zero of a fraction, at
/// most fifteen digits, and a size it does not write as an exponent.
fn printable_number(text: &str) -> bool {
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (text, None),
    };

    let whole_ok = !whole.is_empty()
        && whole.bytes().all(|byte| byte.is_ascii_digit())
        && (whole == "0" || !whole.starts_with('0'))
        && whole.len() <= 15;

    match fraction {
        None => whole_ok,
        Some(fraction) => {
            whole_ok
                && !fraction.is_empty()
                && fraction.bytes().all(|byte| byte.is_ascii_digit())
                && !fraction.ends_with('0')
                && whole.len() + fraction.len() <= 15
                && (whole != "0" || fraction.len() <= 6)
        }
    }
}

/// A plain scalar under the core schema, or `None` for the ones the reader leaves to Node (`null`, other numbers).
fn resolve(text: &str) -> Option<Value> {
    match text {
        "~" | "null" | "Null" | "NULL" => return None,
        "true" | "True" | "TRUE" => return Some(Value::Bool(true)),
        "false" | "False" | "FALSE" => return Some(Value::Bool(false)),
        _ => {}
    }

    if resolves_to_text(text) {
        Some(Value::Str(text.to_owned()))
    } else if printable_number(text) {
        Some(Value::Num(text.to_owned()))
    } else {
        None
    }
}

/// A plain scalar's text, the part of the line after `key: ` or `- `, or what a flow collection holds between its
/// separators: nothing that is an indicator at its start, a comment, or a colon that makes it a mapping.
fn plain_text(text: &str) -> Option<&str> {
    let first = *text.as_bytes().first()?;

    if INDICATORS.contains(&first)
        || text.contains(" #")
        || text.contains(": ")
        || text.ends_with(':')
        || text.starts_with("---")
        || text.starts_with("...")
    {
        return None;
    }

    Some(text)
}

/// After the opening quote of a single-quoted scalar: its text and what follows the closing quote.
fn single_quoted(text: &str) -> Option<(String, &str)> {
    let mut value = String::new();
    let mut characters = text.char_indices().peekable();

    while let Some((at, character)) = characters.next() {
        if character == '\'' {
            if characters.peek().is_some_and(|(_, next)| *next == '\'') {
                characters.next();
                value.push('\'');
            } else {
                return Some((value, &text[at + 1..]));
            }
        } else {
            value.push(character);
        }
    }

    None
}

/// After the opening quote of a double-quoted scalar: its text (an escape is Node's) and what follows the closing quote.
fn double_quoted(text: &str) -> Option<(String, &str)> {
    let end = text.find(['"', '\\'])?;

    (text.as_bytes()[end] == b'"').then(|| (text[..end].to_owned(), &text[end + 1..]))
}

// ---------------------------------------------------------------------------------------------------------------------
// Reader
// ---------------------------------------------------------------------------------------------------------------------

struct Line<'a> {
    indent: usize,
    body: &'a str,
}

struct Parser<'a> {
    lines: Vec<Line<'a>>,
    position: usize,
    depth: usize,
}

/// `- ` or a lone `-`.
fn is_item(body: &str) -> bool {
    body == "-" || body.starts_with("- ")
}

/// The document of `text`, or `None` for anything outside the subset.
fn parse(text: &str) -> Option<Value> {
    if !text.bytes().all(|byte| byte == b'\n' || (0x20..=0x7e).contains(&byte)) {
        return None;
    }

    let mut lines = Vec::new();

    for raw in text.split('\n') {
        let body = raw.trim_start_matches(' ');

        if body.is_empty() {
            // A line of spaces is blank to YAML, and not a shape a lockfile has.
            if raw.is_empty() {
                continue;
            }

            return None;
        }

        if body.ends_with(' ') || body.starts_with('#') || body.starts_with("---") || body.starts_with("...") {
            return None;
        }

        lines.push(Line { indent: raw.len() - body.len(), body });
    }

    if lines.first()?.indent != 0 {
        return None;
    }

    let mut parser = Parser { lines, position: 0, depth: 0 };
    let value = parser.block(0)?;

    (parser.position == parser.lines.len()).then_some(value)
}

impl Parser<'_> {
    /// The node whose first line is the current one, at `indent`.
    fn block(&mut self, indent: usize) -> Option<Value> {
        if self.depth >= MAX_DEPTH {
            return None;
        }

        self.depth += 1;

        let value =
            if is_item(self.lines.get(self.position)?.body) { self.sequence(indent) } else { self.mapping(indent) };

        self.depth -= 1;

        value
    }

    fn sequence(&mut self, indent: usize) -> Option<Value> {
        let mut items = Vec::new();

        while let Some(line) = self.lines.get(self.position) {
            if line.indent > indent {
                return None;
            }

            if line.indent < indent || !is_item(line.body) {
                break;
            }

            // The item sits on the line of its dash: a scalar or a flow collection.
            let rest = line.body[1..].trim_start_matches(' ');

            items.push(value_of(rest)?);
            self.position += 1;

            if self.lines.get(self.position).is_some_and(|next| next.indent > indent) {
                return None;
            }
        }

        Some(Value::Seq(items))
    }

    fn mapping(&mut self, indent: usize) -> Option<Value> {
        let mut pairs: Vec<(String, Value)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        while let Some(line) = self.lines.get(self.position) {
            if line.indent > indent {
                return None;
            }

            if line.indent < indent {
                break;
            }

            if is_item(line.body) {
                return None;
            }

            if line.body.starts_with("? ") {
                let (key, value) = self.explicit_entry(indent)?;

                if !seen.insert(key.clone()) {
                    return None;
                }

                pairs.push((key, value));

                continue;
            }

            let (key, rest) = split_key(line.body)?;

            if !seen.insert(key.clone()) {
                return None;
            }

            self.position += 1;

            let value = if rest.is_empty() { self.nested(indent)? } else { self.scalar_value(rest, indent)? };

            pairs.push((key, value));
        }

        Some(Value::Map(pairs))
    }
}

impl Parser<'_> {
    /// The value under a key with nothing after its colon: a block deeper than the key, or a sequence at its indentation.
    fn nested(&mut self, indent: usize) -> Option<Value> {
        match self.lines.get(self.position) {
            Some(next) if next.indent > indent => {
                let inner = next.indent;

                self.block(inner)
            }
            Some(next) if next.indent == indent && is_item(next.body) => self.block(indent),
            // A key with nothing under it is `null`.
            _ => None,
        }
    }

    /// The value that stands on the line of its key, which the position has left: a scalar or a flow collection.
    fn scalar_value(&self, text: &str, indent: usize) -> Option<Value> {
        let value = value_of(text)?;

        // A deeper line would continue the scalar, or be an error.
        if self.lines.get(self.position).is_some_and(|next| next.indent > indent) {
            return None;
        }

        Some(value)
    }

    /// `? key` and the `: value` on the line after it, which pnpm writes for a key of more than 1024 characters. The value
    /// is what a `key: value` line holds, and a mapping that starts on the line of the colon takes its column.
    fn explicit_entry(&mut self, indent: usize) -> Option<(String, Value)> {
        let key_text: &str = self.lines[self.position].body[2..].trim_start_matches(' ');
        let key = checked_key(match key_text.as_bytes().first()? {
            b'\'' => {
                let (key, rest) = single_quoted(&key_text[1..])?;

                rest.is_empty().then_some(key)?
            }
            b'"' => {
                let (key, rest) = double_quoted(&key_text[1..])?;

                rest.is_empty().then_some(key)?
            }
            _ => {
                let key = plain_text(key_text)?;

                matches!(resolve(key), Some(Value::Str(_))).then(|| key.to_owned())?
            }
        })?;

        self.position += 1;

        let colon = self.lines.get(self.position)?;
        let body = colon.body;

        if colon.indent != indent || !(body == ":" || body.starts_with(": ")) {
            return None;
        }

        let after = body[1..].trim_start_matches(' ');
        let column = indent + (body.len() - after.len());

        let value = if after.is_empty() {
            self.position += 1;

            self.nested(indent)?
        } else if is_item(after) {
            return None;
        } else if split_key(after).is_some() {
            // The first entry of a mapping that goes on below, at the column of its first key.
            self.lines[self.position] = Line { indent: column, body: after };

            self.block(column)?
        } else {
            self.position += 1;

            self.scalar_value(after, indent)?
        };

        Some((key, value))
    }
}

/// A key as a property name: text under the core schema (`true: x` and `1: x` are other keys than they look), no name
/// JavaScript orders or treats on its own.
fn checked_key(key: String) -> Option<String> {
    (!is_unordinary_key(&key)).then_some(key)
}

/// The key of a `key: rest` line and what follows the colon, the spaces after it cut off.
fn split_key(body: &str) -> Option<(String, &str)> {
    let (key, after) = match body.as_bytes()[0] {
        b'\'' => single_quoted(&body[1..])?,
        b'"' => double_quoted(&body[1..])?,
        _ => {
            // The first colon that ends the line or is followed by a space.
            let end = body.char_indices().find_map(|(at, character)| {
                (character == ':' && (body[at + 1..].is_empty() || body[at + 1..].starts_with(' '))).then_some(at)
            })?;
            // `a : b` is the key `a`.
            let key = plain_text(body[..end].trim_end_matches(' '))?;

            if !matches!(resolve(key), Some(Value::Str(_))) {
                return None;
            }

            (key.to_owned(), &body[end..])
        }
    };

    let rest = after.strip_prefix(':')?;

    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }

    Some((checked_key(key)?, rest.trim_start_matches(' ')))
}

/// The scalar or flow collection that makes up `text`, the rest of a line.
fn value_of(text: &str) -> Option<Value> {
    match text.as_bytes().first()? {
        b'\'' => {
            let (value, rest) = single_quoted(&text[1..])?;

            rest.is_empty().then_some(Value::Str(value))
        }
        b'"' => {
            let (value, rest) = double_quoted(&text[1..])?;

            rest.is_empty().then_some(Value::Str(value))
        }
        b'[' | b'{' => {
            let mut flow = Flow { text, position: 0, depth: 0 };
            let value = flow.value()?;

            (flow.position == text.len()).then_some(value)
        }
        _ => resolve(plain_text(text)?),
    }
}

/// A flow collection on one line.
struct Flow<'a> {
    text: &'a str,
    position: usize,
    depth: usize,
}

impl Flow<'_> {
    fn rest(&self) -> &str {
        &self.text[self.position..]
    }

    fn spaces(&mut self) {
        self.position += self.rest().len() - self.rest().trim_start_matches(' ').len();
    }

    fn eat(&mut self, byte: u8) -> bool {
        if self.rest().as_bytes().first() == Some(&byte) {
            self.position += 1;

            true
        } else {
            false
        }
    }

    fn value(&mut self) -> Option<Value> {
        self.spaces();

        match *self.rest().as_bytes().first()? {
            b'[' | b'{' if self.depth >= 16 => None,
            b'[' => {
                self.position += 1;
                self.depth += 1;

                let value = self.sequence();

                self.depth -= 1;

                value
            }
            b'{' => {
                self.position += 1;
                self.depth += 1;

                let value = self.mapping();

                self.depth -= 1;

                value
            }
            b'\'' => {
                let (value, rest) = single_quoted(&self.rest()[1..])?;

                self.position = self.text.len() - rest.len();

                Some(Value::Str(value))
            }
            b'"' => {
                let (value, rest) = double_quoted(&self.rest()[1..])?;

                self.position = self.text.len() - rest.len();

                Some(Value::Str(value))
            }
            _ => {
                let end = self.rest().find([',', ']', '}']).unwrap_or(self.rest().len());
                let word = &self.rest()[..end];

                if word.contains(['[', '{']) {
                    return None;
                }

                let value = resolve(plain_text(word.trim_end_matches(' '))?)?;

                self.position += end;

                Some(value)
            }
        }
    }

    fn sequence(&mut self) -> Option<Value> {
        let mut items = Vec::new();

        self.spaces();

        if self.eat(b']') {
            return Some(Value::Seq(items));
        }

        loop {
            items.push(self.value()?);
            self.spaces();

            if self.eat(b',') {
                self.spaces();

                if self.rest().starts_with(']') {
                    return None;
                }
            } else if self.eat(b']') {
                return Some(Value::Seq(items));
            } else {
                return None;
            }
        }
    }

    fn mapping(&mut self) -> Option<Value> {
        let mut pairs: Vec<(String, Value)> = Vec::new();

        self.spaces();

        if self.eat(b'}') {
            return Some(Value::Map(pairs));
        }

        loop {
            let key = self.key()?;

            if pairs.iter().any(|(name, _)| *name == key) {
                return None;
            }

            let value = self.value()?;

            pairs.push((key, value));
            self.spaces();

            if self.eat(b',') {
                self.spaces();

                if self.rest().starts_with('}') {
                    return None;
                }
            } else if self.eat(b'}') {
                return Some(Value::Map(pairs));
            } else {
                return None;
            }
        }
    }

    /// A key and the `: ` after it.
    fn key(&mut self) -> Option<String> {
        self.spaces();

        let key = match *self.rest().as_bytes().first()? {
            b'\'' => {
                let (key, rest) = single_quoted(&self.rest()[1..])?;

                self.position = self.text.len() - rest.len();

                key
            }
            b'"' => {
                let (key, rest) = double_quoted(&self.rest()[1..])?;

                self.position = self.text.len() - rest.len();

                key
            }
            _ => {
                let end = self.rest().find(':')?;
                let word = &self.rest()[..end];

                if word.contains([',', '[', ']', '{', '}']) {
                    return None;
                }

                let word = plain_text(word.trim_end_matches(' '))?;

                if !matches!(resolve(word), Some(Value::Str(_))) {
                    return None;
                }

                let word = word.to_owned();

                self.position += end;

                word
            }
        };

        self.spaces();

        if !self.eat(b':') || !self.eat(b' ') {
            return None;
        }

        checked_key(key)
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Writer
// ---------------------------------------------------------------------------------------------------------------------

/// `ti` of the stringifier: whether `text` may be written without quotes, before the resolver is asked.
fn plain_safe(text: &str, key: bool) -> bool {
    let bytes = text.as_bytes();

    !(bytes.is_empty()
        || text == "<<"
        || INDICATORS.contains(&bytes[0])
        || bytes[0] == b' '
        || bytes[bytes.len() - 1] == b' '
        || text.contains(": ")
        || text.ends_with(':')
        || text.contains(" #")
        || (key && text.contains([',', '[', ']', '{', '}'])))
}

/// `z` of the stringifier for a one-line string of printable ASCII with `lineWidth: 0`.
fn scalar_text(text: &str, key: bool) -> String {
    if text.is_empty() {
        return "\"\"".to_owned();
    }

    if plain_safe(text, key) && resolves_to_text(text) {
        return text.to_owned();
    }

    let mut quoted = String::with_capacity(text.len() + 2);

    quoted.push('"');

    for character in text.chars() {
        if matches!(character, '"' | '\\') {
            quoted.push('\\');
        }

        quoted.push(character);
    }

    quoted.push('"');

    quoted
}

/// What stands after `key: ` or `- `: a scalar, or an empty collection.
fn leaf(value: &Value) -> Option<String> {
    match value {
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Num(text) => Some(text.clone()),
        Value::Str(text) => Some(scalar_text(text, false)),
        Value::Seq(items) if items.is_empty() => Some("[]".to_owned()),
        Value::Map(pairs) if pairs.is_empty() => Some("{}".to_owned()),
        Value::Seq(_) | Value::Map(_) => None,
    }
}

fn emit_mapping(pairs: &[(String, Value)], depth: usize, lines: &mut Vec<String>) -> Option<()> {
    let pad = "  ".repeat(depth);

    for (key, value) in pairs {
        let key = scalar_text(key, true);

        match value {
            Value::Map(inner) if !inner.is_empty() => {
                lines.push(format!("{pad}{key}:"));
                emit_mapping(inner, depth + 1, lines)?;
            }
            Value::Seq(items) if !items.is_empty() => {
                lines.push(format!("{pad}{key}:"));

                let item_pad = "  ".repeat(depth + 1);

                for item in items {
                    lines.push(format!("{item_pad}- {}", leaf(item)?));
                }
            }
            scalar => lines.push(format!("{pad}{key}: {}", leaf(scalar)?)),
        }
    }

    Some(())
}

/// `stringify(value, { lineWidth: 0 })` of a mapping.
fn stringify(pairs: &[(String, Value)]) -> Option<String> {
    let mut lines = Vec::new();

    emit_mapping(pairs, 0, &mut lines)?;

    Some(format!("{}\n", lines.join("\n")))
}

// ---------------------------------------------------------------------------------------------------------------------
// Pruner
// ---------------------------------------------------------------------------------------------------------------------

/// What Node's pruner returns for a lockfile it prunes.
#[derive(Debug, PartialEq)]
pub(crate) struct Pruned {
    /// The text written in place of the lockfile.
    pub(crate) content: String,
    /// The line logged after it.
    pub(crate) message: String,
}

/// `canonicalKey`: the key without a leading `/` and without the peer suffix.
fn canonical_key(key: &str) -> &str {
    let key = key.strip_prefix('/').unwrap_or(key);

    key.find('(').map_or(key, |at| &key[..at])
}

/// `resolveDepKey`
fn dependency_key(name: &str, version: &str) -> Option<String> {
    if version.starts_with("link:") || version.starts_with("file:") || version.starts_with("workspace:") {
        None
    } else {
        Some(format!("{name}@{version}"))
    }
}

/// `buildKeyIndex`: the positions of the keys that share a canonical key, in file order.
fn key_index(entries: &[(String, Value)]) -> HashMap<&str, Vec<usize>> {
    let mut index: HashMap<&str, Vec<usize>> = HashMap::new();

    for (position, (key, _)) in entries.iter().enumerate() {
        index.entry(canonical_key(key)).or_default().push(position);
    }

    index
}

/// The pairs of an optional mapping: `Some(&[])` for an absent key, `None` for a value of another type.
fn mapping_of<'a>(pairs: &'a [(String, Value)], key: &str) -> Option<&'a [(String, Value)]> {
    match get(pairs, key) {
        None => Some(&[]),
        Some(Value::Map(inner)) => Some(inner),
        Some(_) => None,
    }
}

/// `collectImporterDeps`: the `(name, version)` of every entry that has a version. An entry that is not a mapping has
/// none (`"1.0.0".version` is `undefined`); a version that is not text is a `TypeError` in Node.
fn importer_dependencies(importer: &[(String, Value)], queue: &mut VecDeque<(String, String)>) -> Option<()> {
    for section in ["dependencies", "devDependencies", "optionalDependencies"] {
        for (name, entry) in mapping_of(importer, section)? {
            let Value::Map(fields) = entry else { continue };

            match get(fields, "version") {
                None => {}
                Some(Value::Str(version)) if version.is_empty() => {}
                Some(Value::Str(version)) => queue.push_back((name.clone(), version.clone())),
                Some(_) => return None,
            }
        }
    }

    Some(())
}

/// `collectPackageDeps`: the entries of `dependencies` and `optionalDependencies` whose value is text.
fn package_dependencies(entry: &[(String, Value)], queue: &mut VecDeque<(String, String)>) -> Option<()> {
    for section in ["dependencies", "optionalDependencies"] {
        for (name, version) in mapping_of(entry, section)? {
            if let Value::Str(version) = version {
                queue.push_back((name.clone(), version.clone()));
            }
        }
    }

    Some(())
}

/// The entries of `section` of the lockfile, each of which must be a mapping.
fn entries<'a>(top: &'a [(String, Value)], section: &str) -> Option<Option<&'a [(String, Value)]>> {
    match get(top, section) {
        None => Some(None),
        Some(Value::Map(inner)) if inner.iter().all(|(_, entry)| matches!(entry, Value::Map(_))) => Some(Some(inner)),
        Some(_) => None,
    }
}

fn fields(entry: &Value) -> &[(String, Value)] {
    match entry {
        Value::Map(pairs) => pairs,
        _ => &[],
    }
}

/// Prunes the pnpm lockfile `text` to the importers `roots` (the relative directories of the focus closure; the root
/// importer `.` is always kept) as `prunePnpmLockfile` does, or `None` for a lockfile Node must answer.
pub(crate) fn prune(text: &str, roots: &[&str]) -> Option<Pruned> {
    let Value::Map(top) = parse(text)? else { return None };

    let version = match get(&top, "lockfileVersion")? {
        version @ (Value::Str(_) | Value::Num(_)) => version.clone(),
        _ => return None,
    };

    let importers: &[(String, Value)] = match get(&top, "importers") {
        None => &[],
        Some(Value::Map(inner)) if inner.iter().all(|(_, importer)| matches!(importer, Value::Map(_))) => inner,
        Some(_) => return None,
    };
    let packages = entries(&top, "packages")?;
    let snapshots = entries(&top, "snapshots")?;

    // 1. The importers of the focus closure.
    let kept_importers: Vec<&(String, Value)> =
        importers.iter().filter(|(path, _)| path == "." || roots.contains(&path.as_str())).collect();

    // 2. What they reach.
    let package_index = key_index(packages.unwrap_or(&[]));
    let snapshot_index = key_index(snapshots.unwrap_or(&[]));
    let mut kept_packages: HashSet<usize> = HashSet::new();
    let mut kept_snapshots: HashSet<usize> = HashSet::new();
    let mut queue: VecDeque<(String, String)> = VecDeque::new();

    for (_, importer) in &kept_importers {
        importer_dependencies(fields(importer), &mut queue)?;
    }

    while let Some((name, version)) = queue.pop_front() {
        let Some(key) = dependency_key(&name, &version) else { continue };
        let canonical = canonical_key(&key);

        for &position in
            snapshot_index.get(canonical).or_else(|| snapshot_index.get(key.as_str())).into_iter().flatten()
        {
            if kept_snapshots.insert(position) {
                package_dependencies(fields(&snapshots?[position].1), &mut queue)?;
            }
        }

        for &position in package_index.get(canonical).or_else(|| package_index.get(key.as_str())).into_iter().flatten()
        {
            // A version-6 lockfile keeps the edges in `packages`; a version-9 one moves them to `snapshots`.
            if kept_packages.insert(position) && snapshots.is_none() {
                package_dependencies(fields(&packages?[position].1), &mut queue)?;
            }
        }
    }

    // 3. The pruned lockfile, in Node's order of keys.
    let mut result: Vec<(String, Value)> = vec![("lockfileVersion".to_owned(), version)];

    for section in ["settings", "overrides", "patchedDependencies", "catalogs"] {
        if let Some(value) = get(&top, section) {
            result.push((section.to_owned(), value.clone()));
        }
    }

    result.push((
        "importers".to_owned(),
        Value::Map(kept_importers.iter().map(|(path, importer)| (path.clone(), importer.clone())).collect()),
    ));

    let keep = |entries: Option<&[(String, Value)]>, kept: &HashSet<usize>| -> Option<Value> {
        entries.map(|entries| {
            Value::Map(
                entries
                    .iter()
                    .enumerate()
                    .filter(|(position, _)| kept.contains(position))
                    .map(|(_, pair)| pair.clone())
                    .collect(),
            )
        })
    };

    let pruned_packages = keep(packages, &kept_packages);
    let pruned_package_count = kept_packages.len();

    if let Some(value) = pruned_packages {
        result.push(("packages".to_owned(), value));
    }

    if let Some(value) = keep(snapshots, &kept_snapshots) {
        result.push(("snapshots".to_owned(), value));
    }

    let original = packages.map_or(0, <[_]>::len);

    Some(Pruned {
        content: stringify(&result)?,
        message: format!(
            "pnpm-lock.yaml: kept {pruned_package_count}/{original} packages and {} importers (dropped {} packages, {} importers)",
            kept_importers.len(),
            original - pruned_package_count,
            importers.len() - kept_importers.len(),
        ),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    use serde::Deserialize;

    use super::*;

    fn text(value: &str) -> Value {
        Value::Str(value.to_owned())
    }

    fn map(pairs: Vec<(&str, Value)>) -> Value {
        Value::Map(pairs.into_iter().map(|(key, value)| (key.to_owned(), value)).collect())
    }

    #[test]
    fn scalars_are_resolved_by_the_core_schema() {
        for (source, expected) in [
            ("a", Some(text("a"))),
            ("true", Some(Value::Bool(true))),
            ("FALSE", Some(Value::Bool(false))),
            ("yes", Some(text("yes"))),
            ("tRue", Some(text("tRue"))),
            ("18.3.1", Some(text("18.3.1"))),
            ("1.2.3-beta", Some(text("1.2.3-beta"))),
            ("1_000", Some(text("1_000"))),
            ("0b11", Some(text("0b11"))),
            ("2001-01-01", Some(text("2001-01-01"))),
            ("^1.0.0", Some(text("^1.0.0"))),
            ("9", Some(Value::Num("9".into()))),
            ("5.4", Some(Value::Num("5.4".into()))),
            ("0", Some(Value::Num("0".into()))),
            ("null", None),
            ("~", None),
            ("1.0", None),
            ("1.", None),
            (".5", None),
            ("-1", None),
            ("1e3", None),
            ("0x1F", None),
            ("0o17", None),
            (".inf", None),
            ("017", None),
            ("1234567890123456", None),
        ] {
            assert_eq!(resolve(source), expected, "{source}");
        }
    }

    #[test]
    fn a_string_is_quoted_when_it_could_be_read_as_something_else() {
        for (source, key, expected) in [
            ("a", false, "a"),
            ("", false, "\"\""),
            ("9.0", false, "\"9.0\""),
            ("true", false, "\"true\""),
            ("null", true, "\"null\""),
            ("1", true, "\"1\""),
            ("@a/b", true, "\"@a/b\""),
            ("^1.0.0", false, "^1.0.0"),
            (">=1", false, "\">=1\""),
            ("a: b", false, "\"a: b\""),
            ("a:b", false, "a:b"),
            ("a #b", false, "\"a #b\""),
            ("a#b", false, "a#b"),
            (" a", false, "\" a\""),
            ("a,b", false, "a,b"),
            ("a,b", true, "\"a,b\""),
            ("it's \"x\"", false, "it's \"x\""),
            ("use \"x\": it's", false, "\"use \\\"x\\\": it's\""),
            ("a\\b", false, "a\\b"),
            ("-a", false, "\"-a\""),
            ("<<", false, "\"<<\""),
        ] {
            assert_eq!(scalar_text(source, key), expected, "{source:?} as key {key}");
        }
    }

    #[test]
    fn the_reader_takes_what_a_lockfile_is_written_in() {
        let parsed = parse(
            "lockfileVersion: '9.0'\n\nsettings:\n  a: true\n\nimporters:\n\n  .:\n    dependencies:\n      'x@y':\n        specifier: ^1\n        version: 1.0.0(p@2)\n\npackages:\n\n  x@1:\n    resolution: {integrity: sha512-a+/==}\n    cpu: [x64, arm64]\n    list:\n    - one\n    - 'two words'\n",
        )
        .expect("a lockfile");

        assert_eq!(
            parsed,
            map(vec![
                ("lockfileVersion", text("9.0")),
                ("settings", map(vec![("a", Value::Bool(true))])),
                (
                    "importers",
                    map(vec![(
                        ".",
                        map(vec![(
                            "dependencies",
                            map(vec![("x@y", map(vec![("specifier", text("^1")), ("version", text("1.0.0(p@2)"))]))])
                        )])
                    )])
                ),
                (
                    "packages",
                    map(vec![(
                        "x@1",
                        map(vec![
                            ("resolution", map(vec![("integrity", text("sha512-a+/=="))])),
                            ("cpu", Value::Seq(vec![text("x64"), text("arm64")])),
                            ("list", Value::Seq(vec![text("one"), text("two words")])),
                        ])
                    )])
                ),
            ])
        );
    }

    #[test]
    fn what_the_reader_does_not_take_is_nodes() {
        for source in [
            "",
            "\n",
            "# c\na: 1\n",
            "a: 1 # c\n",
            "a: 1\n\ta: 2\n",
            "a: 1\r\nb: 2\r\n",
            "a: \u{e9}\n",
            "a: 1\na: 2\n",
            "a:\n",
            "a: ~\n",
            "a: &x 1\n",
            "a: *x\n",
            "a: !!str 1\n",
            "a: |\n  x\n",
            "a: >\n  x\n",
            "a: b\n  c\n",
            "a: {b: c,\n  d: e}\n",
            "a: {b: c\n",
            "a: [b, c,]\n",
            "a: {b, c}\n",
            "a: {b: c, b: d}\n",
            "a: \"b\\nc\"\n",
            "a: 'b\n",
            "---\na: 1\n",
            "a: 1\n---\nb: 2\n",
            "a: 1\n...\n",
            "- a\nb: c\n",
            "a: 1\n- b\n",
            "a:\n  - b: c\n",
            "a:\n  -\n",
            "a: - b\n",
            "a: ? b\n",
            "a: 1.0\n",
            "a: 0x1F\n",
            "1: a\n",
            "true: a\n",
            "'2': a\n",
            "__proto__: a\n",
            " a: 1\n",
            "a: 1\n  b: 2\n",
            "a:\n  b: 1\n c: 2\n",
            "a: 1 \n",
            "a:\n\n  \nb: 1\n",
            "a: [[b]]x\n",
            "a: {b: c}d\n",
            "a: 'b'c\n",
            "<<: a\n",
            "'<<': a\n",
            "a:\n  <<: b\n",
            "a: b: c\n",
            "a: b:\n",
        ] {
            assert_eq!(parse(source), None, "{source:?}");
        }
    }

    #[test]
    fn javascript_orders_the_keys_that_are_array_indexes_first() {
        for key in ["0", "1", "42", "4294967294"] {
            assert!(is_unordinary_key(key), "{key}");
        }

        for key in ["", "01", "-1", "1.0", "4294967295", "99999999999", "a1", "__proto"] {
            assert!(!is_unordinary_key(key), "{key}");
        }

        assert!(is_unordinary_key("__proto__") && is_unordinary_key("<<"));
    }

    #[test]
    fn a_lockfile_is_pruned_to_the_importers_and_what_they_reach() {
        let lockfile = "lockfileVersion: '9.0'\n\nimporters:\n\n  .: {}\n\n  a:\n    dependencies:\n      x:\n        specifier: ^1\n        version: 1.0.0(p@2.0.0)\n\n  b:\n    dependencies:\n      y:\n        specifier: ^1\n        version: 1.0.0\n\npackages:\n\n  p@2.0.0: {}\n\n  x@1.0.0:\n    resolution: {integrity: sha512-x}\n\n  y@1.0.0: {}\n\nsnapshots:\n\n  p@2.0.0: {}\n\n  x@1.0.0(p@2.0.0):\n    dependencies:\n      p: 2.0.0\n\n  y@1.0.0: {}\n";
        let pruned = prune(lockfile, &["a"]).expect("a lockfile");

        assert_eq!(
            pruned.content,
            "lockfileVersion: \"9.0\"\nimporters:\n  .: {}\n  a:\n    dependencies:\n      x:\n        specifier: ^1\n        version: 1.0.0(p@2.0.0)\npackages:\n  p@2.0.0: {}\n  x@1.0.0:\n    resolution:\n      integrity: sha512-x\nsnapshots:\n  p@2.0.0: {}\n  x@1.0.0(p@2.0.0):\n    dependencies:\n      p: 2.0.0\n"
        );
        assert_eq!(
            pruned.message,
            "pnpm-lock.yaml: kept 2/3 packages and 2 importers (dropped 1 packages, 1 importers)"
        );
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Answer {
        Pruned { content: String, message: String },
        Failed { failed: String },
        Threw { threw: String },
    }

    #[derive(Deserialize)]
    struct Entry {
        name: String,
        file: Option<String>,
        text: Option<String>,
        roots: Vec<String>,
        native: Option<bool>,
        node: Answer,
    }

    fn package_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// Replays `tests/fixtures/docker-scaffold-prune-corpus.json`, recorded from `prunePnpmLockfile` by
    /// `__tests__/native/docker-scaffold-prune-corpus.test.ts`: where this pruner answers, its text and its message are Node's;
    /// where Node fails (a parse error, a `TypeError`) it hands the run over; and the cases that say `native` are answered.
    #[test]
    fn the_pruner_answers_as_node_does_on_the_corpus() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/docker-scaffold-prune-corpus.json");
        let entries: Vec<Entry> = serde_json::from_str(&std::fs::read_to_string(path).expect("the corpus is there"))
            .expect("the corpus is JSON");
        let (mut answered, mut handed_over, mut node_failed) = (0, 0, 0);
        let mut answered_by_kind: BTreeMap<&str, usize> = BTreeMap::new();
        let mut failures = Vec::new();

        for entry in &entries {
            let lockfile = match (&entry.file, &entry.text) {
                (Some(file), _) => {
                    std::fs::read_to_string(package_root().join(file)).expect("a lockfile of the corpus")
                }
                (None, Some(text)) => text.clone(),
                (None, None) => String::new(),
            };
            let roots: Vec<&str> = entry.roots.iter().map(String::as_str).collect();
            let ours = prune(&lockfile, &roots);

            match (&ours, &entry.node) {
                (Some(pruned), Answer::Pruned { content, message }) => {
                    answered += 1;
                    *answered_by_kind.entry(entry.name.split(' ').next().unwrap_or_default()).or_default() += 1;

                    if pruned.content != *content || pruned.message != *message {
                        failures.push(format!("{}: the answer differs from Node's", entry.name));
                    }
                }
                (Some(_), Answer::Failed { failed }) => {
                    failures.push(format!("{}: Node failed ({failed}), this answered", entry.name))
                }
                (Some(_), Answer::Threw { threw }) => {
                    failures.push(format!("{}: Node threw {threw}, this answered", entry.name))
                }
                (None, Answer::Pruned { .. }) => handed_over += 1,
                (None, _) => node_failed += 1,
            }

            match (entry.native, ours.is_some()) {
                (Some(true), false) => failures.push(format!("{}: must be answered natively", entry.name)),
                (Some(false), true) => failures.push(format!("{}: must be handed to Node", entry.name)),
                _ => {}
            }
        }

        eprintln!(
            "answered {answered} ({answered_by_kind:?}), handed over {handed_over} that Node prunes, {node_failed} that Node fails"
        );

        assert!(
            failures.is_empty(),
            "{} differences:\n{}",
            failures.len(),
            failures.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
        );

        // Most cases do not say whether the pruner must answer, so a reader that declined more than it should would pass
        // on its own: what it answers of each kind has a floor.
        for (kind, floor) in
            [("scalar", 1_000), ("string", 350), ("mutant", 100), ("graph", 30), ("slice", 6), ("benchmark", 3)]
        {
            let count = answered_by_kind.get(kind).copied().unwrap_or(0);

            assert!(count >= floor, "only {count} of the {kind} cases are answered, expected at least {floor}");
        }
    }

    #[derive(Deserialize)]
    struct Sample {
        text: String,
        roots: Vec<String>,
        node: Answer,
    }

    /// Replays a file written by `VIS_PRUNE_FUZZ_OUT` (see `docker-scaffold-prune-corpus.test.ts`): one JSON object per line,
    /// a lockfile and what Node answered for it. Far more texts than the committed corpus holds; not run by default.
    #[test]
    #[ignore = "needs VIS_PRUNE_FUZZ=<file> from the Node side"]
    fn the_pruner_answers_as_node_does_on_a_large_sample() {
        let path = std::env::var("VIS_PRUNE_FUZZ").expect("VIS_PRUNE_FUZZ names the sample");
        let (mut answered, mut handed_over, mut node_failed) = (0, 0, 0);
        let mut failures = Vec::new();

        for line in std::fs::read_to_string(path).expect("the sample is there").lines() {
            let sample: Sample = serde_json::from_str(line).expect("a sample line");
            let roots: Vec<&str> = sample.roots.iter().map(String::as_str).collect();

            match (prune(&sample.text, &roots), &sample.node) {
                (Some(pruned), Answer::Pruned { content, message }) => {
                    answered += 1;

                    if pruned.content != *content || pruned.message != *message {
                        failures.push(format!("differs from Node's:\n{}", sample.text));
                    }
                }
                (Some(_), _) => failures.push(format!("answered where Node fails:\n{}", sample.text)),
                (None, Answer::Pruned { .. }) => handed_over += 1,
                (None, _) => node_failed += 1,
            }
        }

        eprintln!("answered {answered}, handed over {handed_over} that Node prunes, {node_failed} that Node fails");

        assert!(failures.is_empty(), "{} differences, the first:\n{}", failures.len(), failures[0]);
    }
}
