//! `vis release ci plan`: the native port of `src/commands/release/ci/plan/handler.ts`. It prints the plan as one JSON
//! document (`mode`, the package names and the releases), and, when `$GITHUB_OUTPUT` names a file, appends three blocks to it:
//! `mode=…`, `packages=…` (the names joined with commas) and `json<<__VIS_RELEASE_EOF__` … `__VIS_RELEASE_EOF__` (the compact
//! document). The plan comes from [`super::context`].
//!
//! It answers only what it can print exactly, and hands everything else to Node before a byte is written or appended (the
//! unstable notice included). A run that appended to the file is committed: nothing after that point may hand the run over, or
//! Node would append a second time.
//!
//! - any argument at all (`--print-config[=…]`, an unknown flag, a positional word);
//! - a `$GITHUB_OUTPUT` that is a relative path (Node resolves it against its own working directory), is not valid UTF-8, names
//!   a directory or a file under a missing directory, or is otherwise not appendable (Node warns about it through pail);
//! - every input [`super::context`] declines, and a platform other than unix, a terminal, outside CI, or an output setting Node
//!   would trace (the launcher checks the same).

use std::env;
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::config::Shape;
use super::context::{self, Context, Request};
use crate::json::{self, Json};
use crate::output::{node_may_cut_short, write_streams_after_notice};

/// What the handler prints and appends.
struct Document {
    /// `JSON.stringify(out, null, 2)`, and the newline `process.stdout.write` gets.
    pretty: String,
    /// The text appended to `$GITHUB_OUTPUT`.
    output: String,
}

fn strings(values: impl IntoIterator<Item = impl Into<String>>) -> Json {
    Json::Array(values.into_iter().map(|value| Json::Str(value.into())).collect())
}

/// `out` of the handler, in its key order, and the lines `$GITHUB_OUTPUT` gets.
fn document(context: &Context) -> Document {
    let releases = &context.plan.releases;
    let mode = if releases.is_empty() {
        "nothing"
    } else if context.channel.as_ref().is_some_and(|channel| channel.mode == "version-pr") {
        "version-pr"
    } else {
        "publish"
    };
    let names: Vec<&str> = releases.iter().map(|release| release.name.as_str()).collect();
    let mut fields = Vec::new();

    if let Some(channel) = &context.channel {
        fields.push(("channel".to_owned(), Json::Str(channel.tag.clone())));
    }

    fields.push(("mode".to_owned(), Json::Str(mode.to_owned())));
    fields.push(("packages".to_owned(), strings(names.iter().copied())));
    fields.push((
        "plan".to_owned(),
        Json::Array(
            releases
                .iter()
                .map(|release| {
                    Json::Object(vec![
                        ("isCascadeBump".to_owned(), Json::Bool(release.is_cascade_bump)),
                        ("isDependencyBump".to_owned(), Json::Bool(release.is_dependency_bump)),
                        ("isGroupBump".to_owned(), Json::Bool(release.is_group_bump)),
                        ("name".to_owned(), Json::Str(release.name.clone())),
                        ("newVersion".to_owned(), Json::Str(release.new_version.clone())),
                        ("oldVersion".to_owned(), Json::Str(release.old_version.clone())),
                        ("type".to_owned(), Json::Str(release.bump.as_str().to_owned())),
                    ])
                })
                .collect(),
        ),
    ));

    if let Some(prerelease) = context.channel.as_ref().and_then(|channel| channel.prerelease.as_ref()) {
        fields.push(("prerelease".to_owned(), Json::Str(prerelease.clone())));
    }

    fields.push(("warnings".to_owned(), strings(context.plan.warnings.iter().cloned())));

    let out = Json::Object(fields);

    Document {
        pretty: format!("{}\n", json::stringify(&out, "  ")),
        output: format!(
            "mode={mode}\npackages={}\njson<<__VIS_RELEASE_EOF__\n{}\n__VIS_RELEASE_EOF__\n",
            names.join(","),
            json::stringify(&out, "")
        ),
    }
}

/// `$GITHUB_OUTPUT` as the handler reads it: unset or empty is no file (an empty string is falsy). `Err` is a value Node
/// resolves or reports in ways this module does not reproduce.
fn output_file(value: Option<OsString>) -> Result<Option<PathBuf>, &'static str> {
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let path = PathBuf::from(value);

    if path.to_str().is_none() {
        return Err("a $GITHUB_OUTPUT that is not UTF-8");
    }

    if !path.is_absolute() {
        return Err("a relative $GITHUB_OUTPUT");
    }

    Ok(Some(path))
}

/// `appendFileSync(path, text)`: open for appending, creating the file, write all of it. A failure to open wrote nothing. A
/// failure to write cuts the file back to the length it had, so the run can still be handed over without a duplicate, but
/// only when nothing else was appended meanwhile: the file is shared with the other steps of a job, and their records stay.
fn append(path: &Path, text: &str) -> std::io::Result<()> {
    let mut file = OpenOptions::new().append(true).create(true).open(path)?;
    let length = file.metadata()?.len();
    let mut written = 0;

    let result = (|| {
        while written < text.len() {
            written += file.write(&text.as_bytes()[written..])?;
        }

        file.flush()
    })();

    if result.is_err() && file.metadata().is_ok_and(|metadata| metadata.len() == length + written as u64) {
        let _ = file.set_len(length);
    }

    result
}

/// The answer as `(stderr, stdout)`, with the file already appended to, or the reason Node has to give it.
fn answer(args: &[String], github_output: Option<OsString>) -> Result<(String, String), String> {
    if args.len() != 3 || args.iter().any(|argument| argument.contains('\u{FFFD}')) {
        return Err("flags this port does not take".to_owned());
    }

    let file = output_file(github_output)?;
    let root = context::quiet_workspace_root()?;
    let request = Request {
        channel: None,
        shape: Shape { skip_registry_lookup: true, strict: false, reads_changelog: false },
        wants_branch: false,
    };
    let context = context::build(&root, &request).map_err(|decline| decline.code())?;
    let document = document(&context);

    // Every reason to hand the run over comes before the append.
    if node_may_cut_short(document.pretty.len()) {
        return Err("a document Node may cut short on a pipe".to_owned());
    }

    if let Some(file) = file {
        append(&file, &document.output).map_err(|error| format!("$GITHUB_OUTPUT cannot be appended to: {error}"))?;
    }

    Ok((context::unstable_notice(context.settings.acknowledge_unstable).to_owned(), document.pretty))
}

/// Answer `vis release ci plan` natively, or delegate to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    match answer(args, env::var_os("GITHUB_OUTPUT")) {
        Ok((stderr, stdout)) => {
            // `stderr` is the unstable notice, which Node prints before the answer.
            write_streams_after_notice("release ci plan", &stderr, &stdout, "");

            std::process::exit(0)
        }
        Err(reason) => crate::process::delegate_because(&reason, crate::process::Kind::of(&reason), raw_args),
    }
}

#[cfg(test)]
mod tests {
    use super::super::channels::ResolvedChannel;
    use super::super::plan::{Plan, Reason, Release};
    use super::super::Bump;
    use super::*;

    fn release(name: &str) -> Release {
        Release {
            bump: Bump::Minor,
            change_files: Vec::new(),
            is_cascade_bump: false,
            is_dependency_bump: false,
            is_group_bump: false,
            name: name.to_owned(),
            new_version: "1.1.0".to_owned(),
            old_version: "1.0.0".to_owned(),
            reasons: vec![Reason::Explicit],
            sources: Vec::new(),
        }
    }

    fn context(releases: Vec<Release>, channel: Option<ResolvedChannel>) -> Context {
        Context {
            branch: None,
            change_file_count: 0,
            change_files: Vec::new(),
            channel,
            packages: Vec::new(),
            plan: Plan { consumed_change_files: Vec::new(), releases, warnings: vec!["w".to_owned()] },
            pre_mode: None,
            settings: Default::default(),
        }
    }

    fn channel(mode: &str, prerelease: Option<&str>) -> ResolvedChannel {
        ResolvedChannel {
            branch: "next".to_owned(),
            mode: mode.to_owned(),
            overlapping: Vec::new(),
            prerelease: prerelease.map(str::to_owned),
            range: None,
            tag: "next".to_owned(),
        }
    }

    #[test]
    fn an_empty_plan_is_nothing_and_has_no_channel_keys() {
        let document = document(&context(Vec::new(), None));

        assert_eq!(
            document.pretty,
            "{\n  \"mode\": \"nothing\",\n  \"packages\": [],\n  \"plan\": [],\n  \"warnings\": [\n    \"w\"\n  ]\n}\n"
        );
        assert_eq!(
            document.output,
            "mode=nothing\npackages=\njson<<__VIS_RELEASE_EOF__\n{\"mode\":\"nothing\",\"packages\":[],\"plan\":[],\"warnings\":[\"w\"]}\n__VIS_RELEASE_EOF__\n"
        );
    }

    #[test]
    fn the_mode_follows_the_channel_and_the_key_order_is_the_handler_s() {
        let publish =
            document(&context(vec![release("a"), release("@s/b")], Some(channel("auto-publish", Some("beta")))));
        let version_pr = document(&context(vec![release("a")], Some(channel("version-pr", None))));

        assert!(publish.output.starts_with(
            "mode=publish\npackages=a,@s/b\njson<<__VIS_RELEASE_EOF__\n{\"channel\":\"next\",\"mode\":\"publish\","
        ));
        assert!(publish.output.contains("\"type\":\"minor\"}],\"prerelease\":\"beta\",\"warnings\":[\"w\"]}\n"));
        assert!(!publish.output.contains("reasons"));
        assert!(version_pr.output.starts_with("mode=version-pr\n"));
        assert!(!version_pr.output.contains("prerelease"));
    }

    #[test]
    fn the_variable_is_a_file_only_when_it_is_a_non_empty_absolute_path() {
        assert_eq!(output_file(None), Ok(None));
        assert_eq!(output_file(Some(OsString::new())), Ok(None));
        let absolute = env::temp_dir().join("out");

        assert_eq!(output_file(Some(absolute.clone().into_os_string())), Ok(Some(absolute)));
        assert!(output_file(Some(OsString::from("out"))).is_err());
        assert!(output_file(Some(OsString::from("./out"))).is_err());
    }

    #[test]
    fn appending_adds_to_the_end_creates_the_file_and_fails_without_a_directory() {
        let directory = env::temp_dir().join(format!("vis-release-ci-plan-{}", std::process::id()));

        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();

        let file = directory.join("output");

        append(&file, "a=1\n").unwrap();
        append(&file, "b=2\n").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "a=1\nb=2\n");

        // Existing text with no trailing newline is continued, not repaired.
        std::fs::write(&file, "x=1").unwrap();
        append(&file, "y=2\n").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "x=1y=2\n");

        assert!(append(&directory.join("missing").join("output"), "a=1\n").is_err());
        assert!(append(&directory, "a=1\n").is_err());

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn any_argument_is_left_to_node() {
        for args in [
            "release ci plan --print-config",
            "release ci plan --print-config=debug",
            "release ci plan x",
            "release ci plan --json",
        ] {
            let words: Vec<String> = args.split_whitespace().map(str::to_owned).collect();

            assert!(answer(&words, None).is_err(), "{args}");
        }
    }
}
