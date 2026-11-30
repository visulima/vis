//! What `vis migrate lint-staged` and `vis migrate nano-staged` share: the two Node handlers
//! (`src/commands/migrate/lint-staged.ts`, `nano-staged.ts`) are the same code with the tool's names swapped in, so one
//! flow, parameterised by [`Staged`], answers both, the dry run and the apply together.
//!
//! The flow finds the tool's configuration (a truthy key of `package.json`, else the first of its config files), inlines a
//! JSON configuration as a `staged` block into the `vis.config.*` of the root (a new `vis.config.ts` when there is none),
//! removes the key, the dependency and every config file, and rewrites the first line of a `pre-commit` hook that runs the
//! tool into a `vis staged` line. Every write goes through `node:fs` in place, so a file keeps its inode and its mode; the
//! `.bak` of `package.json`, of the config and of a hook is taken without the report, and only the config files that are
//! removed are counted in the summary. See [`super::tool`] for the steps and the reasons common to every flow; the ones of
//! this flow are:
//!
//! - a configuration that is not a JSON object (or a JSON file the strict reader does not read: that includes a YAML
//!   `.lintstagedrc`), a `package.json` that is not an object where it is rewritten;
//! - a `vis.config.*` that is listed but is not a plain UTF-8 file, and a block whose text holds a `$`, which JavaScript's
//!   `replace` would read as a replacement pattern;
//! - a pre-commit hook that mentions the tool and holds a byte that is not ASCII (JavaScript's `\s`, `\b` and `trim`), a hook
//!   that is not a plain UTF-8 file, and the two hook directories naming one file.

use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::js::{is_js_whitespace, trim};
use crate::json::{self, Json};

use super::tool::{
    accessible, document, indent_for, read_manifest, read_text, truthy, Context, Declined, Manifest, Plan, Tally,
};

/// The names one tool of this flow goes by.
pub(super) struct Staged {
    /// The tool, as the messages and the `package.json` keys spell it.
    pub(super) name: &'static str,
    /// The config files that are JSON (or may be), which are inlined.
    pub(super) json_configs: &'static [&'static str],
    /// The config files that cannot be inlined.
    pub(super) other_configs: &'static [&'static str],
    /// The one JSON config that is JSON only when its content parses.
    pub(super) rc: &'static str,
}

/// `findVisConfigFile`: the names in the order the loader tries them.
const VIS_CONFIGS: [&str; 6] =
    ["vis.config.ts", "vis.config.mts", "vis.config.cts", "vis.config.js", "vis.config.mjs", "vis.config.cjs"];

/// The runners the stale-invocation pattern names, in its order.
const RUNNERS: [&str; 10] =
    ["pnpm", "pnpm exec", "npx", "yarn", "yarn run", "npm exec", "npm run", "bunx", "bun run", "bun x"];

/// The hook directories the flow rewrites in, in order.
const HOOK_DIRECTORIES: [&str; 2] = [".vis/hooks", ".husky"];

/// A config entry: the pattern and its command or commands.
type Config = Vec<(String, Json)>;

impl Staged {
    fn all_configs(&self) -> impl Iterator<Item = &'static str> {
        self.json_configs.iter().chain(self.other_configs).copied()
    }
}

/// `findVisConfigFile`, which lists the directory and never looks at what an entry is. A directory that cannot be listed
/// is Node's (it reads it as "no config").
fn find_vis_config(root: &Path) -> Result<Option<&'static str>, Declined> {
    let mut names: Vec<OsString> = Vec::new();

    for entry in fs::read_dir(root).map_err(|_| "a workspace root that cannot be listed")? {
        names.push(entry.map_err(|_| "a workspace root that cannot be listed")?.file_name());
    }

    Ok(VIS_CONFIGS.into_iter().find(|file| names.iter().any(|name| name.as_bytes() == file.as_bytes())))
}

/// JavaScript's `\w`.
fn is_word(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

/// `/\bstaged\s*:/.test(text)`.
fn has_staged_key(text: &str) -> bool {
    let mut from = 0;

    while let Some(found) = text[from..].find("staged") {
        let at = from + found;
        let word_before = text[..at].chars().next_back().is_some_and(is_word);

        if !word_before && text[at + "staged".len()..].trim_start_matches(is_js_whitespace).starts_with(':') {
            return true;
        }

        from = at + 1;
    }

    false
}

/// Where the match of `/(export\s+default\s+\{)/` ends, the leftmost one.
fn export_default_end(text: &str) -> Option<usize> {
    let mut from = 0;

    while let Some(found) = text[from..].find("export") {
        let at = from + found;
        let rest = &text[at + "export".len()..];
        let after_export = rest.trim_start_matches(is_js_whitespace);

        if after_export.len() < rest.len() {
            if let Some(after_default) = after_export.strip_prefix("default") {
                let before_brace = after_default.trim_start_matches(is_js_whitespace);

                if before_brace.len() < after_default.len() && before_brace.starts_with('{') {
                    return Some(text.len() - before_brace.len() + 1);
                }
            }
        }

        from = at + 1;
    }

    None
}

/// `generateStagedConfigSnippet`.
fn snippet(config: &Config) -> String {
    let entries: Vec<String> = config
        .iter()
        .map(|(pattern, commands)| {
            let value = match commands {
                Json::Array(items) => {
                    format!("[{}]", items.iter().map(|item| json::stringify(item, "")).collect::<Vec<_>>().join(", "))
                }
                other => json::stringify(other, ""),
            };

            format!("        {}: {value}", json::stringify(&Json::Str(pattern.clone()), ""))
        })
        .collect();

    format!("    staged: {{\n{},\n    }}", entries.join(",\n"))
}

/// `isJsonFile`: the file parses. A file the strict reader refuses may still be JSON to `JSON.parse`, so it is Node's.
fn read_json(path: &Path) -> Result<Json, Declined> {
    json::parse(&read_text(path)?).ok_or("a config file the strict JSON reader does not read")
}

/// `detectLintStagedConfig`: `package.json` when its key is truthy, else the first config file that exists.
fn detect(tool: &Staged, context: &Context, manifest: Option<&Manifest>) -> Result<Option<&'static str>, Declined> {
    if manifest.is_some_and(|manifest| manifest.doc.get(tool.name).is_some_and(truthy)) {
        return Ok(Some("package.json"));
    }

    for file in tool.all_configs() {
        if accessible(&context.root.join(file))? {
            return Ok(Some(file));
        }
    }

    Ok(None)
}

/// `hasUnsupportedLintStagedConfig`.
fn has_unsupported(tool: &Staged, context: &Context) -> Result<bool, Declined> {
    for file in tool.other_configs {
        if accessible(&context.root.join(file))? {
            return Ok(true);
        }
    }

    let rc = context.root.join(tool.rc);

    if accessible(&rc)? {
        read_json(&rc)?;
    }

    Ok(false)
}

/// `hasStagedConfigInVisConfig`.
fn has_staged_in_vis_config(context: &Context) -> Result<bool, Declined> {
    match find_vis_config(&context.root)? {
        Some(file) => Ok(has_staged_key(&read_text(&context.root.join(file))?)),
        None => Ok(false),
    }
}

/// `extractConfig`: the entries to inline, or `None` where Node finds nothing it can inline.
fn extract(
    tool: &Staged,
    context: &Context,
    plan: &mut Plan,
    source: &str,
    manifest: Option<&Manifest>,
) -> Result<Option<Config>, Declined> {
    let value = if source == "package.json" {
        manifest.and_then(|manifest| manifest.doc.get(tool.name)).cloned().ok_or("a package.json that lost its key")?
    } else {
        if !tool.json_configs.contains(&source) {
            plan.warning(format!(
                "{source} cannot be auto-migrated \u{2014} please add \"staged\" config to vis.config.ts manually"
            ));
            plan.manual_step(format!("Manually convert {source} to staged config in vis.config.ts"));

            return Ok(None);
        }

        read_json(&context.root.join(source))?
    };

    match value {
        Json::Object(entries) => Ok(Some(entries)),
        _ => Err("a configuration that is not a JSON object"),
    }
}

/// The config with `block` after its `defineConfig({` or else its `export default {`: `content.replace(pattern, "$1\n" +
/// block + ",")`. `None` where neither is there.
fn splice_block(content: &str, block: &str) -> Result<Option<String>, Declined> {
    let Some(end) =
        content.find("defineConfig({").map(|at| at + "defineConfig({".len()).or_else(|| export_default_end(content))
    else {
        return Ok(None);
    };

    // `String.prototype.replace` reads `$&`, `$'`, `` $` `` and `$$` of the replacement as patterns.
    if block.contains('$') {
        return Err("a staged block whose text holds a `$`, which `replace` would read as a pattern");
    }

    Ok(Some(format!("{}\n{block},{}", &content[..end], &content[end..])))
}

/// `insertStagedIntoVisConfig`: whether the block went in.
fn insert(context: &Context, plan: &mut Plan, config: &Config) -> Result<bool, Declined> {
    let block = snippet(config);

    if let Some(file) = find_vis_config(&context.root)? {
        let path = context.root.join(file);
        let content = read_text(&path)?;

        let Some(updated) = splice_block(&content, &block)? else {
            plan.warn(&format!(
                "Could not auto-insert staged config into {} \u{2014} please add manually",
                context.printed(file)
            ));

            return Ok(false);
        };

        plan.backup(&path, false)?;
        plan.overwrite(path, updated);
        plan.info(&format!("Merged staged config into {}", context.printed(file)));

        return Ok(true);
    }

    plan.write(
        context.root.join("vis.config.ts"),
        format!("import {{ defineConfig }} from \"@visulima/vis/config\";\n\nexport default defineConfig({{\n{block},\n}});\n"),
    );
    plan.info(&format!("Created {} with staged config", context.printed("vis.config.ts")));

    Ok(true)
}

/// `removeLintStagedFromPackageJson`: the key and the dependency, in a single rewrite.
fn remove_from_package_json(
    tool: &Staged,
    context: &Context,
    plan: &mut Plan,
    manifest: Option<&Manifest>,
) -> Result<(), Declined> {
    let Some(manifest) = manifest else { return Ok(()) };
    let mut doc = manifest.doc.clone();
    let Json::Object(top) = &mut doc else { return Err("a package.json that is not an object") };
    let mut config_removed = false;
    let mut dependency_removed = false;

    if let Some(index) = top.iter().position(|(name, value)| name == tool.name && truthy(value)) {
        top.remove(index);
        config_removed = true;
    }

    for bucket in ["devDependencies", "dependencies"] {
        // A bucket that is no object has no such key.
        if let Some((_, Json::Object(entries))) = top.iter_mut().find(|(name, _)| name == bucket) {
            if let Some(index) = entries.iter().position(|(name, value)| name == tool.name && truthy(value)) {
                entries.remove(index);
                dependency_removed = true;
            }
        }
    }

    if config_removed || dependency_removed {
        let indent = indent_for(&manifest.path, Some(&manifest.text), context.use_editorconfig)?;

        plan.backup(&manifest.path, false)?;
        plan.overwrite(manifest.path.clone(), document(&doc, &indent));
    }

    if config_removed {
        plan.tally(Tally::Inlined);
    }

    if dependency_removed {
        plan.tally(Tally::RemovedPackage);
    }

    Ok(())
}

/// `removeLintStagedConfigFiles`.
fn remove_config_files(tool: &Staged, context: &Context, plan: &mut Plan) -> Result<(), Declined> {
    for file in tool.all_configs() {
        let path = context.root.join(file);

        if accessible(&path)? {
            plan.backup(&path, true)?;
            plan.remove(path);
            plan.tally(Tally::RemovedConfig);
        }
    }

    Ok(())
}

/// `cleanupLintStagedArtifacts`.
fn cleanup(tool: &Staged, context: &Context, plan: &mut Plan, manifest: Option<&Manifest>) -> Result<(), Declined> {
    remove_from_package_json(tool, context, plan, manifest)?;
    remove_config_files(tool, context, plan)
}

/// A JavaScript `\s` of ASCII text.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// One `[A-Z_][A-Z0-9_]*(?:=\S*)?\s+` of the environment prefix at `at`: where the next token starts. A token is a whole
/// word of the line (the whitespace that follows it cannot be given back), so the match is the same as the engine's.
fn env_token(bytes: &[u8], at: usize) -> Option<usize> {
    let mut end = at;

    if !bytes.get(end).is_some_and(|byte| byte.is_ascii_uppercase() || *byte == b'_') {
        return None;
    }

    while bytes.get(end).is_some_and(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || *byte == b'_') {
        end += 1;
    }

    if bytes.get(end) == Some(&b'=') {
        end += 1;

        while bytes.get(end).is_some_and(|byte| !is_space(*byte)) {
            end += 1;
        }
    }

    let spaces = bytes[end..].iter().take_while(|byte| is_space(**byte)).count();

    (spaces > 0).then_some(end + spaces)
}

/// The stale-invocation patterns of `constants.ts`, tried in their order on a trimmed ASCII line: where the environment prefix
/// ends and where the match ends. The first pattern is a runner and the tool, the second the tool alone.
fn stale_match(word: &str, line: &str) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    let mut prefix_end = 0;

    while let Some(next) = env_token(bytes, prefix_end) {
        prefix_end = next;
    }

    // `\b` after the tool: the word ends there.
    let ends_word = |end: usize| bytes.get(end).is_none_or(|byte| !(byte.is_ascii_alphanumeric() || *byte == b'_'));

    for runner in RUNNERS {
        if bytes[prefix_end..].starts_with(runner.as_bytes()) {
            let after_runner = prefix_end + runner.len();
            let spaces = bytes[after_runner..].iter().take_while(|byte| is_space(**byte)).count();
            let start = after_runner + spaces;

            if spaces > 0 && bytes[start..].starts_with(word.as_bytes()) && ends_word(start + word.len()) {
                return Some((prefix_end, start + word.len()));
            }
        }
    }

    (bytes[prefix_end..].starts_with(word.as_bytes()) && ends_word(prefix_end + word.len()))
        .then_some((prefix_end, prefix_end + word.len()))
}

/// The text of a pre-commit hook after `rewritePreCommitHook` has run over it, or `None` when it leaves the hook alone.
fn rewrite_hook_text(word: &str, existing: &str) -> Result<Option<String>, Declined> {
    if existing.contains("vis staged") {
        return Ok(None);
    }

    // A line can only match when it holds the tool, and a hook that holds it as text outside ASCII is Node's.
    if !existing.contains(word) {
        return Ok(None);
    }

    if !existing.is_ascii() {
        return Err("a pre-commit hook that mentions the tool and is not ASCII");
    }

    let mut replaced = false;
    let mut lines: Vec<String> = Vec::new();

    for line in existing.split('\n') {
        if !replaced {
            let trimmed = trim(line);

            if let Some((prefix_end, end)) = stale_match(word, trimmed) {
                let indent = &line[..line.len() - line.trim_start_matches(is_js_whitespace).len()];
                let prefix = trim(&trimmed[..prefix_end]);
                let rest = trim(&trimmed[end..]);
                let parts: Vec<&str> =
                    [prefix, "vis staged", rest].into_iter().filter(|part| !part.is_empty()).collect();

                lines.push(format!("{indent}{}", parts.join(" ")));
                replaced = true;

                continue;
            }
        }

        lines.push(line.to_owned());
    }

    Ok(replaced.then(|| lines.join("\n")))
}

/// `rewritePreCommitHook`: whether the hook of `directory` was rewritten.
fn rewrite_pre_commit(tool: &Staged, context: &Context, plan: &mut Plan, directory: &str) -> Result<bool, Declined> {
    let path = context.root.join(directory).join("pre-commit");

    if !accessible(&path)? {
        return Ok(false);
    }

    let Some(rewritten) = rewrite_hook_text(tool.name, &read_text(&path)?)? else { return Ok(false) };

    plan.backup(&path, false)?;
    plan.overwrite(path, rewritten);

    Ok(true)
}

/// `rewriteHooks`.
fn rewrite_hooks(tool: &Staged, context: &Context, plan: &mut Plan) -> Result<(), Declined> {
    // The second rewrite reads what the first wrote, which a plan made from the files as they are cannot follow. A link and a
    // hard link both name one file, and only the device and the inode tell they do.
    let hooks = HOOK_DIRECTORIES.map(|directory| {
        fs::metadata(context.root.join(directory).join("pre-commit")).ok().map(|meta| (meta.dev(), meta.ino()))
    });

    if hooks[0].is_some() && hooks[0] == hooks[1] {
        return Err("two hook directories that name one pre-commit hook");
    }

    for directory in HOOK_DIRECTORIES {
        if accessible(&context.root.join(directory))? && rewrite_pre_commit(tool, context, plan, directory)? {
            plan.hook_configured();
            plan.info(&format!("Rewrote pre-commit hook in {directory}/ to use \"vis staged\""));
        }
    }

    Ok(())
}

/// `migrateLintStaged` (and `migrateNanoStaged`).
pub(super) fn flow(tool: &Staged, context: &Context, plan: &mut Plan) -> Result<(), Declined> {
    let name = tool.name;
    let manifest = read_manifest(&context.root)?;

    let Some(source) = detect(tool, context, manifest.as_ref())? else {
        plan.info(&format!("No {name} configuration found \u{2014} nothing to migrate."));

        return Ok(());
    };

    if has_unsupported(tool, context)? {
        plan.warning(format!(
            "Non-JSON {name} config found \u{2014} please migrate to \"staged\" in vis.config.ts manually"
        ));
        plan.manual_step(format!(
            "Convert your {name} config file to JSON format or add staged config to vis.config.ts manually"
        ));
    }

    if has_staged_in_vis_config(context)? {
        plan.warning(format!("vis.config.ts already has a \"staged\" config \u{2014} skipping {name} merge"));
        plan.warn("vis.config.ts already has a \"staged\" config \u{2014} skipping");

        if !context.dry_run {
            cleanup(tool, context, plan, manifest.as_ref())?;
        }

        return Ok(());
    }

    let config = extract(tool, context, plan, source, manifest.as_ref())?;

    let Some(config) = config.filter(|config| !config.is_empty()) else {
        plan.warn(&format!("{name} config is empty \u{2014} skipping"));

        return Ok(());
    };

    if context.dry_run {
        plan.info("[dry-run] Would insert staged config into vis.config.ts:");
        plan.info(&snippet(&config));

        return Ok(());
    }

    if insert(context, plan, &config)? {
        plan.tally(Tally::Merged);
    }

    cleanup(tool, context, plan, manifest.as_ref())?;
    rewrite_hooks(tool, context, plan)
}

#[cfg(test)]
mod tests {
    use super::super::tool::{plan_flow, test_workspace};
    use super::*;

    const LINT_STAGED: Staged = Staged {
        name: "lint-staged",
        json_configs: &[".lintstagedrc.json", ".lintstagedrc"],
        other_configs: &[".lintstagedrc.yaml", "lint-staged.config.js"],
        rc: ".lintstagedrc",
    };

    fn rewrite(line: &str) -> Option<String> {
        let (prefix_end, end) = stale_match("lint-staged", trim(line))?;
        let trimmed = trim(line);

        Some(format!("[{}|{}]", trim(&trimmed[..prefix_end]), trim(&trimmed[end..])))
    }

    #[test]
    fn a_stale_invocation_is_a_runner_and_the_tool_or_the_tool_alone() {
        assert_eq!(rewrite("npx lint-staged").as_deref(), Some("[|]"));
        assert_eq!(rewrite("pnpm exec lint-staged --quiet").as_deref(), Some("[|--quiet]"));
        assert_eq!(rewrite("pnpm  lint-staged").as_deref(), Some("[|]"));
        assert_eq!(rewrite("lint-staged").as_deref(), Some("[|]"));
        assert_eq!(
            rewrite("FORCE_COLOR=1 NODE_OPTIONS=--x yarn run lint-staged -c a").as_deref(),
            Some("[FORCE_COLOR=1 NODE_OPTIONS=--x|-c a]")
        );
        assert_eq!(rewrite("CI lint-staged").as_deref(), Some("[CI|]"));
        assert_eq!(rewrite("lint-staged-extra").as_deref(), Some("[|-extra]"));
        assert_eq!(rewrite("A=pnpm lint-staged").as_deref(), Some("[A=pnpm|]"));
    }

    #[test]
    fn what_is_no_stale_invocation_is_left_alone() {
        for line in [
            "pnpm  exec  lint-staged",
            "pnpmlint-staged",
            "lint-staged2",
            "lint-staged_x",
            "echo lint-staged",
            "PATH=x echo lint-staged",
            "yarn exec lint-staged",
            "# lint-staged",
            "lint_staged",
            "",
        ] {
            assert_eq!(rewrite(line), None, "{line:?}");
        }
    }

    #[test]
    fn the_staged_key_is_a_word_followed_by_a_colon() {
        for text in ["staged: {}", "  staged :", "{staged:1}", "a\nstaged\u{a0}\u{feff}:", "// staged: x"] {
            assert!(has_staged_key(text), "{text:?}");
        }

        for text in ["unstaged:", "_staged:", "staged", "staged x:", "'staged'", "restaged:", "5staged:"] {
            assert!(!has_staged_key(text), "{text:?}");
        }

        assert!(has_staged_key("\u{e9}staged:"));
    }

    #[test]
    fn export_default_takes_any_whitespace_and_the_leftmost_match() {
        assert_eq!(export_default_end("export default {}"), Some(16));
        assert_eq!(export_default_end("export\n\tdefault\u{a0}{x}"), Some("export\n\tdefault\u{a0}{".len()));
        assert_eq!(export_default_end("exportdefault {"), None);
        assert_eq!(export_default_end("export default defineConfig({"), None);
        assert_eq!(
            export_default_end("export const a = 1; export default {"),
            Some("export const a = 1; export default {".len())
        );
        assert_eq!(export_default_end("export default"), None);
    }

    #[test]
    fn the_snippet_lists_every_entry_with_its_commands() {
        let config = json::parse(r#"{"*.ts":["a","b"],"*.md":"c","x":{"y":[1,null]},"e":[]}"#).unwrap();
        let Json::Object(entries) = config else { unreachable!() };

        assert_eq!(
            snippet(&entries),
            "    staged: {\n        \"*.ts\": [\"a\", \"b\"],\n        \"*.md\": \"c\",\n        \"x\": {\"y\":[1,null]},\n        \"e\": [],\n    }"
        );
    }

    #[test]
    fn an_apply_backs_up_then_rewrites_in_place_then_removes_then_rewrites_the_hook() {
        let root = test_workspace(
            "staged-order",
            &[
                (
                    "package.json",
                    "{\"lint-staged\":{\"*.ts\":\"eslint\"},\"devDependencies\":{\"lint-staged\":\"1\"}}\n",
                ),
                ("vis.config.ts", "export default {};\n"),
                (".lintstagedrc.yaml", "x"),
                (".husky/pre-commit", "npx lint-staged\n"),
            ],
        );
        let plan = plan_flow(|context, plan| flow(&LINT_STAGED, context, plan), &root, false).unwrap();

        assert_eq!(
            plan.effect_kinds(),
            [
                "backup vis.config.ts",
                "overwrite vis.config.ts",
                "backup package.json",
                "overwrite package.json",
                "backup .lintstagedrc.yaml",
                "remove .lintstagedrc.yaml",
                "backup pre-commit",
                "overwrite pre-commit",
            ]
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_dry_run_plans_no_effect() {
        let root = test_workspace(
            "staged-dry",
            &[("package.json", "{\"lint-staged\":{\"*.ts\":\"eslint\"}}\n"), (".husky/pre-commit", "lint-staged\n")],
        );

        assert!(plan_flow(|context, plan| flow(&LINT_STAGED, context, plan), &root, true).unwrap().effects.is_empty());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_block_with_a_dollar_is_handed_over_only_where_it_is_spliced_in() {
        let with_dollar = [("package.json", "{\"lint-staged\":{\"*.ts\":\"echo $$\"}}\n")];
        let spliced =
            test_workspace("staged-dollar-splice", &[with_dollar[0], ("vis.config.ts", "export default {};\n")]);
        let created = test_workspace("staged-dollar-create", &with_dollar);

        assert!(plan_flow(|context, plan| flow(&LINT_STAGED, context, plan), &spliced, false).is_err());
        assert!(plan_flow(|context, plan| flow(&LINT_STAGED, context, plan), &created, false).is_ok());
        assert!(plan_flow(|context, plan| flow(&LINT_STAGED, context, plan), &spliced, true).is_ok());

        fs::remove_dir_all(spliced).unwrap();
        fs::remove_dir_all(created).unwrap();
    }

    /// `staged-corpus.json`, which `__tests__/native/staged-corpus.test.ts` generates from the TypeScript handlers (see
    /// `scripts/staged-corpus.ts`). The rule for every case: the native side gives the text Node leaves, and it may hand
    /// the case over only where the corpus flags it `odd`. A function that handed everything over would pass an "equal or
    /// hand over" rule, so every case that is not `odd` must be answered, and the floors below keep the proof from being
    /// empty.
    #[derive(serde::Deserialize)]
    struct HookCase {
        input: String,
        odd: bool,
        output: Option<String>,
        tool: String,
    }

    #[derive(serde::Deserialize)]
    struct ConfigCase {
        config: String,
        #[serde(rename = "hasStaged")]
        has_staged: bool,
        input: String,
        odd: bool,
        output: Option<String>,
    }

    #[derive(serde::Deserialize)]
    struct Corpus {
        configs: Vec<ConfigCase>,
        hooks: Vec<HookCase>,
    }

    fn corpus() -> Corpus {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/staged-corpus.json");

        serde_json::from_str(&fs::read_to_string(path).expect("staged-corpus.json is there"))
            .expect("staged-corpus.json is valid")
    }

    #[test]
    fn every_hook_of_the_corpus_is_rewritten_as_node_rewrites_it() {
        let corpus = corpus();
        let (mut rewritten, mut kept, mut handed_over) = (0, 0, 0);

        for case in &corpus.hooks {
            let answer = rewrite_hook_text(&case.tool, &case.input);

            if case.odd {
                assert!(answer.is_err(), "{:?} must be handed over", case.input);
                handed_over += 1;

                continue;
            }

            assert_eq!(
                answer.as_ref().ok().map(|text| text.as_deref()),
                Some(case.output.as_deref()),
                "{:?}",
                case.input
            );

            if case.output.is_some() {
                rewritten += 1;
            } else {
                kept += 1;
            }
        }

        assert!(rewritten > 300 && kept > 300 && handed_over > 10, "{rewritten} {kept} {handed_over}");
    }

    #[test]
    fn every_config_of_the_corpus_is_read_and_spliced_as_node_does() {
        let corpus = corpus();
        let (mut spliced, mut without_place, mut handed_over, mut staged) = (0, 0, 0, 0);

        for case in &corpus.configs {
            assert_eq!(has_staged_key(&case.input), case.has_staged, "{:?}", case.input);

            staged += usize::from(case.has_staged);

            let Some(Json::Object(entries)) = json::parse(&case.config) else {
                panic!("{:?} is an object", case.config)
            };
            let answer = splice_block(&case.input, &snippet(&entries));

            if case.odd {
                assert!(answer.is_err(), "{:?} must be handed over", case.config);
                handed_over += 1;

                continue;
            }

            assert_eq!(
                answer.as_ref().ok().map(|text| text.as_deref()),
                Some(case.output.as_deref()),
                "{:?} {:?}",
                case.input,
                case.config
            );

            if case.output.is_some() {
                spliced += 1;
            } else {
                without_place += 1;
            }
        }

        assert!(
            spliced > 200 && without_place > 20 && handed_over > 10 && staged > 20,
            "{spliced} {without_place} {handed_over} {staged}"
        );
    }

    #[test]
    fn two_hard_linked_hooks_are_handed_over() {
        let root = test_workspace(
            "staged-hard-link",
            &[
                ("package.json", "{\"lint-staged\":{\"*.ts\":\"eslint\"}}\n"),
                (".husky/pre-commit", "npx lint-staged\n"),
            ],
        );

        fs::create_dir_all(root.join(".vis/hooks")).unwrap();
        fs::hard_link(root.join(".husky/pre-commit"), root.join(".vis/hooks/pre-commit")).unwrap();

        assert!(plan_flow(|context, plan| flow(&LINT_STAGED, context, plan), &root, false).is_err());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_configuration_that_is_not_an_object_is_handed_over() {
        for config in ["\"x\"", "[\"a\"]", "true", "1"] {
            let manifest = format!("{{\"lint-staged\":{config}}}\n");
            let root = test_workspace("staged-shape", &[("package.json", manifest.as_str())]);

            assert!(plan_flow(|context, plan| flow(&LINT_STAGED, context, plan), &root, false).is_err(), "{config}");

            fs::remove_dir_all(root).unwrap();
        }
    }
}
