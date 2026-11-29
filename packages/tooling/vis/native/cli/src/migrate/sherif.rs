//! `vis migrate sherif` — the native port of `src/commands/migrate/sherif.ts`, dry run and apply together.
//!
//! The flow maps the `ignore-rules` of a `sherif` block in `package.json` to the lints `vis lint` knows, turns the other
//! settings of the block into warnings and manual steps, names the hooks and CI files that still run `sherif`, and removes
//! the `sherif` block, the `sherif` dependency and every script that runs it from `package.json`. The only effects are a
//! `.bak` of `package.json` (without the `.bak` line in the summary, because the handler does not give it the report) and the
//! rewrite of `package.json` in place: unlike the other flows this one writes with `node:fs`, so the file keeps its inode, its
//! mode and its hard links. See [`super::tool`] for the steps and the reasons a run goes to Node; the ones of this flow are:
//!
//! - a rule in `ignore-rules` that names a member of `Object.prototype`, which the lookup table would resolve to an
//!   inherited member;
//! - a hook that exists and is not a readable file, a CI file that exists and is not a readable file, a `.github/workflows`
//!   entry that is a directory or is not UTF-8 text by name (Node reads each and, in the workflows directory, stops quietly
//!   at the first failure, so the files after it are never scanned).
//!
//! A hook or a CI file is only tested for the word, so a link is followed and any bytes are fine. A script that mentions the
//! tool is removed, not rewritten, so a script with text that is not ASCII is no reason to hand over.

use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::js::PROTOTYPE_NAMES;
use crate::json::{self, Json};

use super::tool::{
    self, accessible, document, indent_for, mentions, read_manifest, truthy, Context, Counter, Declined, Plan, HOOKS,
};

const MIGRATION: &str = "sherif";

/// `RULE_MAP`: the `vis lint` name of each sherif rule, `None` for the rule that has none.
const RULE_MAP: [(&str, Option<&str>); 10] = [
    ("empty-dependencies", Some("empty-deps")),
    ("multiple-dependency-versions", Some("workspace-versions")),
    ("non-existant-packages", Some("dead-workspace-patterns")),
    ("packages-without-package-json", Some("missing-package-json")),
    ("root-package-dependencies", Some("root-deps")),
    ("root-package-manager-field", Some("root-package-manager")),
    ("root-package-private-field", Some("root-private")),
    ("types-in-dependencies", Some("types-in-deps")),
    ("unordered-dependencies", None),
    ("unsync-similar-dependencies", Some("similar-deps")),
];

/// `CI_PATH_CANDIDATES` after the workflows directory.
const CI_FILES: [&str; 4] = [".gitlab-ci.yml", ".circleci/config.yml", ".woodpecker.yml", ".drone.yml"];

const WORKFLOWS: &str = ".github/workflows";

/// Answers `vis migrate sherif` natively or hands the whole invocation to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    tool::run(MIGRATION, "\u{2500}\u{2500} Migrating sherif \u{2500}\u{2500}", flow, args, raw_args)
}

/// The `vis lint` names the user wants disabled, in the order of `ignore-rules`.
struct Translated {
    vis_disabled: Vec<&'static str>,
}

/// The entries of the `sherif` block when it is an object; a block of another kind has none of the keys.
fn block_entries(doc: &Json) -> &[(String, Json)] {
    match doc.get("sherif") {
        Some(Json::Object(entries)) => entries,
        _ => &[],
    }
}

fn setting<'a>(entries: &'a [(String, Json)], key: &str) -> Option<&'a Json> {
    entries.iter().find(|(name, _)| name == key).map(|(_, value)| value)
}

/// `translateIgnoreRules`.
fn translate(entries: &[(String, Json)], plan: &mut Plan) -> Result<Translated, Declined> {
    let mut translated = Translated { vis_disabled: Vec::new() };

    let Some(Json::Array(rules)) = setting(entries, "ignore-rules") else { return Ok(translated) };

    for rule in rules {
        let Json::Str(rule) = rule else { continue };

        if rule.is_empty() {
            continue;
        }

        if PROTOTYPE_NAMES.contains(&rule.as_str()) {
            return Err("an ignore-rules entry that names a member of Object.prototype");
        }

        match RULE_MAP.iter().find(|(name, _)| name == rule) {
            Some((_, Some(mapped))) => translated.vis_disabled.push(mapped),
            Some((_, None)) => plan.warning(
                "sherif rule `unordered-dependencies` has no `vis lint` equivalent \u{2014} vis covers ordering via `vis sort-package-json` (separate command). No migration needed; skip running it if you don't want it.",
            ),
            None => plan.warning(format!("sherif rule `{rule}` is unknown to vis migrate \u{2014} skipped.")),
        }
    }

    Ok(translated)
}

/// `buildPositiveLintCommand`.
fn positive_lint_command(vis_disabled: &[&str]) -> String {
    let enabled: Vec<String> = RULE_MAP
        .iter()
        .filter_map(|(_, mapped)| *mapped)
        .filter(|lint| !vis_disabled.contains(lint))
        .map(|lint| format!("--{lint}"))
        .collect();

    if enabled.is_empty() {
        "vis lint".to_owned()
    } else {
        format!("vis lint {}", enabled.join(" "))
    }
}

/// The scripts of `doc` when it has an object of them; a truthy value that is no object is a hand-off.
fn scripts_of(doc: &Json) -> Result<Option<&[(String, Json)]>, Declined> {
    match doc.get("scripts") {
        Some(Json::Object(entries)) => Ok(Some(entries)),
        Some(other) if truthy(other) => Err("a package.json whose scripts are not an object"),
        _ => Ok(None),
    }
}

/// `pkg.<bucket>?.["sherif"]` is truthy: a bucket that is no object has no such key.
fn bucket_has_sherif(doc: &Json, bucket: &str) -> bool {
    doc.get(bucket).and_then(|bucket| bucket.get("sherif")).is_some_and(truthy)
}

/// `detectSherifInstallation`.
fn installed(doc: &Json) -> Result<bool, Declined> {
    if bucket_has_sherif(doc, "devDependencies") || bucket_has_sherif(doc, "dependencies") {
        return Ok(true);
    }

    Ok(scripts_of(doc)?.is_some_and(|scripts| {
        scripts.iter().any(|(_, value)| matches!(value, Json::Str(text) if mentions(text.as_bytes(), "sherif")))
    }))
}

/// The bytes of a file that is only tested for the word: a link is followed, and anything but a file is a hand-off.
fn read_to_test(path: &Path) -> Result<Vec<u8>, Declined> {
    if !fs::metadata(path).map_err(|_| "a file that cannot be inspected")?.is_file() {
        return Err("a hook or CI file that is not a file");
    }

    fs::read(path).map_err(|_| "a hook or CI file that cannot be read")
}

/// `detectHookReferences`: the hooks that run the tool, as manual steps. Returns how many there are.
fn detect_hook_references(context: &Context, plan: &mut Plan) -> Result<usize, Declined> {
    let mut hits = 0;

    for relative in HOOKS {
        let path = context.root.join(relative);

        if accessible(&path)? && mentions(&read_to_test(&path)?, "sherif") {
            hits += 1;
            plan.manual_step(format!("Update {relative} \u{2014} replace `sherif` invocation with `vis lint`."));
        }
    }

    Ok(hits)
}

/// `scanFile` of `detectCiReferences`.
fn scan_ci_file(context: &Context, plan: &mut Plan, relative: &str) -> Result<usize, Declined> {
    let path = context.root.join(relative);

    if accessible(&path)? && mentions(&read_to_test(&path)?, "sherif") {
        plan.manual_step(format!("Update {relative} \u{2014} replace `sherif` invocation with `vis lint`."));

        return Ok(1);
    }

    Ok(0)
}

/// `detectCiReferences`: the workflows (in the order `readdirSync` lists them, which is byte order), then the single files.
fn detect_ci_references(context: &Context, plan: &mut Plan) -> Result<usize, Declined> {
    let mut hits = 0;

    if accessible(&context.root.join(WORKFLOWS))? {
        // Anything that makes `readdirSync` throw is skipped by the handler: the path is no directory, or unreadable.
        if let Ok(listing) = fs::read_dir(context.root.join(WORKFLOWS)) {
            let mut names: Vec<OsString> = Vec::new();

            for entry in listing {
                let name = entry.map_err(|_| "a workflows directory that cannot be listed")?.file_name();

                if name.as_bytes().ends_with(b".yml") || name.as_bytes().ends_with(b".yaml") {
                    names.push(name);
                }
            }

            names.sort_unstable_by(|left, right| left.as_bytes().cmp(right.as_bytes()));

            for name in names {
                let name = name.into_string().map_err(|_| "a workflow whose name is not UTF-8")?;

                hits += scan_ci_file(context, plan, &format!("{WORKFLOWS}/{name}"))?;
            }
        }
    }

    for relative in CI_FILES {
        hits += scan_ci_file(context, plan, relative)?;
    }

    Ok(hits)
}

/// `JSON.stringify(item)` of each element, joined as the messages show them.
fn listed(items: &[Json]) -> String {
    items.iter().map(|item| json::stringify(item, "")).collect::<Vec<_>>().join(", ")
}

/// `applyMigration`: the settings that move to manual steps and warnings, the references that stay, and the removal.
fn apply_migration(context: &Context, plan: &mut Plan, doc: Json, text: &str) -> Result<(), Declined> {
    let entries = block_entries(&doc).to_vec();
    let translated = translate(&entries, plan)?;

    if !translated.vis_disabled.is_empty() {
        let command = positive_lint_command(&translated.vis_disabled);
        let names = translated
            .vis_disabled
            .iter()
            .map(|name| json::stringify(&Json::Str((*name).to_owned()), ""))
            .collect::<Vec<_>>();

        plan.manual_step(format!(
            "sherif's `ignore-rules` was set to [{}] (vis names). vis has no global rule-disable; replace any `sherif` script with the explicit positive list: `{command}`.",
            names.join(", ")
        ));
    }

    if let Some(Json::Array(dependencies)) = setting(&entries, "ignore-dependencies") {
        if !dependencies.is_empty() {
            plan.manual_step(format!(
                "sherif's `ignore-dependencies` was set to [{}]. Mirror this in vis.config.ts under `policy.workspaceVersions.ignore`, `policy.customTypes.ignore`, `policy.typesInDeps.ignore` (and `policy.redefineRoot.ignore`) for the lints where it applies.",
                listed(dependencies)
            ));
        }
    }

    if let Some(Json::Array(packages)) = setting(&entries, "ignore-packages") {
        if !packages.is_empty() {
            plan.warning(format!(
                "sherif's `ignore-packages` was set to [{}] \u{2014} vis has no global package-skip yet (only per-rule scoping via policy.bannedDeps.{{packages,paths}}). Tracked alongside the dep filter work.",
                listed(packages)
            ));
            plan.manual_step("Re-evaluate sherif `ignore-packages` \u{2014} vis has no equivalent global filter yet.");
        }
    }

    if let Some(Json::Array(paths)) = setting(&entries, "ignore-paths") {
        if !paths.is_empty() {
            plan.warning(format!(
                "sherif's `ignore-paths` was set to [{}] \u{2014} vis has no global path-skip yet.",
                listed(paths)
            ));
            plan.manual_step("Re-evaluate sherif `ignore-paths` \u{2014} vis has no equivalent global filter yet.");
        }
    }

    let hooks = detect_hook_references(context, plan)?;

    if hooks > 0 {
        plan.warn(&format!("Found sherif reference in {hooks} hook file(s) \u{2014} see manualSteps for details."));
    }

    let files = detect_ci_references(context, plan)?;

    if files > 0 {
        plan.warn(&format!("Found sherif reference in {files} CI file(s) \u{2014} see manualSteps for details."));
    }

    remove_from_package_json(context, plan, doc, text)
}

/// `removeSherifFromPackageJson`, and the lines and counts that follow it.
fn remove_from_package_json(context: &Context, plan: &mut Plan, mut doc: Json, text: &str) -> Result<(), Declined> {
    let Json::Object(top) = &mut doc else { return Ok(()) };
    let mut modified = false;
    let mut config_removed = false;
    let mut dependency_removed = false;
    let mut removed_scripts: Vec<(String, String)> = Vec::new();

    if let Some(index) = top.iter().position(|(name, value)| name == "sherif" && truthy(value)) {
        top.remove(index);
        modified = true;
        config_removed = true;
    }

    for bucket in ["dependencies", "devDependencies"] {
        if let Some((_, Json::Object(entries))) = top.iter_mut().find(|(name, _)| name == bucket) {
            if let Some(index) = entries.iter().position(|(name, value)| name == "sherif" && truthy(value)) {
                entries.remove(index);
                modified = true;
                dependency_removed = true;
            }
        }
    }

    if let Some(index) = top.iter().position(|(name, _)| name == "scripts") {
        match &mut top[index].1 {
            Json::Object(scripts) => {
                let (removed, kept): (Vec<_>, Vec<_>) = std::mem::take(scripts)
                    .into_iter()
                    .partition(|(_, value)| matches!(value, Json::Str(text) if mentions(text.as_bytes(), "sherif")));

                for (name, value) in &removed {
                    if let Json::Str(value) = value {
                        removed_scripts.push((name.clone(), value.clone()));
                    }
                }

                if removed.is_empty() {
                    *scripts = kept;
                } else if kept.is_empty() {
                    top.remove(index);
                    modified = true;
                } else {
                    *scripts = kept;
                    modified = true;
                }
            }
            value if truthy(value) => return Err("a package.json whose scripts are not an object"),
            _ => {}
        }
    }

    if modified {
        let indent = indent_for(&context.root.join("package.json"), Some(text), context.use_editorconfig)?;
        let path = context.root.join("package.json");

        plan.backup(&path, false)?;
        plan.overwrite(path, document(&doc, &indent));
    }

    if config_removed {
        plan.info("Removed `sherif` block from package.json");
        plan.bump(MIGRATION, Counter::RemovedConfig, 1);
    }

    if dependency_removed {
        plan.bump(MIGRATION, Counter::RemovedPackage, 1);
    }

    if !removed_scripts.is_empty() {
        plan.bump(MIGRATION, Counter::RewrittenScript, removed_scripts.len());

        for (name, value) in &removed_scripts {
            plan.manual_step(format!(
                "Recreate script `{name}` (removed; was `{value}`). Replace `sherif` with `vis lint` (sherif's lint surface \u{2248} `vis lint`)."
            ));
        }

        plan.info(&format!(
            "Removed {} script(s) referencing `sherif`. Replace with `vis lint`.",
            removed_scripts.len()
        ));
    }

    Ok(())
}

/// `migrateSherif`.
fn flow(context: &Context, plan: &mut Plan) -> Result<(), Declined> {
    let manifest = read_manifest(&context.root)?;
    let (has_config, has_install) = match &manifest {
        Some(manifest) => (manifest.doc.get("sherif").is_some_and(truthy), installed(&manifest.doc)?),
        None => (false, false),
    };

    let Some(manifest) = manifest.filter(|_| has_config || has_install) else {
        plan.info("No sherif configuration or installation found \u{2014} nothing to migrate.");

        return Ok(());
    };

    if !context.dry_run {
        return apply_migration(context, plan, manifest.doc, &manifest.text);
    }

    let translated = translate(block_entries(&manifest.doc), plan)?;

    detect_hook_references(context, plan)?;
    detect_ci_references(context, plan)?;

    if has_config {
        plan.info("[dry-run] Would remove `sherif` block from package.json");
    }

    if has_install {
        plan.info("[dry-run] Would strip `sherif` from devDependencies/scripts");
    }

    if !translated.vis_disabled.is_empty() {
        plan.info(&format!(
            "[dry-run] Suggested replacement script: {}",
            positive_lint_command(&translated.vis_disabled)
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {

    use super::super::tool::{plan_flow, test_workspace};
    use super::*;

    #[test]
    fn package_json_is_backed_up_then_rewritten_in_place() {
        let root = test_workspace(
            "sherif-order",
            &[("package.json", "{\"sherif\":{},\"scripts\":{\"lint\":\"sherif\",\"build\":\"tsc\"}}\n")],
        );

        assert_eq!(
            plan_flow(flow, &root, false).unwrap().effect_kinds(),
            ["backup package.json", "overwrite package.json"]
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_dry_run_plans_no_effect_and_a_run_with_nothing_to_do_plans_none_either() {
        let root = test_workspace(
            "sherif-dry",
            &[("package.json", "{\"sherif\":{\"ignore-rules\":[\"empty-dependencies\"]}}")],
        );

        assert!(plan_flow(flow, &root, true).unwrap().effects.is_empty());

        let quiet = test_workspace("sherif-quiet", &[("package.json", "{\"scripts\":{\"build\":\"tsc\"}}")]);

        assert!(plan_flow(flow, &quiet, false).unwrap().effects.is_empty());

        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(quiet).unwrap();
    }

    #[test]
    fn the_rules_a_block_ignores_become_the_positive_list_without_them() {
        assert_eq!(
            positive_lint_command(&["empty-deps", "root-private"]),
            "vis lint --workspace-versions --dead-workspace-patterns --missing-package-json --root-deps --root-package-manager --types-in-deps --similar-deps"
        );
        assert_eq!(
            positive_lint_command(&[]),
            "vis lint --empty-deps --workspace-versions --dead-workspace-patterns --missing-package-json --root-deps --root-package-manager --root-private --types-in-deps --similar-deps"
        );
        assert_eq!(
            positive_lint_command(&[
                "empty-deps",
                "workspace-versions",
                "dead-workspace-patterns",
                "missing-package-json",
                "root-deps",
                "root-package-manager",
                "root-private",
                "types-in-deps",
                "similar-deps"
            ]),
            "vis lint"
        );
    }

    #[test]
    fn a_rule_that_names_a_prototype_member_is_handed_over() {
        let mut plan = Plan::default();

        for rule in ["constructor", "__proto__", "toString", "hasOwnProperty"] {
            let block = json::parse(&format!("{{\"ignore-rules\":[\"{rule}\"]}}")).unwrap();
            let Json::Object(entries) = block else { unreachable!() };

            assert!(translate(&entries, &mut plan).is_err(), "{rule}");
        }
    }

    #[test]
    fn rules_that_are_not_text_or_are_empty_are_skipped_and_unknown_ones_warn() {
        let mut plan = Plan::default();
        let Json::Object(entries) =
            json::parse(r#"{"ignore-rules":[1,"",null,"nope","empty-dependencies","empty-dependencies"]}"#).unwrap()
        else {
            unreachable!()
        };
        let translated = translate(&entries, &mut plan).unwrap();

        assert_eq!(translated.vis_disabled, ["empty-deps", "empty-deps"]);
    }
}
