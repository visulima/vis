//! `vis toolchain use <tool>@<version>`: pin a version with the manager that serves the tool (`executeUse` in
//! `src/commands/toolchain/handler.ts`). The manager is found as `status` finds it, and the pin goes through its own command
//! (`proto pin`, `mise use`, `volta pin`, `asdf local`, `fnm use`, `corepack use`), which this starts. With `nvm`, a shell
//! function that cannot be started, `.nvmrc` is written instead. With `--dry-run` the command is printed and nothing runs.
//! Afterwards `engines.<tool>` of the root `package.json` is brought to the version when the field is already there, unless
//! `--no-engines` is given.
//!
//! Nothing is downloaded by this command: whatever a manager downloads is the manager's. The manager is started by name from
//! `PATH` in the workspace root with this process's streams and environment, exactly as Node starts it.
//!
//! The run is worked out before anything is printed or started, and goes to Node, before it prints anything, whenever one of
//! these holds:
//!
//! - the arguments are anything but one `<tool>@<version>` (a known tool, a version of letters, digits and `._+-`) with
//!   `--dry-run` and `--no-engines` at most once each: a missing or unparsable spec is a plain `Error` in Node, with a stack;
//! - the run is not in the context of the other `toolchain` commands (see [`crate::toolchain_cmd::context`]), the output is
//!   coloured, or a line may not fit pail's layout;
//! - the manager is an executable file with neither a `#!` line nor a binary header, which both sides may start differently;
//! - a write is needed (a run without `--dry-run` that mirrors the pin into `engines`, or writes `.nvmrc`) and the root
//!   `package.json` is not a file the strict reader reproduces (see [`crate::toolchain_write`]), or the directory or `.nvmrc`
//!   cannot be written.
//!
//! One case stays outside that: a manager that leaves the `package.json` unreadable behind it. Node then warns with the text
//! of its JSON parser, which this cannot give; the warning here names the file and the repair and leaves the parser's words out.
//!
//! Every manager found is asked for `--version` first, as Node does (a read-only query that Node repeats after a hand-over).

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::fs_write::{open_for_write, overwrite};
use crate::pail::{Layout, Level};
use crate::process::{delegate_because, Kind};
use crate::toolchain_cmd::{context, find_installed_managers, layout, Context, MANAGERS};
use crate::toolchain_run::{all_fit, printed_join, starts_the_same, use_invocation, Session};
use crate::toolchain_status::{normalize_tool, probe_managers, resolve_manager, Pin, Resolved, Source};
use crate::toolchain_write::{self, Read};

/// The words of the arguments after `toolchain use`.
struct Words {
    tool: &'static str,
    version: String,
    dry_run: bool,
    engines: bool,
}

/// `parseUseArgument` for a spec of plain characters, and the two flags.
fn parse(args: &[String]) -> Option<Words> {
    let mut spec = None;
    let (mut dry_run, mut no_engines) = (false, false);

    for word in args.get(2..)? {
        let seen = match word.as_str() {
            "--dry-run" => &mut dry_run,
            "--no-engines" => &mut no_engines,
            _ if spec.is_none() && !word.starts_with('-') => {
                spec = Some(word.as_str());
                continue;
            }
            _ => return None,
        };

        if std::mem::replace(seen, true) {
            return None;
        }
    }

    // `^([a-z][\w-]*)@(.+)$`: the first `@` ends the tool, which is letters, digits, `_` and `-`.
    let (name, version) = spec?.split_once('@')?;
    let name_is_plain = name.bytes().next().is_some_and(|byte| byte.is_ascii_alphabetic())
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'));
    let version_is_plain = !version.is_empty()
        && version.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'+' | b'-'));

    if !name_is_plain || !version_is_plain {
        return None;
    }

    Some(Words { tool: normalize_tool(name).ok()??, version: version.to_owned(), dry_run, engines: !no_engines })
}

/// The warnings `mirror_engines` may print for a `package.json` the strict reader declines (it names the root, so it is a message
/// the layout has to be able to print before anything starts).
fn unreadable_warnings(root: &Path, tool: &str) -> [String; 2] {
    let path = root.join("package.json");

    [
        format!(
            "Could not update engines.{tool}: {} is not valid JSON \u{2014} fix it before running `vis toolchain use`.",
            path.display()
        ),
        format!(
            "Could not update engines.{tool}: {} holds JSON this cannot rewrite exactly \u{2014} edit it by hand.",
            path.display()
        ),
    ]
}

/// What Node does with a `package.json` a manager has left that the strict reader declines (see [`crate::json`]): it reads it with
/// `JSON.parse` and has something to say only for a file that is not JSON, or one whose `engines.<tool>` it would rewrite, where this
/// can only name the file and the repair.
fn mirror_unreadable(session: &mut Session, root: &Path, tool: &str, version: &str) {
    let [invalid, inexact] = unreadable_warnings(root, tool);
    let parsed = std::fs::read(root.join("package.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());

    match parsed {
        None => session.say(Level::Warning, &invalid),
        // `pkg.engines` of `null` throws, and the handler warns with the message of the TypeError.
        Some(serde_json::Value::Null) => {
            session.say(
                Level::Warning,
                &format!("Could not update engines.{tool}: Cannot read properties of null (reading 'engines')"),
            );
        }
        Some(document) => {
            let current = document.get("engines").and_then(|engines| engines.get(tool));

            if current.is_some_and(|value| value.as_str() != Some(version)) {
                session.say(Level::Warning, &inexact);
            }
        }
    }
}

/// Brings `engines.<tool>` to the version after a pin that succeeded, as `updateEnginesField` does, and says so.
fn mirror_engines(session: &mut Session, root: &Path, tool: &str, version: &str) {
    let path = root.join("package.json");

    // `isAccessibleSync`: a dangling link is not there.
    if !path.exists() {
        return;
    }

    let manifest = match toolchain_write::read(root) {
        Some(Read::Found(manifest)) => manifest,
        Some(Read::Missing) => return,
        None => return mirror_unreadable(session, root, tool, version),
    };

    if let Some(body) = manifest.with_engine(tool, version) {
        match toolchain_write::write_atomic(&path, &body) {
            Ok(()) => session.say(Level::Success, &format!("Updated package.json engines.{tool} \u{2192} {version}.")),
            Err(error) => session.say(Level::Warning, &format!("Could not update engines.{tool}: {error}")),
        }
    }
}

/// Everything a run does, decided before it starts.
enum Plan {
    /// Lines only: an error with status 1, or a dry run.
    Lines { lines: Vec<(Level, String)>, code: i32 },
    /// `.nvmrc`, which nvm cannot be asked to write.
    Nvmrc { lines: Vec<(Level, String)>, path: PathBuf, version: String },
    /// A manager is started, and `engines` is brought to the version afterwards when it is asked for.
    Manager {
        lines: Vec<(Level, String)>,
        bin: &'static str,
        args: Vec<String>,
        tool: &'static str,
        version: String,
        engines: bool,
    },
}

fn say(level: Level, message: impl Into<String>) -> (Level, String) {
    (level, message.into())
}

/// The lines and the action for the manager a pin resolved to.
fn decide(words: &Words, root: &Path, manager: &Resolved) -> Option<Plan> {
    let (tool, version) = (words.tool, words.version.as_str());

    if manager.name == "none" {
        return Some(Plan::Lines {
            lines: vec![say(
                Level::Error,
                format!("No manager can pin {tool}. Install one of: {}.", MANAGERS.join(", ")),
            )],
            code: 1,
        });
    }

    if !manager.installed {
        let note = manager.note.as_deref().unwrap_or_default();

        return Some(Plan::Lines {
            lines: vec![say(
                Level::Error,
                format!("The best manager for {tool} ({}) is not on PATH. {note}", manager.name),
            )],
            code: 1,
        });
    }

    // Only a `packageManager` pin resolves to `self-activate`, and a pin typed here never does.
    if manager.name == "self-activate" {
        return None;
    }

    let Some(invocation) = use_invocation(manager.name, tool, version) else {
        let message = format!(
            "{} cannot pin {tool}. Use a different manager, or set `toolchain.tools.{tool}` in vis.config.ts.",
            manager.name
        );

        return Some(Plan::Lines { lines: vec![say(Level::Error, message)], code: 1 });
    };

    // An empty command is nvm's: there is nothing to start, but `.nvmrc` can be written.
    if invocation.args.is_empty() {
        if manager.name != "nvm" || tool != "node" {
            return None;
        }

        let (path, text) = printed_join(root, ".nvmrc")?;
        let mut lines = vec![say(Level::Info, format!("\u{2192} Writing {text}..."))];

        if words.dry_run {
            lines.push(say(Level::Notice, format!("  Would write {version} to .nvmrc")));

            return Some(Plan::Lines { lines, code: 0 });
        }

        lines.push(say(Level::Success, format!("Wrote {version} to .nvmrc.")));
        lines
            .push(say(Level::Notice, "  nvm is a shell function \u{2014} run `nvm use` to activate it in this shell."));

        return Some(Plan::Nvmrc { lines, path, version: version.to_owned() });
    }

    if !starts_the_same(invocation.bin, root) {
        return None;
    }

    let mut lines = vec![say(Level::Info, format!("$ {} {}", invocation.bin, invocation.args.join(" ")))];

    if let Some((file, hint)) = &invocation.change {
        lines.push(say(Level::Notice, format!("  Will update {file} \u{2014} {hint}")));
    }

    if words.dry_run {
        return Some(Plan::Lines { lines, code: 0 });
    }

    Some(Plan::Manager {
        lines,
        bin: invocation.bin,
        args: invocation.args,
        tool,
        version: version.to_owned(),
        engines: words.engines,
    })
}

/// The plan of `vis toolchain use`, with the layout it prints in and the root, or `None` when Node must answer.
fn plan(args: &[String]) -> Option<(Layout, PathBuf, Plan)> {
    let words = parse(args)?;
    let Context { root, preferred, .. } = context(&env::current_dir().ok()?)?;
    let layout = layout(args)?;

    if layout.colour {
        return None;
    }

    let detected = find_installed_managers(&root)?;

    let pin = Pin { tool: words.tool, version: words.version.clone(), source: Source::Config };
    let plan = decide(&words, &root, &resolve_manager(&pin, &detected, preferred.as_deref()))?;

    // A run that mirrors the pin must start from a package.json it reads exactly, in a directory it can write to.
    if let Plan::Manager { engines: true, .. } = &plan {
        if let Read::Found(_) = toolchain_write::read(&root)? {
            if !toolchain_write::directory_is_writable(&root) {
                return None;
            }
        }
    }

    // `writeFile` follows a link and fails on a directory: only a file, or a name that is free, is written here.
    if let Plan::Nvmrc { path, .. } = &plan {
        if path.symlink_metadata().is_ok() && !path.metadata().is_ok_and(|metadata| metadata.is_file()) {
            return None;
        }
    }

    let mut messages = match &plan {
        Plan::Lines { lines, .. } | Plan::Nvmrc { lines, .. } | Plan::Manager { lines, .. } => lines.clone(),
    };

    if let Plan::Manager { tool, version, engines, .. } = &plan {
        messages.push(say(Level::Success, format!("Pinned {tool} to {version}.")));
        messages.push(say(Level::Success, format!("Updated package.json engines.{tool} \u{2192} {version}.")));

        // The warnings name the root: one that cannot be printed (not plain ASCII) is Node's before anything starts.
        if *engines {
            messages.extend(unreadable_warnings(&root, tool).into_iter().map(|text| say(Level::Warning, text)));
        }
    }

    if !all_fit(layout, &messages) {
        return None;
    }

    // Node asks every manager it finds for its version before it does anything else; here it is the last check, so that a run
    // that goes to Node has started nothing but read-only queries.
    probe_managers(&detected)?;

    Some((layout, root, plan))
}

/// Answers `vis toolchain use <tool>@<version>` natively or hands the whole invocation to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let Some((layout, root, plan)) = plan(args) else {
        delegate_because("a `toolchain use` shape the binary does not answer", Kind::Parity, raw_args)
    };
    let mut session = Session::new(layout, "toolchain use");

    match plan {
        Plan::Lines { lines, code } => {
            for (level, message) in &lines {
                session.say(*level, message);
            }

            session.end(code)
        }
        Plan::Nvmrc { lines, path, version } => {
            // Opened before anything is printed: a refusal (a permission, a missing directory) is Node's to report.
            let Ok(mut file) = open_for_write(&path) else {
                delegate_because("a `.nvmrc` that cannot be opened for writing", Kind::Parity, raw_args)
            };

            session.say(lines[0].0, &lines[0].1);

            if let Err(error) = overwrite(&mut file, &format!("{version}\n")) {
                session.say(Level::Error, &format!("Failed to write .nvmrc: {error}"));
                session.end(1);
            }

            for (level, message) in &lines[1..] {
                session.say(*level, message);
            }

            session.end(0)
        }
        Plan::Manager { lines, bin, args, tool, version, engines } => {
            for (level, message) in &lines {
                session.say(*level, message);
            }

            let status = session.start(bin, &args, &root);

            if status != 0 {
                session.end(status);
            }

            session.say(Level::Success, &format!("Pinned {tool} to {version}."));

            if engines {
                mirror_engines(&mut session, &root, tool, &version);
            }

            session.end(0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(rest: &[&str]) -> Vec<String> {
        ["toolchain", "use"].iter().chain(rest).map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn a_warning_that_names_a_root_the_layout_cannot_print_is_nodes() {
        let layout = Layout { width: 80, colour: false };

        assert!(all_fit(
            layout,
            &unreadable_warnings(Path::new("/tmp/ws"), "node").map(|text| say(Level::Warning, text))
        ));
        assert!(!all_fit(
            layout,
            &unreadable_warnings(Path::new("/tmp/w\u{e9}s"), "node").map(|text| say(Level::Warning, text))
        ));
        assert!(!all_fit(
            layout,
            &unreadable_warnings(Path::new("/tmp/w\ts"), "node").map(|text| say(Level::Warning, text))
        ));
    }

    #[test]
    fn a_spec_is_a_known_tool_and_a_plain_version() {
        let parsed = parse(&words(&["node@22.13.0"])).unwrap();

        assert_eq!(
            (parsed.tool, parsed.version.as_str(), parsed.dry_run, parsed.engines),
            ("node", "22.13.0", false, true)
        );

        let parsed = parse(&words(&["--no-engines", "RUSTC@1.80.0+x", "--dry-run"])).unwrap();

        assert_eq!(
            (parsed.tool, parsed.version.as_str(), parsed.dry_run, parsed.engines),
            ("rust", "1.80.0+x", true, false)
        );

        for rejected in [
            &[][..],
            &["node"],
            &["node@"],
            &["@22"],
            &["unknown@22"],
            &["22@22"],
            &["node@22", "pnpm@10"],
            &["node@22", "--dry-run", "--dry-run"],
            &["node@22", "--engines"],
            &["node@22", "--dry-run=true"],
            &["node@^22"],
            &["node@22 x"],
            &["--", "node@22"],
            &["n\u{f6}de@22"],
        ] {
            assert!(parse(&words(rejected)).is_none(), "{rejected:?}");
        }
    }
}
