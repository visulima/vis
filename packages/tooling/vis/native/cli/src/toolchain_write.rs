//! The root `package.json` as the `toolchain` commands read it (`readJsonSync` in `src/runtime/toolchain.ts`).
//!
//! Node parses the file with `JSON.parse`. [`crate::json`] reads only the documents it reads the same way (no duplicate or
//! index-like keys, integers only, no lone surrogates), so any other file is Node's.

use std::fs;
use std::path::Path;

use crate::json::{self, Json};

/// A `package.json` this reads exactly: its parsed top-level object.
pub(crate) struct Manifest {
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

    Some(Read::Found(Manifest { fields }))
}

impl Manifest {
    pub(crate) fn get(&self, key: &str) -> Option<&Json> {
        self.fields.iter().find(|(name, _)| name == key).map(|(_, value)| value)
    }
}
