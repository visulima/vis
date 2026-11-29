//! What a clean `vis audit --format json` run prints: the report on stdout and one progress row on stderr.
//!
//! Both are the Node output for a scan that found nothing, written the way `JSON.stringify(report, undefined, 2)` and
//! the non-live `startScanProgress` write them.

use std::collections::HashMap;
use std::time::Duration;

use super::doc::J;
use super::finding::Vuln;
use crate::collation::collate;
use crate::term::Style;

/// One package of the lockfile, as the report counts it.
#[derive(Clone, Copy)]
pub(crate) struct Package<'a> {
    pub(crate) name: &'a str,
    pub(crate) version: &'a str,
}

/// A package name installed in more than one version, in the order the lockfile lists them.
pub(super) struct Duplicate<'a> {
    pub(super) name: &'a str,
    pub(super) versions: Vec<&'a str>,
}

/// `findDuplicateDependencies`: the names with more than one version, sorted with `localeCompare`.
pub(super) fn duplicates<'a>(packages: &[Package<'a>]) -> Vec<Duplicate<'a>> {
    let mut found: Vec<Duplicate<'a>> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();

    for package in packages {
        let slot = *index.entry(package.name).or_insert_with(|| {
            found.push(Duplicate { name: package.name, versions: Vec::new() });

            found.len() - 1
        });

        if !found[slot].versions.contains(&package.version) {
            found[slot].versions.push(package.version);
        }
    }

    found.retain(|duplicate| duplicate.versions.len() > 1);
    found.sort_by(|a, b| collate(a.name, b.name));
    found
}

/// One hop of a resolution path: a package name and the version the lockfile resolves it to.
pub(super) type Hop = (String, String);

/// What `paths` of [`super::render`] gives for a package: the resolution paths to list for it.
pub(super) type PathsOf<'a, 'p> = &'p dyn Fn(&Package<'a>) -> Result<Vec<Vec<Hop>>, String>;

/// A package of the report: one the filter keeps, with every finding OSV lists for it and its resolution paths.
pub(super) struct Entry<'a> {
    pub(super) package: Package<'a>,
    pub(super) vulns: Vec<Vuln>,
    pub(super) paths: Vec<Vec<Hop>>,
}

fn vuln_json(vuln: &Vuln) -> J {
    let mut fields = Vec::new();

    if !vuln.aliases.is_empty() {
        fields.push(("aliases", J::strings(&vuln.aliases)));
    }

    if let Some(score) = vuln.cvss {
        fields.push(("cvssScore", J::num(score)));
    }

    fields.push(("fixedVersions", J::strings(&vuln.fixed)));
    fields.push(("id", J::s(&vuln.id)));
    fields.push(("severity", J::s(vuln.severity.name())));
    fields.push(("summary", J::s(&vuln.summary)));

    J::Obj(fields)
}

fn entry_json(entry: &Entry<'_>) -> J {
    let paths = entry
        .paths
        .iter()
        .map(|path| {
            J::Arr(
                path.iter()
                    .map(|(name, version)| J::Obj(vec![("name", J::s(name)), ("version", J::s(version))]))
                    .collect(),
            )
        })
        .collect();

    J::Obj(vec![
        ("acceptedRisk", J::null()),
        ("dependencyPaths", J::Arr(paths)),
        ("name", J::s(entry.package.name)),
        ("socketAlerts", J::Arr(Vec::new())),
        ("socketScore", J::null()),
        ("version", J::s(entry.package.version)),
        ("vulnerabilities", J::Arr(entry.vulns.iter().map(vuln_json).collect())),
    ])
}

fn duplicate_json(duplicate: &Duplicate<'_>) -> J {
    J::Obj(vec![
        ("name", J::s(duplicate.name)),
        ("versionCount", J::int(duplicate.versions.len())),
        ("versions", J::Arr(duplicate.versions.iter().map(|version| J::s(*version)).collect())),
    ])
}

/// The report: `JSON.stringify(buildAuditReport(...), undefined, 2)` and a line feed, for a scan with no policy decision
/// and nothing unauditable. `packages` is the number of installed packages scanned, `entries` the packages the severity
/// filter keeps, `generated_at` the `toISOString` text and `workspace_root` the root as the handler prints it.
pub(super) fn report(
    packages: usize,
    duplicates: &[Duplicate<'_>],
    entries: &[Entry<'_>],
    generated_at: &str,
    workspace_root: &str,
) -> String {
    J::Obj(vec![
        ("bloomHits", J::Arr(Vec::new())),
        ("duplicates", J::Arr(duplicates.iter().map(duplicate_json).collect())),
        ("generatedAt", J::s(generated_at)),
        ("packages", J::int(packages)),
        ("policies", J::Arr(Vec::new())),
        ("results", J::Arr(entries.iter().map(entry_json).collect())),
        ("schemaVersion", J::s("1.1")),
        (
            "summary",
            J::Obj(vec![
                ("accepted", J::int(0)),
                ("duplicatePackages", J::int(duplicates.len())),
                ("issues", J::int(entries.len())),
                ("policyBlocks", J::int(0)),
                ("policyDecisions", J::int(0)),
                ("total", J::int(entries.len())),
            ]),
        ),
        (
            "tool",
            J::Obj(vec![
                ("informationUri", J::s("https://github.com/visulima/visulima")),
                ("name", J::s("vis-audit")),
                ("version", J::s("alpha")),
            ]),
        ),
        ("warnings", J::Arr(Vec::new())),
        ("workspaceRoot", J::s(workspace_root)),
        ("unauditable", J::Arr(Vec::new())),
    ])
    .document()
}

/// `fmtElapsed` of the handler: whole milliseconds below a second, otherwise seconds with `toFixed(1)`, which rounds
/// a value exactly halfway between two tenths up (`1.25` is `1.3`) where Rust's `{:.1}` rounds it to even.
pub(super) fn elapsed(duration: Duration) -> String {
    let ms = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);

    if ms < 1000 {
        return format!("{ms}ms");
    }

    // `ms / 1000` is a double, so only a quarter second is exactly halfway between two tenths.
    if ms % 500 == 250 {
        let tenths = (ms + 50) / 100;

        return format!("{}.{}s", tenths / 10, tenths % 10);
    }

    format!("{:.1}s", ms as f64 / 1000.0)
}

/// The row `startScanProgress` writes to stderr when a scan ends without findings: a green tick (`v` when `TERM` is
/// `linux`, which `SYMBOLS` of the handler takes for a console without Unicode), the label and the dimmed summary.
pub(super) fn progress_row(style: Style, took: Duration, term_is_linux: bool) -> String {
    let tick = if term_is_linux { "v" } else { "\u{2713}" };
    let summary = style.dim(&format!("\u{2014} none found \u{b7} {}", elapsed(took)));

    format!("  {} Known vulnerabilities (OSV) {summary}\n", style.green(tick))
}
