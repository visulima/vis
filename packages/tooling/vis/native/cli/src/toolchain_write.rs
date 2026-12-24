//! The edit `vis toolchain use` makes to the root `package.json` (`updateEnginesField` in `src/runtime/toolchain.ts`), the reader
//! the `toolchain` commands share for it, and the atomic write the edit ends in.
//!
//! Node parses the file with `JSON.parse`, edits the object and writes `JSON.stringify(object, undefined, indent)` back,
//! where `indent` is the whitespace after the first line break of the old text and a trailing newline is kept. [`crate::json`]
//! reads only the documents that round-trip through that exactly (no duplicate or index-like keys, integers only, no lone
//! surrogates), so every file it reads is rewritten byte for byte as Node writes it, and any other file is Node's.
//!
//! The write is Node's too: a sibling temporary file is written with the default mode and renamed over the destination, so the
//! file ends up a new inode with the default mode, whatever the old one had.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::json::{self, Json};

/// A `package.json` this reads exactly: its text and its parsed top-level object.
pub(crate) struct Manifest {
    raw: String,
    fields: Vec<(String, Json)>,
}

/// What reading the root `package.json` came to.
pub(crate) enum Read {
    /// There is no such file (`isAccessibleSync` is false).
    Missing,
    Found(Manifest),
}

/// The root `package.json`, or `None` for a file this does not read exactly as Node does: one that cannot be read as UTF-8
/// text, that has a byte order mark, that is not a strict JSON object, or that holds what [`crate::json::parse`] declines.
pub(crate) fn read(root: &Path) -> Option<Read> {
    let path = root.join("package.json");

    // `isAccessibleSync`: a dangling link is not there.
    if !path.exists() {
        return Some(Read::Missing);
    }

    let raw = fs::read_to_string(&path).ok()?;

    if raw.starts_with('\u{feff}') {
        return None;
    }

    let Json::Object(fields) = json::parse(&raw)? else { return None };

    Some(Read::Found(Manifest { raw, fields }))
}

impl Manifest {
    pub(crate) fn get(&self, key: &str) -> Option<&Json> {
        self.fields.iter().find(|(name, _)| name == key).map(|(_, value)| value)
    }

    /// `/\n([ \t]+)/.exec(raw)?.[1] ?? "  "`: the white space after the first line break that is followed by any.
    fn indent(&self) -> &str {
        let bytes = self.raw.as_bytes();
        let mut start = 0;

        while let Some(offset) = self.raw[start..].find('\n') {
            let from = start + offset + 1;
            let length = bytes[from..].iter().take_while(|byte| matches!(byte, b' ' | b'\t')).count();

            if length > 0 {
                return &self.raw[from..from + length];
            }

            start = from;
        }

        "  "
    }

    /// The text Node writes for `fields`.
    fn render(&self, fields: Vec<(String, Json)>) -> String {
        let trailing = if self.raw.ends_with('\n') { "\n" } else { "" };

        format!("{}{trailing}", json::stringify(&Json::Object(fields), self.indent()))
    }

    /// `updateEnginesField`: the text with `engines.<tool>` set to `version`, or `None` when the field is not there (it is never
    /// added) or already holds `version`.
    pub(crate) fn with_engine(&self, tool: &str, version: &str) -> Option<String> {
        let Some(Json::Object(engines)) = self.get("engines") else { return None };
        let current = engines.iter().find(|(name, _)| name == tool).map(|(_, value)| value)?;

        if current.as_str() == Some(version) {
            return None;
        }

        let mut fields = self.fields.clone();

        for (key, field) in &mut fields {
            if key == "engines" {
                if let Json::Object(entries) = field {
                    for (name, value) in entries {
                        if name == tool {
                            *value = Json::Str(version.to_owned());
                        }
                    }
                }
            }
        }

        Some(self.render(fields))
    }
}

/// `atomicWrite`: the body goes to a sibling temporary file with the default mode, which is renamed over `path`; a failed rename
/// removes the temporary file.
pub(crate) fn write_atomic(path: &Path, body: &str) -> io::Result<()> {
    let mut name = path.as_os_str().to_owned();

    name.push(format!(".{}.{:012x}.tmp", std::process::id(), random()));

    let temporary = PathBuf::from(name);

    fs::write(&temporary, body)?;

    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);

        return Err(error);
    }

    Ok(())
}

/// Six bytes for the temporary name (`randomBytes(6)`), taken from the clock: the name only has to differ between two runs.
fn random() -> u64 {
    let nanos =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_nanos());

    u64::try_from(nanos & 0xffff_ffff_ffff).unwrap_or(0)
}

/// Whether a file can be created in `directory`: the write bit and the search bit for this process, which a rename into it needs.
#[cfg(unix)]
pub(crate) fn directory_is_writable(directory: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;

    let Ok(path) = std::ffi::CString::new(directory.as_os_str().as_bytes()) else { return false };

    // SAFETY: `access` takes a NUL-terminated path and reads it only.
    unsafe { libc::access(path.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}

#[cfg(not(unix))]
pub(crate) fn directory_is_writable(_directory: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(text: &str) -> Manifest {
        let Some(Json::Object(fields)) = json::parse(text) else { panic!("not an object: {text}") };

        Manifest { raw: text.to_owned(), fields }
    }

    #[test]
    fn the_indent_is_the_first_one_in_the_text() {
        assert_eq!(manifest("{\n    \"a\": 1\n}\n").indent(), "    ");
        assert_eq!(manifest("{\n\n  \"a\": 1\n}").indent(), "  ");
        assert_eq!(manifest("{\"a\":1}").indent(), "  ");
        assert_eq!(manifest("{\n\"a\":1,\n \t\"b\":2}").indent(), " \t");
    }

    #[test]
    fn an_engine_is_updated_only_when_it_is_there_and_differs() {
        let text = "{\n  \"engines\": {\n    \"node\": \">=18\",\n    \"npm\": null\n  }\n}\n";

        assert_eq!(
            manifest(text).with_engine("node", "22.1.0").unwrap(),
            "{\n  \"engines\": {\n    \"node\": \"22.1.0\",\n    \"npm\": null\n  }\n}\n"
        );
        // A field that holds anything is replaced, one that is missing is never added, and the same value is left alone.
        assert!(manifest(text).with_engine("npm", "10.0.0").is_some());
        assert!(manifest(text).with_engine("pnpm", "10.0.0").is_none());
        assert!(manifest("{\"engines\":{\"node\":\"22.1.0\"}}").with_engine("node", "22.1.0").is_none());
        assert!(manifest("{\"name\":\"x\"}").with_engine("node", "22").is_none());
        assert!(manifest("{\"engines\":\"node\"}").with_engine("node", "22").is_none());
    }

    #[test]
    fn the_file_is_written_whole_with_the_default_mode() {
        use std::os::unix::fs::PermissionsExt;

        let directory = std::env::temp_dir().join(format!("vis-toolchain-write-{}", std::process::id()));

        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();

        let path = directory.join("package.json");

        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
        write_atomic(&path, "new\n").unwrap();

        // The mode is the one a new file gets, which a plain write to a fresh name shows.
        fs::write(directory.join("fresh"), "x").unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "new\n");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode(),
            fs::metadata(directory.join("fresh")).unwrap().permissions().mode()
        );
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
        assert!(directory_is_writable(&directory));
        assert!(!directory_is_writable(&directory.join("missing")));

        let _ = fs::remove_dir_all(&directory);
    }
}
