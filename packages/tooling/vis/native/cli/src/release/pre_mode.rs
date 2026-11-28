//! `<changesDir>/pre.json` (`src/release/core/pre-mode.ts`): the pre-release mode that pins the prerelease identifier
//! whatever the branch says.

use std::path::Path;

use super::HandOver;
use crate::json::{parse, Json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    ExitPending,
    Pre,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PreMode {
    pub(crate) mode: Mode,
    pub(crate) tag: String,
}

fn corrupt<T>(reason: &'static str) -> Result<T, HandOver> {
    Err(HandOver::PreMode(reason))
}

/// `readPreMode` over the text of the file. Node's `JSON.parse` takes more than the strict reader does (a `1.0`, a
/// key that JavaScript lists first): those are handed over, as is every file Node rejects.
pub(crate) fn parse_pre_mode(content: &str) -> Result<PreMode, HandOver> {
    let Some(document) = parse(content) else {
        return corrupt("not a JSON document this reader takes");
    };
    let Json::Object(_) = document else {
        return corrupt("not an object");
    };

    if document.get("version") != Some(&Json::Int(1)) {
        return corrupt("version is not 1");
    }

    let mode = match document.get("mode").and_then(Json::as_str) {
        Some("pre") => Mode::Pre,
        Some("exit-pending") => Mode::ExitPending,
        _ => return corrupt("mode is not pre or exit-pending"),
    };

    match document.get("tag").and_then(Json::as_str) {
        Some(tag) if !tag.is_empty() => Ok(PreMode { mode, tag: tag.to_owned() }),
        _ => corrupt("tag is missing"),
    }
}

/// `readPreMode(cwd, changesDir)`: `None` when there is no `pre.json`.
pub(crate) fn read_pre_mode(cwd: &Path, changes_dir: &str) -> Result<Option<PreMode>, HandOver> {
    let path = cwd.join(changes_dir).join("pre.json");

    match std::fs::read_to_string(&path) {
        Ok(content) => parse_pre_mode(&content).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => corrupt("the file cannot be read"),
    }
}

/// The prerelease identifier of a run: `pre.json` wins (`pre` forces its tag, `exit-pending` forces none), then the
/// channel's.
pub(crate) fn effective_prerelease(pre_mode: Option<&PreMode>, channel_prerelease: Option<&str>) -> Option<String> {
    match pre_mode {
        Some(PreMode { mode: Mode::Pre, tag }) => Some(tag.clone()),
        Some(PreMode { mode: Mode::ExitPending, .. }) => None,
        None => channel_prerelease.map(str::to_owned),
    }
}
