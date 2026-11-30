//! `vis migrate turborepo` — the native port of `src/commands/migrate/turborepo.ts` (with `applyGitignoreMigration`),
//! dry run and apply together, on the runner of [`super::tool`].
//!
//! The handler turns `turbo.json` into a `vis.config.ts`, previews it (`--dry-run`) or writes it, appends the run-state
//! entries to an existing `.gitignore`, and prints a summary with the warnings and manual steps it collected. It prints
//! through the plain `console` of the cerebro toolbox, not through pail, so no colour, width or clock enters the output:
//! `info` is a line on stdout, `warn` a line on stderr. Without a terminal the confirmation prompt answers yes silently, so
//! a run without `--dry-run` applies for real.
//!
//! The effects, in Node's order: the config is written (a new file with the default mode; an existing `vis.config.ts` is
//! never replaced, because `--force` is no option of this command), then `.gitignore` is rewritten with the entries
//! appended (a missing one stays missing). Both are staged next to their targets and renamed after everything has been read,
//! decided and rendered, the way `@visulima/fs`'s `writeFileSync` writes.
//!
//! The run goes to Node, before anything is printed or written, for the reasons of [`super::tool`] (an argument besides
//! `--dry-run`, `--yes` and `-y`, a terminal without `--yes`, a `vis.config` only Node reads exactly, a context that is not a
//! CI run at the root of a pnpm workspace, a report longer than a pipe takes) and, for this flow, when:
//!
//! - `vis.config.ts` exists and is not a plain file, or is read-only, or another `vis.config` name is a link to nothing;
//! - `.gitignore` is not UTF-8 text in a file, or is read-only;
//! - `turbo.json` is not a plain UTF-8 file [`crate::json`] reads exactly as `JSON.parse` does (comments, a byte order mark,
//!   a duplicate or integer-like key, a fraction, an exponent), its top level is not an object, a task is not an object,
//!   or a field the handler reads has a shape it would fail on or treat in a way this module does not model (`dependsOn`
//!   that is not an array of strings, a list that is not an array, `tasks` that is not an object).

use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use crate::json::{self, Json};

use super::tool::{self, indent_for, truthy, Context, Declined, Plan};

const MIGRATION: &str = "turborepo";

const PREVIEW_HEADER: &str = "// Migrated from turbo.json by `vis migrate turborepo`.\n// Review the generated `tasks` block and move project-specific tasks\n// into each project's project.json.\n\nimport { defineConfig } from \"@visulima/vis/config\";\n\nexport default defineConfig(";

const TASKS_STEP: &str = "Review the `tasks` block in vis.config.ts \u{2014} project-specific tasks (turbo's project#task syntax) were skipped and should be moved into each project's project.json.";
const PRIMITIVES_STEP: &str = "vis adds two task primitives turbo doesn't have: `when: { os, env, branch, ci, not.* }` for conditional execution and `always: true` for finally/teardown tasks that run even when upstream fails. See docs/guides/conditional-and-finally-tasks.mdx.";
const REMOTE_CACHE_STEP: &str = "turbo remote cache detected. vis speaks the same HTTP protocol \u{2014} set taskRunner.remoteCache { url, token, teamId } in vis.config.ts, or keep your TURBO_API / TURBO_TOKEN / TURBO_TEAM env vars (vis honours them as fallbacks).";
const OUTPUT_LOGS_WARNING: &str =
    "`outputLogs` was found on one or more tasks but vis has no equivalent setting \u{2014} review and remove.";
const NO_TURBO_WARNING: &str = "No turbo.json at workspace root.";
const EXISTING_WARNING: &str =
    "vis.config.ts already exists; migration skipped writing the file. Re-run with --force to overwrite.";

/// `value && value.length > 0` for a field the handler copies as it is: the array when it has items, `None` when the
/// field is absent, falsy or an empty array. A truthy value that is not an array has a length the handler would read in
/// another way (a string), or none (an object): Node's.
fn list(value: Option<&Json>) -> Result<Option<&Json>, Declined> {
    match value {
        None => Ok(None),
        Some(value) if !truthy(value) => Ok(None),
        Some(value @ Json::Array(items)) => Ok((!items.is_empty()).then_some(value)),
        Some(_) => Err("a turbo.json list that is not an array"),
    }
}

/// `convertDependsOn`: a `^task` becomes a dependency reference, `project#task` a project reference (the first two parts of
/// the split), anything else stays a name.
fn convert_depends_on(items: &[Json]) -> Result<Json, Declined> {
    let mut converted = Vec::with_capacity(items.len());

    for item in items {
        let Json::Str(dep) = item else {
            return Err("a dependsOn entry that is not a string");
        };

        converted.push(if let Some(target) = dep.strip_prefix('^') {
            Json::Object(vec![
                ("dependencies".to_owned(), Json::Bool(true)),
                ("target".to_owned(), Json::Str(target.to_owned())),
            ])
        } else if dep.contains('#') {
            let mut parts = dep.split('#');
            let project = parts.next().unwrap_or_default();
            let target = parts.next().unwrap_or_default();

            Json::Object(vec![
                ("projects".to_owned(), Json::Str(project.to_owned())),
                ("target".to_owned(), Json::Str(target.to_owned())),
            ])
        } else {
            Json::Str(dep.clone())
        });
    }

    Ok(Json::Array(converted))
}

/// The tasks object of `turbo.json`: `turbo.tasks ?? turbo.pipeline ?? {}`.
fn turbo_tasks(turbo: &Json) -> Result<&[(String, Json)], Declined> {
    let found =
        ["tasks", "pipeline"].iter().find_map(|name| turbo.get(name).filter(|value| !matches!(value, Json::Null)));

    match found {
        None => Ok(&[]),
        Some(Json::Object(entries)) => Ok(entries),
        Some(_) => Err("turbo.json tasks that are not an object"),
    }
}

/// The rendered `vis.config.ts`, and whether any task (a project task too) names `outputLogs`, which the handler warns about.
struct Rendered {
    config: String,
    has_output_logs: bool,
}

/// `renderVisConfig` with the indent resolved by the caller.
fn render(turbo: &Json, indent: &str) -> Result<Rendered, Declined> {
    let mut tasks: Vec<(String, Json)> = Vec::new();
    let mut has_output_logs = false;

    for (name, task) in turbo_tasks(turbo)? {
        let Json::Object(_) = task else {
            return Err("a turbo.json task that is not an object");
        };

        has_output_logs |= task.get("outputLogs").is_some();

        if name.contains('#') {
            continue;
        }

        let mut options: Vec<(String, Json)> = Vec::new();
        let mut entry: Vec<(String, Json)> = Vec::new();

        if task.get("persistent").is_some_and(truthy) {
            options.push(("persistent".to_owned(), Json::Bool(true)));
        }

        if task.get("interactive").is_some_and(truthy) {
            options.push(("interactive".to_owned(), Json::Bool(true)));
        }

        if task.get("cache") == Some(&Json::Bool(false)) {
            entry.push(("cache".to_owned(), Json::Bool(false)));
        }

        if let Some(Json::Array(items)) = list(task.get("dependsOn"))? {
            entry.push(("dependsOn".to_owned(), convert_depends_on(items)?));
        }

        for field in ["inputs", "outputs", "env", "passThroughEnv"] {
            if let Some(value) = list(task.get(field))? {
                entry.push((field.to_owned(), value.clone()));
            }
        }

        if !options.is_empty() {
            entry.push(("options".to_owned(), Json::Object(options)));
        }

        tasks.push((name.clone(), Json::Object(entry)));
    }

    let mut config: Vec<(String, Json)> = Vec::new();

    if !tasks.is_empty() {
        config.push(("tasks".to_owned(), Json::Object(tasks)));
    }

    let mut task_runner: Vec<(String, Json)> = Vec::new();

    for (field, key) in [
        ("globalDependencies", "globalInputs"),
        ("globalEnv", "globalEnv"),
        ("globalPassThroughEnv", "globalPassThroughEnv"),
    ] {
        if let Some(value) = list(turbo.get(field))? {
            task_runner.push((key.to_owned(), value.clone()));
        }
    }

    if !task_runner.is_empty() {
        config.push(("taskRunner".to_owned(), Json::Object(task_runner)));
    }

    let serialised = unquote_keys(&json::stringify(&Json::Object(config), indent));

    Ok(Rendered { config: format!("{PREVIEW_HEADER}{serialised});\n"), has_output_logs })
}

/// `text.replaceAll(/"(\w+)":/g, "$1:")`: `\w` is ASCII without the `u` flag, and a match is not looked for inside the one
/// before it.
fn unquote_keys(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'"' {
            let mut end = index + 1;

            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }

            if end > index + 1 && bytes.get(end) == Some(&b'"') && bytes.get(end + 1) == Some(&b':') {
                out.push_str(&text[copied..index]);
                out.push_str(&text[index + 1..end]);
                out.push(':');

                index = end + 2;
                copied = index;

                continue;
            }
        }

        index += 1;
    }

    out.push_str(&text[copied..]);

    out
}

/// `readJsonConfig(root, "turbo.json")`: `Ok(None)` when there is no such file. `Err` when it is not a file Node reads and
/// parses the way [`json::parse`] does.
fn read_turbo(cwd: &Path) -> Result<Option<Json>, Declined> {
    let path = cwd.join("turbo.json");

    match fs::metadata(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("turbo.json cannot be inspected"),
        Ok(metadata) if !metadata.is_file() => return Err("turbo.json is not a plain file"),
        Ok(_) => {}
    }

    let text = String::from_utf8(fs::read(&path).map_err(|_| "turbo.json cannot be read")?)
        .map_err(|_| "turbo.json is not UTF-8")?;
    let document = json::parse(&text).ok_or("a turbo.json that JSON.parse may read differently")?;

    if !matches!(document, Json::Object(_)) {
        return Err("a turbo.json whose top level is not an object");
    }

    Ok(Some(document))
}

/// Whether `vis.config.ts` exists, which `isAccessibleSync` follows a link for. `Err` for anything but a plain file or no
/// entry at all: a link, a directory, a path that cannot be inspected.
fn config_exists(path: &Path) -> Result<bool, Declined> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(true),
        Ok(_) => Err("vis.config.ts is not a plain file"),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(_) => Err("vis.config.ts cannot be inspected"),
    }
}

/// Whether a `vis.config` file name leads nowhere (a link to nothing): the loader's own search finds the name, fails to load it and
/// goes on with a warning on stderr, which the native side does not print.
fn dangling_config(root: &Path) -> bool {
    crate::vis_config::NAMES.iter().any(|name| {
        let path = root.join(name);

        fs::symlink_metadata(&path).is_ok() && fs::metadata(&path).is_err()
    })
}

/// Whether the owner may write `path` (one that exists); a file Node would replace through its directory all the same.
fn read_only(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.permissions().mode() & 0o200 == 0)
}

/// Answers `vis migrate turborepo` natively or hands the whole invocation to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    tool::run(MIGRATION, "\u{2500}\u{2500} Migrating turborepo \u{2500}\u{2500}", flow, args, raw_args)
}

/// `migrateTurborepo` and `applyGitignoreMigration`.
fn flow(context: &Context, plan: &mut Plan) -> Result<(), Declined> {
    let config_path = context.root.join("vis.config.ts");
    let exists = config_exists(&config_path)?;
    let gitignore = context.root.join(".gitignore");

    if dangling_config(&context.root) {
        return Err("a vis.config that is a link to nothing, which Node's loader warns about");
    }

    if read_only(&gitignore) || (exists && read_only(&config_path)) {
        return Err("a .gitignore or vis.config.ts that is read-only");
    }

    match read_turbo(&context.root)? {
        None => {
            plan.warn("No turbo.json found in workspace root \u{2014} nothing to migrate.");
            plan.warning(NO_TURBO_WARNING);
        }
        Some(turbo) => {
            let indent = indent_for(&config_path, None, context.use_editorconfig)?;
            let rendered = render(&turbo, &indent)?;

            if exists && !context.dry_run {
                plan.warn("vis.config.ts already exists \u{2014} refusing to overwrite. Re-run with --force to replace it (a .bak is taken first), or run with --dry-run to preview.");
                plan.warning(EXISTING_WARNING);
            } else {
                if context.dry_run {
                    plan.info("\u{2500}\u{2500} vis.config.ts (preview) \u{2500}\u{2500}");
                    plan.info(&rendered.config);
                    plan.info("\u{2500}\u{2500} end preview \u{2500}\u{2500}");
                } else {
                    plan.write(config_path, rendered.config);
                    plan.info(&format!("Wrote {}", context.printed("vis.config.ts")));
                }

                plan.manual_step(TASKS_STEP);
                plan.manual_step(PRIMITIVES_STEP);

                if rendered.has_output_logs {
                    plan.warning(OUTPUT_LOGS_WARNING);
                }

                if turbo.get("remoteCache").and_then(|cache| cache.get("enabled")).is_some_and(truthy) {
                    plan.manual_step(REMOTE_CACHE_STEP);
                }
            }
        }
    }

    if context.dry_run {
        let missing = crate::init::missing_ignore_entries(&context.root)
            .ok_or(".gitignore is not a file Node reads the same way")?;

        if !missing.is_empty() {
            plan.info(&format!("Would add to .gitignore: {}.", missing.join(", ")));
        }
    } else {
        let (added, file) =
            crate::init::gitignore(&context.root, false).ok_or(".gitignore is not a file Node reads the same way")?;

        if let Some(file) = file {
            plan.write(file.path, file.contents);
        }

        if !added.is_empty() {
            plan.info(&format!("Added to .gitignore: {}.", added.join(", ")));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turbo(text: &str) -> Json {
        json::parse(text).unwrap()
    }

    fn rendered(text: &str) -> Result<String, Declined> {
        render(&turbo(text), "    ").map(|rendered| rendered.config)
    }

    #[test]
    fn keys_lose_their_quotes_where_a_word_is_followed_by_a_colon() {
        // Each expectation is what `text.replaceAll(/"(\w+)":/g, "$1:")` returns for the same text.
        assert_eq!(unquote_keys(r#"{"a_1": 1, "b-c": 2, "d": "e": f}"#), r#"{a_1: 1, "b-c": 2, d: e: f}"#);
        assert_eq!(unquote_keys(r#""x":"y":"#), "x:y:");
        assert_eq!(unquote_keys("\"\": \"\u{e9}\": \"k\" :"), "\"\": \"\u{e9}\": \"k\" :");
        assert_eq!(unquote_keys(r#""a\"b": 1"#), r#""a\b: 1"#);
        assert_eq!(unquote_keys("\"\u{e9}\":x \"ab\":"), "\"\u{e9}\":x ab:");
    }

    #[test]
    fn depends_on_converts_carets_and_projects() {
        let config =
            rendered(r##"{"tasks":{"build":{"dependsOn":["^build","web#lint","a#b#c","#x","^p#q","codegen"]}}}"##)
                .unwrap();

        assert!(config.contains("dependencies: true,\n                    target: \"build\""));
        assert!(config.contains("projects: \"web\",\n                    target: \"lint\""));
        assert!(config.contains("projects: \"a\",\n                    target: \"b\""));
        assert!(config.contains("projects: \"\",\n                    target: \"x\""));
        assert!(config.contains("dependencies: true,\n                    target: \"p#q\""));
        assert!(config.contains("\"codegen\""));
    }

    #[test]
    fn a_project_task_is_skipped_but_still_counts_for_the_output_logs_warning() {
        let document = turbo(r##"{"tasks":{"web#lint":{"outputLogs":"full"},"build":{}}}"##);
        let rendered = render(&document, "  ").unwrap();

        assert!(rendered.has_output_logs);
        assert!(rendered.config.ends_with("export default defineConfig({\n  tasks: {\n    build: {}\n  }\n});\n"));
    }

    #[test]
    fn an_empty_document_renders_an_empty_object() {
        assert!(rendered("{}").unwrap().ends_with("defineConfig({});\n"));
        assert!(rendered(r##"{"tasks":{},"globalEnv":[]}"##).unwrap().ends_with("defineConfig({});\n"));
    }

    #[test]
    fn pipeline_is_read_when_tasks_is_absent_or_null() {
        let from_pipeline = rendered(r##"{"pipeline":{"lint":{"cache":false}}}"##).unwrap();

        assert!(from_pipeline.contains("lint: {\n            cache: false"));
        assert_eq!(rendered(r##"{"tasks":null,"pipeline":{"lint":{"cache":false}}}"##).unwrap(), from_pipeline);
        assert!(!rendered(r##"{"tasks":{},"pipeline":{"lint":{}}}"##).unwrap().contains("lint"));
    }

    #[test]
    fn options_follow_the_other_entry_keys_and_hold_the_truthy_flags() {
        let config = rendered(
            r##"{"tasks":{"dev":{"persistent":1,"interactive":"yes","cache":false,"env":["A"],"outputs":["o"]}}}"##,
        )
        .unwrap();
        let positions: Vec<usize> = ["cache:", "outputs:", "env:", "options:", "persistent:", "interactive:"]
            .iter()
            .map(|key| config.find(key).unwrap())
            .collect();

        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]), "{config}");
        assert!(!rendered(r##"{"tasks":{"dev":{"persistent":0,"interactive":""}}}"##).unwrap().contains("options"));
    }

    #[test]
    fn the_shapes_the_handler_would_read_another_way_are_node_s() {
        for document in [
            r##"{"tasks":{"a":null}}"##,
            r##"{"tasks":{"a#b":null}}"##,
            r##"{"tasks":["a"]}"##,
            r##"{"tasks":"a"}"##,
            r##"{"tasks":{"a":{"dependsOn":"b"}}}"##,
            r##"{"tasks":{"a":{"dependsOn":[1]}}}"##,
            r##"{"tasks":{"a":{"outputs":"dist"}}}"##,
            r##"{"tasks":{"a":{"inputs":{"x":1}}}}"##,
            r##"{"globalEnv":"A"}"##,
        ] {
            assert!(rendered(document).is_err(), "{document}");
        }
    }

    #[test]
    fn a_turbo_json_with_a_shape_json_parse_may_read_differently_is_not_parsed() {
        for document in [r##"{"tasks":{"1":{}}}"##, r##"{"tasks":{"a":{},"a":{}}}"##, r##"{"a":1.5}"##, "{/* c */}"] {
            assert!(json::parse(document).is_none(), "{document}");
        }
    }

    use super::super::tool::{plan_flow, test_workspace};

    const BUILD: &str = r##"{"tasks":{"build":{"dependsOn":["^build"]}}}"##;

    #[test]
    fn a_run_writes_the_config_before_it_appends_to_the_gitignore() {
        let root = test_workspace("turborepo-order", &[("turbo.json", BUILD), (".gitignore", "dist\n")]);
        let plan = plan_flow(flow, &root, false).unwrap();

        assert_eq!(plan.effect_kinds(), ["write vis.config.ts", "write .gitignore"]);
    }

    #[test]
    fn a_dry_run_has_no_effect_and_a_missing_gitignore_is_not_created() {
        let root = test_workspace("turborepo-dry", &[("turbo.json", BUILD), (".gitignore", "dist\n")]);

        assert!(plan_flow(flow, &root, true).unwrap().effect_kinds().is_empty());

        let root = test_workspace("turborepo-no-ignore", &[("turbo.json", BUILD)]);

        assert_eq!(plan_flow(flow, &root, false).unwrap().effect_kinds(), ["write vis.config.ts"]);
    }

    #[test]
    fn an_existing_config_is_kept_and_only_the_gitignore_is_written() {
        let root = test_workspace(
            "turborepo-existing",
            &[("turbo.json", BUILD), ("vis.config.ts", "export default {};\n"), (".gitignore", "dist\n")],
        );

        assert_eq!(plan_flow(flow, &root, false).unwrap().effect_kinds(), ["write .gitignore"]);
    }

    #[test]
    fn a_read_only_file_or_a_directory_in_the_way_is_node_s() {
        let root = test_workspace("turborepo-readonly", &[("turbo.json", BUILD), (".gitignore", "dist\n")]);

        fs::set_permissions(root.join(".gitignore"), fs::Permissions::from_mode(0o444)).unwrap();
        assert!(plan_flow(flow, &root, false).is_err());

        let root = test_workspace("turborepo-dir", &[("turbo.json", BUILD), ("vis.config.ts/index", "x")]);

        assert!(plan_flow(flow, &root, true).is_err());
    }
}
