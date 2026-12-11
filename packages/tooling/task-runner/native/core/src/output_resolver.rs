//! The files a task's declared outputs name: `resolveOutputs` (`src/output-resolver.ts`) for the output forms whose
//! result this module can prove equal to Node's.
//!
//! Node expands each positive entry of a task's `outputs` one of two ways: a text with none of `* ? [ ] { }` is a literal
//! path, `stat`ed (links followed) and kept whole, so a directory stands for its tree; any other text is a glob walked by
//! `fs.glob` (`node:fs/promises`, `withFileTypes`) whose regular files are kept. The union is sorted by UTF-16 code unit.
//! This module repeats both. The walk is `fs.glob`'s own algorithm (the `Glob` class of `lib/internal/fs/glob.js`,
//! `#iterateSubpatterns` and the `Pattern` and `Cache` helpers), not a reading of what a glob should mean, so that the
//! cases where it deviates from a shell (a `*` that skips a dot, a link walked through only where the pattern names it,
//! a literal first segment found by `stat`) come out the same. The pattern side is the part of `minimatch` that
//! `fs.glob` builds its patterns with: brace expansion, the level-2 pre-processing of the segment lists, and each
//! segment's matcher.
//!
//! A text this module cannot prove equal is refused ([`resolve_outputs`] returns `None`), and the caller keeps the run
//! on Node before it starts a task. What is accepted, written as a grammar:
//!
//! - no `\`, `(`, `)` or control character, no drive prefix (`C:`), no leading or trailing `/` and no `..` segment
//!   (a run of slashes inside is one, as `minimatch` splits on `/+`), a `.` segment only first and followed by another;
//! - brace groups `{a,b}`: not nested, every alternative non-empty, no `..` inside, never right after a `$`, at most
//!   [`MAX_EXPANSIONS`] expansions; a group without a comma (`{a}`), a lone `{` or `}` beside a group are refused;
//! - a class `[abc]`, `[!a-z]`, `[^a-z]` of single characters and ranges `x-y` with `x <= y`, written without `\`,
//!   `[`, `]`, a leading `-` or a trailing `-` inside, and with no character beyond the Basic Multilingual Plane;
//! - on a platform whose `fs.glob` matches case-insensitively (macOS, Windows) a segment with a wildcard, class or `?`
//!   is ASCII only, since the engine folds case by Unicode rules this module does not carry over.
//!
//! Everything else (extglobs, POSIX classes, sequences `{1..3}`, escapes) is refused. `fs.glob` itself changed between
//! Node versions, so a glob is resolved only on the Node versions [`glob_behaviour_proven`] accepts. What was measured
//! is narrower than what it accepts: the result was compared with `resolveOutputs` on 24.22.1 and 26.12.0 only. The
//! gate accepts every release from 24.22.0 on in the 24 line and from 26.12.0 on in the 26 line, because the owner
//! ruled that the glob store follows Node 24.22 and 26. A release that changes `fs.glob` inside that range is a
//! risk nothing here sees before it ships; the parity test that compares this module with `resolveOutputs` runs on
//! the Node CI installs (24, the latest 24.x), so a change there shows up in CI after the fact.
//!
//! What the walk does not do: a name that is not UTF-8 is left out (Node reads it with replacement characters, which
//! name nothing on disk); a directory it cannot read is empty, as it is in Node.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The first release of each Node line from which a glob is resolved, and every later release of the line with it
/// (`major`, `minor`): 24.22.0 and later 24.x, 26.12.0 and later 26.x. The behaviour that tells these from earlier
/// releases (a `**/*` walk does not enter a linked directory) was measured on 24.22.1 and 26.12.0, and on the older
/// 22.x and 24.x releases that lack it; 24.22.0, the 24.x and 26.x releases after the measured ones, and 26.0 to 26.11
/// were not run, which is why 26.0 to 26.11 are left out and the open range above 24.22 and 26.12 is a ruling, not a
/// measurement.
const PROVEN_NODE: &[(u32, u32)] = &[(24, 22), (26, 12)];

/// A brace pattern that would expand to more than this many patterns stays on Node.
const MAX_EXPANSIONS: usize = 256;

/// The longest pattern text and segment count accepted.
const MAX_PATTERN_LENGTH: usize = 4096;
const MAX_SEGMENTS: usize = 64;

/// Whether this platform matches glob wildcards without regard to case (`nocase` of the `fs.glob` matcher).
const NOCASE: bool = cfg!(any(target_os = "macos", windows));

/// Whether `version` (`process.version`, `v24.22.1`) is a Node on which a glob is resolved: a release in the ranges of
/// [`PROVEN_NODE`], which are wider than the two versions the result was compared on. A pre-release, or text that is
/// not `v<major>.<minor>.<patch>`, is not.
pub fn glob_behaviour_proven(version: &str) -> bool {
    let Some(rest) = version.strip_prefix('v') else { return false };
    let numbers: Option<Vec<u32>> = rest
        .split('.')
        .map(|part| {
            (!part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())).then(|| part.parse().ok()).flatten()
        })
        .collect();
    let Some([major, minor, _patch]) =
        numbers.as_deref().and_then(|numbers| <&[u32; 3]>::try_from(numbers).ok()).copied()
    else {
        return false;
    };

    PROVEN_NODE.iter().any(|&(proven_major, proven_minor)| major == proven_major && minor >= proven_minor)
}

/// Whether `text` (an output after `{projectRoot}` and `{projectName}` are expanded) holds a glob character, which
/// sends it through `fs.glob` (`GLOB_METACHARS` of `output-resolver.ts`).
pub fn is_glob(text: &str) -> bool {
    text.contains(['*', '?', '[', ']', '{', '}'])
}

/// Whether [`resolve_outputs`] can answer for every one of `outputs`, and whether any of them is a glob (which makes
/// the answer depend on the Node version, see [`glob_behaviour_proven`]).
pub fn outputs_form(outputs: &[String]) -> Option<OutputsForm> {
    let mut form = OutputsForm { has_glob: false };

    for output in outputs {
        match Output::parse(output)? {
            Output::Glob(_) => form.has_glob = true,
            Output::Literal(_) | Output::Nothing => {}
        }
    }

    Some(form)
}

/// What [`outputs_form`] found out about a list of outputs it accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputsForm {
    /// At least one output is a glob.
    pub has_glob: bool,
}

/// The directory a declared output starts in: its leading names up to the first one with a glob character, `.` and
/// empty parts left out (`./packages/p1/dist/**` is `packages/p1/dist`, a literal path is all of it, `**` is empty).
/// Everything the output can list is below it, which is what a caller that must keep the outputs of one task out of
/// another's tree (or out of the cache) checks.
pub fn static_prefix(text: &str) -> String {
    let mut parts = Vec::new();

    for part in text.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }

        if is_glob(part) {
            break;
        }

        parts.push(part);
    }

    parts.join("/")
}

/// The workspace-relative paths `resolveOutputs(workspace_root, outputs)` returns: sorted by UTF-16 code unit,
/// without repeats. `None` when one of the outputs is a form this module does not reproduce (see the module
/// documentation); nothing is read from disk then.
pub fn resolve_outputs(workspace_root: &Path, outputs: &[String]) -> Option<Vec<String>> {
    let parsed: Vec<Output> = outputs.iter().map(|output| Output::parse(output)).collect::<Option<_>>()?;
    let mut resolved: HashSet<String> = HashSet::new();

    for output in parsed {
        match output {
            Output::Nothing => {}
            Output::Literal(relative) => {
                // `stat` follows links; a missing path or a dangling link contributes nothing.
                if fs::metadata(workspace_root.join(&relative)).is_ok() {
                    resolved.insert(relative);
                }
            }
            Output::Glob(patterns) => {
                for relative in Walk::new(workspace_root).files(patterns) {
                    resolved.insert(relative);
                }
            }
        }
    }

    let mut sorted: Vec<String> = resolved.into_iter().collect();

    sorted.sort_by(|a, b| compare_utf16(a, b));

    Some(sorted)
}

/// What one declared output turns into.
enum Output {
    /// A path to keep whole (a file, a directory or a link to either), workspace-relative, when it exists.
    Literal(String),
    /// A text that names nothing inside the workspace (`.`, `./`, a name starting with `..`).
    Nothing,
    Glob(Vec<Pattern>),
}

impl Output {
    fn parse(text: &str) -> Option<Self> {
        if text.is_empty() || text.starts_with('!') || text.len() > MAX_PATTERN_LENGTH {
            return None;
        }

        if text.contains(|c: char| c.is_control() || c == '\\') {
            return None;
        }

        if is_glob(text) {
            return build_patterns(text).map(Self::Glob);
        }

        // `resolve` and `relative` of `@visulima/path`, for a plain relative path.
        if text.starts_with('/') || has_drive(text) {
            return None;
        }

        let mut parts = Vec::new();

        for part in text.split('/') {
            match part {
                "" | "." => {}
                ".." => return None,
                other => parts.push(other),
            }
        }

        let relative = parts.join("/");

        // `toWorkspaceRelative`: an empty result or one starting with `..` is dropped.
        Some(if relative.is_empty() || relative.starts_with("..") { Self::Nothing } else { Self::Literal(relative) })
    }
}

/// `C:` at the start: `@visulima/path` reads it as a drive on every platform.
fn has_drive(text: &str) -> bool {
    let bytes = text.as_bytes();

    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

// ---- patterns: brace expansion, segment lists, segment matchers ----

/// One segment of an expanded pattern, as `minimatch` hands it to `fs.glob`: a literal string, a matcher, or `**`.
#[derive(Debug)]
enum Segment {
    Literal(String),
    Matcher(Matcher),
    Globstar,
}

/// A segment with a wildcard, `?` or class in it.
#[derive(Debug)]
struct Matcher {
    tokens: Vec<Token>,
    /// A name that starts with a dot does not match (the segment starts with a wildcard, `?` or a class).
    no_leading_dot: bool,
    /// `minimatch` tests these two shapes with a lower-casing `endsWith` instead of its regular expression when the
    /// platform matches without regard to case.
    fast: Option<Fast>,
}

#[derive(Debug)]
enum Fast {
    /// `*` and a literal ending (`*.js`).
    StarExt(Vec<u16>),
    /// `?`s and a literal ending (`??.js`): the name must be exactly this long.
    Qmarks { length: usize, ext: Vec<u16> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Literal(u16),
    Any,
    Star,
    Class { negated: bool, ranges: Vec<(u16, u16)> },
}

impl Token {
    fn matches(&self, unit: u16, fold: bool) -> bool {
        match self {
            Self::Literal(expected) => *expected == unit || (fold && swap_ascii_case(unit) == Some(*expected)),
            Self::Any => true,
            Self::Star => true,
            Self::Class { negated, ranges } => {
                let inside = |unit: u16| ranges.iter().any(|&(low, high)| low <= unit && unit <= high);
                let found = inside(unit) || (fold && swap_ascii_case(unit).is_some_and(inside));

                found != *negated
            }
        }
    }
}

/// The other case of an ASCII letter.
fn swap_ascii_case(unit: u16) -> Option<u16> {
    match u8::try_from(unit) {
        Ok(byte) if byte.is_ascii_alphabetic() => Some(u16::from(byte ^ 0x20)),
        _ => None,
    }
}

impl Matcher {
    fn matches(&self, name: &str) -> bool {
        let units: Vec<u16> = name.encode_utf16().collect();

        if self.no_leading_dot && units.first() == Some(&u16::from(b'.')) {
            return false;
        }

        if NOCASE {
            match &self.fast {
                Some(Fast::StarExt(ext)) => return ends_with_folded(&units, ext),
                Some(Fast::Qmarks { length, ext }) => {
                    return units.len() == *length && ends_with_folded(&units, ext);
                }
                None => {}
            }
        }

        match_tokens(&self.tokens, &units, NOCASE)
    }
}

/// `name.toLowerCase().endsWith(ext.toLowerCase())`.
fn ends_with_folded(name: &[u16], ext: &[u16]) -> bool {
    let lower = |units: &[u16]| -> Vec<u16> { String::from_utf16_lossy(units).to_lowercase().encode_utf16().collect() };

    lower(name).ends_with(&lower(ext))
}

/// Glob matching of `tokens` against all of `name`, a `*` taking any run (a `[^/]*?` of the regular expression).
fn match_tokens(tokens: &[Token], name: &[u16], fold: bool) -> bool {
    let (mut token, mut position) = (0, 0);
    let mut star: Option<(usize, usize)> = None;

    loop {
        if position == name.len() {
            while matches!(tokens.get(token), Some(Token::Star)) {
                token += 1;
            }

            return token == tokens.len();
        }

        match tokens.get(token) {
            Some(Token::Star) => {
                star = Some((token, position));
                token += 1;

                continue;
            }
            Some(current) if current.matches(name[position], fold) => {
                token += 1;
                position += 1;

                continue;
            }
            _ => {}
        }

        match star {
            Some((star_token, star_position)) => {
                star = Some((star_token, star_position + 1));
                token = star_token + 1;
                position = star_position + 1;
            }
            None => return false,
        }
    }
}

/// `parse` of `minimatch` for one segment text, or `None` for what is not accepted.
fn parse_segment(text: &str) -> Option<Segment> {
    if text == "**" {
        return Some(Segment::Globstar);
    }

    let units: Vec<u16> = text.encode_utf16().collect();
    let mut tokens: Vec<Token> = Vec::new();
    let mut index = 0;

    while index < units.len() {
        let unit = units[index];
        let character = char::from_u32(u32::from(unit));

        match character {
            Some('*') => {
                if tokens.last() != Some(&Token::Star) {
                    tokens.push(Token::Star);
                }

                index += 1;
            }
            Some('?') => {
                tokens.push(Token::Any);
                index += 1;
            }
            Some('[') => {
                let (token, consumed) = parse_class(&units[index..])?;

                tokens.push(token);
                index += consumed;
            }
            Some('(' | ')' | '\\') => return None,
            _ => {
                tokens.push(Token::Literal(unit));
                index += 1;
            }
        }
    }

    if tokens.iter().all(|token| matches!(token, Token::Literal(_))) {
        // What the segment says once `[x]` is read as `x`.
        let literal: Vec<u16> = tokens
            .iter()
            .filter_map(|token| match token {
                Token::Literal(unit) => Some(*unit),
                _ => None,
            })
            .collect();

        let decoded = String::from_utf16(&literal).ok()?;

        // A class that decodes to `.`, `..` or a name with a `/` is a path part `minimatch` does not remove or split
        // (`dist/[.]/a.js` lists nothing), which this walk does not reproduce.
        if decoded != text && (decoded == "." || decoded == ".." || decoded.contains('/')) {
            return None;
        }

        return Some(Segment::Literal(decoded));
    }

    // A segment whose wildcards are matched with a Unicode-aware case fold stays on Node where the platform folds.
    if NOCASE && !text.is_ascii() {
        return None;
    }

    let no_leading_dot = matches!(tokens.first(), Some(Token::Star | Token::Any | Token::Class { .. }));
    let fast = fast_shape(text);

    Some(Segment::Matcher(Matcher { tokens, no_leading_dot, fast }))
}

/// The two shapes `minimatch` tests with a function of their own (`starDotExtRE` and `qmarksRE`), decided from the text
/// of the segment as `minimatch` does: a class that reads as one character (`*.[k]`) is not part of either, though its
/// tokens look like a plain ending.
fn fast_shape(text: &str) -> Option<Fast> {
    // The ending is plain text: none of the characters `minimatch` keeps out of these shapes.
    let plain = |ending: &str| !ending.contains(['+', '@', '!', '?', '*', '[', '(']);

    if let Some(ending) = text.strip_prefix('*') {
        let ending = ending.trim_start_matches('*');

        return (!ending.is_empty() && plain(ending)).then(|| Fast::StarExt(ending.encode_utf16().collect()));
    }

    let ending = text.trim_start_matches('?');
    let questions = text.len() - ending.len();

    (questions > 0 && plain(ending)).then(|| {
        let ext: Vec<u16> = ending.encode_utf16().collect();

        Fast::Qmarks { length: questions + ext.len(), ext }
    })
}

/// A class at the start of `units` (which begins with `[`): the token and the units it takes. A class of one
/// character that is not negated is that character (a literal, as `minimatch` reads it).
fn parse_class(units: &[u16]) -> Option<(Token, usize)> {
    let character = |index: usize| units.get(index).and_then(|&unit| char::from_u32(u32::from(unit)));
    let mut index = 1;
    let mut negated = false;

    if matches!(character(index), Some('!' | '^')) {
        negated = true;
        index += 1;
    }

    let mut ranges: Vec<(u16, u16)> = Vec::new();

    loop {
        let current = character(index)?;

        // A surrogate half is not a character of its own (`char::from_u32` refused it above); a `]` first, a `[`,
        // a `\` or a `-` that is not part of `x-y` are what this port does not read.
        match current {
            ']' if !ranges.is_empty() => {
                let length = index + 1;

                return Some(match ranges.as_slice() {
                    [(low, high)] if low == high && !negated => (Token::Literal(*low), length),
                    _ => (Token::Class { negated, ranges }, length),
                });
            }
            ']' | '[' | '\\' | '-' => return None,
            _ => {}
        }

        let low = units[index];

        if character(index + 1) == Some('-') {
            let high = *units.get(index + 2)?;

            if matches!(char::from_u32(u32::from(high))?, ']' | '[' | '\\' | '-') || high < low {
                return None;
            }

            ranges.push((low, high));
            index += 3;
        } else {
            ranges.push((low, low));
            index += 1;
        }
    }
}

/// One expanded pattern: its segments and the strings they were made from (`matcher.set[i]` and `matcher.globParts[i]`).
#[derive(Debug)]
struct Pattern {
    segments: Rc<Vec<Segment>>,
    strings: Rc<Vec<String>>,
}

/// `minimatch`'s `make()` for `pattern` with the options `fs.glob` gives it (`optimizationLevel: 2`, no negation, no
/// comments, `windowsPathsNoEscape`), for the texts this module accepts.
fn build_patterns(text: &str) -> Option<Vec<Pattern>> {
    let mut expansions: Vec<String> = Vec::new();

    for expansion in expand_braces(text)? {
        if !expansions.contains(&expansion) {
            expansions.push(expansion);
        }
    }

    let mut parts: Vec<Vec<String>> =
        expansions.iter().map(|expansion| split_segments(expansion)).collect::<Option<_>>()?;

    // First phase of the pre-processing: `**/**` is `**/`. (Its other rules concern `.` and `..` segments, which are
    // refused, and an empty segment, which is too.)
    for list in &mut parts {
        let mut collapsed: Vec<String> = Vec::with_capacity(list.len());

        for part in list.drain(..) {
            if part == "**" && collapsed.last().is_some_and(|last| last == "**") {
                continue;
            }

            collapsed.push(part);
        }

        *list = collapsed;
    }

    // Second phase: two patterns that differ only where one has a `*` merge into one.
    for first in 0..parts.len().saturating_sub(1) {
        for second in first + 1..parts.len() {
            if let Some(merged) = parts_match(&parts[first], &parts[second]) {
                parts[first] = Vec::new();
                parts[second] = merged;

                break;
            }
        }
    }

    parts
        .into_iter()
        .filter(|list| !list.is_empty())
        .map(|strings| {
            let segments: Vec<Segment> = strings.iter().map(|part| parse_segment(part)).collect::<Option<_>>()?;

            Some(Pattern { segments: Rc::new(segments), strings: Rc::new(strings) })
        })
        .collect()
}

/// `slashSplit` and the checks that keep the refused segment shapes out: no empty segment, no `..`, a `.` only first.
fn split_segments(expansion: &str) -> Option<Vec<String>> {
    if expansion.starts_with('/') || expansion.ends_with('/') || has_drive(expansion) {
        return None;
    }

    let parts: Vec<String> = expansion.split('/').filter(|part| !part.is_empty()).map(str::to_owned).collect();

    if parts.is_empty() || parts.len() > MAX_SEGMENTS {
        return None;
    }

    for (index, part) in parts.iter().enumerate() {
        if part == ".." || (part == "." && (index != 0 || parts.len() == 1)) {
            return None;
        }
    }

    Some(parts)
}

/// `partsMatch(a, b, true)` of `minimatch` (dot not allowed): the merged pattern when `a` and `b` differ only where
/// one of them has a bare `*` against a name that does not start with a dot.
fn parts_match(a: &[String], b: &[String]) -> Option<Vec<String>> {
    let (mut ai, mut bi) = (0, 0);
    let mut result: Vec<String> = Vec::new();
    let mut which = ' ';

    while ai < a.len() && bi < b.len() {
        if a[ai] == b[bi] {
            result.push(if which == 'b' { b[bi].clone() } else { a[ai].clone() });
            ai += 1;
            bi += 1;
        } else if a[ai] == "**" && a.get(ai + 1) == Some(&b[bi]) {
            result.push(a[ai].clone());
            ai += 1;
        } else if b[bi] == "**" && b.get(bi + 1) == Some(&a[ai]) {
            result.push(b[bi].clone());
            bi += 1;
        } else if a[ai] == "*" && !b[bi].is_empty() && !b[bi].starts_with('.') && b[bi] != "**" {
            if which == 'b' {
                return None;
            }

            which = 'a';
            result.push(a[ai].clone());
            ai += 1;
            bi += 1;
        } else if b[bi] == "*" && !a[ai].is_empty() && !a[ai].starts_with('.') && a[ai] != "**" {
            if which == 'a' {
                return None;
            }

            which = 'b';
            result.push(b[bi].clone());
            ai += 1;
            bi += 1;
        } else {
            return None;
        }
    }

    (a.len() == b.len()).then_some(result)
}

/// `expand` of `brace-expansion` for the texts without a group (returned as they are) and the texts made of
/// `{a,b,...}` groups that are not nested; `None` for anything else that holds a brace.
fn expand_braces(text: &str) -> Option<Vec<String>> {
    if !text.contains('{') {
        // A `}` with no `{` before it is an ordinary character.
        return Some(vec![text.to_owned()]);
    }

    // Groups in order: the text before each, then its alternatives.
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    let mut before = String::new();
    let mut body = String::new();
    let mut open = false;

    for character in text.chars() {
        match (character, open) {
            ('{', false) => {
                if before.ends_with('$') {
                    return None;
                }

                open = true;
            }
            ('{', true) | ('}', false) => return None,
            ('}', true) => {
                open = false;

                if !body.contains(',') || body.contains("..") {
                    return None;
                }

                let alternatives: Vec<String> = body.split(',').map(str::to_owned).collect();

                if alternatives.iter().any(String::is_empty) {
                    return None;
                }

                groups.push((std::mem::take(&mut before), alternatives));
                body.clear();
            }
            (other, true) => body.push(other),
            (other, false) => before.push(other),
        }
    }

    if open || groups.is_empty() {
        return None;
    }

    // The first group is the outermost loop, as `combine` makes it.
    let mut expanded = vec![String::new()];

    for (prefix, alternatives) in &groups {
        if expanded.len().saturating_mul(alternatives.len()) > MAX_EXPANSIONS {
            return None;
        }

        let mut next = Vec::with_capacity(expanded.len() * alternatives.len());

        for done in &expanded {
            for alternative in alternatives {
                next.push(format!("{done}{prefix}{alternative}"));
            }
        }

        expanded = next;
    }

    for done in &mut expanded {
        done.push_str(&before);
    }

    Some(expanded)
}

// ---- the walk: `Glob` of `lib/internal/fs/glob.js` ----

/// What `lstat` says an entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    File,
    Directory,
    Symlink,
    Other,
}

fn kind_of(file_type: fs::FileType) -> Kind {
    if file_type.is_symlink() {
        Kind::Symlink
    } else if file_type.is_dir() {
        Kind::Directory
    } else if file_type.is_file() {
        Kind::File
    } else {
        Kind::Other
    }
}

/// A pattern at some segment indexes of the walk (`Pattern` of `glob.js`).
#[derive(Clone)]
struct Progress {
    segments: Rc<Vec<Segment>>,
    strings: Rc<Vec<String>>,
    /// The segment indexes this pattern is at, in the order they were added.
    indexes: Vec<usize>,
    /// The indexes of a `**` that came to this directory through a link.
    symlinks: Vec<usize>,
}

impl Progress {
    fn last(&self) -> usize {
        self.segments.len() - 1
    }

    fn child(&self, indexes: Vec<usize>, symlinks: Vec<usize>) -> Self {
        Self { segments: Rc::clone(&self.segments), strings: Rc::clone(&self.strings), indexes, symlinks }
    }

    /// `hasSeenSymlinks`.
    fn has_seen_symlinks(&self) -> bool {
        self.indexes.iter().any(|index| !self.symlinks.contains(index))
    }

    /// `test(index, name)`: whether the segment at `index` takes `name`.
    fn test(&self, index: usize, name: &str) -> bool {
        match self.segments.get(index) {
            None => false,
            Some(Segment::Globstar) => true,
            Some(Segment::Literal(text)) => text == name,
            Some(Segment::Matcher(matcher)) => matcher.matches(name),
        }
    }

    /// `cacheKey(index)`: the rest of the pattern's strings from `index`.
    fn cache_key(&self, index: usize) -> String {
        self.strings[index..].join("/")
    }
}

struct Walk {
    root: PathBuf,
    /// `Cache#add` and `Cache#seen`: per path, the keys of the pattern parts already worked on there.
    cache: HashMap<String, HashSet<String>>,
    stats: HashMap<PathBuf, Option<Kind>>,
    /// `#subpatterns`, in insertion order.
    pending: Vec<(String, Vec<Progress>)>,
    pending_index: HashMap<String, usize>,
    /// The result set: the workspace-relative path of each match and what it is.
    results: Vec<(String, Kind)>,
    result_paths: HashSet<String>,
}

/// What `join` and `relative` of `@visulima/path` make of a listed path: a `\` in a name is a separator there, and `.` and
/// `..` parts and repeated separators go. A path without a backslash is unchanged (no name is `.` or `..`).
fn normalise(path: &str) -> String {
    if !path.contains('\\') {
        return path.to_owned();
    }

    let mut parts: Vec<&str> = Vec::new();

    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }

    parts.join("/")
}

fn join(path: &str, name: &str) -> String {
    if path == "." {
        name.to_owned()
    } else {
        format!("{path}/{name}")
    }
}

impl Walk {
    fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            cache: HashMap::new(),
            stats: HashMap::new(),
            pending: Vec::new(),
            pending_index: HashMap::new(),
            results: Vec::new(),
            result_paths: HashSet::new(),
        }
    }

    /// The regular files the glob `patterns` (the expansions of one text) list, workspace-relative.
    fn files(mut self, patterns: Vec<Pattern>) -> Vec<String> {
        let start: Vec<Progress> = patterns
            .into_iter()
            .map(|pattern| Progress {
                segments: pattern.segments,
                strings: pattern.strings,
                indexes: vec![0],
                symlinks: Vec::new(),
            })
            .collect();
        let mut queue: Vec<(String, Vec<Progress>)> = vec![(".".to_owned(), start)];

        while let Some((path, patterns)) = queue.pop() {
            for pattern in &patterns {
                self.iterate(&path, pattern);
            }

            self.pending_index.clear();
            queue.append(&mut self.pending);
        }

        self.results
            .into_iter()
            // `isFile()` of a `Dirent` of `lstat`, and `toWorkspaceRelative`.
            .filter(|(_, kind)| *kind == Kind::File)
            .map(|(path, _)| normalise(&path))
            .filter(|path| !path.is_empty() && !path.starts_with(".."))
            .collect()
    }

    fn lstat(&mut self, path: PathBuf) -> Option<Kind> {
        *self
            .stats
            .entry(path)
            .or_insert_with_key(|path| fs::symlink_metadata(path).ok().map(|metadata| kind_of(metadata.file_type())))
    }

    fn add_result(&mut self, path: String, kind: Kind) {
        if self.result_paths.insert(path.clone()) {
            self.results.push((path, kind));
        }
    }

    /// `#addSubpattern`.
    fn add_subpattern(&mut self, path: String, pattern: Progress) {
        match self.pending_index.get(&path) {
            Some(&index) => self.pending[index].1.push(pattern),
            None => {
                self.pending_index.insert(path.clone(), self.pending.len());
                self.pending.push((path, vec![pattern]));
            }
        }
    }

    /// `Cache#add`: whether any key was already there (the pattern was worked on at this path).
    fn seen(&mut self, path: &str, pattern: &Progress) -> bool {
        let keys = self.cache.entry(path.to_owned()).or_default();
        let before = keys.len();

        for &index in &pattern.indexes {
            keys.insert(pattern.cache_key(index));
        }

        keys.len() != before + pattern.indexes.len()
    }

    fn full_path(&self, path: &str) -> PathBuf {
        if path == "." {
            self.root.clone()
        } else {
            self.root.join(path)
        }
    }

    /// The entries of the directory `full`, as `readdir` with file types lists them; a directory that cannot be read is
    /// empty and a name that is not UTF-8 is left out.
    fn read_dir(&mut self, full: &Path) -> Vec<(String, Kind)> {
        let Ok(entries) = fs::read_dir(full) else { return Vec::new() };
        let mut children = Vec::new();

        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else { continue };
            let kind = match entry.file_type() {
                Ok(file_type) => kind_of(file_type),
                Err(_) => match self.lstat(full.join(&name)) {
                    Some(kind) => kind,
                    None => continue,
                },
            };

            self.stats.insert(full.join(&name), Some(kind));
            children.push((name, kind));
        }

        children
    }

    /// `#iterateSubpatterns`, for a walk that does not follow links, has no `exclude` and no depth limit.
    fn iterate(&mut self, path: &str, pattern: &Progress) {
        if self.seen(path, pattern) {
            return;
        }

        let full = self.full_path(path);
        let stat = self.lstat(full.clone());
        let last = pattern.last();
        let is_directory = match stat {
            Some(Kind::Directory) => true,
            Some(Kind::Symlink) => pattern.has_seen_symlinks(),
            _ => false,
        };
        let is_last = pattern.indexes.contains(&last);
        let first_is_dot = matches!(pattern.segments.first(), Some(Segment::Literal(text)) if text == ".");

        // A pattern that starts with `.` goes on from the same directory.
        if pattern.indexes.contains(&0) && first_is_dot {
            self.add_subpattern(".".to_owned(), pattern.child(vec![1], Vec::new()));

            return;
        }

        if let (true, Some(Segment::Literal(name))) = (is_last, pattern.segments.last()) {
            // The last segment is a name: the result is that entry, if it exists.
            if let Some(kind) = self.lstat(full.join(name)) {
                self.add_result(join(path, name), kind);
            }

            if pattern.indexes.len() == 1 && pattern.indexes.contains(&last) {
                return;
            }
        } else if is_last
            && matches!(pattern.segments.last(), Some(Segment::Globstar))
            && (path != "." || first_is_dot || (last == 0 && stat.is_some()))
        {
            if let Some(kind) = stat {
                self.add_result(path.to_owned(), kind);
            }
        }

        if !is_directory {
            return;
        }

        // A single name to look for is `lstat`ed instead of listing the directory.
        let sole_name = match pattern.indexes.as_slice() {
            [only] => match pattern.segments.get(*only) {
                Some(Segment::Literal(name)) => Some(name.clone()),
                _ => None,
            },
            _ => None,
        };
        let children = match sole_name {
            Some(name) => match self.lstat(full.join(&name)) {
                Some(kind) => vec![(name, kind)],
                None => return,
            },
            None => self.read_dir(&full),
        };

        for (name, kind) in children {
            let entry_path = join(path, &name);
            let entry_is_directory = kind == Kind::Directory;
            let mut sub_patterns: Vec<usize> = Vec::new();
            let mut symlinks: Vec<usize> = Vec::new();
            let add = |list: &mut Vec<usize>, index: usize| {
                if !list.contains(&index) {
                    list.push(index);
                }
            };

            for &index in &pattern.indexes {
                let next_index = index + 1;
                let from_symlink = pattern.symlinks.contains(&index);

                match pattern.segments.get(index) {
                    Some(Segment::Globstar) => {
                        let is_dot = name.starts_with('.');
                        let next_matches = pattern.test(next_index, &name);
                        let mut next_non_globstar = next_index;

                        while matches!(pattern.segments.get(next_non_globstar), Some(Segment::Globstar)) {
                            next_non_globstar += 1;
                        }

                        let matches_dot = is_dot && pattern.test(next_non_globstar, &name);

                        if is_dot && !matches_dot {
                            continue;
                        }

                        if !from_symlink && entry_is_directory {
                            add(&mut sub_patterns, index);
                        } else if !from_symlink && index == last {
                            self.add_result(entry_path.clone(), kind);
                        }

                        if next_matches && next_index == last && !is_last {
                            self.add_result(entry_path.clone(), kind);
                        } else if next_matches && entry_is_directory {
                            add(&mut sub_patterns, index + 2);
                        }

                        // A pattern that starts with `.` also goes into every directory.
                        if (next_matches || first_is_dot) && entry_is_directory && !from_symlink {
                            add(&mut sub_patterns, next_index);
                        }

                        if kind == Kind::Symlink {
                            add(&mut symlinks, index);
                        }
                    }
                    Some(Segment::Literal(_)) => {
                        if pattern.test(index, &name) && index != last {
                            add(&mut sub_patterns, next_index);
                        }
                    }
                    Some(Segment::Matcher(_)) if pattern.test(index, &name) => {
                        if index == last {
                            self.add_result(entry_path.clone(), kind);
                        } else if entry_is_directory {
                            add(&mut sub_patterns, next_index);
                        }
                    }
                    Some(Segment::Matcher(_)) => {}
                    None => {}
                }
            }

            if !sub_patterns.is_empty() {
                self.add_subpattern(entry_path, pattern.child(sub_patterns, symlinks));
            }
        }
    }
}

/// Compares two paths by UTF-16 code unit, as the default sort of `Array#sort` does for strings.
pub fn compare_utf16(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|text| (*text).to_owned()).collect()
    }

    fn workspace(name: &str, entries: &[&str]) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

        let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("output-resolver-{name}-{}-{unique}", std::process::id()));

        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        for entry in entries {
            match entry.split_once(" -> ") {
                Some((link, target)) => {
                    let link = root.join(link);

                    fs::create_dir_all(link.parent().unwrap()).unwrap();
                    #[cfg(unix)]
                    std::os::unix::fs::symlink(target, link).unwrap();
                }
                None if entry.ends_with('/') => fs::create_dir_all(root.join(entry)).unwrap(),
                None => {
                    let file = root.join(entry);

                    fs::create_dir_all(file.parent().unwrap()).unwrap();
                    fs::write(file, entry).unwrap();
                }
            }
        }

        root
    }

    fn resolve(root: &Path, outputs: &[&str]) -> Vec<String> {
        resolve_outputs(root, &strings(outputs)).unwrap_or_else(|| panic!("{outputs:?} refused"))
    }

    /// The tree of the capture notes: `dist/{a.js, ab.js, b.ts, c.js.map, .h, .d/x.js, sub/d.js, empty/, [x].js}`,
    /// `dist/l.js -> a.js`, `dist/ld -> ../linked` (`linked/t.js`), `dist/br.js -> nope`.
    fn capture_tree(name: &str) -> PathBuf {
        workspace(
            name,
            &[
                "dist/a.js",
                "dist/ab.js",
                "dist/b.ts",
                "dist/c.js.map",
                "dist/.h",
                "dist/.d/x.js",
                "dist/sub/d.js",
                "dist/empty/",
                "dist/[x].js",
                "dist/l.js -> a.js",
                "dist/ld -> ../linked",
                "dist/br.js -> nope",
                "linked/t.js",
            ],
        )
    }

    #[test]
    fn a_literal_is_kept_whole_when_it_exists() {
        let root = capture_tree("literal");

        assert_eq!(resolve(&root, &["dist"]), ["dist"]);
        assert_eq!(resolve(&root, &["./dist/"]), ["dist"]);
        assert_eq!(resolve(&root, &["dist//a.js", "dist/a.js"]), ["dist/a.js"]);
        // A link to a file or a directory is a literal that exists; a dangling link and a missing path are not.
        assert_eq!(resolve(&root, &["dist/l.js", "dist/ld"]), ["dist/l.js", "dist/ld"]);
        assert_eq!(resolve(&root, &["dist/br.js", "nope", "dist/nope/x"]), Vec::<String>::new());
        assert_eq!(resolve(&root, &[".", "./", "..x"]), Vec::<String>::new());
    }

    #[test]
    fn the_forms_that_are_not_reproduced_are_refused() {
        let root = capture_tree("refused");

        for text in [
            "/abs/dist",
            "../outside",
            "dist/../dist",
            "C:/dist",
            "dist\\a.js",
            "dist/*.{js",
            "dist/{a}.js",
            "dist/{a,{b,c}}.js",
            "dist/{a,}.js",
            "dist/{1..3}.js",
            "${x}/{a,b}",
            "dist/*(a)",
            "dist/+(a|*).js",
            "dist/(a)/*",
            "dist/[[:alpha:]]",
            "dist/[a",
            "dist/[]a]",
            "dist/[a-]",
            "dist/[-a]",
            "dist/[z-a]",
            "dist/[\\]]",
            "dist/**/",
            "dist/*/",
            "/dist/**",
            "dist/./**",
            "dist/**/..",
            "!dist/a.js",
            "",
        ] {
            assert_eq!(resolve_outputs(&root, &strings(&[text])), None, "{text}");
        }

        // Text with none of `* ? [ ] { }` is a path, whatever else it looks like: `stat`ed, and missing here.
        for text in ["dist/+(a|b).js", "dist/@(a)", "dist/(a)", "dist/a b", "dist/#x", "dist/a,b"] {
            assert_eq!(resolve_outputs(&root, &strings(&[text])), Some(Vec::new()), "{text}");
        }
    }

    #[test]
    fn a_double_star_lists_files_and_skips_dot_entries_and_links() {
        let root = capture_tree("globstar");

        assert_eq!(
            resolve(&root, &["dist/**"]),
            ["dist/[x].js", "dist/a.js", "dist/ab.js", "dist/b.ts", "dist/c.js.map", "dist/sub/d.js"]
        );
    }

    #[test]
    fn a_name_that_starts_with_a_dot_needs_a_dot_in_the_pattern() {
        let root = capture_tree("dots");

        assert_eq!(resolve(&root, &["dist/.*"]), ["dist/.h"]);
        assert_eq!(resolve(&root, &["dist/**/.*"]), ["dist/.h"]);
        assert_eq!(resolve(&root, &["dist/.d/**"]), ["dist/.d/x.js"]);
        assert!(!resolve(&root, &["dist/*"]).contains(&"dist/.h".to_owned()));
    }

    #[test]
    fn wildcards_classes_and_braces_match_as_fs_glob_does() {
        let root = capture_tree("wildcards");

        assert_eq!(resolve(&root, &["dist/*.js"]), ["dist/[x].js", "dist/a.js", "dist/ab.js"]);
        assert_eq!(resolve(&root, &["dist/?.js"]), ["dist/a.js"]);
        assert_eq!(resolve(&root, &["dist/??.js"]), ["dist/ab.js"]);
        assert_eq!(resolve(&root, &["dist/[a-b].js"]), ["dist/a.js"]);
        assert_eq!(resolve(&root, &["dist/[!a].js"]), Vec::<String>::new());
        assert_eq!(resolve(&root, &["dist/[^a]*.js"]), ["dist/[x].js"]);
        assert_eq!(resolve(&root, &["dist/{a,b}.*"]), ["dist/a.js", "dist/b.ts"]);
        assert_eq!(
            resolve(&root, &["dist/{a,ab}.js", "dist/{b,c}.*"]),
            ["dist/a.js", "dist/ab.js", "dist/b.ts", "dist/c.js.map"]
        );
        // A single character in a class is that character; the file named with brackets is not matched by it.
        assert_eq!(resolve(&root, &["dist/[a].js"]), ["dist/a.js"]);
    }

    #[test]
    fn a_link_to_a_directory_is_walked_only_where_the_pattern_names_it() {
        let root = capture_tree("links");

        // Never through the link for a pattern that finds the link by a wildcard or `**`...
        assert!(!resolve(&root, &["dist/**"]).iter().any(|path| path.starts_with("dist/ld/")));
        assert!(!resolve(&root, &["dist/**/*.js"]).iter().any(|path| path.starts_with("dist/ld/")));
        // ...which is what Node 24.22 and 26 do for `dist/**/*` too (24.19 and older list the link's files).
        assert!(!resolve(&root, &["dist/**/*"]).iter().any(|path| path.starts_with("dist/ld/")));
        // ...and through it where a name in the pattern goes there.
        assert_eq!(resolve(&root, &["dist/ld/**"]), ["dist/ld/t.js"]);
        assert_eq!(resolve(&root, &["dist/ld/*.js"]), ["dist/ld/t.js"]);
        // A link to a file is not a file for the walk.
        assert!(!resolve(&root, &["dist/*.js"]).contains(&"dist/l.js".to_owned()));
        assert!(!resolve(&root, &["dist/*.js"]).contains(&"dist/br.js".to_owned()));
    }

    #[test]
    fn a_link_as_the_first_segment_is_walked_under_the_name_of_the_link() {
        let root = workspace("first-link", &["real/a.js", "real/sub/b.js", "out -> real"]);

        assert_eq!(resolve(&root, &["out/**"]), ["out/a.js", "out/sub/b.js"]);
        assert_eq!(resolve(&root, &["out/*.js"]), ["out/a.js"]);
    }

    #[test]
    fn a_cycle_of_links_ends_the_walk() {
        let root = workspace("cycle", &["dist/a.js", "dist/up -> ..", "dist/self -> ."]);

        assert_eq!(resolve(&root, &["dist/**"]), ["dist/a.js"]);
        assert_eq!(resolve(&root, &["dist/**/*.js"]), ["dist/a.js"]);
    }

    #[test]
    fn an_empty_directory_and_a_missing_base_list_nothing() {
        let root = capture_tree("empty");

        assert_eq!(resolve(&root, &["dist/empty/**"]), Vec::<String>::new());
        assert_eq!(resolve(&root, &["missing/**"]), Vec::<String>::new());
        // Repeated slashes are one (`slashSplit` splits on `/+`).
        assert_eq!(resolve(&root, &["dist//**"]), resolve(&root, &["dist/**"]));
    }

    #[test]
    fn a_dot_first_segment_goes_on_from_the_workspace_root() {
        let root = capture_tree("dot-first");

        assert_eq!(resolve(&root, &["./dist/*.ts"]), ["dist/b.ts"]);
        assert_eq!(resolve(&root, &["./dist/**/d.js"]), ["dist/sub/d.js"]);
    }

    #[test]
    fn double_stars_and_the_union_of_patterns_are_sorted_by_utf16_unit() {
        let root = workspace("sort", &["z.txt", "\u{1F600}.txt", "\u{FF5E}.txt", "B.txt", "a.txt"]);
        let found = resolve(&root, &["*.txt", "**/*.txt"]);

        // The surrogate pair of U+1F600 (0xD83D first) sorts before U+FF5E, though it is the larger code point.
        assert_eq!(found, ["B.txt", "a.txt", "z.txt", "\u{1F600}.txt", "\u{FF5E}.txt"]);
    }

    #[test]
    fn globs_that_differ_only_where_one_has_a_star_are_one_pattern() {
        let root = workspace("merge", &["a/x.js", "b/x.js", "c/y.js"]);

        assert_eq!(resolve(&root, &["{*,a}/x.js"]), ["a/x.js", "b/x.js"]);
    }

    #[test]
    fn the_node_versions_that_are_proven() {
        for version in ["v24.22.0", "v24.22.1", "v24.23.0", "v24.99.1", "v26.12.0", "v26.13.4"] {
            assert!(glob_behaviour_proven(version), "{version}");
        }

        for version in [
            "v22.14.0",
            "v22.23.4",
            "v23.11.1",
            "v24.16.0",
            "v24.19.0",
            "v24.21.9",
            "v25.0.0",
            "v26.11.9",
            "v27.0.0",
            "v24.22.1-nightly",
            "24.22.1",
            "v24.22",
            "v24.x.1",
            "",
            "v",
        ] {
            assert!(!glob_behaviour_proven(version), "{version}");
        }
    }

    #[test]
    fn a_backslash_in_a_listed_name_is_a_separator_as_it_is_for_node() {
        // `join` of `@visulima/path` reads `gen\\index.js` as `gen/index.js`, which is a file of its own or nothing.
        let root = workspace("backslash", &["dist/gen\\index.js", "dist/a.js", "other/x\\y.js"]);

        assert_eq!(resolve(&root, &["dist/*.js"]), ["dist/a.js", "dist/gen/index.js"]);
        assert_eq!(resolve(&root, &["other/*"]), ["other/x/y.js"]);
        assert_eq!(normalise("dist/a\\..\\b.js"), "dist/b.js");
        assert_eq!(normalise("dist\\\\x.js"), "dist/x.js");
    }

    #[test]
    fn a_class_that_reads_as_a_dot_or_a_slash_is_refused() {
        let root = workspace("class-dot", &["dist/a.js"]);

        for text in ["dist/[.]/a.js", "[.]/dist/a.js", "dist/[.][.]/a.js", "dist/a[/]b"] {
            assert_eq!(resolve_outputs(&root, &strings(&[text])), None, "{text}");
        }
    }

    #[test]
    fn the_lower_case_ending_is_only_for_the_plain_shapes() {
        assert!(matches!(fast_shape("*.k"), Some(Fast::StarExt(_))));
        assert!(matches!(fast_shape("**.js"), Some(Fast::StarExt(_))));
        assert!(matches!(fast_shape("??.js"), Some(Fast::Qmarks { length: 5, .. })));
        assert!(matches!(fast_shape("???"), Some(Fast::Qmarks { length: 3, .. })));

        // A class, a second wildcard or one of `+@!` in the ending is the regular expression's.
        for text in ["*.[k]", "*[k]", "?.[k]", "*.k*", "*.k?", "*+k", "*@k", "*!k", "a*.k", "*", "**"] {
            assert!(fast_shape(text).is_none(), "{text}");
        }
    }

    #[test]
    fn the_static_prefix_is_the_names_before_the_first_glob_character() {
        assert_eq!(static_prefix("packages/p1/dist/**"), "packages/p1/dist");
        assert_eq!(static_prefix("./packages/p1/dist/"), "packages/p1/dist");
        assert_eq!(static_prefix("packages//p1/./dist/*.js"), "packages/p1/dist");
        assert_eq!(static_prefix("packages/{p1,p2}/dist"), "packages");
        assert_eq!(static_prefix("**/dist"), "");
        assert_eq!(static_prefix("."), "");
        assert_eq!(static_prefix("dist"), "dist");
    }

    #[test]
    fn the_form_reports_a_glob() {
        assert_eq!(outputs_form(&strings(&["dist", "./out/"])), Some(OutputsForm { has_glob: false }));
        assert_eq!(outputs_form(&strings(&["dist", "out/**"])), Some(OutputsForm { has_glob: true }));
        assert_eq!(outputs_form(&strings(&["dist", "/abs"])), None);
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    #[test]
    fn wildcards_are_case_sensitive_where_the_file_system_is() {
        let root = workspace("case", &["dist/A.JS", "dist/a.js"]);

        assert_eq!(resolve(&root, &["dist/*.js"]), ["dist/a.js"]);
        assert_eq!(resolve(&root, &["dist/[a-z].js"]), ["dist/a.js"]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn wildcards_ignore_case_on_macos_and_non_ascii_wildcards_are_refused() {
        let root = workspace("case-mac", &["dist/A.JS", "dist/b.js"]);

        assert_eq!(resolve(&root, &["dist/*.js"]), ["dist/A.JS", "dist/b.js"]);
        assert_eq!(resolve(&root, &["dist/[a-z].js"]), ["dist/A.JS", "dist/b.js"]);
        assert_eq!(resolve_outputs(&root, &strings(&["dist/*\u{e9}"])), None);
        // A literal name with a non-ASCII letter is still a plain string, beside an ASCII wildcard.
        assert!(resolve_outputs(&root, &strings(&["dist/\u{e9}/*"])).is_some());
        assert!(resolve_outputs(&root, &strings(&["dist/\u{e9}"])).is_some());
    }
}
