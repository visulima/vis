//! `vis add <packages...>` — the native fast path.
//!
//! The Node handler (`src/commands/add/handler.ts`) checks the package names for typosquats, runs the
//! marshall pipeline (a registry lookup per package) and the Socket.dev check, maps the flags to the
//! package manager's command line, blocks lifecycle scripts unless `--run-scripts`, and runs the manager
//! with the terminal's own stdio. This module answers the run in which the checks find nothing, in the contexts it can
//! prove, and hands everything else to Node before the manager starts:
//!
//! - flags: the ones in [`FLAGS`], each at most once, read with the tree `manifest.json` describes (see
//!   [`crate::pm_run::read_command`]); `--filter` only after the packages (Node reads every word after it as another
//!   filter);
//! - packages: plain `name[@spec]` or `@scope/name[@spec]`, none of them a typosquat of the blocklist;
//! - context, workspace root and config: the gates of `vis install` (`install::setup`), plus a config without a
//!   `security` or `install` key, which `requires_node` already covers (the marshalls, the Socket.dev check and every
//!   other provider are configured there, so none is on); a `packageManager` pin is run through Corepack as for
//!   `install`;
//! - the marshall check, unless `--no-marshall-check` skips it (outside CI a run without that flag is Node's): see [`crate::marshall_check`]. A run in which a marshall
//!   finds something (Node then prints a table and may prompt), or this binary cannot tell, is Node's. Of the
//!   `MARSHALL_*` variables only the `MARSHALL_DISABLE_*` of the marshalls the check runs are read; any other one
//!   switches off the typosquat scan or the security notice, which Node decides.
//!
//! Every reason to delegate is decided before the package manager starts, because a delegation after it
//! ran would add twice; the check, which asks the network, comes last, and the cache it fills is written only
//! once the run is sure to answer. A manager that is not on `PATH` is Node's to report, so it is looked up before
//! anything is printed.

use std::ffi::OsString;

use vis_core::resolve::{resolve_add, AddOptions};

use crate::inspect::commit;
use crate::pm_run::{
    on_path, read_command, security_notices, setup_through_corepack_outside_ci, term_is_plain, ManagerRun, NativeFlag,
    OutsideCi, Root,
};
use crate::typosquat;

/// What the flags asked for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Flags {
    exact: bool,
    filter: Vec<String>,
    global: bool,
    no_marshall_check: bool,
    no_typosquat_check: bool,
    optional: bool,
    packages: Vec<String>,
    peer: bool,
    run_scripts: bool,
    save_dev: bool,
    workspace: bool,
    workspace_root: bool,
}

/// Answer `vis add` natively, or delegate to Node. Never returns.
///
/// `raw` is the untouched argv, handed to Node as it arrived; `args` is the lossy view used for parsing.
pub fn run(args: &[String], raw: &[OsString]) -> ! {
    // The typings it saves are found in the installed packages after the manager ran, which only Node does.
    if asks_for_save_types(args) {
        crate::process::delegate_because(
            crate::process::reason::ADD_SAVE_TYPES,
            crate::process::Kind::of(crate::process::reason::ADD_SAVE_TYPES),
            raw,
        );
    }

    let Some(plan) = plan(args, raw) else {
        crate::process::delegate_because(
            "an `add` shape the binary does not answer",
            crate::process::Kind::Parity,
            raw,
        );
    };

    // The marshall check asked the registry, so it comes after every reason to delegate that needs no request, and
    // what it cached is written only once the run is sure to answer.
    if let Some(packages) = &plan.check {
        match crate::marshall_check::check(packages, &plan.run.cwd, plan.outside_root) {
            Ok(cache) => {
                if let Err(reason) = commit(&cache) {
                    crate::process::delegate_because(&reason, crate::process::Kind::of(&reason), raw);
                }
            }
            Err(reason) => crate::process::delegate_because(&reason, crate::process::Kind::of(&reason), raw),
        }
    }

    plan.run.run_inherited(raw, |code| code)
}

/// Whether the arguments after `add`, up to a `--`, carry `--save-types` (also written with a value).
fn asks_for_save_types(args: &[String]) -> bool {
    args.iter()
        .skip(1)
        .take_while(|token| token.as_str() != "--")
        .any(|token| token == "--save-types" || token.starts_with("--save-types="))
}

/// The manager to run, and the packages the marshall check looks up first (none with `--no-marshall-check`).
struct Plan {
    run: ManagerRun,
    check: Option<Vec<String>>,
    /// Node finds no workspace root, so its packument lookups ignore `.npmrc`.
    outside_root: bool,
}

/// The plan for this invocation, or `None` to delegate.
fn plan(args: &[String], raw: &[OsString]) -> Option<Plan> {
    let flags = parse(args)?;

    // Outside CI only a run without the marshall check has been compared with Node's: at a root the typed `add` is Node's
    // there, and outside one Node reads no `.npmrc` and asks `registry.npmjs.org`, which no capture can stand in for.
    if !flags.no_marshall_check && !crate::node_context::in_ci() {
        return None;
    }

    // The `MARSHALL_DISABLE_*` variables of the marshalls the check runs are its own to read; any other `MARSHALL_*`
    // variable changes what Node does before it installs.
    let setup = setup_through_corepack_outside_ci(
        args,
        raw,
        &crate::marshall_check::disable_variables(),
        OutsideCi { security_summary: true },
    )?;

    // Its output has only been compared with Node's where no colour is on and `TERM` leaves the terminal unknown.
    if setup.layout.colour || !term_is_plain() {
        return None;
    }

    if !flags.no_typosquat_check && flags.packages.iter().any(|package| is_typosquat(package)) {
        return None;
    }

    // Node's config loader speaks first, where it finds no workspace root and a config it ignores.
    let mut notices: Vec<String> = setup.ignored_config.iter().cloned().collect();

    // The security-enforcement plugin acts on the typed command name `add`.
    if setup.root == Root::Here {
        notices.extend(security_notices(&setup.manager, &setup.cwd)?);
    }

    let resolved = resolve_add(
        &setup.manager,
        &setup.version,
        AddOptions {
            exact: flags.exact,
            filter: flags.filter.clone(),
            global: flags.global,
            optional: flags.optional,
            packages: flags.packages.clone(),
            peer: flags.peer,
            save_dev: flags.save_dev,
            workspace: flags.workspace,
            workspace_root: flags.workspace_root,
        },
    )
    .ok()?;

    let mut args = resolved.args;

    // Lifecycle scripts stay off unless asked for, for every manager.
    if !flags.run_scripts {
        args.push("--ignore-scripts".to_owned());
    }

    // Through Corepack the program is `corepack`, which the pin's gate found on `PATH`.
    let (bin, args) = setup.command_line(resolved.bin, args);

    // A manager that is not on `PATH` fails in Node with its own report.
    if !on_path(&bin) {
        return None;
    }

    notices.extend(resolved.warnings.iter().map(|warning| format!("warning: {warning}")));

    Some(Plan {
        run: ManagerRun {
            args,
            bin,
            cwd: setup.cwd.clone(),
            notices,
            root: (setup.root == Root::Here).then_some(setup.cwd),
        },
        check: (!flags.no_marshall_check).then(|| flags.packages.clone()),
        outside_root: setup.root == Root::None,
    })
}

/// The flags the native add reproduces.
const FLAGS: [NativeFlag; 11] = [
    ("exact", Some("E")),
    ("global", Some("g")),
    ("no-marshall-check", None),
    ("no-socket-check", None),
    ("no-typosquat-check", None),
    ("run-scripts", None),
    ("save-dev", Some("D")),
    ("save-optional", Some("O")),
    ("save-peer", Some("P")),
    ("workspace", None),
    ("workspace-root", Some("w")),
];

/// The flags and packages after `add`, read with the manifest's tree (see [`read_command`] for what is handed over). No
/// package, a word that is no plain package, and a package that stands after a `--filter` (Node reads the words after
/// one as filters too) are Node's as well.
fn parse(args: &[String]) -> Option<Flags> {
    if args.first().map(String::as_str) != Some("add") {
        return None;
    }

    let tokens = &args[1..];
    let read = read_command(&["add"], tokens, &FLAGS)?;
    let packages = read.parsed.positionals("packages");

    if packages.is_empty()
        || !read.words_come_before_the_filter(tokens)
        || packages.iter().any(|package| parse_package_argument(package).is_none())
    {
        return None;
    }

    Some(Flags {
        exact: read.has("exact"),
        global: read.has("global"),
        no_marshall_check: read.has("no-marshall-check"),
        no_typosquat_check: read.has("no-typosquat-check"),
        optional: read.has("save-optional"),
        packages: packages.iter().map(|package| (*package).to_owned()).collect(),
        peer: read.has("save-peer"),
        run_scripts: read.has("run-scripts"),
        save_dev: read.has("save-dev"),
        workspace: read.has("workspace"),
        workspace_root: read.has("workspace-root"),
        filter: read.filter,
    })
}

/// `parsePackageArgument`: the name of `name[@spec]` or `@scope/name[@spec]`, and its spec. `None` for
/// anything outside the plain shape, so the caller leaves it to Node.
pub(crate) fn parse_package_argument(argument: &str) -> Option<(&str, Option<&str>)> {
    let name_end = if let Some(scoped) = argument.strip_prefix('@') {
        let slash = scoped.find('/')?;

        if !name_chars(&scoped[..slash]) {
            return None;
        }

        let rest = &scoped[slash + 1..];
        let at = rest.find('@').unwrap_or(rest.len());

        if !name_chars(&rest[..at]) {
            return None;
        }

        1 + slash + 1 + at
    } else {
        let at = argument.find('@').unwrap_or(argument.len());

        if !name_chars(&argument[..at]) {
            return None;
        }

        at
    };

    if name_end == argument.len() {
        return Some((argument, None));
    }

    let spec = &argument[name_end + 1..];

    (!spec.is_empty()
        && spec.chars().all(|character| character.is_ascii_alphanumeric() || "._^~<>=*|+:/#,@-".contains(character)))
    .then_some((&argument[..name_end], Some(spec)))
}

/// A name segment: ASCII letters, digits and `-._~`, starting with a letter or digit.
fn name_chars(segment: &str) -> bool {
    segment.chars().next().is_some_and(|first| first.is_ascii_alphanumeric())
        && segment.chars().all(|character| character.is_ascii_alphanumeric() || "-._~".contains(character))
}

/// Whether the typosquat check flags the package's name.
pub(crate) fn is_typosquat(argument: &str) -> bool {
    parse_package_argument(argument).is_none_or(|(name, _)| typosquat::is_typosquat(name))
}

#[cfg(test)]
mod tests {
    use super::{asks_for_save_types, parse, parse_package_argument, Flags};

    fn tokens(list: &[&str]) -> Vec<String> {
        list.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn save_types_is_seen_before_a_double_dash_only_and_is_never_a_native_flag() {
        assert!(asks_for_save_types(&tokens(&["add", "express", "--save-types"])));
        assert!(asks_for_save_types(&tokens(&["add", "--save-types", "express", "-D"])));
        assert!(asks_for_save_types(&tokens(&["add", "express", "--save-types=true"])));
        assert!(!asks_for_save_types(&tokens(&["add", "express", "-D"])));
        assert!(!asks_for_save_types(&tokens(&["add", "express", "--", "--save-types"])));
        assert!(!asks_for_save_types(&tokens(&["add", "express", "--save-typesx"])));
        assert!(parse(&tokens(&["add", "express", "--save-types"])).is_none());
    }

    #[test]
    fn flags_and_packages_parse_and_everything_else_does_not() {
        let flags =
            parse(&tokens(&["add", "react", "-D", "-E", "lodash@4", "--no-marshall-check", "-F", "app"])).unwrap();

        assert_eq!(
            flags,
            Flags {
                exact: true,
                filter: vec!["app".into()],
                no_marshall_check: true,
                packages: vec!["react".into(), "lodash@4".into()],
                save_dev: true,
                ..Flags::default()
            }
        );
        assert!(parse(&tokens(&["add", "--filter=a", "--filter=b", "react"])).is_none());
        assert!(parse(&tokens(&["add", "react", "--filter=a", "--filter=b"])).is_some());
        assert!(parse(&tokens(&["add", "-g", "-w", "-O", "-P", "--workspace", "--run-scripts", "react"])).is_some());
        assert!(parse(&tokens(&["add"])).is_none());
        assert!(parse(&tokens(&["add", "-D"])).is_none());
        assert!(parse(&tokens(&["add", "react", "react", "-D", "-D"])).is_none());
        assert!(parse(&tokens(&["add", "react", "-F"])).is_none());
        assert!(parse(&tokens(&["add", "react", "-F", "-D"])).is_none());
        assert!(parse(&tokens(&["add", "react", "--filter="])).is_none());
        assert!(parse(&tokens(&["add", "-F", "app", "react"])).is_none());
        assert!(parse(&tokens(&["add", "react", "-F", "app", "lodash"])).is_none());
        assert!(parse(&tokens(&["add", "react", "-r"])).is_none());
        assert!(parse(&tokens(&["add", "react", "--to", "web"])).is_none());
        assert!(parse(&tokens(&["add", "react", "--auto-install-peers"])).is_none());
        assert!(parse(&tokens(&["add", "react", "-Dg"])).is_none());
        assert!(parse(&tokens(&["add", "react", "--exact=true"])).is_none());
        assert!(parse(&tokens(&["add", "react", "--"])).is_none());
        assert!(parse(&tokens(&["install", "react"])).is_none());
    }

    #[test]
    fn what_the_command_declares_but_does_not_reproduce_and_what_it_does_not_declare_are_nodes() {
        for shape in [
            &["add", "react", "--to", "web"][..],
            &["add", "react", "--marshall-check"],
            &["add", "react", "--cwd", "."],
            &["add", "react", "--frobnicate"],
            &["add", "--frobnicate", "react"],
            &["add", "react", "--exat"],
            &["add", "react", "-x"],
            &["add", "react", "-5"],
            &["add", "-react"],
            &["add", "react", "--E"],
            &["add", "react", "--exact", "-E"],
            &["add", "react", "--silent", "true"],
        ] {
            assert!(parse(&tokens(shape)).is_none(), "{shape:?}");
        }

        // A word after `--filter` is another filter for Node, even with an option between (`--run-scripts` ends its list).
        assert!(parse(&tokens(&["add", "react", "-F", "app", "--run-scripts", "lodash"])).is_none());
        assert_eq!(parse(&tokens(&["add", "react", "--filter=a", "-F", "b"])).unwrap().filter, ["a", "b"]);
    }

    #[test]
    fn package_arguments_follow_parse_package_argument_or_are_left_to_node() {
        assert_eq!(parse_package_argument("react"), Some(("react", None)));
        assert_eq!(parse_package_argument("react@^18.2.0"), Some(("react", Some("^18.2.0"))));
        assert_eq!(parse_package_argument("@scope/pkg"), Some(("@scope/pkg", None)));
        assert_eq!(parse_package_argument("@scope/pkg@latest"), Some(("@scope/pkg", Some("latest"))));
        assert_eq!(parse_package_argument("alias@npm:@scope/real@1"), Some(("alias", Some("npm:@scope/real@1"))));
        assert_eq!(parse_package_argument("a@b@c"), Some(("a", Some("b@c"))));

        for odd in [
            "",
            "@",
            "@scope",
            "@scope/",
            "@/pkg",
            "react@",
            "@scope/pkg@",
            "-D",
            ".bin",
            "a b",
            "a@b c",
            "ré",
            "./local",
            "https://x.test/a.tgz",
            "a\nb",
        ] {
            assert_eq!(parse_package_argument(odd), None, "{odd:?}");
        }
    }
}
