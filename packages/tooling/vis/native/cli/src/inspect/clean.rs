//! Whether the marshalls that read a packument and nothing else find anything for `name@version`: the five `vis inspect`
//! runs, and `deprecation`, `packageAge` and `minReleaseAge`, which `vis add` runs as well.
//!
//! `vis add` does not print a finding of its own: it shows a table and may prompt, which is Node's. What it needs is
//! whether there is one, so each check answers with that, and `Err` for every shape the checks do not read as Node does.

use super::js_format::parse_date;
use super::marshalls::{author, metadata, new_bin, provenance, s1ngularity, Target};
use super::packument::View;
use crate::keys_refresh::Js;
use crate::security_verify_online::DEFAULT_FIRST_SEEN_MINUTES;

/// The checks to run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Checks {
    pub(crate) author: bool,
    pub(crate) provenance: bool,
    pub(crate) s1ngularity: bool,
    pub(crate) new_bin: bool,
    pub(crate) metadata: bool,
    pub(crate) deprecation: bool,
    pub(crate) package_age: bool,
    /// `vis add` only: a version younger than the default release-age cooldown (`min-release-age.ts`).
    pub(crate) min_release_age: bool,
}

/// The entry `versions[version] ?? versions[latest]` of the marshalls that fall back to the newest release: the `latest`
/// tag when it names a version, else the last one.
pub(crate) fn entry_or_latest<'a>(view: &View<'a>, version: &str) -> Result<Option<&'a Js>, String> {
    if let Some(entry) = view.entry(version) {
        return Ok(Some(entry));
    }

    let latest = view.tag("latest")?.filter(|tag| view.entry(tag).is_some()).or_else(|| view.last_version());

    Ok(latest.and_then(|tag| view.entry(tag)))
}

/// `sanitizeReason(deprecated) !== ""`: whether the text holds anything but whitespace and control characters. Only
/// ASCII is decided here (JavaScript's `\s` and `\p{Cc}` are not Rust's beyond it).
fn deprecation_reason_is_empty(text: &str) -> Result<bool, String> {
    if !text.is_ascii() {
        return Err("a `deprecated` text that is not ASCII".to_owned());
    }

    Ok(text.bytes().all(|byte| byte.is_ascii_control() || byte == b' '))
}

fn deprecated(view: &View, version: &str) -> Result<bool, String> {
    let Some(entry) = entry_or_latest(view, version)? else { return Ok(false) };

    match entry.member("deprecated") {
        Some(Js::String(text)) => Ok(!deprecation_reason_is_empty(text)?),
        _ => Ok(false),
    }
}

const MS_PER_DAY: f64 = 24.0 * 60.0 * 60.0 * 1000.0;
const NEW_PACKAGE_DAYS: f64 = 22.0;
const UNMAINTAINED_DAYS: f64 = 365.0;

/// `Date.parse(value)` of a time: `None` for text that is not a date at all, `Err` for a form this does not read.
pub(crate) fn parse_time(text: &str) -> Result<Option<f64>, String> {
    if text.is_empty() {
        return Ok(None);
    }

    parse_date(text).map(Some).ok_or_else(|| format!("a time {text:?} in a form this binary does not parse"))
}

/// The package-age checks: first published less than 22 days ago, or last published more than 365 days ago.
fn too_young_or_idle(view: &View, now_ms: f64) -> Result<bool, String> {
    let mut stamps = Vec::new();

    for (key, value) in view.time_entries() {
        if key == "created" || key == "modified" {
            continue;
        }

        let Js::String(text) = value else { return Err("a version time that is not text".to_owned()) };

        stamps.extend(parse_time(text)?);
    }

    let named = |key: &str| -> Result<Option<f64>, String> { view.time(key)?.map_or(Ok(None), parse_time) };
    let created = match named("created")? {
        Some(created) => Some(created),
        None => stamps.iter().copied().reduce(f64::min),
    };

    if created.is_some_and(|created| (now_ms - created) / MS_PER_DAY < NEW_PACKAGE_DAYS) {
        return Ok(true);
    }

    let modified = match named("modified")? {
        Some(modified) => Some(modified),
        None => stamps.iter().copied().reduce(f64::max),
    };

    Ok(modified.is_some_and(|modified| (now_ms - modified) / MS_PER_DAY > UNMAINTAINED_DAYS))
}

/// The `minReleaseAge` marshall of `vis add` for a config that sets no cooldown: whether `version` was published less than
/// [`DEFAULT_FIRST_SEEN_MINUTES`] before `now_ms`. A version with no publish time is no finding, as in Node. A project
/// that sets a cooldown, or `MARSHALL_DISABLE_MIN_RELEASE_AGE`, is not a run this module answers.
fn inside_release_age(view: &View, version: &str, now_ms: f64) -> Result<bool, String> {
    let Some(stamp) = view.time(version)? else { return Ok(false) };
    let Some(published) = parse_time(stamp)? else { return Ok(false) };

    Ok(now_ms - published < DEFAULT_FIRST_SEEN_MINUTES as f64 * 60_000.0)
}

/// The `minReleaseAge` marshall for a name typed with no spec (`vis add name`): Node checks the version the packument's
/// `latest` tag names. A packument with no `latest` tag is `Err`: Node cannot name a version to check and warns.
pub(crate) fn latest_inside_release_age(view: &View, now_ms: u64) -> Result<bool, String> {
    let latest = view.tag("latest")?.ok_or("the packument has no `latest` tag")?;

    inside_release_age(view, latest, now_ms as f64)
}

/// The first check that finds something for `name@version` in the packument, by its name (`None`: the registry does not
/// know the package, which no check reports, or no check finds anything).
pub(crate) fn first_finding(
    view: Option<&View>,
    name: &str,
    version: &str,
    now_ms: u64,
    checks: Checks,
) -> Result<Option<&'static str>, String> {
    let Some(view) = view else { return Ok(None) };
    let target = Target { name, version };
    let now = now_ms as f64;

    let found = if checks.author && !author(view, &target, now)?.is_empty() {
        "author"
    } else if checks.provenance && !provenance(view, &target)?.is_empty() {
        "provenance"
    } else if checks.s1ngularity && !s1ngularity(view, &target)?.is_empty() {
        "s1ngularity"
    } else if checks.new_bin && !new_bin(view, &target)?.is_empty() {
        "newBin"
    } else if checks.metadata && !metadata(view, &target)?.is_empty() {
        "metadata"
    } else if checks.deprecation && deprecated(view, version)? {
        "deprecation"
    } else if checks.package_age && too_young_or_idle(view, now)? {
        "packageAge"
    } else if checks.min_release_age && inside_release_age(view, version, now)? {
        "minReleaseAge"
    } else {
        return Ok(None);
    };

    Ok(Some(found))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{ago, NOW};
    use super::*;

    fn parse(text: &str) -> Js {
        serde_json::from_str(text).unwrap()
    }

    fn view_of(js: &Js) -> View<'_> {
        View::new(js).unwrap()
    }

    fn only(set: impl FnOnce(&mut Checks)) -> Checks {
        let mut checks = Checks::default();

        set(&mut checks);

        checks
    }

    #[test]
    fn a_deprecation_with_a_reason_is_a_finding_and_one_that_is_blank_is_not() {
        let check = only(|checks| checks.deprecation = true);
        let found = |body: &str, version: &str| {
            let js = parse(body);

            first_finding(Some(&view_of(&js)), "p", version, NOW, check).map(|found| found.is_some())
        };
        let deprecated =
            r#"{"name":"p","versions":{"1.0.0":{"deprecated":"use q"},"2.0.0":{}},"dist-tags":{"latest":"2.0.0"}}"#;

        assert_eq!(found(deprecated, "1.0.0"), Ok(true));
        assert_eq!(found(deprecated, "2.0.0"), Ok(false));
        // A version the packument lacks reads the latest one.
        assert_eq!(found(deprecated, "9.9.9"), Ok(false));
        assert_eq!(
            found(
                r#"{"name":"p","versions":{"1.0.0":{"deprecated":"use q"}},"dist-tags":{"latest":"1.0.0"}}"#,
                "9.9.9"
            ),
            Ok(true)
        );
        // Whitespace and control characters alone are no reason.
        for blank in ["", " ", "\\t\\n \\u0007"] {
            assert_eq!(
                found(&format!(r#"{{"name":"p","versions":{{"1.0.0":{{"deprecated":"{blank}"}}}}}}"#), "1.0.0"),
                Ok(false),
                "{blank:?}"
            );
        }
        assert!(found(r#"{"name":"p","versions":{"1.0.0":{"deprecated":"café"}}}"#, "1.0.0").is_err());
        assert_eq!(first_finding(None, "p", "1.0.0", NOW, check), Ok(None));
    }

    #[test]
    fn a_new_package_or_one_that_has_been_idle_for_a_year_is_a_finding() {
        let check = only(|checks| checks.package_age = true);
        let found = |time: &str| {
            let js = parse(&format!(r#"{{"name":"p","versions":{{"1.0.0":{{}}}},"time":{time}}}"#));

            first_finding(Some(&view_of(&js)), "p", "1.0.0", NOW, check).map(|found| found.is_some())
        };

        assert_eq!(found(&format!(r#"{{"created":"{}","modified":"{}"}}"#, ago(500.0), ago(10.0))), Ok(false));
        assert_eq!(found(&format!(r#"{{"created":"{}","modified":"{}"}}"#, ago(21.0), ago(10.0))), Ok(true));
        assert_eq!(found(&format!(r#"{{"created":"{}","modified":"{}"}}"#, ago(500.0), ago(366.0))), Ok(true));
        assert_eq!(found(&format!(r#"{{"created":"{}","modified":"{}"}}"#, ago(500.0), ago(364.0))), Ok(false));
        // Without `created` and `modified` the version times stand in for them.
        assert_eq!(found(&format!(r#"{{"1.0.0":"{}","1.1.0":"{}"}}"#, ago(500.0), ago(10.0))), Ok(false));
        assert_eq!(found(&format!(r#"{{"1.0.0":"{}"}}"#, ago(5.0))), Ok(true));
        assert_eq!(found("{}"), Ok(false));
        // A form this does not parse, or a time that is not text, is Node's.
        assert!(found(r#"{"created":"2024-01-01"}"#).is_err());
        assert!(found(r#"{"1.0.0":5}"#).is_err());
    }

    #[test]
    fn a_version_inside_the_default_release_age_is_a_finding_and_one_outside_it_is_not() {
        let check = only(|checks| checks.min_release_age = true);
        let found = |time: &str| {
            let js = parse(&format!(r#"{{"name":"p","versions":{{"1.0.0":{{}}}},"time":{{"1.0.0":{time}}}}}"#));

            first_finding(Some(&view_of(&js)), "p", "1.0.0", NOW, check)
        };
        let day = 1.0;

        // 24 h is the cooldown: a minute inside it is a finding, exactly at it is old enough.
        assert_eq!(found(&format!(r#""{}""#, ago(day - 1.0 / 1440.0))), Ok(Some("minReleaseAge")));
        assert_eq!(found(&format!(r#""{}""#, ago(0.0))), Ok(Some("minReleaseAge")));
        assert_eq!(found(&format!(r#""{}""#, ago(day))), Ok(None));
        assert_eq!(found(&format!(r#""{}""#, ago(5.0))), Ok(None));
        // A version with no publish time is no finding; a time this does not parse is Node's.
        let js = parse(r#"{"name":"p","versions":{"1.0.0":{}},"time":{}}"#);

        assert_eq!(first_finding(Some(&view_of(&js)), "p", "1.0.0", NOW, check), Ok(None));
        assert!(found(r#""yesterday""#).is_err());
    }

    #[test]
    fn the_author_check_applies_the_default_thresholds_the_add_pipeline_runs() {
        let check = only(|checks| checks.author = true);
        let user = |name: &str| format!(r#"{{"_npmUser":{{"name":"{name}"}}}}"#);
        let found = |versions: &[(&str, &str, String)], version: &str| {
            let entries: Vec<String> = versions.iter().map(|(v, who, _)| format!(r#""{v}":{}"#, user(who))).collect();
            let times: Vec<String> = versions.iter().map(|(v, _, time)| format!(r#""{v}":"{time}""#)).collect();
            let js = parse(&format!(
                r#"{{"name":"p","versions":{{{}}},"time":{{{}}}}}"#,
                entries.join(","),
                times.join(",")
            ));

            first_finding(Some(&view_of(&js)), "p", version, NOW, check).map(|found| found.is_some())
        };
        // The same publisher's other release is 70 days old or less in the cases that isolate one check, so the 183-day
        // dormant limit never fires there.
        let by_amy =
            |prior: f64, latest: f64| found(&[("1.0.0", "amy", ago(prior)), ("1.1.0", "amy", ago(latest))], "1.1.0");

        // A version published an hour ago, 5 days ago (the 7-day error) and 29.9 days ago (the 30-day warning) reports;
        // one 30 or 40 days old does not.
        for (age, reports) in
            [(1.0 / 24.0, true), (5.0, true), (25.0, true), (29.9, true), (30.0, false), (40.0, false)]
        {
            assert_eq!(by_amy(age + 30.0, age), Ok(reports), "{age} days");
        }

        // A first publish by someone new reports on an established package, whatever the age of the version.
        assert_eq!(found(&[("1.0.0", "amy", ago(100.0)), ("1.1.0", "bob", ago(60.0))], "1.1.0"), Ok(true));
        // The same publisher, and a version nobody published before it, do not.
        assert_eq!(by_amy(100.0, 60.0), Ok(false));
        assert_eq!(found(&[("1.0.0", "amy", ago(400.0))], "1.0.0"), Ok(false));
        // A maintainer whose other release is 183 days old or older reports (a warning), one at 150 days does not.
        assert_eq!(by_amy(250.0, 100.0), Ok(true));
        assert_eq!(by_amy(183.5, 100.0), Ok(true));
        assert_eq!(by_amy(150.0, 100.0), Ok(false));
    }

    #[test]
    fn the_checks_that_are_off_find_nothing() {
        let js = parse(r#"{"name":"p","versions":{"1.0.0":{"deprecated":"x"}}}"#);

        assert_eq!(first_finding(Some(&view_of(&js)), "p", "1.0.0", NOW, Checks::default()), Ok(None));
    }
}
