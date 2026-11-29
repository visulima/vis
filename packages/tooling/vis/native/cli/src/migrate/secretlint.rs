//! `vis migrate secretlint` — the native port of `src/commands/migrate/secretlint.ts`, dry run and apply together.
//!
//! The flow reports the rules a JSON secretlint config names, turns the `secretlint` invocations of the `package.json`
//! scripts and of the three pre-commit hooks into `vis secrets`, drops `secretlint` and the `@secretlint/*` packages from
//! `devDependencies`, and deletes the config files and the ignore file, each after a `.bak` of it. The effects happen in
//! Node's order: `package.json` (a `.bak`, then the new file), each hook (a `.bak`, then the file, which keeps its mode), then
//! each config or ignore file that exists (a `.bak`, then the delete). See [`super::tool`] for the steps and the reasons a
//! run goes to Node; the ones of this flow are:
//!
//! - a `.secretlintrc` or `.secretlintrc.json` that exists and that [`crate::json`] does not read exactly as `JSON.parse`
//!   does, or whose `rules` is truthy and no array, or holds a rule that is `null`, whose `id` is truthy and no string, or
//!   whose nested `rules` is truthy and no array (Node throws, or lists an id that is not text);
//! - a `.secretlintignore` that is not a plain UTF-8 file, and a config file that is a link or a directory, which Node
//!   would back up, delete or fail on.
//!
//! A config in another format is only named: JavaScript and YAML configs get a warning and are not read.

use std::ffi::OsString;

use crate::json::{self, Json};

use super::tool::{
    self, accessible, document, indent_for, object_field, read_manifest, read_text, split_lines, Context, Counter,
    Declined, Invocation, Plan, HOOKS,
};

/// `SECRETLINT_CONFIG_NAMES`.
const CONFIG_NAMES: [&str; 7] = [
    ".secretlintrc",
    ".secretlintrc.json",
    ".secretlintrc.js",
    ".secretlintrc.mjs",
    ".secretlintrc.cjs",
    ".secretlintrc.yml",
    ".secretlintrc.yaml",
];

/// `SECRETLINT_IGNORE_NAMES`.
const IGNORE_NAME: &str = ".secretlintignore";

const MIGRATION: &str = "secretlint";

/// `\bsecretlint\b[^\n&|;]*`.
const INVOCATION: Invocation = Invocation { word: "secretlint", subcommands: &[] };

/// Answers `vis migrate secretlint` natively or hands the whole invocation to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    tool::run(MIGRATION, "\u{2500}\u{2500} Migrating secretlint \u{2500}\u{2500}", flow, args, raw_args)
}

/// `walk`: the ids of `rules`, and of the rules nested in them, in the order they are first met.
fn collect_ids(rules: &Json, ids: &mut Vec<String>) -> Result<(), Declined> {
    // `if (!rules) return` skips what is falsy; anything else that is not an array is iterated by `for...of`, which throws.
    if !tool::truthy(rules) {
        return Ok(());
    }

    let Json::Array(rules) = rules else { return Err("secretlint rules that are not an array") };

    for rule in rules {
        match rule {
            Json::Null => return Err("a secretlint rule that is null"),
            // A property of a string, a number or a boolean is `undefined`, and so is one of an array.
            Json::Object(_) => {}
            _ => continue,
        }

        match rule.get("id") {
            Some(Json::Str(id)) if !id.is_empty() => {
                if !ids.contains(id) {
                    ids.push(id.clone());
                }
            }
            Some(id) if tool::truthy(id) => return Err("a secretlint rule id that is not a string"),
            _ => {}
        }

        if let Some(nested) = rule.get("rules") {
            collect_ids(nested, ids)?;
        }
    }

    Ok(())
}

/// `extractRuleIds`: the rule ids of a JSON config, and a warning for a config that is not JSON.
fn extract_rule_ids(context: &Context, plan: &mut Plan, file: &str) -> Result<Vec<String>, Declined> {
    if [".js", ".mjs", ".cjs"].iter().any(|extension| file.ends_with(extension)) {
        plan.warning(format!(
            "{file} is a JS config \u{2014} cannot auto-extract rule IDs. Review manually to confirm coverage."
        ));

        return Ok(Vec::new());
    }

    if file.ends_with(".yml") || file.ends_with(".yaml") {
        plan.warning(format!(
            "{file} is YAML \u{2014} cannot auto-extract rule IDs without a YAML parser. Review manually."
        ));

        return Ok(Vec::new());
    }

    let text = read_text(&context.root.join(file))?;
    let config =
        json::parse(&text).ok_or("a secretlint config that JSON.parse may read differently, or that is not JSON")?;
    let mut ids = Vec::new();

    // The config of another type has no `rules`, and `null` or another falsy document is no config at all.
    if let Some(rules) = config.get("rules") {
        collect_ids(rules, &mut ids)?;
    }

    Ok(ids)
}

/// `convertIgnoreFile`: the patterns of the ignore file become a manual step.
fn convert_ignore_file(context: &Context, plan: &mut Plan) -> Result<(), Declined> {
    let source = context.root.join(IGNORE_NAME);

    if !accessible(&source)? {
        return Ok(());
    }

    let text = read_text(&source)?;
    let lines: Vec<&str> = split_lines(&text)
        .into_iter()
        .map(crate::js::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();

    if lines.is_empty() {
        return Ok(());
    }

    let shown = lines.iter().take(5).copied().collect::<Vec<_>>().join(", ");
    let more = if lines.len() > 5 { ", ..." } else { "" };

    plan.manual_step(format!(
        ".secretlintignore contained {} path pattern(s). vis secrets uses .gitignore + --exclude / --exclude-from; add these globs to your .gitignore or pass --exclude: {shown}{more}",
        lines.len()
    ));

    if context.dry_run {
        plan.info(&format!(
            "[dry-run] Would consume {} ({} patterns) and surface as manual step.",
            context.printed(IGNORE_NAME),
            lines.len()
        ));
    }

    Ok(())
}

/// `rewriteScripts`.
fn rewrite_scripts(context: &Context, plan: &mut Plan) -> Result<(), Declined> {
    let Some(mut manifest) = read_manifest(&context.root)? else { return Ok(()) };
    let mut changed = false;

    if let Some(scripts) = object_field(&mut manifest.doc, "scripts", "a package.json whose scripts are not an object")?
    {
        for (name, value) in scripts.iter_mut() {
            let Json::Str(text) = value else { continue };

            if !INVOCATION.applies_to(text)? {
                continue;
            }

            let rewritten = crate::js::trim(&INVOCATION.replace_all(text, |_| "vis secrets".to_owned())).to_owned();

            if rewritten != *text {
                plan.bump(MIGRATION, Counter::RewrittenScript, 1);
                plan.info(&format!("  scripts.{name}: \"{text}\" -> \"{rewritten}\""));

                *value = Json::Str(rewritten);
                changed = true;
            }
        }
    }

    if let Some(dev_dependencies) =
        object_field(&mut manifest.doc, "devDependencies", "a package.json whose devDependencies are not an object")?
    {
        let mut removed: Vec<String> = Vec::new();

        dev_dependencies.retain(|(name, _)| {
            let replaced = name == "secretlint" || name.starts_with("@secretlint/");

            if replaced {
                removed.push(name.clone());
            }

            !replaced
        });

        if !removed.is_empty() {
            changed = true;
            plan.bump(MIGRATION, Counter::RemovedPackage, removed.len());
            plan.info(&format!("  removed {} secretlint devDependencies: {}", removed.len(), removed.join(", ")));
        }
    }

    if !changed {
        return Ok(());
    }

    if context.dry_run {
        plan.info(&format!("[dry-run] Would update {}", context.printed("package.json")));

        return Ok(());
    }

    let indent = indent_for(&manifest.path, Some(&manifest.text), context.use_editorconfig)?;

    plan.backup(&manifest.path, true)?;
    plan.write(manifest.path, document(&manifest.doc, &indent));

    Ok(())
}

/// `rewriteHooks`.
fn rewrite_hooks(context: &Context, plan: &mut Plan) -> Result<(), Declined> {
    for relative in HOOKS {
        let path = context.root.join(relative);

        if !accessible(&path)? {
            continue;
        }

        let content = read_text(&path)?;

        if !INVOCATION.applies_to(&content)? {
            continue;
        }

        if context.dry_run {
            plan.info(&format!("[dry-run] Would rewrite {}", context.printed(relative)));

            continue;
        }

        let rewritten = INVOCATION.replace_all(&content, |_| "vis secrets --staged".to_owned());

        plan.backup(&path, true)?;
        plan.write_keeping_mode(path, rewritten)?;
        plan.hook_configured();
        plan.info(&format!("Rewrote secretlint invocation in {relative}"));
    }

    Ok(())
}

/// `removeSecretlintConfigFiles`: every config file and the ignore file that exist.
fn remove_config_files(context: &Context, plan: &mut Plan) -> Result<(), Declined> {
    for name in CONFIG_NAMES.iter().copied().chain([IGNORE_NAME]) {
        let path = context.root.join(name);

        if !accessible(&path)? {
            continue;
        }

        let printed = context.printed(name);

        if context.dry_run {
            plan.info(&format!("[dry-run] Would remove {printed}"));

            continue;
        }

        plan.backup(&path, true)?;
        plan.remove(path);
        plan.bump(MIGRATION, Counter::RemovedConfig, 1);
        plan.info(&format!("Removed {printed}"));
    }

    Ok(())
}

/// `migrateSecretlint`.
fn flow(context: &Context, plan: &mut Plan) -> Result<(), Declined> {
    let mut config = None;

    for name in CONFIG_NAMES {
        if accessible(&context.root.join(name))? {
            config = Some(name);

            break;
        }
    }

    if config.is_none() && !accessible(&context.root.join(IGNORE_NAME))? {
        plan.info("No secretlint artifacts found \u{2014} nothing to migrate.");

        return Ok(());
    }

    if let Some(file) = config {
        let ids = extract_rule_ids(context, plan, file)?;

        plan.info(&format!("Found {file}"));

        if ids.is_empty() {
            plan.manual_step(format!(
                "Rule IDs could not be auto-extracted from {file}. Verify that the bundled gitleaks ruleset covers your secretlint rule set."
            ));
        } else {
            let list = ids.join(", ");

            plan.info(&format!("  active rules/presets: {list}"));
            plan.manual_step(format!(
                "secretlint used these rules: {list}. vis secrets ships the gitleaks ruleset (177 rules covering AWS/GCP/Azure/GitHub/Slack/Stripe and more). Verify parity before removing secretlint."
            ));
        }
    }

    convert_ignore_file(context, plan)?;
    rewrite_scripts(context, plan)?;
    rewrite_hooks(context, plan)?;
    remove_config_files(context, plan)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::tool::{plan_flow, test_workspace};
    use super::*;

    fn ids(text: &str) -> Result<Vec<String>, Declined> {
        let mut ids = Vec::new();

        collect_ids(&json::parse(text).unwrap(), &mut ids).map(|()| ids)
    }

    #[test]
    fn the_effects_happen_in_node_s_order() {
        let root = test_workspace(
            "secretlint-order",
            &[
                (
                    "package.json",
                    "{\"scripts\":{\"scan\":\"secretlint .\"},\"devDependencies\":{\"secretlint\":\"1\"}}\n",
                ),
                (".husky/pre-commit", "secretlint .\n"),
                (".secretlintrc.json", "{}"),
                (".secretlintignore", "dist\n"),
            ],
        );
        let plan = plan_flow(flow, &root, false).unwrap();

        assert_eq!(
            plan.effect_kinds(),
            [
                "backup package.json",
                "write package.json",
                "backup pre-commit",
                "write pre-commit",
                "backup .secretlintrc.json",
                "remove .secretlintrc.json",
                "backup .secretlintignore",
                "remove .secretlintignore",
            ]
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_dry_run_plans_no_effect() {
        let root = test_workspace(
            "secretlint-dry",
            &[(".secretlintrc", "{}"), (".secretlintignore", "dist\n"), (".husky/pre-commit", "secretlint\n")],
        );

        assert!(plan_flow(flow, &root, true).unwrap().effects.is_empty());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_rule_ids_are_listed_once_in_the_order_they_are_met() {
        assert_eq!(
            ids(r#"[{"id":"b","rules":[{"id":"c"},{"id":"a"}]},{"id":"a"},{"id":""},{"id":null},{"id":false},{"nope":1}]"#).unwrap(),
            ["b", "c", "a"]
        );
        assert_eq!(ids(r#"[1,"two",true,[],{"rules":0},{"rules":null,"id":"x"}]"#).unwrap(), ["x"]);
        assert!(ids("[]").unwrap().is_empty());
        assert!(ids("0").unwrap().is_empty());
        assert!(ids(r#""""#).unwrap().is_empty());
    }

    #[test]
    fn what_node_throws_on_or_lists_differently_is_handed_over() {
        for text in [
            r#"{"id":"a"}"#,
            "\"abc\"",
            "12",
            "true",
            "[null]",
            r#"[{"id":5}]"#,
            r#"[{"id":["a"]}]"#,
            r#"[{"id":true}]"#,
            r#"[{"rules":{"id":"a"}}]"#,
            r#"[{"rules":"abc"}]"#,
        ] {
            assert!(ids(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_config_that_is_not_read_as_json_is_named_and_not_read() {
        let root = test_workspace("secretlint-yaml", &[(".secretlintrc.yml", "rules: [")]);
        let plan = plan_flow(flow, &root, true).unwrap();

        assert!(plan.effects.is_empty());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_json_config_that_javascript_may_read_differently_is_handed_over() {
        let root = test_workspace(
            "secretlint-fraction",
            &[(".secretlintrc.json", "{\"rules\":[{\"id\":\"a\",\"options\":{\"n\":1.5}}]}")],
        );

        assert!(plan_flow(flow, &root, false).is_err());

        fs::remove_dir_all(root).unwrap();
    }
}
