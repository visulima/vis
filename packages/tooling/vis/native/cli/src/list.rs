//! Native `vis list`: the default project listing, as a table or JSON, for a JS-only workspace.
//!
//! Mirrors the no-filter path of `packages/tooling/vis/src/commands/list/handler.ts`. The arguments are
//! parsed by the tree that `manifest.json` describes (see [`crate::clap_tree`]): an option or word the command
//! does not declare is Node's error, printed in Node's words. Every declared flag the listing does not reproduce
//! (`--deps`, `--targets`, `--inferred`, `--query`, `--tag`, ndjson, bad formats, globals) is delegated to Node
//! before any side effect, as is any root the gates reject.
//!
//! The root is the one `findMonorepoRootSync` picks for the working directory (see
//! [`monorepo_root`]). The inherited `VIS_MONOREPO_ROOT` is not read, so it cannot change the answer. Target names
//! come from `package.json` scripts alone. That is exact only when no inference detector applies to
//! the project (`targets::inference_applies`, whose registry `__tests__/native/script-targets-parity.test.ts` and
//! `list-inference-triggers.test.ts` check for drift) and no config changes the target set. Node prints tips and
//! first-run notices to stderr outside CI, so the native path needs the same quiet context `advisories` uses.

use std::collections::HashSet;
use std::env;
use std::ffi::OsString;
use std::path::Path;

use serde::de::{self, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use crate::clap_tree::{self, Outcome, Parsed};
use crate::graph::{project_graph_with_manifests, Manifests, Project, ProjectGraph};
use crate::js::RESERVED_NAMES;
use crate::node_context::{monorepo_root, output_settings_are_default};
use crate::output::write_stdout;
use crate::package_json::{parse_field, PackageJson, LIST_FIELDS};
use crate::targets::{directory_names, inference_applies};
use crate::vis_config;

/// Targets listed before the table cell is shortened to `a, b, c, d… (n)`.
const TABLE_TARGET_LIMIT: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Format {
    Table,
    Json,
}

/// The flags the native listing reproduces; every other flag the command declares (and every global one) is Node's.
const NATIVE_FLAGS: [&str; 2] = ["json", "format"];

/// The output format the arguments ask for, or `None` for a shape this module does not answer: a flag it does not
/// reproduce (`--deps`, `--targets`, `--inferred`, `--query`, `--tag`, a global option) or a format other than
/// `table` and `json` (`ndjson` and the bad ones are Node's, with its own error).
fn format_of(parsed: &Parsed) -> Option<Format> {
    if !parsed.passed().iter().all(|flag| NATIVE_FLAGS.contains(flag)) {
        return None;
    }

    let raw = match parsed.value("format") {
        Some(value) => value,
        None if parsed.flag("json") => "json",
        None => "table",
    };

    match raw.to_lowercase().as_str() {
        "table" => Some(Format::Table),
        "json" => Some(Format::Json),
        _ => None,
    }
}

/// Script targets of one project, in file order. Duplicate, integer-like and non-string
/// entries, empty commands and reserved names are left to Node, since JS key order, last-wins
/// parsing and prototype-sensitive assignment are not reproduced here.
#[derive(Default)]
pub(crate) struct Scripts(pub(crate) Vec<(String, String)>);

impl<'de> Deserialize<'de> for Scripts {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ScriptsVisitor)
    }
}

struct ScriptsVisitor;

impl<'de> Visitor<'de> for ScriptsVisitor {
    type Value = Scripts;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a scripts map")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Scripts, A::Error> {
        let mut scripts: Vec<(String, String)> = Vec::new();

        while let Some(key) = map.next_key::<String>()? {
            let value = map.next_value::<String>()?;

            // Node's mergeTarget sets `command` only for a truthy script, so an empty value has no
            // command there and the listing omits the property, which JsonTarget cannot reproduce.
            if key.is_empty() || key.bytes().all(|byte| byte.is_ascii_digit()) || !key.is_ascii() {
                return Err(de::Error::custom("script name left to Node"));
            }

            if value.is_empty() || RESERVED_NAMES.contains(&key.as_str()) {
                return Err(de::Error::custom("script left to Node"));
            }

            if scripts.iter().any(|(name, _)| *name == key) {
                return Err(de::Error::custom("duplicate script name"));
            }

            scripts.push((key, value));
        }

        Ok(Scripts(scripts))
    }
}

/// A dependency map, read for its keys only. `null` and any non-object delegate, because Node's
/// `Object.hasOwn` throws on them.
#[derive(Default)]
struct DepNames(Vec<String>);

impl<'de> Deserialize<'de> for DepNames {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(DepNamesVisitor)
    }
}

struct DepNamesVisitor;

impl<'de> Visitor<'de> for DepNamesVisitor {
    type Value = DepNames;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a dependency map")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<DepNames, A::Error> {
        let mut names = Vec::new();

        while let Some(key) = map.next_key::<String>()? {
            map.next_value::<IgnoredAny>()?;
            names.push(key);
        }

        Ok(DepNames(names))
    }
}

/// The `package.json` fields the listing reads.
#[derive(Default)]
pub(crate) struct Manifest {
    pub(crate) scripts: Scripts,
    dependencies: DepNames,
    dev_dependencies: DepNames,
    optional_dependencies: DepNames,
    peer_dependencies: DepNames,
}

impl Manifest {
    /// The listing's reading of a parsed manifest, or `None` for a shape left to Node: a repeated field, or a
    /// `scripts` or dependency field that is not a map the rules above accept (`null` included).
    pub(crate) fn read(package: &PackageJson) -> Option<Self> {
        if package.repeats(LIST_FIELDS) {
            return None;
        }

        Some(Self {
            scripts: parse_field(package.scripts.as_deref())?,
            dependencies: parse_field(package.dependencies.as_deref())?,
            dev_dependencies: parse_field(package.dev_dependencies.as_deref())?,
            optional_dependencies: parse_field(package.optional_dependencies.as_deref())?,
            peer_dependencies: parse_field(package.peer_dependencies.as_deref())?,
        })
    }

    pub(crate) fn declares(&self, name: &str) -> bool {
        [&self.dependencies, &self.dev_dependencies, &self.optional_dependencies, &self.peer_dependencies]
            .iter()
            .any(|block| block.0.iter().any(|key| key == name))
    }
}

/// One project's script targets, or `None` when Node must answer for it.
fn project_scripts(root: &Path, directory: &str, package: &PackageJson) -> Option<Vec<(String, String)>> {
    if directory == "." || !directory.is_ascii() {
        return None;
    }

    let project = root.join(directory);
    let manifest = Manifest::read(package)?;

    if inference_applies(&project, &directory_names(&project)?, &|name| manifest.declares(name))? {
        return None;
    }

    // A project without scripts can still get synthesized targets, so Node answers it.
    if manifest.scripts.0.is_empty() {
        return None;
    }

    Some(manifest.scripts.0)
}

#[derive(Serialize)]
struct JsonProject<'a> {
    name: &'a str,
    root: &'a str,
    tags: Vec<&'a str>,
    targets: Vec<JsonTarget<'a>>,
    #[serde(rename = "type")]
    kind: &'a str,
}

#[derive(Serialize)]
struct JsonTarget<'a> {
    aliases: Vec<&'a str>,
    command: &'a str,
    name: &'a str,
}

/// One listed project: name, directory, project type and script targets in file order.
struct Listed {
    name: String,
    directory: String,
    kind: &'static str,
    targets: Vec<(String, String)>,
}

/// One project as the listing shows it, or `None` when Node must answer for it: a non-ASCII name, or any of the
/// reasons [`project_scripts`] gives.
fn list_project(root: &Path, name: &str, project: &Project, manifests: &Manifests) -> Option<Listed> {
    if !name.is_ascii() {
        return None;
    }

    Some(Listed {
        directory: project.directory.clone(),
        kind: project.project_type.as_str(),
        name: name.to_owned(),
        targets: project_scripts(root, &project.directory, manifests.get(name)?)?,
    })
}

fn collect(root: &Path, graph: &ProjectGraph, manifests: &Manifests) -> Option<Vec<Listed>> {
    graph.projects.iter().map(|(name, project)| list_project(root, name, project, manifests)).collect()
}

/// Whether no inference detector applies to any project and every project has script targets, so
/// that Node adds nothing (inputs, synthesized targets) beyond the `package.json` scripts.
/// `affected` uses it to know no project declares an external input. It stops at the first project Node must answer
/// for and keeps no listing.
pub(crate) fn inference_free(root: &Path, graph: &ProjectGraph, manifests: &Manifests) -> bool {
    graph.projects.iter().all(|(name, project)| list_project(root, name, project, manifests).is_some())
}

/// How many distinct target names the projects of `graph` hold, when [`inference_free`] holds: the script names
/// across every project, which is what `vis status` counts.
pub(crate) fn unique_target_count(root: &Path, graph: &ProjectGraph, manifests: &Manifests) -> Option<usize> {
    let listed = collect(root, graph, manifests)?;
    let names: HashSet<&str> =
        listed.iter().flat_map(|project| project.targets.iter().map(|(name, _)| name.as_str())).collect();

    Some(names.len())
}

/// Column width in UTF-16 units (`String.length`), which equals the char count for the
/// BMP characters this table uses.
fn units(text: &str) -> usize {
    text.chars().count()
}

fn pad(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(units(text))))
}

fn render_table(out: &mut String, header: &[&str], rows: &[Vec<String>]) {
    let widths: Vec<usize> = header
        .iter()
        .enumerate()
        .map(|(index, heading)| rows.iter().map(|row| units(&row[index])).fold(units(heading), usize::max))
        .collect();

    let line = |cells: Vec<String>| -> String {
        cells.iter().enumerate().map(|(index, cell)| pad(cell, widths[index])).collect::<Vec<_>>().join("  ")
    };

    out.push_str(&line(header.iter().map(|heading| (*heading).to_owned()).collect()));
    out.push('\n');
    out.push_str(&widths.iter().map(|width| "─".repeat(*width)).collect::<Vec<_>>().join("──"));
    out.push('\n');

    for row in rows {
        out.push_str(&line(row.clone()));
        out.push('\n');
    }
}

fn targets_cell(targets: &[(String, String)]) -> String {
    let names: Vec<&str> = targets.iter().map(|(name, _)| name.as_str()).collect();

    if names.len() > TABLE_TARGET_LIMIT {
        format!("{}… ({})", names[..TABLE_TARGET_LIMIT].join(", "), names.len())
    } else if names.is_empty() {
        "—".to_owned()
    } else {
        names.join(", ")
    }
}

fn render(listed: &[Listed], format: Format) -> String {
    let mut out = String::new();

    if listed.is_empty() {
        return "No projects found.\n".to_owned();
    }

    match format {
        Format::Json => {
            let projects: Vec<JsonProject> = listed
                .iter()
                .map(|project| JsonProject {
                    kind: project.kind,
                    name: &project.name,
                    root: &project.directory,
                    tags: Vec::new(),
                    targets: project
                        .targets
                        .iter()
                        .map(|(name, command)| JsonTarget { aliases: Vec::new(), command, name })
                        .collect(),
                })
                .collect();

            out.push_str(&serde_json::to_string_pretty(&projects).unwrap_or_default());
            out.push('\n');
        }
        Format::Table => {
            let rows: Vec<Vec<String>> = listed
                .iter()
                .map(|project| {
                    vec![
                        project.name.clone(),
                        project.kind.to_owned(),
                        "—".to_owned(),
                        "—".to_owned(),
                        targets_cell(&project.targets),
                    ]
                })
                .collect();

            render_table(&mut out, &["Project", "Type", "Layer", "Tags", "Targets"], &rows);
            out.push('\n');
            out.push_str(&format!("{} project(s)\n", listed.len()));
        }
    }

    out
}

/// What the native `list` ends a run with.
enum Reply {
    /// The listing, on stdout.
    Listing(String),
    /// The lines Node prints for an option or word `list` does not know, on stderr; the run exits 1.
    Rejection(String),
}

/// Answers `vis list` natively or hands the whole invocation to Node. `args` keeps the raw
/// argv for the delegation; the `String` view is only for matching.
///
/// The arguments are parsed by the tree `manifest.json` describes (see [`clap_tree`]) before anything else is
/// looked at. `list` takes no positional, so a token it does not know is Node's error, in Node's words. A token it
/// knows is not yet an answer: only `--json` and `--format` are reproduced, so the other declared flags are Node's,
/// and the context checks come before any file is read or any byte is written.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let answer = || -> Option<Reply> {
        // The text is printed as typed, which a word that is not UTF-8 would not survive.
        if raw_args.iter().any(|argument| argument.to_str().is_none()) {
            return None;
        }

        let (format, rejection) = match clap_tree::parse(&["list"], args.get(1..)?) {
            Outcome::Parsed(parsed) => (Some(format_of(&parsed)?), None),
            Outcome::Rejected(rejection) => {
                // What was given before the unknown token counts as it does for a parse that succeeded: a global
                // option (`--cwd`, `--debug`) changes what Node does around its error.
                format_of(&rejection.before)?;

                (None, Some(rejection.text))
            }
            // `list` has no positional, so it is strict and a tolerant outcome cannot happen; it is Node's if it did.
            Outcome::Passthrough | Outcome::Decline => return None,
        };

        if !output_settings_are_default() {
            return None;
        }

        let cwd = env::current_dir().ok()?;
        let root = monorepo_root(&cwd)?;

        if !crate::node_context::quiet_context(&cwd, &root) || vis_config::requires_node(&vis_config::read(&root)) {
            return None;
        }

        if let Some(text) = rejection {
            return Some(Reply::Rejection(text));
        }

        let (graph, manifests) = project_graph_with_manifests(&root)?;
        let listed = collect(&root, &graph, &manifests)?;

        Some(Reply::Listing(render(&listed, format?)))
    };

    match answer() {
        Some(Reply::Listing(text)) => {
            write_stdout("list", "the listing", &text);

            std::process::exit(0);
        }
        Some(Reply::Rejection(text)) => {
            crate::output::write_streams("list", "", &format!("{text}\n"));

            std::process::exit(1);
        }
        None => crate::process::delegate_because(
            "a `list` shape the binary does not answer",
            crate::process::Kind::Parity,
            raw_args,
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn argv(list: &[&str]) -> Vec<String> {
        list.iter().map(|item| (*item).to_owned()).collect()
    }

    /// What `run` would print for the arguments after `list`, for the shapes that need no project: the format it
    /// answers with, `Err` for the lines Node prints instead, `None` for a hand-over.
    fn shape(list: &[&str]) -> Option<Result<Format, String>> {
        match clap_tree::parse(&["list"], &argv(list)) {
            Outcome::Parsed(parsed) => format_of(&parsed).map(Ok),
            Outcome::Rejected(rejection) => format_of(&rejection.before).map(|_| Err(rejection.text)),
            Outcome::Passthrough | Outcome::Decline => None,
        }
    }

    #[test]
    fn answers_only_the_plain_listing_shapes() {
        assert_eq!(shape(&[]), Some(Ok(Format::Table)));
        assert_eq!(shape(&["--json"]), Some(Ok(Format::Json)));
        assert_eq!(shape(&["--format=JSON"]), Some(Ok(Format::Json)));
        assert_eq!(shape(&["--format", "table"]), Some(Ok(Format::Table)));
        assert_eq!(shape(&["--json", "--format=table"]), Some(Ok(Format::Table)));
        // A repeated option keeps its last value, as in Node.
        assert_eq!(shape(&["--json", "--json"]), Some(Ok(Format::Json)));
        assert_eq!(shape(&["--format=json", "--format", "table"]), Some(Ok(Format::Table)));
    }

    #[test]
    fn hands_over_every_flag_it_does_not_reproduce() {
        for flags in [
            &["--format=ndjson"][..],
            &["--format=yaml"],
            &["--format"],
            &["--format=json", "--deps"],
            &["--deps"],
            &["--deps", "--internal-only"],
            &["--targets"],
            &["--targets", "--inferred"],
            &["--inferred"],
            &["--query", "tag=x"],
            &["--tag", "x"],
            &["--tag=x"],
            &["--pretty"],
            &["--dep-type", "dependencies"],
            &["--include", "a", "--exclude", "b"],
            &["--cwd", "."],
            &["--verbose"],
            &["-q"],
            &["--no-color"],
            &["--color"],
            &["--help"],
            &["--json=1"],
            &["--json=false"],
        ] {
            assert_eq!(shape(flags), None, "{flags:?}");
        }
    }

    #[test]
    fn rejects_what_it_does_not_know_in_nodes_words() {
        let rejected = |flags: &[&str]| shape(flags).unwrap().unwrap_err();

        assert_eq!(rejected(&["--jsn"]), "Found unknown option \"--jsn\", did you mean --json?");
        assert_eq!(rejected(&["--frobnicate"]), "Found unknown option \"--frobnicate\"");
        assert_eq!(rejected(&["extra"]), "Found unknown argument \"extra\"");
        assert_eq!(rejected(&["--json", "extra"]), "Found unknown argument \"extra\"");
        // An error beside a flag that is Node's is Node's too: the flag changes what Node does around the error.
        for flags in
            [&["--debug", "--jsn"][..], &["--cwd", ".", "--jsn"], &["-q", "--jsn"], &["--tag=x"], &["--deps", "--jsn"]]
        {
            assert_eq!(shape(flags), None, "{flags:?}");
        }
    }

    #[test]
    fn targets_cell_shortens_after_four_names() {
        let names = |list: &[&str]| -> Vec<(String, String)> {
            list.iter().map(|name| ((*name).to_owned(), String::new())).collect()
        };

        assert_eq!(targets_cell(&names(&[])), "—");
        assert_eq!(targets_cell(&names(&["a", "b"])), "a, b");
        assert_eq!(targets_cell(&names(&["a", "b", "c", "d", "e"])), "a, b, c, d… (5)");
    }

    #[test]
    fn scripts_with_empty_or_reserved_entries_are_left_to_node() {
        let parses = |json: &str| serde_json::from_str::<Scripts>(json).is_ok();

        assert!(parses(r#"{"build":"tsc","lint":"eslint ."}"#));
        assert!(!parses(r#"{"build":"tsc","lint":""}"#));

        for name in RESERVED_NAMES {
            assert!(!parses(&format!(r#"{{"{name}":"echo"}}"#)), "{name}");
        }
    }

    #[test]
    fn a_manifest_shape_node_would_read_differently_is_left_to_it() {
        let reads = |json: &str| Manifest::read(&serde_json::from_str(json).unwrap()).is_some();

        assert!(reads(r#"{"name":"a","scripts":{"build":"tsc"},"dependencies":{"b":"1"}}"#));
        assert!(reads(r#"{"scripts":{"build":"tsc"}}"#));
        // The graph reads `null` dependencies as none, the listing does not.
        assert!(!reads(r#"{"scripts":{"build":"tsc"},"dependencies":null}"#));
        assert!(!reads(r#"{"scripts":null}"#));
        assert!(!reads(r#"{"scripts":{"build":"tsc"},"optionalDependencies":{},"optionalDependencies":{}}"#));
        assert!(!reads(r#"{"scripts":{"build":"a"},"scripts":{"build":"b"}}"#));
        // A repeated `name` is the graph's concern only.
        assert!(reads(r#"{"name":"a","name":"b","scripts":{"build":"tsc"}}"#));
    }

    /// A project directory holding the given files (a `/` makes the parent directory), with no manifest fields.
    fn detector_project(label: &str, files: &[&str]) -> std::path::PathBuf {
        let project = env::temp_dir().join(format!("vis-list-detector-{}-{label}", std::process::id()));
        let _ = fs::remove_dir_all(&project);

        fs::create_dir_all(&project).unwrap();

        for file in files {
            let path = project.join(file);

            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }

        project
    }

    fn triggered(label: &str, files: &[&str], manifest: &str) -> bool {
        let project = detector_project(label, files);
        let parsed = Manifest::read(&serde_json::from_str(manifest).unwrap()).unwrap();
        let answer = inference_applies(&project, &directory_names(&project).unwrap(), &|name| parsed.declares(name));

        let _ = fs::remove_dir_all(&project);

        answer.unwrap()
    }

    #[test]
    fn detectors_find_top_level_nested_and_suffix_triggers() {
        assert!(!triggered("none", &["package.json", "src/index.ts"], "{}"));
        assert!(triggered("top", &["package.json", "tsup.config.ts"], "{}"));
        assert!(triggered("nested", &["package.json", ".storybook/main.ts"], "{}"));
        assert!(triggered("deep", &["package.json", "docs/.vitepress/config.ts"], "{}"));
        assert!(triggered("suffix", &["package.json", "Thing.csproj"], "{}"));
        assert!(triggered("dependency", &["package.json"], r#"{"devDependencies":{"vitest":"1"}}"#));
    }

    #[test]
    fn detectors_ignore_a_directory_that_only_shares_a_first_segment() {
        assert!(!triggered("segment", &["package.json", ".storybook/other.ts", "docs/readme.md"], "{}"));
    }

    #[test]
    fn detectors_follow_the_volume_on_name_case() {
        let probe = env::temp_dir().join(format!("vis-list-case-{}", std::process::id()));
        let _ = fs::remove_file(&probe);

        fs::write(&probe, "").unwrap();

        let insensitive = env::temp_dir().join(format!("VIS-LIST-CASE-{}", std::process::id())).exists();

        let _ = fs::remove_file(&probe);

        // `exists` is the oracle: a differently cased trigger counts exactly where the volume treats it as the file.
        assert_eq!(triggered("case", &["package.json", "TSUP.config.ts"], "{}"), insensitive);
    }

    #[test]
    fn table_pads_every_cell_including_the_last() {
        let mut out = String::new();

        render_table(&mut out, &["Project", "Type"], &[vec!["a".to_owned(), "library".to_owned()]]);

        let rule = "─".repeat(16);

        assert_eq!(out, format!("Project  Type   \n{rule}\na        library\n"));
    }
}
