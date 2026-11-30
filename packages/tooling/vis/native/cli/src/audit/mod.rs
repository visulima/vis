//! `vis audit --format json|sarif|junit|gitlab|csaf --policies none`: the native answer for a scan whose OSV records this
//! crate maps exactly.
//!
//! The Node handler (`src/commands/audit/handler.ts`) reads the lockfile, asks OSV about every package and
//! prints a report. This module does the same on the client of [`crate::http`]: it maps each record the way
//! `mapOsvVuln` does ([`finding`]), keeps the packages that have a finding at or above `--severity`, writes the document
//! of the format ([`formats`], [`report`]) and sets the exit status the gates of the handler set (`--exit-code`,
//! `--fail-on`).
//!
//! A record the batch endpoint documents (an `id` and a `modified`) maps to the severity `UNKNOWN`, which no
//! `--severity` level lets through: the run then prints the report of a clean scan with a row that counts the findings.
//! A record with a CVSS score, a `database_specific` severity, aliases, fixed versions or a summary may reach the
//! report. A record of a shape this crate does not read exactly (another type, a letter outside ASCII where
//! `toUpperCase` folds it) stays Node's.
//!
//! `--policies none` is required because the engine is not skipped otherwise: the default config turns on the
//! `publisherChange` policy, which reads the registry's packument of every package and may report a block (and
//! exit 1) or write its packument cache. Nothing here reproduces that.
//!
//! Everything else goes to Node before a byte is printed, and Node then asks OSV itself:
//!
//! - the formats `table` (a live progress view whose redraws depend on timing) and `cyclonedx-vex` (the whole bill of
//!   materials with a random serial number), every flag but `--severity`, `--fail-on` and `--exit-code`, and every
//!   other package manager;
//! - an answer that lists a finding the handler would report or map differently, or a body Node reads differently,
//!   and a request that fails (see [`osv`]);
//! - an environment where Node's `fetch` and this client would not reach the same server the same way (see
//!   [`crate::http::node_fetch`]), a `VIS_AUDIT_BACKEND` or a `VIS_INSTALLER` (the audit may then run `aube audit`; an
//!   `aube` on `PATH` alone does not make it), a `packageManager` pin (Node reads the manager from it), a
//!   `pnpm-workspace.yaml` with an `auditConfig` (Node prints a line about its ignored advisories), a `vis.config`,
//!   and a lockfile this crate does not read exactly;
//! - a format other than `json` in a terminal, with colour, or at a width this crate cannot tell: it also prints a pail
//!   block on stdout;
//! - a lockfile with no package (Node says to install first), and a name or version outside printable ASCII
//!   (`localeCompare` and the escapes of the report are only reproduced for it);
//! - a package under `node_modules` that ships other packages inside itself (`bundleDependencies`) or a vendored tree
//!   (`dist/compiled`): Node scans the first and reports the unversioned ones of the second as not scanned, which this
//!   crate does not read (see [`bundled`]).
//!
//! The URL is `https://api.osv.dev/v1/querybatch`, fixed like Node's. The environment cannot change it, so the tests
//! reach the code behind the gates ([`scan_format`]) with the address of a stub instead.

mod bundled;
mod doc;
mod finding;
pub(crate) mod osv;
mod paths;
pub(crate) mod report;

mod formats;

#[cfg(test)]
mod corpus;

#[cfg(test)]
mod tests;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::exit;

use crate::collation::root_collation;
use crate::http::node_fetch;
use crate::js::iso_now;
use crate::node_context::context_decline;
use crate::output::{node_may_cut_short, write_streams};
use crate::pail::Layout;
use crate::pm_detect::ancestor_pins_package_manager;
use crate::pnpm_lock;
use crate::term::{piped_colour_level, Style};
use crate::text::{is_ascii_graphic, is_ascii_graphic_path};
use crate::vis_config::{self, ConfigState};
use finding::{Level, Vuln};
use formats::Format;
use report::{Entry, Package, PathsOf};

/// What `audit --format <format> --policies none` with at most one each of `--severity <level>`, `--fail-on <level>` and
/// `--exit-code` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Plan {
    format: Format,
    /// `--severity`, `low` by default.
    severity: Level,
    fail_on: Option<Level>,
    exit_code: bool,
}

/// Whether `args` (the whole argv) are [`parse_format`]'s.
#[cfg(test)]
fn parse(args: &[String]) -> bool {
    parse_format(args).is_some()
}

/// The [`Plan`] of `args` (the whole argv), or `None`. A value follows its flag as `--name value` or `--name=value`.
fn parse_format(args: &[String]) -> Option<Plan> {
    let mut rest = args.iter().skip(1);
    let (mut format, mut policies, mut severity, mut fail_on, mut exit_code) = (None, false, None, None, false);

    while let Some(argument) = rest.next() {
        let (name, inline) = match argument.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value)),
            _ => (argument.as_str(), None),
        };

        if name == "--exit-code" {
            if inline.is_some() || std::mem::replace(&mut exit_code, true) {
                return None;
            }

            continue;
        }

        let value = inline.or_else(|| rest.next().map(String::as_str))?;

        match name {
            "--format" => {
                if format.replace(Format::parse(value)?).is_some() {
                    return None;
                }
            }
            "--policies" => {
                if value != "none" || std::mem::replace(&mut policies, true) {
                    return None;
                }
            }
            "--severity" | "--fail-on" => {
                let slot = if name == "--severity" { &mut severity } else { &mut fail_on };

                if slot.replace(Level::parse(value)?).is_some() {
                    return None;
                }
            }
            _ => return None,
        }
    }

    policies.then_some(())?;

    Some(Plan { format: format?, severity: severity.unwrap_or(Level::LOW), fail_on, exit_code })
}

/// What a run prints and the status it ends with.
#[derive(Debug)]
struct Outcome {
    stdout: String,
    stderr: String,
    exit: i32,
}

/// Answers `vis audit --format json` natively or hands the whole invocation to Node. A hand-off names its reason on
/// stderr when `VIS_DEBUG_DECLINE` is set (see `delegate_because`).
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    match answer(args) {
        Ok(outcome) => {
            write_streams("audit", &outcome.stdout, &outcome.stderr);

            exit(outcome.exit)
        }
        Err(reason) => crate::process::delegate_because(&reason, crate::process::Kind::of(&reason), raw_args),
    }
}

/// The lockfile's packages, in the order Node lists them (a name and version listed twice counts once), or the reason
/// this crate cannot read them exactly.
fn read_packages(root: &Path) -> Result<Vec<pnpm_lock::Entry>, String> {
    let bytes =
        fs::read(root.join("pnpm-lock.yaml")).map_err(|error| format!("pnpm-lock.yaml cannot be read: {error}"))?;
    let entries = pnpm_lock::parse(&bytes).ok_or("pnpm-lock.yaml is not text this crate reads exactly")?;

    if entries.is_empty() {
        return Err("the lockfile lists no package (Node says to install first)".to_owned());
    }

    if !entries.iter().all(|entry| is_ascii_graphic(&entry.name) && is_ascii_graphic(&entry.version)) {
        return Err("a package name or version is not printable ASCII".to_owned());
    }

    Ok(entries)
}

/// Why Node would not print the same for this directory and environment, or `None` when it would.
fn environment_decline(cwd: &Path) -> Option<&'static str> {
    [
        (!root_collation(), "a locale with its own collation is set"),
        (!node_fetch::network_environment_is_plain(), "a proxy, CA or Node option is set in the environment"),
        (
            env::var_os("VIS_AUDIT_BACKEND").is_some() || env::var_os("VIS_INSTALLER").is_some(),
            "the audit backend or installer is chosen by the environment",
        ),
        (!is_ascii_graphic_path(cwd), "the working directory is not printable ASCII"),
        (ancestor_pins_package_manager(cwd), "a package.json pins the package manager"),
        (vis_config::read(cwd) != ConfigState::Absent, "a vis config applies"),
        (
            !fs::read_to_string(cwd.join("pnpm-workspace.yaml")).is_ok_and(|text| !text.contains("auditConfig")),
            "pnpm-workspace.yaml cannot be read, or holds an auditConfig (Node prints a line about it)",
        ),
    ]
    .into_iter()
    .find_map(|(declined, reason)| declined.then_some(reason))
}

/// What a run whose findings Node would not report prints on stdout and stderr, or the reason it is Node's.
fn answer(args: &[String]) -> Result<Outcome, String> {
    let Some(plan) = parse_format(args) else {
        return Err(
            "not `audit --format json|sarif|junit|gitlab|csaf --policies none` with the flags it takes".to_owned()
        );
    };

    if let Some(reason) = context_decline() {
        return Err(reason.to_owned());
    }

    let cwd = env::current_dir().map_err(|error| format!("the working directory cannot be read: {error}"))?;

    if let Some(reason) = environment_decline(&cwd) {
        return Err(reason.to_owned());
    }

    let colour = piped_colour_level(args).ok_or("the colour level cannot be told without Node")? > 0;
    let term_is_linux = env::var_os("TERM").is_some_and(|term| term == "linux");

    // The formats other than `json` also print a pail block on stdout (see `formats`). Its layout is checked before OSV
    // is asked, so a run Node prints with a coloured header or another width does not cost a second request.
    let layout = if plan.format.prints_banner() {
        Some(
            Layout::detect(args)
                .filter(|layout| !layout.colour)
                .ok_or("pail's line layout cannot be told without Node, or its header is coloured")?,
        )
    } else {
        None
    };

    scan_format(&cwd, osv::URL, plan, Style { colour }, term_is_linux, &iso_now, layout)
}

/// [`scan_format`] for `--format json` with a fixed clock, without a gate.
#[cfg(test)]
fn scan_workspace(
    root: &Path,
    url: &str,
    style: Style,
    term_is_linux: bool,
    generated_at: &str,
) -> Result<(String, String), String> {
    let plan = Plan { format: Format::Json, severity: Level::LOW, fail_on: None, exit_code: false };

    scan_format(root, url, plan, style, term_is_linux, &|| generated_at.to_owned(), None)
        .map(|outcome| (outcome.stdout, outcome.stderr))
}

/// The packages the severity filter keeps, each with every finding OSV lists for it (`entries.filter(entry =>
/// entry.vulnerabilities.some(passes))` of the handler) and, for the `json` report, its resolution paths from `paths`.
fn kept<'a>(
    plan: Plan,
    packages: &[Package<'a>],
    found: Vec<(usize, Vec<Vuln>)>,
    paths: PathsOf<'a, '_>,
) -> Result<Vec<Entry<'a>>, String> {
    let mut entries = Vec::new();

    for (index, vulns) in found {
        if vulns.iter().any(|vuln| vuln.severity.passes(plan.severity)) {
            let package = packages[index];
            let paths = if plan.format == Format::Json { paths(&package)? } else { Vec::new() };

            entries.push(Entry { package, vulns, paths });
        }
    }

    Ok(entries)
}

/// `applyExitGate` and `applyFailOnGate` of the handler, for a run with no policy decision, no accepted risk and no
/// advisory the package manager's configuration ignores (`pnpm-workspace.yaml` with an `auditConfig` is Node's):
/// `--exit-code` fails a run with any kept package, `--fail-on` one with a finding at or above the level, in any kept
/// package, whatever `--severity` hides.
fn exit_status(plan: Plan, entries: &[Entry<'_>]) -> i32 {
    let by_exit_code = plan.exit_code && !entries.is_empty();
    let by_fail_on = plan
        .fail_on
        .is_some_and(|level| entries.iter().any(|entry| entry.vulns.iter().any(|vuln| vuln.severity.passes(level))));

    i32::from(by_exit_code || by_fail_on)
}

/// The document `plan` asks for and the exit status, for the findings OSV listed for `packages` (`found`, by position):
/// the report of the handler for `json`, the emitter's document for the other formats, without the block of `Scan
/// completed in …` that precedes them. `paths` gives the resolution paths of a package for the `json` report.
fn render<'a>(
    plan: Plan,
    packages: &[Package<'a>],
    found: Vec<(usize, Vec<Vuln>)>,
    clock: &str,
    workspace_root: &str,
    paths: PathsOf<'a, '_>,
) -> Result<(String, i32), String> {
    let entries = kept(plan, packages, found, paths)?;
    let document = match formats::document(plan.format, clock, &entries)? {
        Some(document) => document,
        None => report::report(packages.len(), &report::duplicates(packages), &entries, clock, workspace_root),
    };

    Ok((document, exit_status(plan, &entries)))
}

/// The scan behind the gates: reads the lockfile of `root`, asks OSV at `url` and returns the document for stdout, the
/// row for stderr and the exit status. `now` is read after the scan, as the handler reads its clock when it builds the
/// document; `layout` is pail's, needed by every format that prints the block of `Scan completed in …`.
fn scan_format(
    root: &Path,
    url: &str,
    plan: Plan,
    style: Style,
    term_is_linux: bool,
    now: &dyn Fn() -> String,
    layout: Option<Layout>,
) -> Result<Outcome, String> {
    let locked = read_packages(root)?;

    // Node scans the packages a package ships inside itself and names the vendored ones it cannot scan; this crate
    // reads the lockfile only, so it hands the run over before it asks OSV anything.
    if let Some(reason) = bundled::decline(root) {
        return Err(reason.to_owned());
    }

    let packages: Vec<Package<'_>> =
        locked.iter().map(|entry| Package { name: &entry.name, version: &entry.version }).collect();
    let (answer, took) = osv::scan(url, &packages)?;
    let found = answer.count;
    let workspace_root = root.to_str().ok_or("the working directory is not UTF-8")?;
    let clock = now();
    // The lockfile graph is built when the first package needs its paths: a run with no finding to report never reads it.
    let graph = std::cell::OnceCell::new();
    let (document, exit) = render(plan, &packages, answer.found, &clock, workspace_root, &|package| {
        graph
            .get_or_init(|| paths::Graph::load(root, &locked))
            .as_ref()
            .map_err(Clone::clone)?
            .paths((package.name, package.version))
    })?;
    let stdout = if plan.format.prints_banner() {
        let layout = layout.ok_or("pail's line layout is missing")?;
        let banner = formats::banner(layout, took).ok_or("pail's block cannot be laid out as Node prints it")?;

        banner + &document
    } else {
        document
    };

    if node_may_cut_short(stdout.len()) {
        return Err("the report is larger than Node reliably writes to a pipe".to_owned());
    }

    let stderr = if found == 0 {
        report::progress_row(style, took, term_is_linux)
    } else {
        formats::found_row(style, found, took, term_is_linux)
    };

    Ok(Outcome { stdout, stderr, exit })
}
