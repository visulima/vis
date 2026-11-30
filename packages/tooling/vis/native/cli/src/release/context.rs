//! The read-only context of the plan commands: what `buildContext` (`src/release/core/orchestrator/context.ts`) computes
//! for `readOnly: true, skipRegistryLookup: true`, from files, plus the one `git rev-parse` it spawns for the branch.
//! `release next-version` is the first command built on it; `status`, `plan`, `check` and `ci plan` share it.
//!
//! Every input is re-checked here, before anything is printed, and anything this module does not reproduce is a
//! [`Decline`] that the command turns into a hand-over to Node:
//!
//! - the package manager (`detectPackageManager`) must be pnpm, the only manager whose file-based list is ported
//!   ([`workspace_files`]); npm and yarn workspaces are Node's for now;
//! - the `vis.config` is a literal Node loads without a word ([`config_leaves_the_report_alone`], the vetting `vis optimize`
//!   uses), its `release` block passes the key rule (`release-plan-config.json`), and a `vis.config.json` beside it is
//!   Node's, because Node's list of config file names has no `.json` and the native reader accepts one;
//! - the workspace list, the package names, the `vis-release` blocks and the dependency blocks of every manifest are read as
//!   `discoverPackages` does, including the checks Node makes on packages the `ignore` and `defaultManaged` rules then drop;
//! - the change files and `pre.json`, the channel of the branch and the plan itself come from the engine of this directory.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use oxc_ast::ast::Expression;
use serde_json::Value;

use super::change_file::{read_change_files, ChangeFile};
use super::channels::{resolve_channel, ResolvedChannel};
use super::config::{ReleaseSettings, Shape};
use super::graph::{is_integer_key, Package, KINDS};
use super::plan::{assemble_release_plan, Input, Options, Plan};
use super::pre_mode::{effective_prerelease, read_pre_mode, Mode, PreMode};
use super::workspace_files::{self, Listed};
use super::{glob, HandOver};
use crate::json::Json;
use crate::node_context::{ci_context, quiet_environment, workspace_root};
use crate::vis_config::{self, ConfigState};

/// Why the native side does not answer: the engine's own hand-over, or an input of the context it does not reproduce.
#[derive(Debug)]
pub(crate) enum Decline {
    Engine(HandOver),
    Context(&'static str),
}

impl Decline {
    /// The stable name of the reason, for the debug line of a hand-over and for the tests.
    pub(crate) fn code(&self) -> String {
        match self {
            Self::Engine(hand_over) => hand_over.to_string(),
            Self::Context(reason) => (*reason).to_owned(),
        }
    }
}

impl From<HandOver> for Decline {
    fn from(hand_over: HandOver) -> Self {
        Self::Engine(hand_over)
    }
}

type Result<T> = std::result::Result<T, Decline>;

fn decline<T>(reason: &'static str) -> Result<T> {
    Err(Decline::Context(reason))
}

/// What `process.stderr.write` prints when `release.acknowledgeUnstable` is not set (`buildContext`).
const UNSTABLE_NOTICE: &str = "[vis release] \u{26A0} This subsystem is flagged unstable. Set `release.acknowledgeUnstable: true` in vis.config.ts to suppress this warning. (RFC \u{00A7}21.2)\n";

/// What Node prints on stderr once the config is read: the unstable notice unless `release.acknowledgeUnstable` or
/// `VIS_RELEASE_SUPPRESS_UNSTABLE=1`. The native side prints it only when the answer is committed.
pub(crate) fn unstable_notice(acknowledged: bool) -> &'static str {
    if !acknowledged && env::var("VIS_RELEASE_SUPPRESS_UNSTABLE").map_or(true, |value| value != "1") {
        UNSTABLE_NOTICE
    } else {
        ""
    }
}

/// The workspace root of a quiet CI run off a terminal, which Node finds from the working directory the same way, or the reason
/// the run is Node's.
pub(crate) fn quiet_workspace_root() -> std::result::Result<PathBuf, String> {
    let cwd = env::current_dir().map_err(|_| "the working directory cannot be read")?;

    // Node works from the workspace root it finds from the working directory.
    let (root, _) = workspace_root(&cwd).ok_or("no workspace root this crate reproduces")?;

    if !ci_context(&root) || !quiet_environment(&cwd, &root) {
        return Err("not a quiet CI run off a terminal".to_owned());
    }

    Ok(root)
}

/// What a command asks of the context.
pub(crate) struct Request<'a> {
    /// `--channel`: the branch name to use instead of the checked-out branch.
    pub(crate) channel: Option<&'a str>,
    /// Whether the command prints the branch, so it is read even when no channel needs it.
    pub(crate) wants_branch: bool,
    pub(crate) shape: Shape,
}

pub(crate) struct Context {
    pub(crate) branch: Option<String>,
    pub(crate) channel: Option<ResolvedChannel>,
    /// How many change files the directory holds (`readChangeFiles(...).files.length`), which `release check` prints.
    pub(crate) change_file_count: usize,
    /// The change files the plan read, in the order it read them (`release changelog` renders their bodies).
    pub(crate) change_files: Vec<ChangeFile>,
    pub(crate) packages: Vec<Package>,
    pub(crate) plan: Plan,
    pub(crate) pre_mode: Option<PreMode>,
    pub(crate) settings: ReleaseSettings,
}

/// `detectPackageManager`: the `packageManager` field, then the lockfiles in Node's order, else npm.
fn detect_manager(root: &Path, manifest: &Json) -> &'static str {
    if let Some(pin) = manifest.get("packageManager").and_then(Json::as_str) {
        let name = match pin.find('@') {
            Some(at) if at > 0 => &pin[..at],
            _ => pin,
        };

        for manager in ["pnpm", "yarn", "bun", "npm"] {
            if name == manager {
                return manager;
            }
        }
    }

    let exists = |name: &str| root.join(name).exists();

    if exists("bun.lock") || exists("bun.lockb") {
        "bun"
    } else if exists("pnpm-lock.yaml") || exists("pnpm-workspace.yaml") {
        "pnpm"
    } else if exists("yarn.lock") {
        "yarn"
    } else {
        "npm"
    }
}

/// The keys of `release.channels` in the order the config file lists them, which a parsed value does not keep.
fn channel_order(file: &Path) -> Option<Vec<String>> {
    vis_config::convert_default_export(file, |expression| {
        let Expression::ObjectExpression(config) = expression else {
            return None;
        };
        let Some((_, release)) = vis_config::object_properties(config)?.into_iter().find(|(key, _)| key == "release")
        else {
            return Some(Vec::new());
        };
        let Expression::ObjectExpression(release) = release else {
            return None;
        };
        let Some((_, channels)) =
            vis_config::object_properties(release)?.into_iter().find(|(key, _)| key == "channels")
        else {
            return Some(Vec::new());
        };
        let Expression::ObjectExpression(channels) = channels else {
            return None;
        };

        Some(vis_config::object_properties(channels)?.into_iter().map(|(key, _)| key).collect())
    })
}

/// `loadReleaseConfig` for a config Node loads without a word: the settings of the `release` block of the workspace root.
fn load_settings(root: &Path, shape: Shape, node_has_hooks: impl FnOnce() -> bool) -> Result<ReleaseSettings> {
    // Node's list of config file names has no `.json`, and the native reader takes one: whenever the file exists, which of the
    // two the workspace means is Node's to say.
    if root.join("vis.config.json").exists() {
        return decline("a vis.config.json exists");
    }

    if !crate::optimize::config_leaves_the_report_alone(root, node_has_hooks) {
        return decline(crate::process::config_reason(
            &vis_config::read(root),
            crate::process::reason::CONFIG_NODE_EVALUATES,
            crate::process::reason::CONFIG_STATIC_NODE_ONLY,
        ));
    }

    let ConfigState::Static(config) = vis_config::read(root) else {
        // `config_leaves_the_report_alone` lets an absent config through, and nothing else without a value.
        return Ok(ReleaseSettings::default());
    };

    let release = match config.get("release") {
        None | Some(Value::Null | Value::Bool(false)) => return Ok(ReleaseSettings::default()),
        Some(release @ Value::Object(_)) => release,
        Some(_) => return decline("`release` is not an object"),
    };

    // Node loads the script config of the root only; a config the walk found elsewhere is not read.
    let Some(file) = vis_config::config_file_in(root) else {
        return decline("the vis.config is not in the workspace root");
    };

    let order = if release.get("channels").is_some() {
        Some(channel_order(&file).ok_or(Decline::Context("channels in an order the reader cannot take"))?)
    } else {
        None
    };

    Ok(ReleaseSettings::from_value_in_order(release, shape, order.as_deref())?)
}

/// `isValidPackageName` and `VALID_PACKAGE_NAME` (`src/release/core/security.ts`): lower-case ASCII, an optional
/// `@scope/` of 1 to 39 characters, slash-separated segments of 1 to 214, at most 214 characters in all, no leading `.` or `_`.
/// (`change_file::is_valid_package_name` is the looser rule of the change-file reader.)
fn is_valid_package_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 214 || name.starts_with(['.', '_']) {
        return false;
    }

    let segment = |text: &str| {
        (1..=214).contains(&text.len())
            && text
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-'))
    };
    let mut rest = name;

    if let Some(scoped) = name.strip_prefix('@') {
        let Some((scope, tail)) = scoped.split_once('/') else {
            return false;
        };

        if !(1..=39).contains(&scope.len())
            || !scope.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return false;
        }

        rest = tail;
    }

    rest.split('/').all(segment)
}

/// The `managed` flag of `package.json["vis-release"]`, the only per-package setting the plan reads that is not a hand-over.
fn managed_flag(manifest: &Json) -> Result<Option<bool>> {
    match manifest.get("vis-release") {
        None => Ok(None),
        Some(Json::Object(entries)) => {
            let mut managed = None;

            for (key, value) in entries {
                match (key.as_str(), value) {
                    ("managed", Json::Bool(flag)) => managed = Some(*flag),
                    _ => return decline("a vis-release block beyond `managed`"),
                }
            }

            Ok(managed)
        }
        Some(_) => decline("a vis-release block that is not an object"),
    }
}

/// `matchesAny`: `zeptomatch(pattern, name)` for each pattern in order, so a pattern after the first match is not read.
fn matches_any(name: &str, patterns: &[String]) -> Result<bool> {
    for pattern in patterns {
        if glob::matches(pattern, name)? {
            return Ok(true);
        }
    }

    Ok(false)
}

/// `isPackageManaged`.
fn is_managed(name: &str, manifest: &Json, managed: Option<bool>, settings: &ReleaseSettings) -> Result<bool> {
    if let Some(flag) = managed {
        return Ok(flag);
    }

    if matches_any(name, &settings.ignore)? {
        return Ok(false);
    }

    if matches_any(name, &settings.include)? {
        return Ok(true);
    }

    if manifest.get("private") == Some(&Json::Bool(true)) && !settings.private_version {
        return Ok(false);
    }

    Ok(settings.default_managed)
}

/// The four dependency blocks of a manifest as the plan reads them, in `Object.entries` order. A block that is not an
/// object is skipped (the graph skips it); one JavaScript would reorder, or whose range is not a string, is a decline.
fn dependency_blocks(manifest: &Json) -> Result<[Vec<(String, String)>; 4]> {
    let mut blocks: [Vec<(String, String)>; 4] = Default::default();

    for (slot, kind) in KINDS.iter().enumerate() {
        match manifest.get(kind.name()) {
            Some(Json::Object(entries)) => {
                for (name, range) in entries {
                    let Json::Str(range) = range else {
                        return decline("a dependency range that is not a string");
                    };

                    if is_integer_key(name) {
                        return Err(HandOver::IntegerKey.into());
                    }

                    blocks[slot].push((name.clone(), range.clone()));
                }
            }
            Some(Json::Array(_)) => return decline("a dependency block that is an array"),
            _ => {}
        }
    }

    Ok(blocks)
}

/// `discoverPackages` over the listed manifests: the checks Node makes on every package it lists (name, duplicate), then the
/// managed filter, then the packages the plan sees.
fn discover(listed: &[Listed], settings: &ReleaseSettings) -> Result<Vec<Package>> {
    // The native-addon pass: a `napi` field, or a `versionActions` of `vis-release`, makes a package the parent of platform
    // packages that Node leaves out. Not reproduced.
    for entry in listed {
        if entry.manifest.get("napi").is_some() {
            return decline("a package with a napi field");
        }
    }

    let mut seen: Vec<&str> = Vec::new();
    let mut packages = Vec::new();

    for entry in listed {
        // An anonymous package is skipped silently.
        if entry.name.is_empty() {
            continue;
        }

        if !is_valid_package_name(&entry.name) {
            return decline("an invalid package name (Node throws)");
        }

        if seen.contains(&entry.name.as_str()) {
            return Err(HandOver::DuplicatePackage.into());
        }

        seen.push(&entry.name);

        let managed = managed_flag(&entry.manifest)?;

        if !is_managed(&entry.name, &entry.manifest, managed, settings)? {
            continue;
        }

        packages.push(Package {
            blocks: dependency_blocks(&entry.manifest)?,
            dir: entry.directory.clone(),
            name: entry.name.clone(),
            version: match entry.manifest.get("version") {
                Some(Json::Str(version)) => version.clone(),
                _ => "0.0.0".to_owned(),
            },
        });
    }

    Ok(packages)
}

/// Whether the `git` the spawn would find is not the one on `PATH`: `tinyexec` puts every `node_modules/.bin` above the working
/// directory, and the directory of the Node executable, ahead of it.
fn git_may_be_shadowed(root: &Path) -> bool {
    if root.ancestors().any(|directory| directory.join("node_modules").join(".bin").join("git").exists()) {
        return true;
    }

    let program = crate::process::node_program();
    let found: Option<PathBuf> = if Path::new(&program).components().count() > 1 {
        Some(PathBuf::from(&program))
    } else {
        env::var_os("PATH").and_then(|path| {
            env::split_paths(&path).map(|directory| directory.join(&program)).find(|candidate| candidate.is_file())
        })
    };

    found.is_some_and(|node| {
        [Some(node.clone()), fs::canonicalize(&node).ok()]
            .into_iter()
            .flatten()
            .filter_map(|path| path.parent().map(Path::to_path_buf))
            .any(|directory| directory.join("git").exists())
    })
}

/// `detectCurrentBranch`: `git rev-parse --abbrev-ref HEAD` in the root; `None` for a failure, an empty answer and `HEAD`.
fn current_branch(root: &Path) -> Result<Option<String>> {
    if git_may_be_shadowed(root) {
        return decline("a git other than the one on PATH could be run");
    }

    let output = Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(root)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let Ok(output) = output else {
        return Ok(None);
    };

    if !output.status.success() {
        return Ok(None);
    }

    let Ok(text) = String::from_utf8(output.stdout) else {
        return decline("a branch name that is not UTF-8");
    };
    let branch = crate::js::trim(&text);

    Ok((branch != "HEAD" && !branch.is_empty()).then(|| branch.to_owned()))
}

/// The context of a read-only plan command at the workspace root `root`, answered under the collation the engine reproduces.
pub(crate) fn build(root: &Path, request: &Request<'_>) -> Result<Context> {
    build_with(root, request, crate::optimize::node_has_register_hooks, assemble_release_plan)
}

fn build_with(
    root: &Path,
    request: &Request<'_>,
    node_has_hooks: impl FnOnce() -> bool,
    assemble: fn(&Input) -> std::result::Result<Plan, HandOver>,
) -> Result<Context> {
    let root_manifest = workspace_files::read_manifest(&root.join("package.json")).map_err(Decline::Context)?;

    if detect_manager(root, &root_manifest) != "pnpm" {
        return decline("not a pnpm workspace");
    }

    let settings = load_settings(root, request.shape, node_has_hooks)?;

    // `join(cwd, changesDir, "pre.json")` and `path.resolve(cwd, changesDir)` agree for a relative directory only.
    if Path::new(&settings.changes_dir).is_absolute() || settings.changes_dir.starts_with(['/', '\\']) {
        return decline("an absolute changesDir");
    }

    let listed = workspace_files::list(root, &root_manifest).map_err(Decline::Context)?;
    let packages = discover(&listed, &settings)?;
    let change_files = read_change_files(root, &settings.changes_dir)?;
    let pre_mode = read_pre_mode(root, &settings.changes_dir)?;

    // `options.channel ?? await detectCurrentBranch(...)`. The branch only decides a channel, so a workspace with none does
    // not need to ask git unless the command prints the branch.
    let branch = match request.channel {
        Some(channel) => Some(channel.to_owned()),
        None if !settings.channels.is_empty() || request.wants_branch => current_branch(root)?,
        None => None,
    };
    let channel = match branch.as_deref() {
        Some(branch) if !branch.is_empty() => resolve_channel(branch, &settings.channels)?,
        _ => None,
    };
    let prerelease =
        effective_prerelease(pre_mode.as_ref(), channel.as_ref().and_then(|channel| channel.prerelease.as_deref()));

    let change_file_count = change_files.len();
    let input = Input {
        change_files,
        config: settings.plan.clone(),
        options: Options {
            bump_minor_pre_major: settings.bump_minor_pre_major,
            bump_patch_for_minor_pre_major: settings.bump_patch_for_minor_pre_major,
            catalog_consumers: Vec::new(),
            current_versions: HashMap::new(),
            per_package: HashMap::new(),
            prerelease,
        },
        packages,
    };
    let mut plan = assemble(&input)?;

    plan.warnings.extend(context_warnings(pre_mode.as_ref(), branch.as_deref(), channel.as_ref()));

    Ok(Context {
        branch,
        change_file_count,
        change_files: input.change_files,
        channel,
        packages: input.packages,
        plan,
        pre_mode,
        settings,
    })
}

/// The warnings `buildContext` appends after the plan is assembled, in its order: the pre-mode notice, then the channel overlap.
/// (The catalog, resolver and first-release warnings belong to shapes this context hands over.)
fn context_warnings(
    pre_mode: Option<&PreMode>,
    branch: Option<&str>,
    channel: Option<&ResolvedChannel>,
) -> Vec<String> {
    let mut warnings = Vec::new();

    if let Some(pre_mode) = pre_mode {
        warnings.push(match pre_mode.mode {
            Mode::Pre => format!(
                "Pre-mode is ACTIVE (tag \"{}\"); every version produces a prerelease. Exit with `vis release pre exit` when ready to ship stable.",
                pre_mode.tag
            ),
            Mode::ExitPending => format!(
                "Pre-mode is EXIT-PENDING (was \"{}\"); the next `vis release version` will consolidate the prerelease and delete pre.json.",
                pre_mode.tag
            ),
        });
    }

    if let (Some(branch), Some(channel)) = (branch, channel) {
        if !channel.overlapping.is_empty() {
            let others: Vec<String> = channel.overlapping.iter().map(|pattern| format!("\"{pattern}\"")).collect();

            warnings.push(format!(
                "Branch \"{branch}\" matches multiple channel patterns: \"{}\" (active) plus {}. Reorder channels in vis.config.ts if this is unintentional.",
                channel.branch,
                others.join(", ")
            ));
        }
    }

    warnings
}

#[cfg(test)]
mod tests {
    use super::super::plan::assemble_unchecked;
    use super::*;

    const PIN: &str = "pnpm@10.4.1";

    fn manifest(name: &str, version: &str, extra: &str) -> String {
        format!("{{\"name\":\"{name}\",\"version\":\"{version}\"{extra}}}")
    }

    /// A pnpm workspace in a temp directory: the root manifest with its pin, the workspace file for `packages/*`, then `files`.
    fn workspace(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let root = env::temp_dir().join(format!("vis-release-ctx-{}-{name}", std::process::id()));

        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("package.json"),
            format!("{{\"name\":\"root\",\"private\":true,\"packageManager\":\"{PIN}\"}}"),
        )
        .unwrap();
        fs::write(root.join("pnpm-workspace.yaml"), "packages:\n  - packages/*\n").unwrap();

        for (path, content) in files {
            let file = root.join(path);

            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, content).unwrap();
        }

        root
    }

    fn run(root: &Path, channel: Option<&str>) -> Result<Context> {
        let request = Request {
            channel,
            shape: Shape { skip_registry_lookup: true, strict: false, reads_changelog: false },
            wants_branch: false,
        };

        // The collation is the machine's, and the Node version is not asked: the tests are about the context.
        build_with(root, &request, || true, assemble_unchecked)
    }

    fn outcome(name: &str, files: &[(&str, &str)]) -> std::result::Result<Vec<(String, String, String)>, String> {
        let root = workspace(name, files);
        let result = run(&root, None);

        let _ = fs::remove_dir_all(&root);

        result
            .map(|context| {
                context
                    .plan
                    .releases
                    .iter()
                    .map(|release| (release.name.clone(), release.old_version.clone(), release.new_version.clone()))
                    .collect()
            })
            .map_err(|decline| decline.code())
    }

    fn triple(name: &str, old: &str, new: &str) -> (String, String, String) {
        (name.to_owned(), old.to_owned(), new.to_owned())
    }

    const DEFAULTS: &str = "export default { release: { defaultManaged: true, acknowledgeUnstable: true } };\n";

    #[test]
    fn a_change_file_and_a_dependent_give_the_plan() {
        let a = manifest("@ws/a", "1.0.0", "");
        let b = manifest("@ws/b", "2.0.0", ",\"dependencies\":{\"@ws/a\":\"^1.0.0\"}");

        assert_eq!(
            outcome(
                "plan",
                &[
                    ("vis.config.ts", DEFAULTS),
                    ("packages/a/package.json", &a),
                    ("packages/b/package.json", &b),
                    (".vis/release/x.md", "---\n\"@ws/a\": major\n---\n\nBreaking.\n"),
                ]
            ),
            Ok(vec![triple("@ws/a", "1.0.0", "2.0.0"), triple("@ws/b", "2.0.0", "2.0.1")])
        );
    }

    #[test]
    fn unmanaged_packages_are_dropped_after_their_names_are_checked() {
        let a = manifest("a", "1.0.0", "");
        let private = manifest("hidden", "1.0.0", ",\"private\":true");
        let change = (".vis/release/x.md", "---\na: patch\n---\n");

        // Private packages are not managed by default; `managed: true` in `vis-release` wins.
        assert_eq!(
            outcome(
                "private",
                &[
                    ("vis.config.ts", DEFAULTS),
                    ("packages/a/package.json", &a),
                    ("packages/p/package.json", &private),
                    change
                ]
            ),
            Ok(vec![triple("a", "1.0.0", "1.0.1")])
        );

        // Two packages with one name throw in Node even when the second is not managed.
        assert_eq!(
            outcome(
                "duplicate",
                &[
                    ("vis.config.ts", DEFAULTS),
                    ("packages/a/package.json", &a),
                    ("packages/z/package.json", &manifest("a", "1.0.0", ",\"private\":true")),
                    change
                ]
            ),
            Err("duplicate-package".to_owned())
        );
    }

    #[test]
    fn a_block_beyond_managed_in_vis_release_is_declined() {
        let a = manifest("a", "1.0.0", "");
        let marked = |extra: &str| manifest("m", "1.0.0", extra);

        for (name, extra) in [
            ("versionActions", ",\"vis-release\":{\"versionActions\":\"private\"}"),
            ("cascade", ",\"vis-release\":{\"cascadeTo\":{}}"),
            ("not-bool", ",\"vis-release\":{\"managed\":\"yes\"}"),
            ("napi", ",\"napi\":{}"),
        ] {
            let package = marked(extra);

            assert!(
                outcome(
                    name,
                    &[
                        ("vis.config.ts", DEFAULTS),
                        ("packages/a/package.json", &a),
                        ("packages/m/package.json", &package)
                    ]
                )
                .is_err(),
                "{name}"
            );
        }

        let off = marked(",\"vis-release\":{\"managed\":false}");
        let result = outcome(
            "managed-false",
            &[
                ("vis.config.ts", DEFAULTS),
                ("packages/a/package.json", &a),
                ("packages/m/package.json", &off),
                (".vis/release/x.md", "---\nm: patch\n---\n"),
            ],
        );

        // `m` is unmanaged, so the change file names a package the plan does not know.
        assert_eq!(result, Ok(Vec::new()));
    }

    #[test]
    fn names_node_would_reject_are_declined() {
        for (name, package) in [
            ("upper", "Upper"),
            ("underscore", "_x"),
            ("space", "a b"),
            ("wide-scope", &format!("@{}/a", "s".repeat(40))),
        ] {
            let result = outcome(
                name,
                &[("vis.config.ts", DEFAULTS), ("packages/a/package.json", &manifest(package, "1.0.0", ""))],
            );

            assert!(result.is_err(), "{package}");
        }

        assert!(is_valid_package_name("a/b-c/d.e"));
        assert!(is_valid_package_name(&format!("@{}/a", "s".repeat(39))));
        assert!(!is_valid_package_name("a:b"));
        assert!(!is_valid_package_name("@a"));
        assert!(!is_valid_package_name("a//b"));
        assert!(!is_valid_package_name(&"a".repeat(215)));
    }

    #[test]
    fn an_integer_like_name_is_declined() {
        assert_eq!(
            outcome(
                "integer",
                &[("vis.config.ts", DEFAULTS), ("packages/a/package.json", &manifest("123", "1.0.0", ""))]
            ),
            Err("a package name that JavaScript lists as an integer key".to_owned())
        );
    }

    #[test]
    fn a_json_config_beside_a_script_config_is_declined() {
        let a = manifest("a", "1.0.0", "");

        for (name, files) in [
            (
                "both",
                vec![("vis.config.ts", DEFAULTS), ("vis.config.json", "{}"), ("packages/a/package.json", a.as_str())],
            ),
            (
                "only",
                vec![
                    ("vis.config.json", "{\"release\":{\"defaultManaged\":true}}"),
                    ("packages/a/package.json", a.as_str()),
                ],
            ),
        ] {
            assert_eq!(outcome(name, &files), Err("a vis.config.json exists".to_owned()), "{name}");
        }
    }

    #[test]
    fn a_class_two_key_and_a_dynamic_config_are_declined() {
        let a = manifest("a", "1.0.0", "");

        for (name, config, code) in [
            (
                "key",
                "export default { release: { defaultManaged: true, detectCatalogChanges: true } };\n",
                "config-key: detectCatalogChanges",
            ),
            ("ecosystem", "export default { release: { cargo: { discover: true } } };\n", "config-key: cargo"),
            (
                "dynamic",
                "export default { release: { defaultManaged: process.env.X === '1' } };\n",
                "a vis.config that Node must evaluate, or prints about",
            ),
            ("unknown", "export default { release: { frobnicate: 1 } };\n", "config-key: frobnicate"),
            (
                "literal",
                "export default { runtime: 'bun', release: { defaultManaged: true } };\n",
                "a literal vis.config with a setting or shape only Node handles",
            ),
        ] {
            assert_eq!(
                outcome(name, &[("vis.config.ts", config), ("packages/a/package.json", &a)]),
                Err(code.to_owned()),
                "{name}"
            );
        }
    }

    #[test]
    fn a_config_node_evaluates_is_user_javascript_and_a_literal_it_cannot_take_is_a_parity_gap() {
        use crate::process::Kind;

        let a = manifest("a", "1.0.0", "");
        let kind = |name: &str, config: &str| {
            let code = outcome(name, &[("vis.config.ts", config), ("packages/a/package.json", &a)]).unwrap_err();

            Kind::of(&code)
        };

        assert_eq!(
            kind("kind-dynamic", "export default { release: { defaultManaged: process.env.X === '1' } };\n"),
            Kind::Js
        );
        assert_eq!(
            kind("kind-literal", "export default { runtime: 'bun', release: { defaultManaged: true } };\n"),
            Kind::Parity
        );
    }

    #[test]
    fn channels_are_read_in_the_order_of_the_file() {
        let a = manifest("a", "1.0.0", "");
        let change = (".vis/release/x.md", "---\na: minor\n---\n");

        // Both globs match `feature/x`; the first listed one is the channel, so the order of the file decides the prerelease.
        let identifier = |pattern: &str| if pattern == "feature/*" { "star" } else { "tail" };
        let config = |first: &str, second: &str| {
            format!(
                "export default {{ release: {{ defaultManaged: true, channels: {{ '{first}': {{ tag: 't', prerelease: '{}' }}, '{second}': {{ tag: 't', prerelease: '{}' }} }} }} }};\n",
                identifier(first),
                identifier(second)
            )
        };

        for (name, first, second, expected) in
            [("star-first", "feature/*", "*/x", "1.1.0-star.0"), ("x-first", "*/x", "feature/*", "1.1.0-tail.0")]
        {
            let root =
                workspace(name, &[("vis.config.ts", &config(first, second)), ("packages/a/package.json", &a), change]);
            let result = run(&root, Some("feature/x"));

            let _ = fs::remove_dir_all(&root);

            let context = result.expect("an answer");

            assert_eq!(context.plan.releases[0].new_version, expected, "{name}");
        }
    }

    #[test]
    fn the_channel_override_does_not_ask_git() {
        let a = manifest("a", "1.0.0", "");
        let config = "export default { release: { defaultManaged: true, channels: { next: { tag: 'next', prerelease: 'next' } } } };\n";
        let root = workspace(
            "override",
            &[
                ("vis.config.ts", config),
                ("packages/a/package.json", &a),
                (".vis/release/x.md", "---\na: patch\n---\n"),
            ],
        );
        let on_channel = run(&root, Some("next")).expect("an answer").plan.releases[0].new_version.clone();
        let off_channel = run(&root, Some("main")).expect("an answer").plan.releases[0].new_version.clone();

        let _ = fs::remove_dir_all(&root);

        assert_eq!(on_channel, "1.0.1-next.0");
        assert_eq!(off_channel, "1.0.1");
    }

    #[test]
    fn a_workspace_that_is_not_pnpm_or_has_no_pin_is_declined() {
        let a = manifest("a", "1.0.0", "");

        let root = workspace("npm", &[("packages/a/package.json", &a)]);

        fs::write(root.join("package.json"), "{\"name\":\"root\",\"packageManager\":\"npm@11.0.0\"}").unwrap();

        let npm = run(&root, None).map(|_| ()).map_err(|decline| decline.code());

        fs::write(root.join("package.json"), "{\"name\":\"root\"}").unwrap();

        let unpinned = run(&root, None).map(|_| ()).map_err(|decline| decline.code());

        let _ = fs::remove_dir_all(&root);

        assert_eq!(npm, Err("not a pnpm workspace".to_owned()));
        assert_eq!(unpinned, Err("no packageManager pin of a checked pnpm version".to_owned()));
    }

    #[test]
    fn an_invalid_change_file_and_a_corrupt_pre_mode_are_declined() {
        let a = manifest("a", "1.0.0", "");

        assert!(outcome(
            "bad-change",
            &[
                ("vis.config.ts", DEFAULTS),
                ("packages/a/package.json", &a),
                (".vis/release/x.md", "---\na: huge\n---\n")
            ]
        )
        .is_err());
        assert!(outcome(
            "bad-pre",
            &[
                ("vis.config.ts", DEFAULTS),
                ("packages/a/package.json", &a),
                (".vis/release/pre.json", "{\"version\":2}")
            ]
        )
        .is_err());

        assert_eq!(
            outcome(
                "pre",
                &[
                    ("vis.config.ts", DEFAULTS),
                    ("packages/a/package.json", &a),
                    (".vis/release/pre.json", "{\"version\":1,\"mode\":\"pre\",\"tag\":\"beta\"}"),
                    (".vis/release/x.md", "---\na: minor\n---\n")
                ]
            ),
            Ok(vec![triple("a", "1.0.0", "1.1.0-beta.0")])
        );
    }

    #[test]
    fn an_absolute_changes_dir_is_declined() {
        let a = manifest("a", "1.0.0", "");
        let config = "export default { release: { defaultManaged: true, changesDir: '/tmp/x' } };\n";

        assert_eq!(
            outcome("absolute", &[("vis.config.ts", config), ("packages/a/package.json", &a)]),
            Err("an absolute changesDir".to_owned())
        );
    }

    #[test]
    fn the_manager_is_what_node_detects() {
        let root = env::temp_dir().join(format!("vis-release-ctx-{}-detect", std::process::id()));

        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let none = Json::Object(Vec::new());
        let pinned = |text: &str| Json::Object(vec![("packageManager".to_owned(), Json::Str(text.to_owned()))]);

        assert_eq!(detect_manager(&root, &none), "npm");
        assert_eq!(detect_manager(&root, &pinned("pnpm@10.0.0")), "pnpm");
        assert_eq!(detect_manager(&root, &pinned("yarn")), "yarn");
        // A pin Node does not know falls through to the lockfiles.
        assert_eq!(detect_manager(&root, &pinned("deno@2.0.0")), "npm");

        fs::write(root.join("yarn.lock"), "").unwrap();
        assert_eq!(detect_manager(&root, &none), "yarn");
        fs::write(root.join("pnpm-workspace.yaml"), "").unwrap();
        assert_eq!(detect_manager(&root, &none), "pnpm");
        fs::write(root.join("bun.lockb"), "").unwrap();
        assert_eq!(detect_manager(&root, &none), "bun");

        let _ = fs::remove_dir_all(&root);
    }
}
