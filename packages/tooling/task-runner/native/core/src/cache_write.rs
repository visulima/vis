//! Writer of a local cache entry for a task that has no outputs, producing the bytes
//! `Cache.put` (`src/cache.ts`) produces in TypeScript, so either side reads what the
//! other wrote: `<cache dir>/<hash>/` holds `code`, `terminalOutput` and an empty
//! `.commit`, nothing else (`Cache.put` also leaves exactly these three when the
//! outputs it is given resolve to no file). Outputs (`outputs.tar.br`) and trace
//! files (`fingerprint.json`, the task index) are not written here. Whether a run
//! is stored at all is the caller's decision, as it is in `task-orchestrator.ts`:
//! there it takes exit code `0`, caching on for the task, a hash, no warning the
//! task opted out of caching on, no abort, no input the task modified itself, and
//! outputs that are not `{ auto: true }` only.

use std::collections::hash_map::RandomState;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::cache_entry::is_hash;
use crate::outputs::{write_outputs, OutputsError};

/// Why an entry was not written. `Display` reads `cache write failed: <message>`, the text
/// `default-task-runner.ts` hands to `onDiagnostic` for a failed `Cache.put`.
#[derive(Debug)]
pub enum CacheWriteError {
    /// `hash` is not 32 lowercase hex characters, what the task hasher produces. It names a
    /// directory, so nothing else is accepted.
    InvalidHash(String),
    /// The file system call that failed (`mkdir`, `write` or `rename`), on `path`; a `rename` moved `from` there.
    Io { operation: &'static str, path: PathBuf, from: Option<PathBuf>, source: io::Error },
    /// The outputs could not be archived into the entry.
    Outputs(OutputsError),
}

impl CacheWriteError {
    /// The message without the `cache write failed: ` prefix, which a caller that adds its own uses.
    pub fn detail(&self) -> String {
        match self {
            Self::InvalidHash(hash) => format!("{hash:?} is not a task hash"),
            Self::Io { operation, path, from, source } => {
                crate::node_error::message(source, operation, path, from.as_deref())
            }
            Self::Outputs(error) => error.to_string(),
        }
    }

    /// The properties of the Node error a file system failure is, for a caller that rebuilds it; `None` otherwise.
    pub fn node_fields(&self) -> Option<crate::node_error::Fields> {
        match self {
            Self::Io { operation, path, from, source } => {
                Some(crate::node_error::fields(source, operation, path, from.as_deref()))
            }
            _ => None,
        }
    }
}

impl fmt::Display for CacheWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cache write failed: {}", self.detail())
    }
}

impl std::error::Error for CacheWriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidHash(_) => None,
            Self::Io { source, .. } => Some(source),
            Self::Outputs(error) => Some(error),
        }
    }
}

/// A written entry. A replaced entry is moved aside and removed on a thread of its own, as
/// `Cache.put` does not await the removal; dropping this detaches that thread and a leftover
/// `<hash>.trash-*` is reaped by the sweep (`Cache.removeOldEntries`).
pub struct WrittenEntry {
    cleanup: Option<JoinHandle<()>>,
}

impl WrittenEntry {
    /// Waits until the replaced entry, if there was one, is removed.
    pub fn wait_for_cleanup(self) {
        if let Some(cleanup) = self.cleanup {
            let _ = cleanup.join();
        }
    }
}

/// Stores a task that has no outputs under `<cache_dir>/<hash>/`, as `Cache.put` does
/// (`cache.ts`, `put`) for `outputs: []` without a fingerprint:
///
/// 1. `mkdir -p <cache_dir>/.tmp-<hash>-<uuid>` (mode `0777` under the umask);
/// 2. `code`, the exit code as decimal text with no newline, and `terminalOutput`, the
///    text as UTF-8 (an empty file when it is empty), then `.commit`, empty, last
///    (mode `0666` under the umask);
/// 3. `rename(<hash>, <hash>.trash-<uuid>)`, its failure ignored (the entry may be
///    absent), then `rename(.tmp-..., <hash>)`; when the second fails the first is undone;
/// 4. the trash directory is removed in the background.
///
/// Nothing is stamped: the mtime of the entry directory is the time of the second rename,
/// which the sweep reads. On any failure the temporary directory is removed and the old entry
/// is as it was.
///
/// `terminal_output` is text, as the TypeScript side always has a string: a caller that holds
/// bytes decides what an invalid sequence becomes before it gets here.
pub fn write_entry(
    cache_dir: &Path,
    hash: &str,
    code: i64,
    terminal_output: &str,
) -> Result<WrittenEntry, CacheWriteError> {
    write_entry_with(cache_dir, hash, code, terminal_output, |from, to| fs::rename(from, to))
}

/// [`write_entry`] with the rename as a parameter, which is how a test makes it fail.
fn write_entry_with(
    cache_dir: &Path,
    hash: &str,
    code: i64,
    terminal_output: &str,
    rename: impl Fn(&Path, &Path) -> io::Result<()>,
) -> Result<WrittenEntry, CacheWriteError> {
    if !is_hash(hash) {
        return Err(CacheWriteError::InvalidHash(hash.to_owned()));
    }

    let entry = cache_dir.join(hash);
    let temporary = cache_dir.join(format!(".tmp-{hash}-{}", unique_id()));

    let contents = EntryContents { code, terminal_output, fingerprint: None, outputs: None };

    match stage_and_swap(&entry, &temporary, &contents, &rename) {
        Ok(cleanup) => Ok(WrittenEntry { cleanup }),
        Err(error) => {
            // `removeEntry(temporaryDirectory)`: best effort.
            let _ = fs::remove_dir_all(&temporary);

            Err(error)
        }
    }
}

/// Everything a cache entry holds.
pub struct EntryContents<'a> {
    pub code: i64,
    pub terminal_output: &'a str,
    /// `fingerprint.json`, the serialised fingerprint of an auto-fingerprinted task.
    pub fingerprint: Option<&'a str>,
    /// The workspace root and the resolved, workspace-relative output paths to archive into the entry.
    pub outputs: Option<(&'a Path, &'a [String])>,
}

/// Stores a task under `<cache_dir>/<hash>/` as `Cache.put` does: [`write_entry`]'s staging and swap, with
/// `fingerprint.json` and the outputs archive (`outputs.tar.br` and `outputs-manifest.json`, see
/// [`write_outputs`]) in the staged entry too, all before `.commit`.
///
/// `hash` is any key `Cache.put`'s caller chose, as long as it names one entry directly inside the cache directory.
pub fn put_entry(cache_dir: &Path, hash: &str, contents: &EntryContents<'_>) -> Result<WrittenEntry, CacheWriteError> {
    // A colon names a drive or a stream on Windows only.
    if matches!(hash, "" | "." | "..") || hash.contains(['/', '\\', '\0']) || (cfg!(windows) && hash.contains(':')) {
        return Err(CacheWriteError::InvalidHash(hash.to_owned()));
    }

    let entry = cache_dir.join(hash);
    let temporary = cache_dir.join(format!(".tmp-{hash}-{}", unique_id()));

    match stage_and_swap(&entry, &temporary, contents, &|from: &Path, to: &Path| fs::rename(from, to)) {
        Ok(cleanup) => Ok(WrittenEntry { cleanup }),
        Err(error) => {
            let _ = fs::remove_dir_all(&temporary);

            Err(error)
        }
    }
}

fn stage_and_swap(
    entry: &Path,
    temporary: &Path,
    contents: &EntryContents<'_>,
    rename: &impl Fn(&Path, &Path) -> io::Result<()>,
) -> Result<Option<JoinHandle<()>>, CacheWriteError> {
    fs::create_dir_all(temporary).map_err(io_error("mkdir", temporary))?;

    write(&temporary.join("code"), contents.code.to_string().as_bytes())?;
    write(&temporary.join("terminalOutput"), contents.terminal_output.as_bytes())?;

    if let Some((workspace_root, paths)) = contents.outputs {
        if !paths.is_empty() {
            write_outputs(workspace_root, temporary, paths).map_err(CacheWriteError::Outputs)?;
        }
    }

    if let Some(fingerprint) = contents.fingerprint {
        write(&temporary.join("fingerprint.json"), fingerprint.as_bytes())?;
    }

    // The marker goes last: a reader that finds it finds a complete entry.
    write(&temporary.join(".commit"), b"")?;

    let mut trash = OsString::from(entry);

    trash.push(format!(".trash-{}", unique_id()));

    let trash = PathBuf::from(trash);
    // Any failure here is taken as "there was no entry", as `Cache.put` does; when it was
    // something else the next rename fails too and reports it.
    let had_existing = rename(entry, &trash).is_ok();

    if let Err(source) = rename(temporary, entry) {
        if had_existing {
            let _ = rename(&trash, entry);
        }

        return Err(CacheWriteError::Io {
            operation: "rename",
            path: entry.to_path_buf(),
            from: Some(temporary.to_path_buf()),
            source,
        });
    }

    if !had_existing {
        return Ok(None);
    }

    // A thread that cannot be started leaves the trash to the sweep.
    Ok(std::thread::Builder::new()
        .spawn(move || {
            let _ = fs::remove_dir_all(trash);
        })
        .ok())
}

fn write(path: &Path, content: &[u8]) -> Result<(), CacheWriteError> {
    fs::write(path, content).map_err(io_error("write", path))
}

fn io_error<'a>(operation: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> CacheWriteError + 'a {
    move |source| CacheWriteError::Io { operation, path: path.to_path_buf(), from: None, source }
}

/// A random-looking version 4 UUID, `randomUUID()` of the TypeScript side: the suffix of the
/// temporary and trash names, which only have to differ between writers. The standard library
/// has no random source of its own, so the two halves are hashes under a randomly keyed
/// `RandomState` of the process id, the clock and a counter.
pub(crate) fn unique_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_nanos());
    let counter = NEXT.fetch_add(1, Ordering::Relaxed);
    let half = |which: u8| {
        let mut hasher = RandomState::new().build_hasher();

        hasher.write_u32(std::process::id());
        hasher.write_u128(nanos);
        hasher.write_u64(counter);
        hasher.write_u8(which);

        hasher.finish()
    };
    let mut bytes = [half(0), half(1)].map(u64::to_be_bytes).concat();

    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;

    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();

    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache_entry::{lookup_entry, CacheEntry, CacheLookup};
    use crate::run_graph::NotReproducible;
    use std::cell::Cell;

    const HASH: &str = "0bf3560be734757197a4fee351196867";
    const OTHER: &str = "ffffffffffffffffffffffffffffffff";

    fn cache(name: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);

        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("cache-write-{name}-{}-{unique}", std::process::id()));

        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();

        names.sort();

        names
    }

    fn store(dir: &Path, code: i64, output: &str) {
        write_entry(dir, HASH, code, output).unwrap().wait_for_cleanup();
    }

    fn bytes(dir: &Path, file: &str) -> Vec<u8> {
        fs::read(dir.join(HASH).join(file)).unwrap()
    }

    fn hit(code: i64, output: &str) -> Result<CacheLookup, NotReproducible> {
        Ok(CacheLookup::Hit(CacheEntry { code, terminal_output: output.to_owned() }))
    }

    #[test]
    fn an_entry_is_exactly_code_terminal_output_and_commit() {
        let dir = cache("files");

        store(&dir, 0, "hello\nwarn\n");

        assert_eq!(names(&dir), [HASH]);
        assert_eq!(names(&dir.join(HASH)), [".commit", "code", "terminalOutput"]);
        assert_eq!(bytes(&dir, ".commit"), b"");
        assert_eq!(bytes(&dir, "code"), b"0");
        assert_eq!(bytes(&dir, "terminalOutput"), b"hello\nwarn\n");
        assert_eq!(lookup_entry(&dir, HASH), hit(0, "hello\nwarn\n"));
    }

    #[test]
    fn the_code_is_decimal_text_without_a_newline() {
        for (code, text) in [(0, "0"), (1, "1"), (130, "130"), (-1, "-1"), (i64::MAX, "9223372036854775807")] {
            let dir = cache("code");

            store(&dir, code, "");

            assert_eq!(bytes(&dir, "code"), text.as_bytes());
            assert_eq!(lookup_entry(&dir, HASH), hit(code, ""));
        }
    }

    #[test]
    fn no_output_is_an_empty_file() {
        let dir = cache("empty");

        store(&dir, 0, "");

        assert_eq!(names(&dir.join(HASH)), [".commit", "code", "terminalOutput"]);
        assert_eq!(bytes(&dir, "terminalOutput"), b"");
        assert_eq!(lookup_entry(&dir, HASH), hit(0, ""));
    }

    #[test]
    fn the_text_is_stored_byte_for_byte() {
        for output in [
            "no trailing newline",
            "line\r\nline\r\n",
            "mixed\r\nends\nand a lone\rreturn",
            "\n\n",
            "ünïcödé ✓ 日本語 🚀\n",
            "a\u{feff}b",
            "nul\0inside",
        ] {
            let dir = cache("text");

            store(&dir, 0, output);

            assert_eq!(bytes(&dir, "terminalOutput"), output.as_bytes(), "{output:?}");
            assert_eq!(lookup_entry(&dir, HASH), hit(0, output), "{output:?}");
        }
    }

    #[test]
    fn a_large_output_is_stored_whole() {
        let dir = cache("large");
        let output = "0123456789abcdef é\n".repeat(20_000);

        store(&dir, 3, &output);

        assert_eq!(bytes(&dir, "terminalOutput"), output.as_bytes());
        assert_eq!(lookup_entry(&dir, HASH), hit(3, &output));
    }

    #[test]
    fn the_cache_directory_is_created_with_its_parents() {
        let dir = cache("mkdir").join("node_modules").join(".cache").join("vis");

        store(&dir, 0, "x");

        assert_eq!(lookup_entry(&dir, HASH), hit(0, "x"));
    }

    #[test]
    fn an_existing_entry_is_replaced_and_nothing_is_left_behind() {
        let dir = cache("replace");

        store(&dir, 1, "old output");
        // What a stored run with outputs adds: gone with the entry it belonged to.
        fs::write(dir.join(HASH).join("outputs.tar.br"), b"archive").unwrap();
        fs::write(dir.join(HASH).join("fingerprint.json"), b"{}").unwrap();
        store(&dir, 0, "new output");

        assert_eq!(names(&dir), [HASH]);
        assert_eq!(names(&dir.join(HASH)), [".commit", "code", "terminalOutput"]);
        assert_eq!(lookup_entry(&dir, HASH), hit(0, "new output"));
    }

    #[test]
    fn other_entries_are_not_touched() {
        let dir = cache("siblings");

        store(&dir, 0, "x");
        write_entry(&dir, OTHER, 5, "other").unwrap().wait_for_cleanup();
        store(&dir, 0, "y");

        assert_eq!(names(&dir), [HASH, OTHER]);
        assert_eq!(lookup_entry(&dir, OTHER), hit(5, "other"));
    }

    #[test]
    fn a_failing_swap_leaves_the_old_entry_intact() {
        let dir = cache("swap-fails");

        store(&dir, 7, "old output");

        let calls = Cell::new(0);
        let failing = |from: &Path, to: &Path| {
            calls.set(calls.get() + 1);

            // The first rename moves the old entry aside, the second puts the new one in place.
            if calls.get() == 2 {
                Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
            } else {
                fs::rename(from, to)
            }
        };

        let error = write_entry_with(&dir, HASH, 0, "new output", failing).err().unwrap();

        assert!(error.to_string().starts_with("cache write failed: denied"), "{error}");
        // The undo is a third rename.
        assert_eq!(calls.get(), 3);
        assert_eq!(names(&dir), [HASH]);
        assert_eq!(names(&dir.join(HASH)), [".commit", "code", "terminalOutput"]);
        assert_eq!(lookup_entry(&dir, HASH), hit(7, "old output"));
    }

    #[test]
    fn a_failing_swap_without_an_old_entry_leaves_the_directory_empty() {
        let dir = cache("swap-fails-fresh");

        let error = write_entry_with(&dir, HASH, 0, "x", |from, to| {
            if to.file_name().unwrap() == HASH {
                Err(io::Error::other("disk full"))
            } else {
                fs::rename(from, to)
            }
        })
        .err()
        .unwrap();

        let message = error.to_string();

        assert!(message.starts_with("cache write failed: disk full, rename '"), "{message}");
        assert!(message.ends_with(&format!("' -> '{}'", dir.join(HASH).display())), "{message}");
        assert_eq!(names(&dir), Vec::<String>::new());
        assert_eq!(lookup_entry(&dir, HASH), Ok(CacheLookup::Miss));
    }

    #[test]
    fn a_failing_move_aside_is_taken_as_no_old_entry() {
        let dir = cache("aside-fails");
        let first = Cell::new(true);

        write_entry_with(&dir, HASH, 0, "x", |from, to| {
            if first.replace(false) {
                Err(io::Error::new(io::ErrorKind::NotFound, "absent"))
            } else {
                fs::rename(from, to)
            }
        })
        .unwrap()
        .wait_for_cleanup();

        assert_eq!(names(&dir), [HASH]);
        assert_eq!(lookup_entry(&dir, HASH), hit(0, "x"));
    }

    #[test]
    fn a_failure_while_staging_is_an_error_and_leaves_nothing() {
        let dir = cache("staging-fails");
        let blocker = dir.join("blocker");

        fs::write(&blocker, b"a file, not a directory").unwrap();

        let error = write_entry(&blocker, HASH, 0, "x").err().unwrap();

        assert!(error.to_string().starts_with("cache write failed: "), "{error}");
        assert_eq!(names(&dir), ["blocker"]);
        assert_eq!(fs::read(&blocker).unwrap(), b"a file, not a directory");
    }

    #[test]
    fn a_value_that_is_not_a_task_hash_is_refused_before_anything_is_created() {
        // Two levels inside a directory of its own, so a hash that climbs out would land in `own`.
        let own = cache("invalid-hash");
        let dir = own.join("a").join("cache");
        let slashes = "a/".repeat(16);

        for bad in [
            "",
            ".",
            "..",
            "../x",
            "../../escape",
            "0bf3560be734757197a4fee351196867/",
            "/0bf3560be734757197a4fee35119686",
            "0bf3560be734757197a4fee3511968\\..",
            "0BF3560BE734757197A4FEE351196867",
            "0bf3560be734757197a4fee35119686",
            "0bf3560be734757197a4fee3511968671",
            "0bf3560be734757197a4fee35119686\0",
            slashes.as_str(),
        ] {
            let error = write_entry(&dir, bad, 0, "x").err().unwrap();

            assert!(matches!(&error, CacheWriteError::InvalidHash(rejected) if rejected == bad), "{bad:?}");
            assert!(error.to_string().starts_with("cache write failed: "), "{error}");
        }

        // Not even the cache directory was created.
        assert_eq!(names(&own), Vec::<String>::new());
    }

    #[test]
    fn put_entry_keeps_keys_inside_the_cache_directory() {
        let dir = cache("put-keys");
        let contents = EntryContents { code: 0, terminal_output: "x", fingerprint: None, outputs: None };

        for bad in ["", ".", "..", "../x", "/abs", "a\\b", "a\0"] {
            assert!(matches!(put_entry(&dir, bad, &contents), Err(CacheWriteError::InvalidHash(_))), "{bad:?}");
        }

        assert_eq!(put_entry(&dir, "c:x", &contents).is_err(), cfg!(windows));

        put_entry(&dir, "any-key", &contents).unwrap();
        put_entry(&dir, "any-key", &contents).unwrap();
        assert!(dir.join("any-key").is_dir());
    }

    #[test]
    fn unique_ids_are_version_4_uuids_that_differ() {
        let ids: Vec<String> = (0..1000).map(|_| unique_id()).collect();

        for id in &ids {
            let parts: Vec<&str> = id.split('-').collect();

            assert_eq!(parts.iter().map(|part| part.len()).collect::<Vec<_>>(), [8, 4, 4, 4, 12], "{id}");
            assert!(
                id.bytes().all(|byte| byte == b'-' || byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
                "{id}"
            );
            assert!(parts[2].starts_with('4'), "{id}");
            assert!(matches!(parts[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'), "{id}");
        }

        let mut sorted = ids.clone();

        sorted.sort();
        sorted.dedup();

        assert_eq!(sorted.len(), ids.len());
    }

    #[test]
    fn concurrent_writers_of_one_hash_leave_one_complete_entry() {
        let dir = cache("concurrent");

        std::thread::scope(|scope| {
            for writer in 0..8 {
                let dir = &dir;

                scope.spawn(move || {
                    for round in 0..10 {
                        // A swap can lose its race to another writer; the entry stays whole either way.
                        if let Ok(written) = write_entry(dir, HASH, 0, &format!("writer {writer} round {round}")) {
                            written.wait_for_cleanup();
                        }
                    }
                });
            }
        });

        assert!(matches!(lookup_entry(&dir, HASH), Ok(CacheLookup::Hit(_))));
        assert_eq!(names(&dir.join(HASH)), [".commit", "code", "terminalOutput"]);
    }

    /// What `fs.writeFile` and `fs.mkdir` create: `0666` and `0777` under the umask, which is
    /// whatever the process has, so the expectation is a file and a directory made by `std` here.
    #[cfg(unix)]
    #[test]
    fn modes_are_those_of_a_plain_file_and_directory() {
        use std::os::unix::fs::PermissionsExt;

        let dir = cache("modes");
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o7777;

        fs::write(dir.join("probe-file"), b"").unwrap();
        fs::create_dir(dir.join("probe-dir")).unwrap();

        let (file, directory) = (mode(&dir.join("probe-file")), mode(&dir.join("probe-dir")));

        store(&dir, 0, "x");

        assert_eq!(mode(&dir.join(HASH)), directory);

        for name in [".commit", "code", "terminalOutput"] {
            assert_eq!(mode(&dir.join(HASH).join(name)), file, "{name}");
        }
    }
}
