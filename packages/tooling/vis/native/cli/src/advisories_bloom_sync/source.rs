//! What `validateOsvBloomSource` (`src/security/osv-bloom.ts`) makes of the `--source` text, for the part of the URL
//! grammar this crate reproduces: `new URL(source)` and then the three checks that follow it. The answer is
//! [`Source::Allowed`] (the base the two files are fetched under), [`Source::Rejected`] (the message of the error
//! the validation throws, so no request is made) or `None`, which leaves the whole run to Node.
//!
//! No `vis.config` is read natively (a config is a reason to hand over), so the allowlist is the built-in one: the
//! host `endevco.github.io`, over `https`.

/// The default upstream, and the only host the built-in allowlist names.
pub(super) const DEFAULT_SOURCE: &str = "https://endevco.github.io/osv-bloom";
const ALLOWED_HOST: &str = "endevco.github.io";

/// The schemes the WHATWG parser treats as special: their text after the scheme is read another way (slashes are
/// skipped, a backslash is a slash, a host is required), so only `http` and `https` are handled here.
const SPECIAL: [&str; 6] = ["http", "https", "file", "ftp", "ws", "wss"];

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Source {
    /// An `https` URL on the allowed host; the base ends in `/`, so `manifest.json` and `filter.bin` are appended.
    Allowed(String),
    /// The validation throws `OsvBloomSourceNotAllowedError` with this message.
    Rejected(String),
}

/// The text of `OsvBloomSourceNotAllowedError` for `host`.
fn not_allowed(host: &str) -> String {
    format!(
        "osv-bloom source host '{host}' is not in the built-in allowlist. Add it to `security.audit.advisories.bloom.allowedHosts` if intentional."
    )
}

/// The scheme of `text` and what follows its colon, when `text` starts with one (`[A-Za-z][A-Za-z0-9+.-]*:`).
fn split_scheme(text: &str) -> Option<(&str, &str)> {
    let end = text.find(':')?;
    let scheme = &text[..end];
    let mut characters = scheme.chars();

    characters.next().filter(char::is_ascii_alphabetic).filter(|_| {
        characters.all(|character| character.is_ascii_alphanumeric() || matches!(character, '+' | '.' | '-'))
    })?;

    Some((scheme, &text[end + 1..]))
}

/// A host the parser keeps as typed: lower-case labels of letters, digits and hyphens (no empty label, no `xn--`
/// label, which it would convert), or an IPv4 address in its canonical dotted form (any other number-like last label is
/// parsed as an address in a way this does not reproduce).
fn host_is_plain(host: &str) -> bool {
    if host.is_empty() || host.starts_with('.') || host.ends_with('.') {
        return false;
    }

    let labels: Vec<&str> = host.split('.').collect();

    if labels.iter().any(|label| {
        label.is_empty()
            || label.starts_with("xn--")
            || !label.bytes().all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
    }) {
        return false;
    }

    let last = labels.last().copied().unwrap_or("");

    if !last.starts_with(|character: char| character.is_ascii_digit()) {
        return true;
    }

    labels.len() == 4
        && labels.iter().all(|label| {
            label.bytes().all(|byte| byte.is_ascii_digit())
                && label.parse::<u16>().is_ok_and(|octet| octet <= 255)
                && (*label == "0" || !label.starts_with('0'))
        })
}

/// The `host[:port]` the parser makes of an `http` or `https` authority (the default port of the scheme dropped), or
/// `None` for one that is not plain: user information, an IPv6 literal, an upper-case letter or a percent escape,
/// a port with a leading zero or past 65535.
fn authority_host(scheme: &str, authority: &str) -> Option<String> {
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };

    if !host_is_plain(host) {
        return None;
    }

    let Some(port) = port else {
        return Some(host.to_owned());
    };

    let number: u16 = port.parse().ok().filter(|_| port.bytes().all(|byte| byte.is_ascii_digit()))?;

    if port.len() > 1 && port.starts_with('0') {
        return None;
    }

    let default = if scheme == "https" { 443 } else { 80 };

    Some(if number == default { host.to_owned() } else { format!("{host}:{number}") })
}

/// Whether `path` is one the parser leaves as it is: `/`-separated segments of letters, digits and `._~-`, none of them
/// all dots, no empty segment but a trailing one.
fn path_is_plain(path: &str) -> bool {
    let Some(inner) = path.strip_prefix('/') else {
        return path.is_empty();
    };

    let inner = inner.strip_suffix('/').unwrap_or(inner);

    inner.is_empty()
        || inner.split('/').all(|segment| {
            !segment.is_empty()
                && !segment.bytes().all(|byte| byte == b'.')
                && segment.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'-'))
        })
}

pub(super) fn classify(source: &str) -> Option<Source> {
    if source.is_empty()
        || source.len() > 1024
        || !source.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
        || source.starts_with(' ')
        || source.ends_with(' ')
    {
        return None;
    }

    // No scheme: `new URL` has no base to read it against and throws.
    let Some((scheme, rest)) = split_scheme(source) else {
        return Some(Source::Rejected(not_allowed(source)));
    };

    if source.contains(' ') {
        return None;
    }

    let scheme = scheme.to_ascii_lowercase();

    if !SPECIAL.contains(&scheme.as_str()) {
        // A URL of another scheme without `//` has no host (`!url.host` throws with the text as typed); with one, the
        // host is an opaque string this does not read.
        return if rest.starts_with("//") { None } else { Some(Source::Rejected(not_allowed(source))) };
    }

    if scheme != "http" && scheme != "https" {
        return None;
    }

    let after = rest.strip_prefix("//").filter(|after| !after.starts_with(['/', '\\']))?;
    let end = after.find(['/', '\\', '?', '#']).unwrap_or(after.len());
    let (authority, tail) = after.split_at(end);

    // An empty host is a parse failure.
    if authority.is_empty() {
        return Some(Source::Rejected(not_allowed(source)));
    }

    let host = authority_host(&scheme, authority)?;

    if scheme != "https" {
        return Some(Source::Rejected(not_allowed(&format!("http://{host}"))));
    }

    if host != ALLOWED_HOST {
        return Some(Source::Rejected(not_allowed(&host)));
    }

    // Anything but a plain path (a query, a fragment, an escape) changes what `new URL("manifest.json", base)` makes.
    if !path_is_plain(tail) {
        return None;
    }

    let path = if tail.is_empty() { "/" } else { tail };

    Some(Source::Allowed(if path.ends_with('/') {
        format!("https://{ALLOWED_HOST}{path}")
    } else {
        format!("https://{ALLOWED_HOST}{path}/")
    }))
}
