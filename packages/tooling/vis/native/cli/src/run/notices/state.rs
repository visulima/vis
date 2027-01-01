//! The state files the notices rate-limit themselves by (`~/.vis/state/*.json`), read and written as Node does.
//!
//! Node reads a file with `JSON.parse`, changes the object it got, and writes `JSON.stringify` of it, so a key that
//! was there stays and every key keeps its place. [`Json`] keeps the order of an object and nothing that JavaScript
//! would print differently than this code does: a number must be a whole number a double holds exactly, an array is
//! not read at all, and an object key that JavaScript would move to the front (an index) is not read either. A file
//! that holds anything else is "odd", and the run is left to Node, which knows what to do with it.
//!
//! A write is Node's (`@visulima/fs` `writeFileSync`): the text goes to `<file>.<pid in base 36>.<12 hex digits>.tmp`
//! beside the file, created exclusively, and is renamed over it. A reader sees the old file or the new one, never
//! half of one, and a crash leaves a temporary file that nothing reads. Nothing is synced to disk, as in Node.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::de::{self, Deserialize, Deserializer, MapAccess, Visitor};

/// The largest whole number a double holds exactly (`Number.MAX_SAFE_INTEGER`).
const MAX_SAFE: i64 = 9_007_199_254_740_991;

/// A value of a state file, in the shapes this code reads back byte for byte.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    Object(Object),
}

/// An object whose keys keep the order they were written in.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Object(Vec<(String, Json)>);

impl Object {
    pub(super) fn get(&self, key: &str) -> Option<&Json> {
        self.0.iter().find(|(name, _)| name == key).map(|(_, value)| value)
    }

    /// The whole number under `key`.
    pub(super) fn int(&self, key: &str) -> Option<i64> {
        match self.get(key)? {
            Json::Int(number) => Some(*number),
            _ => None,
        }
    }

    pub(super) fn object(&self, key: &str) -> Option<&Object> {
        match self.get(key)? {
            Json::Object(object) => Some(object),
            _ => None,
        }
    }

    /// `object[key] = value`: an existing key keeps its place, a new one goes last.
    pub(super) fn set(&mut self, key: &str, value: Json) {
        match self.0.iter_mut().find(|(name, _)| name == key) {
            Some((_, slot)) => *slot = value,
            None => self.0.push((key.to_owned(), value)),
        }
    }

    pub(super) fn entries(&self) -> impl Iterator<Item = &(String, Json)> {
        self.0.iter()
    }

    /// An object built from `entries`, in that order.
    pub(super) fn from_entries<const N: usize>(entries: [(&str, Json); N]) -> Self {
        Self(entries.into_iter().map(|(key, value)| (key.to_owned(), value)).collect())
    }

    /// `JSON.stringify(object)`.
    pub(super) fn to_text(&self) -> String {
        let mut text = String::new();

        Json::Object(self.clone()).write_to(&mut text);

        text
    }
}

impl Json {
    fn write_to(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
            Json::Int(number) => out.push_str(&number.to_string()),
            // A string as `JSON.stringify` prints it: `"` and `\` and the control characters escaped (`\b \f \n \r \t`, else
            // `\u00xx` in lower case), everything else as it is.
            Json::Str(text) => out.push_str(&serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned())),
            Json::Object(object) => {
                out.push('{');

                for (index, (key, value)) in object.0.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }

                    out.push_str(&serde_json::to_string(key).unwrap_or_else(|_| "\"\"".to_owned()));
                    out.push(':');
                    value.write_to(out);
                }

                out.push('}');
            }
        }
    }
}

/// Whether JavaScript orders `key` before the others of its object (an array index, `"0"` to `"4294967294"`), or treats it
/// as the prototype: the order of such a key is not the order it was written in.
fn key_is_reordered_by_javascript(key: &str) -> bool {
    key == "__proto__"
        || (!key.is_empty()
            && key.bytes().all(|byte| byte.is_ascii_digit())
            && (key == "0" || !key.starts_with('0'))
            && key.parse::<u64>().is_ok_and(|index| index < 4_294_967_295))
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ValueVisitor;

        impl<'de> Visitor<'de> for ValueVisitor {
            type Value = Json;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("null, a boolean, a whole number, a string or an object")
            }

            fn visit_unit<E: de::Error>(self) -> Result<Json, E> {
                Ok(Json::Null)
            }

            fn visit_bool<E: de::Error>(self, flag: bool) -> Result<Json, E> {
                Ok(Json::Bool(flag))
            }

            fn visit_i64<E: de::Error>(self, number: i64) -> Result<Json, E> {
                if number.unsigned_abs() > MAX_SAFE as u64 {
                    return Err(E::custom("a number a double does not hold exactly"));
                }

                Ok(Json::Int(number))
            }

            fn visit_u64<E: de::Error>(self, number: u64) -> Result<Json, E> {
                i64::try_from(number).map_err(E::custom).and_then(|number| self.visit_i64(number))
            }

            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Json, E> {
                Err(E::custom("a number with a fraction or an exponent"))
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<Json, E> {
                Ok(Json::Str(text.to_owned()))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
                let mut entries: Vec<(String, Json)> = Vec::new();

                while let Some((key, value)) = map.next_entry::<String, Json>()? {
                    if key_is_reordered_by_javascript(&key) || entries.iter().any(|(name, _)| *name == key) {
                        return Err(de::Error::custom("a key whose place JavaScript decides"));
                    }

                    entries.push((key, value));
                }

                Ok(Json::Object(Object(entries)))
            }
        }

        deserializer.deserialize_any(ValueVisitor)
    }
}

/// What a state file holds.
#[derive(Debug, PartialEq)]
pub(super) enum Read {
    /// No file: Node starts from its defaults.
    Missing,
    /// A JSON object this code can read and write back as Node would.
    Object(Object),
    /// Anything else (not JSON, not an object, a shape this code does not reproduce, unreadable): Node's to handle.
    Odd,
}

/// The file `name` of `directory`, as Node's `readState` functions read it.
pub(super) fn read(directory: &Path, name: &str) -> Read {
    let bytes = match fs::read(directory.join(name)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Read::Missing,
        Err(_) => return Read::Odd,
    };

    match serde_json::from_slice::<Json>(&bytes) {
        Ok(Json::Object(object)) => Read::Object(object),
        _ => Read::Odd,
    }
}

/// `writeFileSync(directory/name, text)` of `@visulima/fs`, after `ensureDirSync(directory)`. An error is ignored, as
/// Node ignores it (a state file is not worth a message).
pub(super) fn write(directory: &Path, name: &str, text: &str) {
    let _ = try_write(directory, name, text);
}

fn try_write(directory: &Path, name: &str, text: &str) -> io::Result<()> {
    fs::create_dir_all(directory)?;

    let target = directory.join(name);
    let temporary = temporary_path(&target);
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .and_then(|()| fs::rename(&temporary, &target));

    // Node removes the temporary file whatever happened; after a rename it is gone already.
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }

    written
}

/// `<target>.<pid in base 36>.<12 hex digits>.tmp`.
fn temporary_path(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_owned();

    name.push(format!(".{}.{:012x}.tmp", base36(u64::from(std::process::id())), random_bits() & 0xffff_ffff_ffff));

    PathBuf::from(name)
}

fn base36(mut number: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";

    if number == 0 {
        return "0".to_owned();
    }

    let mut digits = Vec::new();

    while number > 0 {
        digits.push(DIGITS[(number % 36) as usize]);
        number /= 36;
    }

    digits.reverse();

    String::from_utf8(digits).unwrap_or_default()
}

/// 64 bits the standard library seeds per process from the operating system (the keys of its hash maps), then mixed with
/// the clock so that two calls in one process differ.
pub(super) fn random_bits() -> u64 {
    use std::hash::{BuildHasher, Hasher};

    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();

    hasher.write_u128(
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_nanos()),
    );

    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(text: &str) -> Object {
        match serde_json::from_str::<Json>(text) {
            Ok(Json::Object(object)) => object,
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn an_object_is_written_back_as_javascript_prints_it() {
        for text in [
            r#"{"lastGlobal":1800000000000,"perTip":{}}"#,
            r#"{"lastGlobal":1800000000000,"perTip":{"graph-command":1799999999999,"affected-command":5}}"#,
            r#"{"b":1,"a":"x\"y\\z\n\u0001é","c":null,"d":true,"e":{"f":-3}}"#,
        ] {
            assert_eq!(object(text).to_text(), text);
        }
    }

    #[test]
    fn a_key_keeps_its_place_when_it_is_set_and_a_new_one_goes_last() {
        let mut state = object(r#"{"lastGlobal":1,"perTip":{"a":1,"b":2}}"#);

        state.set("lastGlobal", Json::Int(9));

        let Some(Json::Object(per_tip)) = state.get("perTip").cloned() else { panic!() };
        let mut per_tip = per_tip;

        per_tip.set("a", Json::Int(7));
        per_tip.set("c", Json::Int(8));
        state.set("perTip", Json::Object(per_tip));

        assert_eq!(state.to_text(), r#"{"lastGlobal":9,"perTip":{"a":7,"b":2,"c":8}}"#);
    }

    #[test]
    fn what_javascript_would_print_differently_is_not_read() {
        for text in [
            r#"{"a":1.5}"#,
            r#"{"a":1e3}"#,
            r#"{"a":9007199254740993}"#,
            r#"{"a":-9007199254740993}"#,
            r#"{"a":-9223372036854775808}"#,
            r#"{"a":18446744073709551615}"#,
            r#"{"a":[1]}"#,
            r#"{"a":1,"a":2}"#,
            r#"{"1":1}"#,
            r#"{"__proto__":1}"#,
            r#"{"a":{"0":1}}"#,
            "\u{feff}{}",
            "{} x",
            "",
            "[]",
            "null",
            "1",
            "{",
        ] {
            let parsed = serde_json::from_str::<Json>(text);

            assert!(!matches!(parsed, Ok(Json::Object(_))), "{text}: {parsed:?}");
        }

        // Keys that merely look like numbers are plain keys.
        for text in [r#"{"01":1}"#, r#"{"4294967295":1}"#, r#"{"-1":1}"#, r#"{"1.5":1}"#, r#"{"":1}"#] {
            assert!(serde_json::from_str::<Json>(text).is_ok(), "{text}");
        }
    }

    #[test]
    fn the_reader_tells_a_missing_file_from_an_odd_one() {
        let dir = std::env::temp_dir().join(format!("vis-notices-state-{}", std::process::id()));

        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("ok.json"), r#"{"lastShown":5}"#).unwrap();
        fs::write(dir.join("odd.json"), "not json").unwrap();
        fs::write(dir.join("null.json"), "null").unwrap();
        fs::create_dir(dir.join("dir.json")).unwrap();

        assert!(matches!(read(&dir, "ok.json"), Read::Object(object) if object.int("lastShown") == Some(5)));
        assert_eq!(read(&dir, "missing.json"), Read::Missing);
        assert_eq!(read(&dir, "odd.json"), Read::Odd);
        assert_eq!(read(&dir, "null.json"), Read::Odd);
        assert_eq!(read(&dir, "dir.json"), Read::Odd);
    }

    #[test]
    fn a_write_replaces_the_file_in_one_step_and_leaves_nothing_behind() {
        let dir = std::env::temp_dir().join(format!("vis-notices-write-{}", std::process::id())).join("state");

        let _ = fs::remove_dir_all(dir.parent().unwrap());
        write(&dir, "tips.json", r#"{"a":1}"#);
        write(&dir, "tips.json", r#"{"a":2}"#);

        assert_eq!(fs::read_to_string(dir.join("tips.json")).unwrap(), r#"{"a":2}"#);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no temporary file is left");
    }

    #[test]
    fn a_temporary_name_has_the_shape_node_gives_it() {
        let name = temporary_path(Path::new("/x/tips.json")).to_string_lossy().into_owned();
        let tail = name.strip_prefix("/x/tips.json.").unwrap().strip_suffix(".tmp").unwrap();
        let (pid, random) = tail.split_once('.').unwrap();

        assert_eq!(pid, base36(u64::from(std::process::id())));
        assert_eq!(random.len(), 12);
        assert!(random.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(base36(0), "0");
        assert_eq!(base36(35), "z");
        assert_eq!(base36(36), "10");
    }
}
