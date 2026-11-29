//! The pending release plan, computed natively: the part of `vis release` that is a pure function of the change files,
//! the workspace manifests and the `release` config (`src/release/core/release-plan.ts` and what feeds it). The commands
//! built on it are routed in `route.rs`: `next-version`, `status`, `plan`, `ci plan`, `check` and `changelog` (for the
//! default formatter, see [`changelog`]).
//!
//! The rule is the one the other native commands follow: answer exactly as Node does, or return a [`HandOver`] before
//! anything is printed. Every function here that can meet an input it does not reproduce returns one:
//!
//! - [`change_file`]: the frontmatter subset (a flat mapping of package names to `major|minor|patch|none`); nested,
//!   implicit (heading) and replay files, and anything the YAML parser would read differently, are handed over.
//! - [`pre_mode`] and [`channels`]: `pre.json` and the branch to channel rules.
//! - [`glob`]: the subset of the glob matcher Node uses (`*`, `?`, `[...]`, `{a,b}`) that is reproduced exactly.
//! - [`semver`]: `bumpVersion` and the range check of phase A. Ranges are checked with the existing
//!   `sbom::semver` port, which runs with `includePrerelease` like `satisfiesRange` does.
//! - [`graph`] and [`plan`]: the dependency graph and `assembleReleasePlan` (phases A to C, the iteration cap of 100,
//!   ordering by `localeCompare`).
//! - [`config`]: the key rule (`release-plan-config.json`): which `release` keys are implemented, which Node reads and
//!   this module does not (a delegation when set), and which no plan command reads.
//!
//! `__tests__/native/release-plan-corpus.test.ts` generates `release-plan-corpus.json` from the TypeScript
//! implementation, and `tests.rs` replays it, so a divergence fails in both languages.

// Some functions are read only by the tests and the corpus replay.
#![allow(dead_code)]

pub(crate) mod change_file;
pub(crate) mod changelog;
pub(crate) mod channels;
pub(crate) mod check;
pub(crate) mod ci_plan;
pub(crate) mod config;
pub(crate) mod console;
pub(crate) mod context;
pub(crate) mod glob;
pub(crate) mod graph;
pub(crate) mod next_version;
pub(crate) mod plan;
pub(crate) mod pre_mode;
pub(crate) mod semver;
pub(crate) mod status;
#[cfg(test)]
mod tests;
pub(crate) mod workspace_files;

use std::fmt;

/// An input the native side does not answer for. The caller delegates the whole command to Node, before it prints
/// anything. Some variants are inputs on which Node itself throws (an invalid current version, conflicting pins): the
/// native side does not reproduce Node's error text, so it hands those over as well.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HandOver {
    /// The `release` key is read by Node, is not implemented here, and is set to something other than an inert value.
    ConfigKey(String),
    /// A `release` value of a type or shape the config reader does not take.
    ConfigValue(String),
    /// `channels` has several keys, whose order a parsed config does not keep.
    ChannelOrder,
    /// A change file Node would reject, or one outside the frontmatter subset: the reason names which.
    ChangeFile(&'static str),
    /// Two workspace packages share a name (`DUPLICATE_PACKAGE_NAME` in Node).
    DuplicatePackage,
    /// A key JavaScript lists ahead of the others (`"2"`), or stores specially (`__proto__`).
    IntegerKey,
    /// The current version is not a valid semver (`CONFIG_INVALID` in Node).
    InvalidVersion,
    /// The change files disagree about `releaseAs` for one package (`BUMP_FILE_INVALID` in Node).
    ConflictingReleaseAs,
    /// Node sorts with a collation this module does not reproduce.
    Locale,
    /// A package name outside printable ASCII, which `localeCompare` orders by rules beyond the root table.
    NonAscii,
    /// `pre.json` is not valid or not a shape Node accepts (`STATE_FILE_CORRUPT`).
    PreMode(&'static str),
    /// A prerelease identifier (a channel's or `pre.json`'s) outside `[A-Za-z][A-Za-z0-9-]*`.
    Prerelease,
    /// A replay change file: Node retains it and re-attaches its body, which this module does not do.
    Replay,
    /// A glob outside the subset [`glob`] reproduces.
    UnsupportedGlob,
    /// A range outside the grammar `sbom::semver` reproduces.
    UnsupportedRange,
    /// A version with a form node-semver accepts but this module does not parse (`v1.0.0`, surrounding spaces).
    UnsupportedVersion,
}

impl HandOver {
    /// The stable name of the reason; the corpus names `replay`, `integer-key` and `non-ascii` the same way.
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::ConfigKey(_) => "config-key",
            Self::ConfigValue(_) => "config-value",
            Self::ChannelOrder => "channel-order",
            Self::ChangeFile(_) => "change-file",
            Self::DuplicatePackage => "duplicate-package",
            Self::IntegerKey => "integer-key",
            Self::InvalidVersion => "invalid-version",
            Self::ConflictingReleaseAs => "conflicting-release-as",
            Self::Locale => "locale",
            Self::NonAscii => "non-ascii",
            Self::PreMode(_) => "pre-mode",
            Self::Prerelease => "prerelease",
            Self::Replay => "replay",
            Self::UnsupportedGlob => "unsupported-glob",
            Self::UnsupportedRange => "unsupported-range",
            Self::UnsupportedVersion => "unsupported-version",
        }
    }

    /// Whether the input is inside the grammar of a parser that only declines what it does not reproduce (a glob, a
    /// range, a version form, a change-file shape), as opposed to a structural reason the corpus tags.
    pub(crate) fn is_decline(&self) -> bool {
        matches!(
            self,
            Self::UnsupportedGlob
                | Self::UnsupportedRange
                | Self::UnsupportedVersion
                | Self::ChangeFile(_)
                | Self::Prerelease
        )
    }
}

impl fmt::Display for HandOver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConfigKey(key) | Self::ConfigValue(key) => write!(f, "{}: {key}", self.code()),
            Self::ChangeFile(reason) | Self::PreMode(reason) => write!(f, "{}: {reason}", self.code()),
            _ => f.write_str(self.code()),
        }
    }
}

/// A bump level, ordered like Node's `bumpRank`: `none` < `patch` < `minor` < `major`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Bump {
    None,
    Patch,
    Minor,
    Major,
}

impl Bump {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "major" => Some(Self::Major),
            "minor" => Some(Self::Minor),
            "patch" => Some(Self::Patch),
            "none" => Some(Self::None),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Major => "major",
            Self::Minor => "minor",
            Self::Patch => "patch",
            Self::None => "none",
        }
    }

    /// `maxBump(self, other)`: the first of two equal levels, as in Node.
    pub(crate) fn max(self, other: Self) -> Self {
        if self >= other {
            self
        } else {
            other
        }
    }
}
