//! The local cache for `Cache` (`src/cache.ts`): writing, reading and restoring an entry, the task-id index and the
//! eviction of old entries, on the blocking pool so the event loop stays free.

use std::path::{Path, PathBuf};

use napi::bindgen_prelude::*;
use napi_derive::napi;
use task_runner_core as core;

fn blocking_error(error: tokio::task::JoinError) -> Error {
    Error::new(Status::GenericFailure, error.to_string())
}

/// Why `cachePut` wrote nothing: the message (without a `cache write failed:` prefix) and, for a file system failure,
/// the properties of the Node error it is.
#[napi(object, object_from_js = false)]
pub struct CacheWriteFailure {
    pub message: String,
    pub code: Option<String>,
    pub errno: Option<i32>,
    pub syscall: Option<String>,
    pub path: Option<String>,
    pub dest: Option<String>,
}

/// Stores a task under `<cacheDir>/<hash>/`: exit code, terminal output, the fingerprint JSON when given, and the
/// resolved `outputPaths` of `workspaceRoot` archived, staged in a temporary directory and swapped into place.
/// Resolves `null` once written, or why it was not. A replaced entry is removed in the background.
#[napi]
pub async fn cache_put(
    cache_dir: String,
    hash: String,
    code: i64,
    terminal_output: String,
    fingerprint: Option<String>,
    workspace_root: String,
    output_paths: Vec<String>,
) -> Result<Option<CacheWriteFailure>> {
    tokio::task::spawn_blocking(move || {
        let workspace_root = PathBuf::from(workspace_root);
        let contents = core::EntryContents {
            code,
            terminal_output: &terminal_output,
            fingerprint: fingerprint.as_deref(),
            outputs: Some((workspace_root.as_path(), output_paths.as_slice())),
        };

        core::put_entry(Path::new(&cache_dir), &hash, &contents).err().map(|error| {
            let fields = error.node_fields().unwrap_or_default();

            CacheWriteFailure {
                message: error.detail(),
                code: fields.code.map(str::to_owned),
                errno: fields.errno,
                syscall: (!fields.syscall.is_empty()).then_some(fields.syscall),
                path: fields.path,
                dest: fields.dest,
            }
        })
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

/// What `Cache.restoreOutputsDetailed` answers: that the outputs are in place, or where the restore failed.
#[napi(object, object_from_js = false)]
pub struct RestoreOutcome {
    /// `"restored"` or `"failed"`.
    pub status: String,
    /// For a failure, `"lock"` (a lock was not available and the workspace was not touched; when a destination lock is
    /// the one that failed, the archive was already extracted into `.restore-<id>` inside the entry, and removed again),
    /// `"entry"` (the entry or its manifest cannot be used) or `"workspace"` (the workspace was written to and rolled
    /// back).
    pub stage: Option<String>,
    /// For a failure, whether another restore held a lock for too long.
    pub busy: Option<bool>,
    /// For a failure, whether the restore was refused before anything was written, because a link above an output
    /// leaves the workspace or cannot be resolved, or the workspace root cannot be resolved. `message` then says which
    /// output and why.
    pub refused: Option<bool>,
    /// For a failure, the text a notice gives for it.
    pub message: Option<String>,
}

/// [`cache_restore_outputs`] that says why a restore failed, so that a caller can treat a lock that was not available
/// (the outputs may be half way through another restore) differently from an entry or a swap that failed.
#[napi]
pub async fn cache_restore_outputs_detailed(
    workspace_root: String,
    entry_dir: String,
    preserve_mtime: Option<bool>,
    preserve_perms: Option<bool>,
) -> Result<RestoreOutcome> {
    let options = core::RestoreOptions {
        preserve_mtime: preserve_mtime.unwrap_or(true),
        preserve_perms: preserve_perms.unwrap_or(true),
    };

    tokio::task::spawn_blocking(move || {
        match core::restore_outputs(Path::new(&workspace_root), Path::new(&entry_dir), options) {
            Ok(()) => {
                RestoreOutcome { status: "restored".to_owned(), stage: None, busy: None, refused: None, message: None }
            }
            Err(error) => RestoreOutcome {
                status: "failed".to_owned(),
                stage: Some(
                    match error.stage() {
                        core::RestoreStage::Lock => "lock",
                        core::RestoreStage::Entry => "entry",
                        core::RestoreStage::Workspace => "workspace",
                    }
                    .to_owned(),
                ),
                busy: Some(error.is_busy()),
                refused: Some(error.is_refused()),
                message: Some(error.reason()),
            },
        }
    })
    .await
    .map_err(blocking_error)
}

/// What `Cache.get` reads from an entry directory.
#[napi(object, object_from_js = false)]
pub struct StoredEntry {
    pub code: i64,
    pub terminal_output: String,
    /// The text of `fingerprint.json`, unparsed; absent when the entry has none.
    pub fingerprint: Option<String>,
}

/// The entry in `entryDir`, or `null` when it is incomplete (no `.commit`, no `code`, or a `code` that is not a
/// number).
#[napi]
pub async fn cache_get(entry_dir: String) -> Result<Option<StoredEntry>> {
    tokio::task::spawn_blocking(move || {
        core::read_entry(Path::new(&entry_dir)).map(|entry| StoredEntry {
            code: entry.code,
            terminal_output: entry.terminal_output,
            fingerprint: entry.fingerprint,
        })
    })
    .await
    .map_err(blocking_error)
}

/// The hash the task index of `cacheDir` holds for `taskId`, or `null`.
#[napi]
pub async fn cache_read_task_index(cache_dir: String, task_id: String) -> Result<Option<String>> {
    tokio::task::spawn_blocking(move || core::read_task_index(Path::new(&cache_dir), &task_id))
        .await
        .map_err(blocking_error)
}

/// Maps `taskId` to `hash` in the task index of `cacheDir`, under the cross-process index lock. Rejects when the
/// index cannot be written or the lock is not acquired within 10 s.
#[napi]
pub async fn cache_write_task_index(cache_dir: String, task_id: String, hash: String) -> Result<()> {
    tokio::task::spawn_blocking(move || core::write_task_index(Path::new(&cache_dir), &task_id, &hash))
        .await
        .map_err(blocking_error)?
        .map_err(|error| Error::new(Status::GenericFailure, error.to_string()))
}

/// Removes the entries of `cacheDir` older than `maxAgeMs` at `nowMs`, then the oldest until the rest fit in
/// `maxSize` bytes when it is given. Never rejects.
#[napi]
pub async fn cache_prune(cache_dir: String, now_ms: f64, max_age_ms: f64, max_size: Option<f64>) -> Result<()> {
    tokio::task::spawn_blocking(move || core::prune_entries(Path::new(&cache_dir), now_ms, max_age_ms, max_size))
        .await
        .map_err(blocking_error)
}
