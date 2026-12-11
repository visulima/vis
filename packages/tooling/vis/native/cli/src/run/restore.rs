//! Restoring the outputs of the tasks of a run in which every task hit the cache.
//!
//! Node restores a hit's outputs between the task's start line and its end line (`#applyCachedResult`): the archive
//! the entry holds is extracted and swapped into the tree, and a restore that fails is not an error. The task is
//! not run again, the tree stays as it was, and the cached output is replayed, in lines and summary exactly as for a
//! restore that worked (the status is `local-cache-kept-existing`, which prints and records as a hit). So a failed
//! restore needs no answer here, and [`Restores::run`] drops it as Node does.
//!
//! A restore has side effects, so everything this module cannot show to be what Node does is settled before the
//! first one, in [`Restores::plan`], and the run goes to Node when it is not:
//!
//! * the manifest of an entry that has an archive must be a list of plain paths below the workspace root (no `..`,
//!   no absolute path, no empty or `.` part) that do not reach the cache directory or `.vis`, where the summary is
//!   written. A manifest that is not valid JSON, or is missing, fails the restore before anything moves in Node and
//!   here alike, so it needs no check; a valid JSON value that is not a list of strings is Node's;
//! * in a run of several tasks, Node keys a task when it starts it, so a restore that finished before could change a
//!   later task's key, and two restores could swap the same path at once. Neither is possible when every restored
//!   path is inside its own task's project directory and no project directory is inside another one, which is what
//!   is required then. A run of one task has nothing to interfere with.

// Windows hands every config with outputs over before a restore is planned, so its checks are unused there.
#![cfg_attr(not(unix), allow(dead_code, unused_imports))]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use task_runner_core::{
    restore_outputs, RestoreOptions, RunTask, OUTPUTS_ARCHIVE_FILE as ARCHIVE, OUTPUTS_MANIFEST_FILE as MANIFEST,
};

use crate::process::reason;

use super::preflight::{decline, Gates};
use super::{Answer, Finished};

/// The restores a run of hits owes, in project order.
pub(super) struct Restores {
    root: PathBuf,
    /// The position of the task in the answer, and the entry directory that holds its archive.
    items: Vec<(usize, PathBuf)>,
}

/// A path as the manifest of an entry writes it: `path.relative` of the workspace root, so `/`-separated parts that
/// are neither empty nor `.` nor `..`.
fn is_plain_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

/// The paths of the manifest of `entry`: `Ok(None)` when it is absent or not valid JSON (the restore fails before
/// it moves anything), `Err(())` when it is JSON that is not a list of strings.
fn manifest_paths(entry: &Path) -> Result<Option<Vec<String>>, ()> {
    let Ok(text) = fs::read(entry.join(MANIFEST)) else { return Ok(None) };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&text) else { return Ok(None) };

    match value {
        serde_json::Value::Array(items) => items
            .into_iter()
            .map(|item| item.as_str().map(str::to_owned).ok_or(()))
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        _ => Err(()),
    }
}

/// Whether the manifest of `entry` is plain paths that `allowed` takes, so the entry may be restored by a run that cannot
/// be handed to Node any more. A manifest that is absent or not valid JSON fails the restore before it moves anything,
/// so it needs no check here.
pub(super) fn manifest_is_allowed(entry: &Path, allowed: impl Fn(&str) -> bool) -> bool {
    match manifest_paths(entry) {
        Err(()) => false,
        Ok(None) => true,
        Ok(Some(paths)) => paths.iter().all(|path| is_plain_relative(path) && allowed(path)),
    }
}

/// Whether `inner` is a path strictly below `outer`, both plain relative paths.
pub(super) fn is_below(inner: &str, outer: &str) -> bool {
    inner.strip_prefix(outer).is_some_and(|rest| rest.starts_with('/') && rest.len() > 1)
}

impl Restores {
    /// What the hits owe: the entries that hold an archive (an entry without one restores nothing, in Node and
    /// here), checked as the module documentation says. `None` hands the run to Node.
    pub(super) fn plan(gates: &Gates, tasks: &[RunTask], hits: &[Finished]) -> Option<Self> {
        let mut items = Vec::new();

        for (index, hit) in hits.iter().enumerate() {
            let entry = gates.cache.join(&hit.key.hash);

            if fs::metadata(entry.join(ARCHIVE)).is_ok() {
                items.push((index, entry));
            }
        }

        let restores = Self { root: gates.root.clone(), items };

        if restores.items.is_empty() {
            return Some(restores);
        }

        restores.check(gates, tasks)?;

        Some(restores)
    }

    /// The checks of the module documentation, which only unix runs: Windows hands every config with outputs over
    /// before it gets here.
    #[cfg(not(unix))]
    fn check(&self, _gates: &Gates, _tasks: &[RunTask]) -> Option<()> {
        decline(reason::RUN_OUTPUTS_RESTORE)
    }

    #[cfg(unix)]
    fn check(&self, gates: &Gates, tasks: &[RunTask]) -> Option<()> {
        // The summary is written after the restores; a `.vis` that cannot take it would hand the run over after the
        // first of them.
        if !super::miss::summary_is_writable(&gates.root) {
            return decline(reason::RUN_MISS_NOT_WRITABLE);
        }

        if self.is_safe(&gates.root, &gates.cache, tasks) {
            Some(())
        } else {
            decline(reason::RUN_OUTPUTS_RESTORE)
        }
    }

    #[cfg(unix)]
    fn is_safe(&self, root: &Path, cache: &Path, tasks: &[RunTask]) -> bool {
        let several = tasks.len() > 1;
        let protected = [root.join(".vis"), cache.to_path_buf()];

        if several
            && tasks
                .iter()
                .any(|task| tasks.iter().any(|other| task.id != other.id && is_below(&task.root, &other.root)))
        {
            return false;
        }

        for (index, entry) in &self.items {
            let Ok(paths) = manifest_paths(entry) else { return false };

            for path in paths.into_iter().flatten() {
                let absolute = root.join(&path);

                if !is_plain_relative(&path)
                    || protected.iter().any(|keep| absolute.starts_with(keep) || keep.starts_with(&absolute))
                    || (several && !is_below(&path, &tasks[*index].root))
                {
                    return false;
                }
            }
        }

        true
    }

    /// Restores each task's outputs, in project order, and adds the time it took to the task and to the run: Node ends a
    /// task's line after its restore. A task's end moves by what its own restore took, so its span and its duration
    /// agree, and the run's end by what all of them took, because the restores run one after the other. A restore
    /// that fails changes nothing the output or the summary shows.
    pub(super) fn run(&self, answer: &mut Answer) {
        let mut total = Duration::ZERO;

        for (index, entry) in &self.items {
            let began = Instant::now();
            let _ = restore_outputs(&self.root, entry, RestoreOptions::default());
            let took = began.elapsed();
            let task = &mut answer.tasks[*index];

            task.milliseconds += took.as_millis() as u64;
            task.ended += took;
            total += took;
        }

        answer.milliseconds += total.as_millis() as u64;
        answer.ended = answer.tasks.iter().map(|task| task.ended).fold(answer.ended + total, SystemTime::max);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn task(project: &str, root: &str) -> RunTask {
        RunTask {
            id: format!("{project}:build"),
            project: project.to_owned(),
            root: root.to_owned(),
            command: "true".to_owned(),
            outputs: Vec::new(),
            dependencies: Vec::new(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("vis-restore-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).expect("scratch directory");

        directory
    }

    /// A restore owed by each of `tasks`, whose entries hold `manifests` (`None`: no manifest file).
    fn owed(name: &str, manifests: &[Option<&str>]) -> (PathBuf, Restores) {
        let root = scratch(name);
        let mut items = Vec::new();

        for (index, manifest) in manifests.iter().enumerate() {
            let entry = root.join(format!("node_modules/.cache/vis/{index:032x}"));

            fs::create_dir_all(&entry).expect("entry");

            if let Some(text) = manifest {
                fs::write(entry.join(MANIFEST), text).expect("manifest");
            }

            items.push((index, entry));
        }

        (root.clone(), Restores { root, items })
    }

    fn is_safe(restores: &Restores, tasks: &[RunTask]) -> bool {
        restores.is_safe(&restores.root, &restores.root.join("node_modules/.cache/vis"), tasks)
    }

    #[test]
    fn a_manifest_path_is_plain_when_it_is_below_the_root_with_no_dot_part() {
        for path in ["a", "packages/p1/dist", "packages/p1/.hidden/x", "packages/p1/a b", "packages/p1/\u{e9}"] {
            assert!(is_plain_relative(path), "{path}");
        }

        for path in ["", ".", "..", "../x", "a/../b", "a/./b", "/abs", "a//b", "a/", "/", "a\\b"] {
            assert!(!is_plain_relative(path), "{path:?}");
        }
    }

    #[test]
    fn a_path_is_below_another_only_as_a_whole_part() {
        assert!(is_below("packages/p1/dist", "packages/p1"));
        assert!(!is_below("packages/p1", "packages/p1"));
        assert!(!is_below("packages/p1/", "packages/p1"));
        assert!(!is_below("packages/p10/dist", "packages/p1"));
        assert!(!is_below("packages", "packages/p1"));
    }

    #[test]
    fn a_single_task_may_restore_anywhere_below_the_root() {
        let tasks = [task("p1", "packages/p1")];
        let (_, restores) = owed("single", &[Some(r#"["packages/p1/dist","dist","other/x"]"#)]);

        assert!(is_safe(&restores, &tasks));
    }

    #[test]
    fn a_manifest_that_cannot_be_read_as_paths_is_node_s_unless_the_restore_fails_before_it_moves_anything() {
        let tasks = [task("p1", "packages/p1")];

        // Absent, or not JSON: the restore fails before it moves anything, in Node and here.
        for manifest in [None, Some("not json"), Some("")] {
            let (_, restores) = owed("unreadable", &[manifest]);

            assert!(is_safe(&restores, &tasks), "{manifest:?}");
        }

        // JSON that is not a list of strings.
        for manifest in ["{}", "null", "5", r#"["a",1]"#, r#"[["a"]]"#] {
            let (_, restores) = owed("not-a-list", &[Some(manifest)]);

            assert!(!is_safe(&restores, &tasks), "{manifest}");
        }
    }

    #[test]
    fn a_path_that_is_not_plain_or_reaches_the_cache_or_the_summary_is_node_s() {
        let tasks = [task("p1", "packages/p1")];

        for manifest in [
            r#"["."]"#,
            r#"["../x"]"#,
            r#"["/abs/x"]"#,
            r#"["a//b"]"#,
            r#"[".vis"]"#,
            r#"[".vis/last-summary.json"]"#,
            r#"["node_modules"]"#,
            r#"["node_modules/.cache"]"#,
            r#"["node_modules/.cache/vis"]"#,
            r#"["node_modules/.cache/vis/0123"]"#,
        ] {
            let (_, restores) = owed("protected", &[Some(manifest)]);

            assert!(!is_safe(&restores, &tasks), "{manifest}");
        }

        // A sibling of the cache is no part of it.
        let (_, restores) = owed("sibling", &[Some(r#"["node_modules/.cache/other","node_modules/.cache2","vis"]"#)]);

        assert!(is_safe(&restores, &tasks));
    }

    #[test]
    fn several_tasks_restore_only_inside_their_own_project() {
        let tasks = [task("p1", "packages/p1"), task("p2", "packages/p2")];

        let (_, inside) =
            owed("inside", &[Some(r#"["packages/p1/dist"]"#), Some(r#"["packages/p2/a","packages/p2/b/c"]"#)]);

        assert!(is_safe(&inside, &tasks));

        for manifest in [
            r#"["packages/p2/dist"]"#,
            r#"["packages/p1"]"#,
            r#"["packages"]"#,
            r#"["dist"]"#,
            r#"["packages/p10/dist"]"#,
        ] {
            let (_, outside) = owed("outside", &[Some(manifest), None]);

            assert!(!is_safe(&outside, &tasks), "{manifest}");
        }
    }

    #[test]
    fn several_tasks_with_one_project_inside_another_are_node_s() {
        let tasks = [task("outer", "packages/outer"), task("inner", "packages/outer/inner")];
        let (_, restores) = owed("nested", &[Some(r#"["packages/outer/dist"]"#), None]);

        assert!(!is_safe(&restores, &tasks));

        // The same two projects side by side are fine.
        let tasks = [task("outer", "packages/outer"), task("outer-inner", "packages/outer-inner")];

        assert!(is_safe(&restores, &tasks));
    }

    #[test]
    fn a_restore_that_fails_leaves_the_tree_as_it_was() {
        let (root, restores) = owed("run", &[Some(r#"["packages/p1/dist"]"#)]);
        let entry = &restores.items[0].1;

        fs::create_dir_all(root.join("packages/p1/dist")).expect("dist");
        fs::write(root.join("packages/p1/dist/a.js"), "kept").expect("file");
        // A corrupted archive: the restore fails and the tree stays.
        fs::write(entry.join(ARCHIVE), "garbage").expect("archive");

        let _ = restore_outputs(&root, entry, RestoreOptions::default());

        assert_eq!(fs::read_to_string(root.join("packages/p1/dist/a.js")).expect("kept"), "kept");
    }
}
