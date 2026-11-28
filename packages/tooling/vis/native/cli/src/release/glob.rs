//! The part of the glob matcher Node uses for package and branch names (`zeptomatch`) that is reproduced exactly:
//! `*`, `?`, `[...]` classes and `{a,b}` alternations, over ASCII, with `/` as the separator.
//!
//! A pattern or a name outside that subset is [`HandOver::UnsupportedGlob`], so the caller delegates instead of
//! guessing: `**` (it has separator rules of its own), a leading `!` (negation), a backslash, `{1..3}` ranges,
//! nested or one-armed braces, classes with ranges the matcher would reject or with `-` placed loosely, and
//! anything that is not ASCII. Every other character is literal, which includes `@ + ( ) | . ^ $` (zeptomatch escapes
//! them) and a `!` that is not the first character.
//!
//! The semantics are those of the regular expression the matcher builds: anchored at both ends, `*` is any run of
//! characters but `/` and `\`, `?` is one such character, a class never matches a separator, and the whole pattern
//! may be followed by one optional trailing separator.

use super::HandOver;

#[derive(Debug)]
enum Node {
    Alt(Vec<Vec<Node>>),
    Any,
    Class { items: Vec<(u8, u8)>, negated: bool },
    Lit(u8),
    Slash,
    Star,
}

/// `GLOB_META_RE`: a pattern with one of `! ( ) * + ? @ [ ] { | }` is a glob to the callers that tell globs from literal
/// names (group members, channel names); anything else is a name.
pub(crate) fn has_meta(pattern: &str) -> bool {
    pattern.contains(['!', '(', ')', '*', '+', '?', '@', '[', ']', '{', '|', '}'])
}

fn is_separator(byte: u8) -> bool {
    byte == b'/' || byte == b'\\'
}

fn is_class_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'@')
}

/// `[a-z]` and `[0-9]` ranges only, with both ends of one kind and in order.
fn class_range(from: u8, to: u8) -> bool {
    (from.is_ascii_lowercase() && to.is_ascii_lowercase() && from <= to)
        || (from.is_ascii_uppercase() && to.is_ascii_uppercase() && from <= to)
        || (from.is_ascii_digit() && to.is_ascii_digit() && from <= to)
}

/// Parses the class that opens at `bytes[at]` (a `[`); returns it and the index after its `]`.
fn parse_class(bytes: &[u8], at: usize) -> Result<(Node, usize), HandOver> {
    let mut index = at + 1;
    let negated = matches!(bytes.get(index), Some(b'!' | b'^'));

    if negated {
        index += 1;
    }

    let mut items = Vec::new();

    loop {
        let Some(&byte) = bytes.get(index) else {
            return Err(HandOver::UnsupportedGlob);
        };

        if byte == b']' {
            break;
        }

        if !is_class_char(byte) {
            return Err(HandOver::UnsupportedGlob);
        }

        if bytes.get(index + 1) == Some(&b'-') {
            let Some(&to) = bytes.get(index + 2) else {
                return Err(HandOver::UnsupportedGlob);
            };

            if !class_range(byte, to) {
                return Err(HandOver::UnsupportedGlob);
            }

            items.push((byte, to));
            index += 3;
        } else {
            items.push((byte, byte));
            index += 1;
        }
    }

    if items.is_empty() {
        return Err(HandOver::UnsupportedGlob);
    }

    Ok((Node::Class { items, negated }, index + 1))
}

/// The nodes of one stretch of the pattern; `inside_braces` ends it at `,` or `}` and rejects a nested `{`.
fn parse_sequence(bytes: &[u8], mut index: usize, inside_braces: bool) -> Result<(Vec<Node>, usize), HandOver> {
    let mut nodes = Vec::new();

    while let Some(&byte) = bytes.get(index) {
        match byte {
            b',' | b'}' if inside_braces => break,
            b'\\' | b'}' | b']' => return Err(HandOver::UnsupportedGlob),
            b'*' => {
                if bytes.get(index + 1) == Some(&b'*') {
                    return Err(HandOver::UnsupportedGlob);
                }

                nodes.push(Node::Star);
                index += 1;
            }
            b'?' => {
                nodes.push(Node::Any);
                index += 1;
            }
            b'/' => {
                nodes.push(Node::Slash);
                index += 1;
            }
            b'[' => {
                let (class, next) = parse_class(bytes, index)?;

                nodes.push(class);
                index = next;
            }
            b'{' => {
                if inside_braces {
                    return Err(HandOver::UnsupportedGlob);
                }

                let mut arms = Vec::new();

                index += 1;

                loop {
                    let (arm, next) = parse_sequence(bytes, index, true)?;

                    arms.push(arm);
                    index = next;

                    match bytes.get(index) {
                        Some(b',') => index += 1,
                        Some(b'}') => {
                            index += 1;

                            break;
                        }
                        _ => return Err(HandOver::UnsupportedGlob),
                    }
                }

                // `{a}` and `{}` are left to Node, and so are `{1..3}` and `{a..c}` ranges.
                if arms.len() < 2 {
                    return Err(HandOver::UnsupportedGlob);
                }

                nodes.push(Node::Alt(arms));
            }
            _ => {
                nodes.push(Node::Lit(byte));
                index += 1;
            }
        }
    }

    Ok((nodes, index))
}

fn compile(pattern: &str) -> Result<Vec<Node>, HandOver> {
    if !pattern.is_ascii() || pattern.starts_with('!') || has_range_braces(pattern) {
        return Err(HandOver::UnsupportedGlob);
    }

    let (nodes, end) = parse_sequence(pattern.as_bytes(), 0, false)?;

    if end != pattern.len() {
        return Err(HandOver::UnsupportedGlob);
    }

    Ok(nodes)
}

/// A `..` anywhere may be a `{1..3}` range, which the matcher expands; a pattern holding one is not reproduced.
fn has_range_braces(pattern: &str) -> bool {
    pattern.contains("..")
}

fn run(nodes: &[Node], text: &[u8], done: &dyn Fn(&[u8]) -> bool) -> bool {
    let Some((first, rest)) = nodes.split_first() else {
        return done(text);
    };

    match first {
        Node::Lit(byte) => text.first() == Some(byte) && run(rest, &text[1..], done),
        Node::Slash => text.first().is_some_and(|byte| is_separator(*byte)) && run(rest, &text[1..], done),
        Node::Any => text.first().is_some_and(|byte| !is_separator(*byte)) && run(rest, &text[1..], done),
        Node::Class { items, negated } => {
            text.first().is_some_and(|byte| {
                let listed = items.iter().any(|(from, to)| (*from..=*to).contains(byte));

                !is_separator(*byte) && listed != *negated
            }) && run(rest, &text[1..], done)
        }
        Node::Star => {
            let mut length = 0;

            loop {
                if run(rest, &text[length..], done) {
                    return true;
                }

                if length < text.len() && !is_separator(text[length]) {
                    length += 1;
                } else {
                    return false;
                }
            }
        }
        Node::Alt(arms) => arms.iter().any(|arm| run(arm, text, &|after: &[u8]| run(rest, after, done))),
    }
}

/// `zeptomatch(pattern, name)`. The compiled regular expression ends in an optional separator, so `a` also matches `a/`.
pub(crate) fn matches(pattern: &str, name: &str) -> Result<bool, HandOver> {
    let nodes = compile(pattern)?;

    if !name.is_ascii() || name.contains('\\') {
        return Err(HandOver::UnsupportedGlob);
    }

    let bytes = name.as_bytes();
    let whole = |text: &[u8]| text.is_empty();

    if run(&nodes, bytes, &whole) {
        return Ok(true);
    }

    Ok(bytes.last().is_some_and(|byte| *byte == b'/') && run(&nodes, &bytes[..bytes.len() - 1], &whole))
}
