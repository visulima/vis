//! Branch to channel resolution (`src/release/core/channels.ts`): a literal channel name wins over a glob, and among
//! globs the first in the config's order wins; the other globs that match are reported as overlapping.

use super::{glob, HandOver};

/// One entry of `release.channels`, keyed by its branch pattern.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ChannelConfig {
    pub(crate) mode: Option<String>,
    pub(crate) prerelease: Option<String>,
    pub(crate) range: Option<String>,
    pub(crate) tag: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedChannel {
    pub(crate) branch: String,
    pub(crate) mode: String,
    pub(crate) overlapping: Vec<String>,
    pub(crate) prerelease: Option<String>,
    pub(crate) range: Option<String>,
    pub(crate) tag: String,
}

/// `sanitizeDistTag`: ASCII lower case, anything but `a-z 0-9 . -` to a dash, dashes trimmed from both ends, `branch` if
/// nothing is left.
fn sanitize_dist_tag(branch: &str) -> String {
    let replaced: String = branch
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-' { c } else { '-' })
        .collect();
    let trimmed = replaced.trim_matches('-');

    if trimmed.is_empty() {
        "branch".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn materialize(branch: &str, config: &ChannelConfig, overlapping: Vec<String>) -> ResolvedChannel {
    ResolvedChannel {
        branch: branch.to_owned(),
        mode: config.mode.clone().unwrap_or_else(|| "auto-publish".to_owned()),
        overlapping,
        prerelease: config.prerelease.clone(),
        range: config.range.clone(),
        tag: if config.tag == "branch-name" { sanitize_dist_tag(branch) } else { config.tag.clone() },
    }
}

/// `resolveChannel(branch, channels)`; `channels` in the order `Object.entries` lists them. A branch name that is not
/// ASCII is handed over: the lower-casing of `branch-name` and the glob matcher are only reproduced for ASCII.
pub(crate) fn resolve_channel(
    branch: &str,
    channels: &[(String, ChannelConfig)],
) -> Result<Option<ResolvedChannel>, HandOver> {
    if !branch.is_ascii() {
        return Err(HandOver::NonAscii);
    }

    let matching = |pattern: &String| -> Result<bool, HandOver> {
        if glob::has_meta(pattern) {
            glob::matches(pattern, branch)
        } else {
            Ok(false)
        }
    };

    // Pass 1: a channel named exactly like the branch.
    if let Some((_, config)) = channels.iter().find(|(pattern, _)| pattern == branch) {
        let mut overlapping = Vec::new();

        for (pattern, _) in channels {
            if pattern != branch && matching(pattern)? {
                overlapping.push(pattern.clone());
            }
        }

        return Ok(Some(materialize(branch, config, overlapping)));
    }

    // Pass 2: the globs; the first wins and the rest are reported.
    let mut matches = Vec::new();

    for (pattern, config) in channels {
        if matching(pattern)? {
            matches.push((pattern, config));
        }
    }

    Ok(matches.split_first().map(|((_, winner), rest)| {
        materialize(branch, winner, rest.iter().map(|(pattern, _)| (*pattern).clone()).collect())
    }))
}
