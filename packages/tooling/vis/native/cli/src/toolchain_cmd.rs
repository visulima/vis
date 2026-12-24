//! `vis toolchain detect` and `vis toolchain which <tool>` — the native fast path.
//!
//! Both commands read the environment only: `PATH`, `NVM_DIR`, the root `package.json` and the config files of the
//! version managers (`src/commands/toolchain/handler.ts`, `findInstalledManagers` and `pickPrimaryManager` in
//! `src/runtime/toolchain.ts`). `detect` prints the name of the primary manager. `which` resolves a tool with the manager
//! that would install it: for proto, mise, asdf, volta and fnm it asks the manager (`<manager> which <alias>`), for any
//! other answer it scans `PATH`, and a tool that is nowhere is a pail error with exit status 1. `status` and `use` are
//! answered by [`crate::toolchain_status`] and [`crate::toolchain_use`], which share the managers, the context and the layout
//! of this module; `install` (which runs managers) stays in Node.
//!
//! `isOnPath` of Node and [`crate::toolchain::on_path`] agree: a `PATH` entry holds a binary when a file of that name
//! exists, executable or not (`isAccessibleSync` is `accessSync(path, F_OK)`).
//!
//! Node also asks each manager it finds for `--version`, to show it in `status`; neither command prints it, so this does
//! not run those probes.
//!
//! The whole run is worked out before anything is printed, and goes to Node, before it prints anything, whenever one of
//! these holds:
//!
//! - the arguments are anything but `detect`, or `which` with the name of one tool (a letter-only word that is known once
//!   lowercased): a missing or unknown tool is a plain `Error` in Node, with a stack;
//! - the run is not in the context of the other read-only commands (see [`context`]), or the `vis.config` has a key other
//!   than an inert one and a `toolchain` block of the keys it reads;
//! - `PATH` is not UTF-8, the root `package.json` is a file this does not read exactly as Node's `JSON.parse` does (a
//!   byte order mark, a document `serde_json` rejects), or a manager did not answer `which` the way this can reproduce
//!   (it took more than two seconds, printed more than a few kilobytes or something that is not UTF-8);
//! - the tool is not found and pail's layout cannot be reproduced (see [`layout`]).
//!
//! Asking a manager is a read-only query that Node repeats, so a hand-over after it leaves nothing behind.

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::exit;

use serde_json::Value;

use crate::config_workspace::{module_config, INERT};
use crate::js::is_js_whitespace;
use crate::node_context::{
    config_context_is_native, inherited_root_allows, monorepo_root, output_settings_are_default, quiet_context,
};
use crate::output::{write_stdout, Output};
use crate::pail::{Layout, Level};
use crate::process::{delegate_because, Kind};
use crate::toolchain::{on_path, probe, Probe};
use crate::vis_config::has_vis_config;

/// The managers `findInstalledManagers` looks for, in its order (`MANAGER_ORDER`), which is also the preference order of
/// a catch-all pin such as the one `which` asks for.
pub(crate) const MANAGERS: [&str; 7] = ["proto", "mise", "fnm", "volta", "asdf", "nvm", "corepack"];

/// The tools `which` knows (`KNOWN_TOOLS`).
const TOOLS: [&str; 10] = ["aube", "bun", "go", "node", "npm", "pnpm", "python", "ruby", "rust", "yarn"];

/// The managers that expose `<manager> which <tool>` (`resolveToolBinary`).
const ASKED: [&str; 5] = ["proto", "mise", "asdf", "volta", "fnm"];

/// The binaries a tool is found by, in the order `TOOL_VERSION_QUERY` tries them.
pub(crate) fn aliases(tool: &str) -> &'static [&'static str] {
    match tool {
        "aube" => &["aube"],
        "bun" => &["bun"],
        "go" => &["go"],
        "node" => &["node"],
        "npm" => &["npm"],
        "pnpm" => &["pnpm"],
        "python" => &["python", "python3"],
        "ruby" => &["ruby"],
        "rust" => &["rustc"],
        _ => &["yarn"],
    }
}

/// `MANAGER_CAPABILITIES`: whether a manager installs a tool.
pub(crate) fn can_handle(manager: &str, tool: &str) -> bool {
    match manager {
        // proto and asdf have no plugin for aube; mise installs it.
        "asdf" | "proto" => tool != "aube",
        "corepack" => matches!(tool, "npm" | "pnpm" | "yarn"),
        "fnm" | "nvm" => tool == "node",
        "mise" => true,
        "volta" => matches!(tool, "node" | "npm" | "pnpm" | "yarn"),
        _ => false,
    }
}

/// The config files of each manager that the workspace root may hold (`MANAGER_CONFIG_FILES`); volta and corepack read
/// `package.json` instead.
fn config_files(manager: &str) -> &'static [&'static str] {
    match manager {
        "asdf" => &[".tool-versions"],
        "fnm" => &[".nvmrc", ".node-version"],
        "mise" => &[".mise.toml", ".config/mise.toml", "mise.toml"],
        "nvm" => &[".nvmrc"],
        "proto" => &[".prototools"],
        _ => &[],
    }
}

/// One entry of `findInstalledManagers`; the version it also holds in Node is asked for by `status` only.
pub(crate) struct Detected {
    pub(crate) name: &'static str,
    pub(crate) bin_path: Option<PathBuf>,
    /// The config files that name the manager, as `status` lists them.
    pub(crate) config_files: Vec<&'static str>,
    pub(crate) installed: bool,
}

impl Detected {
    fn has_config(&self) -> bool {
        !self.config_files.is_empty()
    }
}

/// `pkgFieldConfigFiles` for one field: whether `package.json` names it (a non-empty `volta` object, a non-empty
/// `packageManager` string). `None` for a file this does not read the way Node's `JSON.parse` does.
fn package_field(root: &Path, field: &str) -> Option<bool> {
    let path = root.join("package.json");

    // `isAccessibleSync`, then `readJsonSync`: whatever cannot be read throws, and the handler catches it.
    if !path.exists() {
        return Some(false);
    }

    let Ok(bytes) = std::fs::read(&path) else { return Some(false) };

    // Node decodes the bytes with `TextDecoder`, which drops a byte order mark and replaces invalid UTF-8; `JSON.parse`
    // also accepts what `serde_json` refuses (a lone surrogate escape, a number out of range, a deep document).
    if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        return None;
    }

    let manifest: Value = serde_json::from_str(std::str::from_utf8(&bytes).ok()?).ok()?;
    // `pkg[field]` on a value that is no object is `undefined`, or throws for `null`; both end as no config file.
    let Some(value) = manifest.as_object().and_then(|object| object.get(field)) else { return Some(false) };

    Some(match (field, value) {
        ("volta", Value::Object(keys)) => !keys.is_empty(),
        ("volta", Value::Array(items)) => !items.is_empty(),
        ("packageManager", Value::String(text)) => !text.is_empty(),
        _ => false,
    })
}

/// `findInstalledManagers`, without the `--version` probes. `None` for a `package.json` that is not read exactly.
pub(crate) fn find_installed_managers(root: &Path) -> Option<Vec<Detected>> {
    let mut found = Vec::new();
    // pnpm and yarn self-activate from the `packageManager` field, so corepack is not worth naming for a pin they serve.
    let pnpm_or_yarn = on_path("pnpm").is_some() || on_path("yarn").is_some();
    let nvm_dir = env::var_os("NVM_DIR").is_some_and(|value| !value.is_empty());

    for name in MANAGERS {
        let bin_path = if name == "nvm" { None } else { on_path(name) };
        // nvm is a shell function: it counts as installed when `$NVM_DIR` is set.
        let installed = bin_path.is_some() || (name == "nvm" && nvm_dir);
        let config_files: Vec<&'static str> = match name {
            "volta" if package_field(root, "volta")? => vec!["package.json"],
            "corepack" if package_field(root, "packageManager")? => vec!["package.json"],
            "volta" | "corepack" => Vec::new(),
            _ => config_files(name).iter().copied().filter(|file| root.join(file).exists()).collect(),
        };

        // Corepack is named when its binary is there, or when a pin needs it and neither pnpm nor yarn can serve it.
        if name == "corepack" && !installed && (config_files.is_empty() || pnpm_or_yarn) {
            continue;
        }

        if !installed && config_files.is_empty() {
            continue;
        }

        found.push(Detected { name, bin_path, config_files, installed });
    }

    Some(found)
}

/// `pickPrimaryManager`: the name `detect` prints.
fn primary_manager(detected: &[Detected], preferred: Option<&str>) -> String {
    // A preferred manager is named whether or not it was found; `none` is no preference.
    if let Some(preferred) = preferred {
        return preferred.to_owned();
    }

    detected
        .iter()
        .find(|manager| manager.installed && manager.has_config())
        .or_else(|| detected.iter().find(|manager| manager.installed))
        .or_else(|| detected.iter().find(|manager| manager.has_config()))
        .map_or("none", |manager| manager.name)
        .to_owned()
}

/// The installed manager `which` asks for a tool: `resolveManagerFor` for a pin of the config (every manager that can
/// handle the tool, in order), then `detected.find` for the one it names, when that one is installed. A pin whose
/// manager is not installed has no manager, and `which` then scans `PATH`.
fn manager_for<'a>(tool: &str, detected: &'a [Detected], preferred: Option<&str>) -> Option<&'a Detected> {
    let installed = |name: &str| detected.iter().find(|manager| manager.name == name && manager.installed);

    if let Some(preferred) = preferred.filter(|name| can_handle(name, tool)) {
        return installed(preferred);
    }

    MANAGERS.into_iter().filter(|name| can_handle(name, tool)).find_map(installed)
}

/// How `which` ends.
enum Found {
    Path(String),
    /// Nothing answered; the manager that was asked is named in the message.
    Missing(Option<&'static str>),
}

/// Whether the manager is a program both sides start the same way: not an executable file that has neither a `#!` line nor
/// the header of a binary, which libuv's `execvp` and Rust's spawn may hand to `/bin/sh` or refuse, depending on the platform.
pub(crate) fn starts_alike(path: &Path) -> bool {
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;

    let Ok(mut file) = std::fs::File::open(path) else { return true };
    let Ok(metadata) = file.metadata() else { return true };

    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        return true;
    }

    let mut header = [0_u8; 4];

    if file.read_exact(&mut header).is_err() {
        return false;
    }

    header.starts_with(b"#!")
        || header == *b"\x7fELF"
        // Mach-O in both byte orders, and a universal binary.
        || matches!(header, [0xfe, 0xed, 0xfa, 0xce | 0xcf] | [0xce | 0xcf, 0xfa, 0xed, 0xfe] | [0xca, 0xfe, 0xba, 0xbe])
}

/// `resolveToolBinary` or `findOnPathByAlias`, for a manager that may be asked. `None` when a manager answers in a way this
/// cannot reproduce.
fn locate(tool: &str, manager: Option<&Detected>) -> Option<Found> {
    let aliases = aliases(tool);

    if let Some((manager, bin_path)) = manager.and_then(|manager| Some((manager, manager.bin_path.as_deref()?))) {
        if ASKED.contains(&manager.name) {
            if !starts_alike(bin_path) {
                return None;
            }

            for alias in aliases {
                match probe(bin_path, &["which", alias]) {
                    Probe::Answered(bytes) => {
                        let output = String::from_utf8(bytes).ok()?;
                        let trimmed = output.trim_matches(is_js_whitespace);

                        if !trimmed.is_empty() {
                            return Some(Found::Path(trimmed.to_owned()));
                        }
                    }
                    // `execFileSync` throws for a failed run and the handler tries the next alias.
                    Probe::Failed => {}
                    Probe::Undecided => return None,
                }
            }
        }
    }

    for alias in aliases {
        if let Some(path) = on_path(alias) {
            return Some(Found::Path(path.to_str()?.to_owned()));
        }
    }

    Some(Found::Missing(manager.map(|manager| manager.name)))
}

/// The `toolchain` block of a config as `detect` and `which` read it: `preferredManager` of the managers vis detects.
/// `None` for a config these cannot read the same way.
fn preferred_manager(config: &Value) -> Option<Option<String>> {
    let mut preferred = None;

    for (key, value) in config.as_object()? {
        match key.as_str() {
            "$schema" => {}
            "toolchain" => {
                for (key, value) in value.as_object()? {
                    match key.as_str() {
                        "autoInstall" if value.is_boolean() => {}
                        "tools" if value.is_object() => {}
                        // `self-activate` is not a choice of the config, and `none` is the same as no choice.
                        "preferredManager" => match value.as_str()? {
                            "none" => {}
                            name if MANAGERS.contains(&name) => preferred = Some(name.to_owned()),
                            _ => return None,
                        },
                        _ => return None,
                    }
                }
            }
            key if INERT.contains(&key) => {}
            _ => return None,
        }
    }

    Some(preferred)
}

/// Whether the `toolchain` block of a config holds a `tools` entry, which is a pin of the config.
fn config_has_tools(config: &Value) -> bool {
    config
        .get("toolchain")
        .and_then(|toolchain| toolchain.get("tools"))
        .and_then(Value::as_object)
        .is_some_and(|tools| !tools.is_empty())
}

/// The layout pail prints the error in, or `None` when Node's width may differ from what [`Layout::detect`] reads. pail
/// takes `COLUMNS` as the width only when `LINES` is set (and not empty) too; otherwise it asks `tput cols`, which may
/// be missing from `PATH` or fail for the `TERM`, and then Node uses its default width.
pub(crate) fn layout(args: &[String]) -> Option<Layout> {
    let lines_set = env::var_os("LINES").is_some_and(|value| !value.is_empty());

    if env::var_os("COLUMNS").is_some() && !lines_set {
        return None;
    }

    Layout::detect(args)
}

/// What the commands share: the workspace root, the manager the config prefers, and whether the config pins tools of its own
/// (`toolchain.tools`, which `status` and `install` read as pins and the other commands never look at).
pub(crate) struct Context {
    pub(crate) root: PathBuf,
    pub(crate) preferred: Option<String>,
    pub(crate) has_tools: bool,
}

/// The context of a run from `cwd`, or `None` when Node must answer: a unix CI run off a terminal with none of the
/// output settings, under a pnpm workspace root Node's search finds, and a `vis.config` that is absent or a literal that
/// only [`preferred_manager`] can read.
pub(crate) fn context(cwd: &Path) -> Option<Context> {
    let root = monorepo_root(cwd)?;

    if !output_settings_are_default()
        || std::io::IsTerminal::is_terminal(&std::io::stdout())
        || !inherited_root_allows(&root, env::var_os("VIS_MONOREPO_ROOT").as_deref())
        || env::var_os("PATH").is_some_and(|path| path.to_str().is_none())
    {
        return None;
    }

    if has_vis_config(cwd) {
        // Node loads the config of the workspace root only.
        if cwd != root || !config_context_is_native() {
            return None;
        }

        let (_, value) = module_config(&root)?;

        return Some(Context { preferred: preferred_manager(&value)?, has_tools: config_has_tools(&value), root });
    }

    quiet_context(cwd, &root).then_some(Context { root, preferred: None, has_tools: false })
}

/// `vis toolchain detect`, which takes no argument.
fn detect_plan(args: &[String]) -> Option<String> {
    if args.len() != 2 {
        return None;
    }

    let Context { root, preferred, .. } = context(&env::current_dir().ok()?)?;

    Some(primary_manager(&find_installed_managers(&root)?, preferred.as_deref()))
}

/// What `vis toolchain which` ends with: the printed output of the run.
fn which_plan(args: &[String]) -> Option<Output> {
    let [_, _, raw] = args else { return None };
    let tool = raw.to_ascii_lowercase();

    // The name is printed back as it was typed, which is plain letters here.
    if !raw.bytes().all(|byte| byte.is_ascii_alphabetic()) || !TOOLS.contains(&tool.as_str()) {
        return None;
    }

    let Context { root, preferred, .. } = context(&env::current_dir().ok()?)?;
    let detected = find_installed_managers(&root)?;
    let manager = manager_for(&tool, &detected, preferred.as_deref());
    let mut output = Output::default();

    match locate(&tool, manager)? {
        Found::Path(path) => output.stdout = format!("{path}\n"),
        Found::Missing(via) => {
            let via = via.map_or_else(String::new, |name| format!(" or via {name}"));

            output.say(layout(args)?, Level::Error, &format!("{raw} not found in PATH{via}."));
            output.exit_code = 1;
        }
    }

    Some(output)
}

/// Answers `vis toolchain detect` natively or hands the whole invocation to Node. Never returns.
pub fn detect(args: &[String], raw_args: &[OsString]) -> ! {
    let Some(name) = detect_plan(args) else {
        delegate_because("a `toolchain detect` shape the binary does not answer", Kind::Parity, raw_args)
    };

    write_stdout("toolchain detect", "the manager name", format!("{name}\n"));

    exit(0);
}

/// Answers `vis toolchain which <tool>` natively or hands the whole invocation to Node. Never returns.
pub fn which(args: &[String], raw_args: &[OsString]) -> ! {
    let Some(output) = which_plan(args) else {
        delegate_because("a `toolchain which` shape the binary does not answer", Kind::Parity, raw_args)
    };

    output.emit("toolchain which")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_follow_the_table() {
        assert!(can_handle("proto", "node") && can_handle("proto", "rust") && !can_handle("proto", "aube"));
        assert!(can_handle("mise", "aube") && can_handle("mise", "rust"));
        assert!(can_handle("asdf", "rust") && !can_handle("asdf", "aube"));
        assert!(can_handle("fnm", "node") && !can_handle("fnm", "npm"));
        assert!(can_handle("nvm", "node") && !can_handle("nvm", "pnpm"));
        assert!(can_handle("volta", "yarn") && !can_handle("volta", "bun"));
        assert!(can_handle("corepack", "npm") && !can_handle("corepack", "node"));
        assert!(!can_handle("none", "node") && !can_handle("self-activate", "pnpm"));
    }

    fn manager(name: &'static str, installed: bool, has_config: bool) -> Detected {
        Detected {
            name,
            bin_path: installed.then(|| PathBuf::from(format!("/bin/{name}"))),
            config_files: if has_config { vec!["package.json"] } else { Vec::new() },
            installed,
        }
    }

    #[test]
    fn the_primary_manager_is_installed_and_configured_first() {
        let found = [manager("mise", false, true), manager("volta", true, false), manager("asdf", true, true)];

        assert_eq!(primary_manager(&found, None), "asdf");
        assert_eq!(primary_manager(&found[..2], None), "volta");
        assert_eq!(primary_manager(&found[..1], None), "mise");
        assert_eq!(primary_manager(&[], None), "none");
        assert_eq!(primary_manager(&found, Some("fnm")), "fnm");
        assert_eq!(primary_manager(&found, Some("mise")), "mise");
    }

    #[test]
    fn a_manager_is_asked_for_a_tool_it_handles() {
        let found = [manager("fnm", true, false), manager("volta", true, false), manager("proto", false, true)];

        // The order is proto (not installed), mise, fnm, volta: fnm is the first installed one that handles node.
        assert_eq!(manager_for("node", &found, None).map(|manager| manager.name), Some("fnm"));
        assert_eq!(manager_for("pnpm", &found, None).map(|manager| manager.name), Some("volta"));
        assert!(manager_for("bun", &found, None).is_none());
        // A preferred manager that handles the tool is the only one asked, and not when it is not installed.
        assert_eq!(manager_for("node", &found, Some("volta")).map(|manager| manager.name), Some("volta"));
        assert!(manager_for("node", &found, Some("proto")).is_none());
        // One that cannot handle it is no preference at all.
        assert_eq!(manager_for("pnpm", &found, Some("fnm")).map(|manager| manager.name), Some("volta"));
    }

    #[test]
    fn the_config_names_only_the_keys_it_reads() {
        let read = |text: &str| preferred_manager(&serde_json::from_str(text).unwrap());

        assert_eq!(read("{}"), Some(None));
        assert_eq!(read(r#"{"sponsor":{"enabled":false}}"#), Some(None));
        assert_eq!(read(r#"{"toolchain":{"preferredManager":"mise"}}"#), Some(Some("mise".to_owned())));
        assert_eq!(
            read(r#"{"toolchain":{"preferredManager":"none","autoInstall":false,"tools":{"node":"22"}}}"#),
            Some(None)
        );
        assert_eq!(read(r#"{"toolchain":{"preferredManager":"self-activate"}}"#), None);
        assert_eq!(read(r#"{"toolchain":{"preferredManager":"bogus"}}"#), None);
        assert_eq!(read(r#"{"toolchain":{"preferredManager":3}}"#), None);
        assert_eq!(read(r#"{"toolchain":{"other":1}}"#), None);
        assert_eq!(read(r#"{"toolchain":[]}"#), None);
        assert_eq!(read(r#"{"plugins":[]}"#), None);
        assert_eq!(read(r#"{"extends":"x"}"#), None);
    }

    /// A fresh directory under the system temp directory.
    fn scratch(name: &str) -> PathBuf {
        let directory = env::temp_dir().join(format!("vis-toolchain-cmd-{name}-{}", std::process::id()));

        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();

        directory
    }

    #[test]
    fn package_json_fields_name_volta_and_corepack() {
        let root = scratch("fields");
        let read = |text: &str, field: &str| {
            std::fs::write(root.join("package.json"), text).unwrap();
            package_field(&root, field)
        };

        assert_eq!(read(r#"{"volta":{"node":"22"}}"#, "volta"), Some(true));
        assert_eq!(read(r#"{"volta":{}}"#, "volta"), Some(false));
        assert_eq!(read(r#"{"volta":[1]}"#, "volta"), Some(true));
        assert_eq!(read(r#"{"volta":"x"}"#, "volta"), Some(false));
        assert_eq!(read(r#"{"packageManager":"pnpm@10.0.0"}"#, "packageManager"), Some(true));
        assert_eq!(read(r#"{"packageManager":""}"#, "packageManager"), Some(false));
        assert_eq!(read(r#"{"packageManager":3}"#, "packageManager"), Some(false));
        assert_eq!(read("null", "volta"), Some(false));
        assert_eq!(read("[]", "volta"), Some(false));
        // What Node parses differently from the strict reader is Node's.
        assert_eq!(read("{ not json", "volta"), None);
        assert_eq!(read("\u{feff}{\"volta\":{\"node\":\"22\"}}", "volta"), None);
        // A missing file, or one that cannot be read, is no config file.
        std::fs::remove_file(root.join("package.json")).unwrap();
        assert_eq!(package_field(&root, "volta"), Some(false));
        std::fs::create_dir(root.join("package.json")).unwrap();
        assert_eq!(package_field(&root, "volta"), Some(false));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_manager_without_an_interpreter_line_is_not_asked() {
        use std::os::unix::fs::PermissionsExt;

        let root = scratch("starts");
        let write = |name: &str, content: &[u8], mode: u32| {
            let path = root.join(name);

            std::fs::write(&path, content).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();

            path
        };

        assert!(starts_alike(&write("shebang", b"#!/bin/sh\n", 0o755)));
        assert!(starts_alike(&write("elf", b"\x7fELF....", 0o755)));
        assert!(starts_alike(&write("macho", &[0xcf, 0xfa, 0xed, 0xfe, 0], 0o755)));
        assert!(!starts_alike(&write("bare", b"echo hi\n", 0o755)));
        assert!(!starts_alike(&write("tiny", b"x", 0o755)));
        // A file that cannot be run fails for both sides, and so does a directory or a missing path.
        assert!(starts_alike(&write("plain", b"echo hi\n", 0o644)));
        assert!(starts_alike(&root));
        assert!(starts_alike(&root.join("missing")));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn which_takes_one_known_tool() {
        let words = |args: &[&str]| {
            ["toolchain", "which"].iter().chain(args).map(|word| (*word).to_owned()).collect::<Vec<_>>()
        };

        // Each of these is Node's before the context is looked at.
        for rejected in [&[][..], &["unknown"], &["node", "npm"], &["--json"], &["no-de"], &["22"], &["nod\u{e9}"]] {
            assert!(which_plan(&words(rejected)).is_none(), "{rejected:?}");
        }
    }

    #[test]
    fn detect_takes_no_argument() {
        let words = |args: &[&str]| {
            ["toolchain", "detect"].iter().chain(args).map(|word| (*word).to_owned()).collect::<Vec<_>>()
        };

        assert!(detect_plan(&words(&["x"])).is_none());
        assert!(detect_plan(&words(&["--json"])).is_none());
    }
}
