//! The output formats of `vis audit` this crate prints, and the progress row of a scan that lists findings.
//!
//! Each document is what the emitter of `src/report/` writes for the findings the handler reports, in the order it lists
//! them:
//!
//! - `json`: [`super::report::report`];
//! - `sarif`, `junit`, `gitlab`, `csaf`: the documents below. None of them reads the resolution paths. The handler prints
//!   `Scan completed in …` as a pail block on stdout ahead of them (its `isJson` test, where the quiet formats need
//!   `quietHeader`), which makes the document follow a line that is not part of it; that line is reproduced, because the run is
//!   byte for byte Node's or not Node's at all.
//!
//! A finding with the severity `UNKNOWN` (the batch endpoint answers with an id and a timestamp only) never reaches a
//! document by itself: no `--severity` level lets it through. It is listed when its package is kept by another finding.
//!
//! The others stay in Node: `table` draws a live progress view (cursor moves and a spinner frame whose number depends on
//! how long the scan took), and `cyclonedx-vex` embeds the whole bill of materials with a random `serialNumber`.
//! The clock in a document is the one value that differs between two Node runs by design.

use std::collections::{BTreeSet, HashSet};
use std::time::Duration;

use super::doc::{uuid_v5, J};
use super::finding::{first_line_200, to_fixed_1, Vuln};
use super::report::{elapsed, Entry};
use crate::collation::collate;
use crate::pail::{Layout, Level};
use crate::term::Style;

/// The `--format` values answered here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Csaf,
    Gitlab,
    Json,
    Junit,
    Sarif,
}

impl Format {
    pub(super) fn parse(value: &str) -> Option<Self> {
        match value {
            "csaf" => Some(Self::Csaf),
            "gitlab" => Some(Self::Gitlab),
            "json" => Some(Self::Json),
            "junit" => Some(Self::Junit),
            "sarif" => Some(Self::Sarif),
            _ => None,
        }
    }

    /// Whether the handler prints its `Scan completed in …` block for this format (`!isJson`).
    pub(super) fn prints_banner(self) -> bool {
        self != Self::Json
    }
}

/// `startScanProgress`'s row for a scan that listed `count` findings: a yellow warning glyph (`!` when `TERM` is
/// `linux`), the label and the dimmed summary.
pub(super) fn found_row(style: Style, count: usize, took: Duration, term_is_linux: bool) -> String {
    let glyph = if term_is_linux { "!" } else { "\u{26a0}" };
    let summary = style.dim(&format!("\u{2014} {count} found \u{b7} {}", elapsed(took)));

    format!("  {} Known vulnerabilities (OSV) {summary}\n", style.yellow(glyph))
}

/// The block `pail.info(dim("Scan completed in …"))` writes to stdout, or `None` where this crate cannot lay it out as
/// pail does (a coloured header, a message wider than a line). `took` is the time of the request: Node counts from just
/// before it to just after the progress row, a difference no run reproduces.
pub(super) fn banner(layout: Layout, took: Duration) -> Option<String> {
    let message = format!("Scan completed in {}", elapsed(took));

    (!layout.colour && layout.fits_one_line(&message)).then(|| layout.block(Level::Info, &message))
}

/// `advisoryUri` of `src/report/finding.ts`.
fn advisory_uri(id: &str) -> String {
    if id.starts_with("CVE-") {
        format!("https://nvd.nist.gov/vuln/detail/{id}")
    } else if id.starts_with("GHSA-") {
        format!("https://github.com/advisories/{id}")
    } else {
        format!("https://osv.dev/vulnerability/{id}")
    }
}

/// `advisorySourceName`.
fn advisory_source(id: &str) -> &'static str {
    if id.starts_with("CVE-") {
        "NVD"
    } else if id.starts_with("GHSA-") {
        "GitHub Advisory Database"
    } else {
        "OSV"
    }
}

/// `vuln.summary || "Advisory <id>"`.
fn description(vuln: &Vuln) -> String {
    if vuln.summary.is_empty() {
        format!("Advisory {}", vuln.id)
    } else {
        vuln.summary.clone()
    }
}

const CUT: &str = "the first line of a summary is cut inside a surrogate pair";

/// The first line of the summary at 200 UTF-16 units, as SARIF, CSAF and JUnit title a finding.
fn first_line(vuln: &Vuln) -> Result<String, String> {
    first_line_200(&vuln.summary).ok_or_else(|| CUT.to_owned())
}

/// The package and advisory of every finding, in the order the handler lists them: the packages in lockfile order, each
/// package's findings in the order OSV gave them.
fn findings<'a>(entries: &'a [Entry<'_>]) -> impl Iterator<Item = (&'a Entry<'a>, &'a Vuln)> {
    entries.iter().flat_map(|entry| entry.vulns.iter().map(move |vuln| (entry, vuln)))
}

/// `emitSarif(...)` with no policy decision and no unauditable package, as `JSON.stringify(…, undefined, 2)` and a line
/// feed: the `run` has no `invocations` key, and the lockfile path is `package.json`.
fn sarif(entries: &[Entry<'_>]) -> Result<String, String> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut rules = Vec::new();
    let mut results = Vec::new();

    for (entry, vuln) in findings(entries) {
        let level = vuln.severity.sarif_level();
        let label = vuln.severity.label();
        let package = format!("{}@{}", entry.package.name, entry.package.version);

        if seen.insert(&vuln.id) {
            rules.push(J::Obj(vec![
                ("defaultConfiguration", J::Obj(vec![("level", J::s(level))])),
                ("fullDescription", J::Obj(vec![("text", J::s(description(vuln)))])),
                ("helpUri", J::s(advisory_uri(&vuln.id))),
                ("id", J::s(&vuln.id)),
                ("name", J::s(&vuln.id)),
                (
                    "properties",
                    J::Obj(vec![
                        ("precision", J::s("very-high")),
                        ("security-severity", J::s(to_fixed_1(vuln.score()))),
                        ("severity-label", J::s(label)),
                        (
                            "tags",
                            J::Arr(vec![
                                J::s("security"),
                                J::s("vulnerability"),
                                J::s("supply-chain"),
                                J::s(format!("severity:{label}")),
                            ]),
                        ),
                    ]),
                ),
                ("shortDescription", J::Obj(vec![("text", J::s(first_line(vuln)?))])),
            ]));
        }

        let summary = if vuln.summary.is_empty() { "no summary" } else { &vuln.summary };
        let fix = if vuln.fixed.is_empty() { String::new() } else { format!(" (fix: {})", vuln.fixed.join(", ")) };
        let mut properties = Vec::new();

        if !vuln.aliases.is_empty() {
            properties.push(("aliases", J::strings(&vuln.aliases)));
        }

        if let Some(score) = vuln.cvss {
            properties.push(("cvssScore", J::num(score)));
        }

        if !vuln.fixed.is_empty() {
            properties.push(("fixedVersions", J::strings(&vuln.fixed)));
        }

        properties.push(("packageName", J::s(entry.package.name)));
        properties.push(("packageVersion", J::s(entry.package.version)));
        properties.push(("severityLabel", J::s(label)));

        results.push(J::Obj(vec![
            ("level", J::s(level)),
            (
                "locations",
                J::Arr(vec![J::Obj(vec![
                    (
                        "logicalLocations",
                        J::Arr(vec![J::Obj(vec![("kind", J::s("package")), ("name", J::s(&package))])]),
                    ),
                    (
                        "physicalLocation",
                        J::Obj(vec![("artifactLocation", J::Obj(vec![("uri", J::s("package.json"))]))]),
                    ),
                ])]),
            ),
            ("message", J::Obj(vec![("text", J::s(format!("{}: {package} \u{2014} {summary}{fix}", vuln.id)))])),
            (
                "partialFingerprints",
                J::Obj(vec![
                    ("advisoryId", J::s(&vuln.id)),
                    ("package", J::s(entry.package.name)),
                    ("version", J::s(entry.package.version)),
                ]),
            ),
            ("properties", J::Obj(properties)),
            ("ruleId", J::s(&vuln.id)),
        ]));
    }

    Ok(J::Obj(vec![
        ("$schema", J::s("https://json.schemastore.org/sarif-2.1.0.json")),
        (
            "runs",
            J::Arr(vec![J::Obj(vec![
                ("results", J::Arr(results)),
                (
                    "tool",
                    J::Obj(vec![(
                        "driver",
                        J::Obj(vec![
                            ("informationUri", J::s("https://github.com/visulima/visulima")),
                            ("name", J::s("vis-audit")),
                            ("rules", J::Arr(rules)),
                            ("version", J::s("alpha")),
                        ]),
                    )]),
                ),
            ])]),
        ),
        ("version", J::s("2.1.0")),
    ])
    .document())
}

/// `now.toISOString()` without the milliseconds and the `Z`, which `emitJUnitAudit` and `emitGitlabDepScan` stamp.
fn to_seconds(now: &str) -> &str {
    now.get(..19).unwrap_or(now)
}

/// `stripInvalidXml`: the characters XML 1.0 forbids, even escaped or inside CDATA.
fn strip_invalid_xml(text: &str) -> String {
    text.chars()
        .filter(|character| {
            !matches!(character, '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')
        })
        .collect()
}

/// `escapeAttribute`.
fn escape_attribute(text: &str) -> String {
    strip_invalid_xml(text)
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// `cdata`.
fn cdata(text: &str) -> String {
    format!("<![CDATA[{}]]>", strip_invalid_xml(text).replace("]]>", "]]]]><![CDATA[>"))
}

/// The Surefire document of a scan with findings: one failing case per finding in one `vulnerabilities` suite (the
/// `policies` suite is written only when it has a case).
fn junit(now: &str, entries: &[Entry<'_>]) -> Result<String, String> {
    let mut cases = String::new();
    let mut count = 0;

    for (entry, vuln) in findings(entries) {
        let label = vuln.severity.label().to_uppercase();
        let fix = if vuln.fixed.is_empty() { String::new() } else { format!(" (fix: {})", vuln.fixed.join(", ")) };
        let message = format!("{label} {} \u{2014} {}", vuln.id, first_line(vuln)?);
        let text = format!("{}: {}@{}\n{}{fix}", vuln.id, entry.package.name, entry.package.version, description(vuln));

        cases.push_str(&format!(
            "    <testcase classname=\"{}\" name=\"{}\">\n      <failure type=\"{}\" message=\"{}\">{}</failure>\n    </testcase>\n",
            escape_attribute(&format!("{}@{}", entry.package.name, entry.package.version)),
            escape_attribute(&vuln.id),
            escape_attribute(&label),
            escape_attribute(&message),
            cdata(&text)
        ));
        count += 1;
    }

    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites name=\"vis-audit\" tests=\"{count}\" failures=\"{count}\" skipped=\"0\" errors=\"0\" time=\"0\">\n  <testsuite name=\"vulnerabilities\" tests=\"{count}\" failures=\"{count}\" skipped=\"0\" errors=\"0\" timestamp=\"{}\" time=\"0\">\n{cases}  </testsuite>\n</testsuites>\n",
        to_seconds(now)
    ))
}

/// `identifierFromAdvisoryId`.
fn identifier(id: &str) -> J {
    let kind = if id.starts_with("CVE-") {
        "cve"
    } else if id.starts_with("GHSA-") {
        "ghsa"
    } else {
        "osv"
    };

    J::Obj(vec![("name", J::s(id)), ("type", J::s(kind)), ("url", J::s(advisory_uri(id))), ("value", J::s(id))])
}

/// The GitLab dependency-scanning report; the scanner and the analyzer are the same object.
fn gitlab(now: &str, entries: &[Entry<'_>]) -> String {
    let stamp = to_seconds(now);
    let tool = || {
        J::Obj(vec![
            ("id", J::s("vis-audit")),
            ("name", J::s("vis-audit")),
            ("url", J::s("https://github.com/visulima/visulima")),
            ("vendor", J::Obj(vec![("name", J::s("Visulima"))])),
            ("version", J::s("alpha")),
        ])
    };
    let mut vulnerabilities = Vec::new();

    for (entry, vuln) in findings(entries) {
        let (name, version) = (entry.package.name, entry.package.version);
        let mut identifiers = vec![identifier(&vuln.id)];

        identifiers.extend(vuln.aliases.iter().filter(|alias| **alias != vuln.id).map(|alias| identifier(alias)));

        let mut fields = vec![
            ("description", J::s(description(vuln))),
            ("id", J::s(uuid_v5(&format!("vis-audit|{}|{name}@{version}", vuln.id)))),
            ("identifiers", J::Arr(identifiers)),
            (
                "links",
                J::Arr(vec![J::Obj(vec![
                    ("name", J::s(format!("{} advisory", advisory_source(&vuln.id)))),
                    ("url", J::s(advisory_uri(&vuln.id))),
                ])]),
            ),
            (
                "location",
                J::Obj(vec![
                    (
                        "dependency",
                        J::Obj(vec![("package", J::Obj(vec![("name", J::s(name))])), ("version", J::s(version))]),
                    ),
                    ("file", J::s("package.json")),
                ]),
            ),
            ("name", J::s(format!("{}: {name}@{version}", vuln.id))),
            ("severity", J::s(vuln.severity.gitlab())),
        ];

        if !vuln.fixed.is_empty() {
            fields.push(("solution", J::s(format!("Upgrade {name} to {}", vuln.fixed.join(" or ")))));
        }

        vulnerabilities.push(J::Obj(fields));
    }

    J::Obj(vec![
        (
            "scan",
            J::Obj(vec![
                ("analyzer", tool()),
                ("end_time", J::s(stamp)),
                ("scanner", tool()),
                ("start_time", J::s(stamp)),
                ("status", J::s("success")),
                ("type", J::s("dependency_scanning")),
            ]),
        ),
        (
            "schema",
            J::s("https://gitlab.com/gitlab-org/security-products/security-report-schemas/-/raw/v15.2.1/dist/dependency-scanning-report-format.json"),
        ),
        ("version", J::s("15.2.1")),
        ("vulnerabilities", J::Arr(vulnerabilities)),
    ])
    .document()
}

/// `productId`.
fn product_id(name: &str, version: &str) -> String {
    format!("pkg:npm/{name}@{version}")
}

/// The CSAF document: the tracking id from the UTC date, `now` as the release dates, and the product tree and the
/// advisories when there are findings. A set sorted by `.sort()` is code-unit order, which printable ASCII shares with
/// byte order; `localeCompare` is [`collate`].
fn csaf(now: &str, entries: &[Entry<'_>]) -> Result<String, String> {
    let id = format!("vis-audit-{}", now.get(..10).unwrap_or(now));
    let mut by_package: Vec<(&str, BTreeSet<&str>)> = Vec::new();
    let mut by_advisory: Vec<(&str, Vec<(&Entry<'_>, &Vuln)>)> = Vec::new();

    for (entry, vuln) in findings(entries) {
        match by_package.iter_mut().find(|(name, _)| *name == entry.package.name) {
            Some((_, versions)) => {
                versions.insert(entry.package.version);
            }
            None => by_package.push((entry.package.name, BTreeSet::from([entry.package.version]))),
        }

        match by_advisory.iter_mut().find(|(advisory, _)| *advisory == vuln.id) {
            Some((_, list)) => list.push((entry, vuln)),
            None => by_advisory.push((&vuln.id, vec![(entry, vuln)])),
        }
    }

    by_package.sort_by(|(a, _), (b, _)| collate(a, b));
    by_advisory.sort_by(|(a, _), (b, _)| collate(a, b));

    let branches: Vec<J> = by_package
        .iter()
        .map(|(name, versions)| {
            J::Obj(vec![
                (
                    "branches",
                    J::Arr(
                        versions
                            .iter()
                            .map(|version| {
                                let pid = product_id(name, version);

                                J::Obj(vec![
                                    ("category", J::s("product_version")),
                                    ("name", J::s(*version)),
                                    (
                                        "product",
                                        J::Obj(vec![
                                            ("name", J::s(format!("{name}@{version}"))),
                                            ("product_id", J::s(&pid)),
                                            ("product_identification_helper", J::Obj(vec![("purl", J::s(&pid))])),
                                        ]),
                                    ),
                                ])
                            })
                            .collect(),
                    ),
                ),
                ("category", J::s("product_name")),
                ("name", J::s(*name)),
            ])
        })
        .collect();

    let mut vulnerabilities = Vec::new();

    for (advisory, list) in &by_advisory {
        let sample = list[0].1;
        let products: BTreeSet<String> =
            list.iter().map(|(entry, _)| product_id(entry.package.name, entry.package.version)).collect();
        let all_ids: Vec<&str> = std::iter::once(*advisory).chain(sample.aliases.iter().map(String::as_str)).collect();
        let cve = if advisory.starts_with("CVE-") {
            Some(*advisory)
        } else {
            all_ids.iter().copied().find(|candidate| candidate.starts_with("CVE-"))
        };
        let others: Vec<J> = all_ids
            .iter()
            .filter(|candidate| Some(**candidate) != cve)
            .map(|candidate| {
                let system = if candidate.starts_with("GHSA-") { "GitHub Security Advisory" } else { "OSV" };

                J::Obj(vec![("system_name", J::s(system)), ("text", J::s(*candidate))])
            })
            .collect();
        let title = first_line(sample)?;
        let mut fields = Vec::new();

        if let Some(cve) = cve {
            fields.push(("cve", J::s(cve)));
        }

        if !others.is_empty() {
            fields.push(("ids", J::Arr(others)));
        }

        let product_list = J::Arr(products.iter().map(J::s).collect());

        fields.push((
            "notes",
            J::Arr(vec![J::Obj(vec![
                ("category", J::s("description")),
                ("text", J::s(description(sample))),
                ("title", J::s("Advisory description")),
            ])]),
        ));
        fields.push(("product_status", J::Obj(vec![("known_affected", J::Arr(products.iter().map(J::s).collect()))])));
        fields.push((
            "references",
            J::Arr(vec![J::Obj(vec![
                ("category", J::s("external")),
                ("summary", J::s(format!("{advisory} advisory record"))),
                ("url", J::s(advisory_uri(advisory))),
            ])]),
        ));
        fields.push((
            "scores",
            J::Arr(vec![J::Obj(vec![
                (
                    "cvss_v3",
                    J::Obj(vec![
                        ("baseScore", J::num(sample.score())),
                        ("baseSeverity", J::s(sample.severity.csaf_base())),
                        ("vectorString", J::s("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:L/I:L/A:L")),
                        ("version", J::s("3.1")),
                    ]),
                ),
                ("products", product_list),
            ])]),
        ));
        fields.push(("title", J::s(if title.is_empty() { (*advisory).to_owned() } else { title })));
        vulnerabilities.push(J::Obj(fields));
    }

    let mut document = vec![(
        "document",
        J::Obj(vec![
            ("category", J::s("csaf_vex")),
            ("csaf_version", J::s("2.0")),
            ("distribution", J::Obj(vec![("tlp", J::Obj(vec![("label", J::s("WHITE"))]))])),
            (
                "publisher",
                J::Obj(vec![
                    ("category", J::s("vendor")),
                    ("name", J::s("vis-audit")),
                    ("namespace", J::s("https://github.com/visulima/visulima")),
                ]),
            ),
            ("title", J::s(format!("vis audit \u{b7} {id}"))),
            (
                "tracking",
                J::Obj(vec![
                    ("current_release_date", J::s(now)),
                    ("id", J::s(&id)),
                    ("initial_release_date", J::s(now)),
                    (
                        "revision_history",
                        J::Arr(vec![J::Obj(vec![
                            ("date", J::s(now)),
                            ("number", J::s("1")),
                            ("summary", J::s("Initial audit emission")),
                        ])]),
                    ),
                    ("status", J::s("final")),
                    ("version", J::s("1")),
                ]),
            ),
        ]),
    )];

    if !branches.is_empty() {
        document.push(("product_tree", J::Obj(vec![("branches", J::Arr(branches))])));
    }

    if !vulnerabilities.is_empty() {
        document.push(("vulnerabilities", J::Arr(vulnerabilities)));
    }

    Ok(J::Obj(document).document())
}

/// The document of a format other than `json` (whose report is [`super::report::report`]) for these findings, with `now`
/// as its clock, `Ok(None)` for `json`, or the reason this crate cannot write it as Node does.
pub(super) fn document(format: Format, now: &str, entries: &[Entry<'_>]) -> Result<Option<String>, String> {
    Ok(Some(match format {
        Format::Json => return Ok(None),
        Format::Sarif => sarif(entries)?,
        Format::Junit => junit(now, entries)?,
        Format::Gitlab => gitlab(now, entries),
        Format::Csaf => csaf(now, entries)?,
    }))
}
