//! A task's declared outputs inside a local cache entry, in the layout `Cache.put` and
//! `Cache.restoreOutputs` (`src/cache.ts`, `archiveOutputsCompressed` and
//! `restoreOutputsCompressed`) use, so either side reads what the other wrote:
//!
//! - `outputs.tar.br`: a tar archive of the output files in a brotli stream (text mode,
//!   quality 4), each file under its workspace-relative path;
//! - `outputs-manifest.json`: a JSON array of the output paths the archive was made from,
//!   written last. A restore swaps at exactly these paths.
//!
//! The contract is that each side reads the other's archive, mode and mtime included. The
//! bytes need not be equal (nothing hashes the archive), and are not: the Rust writer streams
//! and the TypeScript writer builds the whole tar in memory.
//!
//! # What the TypeScript side does that this module reproduces
//!
//! Recorded by running it (`__tests__/unit/native-run-outputs-parity.test.ts`):
//!
//! - **Empty files, empty directories and symlinks do not survive a restore.** The archive
//!   holds a 0-byte file (as a header with no data), but the extractor writes only entries
//!   that have data, so the file is not restored. Directories and symlinks are never archived.
//!   An output that is only such things leaves nothing in the extracted tree, and the swap
//!   then fails on the missing source: the whole restore is `false` and the existing tree stays.
//! - **Entry names are sanitised, not refused** (the tar reader does it before the traversal
//!   check): `\` becomes `/`, a drive prefix and leading `/` are dropped, `.` and empty parts
//!   vanish and `..` pops a part (`../x` is extracted as `x`). Only a name that is empty after
//!   that, such as `..`, is refused, and one refusal fails the restore.
//! - **A path over 100 bytes is stored cut short by the TypeScript writer** (its tar writer has a
//!   100-byte name field and no long-name extension). Its reader does understand a GNU long
//!   name. So a file under a long path that Node stored is restored under the cut-short name by
//!   Node and by this module alike (a defect on the Node side, kept so both restore the same
//!   tree), while an archive this module wrote holds the full name in a GNU long-name entry,
//!   which Node restores correctly.
//! - A file is created with `open(O_CREAT, mode)`, so the mode is subject to the umask and a
//!   setuid bit may be dropped by the platform; with `preserve_perms` off it gets `0666`.
//!   Directories made by the extraction get `0777` under the umask, and carry no mtime.
//! - A manifest that is not a JSON array of strings, or that names the workspace root or an
//!   empty path, makes the restore `false` and touches nothing. An empty array is a success
//!   that does nothing.
//!
//! - **A pre-1970 mtime is stored as text with a minus sign** (`-2201441000` for 1960), because
//!   its writer pads `-<octal>` on the left with zeros: a value within about four years of 1970
//!   is `000000000-1`, which its reader takes as 0 (the epoch). The tar crate's own reader fails
//!   on any of these, so the field is read here the way `parseInt(field, 8)` does (also a
//!   base-256 negative), only when `preserve_mtime` is on, and the writer produces the same text
//!   for a negative value.
//! - **The seconds in a header** are those of the staged copy its writer archives. On Node 22 and
//!   24 (macOS and Linux alike) that copy has the original's time rounded to the nearest
//!   millisecond, because the asynchronous `cp` sets it through a `Date`; the writer then divides
//!   by 1000 and truncates toward zero, so a time within half a millisecond below a second is
//!   stored as the next second. `header_seconds` reproduces that. On Node 26 the copy keeps the
//!   nanoseconds (and on macOS it was seen to do either from one run to the next), so for such a
//!   time the TypeScript archive can hold the second below. The difference is one second, on
//!   files whose time is within half a millisecond of a second boundary.
//! - **Overlapping outputs.** Its writer copies the outputs concurrently, so for `dist` and
//!   `dist/types/a.d.ts` which of the two reaches the manifest is a race, and its restore of a
//!   manifest that holds both fails (the inner path is gone once `dist` has moved). Here a path
//!   with an ancestor in the same list, and a repeated path (compared by components, so `./dist/`
//!   is `dist`), is dropped, on store and on restore alike: the manifest of `["dist",
//!   "dist/types/a.d.ts"]` is `["dist"]`, and a manifest that holds both restores.
//!
//! Where this module is stricter on purpose: a manifest path that is absolute or contains `..`
//! is refused (the TypeScript side would join it into the cache entry's directory), and
//! removing a replaced or discarded tree makes a read-only directory writable first, so a
//! read-only old output never leaves an `.old-` path behind. An existing destination is found
//! with `symlink_metadata`, so a dangling symlink there is backed up and put back by a rollback,
//! where a restore that follows links would replace it with no way back.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, FileTimes, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use xxhash_rust::xxh3::xxh3_64;

use crate::cache_write::unique_id;

/// The archive of an entry's outputs.
pub const ARCHIVE_FILE: &str = "outputs.tar.br";
/// The sidecar naming the output paths the archive holds.
pub const MANIFEST_FILE: &str = "outputs-manifest.json";

/// `BROTLI_PARAM_QUALITY` of `BROTLI_COMPRESS_OPTIONS` in `src/archive.ts`.
const BROTLI_QUALITY: i32 = 4;
const BROTLI_BUFFER: usize = 64 * 1024;

/// Why outputs were not written. `Display` reads `outputs write failed: <message>`.
#[derive(Debug)]
pub struct OutputsError {
    operation: &'static str,
    path: PathBuf,
    source: io::Error,
}

impl fmt::Display for OutputsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "outputs write failed: {} ({} {})", self.source, self.operation, self.path.display())
    }
}

impl std::error::Error for OutputsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

fn write_error<'a>(operation: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> OutputsError + 'a {
    move |source| OutputsError { operation, path: path.to_path_buf(), source }
}

/// A file to archive: its parts of the workspace-relative path, and what the header records.
struct SourceFile {
    parts: Vec<String>,
    source: PathBuf,
    mode: u32,
    /// Seconds since the epoch, negative before 1970.
    mtime: i64,
}

/// Archives `relative_paths` (workspace-relative, already resolved: this does not expand
/// globs) of `workspace_root` into `entry_dir` as `outputs.tar.br` and `outputs-manifest.json`,
/// as `archiveOutputsCompressed` does after `resolveOutputs`.
///
/// Returns the paths that were archived, in input order, which is the manifest; `None`, with
/// nothing written, when none was. A path that has an ancestor in the list, or repeats one, is
/// left out of the manifest and of the archive (see the module documentation). A path is skipped, as one that cannot be copied is on the
/// TypeScript side, when it does not exist, cannot be read, holds a named pipe or socket, a
/// name that is not UTF-8, or is not a plain relative path (absolute, empty or with `..`).
///
/// The archive is what `collectEntries` (`src/archive.ts`) lists, depth first with the names of
/// each directory in UTF-16 code unit order: regular files only (symlinks and special files are
/// left out, a directory with no file in it does not appear), with the low 12 bits of the mode
/// and the mtime in seconds.
///
/// On an error the archive and the manifest this call wrote are removed, and the caller
/// discards `entry_dir` (it is the temporary directory `Cache.put` swaps into place).
pub fn write_outputs(
    workspace_root: &Path,
    entry_dir: &Path,
    relative_paths: &[String],
) -> Result<Option<Vec<String>>, OutputsError> {
    let mut staged = Vec::new();
    let mut found = Vec::new();

    for relative in relative_paths {
        if let Some(files) = stage_output(workspace_root, relative) {
            staged.push(relative.clone());
            found.push(files);
        }
    }

    if staged.is_empty() {
        return Ok(None);
    }

    // The collapse is over what could be staged: an ancestor that could not be copied does not
    // stand for the paths below it.
    let kept = non_overlapping(&staged);
    let mut files: Vec<SourceFile> = Vec::new();
    let mut manifest_paths = Vec::with_capacity(kept.len());

    for index in kept {
        manifest_paths.push(staged[index].clone());
        files.append(&mut found[index]);
    }

    let staged = manifest_paths;

    files.sort_by(|a, b| cmp_parts(&a.parts, &b.parts));
    files.dedup_by(|a, b| a.parts == b.parts);

    let archive = entry_dir.join(ARCHIVE_FILE);

    if let Err(error) = write_archive(&archive, &files) {
        let _ = fs::remove_file(&archive);

        return Err(error);
    }

    let manifest = entry_dir.join(MANIFEST_FILE);
    // `JSON.stringify` of an array of strings: no spaces, the same escapes.
    let written = serde_json::to_string(&staged)
        .map_err(|error| OutputsError {
            operation: "serialise",
            path: manifest.clone(),
            source: io::Error::other(error),
        })
        .and_then(|json| fs::write(&manifest, json).map_err(write_error("write", &manifest)));

    if let Err(error) = written {
        let _ = fs::remove_file(&archive);
        let _ = fs::remove_file(&manifest);

        return Err(error);
    }

    Ok(Some(staged))
}

/// The indices of the paths that stay when a path with an ancestor in the list, and a repeat of
/// an earlier path, are dropped. Paths are compared by their components; every path given must
/// be a plain relative path (an invalid one is kept as it is). The order is the input's.
fn non_overlapping(paths: &[String]) -> Vec<usize> {
    let parts: Vec<Option<Vec<&str>>> = paths.iter().map(|path| path_parts(path)).collect();
    let mut first: HashMap<&[&str], usize> = HashMap::new();

    for (index, parts) in parts.iter().enumerate() {
        if let Some(parts) = parts {
            first.entry(parts.as_slice()).or_insert(index);
        }
    }

    (0..paths.len())
        .filter(|&index| match &parts[index] {
            None => true,
            Some(parts) => {
                first.get(parts.as_slice()) == Some(&index)
                    && (1..parts.len()).all(|length| !first.contains_key(&parts[..length]))
            }
        })
        .collect()
}

/// The parts of a workspace-relative path, or `None` when it is not a plain relative path.
fn path_parts(relative: &str) -> Option<Vec<&str>> {
    if relative.starts_with('/') || relative.starts_with('\\') {
        return None;
    }

    let mut parts = Vec::new();

    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            other if is_plain_name(other) => parts.push(other),
            _ => return None,
        }
    }

    (!parts.is_empty()).then_some(parts)
}

/// One ordinary name: no separator, drive or root of the platform in it. A part that is not
/// would make `PathBuf::push` replace or leave the base path (`C:` on Windows). On Unix every
/// part left after the `..` and empty checks passes, whatever characters it has.
fn is_plain_name(part: &str) -> bool {
    let mut components = Path::new(part).components();

    matches!((components.next(), components.next()), (Some(Component::Normal(_)), None))
}

/// The files `fs.cp` plus `collectEntries` take from one output, or `None` when the copy would
/// have failed (so the path is not staged and not in the manifest).
fn stage_output(workspace_root: &Path, relative: &str) -> Option<Vec<SourceFile>> {
    let parts: Vec<String> = path_parts(relative)?.into_iter().map(str::to_owned).collect();
    let mut source = workspace_root.to_path_buf();

    source.extend(&parts);

    let file_type = fs::symlink_metadata(&source).ok()?.file_type();
    let mut files = Vec::new();

    collect(&source, parts, file_type, &mut files).ok()?;

    Some(files)
}

fn collect(path: &Path, parts: Vec<String>, file_type: fs::FileType, files: &mut Vec<SourceFile>) -> io::Result<()> {
    if file_type.is_dir() {
        for child in fs::read_dir(path)? {
            let child = child?;
            let name = child
                .file_name()
                .into_string()
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "a name that is not UTF-8"))?;
            let mut child_parts = parts.clone();

            child_parts.push(name);
            collect(&child.path(), child_parts, child.file_type()?, files)?;
        }

        Ok(())
    } else if file_type.is_file() {
        // The open is the readability check `cp` makes; the same handle gives the header's fields.
        let metadata = File::open(path)?.metadata()?;

        files.push(SourceFile {
            parts,
            source: path.to_path_buf(),
            mode: mode_bits(&metadata),
            mtime: metadata.modified().map_or(0, header_seconds),
        });

        Ok(())
    } else if is_pipe_or_socket(&file_type) {
        Err(io::Error::new(io::ErrorKind::InvalidInput, "a named pipe or socket cannot be copied"))
    } else {
        // A symlink, or a device node: copied or not, `collectEntries` leaves it out.
        Ok(())
    }
}

/// The seconds the TypeScript writer records for a modification time on Node 22 and 24. It
/// archives a staged copy of the file, and its asynchronous `cp` with `preserveTimestamps` gives
/// the copy the time of the original through a `Date`, which holds whole milliseconds:
/// `Math.round(mtimeMs)`, with `mtimeMs` computed as Node's `stat` does (`sec * 1000 + nsec / 1e6`
/// in a double, so a time within half a millisecond below a second is the next second). Its tar
/// writer then divides the copy's milliseconds by 1000 and truncates toward zero.
///
/// Node 26 was seen to keep the nanoseconds of the copy, which gives the second below for such a
/// time; the module documentation says so.
fn header_seconds(modified: SystemTime) -> i64 {
    let (seconds, nanos) = match modified.duration_since(UNIX_EPOCH) {
        Ok(after) => (i64::try_from(after.as_secs()).unwrap_or(i64::MAX), after.subsec_nanos()),
        Err(before) => {
            let before = before.duration();
            let whole = i64::try_from(before.as_secs()).unwrap_or(i64::MAX);

            // `statx` reports a time before the epoch as a negative second and a positive fraction.
            match before.subsec_nanos() {
                0 => (-whole, 0),
                fraction => (-whole - 1, 1_000_000_000 - fraction),
            }
        }
    };
    let milliseconds = seconds as f64 * 1000.0 + f64::from(nanos) / 1e6;

    // `Math.round` rounds a half up; the cast cuts toward zero, as the division by 1000 does.
    ((milliseconds + 0.5).floor() as i64) / 1000
}

/// The 12-byte mtime field of a header the way the TypeScript writer writes it:
/// `padStart(11, "0")` of the octal text (`-<octal>` below zero, so the zeros land left of the
/// minus sign), cut at 12 bytes, the rest NUL.
fn mtime_field(seconds: i64) -> [u8; 12] {
    let octal = if seconds < 0 { format!("-{:o}", seconds.unsigned_abs()) } else { format!("{seconds:o}") };
    let text = format!("{octal:0>11}");
    let mut field = [0_u8; 12];
    let length = text.len().min(12);

    field[..length].copy_from_slice(&text.as_bytes()[..length]);

    field
}

/// The value of a header's mtime field as `parseInt(field, 8)` reads it (an optional sign, then
/// octal digits up to the first other byte), or a base-256 number when the top bit is set.
/// `None` when it holds no number. The tar crate's own reader fails on a minus sign.
fn parse_mtime_field(field: &[u8; 12]) -> Option<i64> {
    if field[0] & 0x80 != 0 {
        let mut value: i128 = if field[0] == 0xff { -1 } else { 0 };

        for &byte in &field[1..] {
            value = (value << 8) | i128::from(byte);
        }

        return i64::try_from(value).ok();
    }

    let text = field.iter().take_while(|&&byte| byte != 0).map(|&byte| char::from(byte)).collect::<String>();
    let text = text.trim_start();
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let digits: String = digits.chars().take_while(|digit| ('0'..='7').contains(digit)).collect();
    let magnitude = i64::from_str_radix(&digits, 8).ok()?;

    Some(if negative { -magnitude } else { magnitude })
}

fn system_time(seconds: i64) -> Option<SystemTime> {
    let offset = Duration::from_secs(seconds.unsigned_abs());

    if seconds < 0 {
        UNIX_EPOCH.checked_sub(offset)
    } else {
        UNIX_EPOCH.checked_add(offset)
    }
}

#[cfg(unix)]
fn is_pipe_or_socket(file_type: &fs::FileType) -> bool {
    use std::os::unix::fs::FileTypeExt;

    file_type.is_fifo() || file_type.is_socket()
}

#[cfg(not(unix))]
fn is_pipe_or_socket(_: &fs::FileType) -> bool {
    false
}

#[cfg(unix)]
fn mode_bits(metadata: &fs::Metadata) -> u32 {
    use std::os::unix::fs::MetadataExt;

    metadata.mode() & 0o7777
}

#[cfg(not(unix))]
fn mode_bits(metadata: &fs::Metadata) -> u32 {
    if metadata.permissions().readonly() {
        0o444
    } else {
        0o644
    }
}

/// `a < b` of JavaScript strings: UTF-16 code units, which is not the byte order of UTF-8
/// once a name has a character outside the basic plane.
fn cmp_utf16(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// The order of a depth-first walk that sorts the names of each directory: part by part.
fn cmp_parts(a: &[String], b: &[String]) -> Ordering {
    for (left, right) in a.iter().zip(b) {
        match cmp_utf16(left, right) {
            Ordering::Equal => {}
            other => return other,
        }
    }

    a.len().cmp(&b.len())
}

fn write_archive(archive: &Path, files: &[SourceFile]) -> Result<(), OutputsError> {
    let file = File::create(archive).map_err(write_error("create", archive))?;
    let params = brotli::enc::BrotliEncoderParams {
        quality: BROTLI_QUALITY,
        mode: brotli::enc::backward_references::BrotliEncoderMode::BROTLI_MODE_TEXT,
        ..Default::default()
    };
    let encoder = brotli::CompressorWriter::with_params(BufWriter::new(file), BROTLI_BUFFER, &params);
    let mut builder = tar::Builder::new(encoder);
    let mut data = Vec::new();

    for source in files {
        data.clear();

        File::open(&source.source)
            .and_then(|mut opened| opened.read_to_end(&mut data))
            .map_err(write_error("read", &source.source))?;

        let mut header = tar::Header::new_gnu();

        header.set_size(data.len() as u64);
        header.set_mode(source.mode);
        // Set again below as the text the TypeScript writer writes, which `set_mtime` cannot for a negative value.
        header.as_old_mut().mtime = mtime_field(source.mtime);
        header.set_uid(0);
        header.set_gid(0);

        // A name over 100 bytes goes into a GNU long-name entry: what the TypeScript reader
        // understands, unlike its own writer, which cuts the name.
        builder
            .append_data(&mut header, source.parts.join("/"), data.as_slice())
            .map_err(write_error("write", archive))?;
    }

    let encoder = builder.into_inner().map_err(write_error("write", archive))?;
    let mut buffered = encoder.finish().map_err(write_error("write", archive))?;

    buffered.flush().map_err(write_error("write", archive))
}

/// Per-call fidelity of a restore. Both default to `true`, as `ExtractOptions` does.
#[derive(Clone, Copy, Debug)]
pub struct RestoreOptions {
    pub preserve_mtime: bool,
    pub preserve_perms: bool,
}

impl Default for RestoreOptions {
    fn default() -> Self {
        Self { preserve_mtime: true, preserve_perms: true }
    }
}

/// Why a restore did not happen: the cache entry or the extraction was unusable, or a swap
/// step failed (and was rolled back). `Cache.restoreOutputs` answers `false` for all of them.
#[derive(Debug)]
pub struct RestoreError {
    message: String,
    busy: bool,
}

impl RestoreError {
    /// The restore did not start because another restore of the same outputs held a lock for too long. Nothing was
    /// moved, and the outputs in the workspace may be half way through that other restore: they are not "kept".
    pub fn is_busy(&self) -> bool {
        self.busy
    }
}

impl fmt::Display for RestoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "outputs restore failed: {}", self.message)
    }
}

impl std::error::Error for RestoreError {}

fn failed(step: &str, detail: impl fmt::Display) -> RestoreError {
    RestoreError { message: format!("{step}: {detail}"), busy: false }
}

/// Restores the outputs `entry_dir` holds into `workspace_root`, as `restoreOutputsCompressed`
/// does. `Ok` is its `true`: the outputs are in place, or the entry has no archive and there
/// is nothing to do. `Err` is its `false`, and the workspace is as it was, apart from an earlier,
/// interrupted restore that this one puts right first (see [Recovery](#recovery)).
///
/// 1. The restore takes its locks (see [Locks](#locks)): one for the entry, then one per
///    destination bucket in index order. A lock that stays held past 30 s fails the restore
///    ([`RestoreError::is_busy`]) before anything moves, and so does a lock that cannot be made or taken.
/// 2. Recovery of interrupted swaps whose destinations share a lock with this one.
/// 3. The archive is extracted into `<entry>/.restore-<id>`. The manifest gives the swap roots,
///    the exact output paths and not the archive's top directory (which for `packages/x/dist` is
///    `packages`, with every sibling in it). No manifest, or one that is not an array of
///    strings, is a failure; a path that is empty, the workspace root, absolute or with `..` is
///    too, before anything moves.
/// 4. A journal of the swap is written (see Recovery). Then, for each path, in sorted order: the
///    extracted tree is moved to `<path>.restoring-<id>` (a copy when it is on another file
///    system), an existing `<path>` is moved to `<path>.old-<id>`, and the new tree is moved to `<path>`.
/// 5. Any failure undoes every step, so the old trees are back and no new tree is in place. After
///    every path is installed the journal is marked committed, the old trees are removed, and the journal is deleted.
///
/// No `.restore-`, `.restoring-`, `.old-` or `.failed-` path is left behind, except an `.old-` tree
/// whose move back failed, which is kept rather than deleted, with the journal that names it, and
/// moved back by the next restore of that path. Directories the swap had to create above a path stay.
///
/// # Locks
///
/// Advisory file locks (`File::try_lock`, so `flock` on Unix and `LockFileEx` on Windows) on files in
/// `<cache dir>/.outputs-locks/`, where `<cache dir>` is the parent of `entry_dir`. A lock is held
/// by an open file, so the operating system drops it when the process dies, however it dies, and
/// a holder that is alive is never taken for dead. The number of lock files is fixed: an entry, and a
/// destination, hash into one of 64 files of its kind (so a restore of any width holds at most 65
/// descriptors, and two destinations can share a lock, which only makes them wait for each other).
/// The key is the destination with its parent made canonical, in lower case on macOS and Windows, whose
/// file systems are case-insensitive by default. Two restores of the same destination, or of the same
/// entry, run one after the other, in one process or in several. Lock files are never removed (removing
/// one while another process waits on it would let two holders in).
///
/// What the locks do not cover: restores that use a different cache directory (they have different
/// lock files), a restore by a build of this code that has no locks, a tool that moves the same paths,
/// and a cache cleaning that removes the lock directory while a restore runs.
///
/// # Recovery
///
/// What a killed restore leaves is found from its journal, never from the names of files. Before the
/// first rename of a swap, the restore writes `journal-<id>.json` into the lock directory (written to a
/// temporary file, then renamed into place): the exact `destination`, `<path>.restoring-<id>` and
/// `<path>.old-<id>` paths of each destination, the lock files the swap holds, and the time. After the
/// last install it renames the file to `journal-<id>.committed`, which is the point of no return; it
/// deletes the journal when no path the journal names is left. A path the restore has no UTF-8 name for
/// cannot be written down exactly: such a restore runs with its locks and without a journal.
///
/// A restore recovers the journals that share a lock file with its destinations, oldest first, when it can
/// take every lock file the journal lists without waiting (an owner that is alive holds them):
///
/// - **committed**: the old trees are removed, as the restore would have done;
/// - **not committed**: the swap is undone as a unit. For each destination whose `.old-<id>` exists, the
///   tree at the destination, which only that swap can have put there when its `.restoring-<id>` is gone,
///   is removed and the old tree is moved back; a `.restoring-<id>` is removed. A destination that exists
///   with its `.restoring-<id>` still beside it was made by someone else: nothing there is touched and the
///   journal stays. So does the journal of a destination an earlier journal of the same pass already
///   restored, and one whose move back failed;
/// - **rolled back** (a restore that failed, was undone in its own process, and could not move a backup
///   back): the backup is moved back into a destination that is missing, and nothing is removed.
///
/// A journal is acted on only when it names what a restore of this workspace writes (see `is_trustworthy`).
///
/// The journal is deleted once none of its paths exist. A file next to an output that no journal names,
/// whatever its name, is not touched: `dist.old-backup` of a user, or the swap of a restore that has no journal.
///
/// The staging `.restore-<id>` directories inside the entry are removed under the entry lock, since a restore
/// of that entry that is alive holds it.
pub fn restore_outputs(workspace_root: &Path, entry_dir: &Path, options: RestoreOptions) -> Result<(), RestoreError> {
    restore_with(workspace_root, entry_dir, options, &|from, to| fs::rename(from, to))
}

struct Swap {
    /// The path in the workspace.
    destination: PathBuf,
    /// Where the new tree waits next to it.
    prepared: PathBuf,
    /// Where the old tree waits while the new one is installed.
    backup: PathBuf,
    /// The parts of the path inside the extracted tree.
    parts: Vec<String>,
    backed_up: bool,
    installed: bool,
}

type Rename<'a> = &'a dyn Fn(&Path, &Path) -> io::Result<()>;

/// How long a restore waits for a lock another restore holds. A restore of a large tree takes
/// seconds; one that holds a lock for longer than this is stuck, and this one gives up.
const LOCK_TIMEOUT: Duration = Duration::from_secs(30);
const LOCK_POLL: Duration = Duration::from_millis(5);
const LOCK_DIR: &str = ".outputs-locks";
/// How many lock files of each kind there are, and so the most a restore holds.
const LOCK_BUCKETS: u64 = 64;
const JOURNAL_PREFIX: &str = "journal-";

/// Where the locks and journals are, and how long a lock is waited for.
struct Locking {
    dir: PathBuf,
    timeout: Duration,
}

fn locking_for(entry_dir: &Path) -> Result<Locking, RestoreError> {
    let Some(cache_dir) = entry_dir.parent() else {
        return Err(failed("lock", format!("{} has no cache directory to keep its locks in", entry_dir.display())));
    };

    Ok(Locking { dir: cache_dir.join(LOCK_DIR), timeout: LOCK_TIMEOUT })
}

/// A held lock: released when dropped, and by the operating system when the process ends.
struct Lock {
    _file: File,
}

/// The locks of one restore, by file name.
#[derive(Default)]
struct Held {
    locks: Vec<(String, Lock)>,
}

impl Held {
    fn holds(&self, name: &str) -> bool {
        self.locks.iter().any(|(held, _)| held == name)
    }
}

/// `path` with its parent directory made canonical, as far as that exists, so that two spellings
/// of one directory (a symlinked `/tmp`, a link inside the workspace) name one lock.
fn lock_key(path: &Path) -> PathBuf {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { return path.to_path_buf() };
    let mut missing: Vec<&std::ffi::OsStr> = Vec::new();
    let mut existing = parent;

    let mut key = loop {
        if let Ok(canonical) = fs::canonicalize(existing) {
            break canonical;
        }

        match (existing.parent(), existing.file_name()) {
            (Some(above), Some(part)) => {
                missing.push(part);
                existing = above;
            }
            _ => break parent.to_path_buf(),
        }
    };

    key.extend(missing.iter().rev());
    key.push(name);

    key
}

/// The lock file index of `path`. Lower case on the platforms whose file systems fold case by default:
/// two spellings of one directory entry must not take two locks, and a folded key on a case-sensitive
/// volume only makes two restores wait for each other.
fn bucket(path: &Path) -> usize {
    let key = lock_key(path);

    #[cfg(any(target_os = "macos", windows))]
    let bytes = key.to_string_lossy().to_lowercase().into_bytes();
    #[cfg(not(any(target_os = "macos", windows)))]
    let bytes = key.as_os_str().as_encoded_bytes().to_vec();

    (xxh3_64(&bytes) % LOCK_BUCKETS) as usize
}

fn lock_file(kind: &str, index: usize) -> String {
    format!("{kind}-{index:02}.lock")
}

/// The lock directory, readable by its owner only on Unix: what is in it decides what a later restore moves.
fn make_lock_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;

        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir)
    }
}

fn open_lock(dir: &Path, name: &str) -> Result<(File, PathBuf), RestoreError> {
    let path = dir.join(name);
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|error| failed("lock", format!("cannot open {}: {error}", path.display())))?;

    Ok((file, path))
}

/// Takes the lock `name` in `dir`, polling until `deadline`. Nothing here falls back to going on unlocked:
/// a lock that cannot be opened or taken fails the restore, and so does one another restore holds for too long.
fn acquire(dir: &Path, name: &str, deadline: Instant, timeout: Duration) -> Result<Lock, RestoreError> {
    let (file, path) = open_lock(dir, name)?;

    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Lock { _file: file }),
            Err(fs::TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    return Err(RestoreError {
                        message: format!(
                            "lock: another restore of these outputs still holds {} after {timeout:?}; nothing was moved",
                            path.display()
                        ),
                        busy: true,
                    });
                }

                std::thread::sleep(LOCK_POLL);
            }
            Err(fs::TryLockError::Error(error)) => {
                return Err(failed("lock", format!("cannot lock {}: {error}", path.display())));
            }
        }
    }
}

/// One attempt at a lock: `None` when it is held, or cannot be taken.
fn try_acquire(dir: &Path, name: &str) -> Option<Lock> {
    let (file, _) = open_lock(dir, name).ok()?;

    file.try_lock().ok().map(|()| Lock { _file: file })
}

/// What one restore has taken and made, kept outside the swap so that the clean-up reaches it after a failure.
#[derive(Default)]
struct Run {
    /// Declared first: dropped last, after the clean-up.
    held: Held,
    swaps: Vec<Swap>,
    journal: Option<JournalFile>,
}

/// [`restore_outputs`] with the rename as a parameter, which is how a test makes it fail or
/// cross a file system.
fn restore_with(
    workspace_root: &Path,
    entry_dir: &Path,
    options: RestoreOptions,
    rename: Rename<'_>,
) -> Result<(), RestoreError> {
    let locking = locking_for(entry_dir)?;

    restore_locked(workspace_root, entry_dir, options, rename, &locking)
}

/// [`restore_with`] with the lock directory and timeout as a parameter, which is how a test isolates or breaks them.
fn restore_locked(
    workspace_root: &Path,
    entry_dir: &Path,
    options: RestoreOptions,
    rename: Rename<'_>,
    locking: &Locking,
) -> Result<(), RestoreError> {
    let archive = entry_dir.join(ARCHIVE_FILE);

    // No archive, readable or not: the entry has no saved outputs.
    if fs::metadata(&archive).is_err() {
        return Ok(());
    }

    let deadline = Instant::now() + locking.timeout;
    let mut run = Run::default();

    make_lock_dir(&locking.dir)
        .map_err(|error| failed("lock", format!("cannot make {}: {error}", locking.dir.display())))?;

    let name = lock_file("entry", bucket(entry_dir));
    let lock = acquire(&locking.dir, &name, deadline, locking.timeout)?;

    run.held.locks.push((name, lock));

    // Holding the entry's lock, no other restore of this entry is running: its staging is stale.
    remove_stale_staging(entry_dir);

    let staging = entry_dir.join(format!(".restore-{}", unique_id()));
    let context =
        Context { workspace_root, entry_dir, archive: &archive, staging: &staging, options, rename, locking, deadline };
    let result = swap(&context, &mut run);

    if result.is_err() {
        roll_back(&mut run.swaps, rename);
    }

    remove_tree(&staging);

    for swap in &run.swaps {
        remove_tree(&swap.prepared);

        // A backup that is still the only copy of the old tree stays for the operator.
        if swap.backed_up && !swap.installed {
            continue;
        }

        remove_tree(&swap.backup);
    }

    // The journal goes when nothing it names is left. A kept backup keeps it, so that the next restore moves the backup
    // back; after a failure it is marked rolled back, because the prepared tree is gone by now and nothing else says
    // that a destination which exists later was not made by the swap.
    if let Some(journal) = &run.journal {
        if run.swaps.iter().all(|swap| !exists(&swap.backup) && !exists(&swap.prepared)) {
            journal.remove();
        } else if result.is_err() {
            let _ = fs::rename(journal.pending(), journal.rolled_back());
        }
    }

    result
}

struct Context<'a> {
    workspace_root: &'a Path,
    entry_dir: &'a Path,
    archive: &'a Path,
    staging: &'a Path,
    options: RestoreOptions,
    rename: Rename<'a>,
    locking: &'a Locking,
    deadline: Instant,
}

fn swap(context: &Context<'_>, run: &mut Run) -> Result<(), RestoreError> {
    let Context { workspace_root, entry_dir, archive, staging, options, rename, locking, deadline } = *context;
    let manifest = read_manifest(entry_dir)?;
    let id = unique_id();

    // Every path is checked before any is dropped: an unsafe one fails the restore wherever it is.
    if let Some(entry) = manifest.iter().find(|entry| path_parts(entry).is_none()) {
        return Err(failed("manifest", format!("{entry:?} is not a path inside the workspace")));
    }

    for index in non_overlapping(&manifest) {
        let entry = &manifest[index];
        let Some(parts) = path_parts(entry) else { continue };
        let mut destination = workspace_root.to_path_buf();

        destination.extend(&parts);

        if !destination.starts_with(workspace_root) {
            return Err(failed("manifest", format!("{entry:?} is not a path inside the workspace")));
        }

        run.swaps.push(Swap {
            prepared: suffixed(&destination, &format!(".restoring-{id}")),
            backup: suffixed(&destination, &format!(".old-{id}")),
            destination,
            parts: parts.into_iter().map(str::to_owned).collect(),
            backed_up: false,
            installed: false,
        });
    }

    // One lock file per bucket the destinations fall into, in index order and each once, so that
    // two restores that share destinations cannot wait on each other.
    let mut buckets: Vec<usize> = run.swaps.iter().map(|swap| bucket(&swap.destination)).collect();

    buckets.sort_unstable();
    buckets.dedup();

    for index in &buckets {
        let name = lock_file("dest", *index);
        let lock = acquire(&locking.dir, &name, deadline, locking.timeout)?;

        run.held.locks.push((name, lock));
    }

    recover(&locking.dir, workspace_root, &run.held);

    extract(archive, staging, options).map_err(|error| failed("extract", error))?;

    // From here on a kill leaves paths that only the journal says whose they are.
    run.journal = write_journal(&locking.dir, &id, &buckets, &run.swaps)?;

    // Pre-position: next to the destination, so that the install is a rename inside one directory.
    for swap in run.swaps.iter() {
        let mut extracted = staging.to_path_buf();

        extracted.extend(&swap.parts);

        if let Some(parent) = swap.destination.parent() {
            fs::create_dir_all(parent).map_err(|error| failed("mkdir", format!("{error} ({})", parent.display())))?;
        }

        match rename(&extracted, &swap.prepared) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
                copy_tree(&extracted, &swap.prepared, options.preserve_mtime)
                    .map_err(|error| failed("copy", format!("{error} ({})", extracted.display())))?;
            }
            Err(error) => return Err(failed("pre-position", format!("{error} ({})", extracted.display()))),
        }
    }

    // Backup: whatever is at the destination moves aside, a link included (a dangling one
    // has nothing to stat), so that a rollback can put it back.
    for swap in run.swaps.iter_mut() {
        if fs::symlink_metadata(&swap.destination).is_err() {
            continue;
        }

        rename(&swap.destination, &swap.backup)
            .map_err(|error| failed("backup", format!("{error} ({})", swap.destination.display())))?;
        swap.backed_up = true;
    }

    // Install.
    for swap in run.swaps.iter_mut() {
        rename(&swap.prepared, &swap.destination)
            .map_err(|error| failed("install", format!("{error} ({})", swap.destination.display())))?;
        swap.installed = true;
    }

    // Every destination is installed: the old trees are now garbage, and a kill from here on only has them to remove.
    if let Some(journal) = &run.journal {
        rename(&journal.pending(), &journal.committed())
            .map_err(|error| failed("commit", format!("{error} ({})", journal.pending().display())))?;
    }

    for swap in run.swaps.iter().filter(|swap| swap.backed_up) {
        remove_tree(&swap.backup);
    }

    Ok(())
}

/// The record of a swap that a later restore can finish or undo, in the lock directory.
struct JournalFile {
    dir: PathBuf,
    id: String,
}

impl JournalFile {
    fn pending(&self) -> PathBuf {
        self.dir.join(format!("{JOURNAL_PREFIX}{}.json", self.id))
    }

    fn committed(&self) -> PathBuf {
        self.dir.join(format!("{JOURNAL_PREFIX}{}.committed", self.id))
    }

    /// A swap that failed and was rolled back, except for a backup that could not be moved back.
    fn rolled_back(&self) -> PathBuf {
        self.dir.join(format!("{JOURNAL_PREFIX}{}.rolledback", self.id))
    }

    fn remove(&self) {
        let _ = fs::remove_file(self.pending());
        let _ = fs::remove_file(self.committed());
        let _ = fs::remove_file(self.rolled_back());
    }
}

/// A journal as read back: the destination lock files it holds and the swaps it names.
struct Journal {
    created: u64,
    buckets: Vec<usize>,
    swaps: Vec<JournalSwap>,
}

struct JournalSwap {
    destination: PathBuf,
    prepared: PathBuf,
    backup: PathBuf,
}

/// Writes the journal of `swaps`, which hold the destination lock files `buckets`, atomically (a temporary
/// file renamed into place). `None` when a path has no UTF-8 spelling, because a journal that wrote a path lossily
/// would send a later restore to another path: that restore then runs with its locks and without a journal.
fn write_journal(dir: &Path, id: &str, buckets: &[usize], swaps: &[Swap]) -> Result<Option<JournalFile>, RestoreError> {
    let named: Option<Vec<serde_json::Value>> = swaps
        .iter()
        .map(|swap| {
            Some(serde_json::json!({
                "destination": swap.destination.to_str()?,
                "prepared": swap.prepared.to_str()?,
                "backup": swap.backup.to_str()?,
            }))
        })
        .collect();
    let Some(named) = named else { return Ok(None) };
    let created = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as u64);
    let text = serde_json::json!({
        "version": 1,
        "pid": std::process::id(),
        "created": created,
        "buckets": buckets,
        "swaps": named,
    })
    .to_string();
    let journal = JournalFile { dir: dir.to_path_buf(), id: id.to_owned() };
    let temporary = dir.join(format!("{JOURNAL_PREFIX}{id}.tmp"));
    let written = File::create(&temporary)
        .and_then(|mut file| file.write_all(text.as_bytes()).and_then(|()| file.sync_all()))
        .and_then(|()| fs::rename(&temporary, journal.pending()));

    match written {
        Ok(()) => Ok(Some(journal)),
        Err(error) => {
            let _ = fs::remove_file(&temporary);

            Err(failed("journal", format!("{error} ({})", temporary.display())))
        }
    }
}

fn read_journal(path: &Path) -> Option<Journal> {
    let value: serde_json::Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let text = |swap: &serde_json::Value, key: &str| swap.get(key)?.as_str().map(PathBuf::from);

    Some(Journal {
        created: value.get("created")?.as_u64()?,
        buckets: value
            .get("buckets")?
            .as_array()?
            .iter()
            .map(|item| item.as_u64().map(|index| index as usize))
            .collect::<Option<_>>()?,
        swaps: value
            .get("swaps")?
            .as_array()?
            .iter()
            .map(|swap| {
                Some(JournalSwap {
                    destination: text(swap, "destination")?,
                    prepared: text(swap, "prepared")?,
                    backup: text(swap, "backup")?,
                })
            })
            .collect::<Option<_>>()?,
    })
}

/// Finishes or undoes the interrupted swaps whose journals share a destination lock file with the ones `held`
/// (see "Recovery" on [`restore_outputs`]). A journal whose other lock files are held, by an owner that is alive, is left.
fn recover(dir: &Path, workspace_root: &Path, held: &Held) {
    let Ok(listing) = fs::read_dir(dir) else { return };
    let mut found: Vec<(Journal, JournalState, PathBuf)> = Vec::new();

    for child in listing.flatten() {
        let path = child.path();
        let name = child.file_name();
        let Some(name) = name.to_str().filter(|name| name.starts_with(JOURNAL_PREFIX)) else { continue };
        let state = match name.rsplit('.').next() {
            Some("json") => JournalState::Pending,
            Some("committed") => JournalState::Committed,
            Some("rolledback") => JournalState::RolledBack,
            _ => continue,
        };

        let id = name.trim_start_matches(JOURNAL_PREFIX).split('.').next().unwrap_or_default();

        if let Some(journal) = read_journal(&path).filter(|journal| is_trustworthy(journal, id, workspace_root)) {
            if journal.buckets.iter().any(|index| held.holds(&lock_file("dest", *index))) {
                found.push((journal, state, path));
            }
        }
    }

    // The order they were made in, which a modification time of a tree does not say.
    found.sort_by(|a, b| a.0.created.cmp(&b.0.created).then_with(|| a.2.cmp(&b.2)));

    let mut restored: HashSet<PathBuf> = HashSet::new();

    for (journal, state, path) in &found {
        let mut taken = Vec::new();
        let mut free = true;

        for index in &journal.buckets {
            let name = lock_file("dest", *index);

            if held.holds(&name) {
                continue;
            }

            match try_acquire(dir, &name) {
                Some(lock) => taken.push(lock),
                None => {
                    free = false;

                    break;
                }
            }
        }

        if !free {
            continue;
        }

        let mut resolved = true;

        for swap in &journal.swaps {
            resolved &= match state {
                JournalState::Committed => finish(swap),
                JournalState::Pending | JournalState::RolledBack => {
                    undo(swap, *state == JournalState::RolledBack, &mut restored)
                }
            };
        }

        if resolved {
            let _ = fs::remove_file(path);
        }
    }
}

/// Whether a journal asks for nothing but what a restore of this workspace writes: the journal is read from a
/// directory anyone who can write the cache can write to, and recovery removes and renames what it names. Each
/// destination is inside `workspace_root` (and not it), with no `..`, its two swap paths are the ones the journal's
/// own `id` makes, and the lock files it lists are the ones its destinations hash to. A journal of another
/// workspace, or one that fails any of this, is left alone.
fn is_trustworthy(journal: &Journal, id: &str, workspace_root: &Path) -> bool {
    let mut buckets: Vec<usize> = journal.swaps.iter().map(|swap| bucket(&swap.destination)).collect();

    buckets.sort_unstable();
    buckets.dedup();

    is_unique_id(id)
        && !journal.swaps.is_empty()
        && buckets == journal.buckets
        && journal.swaps.iter().all(|swap| {
            swap.destination.starts_with(workspace_root)
                && swap.destination != workspace_root
                && !swap.destination.components().any(|part| part == Component::ParentDir)
                && swap.prepared == suffixed(&swap.destination, &format!(".restoring-{id}"))
                && swap.backup == suffixed(&swap.destination, &format!(".old-{id}"))
        })
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Where a swap the journal records had got to.
#[derive(Clone, Copy, PartialEq)]
enum JournalState {
    /// Written before the first rename: the swap may be half way through.
    Pending,
    /// Every destination was installed: the old trees are garbage.
    Committed,
    /// The swap failed and was undone in its own process; only a backup it could not move back is left.
    RolledBack,
}

/// A committed swap: its old tree is garbage.
fn finish(swap: &JournalSwap) -> bool {
    remove_tree(&swap.backup);
    remove_tree(&swap.prepared);

    !exists(&swap.backup) && !exists(&swap.prepared)
}

/// An uncommitted swap, one destination of it: the old tree comes back. After a `rolled_back` swap that only
/// happens into a missing destination, since the swap's own tree is gone and one that exists is someone else's.
/// `false` when something stays that the journal still has to account for.
fn undo(swap: &JournalSwap, rolled_back: bool, restored: &mut HashSet<PathBuf>) -> bool {
    if exists(&swap.backup) {
        if restored.contains(&swap.destination) {
            return false;
        }

        if exists(&swap.destination) {
            // A swap that was killed has installed this destination when its prepared tree is gone. One that is
            // still there, or a swap that was rolled back (which removed it), means someone else made this
            // destination: it stays, and so does the old tree.
            if rolled_back || exists(&swap.prepared) {
                return false;
            }

            let trash = suffixed(&swap.destination, &format!(".failed-{}", unique_id()));

            if fs::rename(&swap.destination, &trash).is_err() {
                return false;
            }

            remove_tree(&trash);
        }

        if fs::rename(&swap.backup, &swap.destination).is_err() {
            return false;
        }

        restored.insert(swap.destination.clone());
    }

    remove_tree(&swap.prepared);

    !exists(&swap.backup) && !exists(&swap.prepared)
}

/// Removes the `.restore-<id>` staging directories of `entry_dir`, the caller holding its lock. They are in
/// the cache entry, which belongs to the cache, and not next to a user's outputs.
fn remove_stale_staging(entry_dir: &Path) {
    let Ok(listing) = fs::read_dir(entry_dir) else { return };

    for child in listing.flatten() {
        let name = child.file_name();

        if name.to_str().and_then(|name| name.strip_prefix(".restore-")).is_some_and(is_unique_id) {
            remove_tree(&child.path());
        }
    }
}

/// Whether `id` has the form [`unique_id`] makes: five groups of lowercase hex of 8, 4, 4, 4 and 12.
fn is_unique_id(id: &str) -> bool {
    let groups: Vec<&str> = id.split('-').collect();

    groups.len() == 5
        && groups.iter().zip([8, 4, 4, 4, 12]).all(|(group, length)| {
            group.len() == length && group.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}

/// Undoes the steps in order using renames only: a tree that was installed goes aside and the
/// backup comes back.
fn roll_back(swaps: &mut [Swap], rename: &dyn Fn(&Path, &Path) -> io::Result<()>) {
    for swap in swaps {
        if swap.installed {
            let trash = suffixed(&swap.destination, &format!(".failed-{}", unique_id()));
            let _ = rename(&swap.destination, &trash);

            if swap.backed_up {
                let _ = rename(&swap.backup, &swap.destination);
            }

            swap.installed = false;

            remove_tree(&trash);
        } else if swap.backed_up {
            let _ = rename(&swap.backup, &swap.destination);
        }
    }
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);

    name.push(suffix);

    PathBuf::from(name)
}

/// The array of output paths, sorted as `Array.prototype.sort` does. Not yet checked or collapsed.
fn read_manifest(entry_dir: &Path) -> Result<Vec<String>, RestoreError> {
    let path = entry_dir.join(MANIFEST_FILE);
    let bytes = fs::read(&path).map_err(|error| failed("manifest", format!("{error} ({})", path.display())))?;
    let mut manifest: Vec<String> = serde_json::from_str(&String::from_utf8_lossy(&bytes))
        .map_err(|error| failed("manifest", format!("not a JSON array of strings: {error}")))?;

    manifest.sort_by(|a, b| cmp_utf16(a, b));

    Ok(manifest)
}

/// Extracts the archive into `staging` as `extractTarBrotli` does: files with data only,
/// under sanitised names, with the mode and mtime of the header.
fn extract(archive: &Path, staging: &Path, options: RestoreOptions) -> io::Result<()> {
    fs::create_dir_all(staging)?;

    let decoder = brotli::Decompressor::new(File::open(archive)?, BROTLI_BUFFER);
    let mut tar = tar::Archive::new(decoder);

    for entry in tar.entries()? {
        let mut entry = entry?;

        if entry.header().size()? == 0
            || !(entry.header().entry_type().is_file() || entry.header().entry_type().is_contiguous())
        {
            continue;
        }

        let name = sanitize_path(&String::from_utf8_lossy(&entry.path_bytes()));
        let Some(target) = safe_join(staging, &name) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("refusing to extract tar entry with unsafe path: {name}"),
            ));
        };

        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }

        let mode = if options.preserve_perms { Some(entry.header().mode()?) } else { None };
        // Read only when it is used: a header whose mtime this reader cannot parse still restores
        // without it, as the TypeScript restore with `preserveMtime` off does.
        let mtime = options.preserve_mtime.then(|| entry.header().as_old().mtime);
        let mut file = create_file(&target, mode)?;

        io::copy(&mut entry, &mut file)?;

        if let Some(field) = mtime {
            let time = parse_mtime_field(&field).and_then(system_time).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, format!("{name}: the mtime field is not a time"))
            })?;

            file.set_times(FileTimes::new().set_accessed(time).set_modified(time))?;
        }
    }

    // The whole stream, as `decompressBuffer` reads it: damage after the last entry fails too.
    io::copy(&mut tar.into_inner(), &mut io::sink())?;

    Ok(())
}

#[cfg(unix)]
fn create_file(path: &Path, mode: Option<u32>) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    let mut options = OpenOptions::new();

    options.write(true).create(true).truncate(true);

    if let Some(mode) = mode {
        options.mode(mode);
    }

    options.open(path)
}

/// A mode without the owner's write bit makes a read-only file, as Node's `writeFile` with that mode does on Windows.
#[cfg(not(unix))]
fn create_file(path: &Path, mode: Option<u32>) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_ATTRIBUTE_READONLY: u32 = 0x1;

    let mut options = OpenOptions::new();

    options.write(true).create(true).truncate(true);

    if mode.is_some_and(|mode| mode & 0o200 == 0) {
        options.attributes(FILE_ATTRIBUTE_READONLY);
    }

    options.open(path)
}
/// The name clean-up the TypeScript tar reader applies to every entry before the traversal check.
fn sanitize_path(path: &str) -> String {
    let mut normalized = path.replace('\\', "/");
    let bytes = normalized.as_bytes();

    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/' {
        normalized.drain(..3);
    }

    let normalized = normalized.trim_start_matches('/');
    let leading_dot_slash = normalized.starts_with("./");
    let mut resolved: Vec<&str> = Vec::new();

    for part in normalized.split('/') {
        match part {
            ".." => {
                resolved.pop();
            }
            "." | "" => {}
            other => resolved.push(other),
        }
    }

    let mut result = resolved.join("/");

    if leading_dot_slash && !result.starts_with("./") {
        result.insert_str(0, "./");
    }

    if path.ends_with('/') && !result.ends_with('/') {
        result.push('/');
    }

    result
}

/// `safeJoinForExtract` (`src/archive.ts`): where an entry named `name` is written inside
/// `destination`, or `None` when the name is empty, absolute, has a drive prefix or leaves
/// `destination`.
fn safe_join(destination: &Path, name: &str) -> Option<PathBuf> {
    let bytes = name.as_bytes();

    if name.is_empty()
        || name == "."
        || name == "./"
        || name.starts_with('/')
        || name.starts_with('\\')
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'/' || bytes[2] == b'\\'))
    {
        return None;
    }

    let mut parts: Vec<&str> = Vec::new();

    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other if is_plain_name(other) => parts.push(other),
            _ => return None,
        }
    }

    let mut joined = destination.to_path_buf();

    joined.extend(parts);

    joined.starts_with(destination).then_some(joined)
}

/// `cp -r` with the mode, and the mtime when asked: the pre-position across file systems.
fn copy_tree(from: &Path, to: &Path, preserve_mtime: bool) -> io::Result<()> {
    let metadata = fs::symlink_metadata(from)?;

    if metadata.is_dir() {
        fs::create_dir(to)?;

        for child in fs::read_dir(from)? {
            let child = child?;

            copy_tree(&child.path(), &to.join(child.file_name()), preserve_mtime)?;
        }

        return Ok(());
    }

    // `fs::copy` keeps the permission bits.
    fs::copy(from, to)?;

    if preserve_mtime {
        if let Ok(modified) = metadata.modified() {
            // A read-only handle is enough to set the times, except on Windows, where FILE_WRITE_ATTRIBUTES is, also
            // on a file the copy made read-only.
            #[cfg(windows)]
            let handle = {
                use std::os::windows::fs::OpenOptionsExt;

                OpenOptions::new().access_mode(0x100).open(to)?
            };
            #[cfg(not(windows))]
            let handle = OpenOptions::new().read(true).open(to)?;

            handle.set_times(FileTimes::new().set_accessed(modified).set_modified(modified))?;
        }
    }

    Ok(())
}

/// Removes a file, link or directory tree, best effort. What a plain removal (`rm -rf` in
/// `restoreOutputsCompressed`) cannot delete is made writable first: a directory that is not
/// writable, or on Windows a read-only file on a filesystem such as FAT32, which has no deletion
/// that ignores the attribute.
fn remove_tree(path: &Path) {
    let Ok(metadata) = fs::symlink_metadata(path) else { return };
    let remove = || if metadata.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };

    if remove().is_err() {
        make_writable(path);

        let _ = remove();
    }
}

#[cfg(unix)]
fn make_writable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;

    let Ok(metadata) = fs::symlink_metadata(path) else { return };

    if !metadata.is_dir() {
        return;
    }

    let _ = fs::set_permissions(path, fs::Permissions::from_mode(metadata.permissions().mode() | 0o700));

    if let Ok(children) = fs::read_dir(path) {
        for child in children.flatten() {
            make_writable(&child.path());
        }
    }
}

/// Clears the read-only attribute of every file in the tree, without following links or junctions. A file with
/// another hard link keeps it: the attribute belongs to the file, so clearing it would make the other paths writable
/// too, also when the removal then fails anyway.
#[cfg(not(unix))]
fn make_writable(path: &Path) {
    let Ok(metadata) = fs::symlink_metadata(path) else { return };

    if metadata.is_symlink() {
        return;
    }

    if metadata.is_dir() {
        if let Ok(children) = fs::read_dir(path) {
            for child in children.flatten() {
                make_writable(&child.path());
            }
        }
    } else if metadata.permissions().readonly() && has_one_link(path) {
        let mut permissions = metadata.permissions();

        // Windows has no world-writable bit: this only clears FILE_ATTRIBUTE_READONLY.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);

        let _ = fs::set_permissions(path, permissions);
    }
}

/// Whether the file at `path` has exactly one name; `false` when that cannot be found out.
#[cfg(windows)]
fn has_one_link(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION};

    // FILE_READ_ATTRIBUTES, which no other handle's sharing mode can deny.
    let Ok(file) = OpenOptions::new().access_mode(0x80).open(path) else { return false };
    // SAFETY: an all-zero BY_HANDLE_FILE_INFORMATION is a valid value of the plain C struct.
    let mut information: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `file` is an open handle for the duration of the call and `information` is writable.
    let found = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut information) } != 0;

    found && information.nNumberOfLinks == 1
}

#[cfg(not(any(unix, windows)))]
fn has_one_link(_: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

    /// A temporary directory, removed (read-only trees included) when it goes out of scope.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);

            let unique = NEXT.fetch_add(1, AtomicOrdering::Relaxed);
            let dir = std::env::temp_dir().join(format!("outputs-{name}-{}-{unique}", std::process::id()));

            remove_tree(&dir);
            fs::create_dir_all(&dir).unwrap();

            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            remove_tree(&self.0);
        }
    }

    /// A workspace and a cache entry directory side by side, removed with `cleanup`.
    struct Fixture {
        workspace: PathBuf,
        entry: PathBuf,
        cleanup: Scratch,
    }

    fn fixture(name: &str) -> Fixture {
        let cleanup = Scratch::new(name);
        let workspace = cleanup.0.join("ws");
        let entry = cleanup.0.join("entry");

        fs::create_dir_all(&workspace).unwrap();
        fs::create_dir_all(&entry).unwrap();

        Fixture { workspace, entry, cleanup }
    }

    fn put(workspace: &Path, path: &str, content: &str) {
        let target = workspace.join(path);

        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(target, content).unwrap();
    }

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|path| (*path).to_owned()).collect()
    }

    fn store(workspace: &Path, entry: &Path, list: &[&str]) -> Option<Vec<String>> {
        write_outputs(workspace, entry, &paths(list)).unwrap()
    }

    fn restore(workspace: &Path, entry: &Path) -> Result<(), RestoreError> {
        restore_outputs(workspace, entry, RestoreOptions::default())
    }

    /// Every path under `root` with the kind, mode and size of files, sorted.
    fn tree(root: &Path) -> Vec<String> {
        fn walk(root: &Path, relative: &str, out: &mut Vec<String>) {
            let mut names: Vec<_> =
                fs::read_dir(root.join(relative)).unwrap().map(|e| e.unwrap().file_name()).collect();

            names.sort();

            for name in names {
                let child = if relative.is_empty() {
                    name.to_string_lossy().into_owned()
                } else {
                    format!("{relative}/{}", name.to_string_lossy())
                };
                let metadata = fs::symlink_metadata(root.join(&child)).unwrap();

                if metadata.is_dir() {
                    out.push(format!("{child}/"));
                    walk(root, &child, out);
                } else if metadata.is_symlink() {
                    out.push(format!("{child} ->"));
                } else {
                    out.push(format!("{child} {:o} {}", mode_bits(&metadata), metadata.len()));
                }
            }
        }

        let mut out = Vec::new();

        walk(root, "", &mut out);

        out
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();

        names.sort();

        names
    }

    /// [`names`] without the directory the restore keeps its lock files in.
    fn names_without_locks(dir: &Path) -> Vec<String> {
        names(dir).into_iter().filter(|name| name != LOCK_DIR).collect()
    }

    /// No swap path anywhere under `base`.
    fn assert_no_leftovers(base: &Path) {
        fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
            for child in fs::read_dir(dir).unwrap() {
                let path = child.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();

                if [".restore-", ".restoring-", ".old-", ".failed-", ".outputs-stage-"]
                    .iter()
                    .any(|mark| name.contains(mark))
                {
                    found.push(path.clone());
                }

                if path.is_dir() && !path.is_symlink() {
                    walk(&path, found);
                }
            }
        }

        let mut found = Vec::new();

        walk(base, &mut found);

        assert!(found.is_empty(), "leftover swap paths: {found:?}");
    }

    /// The entries of a stored archive: name, mode, mtime and bytes, in archive order.
    fn archive_entries(entry: &Path) -> Vec<(String, u32, u64, Vec<u8>)> {
        let decoder = brotli::Decompressor::new(File::open(entry.join(ARCHIVE_FILE)).unwrap(), 4096);
        let mut archive = tar::Archive::new(decoder);
        let mut found = Vec::new();

        for item in archive.entries().unwrap() {
            let mut item = item.unwrap();
            let mut bytes = Vec::new();

            item.read_to_end(&mut bytes).unwrap();
            found.push((
                String::from_utf8_lossy(&item.path_bytes()).into_owned(),
                item.header().mode().unwrap(),
                item.header().mtime().unwrap(),
                bytes,
            ));
        }

        found
    }

    /// A tar archive of raw `(name, content)` entries, names written as given (a `..` or an
    /// absolute name included), in a brotli stream, as `entry/outputs.tar.br`.
    fn write_raw_archive(entry: &Path, files: &[(&str, &[u8])]) {
        write_raw_archive_with(entry, files, None);
    }

    /// [`write_raw_archive`] with the 12 bytes of every header's mtime field as given.
    fn write_raw_archive_with(entry: &Path, files: &[(&str, &[u8])], mtime_field: Option<[u8; 12]>) {
        let mut tar = Vec::new();

        for (name, content) in files {
            let mut header = tar::Header::new_gnu();

            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_mtime(1_700_000_000);
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());

            if let Some(field) = mtime_field {
                header.as_old_mut().mtime = field;
            }

            header.set_cksum();
            tar.extend_from_slice(header.as_bytes());
            tar.extend_from_slice(content);
            tar.resize(tar.len().div_ceil(512) * 512, 0);
        }

        tar.resize(tar.len() + 1024, 0);

        let mut compressed = Vec::new();
        let mut writer = brotli::CompressorWriter::new(&mut compressed, 4096, 4, 22);

        writer.write_all(&tar).unwrap();
        drop(writer);
        fs::write(entry.join(ARCHIVE_FILE), compressed).unwrap();
    }

    fn write_manifest(entry: &Path, json: &str) {
        fs::write(entry.join(MANIFEST_FILE), json).unwrap();
    }

    #[test]
    fn an_output_directory_round_trips_with_mode_and_mtime() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("round-trip");

        put(&workspace, "dist/a.js", "a");
        put(&workspace, "dist/sub/b.js", "bb");
        chmod(&workspace.join("dist/a.js"), 0o755);

        let time = UNIX_EPOCH + Duration::from_secs(1_700_000_000);

        File::open(workspace.join("dist/sub/b.js")).unwrap().set_times(FileTimes::new().set_modified(time)).unwrap();

        let before = tree(&workspace);

        assert_eq!(store(&workspace, &entry, &["dist"]), Some(paths(&["dist"])));
        assert_eq!(names(&entry), [MANIFEST_FILE, ARCHIVE_FILE]);
        assert_eq!(fs::read_to_string(entry.join(MANIFEST_FILE)).unwrap(), r#"["dist"]"#);

        fs::remove_dir_all(workspace.join("dist")).unwrap();
        restore(&workspace, &entry).unwrap();

        assert_eq!(tree(&workspace), before);
        assert_eq!(fs::metadata(workspace.join("dist/sub/b.js")).unwrap().modified().unwrap(), time);
        assert_no_leftovers(workspace.parent().unwrap());
    }

    #[cfg(unix)]
    fn chmod(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;

        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[cfg(not(unix))]
    fn chmod(_: &Path, _: u32) {}

    #[test]
    fn archive_entries_are_sorted_depth_first_by_utf16_code_units() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("order");

        // U+FF5E is one UTF-16 unit above the surrogates; an emoji is a surrogate pair, so it sorts
        // first in code units and last in UTF-8 bytes.
        for name in ["b", "a/z", "a/B", "\u{ff5e}", "\u{1f600}", "a.txt"] {
            put(&workspace, &format!("dist/{name}"), "x");
        }

        store(&workspace, &entry, &["dist"]).unwrap();

        let order: Vec<String> = archive_entries(&entry).into_iter().map(|e| e.0).collect();

        // `a` sorts before `a.txt`, so the directory and everything in it comes first.
        assert_eq!(order, ["dist/a/B", "dist/a/z", "dist/a.txt", "dist/b", "dist/\u{1f600}", "dist/\u{ff5e}"]);
    }

    #[test]
    fn bytes_after_the_brotli_stream_are_ignored() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("trailing");

        put(&workspace, "dist/a", "a");
        store(&workspace, &entry, &["dist"]).unwrap();

        let mut bytes = fs::read(entry.join(ARCHIVE_FILE)).unwrap();

        bytes.extend([0xff; 16]);
        fs::write(entry.join(ARCHIVE_FILE), bytes).unwrap();
        fs::remove_dir_all(workspace.join("dist")).unwrap();

        // The TypeScript reader's answer to this depends on timing (its stream sometimes aborts on
        // the extra bytes), so it is not pinned against it.
        restore(&workspace, &entry).unwrap();

        assert_eq!(fs::read_to_string(workspace.join("dist/a")).unwrap(), "a");
    }

    #[test]
    fn several_outputs_share_a_parent_and_one_swap_leaves_the_siblings() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("siblings");

        put(&workspace, "packages/x/dist/x.js", "x");
        put(&workspace, "packages/y/dist/y.js", "y");
        put(&workspace, "packages/x/src/keep.ts", "src");

        store(&workspace, &entry, &["packages/x/dist", "packages/y/dist"]).unwrap();
        fs::write(workspace.join("packages/x/dist/x.js"), "changed").unwrap();
        fs::write(workspace.join("packages/x/dist/stale.js"), "stale").unwrap();
        fs::write(workspace.join("packages/x/src/keep.ts"), "edited").unwrap();

        restore(&workspace, &entry).unwrap();

        assert_eq!(fs::read_to_string(workspace.join("packages/x/dist/x.js")).unwrap(), "x");
        assert!(!workspace.join("packages/x/dist/stale.js").exists());
        assert_eq!(fs::read_to_string(workspace.join("packages/x/src/keep.ts")).unwrap(), "edited");
        assert_eq!(fs::read_to_string(workspace.join("packages/y/dist/y.js")).unwrap(), "y");
        assert_no_leftovers(workspace.parent().unwrap());
    }

    #[test]
    fn a_file_output_and_a_missing_output() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("file-output");

        put(&workspace, "out.txt", "hello");

        assert_eq!(store(&workspace, &entry, &["missing", "out.txt", "also/missing"]), Some(paths(&["out.txt"])));

        fs::write(workspace.join("out.txt"), "other").unwrap();
        restore(&workspace, &entry).unwrap();

        assert_eq!(fs::read_to_string(workspace.join("out.txt")).unwrap(), "hello");
    }

    #[test]
    fn nothing_is_written_when_nothing_is_staged() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("nothing");

        put(&workspace, "keep/file", "x");

        assert_eq!(store(&workspace, &entry, &[]), None);
        assert_eq!(store(&workspace, &entry, &["missing"]), None);
        // Not plain relative paths.
        assert_eq!(store(&workspace, &entry, &["", ".", "../ws/keep", "/etc"]), None);
        assert!(names(&entry).is_empty());
    }

    #[test]
    fn symlinks_special_files_and_empty_directories_are_not_archived() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("kinds");

        put(&workspace, "dist/real.txt", "real");
        fs::create_dir_all(workspace.join("dist/empty/deeper")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("real.txt", workspace.join("dist/link")).unwrap();
            std::os::unix::fs::symlink("nowhere", workspace.join("dist/dangling")).unwrap();
            std::os::unix::fs::symlink("real.txt", workspace.join("top-link")).unwrap();
        }

        store(&workspace, &entry, &["dist", "top-link"]).unwrap();

        let stored: Vec<String> = archive_entries(&entry).into_iter().map(|e| e.0).collect();

        assert_eq!(stored, ["dist/real.txt"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_named_pipe_leaves_its_output_out_of_the_manifest() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("fifo");

        put(&workspace, "good/file", "x");
        put(&workspace, "piped/file", "x");

        let pipe = workspace.join("piped/pipe");
        let status = std::process::Command::new("mkfifo").arg(&pipe).status().unwrap();

        assert!(status.success());
        assert_eq!(store(&workspace, &entry, &["good", "piped"]), Some(paths(&["good"])));
        assert_eq!(archive_entries(&entry).len(), 1);
    }

    #[test]
    fn the_manifest_is_json_stringify_of_the_staged_paths() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("manifest");

        put(&workspace, "a \"q\"\t\u{e9}\u{65e5}/f", "x");
        put(&workspace, "z", "x");

        store(&workspace, &entry, &["a \"q\"\t\u{e9}\u{65e5}", "missing", "z"]).unwrap();

        assert_eq!(fs::read_to_string(entry.join(MANIFEST_FILE)).unwrap(), r#"["a \"q\"\té日","z"]"#);
    }

    #[test]
    fn a_path_over_100_bytes_is_stored_with_its_full_name() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("long");
        let deep = format!("dist/{}/{}/file.txt", "d".repeat(60), "e".repeat(60));

        put(&workspace, &deep, "long");
        store(&workspace, &entry, &["dist"]).unwrap();

        let stored = archive_entries(&entry);

        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].0, deep);

        fs::remove_dir_all(workspace.join("dist")).unwrap();
        restore(&workspace, &entry).unwrap();

        assert_eq!(fs::read_to_string(workspace.join(&deep)).unwrap(), "long");
    }

    #[test]
    fn a_name_cut_to_100_bytes_by_the_other_writer_restores_under_the_cut_name() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("cut");
        let full = format!("dist/{}/{}/file.txt", "d".repeat(60), "e".repeat(60));

        // What the TypeScript writer stores for `full`: the first 100 bytes, no long-name entry.
        write_raw_archive(&entry, &[(&full[..100], b"cut"), ("dist/short.txt", b"short")]);
        write_manifest(&entry, r#"["dist"]"#);

        restore(&workspace, &entry).unwrap();

        assert_eq!(fs::read_to_string(workspace.join(&full[..100])).unwrap(), "cut");
        assert!(!workspace.join(&full).exists());
        assert_eq!(fs::read_to_string(workspace.join("dist/short.txt")).unwrap(), "short");
    }

    #[test]
    fn empty_files_are_stored_but_not_restored() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("empty-file");

        put(&workspace, "dist/zero", "");
        put(&workspace, "dist/full", "x");
        store(&workspace, &entry, &["dist"]).unwrap();

        assert_eq!(archive_entries(&entry).len(), 2);

        fs::remove_dir_all(workspace.join("dist")).unwrap();
        restore(&workspace, &entry).unwrap();

        assert_eq!(
            tree(&workspace.join("dist")),
            [format!("full {:o} 1", mode_bits(&fs::metadata(workspace.join("dist/full")).unwrap()))]
        );
    }

    #[test]
    fn an_output_with_nothing_to_extract_fails_and_leaves_the_tree() {
        // A 0-byte file, a directory with no file in it and a symlink all leave the archive with
        // nothing the extraction writes, so the swap finds no source.
        let outputs: &[&str] = if cfg!(unix) { &["zero", "hollow", "link"] } else { &["zero", "hollow"] };

        for &output in outputs {
            let Fixture { workspace, entry, cleanup: _cleanup } = fixture("only-empty");

            put(&workspace, "zero", "");
            fs::create_dir_all(workspace.join("hollow/inner")).unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink("zero", workspace.join("link")).unwrap();

            assert_eq!(store(&workspace, &entry, &[output]), Some(paths(&[output])), "{output}");

            let before = tree(&workspace);

            assert!(restore(&workspace, &entry).is_err(), "{output}");
            assert_eq!(tree(&workspace), before, "{output}");
            assert_no_leftovers(workspace.parent().unwrap());
        }
    }

    #[test]
    fn no_archive_is_a_success_that_does_nothing() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("no-archive");

        put(&workspace, "dist/a", "a");
        restore(&workspace, &entry).unwrap();

        assert_eq!(tree(&workspace).len(), 2);
        assert!(names(&entry).is_empty());
    }

    #[test]
    fn a_missing_or_unusable_manifest_fails_with_the_tree_untouched() {
        for (case, manifest) in [
            ("missing", None),
            ("garbage", Some("nope")),
            ("object", Some("{\"a\":1}")),
            ("null", Some("null")),
            ("string", Some("\"dist\"")),
            ("numbers", Some("[5]")),
        ] {
            let Fixture { workspace, entry, cleanup: _cleanup } = fixture(case);

            put(&workspace, "dist/old.txt", "old");
            put(&workspace, "src/x.txt", "x");
            store(&workspace, &entry, &["src"]).unwrap();

            match manifest {
                Some(json) => write_manifest(&entry, json),
                None => fs::remove_file(entry.join(MANIFEST_FILE)).unwrap(),
            }

            let before = tree(&workspace);

            assert!(restore(&workspace, &entry).is_err(), "{case}");
            assert_eq!(tree(&workspace), before, "{case}");
            assert_no_leftovers(workspace.parent().unwrap());
        }
    }

    #[test]
    fn an_empty_manifest_is_a_success_that_does_nothing() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("empty-manifest");

        put(&workspace, "dist/a", "a");
        store(&workspace, &entry, &["dist"]).unwrap();
        write_manifest(&entry, "[]");
        fs::write(workspace.join("dist/a"), "changed").unwrap();

        restore(&workspace, &entry).unwrap();

        assert_eq!(fs::read_to_string(workspace.join("dist/a")).unwrap(), "changed");
        assert_no_leftovers(workspace.parent().unwrap());
    }

    #[test]
    fn a_manifest_naming_the_root_or_an_unsafe_path_fails_before_anything_moves() {
        for manifest in
            [r#"[""]"#, r#"["."]"#, r#"["./"]"#, r#"["dist","."]"#, r#"["../x"]"#, r#"["dist/../../x"]"#, r#"["/abs"]"#]
        {
            let Fixture { workspace, entry, cleanup: _cleanup } = fixture("unsafe-manifest");

            put(&workspace, "dist/a", "new");
            store(&workspace, &entry, &["dist"]).unwrap();
            fs::write(workspace.join("dist/a"), "existing").unwrap();
            write_manifest(&entry, manifest);

            assert!(restore(&workspace, &entry).is_err(), "{manifest}");
            assert_eq!(fs::read_to_string(workspace.join("dist/a")).unwrap(), "existing", "{manifest}");
            assert_eq!(names_without_locks(workspace.parent().unwrap()), ["entry", "ws"], "{manifest}");
            assert_no_leftovers(workspace.parent().unwrap());
        }
    }

    #[test]
    fn overlapping_outputs_are_collapsed_to_the_outermost_on_store() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("overlap-store");

        put(&workspace, "dist/a.js", "a");
        put(&workspace, "dist/types/a.d.ts", "t");
        put(&workspace, "other/f", "o");
        put(&workspace, "dist2/f", "2");
        put(&workspace, "dis/f", "1");

        for (given, kept) in [
            (&["dist", "dist/types/a.d.ts"][..], &["dist"][..]),
            (&["dist/types/a.d.ts", "dist"], &["dist"]),
            (&["dist", "dist"], &["dist"]),
            (&["dist", "./dist/", "dist/"], &["dist"]),
            (&["dist/types", "dist/types/a.d.ts"], &["dist/types"]),
            (&["dist", "other", "dist/a.js"], &["dist", "other"]),
            // A prefix of a name is not an ancestor.
            (&["dist", "dist2", "dis"], &["dist", "dist2", "dis"]),
        ] {
            assert_eq!(store(&workspace, &entry, given), Some(paths(kept)), "{given:?}");
            assert_eq!(fs::read_to_string(entry.join(MANIFEST_FILE)).unwrap(), serde_json::to_string(kept).unwrap());
        }

        // The archive holds each file once, whichever way the paths overlapped.
        store(&workspace, &entry, &["dist", "dist/types/a.d.ts"]).unwrap();

        let stored: Vec<String> = archive_entries(&entry).into_iter().map(|e| e.0).collect();

        assert_eq!(stored, ["dist/a.js", "dist/types/a.d.ts"]);
    }

    #[test]
    fn a_path_below_an_ancestor_that_could_not_be_stored_stays() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("overlap-ancestor-missing");

        put(&workspace, "dist/types/a.d.ts", "t");

        // `gone` is not there, so `gone/x` is not either: nothing stands for the existing path.
        assert_eq!(
            store(&workspace, &entry, &["gone", "gone/x", "dist/types/a.d.ts"]),
            Some(paths(&["dist/types/a.d.ts"]))
        );
    }

    #[test]
    fn an_overlapping_manifest_restores_by_its_outermost_paths() {
        for manifest in [
            r#"["dist","dist/types/a.d.ts"]"#,
            r#"["dist/types/a.d.ts","dist"]"#,
            r#"["dist","dist","./dist/"]"#,
            r#"["dist","dist/types","dist/types/a.d.ts"]"#,
        ] {
            let Fixture { workspace, entry, cleanup: _cleanup } = fixture("overlap-restore");

            put(&workspace, "dist/a.js", "a");
            put(&workspace, "dist/types/a.d.ts", "t");
            store(&workspace, &entry, &["dist"]).unwrap();
            write_manifest(&entry, manifest);
            put(&workspace, "dist/a.js", "existing");
            put(&workspace, "dist/stale.js", "stale");

            restore(&workspace, &entry).unwrap();

            assert_eq!(fs::read_to_string(workspace.join("dist/a.js")).unwrap(), "a", "{manifest}");
            assert_eq!(fs::read_to_string(workspace.join("dist/types/a.d.ts")).unwrap(), "t", "{manifest}");
            assert!(!workspace.join("dist/stale.js").exists(), "{manifest}");
            assert_no_leftovers(workspace.parent().unwrap());
        }
    }

    #[test]
    fn an_unsafe_path_in_an_overlapping_manifest_still_fails_the_restore() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("overlap-unsafe");

        put(&workspace, "dist/a.js", "a");
        store(&workspace, &entry, &["dist"]).unwrap();
        // Below `dist`, so it would be collapsed away: it is refused first.
        write_manifest(&entry, r#"["dist","dist/../../x"]"#);
        put(&workspace, "dist/a.js", "existing");

        assert!(restore(&workspace, &entry).is_err());
        assert_eq!(fs::read_to_string(workspace.join("dist/a.js")).unwrap(), "existing");
    }

    #[test]
    fn a_trailing_slash_in_the_manifest_names_the_same_path() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("slash");

        put(&workspace, "dist/a", "new");
        store(&workspace, &entry, &["dist"]).unwrap();
        write_manifest(&entry, r#"["dist/"]"#);
        fs::write(workspace.join("dist/a"), "existing").unwrap();

        restore(&workspace, &entry).unwrap();

        assert_eq!(fs::read_to_string(workspace.join("dist/a")).unwrap(), "new");
    }

    #[test]
    fn a_corrupted_archive_fails_with_the_tree_untouched() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("corrupt");

        put(&workspace, "dist/a", "a");
        store(&workspace, &entry, &["dist"]).unwrap();

        let good = fs::read(entry.join(ARCHIVE_FILE)).unwrap();

        for (case, bytes) in [
            ("garbage", b"garbage garbage garbage".to_vec()),
            ("empty", Vec::new()),
            ("truncated", good[..good.len() / 2].to_vec()),
        ] {
            fs::write(entry.join(ARCHIVE_FILE), bytes).unwrap();

            let before = tree(&workspace);

            assert!(restore(&workspace, &entry).is_err(), "{case}");
            assert_eq!(tree(&workspace), before, "{case}");
            assert_eq!(names(&entry), [MANIFEST_FILE, ARCHIVE_FILE], "{case}");
        }
    }

    #[test]
    fn entry_names_are_sanitised_like_the_tar_reader_does() {
        for (name, extracted) in [
            ("dist/a.txt", Some("dist/a.txt")),
            ("../x", Some("x")),
            ("/abs", Some("abs")),
            ("a/../../y", Some("y")),
            ("./dist/b.txt", Some("dist/b.txt")),
            ("dist\\w.txt", Some("dist/w.txt")),
            ("C:/win/z", Some("win/z")),
            ("..", None),
            ("/", None),
        ] {
            let Fixture { workspace, entry, cleanup: _cleanup } = fixture("names");

            put(&workspace, "dist/old.txt", "old");
            write_raw_archive(&entry, &[("dist/keep", b"k"), (name, b"data")]);
            write_manifest(&entry, r#"["dist"]"#);

            let outcome = restore(&workspace, &entry);

            match extracted {
                Some(path) => {
                    outcome.unwrap();
                    // Only `dist` is installed; the sanitised file is wherever it landed in the extraction.
                    assert_eq!(workspace.join(path).exists(), path.starts_with("dist/"), "{name}");
                    assert_eq!(names(&workspace), ["dist"], "{name}");
                    assert_eq!(names_without_locks(workspace.parent().unwrap()), ["entry", "ws"], "{name}");
                }
                None => {
                    assert!(outcome.is_err(), "{name}");
                    assert_eq!(fs::read_to_string(workspace.join("dist/old.txt")).unwrap(), "old", "{name}");
                }
            }

            assert_no_leftovers(workspace.parent().unwrap());
        }
    }

    #[test]
    fn a_traversal_name_never_writes_outside_the_extraction() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("traversal");

        write_raw_archive(&entry, &[("dist/a", b"a"), ("../../escape", b"e"), ("dist/../../../escape2", b"e")]);
        write_manifest(&entry, r#"["dist"]"#);

        restore(&workspace, &entry).unwrap();

        let base = workspace.parent().unwrap();

        assert_eq!(names_without_locks(base), ["entry", "ws"]);
        assert_eq!(names(&workspace), ["dist"]);
        assert_eq!(names(&workspace.join("dist")), ["a"]);
    }

    #[test]
    fn a_file_and_a_directory_replace_each_other() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("kind-swap");

        put(&workspace, "dist/a", "file");
        store(&workspace, &entry, &["dist"]).unwrap();

        // A directory where a file output is, and a file where a directory is.
        fs::remove_dir_all(workspace.join("dist")).unwrap();
        fs::write(workspace.join("dist"), "i am a file").unwrap();
        restore(&workspace, &entry).unwrap();

        assert_eq!(fs::read_to_string(workspace.join("dist/a")).unwrap(), "file");

        fs::remove_dir_all(workspace.join("dist")).unwrap();
        put(&workspace, "dist/a/inner", "i");
        restore(&workspace, &entry).unwrap();

        assert_eq!(fs::read_to_string(workspace.join("dist/a")).unwrap(), "file");

        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("kind-swap-file");

        put(&workspace, "out", "x");
        store(&workspace, &entry, &["out"]).unwrap();
        fs::remove_file(workspace.join("out")).unwrap();
        put(&workspace, "out/inner", "i");
        restore(&workspace, &entry).unwrap();

        assert_eq!(fs::read_to_string(workspace.join("out")).unwrap(), "x");
        assert_no_leftovers(workspace.parent().unwrap());
    }

    #[test]
    fn a_missing_output_directory_and_its_parents_are_created() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("fresh");

        put(&workspace, "packages/x/dist/a", "a");
        store(&workspace, &entry, &["packages/x/dist"]).unwrap();
        fs::remove_dir_all(workspace.join("packages")).unwrap();

        restore(&workspace, &entry).unwrap();

        assert_eq!(fs::read_to_string(workspace.join("packages/x/dist/a")).unwrap(), "a");
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_tree_is_replaced_and_leaves_no_backup() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("read-only");

        put(&workspace, "dist/a", "new");
        put(&workspace, "dist/sub/b", "new");
        store(&workspace, &entry, &["dist"]).unwrap();

        put(&workspace, "dist/sub/old", "old");
        chmod(&workspace.join("dist/a"), 0o444);
        chmod(&workspace.join("dist/sub"), 0o555);
        chmod(&workspace.join("dist"), 0o555);

        restore(&workspace, &entry).unwrap();

        assert_eq!(fs::read_to_string(workspace.join("dist/a")).unwrap(), "new");
        assert!(!workspace.join("dist/sub/old").exists());
        assert_no_leftovers(workspace.parent().unwrap());
    }

    #[test]
    fn remove_tree_removes_read_only_files() {
        let scratch = Scratch::new("remove-read-only");
        let tree = scratch.0.join("tree");
        let single = scratch.0.join("single");

        fs::create_dir_all(tree.join("sub")).unwrap();

        for file in [tree.join("sub/a"), single.clone()] {
            fs::write(&file, "x").unwrap();

            let mut permissions = fs::metadata(&file).unwrap().permissions();

            permissions.set_readonly(true);
            fs::set_permissions(&file, permissions).unwrap();
        }

        remove_tree(&tree);
        remove_tree(&single);

        assert!(!tree.exists());
        assert!(!single.exists());
    }

    // NTFS removes a read-only file anyway, so the fallback is called directly here.
    #[cfg(windows)]
    #[test]
    fn remove_tree_fallback_leaves_a_hard_linked_file_read_only() {
        let scratch = Scratch::new("remove-hard-link");
        let tree = scratch.0.join("tree");
        let outside = scratch.0.join("outside");

        fs::create_dir_all(&tree).unwrap();
        fs::write(tree.join("linked"), "x").unwrap();
        fs::write(tree.join("single"), "x").unwrap();
        fs::hard_link(tree.join("linked"), &outside).unwrap();

        for file in [tree.join("linked"), tree.join("single")] {
            let mut permissions = fs::metadata(&file).unwrap().permissions();

            permissions.set_readonly(true);
            fs::set_permissions(&file, permissions).unwrap();
        }

        make_writable(&tree);

        assert!(fs::metadata(&outside).unwrap().permissions().readonly());
        assert!(!fs::metadata(tree.join("single")).unwrap().permissions().readonly());
    }

    #[cfg(unix)]
    #[test]
    fn mode_and_mtime_follow_the_options() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("options");

        put(&workspace, "dist/ro", "r");
        put(&workspace, "dist/exec", "x");
        chmod(&workspace.join("dist/ro"), 0o444);
        chmod(&workspace.join("dist/exec"), 0o755);

        let past = UNIX_EPOCH + Duration::from_secs(1_600_000_000);

        File::open(workspace.join("dist/ro")).unwrap().set_times(FileTimes::new().set_modified(past)).unwrap();
        store(&workspace, &entry, &["dist"]).unwrap();

        fs::remove_dir_all(workspace.join("dist")).unwrap();
        restore(&workspace, &entry).unwrap();

        assert_eq!(mode_bits(&fs::metadata(workspace.join("dist/ro")).unwrap()), 0o444);
        assert_eq!(mode_bits(&fs::metadata(workspace.join("dist/exec")).unwrap()), 0o755);
        assert_eq!(fs::metadata(workspace.join("dist/ro")).unwrap().modified().unwrap(), past);

        fs::remove_dir_all(workspace.join("dist")).unwrap();
        restore_outputs(&workspace, &entry, RestoreOptions { preserve_mtime: false, preserve_perms: false }).unwrap();

        assert_eq!(mode_bits(&fs::metadata(workspace.join("dist/ro")).unwrap()), 0o666 & !current_umask());
        assert_eq!(mode_bits(&fs::metadata(workspace.join("dist/exec")).unwrap()), 0o666 & !current_umask());
        assert_ne!(fs::metadata(workspace.join("dist/ro")).unwrap().modified().unwrap(), past);
    }

    #[cfg(unix)]
    fn current_umask() -> u32 {
        let scratch = Scratch::new("umask");
        let probe = scratch.0.join("probe");

        fs::write(&probe, "").unwrap();

        !mode_bits(&fs::metadata(probe).unwrap()) & 0o666
    }

    #[test]
    fn a_failed_install_rolls_every_tree_back() {
        for failing in 1..=2 {
            let Fixture { workspace, entry, cleanup: _cleanup } = fixture("rollback-install");

            for project in ["a", "b", "c"] {
                put(&workspace, &format!("{project}/dist/f"), "new");
            }

            store(&workspace, &entry, &["a/dist", "b/dist", "c/dist"]).unwrap();

            // `c` has no old tree, `a` and `b` have.
            put(&workspace, "a/dist/f", "old-a");
            put(&workspace, "b/dist/f", "old-b");
            put(&workspace, "b/dist/extra", "extra");
            fs::remove_dir_all(workspace.join("c/dist")).unwrap();

            let before = tree(&workspace);
            let installs = Cell::new(0);
            let outcome = restore_with(&workspace, &entry, RestoreOptions::default(), &|from, to| {
                if from.to_string_lossy().contains(".restoring-") {
                    installs.set(installs.get() + 1);

                    if installs.get() == failing + 1 {
                        return Err(io::Error::other("injected"));
                    }
                }

                fs::rename(from, to)
            });

            assert!(outcome.is_err());
            assert_eq!(tree(&workspace), before, "failing install {failing}");
            assert_eq!(fs::read_to_string(workspace.join("b/dist/extra")).unwrap(), "extra");
            assert_no_leftovers(workspace.parent().unwrap());
        }
    }

    #[test]
    fn a_failed_backup_rolls_the_earlier_backups_back() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("rollback-backup");

        put(&workspace, "a/dist/f", "new");
        put(&workspace, "b/dist/f", "new");
        store(&workspace, &entry, &["a/dist", "b/dist"]).unwrap();
        put(&workspace, "a/dist/f", "old-a");
        put(&workspace, "b/dist/f", "old-b");

        let before = tree(&workspace);
        let outcome = restore_with(&workspace, &entry, RestoreOptions::default(), &|from, to| {
            if to.to_string_lossy().contains("b/dist.old-") {
                return Err(io::Error::other("injected"));
            }

            fs::rename(from, to)
        });

        assert!(outcome.is_err());
        assert_eq!(tree(&workspace), before);
        assert_no_leftovers(workspace.parent().unwrap());
    }

    #[test]
    fn a_failed_pre_position_leaves_the_old_trees() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("rollback-prepare");

        put(&workspace, "a/dist/f", "new");
        put(&workspace, "b/dist/f", "new");
        store(&workspace, &entry, &["a/dist", "b/dist"]).unwrap();
        put(&workspace, "a/dist/f", "old-a");
        put(&workspace, "b/dist/f", "old-b");

        let before = tree(&workspace);
        let outcome = restore_with(&workspace, &entry, RestoreOptions::default(), &|from, to| {
            if to.to_string_lossy().contains("b/dist.restoring-") {
                return Err(io::Error::other("injected"));
            }

            fs::rename(from, to)
        });

        assert!(outcome.is_err());
        assert_eq!(tree(&workspace), before);
        assert_no_leftovers(workspace.parent().unwrap());
    }

    #[test]
    fn a_rollback_that_cannot_move_the_old_tree_back_keeps_it() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("rollback-fails");

        put(&workspace, "a/dist/f", "new");
        store(&workspace, &entry, &["a/dist"]).unwrap();
        put(&workspace, "a/dist/f", "old");

        // The install fails, and so does moving the backup back.
        let outcome = restore_with(&workspace, &entry, RestoreOptions::default(), &|from, to| {
            if from.to_string_lossy().contains(".restoring-") || from.to_string_lossy().contains(".old-") {
                return Err(io::Error::other("injected"));
            }

            fs::rename(from, to)
        });

        assert!(outcome.is_err());

        let kept: Vec<String> =
            names(&workspace.join("a")).into_iter().filter(|name| name.starts_with("dist.old-")).collect();

        assert_eq!(kept.len(), 1);
        assert_eq!(fs::read_to_string(workspace.join("a").join(&kept[0]).join("f")).unwrap(), "old");
    }

    #[test]
    fn a_pre_position_across_file_systems_copies_with_mode_and_mtime() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("exdev");

        put(&workspace, "dist/a", "a");
        put(&workspace, "dist/sub/b", "b");

        let past = UNIX_EPOCH + Duration::from_secs(1_600_000_000);

        File::open(workspace.join("dist/sub/b")).unwrap().set_times(FileTimes::new().set_modified(past)).unwrap();
        chmod(&workspace.join("dist/a"), 0o755);
        store(&workspace, &entry, &["dist"]).unwrap();

        let before = tree(&workspace);

        fs::remove_dir_all(workspace.join("dist")).unwrap();

        let crossed = Cell::new(0);

        restore_with(&workspace, &entry, RestoreOptions::default(), &|from, to| {
            if to.to_string_lossy().contains(".restoring-") {
                crossed.set(crossed.get() + 1);

                return Err(io::ErrorKind::CrossesDevices.into());
            }

            fs::rename(from, to)
        })
        .unwrap();

        assert_eq!(crossed.get(), 1);
        assert_eq!(tree(&workspace), before);
        assert_eq!(fs::metadata(workspace.join("dist/sub/b")).unwrap().modified().unwrap(), past);
        assert_no_leftovers(workspace.parent().unwrap());
    }

    #[test]
    fn a_large_tree_round_trips() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("large");

        for index in 0..3000 {
            put(
                &workspace,
                &format!("dist/d{}/f{index}.txt", index % 40),
                &format!("file {index}\n").repeat(index % 7 + 1),
            );
        }

        let before = tree(&workspace);

        store(&workspace, &entry, &["dist"]).unwrap();
        fs::remove_dir_all(workspace.join("dist")).unwrap();
        restore(&workspace, &entry).unwrap();

        assert_eq!(tree(&workspace), before);
        assert_no_leftovers(workspace.parent().unwrap());
    }

    /// The raw mtime field of every entry of a stored archive, as text up to the first NUL.
    fn stored_mtime_fields(entry: &Path) -> Vec<String> {
        let mut tar = Vec::new();

        brotli::Decompressor::new(File::open(entry.join(ARCHIVE_FILE)).unwrap(), 4096).read_to_end(&mut tar).unwrap();

        let mut fields = Vec::new();
        let mut offset = 0;

        while tar[offset] != 0 {
            let size =
                usize::from_str_radix(String::from_utf8_lossy(&tar[offset + 124..offset + 135]).trim(), 8).unwrap();
            let field = &tar[offset + 136..offset + 148];

            fields.push(String::from_utf8_lossy(field.split(|&byte| byte == 0).next().unwrap()).into_owned());
            offset += 512 + size.div_ceil(512) * 512;
        }

        fields
    }

    fn set_mtime(path: &Path, time: SystemTime) {
        File::options().write(true).open(path).unwrap().set_times(FileTimes::new().set_modified(time)).unwrap();
    }

    fn before_epoch(seconds: u64, millis: u32) -> SystemTime {
        UNIX_EPOCH - Duration::new(seconds, millis * 1_000_000)
    }

    #[test]
    fn the_seconds_of_a_header_follow_the_rounded_milliseconds_then_truncation() {
        let after = |seconds: u64, nanos: u32| UNIX_EPOCH + Duration::new(seconds, nanos);

        assert_eq!(header_seconds(after(1_700_000_000, 999_000_000)), 1_700_000_000);
        assert_eq!(header_seconds(UNIX_EPOCH), 0);
        // Rounded to a millisecond first: 0.9995 s and above is the next second.
        assert_eq!(header_seconds(after(1_700_000_000, 999_499_000)), 1_700_000_000);
        assert_eq!(header_seconds(after(1_700_000_000, 999_500_000)), 1_700_000_001);
        assert_eq!(header_seconds(after(1_700_000_000, 999_700_000)), 1_700_000_001);
        assert_eq!(header_seconds(after(1_700_000_000, 999_999_500)), 1_700_000_001);
        assert_eq!(header_seconds(after(1_700_000_000, 400_000)), 1_700_000_000);
        // Towards zero, not down: -1.5 s is -1, and -302400000.5 s is -302400000.
        assert_eq!(header_seconds(before_epoch(1, 500)), -1);
        assert_eq!(header_seconds(before_epoch(302_400_000, 500)), -302_400_000);
        assert_eq!(header_seconds(before_epoch(302_400_000, 0)), -302_400_000);
        // -999.6 ms rounds to -1000 ms, -0.4 ms to 0.
        assert_eq!(header_seconds(UNIX_EPOCH - Duration::from_micros(999_600)), -1);
        assert_eq!(header_seconds(UNIX_EPOCH - Duration::from_nanos(400_000)), 0);
        assert_eq!(header_seconds(UNIX_EPOCH - Duration::from_nanos(1)), 0);
    }

    #[test]
    fn the_mtime_field_is_the_text_the_typescript_writer_writes() {
        let text = |seconds| {
            let field = mtime_field(seconds);

            String::from_utf8(field.to_vec()).unwrap().trim_end_matches('\0').to_owned()
        };

        assert_eq!(text(0), "00000000000");
        assert_eq!(text(1_700_000_000), "14524770400");
        assert_eq!(text(2_200_000_000), "20310253000");
        assert_eq!(text(7_258_118_400), "66047414400");
        // The zeros of `padStart` go left of the minus sign.
        assert_eq!(text(-1), "000000000-1");
        assert_eq!(text(-86_400), "0000-250600");
        assert_eq!(text(-302_400_000), "-2201441000");
        // Twelve characters fill the field with no NUL.
        assert_eq!(text(-2_264_002_620), "-20674370074");
        assert_eq!(mtime_field(-2_264_002_620)[11], b'4');
    }

    #[test]
    fn the_mtime_field_is_read_like_parse_int() {
        let field = |text: &str| {
            let mut field = [0_u8; 12];

            field[..text.len()].copy_from_slice(text.as_bytes());

            parse_mtime_field(&field)
        };

        assert_eq!(field("14524770400"), Some(1_700_000_000));
        assert_eq!(field("20310253000"), Some(2_200_000_000));
        assert_eq!(field("-2201441000"), Some(-302_400_000));
        assert_eq!(field("-20674370074"), Some(-2_264_002_620));
        // `parseInt` stops at the minus sign that the left padding put after the zeros: 0.
        assert_eq!(field("0000-250600"), Some(0));
        assert_eq!(field("000000000-1"), Some(0));
        assert_eq!(field("  17"), Some(15));
        assert_eq!(field("+17"), Some(15));
        // Up to the first byte that is not an octal digit.
        assert_eq!(field("17 9"), Some(15));
        assert_eq!(field(""), None);
        assert_eq!(field("garbage"), None);
        assert_eq!(field("-"), None);
        assert_eq!(field("9"), None);

        // Base 256: 0x80 and the value, or 0xff and the two's complement.
        let mut positive = [0_u8; 12];
        positive[0] = 0x80;
        positive[8..].copy_from_slice(&1_700_000_000_u32.to_be_bytes());

        assert_eq!(parse_mtime_field(&positive), Some(1_700_000_000));

        let mut negative = [0xff_u8; 12];
        negative[8..].copy_from_slice(&(-302_400_000_i32).to_be_bytes());
        assert_eq!(parse_mtime_field(&negative), Some(-302_400_000));
    }

    #[test]
    fn a_pre_1970_mtime_is_stored_as_text_and_restored() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("pre-1970");

        for (name, time) in [
            ("1960", before_epoch(302_400_000, 0)),
            ("1960-half", before_epoch(302_400_000, 500)),
            ("1965", before_epoch(140_000_000, 0)),
            ("1969", before_epoch(86_400, 0)),
            ("1970-edge", before_epoch(1, 500)),
        ] {
            put(&workspace, &format!("dist/{name}"), name);
            set_mtime(&workspace.join(format!("dist/{name}")), time);
        }

        store(&workspace, &entry, &["dist"]).unwrap();

        // In name order: 1960, 1960-half, 1965, 1969, 1970-edge. Inside the four years before
        // the epoch the padded text reads as 0, as it does in TypeScript.
        assert_eq!(
            stored_mtime_fields(&entry),
            ["-2201441000", "-2201441000", "-1026035400", "0000-250600", "000000000-1"]
        );

        fs::remove_dir_all(workspace.join("dist")).unwrap();
        restore(&workspace, &entry).unwrap();

        let seconds = |name: &str| {
            let modified = fs::metadata(workspace.join("dist").join(name)).unwrap().modified().unwrap();

            match modified.duration_since(UNIX_EPOCH) {
                Ok(after) => i64::try_from(after.as_secs()).unwrap(),
                Err(before) => -i64::try_from(before.duration().as_secs()).unwrap(),
            }
        };

        assert_eq!(seconds("1960"), -302_400_000);
        assert_eq!(seconds("1960-half"), -302_400_000);
        assert_eq!(seconds("1965"), -140_000_000);
        assert_eq!(seconds("1969"), 0);
        assert_eq!(seconds("1970-edge"), 0);
        assert_no_leftovers(workspace.parent().unwrap());
    }

    #[test]
    fn a_header_mtime_that_cannot_be_read_fails_only_when_it_is_used() {
        let mut garbage = [0_u8; 12];

        garbage[..7].copy_from_slice(b"garbage");

        for (case, field) in [("garbage", garbage), ("empty", [0_u8; 12])] {
            let Fixture { workspace, entry, cleanup: _cleanup } = fixture("bad-mtime");

            write_raw_archive_with(&entry, &[("dist/a.txt", b"new")], Some(field));
            write_manifest(&entry, r#"["dist"]"#);
            put(&workspace, "dist/old.txt", "old");

            let before = tree(&workspace);

            assert!(restore(&workspace, &entry).is_err(), "{case}");
            assert_eq!(tree(&workspace), before, "{case}");
            assert_no_leftovers(workspace.parent().unwrap());

            restore_outputs(&workspace, &entry, RestoreOptions { preserve_mtime: false, preserve_perms: true })
                .unwrap();

            assert_eq!(fs::read_to_string(workspace.join("dist/a.txt")).unwrap(), "new", "{case}");
            assert!(!workspace.join("dist/old.txt").exists(), "{case}");
        }
    }

    #[test]
    fn a_base_256_negative_mtime_is_restored() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("base-256");
        let mut field = [0xff_u8; 12];

        field[8..].copy_from_slice(&(-302_400_000_i32).to_be_bytes());
        write_raw_archive_with(&entry, &[("dist/a.txt", b"new")], Some(field));
        write_manifest(&entry, r#"["dist"]"#);

        restore(&workspace, &entry).unwrap();

        assert_eq!(
            fs::metadata(workspace.join("dist/a.txt")).unwrap().modified().unwrap(),
            before_epoch(302_400_000, 0)
        );
    }

    #[test]
    fn a_failing_manifest_write_removes_the_archive() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("manifest-fails");

        put(&workspace, "dist/a", "a");
        // A directory where the manifest goes: the write fails after the archive is written.
        fs::create_dir(entry.join(MANIFEST_FILE)).unwrap();

        let error = write_outputs(&workspace, &entry, &paths(&["dist"])).unwrap_err();

        assert!(error.to_string().starts_with("outputs write failed: "), "{error}");
        assert_eq!(names(&entry), [MANIFEST_FILE]);
        assert!(entry.join(MANIFEST_FILE).is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn a_dangling_symlink_at_a_destination_is_backed_up_and_put_back_by_a_rollback() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("dangling");

        put(&workspace, "a.txt", "new a");
        put(&workspace, "b", "new b");
        store(&workspace, &entry, &["a.txt", "b"]).unwrap();
        fs::remove_file(workspace.join("a.txt")).unwrap();
        fs::remove_file(workspace.join("b")).unwrap();
        std::os::unix::fs::symlink("missing-a", workspace.join("a.txt")).unwrap();
        std::os::unix::fs::symlink("missing-b", workspace.join("b")).unwrap();

        // The second install fails: the first is undone and both links are where they were.
        let destination = workspace.join("b");
        let outcome = restore_with(&workspace, &entry, RestoreOptions::default(), &|from, to| {
            if to == destination && from.to_string_lossy().contains(".restoring-") {
                return Err(io::Error::other("injected"));
            }

            fs::rename(from, to)
        });

        assert!(outcome.is_err());
        assert_eq!(fs::read_link(workspace.join("a.txt")).unwrap(), Path::new("missing-a"));
        assert_eq!(fs::read_link(workspace.join("b")).unwrap(), Path::new("missing-b"));
        assert_eq!(names(&workspace), ["a.txt", "b"]);
        assert_no_leftovers(workspace.parent().unwrap());

        // Without the failure the links are replaced by the files and no backup stays.
        restore(&workspace, &entry).unwrap();

        assert_eq!(fs::read_to_string(workspace.join("a.txt")).unwrap(), "new a");
        assert_eq!(fs::read_to_string(workspace.join("b")).unwrap(), "new b");
        assert_eq!(names(&workspace), ["a.txt", "b"]);
        assert_no_leftovers(workspace.parent().unwrap());
    }

    #[test]
    fn sanitising_and_joining_names() {
        assert_eq!(sanitize_path("dist/a"), "dist/a");
        assert_eq!(sanitize_path("dist//a/./b"), "dist/a/b");
        assert_eq!(sanitize_path("../../a"), "a");
        assert_eq!(sanitize_path("./a"), "./a");
        assert_eq!(sanitize_path("a/"), "a/");
        assert_eq!(sanitize_path("c:\\x\\y"), "x/y");
        assert_eq!(sanitize_path(".."), "");
        assert_eq!(sanitize_path("../"), "/");

        let destination = Path::new("/stage");

        assert_eq!(safe_join(destination, "a/b"), Some(PathBuf::from("/stage/a/b")));
        assert_eq!(safe_join(destination, "./a"), Some(PathBuf::from("/stage/a")));
        assert_eq!(safe_join(destination, ""), None);
        assert_eq!(safe_join(destination, "."), None);
        assert_eq!(safe_join(destination, "./"), None);
        assert_eq!(safe_join(destination, "/a"), None);
        assert_eq!(safe_join(destination, "\\a"), None);
        assert_eq!(safe_join(destination, "c:/a"), None);
        assert_eq!(safe_join(destination, "../a"), None);
        assert_eq!(safe_join(destination, "a/../../b"), None);
        assert_eq!(safe_join(destination, "a/../b"), Some(PathBuf::from("/stage/b")));
        // A colon is an ordinary character in a Unix name.
        #[cfg(unix)]
        assert_eq!(safe_join(destination, "a:b/c"), Some(PathBuf::from("/stage/a:b/c")));
        // On Windows a part with a drive would replace the base path when joined.
        #[cfg(windows)]
        {
            assert_eq!(safe_join(Path::new("C:\\stage"), "dir/D:/x"), None);
            assert_eq!(path_parts("dist/D:/x"), None);
        }
    }

    // ---- locks, the journal and recovery, and the cases a restore documents rather than changes ----

    const CHILD_TEST: &str = "outputs::tests::restore_child_process";

    /// What an id from [`unique_id`] looks like, for building the leftovers of a restore by hand.
    fn id(seed: u8) -> String {
        format!("{seed:08x}-0000-4000-8000-{seed:012x}")
    }

    /// A child process that is killed and reaped when it goes out of scope, a failing parent included.
    struct ChildGuard(Option<std::process::Child>);

    impl ChildGuard {
        #[cfg(unix)]
        fn id(&self) -> u32 {
            self.0.as_ref().unwrap().id()
        }

        fn kill(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }

        fn finish(mut self) -> std::process::Output {
            self.0.take().unwrap().wait_with_output().unwrap()
        }
    }

    impl Drop for ChildGuard {
        fn drop(&mut self) {
            self.kill();
        }
    }

    /// Re-runs this test binary on [`restore_child_process`] in `mode`, with the values it needs, and with at most
    /// `descriptors` open files when given.
    fn spawn_child(mode: &str, vars: &[(&str, &Path)], descriptors: Option<u32>) -> ChildGuard {
        use std::process::{Command, Stdio};

        let exe = std::env::current_exe().unwrap();
        let args = ["--exact", CHILD_TEST, "--nocapture", "--test-threads=1"];
        let mut command = match descriptors {
            Some(limit) => {
                let mut command = Command::new("sh");

                command.arg("-c").arg(format!("ulimit -n {limit} && exec \"$0\" \"$@\"")).arg(exe).args(args);
                command
            }
            None => {
                let mut command = Command::new(exe);

                command.args(args);
                command
            }
        };

        command.env("OUTPUTS_CHILD_MODE", mode).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());

        for (name, value) in vars {
            command.env(name, value);
        }

        ChildGuard(Some(command.spawn().unwrap()))
    }

    fn wait_for(path: &Path, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(30);

        while !path.exists() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The other half of the process tests: does nothing unless `OUTPUTS_CHILD_MODE` is set. Every wait has a
    /// deadline, so a child whose parent died ends by itself.
    ///
    /// - `race`: waits for the file `GO`, then restores `ENTRY` into `WS` `ROUNDS` times and panics when one fails.
    /// - `pause`: restores, and stops right after the step `PAUSE_AFTER` names (`backup`, `install`, the first
    ///   one, or `commit`), after writing `MARKER`: the point a SIGKILL would hit.
    /// - `wide`: restores once and panics when it holds more than 100 descriptors.
    #[test]
    fn restore_child_process() {
        let Ok(mode) = std::env::var("OUTPUTS_CHILD_MODE") else { return };
        let var = |name: &str| PathBuf::from(std::env::var_os(name).unwrap());
        let (workspace, entry) = (var("WS"), var("ENTRY"));
        let until = |seconds: u64| Instant::now() + Duration::from_secs(seconds);

        match mode.as_str() {
            "race" => {
                let go = var("GO");
                let rounds: usize = std::env::var("ROUNDS").unwrap().parse().unwrap();
                let deadline = until(30);

                while !go.exists() {
                    assert!(Instant::now() < deadline, "the start signal never came");
                    std::thread::sleep(Duration::from_millis(1));
                }

                for round in 0..rounds {
                    if let Err(error) = restore_outputs(&workspace, &entry, RestoreOptions::default()) {
                        panic!("round {round}: {error}");
                    }
                }
            }
            "pause" => {
                let (marker, after) = (var("MARKER"), std::env::var("PAUSE_AFTER").unwrap());
                let installs = Cell::new(0);
                let _ = restore_with(&workspace, &entry, RestoreOptions::default(), &|from, to| {
                    fs::rename(from, to)?;

                    let (from, to) = (from.to_string_lossy(), to.to_string_lossy());
                    let hit = match after.as_str() {
                        "backup" => to.contains(".old-"),
                        "install" if from.contains(".restoring-") && !to.contains(".restoring-") => {
                            installs.set(installs.get() + 1);
                            installs.get() == 1
                        }
                        "commit" => to.ends_with(".committed"),
                        _ => false,
                    };

                    if hit {
                        fs::write(&marker, "paused")?;

                        let deadline = until(120);

                        while Instant::now() < deadline {
                            std::thread::park_timeout(Duration::from_secs(1));
                        }

                        std::process::exit(3);
                    }

                    Ok(())
                });
            }
            "wide" => {
                let first = Cell::new(true);
                let outcome = restore_with(&workspace, &entry, RestoreOptions::default(), &|from, to| {
                    if first.replace(false) {
                        let open = fs::read_dir("/dev/fd").unwrap().count();

                        assert!(open < 100, "{open} descriptors are open");
                    }

                    fs::rename(from, to)
                });

                outcome.unwrap();
            }
            other => panic!("unknown mode {other}"),
        }
    }

    /// A stored `dist` of 24 files, then an older `dist` with a file of its own in the workspace.
    /// Returns the tree the restore must produce.
    fn race_fixture(name: &str) -> (Fixture, Vec<String>) {
        let fixture = fixture(name);

        for index in 0..24 {
            put(&fixture.workspace, &format!("dist/part{}/file{index}.js", index % 4), &"new".repeat(500 + index));
        }

        store(&fixture.workspace, &fixture.entry, &["dist"]).unwrap();

        let expected = tree(&fixture.workspace);

        fs::remove_dir_all(fixture.workspace.join("dist/part1")).unwrap();
        put(&fixture.workspace, "dist/user-only.txt", "old");

        (fixture, expected)
    }

    /// The journals and `.tmp` files in the lock directory of `entry`.
    fn journals(entry: &Path) -> Vec<String> {
        let dir = entry.parent().unwrap().join(LOCK_DIR);

        fs::read_dir(dir).map_or_else(
            |_| Vec::new(),
            |listing| {
                let mut found: Vec<String> = listing
                    .flatten()
                    .filter_map(|child| child.file_name().into_string().ok())
                    .filter(|name| name.starts_with(JOURNAL_PREFIX))
                    .collect();

                found.sort();

                found
            },
        )
    }

    fn restore_within(workspace: &Path, entry: &Path, timeout: Duration) -> Result<(), RestoreError> {
        let locking = Locking { dir: entry.parent().unwrap().join(LOCK_DIR), timeout };

        restore_locked(workspace, entry, RestoreOptions::default(), &|from, to| fs::rename(from, to), &locking)
    }

    /// A restore whose install step fails: it ends with the old trees back, and shows what recovery left.
    fn restore_failing_at_install(workspace: &Path, entry: &Path) -> Result<(), RestoreError> {
        restore_with(workspace, entry, RestoreOptions::default(), &|from, to| {
            if from.to_string_lossy().contains(".restoring-") {
                return Err(io::Error::other("injected"));
            }

            fs::rename(from, to)
        })
    }

    /// Replaces the archive so that a restore fails when it extracts, which is after it recovered.
    fn corrupt_archive(entry: &Path) {
        fs::write(entry.join(ARCHIVE_FILE), "not a brotli stream").unwrap();
    }

    /// Writes a journal by hand: `created` orders it, `swaps` are (destination, prepared, backup).
    fn plant_journal(entry: &Path, id: &str, created: u64, committed: bool, swaps: &[(&Path, &Path, &Path)]) {
        let dir = entry.parent().unwrap().join(LOCK_DIR);
        let mut buckets: Vec<usize> = swaps.iter().map(|(destination, ..)| bucket(destination)).collect();

        buckets.sort_unstable();
        buckets.dedup();
        fs::create_dir_all(&dir).unwrap();

        let text = serde_json::json!({
            "version": 1,
            "pid": 0,
            "created": created,
            "buckets": buckets,
            "swaps": swaps
                .iter()
                .map(|(destination, prepared, backup)| serde_json::json!({
                    "destination": destination.to_str().unwrap(),
                    "prepared": prepared.to_str().unwrap(),
                    "backup": backup.to_str().unwrap(),
                }))
                .collect::<Vec<_>>(),
        });
        let file = JournalFile { dir, id: id.to_owned() };

        fs::write(if committed { file.committed() } else { file.pending() }, text.to_string()).unwrap();
    }

    #[test]
    fn restores_of_one_entry_into_one_destination_from_several_processes_all_succeed() {
        let (Fixture { workspace, entry, cleanup }, expected) = race_fixture("race-processes");
        let go = cleanup.0.join("go");
        let rounds = Path::new("40");
        let vars = [("WS", workspace.as_path()), ("ENTRY", entry.as_path()), ("GO", go.as_path()), ("ROUNDS", rounds)];
        let children: Vec<_> = (0..4).map(|_| spawn_child("race", &vars, None)).collect();

        fs::write(&go, "go").unwrap();

        for child in children {
            let output = child.finish();

            assert!(
                output.status.success(),
                "a restore failed:\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }

        assert_eq!(tree(&workspace), expected);
        assert_no_leftovers(&cleanup.0);
        assert_eq!(journals(&entry), Vec::<String>::new());
    }

    #[test]
    fn restores_of_one_entry_into_one_destination_from_several_threads_all_succeed() {
        let (Fixture { workspace, entry, cleanup }, expected) = race_fixture("race-threads");
        let barrier = std::sync::Barrier::new(6);

        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..6)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();

                        (0..25)
                            .map(|_| restore(&workspace, &entry))
                            .filter_map(Result::err)
                            .map(|error| error.to_string())
                            .collect::<Vec<_>>()
                    })
                })
                .collect();

            for handle in handles {
                assert_eq!(handle.join().unwrap(), Vec::<String>::new());
            }
        });

        assert_eq!(tree(&workspace), expected);
        assert_no_leftovers(&cleanup.0);
    }

    #[test]
    fn a_held_destination_lock_makes_a_restore_wait_and_then_fail_busy_and_untouched() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("lock-held");

        put(&workspace, "dist/f", "new");
        store(&workspace, &entry, &["dist"]).unwrap();
        put(&workspace, "dist/f", "old");

        let before = tree(&workspace);
        let dir = entry.parent().unwrap().join(LOCK_DIR);

        fs::create_dir_all(&dir).unwrap();

        let name = lock_file("dest", bucket(&workspace.join("dist")));
        let held = acquire(&dir, &name, Instant::now() + Duration::from_secs(1), Duration::from_secs(1)).unwrap();
        let started = Instant::now();
        let error = restore_within(&workspace, &entry, Duration::from_millis(150)).unwrap_err();

        assert!(error.is_busy());
        assert!(error.to_string().contains("nothing was moved"), "{error}");
        assert!(started.elapsed() >= Duration::from_millis(150));
        assert_eq!(tree(&workspace), before);
        assert_no_leftovers(workspace.parent().unwrap());

        // One that is waiting when the lock is released goes through.
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| restore_within(&workspace, &entry, Duration::from_secs(20)));

            std::thread::sleep(Duration::from_millis(100));
            drop(held);

            waiting.join().unwrap().unwrap();
        });

        assert_eq!(fs::read_to_string(workspace.join("dist/f")).unwrap(), "new");
    }

    #[test]
    fn a_lock_that_cannot_be_made_or_taken_fails_the_restore_before_anything_moves() {
        let Fixture { workspace, entry, cleanup } = fixture("lock-broken");

        put(&workspace, "dist/f", "new");
        store(&workspace, &entry, &["dist"]).unwrap();
        put(&workspace, "dist/f", "old");

        let before = tree(&workspace);
        let dir = cleanup.0.join(LOCK_DIR);

        // A file stands where the lock directory goes; then a directory where the entry's lock file goes.
        fs::write(&dir, "in the way").unwrap();

        let error = restore(&workspace, &entry).unwrap_err();

        assert!(!error.is_busy());
        assert!(error.to_string().contains("lock"), "{error}");
        assert_eq!(tree(&workspace), before);

        fs::remove_file(&dir).unwrap();
        fs::create_dir_all(dir.join(lock_file("entry", bucket(&entry)))).unwrap();

        let error = restore(&workspace, &entry).unwrap_err();

        assert!(error.to_string().contains("lock"), "{error}");
        assert_eq!(tree(&workspace), before);
        assert_no_leftovers(&cleanup.0);
    }

    #[test]
    fn two_spellings_of_one_destination_share_a_lock_and_the_lock_files_are_few() {
        let Fixture { workspace, entry: _entry, cleanup: _cleanup } = fixture("lock-spellings");

        fs::create_dir_all(workspace.join("pkg")).unwrap();

        // `..` is not folded by a path comparison, but the canonical parent is.
        assert_eq!(bucket(&workspace.join("pkg/dist")), bucket(&workspace.join("pkg/../pkg/./dist")));
        // A parent that does not exist yet is keyed too.
        assert_eq!(bucket(&workspace.join("new/dist")), bucket(&workspace.join("new/./dist")));

        let used: HashSet<usize> = (0..2000).map(|index| bucket(&workspace.join(format!("out{index}")))).collect();

        assert!(used.len() > 32 && used.iter().all(|index| *index < 64), "{} files", used.len());
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn spellings_that_differ_by_case_share_a_lock_where_the_file_system_folds_case() {
        let Fixture { workspace, entry: _entry, cleanup: _cleanup } = fixture("lock-case");

        assert_eq!(bucket(&workspace.join("Dist")), bucket(&workspace.join("dist")));
        assert_eq!(bucket(&workspace.join("Pkg/Dist")), bucket(&workspace.join("pkg/dist")));
    }

    #[test]
    fn a_sibling_that_no_journal_names_survives_a_restore() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("foreign-siblings");

        put(&workspace, "dist/f", "new");
        store(&workspace, &entry, &["dist"]).unwrap();

        // What a restore of another cache directory, an older build or a user leaves, named like a swap path.
        let foreign = [
            workspace.join("dist.old-backup"),
            workspace.join(format!("dist.old-{}", id(1))),
            workspace.join(format!("dist.restoring-{}", id(2))),
            workspace.join(format!("dist.failed-{}", id(3))),
        ];

        for path in &foreign {
            put(path, "x", "x");
        }

        restore(&workspace, &entry).unwrap();

        for path in &foreign {
            assert_eq!(fs::read_to_string(path.join("x")).unwrap(), "x", "{} was touched", path.display());
        }

        // And after a restore that fails, destination missing included.
        fs::remove_dir_all(workspace.join("dist")).unwrap();
        corrupt_archive(&entry);

        assert!(restore(&workspace, &entry).is_err());

        for path in &foreign {
            assert_eq!(fs::read_to_string(path.join("x")).unwrap(), "x", "{} was touched", path.display());
        }

        assert!(!workspace.join("dist").exists());
        assert_eq!(journals(&entry), Vec::<String>::new());
    }

    #[cfg(unix)]
    #[test]
    fn a_sibling_outside_the_workspace_behind_a_symlinked_parent_survives_a_restore() {
        let Fixture { workspace, entry, cleanup } = fixture("foreign-outside");

        put(&workspace, "pkg/dist/f", "new");
        store(&workspace, &entry, &["pkg/dist"]).unwrap();

        let outside = cleanup.0.join("outside");
        let sibling = outside.join(format!("dist.old-{}", id(4)));

        put(&sibling, "x", "the user's");
        fs::remove_dir_all(workspace.join("pkg")).unwrap();
        std::os::unix::fs::symlink(&outside, workspace.join("pkg")).unwrap();

        restore(&workspace, &entry).unwrap();
        corrupt_archive(&entry);

        assert!(restore(&workspace, &entry).is_err());
        assert_eq!(fs::read_to_string(sibling.join("x")).unwrap(), "the user's");
    }

    #[test]
    fn an_uncommitted_journal_is_rolled_back_by_the_next_restore_even_when_that_one_fails() {
        let Fixture { workspace, entry, cleanup } = fixture("journal-uncommitted");

        put(&workspace, "dist/f", "new");
        store(&workspace, &entry, &["dist"]).unwrap();
        fs::remove_dir_all(workspace.join("dist")).unwrap();

        // A kill between backup and install.
        let (prepared, backup) =
            (workspace.join(format!("dist.restoring-{}", id(5))), workspace.join(format!("dist.old-{}", id(5))));

        put(&prepared, "f", "half installed");
        put(&backup, "user.txt", "the user's file");
        put(&backup, "sub/deep.txt", "deep");
        plant_journal(&entry, &id(5), 1000, false, &[(&workspace.join("dist"), &prepared, &backup)]);
        put(&entry, &format!(".restore-{}/dist/f", id(6)), "left by a kill during the extraction");
        corrupt_archive(&entry);

        assert!(restore(&workspace, &entry).is_err());
        assert_eq!(fs::read_to_string(workspace.join("dist/user.txt")).unwrap(), "the user's file");
        assert_eq!(fs::read_to_string(workspace.join("dist/sub/deep.txt")).unwrap(), "deep");
        assert!(!workspace.join("dist/f").exists());
        assert_eq!(journals(&entry), Vec::<String>::new());
        assert_no_leftovers(&cleanup.0);
    }

    #[test]
    fn a_committed_journal_only_has_its_backups_removed() {
        let Fixture { workspace, entry, cleanup } = fixture("journal-committed");

        put(&workspace, "dist/f", "new");
        store(&workspace, &entry, &["dist"]).unwrap();

        let backup = workspace.join(format!("dist.old-{}", id(7)));

        put(&backup, "user.txt", "from before the restore");
        plant_journal(
            &entry,
            &id(7),
            1000,
            true,
            &[(&workspace.join("dist"), &workspace.join(format!("dist.restoring-{}", id(7))), &backup)],
        );
        corrupt_archive(&entry);

        assert!(restore(&workspace, &entry).is_err());
        assert_eq!(fs::read_to_string(workspace.join("dist/f")).unwrap(), "new");
        assert_no_leftovers(&cleanup.0);
        assert_eq!(journals(&entry), Vec::<String>::new());
    }

    #[test]
    fn a_destination_made_by_someone_else_after_a_kill_keeps_its_old_tree_and_the_journal() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("journal-foreign-destination");

        put(&workspace, "dist/f", "new");
        store(&workspace, &entry, &["dist"]).unwrap();

        // The prepared tree is still beside it, so the swap never installed: `dist` is not its.
        let (prepared, backup) =
            (workspace.join(format!("dist.restoring-{}", id(8))), workspace.join(format!("dist.old-{}", id(8))));

        put(&prepared, "f", "half");
        put(&backup, "user.txt", "the old tree");
        put(&workspace, "dist/rebuilt.txt", "built after the kill");
        plant_journal(&entry, &id(8), 1000, false, &[(&workspace.join("dist"), &prepared, &backup)]);
        corrupt_archive(&entry);

        assert!(restore(&workspace, &entry).is_err());
        assert_eq!(fs::read_to_string(workspace.join("dist/rebuilt.txt")).unwrap(), "built after the kill");
        assert_eq!(fs::read_to_string(backup.join("user.txt")).unwrap(), "the old tree");
        assert_eq!(journals(&entry).len(), 1);
    }

    /// A journal that a restore of this workspace could not have written must not be acted on.
    #[test]
    fn a_journal_whose_swap_paths_are_not_the_ones_its_id_makes_is_ignored() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("journal-forged-paths");

        put(&workspace, "dist/f", "new");
        store(&workspace, &entry, &["dist"]).unwrap();
        fs::remove_dir_all(workspace.join("dist")).unwrap();
        put(&workspace, "precious/keep", "not a backup of anything");

        let (destination, precious) = (workspace.join("dist"), workspace.join("precious"));

        // Committed, it would delete `precious`; not committed, it would move it to `dist`.
        for (seed, committed) in [(20, true), (21, false)] {
            let prepared = workspace.join(format!("dist.restoring-{}", id(seed)));

            plant_journal(
                &entry,
                &id(seed),
                1000 + u64::from(seed),
                committed,
                &[(&destination, &prepared, &precious)],
            );
        }

        corrupt_archive(&entry);

        assert!(restore(&workspace, &entry).is_err());
        assert_eq!(fs::read_to_string(precious.join("keep")).unwrap(), "not a backup of anything");
        assert!(!destination.exists());
        assert_eq!(journals(&entry).len(), 2);
    }

    #[test]
    fn a_journal_naming_a_destination_outside_the_workspace_is_ignored() {
        let Fixture { workspace, entry, cleanup } = fixture("journal-outside");

        put(&workspace, "dist/f", "new");
        store(&workspace, &entry, &["dist"]).unwrap();
        fs::remove_dir_all(workspace.join("dist")).unwrap();

        // A path outside the workspace whose lock file is the one `dist` takes, so that the journal is looked at.
        let wanted = bucket(&workspace.join("dist"));
        let outside = (0..10_000)
            .map(|index| cleanup.0.join(format!("outside/d{index}")))
            .find(|path| bucket(path) == wanted)
            .unwrap();

        for (seed, committed) in [(22, true), (23, false)] {
            let backup = suffixed(&outside, &format!(".old-{}", id(seed)));
            let prepared = suffixed(&outside, &format!(".restoring-{}", id(seed)));

            put(&backup, "keep", "outside the workspace");
            plant_journal(&entry, &id(seed), 1000 + u64::from(seed), committed, &[(&outside, &prepared, &backup)]);
        }

        corrupt_archive(&entry);

        assert!(restore(&workspace, &entry).is_err());

        for seed in [22, 23] {
            let backup = suffixed(&outside, &format!(".old-{}", id(seed)));

            assert_eq!(fs::read_to_string(backup.join("keep")).unwrap(), "outside the workspace");
        }

        assert!(!outside.exists());
        assert_eq!(journals(&entry).len(), 2);
    }

    #[test]
    fn a_journal_that_lists_other_lock_files_than_its_destinations_hash_to_is_ignored() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("journal-forged-locks");

        put(&workspace, "dist/f", "new");
        store(&workspace, &entry, &["dist"]).unwrap();
        fs::remove_dir_all(workspace.join("dist")).unwrap();

        let (destination, seed) = (workspace.join("dist"), 24);
        let backup = workspace.join(format!("dist.old-{}", id(seed)));
        let prepared = workspace.join(format!("dist.restoring-{}", id(seed)));

        put(&backup, "keep", "the user's");
        plant_journal(&entry, &id(seed), 1000, false, &[(&destination, &prepared, &backup)]);

        // The same journal with one more lock file, which the owner never held.
        let file = JournalFile { dir: entry.parent().unwrap().join(LOCK_DIR), id: id(seed) };
        let mut value: serde_json::Value = serde_json::from_slice(&fs::read(file.pending()).unwrap()).unwrap();
        let extra = (bucket(&destination) + 1) % 64;

        value["buckets"] = serde_json::json!([bucket(&destination).min(extra), bucket(&destination).max(extra)]);
        fs::write(file.pending(), value.to_string()).unwrap();
        corrupt_archive(&entry);

        assert!(restore(&workspace, &entry).is_err());
        assert_eq!(fs::read_to_string(backup.join("keep")).unwrap(), "the user's");
        assert!(!destination.exists());
        assert_eq!(journals(&entry).len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn the_lock_directory_is_for_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("lock-directory-mode");

        put(&workspace, "dist/f", "new");
        store(&workspace, &entry, &["dist"]).unwrap();
        restore(&workspace, &entry).unwrap();

        let mode = fs::metadata(entry.parent().unwrap().join(LOCK_DIR)).unwrap().permissions().mode();

        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn journals_are_applied_in_the_order_they_record_not_by_the_age_of_their_trees() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("journal-order");

        put(&workspace, "dist/f", "new");
        store(&workspace, &entry, &["dist"]).unwrap();
        fs::remove_dir_all(workspace.join("dist")).unwrap();

        let destination = workspace.join("dist");
        let (first, second) =
            (workspace.join(format!("dist.old-{}", id(9))), workspace.join(format!("dist.old-{}", id(10))));

        put(&first, "which", "first");
        put(&second, "which", "second");

        // The tree of the later swap is the older one.
        for (path, seconds) in [(&first, 1_600_000_000), (&second, 1_000_000_000)] {
            let handle = if cfg!(windows) { OpenOptions::new().write(true).open(path) } else { File::open(path) };

            if let Ok(handle) = handle {
                handle.set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(seconds))).unwrap();
            }
        }

        let prepared = |seed: u8| workspace.join(format!("dist.restoring-{}", id(seed)));

        plant_journal(&entry, &id(9), 1000, false, &[(&destination, &prepared(9), &first)]);
        plant_journal(&entry, &id(10), 2000, false, &[(&destination, &prepared(10), &second)]);
        corrupt_archive(&entry);

        assert!(restore(&workspace, &entry).is_err());
        assert_eq!(fs::read_to_string(workspace.join("dist/which")).unwrap(), "first");
        // The other one is not guessed at: it stays, with its journal.
        assert_eq!(fs::read_to_string(second.join("which")).unwrap(), "second");
        assert_eq!(journals(&entry).len(), 1);
    }

    #[test]
    fn a_backup_kept_after_a_failed_rollback_is_moved_back_by_the_next_restore() {
        let Fixture { workspace, entry, cleanup } = fixture("rollback-kept");

        put(&workspace, "a/dist/f", "new");
        store(&workspace, &entry, &["a/dist"]).unwrap();
        put(&workspace, "a/dist/f", "old");

        // The install fails, and so does moving the backup back.
        let outcome = restore_with(&workspace, &entry, RestoreOptions::default(), &|from, to| {
            if from.to_string_lossy().contains(".restoring-") || from.to_string_lossy().contains(".old-") {
                return Err(io::Error::other("injected"));
            }

            fs::rename(from, to)
        });

        assert!(outcome.is_err());
        assert!(!workspace.join("a/dist").exists());
        assert_eq!(journals(&entry).len(), 1, "the journal outlives the kept backup");

        // The next restore fails too, and the old tree is back before it does.
        corrupt_archive(&entry);

        assert!(restore(&workspace, &entry).is_err());
        assert_eq!(fs::read_to_string(workspace.join("a/dist/f")).unwrap(), "old");
        assert_no_leftovers(&cleanup.0);
        assert_eq!(journals(&entry), Vec::<String>::new());
    }

    #[test]
    fn a_destination_made_after_a_failed_rollback_is_not_replaced_by_the_kept_backup() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("rollback-kept-then-rebuilt");

        put(&workspace, "a/dist/f", "new");
        store(&workspace, &entry, &["a/dist"]).unwrap();
        put(&workspace, "a/dist/f", "old");

        // The install fails, and so does moving the backup back: the prepared tree is gone, the backup is kept.
        let outcome = restore_with(&workspace, &entry, RestoreOptions::default(), &|from, to| {
            if from.to_string_lossy().contains(".restoring-") || from.to_string_lossy().contains(".old-") {
                return Err(io::Error::other("injected"));
            }

            fs::rename(from, to)
        });

        assert!(outcome.is_err());

        // The same state as a kill after the install, except that this one is known to be a rollback: a build
        // makes the destination again, and no later restore may take it for the swap's own tree.
        put(&workspace, "a/dist/rebuilt", "built after the failed restore");
        corrupt_archive(&entry);

        assert!(restore(&workspace, &entry).is_err());
        assert_eq!(fs::read_to_string(workspace.join("a/dist/rebuilt")).unwrap(), "built after the failed restore");

        let kept: Vec<String> =
            names(&workspace.join("a")).into_iter().filter(|name| name.starts_with("dist.old-")).collect();

        assert_eq!(kept.len(), 1);
        assert_eq!(fs::read_to_string(workspace.join("a").join(&kept[0]).join("f")).unwrap(), "old");
        assert_eq!(journals(&entry).len(), 1);
    }

    #[test]
    fn stale_staging_in_the_entry_is_removed_by_the_next_restore_and_a_user_name_is_not() {
        let Fixture { workspace, entry, cleanup } = fixture("stale-staging");

        put(&workspace, "dist/f", "new");
        store(&workspace, &entry, &["dist"]).unwrap();
        put(&entry, &format!(".restore-{}/dist/f", id(12)), "left by a kill during the extraction");
        put(&entry, ".restore-keep/x", "not a staging directory");

        restore(&workspace, &entry).unwrap();

        assert_eq!(fs::read_to_string(entry.join(".restore-keep/x")).unwrap(), "not a staging directory");
        fs::remove_dir_all(entry.join(".restore-keep")).unwrap();
        assert_no_leftovers(&cleanup.0);
    }

    /// Runs a child restore of `entry` into `workspace` that pauses after `after` and returns once it has.
    fn pause_child(workspace: &Path, entry: &Path, after: &str, marker: &Path) -> ChildGuard {
        let child = spawn_child(
            "pause",
            &[("WS", workspace), ("ENTRY", entry), ("MARKER", marker), ("PAUSE_AFTER", Path::new(after))],
            None,
        );

        wait_for(marker, "the child never reached the step");

        child
    }

    /// A kill between backup and install, for real: a child restore stops right after the old tree
    /// moves aside and is killed. While it lives, its leftovers belong to it.
    #[test]
    fn a_restore_killed_after_the_backup_is_recovered_by_the_next_one_and_a_live_one_is_not_touched() {
        let Fixture { workspace, entry, cleanup } = fixture("recover-kill");

        put(&workspace, "dist/f", "new");
        put(&workspace, "dist/sub/g", "new");
        store(&workspace, &entry, &["dist"]).unwrap();
        put(&workspace, "dist/f", "the user's f");
        put(&workspace, "dist/extra", "the user's extra");

        let before = tree(&workspace);
        let mut child = pause_child(&workspace, &entry, "backup", &cleanup.0.join("paused"));
        let leftovers = |prefix: &str| -> Vec<String> {
            names(&workspace).into_iter().filter(|name| name.starts_with(prefix)).collect()
        };

        // The child is alive and holds the locks: a restore waits, fails busy, and moves nothing.
        let alive = restore_within(&workspace, &entry, Duration::from_millis(100)).unwrap_err();

        assert!(alive.is_busy());
        assert_eq!(leftovers("dist.old-").len(), 1);
        assert_eq!(leftovers("dist.restoring-").len(), 1);
        assert!(!workspace.join("dist").exists());

        child.kill();

        // The layout of the crash: the user's files only in the `.old-` sibling.
        let old = leftovers("dist.old-");

        assert_eq!(old.len(), 1);
        assert_eq!(fs::read_to_string(workspace.join(&old[0]).join("extra")).unwrap(), "the user's extra");
        assert_eq!(journals(&entry).len(), 1);
        assert_eq!(names(&entry).iter().filter(|name| name.starts_with(".restore-")).count(), 1);

        // A restore that then fails ends with the user's tree back and nothing else around.
        assert!(restore_failing_at_install(&workspace, &entry).is_err());
        assert_eq!(tree(&workspace), before);
        assert_no_leftovers(&cleanup.0);
        assert_eq!(journals(&entry), Vec::<String>::new());

        // And one that succeeds installs the entry.
        restore(&workspace, &entry).unwrap();

        assert_eq!(fs::read_to_string(workspace.join("dist/f")).unwrap(), "new");
        assert!(!workspace.join("dist/extra").exists());
        assert_no_leftovers(&cleanup.0);
    }

    #[test]
    fn a_restore_killed_after_the_first_of_two_installs_is_undone_as_a_unit() {
        let Fixture { workspace, entry, cleanup } = fixture("recover-kill-install");

        put(&workspace, "a/dist/f", "new a");
        put(&workspace, "b/dist/f", "new b");
        store(&workspace, &entry, &["a/dist", "b/dist"]).unwrap();
        put(&workspace, "a/dist/f", "the user's a");
        put(&workspace, "b/dist/f", "the user's b");

        let before = tree(&workspace);
        let mut child = pause_child(&workspace, &entry, "install", &cleanup.0.join("paused"));

        // `a` is installed and `b` is not: the first tree is new, the second old.
        assert_eq!(fs::read_to_string(workspace.join("a/dist/f")).unwrap(), "new a");
        assert!(workspace
            .join("b")
            .read_dir()
            .unwrap()
            .flatten()
            .any(|child| child.file_name().to_string_lossy().contains(".old-")));

        child.kill();
        corrupt_archive(&entry);

        // The next restore fails when it extracts, and has undone both first: `a`'s original is not lost.
        assert!(restore(&workspace, &entry).is_err());
        assert_eq!(tree(&workspace), before);
        assert_eq!(fs::read_to_string(workspace.join("a/dist/f")).unwrap(), "the user's a");
        assert_no_leftovers(&cleanup.0);
        assert_eq!(journals(&entry), Vec::<String>::new());
    }

    #[test]
    fn a_restore_killed_after_the_commit_only_has_its_backups_removed() {
        let Fixture { workspace, entry, cleanup } = fixture("recover-kill-commit");

        put(&workspace, "a/dist/f", "new a");
        put(&workspace, "b/dist/f", "new b");
        store(&workspace, &entry, &["a/dist", "b/dist"]).unwrap();
        put(&workspace, "a/dist/f", "the user's a");
        put(&workspace, "b/dist/f", "the user's b");

        let mut child = pause_child(&workspace, &entry, "commit", &cleanup.0.join("paused"));

        assert!(journals(&entry).iter().any(|name| name.ends_with(".committed")));
        assert!(workspace
            .join("a")
            .read_dir()
            .unwrap()
            .flatten()
            .any(|child| child.file_name().to_string_lossy().contains(".old-")));

        child.kill();
        corrupt_archive(&entry);

        assert!(restore(&workspace, &entry).is_err());
        assert_eq!(fs::read_to_string(workspace.join("a/dist/f")).unwrap(), "new a");
        assert_eq!(fs::read_to_string(workspace.join("b/dist/f")).unwrap(), "new b");
        assert_no_leftovers(&cleanup.0);
        assert_eq!(journals(&entry), Vec::<String>::new());
    }

    #[cfg(unix)]
    #[test]
    fn a_restore_of_500_destinations_holds_a_bounded_number_of_descriptors() {
        let Fixture { workspace, entry, cleanup } = fixture("wide");

        for index in 0..500 {
            put(&workspace, &format!("out{index}/f"), "new");
        }

        let outputs: Vec<String> = (0..500).map(|index| format!("out{index}")).collect();
        let outputs: Vec<&str> = outputs.iter().map(String::as_str).collect();

        store(&workspace, &entry, &outputs).unwrap();

        let expected = tree(&workspace);

        for index in 0..500 {
            put(&workspace, &format!("out{index}/f"), "old");
        }

        let child = spawn_child("wide", &[("WS", &workspace), ("ENTRY", &entry)], Some(160));
        let output = child.finish();

        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(tree(&workspace), expected);
        assert_no_leftovers(&cleanup.0);
    }

    #[cfg(unix)]
    #[test]
    fn a_child_is_killed_when_the_test_that_started_it_panics() {
        let Fixture { workspace, entry, cleanup } = fixture("child-guard");
        let go = cleanup.0.join("never");
        let rounds = Path::new("1");
        let pid = std::sync::atomic::AtomicU32::new(0);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let child =
                spawn_child("race", &[("WS", &workspace), ("ENTRY", &entry), ("GO", &go), ("ROUNDS", rounds)], None);

            pid.store(child.id(), AtomicOrdering::Relaxed);
            panic!("the parent fails");
        }));

        assert!(outcome.is_err());

        // `kill -0` finds no process: the guard killed and reaped it while unwinding.
        let alive = std::process::Command::new("kill")
            .arg("-0")
            .arg(pid.load(AtomicOrdering::Relaxed).to_string())
            .output()
            .unwrap();

        assert!(!alive.status.success());
    }

    /// Open question, not a decision: both restorers follow a symlink that is a parent of an output.
    /// Kept so that a change to it is deliberate (it would change the TypeScript restore too).
    #[cfg(unix)]
    #[test]
    fn a_symlinked_parent_inside_the_workspace_receives_the_restore() {
        let Fixture { workspace, entry, cleanup } = fixture("symlinked-parent");

        put(&workspace, "pkg/dist/f", "new");
        store(&workspace, &entry, &["pkg/dist"]).unwrap();

        let outside = cleanup.0.join("outside");

        fs::create_dir_all(&outside).unwrap();
        fs::remove_dir_all(workspace.join("pkg")).unwrap();
        std::os::unix::fs::symlink(&outside, workspace.join("pkg")).unwrap();

        restore(&workspace, &entry).unwrap();

        // The files landed outside the workspace, through the link.
        assert_eq!(fs::read_to_string(outside.join("dist/f")).unwrap(), "new");
        assert!(fs::symlink_metadata(workspace.join("pkg")).unwrap().is_symlink());
        assert_no_leftovers(&cleanup.0);
    }

    /// Open question, not a decision: a literal directory output is swapped whole, so what the archive
    /// does not hold is deleted, an empty marker file included (empty files are never restored).
    #[test]
    fn a_literal_directory_swap_deletes_files_the_archive_does_not_hold() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("literal-directory");

        put(&workspace, "dist/a.js", "a");
        put(&workspace, "dist/.nojekyll", "");
        put(&workspace, "dist/.gitkeep", "");
        store(&workspace, &entry, &["dist"]).unwrap();

        // A clean checkout has the marker files (they are tracked) and a file the build did not make.
        put(&workspace, "dist/a.js", "stale");
        put(&workspace, "dist/other.txt", "kept by the user");

        restore(&workspace, &entry).unwrap();

        assert_eq!(tree(&workspace), ["dist/", "dist/a.js 644 1"]);
    }
}
