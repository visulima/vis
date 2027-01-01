//! The upgrade notice (`startUpgradeCheck` and `showUpgradeNotice` of `src/util/upgrade-check.ts`) and the refresh of the
//! cache it prints from.
//!
//! The notice comes from `upgrade-check.json`, whatever its age: a newer version that it names and that was not announced
//! in the last day is printed, and the file is written with the time. A cache that is a day old (or missing) is refreshed
//! **after** the prompt is back, by a copy of this binary that the run starts and does not wait for (see [`refresh`]):
//! the prompt never waits for the network, and the notice of a version that turns up in the refresh is shown by the
//! next run (Node overlaps the query with the command and shows it at the end of the same run).

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use super::semver::greater;
use super::state::{self, Json, Object, Read};
use super::style::{bold, cyan, dim, green, yellow};

const FILE: &str = "upgrade-check.json";
/// `CHECK_INTERVAL_MS` and `NOTICE_INTERVAL_MS` of `src/util/upgrade-check.ts`.
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// The package the registry is asked about.
const PACKAGE: &str = "@visulima/vis";
const REGISTRY: &str = "https://registry.npmjs.org";

/// How long the refresh may wait for the registry, the connection and the body together. Node's own limit is 500 ms
/// because its caller waits; this one runs beside a shell prompt, so a slow link gets a few seconds, and no more.
const QUERY_LIMIT: Duration = Duration::from_millis(2500);
/// The seconds after which the refresh process is ended by the system whatever it is doing (an alarm signal): the
/// request has its own limit, this one covers everything else (a stalled name lookup, a full disk).
const HARD_LIMIT_SECONDS: u32 = 6;

/// The name of the refresh process's command, handled before anything else in `main`.
pub(crate) const REFRESH_COMMAND: &str = "__upgrade-refresh";

/// The registry a test points the refresh at (the base URL, no trailing slash); nobody else sets it.
const TEST_REGISTRY: &str = "VIS_PARITY_UPGRADE_REGISTRY";

/// What the upgrade step decided.
pub(super) enum Decision {
    /// Nothing to print, nothing to write, nothing to ask.
    Quiet,
    /// The text for standard error and the new text of the cache (when a notice is shown), and whether the cache is old
    /// enough to be refreshed.
    Act { notice: Option<(String, String)>, refresh: bool },
    /// A cache this code does not reproduce, or something it cannot do (a proxy, no version): Node runs the step.
    NeedsNode,
}

/// What the step looks at besides the cache file.
pub(super) struct Inputs<'a> {
    pub now: i64,
    /// `VIS_VERSION`.
    pub version: Option<&'a str>,
    /// The environment leads `fetch` and this client to the same server (`node_fetch::network_environment_is_plain`).
    pub network_is_plain: bool,
    /// `TERM` is `linux`: Node draws the arrow as `->` there.
    pub ascii_arrow: bool,
}

/// `startUpgradeCheck` followed by the callback it returns, for a run that got through `shouldCheck`.
pub(super) fn decide(directory: &Path, inputs: &Inputs<'_>) -> Decision {
    let Some(version) = inputs.version else { return Decision::NeedsNode };
    let cache = match state::read(directory, FILE) {
        Read::Missing => None,
        Read::Object(object) => match fields(&object) {
            Some(fields) => Some((object, fields)),
            None => return Decision::NeedsNode,
        },
        Read::Odd => return Decision::NeedsNode,
    };
    let stale = cache.as_ref().is_none_or(|(_, fields)| inputs.now - fields.last_query_at >= DAY_MS);

    // The refresh asks a registry the way `fetch` does only when nothing in the environment changes how it would.
    if stale && !inputs.network_is_plain {
        return Decision::NeedsNode;
    }

    let Some((mut object, fields)) = cache else { return Decision::Act { notice: None, refresh: true } };
    let notice = match notice(&fields, version, inputs) {
        Some(Some(text)) => {
            object.set("lastNoticeAt", Json::Int(inputs.now));

            Some((text, object.to_text()))
        }
        Some(None) => None,
        None => return Decision::NeedsNode,
    };

    if notice.is_none() && !stale {
        return Decision::Quiet;
    }

    Decision::Act { notice, refresh: stale }
}

struct Fields {
    last_notice_at: i64,
    last_query_at: i64,
    latest_version: String,
}

/// The three fields Node writes. A file with another shape is not one of its own.
fn fields(object: &Object) -> Option<Fields> {
    let Some(Json::Str(latest)) = object.get("latestVersion") else { return None };

    Some(Fields {
        last_notice_at: object.int("lastNoticeAt")?,
        last_query_at: object.int("lastQueryAt")?,
        latest_version: latest.clone(),
    })
}

/// `showUpgradeNotice`: the text of the notice when the cache names a version that is newer than the one in use and was
/// not announced in the last day (`Some(Some(text))`), `Some(None)` when there is nothing to say, and `None` when the
/// versions are not ones this code compares.
fn notice(fields: &Fields, current: &str, inputs: &Inputs<'_>) -> Option<Option<String>> {
    // Equal strings are never newer.
    if fields.latest_version == current || !greater(&fields.latest_version, current)? {
        return Some(None);
    }

    // Rate limit: once per 24 hours.
    if inputs.now - fields.last_notice_at < DAY_MS {
        return Some(None);
    }

    let arrow = if inputs.ascii_arrow { "->" } else { "→" };

    Some(Some(format!(
        "\n{} {} {} {}{} {}\n",
        dim("vis update available:"),
        yellow(current),
        dim(arrow),
        green(&bold(&fields.latest_version)),
        dim(", run"),
        cyan("vis upgrade"),
    )))
}

/// Starts the refresh: a copy of this binary, in a process group of its own, with nothing open, that nobody waits for.
/// It ends itself within [`HARD_LIMIT_SECONDS`].
pub(super) fn refresh() {
    let Ok(program) = std::env::current_exe() else { return };
    let mut command = Command::new(program);

    {
        use std::os::unix::process::CommandExt;

        command.process_group(0);
    }

    // The child is dropped without being waited for: this process ends at once, and the child becomes the system's.
    let _ = command.arg(REFRESH_COMMAND).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// The refresh itself (`vis __upgrade-refresh`): asks the registry for the latest version and writes the cache the way
/// Node's step does for a process that waits for the query: the answer, or, when there is none, the record that the query
/// was made, so that the next day and not the next run asks again.
pub(crate) fn run_refresh() -> ! {
    // SAFETY: the default action of the alarm signal (it ends the process) is put back and the signal unblocked, in case the
    // shell that started the run left either inherited; then `alarm` arms the timer.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();

        libc::signal(libc::SIGALRM, libc::SIG_DFL);
        libc::sigemptyset(&raw mut set);
        libc::sigaddset(&raw mut set, libc::SIGALRM);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &raw const set, std::ptr::null_mut());
        libc::alarm(HARD_LIMIT_SECONDS);
    }

    let (Some(directory), Some(version)) =
        (super::state_dir(), std::env::var("VIS_VERSION").ok().filter(|v| !v.is_empty()))
    else {
        std::process::exit(0);
    };
    let Some(started) = super::now_ms() else { std::process::exit(0) };
    let answer = latest_version();
    // Read after the query: the run that started this process has written `lastNoticeAt` by now, and a newer run may have too.
    let current = match state::read(&directory, FILE) {
        Read::Object(object) => fields(&object),
        _ => None,
    };
    let last_notice_at = current.as_ref().map_or(0, |fields| fields.last_notice_at);
    let latest = answer.unwrap_or_else(|| current.map_or(version, |fields| fields.latest_version));
    let text = Object::from_entries([
        ("lastNoticeAt", Json::Int(last_notice_at)),
        ("lastQueryAt", Json::Int(started)),
        ("latestVersion", Json::Str(latest)),
    ])
    .to_text();

    state::write(&directory, FILE, &text);

    std::process::exit(0)
}

/// `fetchLatestVersion`: `GET <registry>/@visulima/vis/latest`, the `version` of the answer; `None` for any failure.
fn latest_version() -> Option<String> {
    use crate::http::node_fetch::fetch_config;
    use crate::http::{HttpClient, HttpConfig};

    let base = std::env::var(TEST_REGISTRY).ok().filter(|base| !base.is_empty()).unwrap_or_else(|| REGISTRY.to_owned());
    let client = HttpClient::new(HttpConfig {
        follow_redirects: true,
        ..fetch_config(HttpConfig::from_env(QUERY_LIMIT, QUERY_LIMIT), QUERY_LIMIT)
    });
    let response = client.get(&format!("{base}/{PACKAGE}/latest"), &[("accept", "application/json")]).ok()?;

    match response.json().ok()?.get("version")? {
        serde_json::Value::String(version) if !version.is_empty() => Some(version.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::notices::scratch;

    const NOW: i64 = 1_800_000_000_000;
    const MINUTE: i64 = 60_000;

    fn inputs(version: Option<&str>) -> Inputs<'_> {
        Inputs { now: NOW, version, network_is_plain: true, ascii_arrow: false }
    }

    fn write(dir: &Path, latest: &str, queried: i64, noticed: i64) {
        std::fs::write(
            dir.join(FILE),
            format!(r#"{{"lastNoticeAt":{noticed},"lastQueryAt":{queried},"latestVersion":"{latest}"}}"#),
        )
        .unwrap();
    }

    fn acted(decision: Decision) -> (Option<(String, String)>, bool) {
        match decision {
            Decision::Act { notice, refresh } => (notice, refresh),
            Decision::Quiet => (None, false),
            Decision::NeedsNode => panic!("needs node"),
        }
    }

    #[test]
    fn a_fresh_cache_that_names_nothing_newer_is_quiet() {
        let dir = scratch("up-fresh");

        write(&dir, "1.2.3", NOW - MINUTE, 0);
        assert!(matches!(decide(&dir, &inputs(Some("1.2.3"))), Decision::Quiet));
        // Older than the one in use, or a prerelease of the one after it.
        write(&dir, "6.8.0", NOW - MINUTE, 0);
        assert!(matches!(decide(&dir, &inputs(Some("8.0.0-next.15"))), Decision::Quiet));
    }

    #[test]
    fn a_newer_version_is_announced_once_a_day_with_the_bytes_node_writes() {
        let dir = scratch("up-notice");

        write(&dir, "6.8.0", NOW - MINUTE, 0);

        let (notice, refresh) = acted(decide(&dir, &inputs(Some("1.0.0"))));
        let (text, file) = notice.unwrap();

        assert!(!refresh);
        assert_eq!(
            text,
            "\n\u{1b}[2mvis update available:\u{1b}[22m \u{1b}[33m1.0.0\u{1b}[39m \u{1b}[2m→\u{1b}[22m \u{1b}[32m\u{1b}[1m6.8.0\u{1b}[22m\u{1b}[39m\u{1b}[2m, run\u{1b}[22m \u{1b}[36mvis upgrade\u{1b}[39m\n"
        );
        assert_eq!(file, format!(r#"{{"lastNoticeAt":{NOW},"lastQueryAt":{},"latestVersion":"6.8.0"}}"#, NOW - MINUTE));

        // Announced a moment ago, or exactly a day ago.
        write(&dir, "6.8.0", NOW - MINUTE, NOW - MINUTE);
        assert!(matches!(decide(&dir, &inputs(Some("1.0.0"))), Decision::Quiet));
        write(&dir, "6.8.0", NOW - MINUTE, NOW - DAY_MS);
        assert!(acted(decide(&dir, &inputs(Some("1.0.0")))).0.is_some());

        // The terminal of a `linux` console draws `->`.
        let ascii = Inputs { ascii_arrow: true, ..inputs(Some("1.0.0")) };

        assert!(acted(decide(&dir, &ascii)).0.unwrap().0.contains("->"));
    }

    #[test]
    fn a_cache_a_day_old_or_missing_is_refreshed_and_still_announces_what_it_names() {
        let dir = scratch("up-stale");

        // No file: nothing to say, a refresh to make.
        assert_eq!(acted(decide(&dir, &inputs(Some("1.0.0")))), (None, true));

        // Exactly a day old: stale. Just under: fresh.
        write(&dir, "1.0.0", NOW - DAY_MS, NOW);
        assert_eq!(acted(decide(&dir, &inputs(Some("1.0.0")))), (None, true));
        write(&dir, "1.0.0", NOW - DAY_MS + 1, NOW);
        assert!(matches!(decide(&dir, &inputs(Some("1.0.0"))), Decision::Quiet));

        // A stale cache that names a newer version says so (Node prints from what it has when the query is not back).
        write(&dir, "2.0.0", NOW - 2 * DAY_MS, 0);

        let (notice, refresh) = acted(decide(&dir, &inputs(Some("1.0.0"))));

        assert!(refresh && notice.is_some());
    }

    #[test]
    fn a_refresh_that_would_go_through_a_proxy_or_a_cache_of_another_shape_is_node_s() {
        let dir = scratch("up-node");
        let proxied = Inputs { network_is_plain: false, ..inputs(Some("1.0.0")) };

        // No cache, or a stale one, needs the registry; a fresh one does not.
        assert!(matches!(decide(&dir, &proxied), Decision::NeedsNode));
        write(&dir, "1.0.0", NOW - 2 * DAY_MS, 0);
        assert!(matches!(decide(&dir, &proxied), Decision::NeedsNode));
        write(&dir, "1.0.0", NOW - MINUTE, 0);
        assert!(matches!(decide(&dir, &proxied), Decision::Quiet));

        // No version to compare with (a binary that was not told).
        assert!(matches!(decide(&dir, &inputs(None)), Decision::NeedsNode));

        for text in [
            "not json",
            "null",
            r#"{"lastQueryAt":1,"latestVersion":1}"#,
            r#"{"lastNoticeAt":0,"lastQueryAt":"x","latestVersion":"1.0.0"}"#,
            r#"{"lastNoticeAt":0,"lastQueryAt":1}"#,
            r#"{"lastNoticeAt":0,"lastQueryAt":1.5,"latestVersion":"1.0.0"}"#,
        ] {
            std::fs::write(dir.join(FILE), text).unwrap();

            assert!(matches!(decide(&dir, &inputs(Some("1.0.0"))), Decision::NeedsNode), "{text}");
        }

        // A version this code does not compare.
        write(&dir, "banana", NOW - MINUTE, 0);
        assert!(matches!(decide(&dir, &inputs(Some("1.0.0"))), Decision::NeedsNode));
    }

    #[test]
    fn a_timestamp_from_the_future_counts_as_fresh_as_in_node() {
        let dir = scratch("up-future");

        write(&dir, "1.0.0", NOW + 3_600_000, NOW + 3_600_000);

        assert!(matches!(decide(&dir, &inputs(Some("1.0.0"))), Decision::Quiet));
    }
}
