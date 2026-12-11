//! The v2 content-addressable store and action cache for `src/cas/`, on the blocking pool. Every path comes in whole,
//! built by `src/cas/paths.ts`.

use std::path::Path;

use napi::bindgen_prelude::*;
use napi_derive::napi;
use task_runner_core as core;

fn blocking_error(error: tokio::task::JoinError) -> Error {
    Error::new(Status::GenericFailure, error.to_string())
}

fn cas_error(error: core::CasError) -> Error {
    Error::new(Status::GenericFailure, error.to_string())
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(blocking_error)
}

/// A sha256 digest, as REAPI spells it.
#[napi(object, object_from_js = false)]
pub struct CasFileDigest {
    pub hash: String,
    pub size_bytes: f64,
}

/// The sha256 of a file's contents and its size, or `null` when it cannot be read.
#[napi]
pub async fn cas_digest_file(path: String) -> Result<Option<CasFileDigest>> {
    blocking(move || {
        core::digest_file(Path::new(&path)).map(|(hash, size)| CasFileDigest { hash, size_bytes: size as f64 })
    })
    .await
}

/// Whether `blobPath` is a file of `sizeBytes` bytes.
#[napi]
pub async fn cas_contains_blob(blob_path: String, size_bytes: f64) -> Result<bool> {
    blocking(move || core::contains_blob(Path::new(&blob_path), size_bytes)).await
}

/// Stores the file at `sourcePath` as `blobPath`, staged in `tmpDirectory` and renamed into place; a blob already
/// there is touched instead.
#[napi]
pub async fn cas_put_blob_from_file(
    blob_path: String,
    tmp_directory: String,
    size_bytes: f64,
    source_path: String,
) -> Result<()> {
    blocking(move || {
        core::put_blob(
            Path::new(&blob_path),
            Path::new(&tmp_directory),
            size_bytes,
            core::BlobSource::File(Path::new(&source_path)),
        )
    })
    .await?
    .map_err(cas_error)
}

/// `casPutBlobFromFile` for bytes in memory.
#[napi]
pub async fn cas_put_blob_from_bytes(
    blob_path: String,
    tmp_directory: String,
    size_bytes: f64,
    bytes: Buffer,
) -> Result<()> {
    let bytes = bytes.to_vec();

    blocking(move || {
        core::put_blob(Path::new(&blob_path), Path::new(&tmp_directory), size_bytes, core::BlobSource::Bytes(&bytes))
    })
    .await?
    .map_err(cas_error)
}

/// Copies `blobPath` to `destination` and touches the blob: `false` when the blob is not in the store.
#[napi]
pub async fn cas_fetch_blob(blob_path: String, destination: String) -> Result<bool> {
    blocking(move || core::fetch_blob(Path::new(&blob_path), Path::new(&destination))).await?.map_err(cas_error)
}

/// Sets the access and modification times of `path` to now.
#[napi]
pub async fn cas_touch(path: String) -> Result<()> {
    let target = path.clone();

    blocking(move || core::touch(Path::new(&target)))
        .await?
        .map_err(|error| Error::new(Status::GenericFailure, format!("{error} (utimes {path})")))
}

/// Writes `content` to `path` through a staging file in `tmpDirectory` and a rename.
#[napi]
pub async fn cas_write_atomic(path: String, tmp_directory: String, content: String) -> Result<()> {
    blocking(move || core::write_atomic(Path::new(&path), Path::new(&tmp_directory), content.as_bytes()))
        .await?
        .map_err(cas_error)
}

/// The text of `path` decoded as UTF-8 (invalid bytes replaced), or `null` when it cannot be read.
#[napi]
pub async fn cas_read_text(path: String) -> Result<Option<String>> {
    blocking(move || std::fs::read(&path).ok().map(|bytes| String::from_utf8_lossy(&bytes).into_owned())).await
}
