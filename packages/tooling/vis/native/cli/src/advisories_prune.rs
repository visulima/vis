//! `vis advisories prune --db <path> [--force] [--format json]` — the native fast path.
//!
//! Mirrors the Node handler (`src/commands/advisories/prune.ts`). With `--db` it never looks the cache directory up, so
//! the whole answer comes from the arguments and from what is on disk next to the named path:
//!
//! - without `--force` it removes nothing: a warning on stderr, a hint on stdout and, for `--format json`, one JSON line;
//! - with `--force` it removes the database file and its `-wal`, `-shm` and `-journal` companions, in that order, and
//!   reports it (`Removed <path>.`, or for `--format json` the list of the files the removal did not fail on).
//!
//! The binary answers only what it reproduces byte for byte, with the same files left on disk, and hands everything
//! else to Node before it prints or removes anything:
//!
//! - the flags of [`parse`], each once, with a path of printable ASCII without spaces (pail's wrap counts anything
//!   else differently); the run without `--db` is Node's, because it creates and reads the cache directory
//!   (`resolveAdvisoryDbPath`);
//! - the quiet context of the other commands that print pail blocks (see [`context_is_native`]) with a layout pail's
//!   header can be reproduced for;
//! - a target that is neither a file, a symbolic link nor absent (a directory is a failure Node swallows), whose
//!   removal this process cannot do (a read-only directory, a locked file), or that cannot be looked at. The checks
//!   run for all four targets before the first removal, so a hand-over never leaves half a database behind.
//!
//! A removal that fails anyway (a race) is handled as Node handles it: the handler swallows the error and the file is
//! left out of the list, which is exactly what this module does.

use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::exit;

use crate::cache::flags;
use crate::js::json_string;
use crate::node_context::context_is_native;
use crate::output::{write_streams_after_notice, Output};
use crate::pail::{Layout, Level};
use crate::removal::removable_file;
use crate::text::is_ascii_graphic;

/// What follows the database path in the name of each file the handler removes, in the order it visits them: the
/// SQLite write-ahead log, its shared-memory file and the rollback journal.
const COMPANIONS: [&str; 4] = ["", "-wal", "-shm", "-journal"];

struct Request {
    db: String,
    force: bool,
    json: bool,
}

/// The request, or `None` for a shape that is Node's. `args` is the full argv, so the first two words are
/// `advisories prune`.
fn parse(args: &[String]) -> Option<Request> {
    if args.len() < 4 || args[0] != "advisories" || args[1] != "prune" {
        return None;
    }

    let (mut db, mut format, mut force) = (None, None, false);
    let mut tokens = args.iter().skip(2);

    while let Some(token) = tokens.next() {
        let (name, inline) = flags::split(token);

        match name {
            "--db" => flags::take_value(&mut db, inline, &mut tokens)?,
            "--format" => flags::take_value(&mut format, inline, &mut tokens)?,
            // A boolean flag with a value (`--force=false`, `--force no`) is read another way.
            "--force" if inline.is_none() && !force => force = true,
            _ => return None,
        }
    }

    // Node keeps the value of an option declared as text as the text it was typed as, whatever it looks like (`123`,
    // `true` and `1e3` are paths), so only the characters pail's layout can reproduce are checked.
    let db = db.filter(|value| is_ascii_graphic(value))?;

    // Anything but `json` is the text output in Node; only the spellings the manifest names are answered.
    let json = match format {
        None | Some("table") => false,
        Some("json") => true,
        Some(_) => return None,
    };

    Some(Request { db: db.to_owned(), force, json })
}

/// The path of one of the four targets, as the handler builds it.
fn target(db: &str, companion: &str) -> PathBuf {
    PathBuf::from(format!("{db}{companion}"))
}

/// Whether `path` is something this process removes the way Node's `rm(path, { force: true })` does: absent (`force`
/// ignores that), or a file or a symbolic link it may unlink. Everything else is a shape only Node reports.
fn removable(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Err(error) => error.kind() == ErrorKind::NotFound,
        Ok(metadata) if metadata.file_type().is_file() || metadata.file_type().is_symlink() => {
            let parent =
                path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));

            removable_file(path, parent)
        }
        Ok(_) => false,
    }
}

/// `rm(path, { force: true })` for a target [`removable`] accepted: whether it did not fail. A missing file is not a
/// failure; any other error is swallowed by the handler and leaves the path out of its list.
fn remove(path: &Path) -> bool {
    match fs::remove_file(path) {
        Ok(()) => true,
        Err(error) => error.kind() == ErrorKind::NotFound,
    }
}

/// The request and layout of a run the binary answers, or `None` to delegate. Nothing is printed or removed here.
fn plan(args: &[String]) -> Option<(Request, Layout)> {
    let request = parse(args)?;

    if !context_is_native() {
        return None;
    }

    let layout = Layout::detect(args)?;

    // Every file is looked at before the first is removed, so a shape that has to go to Node does so untouched.
    if request.force && !COMPANIONS.iter().all(|companion| removable(&target(&request.db, companion))) {
        return None;
    }

    Some((request, layout))
}

/// The output of a run; with `--force` the files are removed first.
fn run_plan(request: &Request, layout: Layout) -> Output {
    let mut output = Output::default();
    let db = json_string(&request.db);

    if !request.force {
        output.say(layout, Level::Warning, &format!("Prune is destructive. Will remove: {}", request.db));
        output.say(layout, Level::Info, "Re-run with --force to proceed.");

        if request.json {
            output.stdout.push_str(&format!("{{\"dbPath\":{db},\"reason\":\"needs --force\",\"removed\":false}}\n"));
        }

        return output;
    }

    let removed: Vec<String> = COMPANIONS
        .iter()
        .map(|companion| target(&request.db, companion))
        .filter(|path| remove(path))
        .map(|path| json_string(&path.to_string_lossy()))
        .collect();

    if request.json {
        output.stdout.push_str(&format!("{{\"dbPath\":{db},\"files\":[{}],\"removed\":true}}\n", removed.join(",")));
    } else {
        output.say(layout, Level::Success, &format!("Removed {}.", request.db));
    }

    output
}

/// Answers `vis advisories prune --db <path>` natively or hands the whole invocation to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let Some((request, layout)) = plan(args) else {
        crate::process::delegate_because(
            "an `advisories prune` shape the binary does not answer",
            crate::process::Kind::Parity,
            raw_args,
        )
    };

    let output = run_plan(&request, layout);

    // The warning (stderr) is the first thing Node writes, so a log that merges the two streams sees it before the hint.
    write_streams_after_notice("advisories prune", &output.stderr, &output.stdout, "");

    exit(output.exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    fn request(words: &[&str]) -> Option<(String, bool, bool)> {
        parse(&argv(words)).map(|request| (request.db, request.force, request.json))
    }

    #[test]
    fn parse_accepts_the_native_shapes_in_either_flag_form() {
        let db = "/tmp/a/db.sqlite";

        assert_eq!(request(&["advisories", "prune", "--db", db]), Some((db.to_owned(), false, false)));
        assert_eq!(
            request(&["advisories", "prune", "--db=/tmp/a/db.sqlite", "--force"]),
            Some((db.to_owned(), true, false))
        );
        assert_eq!(
            request(&["advisories", "prune", "--force", "--format", "json", "--db", db]),
            Some((db.to_owned(), true, true))
        );
        assert_eq!(
            request(&["advisories", "prune", "--format=table", "--db", "rel/db.sqlite"]),
            Some(("rel/db.sqlite".to_owned(), false, false))
        );
    }

    #[test]
    fn parse_delegates_every_other_shape() {
        let cases: [&[&str]; 18] = [
            // No `--db`: the default path creates and reads the cache directory.
            &["advisories", "prune"],
            &["advisories", "prune", "--force"],
            &["advisories", "prune", "--format", "json"],
            &["advisories", "prune", "--db"],
            &["advisories", "prune", "--db", ""],
            &["advisories", "prune", "--db", "-x"],
            &["advisories", "prune", "--db", "/a", "--db", "/b"],
            &["advisories", "prune", "--db", "/a", "--force", "--force"],
            &["advisories", "prune", "--db", "/a", "--force=false"],
            &["advisories", "prune", "--db", "/a", "--format", "yaml"],
            &["advisories", "prune", "--db", "/a", "--format", "JSON"],
            &["advisories", "prune", "--db", "/a", "--format"],
            &["advisories", "prune", "--db", "/a", "--cwd", "/x"],
            &["advisories", "prune", "--db", "/a", "extra"],
            &["advisories", "prune", "--db", "/a b"],
            &["advisories", "prune", "--db", "/caf\u{e9}"],
            &["advisories", "prune", "--db", "/a\u{fffd}"],
            &["advisories", "status", "--db", "/a"],
        ];

        for words in cases {
            assert_eq!(request(words), None, "argv {words:?}");
        }
    }

    #[test]
    fn parse_keeps_a_path_that_looks_like_a_number_or_a_literal_as_text() {
        // Node reads each of these back as the same text (the parity suite runs the ones that matter).
        for value in ["1", "1.5", "0x10", "1e3", "+1", "true", "False", "null", "NaN", "Infinity", "undefined", "~/db"]
        {
            assert_eq!(
                request(&["advisories", "prune", "--db", value]).map(|request| request.0),
                Some(value.to_owned())
            );
        }
    }

    #[test]
    fn parse_delegates_a_dash_led_value() {
        for value in ["-1", "-x", "--"] {
            assert_eq!(request(&["advisories", "prune", "--db", value]), None, "--db {value}");
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("vis-advisories-prune-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();

        directory
    }

    #[test]
    fn removable_takes_absent_files_and_links_and_refuses_directories() {
        let root = scratch("removable");

        fs::write(root.join("file"), "x").unwrap();
        std::os::unix::fs::symlink("nowhere", root.join("dangling")).unwrap();
        fs::create_dir(root.join("directory")).unwrap();

        assert!(removable(&root.join("file")));
        assert!(removable(&root.join("dangling")));
        assert!(removable(&root.join("absent")));
        assert!(removable(&root.join("absent/below")));
        assert!(!removable(&root.join("directory")));
        // A file where a directory is expected: `ENOTDIR`, which Node reports in its own way.
        assert!(!removable(&root.join("file/below")));

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_forced_run_removes_the_four_files_and_lists_the_ones_that_did_not_fail() {
        let root = scratch("forced");
        let db = root.join("db.sqlite").to_string_lossy().into_owned();

        fs::write(&db, "x").unwrap();
        fs::write(format!("{db}-wal"), "x").unwrap();

        let layout = Layout { colour: false, width: 80 };
        let output = run_plan(&Request { db: db.clone(), force: true, json: true }, layout);

        assert_eq!(
            output.stdout,
            format!(
                "{{\"dbPath\":\"{db}\",\"files\":[\"{db}\",\"{db}-wal\",\"{db}-shm\",\"{db}-journal\"],\"removed\":true}}\n"
            )
        );
        assert_eq!(output.stderr, "");
        assert!(!Path::new(&db).exists() && !Path::new(&format!("{db}-wal")).exists());

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_unforced_run_prints_the_warning_and_the_hint_and_removes_nothing() {
        let root = scratch("unforced");
        let db = root.join("db.sqlite").to_string_lossy().into_owned();

        fs::write(&db, "x").unwrap();

        let layout = Layout { colour: false, width: 200 };
        let output = run_plan(&Request { db: db.clone(), force: false, json: true }, layout);

        assert!(
            output.stderr.contains("WARNING")
                && output.stderr.ends_with(&format!("Prune is destructive. Will remove: {db}\n"))
        );
        assert!(output.stdout.contains("Re-run with --force to proceed.\n"));
        assert!(output
            .stdout
            .ends_with(&format!("{{\"dbPath\":\"{db}\",\"reason\":\"needs --force\",\"removed\":false}}\n")));
        assert!(Path::new(&db).exists());

        fs::remove_dir_all(&root).unwrap();
    }
}
