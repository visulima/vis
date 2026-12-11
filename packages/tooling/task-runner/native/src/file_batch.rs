use napi::bindgen_prelude::*;
use napi_derive::napi;
use task_runner_core as core;

#[napi(object, object_from_js = false)]
pub struct NativeListing {
    /// The root is a file: `files` is empty and the caller lists the root in its own spelling.
    pub root_is_file: bool,
    pub files: Vec<String>,
}

#[napi(object, object_from_js = false)]
pub struct NativeFileStat {
    pub is_file: bool,
    pub mtime_ms: f64,
    pub size: f64,
}

fn blocking_error(error: tokio::task::JoinError) -> Error {
    Error::new(Status::GenericFailure, error.to_string())
}

/// The files below `root` by the rules of the JavaScript walker: `ignored` names are skipped whatever the entry is,
/// dangling links are left out, symlinks are followed and a cycle ends. Listed paths start with `spelling`.
#[napi]
pub async fn list_files(root: String, spelling: String, ignored: Vec<String>) -> Result<NativeListing> {
    let listing = tokio::task::spawn_blocking(move || core::list_files(&root, &spelling, &ignored))
        .await
        .map_err(blocking_error)?;

    Ok(NativeListing { root_is_file: listing.root_is_file, files: listing.files })
}

/// The xxh3-128 content hash of each file, or `null` for one that cannot be read, in the order of `paths`.
#[napi]
pub async fn hash_file_contents(paths: Vec<String>) -> Result<Vec<Option<String>>> {
    tokio::task::spawn_blocking(move || core::hash_files(&paths)).await.map_err(blocking_error)
}

/// The stat of each path (links followed), or `null` for one that cannot be stat'ed, in the order of `paths`.
#[napi]
pub async fn stat_files(paths: Vec<String>) -> Result<Vec<Option<NativeFileStat>>> {
    let stats = tokio::task::spawn_blocking(move || core::stat_files(&paths)).await.map_err(blocking_error)?;

    Ok(stats
        .into_iter()
        .map(|stat| stat.map(|stat| NativeFileStat { is_file: stat.is_file, mtime_ms: stat.mtime_ms, size: stat.size }))
        .collect())
}
