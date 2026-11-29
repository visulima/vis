//! `vis update <packages...> --dry-run --no-catalog` — the native fast path for the preview of the package
//! manager's own update.
//!
//! The Node handler (`src/commands/update/handler.ts`) checks the package names for typosquats, asks the
//! manager for its version (`<manager> --version`, whose output only tells yarn classic from berry), maps the flags
//! to the manager's command line and, with `--dry-run`, prints `Would run: <command>` on stdout and stops. This
//! module answers that shape, in the contexts it can prove, and hands everything else to Node before any output:
//!
//! - flags: `--dry-run` and `--no-catalog` (both required: catalog mode and the ecosystem scan are Node's), and
//!   `-L`, `-r`, `-w`, `-D`, `-P`, `-g`, `--no-optional`, `--no-save`, `--no-typosquat-check`, each at most once, plus at
//!   most one `--filter`, one `--target` (`latest`, `minor` or `patch`, not with `-L`) and the options the manager's own
//!   update never reads (`--format`, `-y`, `--install`, `--security`, `--peer`, `--changelog`, `--prerelease`,
//!   `-l`, `--no-marshall-check`, `--no-actions`, `--no-docker`, `--no-gitlab`). Packages are plain `name[@spec]` or
//!   `@scope/name[@spec]`, at least one, none of them a typosquat of the blocklist. `-D` with `-P` is a usage error in
//!   Node;
//! - context, workspace root and config: the gates of `vis install` (`pm_run::setup`), and the working directory is
//!   the monorepo root: without one Node stops with an error;
//! - the manager's version: `<manager> --version` runs last, with Node's environment. A manager that is not found,
//!   exits non-zero or prints anything on stderr (Node lets that through to its own stderr) is Node's to report.
//!
//! The security-enforcement plugin acts on the typed command name, so `update` prints its notice and the alias `up`
//! does not. The resolver's warnings are plain lines on stderr after it.

use std::ffi::OsString;
use std::io::{self, Write};
use std::process::{exit, Stdio};

use vis_core::resolve::{resolve_update, UpdateOptions};

use crate::add::{is_typosquat, parse_package_argument};
use crate::pm_run::{filter_value, security_notices, setup, ManagerRun, Root};

/// What the flags asked for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Flags {
    /// The command was typed as `up`: Node's plugins match the typed name, so the alias runs none of them.
    alias: bool,
    dev: bool,
    filter: Option<String>,
    global: bool,
    latest: bool,
    no_optional: bool,
    no_save: bool,
    no_typosquat_check: bool,
    packages: Vec<String>,
    prod: bool,
    recursive: bool,
    target: Option<String>,
    workspace_root: bool,
}

/// The line to print, and the lines for stderr before it.
struct Plan {
    notices: Vec<String>,
    line: String,
}

/// Answer `vis update` natively, or delegate to Node. Never returns.
///
/// `raw` is the untouched argv, handed to Node as it arrived; `args` is the lossy view used for parsing.
pub fn run(args: &[String], raw: &[OsString]) -> ! {
    let Some(plan) = plan(args, raw) else {
        crate::process::delegate(raw);
    };

    let mut stderr = io::stderr().lock();

    for notice in &plan.notices {
        let _ = writeln!(stderr, "{notice}");
    }

    let _ = stderr.flush();

    drop(stderr);

    let mut stdout = io::stdout().lock();

    let _ = writeln!(stdout, "{}", plan.line);
    let _ = stdout.flush();

    exit(0)
}

/// The plan for this invocation, or `None` to delegate.
fn plan(args: &[String], raw: &[OsString]) -> Option<Plan> {
    let flags = parse(args)?;
    let setup = setup(args, raw)?;

    // Node stops with an error where it finds no monorepo root.
    if setup.root != Root::Here {
        return None;
    }

    if !flags.no_typosquat_check && flags.packages.iter().any(|package| is_typosquat(package)) {
        return None;
    }

    let mut notices = Vec::new();

    // The security-enforcement plugin acts on the typed command name `update`, not on its alias.
    if !flags.alias {
        notices.extend(security_notices(&setup.manager, &setup.cwd)?);
    }

    let run = ManagerRun {
        args: vec!["--version".to_owned()],
        bin: setup.manager.clone(),
        cwd: setup.cwd.clone(),
        notices: Vec::new(),
        root: Some(setup.cwd.clone()),
    };
    let version = manager_version(&run)?;

    let resolved = resolve_update(
        &setup.manager,
        &version,
        UpdateOptions {
            dev: flags.dev,
            filters: flags.filter.into_iter().collect(),
            global: flags.global,
            interactive: false,
            // `latest: options.latest || options.target === "latest"`.
            latest: flags.latest || flags.target.as_deref() == Some("latest"),
            no_optional: flags.no_optional,
            no_save: flags.no_save,
            packages: flags.packages,
            prod: flags.prod,
            recursive: flags.recursive,
            workspace_root: flags.workspace_root,
        },
    )
    .ok()?;

    notices.extend(resolved.warnings);

    let line = format!("Would run: {} {}", resolved.bin, resolved.args.join(" "));

    Some(Plan { notices, line: line.trim_end().to_owned() })
}

/// What `<manager> --version` printed, as `getPackageManagerVersion` reads it (`execFileSync`, trimmed). `None` where
/// Node would fail or print something of its own: a manager that cannot start, a non-zero exit, any stderr (Node's
/// child shares its stderr) or output that is not UTF-8.
fn manager_version(run: &ManagerRun) -> Option<String> {
    let output = run.command().stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).output().ok()?;

    if !output.status.success() || !output.stderr.is_empty() {
        return None;
    }

    Some(String::from_utf8(output.stdout).ok()?.trim().to_owned())
}

/// The flags and packages after `update` or `up`: exact tokens, each at most once. Anything else is `None`.
fn parse(args: &[String]) -> Option<Flags> {
    if !matches!(args.first().map(String::as_str), Some("update" | "up")) {
        return None;
    }

    let mut flags = Flags { alias: args[0] == "up", ..Flags::default() };
    let mut seen: Vec<&'static str> = Vec::new();
    let mut index = 1;

    while index < args.len() {
        let token = args[index].as_str();
        let key = match token {
            "-d" | "--dry-run" => "dry-run",
            "--no-catalog" => "no-catalog",
            "-D" | "--dev" => {
                flags.dev = true;
                "dev"
            }
            "-P" | "--prod" => {
                flags.prod = true;
                "prod"
            }
            "-g" | "--global" => {
                flags.global = true;
                "global"
            }
            "-L" | "--latest" => {
                flags.latest = true;
                "latest"
            }
            "-r" | "--recursive" => {
                flags.recursive = true;
                "recursive"
            }
            "-w" | "--workspace-root" => {
                flags.workspace_root = true;
                "workspace-root"
            }
            "--no-optional" => {
                flags.no_optional = true;
                "no-optional"
            }
            "--no-save" => {
                flags.no_save = true;
                "no-save"
            }
            "--no-typosquat-check" => {
                flags.no_typosquat_check = true;
                "no-typosquat-check"
            }
            // Options the manager's own update never reads. Both spellings of a negatable option share one key, so
            // `--install --no-install` is Node's.
            "-y" | "--yes" => "yes",
            "--install" | "--no-install" => "install",
            "--security" | "--no-security" => "security",
            "--peer" => "peer",
            "--changelog" => "changelog",
            "--prerelease" => "prerelease",
            "-l" | "--include-locked" => "include-locked",
            "--no-marshall-check" => "no-marshall-check",
            "--no-actions" => "no-actions",
            "--no-docker" => "no-docker",
            "--no-gitlab" => "no-gitlab",
            "--filter" => {
                index += 1;
                set_filter(&mut flags, args.get(index)?)?;
                index += 1;

                continue;
            }
            _ if token.starts_with("--filter=") => {
                set_filter(&mut flags, &token["--filter=".len()..])?;
                index += 1;

                continue;
            }
            "--format" | "--target" | "-t" => {
                index += 1;
                set_value(&mut flags, &mut seen, token, args.get(index)?)?;
                index += 1;

                continue;
            }
            _ if token.starts_with("--format=") || token.starts_with("--target=") => {
                let (name, value) = token.split_once('=')?;

                set_value(&mut flags, &mut seen, name, value)?;
                index += 1;

                continue;
            }
            // Any other flag, a bundle like `-Dg`, a value like `--latest=true`, and `--`.
            _ if token.starts_with('-') => return None,
            _ => {
                parse_package_argument(token)?;
                flags.packages.push(token.to_owned());
                index += 1;

                continue;
            }
        };

        // A repeated boolean reaches Node's handler as a list.
        if seen.contains(&key) {
            return None;
        }

        seen.push(key);
        index += 1;
    }

    // Without the preview Node runs the manager; without `--no-catalog` it may take the catalog path; without a
    // package it scans the ecosystems; `--dev` with `--prod` is a usage error.
    // `--target` replaces `-L`, which Node's option parser rejects together with it.
    if !seen.contains(&"dry-run")
        || !seen.contains(&"no-catalog")
        || flags.packages.is_empty()
        || (flags.dev && flags.prod)
        || (flags.latest && flags.target.is_some())
    {
        return None;
    }

    Some(flags)
}

/// The value of `--format` (any of its three, which only the catalog path reads) or `--target`, each at most once. A
/// value outside the list is a usage error or a path of Node's.
fn set_value(flags: &mut Flags, seen: &mut Vec<&'static str>, name: &str, value: &str) -> Option<()> {
    let (key, allowed): (&'static str, [&str; 3]) = match name {
        "--format" => ("format", ["table", "json", "minimal"]),
        _ => ("target", ["latest", "minor", "patch"]),
    };

    if seen.contains(&key) || !allowed.contains(&value) {
        return None;
    }

    seen.push(key);

    if key == "target" {
        flags.target = Some(value.to_owned());
    }

    Some(())
}

/// A second `--filter` replaces the first in Node, so only one is read.
fn set_filter(flags: &mut Flags, value: &str) -> Option<()> {
    if flags.filter.is_some() {
        return None;
    }

    flags.filter = Some(filter_value(value)?);

    Some(())
}

#[cfg(test)]
mod tests {
    use super::{parse, Flags};

    fn tokens(list: &[&str]) -> Vec<String> {
        list.iter().map(|item| (*item).to_owned()).collect()
    }

    const BASE: [&str; 2] = ["--dry-run", "--no-catalog"];

    fn with_base(head: &[&str], tail: &[&str]) -> Vec<String> {
        head.iter().chain(BASE.iter()).chain(tail.iter()).map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn the_preview_shape_parses_and_the_alias_is_remembered() {
        let flags = parse(&with_base(&["up", "react"], &["-L", "lodash@4", "--filter=app", "-r"])).unwrap();

        assert_eq!(
            flags,
            Flags {
                alias: true,
                filter: Some("app".into()),
                latest: true,
                packages: vec!["react".into(), "lodash@4".into()],
                recursive: true,
                ..Flags::default()
            }
        );
        assert!(parse(&with_base(&["update", "react"], &[])).is_some());
        assert!(parse(&tokens(&["update", "-d", "--no-catalog", "-g", "-w", "--no-optional", "--no-save", "react"]))
            .is_some());
        assert!(parse(&with_base(&["update", "--filter", "app", "react"], &[])).is_some());
    }

    #[test]
    fn options_the_managers_update_never_reads_parse() {
        let flags = parse(&with_base(
            &["update", "react"],
            &["--format", "json", "-y", "--no-install", "--security", "--peer", "--changelog", "--prerelease", "-l"],
        ))
        .unwrap();

        assert_eq!(flags.packages, vec!["react".to_owned()]);
        assert!(parse(&with_base(
            &["update", "react"],
            &["--no-marshall-check", "--no-actions", "--no-docker", "--no-gitlab"]
        ))
        .is_some());
        assert_eq!(
            parse(&with_base(&["update", "react"], &["--target=minor"])).unwrap().target.as_deref(),
            Some("minor")
        );
        assert_eq!(
            parse(&with_base(&["update", "react"], &["-t", "latest"])).unwrap().target.as_deref(),
            Some("latest")
        );
        assert!(parse(&with_base(&["update", "react"], &["--format=minimal"])).is_some());
    }

    #[test]
    fn everything_outside_the_shape_is_node() {
        // Not the preview, not without `--no-catalog`, no package.
        assert!(parse(&tokens(&["update", "react", "--no-catalog"])).is_none());
        assert!(parse(&tokens(&["update", "react", "--dry-run"])).is_none());
        assert!(parse(&with_base(&["update"], &[])).is_none());
        assert!(parse(&tokens(&["install", "react", "--dry-run", "--no-catalog"])).is_none());
        // Repeated flags and filters, a usage error, other flags and odd package words.
        assert!(parse(&with_base(&["update", "react"], &["-L", "--latest"])).is_none());
        assert!(parse(&with_base(&["update", "react"], &["--filter", "a", "--filter=b"])).is_none());
        assert!(parse(&with_base(&["update", "react"], &["-D", "-P"])).is_none());
        assert!(parse(&with_base(&["update", "react"], &["--filter"])).is_none());
        assert!(parse(&with_base(&["update", "react"], &["--filter", "-D"])).is_none());
        assert!(parse(&with_base(&["update", "react"], &["--filter="])).is_none());
        // A value outside the list, a missing value, a second one, and `--target` with `-L`.
        for odd in [
            &["--target"][..],
            &["--target", "major"],
            &["--target", "-D"],
            &["--target=latest", "--target", "minor"],
            &["--target", "minor", "-t", "patch"],
            &["--format", "json", "--format=table"],
            &["--format"],
            &["--target", "minor", "-L"],
            &["--install", "--no-install"],
            &["--security", "--no-security"],
            &["-y", "--yes"],
        ] {
            assert!(parse(&with_base(&["update", "react"], odd)).is_none(), "{odd:?}");
        }
        for odd in [
            "-i",
            "--interactive",
            "--rollback",
            "--ignore-release-age",
            "--format=yaml",
            "--target=major",
            "--include=react",
            "-Dg",
            "--latest=true",
            "--",
        ] {
            assert!(parse(&with_base(&["update", "react"], &[odd])).is_none(), "{odd}");
        }
        for word in ["./local", "react@", "git+https://example.test/a.git", "@scope", "ré"] {
            assert!(parse(&with_base(&["update", word], &[])).is_none(), "{word}");
        }
    }
}
