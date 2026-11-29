//! Change files (`<changesDir>/*.md`): the parser (`src/release/core/change-file.ts`) for the shape the native side
//! reproduces, and the directory reader (`change-file-reader.ts`).
//!
//! Node parses the frontmatter as YAML 1.2. This reader takes the flat mapping every `vis release add` writes, one
//! `package: level` per line, and nothing else:
//!
//! - keys: a plain word (a letter, then letters, digits, `_ - . /`), or one in double or single quotes with no escape;
//! - values: `major`, `minor`, `patch` or `none`, plain or quoted; a blank value (the implicit, heading-depth form), a
//!   comment after a value, an indented line (the nested form), a tab, duplicate keys and every other YAML construct
//!   are handed over, because the parser would read them differently or the answer needs more than this reader has;
//! - blank lines and whole-line comments are skipped; a frontmatter with nothing else is an empty change file.
//!
//! The body is not read: the plan never uses it, so a body Node would reject cannot change the answer. Inputs on which
//! Node throws (`BUMP_FILE_INVALID`) are handed over like the rest.

use std::path::{Component, Path, PathBuf};

use super::{Bump, HandOver};
use crate::js::is_index_like;

/// What a change file says, in the order Node's `Object.entries` lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Payload {
    /// `package: level` entries, in file order.
    Bumps(Vec<(String, Bump)>),
    /// One package with options: the shape the reader does not produce, which the plan engine still takes.
    Nested {
        bump: Bump,
        cascade: Option<Vec<(String, Bump)>>,
        package: String,
        release_as: Option<String>,
        replay: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChangeFile {
    /// The text after the closing `---` line (the second capture of `FRONTMATTER_RE`), untrimmed. The plan never reads it;
    /// `release changelog` renders it.
    pub(crate) body: String,
    pub(crate) path: String,
    pub(crate) payload: Payload,
}

fn decline<T>(reason: &'static str) -> Result<T, HandOver> {
    Err(HandOver::ChangeFile(reason))
}

/// `PACKAGE_NAME_RE` with the length and first-character rules of `isValidPackageName`.
pub(crate) fn is_valid_package_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 214 || !name.is_ascii() || name.starts_with(['.', '_', '-']) {
        return false;
    }

    let word = |segment: &str| {
        !segment.is_empty()
            && segment.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    };
    let mut rest = name;

    if let Some(after) = rest.strip_prefix('@') {
        let Some((scope, tail)) = after.split_once('/') else {
            return false;
        };

        if scope.is_empty() || !scope.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
            return false;
        }

        rest = tail;
    }

    let (path, suffix) = match rest.split_once(':') {
        Some((path, suffix)) => (path, Some(suffix)),
        None => (rest, None),
    };

    path.split('/').all(word) && suffix.is_none_or(word)
}

/// The frontmatter of `FRONTMATTER_RE` (`^---\r?\n([\s\S]*?)\r?\n---\r?\n?([\s\S]*)$`): what lies between the opening line
/// and the first line that starts with `---`. The closing `---` need not be followed by a line break.
fn frontmatter(content: &str) -> Result<&str, HandOver> {
    split(content).map(|(frontmatter, _)| frontmatter)
}

/// The two captures of `FRONTMATTER_RE`: the frontmatter, and what follows the closing `---` and its optional `\r` and `\n`.
fn split(content: &str) -> Result<(&str, &str), HandOver> {
    let Some(rest) = content.strip_prefix("---") else {
        return decline("no frontmatter");
    };
    let rest = rest.strip_prefix('\r').unwrap_or(rest);
    let Some(rest) = rest.strip_prefix('\n') else {
        return decline("no frontmatter");
    };

    let bytes = rest.as_bytes();

    for at in 0..bytes.len() {
        let line_break = if bytes[at] == b'\r' && bytes.get(at + 1) == Some(&b'\n') {
            at + 2
        } else if bytes[at] == b'\n' {
            at + 1
        } else {
            continue;
        };

        if bytes[line_break..].starts_with(b"---") {
            // `\r?\n?` after the closing marker, each taken when present, then the rest is the body.
            let after = &rest[line_break + 3..];
            let after = after.strip_prefix('\r').unwrap_or(after);
            let after = after.strip_prefix('\n').unwrap_or(after);

            return Ok((&rest[..at], after));
        }
    }

    decline("no frontmatter")
}

/// A plain scalar that YAML 1.2 does not read as a string: `null`, `true` and `false` in their three spellings.
fn is_core_keyword(word: &str) -> bool {
    matches!(word, "null" | "Null" | "NULL" | "true" | "True" | "TRUE" | "false" | "False" | "FALSE")
}

/// The key of one line and the text after its colon.
fn split_entry(line: &str) -> Result<(String, &str), HandOver> {
    let bytes = line.as_bytes();

    let (key, after) = match bytes.first() {
        Some(b'"') => {
            let Some(end) = line[1..].find('"').map(|end| end + 1) else {
                return decline("unterminated quote");
            };

            if line[1..end].contains(['\\', '\n']) {
                return decline("escape in a quoted key");
            }

            (line[1..end].to_owned(), &line[end + 1..])
        }
        Some(b'\'') => {
            let Some(end) = line[1..].find('\'').map(|end| end + 1) else {
                return decline("unterminated quote");
            };

            if line[end + 1..].starts_with('\'') {
                return decline("escape in a quoted key");
            }

            (line[1..end].to_owned(), &line[end + 1..])
        }
        Some(byte) if byte.is_ascii_alphabetic() => {
            let end = line
                .bytes()
                .position(|byte| !(byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b'/')))
                .unwrap_or(line.len());

            if is_core_keyword(&line[..end]) {
                return decline("a key YAML reads as a boolean or null");
            }

            (line[..end].to_owned(), &line[end..])
        }
        _ => return decline("key shape"),
    };

    let Some(value) = after.strip_prefix(':') else {
        return decline("key shape");
    };

    // A colon with no space after it is part of a plain scalar, not a mapping indicator.
    if !value.is_empty() && !value.starts_with(' ') {
        return decline("key shape");
    }

    Ok((key, value))
}

/// The payload of the frontmatter text, or a hand-over.
fn parse_mapping(text: &str) -> Result<Payload, HandOver> {
    if text.contains('\t') {
        return decline("tab");
    }

    let mut bumps: Vec<(String, Bump)> = Vec::new();

    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);

        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }

        if line.starts_with(' ') {
            return decline("indented line (a nested entry)");
        }

        let (key, value) = split_entry(line)?;
        let value = value.trim();

        if value.is_empty() {
            return decline("implicit level (heading depth)");
        }

        if value.contains('#') {
            return decline("comment after a value");
        }

        let level = match value {
            "major" | "minor" | "patch" | "none" => value,
            "\"major\"" | "\"minor\"" | "\"patch\"" | "\"none\"" | "'major'" | "'minor'" | "'patch'" | "'none'" => {
                &value[1..value.len() - 1]
            }
            _ => return decline("level is not major, minor, patch or none"),
        };

        if !is_valid_package_name(&key) {
            return decline("invalid package name");
        }

        if is_index_like(&key) {
            return Err(HandOver::IntegerKey);
        }

        if bumps.iter().any(|(name, _)| *name == key) {
            return decline("duplicate key");
        }

        bumps.push((key, Bump::parse(level).unwrap_or(Bump::None)));
    }

    Ok(Payload::Bumps(bumps))
}

/// `parseChangeFile(content, file).payload` for a change file in the subset.
pub(crate) fn parse_change_file(content: &str) -> Result<Payload, HandOver> {
    parse_mapping(frontmatter(content)?)
}

/// [`parse_change_file`] with the body, for the reader.
pub(crate) fn parse_with_body(content: &str) -> Result<(Payload, String), HandOver> {
    let (frontmatter, body) = split(content)?;

    Ok((parse_mapping(frontmatter)?, body.to_owned()))
}

/// `path.resolve(base, relative)` for the lexical part: `.` and `..` are folded, and an absolute `relative` wins.
fn resolve(base: &Path, relative: &str) -> PathBuf {
    let joined = if Path::new(relative).is_absolute() { PathBuf::from(relative) } else { base.join(relative) };
    let mut out = PathBuf::new();

    for component in joined.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }

    out
}

/// `readChangeFiles({ changesDir, cwd })`: every `*.md` file of the directory except `README.md` and `readme.md`, in the
/// byte order `readdir` lists them in, parsed. A missing directory is no change files. A directory outside the
/// workspace, a name that is not UTF-8 or not ASCII, an unreadable file and a file outside the subset are hand-overs.
pub(crate) fn read_change_files(cwd: &Path, changes_dir: &str) -> Result<Vec<ChangeFile>, HandOver> {
    let root = resolve(cwd, ".");
    let dir = resolve(cwd, changes_dir);

    if dir != root && !dir.starts_with(&root) {
        return decline("changesDir resolves outside the workspace");
    }

    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return decline("the change files directory cannot be read"),
    };

    let mut names = Vec::new();

    for entry in entries {
        let Ok(entry) = entry else {
            return decline("the change files directory cannot be read");
        };
        let Ok(name) = entry.file_name().into_string() else {
            return decline("a file name that is not UTF-8");
        };

        if !name.is_ascii() {
            return decline("a file name that is not ASCII");
        }

        if name != "README.md" && name != "readme.md" && name.ends_with(".md") {
            names.push(name);
        }
    }

    // libuv's `scandir` sorts, byte-wise in the C locale.
    names.sort();

    let mut files = Vec::new();

    for name in names {
        let path = dir.join(&name);
        let Ok(content) = std::fs::read_to_string(&path) else {
            return decline("a change file that cannot be read as UTF-8");
        };
        let Some(text) = path.to_str() else {
            return decline("a path that is not UTF-8");
        };

        let (payload, body) = parse_with_body(&content)?;

        files.push(ChangeFile { body, path: text.to_owned(), payload });
    }

    Ok(files)
}
