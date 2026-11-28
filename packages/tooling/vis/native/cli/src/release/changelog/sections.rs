//! `sections.ts`: the grouped-section renderer, as far as the default formatter and a table-driven formatter need it.
//!
//! The invariant it keeps is the one the TypeScript keeps: every entry lands in exactly one bucket and every bucket is
//! emitted, so the only way to lose an entry is to hide its type.
//!
//! `toLowerCase` is reproduced for ASCII only. A rule type outside ASCII is handed over: `K` (U+212A) lower-cases to
//! the ASCII `k`, so it would collide with a rule that is not written like it.

use std::collections::{HashMap, HashSet};

use super::header::{has_bullet_marker, is_breaking_change, parse_conventional_header, strip_bullet_marker, Parsed};
use super::js::ascii_lower;
use super::HandOver;

/// One `type -> section` rule (`ConventionalTypeRule`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeRule {
    pub(crate) hidden: bool,
    pub(crate) section: String,
    pub(crate) kind: String,
}

impl TypeRule {
    pub(crate) fn new(section: &str, kind: &str, hidden: bool) -> Self {
        Self { hidden, section: section.to_owned(), kind: kind.to_owned() }
    }
}

/// The bucket key of entries no rule claims.
pub(crate) const UNCATEGORIZED_TYPE: &str = "other";

const DEFAULT_BREAKING_SECTION: &str = "⚠ BREAKING CHANGES";
const DEFAULT_UNCATEGORIZED_SECTION: &str = "Other Changes";

/// `DEFAULT_CONVENTIONAL_TYPES`.
pub(crate) fn default_conventional_types() -> Vec<TypeRule> {
    [
        ("Features", "feat", false),
        ("Features", "feature", false),
        ("Bug Fixes", "fix", false),
        ("Performance Improvements", "perf", false),
        ("Reverts", "revert", false),
        ("Documentation", "docs", true),
        ("Styles", "style", true),
        ("Code Refactoring", "refactor", true),
        ("Tests", "test", true),
        ("Build System", "build", true),
        ("Continuous Integration", "ci", true),
        ("Miscellaneous Chores", "chore", true),
        ("Dependencies", "deps", false),
        ("Developer Experience", "dx", true),
        ("Types", "types", true),
        ("Work In Progress", "wip", true),
        ("Releases", "release", true),
        ("Workflow", "workflow", true),
        (DEFAULT_UNCATEGORIZED_SECTION, UNCATEGORIZED_TYPE, false),
    ]
    .into_iter()
    .map(|(section, kind, hidden)| TypeRule::new(section, kind, hidden))
    .collect()
}

/// A line handed to the renderer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) line: String,
    pub(crate) suffix: String,
}

/// `breakingSection`: `false`, or the heading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BreakingSection {
    Off,
    Heading(String),
}

/// `EntryStyle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EntryStyle {
    Scope,
    Verbatim,
}

/// `RenderGroupedOptions`, with the defaults of the TypeScript filled in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GroupedOptions {
    pub(crate) breaking_section: BreakingSection,
    pub(crate) breaking_type: Option<String>,
    pub(crate) bullet: String,
    pub(crate) entry_style: EntryStyle,
    pub(crate) types: Vec<TypeRule>,
    pub(crate) uncategorized_section: String,
}

impl Default for GroupedOptions {
    fn default() -> Self {
        Self {
            breaking_section: BreakingSection::Heading(DEFAULT_BREAKING_SECTION.to_owned()),
            breaking_type: None,
            bullet: "*".to_owned(),
            entry_style: EntryStyle::Scope,
            types: default_conventional_types(),
            uncategorized_section: DEFAULT_UNCATEGORIZED_SECTION.to_owned(),
        }
    }
}

/// `withBullet`.
pub(crate) fn with_bullet(line: &str, bullet: &str) -> String {
    if has_bullet_marker(line) {
        line.to_owned()
    } else {
        format!("{bullet} {line}")
    }
}

/// `renderEntry`.
fn render_entry(entry: &Entry, parsed: Option<&Parsed>, bullet: &str, style: EntryStyle) -> String {
    if style == EntryStyle::Verbatim {
        return format!("{}{}", with_bullet(&entry.line, bullet), entry.suffix);
    }

    match parsed {
        None => format!("{bullet} {}{}", strip_bullet_marker(&entry.line), entry.suffix),
        Some(parsed) => match &parsed.scope {
            Some(scope) => format!("{bullet} **{scope}:** {}{}", parsed.subject, entry.suffix),
            None => format!("{bullet} {}{}", parsed.subject, entry.suffix),
        },
    }
}

/// `pushSection`.
fn push_section(lines: &mut Vec<String>, section: &str, items: &[String], trailing_blank: bool) {
    if items.is_empty() {
        return;
    }

    lines.push(format!("### {section}"));
    lines.push(String::new());
    lines.extend(items.iter().cloned());

    if trailing_blank {
        lines.push(String::new());
    }
}

/// The lower-cased type of a rule, or the hand-over for one `toLowerCase` would treat beyond ASCII.
fn lower_type(kind: &str) -> Result<String, HandOver> {
    if kind.is_ascii() {
        Ok(ascii_lower(kind))
    } else {
        Err(HandOver::NonAsciiType)
    }
}

/// Buckets in the order their type was first seen (a JS `Map`).
#[derive(Default)]
struct Buckets {
    index: HashMap<String, usize>,
    order: Vec<(String, Vec<String>)>,
}

impl Buckets {
    fn push(&mut self, kind: &str, text: String) {
        let slot = *self.index.entry(kind.to_owned()).or_insert_with(|| {
            self.order.push((kind.to_owned(), Vec::new()));

            self.order.len() - 1
        });

        self.order[slot].1.push(text);
    }

    fn get(&self, kind: &str) -> &[String] {
        self.index.get(kind).map_or(&[], |&slot| &self.order[slot].1)
    }
}

/// `renderGroupedEntries`.
pub(crate) fn render_grouped_entries(entries: &[Entry], options: &GroupedOptions) -> Result<Vec<String>, HandOver> {
    let breaking_type = options.breaking_type.as_deref().map(lower_type).transpose()?;

    // First rule per type: a table may repeat a type, and only the first speaks for it.
    let mut rule_by_type: HashMap<String, &TypeRule> = HashMap::new();
    let mut canonical: Vec<(String, &TypeRule)> = Vec::new();

    for rule in &options.types {
        let kind = lower_type(&rule.kind)?;

        if !rule_by_type.contains_key(&kind) {
            rule_by_type.insert(kind.clone(), rule);
            canonical.push((kind, rule));
        }
    }

    let mut by_type = Buckets::default();
    let mut breaking: Vec<String> = Vec::new();
    let off = options.breaking_section == BreakingSection::Off;

    for entry in entries {
        let parsed = parse_conventional_header(&entry.line)?;
        let kind = match (&parsed, &breaking_type) {
            (None, _) => UNCATEGORIZED_TYPE.to_owned(),
            (Some(parsed), Some(breaking_type)) if parsed.breaking_marker => breaking_type.clone(),
            (Some(parsed), _) => parsed.kind.clone(),
        };
        // A type with no rule is rendered like an unparsed line: verbatim, so `foo: …` keeps its prefix.
        let claimed = if rule_by_type.contains_key(&kind) { parsed.as_ref() } else { None };
        let text = render_entry(entry, claimed, &options.bullet, options.entry_style);

        if !off && parsed.as_ref().is_some_and(is_breaking_change) {
            breaking.push(text.clone());
        }

        by_type.push(&kind, text);
    }

    // The catch-all: the unparsed bucket plus every bucket no rule claims, in first-seen order.
    let uncategorized = || -> Vec<String> {
        by_type
            .order
            .iter()
            .filter(|(kind, _)| kind == UNCATEGORIZED_TYPE || !rule_by_type.contains_key(kind))
            .flat_map(|(_, bucket)| bucket.iter().cloned())
            .collect()
    };

    let mut lines: Vec<String> = Vec::new();

    if let BreakingSection::Heading(heading) = &options.breaking_section {
        push_section(&mut lines, heading, &breaking, true);
    }

    let mut rendered: HashSet<&str> = HashSet::new();

    for (kind, rule) in &canonical {
        if rule.hidden || rendered.contains(kind.as_str()) {
            continue;
        }

        rendered.insert(kind);

        if kind == UNCATEGORIZED_TYPE {
            push_section(&mut lines, &rule.section, &uncategorized(), true);

            continue;
        }

        // Several types may share a section: the heading is emitted once, where its first rule is.
        let mut items: Vec<String> = Vec::new();

        for (other_kind, other) in &canonical {
            if other.hidden || other_kind == UNCATEGORIZED_TYPE || other.section != rule.section {
                continue;
            }

            rendered.insert(other_kind);
            items.extend(by_type.get(other_kind).iter().cloned());
        }

        push_section(&mut lines, &rule.section, &items, true);
    }

    // No `other` rule placed the catch-all: it goes last, unless the table hid it. No trailing blank line: the callers
    // append their own trailing content straight after.
    if !rendered.contains(UNCATEGORIZED_TYPE)
        && rule_by_type.get(UNCATEGORIZED_TYPE).map(|rule| rule.hidden) != Some(true)
    {
        push_section(&mut lines, &options.uncategorized_section, &uncategorized(), false);
    }

    Ok(lines)
}
