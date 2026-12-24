//! The reader of `.pre-commit-config.yaml` for the shapes a pre-commit config has.
//!
//! Node reads the file with `@visulima/yaml`'s `parse` (YAML 1.2, the core schema, strict). Its rules are a good deal wider than
//! what a hook config uses and a good deal stricter than a generic reader: it rejects a duplicate key, a nested compact
//! mapping, an unknown alias, and more. The reader here takes the plain subset of the language and hands everything else to
//! Node, which then decides whether the file is valid and what it means:
//!
//! - block mappings and block sequences, indented by spaces, with a sequence allowed at the indentation of its key, and a
//!   mapping or a scalar starting on the line of a `- `;
//! - keys of letters, digits, `_`, `-` and `.` that are text under the core schema, and a plain, `'single'` or `"double"`
//!   quoted scalar on one line as the value (a quoted one with the escapes `\\`, `\"`, `\/`, `\n`, `\t` only);
//! - a flow sequence of such scalars on one line;
//! - comments, blank lines, one leading `---`, a byte order mark, and `\r\n` line ends.
//!
//! Plain scalars are resolved by the core schema (`null`, `true`, numbers; `yes` and `on` are text), exactly: the corpus
//! (`hook-migrate-prek-corpus.json`) holds the answer of `@visulima/yaml` for each spelling.
//!
//! Anything else is `Err`: tabs, other control characters and unusual spaces, a lone `\r`, anchors, aliases, tags, directives,
//! further documents, block scalars, multi-line scalars, flow mappings, nested or multi-line flow sequences, quoted and
//! non-text keys, a duplicate key, `<<`, and any indentation that is not plainly the structure.

use super::value::Value;
use crate::migrate::Declined;

/// Parses the text of a config. An empty document (nothing but comments, blank lines and a `---`) is `Value::Null`.
pub(super) fn parse(text: &str) -> Result<Value, Declined> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let text = text.replace("\r\n", "\n");

    super::value::check_characters(&text)?;

    let mut lines = Vec::new();

    for raw in text.split('\n') {
        let indent = raw.len() - raw.trim_start_matches(' ').len();
        let body = raw[indent..].trim_end_matches(' ');

        if body.is_empty() || body.starts_with('#') {
            continue;
        }

        lines.push(Line { indent, body: body.to_owned() });
    }

    let mut start = 0;

    // One `---` before the content, which may carry a comment.
    if let Some(first) = lines.first() {
        if first.indent == 0 && is_marker(&first.body, "---") {
            if first.body != "---" && !first.body[3..].trim_start_matches(' ').starts_with('#') {
                return Err("a document start marker with content on its line");
            }

            start = 1;
        }
    }

    let lines = lines.split_off(start);

    if lines.is_empty() {
        return Ok(Value::Null);
    }

    let mut parser = Parser { lines, position: 0, depth: 0 };

    if parser.lines[0].indent != 0 {
        return Err("a document that starts indented");
    }

    let value = parser.block(0)?;

    if parser.position != parser.lines.len() {
        return Err("content after the document");
    }

    Ok(value)
}

/// Whether `body` is a document marker (`---` or `...`) on its own or followed by a space.
fn is_marker(body: &str, marker: &str) -> bool {
    body == marker || body.strip_prefix(marker).is_some_and(|rest| rest.starts_with(' '))
}

struct Line {
    indent: usize,
    body: String,
}

/// Deeper documents are Node's: the reader recurses once per level.
const MAX_DEPTH: usize = 64;

struct Parser {
    lines: Vec<Line>,
    position: usize,
    depth: usize,
}

/// `- ` or a lone `-`.
fn is_item(body: &str) -> bool {
    body == "-" || body.starts_with("- ")
}

impl Parser {
    /// The node whose first line is the current one, at `indent`.
    fn block(&mut self, indent: usize) -> Result<Value, Declined> {
        if self.depth >= MAX_DEPTH {
            return Err("a document nested deeper than the reader takes");
        }

        self.depth += 1;

        let value = self.node(indent);

        self.depth -= 1;

        value
    }

    fn node(&mut self, indent: usize) -> Result<Value, Declined> {
        let body = &self.lines[self.position].body;

        if is_marker(body, "---") || is_marker(body, "...") {
            return Err("a document marker inside the document");
        }

        if is_item(body) {
            self.sequence(indent)
        } else if key_of(body).is_ok() {
            self.mapping(indent)
        } else {
            // A scalar on its own line (the item of `- scalar` is read through here).
            let value = scalar(&self.lines[self.position].body.clone())?;

            self.position += 1;

            Ok(value)
        }
    }

    fn sequence(&mut self, indent: usize) -> Result<Value, Declined> {
        let mut items = Vec::new();

        while let Some(line) = self.lines.get(self.position) {
            if line.indent > indent {
                return Err("an indentation that is not the structure");
            }

            if line.indent < indent || !is_item(&line.body) {
                break;
            }

            let rest = line.body[1..].trim_start_matches(' ').to_owned();

            if rest.is_empty() {
                self.position += 1;

                let nested = self.lines.get(self.position).filter(|next| next.indent > indent).map(|next| next.indent);

                // An empty item is `null`, and Node's parser attaches the items after it to the wrong sequence (see below).
                let Some(inner) = nested else { return Err("an empty sequence item") };

                items.push(self.block(inner)?);
            } else if is_item(&rest) {
                // `- - a`
                return Err("a sequence that starts on the line of a dash");
            } else {
                // The item starts on the line of the dash: what follows it sits at a column of its own.
                let column = indent + (line.body.len() - rest.len());

                self.lines[self.position] = Line { body: rest, indent: column };
                items.push(self.block(column)?);
            }

            // Node's parser reads `-\n -\n-` and `- -\n-` as one sequence in one item, so a sequence in a sequence is Node's.
            if matches!(items.last(), Some(Value::Seq(_))) {
                return Err("a sequence inside a sequence");
            }
        }

        Ok(Value::Seq(items))
    }

    fn mapping(&mut self, indent: usize) -> Result<Value, Declined> {
        let mut pairs: Vec<(String, Value)> = Vec::new();

        while let Some(line) = self.lines.get(self.position) {
            if line.indent > indent {
                return Err("an indentation that is not the structure");
            }

            if line.indent < indent {
                break;
            }

            if is_item(&line.body) {
                return Err("a sequence item where a key belongs");
            }

            if is_marker(&line.body, "---") || is_marker(&line.body, "...") {
                return Err("a document marker inside the document");
            }

            let (key, rest) = key_of(&line.body.clone())?;

            if pairs.iter().any(|(name, _)| *name == key) {
                return Err("a duplicate key");
            }

            let value = if rest.is_empty() {
                self.position += 1;

                match self.lines.get(self.position) {
                    Some(next) if next.indent > indent => {
                        let inner = next.indent;

                        self.block(inner)?
                    }
                    Some(next) if next.indent == indent && is_item(&next.body) => self.sequence(indent)?,
                    _ => Value::Null,
                }
            } else {
                let value = scalar(&rest)?;

                self.position += 1;

                value
            };

            pairs.push((key, value));
        }

        Ok(Value::Map(pairs))
    }
}

/// The key of a `key: rest` line and what follows the colon (with a comment cut off, and the spaces around it).
fn key_of(body: &str) -> Result<(String, String), Declined> {
    let key_end = body
        .find(|character: char| !(character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')))
        .unwrap_or(body.len());
    let key = &body[..key_end];
    let after = &body[key_end..];

    let starts_well =
        key.chars().next().is_some_and(|first| first.is_ascii_alphabetic() || first == '_' || first == '.');

    if !starts_well || !after.starts_with(':') || !(after.len() == 1 || after[1..].starts_with(' ')) {
        return Err("a line that is not `key: value`");
    }

    // A key the core schema reads as `null`, a boolean or a number is not text; `__proto__` is no plain property.
    if !matches!(resolve(key), Value::Str(_)) || key == "__proto__" {
        return Err("a key that is not plain text");
    }

    let rest = after[1..].trim_start_matches(' ');

    // `key: # comment` has no value on its line.
    let rest = if rest.starts_with('#') { "" } else { rest };

    Ok((key.to_owned(), rest.to_owned()))
}

/// The scalar or flow sequence that makes up `text` (the rest of a line).
fn scalar(text: &str) -> Result<Value, Declined> {
    match text.chars().next() {
        Some('"') => {
            let (value, rest) = double_quoted(&text[1..])?;

            end_of_line(rest)?;

            Ok(Value::Str(value))
        }
        Some('\'') => {
            let (value, rest) = single_quoted(&text[1..])?;

            end_of_line(rest)?;

            Ok(Value::Str(value))
        }
        Some('[') => flow_sequence(&text[1..]),
        _ => plain(text),
    }
}

/// What may follow a quoted scalar or a flow sequence: nothing, or a comment after a space.
fn end_of_line(rest: &str) -> Result<(), Declined> {
    let trimmed = rest.trim_start_matches(' ');

    if trimmed.is_empty() || (trimmed.starts_with('#') && trimmed.len() < rest.len()) {
        Ok(())
    } else {
        Err("text after a quoted scalar")
    }
}

/// After the opening quote: the text up to the closing one, and what follows it. Only the escapes a command line has.
fn double_quoted(text: &str) -> Result<(String, &str), Declined> {
    let mut value = String::new();
    let mut characters = text.char_indices();

    while let Some((at, character)) = characters.next() {
        match character {
            '"' => return finish_quoted(value, text, at),
            '\\' => match characters.next() {
                Some((_, '\\')) => value.push('\\'),
                Some((_, '"')) => value.push('"'),
                Some((_, '/')) => value.push('/'),
                Some((_, 'n')) => value.push('\n'),
                Some((_, 't')) => value.push('\t'),
                _ => return Err("an escape the reader leaves to Node"),
            },
            other => value.push(other),
        }
    }

    Err("a quoted scalar that does not end on its line")
}

fn single_quoted(text: &str) -> Result<(String, &str), Declined> {
    let mut value = String::new();
    let mut characters = text.char_indices().peekable();

    while let Some((at, character)) = characters.next() {
        if character == '\'' {
            if characters.peek().is_some_and(|(_, next)| *next == '\'') {
                characters.next();
                value.push('\'');
            } else {
                return finish_quoted(value, text, at);
            }
        } else {
            value.push(character);
        }
    }

    Err("a quoted scalar that does not end on its line")
}

/// The closing quote is at byte `at` of `text`; what follows needs a space before a comment.
fn finish_quoted(value: String, text: &str, at: usize) -> Result<(String, &str), Declined> {
    let rest = &text[at + 1..];

    if rest.starts_with('#') {
        return Err("a comment with no space before it");
    }

    Ok((value, rest))
}

/// A flow sequence of scalars on one line, from after the `[`.
fn flow_sequence(text: &str) -> Result<Value, Declined> {
    let mut items = Vec::new();
    let mut rest = text.trim_start_matches(' ');

    if let Some(after) = rest.strip_prefix(']') {
        end_of_line(after)?;

        return Ok(Value::Seq(items));
    }

    loop {
        rest = rest.trim_start_matches(' ');

        let (item, after) = match rest.chars().next() {
            Some('"') => {
                let (value, after) = double_quoted(&rest[1..])?;

                (Value::Str(value), after)
            }
            Some('\'') => {
                let (value, after) = single_quoted(&rest[1..])?;

                (Value::Str(value), after)
            }
            Some(_) => {
                let end = rest.find([',', ']']).ok_or("a flow sequence that does not end on its line")?;
                let word = rest[..end].trim_end_matches(' ');

                (flow_plain(word)?, &rest[end..])
            }
            None => return Err("a flow sequence that does not end on its line"),
        };

        items.push(item);

        rest = after.trim_start_matches(' ');

        match rest.chars().next() {
            Some(',') => {
                rest = &rest[1..];

                if rest.trim_start_matches(' ').starts_with(']') {
                    return Err("a trailing comma in a flow sequence");
                }
            }
            Some(']') => {
                end_of_line(&rest[1..])?;

                return Ok(Value::Seq(items));
            }
            _ => return Err("text in a flow sequence the reader does not take"),
        }
    }
}

/// A plain scalar inside `[ ]`: none of the characters that mean something there or at the start of a node.
fn flow_plain(word: &str) -> Result<Value, Declined> {
    if word.is_empty() || word.contains(['[', '{', '}', '#', ':', '"', '\'']) {
        return Err("a flow scalar the reader leaves to Node");
    }

    check_plain_start(word)?;

    Ok(resolve(word))
}

/// A plain scalar on a line of its own or after `key: `, with a trailing ` # comment` cut off.
fn plain(text: &str) -> Result<Value, Declined> {
    let text = match text.find(" #") {
        Some(at) => text[..at].trim_end_matches(' '),
        None => text,
    };

    if text.is_empty() {
        return Err("an empty scalar");
    }

    check_plain_start(text)?;

    // `key: a: b` and `key: a:` are errors for Node, and `[`, `{` and `,` inside are only plain outside a flow node.
    if text.contains(": ") || text.ends_with(':') || text.starts_with("---") || text.starts_with("...") {
        return Err("a scalar with a colon that makes it a mapping, or a marker");
    }

    Ok(resolve(text))
}

/// The first character of a plain scalar must not be an indicator.
fn check_plain_start(text: &str) -> Result<(), Declined> {
    let mut characters = text.chars();
    let first = characters.next().ok_or("an empty scalar")?;
    let second = characters.next();

    let indicator = matches!(
        first,
        ',' | '[' | ']' | '{' | '}' | '#' | '&' | '*' | '!' | '|' | '>' | '\'' | '"' | '%' | '@' | '`' | ':'
    ) || (matches!(first, '-' | '?') && second.is_none_or(|next| next == ' '));

    if indicator {
        Err("a scalar that starts with an indicator")
    } else {
        Ok(())
    }
}

/// A plain scalar under the YAML 1.2 core schema.
fn resolve(text: &str) -> Value {
    match text {
        "~" | "null" | "Null" | "NULL" => Value::Null,
        "true" | "True" | "TRUE" => Value::Bool(true),
        "false" | "False" | "FALSE" => Value::Bool(false),
        _ if is_number(text) => Value::Num,
        _ => Value::Str(text.to_owned()),
    }
}

/// The integers, floats, infinities and NaNs of the core schema.
fn is_number(text: &str) -> bool {
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);

    if matches!(unsigned, ".inf" | ".Inf" | ".INF") {
        return true;
    }

    // `.nan` takes no sign.
    if matches!(text, ".nan" | ".NaN" | ".NAN") {
        return true;
    }

    if let Some(digits) = text.strip_prefix("0o") {
        return !digits.is_empty() && digits.bytes().all(|byte| matches!(byte, b'0'..=b'7'));
    }

    if let Some(digits) = text.strip_prefix("0x") {
        return !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    }

    // `[-+]?(\.[0-9]+|[0-9]+(\.[0-9]*)?)([eE][-+]?[0-9]+)?`
    let bytes = unsigned.as_bytes();
    let digits = |from: usize| bytes[from..].iter().take_while(|byte| byte.is_ascii_digit()).count();
    let mut at = 0;
    let whole = digits(at);

    at += whole;

    if at < bytes.len() && bytes[at] == b'.' {
        at += 1;

        let fraction = digits(at);

        at += fraction;

        if whole == 0 && fraction == 0 {
            return false;
        }
    } else if whole == 0 {
        return false;
    }

    if at < bytes.len() && matches!(bytes[at], b'e' | b'E') {
        at += 1;

        if at < bytes.len() && matches!(bytes[at], b'+' | b'-') {
            at += 1;
        }

        let exponent = digits(at);

        if exponent == 0 {
            return false;
        }

        at += exponent;
    }

    at == bytes.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: Vec<(&str, Value)>) -> Value {
        Value::Map(pairs.into_iter().map(|(key, value)| (key.to_owned(), value)).collect())
    }

    fn text(value: &str) -> Value {
        Value::Str(value.to_owned())
    }

    #[test]
    fn a_hook_config_is_a_mapping_of_sequences_of_mappings() {
        let parsed = parse(
            "# top\nrepos:\n  - repo: local # here\n    hooks:\n      - id: a\n        args: [--fix, \"b c\", 'd']\n",
        )
        .unwrap();

        assert_eq!(
            parsed,
            map(vec![(
                "repos",
                Value::Seq(vec![map(vec![
                    ("repo", text("local")),
                    (
                        "hooks",
                        Value::Seq(vec![map(vec![
                            ("id", text("a")),
                            ("args", Value::Seq(vec![text("--fix"), text("b c"), text("d")])),
                        ])])
                    ),
                ])])
            )])
        );
    }

    #[test]
    fn a_sequence_may_sit_at_the_indentation_of_its_key() {
        assert_eq!(
            parse("a:\n- b\n- c\nd: e\n").unwrap(),
            map(vec![("a", Value::Seq(vec![text("b"), text("c")])), ("d", text("e"))])
        );
    }

    #[test]
    fn an_empty_document_is_null() {
        for source in ["", "\n", "# nothing\n", "---\n", "--- # c\n", "\u{FEFF}\n"] {
            assert_eq!(parse(source), Ok(Value::Null), "{source:?}");
        }
    }

    #[test]
    fn line_ends_and_a_byte_order_mark_do_not_change_the_data() {
        assert_eq!(parse("\u{FEFF}a: b\r\nc:\r\n  - d\r\n"), parse("a: b\nc:\n  - d\n"));
    }

    #[test]
    fn plain_scalars_are_resolved_by_the_core_schema() {
        let value = |source: &str| parse(&format!("k: {source}\n")).map(|parsed| parsed.get("k").cloned().unwrap());

        for (source, expected) in [
            ("~", Value::Null),
            ("null", Value::Null),
            ("true", Value::Bool(true)),
            ("False", Value::Bool(false)),
            ("yes", text("yes")),
            ("on", text("on")),
            ("12", Value::Num),
            ("-1.5e3", Value::Num),
            (".5", Value::Num),
            ("1.", Value::Num),
            ("0x1F", Value::Num),
            ("0o17", Value::Num),
            (".inf", Value::Num),
            ("0b101", text("0b101")),
            ("1_000", text("1_000")),
            ("1.2.3", text("1.2.3")),
            ("1:30", text("1:30")),
            ("2024-01-31", text("2024-01-31")),
            ("a#b", text("a#b")),
            ("a # b", text("a")),
            ("-x", text("-x")),
            ("--fix", text("--fix")),
            ("'it''s'", text("it's")),
            ("\"a\\tb\"", text("a\tb")),
        ] {
            assert_eq!(value(source), Ok(expected), "{source}");
        }
    }

    #[test]
    fn what_the_subset_does_not_cover_is_nodes() {
        for source in [
            "a: &x b\n",
            "a: *x\n",
            "a: !!str b\n",
            "a: |\n  b\n",
            "a: >\n  b\n",
            "a: {b: c}\n",
            "a: [b, [c]]\n",
            "a: [b,\n  c]\n",
            "a: [b, c,]\n",
            "a: b\n  c\n",
            "a: \"b\nc\"\n",
            "a: \"\\u00e9\"\n",
            "a: b: c\n",
            "a: b:\n",
            "? a\n: b\n",
            "\"a\": b\n",
            "<<: x\n",
            "a: 1\na: 2\n",
            "a: 1\n---\nb: 2\n",
            "%YAML 1.2\n---\na: 1\n",
            "a:\tb\n",
            "a: b\rc: d\n",
            "a: \u{7}\n",
            "a: b\n c: d\n",
            "- a\nb: c\n",
            "a: 1\n- b\n",
            "a:\n- -\n- c\n",
            "a:\n- - b\n",
            "a:\n-\n- c\n",
            "a:\n-\n -\n- c\n",
            "a:\n-\n  - b\n- c\n",
            "true: x\n",
            "__proto__: x\n",
            "k: @x\n",
            "k: %x\n",
            "k: `x`\n",
            "k: - x\n",
            "k: ? x\n",
            "k: ---\n",
        ] {
            assert!(parse(source).is_err(), "{source:?} should be Node's");
        }
    }

    #[test]
    fn a_document_nested_too_deeply_is_nodes() {
        let deep: String = (0..80).map(|level| format!("{}k{level}:\n", "  ".repeat(level))).collect();

        assert!(parse(&deep).is_err());
    }
}
