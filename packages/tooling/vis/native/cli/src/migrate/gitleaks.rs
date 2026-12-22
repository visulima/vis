//! `vis migrate gitleaks` — the native port of `src/commands/migrate/gitleaks.ts`, dry run and apply together.
//!
//! The flow keeps the gitleaks config and ignore file as they are, converts a gitleaks report into `.secrets-baseline.json`,
//! rewrites the `gitleaks` invocations of the `package.json` scripts and of the three pre-commit hooks into `vis secrets`,
//! and drops the gitleaks packages from `devDependencies`. The effects happen in Node's order: the baseline (a `.bak` of
//! the report, then the new file), `package.json` (a `.bak`, then the new file), then each hook (a `.bak`, then the file,
//! which keeps the permission bits of the hook it replaces). See [`super::tool`] for the steps and the reasons a run goes
//! to Node; the ones of this flow are:
//!
//! - a gitleaks report candidate that exists and that [`crate::json`] does not read exactly as `JSON.parse` does. That hands
//!   over the whole run, not only the baseline step. A real report carries a fractional `Entropy`, which `JSON.stringify`
//!   would write back in its own way, so a report with one is Node's, and so is any `baseline.json` that is not JSON, and a
//!   report that holds a `null` entry (Node throws on it);
//! - a report candidate, a hook or a `package.json` that is not a plain UTF-8 file: a link, a directory, or bytes that are
//!   not text. A hook that exists is read whether or not it mentions the tool, so any such hook hands the run over.
//!   The gitleaks config and the ignore file are only asked about, so they may be anything that exists.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::json::{self, Json};

use super::tool::{
    self, accessible, document, indent_for, object_field, read_manifest, read_text, Context, Counter, Declined,
    Invocation, Plan, HOOKS,
};

/// `GITLEAKS_CONFIG_NAMES`.
const CONFIG_NAMES: [&str; 2] = ["gitleaks.toml", ".gitleaks.toml"];

/// `GITLEAKS_BASELINE_CANDIDATES`.
const BASELINE_CANDIDATES: [&str; 3] = ["gitleaks-report.json", ".gitleaks-report.json", "baseline.json"];

const MIGRATION: &str = "gitleaks";

/// `\bgitleaks(?:\s+(?:detect|protect))?\b[^\n&|;]*`.
const INVOCATION: Invocation = Invocation { word: "gitleaks", subcommands: &["detect", "protect"] };

/// Answers `vis migrate gitleaks` natively or hands the whole invocation to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    tool::run(MIGRATION, "\u{2500}\u{2500} Migrating gitleaks \u{2500}\u{2500}", flow, args, raw_args)
}

/// `detectGitleaksConfig`: the first config name that exists.
fn detect_config(context: &Context) -> Result<Option<&'static str>, Declined> {
    for name in CONFIG_NAMES {
        if accessible(&context.root.join(name))? {
            return Ok(Some(name));
        }
    }

    Ok(None)
}

/// A gitleaks report and where it is.
struct Baseline {
    name: &'static str,
    entries: Vec<Json>,
}

/// `detectGitleaksBaseline`: the first candidate that parses as a non-empty array whose first entry is an object with a
/// `RuleID`. Node skips a candidate it cannot parse; this one does not know whether a refused document is invalid or only
/// read differently, so it hands both over.
fn detect_baseline(context: &Context) -> Result<Option<Baseline>, Declined> {
    for name in BASELINE_CANDIDATES {
        let path = context.root.join(name);

        if !accessible(&path)? {
            continue;
        }

        let document =
            json::parse(&read_text(&path)?).ok_or("a gitleaks report that JSON.parse may read differently")?;

        if let Json::Array(entries) = document {
            if entries.first().is_some_and(|first| matches!(first, Json::Object(_)) && first.get("RuleID").is_some()) {
                return Ok(Some(Baseline { name, entries }));
            }
        }
    }

    Ok(None)
}

/// `value ?? fallback`: the field when it is present and not `null`.
fn field<'a>(finding: &'a Json, key: &str) -> Option<&'a Json> {
    finding.get(key).filter(|value| !matches!(value, Json::Null))
}

/// `convertBaseline`: the findings in the shape `vis secrets` reads. An entry that is not an object has none of the fields.
fn convert(entries: &[Json]) -> Result<Json, Declined> {
    let mut converted = Vec::new();

    for finding in entries {
        if matches!(finding, Json::Null) {
            return Err("a gitleaks report with a null entry");
        }

        let or = |key: &str, fallback: Json| field(finding, key).cloned().unwrap_or(fallback);
        let start_line = field(finding, "StartLine");
        let end_line = field(finding, "EndLine").or(start_line).cloned().unwrap_or(Json::Int(0));

        converted.push(Json::Object(vec![
            ("description".to_owned(), or("Description", Json::Str(String::new()))),
            ("endColumn".to_owned(), or("EndColumn", Json::Int(0))),
            ("endLine".to_owned(), end_line),
            ("entropy".to_owned(), or("Entropy", Json::Int(0))),
            ("file".to_owned(), or("File", Json::Str(String::new()))),
            ("match".to_owned(), or("Match", Json::Str(String::new()))),
            ("ruleId".to_owned(), or("RuleID", Json::Str(String::new()))),
            ("secret".to_owned(), or("Secret", Json::Str(String::new()))),
            ("startColumn".to_owned(), or("StartColumn", Json::Int(0))),
            ("startLine".to_owned(), start_line.cloned().unwrap_or(Json::Int(0))),
            ("tags".to_owned(), or("Tags", Json::Array(Vec::new()))),
        ]));
    }

    Ok(Json::Array(converted))
}

/// `migrateBaseline`.
fn migrate_baseline(context: &Context, plan: &mut Plan, baseline: Option<&Baseline>) -> Result<(), Declined> {
    let Some(baseline) = baseline else { return Ok(()) };
    let source = context.root.join(baseline.name);
    let target = context.root.join(".secrets-baseline.json");
    let source_text = context.printed(baseline.name);
    let target_text = context.printed(".secrets-baseline.json");

    if accessible(&target)? {
        plan.warning(format!(".secrets-baseline.json already exists \u{2014} leaving {source_text} in place"));

        return Ok(());
    }

    let converted = convert(&baseline.entries)?;
    let count = baseline.entries.len();

    if context.dry_run {
        plan.info(&format!("[dry-run] Would convert {source_text} -> {target_text} ({count} findings)"));

        return Ok(());
    }

    let indent = indent_for(&target, None, context.use_editorconfig)?;

    plan.backup(&source, true)?;
    plan.write(target, document(&converted, &indent));
    plan.info(&format!("Converted {source_text} -> {target_text} ({count} findings)"));
    plan.bump(MIGRATION, Counter::RewrittenScript, 1);

    Ok(())
}

/// `rewriteScripts`.
fn rewrite_scripts(context: &Context, plan: &mut Plan, config: Option<&str>) -> Result<(), Declined> {
    let Some(mut manifest) = read_manifest(&context.root)? else { return Ok(()) };
    let replacement =
        config.map_or_else(|| "vis secrets".to_owned(), |name| format!("vis secrets --rules-config {name}"));
    let mut changed = false;

    if let Some(scripts) = object_field(&mut manifest.doc, "scripts", "a package.json whose scripts are not an object")?
    {
        for (name, value) in scripts.iter_mut() {
            let Json::Str(text) = value else { continue };

            if !INVOCATION.applies_to(text)? {
                continue;
            }

            let rewritten = crate::js::trim(&INVOCATION.replace_all(text, |_| replacement.clone())).to_owned();

            if rewritten != *text {
                plan.info(&format!("  scripts.{name}: \"{text}\" -> \"{rewritten}\""));
                plan.bump(MIGRATION, Counter::RewrittenScript, 1);

                *value = Json::Str(rewritten);
                changed = true;
            }
        }
    }

    if let Some(dev_dependencies) =
        object_field(&mut manifest.doc, "devDependencies", "a package.json whose devDependencies are not an object")?
    {
        for dependency in ["gitleaks", "@gitleaks/cli"] {
            if let Some(index) = dev_dependencies.iter().position(|(name, _)| name == dependency) {
                dev_dependencies.remove(index);
                changed = true;
                plan.bump(MIGRATION, Counter::RemovedPackage, 1);
                plan.info(&format!("  removed devDependency: {dependency}"));
            }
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
fn rewrite_hooks(context: &Context, plan: &mut Plan, config: Option<&str>) -> Result<(), Declined> {
    let replacement = config.map_or_else(
        || "vis secrets --staged".to_owned(),
        |name| format!("vis secrets --staged --rules-config {name}"),
    );

    for relative in HOOKS {
        let path: PathBuf = context.root.join(relative);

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

        let rewritten = INVOCATION.replace_all(&content, |_| replacement.clone());

        plan.backup(&path, true)?;
        plan.write_keeping_mode(path, rewritten)?;
        plan.hook_configured();
        plan.info(&format!("Rewrote gitleaks invocation in {relative}"));
    }

    Ok(())
}

/// `migrateGitleaks`.
fn flow(context: &Context, plan: &mut Plan) -> Result<(), Declined> {
    let config = detect_config(context)?;
    let ignore = accessible(&context.root.join(".gitleaksignore"))?;
    let baseline = detect_baseline(context)?;

    if config.is_none() && !ignore && baseline.is_none() {
        plan.info("No gitleaks artifacts found \u{2014} nothing to migrate.");

        return Ok(());
    }

    if let Some(name) = config {
        plan.info(&format!("Keeping {name} as-is (compatible with vis secrets --rules-config)."));
        plan.manual_step(format!(
            "Run `vis secrets --rules-config {name}` or rename to .gitleaksignore-compatible defaults."
        ));
    }

    if ignore {
        plan.info(&format!(
            "Keeping {} as-is (vis secrets reads it directly; --no-gitleaks-ignore turns that off).",
            context.printed(".gitleaksignore")
        ));
    }

    migrate_baseline(context, plan, baseline.as_ref())?;
    rewrite_scripts(context, plan, config)?;
    rewrite_hooks(context, plan, config)?;

    plan.manual_step(
        "Review CI workflows (.github/workflows/*.yml) for gitleaks-action calls \u{2014} replace with `vis secrets`.",
    );

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::tool::{plan_flow, test_workspace};
    use super::*;

    #[test]
    fn the_effects_happen_in_node_s_order() {
        let root = test_workspace(
            "gitleaks-order",
            &[
                (
                    "package.json",
                    "{\"scripts\":{\"scan\":\"gitleaks detect\"},\"devDependencies\":{\"gitleaks\":\"1\"}}\n",
                ),
                ("baseline.json", "[{\"RuleID\":\"x\"}]"),
                (".husky/pre-commit", "gitleaks protect\n"),
                (".vis/hooks/pre-commit", "gitleaks protect\n"),
            ],
        );
        let plan = plan_flow(flow, &root, false).unwrap();

        assert_eq!(
            plan.effect_kinds(),
            [
                "backup baseline.json",
                "write .secrets-baseline.json",
                "backup package.json",
                "write package.json",
                "backup pre-commit",
                "write pre-commit",
                "backup pre-commit",
                "write pre-commit",
            ]
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_dry_run_plans_no_effect() {
        let root = test_workspace(
            "gitleaks-dry",
            &[
                ("package.json", "{\"scripts\":{\"scan\":\"gitleaks\"}}"),
                (".gitleaks.toml", ""),
                (".husky/pre-commit", "gitleaks\n"),
            ],
        );

        assert!(plan_flow(flow, &root, true).unwrap().effects.is_empty());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn what_json_stringify_would_write_differently_is_handed_over() {
        let root = test_workspace("gitleaks-fraction", &[("baseline.json", "[{\"RuleID\":\"x\",\"Entropy\":3.5}]")]);

        assert!(plan_flow(flow, &root, false).is_err());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_report_entry_that_is_null_is_handed_over() {
        let root = test_workspace("gitleaks-null", &[("baseline.json", "[{\"RuleID\":\"x\"},null]")]);

        assert!(plan_flow(flow, &root, false).is_err());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_script_that_mentions_the_tool_and_is_not_ascii_is_handed_over() {
        let root = test_workspace(
            "gitleaks-unicode",
            &[
                ("package.json", "{\"scripts\":{\"a\":\"gitleaks \\u00a0detect\",\"b\":\"caf\\u00e9\"}}"),
                (".gitleaksignore", "x"),
            ],
        );

        assert!(plan_flow(flow, &root, false).is_err());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_script_that_does_not_mention_the_tool_may_hold_any_text() {
        let root = test_workspace(
            "gitleaks-elsewhere",
            &[("package.json", "{\"scripts\":{\"b\":\"caf\\u00e9\"}}"), (".gitleaksignore", "x")],
        );

        assert!(plan_flow(flow, &root, false).unwrap().effects.is_empty());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_report_is_converted_with_defaults_for_what_it_lacks() {
        let converted =
            convert(&[json::parse("{\"RuleID\":\"r\",\"StartLine\":4,\"File\":null,\"Tags\":[\"a\"]}").unwrap()])
                .unwrap();

        assert_eq!(
            json::stringify(&converted, ""),
            "[{\"description\":\"\",\"endColumn\":0,\"endLine\":4,\"entropy\":0,\"file\":\"\",\"match\":\"\",\"ruleId\":\"r\",\"secret\":\"\",\"startColumn\":0,\"startLine\":4,\"tags\":[\"a\"]}]"
        );
    }
}
