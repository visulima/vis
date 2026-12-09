//! The local cache's write and restore paths for `Cache.put` and `Cache.restoreOutputs` (`src/cache.ts`), on the
//! blocking pool so the event loop stays free while an entry is archived or extracted.

use std::path::{Path, PathBuf};

use napi::bindgen_prelude::*;
use napi_derive::napi;
use task_runner_core as core;

fn blocking_error(error: tokio::task::JoinError) -> Error {
    Error::new(Status::GenericFailure, error.to_string())
}

/// Stores a task under `<cacheDir>/<hash>/`: exit code, terminal output, the fingerprint JSON when given, and the
/// resolved `outputPaths` of `workspaceRoot` archived, staged in a temporary directory and swapped into place.
/// Resolves `null` once written, or the reason it was not (without a `cache write failed:` prefix). A replaced entry
/// is removed in the background.
#[napi]
pub async fn cache_put(
    cache_dir: String,
    hash: String,
    code: i64,
    terminal_output: String,
    fingerprint: Option<String>,
    workspace_root: String,
    output_paths: Vec<String>,
) -> Result<Option<String>> {
    tokio::task::spawn_blocking(move || {
        let workspace_root = PathBuf::from(workspace_root);
        let contents = core::EntryContents {
            code,
            terminal_output: &terminal_output,
            fingerprint: fingerprint.as_deref(),
            outputs: Some((workspace_root.as_path(), output_paths.as_slice())),
        };

        core::put_entry(Path::new(&cache_dir), &hash, &contents).err().map(|error| error.detail())
    })
    .await
    .map_err(blocking_error)
}

/// Restores the outputs the entry in `entryDir` holds into `workspaceRoot`: `true` once they are in place or when the
/// entry has none, `false` (and the workspace as it was) when the entry or a swap step failed.
#[napi]
pub async fn cache_restore_outputs(
    workspace_root: String,
    entry_dir: String,
    preserve_mtime: Option<bool>,
    preserve_perms: Option<bool>,
) -> Result<bool> {
    let options = core::RestoreOptions {
        preserve_mtime: preserve_mtime.unwrap_or(true),
        preserve_perms: preserve_perms.unwrap_or(true),
    };

    tokio::task::spawn_blocking(move || {
        core::restore_outputs(Path::new(&workspace_root), Path::new(&entry_dir), options).is_ok()
    })
    .await
    .map_err(blocking_error)
}
