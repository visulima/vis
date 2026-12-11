//! The v2 content-addressable store and action cache on disk (`src/cas/`): sha256 digests of files, blobs staged
//! under `v2/tmp/` and renamed into place, blobs copied out to the workspace, and the small atomic text files of the
//! action cache and the task-hash index. Paths are built by `src/cas/paths.ts` and handed in whole, so the layout
//! has one definition.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sha2::{Digest, Sha256};

use crate::cache_write::unique_id;

/// A file system call that failed, and on what.
#[derive(Debug)]
pub struct CasError {
    pub operation: &'static str,
    pub path: PathBuf,
    pub source: io::Error,
}

impl std::fmt::Display for CasError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({} {})", self.source, self.operation, self.path.display())
    }
}

impl std::error::Error for CasError {}

fn failed<'a>(operation: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> CasError + 'a {
    move |source| CasError { operation, path: path.to_owned(), source }
}

/// The lowercase hex sha256 of a file's contents and the size `stat` reported for it, read in chunks; `None` when
/// the file cannot be stat'ed or read.
pub fn digest_file(path: &Path) -> Option<(String, u64)> {
    let size = fs::metadata(path).ok()?.len();
    let mut file = File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];

    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => hasher.update(&buffer[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }

    let hash = hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect();

    Some((hash, size))
}

/// Whether `blob` is a file of `size` bytes.
pub fn contains_blob(blob: &Path, size: f64) -> bool {
    fs::metadata(blob).is_ok_and(|metadata| metadata.is_file() && metadata.len() as f64 == size)
}

/// Sets the access and modification times of `path` to now, which the CAS sweep reads as the last use.
pub fn touch(path: &Path) -> io::Result<()> {
    let now = SystemTime::now();
    let times = fs::FileTimes::new().set_accessed(now).set_modified(now);

    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::OpenOptionsExt;

        // FILE_WRITE_ATTRIBUTES: enough to set the times, also on a read-only file.
        fs::OpenOptions::new().access_mode(0x100).open(path)?
    };
    // Either access is enough to set the times; a blob may be readable only or writable only.
    #[cfg(not(windows))]
    let file = File::open(path).or_else(|_| fs::OpenOptions::new().write(true).open(path))?;

    file.set_times(times)
}

/// What a blob is stored from.
pub enum BlobSource<'a> {
    File(&'a Path),
    Bytes(&'a [u8]),
}

/// Stores `source` as `blob` (a blob of `size` bytes already there is only touched): copied to a staging file in
/// `tmp_dir`, then renamed into place. A rename that loses to a concurrent writer of the same blob is a success.
pub fn put_blob(blob: &Path, tmp_dir: &Path, size: f64, source: BlobSource<'_>) -> Result<(), CasError> {
    if contains_blob(blob, size) {
        let _ = touch(blob);

        return Ok(());
    }

    let staging = PathBuf::from(format!("{}/{}", tmp_dir.display(), unique_id()));

    fs::create_dir_all(tmp_dir).map_err(failed("mkdir", tmp_dir))?;

    let staged = match source {
        BlobSource::File(path) => copy_file(path, &staging),
        BlobSource::Bytes(bytes) => fs::write(&staging, bytes).map_err(failed("write", &staging)),
    };

    if let Err(error) = staged {
        let _ = fs::remove_file(&staging);

        return Err(error);
    }

    let parent = blob.parent().unwrap_or(blob);
    let placed = fs::create_dir_all(parent)
        .map_err(failed("mkdir", parent))
        .and_then(|()| fs::rename(&staging, blob).map_err(failed("rename", blob)));

    match placed {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&staging);

            if matches!(error.source.kind(), io::ErrorKind::AlreadyExists | io::ErrorKind::DirectoryNotEmpty) {
                Ok(())
            } else {
                Err(error)
            }
        }
    }
}

/// Copies `from` into `to` byte for byte, creating or truncating `to` with the default mode (no permissions copied).
fn copy_file(from: &Path, to: &Path) -> Result<(), CasError> {
    let mut source = File::open(from).map_err(failed("open", from))?;
    let mut destination = File::create(to).map_err(failed("open", to))?;

    io::copy(&mut source, &mut destination).map_err(failed("copy", to))?;

    Ok(())
}

/// Copies `blob` to `destination`, creating its directory, and touches the blob: `false` when the blob is not in the
/// store.
pub fn fetch_blob(blob: &Path, destination: &Path) -> Result<bool, CasError> {
    if fs::metadata(blob).is_err() {
        return Ok(false);
    }

    let parent = destination.parent().unwrap_or(destination);

    fs::create_dir_all(parent).map_err(failed("mkdir", parent))?;
    copy_file(blob, destination)?;

    let _ = touch(blob);

    Ok(true)
}

/// Writes `content` to `path` through a staging file in `tmp_dir` and a rename, so a reader sees the old content or
/// the new, never part of it.
pub fn write_atomic(path: &Path, tmp_dir: &Path, content: &[u8]) -> Result<(), CasError> {
    let staging = PathBuf::from(format!("{}/{}", tmp_dir.display(), unique_id()));
    let parent = path.parent().unwrap_or(path);

    fs::create_dir_all(tmp_dir).map_err(failed("mkdir", tmp_dir))?;
    fs::create_dir_all(parent).map_err(failed("mkdir", parent))?;
    fs::write(&staging, content).map_err(failed("write", &staging))?;

    fs::rename(&staging, path).map_err(|source| {
        let _ = fs::remove_file(&staging);

        CasError { operation: "rename", path: path.to_owned(), source }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cas-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        dir
    }

    #[test]
    fn digests_a_file() {
        let dir = scratch("digest");

        fs::write(dir.join("a"), "abc").unwrap();

        assert_eq!(
            digest_file(&dir.join("a")),
            Some(("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(), 3))
        );
        assert_eq!(digest_file(&dir.join("missing")), None);
    }

    #[test]
    fn puts_fetches_and_writes_atomically() {
        let dir = scratch("put");
        let blob = dir.join("v2/cas/ab/abc");
        let tmp = dir.join("v2/tmp");

        put_blob(&blob, &tmp, 5.0, BlobSource::Bytes(b"hello")).unwrap();
        assert!(contains_blob(&blob, 5.0));
        assert!(!contains_blob(&blob, 4.0));

        fs::write(dir.join("source"), "other").unwrap();
        put_blob(&blob, &tmp, 5.0, BlobSource::File(&dir.join("source"))).unwrap();
        assert_eq!(fs::read_to_string(&blob).unwrap(), "hello");
        assert!(put_blob(&dir.join("v2/cas/cd/cde"), &tmp, 1.0, BlobSource::File(&dir.join("gone"))).is_err());
        assert_eq!(fs::read_dir(&tmp).unwrap().count(), 0);

        assert!(fetch_blob(&blob, &dir.join("out/deep/file")).unwrap());
        assert_eq!(fs::read_to_string(dir.join("out/deep/file")).unwrap(), "hello");
        assert!(!fetch_blob(&dir.join("v2/cas/ff/fff"), &dir.join("out/x")).unwrap());

        write_atomic(&dir.join("v2/ac/ab/abc.json"), &tmp, b"{}\n").unwrap();
        assert_eq!(fs::read_to_string(dir.join("v2/ac/ab/abc.json")).unwrap(), "{}\n");
    }
}
