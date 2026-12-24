//! `vis cache prune [--keep-last <n>] [--max-age-days <days>] [--max-size <size>] [--cache-dir <dir>] [--scope <scope>]` —
//! the native fast path.
//!
//! Mirrors `runPrune` and `cachePruneExecute` in `src/commands/cache/{prune,handler}.ts` and the `removeOldEntries` of
//! the task runner's `Cache` (`task-runner/src/cache.ts`), whose result decides the message. The whole run is worked out
//! before anything is removed: which entries `--keep-last` drops, which the age limit (7 days when none is given) and the
//! size limit then drop, in the order Node visits them, and what the "Pruned" line reports. The binary answers only what
//! it can reproduce byte for byte, with the same files left on disk, and hands everything else to Node before it prints
//! or removes anything:
//!
//! - the flags of [`parse`], each once, with plain numbers (`--keep-last` a whole number, `--max-age-days` a decimal,
//!   `--max-size` a whole number of KB, MB, GB or TB) and a known `--scope`; a value Node would reject with an error,
//!   or that its number coercion reads differently, is Node's;
//! - the quiet context of the cache commands, a layout pail's header can be reproduced for, printable ASCII paths and a
//!   message that fits one line (the "Nothing to prune" text holds an em dash, which pail's wrap counts differently);
//! - entries that are plain directories or files, never a symbolic link, and a tree this process can remove in full
//!   (see [`crate::removal`]); a branch directory whose name is not UTF-8 is Node's too, because Node names its
//!   mangled path in a block of its own.
//!
//! A removal that fails anyway (a race, or a restriction no check sees) is handled as Node handles it. The age and
//! size limits swallow the error and the "Pruned" line comes from counting the entries again, so the line is built
//! from the directory as it is after the removals. `--keep-last` rejects with an error: the removals stop where Node's
//! stop and the run is handed to Node, which meets the same entry and reports it. What Node prints for the
//! directories this run had already finished is not reproduced then, because they are done by the time it runs.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::exit;

use crate::cache::dirs::{evict_directories, Scope};
use crate::cache::entries::{
    add_safe, collect_entries, has_backslash, is_sweep_candidate, mtime_ms, now_ms, sorted_entries, sum_directory_size,
    DEFAULT_MAX_CACHE_AGE,
};
use crate::cache::flags::{self, Arguments};
use crate::cache::format::format_bytes;
use crate::cache::quiet_workspace_root;
use crate::cache::settings::read_settings;
use crate::node_context::{output_settings_are_default, FirstRun};
use crate::output::write_streams;
use crate::pail::{Layout, Level};
use crate::removal::{removable_directory, removable_file};
use crate::text::is_ascii_graphic;

/// Nothing was removed. Its em dash is three bytes and one column, so it is printed only where it fits one line.
const NOTHING_TO_PRUNE: &str = "Nothing to prune \u{2014} all entries are within the configured limits.";

struct Request {
    cache_dir: Option<String>,
    scope: Scope,
    keep_last: Option<usize>,
    /// `--max-age-days` converted to milliseconds the way `handler.ts` does, in the same order of operations.
    max_age: Option<f64>,
    /// `--max-size` in bytes.
    max_size: Option<f64>,
}

/// One path to remove.
struct Removal {
    path: PathBuf,
    /// Dropped by `--keep-last`, whose removal failure Node does not swallow.
    keep_last: bool,
}

/// The "Pruned" or "Nothing to prune" line of one directory, worked out from what the plan expects to remove and
/// recounted from the directory itself when a removal fails.
struct Summary {
    directory: String,
    entries_before: usize,
    bytes_before: u64,
    removed: usize,
    reclaimed: u64,
}

enum Part {
    Text(String),
    Summary(Summary),
}

/// What a run prints (pail's info and success levels go to stdout, and prune prints no other level) and removes.
struct Plan {
    layout: Layout,
    parts: Vec<Part>,
    removals: Vec<Removal>,
    /// A directory was reported gone because an earlier removal of this run takes it away.
    gone_by_removal: bool,
}

/// Answer `vis cache prune` natively, or delegate to Node. Never returns.
pub fn run(args: &[String], raw: &[OsString]) -> ! {
    // The text is printed as typed, which a word that is not UTF-8 would not survive.
    let reply = if raw.iter().any(|argument| argument.to_str().is_none()) { None } else { plan(args) };

    let plan = match reply {
        Some(Reply::Plan(plan)) => plan,
        Some(Reply::Rejection(text)) => {
            write_streams("cache prune", "", &format!("{text}\n"));

            exit(1);
        }
        None => crate::process::delegate_because(
            "a `cache prune` shape the binary does not answer",
            crate::process::Kind::Parity,
            raw,
        ),
    };

    let (mut failed, mut keep_last_failed) = (false, false);
    // Where `--keep-last` failed: Node's `Promise.all` has tried every entry of that directory by then, and the
    // rejection ends the run before any age or size limit (or a later directory) is looked at.
    let mut failed_directory: Option<&Path> = None;

    for removal in &plan.removals {
        let path = &removal.path;

        if failed_directory.is_some_and(|directory| !removal.keep_last || path.parent() != Some(directory)) {
            break;
        }

        if (if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }).is_err() {
            failed = true;

            if removal.keep_last {
                keep_last_failed = true;
                failed_directory = path.parent();
            }
        }
    }

    // `--keep-last` rejects when a removal fails, which only Node can report.
    let stdout = if keep_last_failed { None } else { render(&plan, failed) };

    let Some(stdout) = stdout else {
        crate::process::delegate_because(
            "a removal failed, which only Node reports",
            crate::process::Kind::Parity,
            raw,
        );
    };

    write_streams("cache prune", &stdout, "");

    exit(0)
}

/// What the run prints. With `recount`, the "Pruned" line of each directory is rebuilt from the entries left on
/// disk, as `runPrune` does it, because a removal failed and the plan no longer says what happened. `None` when the
/// output can no longer be reproduced.
fn render(plan: &Plan, recount: bool) -> Option<String> {
    // A directory reported gone because its container was to be removed is not gone when that removal failed.
    if recount && plan.gone_by_removal {
        return None;
    }

    let mut stdout = String::new();

    for part in &plan.parts {
        match part {
            Part::Text(text) => stdout.push_str(text),
            Part::Summary(summary) if recount => {
                let after = collect_entries(&summary.directory)?;
                let bytes_after = after.iter().try_fold(0, |total, entry| add_safe(total, entry.size))?;

                stdout.push_str(&summary_message(
                    plan.layout,
                    summary.entries_before.saturating_sub(after.len()),
                    summary.bytes_before.checked_sub(bytes_after)?,
                )?);
            }
            Part::Summary(summary) => {
                stdout.push_str(&summary_message(plan.layout, summary.removed, summary.reclaimed)?)
            }
        }
    }

    Some(stdout)
}

/// The closing line of one directory. `None` for a "Nothing to prune" that pail wraps where this cannot reproduce it:
/// the em dash is one column and three bytes, and the line is printed only where both ways of counting fit it.
fn summary_message(layout: Layout, removed: usize, reclaimed: u64) -> Option<String> {
    if removed == 0 {
        if !layout.fits_one_line(NOTHING_TO_PRUNE) {
            return None;
        }

        return Some(layout.block(Level::Info, NOTHING_TO_PRUNE));
    }

    let noun = if removed == 1 { "y" } else { "ies" };

    Some(layout.block(Level::Success, &format!("Pruned {removed} entr{noun}, freed {}.", format_bytes(reclaimed)?)))
}

/// A whole number without a sign, a leading zero or an exponent, short enough for an exact conversion.
fn whole(value: &str) -> Option<u64> {
    let valid = !value.is_empty()
        && value.len() <= 9
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && (value == "0" || !value.starts_with('0'));

    valid.then(|| value.parse().ok()).flatten()
}

/// `--max-age-days`: a decimal without a sign, a leading zero or an exponent.
fn decimal(value: &str) -> Option<f64> {
    let (integer, fraction) =
        value.split_once('.').map_or((value, None), |(integer, fraction)| (integer, Some(fraction)));

    whole(integer)?;

    if fraction.is_some_and(|digits| {
        digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|byte| byte.is_ascii_digit())
    }) {
        return None;
    }

    value.parse().ok()
}

/// `parseBytes` of `@visulima/humanizer` for `<whole number>KB|MB|GB|TB` (powers of 1024), which is exact in a double.
fn size(value: &str) -> Option<f64> {
    let (digits, level) = ["KB", "MB", "GB", "TB"]
        .iter()
        .enumerate()
        .find_map(|(index, unit)| Some((value.strip_suffix(unit)?, index as i32 + 1)))?;
    let count = whole(digits).filter(|count| *count > 0)?;

    Some(count as f64 * 1024f64.powi(level))
}

/// Parses the arguments after `cache prune` with the tree `manifest.json` describes: the request, and the lines Node
/// prints for a token the command does not declare. `None` for a shape that is Node's.
fn parse(args: &[String]) -> Option<(Request, Option<String>)> {
    let Arguments { parsed, rejection } =
        flags::parse("prune", args, &[], &["cache-dir", "scope", "keep-last", "max-age-days", "max-size"], None)?;
    let request = Request {
        cache_dir: parsed.value("cache-dir").map(str::to_owned),
        scope: Scope::from_flag(parsed.value("scope"))?,
        keep_last: match parsed.value("keep-last") {
            None => None,
            Some(value) => Some(usize::try_from(whole(value)?).ok()?),
        },
        // `handler.ts` hands the days over as a number, and `prune.ts` multiplies them out: `days * 24 * 60 * 60 * 1000`.
        max_age: match parsed.value("max-age-days") {
            None => None,
            Some(value) => Some(decimal(value)? * 24.0 * 60.0 * 60.0 * 1000.0),
        },
        max_size: match parsed.value("max-size") {
            None => None,
            Some(value) => Some(size(value)?),
        },
    };

    Some((request, rejection))
}

/// What a native run ends with.
enum Reply {
    Plan(Plan),
    /// The lines Node prints on stderr for a token `cache prune` does not declare; the run exits 1.
    Rejection(String),
}

/// The reply when the invocation is native, or `None` to delegate.
fn plan(args: &[String]) -> Option<Reply> {
    let (request, rejection) = parse(args)?;
    let cwd = env::current_dir().ok()?;
    let root = quiet_workspace_root(&cwd, FirstRun::Checked)?;

    if io::stdout().is_terminal() || !output_settings_are_default() {
        return None;
    }

    let layout = Layout::detect(args)?;
    let settings = read_settings(&cwd, &root)?;

    // The context is checked as for an answer, so a run Node would print its own notices around is Node's.
    if let Some(text) = rejection {
        return Some(Reply::Rejection(text));
    }

    let directories = evict_directories(&root, request.cache_dir.as_deref(), request.scope, &settings)?;
    let mut plan = Plan { layout, parts: Vec::new(), removals: Vec::new(), gone_by_removal: false };

    for directory in &directories {
        if !is_ascii_graphic(directory) {
            return None;
        }

        if directories.len() > 1 {
            plan.parts.push(Part::Text(layout.block(Level::Info, &format!("# {directory}"))));
        }

        prune_directory(&request, directory, layout, &mut plan)?;
    }

    Some(Reply::Plan(plan))
}

/// `runPrune` for one directory.
fn prune_directory(request: &Request, directory: &str, layout: Layout, plan: &mut Plan) -> Option<()> {
    let base = Path::new(directory);

    // A directory an earlier one of this run removed (the branch container, once it has expired) is not there any more.
    let under_removal = plan.removals.iter().any(|removal| base.starts_with(&removal.path));
    let gone = fs::metadata(base).is_err() || under_removal;

    if gone {
        plan.gone_by_removal |= under_removal;
        plan.parts.push(Part::Text(layout.block(Level::Info, &format!("No cache directory to prune at {directory}"))));

        return Some(());
    }

    let before = collect_entries(directory)?;
    let mut dropped: Vec<String> = Vec::new();

    // `--keep-last` runs first, on the list newest first.
    if let Some(keep) = request.keep_last.filter(|keep| before.len() > *keep) {
        dropped.extend(before[keep..].iter().map(|entry| entry.hash.clone()));
    }

    let dropped_by_keep_last = dropped.len();

    expire(request, base, &mut dropped)?;

    let dropped_entries: Vec<_> = before.iter().filter(|entry| dropped.contains(&entry.hash)).collect();
    let removed = dropped_entries.len();
    let reclaimed = dropped_entries.iter().try_fold(0, |total, entry| add_safe(total, entry.size))?;

    for (index, name) in dropped.iter().enumerate() {
        let path = base.join(name);

        // `--keep-last` fails on a removal that does not work, and one that fails half-way cannot be handed back.
        let metadata = fs::symlink_metadata(&path).ok()?;
        let removable = !metadata.is_symlink()
            && if metadata.is_dir() { removable_directory(&path, base) } else { removable_file(&path, base) };

        if !removable {
            return None;
        }

        plan.removals.push(Removal { path, keep_last: index < dropped_by_keep_last });
    }

    // Checked now, so that a line this cannot reproduce goes to Node before anything is removed.
    summary_message(layout, removed, reclaimed)?;

    plan.parts.push(Part::Summary(Summary {
        directory: directory.to_owned(),
        entries_before: before.len(),
        bytes_before: before.iter().try_fold(0, |total, entry| add_safe(total, entry.size))?,
        removed,
        reclaimed,
    }));

    Some(())
}

/// `removeOldEntries`: appends the names of the entries the age limit and then the size limit remove, in the order
/// `fs.readdir` lists them. `dropped` holds what `--keep-last` removed before, which is gone when Node looks again.
fn expire(request: &Request, base: &Path, dropped: &mut Vec<String>) -> Option<()> {
    let now = now_ms();
    let max_age = request.max_age.unwrap_or(DEFAULT_MAX_CACHE_AGE.as_secs_f64() * 1000.0);
    let mut kept: Vec<(f64, String, u64)> = Vec::new();

    for entry in sorted_entries(base)? {
        let file_name = entry.file_name();

        if !is_sweep_candidate(&file_name) {
            continue;
        }

        // A name Node reads back mangled, or joins into another path, names nothing it can stat.
        let name = file_name.to_str()?.to_owned();

        if has_backslash(&file_name) {
            return None;
        }

        if dropped.contains(&name) {
            continue;
        }

        if entry.file_type().ok()?.is_symlink() {
            return None;
        }

        let Ok(metadata) = fs::metadata(entry.path()) else {
            continue;
        };
        let modified = mtime_ms(&metadata);

        if now - modified > max_age {
            dropped.push(name);
        } else {
            // `getDirectorySize` reads a directory and counts nothing for any other kind of entry.
            let bytes = if metadata.is_dir() { sum_directory_size(&entry.path())? } else { 0 };

            kept.push((modified, name, bytes));
        }
    }

    if let Some(limit) = request.max_size {
        // Oldest first, the order of the listing kept between equal times.
        kept.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

        let mut total = kept.iter().try_fold(0, |sum, (_, _, bytes)| add_safe(sum, *bytes))? as f64;

        for (_, name, bytes) in kept {
            if total <= limit {
                break;
            }

            dropped.push(name);
            total -= bytes as f64;
        }
    }

    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(list: &[&str]) -> Vec<String> {
        list.iter().map(|argument| (*argument).to_owned()).collect()
    }

    #[test]
    fn parses_the_flags_it_answers() {
        let (request, rejection) = parse(&argv(&[
            "cache",
            "prune",
            "--keep-last",
            "30",
            "--max-age-days=1.5",
            "--max-size",
            "500MB",
            "--scope",
            "all",
        ]))
        .unwrap();

        assert_eq!(rejection, None);
        assert_eq!(request.keep_last, Some(30));
        assert_eq!(request.max_age, Some(129_600_000.0));
        assert_eq!(request.max_size, Some(524_288_000.0));
        assert!(request.scope == Scope::All);
    }

    /// A cache directory of `names` entries, each a directory holding one 10-byte file.
    fn scratch_cache(name: &str, entries: &[&str]) -> String {
        let directory = std::env::temp_dir().join(format!("vis-prune-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&directory);

        for entry in entries {
            fs::create_dir_all(directory.join(entry)).unwrap();
            fs::write(directory.join(entry).join("file"), "0123456789").unwrap();
        }

        directory.to_str().unwrap().to_owned()
    }

    fn summary_plan(directory: &str, removed: usize, reclaimed: u64) -> Plan {
        let layout = Layout { width: 200, colour: false };
        let entries = collect_entries(directory).unwrap();

        Plan {
            layout,
            parts: vec![Part::Summary(Summary {
                directory: directory.to_owned(),
                entries_before: entries.len(),
                bytes_before: entries.iter().map(|entry| entry.size).sum(),
                removed,
                reclaimed,
            })],
            removals: Vec::new(),
            gone_by_removal: false,
        }
    }

    #[test]
    fn the_pruned_line_reports_what_the_removals_did_not_what_the_plan_expected() {
        let directory = scratch_cache("recount", &["aaa", "bbb", "ccc"]);
        let plan = summary_plan(&directory, 2, 20);

        // The plan expected two entries to go, but only one of the removals worked.
        fs::remove_dir_all(Path::new(&directory).join("aaa")).unwrap();

        assert!(render(&plan, false).unwrap().contains("Pruned 2 entries, freed 20.0Bytes."));

        let recounted = render(&plan, true).unwrap();

        assert!(recounted.contains("Pruned 1 entry, freed 10.0Bytes."), "{recounted}");

        // Nothing went at all: the "nothing to prune" line, as Node counts it.
        fs::write(Path::new(&directory).join("zzz"), "").unwrap();
        fs::create_dir_all(Path::new(&directory).join("aaa")).unwrap();
        fs::write(Path::new(&directory).join("aaa/file"), "0123456789").unwrap();

        let untouched = summary_plan(&directory, 1, 10);

        assert!(render(&untouched, true).unwrap().contains("Nothing to prune"));

        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn a_container_reported_gone_is_handed_to_node_when_its_removal_failed() {
        let directory = scratch_cache("gone", &["aaa"]);
        let mut plan = summary_plan(&directory, 0, 0);

        plan.gone_by_removal = true;

        assert!(render(&plan, false).is_some());
        assert!(render(&plan, true).is_none());

        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn sizes_are_powers_of_1024() {
        assert_eq!(size("10KB"), Some(10_240.0));
        assert_eq!(size("1GB"), Some(1_073_741_824.0));
        assert_eq!(size("1TB"), Some(1_099_511_627_776.0));
    }

    #[test]
    fn rejects_what_it_does_not_declare_in_nodes_words() {
        let rejected = |shape: &[&str]| {
            let mut args = vec!["cache", "prune"];

            args.extend(shape);

            parse(&argv(&args)).unwrap().1.unwrap()
        };

        assert_eq!(rejected(&["--frobnicate"]), "Found unknown option \"--frobnicate\"");
        assert_eq!(
            rejected(&["--keep-las", "3"]),
            "Found unknown option \"--keep-las\", did you mean --keep-last?\nFound unknown argument \"3\""
        );
        assert_eq!(rejected(&["--dry-run"]), "Found unknown option \"--dry-run\"");
        assert_eq!(rejected(&["--keep-last", "3", "extra"]), "Found unknown argument \"extra\"");
    }

    #[test]
    fn declines_every_other_shape() {
        for shape in [
            &["cache", "prune", "--keep-last", "-1"][..],
            &["cache", "prune", "--keep-last", "1.5"],
            &["cache", "prune", "--keep-last", "01"],
            &["cache", "prune", "--keep-last", "1e3"],
            &["cache", "prune", "--keep-last", "abc"],
            &["cache", "prune", "--max-age-days", "1e3"],
            &["cache", "prune", "--max-age-days", ".5"],
            &["cache", "prune", "--max-age-days", "5."],
            &["cache", "prune", "--max-size", "0MB"],
            &["cache", "prune", "--max-size", "500mb"],
            &["cache", "prune", "--max-size", "500 MB"],
            &["cache", "prune", "--max-size", "1.5GB"],
            &["cache", "prune", "--max-size", "500"],
            &["cache", "prune", "--max-size", "500B"],
            &["cache", "prune", "--max-size", "bogus"],
            &["cache", "prune", "--scope", "bogus"],
            &["cache", "prune", "--keep-last", "1", "--keep-last", "2"],
            &["cache", "prune", "--keep-last"],
            &["cache", "prune", "--keep-last=", "--frobnicate"],
            &["cache", "prune", "--keep-last", "--scope", "all"],
            &["cache", "prune", "--cache-dir=-x"],
            &["cache", "prune", "--cache-dir", ""],
            &["cache", "prune", "--scope=all", "--scope=all"],
            &["cache", "prune", "--keep-last=1.5", "--frobnicate"],
            &["cache", "prune", "--cwd", "."],
            &["cache", "prune", "-q"],
            &["cache", "prune", "--frobnicate", "--debug"],
        ] {
            assert!(parse(&argv(shape)).is_none(), "{shape:?}");
        }
    }
}
