//! `semver.gt(a, b, { loose: true })` for the versions a registry sends.

/// A version as `semver` reads it in the shapes a registry sends: `X.Y.Z`, `-prerelease` and `+build` (ignored), with
/// one leading `v` tolerated. Anything else is `None`.
fn parse_version(text: &str) -> Option<([u64; 3], Vec<&str>)> {
    let text = text.strip_prefix('v').unwrap_or(text);
    let text = text.split_once('+').map_or(text, |(version, _)| version);
    let (core, pre) = match text.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (text, None),
    };
    let mut numbers = core.split('.');
    let mut parts = [0u64; 3];

    for part in &mut parts {
        let digits = numbers.next()?;

        if digits.is_empty()
            || !digits.bytes().all(|byte| byte.is_ascii_digit())
            || (digits.len() > 1 && digits.starts_with('0'))
        {
            return None;
        }

        *part = digits.parse().ok()?;
    }

    if numbers.next().is_some() {
        return None;
    }

    let pre: Vec<&str> = match pre {
        None => Vec::new(),
        Some(pre) => {
            let identifiers: Vec<&str> = pre.split('.').collect();

            if identifiers
                .iter()
                .any(|id| id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))
                || identifiers
                    .iter()
                    .any(|id| id.bytes().all(|byte| byte.is_ascii_digit()) && id.len() > 1 && id.starts_with('0'))
            {
                return None;
            }

            identifiers
        }
    };

    Some((parts, pre))
}

/// `semver.gt(a, b)` for two versions [`parse_version`] reads; `None` when either is something else.
pub(super) fn greater(a: &str, b: &str) -> Option<bool> {
    use std::cmp::Ordering;

    let ((a_core, a_pre), (b_core, b_pre)) = (parse_version(a)?, parse_version(b)?);

    let order = a_core.cmp(&b_core).then_with(|| match (a_pre.is_empty(), b_pre.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            let identifier = |a: &&str, b: &&str| match (a.parse::<u64>(), b.parse::<u64>()) {
                (Ok(a), Ok(b)) => a.cmp(&b),
                (Ok(_), Err(_)) => Ordering::Less,
                (Err(_), Ok(_)) => Ordering::Greater,
                (Err(_), Err(_)) => a.cmp(b),
            };

            a_pre
                .iter()
                .zip(&b_pre)
                .map(|(a, b)| identifier(a, b))
                .find(|order| *order != Ordering::Equal)
                .unwrap_or_else(|| a_pre.len().cmp(&b_pre.len()))
        }
    });

    Some(order == Ordering::Greater)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_semver_does() {
        for (a, b, expected) in [
            ("1.2.3", "1.2.3", Some(false)),
            ("1.2.4", "1.2.3", Some(true)),
            ("1.10.0", "1.9.0", Some(true)),
            ("8.0.0", "8.0.0-next.15", Some(true)),
            ("8.0.0-next.15", "8.0.0", Some(false)),
            ("8.0.0-next.16", "8.0.0-next.15", Some(true)),
            ("8.0.0-next.9", "8.0.0-next.15", Some(false)),
            ("8.0.0-next", "8.0.0-next.1", Some(false)),
            ("8.0.0-1", "8.0.0-alpha", Some(false)),
            ("6.8.0", "8.0.0-next.15", Some(false)),
            ("v1.2.4", "1.2.3", Some(true)),
            ("1.2.3+build", "1.2.3", Some(false)),
            ("1.2", "1.2.3", None),
            ("1.2.3.4", "1.2.3", None),
            ("01.2.3", "1.2.3", None),
            ("banana", "1.2.3", None),
            ("1.2.3-", "1.2.3", None),
        ] {
            assert_eq!(greater(a, b), expected, "{a} > {b}");
        }
    }
}
