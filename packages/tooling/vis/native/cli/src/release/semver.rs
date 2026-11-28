//! `bumpVersion` and the range check of phase A (`src/release/core/semver.ts`).
//!
//! Versions are read with the parser of `sbom::semver`, which takes the plain `major.minor.patch[-pre][+build]` form and
//! reports a `v` prefix or surrounding spaces as unsupported; node-semver accepts both, so those are a hand-over here.
//! Ranges are checked with the same module's `max_satisfying` over a single version: that port runs with
//! `includePrerelease: true`, which is what `satisfiesRange` passes (a prerelease then satisfies `^1.0.0`).

use super::{Bump, HandOver};
use crate::sbom::semver::{max_satisfying, parse_version, Ident, Parsed, Version};

fn parse(text: &str) -> Result<Version, HandOver> {
    match parse_version(text) {
        Parsed::Valid(version) => Ok(version),
        Parsed::Invalid => Err(HandOver::InvalidVersion),
        Parsed::Unsupported => Err(HandOver::UnsupportedVersion),
    }
}

/// `semver.valid(text) !== null` for the forms this module parses; a form node-semver accepts and this does not is
/// `Err(UnsupportedVersion)`.
pub(crate) fn is_valid(text: &str) -> Result<bool, HandOver> {
    match parse_version(text) {
        Parsed::Valid(_) => Ok(true),
        Parsed::Invalid => Ok(false),
        Parsed::Unsupported => Err(HandOver::UnsupportedVersion),
    }
}

/// A prerelease identifier of a channel: one word of letters, digits and `-` that starts with a letter, so that the
/// increment of an existing counter and the escalation rules are the ones reproduced below.
fn check_prerelease(prerelease: Option<&str>) -> Result<(), HandOver> {
    match prerelease {
        None => Ok(()),
        Some(text)
            if text.starts_with(|c: char| c.is_ascii_alphabetic())
                && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') =>
        {
            Ok(())
        }
        Some(_) => Err(HandOver::Prerelease),
    }
}

fn identifier_text(ident: &Ident) -> String {
    match ident {
        Ident::Num(number) => number.to_string(),
        Ident::Str(text) => text.clone(),
    }
}

/// `channelOf`: the prerelease components without the trailing counter, `alpha.canary` for `1.0.0-alpha.canary.4`.
fn channel_of(version: &Version) -> Option<String> {
    let mut parts: Vec<&Ident> = version.pre.iter().collect();

    if parts.len() > 1 && matches!(parts.last(), Some(Ident::Num(_))) {
        parts.pop();
    }

    (!parts.is_empty()).then(|| parts.into_iter().map(identifier_text).collect::<Vec<_>>().join("."))
}

fn core(version: &Version) -> String {
    format!("{}.{}.{}", version.main[0], version.main[1], version.main[2])
}

/// `semver.inc(version, "major" | "minor" | "patch")`: a prerelease moves to its base when the bump does not exceed what
/// the base already covers.
fn increment(version: &Version, bump: Bump) -> String {
    let [major, minor, patch] = version.main;
    let stable = version.pre.is_empty();

    let next = match bump {
        Bump::Major if minor != 0 || patch != 0 || stable => [major + 1, 0, 0],
        Bump::Major => [major, 0, 0],
        Bump::Minor if patch != 0 || stable => [major, minor + 1, 0],
        Bump::Minor => [major, minor, 0],
        Bump::Patch if stable => [major, minor, patch + 1],
        Bump::Patch | Bump::None => [major, minor, patch],
    };

    format!("{}.{}.{}", next[0], next[1], next[2])
}

/// What the line a prerelease opened was opened by: `1.x.0` a minor, `1.0.x` a patch, `x.0.0` a major.
fn base_type(version: &Version) -> Bump {
    if version.main[1] == 0 && version.main[2] == 0 {
        Bump::Major
    } else if version.main[2] == 0 {
        Bump::Minor
    } else {
        Bump::Patch
    }
}

pub(crate) struct BumpInput<'a> {
    pub(crate) bump: Bump,
    pub(crate) bump_minor_pre_major: bool,
    pub(crate) bump_patch_for_minor_pre_major: bool,
    pub(crate) current: &'a str,
    pub(crate) prerelease: Option<&'a str>,
}

/// `bumpVersion`: the next version given the current one, the bump and the active channel's prerelease identifier.
pub(crate) fn bump_version(input: &BumpInput<'_>) -> Result<String, HandOver> {
    let current = parse(input.current)?;

    check_prerelease(input.prerelease)?;

    let prerelease = input.prerelease;
    let current_channel = channel_of(&current);
    let current_is_prerelease = !current.pre.is_empty();
    let mut bump = input.bump;

    // Pre-1.0 demotion happens first, so the escalation paths through the channels see the demoted level.
    if current.main[0] == 0 && input.bump_minor_pre_major {
        if bump == Bump::Major {
            bump = Bump::Minor;
        }

        if bump == Bump::Minor && input.bump_patch_for_minor_pre_major {
            bump = Bump::Patch;
        }
    }

    let stable = core(&current);

    if bump == Bump::None {
        if current_channel.as_deref() == prerelease {
            return Ok(input.current.to_owned());
        }

        return Ok(match (current_is_prerelease, prerelease) {
            // Stable to prerelease opens a prerelease line on the same version; a prerelease to another one re-counts.
            (false, Some(channel)) | (true, Some(channel)) => format!("{stable}-{channel}.0"),
            // Prerelease to stable collapses.
            (true, None) => stable,
            (false, None) => input.current.to_owned(),
        });
    }

    if current_is_prerelease && prerelease.is_some() && current_channel.as_deref() == prerelease {
        let channel = prerelease.unwrap_or_default();

        if bump <= base_type(&current) {
            // The same line: the counter moves. A prerelease with no counter (`1.0.0-alpha`) gets `.0`.
            return Ok(match current.pre.last() {
                Some(Ident::Num(counter)) => format!("{stable}-{channel}.{}", counter + 1),
                _ => format!("{stable}-{channel}.0"),
            });
        }

        // The bump exceeds the line's base: strip the identifier, bump, and reopen the line at `.0`.
        let stable_version = Version { main: current.main, pre: Vec::new() };

        return Ok(format!("{}-{channel}.0", increment(&stable_version, bump)));
    }

    // Everything else bumps `current` itself, not its stripped base.
    let next = increment(&current, bump);

    Ok(match prerelease {
        Some(channel) => format!("{next}-{channel}.0"),
        None => next,
    })
}

/// `cleanRange`: the semver expression of a dependency range, `None` for the ranges that constrain nothing until
/// the publish step rewrites them (`workspace:*`, `catalog:`).
pub(crate) fn clean_range(range: &str) -> Option<String> {
    if range.is_empty() || range.starts_with("catalog:") {
        return None;
    }

    if matches!(range, "*" | "workspace:*" | "workspace:^" | "workspace:~") {
        return None;
    }

    if let Some(stripped) = range.strip_prefix("workspace:") {
        return (!matches!(stripped, "*" | "^" | "~")).then(|| stripped.to_owned());
    }

    if range.starts_with("npm:") {
        // `npm:<name>@<spec>`: the spec after the last `@`, which must come after the prefix.
        return range.rfind('@').filter(|at| *at > "npm:".len()).map(|at| range[at + 1..].to_owned());
    }

    Some(range.to_owned())
}

/// `satisfiesRange(version, range)`: a range that cleans to nothing is always satisfied, and a range node-semver
/// rejects is satisfied by nothing (the dependent is then pulled into the plan).
pub(crate) fn satisfies_range(version: &str, range: &str) -> Result<bool, HandOver> {
    let Some(cleaned) = clean_range(range).filter(|cleaned| !cleaned.is_empty()) else {
        return Ok(true);
    };

    match max_satisfying(&[version.to_owned()], &cleaned) {
        Ok(found) => Ok(found.is_some()),
        Err(_) => Err(HandOver::UnsupportedRange),
    }
}
