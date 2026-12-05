//! `vis security verify-lockfile [--offline] [--json]` — the native port of `src/commands/security/verify-lockfile.ts` (and
//! `src/security/lockfile-verification.ts`).
//!
//! The command re-validates the whole resolved closure: it counts the locked packages, evaluates the `firstSeen` and
//! `publisherChange` policies over them and scans the lockfile for transitive dependencies pulled from an exotic source
//! (`blockExoticSubdeps`, on by default). With `--offline` both policies are skipped with an info row each (they need the
//! registry), so the answer depends on the lockfile alone: the entry count, and whether any dependency edge is exotic.
//! Without it the registry is asked for the packument of every package (see [`crate::security_verify_online`]) and the
//! answer is the headline of a pass, or the headline and one line per blocked version.
//!
//! The binary answers for a pnpm workspace in a unix CI run off a terminal at the root, whose config is the default
//! policy configuration, or a literal `firstSeen` on top of it without `--offline` (see [`config_policy`]), when the
//! lockfile has no exotic edge. It hands to Node, before anything is printed or written:
//!
//! - every other flag, a run with an exotic edge (the report sorts it with `localeCompare`), a missing, unreadable or
//!   empty lockfile, and a lockfile this crate does not read exactly (see [`crate::pnpm_lock`]);
//! - without `--offline`, everything [`crate::security_verify_online`] and [`crate::inspect`] name as Node's: a proxy, CA
//!   or Node-option variable, a registry credential, a request that fails, an answer other than 200 and 404, a packument
//!   it cannot read, a name or version outside the plain forms, and a report longer than Node delivers whole to a pipe;
//! - another package manager, and a `packageManager` pin in this directory or above it;
//! - a config Node must evaluate, a `security` block with `blockExoticSubdeps`, `exoticSubdepsAllow`, `acceptedRisks` or a
//!   `publisherChange` policy (they decide which checks run, or which findings gate), a `firstSeen` that is not
//!   `{minutes, exclude}` of plain values (and any `firstSeen` with `--offline`), and a dependency specifier outside ASCII;
//! - in the text form, a layout the environment does not decide, and a headline that would not fit one line.
//!
//! The report holds the elapsed time (`durationMs` in JSON, `(N entries, 12ms)` in text), which is the wall clock of the
//! run: the parity suite masks it. The headline is checked to fit one line with the widest millisecond count, so how long
//! the run takes never decides whether pail wraps it.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

use regex::Regex;
use serde_json::Value;
use vis_core::detect::detect_package_manager;

use crate::js::trim;
use crate::json::{stringify, Json};
use crate::node_context::{any_ancestor_has, ci_root_context, DENO_FILES};
use crate::output::{node_may_cut_short, write_stdout, Output, STREAM_LIMIT};
use crate::pail::{Layout, Level};
use crate::pm_detect::ancestor_pins_package_manager;
use crate::pnpm_lock::{self, DependencyMap};
use crate::security_verify_online::{self, Decision, FirstSeen, Package, Verdict};
use crate::vis_config::{self, ConfigState};

/// The two policies, in the order the registry of `src/security/policies/index.ts` lists them.
const SKIPPED_POLICIES: [&str; 2] = ["firstSeen", "publisherChange"];

/// The widest elapsed time the formatter prints below a second.
const WIDEST_MILLISECONDS: &str = "999ms";

/// A run that asks the registry takes as long as the registry does; this is the widest time the headline is checked with.
const WIDEST_ONLINE: &str = "99999.9s";

/// Answers `vis security verify-lockfile` natively or hands the whole invocation to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    match answer(args) {
        Ok(Answer::Json(text, status)) => {
            write_stdout("security", "the output", text);

            std::process::exit(status)
        }
        Ok(Answer::Text(output)) => output.emit("security"),
        Err(reason) => crate::process::delegate_because(&reason, crate::process::Kind::of(&reason), raw_args),
    }
}

enum Answer {
    /// The document and the exit status.
    Json(String, i32),
    Text(Output),
}

#[derive(Clone, Copy)]
struct Flags {
    json: bool,
    offline: bool,
}

/// The flags this module takes: `--offline` and `--json`, each at most once, in either order.
fn parse(args: &[String]) -> Option<Flags> {
    let flags = args.strip_prefix(&["security".to_owned(), "verify-lockfile".to_owned()])?;
    let mut parsed = Flags { json: false, offline: false };

    for flag in flags {
        let slot = match flag.as_str() {
            "--json" => &mut parsed.json,
            "--offline" => &mut parsed.offline,
            _ => return None,
        };

        if std::mem::replace(slot, true) {
            return None;
        }
    }

    Some(parsed)
}

/// The working directory when Node would reach the same answer from the workspace root.
fn context() -> Option<PathBuf> {
    let cwd = env::current_dir().ok()?;

    (ci_root_context(&cwd) && !any_ancestor_has(&cwd, &DENO_FILES)).then_some(cwd)
}

/// The `firstSeen` policy of a config, when it is `{minutes, exclude}` of plain values: a whole number of minutes and a
/// list of ASCII patterns. `None` for another shape, which the reader of `first-seen.ts` may take differently.
fn first_seen(value: &Value) -> Option<FirstSeen> {
    let policy = value.as_object()?;

    if policy.keys().any(|key| key != "minutes" && key != "exclude") {
        return None;
    }

    // A number of a config literal is read as a double, so a whole value is the one that counts.
    let minutes =
        policy.get("minutes")?.as_f64().filter(|minutes| minutes.fract() == 0.0 && (1.0..=1e8).contains(minutes))?;
    let minutes = minutes as u64;
    let exclude = match policy.get("exclude") {
        None => Vec::new(),
        Some(Value::Array(patterns)) => patterns
            .iter()
            .map(|pattern| pattern.as_str().filter(|text| text.bytes().all(|byte| byte.is_ascii_graphic())))
            .map(|pattern| pattern.map(str::to_owned))
            .collect::<Option<Vec<_>>>()?,
        Some(_) => return None,
    };

    Some(FirstSeen { minutes, exclude, is_default: false, exclude_written: policy.contains_key("exclude") })
}

/// The policy configuration Node merges for this directory, or the reason it is not one this module reproduces:
/// `blockExoticSubdeps` on with no allow list, `publisherChange` in its `no-downgrade` mode, and the `firstSeen` it
/// returns: the one the config writes, or [`FirstSeen::standard`] when it sets none (`resolveFirstSeen`; a config that
/// turns the cooldown off with `minutes: 0` is not plain, so it is Node's). A config is read as data; one with a `security` key must not name the settings that
/// decide which checks run or which findings gate. A `firstSeen` is only read for a run that asks the registry: with
/// `--offline` it would add a skipped row of its own.
fn config_policy(cwd: &Path, offline: bool) -> Result<FirstSeen, String> {
    let state = vis_config::read(cwd);

    let ConfigState::Static(root) = &state else {
        return if matches!(state, ConfigState::Absent) {
            Ok(FirstSeen::standard())
        } else {
            Err(crate::process::reason::CONFIG_NEEDS_NODE.to_owned())
        };
    };

    let file = vis_config::config_file_in(cwd).ok_or("the config is not in the working directory")?;

    if file.extension().is_some_and(|extension| extension == "json") {
        return Err("a json config is not one Node loads".to_owned());
    }

    // `security` is the one key Node-only for the package-manager commands that this command reads itself.
    let mut rest = root.clone();

    rest.as_object_mut().ok_or("the config is not an object")?.remove("security");

    if vis_config::requires_node(&ConfigState::Static(rest)) {
        return Err(crate::process::reason::CONFIG_STATIC_NODE_ONLY.to_owned());
    }

    let Some(security) = root.get("security") else {
        return Ok(FirstSeen::standard());
    };
    let security = security.as_object().ok_or("`security` is not an object")?;

    if security.contains_key("blockExoticSubdeps") || security.contains_key("exoticSubdepsAllow") {
        return Err("the config sets blockExoticSubdeps or its allow list".to_owned());
    }

    if !offline && security.contains_key("acceptedRisks") {
        return Err("the config accepts risks, which decide what gates".to_owned());
    }

    match security.get("policies") {
        None | Some(Value::Null) => Ok(FirstSeen::standard()),
        Some(Value::Object(policies)) if !policies.contains_key("publisherChange") => match policies.get("firstSeen") {
            None => Ok(FirstSeen::standard()),
            Some(_) if offline => Err("the config sets a firstSeen policy".to_owned()),
            Some(value) => first_seen(value).ok_or_else(|| "the firstSeen policy is not plain".to_owned()),
        },
        Some(_) => Err("the config sets a publisherChange policy".to_owned()),
    }
}

/// Whether `pnpm-workspace.yaml` names `minimumReleaseAgeExclude`, or cannot be read to tell. Matching the key anywhere
/// in the text only over-reports (a comment, a longer key), which hands the run to Node.
pub(crate) fn lists_native_exclusions(cwd: &Path) -> bool {
    match fs::read_to_string(cwd.join("pnpm-workspace.yaml")) {
        Ok(text) => text.contains("minimumReleaseAgeExclude"),
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

/// `isExoticSpecifier` of `src/security/exotic-subdeps.ts`: a git repository, a hosting shorthand, a bare `owner/repo`
/// or a remote archive. A specifier outside ASCII, or with a line break, is counted as exotic here, which only hands
/// the run to Node: the expressions of JavaScript and of this crate would otherwise fold case and match `.` differently.
fn is_exotic(specifier: &str) -> bool {
    static PATTERNS: OnceLock<[Regex; 4]> = OnceLock::new();

    let value = trim(specifier);

    if value.is_empty() {
        return false;
    }

    if !value.is_ascii() || value.bytes().any(|byte| byte.is_ascii_control() && byte != b' ') {
        return true;
    }

    let [git, hosting, shorthand, archive] = PATTERNS.get_or_init(|| {
        [
            r"(?i)^(?:git\+|git://|git@|ssh://)",
            r"(?i)^(?:github|gitlab|bitbucket|gist):",
            r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+(?:#.+)?$",
            r"(?i)^https?://",
        ]
        .map(|source| Regex::new(source).expect("pattern is valid"))
    });

    git.is_match(value)
        || hosting.is_match(value)
        || (shorthand.is_match(value) && !value.contains('@'))
        || archive.is_match(value)
}

/// Whether one of `maps` (the `dependencies` and `optionalDependencies` of an entry) names an exotic specifier.
fn has_exotic_edge(maps: [&DependencyMap; 2]) -> bool {
    maps.into_iter().flatten().any(|(_, specifiers)| specifiers.iter().any(|specifier| is_exotic(specifier)))
}

/// `1 entry` or `N entries`, as `formatLockfileVerification` says it.
fn entries(count: usize) -> String {
    format!("{count} {}", if count == 1 { "entry" } else { "entries" })
}

/// `formatElapsed`: milliseconds below a second, else seconds with one decimal.
fn elapsed(milliseconds: u128) -> String {
    if milliseconds < 1000 {
        format!("{milliseconds}ms")
    } else {
        format!("{:.1}s", milliseconds as f64 / 1000.0)
    }
}

/// The JSON `LockfileVerificationResult`: the two skipped policies of an offline run, or the blocks of an online one.
fn report(count: usize, milliseconds: u128, rows: Vec<Json>, failed: bool) -> Option<String> {
    let report = Json::Object(vec![
        ("decisions".to_owned(), Json::Array(rows)),
        ("durationMs".to_owned(), Json::Int(i64::try_from(milliseconds).ok()?)),
        ("entryCount".to_owned(), Json::Int(i64::try_from(count).ok()?)),
        ("exoticViolations".to_owned(), Json::Array(Vec::new())),
        ("lockfileMissing".to_owned(), Json::Bool(false)),
        ("status".to_owned(), Json::Str(if failed { "fail" } else { "pass" }.to_owned())),
    ]);

    Some(format!("{}\n", stringify(&report, "  ")))
}

/// The two rows an offline run reports for the policies it skips.
fn skipped_rows() -> Vec<Json> {
    SKIPPED_POLICIES
        .iter()
        .map(|policy| {
            Json::Object(vec![
                ("packageName".to_owned(), Json::Str("*".to_owned())),
                ("policy".to_owned(), Json::Str((*policy).to_owned())),
                ("reason".to_owned(), Json::Str(format!("policy.{policy} skipped: requires network (--offline)"))),
                ("severity".to_owned(), Json::Str("info".to_owned())),
                ("version".to_owned(), Json::Str("*".to_owned())),
            ])
        })
        .collect()
}

/// The text report of a run: the headline, and under a failure one pail error per blocked version, wrapped the way pail
/// wraps it. The headline must fit one pail line (checked with the widest elapsed time a run can print), and a line under
/// it may hold only the characters pail's wrap measures as this crate does; otherwise the run is Node's.
fn text(
    layout: Layout,
    count: usize,
    milliseconds: u128,
    decisions: &[Decision],
    offline: bool,
) -> Result<Output, String> {
    let widest = if offline { WIDEST_MILLISECONDS } else { WIDEST_ONLINE };
    let failed = !decisions.is_empty();
    let (level, mark) = if failed {
        (Level::Error, "\u{2717} Lockfile failed supply-chain policy check")
    } else {
        (Level::Success, "\u{2713} Lockfile passes supply-chain policies")
    };
    let line = |elapsed: &str| format!("{mark} ({}, {elapsed})", entries(count));
    let headline = line(&elapsed(milliseconds));

    if !layout.fits_one_line(&headline) || !layout.fits_one_line(&line(widest)) {
        return Err("the headline does not fit one pail line".to_owned());
    }

    let mut output = Output::default();

    output.say(layout, level, &headline);

    for decision in decisions {
        let block = layout
            .block_fitting_with_dash(Level::Error, &decision.line())
            .ok_or("a line holds a character pail measures differently")?;

        output.stderr.push_str(&block);
    }

    output.exit_code = i32::from(failed);

    Ok(output)
}

fn answer(args: &[String]) -> Result<Answer, String> {
    let flags = parse(args).ok_or("not `security verify-lockfile` with only `--offline` and `--json`")?;
    let layout = if flags.json {
        None
    } else {
        Some(Layout::detect(args).ok_or("pail's layout is not decided by the environment")?)
    };
    let cwd = context().ok_or("not a CI run at the root of a pnpm workspace")?;
    let cwd_text = cwd.to_str().ok_or("the working directory is not text")?;

    if detect_package_manager(cwd_text, None).name != "pnpm" {
        return Err("the package manager is not pnpm".to_owned());
    }

    if ancestor_pins_package_manager(&cwd) {
        return Err("a package.json pins the package manager".to_owned());
    }

    let policy = config_policy(&cwd, flags.offline)?;

    // Without an `exclude` of its own the cooldown honours pnpm's `minimumReleaseAgeExclude`, a list this crate does not
    // read the way Node does. A workspace that has one is Node's; a run that asks no registry reads no cooldown.
    if !flags.offline && !policy.exclude_written && lists_native_exclusions(&cwd) {
        return Err("pnpm-workspace.yaml lists minimumReleaseAgeExclude, which Node reads as the firstSeen exclusions"
            .to_owned());
    }

    // Node starts its clock when the verification does, after the config is loaded.
    let start = Instant::now();
    let bytes =
        fs::read(cwd.join("pnpm-lock.yaml")).map_err(|error| format!("pnpm-lock.yaml cannot be read: {error}"))?;
    let locked = pnpm_lock::parse(&bytes).ok_or("pnpm-lock.yaml is not text this crate reads exactly")?;

    if locked.is_empty() {
        return Err("the lockfile lists no package".to_owned());
    }

    if locked.iter().any(|entry| has_exotic_edge([&entry.dependencies, &entry.optional_dependencies])) {
        return Err("a dependency edge is exotic, so the run fails and lists it".to_owned());
    }

    // Everything above is decided from the files alone; from here on the registry is asked, and the packument cache is
    // written only once the run is sure to answer.
    let verdict = if flags.offline {
        Verdict { decisions: Vec::new(), cache: Vec::new(), judged: Vec::new() }
    } else {
        let packages: Vec<Package<'_>> =
            locked.iter().map(|entry| Package { name: &entry.name, version: &entry.version }).collect();

        security_verify_online::verify(&cwd, &packages, Some(&policy))?
    };
    let milliseconds = start.elapsed().as_millis();
    let failed = !verdict.decisions.is_empty();

    let answer = match layout {
        None => {
            let rows =
                if flags.offline { skipped_rows() } else { verdict.decisions.iter().map(Decision::json).collect() };
            let document =
                report(locked.len(), milliseconds, rows, failed).ok_or_else(|| "the count does not fit".to_owned())?;

            Answer::Json(document, i32::from(failed))
        }
        Some(layout) => Answer::Text(text(layout, locked.len(), milliseconds, &verdict.decisions, flags.offline)?),
    };

    // Node's stdout is asynchronous into a pipe and the process exits right after writing, so a report longer than the
    // pipe's buffer arrives cut short there: that is Node's to print.
    let cut_short = match &answer {
        Answer::Json(document, _) => node_may_cut_short(document.len()),
        Answer::Text(output) => node_may_cut_short(output.stdout.len()) || output.stderr.len() > STREAM_LIMIT,
    };

    if cut_short {
        return Err("the report is longer than Node reliably delivers to a pipe".to_owned());
    }

    crate::inspect::commit(&verdict.cache)?;

    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn the_two_flags_are_native_each_once_in_either_order() {
        let flags = |words: &[&str]| parse(&args(words)).map(|flags| (flags.offline, flags.json));

        assert_eq!(flags(&["security", "verify-lockfile"]), Some((false, false)));
        assert_eq!(flags(&["security", "verify-lockfile", "--json"]), Some((false, true)));
        assert_eq!(flags(&["security", "verify-lockfile", "--offline"]), Some((true, false)));
        assert_eq!(flags(&["security", "verify-lockfile", "--offline", "--json"]), Some((true, true)));
        assert_eq!(flags(&["security", "verify-lockfile", "--json", "--offline"]), Some((true, true)));
    }

    #[test]
    fn a_config_node_evaluates_is_user_javascript_and_a_literal_it_cannot_take_is_a_parity_gap() {
        use crate::process::Kind;

        let reason_of = |name: &str, config: &str| {
            let dir = env::temp_dir().join(format!("vis-verify-lockfile-reason-{}-{name}", std::process::id()));

            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("vis.config.ts"), config).unwrap();

            let outcome = config_policy(&dir, true).err();
            let _ = fs::remove_dir_all(&dir);

            outcome.expect("the config is declined")
        };

        let dynamic = reason_of("dynamic", "import base from './base.js';\nexport default base;\n");
        let literal = reason_of("literal", "export default { runtime: 'bun' };\n");

        assert_eq!(dynamic, crate::process::reason::CONFIG_NEEDS_NODE);
        assert_eq!(Kind::of(&dynamic), Kind::Js);
        assert_eq!(literal, crate::process::reason::CONFIG_STATIC_NODE_ONLY);
        assert_eq!(Kind::of(&literal), Kind::Parity);
    }

    #[test]
    fn a_config_that_sets_no_cooldown_gets_the_default_one_and_a_written_one_wins() {
        let policy_of = |name: &str, config: Option<&str>, offline: bool| {
            let dir = env::temp_dir().join(format!("vis-verify-lockfile-default-{}-{name}", std::process::id()));

            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();

            if let Some(config) = config {
                fs::write(dir.join("vis.config.ts"), config).unwrap();
            }

            let outcome = config_policy(&dir, offline);
            let _ = fs::remove_dir_all(&dir);

            outcome
        };

        // No config, no `security`, no `policies`, and `policies` without a `firstSeen`: the 24 h default.
        for (name, config) in [
            ("absent", None),
            ("no-security", Some("export default {};\n")),
            ("no-policies", Some("export default { security: { policies: null } };\n")),
            (
                "other-policy",
                Some("export default { security: { policies: { installScripts: { strict: true } } } };\n"),
            ),
        ] {
            assert_eq!(policy_of(name, config, false), Ok(FirstSeen::standard()), "{name}");
        }

        // A written cooldown is taken as written, with no default note.
        let written = policy_of(
            "written",
            Some("export default { security: { policies: { firstSeen: { minutes: 2880, exclude: ['x'] } } } };\n"),
            false,
        )
        .unwrap();

        assert_eq!(
            written,
            FirstSeen { minutes: 2880, exclude: vec!["x".to_owned()], is_default: false, exclude_written: true }
        );

        // Turning the cooldown off, or a shape that is not plain, is Node's to read.
        for (name, config) in [
            ("off", "export default { security: { policies: { firstSeen: { minutes: 0 } } } };\n"),
            ("exclude-only", "export default { security: { policies: { firstSeen: { exclude: ['x'] } } } };\n"),
        ] {
            assert!(policy_of(name, Some(config), false).is_err(), "{name}");
        }
    }

    #[test]
    fn a_workspace_that_lists_release_age_exclusions_is_node_s() {
        let dir = env::temp_dir().join(format!("vis-verify-lockfile-exclusions-{}", std::process::id()));

        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // No file, or a file with other keys: nothing to honour.
        assert!(!lists_native_exclusions(&dir));
        fs::write(dir.join("pnpm-workspace.yaml"), "packages:\n  - 'packages/*'\nminimumReleaseAge: 60\n").unwrap();
        assert!(!lists_native_exclusions(&dir));
        fs::write(dir.join("pnpm-workspace.yaml"), "minimumReleaseAgeExclude:\n  - '@myorg/*'\n").unwrap();
        assert!(lists_native_exclusions(&dir));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_other_shape_is_node_s() {
        for shape in [
            &["security", "verify-lockfile", "--offline", "--offline"][..],
            &["security", "verify-lockfile", "--offline", "--json", "--json"],
            &["security", "verify-lockfile", "--offline=true"],
            &["security", "verify-lockfile", "--no-offline"],
            &["security", "verify-lockfile", "--offline", "extra"],
            &["security", "verify-lockfile", "--offline", "--cwd", "."],
            &["security", "verify-lockfile", "--", "--offline"],
            &["security", "list", "--offline"],
        ] {
            assert!(parse(&args(shape)).is_none(), "{shape:?}");
        }
    }

    #[test]
    fn a_first_seen_policy_is_read_only_in_its_plain_shape() {
        let read = |text: &str| first_seen(&serde_json::from_str(text).unwrap());

        assert_eq!(
            read(r#"{"minutes":60}"#),
            Some(FirstSeen { minutes: 60, exclude: Vec::new(), is_default: false, exclude_written: false })
        );
        assert_eq!(
            read(r#"{"minutes":2880,"exclude":["@scope/*","left-pad@1.0.0"]}"#),
            Some(FirstSeen {
                minutes: 2880,
                exclude: vec!["@scope/*".to_owned(), "left-pad@1.0.0".to_owned()],
                is_default: false,
                exclude_written: true
            })
        );

        for other in [
            r#"{}"#,
            r#"{"minutes":0}"#,
            r#"{"minutes":-5}"#,
            r#"{"minutes":1.5}"#,
            r#"{"minutes":"60"}"#,
            r#"{"minutes":1000000000}"#,
            r#"{"minutes":60,"exclude":"x"}"#,
            r#"{"minutes":60,"exclude":[1]}"#,
            r#"{"minutes":60,"exclude":["caf\u00e9"]}"#,
            r#"{"minutes":60,"other":true}"#,
            r#"60"#,
            r#"null"#,
        ] {
            assert_eq!(read(other), None, "{other}");
        }
    }

    #[test]
    fn exotic_specifiers_are_the_ones_the_scanner_flags() {
        for exotic in [
            "git+https://example.com/a.git",
            "GIT+ssh://example.com/a.git",
            "git://example.com/a.git",
            "git@example.com:a/b.git",
            "ssh://git@example.com/a.git",
            "github:owner/repo",
            "GitLab:owner/repo",
            "bitbucket:owner/repo",
            "gist:abc",
            "owner/repo",
            "owner/repo#main",
            "a.b/c-d#v1.0.0",
            "https://example.com/a.tgz",
            "HTTP://example.com/a.tgz",
            "  https://example.com/a.tgz  ",
            // Outside ASCII, or with a control character: handed to Node whatever JavaScript says.
            "caf\u{e9}",
            "a\nb",
        ] {
            assert!(is_exotic(exotic), "{exotic}");
        }

        for plain in [
            "",
            "   ",
            "1.2.3",
            "^1.0.0",
            "~2",
            "1.2.3(react@18.2.0)",
            "npm:left-pad@1.0.0",
            "workspace:*",
            "link:../a",
            "file:../a",
            "portal:../a",
            "github.com/owner/repo/abc123",
            "owner/repo@1.0.0",
        ] {
            assert!(!is_exotic(plain), "{plain}");
        }
    }

    #[test]
    fn the_headline_and_the_elapsed_time_read_like_the_formatter() {
        let layout = Layout { width: 120, colour: false };
        let said = |count: usize, milliseconds: u128| text(layout, count, milliseconds, &[], true).unwrap().stdout;

        assert!(said(1, 5).ends_with("\u{2713} Lockfile passes supply-chain policies (1 entry, 5ms)\n"));
        assert!(said(3, 12).ends_with("\u{2713} Lockfile passes supply-chain policies (3 entries, 12ms)\n"));
        assert_eq!(elapsed(0), "0ms");
        assert_eq!(elapsed(999), "999ms");
        assert_eq!(elapsed(1000), "1.0s");
        assert_eq!(elapsed(1949), "1.9s");
        assert_eq!(elapsed(2051), "2.1s");
    }

    #[test]
    fn a_failing_text_report_is_one_error_block_per_line_and_exits_one() {
        let layout = Layout { width: 120, colour: false };
        let decisions = vec![security_verify_online::tests_decision("p", "2.0.0")];
        let output = text(layout, 3, 9, &decisions, false).unwrap();

        assert_eq!(output.stdout, "");
        assert_eq!(output.exit_code, 1);
        assert!(output.stderr.contains("\u{2717} Lockfile failed supply-chain policy check (3 entries, 9ms)\n"));
        assert!(output.stderr.contains("  [publisherChange] p@2.0.0 dropped\n"));
        assert!(text(Layout { width: 40, colour: false }, 3, 9, &decisions, false).is_err());
    }

    #[test]
    fn the_json_report_keeps_the_key_order_of_the_result() {
        let text = report(2, 7, skipped_rows(), false).unwrap();

        assert_eq!(
            text,
            "{\n  \"decisions\": [\n    {\n      \"packageName\": \"*\",\n      \"policy\": \"firstSeen\",\n      \"reason\": \"policy.firstSeen skipped: requires network (--offline)\",\n      \"severity\": \"info\",\n      \"version\": \"*\"\n    },\n    {\n      \"packageName\": \"*\",\n      \"policy\": \"publisherChange\",\n      \"reason\": \"policy.publisherChange skipped: requires network (--offline)\",\n      \"severity\": \"info\",\n      \"version\": \"*\"\n    }\n  ],\n  \"durationMs\": 7,\n  \"entryCount\": 2,\n  \"exoticViolations\": [],\n  \"lockfileMissing\": false,\n  \"status\": \"pass\"\n}\n"
        );
    }
}
