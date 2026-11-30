//! `vis release status` and `vis release plan` without `--interactive`: the native port of
//! `src/commands/release/status/handler.ts`, which `plan` calls with `json: true`. With `--json` both print the pending
//! plan as one JSON document: the branch, the channel, the change files the plan consumed (absolute paths), the releases with
//! their flags, reasons and versions, and the warnings. The plan comes from [`super::context`]; this module is the flags, the
//! filters, the document and the hand-over rule.
//!
//! Without `--json`, `status` prints plain logger lines (see [`render_human`] and [`super::console`]): the channel, the count,
//! the releases grouped by bump level, and the warnings, exit status 1 when the filtered list is empty.
//!
//! The document is `JSON.stringify(out, null, 2)`: `branch` and `channel` are left out when Node has none, the key order is
//! the one of the handler, and `consumedChangeFiles` and `warnings` are not filtered. The command exits with status 1 when the
//! filtered list is empty, after it printed the document.
//!
//! It answers only what it can print exactly, and hands everything else to Node before a byte is written (the unstable notice
//! included):
//!
//! - `--print-config[=…]`, an unknown, repeated or value-less flag, a positional word; for `plan` also `--json` and `--bump`
//!   (not options of `plan`), `--interactive` and `--write`;
//! - a `--filter` glob outside the subset [`super::glob`] reproduces;
//! - human output with a character [`super::console::line`] is not proved for;
//! - every input [`super::context`] declines, and a platform other than unix, a terminal, outside CI, or an output setting Node
//!   would trace (the launcher checks the same).

use std::ffi::OsString;

use super::config::Shape;
use super::console;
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
    /// `--json` (always on for `plan`, which Node runs as `status --json`).
    json: bool,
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
/// `release plan …`. `status` takes `--json` once, or none for the human output; `plan` has no such option and takes
/// neither `--json` nor `--bump`.
fn parse(args: &[String], command: Command) -> Option<Options> {
    // A lossy argv conversion turns invalid UTF-8 into U+FFFD. Node would see the raw bytes.
    if args.iter().any(|argument| argument.contains('\u{FFFD}')) {
        return None;
    }

    let mut options = Options { json: command == Command::Plan, ..Options::default() };
    let mut index = 2;

    while index < args.len() {
        if command == Command::Status && args[index] == "--json" {
            if options.json {
                return None;
            }

            options.json = true;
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

    Some(options)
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

/// What the human run prints: the lines of each stream, and whether the filtered list is empty.
struct Human {
    empty: bool,
    stderr: String,
    stdout: String,
}

/// The `flags` brackets of a release: `cascade`, `group`, and `dep-bump` unless the release is a cascade bump.
fn flag_suffix(release: &Release) -> String {
    let mut flags = Vec::new();

    if release.is_cascade_bump {
        flags.push("cascade");
    }

    if release.is_group_bump {
        flags.push("group");
    }

    if release.is_dependency_bump && !release.is_cascade_bump {
        flags.push("dep-bump");
    }

    if flags.is_empty() {
        String::new()
    } else {
        format!(" [{}]", flags.join(", "))
    }
}

/// The human output of the handler (`logger.info` is `console.info` on stdout, `logger.warn` is `console.warn` on stderr). `Err` is a hand-over: a line
/// with a character [`console::line`] does not take.
///
/// An empty list prints `No pending releases.` and the warnings; otherwise the channel, the count, an empty line, and for each of
/// `major`, `minor` and `patch` that holds releases a `  MAJOR:` line followed by `    name: old → new [flags]` lines (a `none`
/// release counts in the total and is not listed), then an empty line and the warnings.
fn render_human(context: &Context, options: &Options) -> Result<Human, String> {
    let releases = filtered(context, options)?;
    let mut human = Human { empty: releases.is_empty(), stderr: String::new(), stdout: String::new() };
    let warnings = &context.plan.warnings;

    let warn = |human: &mut Human| -> Result<(), String> {
        human.stderr.push_str(&console::line(&format!("{} warning(s):", warnings.len()))?);

        for warning in warnings {
            human.stderr.push_str(&console::line(&format!("  - {warning}"))?);
        }

        Ok(())
    };

    if releases.is_empty() {
        human.stdout.push_str(&console::line("No pending releases.")?);

        if !warnings.is_empty() {
            warn(&mut human)?;
        }

        return Ok(human);
    }

    if let Some(channel) = &context.channel {
        // The engine hands an empty prerelease over, so a prerelease here is never empty (Node tests it for truth).
        let preid = channel.prerelease.as_deref();

        human.stdout.push_str(&console::line(&format!(
            "Channel: {}{} | mode: {}",
            channel.tag,
            preid.map(|preid| format!(" (preid: {preid})")).unwrap_or_default(),
            channel.mode
        ))?);
    }

    human.stdout.push_str(&console::line(&format!("{} package(s) pending release:", releases.len()))?);
    human.stdout.push_str(&console::line("")?);

    for bump in [Bump::Major, Bump::Minor, Bump::Patch] {
        let group: Vec<&&Release> = releases.iter().filter(|release| release.bump == bump).collect();

        if group.is_empty() {
            continue;
        }

        human.stdout.push_str(&console::line(&format!("  {}:", bump.as_str().to_uppercase()))?);

        for release in group {
            human.stdout.push_str(&console::line(&format!(
                "    {}: {} \u{2192} {}{}",
                release.name,
                release.old_version,
                release.new_version,
                flag_suffix(release)
            ))?);
        }
    }

    if !warnings.is_empty() {
        human.stdout.push_str(&console::line("")?);
        warn(&mut human)?;
    }

    Ok(human)
}

/// The answer as `(notice, stderr, stdout, status)`, or the reason Node has to give it. The notice goes out ahead of the
/// rest, as `buildContext` prints it before any logger line.
fn answer(args: &[String], command: Command) -> Result<(String, String, String, i32), String> {
    let options = parse(args, command).ok_or("flags this port does not take")?;
    let root = context::quiet_workspace_root()?;
    let request = Request {
        channel: options.channel.as_deref(),
        shape: Shape { skip_registry_lookup: true, strict: false, reads_changelog: false },
        wants_branch: true,
    };
    let context = context::build(&root, &request).map_err(|decline| decline.code())?;
    let notice = context::unstable_notice(context.settings.acknowledge_unstable);

    if options.json {
        let (stdout, empty) = render(&context, &options)?;

        if node_may_cut_short(stdout.len()) {
            return Err("a document Node may cut short on a pipe".to_owned());
        }

        return Ok((notice.to_owned(), String::new(), stdout, i32::from(empty)));
    }

    let human = render_human(&context, &options)?;

    if node_may_cut_short(human.stdout.len()) {
        return Err("output Node may cut short on a pipe".to_owned());
    }

    Ok((notice.to_owned(), human.stderr, human.stdout, i32::from(human.empty)))
}

fn run(command: Command, args: &[String], raw_args: &[OsString]) -> ! {
    match answer(args, command) {
        Ok((notice, stderr, stdout, status)) => {
            write_streams_after_notice(command.name(), &notice, &stdout, &stderr);

            std::process::exit(status)
        }
        Err(reason) => crate::process::delegate_because(&reason, crate::process::Kind::of(&reason), raw_args),
    }
}

/// Answer `vis release status` natively, or delegate to Node. Never returns.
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
            json: true,
        }
    }

    fn json_only() -> Options {
        Options { json: true, ..Options::default() }
    }

    #[test]
    fn status_takes_json_and_three_flags_once_each_in_either_form() {
        assert_eq!(status("--json"), Some(json_only()));
        assert_eq!(status(""), Some(Options::default()));
        assert_eq!(
            status("--bump major --filter=@ws/*"),
            Some(Options { json: false, ..options(Some("major"), None, Some("@ws/*")) })
        );
        assert_eq!(
            status("--bump major,minor --json --channel=next --filter @ws/*"),
            Some(options(Some("major,minor"), Some("next"), Some("@ws/*")))
        );
        assert_eq!(status("--filter=a --json"), Some(options(None, None, Some("a"))));
    }

    #[test]
    fn plan_takes_channel_and_filter_only() {
        assert_eq!(plan(""), Some(json_only()));
        assert_eq!(plan("--channel next --filter=a"), Some(options(None, Some("next"), Some("a"))));
    }

    #[test]
    fn everything_else_is_left_to_node() {
        for declined in [
            "--json --json",
            "--json=true",
            "--json --print-config",
            "--json --print-config=debug",
            "--json --bump",
            "--bump",
            "--filter",
            "--bump major --bump minor",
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
            change_file_count: 0,
            change_files: Vec::new(),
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

        assert_eq!(names(&json_only()), ["@ws/a", "@ws/b", "c"]);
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

    fn human(context: &Context, options: &Options) -> (String, String, bool) {
        let human = render_human(context, options).unwrap();

        (human.stdout, human.stderr, human.empty)
    }

    #[test]
    fn the_human_output_groups_the_releases_by_level_and_counts_every_one() {
        let mut full = context(vec![
            release("@ws/a", Bump::Major, &[Reason::Explicit]),
            release("b", Bump::Patch, &[Reason::DependencyBumped]),
            release("c", Bump::Minor, &[Reason::Explicit]),
            release("d", Bump::None, &[Reason::Explicit]),
            release("e", Bump::Patch, &[Reason::Explicit]),
        ]);

        full.plan.releases[0].is_group_bump = true;
        full.plan.releases[1].is_cascade_bump = true;
        full.plan.releases[1].is_dependency_bump = true;
        full.plan.releases[4].is_group_bump = true;
        full.plan.releases[4].is_dependency_bump = true;

        let (stdout, stderr, empty) = human(&full, &Options::default());

        assert_eq!(
            stdout,
            "5 package(s) pending release:\n\n  MAJOR:\n    @ws/a: 1.0.0 \u{2192} 2.0.0 [group]\n  MINOR:\n    c: 1.0.0 \u{2192} 2.0.0\n  PATCH:\n    b: 1.0.0 \u{2192} 2.0.0 [cascade]\n    e: 1.0.0 \u{2192} 2.0.0 [group, dep-bump]\n"
        );
        assert!(stderr.is_empty());
        assert!(!empty);
    }

    #[test]
    fn warnings_follow_an_empty_line_on_stdout_and_print_on_stderr() {
        let mut full = context(vec![release("a", Bump::Major, &[Reason::Explicit])]);

        full.plan.warnings = vec!["careful".to_owned(), "very careful".to_owned()];

        let (stdout, stderr, _) = human(&full, &Options::default());

        assert_eq!(stdout, "1 package(s) pending release:\n\n  MAJOR:\n    a: 1.0.0 \u{2192} 2.0.0\n\n");
        assert_eq!(stderr, "2 warning(s):\n  - careful\n  - very careful\n");
    }

    #[test]
    fn an_empty_list_says_so_prints_the_warnings_and_is_empty() {
        let mut full = context(vec![release("a", Bump::Major, &[Reason::Explicit])]);

        full.plan.warnings = vec!["careful".to_owned()];

        let (stdout, stderr, empty) = human(&full, &options(Some("patch"), None, None));

        assert_eq!(stdout, "No pending releases.\n");
        assert_eq!(stderr, "1 warning(s):\n  - careful\n");
        assert!(empty);

        let (stdout, stderr, empty) = human(&context(Vec::new()), &Options::default());

        assert_eq!((stdout.as_str(), stderr.as_str(), empty), ("No pending releases.\n", "", true));
    }

    #[test]
    fn the_channel_line_names_the_tag_the_preid_when_there_is_one_and_the_mode() {
        let channel = |prerelease: Option<&str>| super::super::channels::ResolvedChannel {
            branch: "next".to_owned(),
            mode: "version-pr".to_owned(),
            overlapping: Vec::new(),
            prerelease: prerelease.map(str::to_owned),
            range: None,
            tag: "next".to_owned(),
        };
        let mut full = context(vec![release("a", Bump::Major, &[Reason::Explicit])]);

        full.channel = Some(channel(Some("rc")));
        assert!(human(&full, &Options::default())
            .0
            .starts_with("Channel: next (preid: rc) | mode: version-pr\n1 package"));

        full.channel = Some(channel(None));
        assert!(human(&full, &Options::default()).0.starts_with("Channel: next | mode: version-pr\n1 package"));

        // The channel line is not printed for an empty list.
        assert_eq!(human(&full, &options(Some("patch"), None, None)).0, "No pending releases.\n");
    }

    #[test]
    fn a_character_the_plain_output_is_not_proved_for_is_a_hand_over() {
        let mut full = context(vec![release("a", Bump::Major, &[Reason::Explicit])]);

        full.plan.warnings = vec!["caf\u{e9}".to_owned()];

        assert!(render_human(&full, &Options::default()).is_err());
    }
}
