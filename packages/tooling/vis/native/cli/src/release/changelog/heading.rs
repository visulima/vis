//! `release-heading.ts`: the heading template and the compare URL that fills its one non-trivial token.
//!
//! What is not here, and is handed over: a forge other than GitHub and GitLab (their URL shapes live in
//! `remote/web-urls.ts`), and a tag pattern with a `{date}` token when a URL is built, because Node reads the clock for
//! that token on its own, apart from the date the formatter is given.

use super::HandOver;

/// Values of a heading template.
pub(crate) struct HeadingTokens<'a> {
    /// `None` and `""` both mean there is nothing to compare against.
    pub(crate) compare_url: Option<&'a str>,
    pub(crate) date: &'a str,
    pub(crate) name: &'a str,
    pub(crate) version: &'a str,
}

const COMPARE_LINK_TAIL: &str = "]({compareUrl})";

/// `stripEmptyCompareLink`: removes `[…]({compareUrl})` link syntax, the way the loop in Node does. Every pass looks
/// for the tail from the start again, so a removal that joins the text around it into a new tail is found too.
fn strip_empty_compare_link(template: &str) -> String {
    let mut out = template.to_owned();

    while let Some(index) = out.find(COMPARE_LINK_TAIL) {
        let tail_end = index + COMPARE_LINK_TAIL.len();

        out = match out[..index].rfind('[') {
            None => format!("{}{}", &out[..index], &out[tail_end..]),
            Some(open) => format!("{}{}{}", &out[..open], &out[open + 1..index], &out[tail_end..]),
        };
    }

    out
}

/// The length of the longest token either caller knows (`unscopedName` of a tag pattern).
const MAX_TOKEN_LEN: usize = "unscopedName".len();

/// One left-to-right pass over `{token}` placeholders; whatever a token stands for is not scanned again, and a
/// placeholder `lookup` does not know stays as written.
fn replace_tokens<'a>(template: &str, lookup: impl Fn(&str) -> Option<&'a str>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;

    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];

        // No token is longer than `MAX_TOKEN_LEN`, so a `}` further away closes nothing: looking only that far keeps a
        // template of many `{` linear.
        let close = rest.bytes().take(MAX_TOKEN_LEN + 2).position(|byte| byte == b'}');
        let replaced = close.and_then(|close| lookup(&rest[1..close]).map(|value| (value, close + 1)));

        match replaced {
            Some((value, consumed)) => {
                out.push_str(value);
                rest = &rest[consumed..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }

    out.push_str(rest);

    out
}

/// `renderReleaseHeading`.
pub(crate) fn render_release_heading(template: &str, tokens: &HeadingTokens<'_>) -> String {
    let compare_url = tokens.compare_url.unwrap_or("");
    let resolved = if compare_url.is_empty() { strip_empty_compare_link(template) } else { template.to_owned() };

    replace_tokens(&resolved, |key| match key {
        "name" => Some(tokens.name),
        "version" => Some(tokens.version),
        "date" => Some(tokens.date),
        "compareUrl" => Some(compare_url),
        _ => None,
    })
}

/// `tagSafeName`.
fn tag_safe_name(name: &str) -> String {
    name.replace(':', "/")
}

/// `renderTagPattern` for the tokens a compare URL passes (`name` and `version`; `channel` is empty). A `{date}` token
/// makes Node read the clock: handed over.
fn render_tag_pattern(template: &str, name: &str, version: &str) -> Result<String, HandOver> {
    if template.contains("{date}") {
        return Err(HandOver::TagDate);
    }

    let core = version.split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.');
    let (major, minor, patch) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let unscoped = match name.strip_prefix('@') {
        // `/^@[^/]+\//`: an `@`, at least one character that is not a slash, a slash.
        Some(rest) => rest.find('/').filter(|&slash| slash > 0).map_or(name, |slash| &rest[slash + 1..]),
        None => name,
    };
    let safe_name = tag_safe_name(name);
    let safe_unscoped = tag_safe_name(unscoped);

    Ok(replace_tokens(template, |key| match key {
        "name" => Some(if name.is_empty() { "" } else { &safe_name }),
        "unscopedName" => Some(if name.is_empty() { "" } else { &safe_unscoped }),
        "version" => Some(version),
        "major" => Some(major),
        "minor" => Some(minor),
        "patch" => Some(patch),
        "channel" => Some(""),
        _ => None,
    }))
}

/// `stripTrailingSlashes`.
fn strip_trailing_slashes(value: &str) -> &str {
    value.trim_end_matches('/')
}

/// The inputs of `buildCompareUrl`. `None` and `""` are the same for every field but `tag_pattern` (`??`, not `||`).
#[derive(Default)]
pub(crate) struct CompareUrlInput<'a> {
    pub(crate) compare_url_prefix: Option<&'a str>,
    pub(crate) name: &'a str,
    pub(crate) new_version: &'a str,
    pub(crate) old_version: Option<&'a str>,
    /// `github` (the default when absent) or `gitlab`; anything else is handed over.
    pub(crate) provider: Option<&'a str>,
    pub(crate) repo: Option<&'a str>,
    pub(crate) tag_pattern: Option<&'a str>,
}

/// `buildCompareUrl`. `Ok(None)` is Node's `undefined`. Note that `default.ts` never passes a provider, so the default
/// formatter always takes the GitHub shape.
pub(crate) fn build_compare_url(input: &CompareUrlInput<'_>) -> Result<Option<String>, HandOver> {
    let old_version = input.old_version.unwrap_or("");

    if old_version.is_empty() {
        return Ok(None);
    }

    let pattern = input.tag_pattern.unwrap_or("{name}@{version}");
    let prefix = input.compare_url_prefix.unwrap_or("");
    let repo = input.repo.unwrap_or("");

    if !prefix.is_empty() {
        let from_tag = render_tag_pattern(pattern, input.name, old_version)?;
        let to_tag = render_tag_pattern(pattern, input.name, input.new_version)?;

        return Ok(Some(format!("{}/compare/{from_tag}...{to_tag}", strip_trailing_slashes(prefix))));
    }

    if repo.is_empty() {
        return Ok(None);
    }

    let scope = match input.provider.unwrap_or("github") {
        "github" => format!("https://github.com/{repo}"),
        "gitlab" => format!("https://gitlab.com/{repo}/-"),
        _ => return Err(HandOver::Provider),
    };
    let from_tag = render_tag_pattern(pattern, input.name, old_version)?;
    let to_tag = render_tag_pattern(pattern, input.name, input.new_version)?;

    Ok(Some(format!("{scope}/compare/{from_tag}...{to_tag}")))
}
