//! `vis update` — the native fast path for the preview of the package manager's own update
//! (`<packages...> --dry-run --no-catalog`) and for the refusal of a blanket `--latest` without a terminal.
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
//!   Without packages the preview is `Would run: <manager> update` and needs `--no-actions --no-docker --no-gitlab`: with
//!   one of the ecosystems left on Node scans the repository for references and asks the registries about them. The
//!   typosquat check reads the dependencies in `package.json` instead of the package names;
//! - `--rollback` without packages, where there is no backup to restore (see [`rollback`]); the other flags are ignored
//!   after it, as in Node;
//! - the refusal: `update -L` (or `--target latest`) without packages, `--dry-run`, `--yes` or `--interactive` (the same
//!   flags as above, except `--no-catalog` is not needed): Node checks `package.json` for typosquats, prints the
//!   security notice and then, in a context without a terminal, two lines on stderr and exits with 1. It never asks the
//!   manager for its version, and its first line is coloured, so it is only answered where no colour is on;
//! - context, workspace root and config: the gates of `vis install` (`pm_run::setup`), and the working directory is
//!   the monorepo root: without one Node stops with an error;
//! - the manager's version: `<manager> --version` runs last, with Node's environment. A manager that is not found,
//!   exits non-zero or prints anything on stderr (Node lets that through to its own stderr) is Node's to report.
//!
//! The security-enforcement plugin acts on the typed command name, so `update` prints its notice and the alias `up`
//! does not. The resolver's warnings are plain lines on stderr after it.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::{exit, Stdio};

use vis_core::resolve::{resolve_update, UpdateOptions};

use crate::add::{is_typosquat, parse_package_argument};
use crate::install::typosquat_scan;
use crate::pm_run::{
    filter_value, security_notices, setup_allowing_outside_ci, term_is_plain, ManagerRun, OutsideCi, Root,
};
use crate::typosquat::Scan;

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
    shape: Shape,
    target: Option<String>,
    workspace_root: bool,
}

/// What the invocation asks for, decided from the flags alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Shape {
    /// `Would run: <the manager's update>` (`--dry-run` and `--no-catalog`).
    #[default]
    Preview,
    /// `--rollback` where no backup was made: Node reports it and leaves nothing but the cache directory behind.
    Rollback,
    /// A blanket `--latest` without `--dry-run` or `--yes`, which Node refuses in a context without a terminal.
    Refusal,
}

/// What to print and how to end: the lines for stderr, the line for stdout and the exit code.
struct Plan {
    code: i32,
    stderr: Vec<String>,
    stdout: Option<String>,
}

/// Answer `vis update` natively, or delegate to Node. Never returns.
///
/// `raw` is the untouched argv, handed to Node as it arrived; `args` is the lossy view used for parsing.
pub fn run(args: &[String], raw: &[OsString]) -> ! {
    let Some(plan) = plan(args, raw) else {
        crate::process::delegate_because(
            "an `update` shape the binary does not answer",
            crate::process::Kind::Parity,
            raw,
        );
    };

    let mut stderr = io::stderr().lock();

    for line in &plan.stderr {
        let _ = writeln!(stderr, "{line}");
    }

    let _ = stderr.flush();

    drop(stderr);

    if let Some(line) = &plan.stdout {
        let mut stdout = io::stdout().lock();

        let _ = writeln!(stdout, "{line}");
        let _ = stdout.flush();
    }

    exit(plan.code)
}

/// The plan for this invocation, or `None` to delegate.
fn plan(args: &[String], raw: &[OsString]) -> Option<Plan> {
    let flags = parse(args)?;
    let setup = setup_allowing_outside_ci(args, raw, &[], OutsideCi { security_summary: !flags.alias })?;

    // Node stops with an error where it finds no monorepo root.
    if setup.root != Root::Here {
        return None;
    }

    if !flags.no_typosquat_check && typosquat_hit(&flags, &setup.cwd) {
        return None;
    }

    let mut notices = Vec::new();

    // The security-enforcement plugin acts on the typed command name `update`, not on its alias.
    if !flags.alias {
        notices.extend(security_notices(&setup.manager, &setup.cwd)?);
    }

    if flags.shape == Shape::Rollback {
        return rollback(&setup.manager, &setup.cwd, notices);
    }

    if flags.shape == Shape::Refusal {
        // The first line is coloured by Node's logger; it has only been compared with no colour on.
        if setup.layout.colour || !term_is_plain() {
            return None;
        }

        notices.push("\u{2716} Refusing to run blanket --latest update in a non-interactive context.".to_owned());
        notices
            .push("  Re-run with --yes to confirm, --dry-run to preview, or pass explicit package names.".to_owned());

        return Some(Plan { code: 1, stderr: notices, stdout: None });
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

    Some(Plan { code: 0, stderr: notices, stdout: Some(line.trim_end().to_owned()) })
}

/// `--rollback`: Node looks for the backup of the catalog file (`hasBackup`), which asks `findCacheDirSync` for
/// `node_modules/.cache/vis` next to the root's `package.json` and creates it, and without one reports it and stops.
/// A backup is Node's to restore. Where the cache directory cannot be made Node reports "no backup" as well, so a
/// failure to create it is no reason to delegate; `CACHE_DIR` and a root without its own `package.json` (the search
/// goes up) change where the directory is, and are Node's.
fn rollback(manager: &str, cwd: &Path, notices: Vec<String>) -> Option<Plan> {
    if env::var_os("CACHE_DIR").is_some() || !cwd.join("package.json").is_file() {
        return None;
    }

    let node_modules = cwd.join("node_modules");
    let cache_parent = node_modules.join(".cache");
    let cache = cache_parent.join("vis");
    // npm and yarn keep copies of the manifests in the directory, pnpm and bun one copy of the catalog file.
    let backup = match manager {
        "npm" | "yarn" => cache.join("backup"),
        "pnpm" => cache.join("backup").join("pnpm-workspace.yaml.bak"),
        "bun" => cache.join("backup").join("package.json.bak"),
        _ => return None,
    };

    if cache_directory_is_made(cwd, &node_modules, &cache_parent, &cache) {
        let _ = fs::create_dir_all(&cache);
    }

    if backup.exists() {
        return None;
    }

    Some(Plan {
        code: 0,
        stderr: notices,
        stdout: Some("No backup found. Run 'vis update' first to create a backup.".to_owned()),
    })
}

/// Whether `findCacheDirSync` goes on to create the cache directory: it does where the directory is writable, and
/// otherwise unless something on the way (the directory, `.cache`, `node_modules`, or the root when `node_modules` is
/// missing) exists and is not writable, which it takes for a cache it may not use.
fn cache_directory_is_made(root: &Path, node_modules: &Path, cache_parent: &Path, cache: &Path) -> bool {
    if accessible(cache, WRITE) {
        return true;
    }

    let mut on_the_way = vec![cache, cache_parent, node_modules];

    if !accessible(node_modules, EXISTS) {
        on_the_way.push(root);
    }

    !on_the_way.into_iter().any(|path| accessible(path, EXISTS) && !accessible(path, WRITE))
}

/// The `mode` values of `access(2)` that `isAccessibleSync` of `@visulima/fs` passes: existence and write permission.
const EXISTS: i32 = 0;
const WRITE: i32 = 2;

/// `access(2)`, as Node's `accessSync` does it: with the real user and group, so a directory of someone else's or the
/// permission bits alone would answer differently (for root, for one). Always `false` off Unix, which never gets here.
#[cfg(unix)]
fn accessible(path: &Path, mode: i32) -> bool {
    let Ok(text) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else {
        return false;
    };

    // SAFETY: `text` is a NUL-terminated string that lives for the whole call.
    unsafe { libc::access(text.as_ptr(), mode) == 0 }
}

#[cfg(not(unix))]
fn accessible(_path: &Path, _mode: i32) -> bool {
    false
}

/// Whether the typosquat check stops Node: a package argument that matches the blocklist, or, without package
/// arguments, a dependency of `package.json` that does (or a `package.json` that cannot be read).
fn typosquat_hit(flags: &Flags, cwd: &Path) -> bool {
    if flags.packages.is_empty() {
        typosquat_scan(cwd) != Scan::Clean
    } else {
        flags.packages.iter().any(|package| is_typosquat(package))
    }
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
            "--rollback" => "rollback",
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

    flags.shape = shape(&flags, &seen)?;

    Some(flags)
}

/// The shape the flags ask for, or `None` for what Node answers: without the preview Node runs the manager; without
/// `--no-catalog` it may take the catalog path; without a package it scans the ecosystems (unless all three are
/// switched off); `--dev` with `--prod` and `--target` with `-L` (which `--target latest` replaces) are usage errors.
fn shape(flags: &Flags, seen: &[&str]) -> Option<Shape> {
    if (flags.dev && flags.prod) || (flags.latest && flags.target.is_some()) {
        return None;
    }

    // The restore comes before everything else, and reads none of the other flags.
    if seen.contains(&"rollback") {
        return flags.packages.is_empty().then_some(Shape::Rollback);
    }

    if seen.contains(&"dry-run") {
        // Without a package Node scans GitHub Actions, Docker and GitLab CI, unless all three are switched off.
        let ecosystems_off = ["no-actions", "no-docker", "no-gitlab"].iter().all(|key| seen.contains(key));

        return (seen.contains(&"no-catalog") && (!flags.packages.is_empty() || ecosystems_off))
            .then_some(Shape::Preview);
    }

    // Node confirms a blanket `--latest` (or `--target latest`) before it does anything else, and without a terminal
    // refuses it unless `--yes` was given.
    let blanket_latest = flags.latest || flags.target.as_deref() == Some("latest");

    (flags.packages.is_empty() && blanket_latest && !seen.contains(&"yes")).then_some(Shape::Refusal)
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
    use super::{parse, Flags, Shape};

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
    fn a_blanket_latest_without_the_preview_is_the_refusal() {
        let shape = |list: &[&str]| parse(&tokens(list)).map(|flags| flags.shape);

        assert_eq!(shape(&["update", "-L"]), Some(Shape::Refusal));
        assert_eq!(shape(&["up", "--latest", "--no-catalog", "-r", "--filter", "app"]), Some(Shape::Refusal));
        assert_eq!(shape(&["update", "--target", "latest", "--format", "json"]), Some(Shape::Refusal));
        assert_eq!(shape(&["update", "--dry-run", "--no-catalog", "react"]), Some(Shape::Preview));
        // A package, the preview, `--yes` or a target other than `latest` lead elsewhere; so do conflicts.
        for odd in [
            &["update", "react", "-L"][..],
            &["update", "-L", "--dry-run"],
            &["update", "-L", "-y"],
            &["update", "-L", "--yes"],
            &["update", "-L", "-i"],
            &["update", "--target", "minor"],
            &["update", "--target", "latest", "-L"],
            &["update", "-L", "-D", "-P"],
            &["update", "-L", "-L"],
            &["update"],
            &["update", "-r"],
        ] {
            assert!(parse(&tokens(odd)).is_none(), "{odd:?}");
        }
    }

    #[test]
    fn the_preview_without_packages_needs_every_ecosystem_switched_off() {
        let off = ["--no-actions", "--no-docker", "--no-gitlab"];

        assert_eq!(parse(&with_base(&["update"], &off)).map(|flags| flags.shape), Some(Shape::Preview));
        assert_eq!(
            parse(&with_base(&["up"], &["-L", "-r", "--no-gitlab", "--no-docker", "--no-actions"]))
                .map(|flags| flags.shape),
            Some(Shape::Preview)
        );
        assert!(parse(&with_base(&["update"], &off[..2])).is_none());
        assert!(parse(&with_base(&["update"], &["--no-docker", "--no-gitlab"])).is_none());
        assert!(
            parse(&with_base(&["update"], &["--no-actions", "--no-actions", "--no-docker", "--no-gitlab"])).is_none()
        );
        assert!(parse(&tokens(&["update", "--dry-run", "--no-actions", "--no-docker", "--no-gitlab"])).is_none());
    }

    #[test]
    fn a_rollback_without_packages_is_its_own_shape() {
        let shape = |list: &[&str]| parse(&tokens(list)).map(|flags| flags.shape);

        assert_eq!(shape(&["update", "--rollback"]), Some(Shape::Rollback));
        assert_eq!(
            shape(&["up", "--rollback", "-r", "--no-typosquat-check", "--filter", "app"]),
            Some(Shape::Rollback)
        );
        assert_eq!(shape(&["update", "--rollback", "--dry-run", "-L", "-y"]), Some(Shape::Rollback));
        assert_eq!(shape(&["update", "--rollback", "--target", "minor"]), Some(Shape::Rollback));
        // Packages, a second `--rollback`, the usage errors and the options this port does not read.
        for odd in [
            &["update", "--rollback", "react"][..],
            &["update", "--rollback", "--rollback"],
            &["update", "--rollback", "-D", "-P"],
            &["update", "--rollback", "-L", "--target", "latest"],
            &["update", "--rollback", "-i"],
            &["update", "--rollback=true"],
        ] {
            assert!(parse(&tokens(odd)).is_none(), "{odd:?}");
        }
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
