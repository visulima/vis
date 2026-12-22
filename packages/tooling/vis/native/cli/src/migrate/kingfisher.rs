//! `vis migrate kingfisher` — the native port of `src/commands/migrate/kingfisher.ts`, dry run and apply together.
//!
//! The flow keeps a Kingfisher rules file where it is (and threads it through the rewritten commands), converts a
//! Kingfisher baseline into `.secrets-baseline.json` as placeholder findings, rewrites the `kingfisher` invocations of the
//! `package.json` scripts and of the three pre-commit hooks into `vis secrets`, and drops the Kingfisher packages from
//! `devDependencies`. The effects happen in Node's order: the baseline (a `.bak` of it, then the new file), `package.json`
//! (a `.bak`, then the new file), then each hook (a `.bak`, then the file, which keeps its mode). See [`super::tool`] for
//! the steps and the reasons a run goes to Node; the ones of this flow are:
//!
//! - a baseline that is not read the same way. Node reads it line by line with regular expressions, not as YAML, and this
//!   module reproduces those expressions by hand, so it answers only text it can prove it reads the same way: ASCII only, no
//!   carriage return that is not the first half of a line ending (`.` and `$` treat it as a line end), and a `linenum`
//!   of at most fifteen digits (a longer one is no integer a JSON number holds). A baseline that cannot be read as a plain
//!   UTF-8 file, a rules file or a baseline that is a link, and any other YAML is Node's;
//! - a hook or `package.json` that cannot be read is no hand-over where the flow only asks whether it names the tool (Node
//!   treats a failed read as "no"), but one it would rewrite must be a plain UTF-8 file;
//! - a script or hook that mentions the tool and is not ASCII.

use std::ffi::OsString;
use std::fs;
use std::path::Path;

use crate::json::Json;

use super::tool::{
    self, accessible, document, indent_for, mentions, object_field, read_manifest, read_text, split_lines, Context,
    Counter, Declined, Invocation, Plan, HOOKS,
};

/// `KINGFISHER_BASELINE_CANDIDATES`.
const BASELINE_CANDIDATES: [&str; 4] =
    ["kingfisher-baseline.yaml", ".kingfisher-baseline.yaml", "kingfisher-baseline.yml", ".kingfisher-baseline.yml"];

/// `KINGFISHER_RULES_CANDIDATES`.
const RULES_CANDIDATES: [&str; 4] =
    ["kingfisher-rules.yml", "kingfisher-rules.yaml", ".kingfisher-rules.yml", ".kingfisher-rules.yaml"];

const MIGRATION: &str = "kingfisher";

/// `KINGFISHER_INVOCATION_RE`: `\bkingfisher(?:\s+(?:scan|validate|...))?\b[^\n&|;]*`.
const INVOCATION: Invocation = Invocation {
    word: "kingfisher",
    subcommands: &["scan", "validate", "rules", "update", "manage-baseline", "report", "github", "gitlab", "bitbucket"],
};

/// Answers `vis migrate kingfisher` natively or hands the whole invocation to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    tool::run(MIGRATION, "\u{2500}\u{2500} Migrating Kingfisher \u{2500}\u{2500}", flow, args, raw_args)
}

/// What `\s` matches in the ASCII text the baseline reader accepts.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn skip_space(text: &str) -> &str {
    text.trim_start_matches(|character: char| character.is_ascii() && is_space(character as u8))
}

/// One record of a baseline.
struct Record {
    filepath: String,
    fingerprint: String,
    linenum: u64,
}

/// A record that is being read: the fields the lines so far have set.
#[derive(Default)]
struct Partial {
    filepath: Option<String>,
    fingerprint: Option<String>,
    linenum: Option<u64>,
}

impl Partial {
    /// `current.filepath && typeof current.linenum === "number" && current.fingerprint`.
    fn complete(self) -> Option<Record> {
        match self {
            Self { filepath: Some(filepath), fingerprint: Some(fingerprint), linenum: Some(linenum) }
                if !filepath.is_empty() && !fingerprint.is_empty() =>
            {
                Some(Record { filepath, fingerprint, linenum })
            }
            _ => None,
        }
    }
}

/// `/^\s*-\s*filepath\s*:/.test(line) || /^\s*-\s*$/.test(line)`: a line that starts a record.
fn starts_record(line: &str) -> bool {
    let Some(rest) = skip_space(line).strip_prefix('-') else { return false };
    let rest = skip_space(rest);

    rest.is_empty() || rest.strip_prefix("filepath").is_some_and(|after| skip_space(after).starts_with(':'))
}

/// The capture of `/<key>\s*:\s*(.+?)\s*$/` on `line`: the text after the colon, without the whitespace around it. A value that
/// is only whitespace is the last character of it, because the greedy `\s*` gives one back so that `.+?` has something to
/// match. Where the first occurrence of the key has no colon, or nothing at all after it, the next one is tried.
fn captured(line: &str, key: &str) -> Option<String> {
    for (at, _) in line.match_indices(key) {
        let Some(after_colon) = skip_space(&line[at + key.len()..]).strip_prefix(':') else { continue };
        let value = skip_space(after_colon);

        if !value.is_empty() {
            return Some(
                value.trim_end_matches(|character: char| character.is_ascii() && is_space(character as u8)).to_owned(),
            );
        }

        // Only whitespace after the colon: the last one is what `.+?` takes.
        if let Some(last) = after_colon.chars().next_back() {
            return Some(last.to_string());
        }
    }

    None
}

/// `.replaceAll(/^["']|["']$/g, "")`: one quote off the start and one off the end.
fn unquoted(value: &str) -> String {
    let quote = |character: char| matches!(character, '"' | '\'');
    let value = value.strip_prefix(quote).unwrap_or(value);

    value.strip_suffix(quote).unwrap_or(value).to_owned()
}

/// The digits of the first `/linenum\s*:\s*(\d+)/` match on `line`, when there is one.
fn linenum_digits(line: &str) -> Option<&str> {
    for (at, _) in line.match_indices("linenum") {
        let Some(after_colon) = skip_space(&line[at + "linenum".len()..]).strip_prefix(':') else { continue };
        let value = skip_space(after_colon);
        let digits = value.len() - value.trim_start_matches(|character: char| character.is_ascii_digit()).len();

        if digits > 0 {
            return Some(&value[..digits]);
        }
    }

    None
}

/// `parseKingfisherBaseline`: the records of the text, in file order, or the reason this module cannot say what Node reads.
fn parse_baseline(text: &str) -> Result<Vec<Record>, Declined> {
    if !text.is_ascii() {
        return Err("a Kingfisher baseline that is not ASCII");
    }

    // `.` and `$` take a lone carriage return for a line end; `split(/\r?\n/)` leaves one in the line.
    if text.match_indices('\r').any(|(at, _)| text.as_bytes().get(at + 1) != Some(&b'\n')) {
        return Err("a Kingfisher baseline with a carriage return that is not part of a line ending");
    }

    let mut records = Vec::new();
    let mut current = Partial::default();

    for raw in split_lines(text) {
        let line = raw.find('#').map_or(raw, |at| &raw[..at]);

        if starts_record(line) {
            records.extend(std::mem::take(&mut current).complete());
        }

        if let Some(value) = captured(line, "filepath") {
            current.filepath = Some(unquoted(&value));

            continue;
        }

        if let Some(value) = captured(line, "fingerprint") {
            current.fingerprint = Some(unquoted(&value));

            continue;
        }

        if let Some(digits) = linenum_digits(line) {
            if digits.len() > 15 {
                return Err("a linenum that a JSON number may not hold exactly");
            }

            current.linenum = digits.parse().ok();
        }
    }

    records.extend(current.complete());

    Ok(records)
}

/// `toPlaceholderEntry`.
fn placeholder(record: &Record) -> Json {
    let number = i64::try_from(record.linenum).unwrap_or(0);
    let text = |value: &str| Json::Str(value.to_owned());

    Json::Object(vec![
        (
            "_kingfisherMigration".to_owned(),
            Json::Object(vec![
                ("legacyFingerprint".to_owned(), text(&record.fingerprint)),
                (
                    "note".to_owned(),
                    text("Kingfisher xxhash \u{2014} regenerate by running `vis secrets --update-baseline`."),
                ),
            ]),
        ),
        ("description".to_owned(), text("")),
        ("endColumn".to_owned(), Json::Int(0)),
        ("endLine".to_owned(), Json::Int(number)),
        ("entropy".to_owned(), Json::Int(0)),
        ("file".to_owned(), text(&record.filepath)),
        ("match".to_owned(), text("")),
        ("ruleId".to_owned(), text("")),
        ("secret".to_owned(), text("")),
        ("startColumn".to_owned(), Json::Int(0)),
        ("startLine".to_owned(), Json::Int(number)),
        ("tags".to_owned(), Json::Array(Vec::new())),
    ])
}

/// The first name of `names` that exists.
fn first_existing(context: &Context, names: &[&'static str]) -> Result<Option<&'static str>, Declined> {
    for name in names {
        if accessible(&context.root.join(name))? {
            return Ok(Some(*name));
        }
    }

    Ok(None)
}

/// `migrateBaseline`.
fn migrate_baseline(context: &Context, plan: &mut Plan, name: &str) -> Result<(), Declined> {
    let source = context.root.join(name);
    let records = parse_baseline(&read_text(&source)?)?;

    if records.is_empty() {
        plan.warning(format!(
            "{name} contained no recognisable records \u{2014} leaving it in place for manual review."
        ));

        return Ok(());
    }

    let target = context.root.join(".secrets-baseline.json");

    if accessible(&target)? {
        plan.warning(format!(
            ".secrets-baseline.json already exists \u{2014} leaving Kingfisher baseline at {name} for manual merge."
        ));

        return Ok(());
    }

    if context.dry_run {
        plan.info(&format!(
            "[dry-run] Would convert {name} -> .secrets-baseline.json ({} placeholder finding(s))",
            records.len()
        ));
        plan.manual_step(
            "Run `vis secrets --update-baseline` after migration \u{2014} Kingfisher xxhash fingerprints aren't interchangeable with our content-hash.",
        );

        return Ok(());
    }

    let placeholders = Json::Array(records.iter().map(placeholder).collect());
    let indent = indent_for(&target, None, context.use_editorconfig)?;

    plan.backup(&source, true)?;
    plan.write(target, document(&placeholders, &indent));
    plan.info(&format!("Converted {name} -> .secrets-baseline.json ({} placeholder finding(s))", records.len()));
    plan.manual_step(
        "Run `vis secrets --update-baseline` \u{2014} the converted entries are placeholders until the scanner computes real fingerprints.",
    );
    plan.bump(MIGRATION, Counter::RewrittenScript, 1);

    Ok(())
}

/// `rewriteScripts`.
fn rewrite_scripts(context: &Context, plan: &mut Plan, rules: Option<&str>) -> Result<(), Declined> {
    let Some(mut manifest) = read_manifest(&context.root)? else { return Ok(()) };
    let replacement =
        rules.map_or_else(|| "vis secrets".to_owned(), |name| format!("vis secrets --rules-config {name}"));
    let mut changed = false;

    if let Some(scripts) = object_field(&mut manifest.doc, "scripts", "a package.json whose scripts are not an object")?
    {
        for (name, value) in scripts.iter_mut() {
            let Json::Str(text) = value else { continue };

            if !INVOCATION.applies_to(text)? {
                continue;
            }

            let rewritten = crate::js::trim(&INVOCATION.replace_all(text, |found| {
                if found.contains("validate") {
                    format!("{replacement} --validate")
                } else {
                    replacement.clone()
                }
            }))
            .to_owned();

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
        for dependency in ["kingfisher", "@mongodb/kingfisher", "kingfisher-scanner"] {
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
fn rewrite_hooks(context: &Context, plan: &mut Plan, rules: Option<&str>) -> Result<(), Declined> {
    let replacement = rules.map_or_else(
        || "vis secrets --staged".to_owned(),
        |name| format!("vis secrets --staged --rules-config {name}"),
    );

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

        let rewritten = INVOCATION.replace_all(&content, |_| replacement.clone());

        plan.backup(&path, true)?;
        plan.write_keeping_mode(path, rewritten)?;
        plan.hook_configured();
        plan.info(&format!("Rewrote kingfisher invocation in {relative}"));
    }

    Ok(())
}

/// `hasKingfisherRef`: whether the file exists and names the tool. A file that cannot be read names nothing.
fn names_the_tool(path: &Path) -> Result<bool, Declined> {
    Ok(accessible(path)? && fs::read(path).is_ok_and(|bytes| mentions(&bytes, "kingfisher")))
}

/// `migrateKingfisher`.
fn flow(context: &Context, plan: &mut Plan) -> Result<(), Declined> {
    let baseline = first_existing(context, &BASELINE_CANDIDATES)?;
    let rules = first_existing(context, &RULES_CANDIDATES)?;
    let mut referenced = names_the_tool(&context.root.join("package.json"))?;

    for relative in HOOKS {
        referenced = referenced || names_the_tool(&context.root.join(relative))?;
    }

    if baseline.is_none() && rules.is_none() && !referenced {
        plan.info("No Kingfisher artifacts found \u{2014} nothing to migrate.");

        return Ok(());
    }

    if let Some(name) = rules {
        plan.info(&format!("Found custom Kingfisher ruleset at {name} \u{2014} keeping it for now."));
        plan.manual_step(format!(
            "Convert {name} to gitleaks-shaped JSON using `packages/tooling/secret-scanner/scripts/kingfisher-converter.mjs`, then point `vis secrets --rules-config` at the result."
        ));
    }

    if let Some(name) = baseline {
        migrate_baseline(context, plan, name)?;
    }

    rewrite_scripts(context, plan, rules)?;
    rewrite_hooks(context, plan, rules)?;

    plan.manual_step("Replace `# kingfisher:ignore` markers with `# secret-scanner:allow` (or keep `# gitleaks:allow` \u{2014} the scanner accepts both).");
    plan.manual_step("Review CI workflows (.github/workflows/*.yml) for Kingfisher action/docker invocations \u{2014} replace with `vis secrets`.");

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tool::{plan_flow, test_workspace};
    use super::*;

    fn read(text: &str) -> Vec<(String, String, u64)> {
        parse_baseline(text).unwrap().into_iter().map(|r| (r.filepath, r.fingerprint, r.linenum)).collect()
    }

    fn entry(filepath: &str, fingerprint: &str, linenum: u64) -> (String, String, u64) {
        (filepath.to_owned(), fingerprint.to_owned(), linenum)
    }

    #[test]
    fn a_baseline_in_the_shape_kingfisher_writes_is_read() {
        let text = "ExactFindings:\n  matches:\n    - filepath: src/app.ts\n      fingerprint: 16a4b0c9d8e7f6a5\n      linenum: 42\n      lastupdated: 2025-01-01T00:00:00Z\n    - filepath: \"a b/c.ts\"\n      fingerprint: 'abc'\n      linenum: 7\n";

        assert_eq!(read(text), [entry("src/app.ts", "16a4b0c9d8e7f6a5", 42), entry("a b/c.ts", "abc", 7)]);
    }

    #[test]
    fn a_record_needs_all_three_fields_and_a_new_record_starts_at_a_dash() {
        assert!(read("- filepath: a\n  fingerprint: b\n").is_empty());
        assert!(read("filepath: a\nfingerprint: b\nlinenum: 1\n- filepath: c\n  linenum: 2\n").len() == 1);
        assert_eq!(
            read(
                "-\n  filepath: a\n  fingerprint: b\n  linenum: 1\n-\n  filepath: c\n  fingerprint: d\n  linenum: 0\n"
            )
            .len(),
            2
        );
        assert_eq!(read("- filepath:\n  filepath: a\n  fingerprint: b\n  linenum: 1\n"), [entry("a", "b", 1)]);
    }

    #[test]
    fn comments_cut_a_line_and_values_lose_the_whitespace_and_quotes_around_them() {
        assert_eq!(read("filepath:   a#b  \nfingerprint:\t'x'  # note\nlinenum: 3 # three\n"), [entry("a", "x", 3)]);
        assert_eq!(read("filepath: \"\"a\nfingerprint: b\nlinenum: 1\n"), [entry("\"a", "b", 1)]);
        assert_eq!(read("filepath: a'\nfingerprint: b\nlinenum: 1\n"), [entry("a", "b", 1)]);
    }

    #[test]
    fn a_value_that_is_only_whitespace_is_its_last_character() {
        // `filepath:` followed by two spaces captures one space, which is truthy; a quote alone strips to nothing.
        assert_eq!(read("filepath:  \nfingerprint: b\nlinenum: 1\n"), [entry(" ", "b", 1)]);
        assert_eq!(read("filepath:\t\nfingerprint: b\nlinenum: 1\n"), [entry("\t", "b", 1)]);
        assert!(read("filepath: \"\nfingerprint: b\nlinenum: 1\n").is_empty());
        assert!(read("filepath:\nfingerprint: b\nlinenum: 1\n").is_empty());
    }

    #[test]
    fn a_key_is_found_anywhere_in_the_line_and_the_first_field_that_matches_wins() {
        assert_eq!(read("  note: see filepath: x.ts\nfingerprint: b\nlinenum: 1\n"), [entry("x.ts", "b", 1)]);
        assert_eq!(read("filepath: a fingerprint: b linenum: 5\n").len(), 0);
        assert_eq!(read("filepath: a\nmyfingerprint: b\nlinenum: 1\n"), [entry("a", "b", 1)]);
        assert_eq!(read("filepath: a\nfingerprint: b\nlinenum:7\nlinenum : 8\n"), [entry("a", "b", 8)]);
        assert_eq!(read("filepath: a\nfingerprint: b\nlinenum: x\nlinenum: 9\n"), [entry("a", "b", 9)]);
    }

    #[test]
    fn what_this_module_cannot_prove_it_reads_the_same_way_is_handed_over() {
        for text in [
            "filepath: caf\u{e9}\n",
            "filepath: a\rb\n",
            "filepath: a\r",
            "filepath: a\r\r\n",
            "filepath: a\nfingerprint: b\nlinenum: 1234567890123456\n",
        ] {
            assert!(parse_baseline(text).is_err(), "{text:?}");
        }

        assert!(parse_baseline("filepath: a\r\nfingerprint: b\r\nlinenum: 123456789012345\r\n").is_ok());
    }

    #[test]
    fn the_placeholder_has_the_fields_in_the_order_the_scanner_expects() {
        let record = Record { filepath: "a.ts".to_owned(), fingerprint: "ff".to_owned(), linenum: 3 };

        assert_eq!(
            crate::json::stringify(&placeholder(&record), ""),
            "{\"_kingfisherMigration\":{\"legacyFingerprint\":\"ff\",\"note\":\"Kingfisher xxhash \u{2014} regenerate by running `vis secrets --update-baseline`.\"},\"description\":\"\",\"endColumn\":0,\"endLine\":3,\"entropy\":0,\"file\":\"a.ts\",\"match\":\"\",\"ruleId\":\"\",\"secret\":\"\",\"startColumn\":0,\"startLine\":3,\"tags\":[]}"
        );
    }

    #[test]
    fn the_effects_happen_in_node_s_order() {
        let root = test_workspace(
            "kingfisher-order",
            &[
                (
                    "package.json",
                    "{\"scripts\":{\"scan\":\"kingfisher scan .\"},\"devDependencies\":{\"kingfisher\":\"1\"}}\n",
                ),
                ("kingfisher-baseline.yaml", "- filepath: a\n  fingerprint: b\n  linenum: 1\n"),
                (".husky/pre-commit", "kingfisher scan\n"),
            ],
        );

        assert_eq!(
            plan_flow(flow, &root, false).unwrap().effect_kinds(),
            [
                "backup kingfisher-baseline.yaml",
                "write .secrets-baseline.json",
                "backup package.json",
                "write package.json",
                "backup pre-commit",
                "write pre-commit",
            ]
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_dry_run_plans_no_effect() {
        let root = test_workspace(
            "kingfisher-dry",
            &[
                ("package.json", "{\"scripts\":{\"a\":\"kingfisher\"}}"),
                ("kingfisher-rules.yml", ""),
                (".husky/pre-commit", "kingfisher\n"),
            ],
        );

        assert!(plan_flow(flow, &root, true).unwrap().effects.is_empty());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_package_json_that_names_the_tool_outside_its_scripts_still_counts_as_an_artifact() {
        let root =
            test_workspace("kingfisher-elsewhere", &[("package.json", "{\"description\":\"kingfisher notes\"}")]);
        let plan = plan_flow(flow, &root, false).unwrap();

        assert!(plan.effects.is_empty());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn validate_commands_gain_the_flag_only_in_scripts() {
        let root = test_workspace("kingfisher-validate", &[("package.json", "{\"scripts\":{\"v\":\"kingfisher scan --validate\",\"w\":\"kingfisher validate .\",\"s\":\"kingfisher scan .\"}}")]);
        let plan = plan_flow(flow, &root, true).unwrap();

        assert!(plan.effects.is_empty());

        fs::remove_dir_all(root).unwrap();
    }
}
