//! The `vis.config.*` file that applies to a directory, read as data.
//!
//! A config that is a plain literal (optionally wrapped in `defineConfig(...)`) is
//! read here without running it. Anything that would need evaluation (calls, values
//! from imports, environment reads, several default exports, …) is reported as
//! [`ConfigState::Dynamic`], and the caller hands the decision to the Node CLI.

use std::fs;
use std::path::{Path, PathBuf};

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrayExpressionElement, Expression, ImportDeclarationSpecifier, ImportOrExportKind, ModuleExportName,
    ObjectPropertyKind, PropertyKey, PropertyKind, Statement, UnaryOperator,
};
use oxc_parser::Parser;
use oxc_span::SourceType;
use serde_json::{Map, Number, Value};

use crate::root_search::config_root;

/// Top-level keys the native path must leave to Node. `runtime` and `extends` change what
/// the Node loader resolves, `versionConstraint` can fail the run, `security` makes the Node
/// hook report policy errors for package-manager commands, and the four removed keys
/// (`src/config/deprecation.ts`) make the Node loader fail.
const NODE_ONLY_KEYS: [&str; 8] = [
    "runtime",
    "extends",
    "versionConstraint",
    "security",
    "targetDefaults",
    "taskRunnerOptions",
    "taskDefaults",
    "scopedTasks",
];

/// The module `defineConfig` is imported from. Its evaluation is harmless, so a value import
/// from it is allowed, and only a `defineConfig` bound to it is unwrapped.
const VIS_CONFIG_MODULE: &str = "@visulima/vis/config";

/// Config file names in the order the Node loader tries them within one directory (`CONFIG_FILES` in
/// `src/config/config.ts`), plus the `.json` form, a deliberate extra that Node does not load.
pub(crate) const NAMES: [&str; 7] = [
    "vis.config.ts",
    "vis.config.mts",
    "vis.config.cts",
    "vis.config.js",
    "vis.config.mjs",
    "vis.config.cjs",
    "vis.config.json",
];

#[derive(Debug, PartialEq)]
pub enum ConfigState {
    Absent,
    Static(Value),
    Dynamic,
}

/// Read the config that applies to `cwd`, walking up like the Node loader does. A config that is not a
/// literal is [`ConfigState::Dynamic`]; this never starts Node and never writes anything.
pub fn read(cwd: &Path) -> ConfigState {
    read_config(cwd, false)
}

/// Like [`read`], but a lone config file that is not a literal is evaluated by Node (or read back from the
/// cache of an earlier evaluation, see `config_cache`). Callers use it only once nothing but the config's
/// value can still decide between the native path and Node, because an evaluation costs a Node start.
pub fn read_evaluated(cwd: &Path) -> ConfigState {
    read_config(cwd, true)
}

fn read_config(cwd: &Path, evaluate: bool) -> ConfigState {
    let mut paths = configs(cwd);

    // Node loads the config of the workspace root, which is not known here. With several
    // config files on the way up, which one applies is a question only Node can answer.
    let path = match paths.len() {
        0 => return ConfigState::Absent,
        1 => paths.remove(0),
        _ => return ConfigState::Dynamic,
    };

    let Ok(source) = fs::read_to_string(&path) else {
        return ConfigState::Dynamic;
    };

    let value = if path.extension().is_some_and(|extension| extension == "json") {
        serde_json::from_str(&source).ok()
    } else {
        static_default_export(&path, &source)
    };

    match value {
        Some(value) if value.is_object() => ConfigState::Static(value),
        // Not readable as a literal: Node's evaluation of it, cached by `config_cache`, stands in. A `.json`
        // file is data or nothing (Node does not load it), and a config in a directory Node would not read
        // `vis.config` from is never run, so neither reaches the evaluator.
        None if evaluate
            && path.extension().is_some_and(|extension| extension != "json")
            && config_root(cwd).as_deref() == path.parent() =>
        {
            match crate::config_cache::resolve(&path) {
                Some(crate::config_cache::Resolved::Data(value)) if value.is_object() => ConfigState::Static(value),
                _ => ConfigState::Dynamic,
            }
        }
        _ => ConfigState::Dynamic,
    }
}

/// The `install.backend` pin the native path runs itself: `npm`, `pnpm` or `bun`, with no
/// `install.corepack`. Corepack dispatch and every other backend stay with Node, which is why
/// they return `None`.
pub fn native_backend_pin(state: &ConfigState) -> Option<&str> {
    let ConfigState::Static(value) = state else {
        return None;
    };
    let install = value.get("install")?;

    if !install.is_object() || install.get("corepack").is_some() {
        return None;
    }

    install.get("backend")?.as_str().filter(|backend| matches!(*backend, "npm" | "pnpm" | "bun"))
}

/// Whether the native path must hand the command to Node. Node owns the package manager a
/// config pins (`install.backend` unless it is `native_backend_pin`, `install.corepack`), the
/// keys in `NODE_ONLY_KEYS`, and any config it cannot read as data at all.
pub fn requires_node(state: &ConfigState) -> bool {
    requires_node_except(state, &[])
}

/// [`requires_node`] for a command that reads the keys named in `except` of `NODE_ONLY_KEYS` itself.
pub fn requires_node_except(state: &ConfigState, except: &[&str]) -> bool {
    match state {
        ConfigState::Absent => false,
        ConfigState::Dynamic => true,
        ConfigState::Static(value) => {
            NODE_ONLY_KEYS.iter().any(|key| !except.contains(key) && value.get(*key).is_some())
                || value.get("install").is_some_and(|install| {
                    !install.is_object()
                        || install.get("corepack").is_some()
                        || (install.get("backend").is_some() && native_backend_pin(state).is_none())
                })
        }
    }
}

/// Whether Node reads a `vis.config` pin from `cwd` and runs the pinned manager itself, so the
/// native path may do the same. Node loads only the config file in the workspace root, and only the
/// `.ts`/`.js` names (never `.json`). Node also picks its runtime from a bun lockfile, and a runtime
/// of bun overrides any pinned backend, so a bun lockfile on the way up leaves the pin to Node.
pub fn node_reads_pin(cwd: &Path) -> bool {
    let has_config = NAMES.iter().filter(|name| !name.ends_with(".json")).any(|name| cwd.join(name).is_file());
    let bun_lockfile =
        cwd.ancestors().any(|directory| directory.join("bun.lock").exists() || directory.join("bun.lockb").exists());

    has_config && !bun_lockfile && config_root(cwd).as_deref() == Some(cwd)
}

/// The config file of each directory from `cwd` up to the root, nearest first.
fn configs(cwd: &Path) -> Vec<PathBuf> {
    cwd.ancestors().filter_map(config_file_in).collect()
}

/// Whether `cwd` or one of its ancestors holds a `vis.config.*` file.
pub(crate) fn has_vis_config(cwd: &Path) -> bool {
    // Node lists the directory, so a link that leads nowhere is a config it fails to load; `exists` would not see it.
    cwd.ancestors().any(|directory| NAMES.iter().any(|name| directory.join(name).symlink_metadata().is_ok()))
}

/// The config Node's loader names, run where it finds no workspace root (`config-loader.ts`): it lists the working
/// directory itself (not the ones above it) and takes the first of the `.ts`, `.mts`, `.cts`, `.js`, `.mjs` and `.cjs`
/// names it holds, so a `.json` config is no trigger. A link that leads nowhere and a directory of that name are listed
/// too.
fn node_ignored_config(cwd: &Path) -> Option<&'static str> {
    // Node lists the directory and matches names exactly, which a stat of each name does not on a file system that folds case.
    let listed: Vec<_> = fs::read_dir(cwd).ok()?.filter_map(|entry| Some(entry.ok()?.file_name())).collect();

    NAMES.iter().copied().filter(|name| !name.ends_with(".json")).find(|name| listed.iter().any(|entry| entry == name))
}

/// What Node's config loader writes to stderr before the command where it finds no workspace root: `Some(None)` for a
/// working directory with no such config, `Some(Some(line))` for the line it prints (the logger there is the console, so
/// the line is the plain text and a newline, whatever the colour and width settings), and `None` for a working directory
/// whose path is not UTF-8 text, which the line cannot be written for.
pub(crate) fn ignored_config_notice(cwd: &Path) -> Option<Option<String>> {
    let Some(name) = node_ignored_config(cwd) else { return Some(None) };
    let path = cwd.join(name);

    Some(Some(format!(
        "No workspace found, so vis is ignoring {}. Run this command inside a workspace to use it.",
        path.to_str()?
    )))
}

/// Whether a command run in `cwd` may be preceded by Node's "ignoring" notice (see [`ignored_config_notice`]): the working
/// directory holds a config Node lists and Node does not provably load it from a root. A command that does not print the
/// notice itself hands the run to Node then, before it prints or runs anything.
pub(crate) fn node_may_ignore_config(cwd: &Path) -> bool {
    ignored_config_notice(cwd) != Some(None) && config_root(cwd).is_none()
}

/// What a value of an inert key must be, so a config that is wrong in a way Node's loader may trip over is not
/// answered for.
#[derive(Clone, Copy)]
enum Shape {
    Array,
    Bool,
    Object,
    String,
}

impl Shape {
    fn holds(self, value: &Value) -> bool {
        match self {
            Self::Array => value.is_array(),
            Self::Bool => value.is_boolean(),
            Self::Object => value.is_object(),
            Self::String => value.is_string(),
        }
    }
}

/// The top-level keys of a `vis.config` that cannot change a `vis run <target>` in which every task is a cache hit, with
/// the shape each must have. A key is here only when no code on the run path reads it: the config loader (which merges
/// the secure defaults into `security` and `update`, whatever they hold), the workspace discovery, the task and cache
/// resolution, the output renderers and the startup preflights read none of these. Each is read by the other
/// commands only (`update`, `check`, `sync`, `release`, `secrets`, `lint`, `fmt`, ...), or by `--filter` / `--affected`
/// selection, which the plain `run <target>` has none of, or only on a terminal (`sponsor`, `mcpPromote`), which this
/// run never has. Everything else, an unknown key included, is Node's.
const INERT_RUN_KEYS: [(&str, Shape); 21] = [
    ("affectedIgnore", Shape::Array),
    ("ai", Shape::Object),
    ("ci", Shape::Object),
    ("codeowners", Shape::Object),
    ("create", Shape::Object),
    ("defaultBase", Shape::String),
    ("editorconfig", Shape::Bool),
    ("fmt", Shape::Object),
    ("generator", Shape::Object),
    ("lint", Shape::Object),
    ("mcpPromote", Shape::Object),
    ("overrides", Shape::Object),
    ("policy", Shape::Object),
    ("release", Shape::Object),
    ("sbom", Shape::Object),
    ("secrets", Shape::Object),
    ("security", Shape::Object),
    ("sortPackageJson", Shape::Object),
    ("sponsor", Shape::Object),
    ("staged", Shape::Object),
    ("update", Shape::Object),
];

/// Whether every key of the literal `config` is one that cannot change an all-hit `run`, with the shape it must have.
pub(crate) fn is_inert_for_cached_run(config: &Map<String, Value>) -> bool {
    config.iter().all(|(key, value)| INERT_RUN_KEYS.iter().any(|(name, shape)| key == name && shape.holds(value)))
}

/// The declared outputs of the targets a config's `tasks` names, by target: the entries as written (tokens not yet
/// replaced), each a plain string. A target that declares none is not in the map.
pub(crate) type DeclaredOutputs = std::collections::BTreeMap<String, Vec<String>>;

/// The `tasks` block of a config as the parser reads it: each target's `dependsOn` and outputs, in the order of the file.
pub(crate) type DeclaredDependsOn = task_runner_core::TaskConfig;

/// The targets a terminal run's config makes persistent (`tasks.<target>.options = { persistent: true }`): their tasks are
/// long-lived and every project that has the target runs it so.
pub(crate) type Persistent = std::collections::BTreeSet<String>;

/// What a cached `vis run` finds when it looks at the workspace root's `vis.config`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RunConfig {
    /// No config at or above the root: Node loads nothing.
    Absent,
    /// A config in the root that Node loads and that sets only keys that cannot change the run.
    Inert,
    /// The same, with a `tasks` block whose entries say nothing but `outputs` (plain strings) and `description`: the
    /// outputs it declares, by target.
    Outputs(DeclaredOutputs),
    /// The same, and some target of the `tasks` block declares a `dependsOn`: what the run answers of it is for the run to
    /// decide.
    Edges(DeclaredOutputs, DeclaredDependsOn),
    /// Anything else, with the reason the run goes to Node.
    Declined(&'static str),
}

/// The file extensions of a config whose `export default` Node loads whatever the `type` of the package says: the
/// TypeScript transpiler reads `.ts` and `.mts`, and `.mjs` is a module by its name. A `.cts` or `.cjs` file is
/// CommonJS, where `export default` is a load error; `.js` is a module or CommonJS by the package (and Node prints a
/// warning with its process id on stderr for a typeless one); `.json` is not loaded at all.
pub(crate) const RUN_CONFIG_EXTENSIONS: [&str; 3] = ["ts", "mts", "mjs"];

/// What a terminal `vis run` reads from the keys the live view takes (`tui.autoExit`, `run.quietOnSuccess`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) struct LiveSettings {
    /// The quit dialog opens by itself after a clean run and counts down from this many seconds; 0 is off
    /// (`tui.autoExit`: `true` is 3, a number is itself, and `run.quietOnSuccess` makes it 3 when the key is absent).
    pub(crate) auto_exit_seconds: u32,
    /// `run.quietOnSuccess`: the exit summary does not repeat the output of the tasks.
    pub(crate) quiet_on_success: bool,
    /// `sponsor: { enabled: false }`: Node prints no sponsor line after the run.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) sponsor_off: bool,
    /// `mcpPromote: { enabled: false }`: Node prints no MCP promo after the run.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) mcp_promote_off: bool,
}

/// The longest countdown taken: a whole number of seconds a dialog can show as it is.
const MAX_AUTO_EXIT_SECONDS: u32 = 3600;

/// `tui` and `run` of a literal config, when they hold nothing but the keys above in the shapes Node reads them in.
/// `None` for anything else (another key, a value of another type, a fraction, a negative or enormous number).
fn live_settings(tui: Option<&Value>, run: Option<&Value>) -> Option<LiveSettings> {
    let only = |value: &Value, key: &str| -> Option<Option<Value>> {
        let object = value.as_object()?;

        object.keys().all(|name| name == key).then(|| object.get(key).cloned())
    };
    let quiet_on_success = match run {
        None => false,
        Some(run) => match only(run, "quietOnSuccess")? {
            None => false,
            Some(Value::Bool(flag)) => flag,
            Some(_) => return None,
        },
    };
    let configured = match tui {
        None => None,
        Some(tui) => match only(tui, "autoExit")? {
            None => None,
            Some(Value::Bool(true)) => Some(3),
            Some(Value::Bool(false)) => Some(0),
            Some(Value::Number(number)) => {
                // A literal `2` may be read as a float: a whole number of seconds is what counts.
                let seconds = number.as_u64().or_else(|| {
                    number
                        .as_f64()
                        .filter(|seconds| seconds.fract() == 0.0 && *seconds >= 0.0)
                        .map(|seconds| seconds as u64)
                })?;

                Some(u32::try_from(seconds).ok().filter(|seconds| *seconds <= MAX_AUTO_EXIT_SECONDS)?)
            }
            Some(_) => return None,
        },
    };

    Some(LiveSettings {
        auto_exit_seconds: configured.unwrap_or(if quiet_on_success { 3 } else { 0 }),
        quiet_on_success,
        ..LiveSettings::default()
    })
}

/// The config a cached `vis run` at `root` has to deal with. Only a config in the root itself counts, and only one with
/// an extension in [`RUN_CONFIG_EXTENSIONS`]: Node loads that one and no other, so a config above the root, a file of
/// another name, and several files that would make the binary guess which one applies are Node's. The file is read as
/// data (never evaluated), and one that is not a literal is user JavaScript.
#[cfg(test)]
pub(crate) fn read_for_cached_run(root: &Path) -> RunConfig {
    read_run_config(root, false).0
}

/// [`read_for_cached_run`] for a run that is on a terminal (`terminal`), which also takes the keys the live view reads:
/// `tui.autoExit` and `run.quietOnSuccess` (nothing else of `tui` and `run`).
pub(crate) fn read_run_config(root: &Path, terminal: bool) -> (RunConfig, LiveSettings, Persistent) {
    use crate::process::reason;

    let declined = |reason| (RunConfig::Declined(reason), LiveSettings::default(), Persistent::new());
    let above = root.parent().is_some_and(has_vis_config);

    match config_file_in(root) {
        None if above => declined(reason::RUN_CONFIG_NOT_INERT),
        None => (RunConfig::Absent, LiveSettings::default(), Persistent::new()),
        Some(_) if above => declined(reason::RUN_CONFIG_NOT_INERT),
        Some(path)
            if !path
                .extension()
                .is_some_and(|extension| RUN_CONFIG_EXTENSIONS.iter().any(|name| extension == *name)) =>
        {
            declined(reason::RUN_CONFIG_NOT_INERT)
        }
        Some(path) => match read(root) {
            ConfigState::Static(Value::Object(mut keys)) => {
                let tasks = keys.remove("tasks");
                let live = if terminal {
                    let (tui, run) = (keys.remove("tui"), keys.remove("run"));
                    let disabled =
                        |key: &str| keys.get(key).and_then(|value| value.get("enabled")) == Some(&Value::Bool(false));
                    let (sponsor_off, mcp_promote_off) = (disabled("sponsor"), disabled("mcpPromote"));

                    match live_settings(tui.as_ref(), run.as_ref()) {
                        Some(live) => LiveSettings { sponsor_off, mcp_promote_off, ..live },
                        None => return declined(reason::RUN_CONFIG_NOT_INERT),
                    }
                } else {
                    LiveSettings::default()
                };

                match (is_inert_for_cached_run(&keys), tasks) {
                    (true, None) => (RunConfig::Inert, live, Persistent::new()),
                    (true, Some(tasks)) => match crate::config_workspace::declared_outputs(&path, &tasks, terminal) {
                        Some((declared, persistent, depends_on))
                            if depends_on.defaults.iter().all(|(_, defaults)| defaults.depends_on.is_none()) =>
                        {
                            (RunConfig::Outputs(declared), live, persistent)
                        }
                        Some((declared, persistent, depends_on)) => {
                            (RunConfig::Edges(declared, depends_on), live, persistent)
                        }
                        None => declined(reason::RUN_CONFIG_NOT_INERT),
                    },
                    (false, _) => declined(reason::RUN_CONFIG_NOT_INERT),
                }
            }
            ConfigState::Static(_) | ConfigState::Absent => declined(reason::RUN_CONFIG_NOT_INERT),
            ConfigState::Dynamic => declined(reason::CONFIG_NODE_EVALUATES),
        },
    }
}

/// The value of the single `export default`, with an optional `defineConfig(...)` wrapper.
/// Type-only imports are erased. Any other import runs a module, and any other statement
/// may have effects, so either makes the file dynamic. The one exception is the
/// `defineConfig` helper from `VIS_CONFIG_MODULE`.
fn static_default_export(path: &Path, source: &str) -> Option<Value> {
    default_export_with(path, source, static_value)
}

/// The config file `read` would use in `directory` itself (no walk up), by Node's name order.
pub fn config_file_in(directory: &Path) -> Option<PathBuf> {
    NAMES.iter().map(|name| directory.join(name)).find(|path| path.exists())
}

/// The default export of the script config at `path`, converted by `convert` instead of into a
/// [`Value`]. Same acceptance rules as [`read`]: a file that is not a literal gives `None`. A caller
/// that needs what `Value` loses (the order of an object's keys) converts the expression itself.
pub fn convert_default_export<T>(path: &Path, convert: impl Fn(&Expression<'_>) -> Option<T>) -> Option<T> {
    if path.extension().is_some_and(|extension| extension == "json") {
        return None;
    }

    default_export_with(path, &fs::read_to_string(path).ok()?, convert)
}

/// What a literal object expression holds, key by key in source order, or `None` for anything
/// that is not a plain `key: value` property (spread, computed key, method, getter).
pub fn object_properties<'a, 'b>(
    object: &'b oxc_ast::ast::ObjectExpression<'a>,
) -> Option<Vec<(String, &'b Expression<'a>)>> {
    let mut properties = Vec::new();

    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };

        if property.computed || property.method || property.kind != PropertyKind::Init {
            return None;
        }

        let key = match &property.key {
            PropertyKey::StaticIdentifier(identifier) => identifier.name.to_string(),
            // A lone surrogate has no UTF-8 form; the parser encodes it in the value, which `JSON.stringify` would print as an escape.
            PropertyKey::StringLiteral(literal) if !literal.lone_surrogates => literal.value.to_string(),
            _ => return None,
        };

        properties.push((key, &property.value));
    }

    Some(properties)
}

fn default_export_with<T>(path: &Path, source: &str, convert: impl Fn(&Expression<'_>) -> Option<T>) -> Option<T> {
    let allocator = Allocator::default();
    let source_type = SourceType::from_path(path).ok()?;
    let parsed = Parser::new(&allocator, source, source_type).parse();

    if parsed.fatal_error || !parsed.diagnostics.is_empty() {
        return None;
    }

    let mut default = None;
    let mut define_config_names = Vec::new();

    for statement in &parsed.program.body {
        match statement {
            Statement::ImportDeclaration(import) if import.import_kind == ImportOrExportKind::Type => {}
            Statement::ImportDeclaration(import) => {
                // Only `defineConfig` from the config module is allowed, and only when that subpath
                // resolves from the config file. Any other binding, and any side-effect import, is left to Node.
                if import.source.value != VIS_CONFIG_MODULE || !config_module_resolves(path) {
                    return None;
                }

                let specifiers = import.specifiers.as_ref().filter(|specifiers| !specifiers.is_empty())?;

                for specifier in specifiers.iter() {
                    let ImportDeclarationSpecifier::ImportSpecifier(specifier) = specifier else {
                        return None;
                    };

                    if specifier.import_kind == ImportOrExportKind::Type {
                        continue;
                    }

                    if !matches!(&specifier.imported, ModuleExportName::IdentifierName(name) if name.name == "defineConfig")
                    {
                        return None;
                    }

                    define_config_names.push(specifier.local.name.to_string());
                }
            }
            Statement::ExportDefaultDeclaration(export) => {
                if default.is_some() {
                    return None;
                }

                default =
                    Some(convert(unwrap_define_config(export.declaration.as_expression()?, &define_config_names))?);
            }
            _ => return None,
        }
    }

    default
}

/// Whether `VIS_CONFIG_MODULE` resolves from the directory of `path`: the nearest installed
/// `@visulima/vis` exports that subpath, and its target file exists. Node may still fail to load
/// the target, so this is a check of the package map, not a proof that the module loads.
fn config_module_resolves(path: &Path) -> bool {
    let Some(directory) = path.parent() else {
        return false;
    };

    let Some(package) = directory
        .ancestors()
        .map(|ancestor| ancestor.join("node_modules").join("@visulima").join("vis"))
        .find(|package| package.join("package.json").is_file())
    else {
        return false;
    };

    let Some(manifest) = fs::read_to_string(package.join("package.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return false;
    };

    let file = match manifest.get("exports").and_then(|exports| exports.get("./config")) {
        Some(Value::String(file)) => Some(file.as_str()),
        Some(Value::Object(conditions)) => {
            ["import", "default"].iter().find_map(|key| conditions.get(*key).and_then(Value::as_str))
        }
        _ => None,
    };

    file.is_some_and(|file| package.join(file).is_file())
}

/// Unwraps `defineConfig(x)` only when `defineConfig` is bound to the vis config module.
fn unwrap_define_config<'a, 'b>(expression: &'b Expression<'a>, names: &[String]) -> &'b Expression<'a> {
    if let Expression::CallExpression(call) = expression {
        if let (Expression::Identifier(callee), [argument]) = (&call.callee, call.arguments.as_slice()) {
            if names.iter().any(|name| callee.name == name.as_str()) {
                if let Some(inner) = argument.as_expression() {
                    return inner;
                }
            }
        }
    }

    expression
}

fn static_value(expression: &Expression<'_>) -> Option<Value> {
    match expression {
        Expression::ObjectExpression(object) => {
            let mut map = Map::new();

            for (key, value) in object_properties(object)? {
                if map.insert(key, static_value(value)?).is_some() {
                    return None;
                }
            }

            Some(Value::Object(map))
        }
        Expression::ArrayExpression(array) => array
            .elements
            .iter()
            .map(|element| match element {
                ArrayExpressionElement::SpreadElement(_) | ArrayExpressionElement::Elision(_) => None,
                element => static_value(element.as_expression()?),
            })
            .collect::<Option<Vec<_>>>()
            .map(Value::Array),
        Expression::StringLiteral(literal) => Some(Value::String(literal.value.to_string())),
        Expression::NumericLiteral(literal) => Number::from_f64(literal.value).map(Value::Number),
        Expression::BooleanLiteral(literal) => Some(Value::Bool(literal.value)),
        Expression::NullLiteral(_) => Some(Value::Null),
        Expression::UnaryExpression(unary) if unary.operator == UnaryOperator::UnaryNegation => match &unary.argument {
            Expression::NumericLiteral(literal) => Number::from_f64(-literal.value).map(Value::Number),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vis-config-{}-{name}", std::process::id()));

        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        dir
    }

    #[cfg(unix)]
    #[test]
    fn a_config_link_that_leads_nowhere_counts_as_a_config() {
        let dir = scratch("dangling-link");

        std::os::unix::fs::symlink(dir.join("missing.ts"), dir.join("vis.config.ts")).unwrap();

        assert!(has_vis_config(&dir));
    }

    fn notice_for(path: &Path) -> String {
        format!(
            "No workspace found, so vis is ignoring {}. Run this command inside a workspace to use it.",
            path.display()
        )
    }

    #[test]
    fn node_names_an_ignored_config_only_for_the_script_names_of_the_working_directory() {
        for name in NAMES {
            let dir = scratch(&format!("ignored-{name}"));
            let below = dir.join("below");

            fs::create_dir_all(&below).unwrap();
            fs::write(dir.join(name), "{}").unwrap();

            let expected = (!name.ends_with(".json")).then(|| notice_for(&dir.join(name)));

            assert_eq!(ignored_config_notice(&dir), Some(expected), "{name}");
            assert_eq!(
                ignored_config_notice(&below),
                Some(None),
                "a config above the working directory is not listed: {name}"
            );

            let _ = fs::remove_dir_all(&dir);
        }

        assert_eq!(ignored_config_notice(&scratch("ignored-none")), Some(None));
    }

    #[test]
    fn node_names_the_first_config_of_its_order_when_a_directory_holds_several() {
        let dir = scratch("ignored-several");

        for name in ["vis.config.cjs", "vis.config.mts", "vis.config.json"] {
            fs::write(dir.join(name), "{}").unwrap();
        }

        assert_eq!(ignored_config_notice(&dir), Some(Some(notice_for(&dir.join("vis.config.mts")))));
    }

    #[test]
    fn node_may_ignore_a_config_only_where_it_finds_no_root_to_load_it_from() {
        let write = |dir: &Path, files: &[(&str, &str)]| {
            for (name, content) in files {
                fs::write(dir.join(name), content).unwrap();
            }
        };
        let single = scratch("may-ignore-single");
        let root = scratch("may-ignore-root");
        let bare = scratch("may-ignore-bare");

        write(&single, &[("package.json", "{}"), ("pnpm-lock.yaml", "lockfileVersion: 9\n"), ("vis.config.ts", "{}")]);
        write(
            &root,
            &[
                ("package.json", "{}"),
                ("pnpm-lock.yaml", "lockfileVersion: 9\n"),
                ("pnpm-workspace.yaml", "packages:\n  - a\n"),
                ("vis.config.ts", "{}"),
            ],
        );
        write(&bare, &[("package.json", "{}"), ("pnpm-lock.yaml", "lockfileVersion: 9\n")]);

        assert!(node_may_ignore_config(&single), "a config next to a lockfile that is no workspace");
        assert!(!node_may_ignore_config(&root), "a config at the workspace root is loaded");
        assert!(!node_may_ignore_config(&bare), "no config, no notice");
    }

    #[cfg(unix)]
    #[test]
    fn node_lists_a_config_link_that_leads_nowhere() {
        let dir = scratch("ignored-dangling-link");

        std::os::unix::fs::symlink(dir.join("missing.ts"), dir.join("vis.config.ts")).unwrap();

        assert_eq!(ignored_config_notice(&dir), Some(Some(notice_for(&dir.join("vis.config.ts")))));
    }

    // macOS file systems refuse a name that is not valid UTF-8 (EILSEQ), so the directory cannot exist there.
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn a_working_directory_that_is_not_utf8_text_is_left_to_node() {
        use std::os::unix::ffi::OsStrExt;

        let dir = scratch("ignored-bytes").join(std::ffi::OsStr::from_bytes(b"caf\xe9"));

        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("vis.config.ts"), "{}").unwrap();

        assert_eq!(ignored_config_notice(&dir), None);
    }

    #[test]
    fn every_config_name_is_found_in_the_directory_and_above_it() {
        for name in NAMES {
            let dir = scratch(&format!("names-{name}"));
            let below = dir.join("packages").join("app");

            fs::create_dir_all(&below).unwrap();
            fs::write(dir.join(name), "{}").unwrap();

            assert_eq!(config_file_in(&dir), Some(dir.join(name)), "{name}");
            assert!(has_vis_config(&below), "{name}");
            assert_eq!(configs(&below).first(), Some(&dir.join(name)), "{name}");

            let _ = fs::remove_dir_all(&dir);
        }
    }

    fn config(name: &str, file: &str, source: &str) -> ConfigState {
        let dir = scratch(name);

        fs::write(dir.join(file), source).unwrap();

        let state = read(&dir);

        let _ = fs::remove_dir_all(&dir);

        state
    }

    #[test]
    fn a_key_with_a_lone_surrogate_is_not_a_literal_anywhere_in_the_config() {
        // The parser has no UTF-8 form for it, and Node would print it as an escape.
        assert_eq!(
            config("surrogate-key", "vis.config.ts", "export default { nested: { \"\\ud800\": 1 } };\n"),
            ConfigState::Dynamic
        );
        assert_eq!(
            config("surrogate-top", "vis.config.ts", "export default { \"\\ud800\": 1 };\n"),
            ConfigState::Dynamic
        );
    }

    #[test]
    fn no_config_file_is_absent() {
        let dir = scratch("absent");

        assert_eq!(read(&dir), ConfigState::Absent);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_literal_default_export_is_read_as_data() {
        assert_eq!(
            config(
                "literal",
                "vis.config.ts",
                "export default { install: { backend: 'npm' }, list: [1, -2.5, true, null] };\n"
            ),
            ConfigState::Static(
                serde_json::json!({ "install": { "backend": "npm" }, "list": [1.0, -2.5, true, null] })
            ),
        );
    }

    // Lays out an installed `@visulima/vis` that exports `./config`, as the package does.
    fn install_vis_config_module(dir: &Path) {
        let package = dir.join("node_modules").join("@visulima").join("vis");

        fs::create_dir_all(package.join("dist")).unwrap();
        fs::write(
            package.join("package.json"),
            r#"{"exports":{"./config":{"types":"./dist/config.d.ts","default":"./dist/config.js"}}}"#,
        )
        .unwrap();
        fs::write(package.join("dist").join("config.js"), "export const defineConfig = (config) => config;\n").unwrap();
    }

    #[test]
    fn define_config_wrapper_is_unwrapped() {
        let dir = scratch("wrapper");

        install_vis_config_module(&dir);
        fs::write(
            dir.join("vis.config.ts"),
            "import { defineConfig } from '@visulima/vis/config';\nexport default defineConfig({ runtime: 'bun' });\n",
        )
        .unwrap();

        assert_eq!(read(&dir), ConfigState::Static(serde_json::json!({ "runtime": "bun" })));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn define_config_wrapper_with_an_unresolvable_helper_is_dynamic() {
        assert_eq!(
            config(
                "wrapper-unresolved",
                "vis.config.ts",
                "import { defineConfig } from '@visulima/vis/config';\nexport default defineConfig({ lint: {} });\n"
            ),
            ConfigState::Dynamic,
        );
    }

    #[test]
    fn json_config_is_read_as_data() {
        assert_eq!(
            config("json", "vis.config.json", r#"{"install":{"corepack":"off"}}"#),
            ConfigState::Static(serde_json::json!({ "install": { "corepack": "off" } }))
        );
    }

    #[test]
    fn invalid_json_is_dynamic() {
        assert_eq!(config("bad-json", "vis.config.json", "{"), ConfigState::Dynamic);
    }

    #[test]
    fn environment_reads_and_calls_are_dynamic() {
        assert_eq!(
            config("env", "vis.config.ts", "export default { runtime: process.env.RUNTIME };\n"),
            ConfigState::Dynamic
        );
        assert_eq!(config("call", "vis.config.ts", "export default { runtime: pick() };\n"), ConfigState::Dynamic);
    }

    #[test]
    fn an_identifier_from_an_import_is_dynamic() {
        assert_eq!(
            config("import", "vis.config.ts", "import shared from './shared';\nexport default { install: shared };\n"),
            ConfigState::Dynamic
        );
    }

    #[test]
    fn side_effects_and_several_exports_are_dynamic() {
        assert_eq!(
            config("side-effect", "vis.config.ts", "console.log('hi');\nexport default {};\n"),
            ConfigState::Dynamic
        );
        assert_eq!(
            config("two-defaults", "vis.config.ts", "export default {};\nexport default {};\n"),
            ConfigState::Dynamic
        );
    }

    #[test]
    fn spreads_computed_and_duplicate_keys_are_dynamic() {
        assert_eq!(config("spread", "vis.config.ts", "export default { ...base };\n"), ConfigState::Dynamic);
        assert_eq!(config("computed", "vis.config.ts", "export default { ['a']: 1 };\n"), ConfigState::Dynamic);
        assert_eq!(config("duplicate", "vis.config.ts", "export default { a: 1, a: 2 };\n"), ConfigState::Dynamic);
    }

    #[test]
    fn a_non_object_root_is_dynamic() {
        assert_eq!(config("array-root", "vis.config.json", "[1]"), ConfigState::Dynamic);
    }

    #[test]
    fn node_is_required_for_pins_dynamic_configs_and_removed_keys() {
        let needs = |value: Value| requires_node(&ConfigState::Static(value));

        assert!(!requires_node(&ConfigState::Absent));
        assert!(requires_node(&ConfigState::Dynamic));
        assert!(!needs(serde_json::json!({ "lint": { "enabled": true } })));
        assert!(needs(serde_json::json!({ "install": { "backend": "aube" } })));
        assert!(needs(serde_json::json!({ "install": { "backend": "yarn" } })));
        assert!(needs(serde_json::json!({ "install": { "backend": "auto" } })));
        assert!(needs(serde_json::json!({ "install": { "backend": "npm", "corepack": "strict" } })));
        assert!(!needs(serde_json::json!({ "install": { "backend": "npm" } })));
        assert!(!needs(serde_json::json!({ "install": { "backend": "pnpm" } })));
        assert!(!needs(serde_json::json!({ "install": { "backend": "bun" } })));
        assert!(needs(serde_json::json!({ "install": { "corepack": "strict" } })));
        assert!(needs(serde_json::json!({ "runtime": "bun" })));
        assert!(needs(serde_json::json!({ "security": { "policies": { "installScripts": { "mode": "strict" } } } })));
        assert!(needs(serde_json::json!({ "install": "npm" })));
        assert!(needs(serde_json::json!({ "targetDefaults": {} })));
        assert!(needs(serde_json::json!({ "scopedTasks": [] })));
    }

    fn files(name: &str, entries: &[(&str, &str)]) -> PathBuf {
        let dir = scratch(name);

        for (file, text) in entries {
            fs::write(dir.join(file), text).unwrap();
        }

        dir
    }

    #[test]
    fn node_reads_a_pin_only_from_a_root_config_without_a_bun_runtime() {
        let root =
            files("reads-pin", &[("lerna.json", "{\"packages\":[]}"), ("vis.config.ts", "export default {};\n")]);
        let child = root.join("child");

        fs::create_dir_all(&child).unwrap();
        fs::write(child.join("vis.config.ts"), "export default {};\n").unwrap();

        assert!(node_reads_pin(&root));
        assert!(!node_reads_pin(&child), "a subpackage config is not the workspace root's");

        fs::write(root.join("bun.lock"), "{}").unwrap();
        assert!(!node_reads_pin(&root), "a bun lockfile makes Node run bun");
        fs::remove_file(root.join("bun.lock")).unwrap();

        fs::remove_file(root.join("vis.config.ts")).unwrap();
        fs::write(root.join("vis.config.json"), "{}").unwrap();
        assert!(!node_reads_pin(&root), "Node never loads a .json config");

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn native_backend_pin_is_only_npm_pnpm_or_bun_without_corepack() {
        let pin = |value: Value| native_backend_pin(&ConfigState::Static(value)).map(str::to_owned);

        assert_eq!(pin(serde_json::json!({ "install": { "backend": "npm" } })).as_deref(), Some("npm"));
        assert_eq!(pin(serde_json::json!({ "install": { "backend": "pnpm" } })).as_deref(), Some("pnpm"));
        assert_eq!(pin(serde_json::json!({ "install": { "backend": "bun" } })).as_deref(), Some("bun"));
        assert_eq!(pin(serde_json::json!({ "install": { "backend": "aube" } })), None);
        assert_eq!(pin(serde_json::json!({ "install": { "backend": "yarn" } })), None);
        assert_eq!(pin(serde_json::json!({ "install": { "backend": "auto" } })), None);
        assert_eq!(pin(serde_json::json!({ "install": { "backend": "npm", "corepack": "off" } })), None);
        assert_eq!(pin(serde_json::json!({ "install": { "corepack": "off" } })), None);
        assert_eq!(pin(serde_json::json!({ "install": "npm" })), None);
        assert_eq!(native_backend_pin(&ConfigState::Dynamic), None);
    }

    #[test]
    fn extends_and_version_constraint_need_node() {
        let needs = |value: Value| requires_node(&ConfigState::Static(value));

        assert!(needs(serde_json::json!({ "extends": "./base.ts" })));
        assert!(needs(serde_json::json!({ "extends": ["./base.ts"] })));
        assert!(needs(serde_json::json!({ "versionConstraint": ">=1" })));
    }

    #[test]
    fn a_define_config_from_another_module_is_dynamic() {
        assert_eq!(
            config(
                "alias",
                "vis.config.ts",
                "import { defineConfig } from 'other-lib';\nexport default defineConfig({ lint: {} });\n"
            ),
            ConfigState::Dynamic,
        );
    }

    #[test]
    fn an_unbound_define_config_call_is_dynamic() {
        assert_eq!(
            config("unbound", "vis.config.ts", "export default defineConfig({ lint: {} });\n"),
            ConfigState::Dynamic
        );
    }

    #[test]
    fn a_side_effect_import_is_dynamic() {
        assert_eq!(
            config("side-import", "vis.config.ts", "import './setup';\nexport default {};\n"),
            ConfigState::Dynamic
        );
    }

    #[test]
    fn type_only_imports_are_read() {
        assert_eq!(
            config(
                "type-import",
                "vis.config.ts",
                "import type { Config } from './types';\nexport default { lint: {} };\n"
            ),
            ConfigState::Static(serde_json::json!({ "lint": {} })),
        );
    }

    #[test]
    fn several_config_files_on_the_way_up_are_dynamic() {
        let root = scratch("nested");
        let package = root.join("packages").join("app");

        fs::create_dir_all(&package).unwrap();
        fs::write(root.join("vis.config.ts"), "export default { install: { backend: 'npm' } };\n").unwrap();
        fs::write(package.join("vis.config.ts"), "export default { lint: {} };\n").unwrap();

        assert_eq!(read(&package), ConfigState::Dynamic);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_inline_type_only_define_config_is_not_a_helper() {
        assert_eq!(
            config(
                "inline-type",
                "vis.config.ts",
                "import { type defineConfig } from '@visulima/vis/config';\nexport default defineConfig({});\n"
            ),
            ConfigState::Dynamic,
        );
    }

    #[test]
    fn other_bindings_and_side_effect_imports_from_the_config_module_are_dynamic() {
        assert_eq!(
            config(
                "other-binding",
                "vis.config.ts",
                "import { other } from '@visulima/vis/config';\nexport default { lint: {} };\n"
            ),
            ConfigState::Dynamic,
        );
        assert_eq!(
            config(
                "side-effect-config",
                "vis.config.ts",
                "import '@visulima/vis/config';\nexport default { lint: {} };\n"
            ),
            ConfigState::Dynamic,
        );
    }

    fn run_config(name: &str, files: &[(&str, &str)]) -> RunConfig {
        let dir = scratch(name);

        for (file, source) in files {
            fs::write(dir.join(file), source).unwrap();
        }

        let found = read_for_cached_run(&dir);

        let _ = fs::remove_dir_all(&dir);

        found
    }

    #[test]
    fn a_cached_run_is_answered_for_an_absent_config_and_for_keys_that_cannot_change_it() {
        use crate::process::reason;

        assert_eq!(run_config("run-absent", &[]), RunConfig::Absent);
        assert_eq!(run_config("run-empty", &[("vis.config.ts", "export default {};\n")]), RunConfig::Inert);

        for (key, value) in INERT_RUN_KEYS.map(|(key, shape)| {
            (
                key,
                match shape {
                    Shape::Array => "[]",
                    Shape::Bool => "false",
                    Shape::Object => "{}",
                    Shape::String => "'main'",
                },
            )
        }) {
            let source = format!("export default {{ {key}: {value} }};\n");

            assert_eq!(run_config(&format!("run-{key}"), &[("vis.config.mjs", &source)]), RunConfig::Inert, "{key}");
        }

        for (name, source) in [
            ("a task entry that sets a command", "export default { tasks: { build: { command: 'x' } } };"),
            ("an unknown key", "export default { somethingNew: true };"),
            ("a key that is inert next to one that is not", "export default { sponsor: {}, run: {} };"),
            ("an inert key with another shape", "export default { sponsor: true };"),
            ("an empty list for an object", "export default { staged: [] };"),
            ("the removed spelling", "export default { targetDefaults: {} };"),
        ] {
            assert_eq!(
                run_config(&format!("run-{}", name.len()), &[("vis.config.ts", source)]),
                RunConfig::Declined(reason::RUN_CONFIG_NOT_INERT),
                "{name}"
            );
        }

        // Not an object literal: Node evaluates it.
        for (name, source) in [("a function", "export default () => ({});"), ("an array", "export default [];")] {
            assert_eq!(
                run_config(&format!("run-dynamic-{}", name.len()), &[("vis.config.ts", source)]),
                RunConfig::Declined(reason::CONFIG_NODE_EVALUATES),
                "{name}"
            );
        }
    }

    #[test]
    fn a_tasks_block_of_outputs_and_descriptions_is_read_for_a_cached_run() {
        use crate::process::reason;

        let outputs =
            |target: &str, list: &[&str]| (target.to_owned(), list.iter().map(|text| (*text).to_owned()).collect());

        for (name, source, expected) in [
            ("empty", "export default { tasks: {} };", RunConfig::Outputs(DeclaredOutputs::new())),
            (
                "one target",
                "export default { tasks: { build: { outputs: ['{projectRoot}/dist/**', 'a'], description: 'x' } } };",
                RunConfig::Outputs([outputs("build", &["{projectRoot}/dist/**", "a"])].into()),
            ),
            (
                "description only",
                "export default { tasks: { build: { description: 'x' }, test: {} } };",
                RunConfig::Outputs(DeclaredOutputs::new()),
            ),
            (
                "an empty list",
                "export default { tasks: { build: { outputs: [] } } };",
                RunConfig::Outputs([outputs("build", &[])].into()),
            ),
            (
                "next to inert keys, in the order the file gives",
                "export default { sponsor: {}, tasks: { test: { outputs: ['t'] }, build: { outputs: ['b'] } }, lint: {} };",
                RunConfig::Outputs([outputs("build", &["b"]), outputs("test", &["t"])].into()),
            ),
        ] {
            assert_eq!(run_config(&format!("run-tasks-{name}"), &[("vis.config.ts", source)]), expected, "{name}");
        }

        for (name, source) in [
            ("a command", "export default { tasks: { build: { command: 'x' } } };"),
            ("inputs", "export default { tasks: { build: { inputs: ['a'] } } };"),
            ("cache", "export default { tasks: { build: { cache: false } } };"),
            ("an unknown key", "export default { tasks: { build: { hashMode: 'trace' } } };"),
            ("a negative", "export default { tasks: { build: { outputs: ['a', '!a/b'] } } };"),
            ("an auto entry", "export default { tasks: { build: { outputs: [{ auto: true }] } } };"),
            ("an inherit marker", "export default { tasks: { build: { outputs: ['@inherit', 'a'] } } };"),
            ("an empty entry", "export default { tasks: { build: { outputs: [''] } } };"),
            ("a number", "export default { tasks: { build: { outputs: [1] } } };"),
            ("outputs that are not a list", "export default { tasks: { build: { outputs: 'dist' } } };"),
            ("a description that is not text", "export default { tasks: { build: { description: 1 } } };"),
            ("an entry that is not an object", "export default { tasks: { build: null } };"),
            ("tasks that are not an object", "export default { tasks: [] };"),
            ("a name Object has", "export default { tasks: { constructor: { outputs: ['a'] } } };"),
            ("tasks next to a key that is not inert", "export default { tasks: {}, scopedTasks: {} };"),
            (
                "a target the loader reads",
                "export default { tasks: { build: { outputs: ['a'] } }, inferTargets: true };",
            ),
        ] {
            assert_eq!(
                run_config(&format!("run-tasks-no-{}", name.len()), &[("vis.config.ts", source)]),
                RunConfig::Declined(reason::RUN_CONFIG_NOT_INERT),
                "{name}"
            );
        }
    }

    #[test]
    fn a_dependson_in_a_tasks_entry_is_read_as_the_parser_reads_it_and_left_to_the_run() {
        use task_runner_core::DependsOnEntry::{Dependencies, Projects, SameProject};

        for (name, source, expected) in [
            (
                "caret",
                "export default { tasks: { build: { dependsOn: ['^build'] } } };",
                vec![("build", vec![Dependencies("build".to_owned())])],
            ),
            (
                "an object with dependencies",
                "export default { tasks: { build: { dependsOn: [{ target: 'build', dependencies: true }] } } };",
                vec![("build", vec![Dependencies("build".to_owned())])],
            ),
            (
                "several forms and targets",
                "export default { tasks: { test: { dependsOn: ['build', '^build'] }, lint: { dependsOn: [{ target: 'gen', projects: ['a*'] }] } } };",
                vec![
                    ("test", vec![SameProject("build".to_owned()), Dependencies("build".to_owned())]),
                    ("lint", vec![Projects { target: "gen".to_owned(), selectors: vec!["a*".to_owned()] }]),
                ],
            ),
        ] {
            let RunConfig::Edges(_, declared) = run_config(&format!("run-edges-{}", name.len()), &[("vis.config.ts", source)])
            else {
                panic!("{name}: not read")
            };

            assert_eq!(
                declared
                    .defaults
                    .into_iter()
                    .filter_map(|(target, defaults)| defaults.depends_on.map(|entries| (target, entries)))
                    .collect::<Vec<_>>(),
                expected.into_iter().map(|(target, entries)| (target.to_owned(), entries)).collect::<Vec<_>>(),
                "{name}"
            );
        }

        // An entry the parser refuses (a file pattern) is Node's.
        assert_eq!(
            run_config(
                "run-edges-refused",
                &[("vis.config.ts", "export default { tasks: { build: { dependsOn: ['src/**'] } } };")]
            ),
            RunConfig::Declined(crate::process::reason::RUN_CONFIG_NOT_INERT)
        );
    }

    #[test]
    fn a_cached_run_leaves_the_configs_node_does_not_load_to_node() {
        use crate::process::reason;

        // Node loads no `.json` config, `export default` is no CommonJS and a `.js` file depends on the package.
        for file in ["vis.config.json", "vis.config.cts", "vis.config.cjs", "vis.config.js"] {
            assert_eq!(
                run_config(&format!("run-{file}"), &[(file, "export default {};")]),
                RunConfig::Declined(reason::RUN_CONFIG_NOT_INERT),
                "{file}"
            );
        }

        for file in ["vis.config.ts", "vis.config.mts", "vis.config.mjs"] {
            assert_eq!(run_config(&format!("run-{file}"), &[(file, "export default {};")]), RunConfig::Inert, "{file}");
        }

        let outer = scratch("run-above");
        let root = outer.join("ws");

        fs::create_dir_all(&root).unwrap();
        fs::write(outer.join("vis.config.ts"), "export default {};").unwrap();

        assert_eq!(read_for_cached_run(&root), RunConfig::Declined(reason::RUN_CONFIG_NOT_INERT));

        fs::write(root.join("vis.config.ts"), "export default {};").unwrap();

        assert_eq!(read_for_cached_run(&root), RunConfig::Declined(reason::RUN_CONFIG_NOT_INERT));
    }

    fn live(tui: Option<&str>, run: Option<&str>) -> Option<LiveSettings> {
        let parse = |text: &str| serde_json::from_str::<Value>(text).expect("JSON");

        live_settings(tui.map(parse).as_ref(), run.map(parse).as_ref())
    }

    #[test]
    fn the_keys_the_live_view_reads_are_auto_exit_and_quiet_on_success_and_nothing_else() {
        let settings = |auto_exit_seconds, quiet_on_success| {
            Some(LiveSettings { auto_exit_seconds, quiet_on_success, ..LiveSettings::default() })
        };

        assert_eq!(live(None, None), settings(0, false));
        assert_eq!(live(Some("{}"), Some("{}")), settings(0, false));
        assert_eq!(live(Some(r#"{"autoExit": true}"#), None), settings(3, false));
        assert_eq!(live(Some(r#"{"autoExit": false}"#), None), settings(0, false));
        assert_eq!(live(Some(r#"{"autoExit": 2}"#), None), settings(2, false));
        assert_eq!(live(Some(r#"{"autoExit": 2.0}"#), None), settings(2, false), "a whole number written as a float");
        assert_eq!(live(Some(r#"{"autoExit": 0}"#), None), settings(0, false));
        // Quiet on success closes a clean run after three seconds, unless `tui.autoExit` says otherwise.
        assert_eq!(live(None, Some(r#"{"quietOnSuccess": true}"#)), settings(3, true));
        assert_eq!(live(Some(r#"{"autoExit": 7}"#), Some(r#"{"quietOnSuccess": true}"#)), settings(7, true));
        assert_eq!(live(Some(r#"{"autoExit": false}"#), Some(r#"{"quietOnSuccess": true}"#)), settings(0, true));
        assert_eq!(live(None, Some(r#"{"quietOnSuccess": false}"#)), settings(0, false));

        for (tui, run) in [
            (Some(r#"{"autoExit": 1.5}"#), None),
            (Some(r#"{"autoExit": -1}"#), None),
            (Some(r#"{"autoExit": 3601}"#), None),
            (Some(r#"{"autoExit": "3"}"#), None),
            (Some(r#"{"autoExit": null}"#), None),
            (Some(r#"{"autoExit": 1, "theme": "dark"}"#), None),
            (Some(r#"[]"#), None),
            (Some(r#""x""#), None),
            (None, Some(r#"{"quietOnSuccess": 1}"#)),
            (None, Some(r#"{"quietOnSuccess": true, "heartbeat": 0}"#)),
            (None, Some(r#"{"heartbeat": 0}"#)),
            // Node never reads `run.outputStyle` (the output style is the flag, `run.quietOnSuccess` and a target's own
            // option), and a key it ignores today may be one it reads tomorrow: the run stays Node's.
            (None, Some(r#"{"outputStyle": "quiet"}"#)),
            (None, Some(r#"{"quietOnSuccess": true, "outputStyle": "normal"}"#)),
            (None, Some("true")),
        ] {
            assert_eq!(live(tui, run), None, "{tui:?} {run:?}");
        }
    }

    #[test]
    fn a_terminal_run_reads_tui_and_run_and_a_piped_run_does_not() {
        let root = scratch("terminal-keys");

        fs::write(
            root.join("vis.config.mjs"),
            "export default { defaultBase: 'main', tui: { autoExit: 2 }, run: { quietOnSuccess: true } };",
        )
        .expect("config");

        let (config, live, persistent) = read_run_config(&root, true);

        assert_eq!(config, RunConfig::Inert);
        assert!(persistent.is_empty());
        assert_eq!(live, LiveSettings { auto_exit_seconds: 2, quiet_on_success: true, ..LiveSettings::default() });
        // Off a terminal the keys stay what they were: a setting that can change a cached run.
        assert_eq!(read_for_cached_run(&root), RunConfig::Declined(crate::process::reason::RUN_CONFIG_NOT_INERT));

        // The two opt-outs of the notices after a terminal run are read from the keys that are inert for the run itself.
        for (source, sponsor_off, mcp_promote_off) in [
            ("export default { sponsor: { enabled: false } };", true, false),
            ("export default { mcpPromote: { enabled: false } };", false, true),
            ("export default { sponsor: { enabled: false }, mcpPromote: { enabled: false } };", true, true),
            ("export default { sponsor: { enabled: true }, mcpPromote: {} };", false, false),
            ("export default { sponsor: { enabled: 0 } };", false, false),
        ] {
            fs::write(root.join("vis.config.mjs"), source).expect("config");

            let (_, live, _) = read_run_config(&root, true);

            assert_eq!((live.sponsor_off, live.mcp_promote_off), (sponsor_off, mcp_promote_off), "{source}");
        }

        fs::write(root.join("vis.config.mjs"), "export default { tui: { autoExit: 'soon' } };").expect("config");
        assert_eq!(read_run_config(&root, true).0, RunConfig::Declined(crate::process::reason::RUN_CONFIG_NOT_INERT));
    }

    #[test]
    fn a_target_whose_only_option_is_persistent_is_read_on_a_terminal_and_nowhere_else() {
        let root = scratch("persistent");
        let persistent = |source: &str, terminal: bool| {
            fs::write(root.join("vis.config.mjs"), source).expect("config");

            let (config, _, targets) = read_run_config(&root, terminal);

            (config, targets.into_iter().collect::<Vec<_>>())
        };
        let declined = || RunConfig::Declined(crate::process::reason::RUN_CONFIG_NOT_INERT);
        let one = "export default { tasks: { dev: { options: { persistent: true } } } };";

        assert_eq!(persistent(one, true), (RunConfig::Outputs(DeclaredOutputs::new()), vec!["dev".to_owned()]));
        // A piped run has no use for long-lived tasks: they are Node's there.
        assert_eq!(persistent(one, false), (declined(), Vec::new()));

        let mixed = "export default { tasks: { dev: { options: { persistent: true }, outputs: ['dist/**'] }, build: { outputs: ['out'] } } };";
        let (config, targets) = persistent(mixed, true);

        assert_eq!(targets, vec!["dev".to_owned()]);
        assert!(matches!(config, RunConfig::Outputs(declared) if declared.len() == 2));

        // Anything but exactly `persistent: true` stays Node's: a false, another option beside it, a preset, a service,
        // a dependency, a cache setting, a value of another type.
        for source in [
            "export default { tasks: { dev: { options: { persistent: false } } } };",
            "export default { tasks: { dev: { options: { persistent: 1 } } } };",
            "export default { tasks: { dev: { options: { persistent: true, interactive: false } } } };",
            "export default { tasks: { dev: { options: { persistent: true, service: { port: 1 } } } } };",
            "export default { tasks: { dev: { options: {} } } };",
            "export default { tasks: { dev: { options: true } } };",
            "export default { tasks: { dev: { preset: 'server' } } };",
            "export default { tasks: { dev: { options: { persistent: true }, cache: false } } };",
            "export default { tasks: { dev: { options: { persistent: true }, dependsOn: ['^build'] } } };",
            "export default { tasks: { dev: { options: { persistent: true }, command: 'x' } } };",
        ] {
            assert_eq!(persistent(source, true), (declined(), Vec::new()), "{source}");
        }
    }
}
