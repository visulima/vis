//! The recovery state of a `vis staged` run (`src/staged/recovery-state.ts`).
//!
//! A run that has a backup writes one JSON file next to the run lock before it changes anything, and removes it when it
//! drops the backup. A run that is killed leaves it behind, and the next run that holds the lock reports it. The two
//! implementations read each other's files, so the keys, the file names and the text of the report are the same as in
//! Node; a change here is a change there, and `version` goes up when the meaning of a field changes.
//!
//! Only a run that holds the run lock reads, writes or removes these files. Under the lock every file that is there
//! belongs to a run that is gone (a run removes its own before it lets go), whatever its pid says now.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::git::{describe_backup, Backup};

/// The format version this vis reads and writes.
pub(super) const VERSION: i64 = 1;

const PREFIX: &str = "vis-staged.state-";
const SUFFIX: &str = ".json";
const TEMPORARY_SUFFIX: &str = ".tmp";

/// How many paths a report names before it says how many more there are.
const LISTED_PATHS: usize = 10;

/// The last millisecond of the year 9999: later times have no four-digit year in a report.
const LAST_TIMESTAMP: i64 = 253_402_300_799_999;

/// What a run records.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct State {
    pub backup_commit: String,
    pub backup_ref: String,
    pub foreign_index: bool,
    pub hide_all: bool,
    pub hidden_paths: Vec<String>,
    pub index_tree: String,
    pub pid: i64,
    pub started_at: i64,
    pub unborn: bool,
    pub unstaged_paths: Vec<String>,
}

/// A state file of a run that did not finish.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Leftover {
    pub path: String,
    pub content: Content,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Content {
    State(State),
    Corrupt,
    Unreadable,
    /// A format this vis does not know.
    Version(i64),
}

/// The state file of the backup `reference` names: its id is the last part of the ref.
pub(super) fn state_path(git_directory: &Path, reference: &str) -> PathBuf {
    let id = reference.rsplit('/').next().unwrap_or(reference);

    git_directory.join(format!("{PREFIX}{id}{SUFFIX}"))
}

fn to_json(state: &State) -> Value {
    json!({
        "backupCommit": state.backup_commit,
        "backupRef": state.backup_ref,
        "foreignIndex": state.foreign_index,
        "hiddenPaths": state.hidden_paths,
        "hideAll": state.hide_all,
        "indexTree": state.index_tree,
        "pid": state.pid,
        "startedAt": state.started_at,
        "unborn": state.unborn,
        "unstagedPaths": state.unstaged_paths,
        "version": VERSION,
    })
}

/// Writes the state atomically: a temporary file in the same directory, flushed, then renamed over the final name, so a
/// reader never sees half a file. Leaves no temporary file behind when it fails.
pub(super) fn write(git_directory: &Path, state: &State) -> std::io::Result<PathBuf> {
    let path = state_path(git_directory, &state.backup_ref);
    let mut temporary = path.clone().into_os_string();

    temporary.push(TEMPORARY_SUFFIX);

    let temporary = PathBuf::from(temporary);
    let text = format!("{}\n", serde_json::to_string_pretty(&to_json(state)).map_err(std::io::Error::other)?);
    let written = (|| {
        // `create_new`: a leftover temporary file of another run is never overwritten.
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&temporary)?;

        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);

        fs::rename(&temporary, &path)
    })();

    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);

        return Err(error);
    }

    Ok(path)
}

/// Removes a state file. A file that is already gone is fine.
pub(super) fn remove(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn strings(value: &Value) -> Option<Vec<String>> {
    value.as_array()?.iter().map(|item| item.as_str().map(str::to_owned)).collect()
}

fn non_empty(value: &Value) -> Option<String> {
    value.as_str().filter(|text| !text.is_empty()).map(str::to_owned)
}

/// The state a file holds, or why it is not one.
pub(super) fn parse(text: &str) -> Content {
    let Ok(Value::Object(record)) = serde_json::from_str::<Value>(text) else { return Content::Corrupt };
    let Some(version) = record.get("version").and_then(Value::as_i64) else { return Content::Corrupt };

    if version != VERSION {
        return Content::Version(version);
    }

    let read = || -> Option<State> {
        let field = |name: &str| record.get(name);

        Some(State {
            backup_commit: non_empty(field("backupCommit")?)?,
            backup_ref: non_empty(field("backupRef")?)?,
            foreign_index: field("foreignIndex")?.as_bool()?,
            hide_all: field("hideAll")?.as_bool()?,
            hidden_paths: strings(field("hiddenPaths")?)?,
            index_tree: non_empty(field("indexTree")?)?,
            pid: field("pid")?.as_i64()?,
            started_at: field("startedAt")?.as_i64().filter(|time| (0..=LAST_TIMESTAMP).contains(time))?,
            unborn: field("unborn")?.as_bool()?,
            unstaged_paths: strings(field("unstagedPaths")?)?,
        })
    };

    read().map_or(Content::Corrupt, Content::State)
}

/// The state files of runs that did not finish, by name. Call it only while holding the run lock. Nothing is deleted
/// but the half-written temporary files of such runs, which never held a state.
pub(super) fn find_leftovers(git_directory: &Path) -> std::io::Result<Vec<Leftover>> {
    let mut names: Vec<String> = fs::read_dir(git_directory)?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with(PREFIX))
        .collect();

    names.sort();

    let mut leftovers = Vec::new();

    for name in names {
        let path = git_directory.join(&name);

        if name.ends_with(&format!("{SUFFIX}{TEMPORARY_SUFFIX}")) {
            let _ = fs::remove_file(&path);

            continue;
        }

        if !name.ends_with(SUFFIX) {
            continue;
        }

        let content = match fs::read(&path) {
            Ok(bytes) => String::from_utf8(bytes).map_or(Content::Corrupt, |text| parse(&text)),
            Err(_) => Content::Unreadable,
        };

        leftovers.push(Leftover { path: path.to_string_lossy().into_owned(), content });
    }

    Ok(leftovers)
}

/// A path as a shell reads it back: plain when it is made of safe characters, else in single quotes.
fn shell_quote(path: &str) -> String {
    let plain = !path.is_empty()
        && path.chars().all(|character| character.is_ascii_alphanumeric() || "_@%+=:,./-".contains(character));

    if plain {
        path.to_owned()
    } else {
        format!("'{}'", path.replace('\'', r"'\''"))
    }
}

fn list_paths(paths: &[String]) -> String {
    let shown = paths.iter().take(LISTED_PATHS).map(String::as_str).collect::<Vec<_>>().join(", ");

    if paths.len() > LISTED_PATHS {
        format!("{shown} and {} more", paths.len() - LISTED_PATHS)
    } else {
        shown
    }
}

/// `new Date(milliseconds).toISOString()` for a time from 1970 to the year 9999.
fn iso(milliseconds: i64) -> String {
    let seconds = milliseconds.div_euclid(1000);
    let milli = milliseconds.rem_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);

    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{milli:03}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// The one message a leftover is reported with, one fact to a line: what was left, which ref, the command that applies the backup and how
/// to delete the ref and the state. The Node `vis staged` prints the same text.
pub(super) fn describe_leftover(leftover: &Leftover) -> String {
    let quoted = shell_quote(&leftover.path);
    let path = &leftover.path;

    let state = match &leftover.content {
        Content::Version(version) => {
            return format!("The `vis staged` recovery state {path} has format version {version}, which this vis does not know, so it was left in place. Use a vis that reads it, or delete it with: rm {quoted}");
        }
        Content::Corrupt | Content::Unreadable => {
            let why = if leftover.content == Content::Unreadable { "cannot be read" } else { "is corrupt" };

            return format!("The `vis staged` recovery state {path} {why}, so it was left in place. Look at it, and delete it with: rm {quoted}");
        }
        Content::State(state) => state,
    };

    let backup = Backup {
        foreign_index: state.foreign_index,
        index_tree: state.index_tree.clone(),
        reference: state.backup_ref.clone(),
        sha: state.backup_commit.clone(),
        unborn: state.unborn,
    };
    let mut parts = vec![
        format!(
            "A previous `vis staged` run in this worktree did not finish (pid {}, started {}).",
            state.pid,
            iso(state.started_at)
        ),
        describe_backup(&backup),
    ];

    if state.hide_all {
        parts.push("It ran with --hide-all, which moved every unstaged change and untracked file into a stash entry (see git stash list).".to_owned());
    } else if !state.hidden_paths.is_empty() {
        parts.push(format!(
            "It took the unstaged changes of these files out of the working tree: {}.",
            list_paths(&state.hidden_paths)
        ));
    }

    if !state.unstaged_paths.is_empty() {
        parts.push(format!("Unstaged changes it left in the working tree: {}.", list_paths(&state.unstaged_paths)));
    }

    parts.push(format!("Nothing was restored automatically. Delete this record with: rm {quoted}"));

    parts.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> State {
        State {
            backup_commit: "a".repeat(40),
            backup_ref: "refs/worktree/vis-staged/1-2-abcdef".to_owned(),
            foreign_index: false,
            hide_all: false,
            hidden_paths: vec!["a b.txt".to_owned()],
            index_tree: "b".repeat(40),
            pid: 4242,
            started_at: 1_766_487_600_123,
            unborn: false,
            unstaged_paths: vec!["c.txt".to_owned(), "é.txt".to_owned()],
        }
    }

    fn directory(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("vis-state-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();

        path
    }

    #[test]
    fn a_state_survives_a_round_trip_through_its_file() {
        let git_directory = directory("round-trip");
        let path = write(&git_directory, &sample()).unwrap();

        assert_eq!(path, git_directory.join("vis-staged.state-1-2-abcdef.json"));
        assert_eq!(parse(&fs::read_to_string(&path).unwrap()), Content::State(sample()));
        assert_eq!(fs::read_dir(&git_directory).unwrap().count(), 1, "no temporary file is left");

        remove(&path).unwrap();
        remove(&path).unwrap();
        let _ = fs::remove_dir_all(&git_directory);
    }

    #[test]
    fn a_failed_write_is_an_error_and_leaves_nothing() {
        let missing = std::env::temp_dir().join(format!("vis-state-missing-{}", std::process::id()));

        assert!(write(&missing, &sample()).is_err());
        assert!(!missing.exists());
    }

    #[test]
    fn what_is_not_a_state_is_told_apart() {
        assert_eq!(parse("not json"), Content::Corrupt);
        assert_eq!(parse("[]"), Content::Corrupt);
        assert_eq!(parse("{}"), Content::Corrupt);
        assert_eq!(parse(r#"{"version":"1"}"#), Content::Corrupt);
        assert_eq!(parse(r#"{"version":2,"anything":true}"#), Content::Version(2));
        assert_eq!(parse(r#"{"version":1,"backupRef":"r"}"#), Content::Corrupt);
    }

    #[test]
    fn a_report_names_the_backup_the_command_and_how_to_delete() {
        let message = describe_leftover(&Leftover {
            path: "/repo/.git/vis-staged.state-1-2-abcdef.json".to_owned(),
            content: Content::State(sample()),
        });

        assert!(message.starts_with("A previous `vis staged` run in this worktree did not finish (pid 4242, started 2025-12-23T11:00:00.123Z)."), "{message}");
        assert!(message.contains("git reset --hard && git stash apply --index aaaaaaaa"), "{message}");
        assert!(message.contains("a b.txt"), "{message}");
        assert!(message.ends_with("Nothing was restored automatically. Delete this record with: rm /repo/.git/vis-staged.state-1-2-abcdef.json"), "{message}");
    }

    #[test]
    fn the_time_is_formatted_as_javascript_does() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(951_782_400_000), "2000-02-29T00:00:00.000Z");
        assert_eq!(iso(LAST_TIMESTAMP), "9999-12-31T23:59:59.999Z");
    }

    #[test]
    fn a_path_is_quoted_only_when_the_shell_would_split_it() {
        assert_eq!(shell_quote("/a/b-c_d.json"), "/a/b-c_d.json");
        assert_eq!(shell_quote("/a b/c"), "'/a b/c'");
        assert_eq!(shell_quote("/it's"), r"'/it'\''s'");
    }

    #[test]
    fn leftovers_are_found_by_name_and_a_half_written_file_is_swept() {
        let git_directory = directory("leftovers");

        fs::write(git_directory.join("vis-staged.state-1-1-aaaaaa.json"), "garbage").unwrap();
        fs::write(git_directory.join("vis-staged.state-1-1-aaaaaa.json.tmp"), "{").unwrap();
        fs::write(git_directory.join("vis-staged.lock"), "").unwrap();
        write(&git_directory, &sample()).unwrap();

        let found = find_leftovers(&git_directory).unwrap();

        assert_eq!(found.len(), 2);
        assert_eq!(found[0].content, Content::Corrupt);
        assert_eq!(found[1].content, Content::State(sample()));
        assert!(!git_directory.join("vis-staged.state-1-1-aaaaaa.json.tmp").exists());
        assert!(git_directory.join("vis-staged.state-1-1-aaaaaa.json").exists(), "a corrupt state is never deleted");

        let _ = fs::remove_dir_all(&git_directory);
    }
}
