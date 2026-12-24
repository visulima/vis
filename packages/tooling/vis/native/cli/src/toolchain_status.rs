//! `vis toolchain status`, and the state it shares with `install` and `use`: the pins of the workspace, the managers found,
//! the version each pinned tool reports and the manager each pin goes to (`parseExpectedTools`, `findInstalledManagers`,
//! `resolveManagerFor` and `getToolchainStatus` in `src/runtime/toolchain.ts`, rendered by `src/commands/toolchain/handler.ts`).
//!
//! The pins this reads are the ones of the root `package.json` (`engines`, `packageManager`) and of `.nvmrc` / `.node-version`.
//! A workspace with any other source (a `volta` field, `.tool-versions`, a mise or proto file, `toolchain.tools` in the
//! config) is Node's, as is a `package.json` the strict reader declines. Everything is worked out before anything is printed,
//! and Node answers, before it prints anything, when one of these holds:
//!
//! - the run is not in the context of the other `toolchain` commands (see [`crate::toolchain_cmd::context`]), or the arguments
//!   are anything but `--json` and `--exit-code`, each at most once;
//! - a tool or manager did not answer `--version` the way this can reproduce (it took more than two seconds, printed more than
//!   a few kilobytes or something that is not UTF-8, printed no version number but some text, or is an executable file with
//!   neither a `#!` line nor a binary header), or `node` itself reports nothing, which Node answers with its own version;
//! - the report would carry a declaration warning (`checkProjectEnvironment`): a second Node declaration that is not the
//!   same text, a `devEngines` field, or a malformed integrity suffix on `packageManager`;
//! - the text report is not one line per message in pail's plain layout (a colour, a line that may not fit the width).
//!
//! Each manager is asked for its version too, as Node does; every probe is a read-only query that Node repeats.

use std::env;
use std::ffi::OsString;
use std::path::Path;

use crate::js::is_js_whitespace;
use crate::json::{self, Json};
use crate::output::{node_may_cut_short, Output};
use crate::pail::{Layout, Level};
use crate::process::{delegate_because, Kind};
use crate::text::is_ascii_printable;
use crate::toolchain::{first_version, on_path, probe, satisfies, Probe};
use crate::toolchain_cmd::{
    aliases, can_handle, context, find_installed_managers, layout, starts_alike, Context, Detected, MANAGERS,
};
use crate::toolchain_write::{self, Read};

/// Files that pin tools in a format this does not read (`parseToolVersions`, `parseMiseToml`, `parsePrototools`).
const UNSUPPORTED_FILES: [&str; 5] = [".tool-versions", ".prototools", ".mise.toml", "mise.toml", ".config/mise.toml"];

/// Where a pin was read from (`PinSource`); `vis.config.ts` is the source of a pin typed on the command line.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    Engines,
    PackageManager,
    Nvmrc,
    NodeVersion,
    Config,
}

impl Source {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Engines => "engines",
            Self::PackageManager => "packageManager",
            Self::Nvmrc => ".nvmrc",
            Self::NodeVersion => ".node-version",
            Self::Config => "vis.config.ts",
        }
    }
}

/// One expected tool version (`ToolSpec`).
#[derive(Clone)]
pub(crate) struct Pin {
    pub(crate) tool: &'static str,
    pub(crate) version: String,
    pub(crate) source: Source,
}

/// The manager a pin goes to (`ResolvedManager`).
pub(crate) struct Resolved {
    pub(crate) name: &'static str,
    pub(crate) installed: bool,
    pub(crate) note: Option<String>,
}

/// One row of the tools report (`ToolStatus`).
pub(crate) struct Row {
    pub(crate) pin: Pin,
    pub(crate) actual: Option<String>,
    pub(crate) manager: Resolved,
    pub(crate) matches: bool,
}

/// What `status` and `install` read: the managers found and one row per pin.
pub(crate) struct State {
    pub(crate) detected: Vec<Detected>,
    pub(crate) rows: Vec<Row>,
}

/// `normalizeToolName` for an ASCII name; `Err` for one that is not, whose lower case this does not compute.
pub(crate) fn normalize_tool(raw: &str) -> Result<Option<&'static str>, ()> {
    if !raw.is_ascii() {
        return Err(());
    }

    Ok(match raw.to_ascii_lowercase().as_str() {
        "aube" => Some("aube"),
        "bun" => Some("bun"),
        "go" | "golang" => Some("go"),
        "node" | "nodejs" => Some("node"),
        "npm" => Some("npm"),
        "pnpm" => Some("pnpm"),
        "python" | "python3" => Some("python"),
        "ruby" => Some("ruby"),
        "rust" | "rustc" => Some("rust"),
        "yarn" => Some("yarn"),
        _ => None,
    })
}

/// Whether a JavaScript value is falsy (`if (rootPkg.engines)`): the cases the strict reader gives.
fn falsy(value: &Json) -> bool {
    match value {
        Json::Null => true,
        Json::Bool(flag) => !flag,
        Json::Int(number) => *number == 0,
        Json::Str(text) => text.is_empty(),
        Json::Array(_) | Json::Object(_) => false,
    }
}

/// `merged.set(spec.tool, spec)`: a tool keeps the place of its first pin and takes the value of the last.
fn add(pins: &mut Vec<Pin>, pin: Pin) {
    match pins.iter_mut().find(|known| known.tool == pin.tool) {
        Some(known) => *known = pin,
        None => pins.push(pin),
    }
}

/// The content of `.nvmrc` or `.node-version` as `readVersionFile` reads it: the trimmed text of the first of the two that has
/// any. `Err` for a file this does not read exactly, `Ok(None)` for neither.
fn version_file(root: &Path) -> Result<Option<(Source, String)>, ()> {
    for (name, source) in [(".nvmrc", Source::Nvmrc), (".node-version", Source::NodeVersion)] {
        let path = root.join(name);

        // `isAccessibleSync`: a dangling link is not there.
        if !path.exists() {
            continue;
        }

        let content = std::fs::read_to_string(&path).map_err(|_| ())?;

        if !content.is_ascii() {
            return Err(());
        }

        let content = content.trim_matches(is_js_whitespace);

        if !content.is_empty() {
            return Ok(Some((source, content.strip_prefix('v').unwrap_or(content).to_owned())));
        }
    }

    Ok(None)
}

/// The pins of a workspace, in the order Node merges them, or `None` for a workspace with a source this does not read.
fn read_pins(root: &Path, manifest: Option<&toolchain_write::Manifest>) -> Option<Vec<Pin>> {
    if UNSUPPORTED_FILES.iter().any(|name| root.join(name).symlink_metadata().is_ok()) {
        return None;
    }

    let mut pins = Vec::new();

    if let Some(manifest) = manifest {
        if manifest.get("volta").is_some_and(|value| !falsy(value)) {
            return None;
        }

        if let Some(engines) = manifest.get("engines").filter(|value| !falsy(value)) {
            let Json::Object(entries) = engines else { return None };

            for (name, version) in entries {
                if let (Some(tool), Json::Str(version)) = (normalize_tool(name).ok()?, version) {
                    add(&mut pins, Pin { tool, version: version.clone(), source: Source::Engines });
                }
            }
        }

        if let Some(field) = manifest.get("packageManager").filter(|value| !falsy(value)) {
            let Json::Str(field) = field else { return None };

            if !is_ascii_printable(field) {
                return None;
            }

            // `parsePackageManagerField`: the part before the first `+`, then `^(pnpm|yarn|npm|bun)@(.+)$`.
            let head = field.split('+').next().unwrap_or_default();

            if let Some((name, version)) = head.split_once('@') {
                if matches!(name, "pnpm" | "yarn" | "npm" | "bun") && !version.is_empty() {
                    if let Some(tool) = normalize_tool(name).ok()? {
                        add(&mut pins, Pin { tool, version: version.to_owned(), source: Source::PackageManager });
                    }
                }
            }
        }
    }

    if let Some((source, version)) = version_file(root).ok()? {
        add(&mut pins, Pin { tool: "node", version, source });
    }

    Some(pins)
}

/// The version text of a probe: `queryManagerVersion`. `Ok(None)` for a binary that fails or prints nothing, `Err` for an
/// answer this cannot reproduce.
fn query_version(binary: &Path, args: &[&str]) -> Result<Option<String>, ()> {
    if !starts_alike(binary) {
        return Err(());
    }

    match probe(binary, args) {
        Probe::Failed => Ok(None),
        Probe::Undecided => Err(()),
        Probe::Answered(bytes) => {
            let output = String::from_utf8(bytes).map_err(|_| ())?;

            if let Some(version) = first_version(&output) {
                return Ok(Some(version.to_owned()));
            }

            // `output.trim() || undefined`: some text with no version number is the answer itself.
            if output.trim_matches(is_js_whitespace).is_empty() {
                Ok(None)
            } else {
                Err(())
            }
        }
    }
}

/// `locateToolVersion`: the version the first binary of a tool that answers reports. `Err` when that cannot be reproduced,
/// which includes a `node` that reports nothing (Node then answers with the version of the process that runs it).
fn tool_version(tool: &str) -> Result<Option<String>, ()> {
    let args: &[&str] = if tool == "go" { &["version"] } else { &["--version"] };

    for candidate in aliases(tool) {
        if let Some(binary) = on_path(candidate) {
            if let Some(version) = query_version(&binary, args)? {
                return Ok(Some(version));
            }
        }
    }

    if tool == "node" {
        Err(())
    } else {
        Ok(None)
    }
}

/// `preferenceFor`: the managers that could serve a pin, in order of preference.
fn preference(source: Source, tool: &str) -> &'static [&'static str] {
    match source {
        Source::NodeVersion | Source::Nvmrc => &["fnm", "nvm", "volta", "proto", "mise", "asdf"],
        Source::PackageManager => match tool {
            "pnpm" | "yarn" => &["self-activate", "volta", "proto", "mise", "corepack"],
            "npm" => &["volta", "proto", "mise", "asdf", "corepack"],
            "aube" => &["mise"],
            "bun" => &["proto", "mise", "asdf"],
            _ => &["volta", "proto", "mise"],
        },
        Source::Engines | Source::Config => &MANAGERS,
    }
}

/// `resolveManagerFor`: the manager a pin goes to, given the managers found and the one the config prefers.
pub(crate) fn resolve_manager(pin: &Pin, detected: &[Detected], preferred: Option<&str>) -> Resolved {
    let found = |name: &str| detected.iter().find(|manager| manager.name == name);

    if let Some(name) = preferred
        .and_then(|name| MANAGERS.iter().copied().find(|known| *known == name))
        .filter(|name| can_handle(name, pin.tool))
    {
        return match found(name) {
            Some(manager) => Resolved { name, installed: manager.installed, note: None },
            None => Resolved {
                name,
                installed: false,
                note: Some(format!("{name} is the preferred manager but isn't on PATH")),
            },
        };
    }

    let order = preference(pin.source, pin.tool);

    for name in order {
        if *name == "self-activate" {
            // Only meaningful for pnpm and yarn when their binary is installed.
            if matches!(pin.tool, "pnpm" | "yarn") && on_path(pin.tool).is_some() {
                return Resolved {
                    name,
                    installed: true,
                    note: Some(format!(
                        "{} will activate {} from the package.json pin on next invocation",
                        pin.tool, pin.version
                    )),
                };
            }

            continue;
        }

        if can_handle(name, pin.tool) && found(name).is_some_and(|manager| manager.installed) {
            return Resolved { name, installed: true, note: None };
        }
    }

    // The first capable manager, installed or not, so that the report can still name one.
    for name in order {
        if *name != "self-activate" && can_handle(name, pin.tool) {
            return Resolved {
                name,
                installed: false,
                note: Some(format!(
                    "{name} can install {} \u{2014} run `vis toolchain install` after adding it to PATH",
                    pin.tool
                )),
            };
        }
    }

    Resolved { name: "none", installed: false, note: Some("No manager knows how to install this tool".to_owned()) }
}

/// What `findInstalledManagers` asks each manager it finds: `<manager> --version`, in the order of `detected`. Every probe is a
/// read-only query that Node repeats; `None` for an answer this cannot reproduce.
pub(crate) fn probe_managers(detected: &[Detected]) -> Option<Vec<Option<String>>> {
    detected
        .iter()
        .map(|manager| match manager.bin_path.as_deref() {
            Some(binary) => query_version(binary, &["--version"]).ok(),
            None => Some(None),
        })
        .collect()
}

/// `getToolchainStatus` for a workspace whose pins this reads, or `None` when Node must answer.
pub(crate) fn read_state(
    root: &Path,
    manifest: Option<&toolchain_write::Manifest>,
    preferred: Option<&str>,
) -> Option<State> {
    let detected = find_installed_managers(root)?;
    let mut rows = Vec::new();

    for pin in read_pins(root, manifest)? {
        let actual = tool_version(pin.tool).ok()?;
        let matches = match &actual {
            Some(actual) => satisfies(actual, &pin.version)?,
            None => false,
        };
        let manager = resolve_manager(&pin, &detected, preferred);

        rows.push(Row { pin, actual, manager, matches });
    }

    Some(State { detected, rows })
}

/// The `status` arguments: `--json` and `--exit-code`, each at most once, in any order.
fn parse_flags(args: &[String]) -> Option<(bool, bool)> {
    let (mut json, mut exit_code) = (false, false);

    for word in args.get(2..)? {
        let seen = match word.as_str() {
            "--json" => &mut json,
            "--exit-code" => &mut exit_code,
            _ => return None,
        };

        if std::mem::replace(seen, true) {
            return None;
        }
    }

    Some((json, exit_code))
}

/// `checkPackageManagerIntegrity`: whether the `+<algo>.<hex>` suffix of a `packageManager` value is absent or well formed.
fn integrity_is_sound(field: &str) -> bool {
    let Some((_, suffix)) = field.split_once('+') else { return true };
    let Some((algorithm, digest)) = suffix.split_once('.') else { return false };
    let length = match algorithm {
        "sha1" => 40,
        "sha224" => 56,
        "sha256" => 64,
        "sha384" => 96,
        "sha512" => 128,
        _ => return false,
    };

    digest.len() == length && digest.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Whether `checkProjectEnvironment` has no warning for the workspace, which this proves for the cases it can: no `devEngines`,
/// a sound integrity suffix, and Node declarations (`.nvmrc`, `.node-version`, `engines.node`) that are at most one text, which
/// is not a range that nothing satisfies.
fn declarations_are_quiet(root: &Path, manifest: Option<&toolchain_write::Manifest>) -> bool {
    let mut node_texts: Vec<String> = Vec::new();

    for name in [".nvmrc", ".node-version"] {
        let path = root.join(name);

        if path.exists() {
            let Ok(content) = std::fs::read_to_string(&path) else { continue };
            let content = content.trim_matches(is_js_whitespace);

            if !content.is_empty() {
                node_texts.push(content.to_owned());
            }
        }
    }

    if let Some(manifest) = manifest {
        if manifest.get("devEngines").is_some_and(|value| *value != Json::Null) {
            return false;
        }

        if let Some(Json::Object(engines)) = manifest.get("engines") {
            if let Some((_, Json::Str(node))) = engines.iter().find(|(name, _)| name == "node") {
                node_texts.push(node.trim_matches(is_js_whitespace).to_owned());
            }
        }

        if let Some(Json::Str(field)) = manifest.get("packageManager") {
            if !integrity_is_sound(field) {
                return false;
            }
        }
    }

    // Two declarations of one text agree unless the range is one no version satisfies (`>=22 <20`, `>*`, `22 - 20`), which semver's
    // `intersects` reports as no common version even with itself; a comparator or a hyphen range is not judged here.
    node_texts.len() < 2
        || (node_texts.windows(2).all(|pair| pair[0] == pair[1])
            && !node_texts[0].contains(['<', '>'])
            && !node_texts[0].contains(" - "))
}

/// The one-line message of a manager in the report (`renderManagerLine`).
fn manager_line(manager: &Detected, version: Option<&str>) -> String {
    if manager.installed {
        let version = version.map_or_else(String::new, |version| format!(" v{version}"));
        let files = if manager.config_files.is_empty() {
            String::new()
        } else {
            format!(" ({})", manager.config_files.join(", "))
        };

        format!("\u{2713} {}{version}{files}", manager.name)
    } else {
        format!(
            "\u{26a0} {} \u{2014} referenced by {} but not installed",
            manager.name,
            manager.config_files.join(", ")
        )
    }
}

/// The trailing manager hint of a tool row (`renderToolManager`).
fn manager_hint(row: &Row) -> String {
    if row.matches {
        return String::new();
    }

    match (row.manager.name, row.manager.installed) {
        ("none", _) => "\u{2192} (no manager)".to_owned(),
        ("self-activate", _) => String::new(),
        (name, true) => format!("\u{2192} {name}"),
        (name, false) => format!("\u{2192} {name} (missing)"),
    }
}

/// The messages of the text report, each one pail line, with the level it is logged at.
fn report_lines(state: &State, versions: &[Option<String>]) -> Vec<(Level, String)> {
    let mut lines = vec![(Level::Info, String::new()), (Level::Info, "\u{2500}\u{2500} Toolchain \u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}".to_owned())];

    if state.detected.is_empty() {
        lines.push((Level::Info, "  \u{2717} No version manager detected".to_owned()));
        lines.push((Level::Notice, format!("  Install one of: {}", MANAGERS.join(", "))));
    } else {
        for (manager, version) in state.detected.iter().zip(versions) {
            lines.push((Level::Info, format!("  {}", manager_line(manager, version.as_deref()))));
        }
    }

    lines.push((Level::Info, String::new()));

    if state.rows.is_empty() {
        lines.push((
            Level::Info,
            "  No tool pins found \u{2014} add engines.node, .nvmrc, or a manager config file.".to_owned(),
        ));
    } else {
        lines.push((Level::Info, "\u{2500}\u{2500} Tools \u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}".to_owned()));

        for row in &state.rows {
            let icon = match (row.matches, &row.actual) {
                (true, _) => "\u{2713}",
                (false, Some(_)) => "\u{26a0}",
                (false, None) => "\u{2717}",
            };
            let actual =
                row.actual.as_ref().map_or_else(|| "not installed".to_owned(), |actual| format!("actual {actual}"));
            let source = if row.matches { String::new() } else { format!(" [{}]", row.pin.source.label()) };
            let hint = manager_hint(row);
            let suffix = if hint.is_empty() { String::new() } else { format!(" {hint}") };

            lines.push((
                Level::Info,
                format!("  {icon} {} {} \u{2014} {actual}{source}{suffix}", row.pin.tool, row.pin.version),
            ));

            if let Some(note) = &row.manager.note {
                lines.push((Level::Notice, format!("     {note}")));
            }
        }
    }

    if state.rows.iter().any(|row| !row.matches) {
        lines.push((Level::Info, String::new()));
        lines.push((Level::Notice, "  Run `vis toolchain install` to install pinned versions.".to_owned()));
    }

    lines
}

/// `--json`: the report as the document Node writes.
fn report_json(state: &State, versions: &[Option<String>]) -> String {
    let text = |value: &str| Json::Str(value.to_owned());
    let optional = |value: Option<&str>| value.map_or(Json::Null, text);
    let detected = state
        .detected
        .iter()
        .zip(versions)
        .map(|(manager, version)| {
            Json::Object(vec![
                ("binPath".to_owned(), optional(manager.bin_path.as_deref().and_then(Path::to_str))),
                ("configFiles".to_owned(), Json::Array(manager.config_files.iter().map(|file| text(file)).collect())),
                ("installed".to_owned(), Json::Bool(manager.installed)),
                ("name".to_owned(), text(manager.name)),
                ("version".to_owned(), optional(version.as_deref())),
            ])
        })
        .collect();
    let tools = state
        .rows
        .iter()
        .map(|row| {
            Json::Object(vec![
                ("actual".to_owned(), optional(row.actual.as_deref())),
                ("expected".to_owned(), text(&row.pin.version)),
                ("manager".to_owned(), text(row.manager.name)),
                ("managerInstalled".to_owned(), Json::Bool(row.manager.installed)),
                ("matches".to_owned(), Json::Bool(row.matches)),
                ("note".to_owned(), optional(row.manager.note.as_deref())),
                ("source".to_owned(), text(row.pin.source.label())),
                ("tool".to_owned(), text(row.pin.tool)),
            ])
        })
        .collect();
    let document = Json::Object(vec![
        ("declarationWarnings".to_owned(), Json::Array(Vec::new())),
        ("detected".to_owned(), Json::Array(detected)),
        ("tools".to_owned(), Json::Array(tools)),
    ]);

    format!("{}\n", json::stringify(&document, "  "))
}

/// What `vis toolchain status` ends with, or `None` when Node must answer.
fn plan(args: &[String]) -> Option<Output> {
    let (as_json, exit_code) = parse_flags(args)?;
    let Context { root, preferred, has_tools } = context(&env::current_dir().ok()?)?;

    if has_tools {
        return None;
    }

    let manifest = match toolchain_write::read(&root)? {
        Read::Missing => None,
        Read::Found(manifest) => Some(manifest),
    };
    let state = read_state(&root, manifest.as_ref(), preferred.as_deref())?;

    if !declarations_are_quiet(&root, manifest.as_ref()) {
        return None;
    }

    // Each manager that is a program on `PATH` is asked for its version.
    let versions = probe_managers(&state.detected)?;

    let mut output = Output::default();

    if as_json {
        output.stdout = report_json(&state, &versions);
    } else {
        let layout: Layout = layout(args)?;

        if layout.colour {
            return None;
        }

        for (level, message) in report_lines(&state, &versions) {
            let block = layout.block_report(level, &message)?;

            if level.to_stderr() {
                output.stderr.push_str(&block)
            } else {
                output.stdout.push_str(&block)
            }
        }

        output.exit_code = i32::from(exit_code && state.rows.iter().any(|row| !row.matches));
    }

    (!node_may_cut_short(output.stdout.len())).then_some(output)
}

/// Answers `vis toolchain status` natively or hands the whole invocation to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let Some(output) = plan(args) else {
        delegate_because("a `toolchain status` shape the binary does not answer", Kind::Parity, raw_args)
    };

    output.emit("toolchain status")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn detected(name: &'static str, installed: bool) -> Detected {
        Detected {
            name,
            bin_path: installed.then(|| PathBuf::from(format!("/bin/{name}"))),
            config_files: Vec::new(),
            installed,
        }
    }

    fn pin(tool: &'static str, version: &str, source: Source) -> Pin {
        Pin { tool, version: version.to_owned(), source }
    }

    #[test]
    fn a_tool_keeps_its_place_and_takes_the_last_value() {
        let mut pins = Vec::new();

        add(&mut pins, pin("node", ">=18", Source::Engines));
        add(&mut pins, pin("pnpm", "9", Source::Engines));
        add(&mut pins, pin("node", "22", Source::Nvmrc));

        assert_eq!(
            pins.iter().map(|known| (known.tool, known.version.as_str())).collect::<Vec<_>>(),
            [("node", "22"), ("pnpm", "9")]
        );
    }

    #[test]
    fn a_pin_goes_to_the_first_installed_manager_of_its_source() {
        let found = [detected("proto", false), detected("volta", true), detected("mise", true), detected("fnm", true)];

        // An engines pin walks every manager in order, a `.nvmrc` pin prefers fnm.
        assert_eq!(resolve_manager(&pin("node", "22", Source::Engines), &found, None).name, "mise");
        assert_eq!(resolve_manager(&pin("node", "22", Source::Nvmrc), &found, None).name, "fnm");
        assert_eq!(resolve_manager(&pin("rust", "1", Source::Engines), &found, None).name, "mise");
        // A preferred manager that handles the tool wins, installed or not, and is reported missing when it was not found.
        assert_eq!(resolve_manager(&pin("node", "22", Source::Engines), &found, Some("mise")).name, "mise");

        let missing = resolve_manager(&pin("node", "22", Source::Engines), &found, Some("asdf"));

        assert!(!missing.installed);
        assert_eq!(missing.note.as_deref(), Some("asdf is the preferred manager but isn't on PATH"));
        // One that cannot handle the tool is no preference.
        assert_eq!(resolve_manager(&pin("pnpm", "9", Source::Engines), &found, Some("fnm")).name, "mise");
    }

    #[test]
    fn nothing_installed_names_the_first_capable_manager() {
        let none = resolve_manager(&pin("node", "22", Source::Nvmrc), &[], None);

        assert_eq!((none.name, none.installed), ("fnm", false));
        assert_eq!(
            none.note.as_deref(),
            Some("fnm can install node \u{2014} run `vis toolchain install` after adding it to PATH")
        );

        let aube = resolve_manager(&pin("aube", "1", Source::PackageManager), &[], None);

        assert_eq!(aube.name, "mise");
        assert_eq!(resolve_manager(&pin("node", "22", Source::PackageManager), &[], None).name, "volta");
    }

    #[test]
    fn the_integrity_suffix_has_the_length_of_its_algorithm() {
        let sha512 = format!("pnpm@10.0.0+sha512.{}", "a".repeat(128));

        assert!(integrity_is_sound("pnpm@10.0.0"));
        assert!(integrity_is_sound(&sha512));
        assert!(!integrity_is_sound(&sha512.replace('a', "A")));
        assert!(!integrity_is_sound(&sha512[..sha512.len() - 1]));
        assert!(!integrity_is_sound("pnpm@10.0.0+sha512"));
        assert!(!integrity_is_sound("pnpm@10.0.0+md5.abcd"));
    }

    #[test]
    fn the_flags_are_json_and_exit_code_once_each() {
        let words = |rest: &[&str]| {
            ["toolchain", "status"].iter().chain(rest).map(|word| (*word).to_owned()).collect::<Vec<_>>()
        };

        assert_eq!(parse_flags(&words(&[])), Some((false, false)));
        assert_eq!(parse_flags(&words(&["--exit-code", "--json"])), Some((true, true)));

        for rejected in [&["--json", "--json"][..], &["--json=true"], &["x"], &["--no-json"], &["-j"]] {
            assert_eq!(parse_flags(&words(rejected)), None, "{rejected:?}");
        }
    }

    #[test]
    fn tool_names_follow_the_aliases() {
        assert_eq!(normalize_tool("NodeJS"), Ok(Some("node")));
        assert_eq!(normalize_tool("golang"), Ok(Some("go")));
        assert_eq!(normalize_tool("rustc"), Ok(Some("rust")));
        assert_eq!(normalize_tool("vscode"), Ok(None));
        assert_eq!(normalize_tool("n\u{f6}de"), Err(()));
    }

    #[test]
    fn a_report_without_managers_says_so() {
        let state = State { detected: Vec::new(), rows: Vec::new() };
        let lines = report_lines(&state, &[]);

        assert_eq!(lines[2].1, "  \u{2717} No version manager detected");
        assert_eq!(
            lines[3],
            (Level::Notice, "  Install one of: proto, mise, fnm, volta, asdf, nvm, corepack".to_owned())
        );
        assert_eq!(
            lines.last().unwrap().1,
            "  No tool pins found \u{2014} add engines.node, .nvmrc, or a manager config file."
        );
    }
}
