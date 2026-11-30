//! What the `vis migrate <tool>` flows share: the flags, the context gate, the summary, the plan of effects and the way
//! the effects are carried out.
//!
//! The flows (`gitleaks`, `secretlint`, `sherif`, `kingfisher`) read `package.json`, the hooks and the tool's own files,
//! rewrite or delete some of them and print what they did. They print through the plain `console` of the cerebro toolbox
//! (see [`super::verify`]), so a line is the text and a newline, `info` on stdout and `warn` on stderr.
//!
//! A flow is run in three steps, and the first two touch nothing:
//!
//! 1. it reads every file it needs and builds a [`Plan`]: the text of the run and the list of [`Effect`]s, in the order
//!    Node performs them (a `.bak` first, then the write, then the delete);
//! 2. [`apply`] proves that every effect can happen (every directory an effect touches takes a new file and lets it go, the
//!    sources of a backup can be read) and stages every new file next to its target;
//! 3. the effects are carried out in order, and the text is printed.
//!
//! The run goes to Node, before anything is printed or written, whenever a flow cannot prove that Node ends in the same
//! tree and prints the same bytes. The reasons common to every flow are:
//!
//! - any argument besides the tool and `--dry-run`, `--yes` or `-y` (each at most once, not both spellings of `--yes`);
//! - a context that is not the one the other read-only commands answer ([`ci_root_context`]: a unix CI run off a terminal
//!   at the root of a pnpm workspace, no Deno file), a `vis.config` that is not a literal Node reads the same way, a
//!   working directory that is not text, and an apply with no `--yes` while stdin is a terminal (Node asks first);
//! - a file the flow would read, back up, rewrite or delete that is not a plain file (a link, a directory), a text file
//!   that is not UTF-8, a `package.json` that [`crate::json`] does not read exactly as `JSON.parse` does (that includes
//!   one that is not valid JSON, where Node finds nothing to do), and a `scripts` or `devDependencies` value that is
//!   neither absent, nor falsy, nor an object;
//! - an existing `.bak` that is a link or differs from the file it would back up (Node keeps it and goes on);
//! - a script or hook that mentions the tool and holds a byte that is not ASCII, in the flows that rewrite it (`sherif` only
//!   tests for the word): JavaScript's `\s` and `\b` differ from the ASCII ones there;
//! - a directory that refuses a new file or a source that cannot be read, found before the first effect;
//! - a run whose text would pass the pipe limit Node delivers reliably.
//!
//! An effect that fails after the first one has happened is reported as a write error, as in `init`.

use std::env;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, IsTerminal, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::exit;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::fs_write;
use crate::json::{self, Json};
use crate::node_context::{any_ancestor_has, ci_root_context, ci_root_context_allowing_turbo, DENO_FILES};
use crate::output::{node_may_cut_short, write_streams, STREAM_LIMIT};
use crate::vis_config::{self, ConfigState};

/// What stops a native answer: the reason for the hand-off.
pub(super) type Declined = &'static str;

/// The flow of one tool: reads, decides, and records what it prints and what it does in the plan.
pub(super) type Flow = fn(&Context, &mut Plan) -> Result<(), Declined>;

pub(super) use super::verify::mentions;
/// `HOOK_CANDIDATES`.
pub(super) use super::verify::HOOKS;

/// The flags of one run.
struct Shape {
    dry_run: bool,
    yes: bool,
}

/// The flags of `args` when they are `migrate <tool>` and ones this module answers, each spelled exactly and given once.
fn parse(args: &[String], tool: &str) -> Option<Shape> {
    let flags = args.strip_prefix(&["migrate".to_owned(), tool.to_owned()])?;
    let mut shape = Shape { dry_run: false, yes: false };

    for flag in flags {
        let slot = match flag.as_str() {
            "--dry-run" => &mut shape.dry_run,
            "--yes" | "-y" => &mut shape.yes,
            _ => return None,
        };

        if std::mem::replace(slot, true) {
            return None;
        }
    }

    Some(shape)
}

/// What a flow knows about the run besides the files.
pub(super) struct Context {
    pub(super) root: PathBuf,
    /// `root` as text, which Node prints in the paths it joins to it.
    root_text: String,
    pub(super) dry_run: bool,
    /// `config.editorconfig`: whether the indent of a written file comes from `.editorconfig` first.
    pub(super) use_editorconfig: bool,
}

impl Context {
    /// A context for a test that plans a flow without the gate.
    #[cfg(test)]
    pub(super) fn for_test(root: PathBuf, dry_run: bool) -> Self {
        let root_text = root.to_str().expect("the test root is text").to_owned();

        Self { root, root_text, dry_run, use_editorconfig: false }
    }

    /// `join(root, relative)` as Node prints it.
    pub(super) fn printed(&self, relative: &str) -> String {
        format!("{}/{relative}", self.root_text)
    }
}

/// The context of the run, when Node would reach the same answer from the working directory.
fn context(shape: &Shape, tool: &str) -> Result<Context, Declined> {
    let root = env::current_dir().map_err(|_| "no working directory")?;
    let root_text = root.to_str().ok_or("the working directory is not text")?.to_owned();

    // `migrate turborepo` runs in the workspace of a `turbo.json`, which only changes the `strategy` the root search reports.
    let in_root = if tool == "turborepo" { ci_root_context_allowing_turbo(&root) } else { ci_root_context(&root) };

    if !in_root || any_ancestor_has(&root, &DENO_FILES) || root_text.ends_with('/') {
        return Err("not a CI run at the root of a pnpm workspace Node would answer the same way");
    }

    if let Some(reason) = super::config_unreadable(&root) {
        return Err(reason);
    }

    if !shape.dry_run && !shape.yes && io::stdin().is_terminal() {
        return Err(crate::process::reason::PROMPT_BEFORE_EDIT);
    }

    // `typeof config.editorconfig === "boolean" ? config.editorconfig : true`.
    let use_editorconfig = match vis_config::read(&root) {
        ConfigState::Static(Value::Object(config)) => config.get("editorconfig") != Some(&Value::Bool(false)),
        _ => true,
    };

    Ok(Context { root, root_text, dry_run: shape.dry_run, use_editorconfig })
}

/// One thing the run does to the file system.
pub(super) enum Effect {
    /// `copyFileSync(source, source + ".bak")`: the copy keeps the mode.
    Backup { source: PathBuf },
    /// `writeFileSync` of `@visulima/fs`: a sibling file is staged and renamed over the target, so the target is a new
    /// file with the default mode, or with `mode` when the writer was asked to keep one.
    Write { path: PathBuf, contents: String, mode: Option<u32> },
    /// `writeFileSync` of `node:fs`: the file is rewritten in place, keeping its inode, its mode and its hard links.
    Overwrite { path: PathBuf, contents: String },
    /// `unlinkSync`.
    Remove { path: PathBuf },
}

/// The counters of `bumpPerMigration`.
#[derive(Clone, Copy)]
pub(super) enum Counter {
    RemovedConfig,
    RemovedPackage,
    RewrittenScript,
}

/// The counters a flow bumps on the report itself, which no entry of "By migration:" follows.
#[derive(Clone, Copy)]
pub(super) enum Tally {
    /// `mergedStagedConfigCount`.
    Merged,
    /// `inlinedLintStagedConfigCount`.
    Inlined,
    /// `removedConfigCount`.
    RemovedConfig,
    /// `removedPackageCount`.
    RemovedPackage,
}

#[derive(Default)]
struct Counts {
    removed_config: usize,
    removed_package: usize,
    rewritten_script: usize,
}

/// The counts of [`Tally`].
#[derive(Default)]
struct Tallies {
    merged: usize,
    inlined: usize,
    removed_config: usize,
    removed_package: usize,
}

/// The text of a run, its report and the effects it has, in order.
#[derive(Default)]
pub(super) struct Plan {
    stdout: String,
    stderr: String,
    backups: Vec<PathBuf>,
    git_hooks_configured: bool,
    manual_steps: Vec<String>,
    warnings: Vec<String>,
    per_migration: Vec<(&'static str, Counts)>,
    tallies: Tallies,
    pub(super) effects: Vec<Effect>,
}

impl Plan {
    /// `logger.info(message)`.
    pub(super) fn info(&mut self, message: &str) {
        self.stdout.push_str(message);
        self.stdout.push('\n');
    }

    /// `logger.warn(message)`.
    pub(super) fn warn(&mut self, message: &str) {
        self.stderr.push_str(message);
        self.stderr.push('\n');
    }

    /// `addManualStep`: a step is listed once.
    pub(super) fn manual_step(&mut self, step: impl Into<String>) {
        let step = step.into();

        if !self.manual_steps.contains(&step) {
            self.manual_steps.push(step);
        }
    }

    /// `addMigrationWarning`: a warning is listed once.
    pub(super) fn warning(&mut self, warning: impl Into<String>) {
        let warning = warning.into();

        if !self.warnings.contains(&warning) {
            self.warnings.push(warning);
        }
    }

    /// `bumpPerMigration`.
    pub(super) fn bump(&mut self, migration: &'static str, counter: Counter, delta: usize) {
        let index = match self.per_migration.iter().position(|(name, _)| *name == migration) {
            Some(index) => index,
            None => {
                self.per_migration.push((migration, Counts::default()));
                self.per_migration.len() - 1
            }
        };
        let counts = &mut self.per_migration[index].1;

        match counter {
            Counter::RemovedConfig => counts.removed_config += delta,
            Counter::RemovedPackage => counts.removed_package += delta,
            Counter::RewrittenScript => counts.rewritten_script += delta,
        }
    }

    /// `report.<counter> += 1`.
    pub(super) fn tally(&mut self, tally: Tally) {
        let tallies = &mut self.tallies;

        match tally {
            Tally::Merged => tallies.merged += 1,
            Tally::Inlined => tallies.inlined += 1,
            Tally::RemovedConfig => tallies.removed_config += 1,
            Tally::RemovedPackage => tallies.removed_package += 1,
        }
    }

    /// `report.gitHooksConfigured = true`.
    pub(super) fn hook_configured(&mut self) {
        self.git_hooks_configured = true;
    }

    /// `backupFile(path, report)` when `tracked`, `backupFile(path)` otherwise: a `.bak` next to a file that exists, once,
    /// and never over one that is already there.
    pub(super) fn backup(&mut self, path: &Path, tracked: bool) -> Result<(), Declined> {
        if !accessible(path)? {
            return Ok(());
        }

        let backup = with_suffix(path, ".bak");

        if tracked && self.backups.contains(&backup) {
            return Ok(());
        }

        if !plain_file(path)? {
            return Err("a file to back up that is not a plain file");
        }

        match fs::symlink_metadata(&backup) {
            Ok(metadata) => {
                // Node keeps what is there. That is the same outcome only when the copy would have been identical.
                let same = metadata.is_file()
                    && matches!((fs::read(&backup), fs::read(path)), (Ok(kept), Ok(source)) if kept == source);

                if !same {
                    return Err("an existing .bak that differs from the file");
                }
            }
            Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                if tracked {
                    self.backups.push(backup);
                }

                self.effects.push(Effect::Backup { source: path.to_path_buf() });
            }
            Err(_) => return Err("a .bak that cannot be inspected"),
        }

        Ok(())
    }

    /// A new file the `@visulima/fs` writer leaves: the default mode.
    pub(super) fn write(&mut self, path: PathBuf, contents: String) {
        self.effects.push(Effect::Write { path, contents, mode: None });
    }

    /// The hook writer: the file keeps the permission bits of the file it replaces.
    pub(super) fn write_keeping_mode(&mut self, path: PathBuf, contents: String) -> Result<(), Declined> {
        let mode = fs::metadata(&path).map_err(|_| "a hook that cannot be inspected")?.permissions().mode() & 0o7777;

        self.effects.push(Effect::Write { path, contents, mode: Some(mode) });

        Ok(())
    }

    /// `writeFileSync(path, contents, "utf8")` of `node:fs` over a file that exists.
    pub(super) fn overwrite(&mut self, path: PathBuf, contents: String) {
        self.effects.push(Effect::Overwrite { path, contents });
    }

    /// `unlinkSync(path)` of a file that exists: it is a plain file, which the backup before it has checked.
    pub(super) fn remove(&mut self, path: PathBuf) {
        self.effects.push(Effect::Remove { path });
    }

    /// `printSummary`.
    fn summary(&mut self) {
        self.info("\u{2500}\u{2500} Migration Summary \u{2500}\u{2500}");

        let total =
            |pick: fn(&Counts) -> usize| self.per_migration.iter().map(|(_, counts)| pick(counts)).sum::<usize>();
        let counts = [
            ("Staged configs merged into vis.config.ts", self.tallies.merged),
            ("Lint-staged configs inlined", self.tallies.inlined),
            ("Config files removed", total(|counts| counts.removed_config) + self.tallies.removed_config),
            ("Packages removed", total(|counts| counts.removed_package) + self.tallies.removed_package),
            ("Scripts rewritten", total(|counts| counts.rewritten_script)),
        ];

        for (label, count) in counts {
            if count > 0 {
                self.info(&format!("  {label}: {count}"));
            }
        }

        if self.git_hooks_configured {
            self.info("  Pre-commit hook updated to use vis staged");
        }

        if !self.per_migration.is_empty() {
            self.info("");
            self.info("By migration:");

            let lines: Vec<String> = self
                .per_migration
                .iter()
                .map(|(name, counts)| {
                    let mut parts = Vec::new();

                    if counts.removed_config > 0 {
                        parts.push(format!("{} config(s) removed", counts.removed_config));
                    }

                    if counts.removed_package > 0 {
                        parts.push(format!("{} package(s) removed", counts.removed_package));
                    }

                    if counts.rewritten_script > 0 {
                        parts.push(format!("{} script(s) rewritten", counts.rewritten_script));
                    }

                    let parts = if parts.is_empty() { "no changes".to_owned() } else { parts.join(", ") };

                    format!("  {name}: {parts}")
                })
                .collect();

            for line in lines {
                self.info(&line);
            }
        }

        if !self.backups.is_empty() {
            self.info("");
            self.info(&format!(
                "Created {} .bak file(s) for rollback. Remove them once you're happy.",
                self.backups.len()
            ));
        }

        if !self.warnings.is_empty() {
            self.info("");
            self.warn("Warnings:");

            for warning in std::mem::take(&mut self.warnings) {
                self.warn(&format!("  - {warning}"));
            }
        }

        if !self.manual_steps.is_empty() {
            self.info("");
            self.info("Manual steps required:");

            for step in std::mem::take(&mut self.manual_steps) {
                self.info(&format!("  - {step}"));
            }
        }
    }

    /// The kinds of the effects, in order, for a test that pins the order.
    #[cfg(test)]
    pub(super) fn effect_kinds(&self) -> Vec<String> {
        self.effects
            .iter()
            .map(|effect| match effect {
                Effect::Backup { source } => format!("backup {}", file_name(source)),
                Effect::Write { path, .. } => format!("write {}", file_name(path)),
                Effect::Overwrite { path, .. } => format!("overwrite {}", file_name(path)),
                Effect::Remove { path } => format!("remove {}", file_name(path)),
            })
            .collect()
    }
}

/// A fresh directory holding `files`, for a test that plans a flow over it.
#[cfg(test)]
pub(super) fn test_workspace(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("vis-migrate-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);

    fs::create_dir_all(&root).unwrap();

    for (file, text) in files {
        let path = root.join(file);

        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    root
}

/// What `flow` plans over `root`, without the gate that decides whether the run is the binary's.
#[cfg(test)]
pub(super) fn plan_flow(flow: Flow, root: &Path, dry_run: bool) -> Result<Plan, Declined> {
    let mut plan = Plan::default();

    flow(&Context::for_test(root.to_path_buf(), dry_run), &mut plan).map(|()| plan)
}

#[cfg(test)]
fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_owned();

    name.push(suffix);

    PathBuf::from(name)
}

/// `isAccessibleSync(path)`: the path exists, a link followed. A path under a file is not there. Any other failure of the
/// lookup is a hand-off, because Node's answer for it is not known here.
pub(super) fn accessible(path: &Path) -> Result<bool, Declined> {
    match fs::metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(false),
        Err(_) => Err("a path that cannot be inspected"),
    }
}

/// Whether `path` is a regular file and not a link.
fn plain_file(path: &Path) -> Result<bool, Declined> {
    fs::symlink_metadata(path).map(|metadata| metadata.is_file()).map_err(|_| "a path that cannot be inspected")
}

/// The text of a plain file; anything else (a link, a directory, bytes that are not UTF-8) is a hand-off.
pub(super) fn read_text(path: &Path) -> Result<String, Declined> {
    if !plain_file(path)? {
        return Err("a file that is not a plain file");
    }

    String::from_utf8(fs::read(path).map_err(|_| "a file that cannot be read")?).map_err(|_| "a file that is not UTF-8")
}

/// The `package.json` of the root, read the way `readJsonFile` does, with what this module cannot tell apart left to Node.
pub(super) struct Manifest {
    pub(super) path: PathBuf,
    pub(super) text: String,
    pub(super) doc: Json,
}

/// `isAccessibleSync` and `readJsonFile` of `package.json`: `None` when there is none. A document that is not an object
/// has no `scripts` or `devDependencies`, which is what the flows then find as well.
pub(super) fn read_manifest(root: &Path) -> Result<Option<Manifest>, Declined> {
    let path = root.join("package.json");

    if !accessible(&path)? {
        return Ok(None);
    }

    let text = read_text(&path)?;
    let doc = json::parse(&text).ok_or("a package.json that JSON.parse may read differently, or that is not JSON")?;

    Ok(Some(Manifest { path, text, doc }))
}

/// JavaScript truthiness of a parsed value.
pub(super) fn truthy(value: &Json) -> bool {
    match value {
        Json::Null | Json::Bool(false) | Json::Int(0) => false,
        Json::Str(text) => !text.is_empty(),
        _ => true,
    }
}

/// The entries of the object field `key` of `doc`, for a flow that reads and edits them. A field that is absent or falsy
/// has none (`if (pkg.scripts)` skips it); a truthy field that is no object is a hand-off, because the flows would index
/// it by position, assign into a string or throw.
pub(super) fn object_field<'a>(
    doc: &'a mut Json,
    key: &str,
    what: Declined,
) -> Result<Option<&'a mut Vec<(String, Json)>>, Declined> {
    let Json::Object(entries) = doc else { return Ok(None) };

    match entries.iter_mut().find(|(name, _)| name == key) {
        None => Ok(None),
        Some((_, value)) if !truthy(value) => Ok(None),
        Some((_, Json::Object(inner))) => Ok(Some(inner)),
        Some(_) => Err(what),
    }
}

/// `resolveIndentForFile(path, contents, { defaultIndent: "    ", useEditorconfig })`.
pub(super) fn indent_for(path: &Path, contents: Option<&str>, use_editorconfig: bool) -> Result<String, Declined> {
    if use_editorconfig {
        let indent = vis_core::editorconfig::resolve(path.to_str().ok_or("a path that is not text")?).indent;

        if let Some(indent) = indent {
            return Ok(indent);
        }
    }

    // `/\n([ \t]+)/`: the whitespace that starts the first indented line.
    if let Some(contents) = contents {
        let bytes = contents.as_bytes();

        for (at, byte) in bytes.iter().enumerate() {
            if *byte == b'\n' {
                let run = bytes[at + 1..].iter().take_while(|byte| matches!(byte, b' ' | b'\t')).count();

                if run > 0 {
                    return Ok(contents[at + 1..at + 1 + run].to_owned());
                }
            }
        }
    }

    Ok("    ".to_owned())
}

/// `${JSON.stringify(value, null, indent)}\n`.
pub(super) fn document(value: &Json, indent: &str) -> String {
    format!("{}\n", json::stringify(value, indent))
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// `text.split(/\r?\n/)`.
pub(super) fn split_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    let last = lines.len() - 1;

    for line in &mut lines[..last] {
        *line = line.strip_suffix('\r').unwrap_or(line);
    }

    lines
}

/// The whitespace `\s` matches in ASCII text.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// A tool invocation as the flows' regular expressions spell it:
/// `\b<word>(?:\s+(?:<sub>|<sub>|...))?\b[^\n&|;]*`.
pub(super) struct Invocation {
    pub(super) word: &'static str,
    pub(super) subcommands: &'static [&'static str],
}

impl Invocation {
    /// Where the match that starts with the word at `start` ends, when there is one. The optional group is taken when a
    /// subcommand follows the whitespace and ends on a word boundary, and otherwise skipped, which is the order a regular
    /// expression engine tries them in. After either the pattern wants a word boundary, and then runs up to a character
    /// that ends a command. The group matters for where the match ends only through its whitespace, which may hold a
    /// newline that the tail would stop at: `gitleaks\ndetect x` is one match.
    fn match_end(&self, bytes: &[u8], start: usize) -> Option<usize> {
        let word_end = start + self.word.len();
        let mut at = word_end;

        while bytes.get(at).is_some_and(|byte| is_space(*byte)) {
            at += 1;
        }

        let boundary = |end: usize| bytes.get(end).is_none_or(|byte| !is_word(*byte));
        let mut end = None;

        if at > word_end {
            end = self
                .subcommands
                .iter()
                .find(|sub| bytes[at..].starts_with(sub.as_bytes()) && boundary(at + sub.len()))
                .map(|sub| at + sub.len());
        }

        let end = match end {
            Some(end) => end,
            None if boundary(word_end) => word_end,
            None => return None,
        };

        Some(end + bytes[end..].iter().take_while(|byte| !matches!(byte, b'\n' | b'&' | b'|' | b';')).count())
    }

    /// `text.replaceAll(pattern, ...)` with `replace` giving the replacement of each match. The text must be ASCII.
    pub(super) fn replace_all(&self, text: &str, mut replace: impl FnMut(&str) -> String) -> String {
        let bytes = text.as_bytes();
        let word = self.word.as_bytes();
        let mut out = String::new();
        let mut copied = 0;
        let mut at = 0;

        while at + word.len() <= bytes.len() {
            if bytes[at..].starts_with(word) && (at == 0 || !is_word(bytes[at - 1])) {
                if let Some(end) = self.match_end(bytes, at) {
                    out.push_str(&text[copied..at]);
                    out.push_str(&replace(&text[at..end]));
                    copied = end;
                    at = end;

                    continue;
                }
            }

            at += 1;
        }

        out.push_str(&text[copied..]);

        out
    }

    /// `/\b<word>\b/.test(text)`, with the rest of the contract of the flows: a text that mentions the word and holds a
    /// byte that is not ASCII is a hand-off.
    pub(super) fn applies_to(&self, text: &str) -> Result<bool, Declined> {
        if !mentions(text.as_bytes(), self.word) {
            return Ok(false);
        }

        if !text.is_ascii() {
            return Err("a script or hook that mentions the tool and is not ASCII");
        }

        Ok(true)
    }
}

/// A sibling of `target` for the new contents, which `@visulima/fs` creates exclusively with the default mode.
fn temporary(target: &Path) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_nanos());

    with_suffix(target, &format!(".{:x}.{nanos:x}.tmp", std::process::id()))
}

/// The directory that holds `path`.
fn parent(path: &Path) -> &Path {
    path.parent().unwrap_or(Path::new("."))
}

/// Proves that `directory` takes a new file and lets one go: creates a file exclusively and removes it. A staged file proves
/// it for its own directory, but a `.bak` or a delete happens in the directory of a file that no new file is staged next to.
fn probe_directory(directory: &Path) -> io::Result<()> {
    let probe = temporary(&directory.join(".vis-migrate-probe"));

    OpenOptions::new().write(true).create_new(true).open(&probe)?;
    fs::remove_file(&probe)
}

/// What [`apply`] prepared for an effect.
enum Prepared {
    Nothing,
    Staged(PathBuf),
    Open(File),
}

fn stage(path: &Path, contents: &str, mode: Option<u32>) -> io::Result<PathBuf> {
    let temp = temporary(path);
    let mut handle = OpenOptions::new().write(true).create_new(true).open(&temp)?;
    let written = handle.write_all(contents.as_bytes()).and_then(|()| match mode {
        Some(mode) => fs::set_permissions(&temp, fs::Permissions::from_mode(mode)),
        None => Ok(()),
    });

    match written {
        Ok(()) => Ok(temp),
        Err(error) => {
            let _ = fs::remove_file(&temp);

            Err(error)
        }
    }
}

fn discard(prepared: &[Prepared]) {
    for prepared in prepared {
        if let Prepared::Staged(temp) = prepared {
            let _ = fs::remove_file(temp);
        }
    }
}

/// Checks every effect and stages every new file; nothing the run changes is touched until this has succeeded.
fn prepare(effects: &[Effect]) -> Result<Vec<Prepared>, Declined> {
    let mut directories: Vec<&Path> = Vec::new();

    for effect in effects {
        let path = match effect {
            Effect::Backup { source: path }
            | Effect::Write { path, .. }
            | Effect::Overwrite { path, .. }
            | Effect::Remove { path } => path,
        };

        if !directories.contains(&parent(path)) {
            directories.push(parent(path));
        }
    }

    for directory in directories {
        probe_directory(directory).map_err(|_| "a directory that refuses a new file")?;
    }

    let mut prepared: Vec<Prepared> = Vec::new();

    for effect in effects {
        let step = match effect {
            Effect::Backup { source } => {
                File::open(source).map(|_| Prepared::Nothing).map_err(|_| "a file that cannot be read")
            }
            Effect::Overwrite { path, .. } => fs_write::open_for_write(path)
                .map(Prepared::Open)
                .map_err(|_| "a file that cannot be opened for writing"),
            Effect::Remove { .. } => Ok(Prepared::Nothing),
            Effect::Write { path, contents, mode } => {
                stage(path, contents, *mode).map(Prepared::Staged).map_err(|_| "a file that cannot be staged")
            }
        };

        match step {
            Ok(step) => prepared.push(step),
            Err(reason) => {
                discard(&prepared);

                return Err(reason);
            }
        }
    }

    Ok(prepared)
}

/// Carries the effects out in order. A failure of the first one leaves nothing changed (a half-written `.bak` is removed)
/// and goes to Node; a failure after it is reported as a write error.
fn apply(effects: Vec<Effect>) -> Result<(), Declined> {
    let mut prepared = prepare(&effects)?;

    for (index, effect) in effects.iter().enumerate() {
        let result = match (effect, &mut prepared[index]) {
            (Effect::Backup { source }, _) => fs::copy(source, with_suffix(source, ".bak")).map(|_| ()),
            (Effect::Write { path, .. }, Prepared::Staged(temp)) => fs::rename(&*temp, path),
            (Effect::Overwrite { contents, .. }, Prepared::Open(file)) => fs_write::overwrite(file, contents),
            (Effect::Remove { path }, _) => fs::remove_file(path),
            _ => unreachable!("every effect was prepared with its own kind"),
        };

        if let Err(error) = result {
            discard(&prepared[index..]);

            // Nothing has changed yet: Node can still run the flow from the start, once a copy that failed half way is gone.
            if index == 0 {
                if let Effect::Backup { source } = effect {
                    let _ = fs::remove_file(with_suffix(source, ".bak"));
                }

                return Err("the first effect failed");
            }

            crate::error::WrapperError::write("migrate", "the files", error).exit();
        }
    }

    Ok(())
}

/// What the run prints on stdout and stderr; the effects have been carried out.
fn answer(tool: &str, header: &str, flow: Flow, args: &[String]) -> Result<(String, String), Declined> {
    let shape = parse(args, tool).ok_or("not a `migrate` shape the binary answers")?;
    let context = context(&shape, tool)?;
    let mut plan = Plan::default();

    if context.dry_run {
        plan.info("Running in dry-run mode \u{2014} no changes will be made.\n");
    }

    plan.info(header);
    flow(&context, &mut plan)?;
    plan.info("");
    plan.summary();

    if node_may_cut_short(plan.stdout.len()) || plan.stderr.len() > STREAM_LIMIT {
        return Err("a report longer than Node delivers to a pipe");
    }

    apply(std::mem::take(&mut plan.effects))?;

    Ok((plan.stdout, plan.stderr))
}

/// Answers `vis migrate <tool>` natively or hands the whole invocation to Node. Never returns.
pub(super) fn run(tool: &str, header: &str, flow: Flow, args: &[String], raw_args: &[OsString]) -> ! {
    match answer(tool, header, flow, args) {
        Ok((stdout, stderr)) => {
            write_streams("migrate", &stdout, &stderr);

            exit(0)
        }
        Err(reason) => crate::process::delegate_because(reason, crate::process::Kind::of(reason), raw_args),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GITLEAKS: Invocation = Invocation { word: "gitleaks", subcommands: &["detect", "protect"] };

    fn rewrite(text: &str) -> String {
        GITLEAKS.replace_all(text, |_| "X".to_owned())
    }

    #[test]
    fn only_the_tool_and_the_two_flags_are_answered() {
        let shape =
            |words: &[&str]| parse(&words.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>(), "gitleaks");

        assert!(shape(&["migrate", "gitleaks"]).is_some());
        assert!(shape(&["migrate", "gitleaks", "--dry-run", "--yes"]).is_some_and(|shape| shape.dry_run && shape.yes));
        assert!(shape(&["migrate", "gitleaks", "-y"]).is_some_and(|shape| shape.yes));

        for words in [
            &["migrate", "gitleaks", "--dry-run", "--dry-run"][..],
            &["migrate", "gitleaks", "--yes", "-y"],
            &["migrate", "gitleaks", "--dry-run=true"],
            &["migrate", "gitleaks", "--no-dry-run"],
            &["migrate", "gitleaks", "--force"],
            &["migrate", "gitleaks", "--"],
            &["migrate", "gitleaks", "extra"],
            &["migrate", "secretlint"],
            &["migrate"],
        ] {
            assert!(shape(words).is_none(), "{words:?}");
        }
    }

    #[test]
    fn an_invocation_runs_to_the_end_of_the_command() {
        assert_eq!(rewrite("gitleaks detect --source . && echo done"), "X&& echo done");
        assert_eq!(rewrite("gitleaks protect --staged -v\nnpm test"), "X\nnpm test");
        assert_eq!(rewrite("a; gitleaks; b | gitleaks x"), "a; X; b | X");
        assert_eq!(rewrite("gitleaks protect --staged\r\nnpm"), "X\nnpm", "the carriage return is swallowed");
    }

    #[test]
    fn a_subcommand_counts_only_on_a_word_boundary() {
        // `detectx` is no subcommand, so the group is skipped and the word alone is the match, with the rest swept up.
        assert_eq!(rewrite("gitleaks detectx y"), "X");
        assert_eq!(rewrite("gitleaks\tprotect;rest"), "X;rest");
        assert_eq!(rewrite("gitleaks\n  detect z"), "X");
        assert_eq!(rewrite("gitleaksx"), "gitleaksx");
        assert_eq!(rewrite("xgitleaks gitleaks_ _gitleaks 1gitleaks"), "xgitleaks gitleaks_ _gitleaks 1gitleaks");
        assert_eq!(rewrite("my-gitleaks"), "my-X");
    }

    #[test]
    fn a_later_match_is_found_after_a_refused_one() {
        assert_eq!(rewrite("gitleaksx gitleaks"), "gitleaksx X");
        assert_eq!(rewrite("gitleaks&&gitleaks detect"), "X&&X");
    }

    #[test]
    fn the_indent_comes_from_the_first_indented_line() {
        let indent = |text: &str| indent_for(Path::new("/nonexistent/package.json"), Some(text), false).unwrap();

        assert_eq!(indent("{\n  \"a\": 1\n}"), "  ");
        assert_eq!(indent("{\n\t\"a\": 1\n}"), "\t");
        assert_eq!(indent("{\r\n   \"a\": 1\r\n}"), "   ");
        assert_eq!(indent("{\"a\":1}"), "    ");
        assert_eq!(indent("{\n\"a\":1,\n \"b\":2}"), " ");
    }

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("vis-migrate-tool-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);

        fs::create_dir_all(&path).unwrap();

        path
    }

    #[test]
    fn a_file_that_cannot_be_staged_leaves_every_target_and_directory_as_it_was() {
        let directory = scratch("staging");
        let first = directory.join("a.json");

        fs::write(&first, "old").unwrap();

        let effects = vec![
            Effect::Write { path: first.clone(), contents: "new".to_owned(), mode: None },
            Effect::Write { path: directory.join("missing").join("b.json"), contents: "x".to_owned(), mode: None },
        ];

        assert!(apply(effects).is_err());
        assert_eq!(fs::read_to_string(&first).unwrap(), "old");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1, "no staged file is left behind");

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_backup_of_a_file_that_cannot_be_read_is_found_before_any_effect() {
        let directory = scratch("unreadable");
        let target = directory.join("a.json");

        fs::write(&target, "old").unwrap();

        let effects = vec![
            Effect::Write { path: target.clone(), contents: "new".to_owned(), mode: None },
            Effect::Backup { source: directory.join("gone.json") },
        ];

        assert!(apply(effects).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "old");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn the_effects_are_carried_out_in_order_and_keep_the_mode_they_were_asked_to() {
        let directory = scratch("order");
        let hook = directory.join("hook");

        fs::write(&hook, "old").unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o750)).unwrap();

        let effects = vec![
            Effect::Backup { source: hook.clone() },
            Effect::Write { path: hook.clone(), contents: "new".to_owned(), mode: Some(0o750) },
        ];

        apply(effects).unwrap();

        assert_eq!(fs::read_to_string(&hook).unwrap(), "new");
        assert_eq!(fs::read_to_string(directory.join("hook.bak")).unwrap(), "old");
        assert_eq!(fs::metadata(&hook).unwrap().permissions().mode() & 0o7777, 0o750);
        assert_eq!(fs::metadata(directory.join("hook.bak")).unwrap().permissions().mode() & 0o7777, 0o750);

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_file_rewritten_in_place_keeps_its_inode_and_mode_and_one_that_cannot_be_opened_stops_the_run_before_its_backup(
    ) {
        use std::os::unix::fs::MetadataExt;

        let directory = scratch("overwrite");
        let file = directory.join("package.json");

        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();

        let inode = fs::metadata(&file).unwrap().ino();

        apply(vec![
            Effect::Backup { source: file.clone() },
            Effect::Overwrite { path: file.clone(), contents: "new".to_owned() },
        ])
        .unwrap();

        assert_eq!(fs::read_to_string(&file).unwrap(), "new");
        assert_eq!(fs::read_to_string(directory.join("package.json.bak")).unwrap(), "old");
        assert_eq!(fs::metadata(&file).unwrap().ino(), inode);
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o7777, 0o640);

        fs::remove_file(directory.join("package.json.bak")).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();

        // Running as root, a read-only file still opens for writing, so the refusal cannot be observed.
        if fs::OpenOptions::new().write(true).open(&file).is_err() {
            let result = apply(vec![
                Effect::Backup { source: file.clone() },
                Effect::Overwrite { path: file.clone(), contents: "newer".to_owned() },
            ]);

            assert!(result.is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), "new");
            assert!(!directory.join("package.json.bak").exists(), "no backup is taken for a write that cannot happen");
        }

        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn the_summary_lists_only_what_happened() {
        let mut plan = Plan::default();

        plan.bump("gitleaks", Counter::RemovedPackage, 2);
        plan.bump("gitleaks", Counter::RewrittenScript, 3);
        plan.hook_configured();
        plan.manual_step("one");
        plan.manual_step("one");
        plan.warning("careful");
        plan.summary();

        assert_eq!(
            plan.stdout,
            "\u{2500}\u{2500} Migration Summary \u{2500}\u{2500}\n  Packages removed: 2\n  Scripts rewritten: 3\n  Pre-commit hook updated to use vis staged\n\nBy migration:\n  gitleaks: 2 package(s) removed, 3 script(s) rewritten\n\n\nManual steps required:\n  - one\n"
        );
        assert_eq!(plan.stderr, "Warnings:\n  - careful\n");
    }
}
