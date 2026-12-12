//! A task's declared outputs inside a local cache entry, in the layout `Cache.put` and
//! `Cache.restoreOutputs` (`src/cache.ts`, `archiveOutputsCompressed` and
//! `restoreOutputsCompressed`) use, so either side reads what the other wrote:
//!
//! - `outputs.tar.br`: a tar archive of the output files in a brotli stream (text mode,
//!   quality 4), each file under its workspace-relative path, and each directory with nothing in
//!   it as a directory member (typeflag `5`, size 0, the directory's mode and mtime);
//! - `outputs-manifest.json`: a JSON array of the output paths the archive was made from,
//!   written last. A restore swaps at exactly these paths.
//!
//! The contract is that each side reads the other's archive, mode and mtime included. The
//! bytes need not be equal (nothing hashes the archive), and are not: the Rust writer streams
//! and the TypeScript writer builds the whole tar in memory.
//!
//! # Empty files and empty directories
//!
//! A restore swaps a literal directory output whole, so anything the archive does not hold is
//! gone after it. Empty marker files (`.nojekyll`, `.gitkeep`, `py.typed`) and empty directories
//! are therefore archived and restored, with their mode and mtime:
//!
//! - An empty file is a 0-byte member, which both writers always stored; what changed is the
//!   restore, which used to skip a member with no data and now creates the file.
//! - A directory with no entry at all is a directory member. A directory that holds anything
//!   (a file, another directory, a link) is not a member of its own: it exists because of what is
//!   in it, and the extraction creates it. A directory of nothing but links has nothing to carry it
//!   and is not restored, as the links are not.
//! - The format has no version, and the manifest is unchanged, so an older reader neither refuses
//!   nor misreads an entry with these members: it skips a member of size 0 without looking at its
//!   type or name, so it restores the entry as before, without the empty files and the empty
//!   directories. An output made only of them has nothing for that reader to extract, and its
//!   restore fails with the tree untouched, as it did for the same output before.
//! - An entry written before this change has no directory member and restores as it did, plus its
//!   empty files. Two outcomes differ for such an entry, both from a failure to a success: an
//!   output that holds only empty files, and a glob output that lists an empty file (its manifest
//!   path is that file, which a restore used to find missing).
//! - A directory is made with its mode (`mkdir` under the umask, as a file is created), and its mtime is set once
//!   every member is in place, as making things inside a directory stamps it. The setuid, setgid and sticky bits of
//!   a directory member are dropped (only the low nine bits are used), so a restored directory never has a bit that
//!   decides who may enter or remove entries in it. A 0-byte member that names a path an earlier member already
//!   wrote in the restore is ignored, so the data of that member stays whichever comes first. Symlinks are still not
//!   archived.
//!
//! # What the TypeScript side does that this module reproduces
//!
//! Recorded by running it (`__tests__/unit/native-run-outputs-parity.test.ts`):
//!
//! - **Symlinks do not survive a restore**, and neither did empty files and empty directories in
//!   the TypeScript reader, the reference of this module: its extractor writes only entries that
//!   have data, and it never archives a directory. This module restores the empty items on
//!   purpose (see above); symlinks are never archived. An output that is only symlinks leaves
//!   nothing in the extracted tree, and the swap then fails on the missing source: the whole
//!   restore is `false` and the existing tree stays.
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
//! is refused (the TypeScript side would join it into the cache entry's directory). A restore does not write outside the
//! workspace through a link either: when a directory above an output is a symbolic link (a junction on Windows) that
//! leads out of the workspace, or one that cannot be resolved, the whole restore is refused before anything is
//! created, moved or removed (a link made after that check, while the swap runs, is not looked at again). A link that
//! leads to another directory of the workspace is followed as it always was.
//! Removing a replaced or discarded tree makes a read-only directory writable first, so a
//! read-only old output never leaves an `.old-` path behind. An existing destination is found
//! with `symlink_metadata`, so a dangling symlink there is backed up and put back by a rollback,
//! where a restore that follows links would replace it with no way back.

use std::cmp::Ordering;
use std::collections::HashMap;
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

/// What a member of the archive is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    /// A directory with nothing in it: it has no file to carry it, so it is a member of its own.
    EmptyDirectory,
}

/// A file or an empty directory to archive: its parts of the workspace-relative path, and what the header records.
struct SourceFile {
    kind: Kind,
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
/// each directory in UTF-16 code unit order: regular files, and directories with no entry at all
/// (symlinks and special files are left out, and so is a directory that holds only such things),
/// with the low 12 bits of the mode and the mtime in seconds.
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
        let mut empty = true;

        for child in fs::read_dir(path)? {
            let child = child?;
            let name = child
                .file_name()
                .into_string()
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "a name that is not UTF-8"))?;
            let mut child_parts = parts.clone();

            empty = false;
            child_parts.push(name);
            collect(&child.path(), child_parts, child.file_type()?, files)?;
        }

        // Only a directory with no entry at all. One that holds anything else, a link included, is not a member:
        // a directory of nothing but links is left out, as the links are.
        if empty {
            let metadata = fs::metadata(path)?;

            files.push(SourceFile {
                kind: Kind::EmptyDirectory,
                parts,
                source: path.to_path_buf(),
                mode: directory_mode_bits(&metadata),
                mtime: metadata.modified().map_or(0, header_seconds),
            });
        }

        Ok(())
    } else if file_type.is_file() {
        // The open is the readability check `cp` makes; the same handle gives the header's fields.
        let metadata = File::open(path)?.metadata()?;

        files.push(SourceFile {
            kind: Kind::File,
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

/// The mode a directory is stored with: the low 12 bits on Unix; elsewhere the mode has no meaning, so it is the one a
/// directory made with the default umask has, which a restore on Unix can use.
#[cfg(unix)]
fn directory_mode_bits(metadata: &fs::Metadata) -> u32 {
    mode_bits(metadata)
}

#[cfg(not(unix))]
fn directory_mode_bits(_: &fs::Metadata) -> u32 {
    0o755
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

        if source.kind == Kind::File {
            File::open(&source.source)
                .and_then(|mut opened| opened.read_to_end(&mut data))
                .map_err(write_error("read", &source.source))?;
        }

        let mut header = tar::Header::new_gnu();

        if source.kind == Kind::EmptyDirectory {
            header.set_entry_type(tar::EntryType::Directory);
        }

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

/// Where a restore failed, which decides what a caller does about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreStage {
    /// A lock could not be made, opened or taken, or another restore held one for too long. The workspace was not
    /// touched, and its outputs may be half way through that other restore. Only the entry lock is taken before the
    /// archive is read: when a destination lock is the one that fails, the archive has already been extracted into the
    /// entry's own `.restore-<id>` staging directory, which is removed again.
    Lock,
    /// The entry or its manifest cannot be used. Only the entry's own staging directory was written.
    Entry,
    /// A swap step failed: the workspace was written to, at least its parent directories, and a rollback ran. Also a
    /// restore refused before anything was written, because a link above an output leaves the workspace.
    Workspace,
}

/// Why a restore did not happen: a lock was not available, the cache entry or the extraction was unusable, or a swap
/// step failed (and was rolled back). `Cache.restoreOutputs` answers `false` for all of them; [`RestoreError::stage`]
/// tells them apart.
#[derive(Debug)]
pub struct RestoreError {
    message: String,
    stage: RestoreStage,
    busy: bool,
    /// For a lock that cannot be used, the lock directory: what a user has to fix.
    lock_dir: Option<String>,
    /// For a restore refused before anything was written, why: the text a notice gives for it.
    refusal: Option<String>,
}

impl RestoreError {
    /// Where the restore failed.
    pub fn stage(&self) -> RestoreStage {
        self.stage
    }

    /// The restore did not start because another restore of the same outputs held a lock for too long. Nothing was
    /// moved, and the outputs in the workspace may be half way through that other restore: they are not "kept".
    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// The restore was refused before anything was written, because a link above an output leaves the workspace or
    /// cannot be resolved, or because the workspace root cannot be resolved. The workspace is as it was. A caller that replays the hit anyway tells the user that the
    /// outputs were not restored.
    pub fn is_refused(&self) -> bool {
        self.refusal.is_some()
    }

    /// The text a notice gives for the failure. A lock failure has one fixed text per kind, so that the run that waited
    /// for the lock and the run that only looked at it say the same thing; a refusal gives its own text, any other
    /// stage its message.
    pub fn reason(&self) -> String {
        if let Some(refusal) = &self.refusal {
            return refusal.clone();
        }

        match (self.stage, self.busy) {
            (RestoreStage::Lock, true) => "another restore of these outputs holds a lock".to_owned(),
            (RestoreStage::Lock, false) => match &self.lock_dir {
                Some(dir) => format!("the outputs restore locks in {dir} cannot be used"),
                None => "the outputs restore locks cannot be used".to_owned(),
            },
            _ => self.to_string(),
        }
    }
}

impl fmt::Display for RestoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "outputs restore failed: {}", self.message)
    }
}

impl std::error::Error for RestoreError {}

fn failed(stage: RestoreStage, step: &str, detail: impl fmt::Display) -> RestoreError {
    RestoreError { message: format!("{step}: {detail}"), stage, busy: false, lock_dir: None, refusal: None }
}

/// A restore refused before anything was written: `detail` says which output and why.
fn refused(detail: impl fmt::Display) -> RestoreError {
    RestoreError {
        message: format!("workspace: {detail}; nothing was restored"),
        stage: RestoreStage::Workspace,
        busy: false,
        lock_dir: None,
        refusal: Some(detail.to_string()),
    }
}

/// A lock in `dir` that cannot be made, opened or taken.
fn lock_unusable(dir: &Path, detail: impl fmt::Display) -> RestoreError {
    RestoreError {
        message: format!("lock: {detail}"),
        stage: RestoreStage::Lock,
        busy: false,
        lock_dir: Some(dir.display().to_string()),
        refusal: None,
    }
}

/// Restores the outputs `entry_dir` holds into `workspace_root`, as `restoreOutputsCompressed`
/// does. `Ok` is its `true`: the outputs are in place, or the entry has no archive and there
/// is nothing to do. `Err` is its `false`, and the workspace is as it was.
///
/// 0. The restore takes the lock of the entry, and then, once it has the manifest, one lock per
///    destination (see [Locks](#locks)). A lock that stays held past 30 s fails the restore
///    ([`RestoreError::is_busy`]) before anything moves, and so does one that cannot be made or taken.
/// 1. The archive is extracted into `<entry>/.restore-<id>`.
/// 2. The manifest gives the swap roots, the exact output paths and not the archive's top
///    directory (which for `packages/x/dist` is `packages`, with every sibling in it).
///    No manifest, or one that is not an array of strings, is a failure; a path that is empty,
///    the workspace root, absolute or with `..` is too, before anything moves.
///    Every destination's parent is then resolved: a link on the way that leads outside the workspace root, or
///    that cannot be resolved, fails the restore as a workspace failure (not [`RestoreError::is_busy`]) after the
///    destination locks and before any directory or move, so no output of the entry is restored. A link made after
///    that check, while the swap runs, is not looked at again.
/// 3. For each path, in sorted order: the extracted tree is moved to `<path>.restoring-<id>`
///    (a copy when it is on another file system), an existing `<path>` is moved to
///    `<path>.old-<id>`, and the new tree is moved to `<path>`.
/// 4. Any failure undoes every step, so the old trees are back and no new tree is in place;
///    after a success the old trees are removed.
///
/// No `.restore-`, `.restoring-`, `.old-` or `.failed-` path is left behind, except an
/// `.old-` tree whose move back failed, which is kept rather than deleted. Directories the
/// swap had to create above a path stay.
///
/// # Locks
///
/// Advisory file locks (`File::try_lock`, so `flock` on Unix and `LockFileEx` on Windows) on files in
/// `<cache dir>/.outputs-locks/`, where `<cache dir>` is the parent of `entry_dir`. A lock is held by an open
/// file, so the operating system drops it when the process dies, however it dies. The number of lock files is
/// fixed: an entry, and a destination, hash into one of 64 files of its kind, so a restore of any width holds at
/// most 65 descriptors, and two destinations can share a lock, which only makes them wait for each other. The
/// key is the path with its parent made canonical, in lower case on macOS and Windows, whose file systems fold
/// case by default. Locks are taken in a fixed order (the entry, then the destinations by file index), so two
/// restores cannot wait on each other. Two restores of the same destination, or of the same entry, run one after
/// the other, in one process or in several. Lock files are never removed: removing one while another process
/// waits on it would let two holders in.
///
/// What the locks do not cover: restores that use a different cache directory (they have different lock files),
/// restores of a destination and one of its descendants from different entries (they take different locks), a
/// build of this code without the locks, and a tool that moves the same paths. They do not recover a killed
/// restore either: its `.old-` and `.restoring-` paths stay where they are.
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

/// How long a restore waits for a lock another restore holds. A restore of a large tree takes
/// seconds; one that holds a lock for longer than this is stuck, and this one gives up.
const LOCK_TIMEOUT: Duration = Duration::from_secs(30);
const LOCK_POLL: Duration = Duration::from_millis(5);
const LOCK_DIR: &str = ".outputs-locks";
/// How many lock files of each kind there are, and so the most a restore holds.
const LOCK_BUCKETS: u64 = 64;

/// Where the lock files are, and how long a lock is waited for. A restore of a run that holds its locks beforehand
/// (see [`lock_restores`]) takes none of its own, and names the lock files it relies on in `held`.
struct Locking {
    dir: PathBuf,
    timeout: Duration,
    held: Option<HeldBuckets>,
}

/// The lock files, by index, that [`RestoreLocks`] holds.
#[derive(Clone, Debug)]
struct HeldBuckets {
    entries: Vec<usize>,
    destinations: Vec<usize>,
}

/// A held lock: released when dropped, and by the operating system when the process ends.
#[derive(Debug)]
struct Lock {
    _file: File,
}

/// What one restore has made and taken, kept outside the swap so that the clean-up reaches it after a failure.
struct Run<'a> {
    swaps: Vec<Swap>,
    /// Dropped with the run, after the clean-up.
    held: Vec<Lock>,
    locking: &'a Locking,
    deadline: Instant,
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

/// The lock directory. A new one is readable by its owner only on Unix; an existing one is used as it is.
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

/// Takes the lock `name` in `dir`, polling until `deadline`. Nothing here falls back to going on unlocked: a lock
/// that cannot be opened or taken fails the restore, and so does one another restore holds for too long.
fn acquire(dir: &Path, name: &str, deadline: Instant, timeout: Duration) -> Result<Lock, RestoreError> {
    let path = dir.join(name);
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|error| lock_unusable(dir, format!("cannot open {}: {error}", path.display())))?;

    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Lock { _file: file }),
            Err(fs::TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    return Err(RestoreError {
                        stage: RestoreStage::Lock,
                        message: format!(
                            "lock: another restore of these outputs still holds {} after {timeout:?}; nothing was moved",
                            path.display()
                        ),
                        busy: true,
                        lock_dir: None,
                        refusal: None,
                    });
                }

                std::thread::sleep(LOCK_POLL);
            }
            Err(fs::TryLockError::Error(error)) => {
                return Err(lock_unusable(dir, format!("cannot lock {}: {error}", path.display())));
            }
        }
    }
}

/// [`restore_outputs`] with the rename as a parameter, which is how a test makes it fail or
/// cross a file system.
fn restore_with(
    workspace_root: &Path,
    entry_dir: &Path,
    options: RestoreOptions,
    rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> Result<(), RestoreError> {
    let locking = Locking { dir: lock_dir_of(entry_dir), timeout: lock_timeout(), held: None };

    restore_locked(workspace_root, entry_dir, options, rename, &locking)
}

/// The lock directory of the cache `entry_dir` is in.
fn lock_dir_of(entry_dir: &Path) -> PathBuf {
    entry_dir.parent().unwrap_or(entry_dir).join(LOCK_DIR)
}

/// How long a restore waits for a lock: [`LOCK_TIMEOUT`], or `VIS_RESTORE_LOCK_WAIT_MS` milliseconds when that is a
/// whole number up to the default. A diagnostic knob, like the decline log: it is how a test waits for a held lock
/// without waiting half a minute. Anything else is ignored.
fn lock_timeout() -> Duration {
    lock_wait(std::env::var("VIS_RESTORE_LOCK_WAIT_MS").ok().as_deref())
}

fn lock_wait(setting: Option<&str>) -> Duration {
    setting
        .and_then(|text| text.trim().parse::<u64>().ok())
        .map(Duration::from_millis)
        .filter(|wait| *wait <= LOCK_TIMEOUT)
        .unwrap_or(LOCK_TIMEOUT)
}

/// The lock files of the restores of a run, taken together and held until this is dropped. Taken by [`lock_restores`],
/// used by [`restore_outputs_locked`].
#[derive(Debug)]
pub struct RestoreLocks {
    _held: Vec<Lock>,
    dir: PathBuf,
    buckets: HeldBuckets,
}

/// The lock file indices of the destinations a restore of `entry_dir` into `workspace_root` swaps, worked out as `swap`
/// does. Empty for a manifest the restore cannot use (it reports that itself, before it locks a destination).
fn destination_buckets(workspace_root: &Path, entry_dir: &Path) -> Vec<usize> {
    let Ok(manifest) = read_manifest(entry_dir) else { return Vec::new() };

    if manifest.iter().any(|entry| path_parts(entry).is_none()) {
        return Vec::new();
    }

    non_overlapping(&manifest)
        .into_iter()
        .filter_map(|index| {
            let mut destination = workspace_root.to_path_buf();

            destination.extend(path_parts(&manifest[index])?);

            destination.starts_with(workspace_root).then(|| bucket(&destination))
        })
        .collect()
}

/// Takes the locks of the restores of every entry in `entry_dirs` (all of them in one cache directory) into
/// `workspace_root` at once, without waiting, and holds them. `Err` is only ever the [`RestoreStage::Lock`] class: a
/// lock directory or file that cannot be used, or one another restore holds; nothing is held then. An entry without an
/// archive restores nothing and needs no lock, and one whose manifest the restore cannot use needs no destination
/// lock: its restore reports that itself.
///
/// Each lock file is taken once, whatever number of entries and destinations share it (a second open of one lock file
/// in the same process would not get it), in the order a single restore takes them: entries, then destinations, each by
/// file index. With the locks held, [`restore_outputs_locked`] restores each entry in turn and takes none of its own, so
/// no restore of the run can find a lock taken since the check, and another process that wants one of these waits for the
/// whole run.
pub fn lock_restores(workspace_root: &Path, entry_dirs: &[PathBuf]) -> Result<RestoreLocks, RestoreError> {
    let with_archive: Vec<&PathBuf> =
        entry_dirs.iter().filter(|entry| fs::metadata(entry.join(ARCHIVE_FILE)).is_ok()).collect();
    let dir = with_archive.first().map(|entry| lock_dir_of(entry)).unwrap_or_default();
    let mut entries: Vec<usize> = with_archive.iter().map(|entry| bucket(entry)).collect();
    let mut destinations: Vec<usize> =
        with_archive.iter().flat_map(|entry| destination_buckets(workspace_root, entry)).collect();

    entries.sort_unstable();
    entries.dedup();
    destinations.sort_unstable();
    destinations.dedup();

    let mut held = Vec::with_capacity(entries.len() + destinations.len());

    if !with_archive.is_empty() {
        make_lock_dir(&dir).map_err(|error| lock_unusable(&dir, format!("cannot make {}: {error}", dir.display())))?;

        let now = Instant::now();

        for index in &entries {
            held.push(acquire(&dir, &lock_file("entry", *index), now, Duration::ZERO)?);
        }

        for index in &destinations {
            held.push(acquire(&dir, &lock_file("dest", *index), now, Duration::ZERO)?);
        }
    }

    Ok(RestoreLocks { _held: held, dir, buckets: HeldBuckets { entries, destinations } })
}

/// [`restore_outputs`] for an entry whose locks `locks` holds ([`lock_restores`]): no lock is taken or waited for. A
/// manifest that now names a destination the locks do not cover (the entry was replaced since they were taken) fails the
/// restore in the [`RestoreStage::Entry`] class, as any entry that cannot be used does, before anything moves.
pub fn restore_outputs_locked(
    workspace_root: &Path,
    entry_dir: &Path,
    options: RestoreOptions,
    locks: &RestoreLocks,
) -> Result<(), RestoreError> {
    let locking = Locking { dir: locks.dir.clone(), timeout: Duration::ZERO, held: Some(locks.buckets.clone()) };

    restore_locked(workspace_root, entry_dir, options, &|from, to| fs::rename(from, to), &locking)
}

/// [`restore_with`] with the lock directory and timeout as a parameter, which is how a test shortens the wait.
fn restore_locked(
    workspace_root: &Path,
    entry_dir: &Path,
    options: RestoreOptions,
    rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
    locking: &Locking,
) -> Result<(), RestoreError> {
    let archive = entry_dir.join(ARCHIVE_FILE);

    // No archive, readable or not: the entry has no saved outputs.
    if fs::metadata(&archive).is_err() {
        return Ok(());
    }

    let deadline = Instant::now() + locking.timeout;

    let held = match &locking.held {
        Some(buckets) if buckets.entries.contains(&bucket(entry_dir)) => Vec::new(),
        Some(_) => return Err(lock_unusable(&locking.dir, "the lock of this entry is not held")),
        None => {
            make_lock_dir(&locking.dir).map_err(|error| {
                lock_unusable(&locking.dir, format!("cannot make {}: {error}", locking.dir.display()))
            })?;

            vec![acquire(&locking.dir, &lock_file("entry", bucket(entry_dir)), deadline, locking.timeout)?]
        }
    };
    let staging = entry_dir.join(format!(".restore-{}", unique_id()));
    let mut run = Run { swaps: Vec::new(), held, locking, deadline };
    let result = swap(workspace_root, entry_dir, &archive, &staging, options, rename, &mut run);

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

    result
}

fn swap(
    workspace_root: &Path,
    entry_dir: &Path,
    archive: &Path,
    staging: &Path,
    options: RestoreOptions,
    rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
    run: &mut Run<'_>,
) -> Result<(), RestoreError> {
    let Run { swaps, held, locking, deadline } = run;

    extract(archive, staging, options).map_err(|error| failed(RestoreStage::Entry, "extract", error))?;

    let manifest = read_manifest(entry_dir)?;
    let id = unique_id();

    // Every path is checked before any is dropped: an unsafe one fails the restore wherever it is.
    if let Some(entry) = manifest.iter().find(|entry| path_parts(entry).is_none()) {
        return Err(failed(RestoreStage::Entry, "manifest", format!("{entry:?} is not a path inside the workspace")));
    }

    for index in non_overlapping(&manifest) {
        let entry = &manifest[index];
        let Some(parts) = path_parts(entry) else { continue };
        let mut destination = workspace_root.to_path_buf();

        destination.extend(&parts);

        if !destination.starts_with(workspace_root) {
            return Err(failed(
                RestoreStage::Entry,
                "manifest",
                format!("{entry:?} is not a path inside the workspace"),
            ));
        }

        swaps.push(Swap {
            prepared: suffixed(&destination, &format!(".restoring-{id}")),
            backup: suffixed(&destination, &format!(".old-{id}")),
            destination,
            parts: parts.into_iter().map(str::to_owned).collect(),
            backed_up: false,
            installed: false,
        });
    }

    // One lock file per bucket the destinations fall into, in index order and each once, so that two
    // restores that share destinations cannot wait on each other. Nothing has moved yet.
    let mut buckets: Vec<usize> = swaps.iter().map(|swap| bucket(&swap.destination)).collect();

    buckets.sort_unstable();
    buckets.dedup();

    match &locking.held {
        None => {
            for index in buckets {
                held.push(acquire(&locking.dir, &lock_file("dest", index), *deadline, locking.timeout)?);
            }
        }
        Some(taken) => {
            if buckets.iter().any(|index| !taken.destinations.contains(index)) {
                return Err(failed(
                    RestoreStage::Entry,
                    "manifest",
                    "names a destination that was not locked: the entry changed since the locks were taken",
                ));
            }
        }
    }

    // Every destination is checked after the locks (which can take a while to get) and before the first directory or
    // move: a refusal changes nothing, and the window for a link made after the check is the swap itself.
    check_destinations(workspace_root, swaps.iter().map(|swap| swap.destination.as_path()))?;

    // Pre-position: next to the destination, so that the install is a rename inside one directory.
    for swap in swaps.iter() {
        let mut extracted = staging.to_path_buf();

        extracted.extend(&swap.parts);

        if let Some(parent) = swap.destination.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| failed(RestoreStage::Workspace, "mkdir", format!("{error} ({})", parent.display())))?;
        }

        match move_tree(&extracted, &swap.prepared, options.preserve_mtime, rename) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
                copy_tree(&extracted, &swap.prepared, options.preserve_mtime).map_err(|error| {
                    failed(RestoreStage::Workspace, "copy", format!("{error} ({})", extracted.display()))
                })?;
            }
            Err(error) => {
                return Err(failed(
                    RestoreStage::Workspace,
                    "pre-position",
                    format!("{error} ({})", extracted.display()),
                ))
            }
        }
    }

    // Backup: whatever is at the destination moves aside, a link included (a dangling one
    // has nothing to stat), so that a rollback can put it back.
    for swap in swaps.iter_mut() {
        if fs::symlink_metadata(&swap.destination).is_err() {
            continue;
        }

        rename(&swap.destination, &swap.backup).map_err(|error| {
            failed(RestoreStage::Workspace, "backup", format!("{error} ({})", swap.destination.display()))
        })?;
        swap.backed_up = true;
    }

    // Install.
    for swap in swaps.iter_mut() {
        rename(&swap.prepared, &swap.destination).map_err(|error| {
            failed(RestoreStage::Workspace, "install", format!("{error} ({})", swap.destination.display()))
        })?;
        swap.installed = true;
    }

    for swap in swaps.iter().filter(|swap| swap.backed_up) {
        remove_tree(&swap.backup);
    }

    Ok(())
}

/// Refuses the restore of `destinations` when a link above one of them leaves the workspace or cannot be resolved (see
/// [`check_parent`]), or when the workspace root cannot be resolved. Nothing is created or changed.
fn check_destinations<'a>(
    workspace_root: &Path,
    destinations: impl Iterator<Item = &'a Path>,
) -> Result<(), RestoreError> {
    let Ok(root) = fs::canonicalize(workspace_root) else {
        return Err(refused(format!("the workspace root {} cannot be resolved", workspace_root.display())));
    };

    for destination in destinations {
        if let Some(parent) = destination.parent() {
            if let Err(reason) = check_parent(&root, workspace_root, parent) {
                return Err(refused(format!("{} {reason}", shown(workspace_root, destination))));
            }
        }
    }

    Ok(())
}

/// Why the restore of the entry in `entry_dir` into `workspace_root` would be refused for a link above an output (the
/// text of [`RestoreError::reason`]), looked at now and without a lock, an extraction or a write; `None` when it would
/// not be, or when the entry has nothing to restore or a manifest the restore reports itself. For a caller that does not
/// restore an entry itself and tells the user what the restore would have said.
pub fn restore_refusal(workspace_root: &Path, entry_dir: &Path) -> Option<String> {
    fs::metadata(entry_dir.join(ARCHIVE_FILE)).ok()?;

    let manifest = read_manifest(entry_dir).ok()?;

    if manifest.iter().any(|entry| path_parts(entry).is_none()) {
        return None;
    }

    let destinations: Vec<PathBuf> = non_overlapping(&manifest)
        .into_iter()
        .filter_map(|index| {
            let mut destination = workspace_root.to_path_buf();

            destination.extend(path_parts(&manifest[index])?);

            destination.starts_with(workspace_root).then_some(destination)
        })
        .collect();

    check_destinations(workspace_root, destinations.iter().map(PathBuf::as_path)).err().map(|error| error.reason())
}

/// A resolved path as a notice names it: without the `\\?\` prefix Windows puts on the paths `canonicalize` answers.
fn plain(path: &Path) -> String {
    let text = path.display().to_string();

    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}

/// `path` as a notice names it: relative to the workspace when it is inside it, as it is otherwise.
fn shown(workspace_root: &Path, path: &Path) -> String {
    path.strip_prefix(workspace_root).unwrap_or(path).display().to_string()
}

/// Whether the directory above a destination, and so every link on the way to it, stays inside `root` (the canonical
/// workspace root). A link that leads to another directory of the workspace is followed as it always was; one that
/// leads out of it, or cannot be resolved (dangling, or a loop), is refused. The destination itself is not looked at:
/// a link there is swapped, not followed. The deepest part of `parent` that exists decides, because what is missing is
/// made as plain directories. Nothing is created or changed here.
fn check_parent(root: &Path, workspace_root: &Path, parent: &Path) -> Result<(), String> {
    let mut existing = parent;

    loop {
        match fs::canonicalize(existing) {
            Ok(resolved) if resolved.starts_with(root) => return Ok(()),
            Ok(resolved) => {
                return Err(format!(
                    "is reached through {}, which leads outside the workspace to {}",
                    shown(workspace_root, existing),
                    plain(&resolved)
                ));
            }
            // Something is there that does not resolve: a dangling link or a loop. Where it leads is not known.
            Err(error) if fs::symlink_metadata(existing).is_ok() => {
                return Err(format!(
                    "is reached through {}, which cannot be resolved ({error})",
                    shown(workspace_root, existing)
                ));
            }
            Err(_) => match existing.parent() {
                Some(above) => existing = above,
                None => return Ok(()),
            },
        }
    }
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
    let bytes = fs::read(&path)
        .map_err(|error| failed(RestoreStage::Entry, "manifest", format!("{error} ({})", path.display())))?;
    let mut manifest: Vec<String> = serde_json::from_str(&String::from_utf8_lossy(&bytes))
        .map_err(|error| failed(RestoreStage::Entry, "manifest", format!("not a JSON array of strings: {error}")))?;

    manifest.sort_by(|a, b| cmp_utf16(a, b));

    Ok(manifest)
}

/// A directory member of an archive, whose mtime is set once every member is in place.
struct ExtractedDirectory {
    path: PathBuf,
    /// Read only when it is used, as a file's is.
    mtime: Option<[u8; 12]>,
    name: String,
}

/// Extracts the archive into `staging`: regular files (an empty one included) and directory members, under sanitised
/// names, with the mode and mtime of the header. A member of any other kind is left out, and so is one that is empty
/// or a directory whose name is not a path inside `staging` (an entry the reader before empty items were stored
/// dropped without looking at its name).
fn extract(archive: &Path, staging: &Path, options: RestoreOptions) -> io::Result<()> {
    fs::create_dir_all(staging)?;

    let decoder = brotli::Decompressor::new(File::open(archive)?, BROTLI_BUFFER);
    let mut tar = tar::Archive::new(decoder);
    let mut directories: Vec<ExtractedDirectory> = Vec::new();

    for entry in tar.entries()? {
        let mut entry = entry?;
        let entry_type = entry.header().entry_type();
        let is_directory = entry_type.is_dir();

        if !(is_directory || entry_type.is_file() || entry_type.is_contiguous()) {
            continue;
        }

        let name = sanitize_path(&String::from_utf8_lossy(&entry.path_bytes()));
        let target = safe_join(staging, &name);
        let hollow = is_directory || entry.header().size()? == 0;

        let Some(target) = target else {
            if hollow {
                continue;
            }

            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("refusing to extract tar entry with unsafe path: {name}"),
            ));
        };

        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }

        let mode = if options.preserve_perms { Some(entry.header().mode()?) } else { None };

        if is_directory {
            create_directory(&target, mode)?;

            directories.push(ExtractedDirectory {
                path: target,
                mtime: options.preserve_mtime.then(|| entry.header().as_old().mtime),
                name,
            });

            continue;
        }

        // Read only when it is used: a header whose mtime this reader cannot parse still restores
        // without it, as the TypeScript restore with `preserveMtime` off does.
        let mtime = options.preserve_mtime.then(|| entry.header().as_old().mtime);
        // A 0-byte member never truncates: a path an earlier member wrote (under the same name, or one the volume treats
        // as the same file, such as `Foo` and `foo` on a case-insensitive one) keeps its data, so data wins whichever
        // comes first (a data member after an empty one truncates and fills it, and the reader before empty files were
        // restored skipped every 0-byte member).
        let mut file = match create_file(&target, mode, hollow) {
            Ok(file) => file,
            Err(error) if hollow && error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };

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

    // After every member is in place: making a file or a directory inside one stamps it. Setting the time of a
    // directory does not touch its parent, so the order among directories does not matter.
    for directory in &directories {
        if let Some(field) = directory.mtime {
            let time = parse_mtime_field(&field).and_then(system_time).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, format!("{}: the mtime field is not a time", directory.name))
            })?;

            set_directory_mtime(&directory.path, time)?;
        }
    }

    Ok(())
}

/// Makes the directory `path` (its parent exists). With a mode the directory is made with it under the umask, as a
/// file is; without one it gets the default. A directory that is already there is left as it is.
fn create_directory(path: &Path, mode: Option<u32>) -> io::Result<()> {
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;

        let mut builder = fs::DirBuilder::new();

        if let Some(mode) = mode {
            // The setuid, setgid and sticky bits are dropped, whatever the platform's mkdir does with them (Linux
            // keeps the sticky bit and macOS does not): a restored directory never carries a bit that changes who may
            // enter or remove entries in it.
            builder.mode(mode & 0o777);
        }

        builder
    };
    // The mode of a directory has no meaning elsewhere.
    #[cfg(not(unix))]
    let builder = {
        let _ = mode;

        fs::DirBuilder::new()
    };

    match builder.create(path) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => Ok(()),
        other => other,
    }
}

/// Sets the modification time (and the access time) of a directory, which needs no read permission on it on Unix.
#[cfg(unix)]
fn set_directory_mtime(path: &Path, time: SystemTime) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let (seconds, nanos) = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => (i64::try_from(after.as_secs()).unwrap_or(i64::MAX), after.subsec_nanos()),
        Err(before) => {
            let before = before.duration();
            let whole = i64::try_from(before.as_secs()).unwrap_or(i64::MAX);

            match before.subsec_nanos() {
                0 => (-whole, 0),
                fraction => (-whole - 1, 1_000_000_000 - fraction),
            }
        }
    };
    let stamp = libc::timespec { tv_sec: seconds as libc::time_t, tv_nsec: nanos as _ };
    let times = [stamp, stamp];
    let name = CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)?;

    // SAFETY: `name` is a NUL-terminated path and `times` holds the two timespecs the call reads.
    if unsafe { libc::utimensat(libc::AT_FDCWD, name.as_ptr(), times.as_ptr(), 0) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// A handle opened for its attributes only, which is how a directory is opened on Windows.
#[cfg(not(unix))]
fn set_directory_mtime(path: &Path, time: SystemTime) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

    OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?
        .set_times(FileTimes::new().set_accessed(time).set_modified(time))
}

#[cfg(unix)]
fn create_file(path: &Path, mode: Option<u32>, exclusive: bool) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    let mut options = OpenOptions::new();

    if exclusive {
        options.write(true).create_new(true);
    } else {
        options.write(true).create(true).truncate(true);
    }

    if let Some(mode) = mode {
        options.mode(mode);
    }

    options.open(path)
}

/// A mode without the owner's write bit makes a read-only file, as Node's `writeFile` with that mode does on Windows.
#[cfg(not(unix))]
fn create_file(path: &Path, mode: Option<u32>, exclusive: bool) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_ATTRIBUTE_READONLY: u32 = 0x1;

    let mut options = OpenOptions::new();

    if exclusive {
        options.write(true).create_new(true);
    } else {
        options.write(true).create(true).truncate(true);
    }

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

/// The rename of the extracted tree next to its destination. A directory is moved to another parent, which on Unix
/// writes its `..` entry and so needs write permission on the directory itself: an extracted output that is a
/// directory without the owner's write bit (an empty one can be) gets it for the move and has its mode back after;
/// when that cannot be done the move fails, so a restore never leaves a directory more writable than the archive had it.
/// A move may also stamp the directory (APFS and ext4 were seen not to; another file system may), so the mtime it
/// had is set again, which is best effort: the tree is in place either way.
fn move_tree(
    from: &Path,
    to: &Path,
    preserve_mtime: bool,
    rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let Ok(metadata) = fs::symlink_metadata(from) else { return rename(from, to) };

    if !metadata.is_dir() {
        return rename(from, to);
    }

    let writable = make_owner_writable(from, &metadata);
    let moved = rename(from, to);

    if moved.is_err() {
        if writable {
            let _ = fs::set_permissions(from, metadata.permissions());
        }

        return moved;
    }

    if writable {
        fs::set_permissions(to, metadata.permissions())?;
    }

    if preserve_mtime {
        if let Ok(modified) = metadata.modified() {
            let _ = set_directory_mtime(to, modified);
        }
    }

    Ok(())
}

/// Adds the owner's write bit to the directory `path`, and says whether it had to. Always `false` outside Unix.
#[cfg(unix)]
fn make_owner_writable(path: &Path, metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;

    let mode = metadata.permissions().mode();

    mode & 0o200 == 0 && fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o200)).is_ok()
}

#[cfg(not(unix))]
fn make_owner_writable(_: &Path, _: &fs::Metadata) -> bool {
    false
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

        // After the children, which a directory without the owner's write bit would refuse, and which stamp it.
        // Best effort: the directory and what it holds are in place, which is all a copy that used to leave the
        // directory with the default mode and a fresh time ever promised.
        #[cfg(unix)]
        let _ = fs::set_permissions(to, metadata.permissions());

        if preserve_mtime {
            if let Ok(modified) = metadata.modified() {
                let _ = set_directory_mtime(to, modified);
            }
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
        let members: Vec<(&str, tar::EntryType, &[u8])> =
            files.iter().map(|(name, content)| (*name, tar::EntryType::Regular, *content)).collect();

        write_raw_members(entry, &members, mtime_field);
    }

    /// A tar archive of raw `(name, type, content)` members in a brotli stream, as `entry/outputs.tar.br`: what a
    /// writer that made other member kinds than the current one would leave.
    fn write_raw_members(entry: &Path, members: &[(&str, tar::EntryType, &[u8])], mtime_field: Option<[u8; 12]>) {
        let mut tar = Vec::new();

        for (name, kind, content) in members {
            let mut header = tar::Header::new_gnu();

            header.set_entry_type(*kind);
            header.set_size(content.len() as u64);
            header.set_mode(if kind.is_dir() { 0o755 } else { 0o644 });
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

    /// The name and the type of each member of a stored archive, in archive order: `file` or `directory`.
    fn archive_members(entry: &Path) -> Vec<(String, &'static str)> {
        let decoder = brotli::Decompressor::new(File::open(entry.join(ARCHIVE_FILE)).unwrap(), 4096);
        let mut archive = tar::Archive::new(decoder);

        archive
            .entries()
            .unwrap()
            .map(|item| {
                let item = item.unwrap();
                let kind = if item.header().entry_type().is_dir() { "directory" } else { "file" };

                (String::from_utf8_lossy(&item.path_bytes()).into_owned(), kind)
            })
            .collect()
    }

    #[test]
    fn symlinks_and_special_files_are_not_archived_and_a_directory_with_nothing_in_it_is() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("kinds");

        put(&workspace, "dist/real.txt", "real");
        fs::create_dir_all(workspace.join("dist/empty/deeper")).unwrap();
        fs::create_dir_all(workspace.join("dist/only-a-link")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("real.txt", workspace.join("dist/link")).unwrap();
            std::os::unix::fs::symlink("nowhere", workspace.join("dist/dangling")).unwrap();
            std::os::unix::fs::symlink("real.txt", workspace.join("top-link")).unwrap();
            std::os::unix::fs::symlink("../real.txt", workspace.join("dist/only-a-link/link")).unwrap();
        }

        store(&workspace, &entry, &["dist", "top-link"]).unwrap();

        // Only `empty/deeper` has nothing in it. `empty` holds a directory and `only-a-link` a link, so neither is a member.
        let expected = if cfg!(unix) {
            vec![("dist/empty/deeper", "directory"), ("dist/real.txt", "file")]
        } else {
            vec![("dist/empty/deeper", "directory"), ("dist/only-a-link", "directory"), ("dist/real.txt", "file")]
        };
        let expected: Vec<(String, &str)> = expected.into_iter().map(|(name, kind)| (name.to_owned(), kind)).collect();

        assert_eq!(archive_members(&entry), expected);
    }

    #[test]
    fn a_directory_member_is_a_typeflag_5_entry_of_size_0_and_the_manifest_does_not_change() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("member-format");

        fs::create_dir_all(workspace.join("dist/empty")).unwrap();
        put(&workspace, "dist/zero", "");
        chmod(&workspace.join("dist/empty"), 0o750);
        store(&workspace, &entry, &["dist"]).unwrap();

        let decoder = brotli::Decompressor::new(File::open(entry.join(ARCHIVE_FILE)).unwrap(), 4096);
        let mut archive = tar::Archive::new(decoder);
        let members: Vec<(Vec<u8>, u8, u64, u32)> = archive
            .entries()
            .unwrap()
            .map(|item| {
                let item = item.unwrap();

                (
                    item.path_bytes().into_owned(),
                    item.header().entry_type().as_byte(),
                    item.header().size().unwrap(),
                    item.header().mode().unwrap(),
                )
            })
            .collect();

        assert_eq!(members[0].0, b"dist/empty");
        assert_eq!((members[0].1, members[0].2), (b'5', 0));
        assert_eq!(
            members[1],
            (b"dist/zero".to_vec(), b'0', 0, mode_bits(&fs::metadata(workspace.join("dist/zero")).unwrap()))
        );
        #[cfg(unix)]
        assert_eq!(members[0].3, 0o750);
        // The sidecar is the same JSON array of paths as before: a reader that does not know the member still reads it.
        assert_eq!(fs::read_to_string(entry.join(MANIFEST_FILE)).unwrap(), r#"["dist"]"#);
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
    fn empty_files_are_stored_and_restored() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("empty-file");

        put(&workspace, "dist/zero", "");
        put(&workspace, "dist/.nojekyll", "");
        put(&workspace, "dist/nested/py.typed", "");
        put(&workspace, "dist/full", "x");
        store(&workspace, &entry, &["dist"]).unwrap();

        assert_eq!(archive_entries(&entry).len(), 4);

        let before = tree(&workspace);

        fs::remove_dir_all(workspace.join("dist")).unwrap();
        restore(&workspace, &entry).unwrap();

        assert_eq!(tree(&workspace), before);
        assert!(before.iter().any(|line| line.starts_with("dist/.nojekyll ") && line.ends_with(" 0")), "{before:?}");
        assert_no_leftovers(workspace.parent().unwrap());
    }

    #[test]
    fn a_directory_of_only_empty_files_restores() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("only-empty-files");

        put(&workspace, "dist/.nojekyll", "");
        put(&workspace, "dist/.gitkeep", "");
        store(&workspace, &entry, &["dist"]).unwrap();

        let before = tree(&workspace);

        fs::remove_dir_all(workspace.join("dist")).unwrap();
        restore(&workspace, &entry).unwrap();

        assert_eq!(before.len(), 3);
        assert_eq!(tree(&workspace), before);
    }

    #[test]
    fn nested_empty_directories_are_stored_and_restored() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("empty-directories");

        put(&workspace, "dist/a.js", "a");
        fs::create_dir_all(workspace.join("dist/empty")).unwrap();
        fs::create_dir_all(workspace.join("dist/deep/er/est")).unwrap();
        fs::create_dir_all(workspace.join("dist/sub/also-empty")).unwrap();
        put(&workspace, "dist/sub/b.js", "b");
        store(&workspace, &entry, &["dist"]).unwrap();

        assert_eq!(
            archive_members(&entry),
            [
                ("dist/a.js", "file"),
                ("dist/deep/er/est", "directory"),
                ("dist/empty", "directory"),
                ("dist/sub/also-empty", "directory"),
                ("dist/sub/b.js", "file"),
            ]
            .map(|(name, kind)| (name.to_owned(), kind))
        );

        let before = tree(&workspace);

        fs::remove_dir_all(workspace.join("dist")).unwrap();
        restore(&workspace, &entry).unwrap();

        assert_eq!(tree(&workspace), before);
        assert!(before.contains(&"dist/deep/er/est/".to_owned()), "{before:?}");
        assert_no_leftovers(workspace.parent().unwrap());
    }

    #[test]
    fn an_output_that_is_an_empty_directory_restores() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("empty-root");

        fs::create_dir_all(workspace.join("out/dist")).unwrap();

        assert_eq!(store(&workspace, &entry, &["out/dist"]), Some(paths(&["out/dist"])));

        fs::remove_dir_all(workspace.join("out")).unwrap();
        restore(&workspace, &entry).unwrap();

        assert_eq!(tree(&workspace), ["out/", "out/dist/"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_mode_and_mtime_of_empty_files_and_directories_are_restored() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("empty-attributes");

        put(&workspace, "dist/ro-empty", "");
        put(&workspace, "dist/exec-empty", "");
        fs::create_dir_all(workspace.join("dist/locked")).unwrap();
        fs::create_dir_all(workspace.join("dist/open/inner")).unwrap();
        chmod(&workspace.join("dist/ro-empty"), 0o444);
        chmod(&workspace.join("dist/exec-empty"), 0o755);

        let file_time = UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        let directory_time = UNIX_EPOCH + Duration::from_secs(1_650_000_000);

        File::open(workspace.join("dist/ro-empty"))
            .unwrap()
            .set_times(FileTimes::new().set_modified(file_time))
            .unwrap();
        set_directory_mtime(&workspace.join("dist/open/inner"), directory_time).unwrap();
        set_directory_mtime(&workspace.join("dist/locked"), directory_time).unwrap();
        chmod(&workspace.join("dist/open/inner"), 0o750);
        chmod(&workspace.join("dist/locked"), 0o500);
        store(&workspace, &entry, &["dist"]).unwrap();
        chmod(&workspace.join("dist/locked"), 0o755);
        fs::remove_dir_all(workspace.join("dist")).unwrap();
        restore(&workspace, &entry).unwrap();

        // A directory is made under the umask, as a file is.
        let mask = umask_bits();
        let metadata = |path: &str| fs::metadata(workspace.join(path)).unwrap();

        assert_eq!(mode_bits(&metadata("dist/ro-empty")), 0o444);
        assert_eq!(mode_bits(&metadata("dist/exec-empty")), 0o755);
        assert_eq!(metadata("dist/ro-empty").modified().unwrap(), file_time);
        assert_eq!(mode_bits(&metadata("dist/open/inner")), 0o750 & !mask);
        assert_eq!(metadata("dist/open/inner").modified().unwrap(), directory_time);
        assert_eq!(mode_bits(&metadata("dist/locked")), 0o500 & !mask);
        assert_eq!(metadata("dist/locked").modified().unwrap(), directory_time);

        // Without the options a directory is the default one, with a fresh time, as a file is.
        chmod(&workspace.join("dist/locked"), 0o755);
        fs::remove_dir_all(workspace.join("dist")).unwrap();
        restore_outputs(&workspace, &entry, RestoreOptions { preserve_mtime: false, preserve_perms: false }).unwrap();

        assert_eq!(mode_bits(&metadata("dist/open/inner")), 0o777 & !mask);
        assert_eq!(mode_bits(&metadata("dist/locked")), 0o777 & !mask);
        assert_ne!(metadata("dist/open/inner").modified().unwrap(), directory_time);
    }

    /// An empty directory without the owner's write bit, as an output itself and inside one, survives the rename into
    /// place (a directory moved to another parent is written to) with its mode and its mtime.
    #[test]
    fn a_0_byte_member_naming_a_path_already_written_leaves_its_data_in_either_order() {
        for (label, members) in [
            ("data then empty", [("dist/a", &b"hi"[..]), ("dist/a", &b""[..])]),
            ("empty then data", [("dist/a", &b""[..]), ("dist/a", &b"hi"[..])]),
        ] {
            let Fixture { workspace, entry, cleanup: _cleanup } = fixture("duplicate-member");

            write_raw_archive(&entry, &members);
            write_manifest(&entry, r#"["dist"]"#);
            restore(&workspace, &entry).unwrap();

            assert_eq!(fs::read_to_string(workspace.join("dist/a")).unwrap(), "hi", "{label}");
        }
    }

    /// The reader before empty files were restored dropped a 0-byte member or a directory member whatever its name:
    /// a name that is no path inside the extraction (`.`, `./`) must not fail the restore of the entry it is in.
    #[test]
    fn an_empty_member_or_a_directory_member_with_no_usable_name_is_ignored() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("unusable-names");

        write_raw_members(
            &entry,
            &[
                (".", tar::EntryType::Regular, b""),
                ("./", tar::EntryType::Directory, b""),
                ("dist/a", tar::EntryType::Regular, b"a"),
                ("dist/zero", tar::EntryType::Regular, b""),
            ],
            None,
        );
        write_manifest(&entry, r#"["dist"]"#);
        restore(&workspace, &entry).unwrap();

        assert_eq!(tree(&workspace), ["dist/", "dist/a 644 1", "dist/zero 644 0"]);
        // A member with data still fails the restore when its name is unusable.
        write_raw_archive(&entry, &[("..", b"x")]);
        assert!(restore(&workspace, &entry).is_err());
    }

    /// An entry the writer before directory members made: files only (an empty one is a 0-byte member), restored
    /// as it was, empty files now included; an output that was only empty directories has an archive with no
    /// member at all and still fails its restore, with the tree untouched.
    #[test]
    fn an_entry_written_by_the_previous_writer_restores_as_it_did_plus_its_empty_files() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("previous-writer");

        write_raw_archive(&entry, &[("dist/a.js", b"a"), ("dist/sub/b.js", b"bb"), ("dist/.nojekyll", b"")]);
        write_manifest(&entry, r#"["dist"]"#);
        put(&workspace, "dist/stale.js", "stale");
        restore(&workspace, &entry).unwrap();

        assert_eq!(
            tree(&workspace),
            ["dist/", "dist/.nojekyll 644 0", "dist/a.js 644 1", "dist/sub/", "dist/sub/b.js 644 2"]
        );
        assert_eq!(
            fs::metadata(workspace.join("dist/sub/b.js")).unwrap().modified().unwrap(),
            UNIX_EPOCH + Duration::from_secs(1_700_000_000)
        );
        assert_no_leftovers(workspace.parent().unwrap());

        // No member at all: the output was a directory with nothing but directories in it.
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("previous-writer-hollow");

        write_raw_archive(&entry, &[]);
        write_manifest(&entry, r#"["hollow"]"#);
        put(&workspace, "hollow/old.txt", "old");

        let before = tree(&workspace);

        assert!(restore(&workspace, &entry).is_err());
        assert_eq!(tree(&workspace), before);
        assert_no_leftovers(workspace.parent().unwrap());
    }

    /// A directory member never brings the setuid, setgid or sticky bit back, whatever the platform's `mkdir` would do
    /// (Linux's keeps the sticky bit, macOS's does not: only the first shows a difference to the mask in the restore).
    #[cfg(unix)]
    #[test]
    fn special_bits_of_a_directory_member_are_dropped() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("special-bits");

        fs::create_dir_all(workspace.join("dist/shared")).unwrap();
        chmod(&workspace.join("dist/shared"), 0o1775);
        store(&workspace, &entry, &["dist"]).unwrap();

        // The writer records the bits it finds; the restore does not use them.
        let stored = archive_members(&entry);

        assert_eq!(stored, [("dist/shared".to_owned(), "directory")]);

        fs::remove_dir_all(workspace.join("dist")).unwrap();
        restore(&workspace, &entry).unwrap();

        assert_eq!(mode_bits(&fs::metadata(workspace.join("dist/shared")).unwrap()), 0o775 & !umask_bits());
    }

    /// A file system whose rename stamps the moved directory (APFS and ext4 do not, so the closure does it) must not
    /// leave the directory with that time: the restore sets back the one the archive had.
    #[cfg(unix)]
    #[test]
    fn a_move_that_stamps_the_directory_does_not_change_the_restored_mtime() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("move-stamps");
        let time = UNIX_EPOCH + Duration::from_secs(1_650_000_000);

        fs::create_dir_all(workspace.join("lone")).unwrap();
        set_directory_mtime(&workspace.join("lone"), time).unwrap();
        store(&workspace, &entry, &["lone"]).unwrap();
        fs::remove_dir_all(workspace.join("lone")).unwrap();

        restore_with(&workspace, &entry, RestoreOptions::default(), &|from, to| {
            fs::rename(from, to)?;

            if to.to_string_lossy().contains(".restoring-") {
                set_directory_mtime(to, UNIX_EPOCH + Duration::from_secs(1_800_000_000))?;
            }

            Ok(())
        })
        .unwrap();

        assert_eq!(fs::metadata(workspace.join("lone")).unwrap().modified().unwrap(), time);
        assert_no_leftovers(workspace.parent().unwrap());
    }

    /// The directory is made owner-writable for the move; when its mode cannot be put back the restore fails and
    /// rolls back, rather than reporting success for a directory that is writable when the archive had it read-only.
    #[cfg(unix)]
    #[test]
    fn a_failure_to_put_the_mode_back_after_the_move_fails_the_restore() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("mode-back-fails");

        fs::create_dir_all(workspace.join("lone")).unwrap();
        chmod(&workspace.join("lone"), 0o555);
        store(&workspace, &entry, &["lone"]).unwrap();
        chmod(&workspace.join("lone"), 0o755);
        put(&workspace, "lone/old.txt", "old");

        let before = tree(&workspace);

        // The rename reports success, and what stands where the directory was put is a link to nothing, so its mode
        // cannot be set (every later rename still works, so only that failure can fail the restore).
        let result = restore_with(&workspace, &entry, RestoreOptions::default(), &|from, to| {
            fs::rename(from, to)?;

            if to.to_string_lossy().contains(".restoring-") {
                fs::rename(to, suffixed(to, ".elsewhere"))?;
                std::os::unix::fs::symlink("nowhere", to)?;
            }

            Ok(())
        });

        assert!(result.is_err());
        assert_eq!(
            tree(&workspace).iter().filter(|line| !line.contains(".elsewhere")).cloned().collect::<Vec<_>>(),
            before
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_empty_directory_that_is_read_only_restores_nested_and_as_the_output_itself() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("read-only-empty");
        let time = UNIX_EPOCH + Duration::from_secs(1_650_000_000);

        fs::create_dir_all(workspace.join("dist/frozen")).unwrap();
        fs::create_dir_all(workspace.join("lone")).unwrap();
        put(&workspace, "dist/a", "a");
        set_directory_mtime(&workspace.join("dist/frozen"), time).unwrap();
        set_directory_mtime(&workspace.join("lone"), time).unwrap();
        chmod(&workspace.join("dist/frozen"), 0o555);
        chmod(&workspace.join("lone"), 0o555);
        store(&workspace, &entry, &["dist", "lone"]).unwrap();

        for path in ["dist/frozen", "lone"] {
            chmod(&workspace.join(path), 0o755);
        }

        fs::remove_dir_all(workspace.join("dist")).unwrap();
        fs::remove_dir_all(workspace.join("lone")).unwrap();
        restore(&workspace, &entry).unwrap();

        for path in ["dist/frozen", "lone"] {
            let metadata = fs::metadata(workspace.join(path)).unwrap();

            assert_eq!(mode_bits(&metadata), 0o555 & !umask_bits(), "{path}");
            assert_eq!(metadata.modified().unwrap(), time, "{path}");
        }

        // Over the read-only trees of the first restore: they are replaced and nothing is left behind.
        restore(&workspace, &entry).unwrap();
        assert_no_leftovers(workspace.parent().unwrap());
        assert_eq!(mode_bits(&fs::metadata(workspace.join("lone")).unwrap()), 0o555 & !umask_bits());

        for path in ["dist/frozen", "lone"] {
            chmod(&workspace.join(path), 0o755);
        }
    }

    /// The bits of a mode the umask removes.
    #[cfg(unix)]
    fn umask_bits() -> u32 {
        let scratch = Scratch::new("umask-dir");
        let probe = scratch.0.join("probe");

        fs::DirBuilder::new().create(&probe).unwrap();

        !mode_bits(&fs::metadata(probe).unwrap()) & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn an_output_with_nothing_to_extract_fails_and_leaves_the_tree() {
        // A symlink, and a directory with nothing but a symlink in it, leave the archive with nothing the extraction
        // writes, so the swap finds no source. (A 0-byte file and a directory with nothing in it are members, and restore.)
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("only-links");

        put(&workspace, "zero", "");
        fs::create_dir_all(workspace.join("links")).unwrap();
        std::os::unix::fs::symlink("zero", workspace.join("link")).unwrap();
        std::os::unix::fs::symlink("../zero", workspace.join("links/link")).unwrap();

        for output in ["link", "links"] {
            assert_eq!(store(&workspace, &entry, &[output]), Some(paths(&[output])), "{output}");

            let before = tree(&workspace);

            assert!(restore(&workspace, &entry).is_err(), "{output}");
            assert_eq!(tree(&workspace), before, "{output}");
            assert_no_leftovers(workspace.parent().unwrap());
        }
    }

    #[test]
    fn an_output_of_only_empty_items_restores() {
        for output in ["zero", "hollow"] {
            let Fixture { workspace, entry, cleanup: _cleanup } = fixture("only-empty-items");

            put(&workspace, "zero", "");
            fs::create_dir_all(workspace.join("hollow")).unwrap();

            assert_eq!(store(&workspace, &entry, &[output]), Some(paths(&[output])), "{output}");

            let before = tree(&workspace);

            fs::remove_dir_all(workspace.join("hollow")).unwrap();
            fs::remove_file(workspace.join("zero")).unwrap();
            restore(&workspace, &entry).unwrap();

            assert_eq!(tree(&workspace), tree_of(&before, output), "{output}");
        }
    }

    /// The lines of a [`tree`] listing that belong to `output`.
    fn tree_of(lines: &[String], output: &str) -> Vec<String> {
        lines.iter().filter(|line| line.starts_with(output)).cloned().collect()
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
        put(&workspace, "dist/zero", "");
        fs::create_dir_all(workspace.join("dist/hollow")).unwrap();

        let past = UNIX_EPOCH + Duration::from_secs(1_600_000_000);

        File::open(workspace.join("dist/sub/b")).unwrap().set_times(FileTimes::new().set_modified(past)).unwrap();
        chmod(&workspace.join("dist/a"), 0o755);
        #[cfg(unix)]
        {
            set_directory_mtime(&workspace.join("dist/hollow"), past).unwrap();
            chmod(&workspace.join("dist/hollow"), 0o500);
        }
        store(&workspace, &entry, &["dist"]).unwrap();
        #[cfg(unix)]
        chmod(&workspace.join("dist/hollow"), 0o755);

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
        // The copy gives an empty directory its mode and its time too, after what it holds (nothing) is copied.
        #[cfg(unix)]
        {
            let hollow = fs::metadata(workspace.join("dist/hollow")).unwrap();

            assert_eq!(mode_bits(&hollow), 0o500 & !umask_bits());
            assert_eq!(hollow.modified().unwrap(), past);
            chmod(&workspace.join("dist/hollow"), 0o755);
        }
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

    // ---- locks, and the cases a restore documents rather than changes ----

    const CHILD_TEST: &str = "outputs::tests::restore_child_process";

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

    /// The other half of the process tests: does nothing unless `OUTPUTS_CHILD_MODE` is set. Every wait has a
    /// deadline, so a child whose parent died ends by itself.
    ///
    /// - `race`: waits for the file `GO`, then restores `ENTRY` into `WS` `ROUNDS` times and panics when one fails.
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

    fn restore_within(workspace: &Path, entry: &Path, timeout: Duration) -> Result<(), RestoreError> {
        let locking = Locking { dir: entry.parent().unwrap().join(LOCK_DIR), timeout, held: None };

        restore_locked(workspace, entry, RestoreOptions::default(), &|from, to| fs::rename(from, to), &locking)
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

    /// A stored `dist` in `workspace` and `entry`, and an older `dist` in its place.
    fn stored_dist(name: &str) -> Fixture {
        let fixture = fixture(name);

        put(&fixture.workspace, "dist/f", "new");
        store(&fixture.workspace, &fixture.entry, &["dist"]).unwrap();
        put(&fixture.workspace, "dist/f", "old");

        fixture
    }

    fn stage_of(outcome: Result<(), RestoreError>) -> RestoreStage {
        outcome.expect_err("the restore fails").stage()
    }

    #[test]
    fn a_failure_is_classed_by_where_it_happened() {
        // A lock that cannot be used, and one that is held.
        let Fixture { workspace, entry, cleanup } = stored_dist("stage-lock");
        let dir = cleanup.0.join(LOCK_DIR);

        fs::write(&dir, "in the way").unwrap();

        let error = restore(&workspace, &entry).unwrap_err();

        assert_eq!(error.stage(), RestoreStage::Lock);
        assert!(!error.is_busy());

        fs::remove_file(&dir).unwrap();
        fs::create_dir_all(&dir).unwrap();

        let name = lock_file("dest", bucket(&workspace.join("dist")));
        let held = acquire(&dir, &name, Instant::now() + Duration::from_secs(1), Duration::from_secs(1)).unwrap();
        let error = restore_within(&workspace, &entry, Duration::from_millis(20)).unwrap_err();

        assert_eq!(error.stage(), RestoreStage::Lock);
        assert!(error.is_busy());

        drop(held);

        // The entry or its manifest is unusable.
        let Fixture { workspace, entry, cleanup: _cleanup } = stored_dist("stage-entry");

        fs::write(entry.join(MANIFEST_FILE), "{not json").unwrap();
        assert_eq!(stage_of(restore(&workspace, &entry)), RestoreStage::Entry);

        fs::write(entry.join(MANIFEST_FILE), r#"["../out"]"#).unwrap();
        assert_eq!(stage_of(restore(&workspace, &entry)), RestoreStage::Entry);

        fs::write(entry.join(MANIFEST_FILE), r#"["dist"]"#).unwrap();
        fs::write(entry.join(ARCHIVE_FILE), "garbage").unwrap();
        assert_eq!(stage_of(restore(&workspace, &entry)), RestoreStage::Entry);

        fs::remove_file(entry.join(MANIFEST_FILE)).unwrap();
        assert_eq!(stage_of(restore(&workspace, &entry)), RestoreStage::Entry);

        // The workspace was written to: pre-position, backup and install.
        for step in [".restoring-", ".old-"] {
            let Fixture { workspace, entry, cleanup: _cleanup } = stored_dist("stage-workspace");
            let outcome = restore_with(&workspace, &entry, RestoreOptions::default(), &|from, to| {
                if to.to_string_lossy().contains(step) {
                    return Err(io::Error::other("injected"));
                }

                fs::rename(from, to)
            });

            assert_eq!(stage_of(outcome), RestoreStage::Workspace, "{step}");
        }

        let Fixture { workspace, entry, cleanup: _cleanup } = stored_dist("stage-install");
        let outcome = restore_with(&workspace, &entry, RestoreOptions::default(), &|from, to| {
            if from.to_string_lossy().contains(".restoring-") && !to.to_string_lossy().contains(".restoring-") {
                return Err(io::Error::other("injected"));
            }

            fs::rename(from, to)
        });

        // A swap step that failed was rolled back, which is not a refusal.
        assert!(!outcome.as_ref().unwrap_err().is_refused());
        assert_eq!(stage_of(outcome), RestoreStage::Workspace);

        // A file where a parent directory goes.
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("stage-mkdir");

        put(&workspace, "pkg/dist/f", "new");
        store(&workspace, &entry, &["pkg/dist"]).unwrap();
        fs::remove_dir_all(workspace.join("pkg")).unwrap();
        fs::write(workspace.join("pkg"), "a file").unwrap();

        assert_eq!(stage_of(restore(&workspace, &entry)), RestoreStage::Workspace);
    }

    #[test]
    fn a_lock_failure_has_one_notice_text_per_kind_whatever_it_waited_for() {
        let Fixture { workspace, entry, cleanup } = stored_dist("lock-reason");
        let dir = cleanup.0.join(LOCK_DIR);

        fs::create_dir_all(&dir).unwrap();

        let name = lock_file("dest", bucket(&workspace.join("dist")));
        let _held = acquire(&dir, &name, Instant::now() + Duration::from_secs(1), Duration::from_secs(1)).unwrap();
        let waited = restore_within(&workspace, &entry, Duration::from_millis(20)).unwrap_err();
        let looked = lock_restores(&workspace, std::slice::from_ref(&entry)).unwrap_err();

        assert!(waited.is_busy() && looked.is_busy());
        assert_eq!(waited.reason(), looked.reason());
        assert!(!looked.reason().contains(&*cleanup.0.to_string_lossy()), "{}", looked.reason());

        // A stage other than the lock class gives its own message.
        let Fixture { workspace, entry, cleanup: _cleanup } = stored_dist("lock-reason-entry");

        fs::write(entry.join(MANIFEST_FILE), "{not json").unwrap();

        let error = restore(&workspace, &entry).unwrap_err();

        assert_eq!(error.reason(), error.to_string());
    }

    /// Another process's view of a lock file: whether it can be taken now.
    fn is_free(dir: &Path, name: &str) -> bool {
        let file = OpenOptions::new().write(true).create(true).truncate(false).open(dir.join(name)).unwrap();

        file.try_lock().is_ok()
    }

    #[test]
    fn locks_for_a_free_entry_are_taken_held_and_released_when_dropped() {
        let Fixture { workspace, entry, cleanup } = stored_dist("hold-free");
        let dir = cleanup.0.join(LOCK_DIR);
        let entries = [entry.clone()];
        let locks = lock_restores(&workspace, &entries).unwrap();
        let entry_file = lock_file("entry", bucket(&entry));
        let dest_file = lock_file("dest", bucket(&workspace.join("dist")));

        // Held: neither another taker nor a second set of locks gets them.
        assert!(!is_free(&dir, &entry_file));
        assert!(!is_free(&dir, &dest_file));
        assert!(lock_restores(&workspace, &entries).unwrap_err().is_busy());

        // The restore takes none of its own and succeeds.
        restore_outputs_locked(&workspace, &entry, RestoreOptions::default(), &locks).unwrap();

        assert_eq!(fs::read_to_string(workspace.join("dist/f")).unwrap(), "new");
        // Still held after the restore, until the run ends.
        assert!(!is_free(&dir, &entry_file));
        assert!(!is_free(&dir, &dest_file));

        drop(locks);

        assert!(is_free(&dir, &entry_file));
        assert!(is_free(&dir, &dest_file));
        assert_eq!(names_without_locks(workspace.parent().unwrap()), ["entry", "ws"]);
        assert_no_leftovers(workspace.parent().unwrap());
    }

    #[test]
    fn one_set_of_locks_serves_several_entries_even_when_their_destinations_share_a_lock_file() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("hold-several");
        let second = entry.parent().unwrap().join("second");

        fs::create_dir_all(&second).unwrap();

        // Both entries restore into `dist` (one destination, so one lock file for both) and `other` (one per entry).
        put(&workspace, "dist/f", "new");
        put(&workspace, "other/g", "new-g");
        store(&workspace, &entry, &["dist"]).unwrap();
        store(&workspace, &second, &["dist", "other"]).unwrap();
        put(&workspace, "dist/f", "old");
        put(&workspace, "other/g", "old-g");

        let entries = [entry.clone(), second.clone()];
        let locks = lock_restores(&workspace, &entries).unwrap();

        for each in &entries {
            restore_outputs_locked(&workspace, each, RestoreOptions::default(), &locks).unwrap();
        }

        assert_eq!(fs::read_to_string(workspace.join("dist/f")).unwrap(), "new");
        assert_eq!(fs::read_to_string(workspace.join("other/g")).unwrap(), "new-g");
        assert_no_leftovers(workspace.parent().unwrap());
    }

    #[test]
    fn locks_cannot_be_taken_for_a_held_entry_lock_a_held_destination_lock_or_an_unusable_lock_directory() {
        let Fixture { workspace, entry, cleanup } = stored_dist("hold-busy");
        let dir = cleanup.0.join(LOCK_DIR);
        let entries = [entry.clone()];

        fs::create_dir_all(&dir).unwrap();

        for name in [lock_file("entry", bucket(&entry)), lock_file("dest", bucket(&workspace.join("dist")))] {
            let held = acquire(&dir, &name, Instant::now() + Duration::from_secs(1), Duration::from_secs(1)).unwrap();
            let started = Instant::now();
            let error = lock_restores(&workspace, &entries).unwrap_err();

            assert_eq!(error.stage(), RestoreStage::Lock, "{name}");
            assert!(error.is_busy(), "{name}");
            assert!(started.elapsed() < Duration::from_secs(5), "taking the locks does not wait: {name}");

            drop(held);

            // A failure holds nothing: the locks it did take are given back.
            drop(lock_restores(&workspace, &entries).unwrap());
        }

        fs::remove_dir_all(&dir).unwrap();
        fs::write(&dir, "in the way").unwrap();

        let error = lock_restores(&workspace, &entries).unwrap_err();

        assert_eq!(error.stage(), RestoreStage::Lock);
        assert!(!error.is_busy());
        assert!(error.reason().contains(&*dir.to_string_lossy()), "{}", error.reason());
    }

    #[test]
    fn locks_leave_everything_but_the_lock_class_to_the_restore() {
        // No archive: nothing to restore, so no lock is looked at either.
        let Fixture { workspace, entry, cleanup } = fixture("hold-none");

        fs::write(cleanup.0.join(LOCK_DIR), "in the way").unwrap();
        drop(lock_restores(&workspace, &[entry]).unwrap());

        // An unusable manifest is the restore's to report, as are unsafe paths and a corrupt archive.
        for manifest in [None, Some("{not json"), Some(r#"["../out"]"#), Some(r#"["/abs"]"#), Some("[1]")] {
            let Fixture { workspace, entry, cleanup: _cleanup } = stored_dist("hold-entry");

            match manifest {
                Some(text) => fs::write(entry.join(MANIFEST_FILE), text).unwrap(),
                None => fs::remove_file(entry.join(MANIFEST_FILE)).unwrap(),
            }

            let locks = lock_restores(&workspace, std::slice::from_ref(&entry)).unwrap();

            assert_eq!(
                stage_of(restore_outputs_locked(&workspace, &entry, RestoreOptions::default(), &locks)),
                RestoreStage::Entry
            );
        }

        let Fixture { workspace, entry, cleanup: _cleanup } = stored_dist("hold-corrupt");

        fs::write(entry.join(ARCHIVE_FILE), "garbage").unwrap();

        let locks = lock_restores(&workspace, std::slice::from_ref(&entry)).unwrap();

        assert_eq!(
            stage_of(restore_outputs_locked(&workspace, &entry, RestoreOptions::default(), &locks)),
            RestoreStage::Entry
        );
    }

    #[test]
    fn a_restore_under_held_locks_fails_the_entry_class_when_its_manifest_names_an_unlocked_destination() {
        let Fixture { workspace, entry, cleanup: _cleanup } = stored_dist("hold-changed");

        // A destination whose lock file is not `dist`'s, so that the locks taken for `dist` do not cover it.
        let other_name = (0..)
            .map(|n| format!("other{n}"))
            .find(|name| bucket(&workspace.join(name)) != bucket(&workspace.join("dist")))
            .unwrap();

        put(&workspace, &format!("{other_name}/g"), "new-g");

        let locks = lock_restores(&workspace, std::slice::from_ref(&entry)).unwrap();
        let before = tree(&workspace);

        // The entry is replaced after the locks were taken: its manifest now names a destination nobody locked. The new
        // manifest and archive are written the way the cache writes them.
        let replacement = entry.parent().unwrap().join("replacement");

        fs::create_dir_all(&replacement).unwrap();
        store(&workspace, &replacement, &[other_name.as_str()]).unwrap();
        fs::copy(replacement.join(ARCHIVE_FILE), entry.join(ARCHIVE_FILE)).unwrap();
        fs::copy(replacement.join(MANIFEST_FILE), entry.join(MANIFEST_FILE)).unwrap();

        let error = restore_outputs_locked(&workspace, &entry, RestoreOptions::default(), &locks).unwrap_err();

        assert_eq!(error.stage(), RestoreStage::Entry);
        assert!(error.to_string().contains("not locked"), "{error}");
        assert_eq!(tree(&workspace), before);
        assert_no_leftovers(workspace.parent().unwrap());
    }

    #[test]
    fn an_unusable_lock_directory_is_named_in_the_notice_of_a_waited_and_of_a_batched_restore() {
        let Fixture { workspace, entry, cleanup } = stored_dist("lock-reason-dir");
        let dir = cleanup.0.join(LOCK_DIR);

        fs::write(&dir, "in the way").unwrap();

        let waited = restore(&workspace, &entry).unwrap_err();
        let held = lock_restores(&workspace, &[entry]).unwrap_err();

        assert_eq!(waited.reason(), held.reason());
        assert_eq!(waited.reason(), format!("the outputs restore locks in {} cannot be used", dir.display()));
    }

    #[test]
    fn the_lock_wait_can_be_shortened_by_the_environment_and_not_lengthened() {
        // Not set, or set to nonsense: the default stands.
        for text in [None, Some(""), Some("abc"), Some("-5"), Some("30001"), Some("1.5")] {
            assert_eq!(lock_wait(text), LOCK_TIMEOUT, "{text:?}");
        }

        assert_eq!(lock_wait(Some("250")), Duration::from_millis(250));
        assert_eq!(lock_wait(Some(" 250 ")), Duration::from_millis(250));
        assert_eq!(lock_wait(Some("0")), Duration::ZERO);
        assert_eq!(lock_wait(Some("30000")), LOCK_TIMEOUT);
    }

    #[test]
    fn two_spellings_of_one_destination_share_a_lock_and_the_lock_files_are_few() {
        let Fixture { workspace, entry: _entry, cleanup: _cleanup } = fixture("lock-spellings");

        fs::create_dir_all(workspace.join("pkg")).unwrap();

        // `..` is not folded by a path comparison, but the canonical parent is.
        assert_eq!(bucket(&workspace.join("pkg/dist")), bucket(&workspace.join("pkg/../pkg/./dist")));
        // A parent that does not exist yet is keyed too.
        assert_eq!(bucket(&workspace.join("new/dist")), bucket(&workspace.join("new/./dist")));

        let used: std::collections::HashSet<usize> =
            (0..2000).map(|index| bucket(&workspace.join(format!("out{index}")))).collect();

        assert!(used.len() > 32 && used.iter().all(|index| *index < 64), "{} files", used.len());
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn spellings_that_differ_by_case_share_a_lock_where_the_file_system_folds_case() {
        let Fixture { workspace, entry: _entry, cleanup: _cleanup } = fixture("lock-case");

        assert_eq!(bucket(&workspace.join("Dist")), bucket(&workspace.join("dist")));
        assert_eq!(bucket(&workspace.join("Pkg/Dist")), bucket(&workspace.join("pkg/dist")));
    }

    #[cfg(unix)]
    #[test]
    fn an_existing_lock_directory_is_used_as_it_is() {
        use std::os::unix::fs::PermissionsExt;

        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("lock-directory-existing");
        let dir = entry.parent().unwrap().join(LOCK_DIR);

        put(&workspace, "dist/f", "new");
        store(&workspace, &entry, &["dist"]).unwrap();
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        restore(&workspace, &entry).unwrap();

        // Nothing relies on the mode: it is neither checked nor changed.
        assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(fs::read_to_string(workspace.join("dist/f")).unwrap(), "new");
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

    /// A link that is a parent of an output and leads to another directory of the workspace is followed: the
    /// restore lands where the link points, and the link stays. One that leads out of the workspace is refused
    /// (see `a_restore_through_a_parent_link_that_leaves_the_workspace_is_refused_and_changes_nothing`).
    #[cfg(unix)]
    #[test]
    fn a_symlinked_parent_inside_the_workspace_receives_the_restore() {
        let Fixture { workspace, entry, cleanup } = fixture("symlinked-parent");

        put(&workspace, "pkg/dist/f", "new");
        store(&workspace, &entry, &["pkg/dist"]).unwrap();

        let inside = workspace.join("real");

        fs::create_dir_all(&inside).unwrap();
        fs::remove_dir_all(workspace.join("pkg")).unwrap();
        std::os::unix::fs::symlink(&inside, workspace.join("pkg")).unwrap();

        restore(&workspace, &entry).unwrap();

        // The files landed in the directory the link points at, which is inside the workspace.
        assert_eq!(fs::read_to_string(inside.join("dist/f")).unwrap(), "new");
        assert!(fs::symlink_metadata(workspace.join("pkg")).unwrap().is_symlink());
        assert_no_leftovers(&cleanup.0);
    }

    /// A cache entry of `outputs` (from `pkg/dist`, `pkg/a.txt` and `safe/dist`) with `pkg` removed again, for a test to
    /// put a link in its place, and `safe/dist` holding other content.
    #[cfg(unix)]
    fn linked_fixture(name: &str, outputs: &[&str]) -> Fixture {
        let fixture = fixture(name);

        put(&fixture.workspace, "pkg/dist/f", "new");
        put(&fixture.workspace, "pkg/a.txt", "file");
        put(&fixture.workspace, "safe/dist/g", "safe-new");
        store(&fixture.workspace, &fixture.entry, outputs).unwrap();
        fs::remove_dir_all(fixture.workspace.join("pkg")).unwrap();
        put(&fixture.workspace, "safe/dist/g", "safe-old");

        fixture
    }

    /// The tree under the scratch directory (workspace, entry and anything outside), but for the lock files the
    /// restore keeps beside the cache entries.
    #[cfg(unix)]
    fn scratch_tree(fixture: &Fixture) -> Vec<String> {
        tree(&fixture.cleanup.0).into_iter().filter(|line| !line.starts_with(LOCK_DIR)).collect()
    }

    /// The restore is refused: the error is not a lock one, and no path anywhere under the scratch directory changed.
    #[cfg(unix)]
    fn assert_refused(fixture: &Fixture) {
        let before = scratch_tree(fixture);
        let error = restore(&fixture.workspace, &fixture.entry).unwrap_err();

        assert!(!error.is_busy(), "{error}");
        assert!(error.is_refused(), "{error}");
        assert_eq!(error.stage(), RestoreStage::Workspace, "{error}");
        // The notice text names the output and why, relative to the workspace and without the error's own prefix.
        let workspace = fixture.workspace.display().to_string();

        assert!(!error.reason().starts_with("outputs restore failed"), "{}", error.reason());
        assert!(!error.reason().contains(&workspace), "{}", error.reason());
        assert_eq!(scratch_tree(fixture), before);
        assert_no_leftovers(&fixture.cleanup.0);
    }

    #[cfg(unix)]
    #[test]
    fn a_restore_through_a_parent_link_that_leaves_the_workspace_is_refused_and_changes_nothing() {
        for outputs in [&["pkg/dist"][..], &["pkg/a.txt"][..], &["pkg/dist", "pkg/a.txt"][..]] {
            let fixture = linked_fixture("escaping-parent", outputs);
            let outside = fixture.cleanup.0.join("outside");

            put(&fixture.cleanup.0, "outside/keep", "kept");
            std::os::unix::fs::symlink(&outside, fixture.workspace.join("pkg")).unwrap();

            assert_refused(&fixture);
            assert_eq!(names(&outside), ["keep"]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_refusal_of_an_entry_is_known_without_restoring_it() {
        let fixture = linked_fixture("refusal-known", &["pkg/dist"]);

        assert_eq!(restore_refusal(&fixture.workspace, &fixture.entry), None);

        let outside = fixture.cleanup.0.join("outside");

        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, fixture.workspace.join("pkg")).unwrap();

        let before = scratch_tree(&fixture);
        let reason = restore_refusal(&fixture.workspace, &fixture.entry).expect("refused");

        assert!(
            reason.starts_with("pkg/dist is reached through pkg, which leads outside the workspace to "),
            "{reason}"
        );
        // The same text the restore gives, and nothing was written to know it.
        assert_eq!(restore(&fixture.workspace, &fixture.entry).unwrap_err().reason(), reason);
        assert_eq!(scratch_tree(&fixture), before);

        // No archive, nothing to restore: nothing to refuse.
        fs::remove_file(fixture.entry.join(ARCHIVE_FILE)).unwrap();
        assert_eq!(restore_refusal(&fixture.workspace, &fixture.entry), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_nested_parent_link_that_leaves_the_workspace_is_refused() {
        let fixture = fixture("escaping-nested");

        put(&fixture.workspace, "a/mid/deeper/dist/f", "new");
        store(&fixture.workspace, &fixture.entry, &["a/mid/deeper/dist"]).unwrap();
        fs::remove_dir_all(fixture.workspace.join("a/mid")).unwrap();

        // The link is in the middle of the path: `a/mid -> outside`, and the output is `a/mid/deeper/dist`.
        let outside = fixture.cleanup.0.join("outside");

        fs::create_dir_all(outside.join("deeper")).unwrap();
        std::os::unix::fs::symlink(&outside, fixture.workspace.join("a/mid")).unwrap();

        assert_refused(&fixture);
        assert_eq!(names(&outside), ["deeper"]);
        assert!(names(&outside.join("deeper")).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_relative_parent_link_with_dot_dot_that_escapes_is_refused() {
        let fixture = linked_fixture("escaping-relative", &["pkg/dist"]);
        let outside = fixture.cleanup.0.join("outside");

        fs::create_dir_all(&outside).unwrap();
        // `ws/pkg -> ../outside`: relative, and it climbs out of the workspace.
        std::os::unix::fs::symlink("../outside", fixture.workspace.join("pkg")).unwrap();

        assert_refused(&fixture);
        assert!(names(&outside).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_relative_parent_link_with_dot_dot_that_stays_inside_still_receives_the_restore() {
        let fixture = linked_fixture("relative-inside", &["pkg/dist"]);

        fs::create_dir_all(fixture.workspace.join("other/target")).unwrap();
        // `ws/pkg -> other/../other/target`: a `..` in a relative link that stays inside the workspace.
        std::os::unix::fs::symlink("other/../other/target", fixture.workspace.join("pkg")).unwrap();

        restore(&fixture.workspace, &fixture.entry).unwrap();

        assert_eq!(fs::read_to_string(fixture.workspace.join("other/target/dist/f")).unwrap(), "new");
        assert_no_leftovers(&fixture.cleanup.0);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_sibling_inside_the_workspace_still_receives_the_restore() {
        let fixture = linked_fixture("sibling", &["pkg/dist", "pkg/a.txt"]);
        let sibling = fixture.workspace.join("sibling");

        fs::create_dir_all(&sibling).unwrap();
        std::os::unix::fs::symlink(&sibling, fixture.workspace.join("pkg")).unwrap();

        restore(&fixture.workspace, &fixture.entry).unwrap();

        assert_eq!(fs::read_to_string(sibling.join("dist/f")).unwrap(), "new");
        assert_eq!(fs::read_to_string(sibling.join("a.txt")).unwrap(), "file");
        assert_no_leftovers(&fixture.cleanup.0);
    }

    #[cfg(unix)]
    #[test]
    fn a_dangling_parent_link_is_refused_and_changes_nothing() {
        let fixture = linked_fixture("dangling-parent", &["pkg/dist"]);

        std::os::unix::fs::symlink(fixture.cleanup.0.join("missing"), fixture.workspace.join("pkg")).unwrap();

        assert_refused(&fixture);
        assert!(!fixture.cleanup.0.join("missing").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_parent_link_loop_is_refused_and_changes_nothing() {
        let fixture = linked_fixture("loop-parent", &["pkg/dist"]);

        std::os::unix::fs::symlink(fixture.workspace.join("pkg"), fixture.workspace.join("pkg")).unwrap();

        assert_refused(&fixture);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_at_the_output_itself_is_swapped_and_a_parent_link_inside_the_workspace_is_followed() {
        let fixture = linked_fixture("link-at-output", &["pkg/dist"]);
        let real = fixture.workspace.join("real");
        let elsewhere = fixture.cleanup.0.join("elsewhere");

        fs::create_dir_all(real.join("sub")).unwrap();
        fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&real, fixture.workspace.join("pkg")).unwrap();
        // The output is a link out of the workspace: it is replaced, never followed.
        std::os::unix::fs::symlink(&elsewhere, real.join("dist")).unwrap();

        restore(&fixture.workspace, &fixture.entry).unwrap();

        assert_eq!(fs::read_to_string(real.join("dist/f")).unwrap(), "new");
        assert!(!fs::symlink_metadata(real.join("dist")).unwrap().is_symlink());
        assert!(names(&elsewhere).is_empty());
        assert_no_leftovers(&fixture.cleanup.0);
    }

    #[cfg(unix)]
    #[test]
    fn a_workspace_reached_through_a_link_still_receives_the_restore() {
        let fixture = linked_fixture("linked-root", &["pkg/dist"]);
        let through = fixture.cleanup.0.join("through");

        std::os::unix::fs::symlink(&fixture.workspace, &through).unwrap();
        put(&fixture.workspace, "pkg/keep", "x");
        fs::remove_dir_all(fixture.workspace.join("pkg")).unwrap();

        restore(&through, &fixture.entry).unwrap();

        assert_eq!(fs::read_to_string(fixture.workspace.join("pkg/dist/f")).unwrap(), "new");
        assert_no_leftovers(&fixture.cleanup.0);
    }

    #[cfg(unix)]
    #[test]
    fn a_refused_output_stops_the_whole_restore_before_the_first_change() {
        // `pkg/dist` sorts after `a/dist`: the first output is fine, the second escapes.
        let fixture = fixture("refuse-all");

        put(&fixture.workspace, "a/dist/f", "a-new");
        put(&fixture.workspace, "pkg/dist/f", "new");
        store(&fixture.workspace, &fixture.entry, &["a/dist", "pkg/dist"]).unwrap();
        fs::remove_dir_all(fixture.workspace.join("a")).unwrap();
        fs::remove_dir_all(fixture.workspace.join("pkg")).unwrap();

        let outside = fixture.cleanup.0.join("outside");

        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, fixture.workspace.join("pkg")).unwrap();

        assert_refused(&fixture);
        // Not even the parent of the first output was created.
        assert!(!fixture.workspace.join("a").exists());
        assert!(names(&outside).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn an_existing_old_tree_survives_a_refused_restore() {
        let fixture = linked_fixture("refuse-keeps-old", &["safe/dist", "pkg/dist"]);

        std::os::unix::fs::symlink(fixture.cleanup.0.join("outside"), fixture.workspace.join("pkg")).unwrap();
        fs::create_dir_all(fixture.cleanup.0.join("outside")).unwrap();

        assert_refused(&fixture);
        assert_eq!(fs::read_to_string(fixture.workspace.join("safe/dist/g")).unwrap(), "safe-old");
    }

    /// Windows: a directory symlink needs a privilege a runner may lack, and a junction does not. A target that
    /// cannot be linked skips the case rather than failing it.
    #[cfg(windows)]
    #[test]
    fn a_junction_or_symlink_parent_that_leaves_the_workspace_is_refused() {
        let Fixture { workspace, entry, cleanup } = fixture("windows-link");

        put(&workspace, "pkg/dist/f", "new");
        store(&workspace, &entry, &["pkg/dist"]).unwrap();
        fs::remove_dir_all(workspace.join("pkg")).unwrap();

        let outside = cleanup.0.join("outside");

        fs::create_dir_all(&outside).unwrap();

        let junction = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(workspace.join("pkg"))
            .arg(&outside)
            .output()
            .unwrap();

        if !junction.status.success() && std::os::windows::fs::symlink_dir(&outside, workspace.join("pkg")).is_err() {
            eprintln!("skipped: neither a junction nor a directory symlink could be made here");
            return;
        }

        let error = restore(&workspace, &entry).unwrap_err();

        assert!(!error.is_busy(), "{error}");
        assert_eq!(error.stage(), RestoreStage::Workspace, "{error}");
        assert!(names(&outside).is_empty());
        assert_no_leftovers(&cleanup.0);
    }

    /// A literal directory output is swapped whole, so what the archive does not hold is deleted. The archive holds
    /// every file, empty marker files included, and every directory with nothing in it.
    #[test]
    fn a_literal_directory_swap_keeps_the_empty_marker_files_and_removes_what_the_archive_does_not_hold() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("literal-directory");

        put(&workspace, "dist/a.js", "a");
        put(&workspace, "dist/.nojekyll", "");
        put(&workspace, "dist/.gitkeep", "");
        fs::create_dir_all(workspace.join("dist/cache")).unwrap();
        store(&workspace, &entry, &["dist"]).unwrap();

        let stored = tree(&workspace);

        // A clean checkout has the marker files (they are tracked) and a file the build did not make.
        put(&workspace, "dist/a.js", "stale");
        put(&workspace, "dist/other.txt", "kept by the user");
        fs::remove_file(workspace.join("dist/.gitkeep")).unwrap();
        fs::remove_dir(workspace.join("dist/cache")).unwrap();

        restore(&workspace, &entry).unwrap();

        assert_eq!(tree(&workspace), stored);
        assert_eq!(stored, ["dist/", "dist/.gitkeep 644 0", "dist/.nojekyll 644 0", "dist/a.js 644 1", "dist/cache/"]);
    }

    /// What the archive cannot hold, a symlink, is still removed by the swap of the directory it is in.
    #[cfg(unix)]
    #[test]
    fn a_literal_directory_swap_still_deletes_a_symlink_the_archive_does_not_hold() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("literal-directory-link");

        put(&workspace, "dist/a.js", "a");
        put(&workspace, "dist/.nojekyll", "");
        store(&workspace, &entry, &["dist"]).unwrap();

        std::os::unix::fs::symlink("a.js", workspace.join("dist/link")).unwrap();
        fs::create_dir_all(workspace.join("dist/only-a-link")).unwrap();
        std::os::unix::fs::symlink("../a.js", workspace.join("dist/only-a-link/link")).unwrap();

        restore(&workspace, &entry).unwrap();

        assert_eq!(tree(&workspace), ["dist/", "dist/.nojekyll 644 0", "dist/a.js 644 1"]);
    }

    /// An entry written before empty files and directories were restored (no directory member; the empty file is a
    /// 0-byte member, as it always was) restores as it did, plus the empty files it holds. A restore of an entry
    /// that holds only an empty file used to fail and now restores it.
    #[test]
    fn an_entry_without_directory_members_restores_as_it_did_and_now_with_its_empty_files() {
        let Fixture { workspace, entry, cleanup: _cleanup } = fixture("old-entry");

        write_raw_archive(&entry, &[("dist/a.js", b"a"), ("dist/.nojekyll", b""), ("lone", b"")]);
        write_manifest(&entry, r#"["dist","lone"]"#);
        put(&workspace, "dist/stale", "x");
        restore(&workspace, &entry).unwrap();

        assert_eq!(tree(&workspace), ["dist/", "dist/.nojekyll 644 0", "dist/a.js 644 1", "lone 644 0"]);
    }
}
