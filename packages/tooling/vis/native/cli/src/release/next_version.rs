//! `vis release next-version`: the native port of `src/commands/release/next-version/handler.ts`, which prints the next
//! version of each package of the release plan as `name old -> new` lines, or with `--json` as a `{ name: { from, to } }`
//! map. The plan comes from [`super::context`]; this module is the flags, the output and the hand-over rule.
//!
//! It answers only what it can print exactly, and hands everything else to Node before a byte is written (the unstable
//! notice included, which Node prints on stderr as soon as the config is read and which the native side prints only when
//! the answer is committed):
//!
//! - flags other than `--json`, `--package <name>` and `--channel <branch>` (each once): `--print-config`, `--first-release`,
//!   an unknown flag, a positional word, a value that looks like a flag;
//! - a `--package` that matches no release, which is Node's error path (a message and exit status 1), even when the whole plan
//!   is empty;
//! - every input [`super::context`] declines: a config Node must evaluate or prints about, a `release` key the plan does not
//!   reproduce, a workspace other than a pinned pnpm one, an invalid or duplicate package name, an invalid change file,
//!   `pre.json` it does not read, a collation other than the root one, and so on;
//! - a platform other than unix, a run in a terminal, outside CI, or with an output setting Node would trace.

use std::env;
use std::ffi::OsString;

use super::config::Shape;
use super::context::{self, Decline, Request};
use super::plan::Plan;
use crate::json::{self, Json};
use crate::node_context::{ci_context, quiet_environment, workspace_root};
use crate::output::{node_may_cut_short, write_streams_after_notice};

/// What `process.stderr.write` prints when `release.acknowledgeUnstable` is not set (`buildContext`).
const UNSTABLE_NOTICE: &str = "[vis release] \u{26A0} This subsystem is flagged unstable. Set `release.acknowledgeUnstable: true` in vis.config.ts to suppress this warning. (RFC \u{00A7}21.2)\n";

#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    channel: Option<String>,
    json: bool,
    package: Option<String>,
}

/// The value of `--name value` or `--name=value` at `args[*index]`, advancing `index` past it. A missing value, an empty one
/// and one that looks like a flag are not taken: Node reads them in ways this module does not reproduce.
fn value_of(args: &[String], index: &mut usize, name: &str) -> Option<Option<String>> {
    let token = args[*index].as_str();

    let value = if token == name {
        *index += 1;

        args.get(*index).map(String::as_str)
    } else {
        Some(token.strip_prefix(name).and_then(|rest| rest.strip_prefix('='))?)
    };

    *index += 1;

    Some(value.filter(|value| !value.is_empty() && !value.starts_with('-')).map(str::to_owned))
}

/// The flags of the invocation, or `None` when Node must read them. `args` is the full argv: `release next-version …`.
fn parse(args: &[String]) -> Option<Options> {
    // A lossy argv conversion turns invalid UTF-8 into U+FFFD. Node would see the raw bytes.
    if args.iter().any(|argument| argument.contains('\u{FFFD}')) {
        return None;
    }

    let mut options = Options::default();
    let mut json = false;
    let mut index = 2;

    while index < args.len() {
        if args[index] == "--json" {
            if json {
                return None;
            }

            json = true;
            index += 1;
        } else if let Some(value) = value_of(args, &mut index, "--package") {
            options.package = Some(value.filter(|_| options.package.is_none())?);
        } else {
            let value = value_of(args, &mut index, "--channel")?;

            options.channel = Some(value.filter(|_| options.channel.is_none())?);
        }
    }

    options.json = json;

    Some(options)
}

/// The text of stdout: the releases that survive `--package`, as lines or as JSON. `Err` is a hand-over.
fn render(plan: &Plan, options: &Options) -> Result<String, &'static str> {
    let releases: Vec<_> = plan
        .releases
        .iter()
        .filter(|release| options.package.as_deref().is_none_or(|name| release.name == name))
        .collect();

    if releases.is_empty() {
        // `--package` that matched nothing is an error in Node, whether or not the plan was empty.
        if options.package.is_some() {
            return Err("--package matched no release");
        }

        return Ok(if options.json { "{}\n".to_owned() } else { String::new() });
    }

    if options.json {
        let map = Json::Object(
            releases
                .iter()
                .map(|release| {
                    (
                        release.name.clone(),
                        Json::Object(vec![
                            ("from".to_owned(), Json::Str(release.old_version.clone())),
                            ("to".to_owned(), Json::Str(release.new_version.clone())),
                        ]),
                    )
                })
                .collect(),
        );

        return Ok(format!("{}\n", json::stringify(&map, "  ")));
    }

    // The plan is sorted with `localeCompare` already, and the handler sorts the same list the same way again.
    Ok(releases
        .iter()
        .map(|release| format!("{} {} -> {}\n", release.name, release.old_version, release.new_version))
        .collect())
}

/// Whether Node prints the unstable notice: `!config.acknowledgeUnstable && VIS_RELEASE_SUPPRESS_UNSTABLE !== "1"`.
fn prints_notice(acknowledged: bool) -> bool {
    !acknowledged && env::var("VIS_RELEASE_SUPPRESS_UNSTABLE").map_or(true, |value| value != "1")
}

/// The answer as `(stderr, stdout)`, or the reason Node has to give it.
fn answer(args: &[String]) -> Result<(String, String), String> {
    let options = parse(args).ok_or("flags this port does not take")?;
    let cwd = env::current_dir().map_err(|_| "the working directory cannot be read")?;

    // Node works from the workspace root it finds from the working directory.
    let (root, _) = workspace_root(&cwd).ok_or("no workspace root this crate reproduces")?;

    if !ci_context(&root) || !quiet_environment(&cwd, &root) {
        return Err("not a quiet CI run off a terminal".to_owned());
    }

    let request = Request {
        channel: options.channel.as_deref(),
        shape: Shape { skip_registry_lookup: true, strict: false },
        wants_branch: false,
    };
    let context = context::build(&root, &request).map_err(|decline: Decline| decline.code())?;
    let stdout = render(&context.plan, &options)?;

    if node_may_cut_short(stdout.len()) {
        return Err("a document Node may cut short on a pipe".to_owned());
    }

    let stderr =
        if prints_notice(context.settings.acknowledge_unstable) { UNSTABLE_NOTICE.to_owned() } else { String::new() };

    Ok((stderr, stdout))
}

/// Answer `vis release next-version` natively, or delegate to Node. `args` is the lossy view used for matching, `raw_args`
/// the untouched argv handed to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    match answer(args) {
        Ok((stderr, stdout)) => {
            // `stderr` is the unstable notice, which Node prints before the answer.
            write_streams_after_notice("release next-version", &stderr, &stdout, "");

            std::process::exit(0)
        }
        Err(reason) => crate::process::delegate_because(&reason, raw_args),
    }
}

#[cfg(test)]
mod tests {
    use super::super::plan::{Plan, Release};
    use super::super::Bump;
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    fn flags(text: &str) -> Option<Options> {
        parse(&words(&format!("release next-version {text}")))
    }

    #[test]
    fn the_three_flags_are_read_once_each_in_either_form() {
        assert_eq!(flags(""), Some(Options::default()));
        assert_eq!(flags("--json"), Some(Options { json: true, ..Options::default() }));
        assert_eq!(flags("--package @ws/a"), Some(Options { package: Some("@ws/a".to_owned()), ..Options::default() }));
        assert_eq!(
            flags("--package=@ws/a --json"),
            Some(Options { json: true, package: Some("@ws/a".to_owned()), ..Options::default() })
        );
        assert_eq!(flags("--channel next"), Some(Options { channel: Some("next".to_owned()), ..Options::default() }));
        assert_eq!(
            flags("--channel=feature/x --package a"),
            Some(Options {
                channel: Some("feature/x".to_owned()),
                package: Some("a".to_owned()),
                ..Options::default()
            })
        );
    }

    #[test]
    fn everything_else_is_left_to_node() {
        for declined in [
            "--print-config",
            "--print-config=debug",
            "--first-release",
            "--json --json",
            "--json=false",
            "--package",
            "--package=",
            "--package -x",
            "--package a --package b",
            "--channel",
            "--channel --json",
            "--channel a --channel b",
            "--no-json",
            "--colors",
            "--help",
            "--verbose",
            "extra",
            "-j",
        ] {
            assert_eq!(flags(declined), None, "{declined}");
        }

        assert_eq!(parse(&["release".to_owned(), "next-version".to_owned(), "\u{FFFD}".to_owned()]), None);
    }

    fn release(name: &str, old: &str, new: &str) -> Release {
        Release {
            bump: Bump::Patch,
            change_files: Vec::new(),
            is_cascade_bump: false,
            is_dependency_bump: false,
            is_group_bump: false,
            name: name.to_owned(),
            new_version: new.to_owned(),
            old_version: old.to_owned(),
            reasons: Vec::new(),
            sources: Vec::new(),
        }
    }

    fn plan(releases: Vec<Release>) -> Plan {
        Plan { consumed_change_files: Vec::new(), releases, warnings: Vec::new() }
    }

    #[test]
    fn lines_and_json_follow_the_plan_order() {
        let plan = plan(vec![release("@ws/a", "1.0.0", "1.1.0"), release("b", "0.1.0", "0.1.1")]);
        let options = |json: bool, package: Option<&str>| Options {
            json,
            package: package.map(str::to_owned),
            ..Options::default()
        };

        assert_eq!(render(&plan, &options(false, None)).unwrap(), "@ws/a 1.0.0 -> 1.1.0\nb 0.1.0 -> 0.1.1\n");
        assert_eq!(
            render(&plan, &options(true, None)).unwrap(),
            "{\n  \"@ws/a\": {\n    \"from\": \"1.0.0\",\n    \"to\": \"1.1.0\"\n  },\n  \"b\": {\n    \"from\": \"0.1.0\",\n    \"to\": \"0.1.1\"\n  }\n}\n"
        );
        assert_eq!(render(&plan, &options(false, Some("b"))).unwrap(), "b 0.1.0 -> 0.1.1\n");
    }

    #[test]
    fn an_empty_plan_is_nothing_or_an_empty_object_and_a_missed_package_is_node_s() {
        let empty = plan(Vec::new());
        let full = plan(vec![release("a", "1.0.0", "1.0.1")]);

        assert_eq!(render(&empty, &Options::default()).unwrap(), "");
        assert_eq!(render(&empty, &Options { json: true, ..Options::default() }).unwrap(), "{}\n");
        assert!(render(&empty, &Options { package: Some("a".to_owned()), ..Options::default() }).is_err());
        assert!(
            render(&full, &Options { package: Some("missing".to_owned()), json: true, ..Options::default() }).is_err()
        );
    }

    #[test]
    fn the_notice_is_printed_unless_acknowledged_or_suppressed() {
        // The environment is the machine's; the acknowledged branch is the one that does not read it.
        assert!(!prints_notice(true));
    }
}
