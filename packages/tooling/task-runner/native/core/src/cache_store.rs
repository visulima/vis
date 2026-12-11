//! The read side and the housekeeping of the local cache, what `Cache` (`src/cache.ts`) does besides writing and
//! restoring an entry: reading an entry back, the task-id index of auto-fingerprinted tasks (`.task-index.json`, kept
//! under a cross-process lock) and the eviction of entries by age and size. Each keeps the behaviour of the former
//! TypeScript, including the key order `JSON.stringify` gives the index.

use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime};

use rustc_hash::FxHashMap as HashMap;
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

use crate::cache_write::unique_id;
use crate::file_batch::mtime_ms;
use crate::js::{json_string, json_string_wtf8, parse_int};

/// What a complete entry stored. Text files are decoded as `readFile(…, "utf8")` decodes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredEntry {
    pub code: i64,
    pub terminal_output: String,
    /// The text of `fingerprint.json`, unparsed.
    pub fingerprint: Option<String>,
}

fn read_text(path: &Path) -> Option<String> {
    fs::read(path).ok().map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// The entry in `entry`: `.commit` readable and `code` a number, or `None`. A missing `terminalOutput` is `""`.
pub fn read_entry(entry: &Path) -> Option<StoredEntry> {
    fs::read(entry.join(".commit")).ok()?;

    let code = parse_int(&read_text(&entry.join("code"))?)?;

    Some(StoredEntry {
        code,
        terminal_output: read_text(&entry.join("terminalOutput")).unwrap_or_default(),
        fingerprint: read_text(&entry.join("fingerprint.json")),
    })
}

const TASK_INDEX: &str = ".task-index.json";
const TASK_INDEX_LOCK: &str = ".task-index.lock";
const STALE_LOCK: Duration = Duration::from_secs(30);
const LOCK_TIMEOUT: Duration = Duration::from_secs(10);

/// The hash the task index of `cache_dir` holds for `task_id`, `None` when it holds none or cannot be read.
pub fn read_task_index(cache_dir: &Path, task_id: &str) -> Option<String> {
    let JsValue::Object(members) = serde_json::from_str(&read_text(&cache_dir.join(TASK_INDEX))?).ok()? else {
        return None;
    };

    match members.into_iter().find(|(key, _)| key == task_id.as_bytes())? {
        (_, JsValue::String(hash)) if !hash.is_empty() => Some(hash),
        _ => None,
    }
}

/// Why the index was not written.
#[derive(Debug)]
pub enum TaskIndexError {
    Io {
        operation: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    /// Another process held the lock for longer than the timeout without it going stale.
    LockTimeout(PathBuf),
}

impl std::fmt::Display for TaskIndexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io { operation, path, source } => write!(f, "{source} ({operation} {})", path.display()),
            Self::LockTimeout(path) => write!(f, "Timed out waiting for task-index lock at {}", path.display()),
        }
    }
}

impl std::error::Error for TaskIndexError {}

fn io_error<'a>(operation: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> TaskIndexError + 'a {
    move |source| TaskIndexError::Io { operation, path: path.to_owned(), source }
}

/// Maps `task_id` to `hash` in the task index of `cache_dir`, a read-modify-write under `.task-index.lock`
/// (created exclusively; one older than 30 s is taken as abandoned and removed, and the wait gives up after 10 s). The
/// index is written to a temporary file and renamed over the old one, or written in place when the rename fails.
pub fn write_task_index(cache_dir: &Path, task_id: &str, hash: &str) -> Result<(), TaskIndexError> {
    fs::create_dir_all(cache_dir).map_err(io_error("mkdir", cache_dir))?;

    let lock = cache_dir.join(TASK_INDEX_LOCK);
    let start = Instant::now();

    let handle = loop {
        match OpenOptions::new().write(true).create_new(true).open(&lock) {
            Ok(handle) => break handle,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let stale = fs::metadata(&lock)
                    .and_then(|metadata| metadata.modified())
                    .is_ok_and(|modified| SystemTime::now().duration_since(modified).is_ok_and(|age| age > STALE_LOCK));

                if stale {
                    let _ = fs::remove_file(&lock);

                    continue;
                }

                if start.elapsed() > LOCK_TIMEOUT {
                    return Err(TaskIndexError::LockTimeout(lock));
                }

                sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(io_error("open", &lock)(error)),
        }
    };

    let written = update_index(cache_dir, task_id, hash);

    drop(handle);
    let _ = fs::remove_file(&lock);

    written
}

fn update_index(cache_dir: &Path, task_id: &str, hash: &str) -> Result<(), TaskIndexError> {
    let index_file = cache_dir.join(TASK_INDEX);
    let mut members = match read_text(&index_file).and_then(|text| serde_json::from_str::<JsValue>(&text).ok()) {
        Some(JsValue::Object(members)) => members,
        _ => Vec::new(),
    };

    match members.iter_mut().find(|(key, _)| key == task_id.as_bytes()) {
        Some((_, value)) => *value = JsValue::String(hash.to_owned()),
        // Assigning `__proto__` sets the prototype, which a string cannot be: the object stays as it was.
        None if task_id == "__proto__" => {}
        None => members.push((task_id.as_bytes().to_vec(), JsValue::String(hash.to_owned()))),
    }

    let json = JsValue::Object(members).stringify();
    let temporary = cache_dir.join(format!(".task-index-{}.tmp", unique_id()));

    fs::write(&temporary, &json).map_err(io_error("write", &temporary))?;

    if fs::rename(&temporary, &index_file).is_err() {
        fs::write(&index_file, &json).map_err(io_error("write", &index_file))?;
        let _ = fs::remove_file(&temporary);
    }

    Ok(())
}

/// A JSON value as `JSON.parse` builds it: an object keeps its members in source order, a repeated key its first
/// position and its last value. A key is WTF-8: the former TypeScript wrote a task id holding a lone surrogate as
/// `"\ud800"`, which a `String` cannot hold, and such a key is kept as it was rather than the index read as empty.
enum JsValue {
    Null,
    Bool(bool),
    Number(serde_json::Number),
    String(String),
    Array(Vec<JsValue>),
    Object(Vec<(Vec<u8>, JsValue)>),
}

/// An object key, decoded as bytes, which is how serde_json accepts a lone surrogate (as WTF-8).
struct JsKey(Vec<u8>);

impl<'de> Deserialize<'de> for JsKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Bytes;

        impl Visitor<'_> for Bytes {
            type Value = JsKey;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JSON string")
            }

            fn visit_bytes<E>(self, value: &[u8]) -> Result<JsKey, E> {
                Ok(JsKey(value.to_vec()))
            }

            fn visit_str<E>(self, value: &str) -> Result<JsKey, E> {
                Ok(JsKey(value.as_bytes().to_vec()))
            }
        }

        deserializer.deserialize_bytes(Bytes)
    }
}

impl<'de> Deserialize<'de> for JsValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Any;

        impl<'de> Visitor<'de> for Any {
            type Value = JsValue;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JSON value")
            }

            fn visit_unit<E>(self) -> Result<JsValue, E> {
                Ok(JsValue::Null)
            }

            fn visit_bool<E>(self, value: bool) -> Result<JsValue, E> {
                Ok(JsValue::Bool(value))
            }

            fn visit_i64<E>(self, value: i64) -> Result<JsValue, E> {
                Ok(JsValue::Number(value.into()))
            }

            fn visit_u64<E>(self, value: u64) -> Result<JsValue, E> {
                Ok(JsValue::Number(value.into()))
            }

            fn visit_f64<E>(self, value: f64) -> Result<JsValue, E> {
                Ok(serde_json::Number::from_f64(value).map_or(JsValue::Null, JsValue::Number))
            }

            fn visit_str<E>(self, value: &str) -> Result<JsValue, E> {
                Ok(JsValue::String(value.to_owned()))
            }

            fn visit_string<E>(self, value: String) -> Result<JsValue, E> {
                Ok(JsValue::String(value))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<JsValue, A::Error> {
                let mut items = Vec::new();

                while let Some(item) = seq.next_element()? {
                    items.push(item);
                }

                Ok(JsValue::Array(items))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<JsValue, A::Error> {
                let mut members: Vec<(Vec<u8>, JsValue)> = Vec::new();
                let mut positions: HashMap<Vec<u8>, usize> = HashMap::default();

                while let Some((JsKey(key), value)) = map.next_entry::<JsKey, JsValue>()? {
                    match positions.get(&key) {
                        Some(&position) => members[position].1 = value,
                        None => {
                            positions.insert(key.clone(), members.len());
                            members.push((key, value));
                        }
                    }
                }

                Ok(JsValue::Object(members))
            }
        }

        deserializer.deserialize_any(Any)
    }
}

impl JsValue {
    /// `JSON.stringify` without indentation; an object lists its array-index keys first, in numeric order.
    fn stringify(self) -> String {
        match self {
            Self::Null => "null".to_owned(),
            Self::Bool(value) => value.to_string(),
            Self::Number(number) => number.to_string(),
            Self::String(text) => json_string(&text),
            Self::Array(items) => format!("[{}]", items.into_iter().map(Self::stringify).collect::<Vec<_>>().join(",")),
            Self::Object(mut members) => {
                members.sort_by_key(|(key, _)| {
                    std::str::from_utf8(key).ok().and_then(array_index).map_or((1, 0), |index| (0, index))
                });

                let members: Vec<String> = members
                    .into_iter()
                    .map(|(key, value)| format!("{}:{}", json_string_wtf8(&key), value.stringify()))
                    .collect();

                format!("{{{}}}", members.join(","))
            }
        }
    }
}

/// A key JavaScript treats as an array index, which an object enumerates first, in numeric order.
fn array_index(key: &str) -> Option<u32> {
    if key != "0" && key.starts_with('0') {
        return None;
    }

    key.parse::<u32>().ok().filter(|index| *index != u32::MAX && key.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Removes the entries of `cache_dir` modified more than `max_age_ms` before `now_ms`, then, with a `max_size`,
/// the oldest of the rest until their total size is within it. Names starting with `.` (the index, temporary
/// directories) and the `v2` CAS root, which keeps its own lifetime, are left alone. Nothing here fails: an entry
/// that cannot be measured or removed is passed over.
pub fn prune_entries(cache_dir: &Path, now_ms: f64, max_age_ms: f64, max_size: Option<f64>) {
    let Ok(listing) = fs::read_dir(cache_dir) else { return };
    let mut names: Vec<_> = listing.filter_map(|entry| entry.ok().map(|entry| entry.file_name())).collect();

    names.sort();

    let mut kept: Vec<(f64, PathBuf, f64)> = Vec::new();

    for name in names {
        let text = name.to_string_lossy();

        if text.starts_with('.') || text == "v2" {
            continue;
        }

        let path = cache_dir.join(&name);
        let Ok(metadata) = fs::metadata(&path) else { continue };
        let modified = mtime_ms(&metadata);

        if now_ms - modified > max_age_ms {
            remove_entry(&path);
        } else {
            kept.push((modified, path.clone(), directory_size(&path)));
        }
    }

    let Some(max_size) = max_size else { return };

    kept.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut total: f64 = kept.iter().map(|(_, _, size)| size).sum();

    for (_, path, size) in kept {
        if total <= max_size {
            break;
        }

        remove_entry(&path);
        total -= size;
    }
}

fn remove_entry(path: &Path) {
    let _ = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        // A link to a directory is removed as a directory on Windows.
        Ok(_) => fs::remove_file(path).or_else(|_| fs::remove_dir(path)),
        Err(_) => return,
    };
}

/// The size of the files below `directory`, links not followed; a directory whose listing fails counts what was
/// summed before the failure.
fn directory_size(directory: &Path) -> f64 {
    let Ok(listing) = fs::read_dir(directory) else { return 0.0 };
    let mut entries: Vec<_> = listing.filter_map(Result::ok).collect();

    entries.sort_by_key(fs::DirEntry::file_name);

    let mut total = 0.0;

    for entry in entries {
        let Ok(file_type) = entry.file_type() else { break };

        if file_type.is_dir() {
            total += directory_size(&entry.path());
        } else if file_type.is_file() {
            let Ok(metadata) = fs::metadata(entry.path()) else { break };

            total += metadata.len() as f64;
        }
    }

    total
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cache-store-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        dir
    }

    #[test]
    fn reads_a_complete_entry_and_misses_an_incomplete_one() {
        let dir = scratch("read");
        let entry = dir.join("e");

        fs::create_dir_all(&entry).unwrap();
        fs::write(entry.join("code"), " 3\n").unwrap();
        assert_eq!(read_entry(&entry), None);

        fs::write(entry.join(".commit"), "").unwrap();
        fs::write(entry.join("terminalOutput"), b"ok \xff").unwrap();
        assert_eq!(
            read_entry(&entry),
            Some(StoredEntry { code: 3, terminal_output: "ok \u{fffd}".into(), fingerprint: None })
        );

        fs::write(entry.join("code"), "x").unwrap();
        assert_eq!(read_entry(&entry), None);
    }

    #[test]
    fn the_task_index_keeps_the_key_order_of_javascript() {
        let dir = scratch("index");

        fs::write(dir.join(TASK_INDEX), r#"{"b":"1","10":"x","a":"2","2":"y","b":"3"}"#).unwrap();
        write_task_index(&dir, "c", "4").unwrap();
        write_task_index(&dir, "a", "5").unwrap();

        assert_eq!(fs::read_to_string(dir.join(TASK_INDEX)).unwrap(), r#"{"2":"y","10":"x","b":"3","a":"5","c":"4"}"#);
        assert_eq!(read_task_index(&dir, "a").as_deref(), Some("5"));
        assert_eq!(read_task_index(&dir, "missing"), None);
    }

    /// What the former TypeScript wrote for a task id with a lone surrogate, which a Rust string cannot hold.
    #[test]
    fn a_lone_surrogate_in_the_task_index_keeps_the_other_mappings() {
        let dir = scratch("surrogate");

        fs::write(dir.join(TASK_INDEX), r#"{"p:\ud800":"1","p:\ud83d\ude00":"2","p:build":"3"}"#).unwrap();

        assert_eq!(read_task_index(&dir, "p:build").as_deref(), Some("3"));
        assert_eq!(read_task_index(&dir, "p:\u{1f600}").as_deref(), Some("2"));

        write_task_index(&dir, "p:test", "4").unwrap();

        assert_eq!(
            fs::read_to_string(dir.join(TASK_INDEX)).unwrap(),
            r#"{"p:\ud800":"1","p:😀":"2","p:build":"3","p:test":"4"}"#
        );
        assert_eq!(read_task_index(&dir, "p:build").as_deref(), Some("3"));
        assert!(!dir.join(TASK_INDEX_LOCK).exists());
    }

    #[test]
    fn a_stale_lock_is_taken_over() {
        let dir = scratch("stale");
        let lock = dir.join(TASK_INDEX_LOCK);

        fs::write(&lock, "").unwrap();
        fs::File::options()
            .write(true)
            .open(&lock)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(60))
            .unwrap();

        write_task_index(&dir, "t", "h").unwrap();
        assert_eq!(read_task_index(&dir, "t").as_deref(), Some("h"));
    }

    fn set_directory_mtime(path: &Path, time: SystemTime) {
        #[cfg(windows)]
        let directory = {
            use std::os::windows::fs::OpenOptionsExt;

            // FILE_FLAG_BACKUP_SEMANTICS opens a directory; FILE_WRITE_ATTRIBUTES sets its times.
            fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000).open(path).unwrap()
        };
        #[cfg(not(windows))]
        let directory = fs::File::open(path).unwrap();

        directory.set_modified(time).unwrap();
    }

    #[test]
    fn prunes_by_age_then_by_size_oldest_first() {
        let dir = scratch("prune");

        for (name, bytes, age_secs) in
            [("old", 10, 1000), ("mid", 10, 20), ("new", 10, 10), (".hidden", 1, 1000), ("v2", 1, 1000)]
        {
            let entry = dir.join(name);

            fs::create_dir_all(&entry).unwrap();
            fs::write(entry.join("f"), vec![0u8; bytes]).unwrap();

            let time = SystemTime::now() - Duration::from_secs(age_secs);

            set_directory_mtime(&entry, time);
        }

        let now = SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64() * 1e3;

        prune_entries(&dir, now, 500_000.0, Some(15.0));

        let mut left: Vec<_> =
            fs::read_dir(&dir).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();

        left.sort();
        assert_eq!(left, [".hidden", "new", "v2"]);
    }
}
