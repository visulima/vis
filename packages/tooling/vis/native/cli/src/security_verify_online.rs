//! The registry half of `vis security verify-lockfile` (without `--offline`): the `firstSeen` and `publisherChange`
//! policies of `src/security/policies/` over the locked packages, the way `verifyLockfile` evaluates them.
//!
//! Node fetches the packument of every locked package (`getPackument`: eight at a time, cached half an hour in
//! `~/.vis/cache/packuments`) and evaluates the two policies in the order of its registry: `firstSeen` over every package,
//! then `publisherChange` over every package, each in lockfile order. This module does the same on the packument reader of
//! [`crate::inspect`], one request per distinct name on eight threads, and keeps the decisions in Node's order.
//!
//! - `firstSeen` (a config that sets no `minutes` gets [`DEFAULT_FIRST_SEEN_MINUTES`]): a version published less than
//!   `minutes` minutes ago, unless an `exclude` pattern names it; the message holds the age, which reads the clock.
//! - `publisherChange` (always, `no-downgrade` with `ignoreAfter` 43200 minutes): a version published within that window
//!   whose packument entry lost the provenance attestation that an earlier stable release had.
//!
//! Anything Node would turn into an `info` decision (a failed request, a status other than 200 and 404, a packument it
//! cannot read) is a hand-off: the run ends before anything is printed or written, and the packument cache is only written
//! once every request has been answered.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::http::HttpError;
use crate::inspect::{
    has_provenance, is_plain_version, parse_time, prior_with_provenance, CacheAction, Miss, Packuments, View,
};
use crate::json::Json;
use crate::keys_refresh::FETCH_TIMEOUT;

/// `DEFAULT_MARSHALL_CONCURRENCY`.
const WORKERS: usize = 8;
const MS_PER_MINUTE: f64 = 60_000.0;
/// `ignoreAfter` of the default `publisherChange` policy, in minutes.
const IGNORE_AFTER_MINUTES: f64 = 43_200.0;

/// `DEFAULT_FIRST_SEEN_MINUTES` of `src/security/first-seen-default.ts`: the cooldown, in minutes, of a config that sets
/// no `security.policies.firstSeen.minutes`.
pub(crate) const DEFAULT_FIRST_SEEN_MINUTES: u64 = 1440;

/// `FIRST_SEEN_DEFAULT_NOTE` of `src/security/first-seen-default.ts`: the tail of a block reason when the cooldown is the
/// default rather than a value the config wrote.
const DEFAULT_NOTE: &str = "the default; set security.policies.firstSeen.minutes to change it, 0 turns it off";

/// `security.policies.firstSeen` of a config: the cooldown and the patterns that are exempt from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FirstSeen {
    pub(crate) minutes: u64,
    pub(crate) exclude: Vec<String>,
    /// The config sets no `minutes`, so `minutes` is [`DEFAULT_FIRST_SEEN_MINUTES`].
    pub(crate) is_default: bool,
    /// The config writes an `exclude` (even an empty one): it replaces the package manager's own exclusion list.
    pub(crate) exclude_written: bool,
}

impl FirstSeen {
    /// The policy of a config that does not set `security.policies.firstSeen.minutes` (`resolveFirstSeen`).
    pub(crate) fn standard() -> Self {
        Self { minutes: DEFAULT_FIRST_SEEN_MINUTES, exclude: Vec::new(), is_default: true, exclude_written: false }
    }
}

/// One block decision of a policy.
pub(crate) struct Decision {
    policy: &'static str,
    name: String,
    version: String,
    reason: String,
    data: Vec<(String, Json)>,
}

impl Decision {
    pub(crate) fn policy(&self) -> &'static str {
        self.policy
    }

    /// `name@version`, as the lockfile ledger records an entry.
    pub(crate) fn id(&self) -> String {
        format!("{}@{}", self.name, self.version)
    }

    /// The line the text report prints under the headline.
    pub(crate) fn line(&self) -> String {
        format!("  [{}] {}", self.policy, self.reason)
    }

    /// The decision as `JSON.stringify` writes it: `acceptedRisk` is absent, the rest in the order of the object literal.
    pub(crate) fn json(&self) -> Json {
        Json::Object(vec![
            ("data".to_owned(), Json::Object(self.data.clone())),
            ("packageName".to_owned(), Json::Str(self.name.clone())),
            ("policy".to_owned(), Json::Str(self.policy.to_owned())),
            ("reason".to_owned(), Json::Str(self.reason.clone())),
            ("severity".to_owned(), Json::Str("block".to_owned())),
            ("version".to_owned(), Json::Str(self.version.clone())),
        ])
    }
}

/// What the registry says about the locked packages: the decisions in Node's order, the cache to write, and the places
/// in the lockfile of the versions whose packument lists them with a publish time (what both policies read).
pub(crate) struct Verdict {
    pub(crate) decisions: Vec<Decision>,
    pub(crate) cache: Vec<CacheAction>,
    pub(crate) judged: Vec<usize>,
}

/// A locked version, as the policies read it.
#[derive(Clone, Copy)]
pub(crate) struct Package<'a> {
    pub(crate) name: &'a str,
    pub(crate) version: &'a str,
}

/// Which of the two policies run.
#[derive(Clone, Copy)]
pub(crate) struct Policies<'a> {
    /// `firstSeen`, with its settings.
    pub(crate) first_seen: Option<&'a FirstSeen>,
    /// `publisherChange` in its default `no-downgrade` mode.
    pub(crate) publisher: bool,
}

/// Why the registry gave no answer to judge by.
pub(crate) enum Failure {
    /// The request for `name`'s packument failed, as Node's `getPackument` would see it fail: the first such package in
    /// lockfile order. `several` when another package failed too (then which one Node names depends on which of its
    /// requests ends first), and `cache` what the lookups that succeeded leave in the packument cache.
    Registry { name: String, error: HttpError, several: bool, cache: Vec<CacheAction> },
    /// Anything else: an answer, a packument or a lockfile entry this crate does not read the way Node does.
    Other(String),
}

impl Failure {
    /// The reason for a hand-off.
    pub(crate) fn reason(self) -> String {
        match self {
            Self::Registry { error, .. } => Miss::Request(error).reason(),
            Self::Other(reason) => reason,
        }
    }
}

impl From<String> for Failure {
    fn from(reason: String) -> Self {
        Self::Other(reason)
    }
}

/// What one version of a package turned up.
struct Hit {
    index: usize,
    first_seen: Option<(u64, String)>,
    publisher: Option<String>,
    /// When the version was published, as the `publisherChange` window reads it.
    published_ms: Option<f64>,
}

/// The versions of one package name that the lockfile lists, with their places in the lockfile.
#[derive(Debug)]
struct Group<'a> {
    name: &'a str,
    versions: Vec<(usize, &'a str)>,
}

/// A name `getPackument` asks for and caches under the same text, and one `encodeURIComponent` and the URL leave alone.
fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name.matches('/').count() <= 1
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'@' | b'/' | b'-'))
        && !crate::js::PROTOTYPE_NAMES.contains(&name)
}

/// `isExcluded` of `first-seen.ts`: an exact name, an exact `name@version`, or a name with a trailing `*` glob.
fn is_excluded(name: &str, version: &str, exclude: &[String]) -> bool {
    exclude.iter().any(|pattern| {
        *pattern == name
            || *pattern == format!("{name}@{version}")
            || pattern.strip_suffix('*').is_some_and(|prefix| name.starts_with(prefix))
    })
}

/// The reason of a `firstSeen` block (`first-seen.ts`): the age, the cooldown, and for a default cooldown how to change it.
fn first_seen_reason(name: &str, version: &str, age: u64, policy: &FirstSeen) -> String {
    let note = if policy.is_default { format!(" ({DEFAULT_NOTE})") } else { String::new() };

    format!(
        "{name}@{version} was published {age} min ago \u{2014} below the {} min firstSeen cooldown{note}.",
        policy.minutes
    )
}

/// The `firstSeen` finding of one version: its age in minutes and its publish time.
fn first_seen_hit(
    view: &View<'_>,
    name: &str,
    version: &str,
    now: f64,
    policy: &FirstSeen,
) -> Result<Option<(u64, String)>, String> {
    if is_excluded(name, version, &policy.exclude) {
        return Ok(None);
    }

    let Some(published) = view.time(version)? else { return Ok(None) };
    let Some(published_ms) = parse_time(published)? else { return Ok(None) };
    let age = now - published_ms;

    if age >= policy.minutes as f64 * MS_PER_MINUTE {
        return Ok(None);
    }

    Ok(Some(((age / MS_PER_MINUTE).floor().max(0.0) as u64, published.to_owned())))
}

/// When `version` was published, if the packument says and the time parses.
fn published_at(view: &View<'_>, version: &str) -> Result<Option<f64>, String> {
    match view.time(version)? {
        Some(published) => parse_time(published),
        None => Ok(None),
    }
}

/// The `publisherChange` finding of one version: the newest earlier release that had provenance.
fn publisher_hit(
    view: &View<'_>,
    version: &str,
    published_ms: Option<f64>,
    now: f64,
) -> Result<Option<String>, String> {
    if published_ms.is_some_and(|published_ms| now - published_ms > IGNORE_AFTER_MINUTES * MS_PER_MINUTE) {
        return Ok(None);
    }

    if has_provenance(view.entry(version))? {
        return Ok(None);
    }

    Ok(prior_with_provenance(view, version)?.map(str::to_owned))
}

/// The policies over the versions of one name, and the places of the versions the packument lists with a publish time;
/// a name the registry does not know turns up nothing.
fn evaluate(
    view: Option<&View<'_>>,
    group: &Group<'_>,
    now: f64,
    policies: Policies<'_>,
) -> Result<(Vec<Hit>, Vec<usize>), String> {
    let Some(view) = view else { return Ok((Vec::new(), Vec::new())) };
    let mut hits = Vec::new();
    let mut judged = Vec::new();

    for (index, version) in &group.versions {
        let first_seen = match policies.first_seen {
            Some(policy) => first_seen_hit(view, group.name, version, now, policy)?,
            None => None,
        };
        let published_ms = published_at(view, version)?;
        let publisher = if policies.publisher { publisher_hit(view, version, published_ms, now)? } else { None };

        if view.entry(version).is_some() && published_ms.is_some() {
            judged.push(*index);
        }

        if first_seen.is_some() || publisher.is_some() {
            hits.push(Hit { index: *index, first_seen, publisher, published_ms });
        }
    }

    Ok((hits, judged))
}

type Found = Result<((Vec<Hit>, Vec<usize>), Vec<CacheAction>), Failure>;

/// Reads every group's packument on `workers` threads. The first group in lockfile order that fails decides the
/// reason, as `mapWithConcurrency` rejects with it; unless `keep_going`, the threads stop taking new names once one has
/// failed (Node's workers go on, so its cache ends up with every packument that could be read).
fn read_all(
    registry: &Packuments,
    groups: &[Group<'_>],
    now: f64,
    policies: Policies<'_>,
    workers: usize,
    keep_going: bool,
) -> Vec<Found> {
    let slots: Mutex<Vec<Option<Found>>> = Mutex::new(groups.iter().map(|_| None).collect());
    let cursor = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);

    thread::scope(|scope| {
        for _ in 0..workers.clamp(1, groups.len().max(1)) {
            scope.spawn(|| {
                while !failed.load(Ordering::Relaxed) {
                    let index = cursor.fetch_add(1, Ordering::Relaxed);
                    let Some(group) = groups.get(index) else { break };
                    let found =
                        registry.lookup(group.name, |view| evaluate(view, group, now, policies)).map_err(|miss| {
                            match miss {
                                Miss::Request(error) => Failure::Registry {
                                    name: group.name.to_owned(),
                                    error,
                                    several: false,
                                    cache: Vec::new(),
                                },
                                Miss::Unread(reason) => Failure::Other(reason),
                            }
                        });

                    if found.is_err() && !keep_going {
                        failed.store(true, Ordering::Relaxed);
                    }

                    match slots.lock() {
                        Ok(mut slots) => slots[index] = Some(found),
                        Err(poisoned) => poisoned.into_inner()[index] = Some(found),
                    }
                }
            });
        }
    });

    let slots = match slots.into_inner() {
        Ok(slots) => slots,
        Err(poisoned) => poisoned.into_inner(),
    };

    slots
        .into_iter()
        .map(|slot| slot.unwrap_or_else(|| Err(Failure::Other("a package was not read".to_owned()))))
        .collect()
}

/// The names and versions the registry is asked about, or the reason for a hand-off: one that is not in the plain form
/// the cache and the request URL write alike.
fn groups<'a>(locked: &[Package<'a>]) -> Result<Vec<Group<'a>>, String> {
    let mut groups: Vec<Group<'a>> = Vec::new();
    let mut places: HashMap<&str, usize> = HashMap::new();

    for (index, entry) in locked.iter().enumerate() {
        if !is_plain_name(entry.name) {
            return Err(format!("the package name {:?} is not in the plain form", entry.name));
        }

        if !is_plain_version(entry.version) {
            return Err(format!("the version {:?} of {} is not strict semver", entry.version, entry.name));
        }

        match places.get(entry.name) {
            Some(&at) => groups[at].versions.push((index, entry.version)),
            None => {
                places.insert(entry.name, groups.len());
                groups.push(Group { name: entry.name, versions: vec![(index, entry.version)] });
            }
        }
    }

    Ok(groups)
}

/// Removes the `publisherChange` finding of a version published more than `ignoreAfter` before `now`.
fn drop_expired_publisher_hits(hits: &mut [Hit], now: f64) {
    for hit in hits {
        if hit.published_ms.is_some_and(|published_ms| now - published_ms > IGNORE_AFTER_MINUTES * MS_PER_MINUTE) {
            hit.publisher = None;
        }
    }
}

/// `Date.now()`.
fn clock() -> Result<f64, String> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| "the clock is before 1970".to_owned())?.as_millis()
        as f64)
}

/// Asks the registry about every locked package and evaluates both policies, or says why Node has to.
pub(crate) fn verify(
    cwd: &std::path::Path,
    locked: &[Package<'_>],
    first_seen: Option<&FirstSeen>,
) -> Result<Verdict, String> {
    let registry = Packuments::new(cwd.to_path_buf(), FETCH_TIMEOUT)?;

    verify_with(&registry, locked, Policies { first_seen, publisher: true }, WORKERS, false).map_err(Failure::reason)
}

/// The results of one pass, folded into `hits`, `judged` and `cache`, or the failure of the first group that failed.
fn fold(
    found: Vec<Found>,
    hits: &mut Vec<Hit>,
    judged: &mut Vec<usize>,
    cache: &mut Vec<CacheAction>,
) -> Result<(), Failure> {
    let mut failures = Vec::new();

    for found in found {
        match found {
            Ok(((found, versions), changes)) => {
                hits.extend(found);
                judged.extend(versions);
                cache.extend(changes);
            }
            Err(failure) => failures.push(failure),
        }
    }

    let several = failures.len() > 1;

    match failures.into_iter().next() {
        None => Ok(()),
        Some(Failure::Registry { name, error, .. }) => {
            Err(Failure::Registry { name, error, several, cache: std::mem::take(cache) })
        }
        Some(other) => Err(other),
    }
}

/// Asks `registry` about every locked package on `workers` threads (the answers and their order do not depend on how many)
/// and evaluates the policies that run. With `keep_going` a failed request does not stop the others (see [`read_all`]).
pub(crate) fn verify_with(
    registry: &Packuments,
    locked: &[Package<'_>],
    policies: Policies<'_>,
    workers: usize,
    keep_going: bool,
) -> Result<Verdict, Failure> {
    let first_seen = policies.first_seen;
    let groups = groups(locked)?;
    // Node reads the clock once per policy, before that policy's first request.
    let now = clock()?;
    let mut hits: Vec<Hit> = Vec::new();
    let mut judged = Vec::new();
    let mut cache = Vec::new();

    // `firstSeen` skips an excluded version before it asks for the packument, so a package whose versions are all excluded
    // is first fetched by the `publisherChange` pass, which reads the clock again once the first pass is over.
    let (first_pass, second_pass): (Vec<_>, Vec<_>) = match first_seen {
        Some(policy) => groups.into_iter().partition(|group| {
            group.versions.iter().any(|(_, version)| !is_excluded(group.name, version, &policy.exclude))
        }),
        None => (groups, Vec::new()),
    };

    fold(read_all(registry, &first_pass, now, policies, workers, keep_going), &mut hits, &mut judged, &mut cache)?;

    // Without `publisherChange` nothing asks for a package whose versions `firstSeen` all excludes.
    if first_seen.is_some() && policies.publisher {
        let later = clock()?;

        drop_expired_publisher_hits(&mut hits, later);

        fold(
            read_all(registry, &second_pass, later, policies, workers, keep_going),
            &mut hits,
            &mut judged,
            &mut cache,
        )?;
    }

    hits.sort_by_key(|hit| hit.index);
    judged.sort_unstable();

    // With `firstSeen` Node runs two passes, and reads the clock again for `publisherChange` once the first pass has
    // fetched everything: a version that crossed the window meanwhile is no finding. Later can only drop a finding.
    if first_seen.is_some() {
        drop_expired_publisher_hits(&mut hits, clock()?);
    }

    let mut decisions = Vec::new();

    if let Some(policy) = first_seen {
        for hit in &hits {
            let Some((age, published)) = &hit.first_seen else { continue };
            let Package { name, version } = locked[hit.index];

            decisions.push(Decision {
                policy: "firstSeen",
                name: name.to_owned(),
                version: version.to_owned(),
                reason: first_seen_reason(name, version, *age, policy),
                data: vec![
                    (
                        "ageMinutes".to_owned(),
                        Json::Int(i64::try_from(*age).map_err(|_| "the age does not fit".to_owned())?),
                    ),
                    (
                        "minimumMinutes".to_owned(),
                        Json::Int(i64::try_from(policy.minutes).map_err(|_| "the minutes do not fit".to_owned())?),
                    ),
                    ("publishedAt".to_owned(), Json::Str(published.clone())),
                ],
            });
        }
    }

    for hit in &hits {
        let Some(prior) = &hit.publisher else { continue };
        let Package { name, version } = locked[hit.index];

        decisions.push(Decision {
            policy: "publisherChange",
            name: name.to_owned(),
            version: version.to_owned(),
            reason: format!(
                "{name}@{version} dropped the provenance attestation that {name}@{prior} carried \u{2014} publisher trust downgrade."
            ),
            data: vec![("priorVersionWithProvenance".to_owned(), Json::Str(prior.clone()))],
        });
    }

    Ok(Verdict { decisions, cache, judged })
}

/// A decision for the tests of the report.
#[cfg(test)]
pub(crate) fn tests_decision(name: &str, version: &str) -> Decision {
    Decision {
        policy: "publisherChange",
        name: name.to_owned(),
        version: version.to_owned(),
        reason: format!("{name}@{version} dropped"),
        data: vec![("priorVersionWithProvenance".to_owned(), Json::Str("1.0.0".to_owned()))],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_publisher_finding_expires_when_the_window_closes_before_the_second_pass() {
        let window = IGNORE_AFTER_MINUTES * MS_PER_MINUTE;
        let hit = |published_ms| Hit { index: 0, first_seen: None, publisher: Some("1.0.0".to_owned()), published_ms };
        let mut hits = vec![hit(Some(NOW - window + 1_000.0)), hit(Some(NOW - window + 1_000.0)), hit(None)];

        drop_expired_publisher_hits(&mut hits, NOW);

        assert!(hits.iter().all(|hit| hit.publisher.is_some()));

        drop_expired_publisher_hits(&mut hits, NOW + 2_000.0);

        assert!(hits[0].publisher.is_none() && hits[1].publisher.is_none());
        assert!(hits[2].publisher.is_some(), "a version without a publish time is never expired");
    }

    /// `publisher_hit` as `evaluate` calls it: with the publish time the packument gives.
    fn publisher(view: &View<'_>, version: &str) -> Result<Option<String>, String> {
        publisher_hit(view, version, published_at(view, version)?, NOW)
    }

    fn exclude(patterns: &[&str]) -> Vec<String> {
        patterns.iter().map(|pattern| (*pattern).to_owned()).collect()
    }

    #[test]
    fn a_pattern_names_a_package_a_version_or_a_prefix() {
        let patterns = exclude(&["left-pad", "react@18.2.0", "@scope/*", "eslint-*"]);

        assert!(is_excluded("left-pad", "1.0.0", &patterns));
        assert!(is_excluded("react", "18.2.0", &patterns));
        assert!(!is_excluded("react", "18.3.0", &patterns));
        assert!(is_excluded("@scope/pkg", "1.0.0", &patterns));
        assert!(is_excluded("eslint-plugin-x", "1.0.0", &patterns));
        assert!(!is_excluded("eslint", "1.0.0", &patterns));
        assert!(!is_excluded("left-pad-2", "1.0.0", &patterns));
    }

    #[test]
    fn only_plain_names_are_asked_for() {
        for name in ["left-pad", "@scope/pkg", "a.b_c~d", "UPPER", "a@b"] {
            assert!(is_plain_name(name), "{name}");
        }

        for name in ["", ".hidden", "..", "a/b/c", "a b", "caf\u{e9}", "a%2fb", "a:b", "constructor", "a\\b", "a?b"] {
            assert!(!is_plain_name(name), "{name}");
        }
    }

    /// 2023-11-14T22:13:20.000Z.
    const NOW: f64 = 1_700_000_000_000.0;

    fn packument(text: &str) -> crate::keys_refresh::Js {
        serde_json::from_str(text).unwrap()
    }

    fn policy(minutes: u64, patterns: &[&str]) -> FirstSeen {
        FirstSeen { minutes, exclude: exclude(patterns), is_default: false, exclude_written: true }
    }

    #[test]
    fn a_version_inside_the_cooldown_is_found_with_its_age() {
        let js = packument(
            r#"{"name":"p","versions":{"1.0.0":{},"2.0.0":{}},"time":{"1.0.0":"2023-11-14T20:13:20.000Z","2.0.0":"2023-11-14T22:03:20.000Z"}}"#,
        );
        let view = View::new(&js).unwrap();
        let found = |version: &str, policy: &FirstSeen| first_seen_hit(&view, "p", version, NOW, policy).unwrap();

        assert_eq!(found("2.0.0", &policy(60, &[])), Some((10, "2023-11-14T22:03:20.000Z".to_owned())));
        // Two hours old is outside a one hour cooldown, and exactly at the limit counts as old enough.
        assert_eq!(found("1.0.0", &policy(60, &[])), None);
        assert_eq!(found("1.0.0", &policy(120, &[])), None);
        assert_eq!(found("1.0.0", &policy(121, &[])).map(|(age, _)| age), Some(120));
        // An excluded version, a version with no time, and one the packument does not list.
        assert_eq!(found("2.0.0", &policy(60, &["p"])), None);
        assert_eq!(found("3.0.0", &policy(60, &[])), None);
    }

    #[test]
    fn a_default_cooldown_says_so_in_its_reason_and_a_configured_one_does_not() {
        assert_eq!(
            first_seen_reason("p", "1.0.0", 30, &FirstSeen::standard()),
            "p@1.0.0 was published 30 min ago \u{2014} below the 1440 min firstSeen cooldown (the default; set security.policies.firstSeen.minutes to change it, 0 turns it off)."
        );
        assert_eq!(
            first_seen_reason("p", "1.0.0", 30, &policy(2880, &[])),
            "p@1.0.0 was published 30 min ago \u{2014} below the 2880 min firstSeen cooldown."
        );
        assert_eq!(FirstSeen::standard().minutes, 1440);
        assert!(FirstSeen::standard().exclude.is_empty());
    }

    #[test]
    fn a_version_published_after_the_clock_is_zero_minutes_old() {
        let js = packument(r#"{"name":"p","versions":{"1.0.0":{}},"time":{"1.0.0":"2099-01-01T00:00:00.000Z"}}"#);
        let view = View::new(&js).unwrap();

        assert_eq!(first_seen_hit(&view, "p", "1.0.0", NOW, &policy(60, &[])).unwrap().map(|(age, _)| age), Some(0));
    }

    #[test]
    fn a_time_in_a_form_this_does_not_parse_is_node_s() {
        let js = packument(r#"{"name":"p","versions":{"1.0.0":{}},"time":{"1.0.0":"yesterday"}}"#);
        let view = View::new(&js).unwrap();

        assert!(first_seen_hit(&view, "p", "1.0.0", NOW, &policy(60, &[])).is_err());
        assert!(publisher(&view, "1.0.0").is_err());
    }

    #[test]
    fn a_version_that_lost_its_provenance_names_the_newest_earlier_stable_release_that_had_it() {
        let signed = r#"{"dist":{"attestations":{"provenance":{}}}}"#;
        let js = packument(&format!(
            r#"{{"name":"p","versions":{{"1.0.0":{signed},"1.1.0":{signed},"1.2.0-rc.1":{signed},"2.0.0":{{}},"2.1.0":{signed}}},"time":{{"2.0.0":"2023-11-14T20:13:20.000Z"}}}}"#
        ));
        let view = View::new(&js).unwrap();

        assert_eq!(publisher(&view, "2.0.0").unwrap(), Some("1.1.0".to_owned()));
        // Signed itself, or the oldest release: nothing earlier to have lost it from.
        assert_eq!(publisher(&view, "1.1.0").unwrap(), None);
        assert_eq!(publisher(&view, "1.0.0").unwrap(), None);
    }

    #[test]
    fn a_version_older_than_the_window_is_not_checked_and_one_without_a_time_is() {
        let signed = r#"{"dist":{"attestations":{"provenance":{}}}}"#;
        let js = packument(&format!(
            r#"{{"name":"p","versions":{{"1.0.0":{signed},"2.0.0":{{}},"3.0.0":{{}}}},"time":{{"2.0.0":"2023-10-01T00:00:00.000Z"}}}}"#
        ));
        let view = View::new(&js).unwrap();

        assert_eq!(publisher(&view, "2.0.0").unwrap(), None);
        assert_eq!(publisher(&view, "3.0.0").unwrap(), Some("1.0.0".to_owned()));
    }

    #[test]
    fn a_name_the_registry_does_not_know_turns_up_nothing() {
        let group = Group { name: "p", versions: vec![(0, "1.0.0")] };

        let policies = Policies { first_seen: Some(&policy(60, &[])), publisher: true };
        let (hits, judged) = evaluate(None, &group, NOW, policies).unwrap();

        assert!(hits.is_empty() && judged.is_empty());
    }

    #[test]
    fn a_decision_reads_like_the_ones_node_builds() {
        let decision = Decision {
            policy: "publisherChange",
            name: "p".to_owned(),
            version: "2.0.0".to_owned(),
            reason: "p@2.0.0 dropped".to_owned(),
            data: vec![("priorVersionWithProvenance".to_owned(), Json::Str("1.0.0".to_owned()))],
        };

        assert_eq!(decision.line(), "  [publisherChange] p@2.0.0 dropped");
        assert_eq!(
            crate::json::stringify(&decision.json(), ""),
            r#"{"data":{"priorVersionWithProvenance":"1.0.0"},"packageName":"p","policy":"publisherChange","reason":"p@2.0.0 dropped","severity":"block","version":"2.0.0"}"#
        );
    }
}
