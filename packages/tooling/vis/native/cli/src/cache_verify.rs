//! `vis cache verify <task> [--cache-dir <dir>] [--scope shared|worktree|all] [--format table|json]` — the native
//! fast path.
//!
//! Mirrors `runVerify` in `src/commands/cache/verify.ts` and `cacheVerifyExecute` in `handler.ts`: the task index of
//! the first cache directory that knows the task names an entry, the entry's outputs are restored into a throwaway
//! workspace, and each restored file is compared with the live file at the same path by content hash, mode and
//! modification time (to the second, as the tar header keeps no more). Nothing here reads the network, the clock or
//! user JavaScript.
//!
//! The binary answers only what it can reproduce byte for byte, and hands everything else to Node before it prints
//! or writes anything:
//!
//! - the argument shapes of [`parse`], and the quiet context of the cache commands (CI, no terminal on stdout or
//!   stderr, a literal or absent `vis.config`, no Deno file), with pail's layout decidable for the table;
//! - a task index that is absent or a JSON object (an unreadable one is Node's), an entry whose hash is a plain
//!   name, and printable ASCII paths and names (pail wraps by UTF-16 units and `localeCompare` is the root
//!   collation only for those);
//! - a restore that works, and a restored file the walk can digest.
//!
//! # The restore writes into the cache directory
//!
//! `Cache.restoreOutputs` takes advisory locks under `<cache dir>/.outputs-locks` and stages the archive inside the
//! entry, so a restore that then fails (or that finds a name the binary hands over) would leave a trace before the
//! hand-over. The binary therefore restores **twice**: first a trial of the entry into a scratch workspace, through
//! symlinks to the entry's two files in a scratch cache directory, so that nothing outside the temporary directory is
//! written; the whole answer is worked out from that tree. Only when it is ready to print does it run the restore of
//! the real entry (into a second scratch workspace, thrown away), which leaves the lock directory exactly as Node's
//! restore does. A failure of that second restore (a lock another process holds for longer than the wait) is the one
//! hand-over that follows a write, and it leaves only what Node's own restore would leave.
//!
//! # The empty-directory gap
//!
//! Since the restore brings back empty directories, `walkAndDigest` (which lists regular files only) never looks at
//! them: an entry whose only output is an empty directory reports "no recorded outputs", and an empty directory that
//! is missing from the workspace is not drift. That is what Node does today, so it is what this does.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, IsTerminal};
use std::os::unix::fs::{symlink, MetadataExt};
use std::path::{Path, PathBuf};

use serde::ser::{Serialize, Serializer};
use serde_json::value::RawValue;
use task_runner_core::{
    digest_file, read_entry, read_task_index, restore_outputs, RestoreOptions, OUTPUTS_ARCHIVE_FILE,
    OUTPUTS_MANIFEST_FILE,
};

use crate::cache::dirs::{read_directories, Scope};
use crate::cache::entries::mtime_ms;
use crate::cache::flags::{self, Arguments};
use crate::cache::format::iso;
use crate::cache::quiet_workspace_root;
use crate::cache::settings::read_settings;
use crate::collation::{collate, root_collation};
use crate::js::{json_number, random_uuid};
use crate::node_context::{output_settings_are_default, FirstRun};
use crate::output::Output;
use crate::pail::{Layout, Level};
use crate::summary::json_text;
use crate::text::{is_ascii_graphic, is_ascii_printable};

const TASK_INDEX: &str = ".task-index.json";

/// What the user asked for.
struct Request {
    task_id: String,
    cache_dir: Option<String>,
    scope: Scope,
    json: bool,
}

/// The arguments after `cache verify`, read with the tree `manifest.json` describes, or `None` for a shape that is
/// Node's: one task id and at most one each of the three options, in either spelling. The command has a positional, so
/// a token it does not declare is its handler's and Node answers the run.
fn parse(args: &[String]) -> Option<Request> {
    let Arguments { parsed, rejection: None } =
        flags::parse("verify", args, &[], &["cache-dir", "format", "scope"], Some("taskId"))?
    else {
        return None;
    };

    let [task_id] = parsed.positionals("taskId")[..] else { return None };

    Some(Request {
        task_id: Some(task_id).filter(|id| is_ascii_graphic(id))?.to_owned(),
        cache_dir: parsed.value("cache-dir").map(str::to_owned),
        scope: Scope::from_flag(parsed.value("scope"))?,
        json: match parsed.value("format") {
            None | Some("table") => false,
            Some("json") => true,
            Some(_) => return None,
        },
    })
}

/// A file of the restored entry.
struct Cached {
    relative: String,
    hash: String,
    mode: u32,
    mtime_ms: f64,
}

/// `JSON.stringify` of a number.
struct Number(f64);

impl Serialize for Number {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        RawValue::from_string(json_number(self.0)).map_err(serde::ser::Error::custom)?.serialize(serializer)
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Expected {
    hash: String,
    mode: u32,
    mtime_ms: Number,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Actual {
    #[serde(skip_serializing_if = "Option::is_none")]
    hash: Option<String>,
    mode: u32,
    mtime_ms: Number,
}

/// One `VerifyDiff`.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Diff {
    #[serde(skip_serializing_if = "Option::is_none")]
    actual: Option<Actual>,
    expected: Expected,
    issues: Vec<&'static str>,
    relative_path: String,
}

/// `Math.floor(a / 1000) === Math.floor(b / 1000)`.
fn same_second(a: f64, b: f64) -> bool {
    (a / 1000.0).floor() == (b / 1000.0).floor()
}

/// `computeFileDiff`: how the live file differs from the restored one, `None` when it does not.
fn compare(file: &Cached, workspace: &Path) -> Option<Diff> {
    let live = workspace.join(&file.relative);
    let expected = || Expected { hash: file.hash.clone(), mode: file.mode, mtime_ms: Number(file.mtime_ms) };

    // `stat(...).catch(() => undefined)`: whatever keeps the path from being stat'ed is a missing file.
    let Ok(metadata) = fs::metadata(&live) else {
        return Some(Diff {
            actual: None,
            expected: expected(),
            issues: vec!["missing"],
            relative_path: file.relative.clone(),
        });
    };

    let live_hash = digest_file(&live).map(|(hash, _)| hash);
    let live_mode = metadata.mode() & 0o7777;
    let live_mtime = mtime_ms(&metadata);
    let mut issues = Vec::new();

    if live_hash.as_deref().unwrap_or("") != file.hash {
        issues.push("content");
    }

    if live_mode != file.mode {
        issues.push("mode");
    }

    if !same_second(live_mtime, file.mtime_ms) {
        issues.push("mtime");
    }

    if issues.is_empty() {
        return None;
    }

    Some(Diff {
        actual: Some(Actual { hash: live_hash, mode: live_mode, mtime_ms: Number(live_mtime) }),
        expected: expected(),
        issues,
        relative_path: file.relative.clone(),
    })
}

/// A directory made for this run and removed with it.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Option<Self> {
        let path = env::temp_dir().join(format!("vis-cache-verify-{}", random_uuid()?));

        fs::create_dir(&path).ok()?;

        Some(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `walkAndDigest` over a restored tree: its regular files in the order Node lists them (each directory sorted by
/// `localeCompare`, depth first), with their hash, mode and time. Directories are descended into and never listed, so
/// an empty one is not seen (see the module notes). `None` for a name or a file this cannot reproduce.
fn walk(root: &Path, directory: &Path, out: &mut Vec<Cached>) -> Option<()> {
    let mut items: Vec<(String, bool)> = Vec::new();

    for item in fs::read_dir(directory).ok()? {
        let item = item.ok()?;
        let kind = item.file_type().ok()?;

        // A link or another kind is neither a directory nor a file to `Dirent`, so it is skipped, and so is its name.
        if !(kind.is_dir() || kind.is_file()) {
            continue;
        }

        let name = item.file_name().into_string().ok()?;

        // `localeCompare` is the root collation for these only, and the path is printed (and wrapped) as text.
        if !is_ascii_printable(&name) || name.contains('\\') {
            return None;
        }

        items.push((name, kind.is_dir()));
    }

    if items.len() > 1 && !root_collation() {
        return None;
    }

    items.sort_by(|(a, _), (b, _)| collate(a, b));

    for (name, is_directory) in items {
        let path = directory.join(&name);

        if is_directory {
            walk(root, &path, out)?;

            continue;
        }

        let metadata = fs::metadata(&path).ok()?;
        // An unreadable restored file is a recorded hash of `""`, which Node then prints as `(none)`: left to Node.
        let (hash, _) = digest_file(&path)?;

        out.push(Cached {
            relative: path.strip_prefix(root).ok()?.to_str()?.to_owned(),
            hash,
            mode: metadata.mode() & 0o7777,
            mtime_ms: mtime_ms(&metadata),
        });
    }

    Some(())
}

/// The restored files of `entry` (in `cache_directory`), or `None` when Node must answer. An entry without an
/// archive restores nothing.
fn restored_files(cache_directory: &Path, hash: &str) -> Option<Vec<Cached>> {
    let entry = cache_directory.join(hash);
    let archive = entry.join(OUTPUTS_ARCHIVE_FILE);

    // `restoreOutputs` is a no-op for an entry with no archive, readable or not.
    if fs::metadata(&archive).is_err() {
        return Some(Vec::new());
    }

    // The trial: the entry's two files, linked into a scratch cache directory, so that the restore's locks and its
    // staging directory are made there.
    let trial = Scratch::new()?;
    let workspace = trial.0.join("workspace");
    let trial_entry = trial.0.join("cache").join(hash);

    fs::create_dir_all(&workspace).ok()?;
    fs::create_dir_all(&trial_entry).ok()?;
    symlink(&archive, trial_entry.join(OUTPUTS_ARCHIVE_FILE)).ok()?;
    symlink(entry.join(OUTPUTS_MANIFEST_FILE), trial_entry.join(OUTPUTS_MANIFEST_FILE)).ok()?;
    restore_outputs(&workspace, &trial_entry, RestoreOptions::default()).ok()?;

    let mut files = Vec::new();

    walk(&workspace, &workspace, &mut files)?;

    Some(files)
}

/// What Node's restore leaves in the cache directory (its locks), by restoring the real entry once more.
fn leave_restore_traces(cache_directory: &Path, hash: &str) -> Option<()> {
    let entry = cache_directory.join(hash);

    if fs::metadata(entry.join(OUTPUTS_ARCHIVE_FILE)).is_err() {
        return Some(());
    }

    let scratch = Scratch::new()?;

    restore_outputs(&scratch.0, &entry, RestoreOptions::default()).ok()
}

/// The hash the task index of `directory` holds for the task: `Some(None)` when the index does not name an entry
/// (absent, or an object without a usable hash), `None` when the index is one Node reads differently.
fn indexed_hash(directory: &Path, task_id: &str) -> Option<Option<String>> {
    if let Some(hash) = read_task_index(directory, task_id) {
        // The hash names a directory inside the cache directory, and Node's path join would normalise anything else.
        let plain = hash.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));

        return plain.then_some(Some(hash));
    }

    match fs::read(directory.join(TASK_INDEX)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(None),
        Err(_) => None,
        Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(serde_json::Value::Object(_)) => Some(None),
            _ => None,
        },
    }
}

/// `Cache.getByTaskId` over each directory in order: the first directory holding a complete entry for the task, and
/// its hash. `Some(None)` is no entry anywhere.
fn find_entry<'a>(directories: &'a [String], task_id: &str) -> Option<Option<(&'a str, String)>> {
    for directory in directories {
        let Some(hash) = indexed_hash(Path::new(directory), task_id)? else { continue };

        if read_entry(&Path::new(directory).join(&hash)).is_some() {
            return Some(Some((directory, hash)));
        }
    }

    Some(None)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Report<'a> {
    cached_file_count: usize,
    cache_directory: &'a str,
    diffs: &'a [Diff],
    hash: &'a str,
    status: &'a str,
    task_id: &'a str,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct NoOutputs<'a> {
    diffs: [Diff; 0],
    hash: &'a str,
    status: &'a str,
    task_id: &'a str,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct NoEntry<'a> {
    error: &'a str,
    searched_caches: &'a [String],
    task_id: &'a str,
}

/// `printVerifyDiffEntry`. `None` for a time `toISOString` prints differently.
fn render_diff(out: &mut String, diff: &Diff) -> Option<()> {
    let tag =
        if diff.issues.contains(&"missing") { "MISSING".to_owned() } else { diff.issues.join(",").to_uppercase() };

    out.push_str(&format!("  [{tag}] {}\n", diff.relative_path));

    let Some(actual) = diff.actual.as_ref().filter(|_| !diff.issues.contains(&"missing")) else { return Some(()) };
    let expected = &diff.expected;

    if diff.issues.contains(&"content") {
        let shown = if expected.hash.is_empty() { "(none)" } else { expected.hash.as_str() };

        out.push_str(&format!("    expected hash: {shown}\n"));
        out.push_str(&format!("    actual   hash: {}\n", actual.hash.as_deref().unwrap_or("(unreadable)")));
    }

    if diff.issues.contains(&"mode") {
        out.push_str(&format!("    expected mode: {:o}\n", expected.mode));
        out.push_str(&format!("    actual   mode: {:o}\n", actual.mode));
    }

    if diff.issues.contains(&"mtime") {
        out.push_str(&format!("    expected mtime: {}\n", iso(expected.mtime_ms.0)?));
        out.push_str(&format!("    actual   mtime: {}\n", iso(actual.mtime_ms.0)?));
    }

    Some(())
}

/// A pail block, wrapped as pail wraps it: for the text this command prints (printable ASCII and the em dash).
fn block(layout: Layout, level: Level, message: &str) -> Option<String> {
    layout.block_fitting_with_dash(level, message)
}

/// The output for the request, or `None` to delegate. Everything that decides is read before the real restore.
fn answer(args: &[String]) -> Option<Output> {
    let request = parse(args)?;
    let cwd = env::current_dir().ok()?;
    let root = quiet_workspace_root(&cwd, FirstRun::Checked)?;

    if io::stdout().is_terminal() || !output_settings_are_default() {
        return None;
    }

    // The JSON is written raw; the table is pail blocks.
    let layout = if request.json { None } else { Some(Layout::detect(args)?) };
    let settings = read_settings(&cwd, &root)?;
    let directories = read_directories(&root, request.cache_dir.as_deref(), request.scope, &settings)?;

    // `No cache directory resolved` is Node's, and so is every path that is not printable ASCII.
    if directories.is_empty() || !directories.iter().all(|directory| is_ascii_printable(directory)) {
        return None;
    }

    let task_id = request.task_id.as_str();
    let mut out = Output::default();

    let Some((directory, hash)) = find_entry(&directories, task_id)? else {
        out.exit_code = 1;

        match layout {
            None => {
                out.stdout = json_text(&NoEntry { error: "no-cached-entry", searched_caches: &directories, task_id })?;
            }
            Some(layout) => {
                let message = format!("No cached entry found for task \"{task_id}\". Run it once before verifying.");

                out.stderr = block(layout, Level::Error, &message)?;
            }
        }

        return Some(out);
    };

    let cache_directory = Path::new(directory);
    let files = restored_files(cache_directory, &hash)?;

    if files.is_empty() {
        match layout {
            None => out.stdout = json_text(&NoOutputs { diffs: [], hash: &hash, status: "no-outputs", task_id })?,
            Some(layout) => {
                let message = format!("Cached entry for {task_id} has no recorded outputs \u{2014} nothing to verify.");

                out.stdout = block(layout, Level::Info, &message)?;
            }
        }

        leave_restore_traces(cache_directory, &hash)?;

        return Some(out);
    }

    // Digesting the live files reads only; `workspaceRoot` is the root the context resolved.
    let diffs: Vec<Diff> = files.iter().filter_map(|file| compare(file, &root)).collect();

    match layout {
        None => {
            out.stdout = json_text(&Report {
                cached_file_count: files.len(),
                cache_directory: directory,
                diffs: &diffs,
                hash: &hash,
                status: if diffs.is_empty() { "ok" } else { "drift" },
                task_id,
            })?;
        }
        Some(layout) => {
            out.stdout.push_str(&block(layout, Level::Info, &format!("Verify {task_id}  (hash {hash})"))?);
            out.stdout.push('\n');
            out.stdout.push_str(&format!("  cache:      {directory}\n"));
            out.stdout.push_str(&format!("  files:      {}\n", files.len()));

            if diffs.is_empty() {
                out.stdout.push('\n');
                out.stdout.push_str(&block(
                    layout,
                    Level::Success,
                    "Cache restore is faithful \u{2014} all files match content, mode, and mtime.",
                )?);
            } else {
                out.stdout.push_str(&format!("  drift:      {} file(s)\n", diffs.len()));
                out.stdout.push('\n');

                for diff in &diffs {
                    render_diff(&mut out.stdout, diff)?;
                }
            }
        }
    }

    out.exit_code = i32::from(!diffs.is_empty());

    leave_restore_traces(cache_directory, &hash)?;

    Some(out)
}

/// Answers `vis cache verify` natively or hands the whole invocation to Node.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let Some(out) = answer(args) else {
        crate::process::delegate_because(
            "a `cache verify` shape or cache entry the binary does not answer",
            crate::process::Kind::Parity,
            raw_args,
        );
    };

    out.emit("cache verify")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(list: &[&str]) -> Vec<String> {
        list.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn only_the_plain_shapes_parse() {
        assert!(parse(&argv(&["cache", "verify", "app:build"])).is_some());
        assert!(parse(&argv(&["cache", "verify", "--format=json", "app:build", "--scope", "all", "--cache-dir", "x"]))
            .is_some());

        for shape in [
            &["cache", "verify"][..],
            &["cache", "verify", "a", "b"],
            &["cache", "verify", "a", "--format", "yaml"],
            &["cache", "verify", "a", "--scope", "bogus"],
            &["cache", "verify", "a", "--format"],
            &["cache", "verify", "a", "--format=json", "--format", "table"],
            &["cache", "verify", "a", "--cache-dir="],
            &["cache", "verify", "a", "--json"],
            &["cache", "verify", "--", "a"],
            &["cache", "verify", "a b"],
            &["cache", "verify", "caf\u{e9}"],
            &["cache", "verify", "a", "--frobnicate"],
            &["cache", "verify", "--frobnicate", "a"],
            &["cache", "verify", "a", "--format=json", "b"],
            &["cache", "verify", "a", "--cache-dir", "-x"],
            &["cache", "verify", "a", "--cwd", "."],
            &["cache", "verify", "a", "--no-color"],
            &["cache", "verify", "-5"],
            &["cache", "verify", ""],
        ] {
            assert!(parse(&argv(shape)).is_none(), "{shape:?}");
        }
    }

    #[test]
    fn times_compare_by_the_second_they_fall_in() {
        assert!(same_second(1_700_000_000_000.0, 1_700_000_000_999.5));
        assert!(!same_second(1_700_000_000_999.0, 1_700_000_001_000.0));
        assert!(same_second(-1.0, -999.0));
        assert!(!same_second(-1.0, 1.0));
    }

    #[test]
    fn a_diff_prints_its_tag_and_the_lines_of_each_issue() {
        let diff = Diff {
            actual: Some(Actual { hash: None, mode: 0o755, mtime_ms: Number(1_700_000_005_123.5) }),
            expected: Expected { hash: String::new(), mode: 0o644, mtime_ms: Number(1_700_000_000_000.0) },
            issues: vec!["content", "mode", "mtime"],
            relative_path: "dist/a.js".to_owned(),
        };
        let mut text = String::new();

        render_diff(&mut text, &diff).unwrap();

        assert_eq!(
            text,
            "  [CONTENT,MODE,MTIME] dist/a.js\n    expected hash: (none)\n    actual   hash: (unreadable)\n    expected mode: 644\n    actual   mode: 755\n    expected mtime: 2023-11-14T22:13:20.000Z\n    actual   mtime: 2023-11-14T22:13:25.123Z\n"
        );
    }

    #[test]
    fn a_missing_file_prints_one_line() {
        let diff = Diff {
            actual: None,
            expected: Expected { hash: "x".to_owned(), mode: 0o644, mtime_ms: Number(0.0) },
            issues: vec!["missing"],
            relative_path: "dist/a.js".to_owned(),
        };
        let mut text = String::new();

        render_diff(&mut text, &diff).unwrap();

        assert_eq!(text, "  [MISSING] dist/a.js\n");
    }

    #[test]
    fn the_json_of_a_diff_leaves_out_what_node_leaves_out() {
        let diff = Diff {
            actual: Some(Actual { hash: None, mode: 0o644, mtime_ms: Number(1_700_000_000_123.5) }),
            expected: Expected { hash: "h".to_owned(), mode: 0o644, mtime_ms: Number(1_700_000_000_000.0) },
            issues: vec!["content", "mtime"],
            relative_path: "a".to_owned(),
        };

        assert_eq!(
            json_text(&[diff]).unwrap(),
            "[\n  {\n    \"actual\": {\n      \"mode\": 420,\n      \"mtimeMs\": 1700000000123.5\n    },\n    \"expected\": {\n      \"hash\": \"h\",\n      \"mode\": 420,\n      \"mtimeMs\": 1700000000000\n    },\n    \"issues\": [\n      \"content\",\n      \"mtime\"\n    ],\n    \"relativePath\": \"a\"\n  }\n]\n"
        );
    }

    /// A scratch directory of its own, removed when the test ends.
    fn directory(name: &str) -> Scratch {
        let path = env::temp_dir().join(format!("vis-cache-verify-test-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();

        Scratch(path)
    }

    fn entry(cache: &Path, hash: &str, complete: bool) {
        fs::create_dir_all(cache.join(hash)).unwrap();
        fs::write(cache.join(hash).join("code"), "0").unwrap();

        if complete {
            fs::write(cache.join(hash).join(".commit"), "").unwrap();
        }
    }

    #[test]
    fn the_first_cache_directory_holding_a_complete_entry_wins() {
        let (first, second) = (directory("first"), directory("second"));

        fs::write(first.0.join(TASK_INDEX), r#"{"other":"aaaa"}"#).unwrap();
        fs::write(second.0.join(TASK_INDEX), r#"{"app:build":"bbbb"}"#).unwrap();
        entry(&second.0, "bbbb", true);

        let directories = [first.0.to_str().unwrap().to_owned(), second.0.to_str().unwrap().to_owned()];
        let (found, hash) = find_entry(&directories, "app:build").unwrap().unwrap();

        assert_eq!((found, hash.as_str()), (directories[1].as_str(), "bbbb"));

        // An entry without its `.commit` is not one, and the search goes on.
        fs::write(first.0.join(TASK_INDEX), r#"{"app:build":"aaaa"}"#).unwrap();
        entry(&first.0, "aaaa", false);

        assert_eq!(find_entry(&directories, "app:build").unwrap().unwrap().1, "bbbb");
        assert!(find_entry(&directories, "unknown").unwrap().is_none());
    }

    #[test]
    fn an_index_that_is_absent_is_no_entry_and_one_that_is_not_an_object_is_nodes() {
        let cache = directory("index");

        assert_eq!(indexed_hash(&cache.0, "app:build"), Some(None));

        for (text, answer) in [
            ("{}", Some(None)),
            (r#"{"app:build":""}"#, Some(None)),
            (r#"{"app:build":7}"#, Some(None)),
            ("{ not json", None),
            ("[]", None),
            ("\"text\"", None),
        ] {
            fs::write(cache.0.join(TASK_INDEX), text).unwrap();

            assert_eq!(indexed_hash(&cache.0, "app:build"), answer, "{text}");
        }

        // A hash that is not a plain name would be normalised by Node's path join.
        for hash in ["../x", "a/b", "a b", ".."] {
            fs::write(cache.0.join(TASK_INDEX), format!(r#"{{"app:build":"{hash}"}}"#)).unwrap();

            assert_eq!(indexed_hash(&cache.0, "app:build"), None, "{hash}");
        }

        fs::write(cache.0.join(TASK_INDEX), r#"{"app:build":"0123-abc_9"}"#).unwrap();

        assert_eq!(indexed_hash(&cache.0, "app:build"), Some(Some("0123-abc_9".to_owned())));
    }

    #[test]
    fn an_entry_without_an_archive_restores_nothing_and_leaves_no_traces() {
        let cache = directory("no-archive");

        entry(&cache.0, "cccc", true);

        assert!(restored_files(&cache.0, "cccc").unwrap().is_empty());
        assert!(leave_restore_traces(&cache.0, "cccc").is_some());
        assert!(!cache.0.join(".outputs-locks").exists());
    }

    #[test]
    fn a_restore_that_fails_leaves_the_cache_directory_as_it_was() {
        let cache = directory("failing");

        entry(&cache.0, "dddd", true);
        fs::write(cache.0.join("dddd").join(OUTPUTS_ARCHIVE_FILE), "not an archive").unwrap();
        fs::write(cache.0.join("dddd").join(OUTPUTS_MANIFEST_FILE), r#"["dist"]"#).unwrap();

        let before: Vec<_> = fs::read_dir(&cache.0).unwrap().map(|item| item.unwrap().file_name()).collect();

        assert!(restored_files(&cache.0, "dddd").is_none());

        let after: Vec<_> = fs::read_dir(&cache.0).unwrap().map(|item| item.unwrap().file_name()).collect();

        assert_eq!(before, after);
        assert!(fs::read_dir(cache.0.join("dddd")).unwrap().all(|item| !item
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".restore")));
    }
}
