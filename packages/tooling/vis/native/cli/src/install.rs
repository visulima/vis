//! `vis install` with no packages — the native fast path.
//!
//! The Node handler (`src/commands/install/handler.ts`) scans `package.json` for typosquats, picks
//! the package manager, maps the flags to its command line (frozen lockfile by default, lifecycle
//! scripts blocked unless `--run-scripts`), runs it with its output teed, and prints a hint when the
//! output has peer-dependency warnings. This module does the same, in the contexts it can prove, and
//! hands everything else to Node:
//!
//! - flags: only the exact tokens below, each at most once, and no package names (those go to the
//!   `add` pipeline);
//! - the lockfile check (outside CI a run without `--offline` is Node's): without `--offline` Node checks the lockfile against the release-age and trust policies
//!   before and after the package manager (see `src/security/install-verification.ts`), which asks the registry and
//!   may refuse the install. [`crate::install_check`] runs the same check for a pnpm lockfile and names what it hands
//!   over; `MARSHALL_DISABLE_MIN_RELEASE_AGE` and `MARSHALL_DISABLE_PROVENANCE` each turn one of its policies off. With
//!   the check on, only a frozen install is answered: `--no-frozen-lockfile` (without `--ci`) and `--lockfile-only` let
//!   the manager write the lockfile, which Node checks again after the install, and that check is Node's;
//! - `--ci`: the check, then `node_modules` removed, then a frozen install (with `--immutable-cache` for yarn berry);
//! - context: no terminal, a unix platform, and no environment that changes which
//!   installer Node picks or what its plugins print; in CI, or outside it where Node prints what it prints in CI (see
//!   [`OutsideCi`]: not at a monorepo root for the typed name `install`, and not where a config is found outside a
//!   root); the one warning Node prints on stderr outside CI for a root with no config is left out; a `packageManager` pin that names the detected manager as
//!   `name@x.y.z[+algorithm.hex]` is run as Node runs it, through `corepack <manager> ...` where `corepack` is on
//!   `PATH` (see `pm_detect::start_for`), and any other pin is Node's;
//! - workspace: the working directory is either where Node finds no monorepo root (it then loads no
//!   config and runs no plugin), or the root itself (it then prints the security line below);
//! - config: none, or a plain literal with no key Node must evaluate and no `install` key;
//! - `package.json`: no dependency name or alias matches the typosquat blocklist, because Node
//!   prompts or aborts for those.
//!
//! Every reason to delegate is decided before anything is printed or written, because a delegation after the manager
//! ran would install twice. A package manager that is not on `PATH` is Node's to report.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{exit, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use regex::bytes::{Regex, RegexBuilder};
use serde_json::Value;
use vis_core::resolve::{resolve_install, InstallOptions};

use crate::install_check::{self, Check};
use crate::pail::{Layout, Level};
use crate::pm_run::{
    on_path, read_command, security_notices, setup_through_corepack_outside_ci, ManagerRun, NativeFlag, OutsideCi, Root,
};
use crate::process::{delegate_because, Kind};
use crate::typosquat::{self, Scan};

/// The hint Node prints after an install whose output has peer-dependency warnings
/// (`PEER_HINT` in `src/util/peer-warnings.ts`).
const PEER_HINT: &str =
    "Peer dependency issues detected. Run `vis update --peer` to inspect and bump mismatched peer dependencies.";

/// How much of the package manager's output is kept to look for peer warnings
/// (`MAX_CAPTURED_BYTES` in `src/util/spawn-tee.ts`).
const MAX_CAPTURED_BYTES: usize = 256 * 1024;

/// What the flags asked for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Flags {
    /// The command was typed as `i`: Node's plugins match the typed name, so the alias runs none of them.
    alias: bool,
    ci: bool,
    dev: bool,
    filter: Vec<String>,
    force: bool,
    lockfile_only: bool,
    no_frozen_lockfile: bool,
    no_optional: bool,
    offline: bool,
    prod: bool,
    recursive: bool,
    run_scripts: bool,
    silent: bool,
    workspace_root: bool,
}

struct Plan {
    manager: ManagerRun,
    /// The manager Node picks, which decides the lockfile the check reads.
    name: String,
    /// Lines for stderr before the lockfile check: the security-enforcement notice.
    notices: Vec<String>,
    /// Lines for stderr after it, before the manager starts: the resolver's warnings.
    warnings: Vec<String>,
    ci: bool,
    /// The flags let the manager write the lockfile: `--no-frozen-lockfile` without `--ci`, or `--lockfile-only`.
    writes_lockfile: bool,
    offline: bool,
    silent: bool,
    layout: Layout,
}

/// Answer `vis install` natively, or delegate to Node. Never returns.
///
/// `raw` is the untouched argv, handed to Node as it arrived; `args` is the lossy view used for parsing.
pub fn run(args: &[String], raw: &[OsString]) -> ! {
    let Some(plan) = plan(args, raw) else {
        delegate_because("an `install` shape the binary does not answer", Kind::Parity, raw);
    };
    let cwd = plan.manager.cwd.clone();
    let check = match install_check::prepare(&cwd, &plan.name, plan.offline) {
        Ok(check) => check,
        Err(reason) => delegate_because(&reason, Kind::of(&reason), raw),
    };

    // Only a frozen install leaves the lockfile as it is (pnpm refuses one that is missing or out of date); a run that lets
    // the manager write it needs the check after the install, which only Node reads every registry answer for.
    if check.is_some() && plan.writes_lockfile {
        delegate_because(crate::process::reason::INSTALL_LOCKFILE_CHANGES, Kind::Parity, raw);
    }
    let lockfile = install_check::fingerprint(&cwd);
    let before = match (&check, lockfile) {
        (Some(check), Some(_)) => match install_check::before(check, plan.layout, plan.silent) {
            Ok(report) => Some(report),
            Err(reason) => delegate_because(&reason, Kind::of(&reason), raw),
        },
        _ => None,
    };

    // Nothing has been printed or written yet, so a package manager Node cannot start either is Node's to report.
    if !on_path(&plan.manager.bin) {
        delegate_because("the package manager is not on PATH", Kind::Parity, raw);
    }

    if let Some(Err(reason)) = before.as_ref().map(install_check::Report::commit) {
        delegate_because(&reason, Kind::of(&reason), raw);
    }

    let mut printed = false;

    {
        let mut stderr = io::stderr().lock();

        for notice in &plan.notices {
            let _ = writeln!(stderr, "{notice}");
            printed = true;
        }
    }

    if let Some(report) = &before {
        printed |= emit(report);

        if report.rejected {
            exit(1);
        }
    }

    // `--ci` removes `node_modules` itself, after the check and before the frozen install.
    if plan.ci {
        let _ = io::stdout()
            .write_all(plan.layout.block(Level::Info, "Clean install: removing node_modules...").as_bytes());

        if let Err(error) = remove_node_modules(&cwd.join("node_modules")) {
            let message = format!("Failed to remove node_modules: {error}");
            let _ = io::stderr().write_all(plan.layout.block(Level::Error, &message).as_bytes());

            exit(1);
        }

        printed = true;
    }

    {
        let mut stderr = io::stderr().lock();

        for warning in &plan.warnings {
            let _ = writeln!(stderr, "{warning}");
            printed = true;
        }
    }

    let mut command = plan.manager.command();

    command.stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(_) if !printed => {
            delegate_because("the package manager could not be started", Kind::Parity, raw);
        }
        Err(error) => {
            eprintln!("Error: Failed to execute '{}': {error}", plan.manager.bin);

            exit(1)
        }
    };

    let captured = Arc::new(Mutex::new(Vec::new()));
    let mut readers = Vec::new();

    if let Some(pipe) = child.stdout.take() {
        let captured = Arc::clone(&captured);

        readers.push(thread::spawn(move || tee(pipe, io::stdout(), &captured)));
    }

    if let Some(pipe) = child.stderr.take() {
        let captured = Arc::clone(&captured);

        readers.push(thread::spawn(move || tee(pipe, io::stderr(), &captured)));
    }

    // Node reports a child without an exit code (a signal) as 1.
    let code = child.wait().map_or(1, crate::process::node_exit_code);

    for reader in readers {
        let _ = reader.join();
    }

    // A lockfile the install created or changed holds entries nothing has checked yet.
    if let Some(check) = &check {
        if code == 0 && install_check::fingerprint(&cwd) != lockfile {
            after(check, &plan);
        }
    }

    let output = captured.lock().map(|buffer| buffer.clone()).unwrap_or_default();

    // After the package manager's own report, and only when it printed the warnings.
    if code == 0 && !plan.silent && has_peer_dependency_warnings(&output) {
        let mut stdout = io::stdout().lock();

        let _ = stdout.write_all(plan.layout.block(Level::Info, PEER_HINT).as_bytes());
        let _ = stdout.flush();
    }

    exit(code)
}

/// The check after the manager: its report, and exit 1 when it rejects the lockfile (Node returns before the peer hint).
fn after(check: &Check, plan: &Plan) {
    let report = install_check::after(check, plan.layout, plan.silent);

    // A cache write that fails after the install has no one to hand over to; the next run asks again.
    let _ = report.commit();

    emit(&report);

    if report.rejected {
        exit(1);
    }
}

/// Writes a check's report; whether it printed anything.
fn emit(report: &install_check::Report) -> bool {
    let _ = io::stdout().write_all(report.stdout.as_bytes());
    let _ = io::stdout().flush();
    let _ = io::stderr().write_all(report.stderr.as_bytes());

    !report.stdout.is_empty() || !report.stderr.is_empty()
}

/// `fs.rm(path, { force: true, recursive: true })`: nothing to do for a path that does not exist, a directory removed
/// with its contents, and anything else (a file, a link, even one to a directory) removed itself.
fn remove_node_modules(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
    }
}

/// Copy `from` to `to` as it arrives, and keep the last `MAX_CAPTURED_BYTES` of it in `captured`.
fn tee(mut from: impl Read, mut to: impl Write, captured: &Mutex<Vec<u8>>) {
    let mut chunk = vec![0_u8; 64 * 1024];

    loop {
        let read = match from.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(read) => read,
        };

        let _ = to.write_all(&chunk[..read]);
        let _ = to.flush();

        if let Ok(mut buffer) = captured.lock() {
            buffer.extend_from_slice(&chunk[..read]);

            if buffer.len() > MAX_CAPTURED_BYTES {
                let excess = buffer.len() - MAX_CAPTURED_BYTES;

                buffer.drain(..excess);
            }
        }
    }
}

/// The patterns of `PEER_WARNING_PATTERNS` in `src/util/peer-warnings.ts`, with their flags. JavaScript
/// regexes without the `u` flag are ASCII: `\b` and the case folding only know ASCII letters.
fn peer_patterns() -> &'static [Regex] {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();

    PATTERNS.get_or_init(|| {
        [
            (r"Issues with peer dependencies found", true),
            (r"\bunmet peer\b", true),
            (r"\bERESOLVE\b", false),
            (r"unmet peer dependency", true),
            (r"\bYN0060\b", false),
            (r"incorrect peer dependency", true),
        ]
        .iter()
        .map(|(pattern, ignore_case)| {
            RegexBuilder::new(pattern)
                .unicode(false)
                .case_insensitive(*ignore_case)
                .build()
                .expect("peer pattern compiles")
        })
        .collect()
    })
}

/// `hasPeerDependencyWarnings`.
fn has_peer_dependency_warnings(output: &[u8]) -> bool {
    peer_patterns().iter().any(|pattern| pattern.is_match(output))
}

/// The plan for this invocation, or `None` to delegate.
fn plan(args: &[String], raw: &[OsString]) -> Option<Plan> {
    let flags = parse(args)?;

    // Outside CI only a run with `--offline` has been compared with Node's: the lockfile check of any other run asks the registry, which
    // Node reads through the `.npmrc` of a root, and outside one asks `registry.npmjs.org`.
    if !flags.offline && !crate::node_context::in_ci() {
        return None;
    }

    let allowed = install_check::VARIABLES.map(str::to_owned);
    let setup = setup_through_corepack_outside_ci(args, raw, &allowed, OutsideCi { security_summary: !flags.alias })?;

    if typosquat_scan(&setup.cwd) != Scan::Clean {
        return None;
    }

    // Node's config loader speaks first, where it finds no workspace root and a config it ignores.
    let mut notices: Vec<String> = setup.ignored_config.iter().cloned().collect();

    // The security-enforcement plugin acts on the typed command name `install`, not on its alias.
    if setup.root == Root::Here && !flags.alias {
        notices.extend(security_notices(&setup.manager, &setup.cwd)?);
    }

    let resolved = resolve_install(
        &setup.manager,
        &setup.version,
        InstallOptions {
            dev: flags.dev,
            filter: flags.filter.clone(),
            force: flags.force,
            // Node freezes unless `--no-frozen-lockfile` says otherwise, lockfile or not; `--ci` always freezes.
            frozen_lockfile: flags.ci || !flags.no_frozen_lockfile,
            ignore_scripts: !flags.run_scripts,
            lockfile_only: flags.lockfile_only,
            no_optional: flags.no_optional,
            offline: flags.offline,
            prod: flags.prod,
            recursive: flags.recursive,
            silent: flags.silent,
            workspace_root: flags.workspace_root,
        },
    )
    .ok()?;

    let warnings = resolved.warnings.iter().map(|warning| format!("warning: {warning}")).collect();
    let mut resolved_args = resolved.args;

    // `applyImmutableCache`: under `--ci` yarn berry also keeps its cache as it is, next to the `--immutable` lockfile.
    if flags.ci
        && setup.manager == "yarn"
        && !setup.version.starts_with("1.")
        && resolved_args.iter().any(|arg| arg == "--immutable")
        && !resolved_args.iter().any(|arg| arg == "--immutable-cache")
    {
        resolved_args.push("--immutable-cache".to_owned());
    }

    let (bin, args) = setup.command_line(resolved.bin, resolved_args);

    Some(Plan {
        manager: ManagerRun {
            args,
            bin,
            cwd: setup.cwd.clone(),
            notices: Vec::new(),
            root: (setup.root == Root::Here).then_some(setup.cwd),
        },
        name: setup.manager,
        notices,
        warnings,
        ci: flags.ci,
        writes_lockfile: (flags.no_frozen_lockfile && !flags.ci) || flags.lockfile_only,
        offline: flags.offline,
        silent: flags.silent,
        layout: setup.layout,
    })
}

/// The flags the native install reproduces.
const FLAGS: [NativeFlag; 13] = [
    ("ci", None),
    ("dev", Some("D")),
    ("force", Some("f")),
    ("frozen-lockfile", None),
    ("lockfile-only", None),
    ("no-frozen-lockfile", None),
    ("no-optional", None),
    ("offline", None),
    ("prod", Some("P")),
    ("recursive", Some("r")),
    ("run-scripts", None),
    ("silent", Some("s")),
    ("workspace-root", Some("w")),
];

/// The flags after `install` or `i`, read with the manifest's tree (see [`read_command`] for what is handed over). Node's
/// handler also hands a run with package names to the `add` pipeline, and rejects `--dev` with `--prod`, and
/// `--frozen-lockfile` with `--no-frozen-lockfile`; those are Node's too.
fn parse(args: &[String]) -> Option<Flags> {
    if !matches!(args.first().map(String::as_str), Some("install" | "i")) {
        return None;
    }

    let read = read_command(&["install"], &args[1..], &FLAGS)?;

    if !read.parsed.positionals("packages").is_empty()
        || (read.has("dev") && read.has("prod"))
        || (read.has("frozen-lockfile") && read.has("no-frozen-lockfile"))
    {
        return None;
    }

    Some(Flags {
        alias: args[0] == "i",
        ci: read.has("ci"),
        dev: read.has("dev"),
        force: read.has("force"),
        lockfile_only: read.has("lockfile-only"),
        no_frozen_lockfile: read.has("no-frozen-lockfile"),
        no_optional: read.has("no-optional"),
        offline: read.has("offline"),
        prod: read.has("prod"),
        recursive: read.has("recursive"),
        run_scripts: read.has("run-scripts"),
        silent: read.has("silent"),
        workspace_root: read.has("workspace-root"),
        filter: read.filter,
    })
}

/// The typosquat scan of `package.json` in `cwd`. A file Node cannot parse stops the command in Node
/// with an error, so it is delegated like a hit.
pub(crate) fn typosquat_scan(cwd: &Path) -> Scan {
    let path = cwd.join("package.json");

    match fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(manifest) => typosquat::scan_manifest(&manifest),
            Err(_) => Scan::Delegate,
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Scan::Clean,
        Err(_) => Scan::Delegate,
    }
}

#[cfg(test)]
mod tests {
    use super::{has_peer_dependency_warnings, parse, Flags};

    fn tokens(list: &[&str]) -> Vec<String> {
        list.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn plain_flags_parse_and_unknown_or_repeated_ones_do_not() {
        let flags = parse(&tokens(&["install", "-D", "--force", "-F", "app", "--filter=lib", "--silent"])).unwrap();

        assert_eq!(
            flags,
            Flags {
                dev: true,
                filter: vec!["app".into(), "lib".into()],
                force: true,
                silent: true,
                ..Flags::default()
            }
        );
        assert!(parse(&tokens(&["i"])).is_some_and(|flags| flags.alias));
        assert!(parse(&tokens(&["install", "react"])).is_none());
        assert!(parse(&tokens(&["install", "--force", "--force"])).is_none());
        assert!(parse(&tokens(&["install", "-D", "--dev"])).is_none());
        assert!(parse(&tokens(&["install", "-D", "--prod"])).is_none());
        assert!(parse(&tokens(&["install", "--frozen-lockfile", "--no-frozen-lockfile"])).is_none());
        assert!(parse(&tokens(&["install", "-F"])).is_none());
        assert!(parse(&tokens(&["install", "-F", "-D"])).is_none());
        assert!(parse(&tokens(&["install", "--filter="])).is_none());
        assert!(parse(&tokens(&["install", "-Df"])).is_none());
        assert!(parse(&tokens(&["install", "--ci"])).is_some_and(|flags| flags.ci));
        assert!(parse(&tokens(&["install", "--ci", "--ci"])).is_none());
        assert!(parse(&tokens(&["install", "--"])).is_none());
    }

    #[test]
    fn what_the_command_declares_but_does_not_reproduce_and_what_it_does_not_declare_are_nodes() {
        // Declared in the manifest, not reproduced: handed over before anything runs.
        for shape in [
            &["install", "--exact"][..],
            &["install", "--optional"],
            &["install", "--installer", "npm"],
            &["install", "--prefer-offline"],
            &["install", "--no-marshall-check"],
            &["install", "--cwd", "."],
        ] {
            assert!(parse(&tokens(shape)).is_none(), "{shape:?}");
        }

        // Not declared: the handler's (the command takes a positional), a close match included.
        for shape in [&["install", "--frobnicate"][..], &["install", "--forse"], &["install", "-x"], &["install", "-5"]]
        {
            assert!(parse(&tokens(shape)).is_none(), "{shape:?}");
        }

        // Spelled other than the flag itself (a long form of the short alias, a value on a flag).
        for shape in [&["install", "--D"][..], &["install", "--force=true"], &["install", "--silent", "true"]] {
            assert!(parse(&tokens(shape)).is_none(), "{shape:?}");
        }

        assert_eq!(parse(&tokens(&["install", "--filter=a", "-F", "b"])).unwrap().filter, ["a", "b"]);
        assert!(parse(&tokens(&["install", "--filter", "a", "b"])).is_none());
        assert!(parse(&tokens(&["install", "--filter=a", "b"])).is_none());
    }

    #[test]
    fn peer_warnings_follow_the_typescript_patterns() {
        for text in [
            "Issues with peer dependencies found",
            "ISSUES WITH PEER DEPENDENCIES FOUND",
            "WARN  unmet peer react@18",
            "npm ERR! code ERESOLVE",
            "warning x has unmet peer dependency y",
            "xunmet peer dependency",
            "YN0060: incompatible",
            "bun: Incorrect Peer Dependency",
        ] {
            assert!(has_peer_dependency_warnings(text.as_bytes()), "{text}");
        }

        for text in ["", "eresolve", "unmet_peer", "xunmet peerx", "YN00601", "yn0060"] {
            assert!(!has_peer_dependency_warnings(text.as_bytes()), "{text}");
        }
    }
}
