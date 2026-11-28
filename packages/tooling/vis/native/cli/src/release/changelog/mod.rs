//! The default changelog formatter of `vis release changelog`, as a pure function: `src/release/core/changelog/default.ts`
//! and the three files it is built from. Not routed: nothing in `route.rs` or the launcher reaches this module, so it
//! changes no output.
//!
//! The rule is the one the plan engine follows: answer exactly as Node does, or return a [`HandOver`] before anything is
//! printed.
//!
//! - [`default`]: `createDefaultFormatter`, the text of one release.
//! - [`heading`]: `renderReleaseHeading` (the template, with its compare-link unwrap loop) and `buildCompareUrl`. The
//!   repository slug, the remote provider and the tag pattern are inputs; where they come from (the config, the
//!   environment, the git remote) stays outside this module.
//! - [`sections`]: `renderGroupedEntries`, the `type -> section` renderer.
//! - [`header`]: the conventional-commit header grammar and the bullet marker.
//! - [`js`]: the JavaScript string behaviour the ports lean on (`trim`, `\s`, `toLowerCase`).
//! - [`date`]: today's UTC date as `toISOString` writes it.
//!
//! Only the default formatter is here. The built-in `github`, `conventional` and `keep-a-changelog` formatters and a
//! custom formatter path are not, and a caller that meets one never reaches this module.
//!
//! `__tests__/native/release-changelog-corpus.test.ts` generates `release-changelog-corpus.json` from the TypeScript
//! implementation, and `tests.rs` replays it, so a divergence fails in both languages.

pub(crate) mod date;
pub(crate) mod default;
pub(crate) mod header;
pub(crate) mod heading;
pub(crate) mod js;
pub(crate) mod sections;
#[cfg(test)]
mod tests;

use std::fmt;

/// An input the formatter does not answer for. The caller delegates the whole command to Node, before it prints
/// anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HandOver {
    /// The clock, or an instant, whose year `toISOString` writes with a sign and six digits, or a clock before 1970.
    Date,
    /// A line starts with a character that may be an emoji prefix, which the header parser strips and this module has
    /// no tables for.
    EmojiPrefix,
    /// An option key or value outside the shapes [`default::Options::from_value`] takes.
    Option,
    /// A forge other than GitHub and GitLab, whose compare-URL shape this module does not reproduce.
    Provider,
    /// The tag pattern has a `{date}` token and a compare URL is built: Node reads the clock for it on its own.
    TagDate,
    /// A `sections` rule (or the breaking pseudo-type) with a type outside ASCII, where `toLowerCase` is not reproduced.
    NonAsciiType,
}

impl HandOver {
    /// The stable name of the reason; the corpus names the expected hand-overs the same way.
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Date => "date",
            Self::EmojiPrefix => "emoji-prefix",
            Self::Option => "option",
            Self::Provider => "provider",
            Self::TagDate => "tag-date",
            Self::NonAsciiType => "non-ascii-type",
        }
    }
}

impl fmt::Display for HandOver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}
