//! What follows a `vis run` that the live view drew on a terminal: the notices Node prints after a command (an upgrade
//! notice, a tip, the sponsor line, the MCP promo) and the state files that rate-limit them.
//!
//! The binary does not print them. It decides from the same state files whether Node would print anything, and when it
//! cannot rule that out it starts the Node CLI's internal entry (`vis __post-command <status> run ...`, `src/bin.ts`),
//! which runs the code of Node's own `afterCommand` and nothing else. The entry is not a command of the CLI: help,
//! completions and the manifest do not list it.
//!
//! **When.** After the terminal is given back, the exit summary is printed, the tasks that were waiting are done and the
//! signal handlers of the run are released (see [`finish`]); never after a signal ended the run (Node's handler exits
//! without the step), a terminal that broke, or a panic. A run that Node answers has its own `afterCommand`.
//!
//! **What it never does.** It does not change the run's exit status: a step that cannot start (no Node, no entry), fails,
//! hangs past [`LIMIT`] or prints a stack is left alone and the process ends with the run's own status. It leaves no
//! process behind: the entry is waited for, killed at the limit and reaped; a SIGINT, SIGTERM, SIGHUP or SIGQUIT that
//! arrives meanwhile ends the entry and then ends this process by that signal, as it ends Node's own process at that
//! point (the shell sees an interrupted command and `vis run build && deploy` does not deploy).
//!
//! **When Node is not started.** Every one of the four is provably silent: see [`silent`]. Anything missing, unreadable
//! or of another shape means "Node would print", and Node is started: the state files are Node's, and the decision only
//! skips a start that would print nothing. (`VIS_CLI_TEST` silences all four in Node, and so in the entry, which ends at
//! once; the binary starts it anyway, so that a test sees the step in the environment the view is answered in.)

use std::env;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{exit, Child, Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::miss;
use crate::vis_config::LiveSettings;

/// How long the entry may take (a registry query of 500 ms and the start of Node are inside it) before it is stopped.
const LIMIT: Duration = Duration::from_millis(3000);

/// How often the wait looks at the entry and at the signal flag.
const POLL: Duration = Duration::from_millis(5);

const DAY_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;
/// `GLOBAL_COOLDOWN_MS` of `src/util/tips.ts`.
const TIP_COOLDOWN_MS: f64 = 5.0 * 60.0 * 1000.0;
/// `CHECK_INTERVAL_MS` and `NOTICE_INTERVAL_MS` of `src/util/upgrade-check.ts`.
const UPGRADE_INTERVAL_MS: f64 = DAY_MS;
/// `SPONSOR_INTERVAL_MS` of `src/util/sponsor.ts` and `MCP_PROMOTE_INTERVAL_MS` of `src/util/mcp-promote.ts`.
const NOTICE_INTERVAL_MS: f64 = 14.0 * DAY_MS;

/// What the run leaves for the step after it.
struct Armed {
    /// `process.argv.slice(2)` of the Node run: `run <target> [flags]`.
    args: Vec<String>,
    /// The literal config says `sponsor: { enabled: false }`.
    sponsor_off: bool,
    /// The literal config says `mcpPromote: { enabled: false }`.
    mcp_promote_off: bool,
}

static ARMED: OnceLock<Armed> = OnceLock::new();

/// Remembers what the step after this terminal run needs. No effect: a run that is handed to Node afterwards never
/// reaches [`finish`].
pub(super) fn arm(args: &[String], live: &LiveSettings) {
    let _ =
        ARMED.set(Armed { args: args.to_vec(), sponsor_off: live.sponsor_off, mcp_promote_off: live.mcp_promote_off });
}

/// Ends the process with `status`, the run's own, after the step that follows a terminal run.
pub(super) fn finish(status: i32) -> ! {
    // A signal that reached the run's tail ended the run as Node's handler does: with nothing after it.
    if let Some(armed) = ARMED.get().filter(|_| miss::signal_counts() == (0, 0)) {
        if !nothing_to_print(armed, status) {
            hand_off(armed, status);
        }
    }

    exit(status)
}

/// Whether the entry would print nothing, from the state files and the environment. `VIS_CLI_TEST` is not looked at: Node
/// prints none of the four with it, and so does the entry, which ends at once; the binary leaves that to it so that
/// the tests of the step (the stub entry of `tests/run_view_pty.rs`) run in the environment the view is answered in.
fn nothing_to_print(armed: &Armed, status: i32) -> bool {
    let (Some(state), Some(now)) = (state_dir(), now_ms()) else { return false };
    let facts =
        Facts { success: status == 0, now, state: &state, version: version(), get: &|name| env::var(name).ok() };

    silent(&facts, armed)
}

/// Where Node keeps the rate-limit files: `~/.vis/state`, with `os.homedir()` taken from `HOME`. `None` for no or an
/// empty `HOME` (Node would ask the password database, which is not looked at here).
fn state_dir() -> Option<PathBuf> {
    let home = env::var_os("HOME").filter(|home| !home.is_empty())?;

    Some(Path::new(&home).join(".vis").join("state"))
}

fn now_ms() -> Option<f64> {
    Some(SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_millis() as f64)
}

/// The `@visulima/vis` version of the process, when the launcher or the install told it (a binary run on its own has
/// the crate's version, which is not what Node's `getPackageVersion` reads).
fn version() -> Option<String> {
    env::var("VIS_VERSION").ok().filter(|version| !version.is_empty())
}

/// Everything [`silent`] looks at, so that a test can give it a state directory and a clock.
struct Facts<'a> {
    success: bool,
    now: f64,
    state: &'a Path,
    version: Option<String>,
    get: &'a dyn Fn(&str) -> Option<String>,
}

fn env_is_one(facts: &Facts<'_>, name: &str) -> bool {
    (facts.get)(name).is_some_and(|value| value == "1")
}

/// A state file as Node reads it: a JSON object. Anything else is a file Node treats as missing or corrupt.
fn read_state(directory: &Path, name: &str) -> Option<serde_json::Map<String, Value>> {
    let bytes = std::fs::read(directory.join(name)).ok()?;

    match serde_json::from_slice::<Value>(&bytes).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

/// A number field. JavaScript would also take a numeric string or a boolean in an arithmetic expression; those are
/// files nobody writes, and "not a number" sends the run to Node, which reads them as it always did.
fn number(map: &serde_json::Map<String, Value>, key: &str) -> Option<f64> {
    map.get(key)?.as_f64().filter(|value| value.is_finite())
}

/// Whether Node prints none of its four notices after a run that ended with `facts.success` (outside CI, on a
/// terminal, for a `run` with no `--silent`, `-s` or `--json`, which the binary does not take). `true` only when every
/// one of them is ruled out; whatever cannot be read is not ruled out.
fn silent(facts: &Facts<'_>, armed: &Armed) -> bool {
    upgrade_is_silent(facts)
        && tip_is_silent(facts)
        && sponsor_is_silent(facts, armed)
        && mcp_promote_is_silent(facts, armed)
}

/// `shouldCheck` and `showUpgradeNotice` of `src/util/upgrade-check.ts`. A cache older than a day (or none) means a
/// registry query, which only Node makes.
fn upgrade_is_silent(facts: &Facts<'_>) -> bool {
    if env_is_one(facts, "VIS_NO_UPDATE_CHECK") {
        return true;
    }

    let Some(cache) = read_state(facts.state, "upgrade-check.json") else { return false };
    let Some(queried) = number(&cache, "lastQueryAt") else { return false };

    // `now - lastQueryAt < 24 h` (a cache from the future is fresh).
    if facts.now - queried >= UPGRADE_INTERVAL_MS {
        return false;
    }

    let (Some(latest), Some(current)) = (cache.get("latestVersion").and_then(Value::as_str), facts.version.as_deref())
    else {
        return false;
    };

    if latest == current {
        return true;
    }

    match greater(latest, current) {
        Some(false) => true,
        Some(true) => number(&cache, "lastNoticeAt").is_some_and(|noticed| facts.now - noticed < UPGRADE_INTERVAL_MS),
        None => false,
    }
}

/// `showTip`: every tip that matches `run` needs a successful run, and a tip shown less than five minutes ago rules
/// out the next one. The tips themselves are random, so nothing else rules one out.
fn tip_is_silent(facts: &Facts<'_>) -> bool {
    if !facts.success {
        return true;
    }

    let Some(state) = read_state(facts.state, "tips.json") else { return false };

    // Node resets a file whose `perTip` is not an object (`readState` of `tips.ts`), which then shows a tip.
    matches!(state.get("perTip"), Some(Value::Object(_)))
        && number(&state, "lastGlobal").is_some_and(|last| facts.now - last < TIP_COOLDOWN_MS)
}

/// `showSponsorNotice`.
fn sponsor_is_silent(facts: &Facts<'_>, armed: &Armed) -> bool {
    if !facts.success || env_is_one(facts, "VIS_NO_SPONSOR") || armed.sponsor_off {
        return true;
    }

    read_state(facts.state, "sponsor.json")
        .and_then(|state| number(&state, "lastShown"))
        .is_some_and(|shown| facts.now - shown < NOTICE_INTERVAL_MS)
}

/// `showMcpPromote`. With no AI CLI installed (or all set up) Node writes no state, so a person without one is never
/// ruled out by the state file: Node looks, and prints nothing.
fn mcp_promote_is_silent(facts: &Facts<'_>, armed: &Armed) -> bool {
    if !facts.success || env_is_one(facts, "VIS_NO_MCP_PROMOTE") || armed.mcp_promote_off {
        return true;
    }

    read_state(facts.state, "mcp-promote.json")
        .and_then(|state| number(&state, "lastShown"))
        .is_some_and(|shown| facts.now - shown < NOTICE_INTERVAL_MS)
}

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
fn greater(a: &str, b: &str) -> Option<bool> {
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

/// The first SIGINT, SIGTERM, SIGHUP or SIGQUIT that arrived while the entry runs, 0 before any.
static SIGNALLED: AtomicI32 = AtomicI32::new(0);

extern "C" fn note_signal(signal: libc::c_int) {
    let _ = SIGNALLED.compare_exchange(0, signal, Ordering::SeqCst, Ordering::SeqCst);
}

const SIGNALS: [libc::c_int; 4] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT];

/// Takes the four signals (a flag is all the handler does) and leaves one that was ignored on purpose (`nohup`, a
/// shell running a job in the background) ignored. Without `SA_RESTART`, so that a wait that a signal interrupts ends.
fn catch_signals() {
    for signal in SIGNALS {
        // SAFETY: a zeroed `sigaction` with an empty mask is valid; the handler only stores to an atomic.
        unsafe {
            let mut previous: libc::sigaction = std::mem::zeroed();

            if libc::sigaction(signal, std::ptr::null(), &raw mut previous) == 0
                && previous.sa_sigaction == libc::SIG_IGN
            {
                continue;
            }

            let mut action: libc::sigaction = std::mem::zeroed();

            action.sa_sigaction = note_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
            libc::sigemptyset(&raw mut action.sa_mask);
            libc::sigaction(signal, &raw const action, std::ptr::null_mut());
        }
    }
}

/// Starts the entry: `<node> <entry> __post-command <status> <the run's arguments>`, with no input, in this process's
/// group (a terminal's Ctrl-C reaches it too).
fn spawn(armed: &Armed, status: i32) -> Option<Child> {
    start(&crate::process::node_program(), env::var_os("VIS_FALLBACK_ENTRY")?, armed, status)
}

fn start(node: &OsStr, entry: OsString, armed: &Armed, status: i32) -> Option<Child> {
    if entry.is_empty() {
        return None;
    }

    let mut command = Command::new(node);

    command
        .arg(entry)
        .arg("__post-command")
        .arg(status.to_string())
        .args(armed.args.iter().map(OsString::from))
        .stdin(Stdio::null());

    command.spawn().ok()
}

/// Stops the entry for good: killed, and reaped so that nothing is left behind.
fn put_down(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Runs the entry to its end (or to [`LIMIT`], or to a signal) and returns; a signal ends the process.
fn hand_off(armed: &Armed, status: i32) {
    if !(0..=255).contains(&status) {
        return;
    }

    catch_signals();

    // A signal before the start: nothing was begun that has to be undone.
    let Some(mut child) = (SIGNALLED.load(Ordering::SeqCst) == 0).then(|| spawn(armed, status)).flatten() else {
        end_on_signal();

        return;
    };
    let deadline = Instant::now() + LIMIT;

    while let Ok(None) = child.try_wait() {
        if SIGNALLED.load(Ordering::SeqCst) != 0 || Instant::now() >= deadline {
            put_down(&mut child);

            break;
        }

        std::thread::sleep(POLL);
    }

    end_on_signal();
}

/// Ends the process by the signal that arrived during the step, by its default action; returns when none did.
fn end_on_signal() {
    let signal = SIGNALLED.load(Ordering::SeqCst);

    if signal == 0 {
        return;
    }

    // SAFETY: the default action back, the signal unblocked, then the signal itself: the process ends as if it had
    // never handled it.
    unsafe {
        libc::signal(signal, libc::SIG_DFL);

        let mut set: libc::sigset_t = std::mem::zeroed();

        libc::sigemptyset(&raw mut set);
        libc::sigaddset(&raw mut set, signal);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &raw const set, std::ptr::null_mut());
        libc::raise(signal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("vis-post-command-{}-{name}", std::process::id()));

        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        dir
    }

    const NOW: f64 = 1_800_000_000_000.0;

    fn armed() -> Armed {
        Armed { args: vec!["run".into(), "build".into()], sponsor_off: false, mcp_promote_off: false }
    }

    fn quiet(state: &Path, success: bool, variables: &[(&str, &str)]) -> bool {
        let variables: Vec<(String, String)> =
            variables.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect();
        let get = move |name: &str| variables.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone());
        let facts = Facts { success, now: NOW, state, version: Some("1.2.3".to_owned()), get: &get };

        silent(&facts, &armed())
    }

    /// The state files with each one's age in milliseconds: tips, sponsor, promo, upgrade check.
    fn state_with(name: &str, tips: f64, sponsor: f64, promo: f64, upgrade: f64) -> PathBuf {
        let dir = scratch(name);

        std::fs::write(dir.join("tips.json"), format!(r#"{{"lastGlobal":{},"perTip":{{}}}}"#, NOW - tips)).unwrap();
        std::fs::write(dir.join("sponsor.json"), format!(r#"{{"lastShown":{}}}"#, NOW - sponsor)).unwrap();
        std::fs::write(dir.join("mcp-promote.json"), format!(r#"{{"lastShown":{}}}"#, NOW - promo)).unwrap();
        std::fs::write(
            dir.join("upgrade-check.json"),
            format!(r#"{{"lastNoticeAt":{0},"lastQueryAt":{0},"latestVersion":"1.2.3"}}"#, NOW - upgrade),
        )
        .unwrap();

        dir
    }

    const MINUTE: f64 = 60_000.0;

    #[test]
    fn a_person_who_was_shown_everything_a_moment_ago_gets_nothing_and_no_node() {
        let dir = state_with("all-fresh", MINUTE, MINUTE, MINUTE, MINUTE);

        assert!(quiet(&dir, true, &[]));
        assert!(quiet(&dir, false, &[]));
    }

    #[test]
    fn a_tip_is_due_after_five_minutes_and_a_failed_run_has_none() {
        let dir = state_with("tip-due", 6.0 * MINUTE, MINUTE, MINUTE, MINUTE);

        assert!(!quiet(&dir, true, &[]));
        // No tip matches a run that failed, and the rest is still within its limits.
        assert!(quiet(&dir, false, &[]));
        assert!(quiet(&state_with("tip-edge", 5.0 * MINUTE - 1.0, MINUTE, MINUTE, MINUTE), true, &[]));
        assert!(!quiet(&state_with("tip-edge-over", 5.0 * MINUTE, MINUTE, MINUTE, MINUTE), true, &[]));
    }

    #[test]
    fn the_sponsor_line_and_the_promo_are_due_after_fourteen_days() {
        let inside = 14.0 * DAY_MS - 1000.0;
        let outside = 14.0 * DAY_MS;

        assert!(quiet(&state_with("sponsor-inside", MINUTE, inside, inside, MINUTE), true, &[]));
        assert!(!quiet(&state_with("sponsor-outside", MINUTE, outside, MINUTE, MINUTE), true, &[]));
        assert!(!quiet(&state_with("promo-outside", MINUTE, MINUTE, outside, MINUTE), true, &[]));
        // The environment switches them off, and a run that failed shows neither.
        assert!(quiet(&state_with("sponsor-env", MINUTE, outside, MINUTE, MINUTE), true, &[("VIS_NO_SPONSOR", "1")]));
        assert!(quiet(&state_with("promo-env", MINUTE, MINUTE, outside, MINUTE), true, &[("VIS_NO_MCP_PROMOTE", "1")]));
        assert!(quiet(&state_with("failed", MINUTE, outside, outside, MINUTE), false, &[]));
        // Only the value `1` does, as in Node.
        assert!(!quiet(
            &state_with("sponsor-env-true", MINUTE, outside, MINUTE, MINUTE),
            true,
            &[("VIS_NO_SPONSOR", "true")]
        ));
    }

    #[test]
    fn the_upgrade_check_is_due_after_a_day_unless_it_is_switched_off() {
        let old = state_with("upgrade-old", MINUTE, MINUTE, MINUTE, DAY_MS);

        // Even a failed run asks the registry; only Node can.
        assert!(!quiet(&old, false, &[]));
        assert!(quiet(&old, false, &[("VIS_NO_UPDATE_CHECK", "1")]));
        assert!(!quiet(&old, false, &[("VIS_NO_UPDATE_CHECK", "true")]));
        assert!(quiet(&state_with("upgrade-fresh", MINUTE, MINUTE, MINUTE, DAY_MS - 1.0), false, &[]));
    }

    #[test]
    fn a_missing_or_odd_file_is_not_ruled_out() {
        for (file, text) in [
            ("tips.json", "null"),
            ("tips.json", r#"{"lastGlobal":1}"#),
            ("tips.json", r#"{"lastGlobal":"x","perTip":{}}"#),
            ("tips.json", "not json"),
            ("tips.json", "[]"),
            ("sponsor.json", "null"),
            ("sponsor.json", r#"{"lastShown":"x"}"#),
            ("sponsor.json", "{}"),
            ("mcp-promote.json", r#"{"lastShown":null}"#),
            ("upgrade-check.json", r#"{"lastQueryAt":1,"latestVersion":1}"#),
        ] {
            let dir = state_with(&format!("odd-{file}-{}", text.len()), MINUTE, MINUTE, MINUTE, MINUTE);

            std::fs::write(dir.join(file), text).unwrap();

            assert!(!quiet(&dir, true, &[]), "{file}: {text}");
        }

        for file in ["tips.json", "sponsor.json", "mcp-promote.json", "upgrade-check.json"] {
            let dir = state_with(&format!("missing-{file}"), MINUTE, MINUTE, MINUTE, MINUTE);

            std::fs::remove_file(dir.join(file)).unwrap();

            assert!(!quiet(&dir, true, &[]), "{file}");
            // A failed run needs no tip, sponsor line or promo, but a missing upgrade cache means a query.
            assert_eq!(quiet(&dir, false, &[]), file != "upgrade-check.json", "{file}");
        }
    }

    #[test]
    fn a_timestamp_from_the_future_rules_the_notice_out_as_it_does_in_node() {
        assert!(quiet(&state_with("future", -3_600_000.0, -3_600_000.0, -3_600_000.0, -3_600_000.0), true, &[]));
    }

    #[test]
    fn the_upgrade_notice_follows_the_cache_and_the_version_in_use() {
        let dir = scratch("upgrade");
        let write = |latest: &str, queried: f64, noticed: f64| {
            std::fs::write(
                dir.join("upgrade-check.json"),
                format!(r#"{{"lastNoticeAt":{noticed},"lastQueryAt":{queried},"latestVersion":"{latest}"}}"#),
            )
            .unwrap();
        };
        let facts = |version: &str| {
            let get = |_: &str| None;
            let facts = Facts { success: false, now: NOW, state: &dir, version: Some(version.to_owned()), get: &get };

            upgrade_is_silent(&facts)
        };

        // Up to date, older than the cache's, or a prerelease of the one after it: nothing to say.
        write("1.2.3", NOW - 1000.0, 0.0);
        assert!(facts("1.2.3"));
        write("6.8.0", NOW - 1000.0, 0.0);
        assert!(facts("8.0.0-next.15"));
        // Newer than the one in use: a notice, unless one was shown within a day.
        assert!(!facts("1.0.0"));
        write("6.8.0", NOW - 1000.0, NOW - 1000.0);
        assert!(facts("1.0.0"));
        // A cache older than a day is a query, which only Node makes; one that is not a version is Node's.
        write("1.2.3", NOW - 25.0 * 3_600_000.0, NOW);
        assert!(!facts("1.2.3"));
        write("banana", NOW - 1000.0, 0.0);
        assert!(!facts("1.0.0"));
        // No version to compare with (a binary that was not told).
        let get = |_: &str| None;

        write("2.0.0", NOW - 1000.0, 0.0);
        assert!(!upgrade_is_silent(&Facts { success: false, now: NOW, state: &dir, version: None, get: &get }));
    }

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

    #[test]
    fn an_entry_that_cannot_be_started_is_no_error() {
        let dir = scratch("no-start");
        let entry = dir.join("entry.js");

        std::fs::write(&entry, "").unwrap();

        // No Node to run, and no entry to run it with: nothing starts and nothing is said.
        assert!(start(dir.join("no-such-node").as_os_str(), entry.clone().into_os_string(), &armed(), 0).is_none());
        assert!(start(OsStr::new("node"), OsString::new(), &armed(), 0).is_none());
    }

    #[test]
    fn the_literal_config_can_switch_the_sponsor_line_and_the_promo_off() {
        let dir = scratch("config-off");
        let get = |_: &str| None;
        let facts = Facts { success: true, now: NOW, state: &dir, version: Some("1.2.3".into()), get: &get };
        let off = Armed { sponsor_off: true, mcp_promote_off: true, ..armed() };

        assert!(sponsor_is_silent(&facts, &off) && mcp_promote_is_silent(&facts, &off));
        assert!(!sponsor_is_silent(&facts, &armed()) && !mcp_promote_is_silent(&facts, &armed()));
    }
}
