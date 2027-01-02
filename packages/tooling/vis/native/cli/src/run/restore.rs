//! Restoring the outputs of the tasks of a run in which every task hit the cache.
//!
//! Node restores a hit's outputs between the task's start line and its end line (`#applyCachedResult`): the archive
//! the entry holds is extracted and swapped into the tree, and a restore that fails is not an error. The task is
//! not run again, the tree stays as it was, and the cached output is replayed, in lines and summary exactly as for a
//! restore that worked (the status is `local-cache-kept-existing`, which prints and records as a hit). So a failed
//! restore needs no answer here, and [`Restores::run`] drops it as Node does.
//!
//! The exception is a restore that could not take its locks (another restore holds one, or the lock files cannot be made
//! or taken): Node runs the task instead of reporting a hit whose outputs are missing. So [`Restores::plan`] takes every
//! lock of every restore of the run, in the order a restore takes them, before the first restore, without waiting, and
//! [`Restores::run`] keeps them until the last one is done. A lock that is not available then sends the run to Node, which
//! waits for it and runs the task, with nothing restored here. Once the locks are held none can appear between two
//! restores, so a run is not handed over after a restore because of a lock: that would let Node key a task over outputs
//! this run put in place (an output inside the task's own inputs changes the key), and Node would answer another way.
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
    lock_restores, restore_outputs, restore_outputs_locked, RestoreLocks, RestoreOptions, RunTask,
    OUTPUTS_ARCHIVE_FILE as ARCHIVE, OUTPUTS_MANIFEST_FILE as MANIFEST,
};

use crate::process::reason;

use super::preflight::{decline, Gates};
use super::{Answer, Finished};

/// The restores a run of hits owes, in project order.
pub(super) struct Restores {
    /// Held from the check until the run's last restore is done, and then until this is dropped.
    locks: Option<RestoreLocks>,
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
    // The restorer reads the manifest as lossy UTF-8 (`read_manifest` of the core crate); reading it any other way would let
    // a text that it accepts, with an invalid byte in it, pass here unchecked.
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&String::from_utf8_lossy(&text)) else {
        return Ok(None);
    };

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
/// be handed to Node any more. A manifest file that is absent fails the restore before it moves anything, so it needs no
/// check; one that is there and cannot be read as a list of paths here is not restored, whatever the restorer would make
/// of it.
pub(super) fn manifest_is_allowed(entry: &Path, allowed: impl Fn(&str) -> bool) -> bool {
    match manifest_paths(entry) {
        Err(()) => false,
        Ok(None) => !entry.join(MANIFEST).exists(),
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

        let mut restores = Self { locks: None, root: gates.root.clone(), items };

        if restores.items.is_empty() {
            return Some(restores);
        }

        restores.check(gates, tasks)?;

        Some(restores)
    }

    /// The checks of the module documentation, which only unix runs: Windows hands every config with outputs over
    /// before it gets here.
    #[cfg(not(unix))]
    fn check(&mut self, _gates: &Gates, _tasks: &[RunTask]) -> Option<()> {
        decline(reason::RUN_OUTPUTS_RESTORE)
    }

    #[cfg(unix)]
    fn check(&mut self, gates: &Gates, tasks: &[RunTask]) -> Option<()> {
        // The summary is written after the restores; a `.vis` that cannot take it would hand the run over after the
        // first of them.
        if !super::miss::summary_is_writable(&gates.root) {
            return decline(reason::RUN_MISS_NOT_WRITABLE);
        }

        if !self.is_safe(&gates.root, &gates.cache, tasks) {
            return decline(reason::RUN_OUTPUTS_RESTORE);
        }

        self.take_locks()
    }

    /// Every lock of every restore, before the first restore. One that is not available is a run for Node, which waits
    /// for it and then runs the task, and nothing has been restored here yet.
    #[cfg(unix)]
    fn take_locks(&mut self) -> Option<()> {
        let entries: Vec<PathBuf> = self.items.iter().map(|(_, entry)| entry.clone()).collect();

        match lock_restores(&self.root, &entries) {
            Ok(locks) => {
                self.locks = Some(locks);

                Some(())
            }
            Err(_) => decline(reason::RUN_OUTPUTS_LOCKED),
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
    /// that fails changes nothing the summary shows: the locks are held, so it cannot fail for want of one, and the
    /// entry or swap failures it can have are Node's own kept-existing. One that is refused for a link above an output
    /// that leaves the workspace is the same, with a notice before the task's line.
    pub(super) fn run(&self, answer: &mut Answer) {
        let mut total = Duration::ZERO;

        for ((index, _), (took, refused)) in self.items.iter().zip(self.restore_each(|_| {})) {
            let task = &mut answer.tasks[*index];

            task.restore_refused = refused;
            task.milliseconds += took.as_millis() as u64;
            task.ended += took;
            total += took;
        }

        answer.milliseconds += total.as_millis() as u64;
        answer.ended = answer.tasks.iter().map(|task| task.ended).fold(answer.ended + total, SystemTime::max);
    }
}

impl Restores {
    /// Restores every entry in turn under the locks taken by the check, how long each took, and why one was refused (a
    /// link above its outputs leaves the workspace). `after_each` is called with the position of an entry once it is
    /// restored, which is how a test looks at the locks between two restores.
    fn restore_each(&self, mut after_each: impl FnMut(usize)) -> Vec<(Duration, Option<String>)> {
        debug_assert!(self.locks.is_some() || self.items.is_empty(), "the check takes the locks of every restore");

        self.items
            .iter()
            .enumerate()
            .map(|(position, (_, entry))| {
                let began = Instant::now();

                // Without the locks (the check did not take them) the restore takes its own, as `restore_outputs` does, rather
                // than leaving the tree as it was and reporting a hit.
                let restored = match &self.locks {
                    Some(locks) => restore_outputs_locked(&self.root, entry, RestoreOptions::default(), locks),
                    None => restore_outputs(&self.root, entry, RestoreOptions::default()),
                };
                let took = began.elapsed();
                let refused = restored.err().filter(|error| error.is_refused()).map(|error| error.reason());

                after_each(position);

                (took, refused)
            })
            .collect()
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
            target: "build".to_owned(),
            root: root.to_owned(),
            command: "true".to_owned(),
            outputs: Vec::new(),
            dependencies: Vec::new(),
        }
    }

    #[test]
    fn a_manifest_the_restorer_reads_is_checked_the_way_it_reads_it() {
        let entry = scratch("manifest-lossy");

        // An invalid byte in a name: the restorer decodes the manifest lossily and takes the list, so the check must too.
        fs::write(entry.join(MANIFEST), b"[\"a\xFF\", \".vis/last-summary.json\"]").expect("manifest");

        assert_eq!(manifest_paths(&entry), Ok(Some(vec!["a\u{FFFD}".to_owned(), ".vis/last-summary.json".to_owned()])));
        assert!(!manifest_is_allowed(&entry, |path| !path.starts_with(".vis")));

        // A manifest that is there and is no list of paths is not restored; one that is absent restores nothing anyway.
        fs::write(entry.join(MANIFEST), b"{not json").expect("manifest");
        assert!(!manifest_is_allowed(&entry, |_| true));
        fs::write(entry.join(MANIFEST), b"{}").expect("manifest");
        assert!(!manifest_is_allowed(&entry, |_| true));
        fs::remove_file(entry.join(MANIFEST)).expect("remove");
        assert!(manifest_is_allowed(&entry, |_| false));

        fs::write(entry.join(MANIFEST), br#"["packages/p/dist"]"#).expect("manifest");
        assert!(manifest_is_allowed(&entry, |path| path.starts_with("packages/p/")));
        assert!(!manifest_is_allowed(&entry, |path| path.starts_with("packages/q/")));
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

        (root.clone(), Restores { locks: None, root, items })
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
    fn the_locks_of_every_restore_are_held_from_the_check_to_the_end_of_the_run_and_given_back_after() {
        let root = scratch("held");
        let cache = root.join("node_modules/.cache/vis");
        let entries: Vec<PathBuf> = ["a", "b"]
            .iter()
            .map(|name| cache.join(format!("{:032x}", name.len() + name.as_bytes()[0] as usize)))
            .collect();

        for (name, entry) in ["a", "b"].iter().zip(&entries) {
            fs::create_dir_all(entry).expect("entry");
            fs::create_dir_all(root.join(format!("packages/{name}/dist"))).expect("dist");
            fs::write(root.join(format!("packages/{name}/dist/f")), format!("new-{name}")).expect("output");
            task_runner_core::write_outputs(&root, entry, &[format!("packages/{name}/dist")]).expect("stored");
            fs::write(root.join(format!("packages/{name}/dist/f")), "old").expect("older output");
        }

        let mut restores =
            Restores { locks: None, root: root.clone(), items: entries.iter().cloned().enumerate().collect() };

        // The step of the check that takes the locks, which the restores of the run then rely on.
        assert!(restores.take_locks().is_some());

        // Between the check and the end of the run no other taker gets any of the locks: not before the first restore, and
        // not between the first and the second, where a restore that took and gave back its own locks would leave a gap.
        assert!(lock_restores(&root, &entries).expect_err("held").is_busy());

        let mut looked = Vec::new();

        assert_eq!(
            restores.restore_each(|position| looked.push((position, lock_restores(&root, &entries).is_err()))).len(),
            2
        );
        assert_eq!(looked, [(0, true), (1, true)]);

        for name in ["a", "b"] {
            assert_eq!(
                fs::read_to_string(root.join(format!("packages/{name}/dist/f"))).expect("restored"),
                format!("new-{name}")
            );
        }

        drop(restores);

        // The run ends: the locks are free again, and nothing but the lock files is left in the cache directory.
        drop(lock_restores(&root, &entries).expect("free after the run"));
        assert_eq!(
            fs::read_dir(&cache)
                .expect("cache")
                .filter_map(Result::ok)
                .filter(|item| !item.file_name().to_string_lossy().starts_with('.'))
                .count(),
            2
        );
    }

    /// An answer for `count` hits, which `Restores::run` adds the times of its restores to.
    fn answer_of(count: usize) -> Answer {
        let now = SystemTime::now();
        let tasks = (0..count)
            .map(|index| Finished {
                key: task_runner_core::TaskKey {
                    id: format!("p{index}:build"),
                    target: "build".to_owned(),
                    hash: format!("{index:032x}"),
                    keyed: true,
                    details: Default::default(),
                    outputs: Vec::new(),
                },
                graph_index: index,
                status: super::super::Status::Hit,
                code: 0,
                terminal_output: String::new(),
                self_modified: Vec::new(),
                restore_skipped: None,
                restore_refused: None,
                cacheable: true,
                kept: false,
                started: now,
                ended: now,
                milliseconds: 0,
            })
            .collect();

        Answer {
            look: super::super::render::Look {
                colour: false,
                unicode: true,
                grouping: super::super::render::Grouping::Separators,
            },
            tasks,
            target: "build".to_owned(),
            started: now,
            ended: now,
            milliseconds: 0,
            arch: "arm64",
            platform: "darwin",
            node_version: "v22.0.0".to_owned(),
            dependencies: Vec::new(),
            batches: Vec::new(),
        }
    }

    #[test]
    fn a_restore_that_fails_leaves_the_tree_as_it_was() {
        let (root, mut restores) = owed("run", &[Some(r#"["packages/p1/dist"]"#)]);
        let entry = restores.items[0].1.clone();

        fs::create_dir_all(root.join("packages/p1/dist")).expect("dist");
        fs::write(root.join("packages/p1/dist/a.js"), "kept").expect("file");
        // A corrupted archive: the restore fails and the tree stays.
        fs::write(entry.join(ARCHIVE), "garbage").expect("archive");

        let mut answer = answer_of(1);

        assert!(restores.take_locks().is_some());
        restores.run(&mut answer);

        assert_eq!(fs::read_to_string(root.join("packages/p1/dist/a.js")).expect("kept"), "kept");
    }
}
