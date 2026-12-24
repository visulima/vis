//! The reader of `prek.toml` for the shapes a prek config has.
//!
//! Node reads the file with `smol-toml` (through `@visulima/fs/toml`). The reader here takes the plain subset and hands
//! everything else to Node, which then decides whether the file is valid and what it means:
//!
//! - `[table]` and `[[array of tables]]` headers of bare keys, where every table the path goes through is already there (a
//!   table is defined once, and an array of tables is extended only by its own header);
//! - `key = value` with a bare key (letters, digits, `_` and `-`, not all digits) and a value of one line: a basic string
//!   (the escapes `\\`, `\"`, `\n`, `\t`, `\r`, `\uXXXX` and `\UXXXXXXXX`), a literal string, a boolean, a decimal integer, or an
//!   array of those;
//! - comments, blank lines, a byte order mark, and `\r\n` line ends.
//!
//! Anything else is `Err`: dotted and quoted keys, multi-line strings and arrays, inline tables, floats, dates, other number
//! forms, a table or key defined twice, a table reached through one that is missing, and the characters the YAML reader
//! refuses (tabs, control characters, unusual spaces).

use super::value::{check_characters, Value};
use crate::js::is_index_like;
use crate::migrate::Declined;

type Table = Vec<(String, Node)>;

enum Node {
    Table(Table),
    /// An array of tables, built by `[[header]]` lines.
    Tables(Vec<Table>),
    Leaf(Value),
}

/// Parses the text of a config. The document is always a table.
pub(super) fn parse(text: &str) -> Result<Value, Declined> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let text = text.replace("\r\n", "\n");

    check_characters(&text)?;

    let mut root: Table = Vec::new();
    let mut current: Vec<String> = Vec::new();

    for raw in text.split('\n') {
        let line = raw.trim_matches(' ');

        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        if let Some(rest) = line.strip_prefix("[[") {
            let (path, after) = header(rest, "]]")?;

            end_of_line(after)?;
            open_tables(&mut root, &path)?;
            current = path;
        } else if let Some(rest) = line.strip_prefix('[') {
            let (path, after) = header(rest, "]")?;

            end_of_line(after)?;
            open_table(&mut root, &path)?;
            current = path;
        } else {
            let (key, value) = assignment(line)?;
            let table = locate(&mut root, &current)?;

            if table.iter().any(|(name, _)| *name == key) {
                return Err("a key defined twice");
            }

            table.push((key, Node::Leaf(value)));
        }
    }

    Ok(into_value(Node::Table(root)))
}

fn into_value(node: Node) -> Value {
    match node {
        Node::Leaf(value) => value,
        Node::Table(table) => Value::Map(table.into_iter().map(|(name, node)| (name, into_value(node))).collect()),
        Node::Tables(tables) => Value::Seq(tables.into_iter().map(|table| into_value(Node::Table(table))).collect()),
    }
}

/// The table a header path names: every segment is a table, or an array of tables whose last element counts.
fn locate<'a>(root: &'a mut Table, path: &[String]) -> Result<&'a mut Table, Declined> {
    let mut table = root;

    for segment in path {
        let entry = table.iter_mut().find(|(name, _)| name == segment).ok_or("a table that is not defined yet")?;

        table = match &mut entry.1 {
            Node::Table(inner) => inner,
            Node::Tables(tables) => tables.last_mut().ok_or("an empty array of tables")?,
            Node::Leaf(_) => return Err("a key used as a table"),
        };
    }

    Ok(table)
}

/// `[a.b]`: `a` is there, `b` is not.
fn open_table(root: &mut Table, path: &[String]) -> Result<(), Declined> {
    let (last, parents) = path.split_last().ok_or("an empty header")?;
    let table = locate(root, parents)?;

    if table.iter().any(|(name, _)| name == last) {
        return Err("a table defined twice");
    }

    table.push((last.clone(), Node::Table(Vec::new())));

    Ok(())
}

/// `[[a.b]]`: `a` is there, and `b` is not or is an array of tables.
fn open_tables(root: &mut Table, path: &[String]) -> Result<(), Declined> {
    let (last, parents) = path.split_last().ok_or("an empty header")?;
    let table = locate(root, parents)?;

    match table.iter_mut().find(|(name, _)| name == last) {
        None => table.push((last.clone(), Node::Tables(vec![Vec::new()]))),
        Some((_, Node::Tables(tables))) => tables.push(Vec::new()),
        Some(_) => return Err("an array of tables that is a table or a value"),
    }

    Ok(())
}

/// The dotted path of a header, from after its opening brackets, and what follows the closing ones.
fn header<'a>(text: &'a str, close: &str) -> Result<(Vec<String>, &'a str), Declined> {
    let end = text.find(close).ok_or("a header that does not end")?;
    let path =
        text[..end].split('.').map(|segment| bare_key(segment).map(str::to_owned)).collect::<Result<Vec<_>, _>>()?;

    Ok((path, &text[end + close.len()..]))
}

fn bare_key(key: &str) -> Result<&str, Declined> {
    let plain = !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'));

    if plain && !is_index_like(key) {
        Ok(key)
    } else {
        Err("a key the reader leaves to Node")
    }
}

/// Nothing, or a comment, may follow a header or a value.
fn end_of_line(rest: &str) -> Result<(), Declined> {
    let rest = rest.trim_start_matches(' ');

    if rest.is_empty() || rest.starts_with('#') {
        Ok(())
    } else {
        Err("text after a value")
    }
}

/// `key = value`.
fn assignment(line: &str) -> Result<(String, Value), Declined> {
    let (key, rest) = line.split_once('=').ok_or("a line that is not a key and a value")?;
    let key = bare_key(key.trim_end_matches(' '))?;
    let (value, after) = value(rest.trim_start_matches(' '))?;

    end_of_line(after)?;

    Ok((key.to_owned(), value))
}

/// A value from the start of `text`, and what follows it.
fn value(text: &str) -> Result<(Value, &str), Declined> {
    match text.chars().next() {
        Some('"') if text.starts_with("\"\"\"") => Err("a multi-line string"),
        Some('\'') if text.starts_with("'''") => Err("a multi-line string"),
        Some('"') => basic_string(&text[1..]),
        Some('\'') => {
            let end = text[1..].find('\'').ok_or("a string that does not end on its line")?;

            Ok((Value::Str(text[1..=end].to_owned()), &text[end + 2..]))
        }
        Some('[') => array(&text[1..]),
        Some(_) => scalar(text),
        None => Err("a key with no value"),
    }
}

/// A boolean or a decimal integer, up to the next space, comma, bracket or comment.
fn scalar(text: &str) -> Result<(Value, &str), Declined> {
    let end = text.find([' ', ',', ']', '#']).unwrap_or(text.len());
    let word = &text[..end];
    let rest = &text[end..];

    match word {
        "true" => return Ok((Value::Bool(true), rest)),
        "false" => return Ok((Value::Bool(false), rest)),
        _ => {}
    }

    // `[+-]?(0|[1-9][0-9]*)`: underscores, leading zeros, other bases and everything that has a point or an exponent are Node's, and
    // so is an integer that may not be a safe one (`smol-toml` throws for those, and 15 digits always fit).
    let digits = word.strip_prefix(['+', '-']).unwrap_or(word);
    let plain = !digits.is_empty()
        && digits.len() <= 15
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'));

    if plain {
        Ok((Value::Num, rest))
    } else {
        Err("a value the reader leaves to Node")
    }
}

/// After the opening quote.
fn basic_string(text: &str) -> Result<(Value, &str), Declined> {
    let mut value = String::new();
    let mut characters = text.char_indices();

    while let Some((at, character)) = characters.next() {
        match character {
            '"' => return Ok((Value::Str(value), &text[at + 1..])),
            '\\' => match characters.next() {
                Some((_, '\\')) => value.push('\\'),
                Some((_, '"')) => value.push('"'),
                Some((_, 'n')) => value.push('\n'),
                Some((_, 't')) => value.push('\t'),
                Some((_, 'r')) => value.push('\r'),
                Some((_, marker @ ('u' | 'U'))) => {
                    let width = if marker == 'u' { 4 } else { 8 };
                    let digits: String = characters.by_ref().take(width).map(|(_, digit)| digit).collect();
                    let code = (digits.len() == width && digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
                        .then(|| u32::from_str_radix(&digits, 16).ok())
                        .flatten();
                    let scalar = code.and_then(char::from_u32).filter(|scalar| *scalar >= ' ' && *scalar != '\u{7F}');

                    value.push(scalar.ok_or("a unicode escape the reader leaves to Node")?);
                }
                _ => return Err("an escape the reader leaves to Node"),
            },
            other => value.push(other),
        }
    }

    Err("a string that does not end on its line")
}

/// An array of scalars on one line, after the `[`.
fn array(text: &str) -> Result<(Value, &str), Declined> {
    let mut items = Vec::new();
    let mut rest = text.trim_start_matches(' ');

    loop {
        if let Some(after) = rest.strip_prefix(']') {
            return Ok((Value::Seq(items), after));
        }

        if matches!(rest.chars().next(), Some('[' | '{') | None) {
            return Err("an array the reader leaves to Node");
        }

        let (item, after) = value(rest)?;

        items.push(item);

        rest = after.trim_start_matches(' ');

        match rest.strip_prefix(',') {
            Some(after) => rest = after.trim_start_matches(' '),
            None if rest.starts_with(']') => {}
            None => return Err("an array the reader leaves to Node"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Value {
        Value::Str(value.to_owned())
    }

    #[test]
    fn tables_and_arrays_of_tables_build_the_document() {
        let parsed = parse(
            "# c\nfail_fast = true\n\n[[repos]]\nrepo = \"local\" # here\n\n[[repos.hooks]]\nid = 'a'\nargs = [\"--fix\", 'b',]\n\n[[repos.hooks]]\nid = \"b\"\n\n[[repos]]\nrepo = \"x\"\n\n[ci]\nretries = 2\n",
        )
        .unwrap();

        assert_eq!(parsed.get("fail_fast"), Some(&Value::Bool(true)));

        let Some(Value::Seq(repos)) = parsed.get("repos") else { panic!("repos is an array") };

        assert_eq!(repos.len(), 2);
        assert_eq!(repos[0].get("repo"), Some(&text("local")));
        assert_eq!(
            repos[0].get("hooks"),
            Some(&Value::Seq(vec![
                Value::Map(vec![
                    ("id".to_owned(), text("a")),
                    ("args".to_owned(), Value::Seq(vec![text("--fix"), text("b")]))
                ]),
                Value::Map(vec![("id".to_owned(), text("b"))]),
            ]))
        );
        assert_eq!(parsed.get("ci").and_then(|ci| ci.get("retries")), Some(&Value::Num));
    }

    #[test]
    fn an_empty_document_is_an_empty_table() {
        assert_eq!(parse("# nothing\n"), Ok(Value::Map(Vec::new())));
        assert_eq!(parse("\u{FEFF}"), Ok(Value::Map(Vec::new())));
    }

    #[test]
    fn strings_take_the_escapes_of_a_basic_string() {
        assert_eq!(parse("a = \"x\\ty\\u00e9\\\"\"\n").unwrap().get("a"), Some(&text("x\tyé\"")));
        assert_eq!(parse("a = 'x\\ty'\n").unwrap().get("a"), Some(&text("x\\ty")));
    }

    #[test]
    fn what_the_subset_does_not_cover_is_nodes() {
        for source in [
            "a.b = 1\n",
            "\"a\" = 1\n",
            "a = { b = 1 }\n",
            "a = \"\"\"b\"\"\"\n",
            "a = '''b'''\n",
            "a = 1.5\n",
            "a = 0x1F\n",
            "a = 1_000\n",
            "a = 01\n",
            "a = 9007199254740993\n",
            "a = 1234567890123456\n",
            "a = [-9007199254740993]\n",
            "a = 1979-05-27\n",
            "a = [[1]]\n",
            "a = [\n  1,\n]\n",
            "a = 1\na = 2\n",
            "[a]\n[a]\n",
            "[[a]]\n[a]\n",
            "[a.b]\n",
            "[[a.b]]\n",
            "a = \"\\q\"\n",
            "a = \"\\ud800\"\n",
            "a = \"b\n",
            "a =\n",
            "a\n",
            "a = 1 b\n",
            "1 = 1\n",
            "__proto__ = 1\n",
            "a = \"\t\"\n",
        ] {
            assert!(parse(source).is_err(), "{source:?} should be Node's");
        }
    }
}
