//! `default.ts`: the default changelog formatter, plain Markdown with no forge links.
//!
//! Header `## <version>` and `<sub><date></sub>`, then the change-file body lines as a `-` list, then a note for a
//! cascade, group or dependency bump that was not authored. [`Options`] is `DefaultFormatterOptions`; the configuration
//! a caller reads must go through [`Options::from_value`], which hands over everything it does not take exactly (a key it
//! does not know, a value of another type), because Node would run such a value through JavaScript's own coercions.
//!
//! Without options the formatter never hands over. That is the only path `release.changelog` absent or `"default"`
//! reaches.

use serde_json::Value;

use super::heading::{build_compare_url, render_release_heading, CompareUrlInput, HeadingTokens};
use super::js::{collapse_blank_lines, trim};
use super::sections::{
    render_grouped_entries, with_bullet, BreakingSection, Entry, EntryStyle, GroupedOptions, TypeRule,
};
use super::HandOver;

/// `ChangelogContext.target`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Changelog,
    GithubRelease,
}

/// A change file as the formatter reads it: its body and the `author` of its inline meta.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ChangeFile {
    pub(crate) author: Option<String>,
    pub(crate) body: String,
}

/// `PlannedRelease.sources`: the name and new version of the package that caused the bump.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    pub(crate) name: String,
    pub(crate) new_version: String,
}

/// The fields of `PlannedRelease` the default formatter reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Release {
    pub(crate) is_cascade_bump: bool,
    pub(crate) is_dependency_bump: bool,
    pub(crate) is_group_bump: bool,
    pub(crate) name: String,
    pub(crate) new_version: String,
    pub(crate) old_version: String,
    pub(crate) sources: Vec<Source>,
}

/// `ChangelogContext`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Context {
    pub(crate) change_files: Vec<ChangeFile>,
    /// `YYYY-MM-DD`, from [`super::date::today`].
    pub(crate) date: String,
    pub(crate) release: Release,
    pub(crate) target: Target,
}

/// `DefaultFormatterOptions`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) author_credit: bool,
    pub(crate) compare_url_prefix: Option<String>,
    pub(crate) heading: Option<String>,
    pub(crate) repo: Option<String>,
    /// `None` is a flat list; `Some(vec![])` is the default table.
    pub(crate) sections: Option<Vec<TypeRule>>,
    pub(crate) tag_pattern: Option<String>,
}

const BREAKING_PSEUDO_TYPE: &str = "breaking";
const MISCELLANEOUS_SECTION: &str = "Miscellaneous";
const BULLET: &str = "-";

/// `DEFAULT_SECTIONS`: the table used when `sections: []`.
fn default_sections() -> Vec<TypeRule> {
    [
        ("Breaking Changes", BREAKING_PSEUDO_TYPE, false),
        ("Features", "feat", false),
        ("Bug Fixes", "fix", false),
        ("Performance Improvements", "perf", false),
        ("Reverts", "revert", false),
        ("Documentation", "docs", false),
        ("Styles", "style", true),
        ("Code Refactoring", "refactor", true),
        ("Tests", "test", true),
        ("Build System", "build", true),
        ("Continuous Integration", "ci", true),
        ("Miscellaneous Chores", "chore", true),
    ]
    .into_iter()
    .map(|(section, kind, hidden)| TypeRule::new(section, kind, hidden))
    .collect()
}

impl Options {
    /// Reads the options object of `["default", { … }]`. Only the keys of [`Options`] with the types the TypeScript
    /// declares are taken; anything else is [`HandOver::Option`].
    pub(crate) fn from_value(value: &Value) -> Result<Self, HandOver> {
        let object = value.as_object().ok_or(HandOver::Option)?;
        let mut options = Self::default();
        let string = |value: &Value| value.as_str().map(str::to_owned).ok_or(HandOver::Option);

        for (key, value) in object {
            match key.as_str() {
                "authorCredit" => options.author_credit = value.as_bool().ok_or(HandOver::Option)?,
                "compareUrlPrefix" => options.compare_url_prefix = Some(string(value)?),
                "heading" => options.heading = Some(string(value)?),
                "repo" => options.repo = Some(string(value)?),
                "tagPattern" => options.tag_pattern = Some(string(value)?),
                "sections" => {
                    let rules = value.as_array().ok_or(HandOver::Option)?;

                    options.sections = Some(rules.iter().map(rule_from_value).collect::<Result<Vec<_>, _>>()?);
                }
                _ => return Err(HandOver::Option),
            }
        }

        Ok(options)
    }
}

/// One `{ section, type, hidden? }` of a `sections` table.
fn rule_from_value(value: &Value) -> Result<TypeRule, HandOver> {
    let object = value.as_object().ok_or(HandOver::Option)?;
    let (mut section, mut kind, mut hidden) = (None, None, false);

    for (key, value) in object {
        match key.as_str() {
            "section" => section = Some(value.as_str().ok_or(HandOver::Option)?),
            "type" => kind = Some(value.as_str().ok_or(HandOver::Option)?),
            "hidden" => hidden = value.as_bool().ok_or(HandOver::Option)?,
            _ => return Err(HandOver::Option),
        }
    }

    match (section, kind) {
        (Some(section), Some(kind)) => Ok(TypeRule::new(section, kind, hidden)),
        _ => Err(HandOver::Option),
    }
}

/// `formatAuthor`.
fn format_author(author: &str) -> String {
    if author.starts_with('@') {
        format!("({author})")
    } else {
        format!("(@{author})")
    }
}

/// The text of `createDefaultFormatter(options)(context)`.
pub(crate) fn format_default(context: &Context, options: &Options) -> Result<String, HandOver> {
    let release = &context.release;
    let mut lines: Vec<String> = Vec::new();

    if context.target != Target::GithubRelease {
        match &options.heading {
            None => {
                lines.push(format!("## {}", release.new_version));
                lines.push(format!("<sub>{}</sub>", context.date));
                lines.push(String::new());
            }
            Some(template) => {
                let compare_url = build_compare_url(&CompareUrlInput {
                    compare_url_prefix: options.compare_url_prefix.as_deref(),
                    name: &release.name,
                    new_version: &release.new_version,
                    old_version: Some(&release.old_version),
                    // `default.ts` passes no provider, so the URL is always the GitHub shape.
                    provider: None,
                    repo: options.repo.as_deref(),
                    tag_pattern: options.tag_pattern.as_deref(),
                })?;

                lines.push(render_release_heading(
                    template,
                    &HeadingTokens {
                        compare_url: compare_url.as_deref(),
                        date: &context.date,
                        name: &release.name,
                        version: &release.new_version,
                    },
                ));
                lines.push(String::new());
            }
        }
    }

    let mut entries: Vec<Entry> = Vec::new();

    for file in &context.change_files {
        let body = trim(&file.body);

        if body.is_empty() {
            continue;
        }

        let suffix = match file.author.as_deref().filter(|_| options.author_credit) {
            Some(author) if !author.is_empty() => format!(" {}", format_author(author)),
            _ => String::new(),
        };

        // `body.split(/\r?\n/)`, each piece trimmed: a `\r` before the `\n` is trimmed away like any other space.
        for raw_line in body.split('\n') {
            let line = trim(raw_line);

            if !line.is_empty() {
                entries.push(Entry { line: line.to_owned(), suffix: suffix.clone() });
            }
        }
    }

    match &options.sections {
        Some(sections) => {
            let types = if sections.is_empty() { default_sections() } else { sections.clone() };

            lines.extend(render_grouped_entries(
                &entries,
                &GroupedOptions {
                    breaking_section: BreakingSection::Off,
                    breaking_type: Some(BREAKING_PSEUDO_TYPE.to_owned()),
                    bullet: BULLET.to_owned(),
                    entry_style: EntryStyle::Verbatim,
                    types,
                    uncategorized_section: MISCELLANEOUS_SECTION.to_owned(),
                },
            )?);
        }
        None => {
            for entry in &entries {
                lines.push(format!("{}{}", with_bullet(&entry.line, BULLET), entry.suffix));
            }
        }
    }

    if release.is_cascade_bump || release.is_group_bump {
        let verb = if release.is_cascade_bump { "Cascade from" } else { "Group bump with" };

        for source in &release.sources {
            lines.push(format!("- {verb} {}@{}", source.name, source.new_version));
        }
    } else if release.is_dependency_bump && context.change_files.is_empty() {
        for source in &release.sources {
            // A removed catalog entry has an empty `newVersion`: a removal line, not a dangling `@`.
            if source.new_version.is_empty() {
                lines.push(format!("- Removed dependency {}", source.name));
            } else {
                lines.push(format!("- Updated dependency {}@{}", source.name, source.new_version));
            }
        }
    }

    Ok(trim(&collapse_blank_lines(&lines.join("\n"))).to_owned())
}
