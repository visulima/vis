//! `vis release status --json` and `vis release plan` without `--interactive`: the native port of
//! `src/commands/release/status/handler.ts` (the JSON branch), which `plan` calls with `json: true`. Both print the pending
//! plan as one JSON document: the branch, the channel, the change files the plan consumed (absolute paths), the releases with
//! their flags, reasons and versions, and the warnings. The plan comes from [`super::context`]; this module is the flags, the
//! filters, the document and the hand-over rule.
//!
//! The document is `JSON.stringify(out, null, 2)`: `branch` and `channel` are left out when Node has none, the key order is
//! the one of the handler, and `consumedChangeFiles` and `warnings` are not filtered. The command exits with status 1 when the
//! filtered list is empty, after it printed the document.
//!
//! It answers only what it can print exactly, and hands everything else to Node before a byte is written (the unstable notice
//! included):
//!
//! - `status` without `--json` (the human output is a later step), `--print-config[=…]`, an unknown, repeated or value-less
//!   flag, a positional word; for `plan` also `--json` and `--bump` (not options of `plan`), `--interactive` and `--write`;
//! - a `--filter` glob outside the subset [`super::glob`] reproduces;
//! - every input [`super::context`] declines, and a platform other than unix, a terminal, outside CI, or an output setting Node
//!   would trace (the launcher checks the same).

use std::ffi::OsString;

use super::config::Shape;
use super::context::{self, Context, Request};
use super::next_version::value_of;
use super::plan::Release;
use super::{glob, Bump};
use crate::json::{self, Json};
use crate::output::{node_may_cut_short, write_streams_after_notice};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Plan,
    Status,
}

impl Command {
    fn name(self) -> &'static str {
        match self {
            Self::Plan => "release plan",
            Self::Status => "release status",
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    bump: Option<String>,
    channel: Option<String>,
    filter: Option<String>,
}

/// Stores a flag value once: a missing, empty or flag-like value and a repeat are Node's to read.
fn take(slot: &mut Option<String>, value: Option<String>) -> Option<()> {
    if slot.is_some() {
        return None;
    }

    *slot = Some(value?);

    Some(())
}

/// The flags of the invocation, or `None` when Node must read them. `args` is the full argv: `release status …` or
/// `release plan …`. `status` needs `--json`; `plan` has no such option and takes neither `--json` nor `--bump`.
fn parse(args: &[String], command: Command) -> Option<Options> {
    // A lossy argv conversion turns invalid UTF-8 into U+FFFD. Node would see the raw bytes.
    if args.iter().any(|argument| argument.contains('\u{FFFD}')) {
        return None;
    }

    let mut options = Options::default();
    let mut json = false;
    let mut index = 2;

    while index < args.len() {
        if command == Command::Status && args[index] == "--json" {
            if json {
                return None;
            }

            json = true;
            index += 1;
        } else if let Some(value) = value_of(args, &mut index, "--channel") {
            take(&mut options.channel, value)?;
        } else if let Some(value) = value_of(args, &mut index, "--filter") {
            take(&mut options.filter, value)?;
        } else if command == Command::Status {
            let value = value_of(args, &mut index, "--bump")?;

            take(&mut options.bump, value)?;
        } else {
            return None;
        }
    }

    (command == Command::Plan || json).then_some(options)
}

/// `--bump`: the levels of the comma list that are bump levels; a list with none of them filters nothing.
fn wanted_levels(bump: &str) -> Vec<Bump> {
    bump.split(',').filter_map(|level| Bump::parse(crate::js::trim(level))).collect()
}

/// The releases that survive `--bump` and then `--filter`, in plan order. `Err` is a hand-over.
fn filtered<'a>(context: &'a Context, options: &Options) -> Result<Vec<&'a Release>, String> {
    let wanted = options.bump.as_deref().map(wanted_levels).unwrap_or_default();
    let mut releases: Vec<&Release> =
        context.plan.releases.iter().filter(|release| wanted.is_empty() || wanted.contains(&release.bump)).collect();

    if let Some(pattern) = &options.filter {
        // Node never runs the matcher over an empty list, but a pattern outside the subset is Node's whatever the list holds.
        glob::matches(pattern, "").map_err(|hand_over| hand_over.to_string())?;

        let mut kept = Vec::new();

        for release in releases {
            if glob::matches(pattern, &release.name).map_err(|hand_over| hand_over.to_string())? {
                kept.push(release);
            }
        }

        releases = kept;
    }

    Ok(releases)
}

fn strings(values: impl IntoIterator<Item = impl Into<String>>) -> Json {
    Json::Array(values.into_iter().map(|value| Json::Str(value.into())).collect())
}

/// The release as the handler prints it: flags, name, versions, reasons, level.
fn release_json(release: &Release) -> Json {
    Json::Object(vec![
        ("isCascadeBump".to_owned(), Json::Bool(release.is_cascade_bump)),
        ("isDependencyBump".to_owned(), Json::Bool(release.is_dependency_bump)),
        ("isGroupBump".to_owned(), Json::Bool(release.is_group_bump)),
        ("name".to_owned(), Json::Str(release.name.clone())),
        ("newVersion".to_owned(), Json::Str(release.new_version.clone())),
        ("oldVersion".to_owned(), Json::Str(release.old_version.clone())),
        ("reasons".to_owned(), strings(release.reasons.iter().map(|reason| reason.as_str()))),
        ("type".to_owned(), Json::Str(release.bump.as_str().to_owned())),
    ])
}

/// `{ channel: { mode, prerelease, tag } }` as `buildContext` returns it: the channel's own `prerelease` (not the one
/// `pre.json` pins), and no `range`.
fn channel_json(channel: &super::channels::ResolvedChannel) -> Json {
    let mut fields = vec![("mode".to_owned(), Json::Str(channel.mode.clone()))];

    if let Some(prerelease) = &channel.prerelease {
        fields.push(("prerelease".to_owned(), Json::Str(prerelease.clone())));
    }

    fields.push(("tag".to_owned(), Json::Str(channel.tag.clone())));

    Json::Object(fields)
}

/// The text of stdout and whether the filtered list is empty. `Err` is a hand-over.
fn render(context: &Context, options: &Options) -> Result<(String, bool), String> {
    let releases = filtered(context, options)?;
    let mut fields = Vec::new();

    if let Some(branch) = &context.branch {
        fields.push(("branch".to_owned(), Json::Str(branch.clone())));
    }

    if let Some(channel) = &context.channel {
        fields.push(("channel".to_owned(), channel_json(channel)));
    }

    fields.push(("consumedChangeFiles".to_owned(), strings(context.plan.consumed_change_files.iter().cloned())));
    fields.push(("releases".to_owned(), Json::Array(releases.iter().map(|release| release_json(release)).collect())));
    fields.push(("warnings".to_owned(), strings(context.plan.warnings.iter().cloned())));

    Ok((format!("{}\n", json::stringify(&Json::Object(fields), "  ")), releases.is_empty()))
}

/// The answer as `(stderr, stdout, status)`, or the reason Node has to give it.
fn answer(args: &[String], command: Command) -> Result<(String, String, i32), String> {
    let options = parse(args, command).ok_or("flags this port does not take")?;
    let root = context::quiet_workspace_root()?;
    let request = Request {
        channel: options.channel.as_deref(),
        shape: Shape { skip_registry_lookup: true, strict: false },
        wants_branch: true,
    };
    let context = context::build(&root, &request).map_err(|decline| decline.code())?;
    let (stdout, empty) = render(&context, &options)?;

    if node_may_cut_short(stdout.len()) {
        return Err("a document Node may cut short on a pipe".to_owned());
    }

    Ok((context::unstable_notice(context.settings.acknowledge_unstable).to_owned(), stdout, i32::from(empty)))
}

fn run(command: Command, args: &[String], raw_args: &[OsString]) -> ! {
    match answer(args, command) {
        Ok((stderr, stdout, status)) => {
            // `stderr` is the unstable notice, which Node prints before the answer.
            write_streams_after_notice(command.name(), &stderr, &stdout, "");

            std::process::exit(status)
        }
        Err(reason) => crate::process::delegate_because(&reason, raw_args),
    }
}

/// Answer `vis release status --json` natively, or delegate to Node. Never returns.
pub fn run_status(args: &[String], raw_args: &[OsString]) -> ! {
    run(Command::Status, args, raw_args)
}

/// Answer `vis release plan` (not `--interactive`) natively, or delegate to Node. Never returns.
pub fn run_plan(args: &[String], raw_args: &[OsString]) -> ! {
    run(Command::Plan, args, raw_args)
}

#[cfg(test)]
mod tests {
    use super::super::plan::{Plan, Reason};
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    fn status(text: &str) -> Option<Options> {
        parse(&words(&format!("release status {text}")), Command::Status)
    }

    fn plan(text: &str) -> Option<Options> {
        parse(&words(&format!("release plan {text}")), Command::Plan)
    }

    fn options(bump: Option<&str>, channel: Option<&str>, filter: Option<&str>) -> Options {
        Options {
            bump: bump.map(str::to_owned),
            channel: channel.map(str::to_owned),
            filter: filter.map(str::to_owned),
        }
    }

    #[test]
    fn status_needs_json_and_takes_three_flags_once_each_in_either_form() {
        assert_eq!(status("--json"), Some(Options::default()));
        assert_eq!(
            status("--bump major,minor --json --channel=next --filter @ws/*"),
            Some(options(Some("major,minor"), Some("next"), Some("@ws/*")))
        );
        assert_eq!(status("--filter=a --json"), Some(options(None, None, Some("a"))));
    }

    #[test]
    fn plan_takes_channel_and_filter_only() {
        assert_eq!(plan(""), Some(Options::default()));
        assert_eq!(plan("--channel next --filter=a"), Some(options(None, Some("next"), Some("a"))));
    }

    #[test]
    fn everything_else_is_left_to_node() {
        for declined in [
            "",
            "--bump major",
            "--json --json",
            "--json=true",
            "--json --print-config",
            "--json --print-config=debug",
            "--json --bump",
            "--json --bump -x",
            "--json --bump a --bump b",
            "--json --channel",
            "--json --channel a --channel b",
            "--json --filter",
            "--json --filter a --filter b",
            "--json --first-release",
            "--json --bogus",
            "--json extra",
            "--json --colors",
        ] {
            assert_eq!(status(declined), None, "status {declined}");
        }

        for declined in [
            "--json",
            "--bump major",
            "-i",
            "--interactive",
            "--write",
            "--print-config",
            "--channel",
            "--channel a --channel b",
            "--filter",
            "extra",
        ] {
            assert_eq!(plan(declined), None, "plan {declined}");
        }

        assert_eq!(parse(&words("release status --json \u{FFFD}"), Command::Status), None);
    }

    #[test]
    fn the_bump_list_keeps_the_levels_and_ignores_the_rest() {
        assert_eq!(wanted_levels("major,minor"), vec![Bump::Major, Bump::Minor]);
        assert_eq!(wanted_levels(" patch , nope,,none"), vec![Bump::Patch, Bump::None]);
        assert!(wanted_levels("huge, ").is_empty());
    }

    fn release(name: &str, bump: Bump, reasons: &[Reason]) -> Release {
        Release {
            bump,
            change_files: Vec::new(),
            is_cascade_bump: false,
            is_dependency_bump: !reasons.contains(&Reason::Explicit),
            is_group_bump: false,
            name: name.to_owned(),
            new_version: "2.0.0".to_owned(),
            old_version: "1.0.0".to_owned(),
            reasons: reasons.to_vec(),
            sources: Vec::new(),
        }
    }

    fn context(releases: Vec<Release>) -> Context {
        Context {
            branch: None,
            channel: None,
            packages: Vec::new(),
            plan: Plan { consumed_change_files: Vec::new(), releases, warnings: Vec::new() },
            pre_mode: None,
            settings: Default::default(),
        }
    }

    #[test]
    fn the_document_leaves_out_what_node_leaves_out_and_keeps_empty_lists() {
        let (text, empty) = render(&context(Vec::new()), &Options::default()).unwrap();

        assert_eq!(text, "{\n  \"consumedChangeFiles\": [],\n  \"releases\": [],\n  \"warnings\": []\n}\n");
        assert!(empty);
    }

    #[test]
    fn the_filters_apply_in_order_and_the_other_lists_stay_whole() {
        let mut full = context(vec![
            release("@ws/a", Bump::Major, &[Reason::Explicit]),
            release("@ws/b", Bump::Patch, &[Reason::DependencyBumped, Reason::PeerDepMatch]),
            release("c", Bump::Patch, &[Reason::Explicit]),
        ]);

        full.plan.warnings.push("careful".to_owned());
        full.plan.consumed_change_files.push("/w/.vis/release/x.md".to_owned());
        full.branch = Some("main".to_owned());

        let names = |options: &Options| -> Vec<String> {
            filtered(&full, options).unwrap().iter().map(|release| release.name.clone()).collect()
        };

        assert_eq!(names(&Options::default()), ["@ws/a", "@ws/b", "c"]);
        assert_eq!(names(&options(Some("patch"), None, None)), ["@ws/b", "c"]);
        assert_eq!(names(&options(Some("bogus"), None, None)), ["@ws/a", "@ws/b", "c"]);
        assert_eq!(names(&options(Some("patch"), None, Some("@ws/*"))), ["@ws/b"]);
        assert!(filtered(&full, &options(None, None, Some("**"))).is_err());

        let (text, empty) = render(&full, &options(Some("major"), None, None)).unwrap();

        assert!(!empty);
        assert!(text.starts_with(
            "{\n  \"branch\": \"main\",\n  \"consumedChangeFiles\": [\n    \"/w/.vis/release/x.md\"\n  ],\n"
        ));
        assert!(text.ends_with("  \"warnings\": [\n    \"careful\"\n  ]\n}\n"));
        assert!(!text.contains("\"c\""));
    }

    #[test]
    fn a_release_prints_its_reasons_in_order() {
        let text = json::stringify(
            &release_json(&release("a", Bump::Minor, &[Reason::DependencyBumped, Reason::Explicit])),
            "",
        );

        assert_eq!(
            text,
            "{\"isCascadeBump\":false,\"isDependencyBump\":false,\"isGroupBump\":false,\"name\":\"a\",\"newVersion\":\"2.0.0\",\"oldVersion\":\"1.0.0\",\"reasons\":[\"DEPENDENCY_BUMPED\",\"EXPLICIT\"],\"type\":\"minor\"}"
        );
    }
}
