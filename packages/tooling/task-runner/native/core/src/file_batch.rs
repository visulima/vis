//! The file listing, stats and content hashes the TypeScript side asks for in batches: `collectFiles`
//! (`src/utils.ts`), the incremental hasher, fingerprint capture and validation, and external inputs.
//!
//! [`list_files`] follows the rules of the JavaScript walker it replaces, in its order (each directory's names sorted
//! by byte, depth first), which differ from the task hasher's walk
//! in [`crate::file_hasher`]: the caller passes the names to skip, a name in that set is skipped whatever the entry
//! is (a directory, a file or a link), and a dangling link is left out. Symlinks are followed and listed under the
//! spelling of the link, and a directory that is one of its own ancestors is not entered again.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rayon::prelude::*;

use crate::file_hasher::hash_bytes;

/// What [`list_files`] found at the root.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    /// The root is a file; `files` is empty and the caller lists the root itself, in its own spelling.
    pub root_is_file: bool,
    pub files: Vec<String>,
}

/// The files below `root`, in directory order, depth first.
///
/// `root` is the path the file system is asked about; `spelling` is the normalised form the listed paths start
/// with (a path of `"."` lists bare names). A root that does not exist, or a directory that cannot be read, lists
/// nothing.
pub fn list_files(root: &str, spelling: &str, ignored: &[String]) -> Listing {
    let Ok(metadata) = fs::metadata(root) else {
        return Listing::default();
    };

    if metadata.is_file() {
        return Listing { root_is_file: true, files: Vec::new() };
    }

    let mut files = Vec::new();

    walk(Path::new(root), spelling, ignored, &mut Vec::new(), &mut files);

    Listing { root_is_file: false, files }
}

fn child_spelling(parent: &str, name: &str) -> String {
    if parent == "." {
        name.to_owned()
    } else if parent.ends_with('/') {
        format!("{parent}{name}")
    } else {
        format!("{parent}/{name}")
    }
}

fn walk(directory: &Path, spelling: &str, ignored: &[String], ancestors: &mut Vec<PathBuf>, files: &mut Vec<String>) {
    let Ok(real) = fs::canonicalize(directory) else {
        return;
    };

    if ancestors.contains(&real) {
        return;
    }

    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    // Owned names and types only: a `DirEntry` keeps its directory open on Unix, and holding one per level while
    // recursing would run a deep tree into the open-file limit.
    #[cfg_attr(windows, allow(unused_mut))]
    let mut entries: Vec<(std::ffi::OsString, Option<fs::FileType>)> =
        entries.flatten().map(|entry| (entry.file_name(), entry.file_type().ok())).collect();

    // Node's `readdir` returns names sorted by byte on Unix (libuv's `scandir` with `alphasort`, in the C locale) and in
    // the file system's own order on Windows, which `read_dir` lists them in too.
    #[cfg(not(windows))]
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    ancestors.push(real);

    for (name, file_type) in entries {
        let path = || directory.join(&name);
        let name = name.to_string_lossy();

        if ignored.iter().any(|ignored| *ignored == name) {
            continue;
        }

        let Some(file_type) = file_type else {
            continue;
        };
        let child = child_spelling(spelling, &name);

        if file_type.is_dir() {
            walk(&path(), &child, ignored, ancestors, files);
        } else if file_type.is_file() {
            files.push(child);
        } else if file_type.is_symlink() {
            let path = path();

            match fs::metadata(&path) {
                Ok(target) if target.is_file() => files.push(child),
                Ok(target) if target.is_dir() => walk(&path, &child, ignored, ancestors, files),
                _ => {}
            }
        }
    }

    ancestors.pop();
}

/// The content hash of each file, or `None` for one that cannot be read. Hashed in parallel; the order is the
/// order of `paths`.
pub fn hash_files(paths: &[String]) -> Vec<Option<String>> {
    paths.par_iter().map(|path| fs::read(path).ok().map(|content| hash_bytes(&content))).collect()
}

/// What `fs.stat` reports about a file, the fields the incremental hasher compares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FileStat {
    pub is_file: bool,
    /// Milliseconds since the epoch, computed as Node computes `mtimeMs`.
    pub mtime_ms: f64,
    pub size: f64,
}

/// The stat of each path, following links, or `None` for one that cannot be stat'ed.
pub fn stat_files(paths: &[String]) -> Vec<Option<FileStat>> {
    paths
        .par_iter()
        .map(|path| {
            let metadata = fs::metadata(path).ok()?;

            Some(FileStat { is_file: metadata.is_file(), mtime_ms: mtime_ms(&metadata), size: metadata.len() as f64 })
        })
        .collect()
}

/// `mtimeMs` as Node computes it from the modification time.
pub(crate) fn mtime_ms(metadata: &fs::Metadata) -> f64 {
    metadata.modified().ok().map_or(0.0, |modified| match modified.duration_since(UNIX_EPOCH) {
        Ok(since) => since.as_secs() as f64 * 1e3 + f64::from(since.subsec_nanos()) / 1e6,
        Err(before) => -(before.duration().as_secs() as f64 * 1e3 + f64::from(before.duration().subsec_nanos()) / 1e6),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("task-runner-file-batch-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        dir
    }

    #[test]
    fn lists_like_the_javascript_walker() {
        let root = scratch("list");

        fs::create_dir_all(root.join("src/deep")).unwrap();
        fs::create_dir_all(root.join("node_modules/x")).unwrap();
        fs::write(root.join("src/a.ts"), "a").unwrap();
        fs::write(root.join("src/deep/b.ts"), "b").unwrap();
        fs::write(root.join("node_modules/x/c.js"), "c").unwrap();
        fs::write(root.join("dist"), "a file named like an ignored directory").unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("src"), root.join("linked")).unwrap();
            std::os::unix::fs::symlink(root.join("missing"), root.join("dangling")).unwrap();
            std::os::unix::fs::symlink(&root, root.join("src/up")).unwrap();
        }

        let ignored = vec!["node_modules".to_owned(), "dist".to_owned()];
        let spelling = root.to_string_lossy().into_owned();
        let mut files = list_files(&spelling, &spelling, &ignored).files;

        files.sort();

        let mut expected = vec![format!("{spelling}/src/a.ts"), format!("{spelling}/src/deep/b.ts")];

        #[cfg(unix)]
        expected.extend([format!("{spelling}/linked/a.ts"), format!("{spelling}/linked/deep/b.ts")]);

        expected.sort();

        assert_eq!(files, expected);
        assert!(list_files(&format!("{spelling}/src/a.ts"), "x", &ignored).root_is_file);
        assert_eq!(list_files(&format!("{spelling}/nope"), "x", &ignored), Listing::default());

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn spells_children_of_the_current_directory_bare() {
        assert_eq!(child_spelling(".", "a"), "a");
        assert_eq!(child_spelling("/", "a"), "/a");
        assert_eq!(child_spelling("x/y", "a"), "x/y/a");
    }

    #[test]
    fn hashes_and_stats_in_order() {
        let root = scratch("hash");
        let file = root.join("f.txt");

        fs::write(&file, "content").unwrap();

        let paths = vec![file.to_string_lossy().into_owned(), root.join("missing").to_string_lossy().into_owned()];

        assert_eq!(hash_files(&paths), vec![Some(hash_bytes(b"content")), None]);

        let stats = stat_files(&paths);

        assert!(stats[0].is_some_and(|stat| stat.is_file && stat.size == 7.0 && stat.mtime_ms > 0.0));
        assert!(stats[1].is_none());

        fs::remove_dir_all(&root).unwrap();
    }
}
