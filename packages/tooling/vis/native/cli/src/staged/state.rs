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
/// The suffix of the patch file a Node run without a backup writes before it hides a hunk (`src/staged/recovery-state.ts`).
const PATCH_SUFFIX: &str = ".patch";

/// How many paths a report names before it says how many more there are.
const LISTED_PATHS: usize = 10;

/// The last millisecond of the year 9999: later times have no four-digit year in a report.
const LAST_TIMESTAMP: i64 = 253_402_300_799_999;

/// What a run records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct State {
    pub backup_commit: String,
    pub backup_ref: String,
    /// How many runs in a row found the working tree and the index equal to the backup ([`super::recover`]).
    pub clean_looks: i64,
    pub foreign_index: bool,
    pub hide_all: bool,
    pub hidden_paths: Vec<String>,
    pub index_tree: String,
    pub pid: i64,
    /// Hidden paths that recovery already put back once: a hunk the user removed again is not put back again.
    pub restored_paths: Vec<String>,
    pub started_at: i64,
    /// The process group of every task the run spawned, recorded when it was spawned.
    pub task_groups: Vec<i64>,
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
        "cleanLooks": state.clean_looks,
        "foreignIndex": state.foreign_index,
        "hiddenPaths": state.hidden_paths,
        "hideAll": state.hide_all,
        "indexTree": state.index_tree,
        "pid": state.pid,
        "restoredPaths": state.restored_paths,
        "startedAt": state.started_at,
        "taskGroups": state.task_groups,
        "unborn": state.unborn,
        "unstagedPaths": state.unstaged_paths,
        "version": VERSION,
    })
}

/// Writes the state atomically: a temporary file in the same directory, flushed, then renamed over the final name, so a
/// reader never sees half a file. Leaves no temporary file behind when it fails.
pub(super) fn write(git_directory: &Path, state: &State) -> std::io::Result<PathBuf> {
    write_to(&state_path(git_directory, &state.backup_ref), state)
}

/// [`write`] to the file `path` names, which is not always the one the backup ref gives.
pub(super) fn write_to(path: &Path, state: &State) -> std::io::Result<PathBuf> {
    let path = path.to_owned();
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
            // A file from before the restore rules has none of the three: it has had no look, put nothing back and spawned no group.
            clean_looks: match field("cleanLooks") {
                None => 0,
                Some(count) => count.as_i64().filter(|count| *count >= 0)?,
            },
            foreign_index: field("foreignIndex")?.as_bool()?,
            hide_all: field("hideAll")?.as_bool()?,
            hidden_paths: strings(field("hiddenPaths")?)?,
            index_tree: non_empty(field("indexTree")?)?,
            pid: field("pid")?.as_i64()?,
            restored_paths: match field("restoredPaths") {
                None => Vec::new(),
                Some(paths) => strings(paths)?,
            },
            started_at: field("startedAt")?.as_i64().filter(|time| (0..=LAST_TIMESTAMP).contains(time))?,
            task_groups: match field("taskGroups") {
                None => Vec::new(),
                Some(groups) => groups
                    .as_array()?
                    .iter()
                    .map(|group| group.as_i64().filter(|group| *group > 1))
                    .collect::<Option<_>>()?,
            },
            unborn: field("unborn")?.as_bool()?,
            unstaged_paths: strings(field("unstagedPaths")?)?,
        })
    };

    read().map_or(Content::Corrupt, Content::State)
}

/// The state files of runs that did not finish, in the order to recover them: the newest run first (by `started_at`,
/// then by name, last first), then the files that hold no state, by name. Call it only while holding the run lock.
/// Nothing is deleted but the half-written temporary files of such runs, which never held a state.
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

    // `sort_by` is stable: what holds no state keeps the order of its names.
    let started = |leftover: &Leftover| match &leftover.content {
        Content::State(state) => Some(state.started_at),
        _ => None,
    };

    leftovers.sort_by(|a, b| match (started(a), started(b)) {
        (Some(a_time), Some(b_time)) => b_time.cmp(&a_time).then_with(|| b.path.cmp(&a.path)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });

    Ok(leftovers)
}

/// Whether the git directory holds a patch file of unstaged changes that a run without a backup (`--no-stash`, `--diff`:
/// Node's, because this path never hides a hunk without a backup) did not put back, or the half-written file of one. Such a
/// file is reported by every run that holds the lock and is never touched by this one, so a run that finds one goes to
/// Node, which reports it (and sweeps the half-written file) before it changes anything.
pub(super) fn has_hidden_patch(git_directory: &Path) -> bool {
    fs::read_dir(git_directory).is_ok_and(|entries| {
        entries.filter_map(|entry| entry.ok()?.file_name().into_string().ok()).any(|name| {
            name.starts_with(PREFIX)
                && (name.ends_with(PATCH_SUFFIX) || name.ends_with(&format!("{PATCH_SUFFIX}{TEMPORARY_SUFFIX}")))
        })
    })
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

/// How many clean looks, in as many runs, end a leftover: the backup and the record are deleted by the second.
pub(super) const CLEAN_LOOKS_TO_DROP: i64 = 2;

/// What a run that holds the lock found when it looked at the working tree and the index of a leftover.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Look {
    /// Both trees equal the backup's. `looks` counts this look; the backup and the record are gone when `dropped`
    /// (`ref_error` is the reason when the record went and the ref could not).
    Clean { looks: i64, dropped: bool, ref_error: Option<String> },
    /// A task process group of a dead run still exists (`records` list them), so nothing was touched.
    Busy { groups: Vec<i64>, records: Vec<String> },
    /// The working tree or the index differs from the backup in these paths, so everything is kept.
    Dirty(Vec<String>),
    /// Git or the file system failed after files were put back, so everything is kept.
    Failed(String),
    /// The backup ref is gone or names another commit, so there is nothing to compare with.
    Missing,
    /// The run moved its unstaged changes into a stash entry (`--hide-all`), which is not restored from here.
    Untouched,
}

/// What recovering a leftover did, which is what its report tells.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Recovery {
    /// Hidden paths whose file is not what the run left and not what the backup holds: reported, never touched.
    pub left: Vec<String>,
    pub look: Look,
    /// Hidden paths whose unstaged changes were put back.
    pub restored: Vec<String>,
}

impl Recovery {
    pub(super) fn untouched() -> Self {
        Self { left: Vec::new(), look: Look::Untouched, restored: Vec::new() }
    }
}

/// The one message a leftover is reported with, one fact to a line: what was left, which ref, what was put back, what
/// was not and why, and what the look at the working tree found. The Node `vis staged` prints the same text.
pub(super) fn describe_leftover(leftover: &Leftover, recovery: &Recovery) -> String {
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

    let dropped = matches!(recovery.look, Look::Clean { dropped: true, ref_error: None, .. });
    let backup = Backup {
        foreign_index: state.foreign_index,
        index_tree: state.index_tree.clone(),
        reference: state.backup_ref.clone(),
        sha: state.backup_commit.clone(),
        unborn: state.unborn,
    };
    let mut parts = vec![format!(
        "A previous `vis staged` run in this worktree did not finish (pid {}, started {}).",
        state.pid,
        iso(state.started_at)
    )];

    // A backup that was just deleted is not "preserved", and its restore command would fail.
    if !dropped {
        parts.push(describe_backup(&backup));
    }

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

    if !recovery.restored.is_empty() {
        parts.push(format!("Put back the unstaged changes of: {}.", list_paths(&recovery.restored)));
    }

    if !recovery.left.is_empty() {
        parts.push(format!(
            "Not put back: the file is not what the run left behind, cannot be written back byte for byte, or was already settled (a task, a filter or you changed it, it is deleted or no plain file, or an earlier look or a newer leftover dealt with it): {}. The backup holds their content from before the run.",
            list_paths(&recovery.left)
        ));
    }

    let delete_record = format!("Delete this record with: rm {quoted}");

    parts.push(match &recovery.look {
        Look::Clean { looks, dropped, ref_error } => {
            let matches = format!("Clean look {looks} of {CLEAN_LOOKS_TO_DROP}: the working tree and the index match the backup.");

            match (dropped, ref_error) {
                (false, _) => format!("{matches} The next run that holds the lock looks again, and deletes the backup and this record if both still match."),
                (true, None) => format!("{matches} Deleted the backup ref {} and this record.", state.backup_ref),
                (true, Some(error)) => format!(
                    "{matches} Deleted this record, but not the backup ref {0} ({error}). Delete it with: git update-ref -d {0}",
                    state.backup_ref
                ),
            }
        }
        Look::Busy { groups, records } => format!(
            "Task processes of a run that did not finish may still be writing (process group {}), so nothing was put back and nothing was deleted. The next run that holds the lock tries again. To stop waiting for them, delete the record that lists them: rm {}",
            groups.iter().map(i64::to_string).collect::<Vec<_>>().join(", "),
            records.iter().map(|record| shell_quote(record)).collect::<Vec<_>>().join(" ")
        ),
        Look::Dirty(paths) => format!(
            "The working tree or the index differs from the backup in: {}. The backup and this record were kept. {delete_record}",
            list_paths(paths)
        ),
        Look::Failed(message) => format!("Could not look at the working tree and the index ({message}). The backup and this record were kept. {delete_record}"),
        Look::Missing => format!(
            "The backup ref {} is gone or names another commit, so nothing was restored. {delete_record}",
            state.backup_ref
        ),
        Look::Untouched => format!("Nothing was restored automatically. {delete_record}"),
    });

    parts.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> State {
        State {
            backup_commit: "a".repeat(40),
            backup_ref: "refs/worktree/vis-staged/1-2-abcdef".to_owned(),
            clean_looks: 0,
            foreign_index: false,
            hide_all: false,
            hidden_paths: vec!["a b.txt".to_owned()],
            index_tree: "b".repeat(40),
            pid: 4242,
            restored_paths: Vec::new(),
            started_at: 1_766_487_600_123,
            task_groups: Vec::new(),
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
        let message = describe_leftover(
            &Leftover {
                path: "/repo/.git/vis-staged.state-1-2-abcdef.json".to_owned(),
                content: Content::State(sample()),
            },
            &Recovery::untouched(),
        );

        assert!(message.starts_with("A previous `vis staged` run in this worktree did not finish (pid 4242, started 2025-12-23T11:00:00.123Z)."), "{message}");
        assert!(message.contains("git reset --hard && git stash apply --index aaaaaaaa"), "{message}");
        assert!(message.contains("a b.txt"), "{message}");
        assert!(message.ends_with("Nothing was restored automatically. Delete this record with: rm /repo/.git/vis-staged.state-1-2-abcdef.json"), "{message}");
    }

    #[test]
    fn a_count_of_looks_is_optional_and_a_whole_number() {
        let text = |count: &str| {
            let mut value = to_json(&sample());

            match count {
                "absent" => {
                    value.as_object_mut().unwrap().remove("cleanLooks");
                }
                other => {
                    value["cleanLooks"] = serde_json::from_str(other).unwrap();
                }
            }

            value.to_string()
        };

        assert_eq!(parse(&text("absent")), Content::State(sample()));
        assert_eq!(
            parse(
                r#"{"version":1,"backupRef":"r","backupCommit":"c","indexTree":"t","foreignIndex":false,"hideAll":false,"unborn":false,"hiddenPaths":[],"unstagedPaths":[],"pid":1,"startedAt":0}"#
            ),
            Content::State(State {
                backup_ref: "r".to_owned(),
                backup_commit: "c".to_owned(),
                index_tree: "t".to_owned(),
                pid: 1,
                started_at: 0,
                hidden_paths: Vec::new(),
                unstaged_paths: Vec::new(),
                ..sample()
            })
        );
        assert_eq!(parse(&text("1")), Content::State(State { clean_looks: 1, ..sample() }));
        assert_eq!(parse(&text("-1")), Content::Corrupt);
        assert_eq!(parse(&text("\"1\"")), Content::Corrupt);
    }

    #[test]
    fn the_outcome_of_a_recovery_is_told_in_the_words_node_uses() {
        let path = "/repo/.git/vis-staged.state-1-2-abcdef.json";
        let leftover = Leftover {
            path: path.to_owned(),
            content: Content::State(State { hidden_paths: vec!["a.txt".to_owned(), "b.txt".to_owned()], ..sample() }),
        };
        let first = describe_leftover(
            &leftover,
            &Recovery {
                left: vec!["b.txt".to_owned()],
                look: Look::Clean { looks: 1, dropped: false, ref_error: None },
                restored: vec!["a.txt".to_owned()],
            },
        );

        assert!(first.contains("Put back the unstaged changes of: a.txt.\n"), "{first}");
        assert!(first.contains("Not put back: the file is not what the run left behind, cannot be written back byte for byte, or was already settled (a task, a filter or you changed it, it is deleted or no plain file, or an earlier look or a newer leftover dealt with it): b.txt. The backup holds their content from before the run.\n"), "{first}");
        assert!(first.contains("Backup is preserved under"), "{first}");
        assert!(first.ends_with("Clean look 1 of 2: the working tree and the index match the backup. The next run that holds the lock looks again, and deletes the backup and this record if both still match."), "{first}");

        let second = describe_leftover(
            &leftover,
            &Recovery {
                left: Vec::new(),
                look: Look::Clean { looks: 2, dropped: true, ref_error: None },
                restored: Vec::new(),
            },
        );

        assert!(!second.contains("Backup is preserved"), "{second}");
        assert!(second.ends_with("Clean look 2 of 2: the working tree and the index match the backup. Deleted the backup ref refs/worktree/vis-staged/1-2-abcdef and this record."), "{second}");

        let dirty = describe_leftover(
            &leftover,
            &Recovery {
                left: Vec::new(),
                look: Look::Dirty(vec!["x.txt".to_owned(), "y.txt".to_owned()]),
                restored: Vec::new(),
            },
        );

        assert!(dirty.contains(&format!("differs from the backup in: x.txt, y.txt. The backup and this record were kept. Delete this record with: rm {path}")), "{dirty}");

        let missing =
            describe_leftover(&leftover, &Recovery { left: Vec::new(), look: Look::Missing, restored: Vec::new() });

        assert!(missing.contains("is gone or names another commit, so nothing was restored."), "{missing}");

        let busy = describe_leftover(
            &leftover,
            &Recovery {
                left: Vec::new(),
                look: Look::Busy { groups: vec![41, 42], records: vec![path.to_owned()] },
                restored: Vec::new(),
            },
        );

        assert!(busy.contains(&format!("may still be writing (process group 41, 42), so nothing was put back and nothing was deleted. The next run that holds the lock tries again. To stop waiting for them, delete the record that lists them: rm {path}")), "{busy}");

        let failed = describe_leftover(
            &leftover,
            &Recovery { left: Vec::new(), look: Look::Failed("boom".to_owned()), restored: vec!["a.txt".to_owned()] },
        );

        assert!(failed.contains(&format!("Could not look at the working tree and the index (boom). The backup and this record were kept. Delete this record with: rm {path}")), "{failed}");

        let stuck = describe_leftover(
            &leftover,
            &Recovery {
                left: Vec::new(),
                look: Look::Clean { looks: 2, dropped: true, ref_error: Some("locked".to_owned()) },
                restored: Vec::new(),
            },
        );

        assert!(stuck.contains("Deleted this record, but not the backup ref refs/worktree/vis-staged/1-2-abcdef (locked). Delete it with: git update-ref -d refs/worktree/vis-staged/1-2-abcdef"), "{stuck}");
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
    fn leftovers_come_newest_first_then_what_holds_no_state_and_a_half_written_file_is_swept() {
        let git_directory = directory("leftovers");

        fs::write(git_directory.join("vis-staged.state-1-1-aaaaaa.json"), "garbage").unwrap();
        fs::write(git_directory.join("vis-staged.state-1-1-aaaaaa.json.tmp"), "{").unwrap();
        fs::write(git_directory.join("vis-staged.lock"), "").unwrap();
        write(&git_directory, &sample()).unwrap();

        let found = find_leftovers(&git_directory).unwrap();

        assert_eq!(found.len(), 2);
        assert_eq!(found[0].content, Content::State(sample()));
        assert_eq!(found[1].content, Content::Corrupt);
        assert!(!git_directory.join("vis-staged.state-1-1-aaaaaa.json.tmp").exists());
        assert!(git_directory.join("vis-staged.state-1-1-aaaaaa.json").exists(), "a corrupt state is never deleted");

        let _ = fs::remove_dir_all(&git_directory);
    }

    #[test]
    fn a_patch_file_of_a_run_without_a_backup_is_told_from_every_other_file() {
        let git_directory = directory("patch");

        write(&git_directory, &sample()).unwrap();
        fs::write(git_directory.join("vis-staged.lock"), "").unwrap();
        fs::write(git_directory.join("a.patch"), "").unwrap();
        assert!(
            !has_hidden_patch(&git_directory),
            "a state, the lock and a patch that is not ours are no leftover patch"
        );

        fs::write(git_directory.join("vis-staged.state-1-1-aaaaaa.patch.tmp"), "").unwrap();
        assert!(has_hidden_patch(&git_directory));
        fs::remove_file(git_directory.join("vis-staged.state-1-1-aaaaaa.patch.tmp")).unwrap();

        fs::write(git_directory.join("vis-staged.state-1-1-aaaaaa.patch"), "").unwrap();
        assert!(has_hidden_patch(&git_directory));
        assert!(!has_hidden_patch(&git_directory.join("missing")));
        assert_eq!(find_leftovers(&git_directory).unwrap().len(), 1, "the state is found, the patch is not one");

        let _ = fs::remove_dir_all(&git_directory);
    }

    #[test]
    fn the_newest_run_is_recovered_first_and_a_tie_goes_to_the_later_name() {
        let git_directory = directory("order");
        let record = |id: &str, started_at: i64| State {
            backup_ref: format!("refs/worktree/vis-staged/{id}"),
            started_at,
            ..sample()
        };

        write(&git_directory, &record("9-1-aaaaaa", 1_000)).unwrap();
        write(&git_directory, &record("1-1-bbbbbb", 2_000)).unwrap();
        write(&git_directory, &record("1-1-cccccc", 2_000)).unwrap();

        let order: Vec<String> = find_leftovers(&git_directory)
            .unwrap()
            .iter()
            .map(|leftover| leftover.path.rsplit('/').next().unwrap().to_owned())
            .collect();

        assert_eq!(
            order,
            [
                "vis-staged.state-1-1-cccccc.json",
                "vis-staged.state-1-1-bbbbbb.json",
                "vis-staged.state-9-1-aaaaaa.json"
            ]
        );

        let _ = fs::remove_dir_all(&git_directory);
    }
}
