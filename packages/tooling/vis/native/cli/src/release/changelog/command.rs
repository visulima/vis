//! `vis release changelog` for the default formatter: the native port of `src/commands/release/changelog/handler.ts` over
//! `releaseChangelog` (`src/release/api.ts`). Node builds the read-only context (`readOnly: true`, without
//! `skipRegistryLookup`, like `release check`), renders one entry per planned release with the formatter the `changelog` key
//! names, and prints them. Nothing is written to disk.
//!
//! With `--json` the document is `JSON.stringify({ projectChangelogs }, null, 2)`, each entry `{ content, file, package }`. Without
//! it each entry is three logger lines on stdout (`# <package> → <file>`, an empty line, the content, an empty line), and a plan with
//! no release prints `No pending releases — no changelog entries to render.`. Both exit with status 1 when no release is planned.
//!
//! The formatter comes from the `changelog` key, which the key rule lets through for this command only and this module reads
//! with a default-deny rule: absent, `"default"`, `["default"]` and `["default", { … }]` (the options through
//! [`default::Options::from_value`]) are answered, and `false` too, where `resolveFormatter` returns a function that gives an
//! empty string for every release. Every other value (`github`, `conventional`, `keep-a-changelog`, a path, anything else) is a
//! hand-over.
//!
//! The date is the UTC day of the clock ([`super::date::today`]), taken once like Node's `toISOString().slice(0, 10)`.
//!
//! Everything is rendered before anything is printed, so a release the formatter cannot render exactly hands the whole command
//! to Node with nothing written. Further hand-overs, all before the first byte:
//!
//! - flags other than `--json`, `--channel <branch>` and `--filter <csv>`, each once: `--print-config[=…]`, an unknown, repeated
//!   or value-less flag, a positional word;
//! - a `--filter` glob outside the subset [`crate::release::glob`] reproduces (checked up front, even over an empty plan);
//! - a change file whose meta lines [`super::meta`] does not read exactly;
//! - human output with a control character other than a tab or a line break, which the plain logger is not proved for;
//! - one of the OIDC variables ([`crate::release::check`] explains why) and everything [`crate::release::context`] declines.

use std::ffi::OsString;

use serde_json::Value;

use super::date;
use super::default::{self, format_default, Options as FormatterOptions, Target};
use super::meta;
use crate::json::{self, Json};
use crate::output::{node_may_cut_short, write_streams_after_notice};
use crate::release::check::oidc_may_apply;
use crate::release::config::Shape;
use crate::release::console;
use crate::release::context::{self, Context, Request};
use crate::release::glob;
use crate::release::next_version::value_of;
use crate::release::plan::Release;

#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    channel: Option<String>,
    filter: Option<String>,
    json: bool,
}

/// The flags of the invocation (`release changelog …`), or `None` when Node must read them.
fn parse(args: &[String]) -> Option<Options> {
    // A lossy argv conversion turns invalid UTF-8 into U+FFFD. Node would see the raw bytes.
    if args.iter().any(|argument| argument.contains('\u{FFFD}')) {
        return None;
    }

    let mut options = Options::default();
    let mut index = 2;

    while index < args.len() {
        if args[index] == "--json" {
            if options.json {
                return None;
            }

            options.json = true;
            index += 1;
        } else if let Some(value) = value_of(args, &mut index, "--channel") {
            take(&mut options.channel, value)?;
        } else {
            let value = value_of(args, &mut index, "--filter")?;

            take(&mut options.filter, value)?;
        }
    }

    Some(options)
}

/// Stores a flag value once: a missing, empty or flag-like value and a repeat are Node's to read.
fn take(slot: &mut Option<String>, value: Option<String>) -> Option<()> {
    if slot.is_some() {
        return None;
    }

    *slot = Some(value?);

    Some(())
}

/// What `resolveFormatter` returns for the values this module answers.
#[derive(Debug, PartialEq, Eq)]
enum Formatter {
    /// `changelog: false`: every release renders as an empty string.
    Off,
    Default(FormatterOptions),
}

/// `resolveFormatter(setting)` for the values it reproduces; the reason otherwise.
fn formatter(setting: Option<&Value>) -> Result<Formatter, String> {
    let default = || Ok(Formatter::Default(FormatterOptions::default()));

    match setting {
        None => default(),
        Some(Value::String(name)) if name == "default" => default(),
        Some(Value::Bool(false)) => Ok(Formatter::Off),
        Some(Value::Array(items)) => match items.as_slice() {
            [Value::String(name)] if name == "default" => default(),
            [Value::String(name), options] if name == "default" => Ok(Formatter::Default(
                FormatterOptions::from_value(options).map_err(|hand_over| hand_over.to_string())?,
            )),
            _ => Err("a changelog formatter other than the default".to_owned()),
        },
        Some(_) => Err("a changelog formatter other than the default".to_owned()),
    }
}

/// The `--filter` list as the handler builds `projects`: split at commas, trimmed, empty pieces dropped. An empty list filters
/// nothing.
fn patterns(filter: Option<&str>) -> Vec<String> {
    filter
        .map(|text| {
            text.split(',').map(|piece| crate::js::trim(piece).to_owned()).filter(|piece| !piece.is_empty()).collect()
        })
        .unwrap_or_default()
}

/// The releases that survive `--filter`: `r.name === g || zeptomatch(g, r.name)` for some pattern. `Err` is a hand-over.
fn filtered<'a>(context: &'a Context, patterns: &[String]) -> Result<Vec<&'a Release>, String> {
    // Node never runs the matcher over an empty plan, but a pattern outside the subset is Node's whatever the list holds.
    for pattern in patterns {
        glob::matches(pattern, "").map_err(|hand_over| hand_over.to_string())?;
    }

    let mut kept = Vec::new();

    for release in &context.plan.releases {
        let mut wanted = patterns.is_empty();

        for pattern in patterns {
            if *pattern == release.name
                || glob::matches(pattern, &release.name).map_err(|hand_over| hand_over.to_string())?
            {
                wanted = true;

                break;
            }
        }

        if wanted {
            kept.push(release);
        }
    }

    Ok(kept)
}

/// One element of `projectChangelogs`.
struct Entry {
    content: String,
    file: String,
    package: String,
}

/// The change files of a release as the formatter reads them: the body after the meta lines, and the author.
fn change_files(context: &Context, release: &Release) -> Result<Vec<default::ChangeFile>, String> {
    let mut files = Vec::new();

    for path in &release.change_files {
        let Some(file) = context.change_files.iter().find(|file| &file.path == path) else {
            return Err("a change file of the plan that was not read".to_owned());
        };
        let (body, author) = meta::extract(&file.body).map_err(|hand_over| hand_over.to_string())?;

        files.push(default::ChangeFile { author, body });
    }

    Ok(files)
}

/// The entries for the releases that survive the filter, in plan order. `Err` is a hand-over.
fn entries(context: &Context, options: &Options, formatter: &Formatter, date: &str) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();

    for release in filtered(context, &patterns(options.filter.as_deref()))? {
        // `if (!pkg) continue`: a release of a package the graph does not hold prints nothing.
        let Some(package) = context.packages.iter().find(|package| package.name == release.name) else {
            continue;
        };
        let content = match formatter {
            Formatter::Off => String::new(),
            Formatter::Default(formatter_options) => format_default(
                &default::Context {
                    change_files: change_files(context, release)?,
                    date: date.to_owned(),
                    release: default::Release {
                        is_cascade_bump: release.is_cascade_bump,
                        is_dependency_bump: release.is_dependency_bump,
                        is_group_bump: release.is_group_bump,
                        name: release.name.clone(),
                        new_version: release.new_version.clone(),
                        old_version: release.old_version.clone(),
                        sources: release
                            .sources
                            .iter()
                            .map(|source| default::Source {
                                name: source.name.clone(),
                                new_version: source.new_version.clone(),
                            })
                            .collect(),
                    },
                    target: Target::Changelog,
                },
                formatter_options,
            )
            .map_err(|hand_over| hand_over.to_string())?,
        };

        let dir = package.dir.to_str().ok_or("a package directory that is not UTF-8")?;

        entries.push(Entry { content, file: format!("{dir}/CHANGELOG.md"), package: release.name.clone() });
    }

    Ok(entries)
}

/// `JSON.stringify({ projectChangelogs }, null, 2)` and a line break (`process.stdout.write`).
fn document(entries: &[Entry]) -> String {
    let items = entries
        .iter()
        .map(|entry| {
            Json::Object(vec![
                ("content".to_owned(), Json::Str(entry.content.clone())),
                ("file".to_owned(), Json::Str(entry.file.clone())),
                ("package".to_owned(), Json::Str(entry.package.clone())),
            ])
        })
        .collect();

    format!("{}\n", json::stringify(&Json::Object(vec![("projectChangelogs".to_owned(), Json::Array(items))]), "  "))
}

/// `logger.info(message)` for a message that may hold line breaks: `console.info` writes a single string as it is, a `%` included.
/// A control character other than a tab, a carriage return and a line break is not proved for.
fn info(message: &str) -> Result<String, String> {
    if message.chars().any(|character| character.is_control() && !matches!(character, '\t' | '\r' | '\n')) {
        return Err("a changelog with a control character the plain logger output is not proved for".to_owned());
    }

    Ok(format!("{message}\n"))
}

/// The logger lines of the handler: an entry is its heading, an empty line, the content and an empty line.
fn human(entries: &[Entry]) -> Result<String, String> {
    if entries.is_empty() {
        return console::line("No pending releases \u{2014} no changelog entries to render.");
    }

    let mut out = String::new();

    for entry in entries {
        for message in [
            format!("# {} \u{2192} {}", entry.package, entry.file),
            String::new(),
            entry.content.clone(),
            String::new(),
        ] {
            out.push_str(&info(&message)?);
        }
    }

    Ok(out)
}

/// The answer as `(notice, stdout, status)`, or the reason Node has to give it.
fn answer(args: &[String]) -> Result<(String, String, i32), String> {
    let options = parse(args).ok_or("flags this port does not take")?;

    if oidc_may_apply() {
        return Err("an OIDC variable that may make `buildContext` run the npm gate".to_owned());
    }

    let root = context::quiet_workspace_root()?;
    // Like `check`, `releaseChangelog` does not pass `skipRegistryLookup`, so the resolver of the release block runs.
    let request = Request {
        channel: options.channel.as_deref(),
        shape: Shape { skip_registry_lookup: false, strict: false, reads_changelog: true },
        wants_branch: false,
    };
    let context = context::build(&root, &request).map_err(|decline| decline.code())?;
    let formatter = formatter(context.settings.changelog.as_ref())?;
    let date = date::today().map_err(|hand_over| hand_over.to_string())?;
    let entries = entries(&context, &options, &formatter, &date)?;
    let stdout = if options.json { document(&entries) } else { human(&entries)? };

    if node_may_cut_short(stdout.len()) {
        return Err("output Node may cut short on a pipe".to_owned());
    }

    let notice = context::unstable_notice(context.settings.acknowledge_unstable).to_owned();

    Ok((notice, stdout, i32::from(entries.is_empty())))
}

/// Answer `vis release changelog` natively for the default formatter, or delegate to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    match answer(args) {
        Ok((notice, stdout, status)) => {
            write_streams_after_notice("release changelog", &notice, &stdout, "");

            std::process::exit(status)
        }
        Err(reason) => crate::process::delegate_because(&reason, crate::process::Kind::Parity, raw_args),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    fn flags(text: &str) -> Option<Options> {
        parse(&words(&format!("release changelog {text}")))
    }

    #[test]
    fn json_channel_and_filter_are_taken_once_each_in_either_form() {
        assert_eq!(flags(""), Some(Options::default()));
        assert_eq!(flags("--json"), Some(Options { json: true, ..Options::default() }));
        assert_eq!(
            flags("--channel next --filter=@ws/a,b --json"),
            Some(Options { channel: Some("next".to_owned()), filter: Some("@ws/a,b".to_owned()), json: true })
        );
    }

    #[test]
    fn everything_else_is_left_to_node() {
        for declined in [
            "--json --json",
            "--print-config",
            "--print-config=debug",
            "--channel",
            "--channel=",
            "--channel -x",
            "--channel a --channel=b",
            "--filter",
            "--filter a --filter b",
            "--bump major",
            "--no-json",
            "extra",
            "-j",
        ] {
            assert!(flags(declined).is_none(), "{declined}");
        }

        assert!(flags("\u{FFFD}").is_none());
    }

    #[test]
    fn the_changelog_key_is_read_with_a_default_deny_rule() {
        for answered in [None, Some(json!("default")), Some(json!(["default"])), Some(json!(["default", {}]))] {
            assert_eq!(
                formatter(answered.as_ref()),
                Ok(Formatter::Default(FormatterOptions::default())),
                "{answered:?}"
            );
        }

        assert_eq!(formatter(Some(&json!(false))), Ok(Formatter::Off));
        assert!(matches!(
            formatter(Some(&json!(["default", { "heading": "## {version}", "authorCredit": true }]))),
            Ok(Formatter::Default(options)) if options.author_credit && options.heading.as_deref() == Some("## {version}")
        ));

        for declined in [
            json!("github"),
            json!("conventional"),
            json!("conventionalcommits"),
            json!("keep-a-changelog"),
            json!("keepachangelog"),
            json!("./formatter.js"),
            json!(true),
            json!(null),
            json!(1),
            json!([]),
            json!(["github"]),
            json!(["./formatter.js", {}]),
            json!(["default", null]),
            json!(["default", []]),
            json!(["default", { "unknown": 1 }]),
            json!(["default", {}, 1]),
            json!([false]),
            json!({}),
        ] {
            assert!(formatter(Some(&declined)).is_err(), "{declined}");
        }
    }

    #[test]
    fn the_filter_list_is_split_trimmed_and_stripped_of_empty_pieces() {
        assert_eq!(patterns(None), Vec::<String>::new());
        assert_eq!(patterns(Some(" a , b,, c\u{a0}")), ["a", "b", "c"]);
        assert!(patterns(Some(" , ,")).is_empty());
    }

    fn entry(content: &str) -> Entry {
        Entry { content: content.to_owned(), file: "/w/a/CHANGELOG.md".to_owned(), package: "a".to_owned() }
    }

    #[test]
    fn the_document_lists_content_file_package_and_keeps_an_empty_list() {
        assert_eq!(document(&[]), "{\n  \"projectChangelogs\": []\n}\n");
        assert_eq!(
            document(&[entry("## 1.0.0\n<sub>d</sub>")]),
            "{\n  \"projectChangelogs\": [\n    {\n      \"content\": \"## 1.0.0\\n<sub>d</sub>\",\n      \"file\": \"/w/a/CHANGELOG.md\",\n      \"package\": \"a\"\n    }\n  ]\n}\n"
        );
    }

    #[test]
    fn an_entry_is_four_lines_and_an_empty_plan_says_so() {
        assert_eq!(human(&[entry("x\ny")]).unwrap(), "# a \u{2192} /w/a/CHANGELOG.md\n\nx\ny\n\n");
        assert_eq!(human(&[entry("")]).unwrap(), "# a \u{2192} /w/a/CHANGELOG.md\n\n\n\n");
        assert_eq!(human(&[]).unwrap(), "No pending releases \u{2014} no changelog entries to render.\n");
    }

    #[test]
    fn the_plain_logger_takes_percent_signs_tabs_and_carriage_returns_but_no_other_control_character() {
        assert!(human(&[entry("100% %s %% caf\u{e9}\ttab\rcr \u{2028}")]).is_ok());

        for declined in ["a\u{0}b", "\u{1b}[31mred", "bell\u{7}", "\u{85}"] {
            assert!(human(&[entry(declined)]).is_err(), "{declined:?}");
        }

        // The JSON document escapes them, so it needs no such rule.
        assert!(document(&[entry("a\u{0}b")]).contains("\\u0000"));
    }
}
