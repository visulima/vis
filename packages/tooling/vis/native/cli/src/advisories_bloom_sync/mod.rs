//! `vis advisories bloom sync --format json --cache-dir <dir> [--force] [--source <url>]`: the native path.
//!
//! The Node command (`src/commands/advisories/bloom-sync.ts`, with `syncOsvBloom` in `src/security/osv-bloom.ts`)
//! fetches `manifest.json` and, when the set digest moved, `filter.bin` from the osv-bloom mirror, verifies the filter
//! against the manifest and writes `filter.bin`, `manifest.json` and `state.json` into the cache directory. It then
//! prints one JSON document on stdout and one progress row on stderr, and exits 1 when anything failed. This module
//! does the same, byte for byte, in the context [`context_is_native`] accepts.
//!
//! What is Node's, decided before anything is written (the requests are plain `GET`s, so a hand-over after one repeats
//! a read and nothing else):
//!
//! - every other shape of the command line: the table output (it draws a live progress UI even into a pipe), no
//!   `--cache-dir` (the lookup creates directories), a flag this does not read;
//! - a `--source` this crate does not read as the URL parser does (see [`source`]); the allowlist is the built-in one
//!   because a `vis.config` of any kind is a reason to hand over;
//! - a locale, `TERM` or colour setting that changes what the row prints, a proxy, a CA file or a Node option;
//! - a cache directory that cannot be made or written, or a cache file that is a directory;
//! - an answer this does not read as `fetch` does: a redirect, an unreadable or oversized body, a manifest that is
//!   not JSON (Node words that error with its parser's own text), a manifest count `toLocaleString` formats in a way this does not reproduce, a state
//!   file this cannot parse as JavaScript does, a header value `fetch` would refuse;
//! - a write that fails.
//!
//! A refused status, a connection that cannot be made and every check of the manifest and the filter end the way Node's
//! do: nothing is written and the JSON carries the error. The `fetchedAtIso` of `state.json` and the durations are the
//! clock's; the parity suites mask them.

mod source;

#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;
use sha2::{Digest, Sha256};

use self::source::{classify, Source, DEFAULT_SOURCE};
use crate::advisories::{object, MANIFEST_ORDER};
use crate::cache::flags;
use crate::http::node_fetch::{fetch_config, network_environment_is_plain, url_is_plain};
use crate::http::{HttpClient, HttpConfig, HttpError, Response};
use crate::js::{iso_now, js_number, json_string, pretty_document, random_uuid};
use crate::node_context::{debug_output_is_default, native_context};
use crate::output::Output;

/// `FETCH_TIMEOUT_MS`.
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);

/// The label of the progress row.
const LABEL: &str = "Sync osv-bloom prefilter";

struct Request {
    cache_dir: String,
    force: bool,
    source: Option<String>,
}

/// The request, or `None` for a shape that is Node's. `args` is the full argv, so the first three words are
/// `advisories bloom sync`.
fn parse(args: &[String]) -> Option<Request> {
    if args.len() < 3 || args[..3] != ["advisories", "bloom", "sync"] {
        return None;
    }

    let (mut cache_dir, mut format, mut source, mut force) = (None, None, None, false);
    let mut tokens = args.iter().skip(3);

    while let Some(token) = tokens.next() {
        let (name, inline) = flags::split(token);

        match name {
            "--cache-dir" => flags::take_value(&mut cache_dir, inline, &mut tokens)?,
            "--format" => flags::take_value(&mut format, inline, &mut tokens)?,
            "--source" => flags::take_value(&mut source, inline, &mut tokens)?,
            // A boolean flag with a value (`--force=false`, `--force no`) is read another way.
            "--force" if inline.is_none() && !force => force = true,
            _ => return None,
        }
    }

    let cache_dir = cache_dir?;

    // A lossy argv conversion turns invalid UTF-8 into U+FFFD, which Node would see as the raw bytes. A `..` part is
    // resolved by the kernel through a symbolic link where `path.join` has dropped it, so the files would go elsewhere.
    if format != Some("json")
        || Path::new(cache_dir).components().any(|part| part == Component::ParentDir)
        || cache_dir.contains('\u{FFFD}')
        || source.is_some_and(|text| text.contains('\u{FFFD}'))
    {
        return None;
    }

    Some(Request { cache_dir: cache_dir.to_owned(), force, source: source.map(str::to_owned) })
}

/// Whether the locale variables leave `toLocaleString` the American grouping of digits the row is written with. The runtime's locale data reads
/// `LC_ALL`, `LC_MESSAGES` and `LANG`; the POSIX locale and `en_US` format a count as `1,234`.
fn locale_is_plain() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().all(|name| match std::env::var_os(name) {
        None => true,
        Some(value) => matches!(
            value.to_str(),
            Some("" | "C" | "POSIX" | "C.UTF-8" | "C.utf8" | "en_US" | "en_US.UTF-8" | "en_US.utf8")
        ),
    })
}

/// Why this run is Node's whatever the arguments say, or `None`: a unix CI run off a terminal at the root of a pnpm
/// workspace without a config, with default output, no colour, the glyphs of a Unicode terminal, a plain locale and a
/// plain network environment.
fn context_decline(args: &[String]) -> Option<&'static str> {
    [
        (!native_context(), "not a CI run at the root of a pnpm workspace with a quiet stderr and no config"),
        (!debug_output_is_default(), "DEBUG or a CEREBRO_* variable is set"),
        (crate::term::piped_stdout_colour_level(args) != Some(0), "the colour of the progress row is not provably off"),
        (std::env::var_os("TERM").is_some_and(|term| term == "linux"), "the row prints the glyphs of a Linux console"),
        (!locale_is_plain(), "a locale that may group digits another way"),
        (!network_environment_is_plain(), "a proxy, a CA file or a Node option is set"),
    ]
    .into_iter()
    .find_map(|(declined, reason)| declined.then_some(reason))
}

/// How a run ends.
enum Stop {
    /// Node's: the reason.
    Handover(&'static str),
    /// The error Node reports: it ends up in the JSON and the row, and the exit status is 1.
    Failed(String),
}

type Step<T> = Result<T, Stop>;

/// What a request of the run is sent through (tests use a stub that maps the mirror's URLs to a local server).
trait Fetch {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Response, HttpError>;
}

impl Fetch for HttpClient {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Response, HttpError> {
        HttpClient::get(self, url, headers)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Manifest {
    numbers: Vec<(&'static str, f64)>,
    strings: Vec<(&'static str, String)>,
}

impl Manifest {
    fn number(&self, key: &str) -> f64 {
        self.numbers.iter().find(|(name, _)| *name == key).map_or(0.0, |(_, value)| *value)
    }

    fn string(&self, key: &str) -> &str {
        self.strings.iter().find(|(name, _)| *name == key).map_or("", |(_, value)| value.as_str())
    }

    /// The object `parseManifest` returns, as `JSON.stringify` prints it one level down.
    fn json(&self) -> String {
        let pairs: Vec<(&str, String)> = MANIFEST_ORDER
            .iter()
            .map(|key| match self.strings.iter().find(|(name, _)| name == key) {
                Some((_, text)) => (*key, json_string(text)),
                None => (*key, js_number(self.number(key))),
            })
            .collect();

        object(&pairs)
    }
}

/// The numbers of the manifest, in the order `parseManifest` reads them (the order its errors come in), with the
/// upstream name of each; the strings in the same way. `format_version` is read first and checked on its own.
const NUMBER_FIELDS: [(&str, &str); 8] = [
    ("advisoryCount", "advisory_count"),
    ("bloomByteLen", "bloom_byte_len"),
    ("bloomKHashes", "bloom_k_hashes"),
    ("bloomMBits", "bloom_m_bits"),
    ("builtAtUnix", "built_at_unix"),
    ("entryCount", "entry_count"),
    ("targetFpr", "target_fpr"),
    ("formatVersion", "format_version"),
];
const STRING_FIELDS: [(&str, &str); 4] = [
    ("builtAtRfc3339", "built_at_rfc3339"),
    ("filterSha256", "filter_sha256"),
    ("setDigestSha256", "set_digest_sha256"),
    ("sourceUrl", "source_url"),
];
/// The order of the object literal in `parseManifest`, which decides which missing field is reported first.
const READ_ORDER: [&str; 11] = [
    "advisory_count",
    "bloom_byte_len",
    "bloom_k_hashes",
    "bloom_m_bits",
    "built_at_rfc3339",
    "built_at_unix",
    "entry_count",
    "filter_sha256",
    "set_digest_sha256",
    "source_url",
    "target_fpr",
];

/// `parseManifest` of the text the mirror sent. `Failed` carries the message of `OsvBloomManifestError`; a text that is
/// not JSON, or is `null`, fails in the words of Node's JSON parser, which are Node's.
fn parse_manifest(raw: &str) -> Step<Manifest> {
    let value: Value = serde_json::from_str(raw)
        .map_err(|_| Stop::Handover("the manifest is not JSON this parser reads as Node's does"))?;

    if value.is_null() {
        return Err(Stop::Handover("a null manifest fails with a TypeError of Node's"));
    }

    let field = |name: &str| value.as_object().and_then(|map| map.get(name));
    let number = |name: &str| -> Step<f64> {
        field(name)
            .and_then(Value::as_f64)
            .ok_or_else(|| Stop::Failed(format!("osv-bloom manifest invalid: field '{name}' missing or non-numeric")))
    };
    let string = |name: &str| -> Step<String> {
        field(name)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| Stop::Failed(format!("osv-bloom manifest invalid: field '{name}' missing or empty")))
    };

    let format_version = number("format_version")?;

    if format_version != 1.0 {
        return Err(Stop::Failed(format!(
            "osv-bloom manifest invalid: unsupported format_version {} (this build expects v1)",
            js_number(format_version)
        )));
    }

    let mut numbers = Vec::new();
    let mut strings = Vec::new();

    for upstream in READ_ORDER {
        if let Some((key, _)) = NUMBER_FIELDS.iter().find(|(_, name)| *name == upstream) {
            numbers.push((*key, number(upstream)?));
        } else if let Some((key, _)) = STRING_FIELDS.iter().find(|(_, name)| *name == upstream) {
            strings.push((*key, string(upstream)?));
        }
    }

    numbers.push(("formatVersion", format_version));

    Ok(Manifest { numbers, strings })
}

/// `state.json`: the digest of the last sync, when it ran, and the `ETag` of the filter.
struct State {
    digest: String,
    etag: Option<String>,
}

/// `readState`: a file that is missing, unreadable or not the right shape is no state. A text that JavaScript might read
/// where `serde_json` does not (a lone surrogate escape) and bytes that are not UTF-8 are Node's.
fn read_state(path: &Path) -> Step<Option<State>> {
    let Ok(bytes) = fs::read(path) else {
        return Ok(None);
    };
    let text = String::from_utf8(bytes).map_err(|_| Stop::Handover("state.json is not UTF-8"))?;

    // `JSON.parse` reads some texts `serde_json` refuses (a number past the range of a double, nesting past 128 levels, a
    // lone surrogate escape), so only a text that cannot begin a JSON value at all is certainly no state.
    let value: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(_)
            if text.trim().is_empty()
                || !text.trim_start().starts_with(|first: char| {
                    matches!(first, '{' | '[' | '"' | '-' | '0'..='9' | 't' | 'f' | 'n')
                }) =>
        {
            return Ok(None);
        }
        Err(_) => return Err(Stop::Handover("state.json is a text JavaScript may read where this parser does not")),
    };

    let Value::Object(map) = value else {
        return Ok(None);
    };

    Ok(match (map.get("setDigestSha256").and_then(Value::as_str), map.get("fetchedAtIso").and_then(Value::as_str)) {
        (Some(digest), Some(_)) => Some(State {
            digest: digest.to_owned(),
            etag: map.get("filterEtag").and_then(Value::as_str).map(str::to_owned),
        }),
        _ => None,
    })
}

/// What a finished sync reports.
struct Done {
    bytes_on_disk: u64,
    manifest: Manifest,
    up_to_date: bool,
    duration_ms: u64,
}

fn network_error(url: &str, status: &str) -> Stop {
    Stop::Failed(format!(
        "osv-bloom fetch failed for {url}: {status}. Check connectivity, proxy env vars, or --source."
    ))
}

/// Whether a failure to connect is one `fetch` raises while it is still waiting for the headers (`TypeError: fetch failed`),
/// not one that cuts a body short (`terminated`): the connection was refused or cannot be reached. The client reports a
/// reset or a cut body the same way, so any other text is Node's.
fn connection_never_opened(detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();

    ["refused", "connection failed", "unreachable", "no route to host"].iter().any(|text| detail.contains(text))
}

/// `safeFetch` and the status check after it: the error of a request that did not give a 2xx answer, or a hand-over for
/// one that `fetch` would have answered another way. A connection that is refused and a host that does not resolve are
/// `TypeError: fetch failed` there. A failed handshake is Node's: the two verifiers may disagree about a certificate.
fn refused(url: &str, error: HttpError) -> Stop {
    match error {
        HttpError::Status { code, .. } => network_error(url, &code.to_string()),
        HttpError::Dns { .. } => network_error(url, "fetch failed"),
        HttpError::Connect(detail) if connection_never_opened(&detail) => network_error(url, "fetch failed"),
        HttpError::Redirect(_) => Stop::Handover("the mirror redirects, and `fetch` follows redirects its own way"),
        HttpError::Tls(_) => Stop::Handover("a certificate the two verifiers may judge differently"),
        _ => Stop::Handover("a failure that `fetch` words in a way this does not reproduce (timeout, body, size)"),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A file written next to its target, waiting to be renamed over it.
struct Staged {
    target: PathBuf,
    temporary: PathBuf,
}

/// The first half of `atomicWrite`: the bytes in a temporary sibling named as Node names it. A failure removes the file
/// and is Node's, with nothing changed.
fn stage(target: &Path, bytes: &[u8]) -> Step<Staged> {
    let uuid = random_uuid().ok_or(Stop::Handover("no random bytes for the temporary name"))?;
    let mut name = target.as_os_str().to_owned();

    name.push(format!(".{}.{uuid}.tmp", std::process::id()));

    let temporary = PathBuf::from(name);

    if fs::write(&temporary, bytes).is_err() {
        let _ = fs::remove_file(&temporary);

        return Err(Stop::Handover("a write into the cache failed"));
    }

    Ok(Staged { target: target.to_owned(), temporary })
}

fn discard(staged: &[Staged]) {
    for file in staged {
        let _ = fs::remove_file(&file.temporary);
    }
}

/// The code and text libuv gives an error of `rename`, for the ones a cache directory meets.
#[cfg(unix)]
fn rename_error(error: &std::io::Error) -> String {
    let (code, text) = match error.raw_os_error() {
        Some(libc::EPERM) => ("EPERM", "operation not permitted"),
        Some(libc::EACCES) => ("EACCES", "permission denied"),
        Some(libc::EROFS) => ("EROFS", "read-only file system"),
        Some(libc::ENOSPC) => ("ENOSPC", "no space left on device"),
        Some(libc::EDQUOT) => ("EDQUOT", "disk quota exceeded"),
        Some(libc::EIO) => ("EIO", "i/o error"),
        Some(libc::EBUSY) => ("EBUSY", "resource busy or locked"),
        Some(libc::EISDIR) => ("EISDIR", "illegal operation on a directory"),
        Some(libc::ENOTDIR) => ("ENOTDIR", "not a directory"),
        Some(libc::ENOENT) => ("ENOENT", "no such file or directory"),
        Some(libc::EXDEV) => ("EXDEV", "cross-device link not permitted"),
        Some(libc::ENOTEMPTY) => ("ENOTEMPTY", "directory not empty"),
        _ => return error.to_string(),
    };

    format!("{code}: {text}")
}

/// The second half of `atomicWrite` for each file in turn. A rename that fails before any file is in place changes
/// nothing, so it is Node's; one that fails after a file was renamed is the error Node reports at that point (the files
/// before it stay, as they do there), and the files after it are not written.
fn commit(staged: &[Staged]) -> Step<()> {
    for (index, file) in staged.iter().enumerate() {
        let Err(error) = fs::rename(&file.temporary, &file.target) else {
            continue;
        };

        discard(&staged[index..]);

        if index == 0 {
            return Err(Stop::Handover("a write into the cache failed"));
        }

        return Err(Stop::Failed(format!(
            "{}, rename '{}' -> '{}'",
            rename_error(&error),
            file.temporary.display(),
            file.target.display()
        )));
    }

    Ok(())
}

/// The manifest and `state.json` of `persistManifestAndState`, staged.
fn stage_manifest_and_state(dir: &Path, manifest_raw: &str, digest: &str, etag: Option<&str>) -> Step<Vec<Staged>> {
    let mut fields = vec![("fetchedAtIso", json_string(&iso_now()))];

    if let Some(etag) = etag {
        fields.push(("filterEtag", json_string(etag)));
    }

    fields.push(("setDigestSha256", json_string(digest)));

    let manifest = stage(&dir.join("manifest.json"), manifest_raw.as_bytes())?;

    match stage(&dir.join("state.json"), pretty_document(&fields).as_bytes()) {
        Ok(state) => Ok(vec![manifest, state]),
        Err(stop) => {
            discard(&[manifest]);

            Err(stop)
        }
    }
}

/// The value of the `ETag` header as `Headers.get` joins them, or a hand-over for bytes `fetch` would treat differently.
fn response_etag(response: &Response) -> Step<Option<String>> {
    let values = response.header_values("etag");

    if values.is_empty() {
        return Ok(None);
    }

    let mut parts = Vec::new();

    for value in values {
        if !value.iter().all(|byte| (0x20..=0x7e).contains(byte)) {
            return Err(Stop::Handover("an ETag header with bytes outside printable ASCII"));
        }

        parts.push(String::from_utf8_lossy(value).trim().to_owned());
    }

    Ok(Some(parts.join(", ")))
}

/// Whether `value` goes out as a request header the way it was read from `state.json`: printable ASCII, no padding.
fn header_value_is_plain(value: &str) -> bool {
    !value.is_empty() && value.trim() == value && value.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
}

/// A cache file that is a directory is a failure only Node words.
fn check_cache_file(path: &Path) -> Step<()> {
    match fs::metadata(path) {
        Ok(metadata) if !metadata.is_file() => Err(Stop::Handover("a cache file is not a regular file")),
        Ok(_) | Err(_) => Ok(()),
    }
}

/// `syncOsvBloom` after the source is validated. `base` ends in `/`.
fn sync(dir: &Path, base: &str, force: bool, fetch: &dyn Fetch, started: Instant) -> Step<Done> {
    let manifest_url = format!("{base}manifest.json");
    let filter_url = format!("{base}filter.bin");
    let filter_path = dir.join("filter.bin");

    for name in ["filter.bin", "manifest.json", "state.json"] {
        check_cache_file(&dir.join(name))?;
    }

    if !url_is_plain(&manifest_url) || !url_is_plain(&filter_url) {
        return Err(Stop::Handover("a URL `fetch` and this client may read differently"));
    }

    let stored = read_state(&dir.join("state.json"))?;
    let if_none_match = match stored.as_ref().and_then(|state| state.etag.as_deref()).filter(|_| !force) {
        Some(etag) if !header_value_is_plain(etag) => {
            return Err(Stop::Handover("an ETag `fetch` would refuse as a header"))
        }
        other => other,
    };

    let response = fetch.get(&manifest_url, &[]).map_err(|error| refused(&manifest_url, error))?;

    // `fetch` reads a 204 or 205 as an empty text whatever came with it, and decodes every content coding; this client only
    // the one it asked for, and drops the header once it has.
    if matches!(response.status, 204 | 205) || !response.header_values("content-encoding").is_empty() {
        return Err(Stop::Handover(
            "a manifest answer `fetch` reads another way (no body, or a coding left undecoded)",
        ));
    }

    let manifest_raw = String::from_utf8(response.body).map_err(|_| Stop::Handover("a manifest that is not UTF-8"))?;

    if manifest_raw.starts_with('\u{FEFF}') {
        return Err(Stop::Handover("a manifest with a byte order mark, which `text()` drops"));
    }

    let manifest = parse_manifest(&manifest_raw)?;
    let digest = manifest.string("setDigestSha256").to_owned();
    let elapsed = || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let on_disk = || {
        fs::metadata(&filter_path)
            .map(|metadata| metadata.len())
            .map_err(|_| Stop::Handover("the filter cannot be measured"))
    };

    if !force && stored.as_ref().is_some_and(|state| state.digest == digest) && filter_path.exists() {
        return Ok(Done { bytes_on_disk: on_disk()?, manifest, up_to_date: true, duration_ms: elapsed() });
    }

    // The row of a sync that downloads prints the count; whether it can be written is decided before anything is.
    if locale_count(manifest.number("entryCount")).is_none() {
        return Err(Stop::Handover("an entry count `toLocaleString` formats in a way this does not reproduce"));
    }

    let headers: Vec<(&str, &str)> = if_none_match.map(|etag| ("if-none-match", etag)).into_iter().collect();

    match fetch.get(&filter_url, &headers) {
        Err(HttpError::Status { code: 304, .. }) if stored.is_some() && filter_path.exists() => {
            // The filter is current: only the manifest and the time of the check are new.
            let bytes_on_disk = on_disk()?;
            let staged = stage_manifest_and_state(
                dir,
                &manifest_raw,
                &digest,
                stored.as_ref().and_then(|state| state.etag.as_deref()),
            )?;

            commit(&staged)?;

            Ok(Done { bytes_on_disk, manifest, up_to_date: true, duration_ms: elapsed() })
        }
        Err(error) => Err(refused(&filter_url, error)),
        // `fetch` gives a 204 or 205 no body, which the check after the status takes for a failure.
        Ok(response) if matches!(response.status, 204 | 205) => {
            Err(network_error(&filter_url, &response.status.to_string()))
        }
        Ok(response) if !response.header_values("content-encoding").is_empty() => {
            Err(Stop::Handover("a filter answer in a content coding this client left undecoded"))
        }
        Ok(response) => {
            let bytes = &response.body;
            let actual = sha256_hex(bytes);
            let expected = manifest.string("filterSha256");

            if actual != expected {
                return Err(Stop::Failed(format!(
                    "osv-bloom filter.bin sha256 mismatch (expected {expected}, got {actual}). Refusing to install a corrupted filter."
                )));
            }

            let length = bytes.len() as f64;

            if length != manifest.number("bloomByteLen") {
                return Err(Stop::Failed(format!(
                    "osv-bloom manifest invalid: filter.bin length {} does not match manifest.bloom_byte_len {}",
                    bytes.len(),
                    js_number(manifest.number("bloomByteLen"))
                )));
            }

            let etag = response_etag(&response)?;

            // Every file is written next to its target before the first is renamed into place: a failure to write is Node's
            // with nothing changed, and only a rename can fail once a file is in place.
            let mut staged = vec![stage(&filter_path, bytes)?];

            match stage_manifest_and_state(dir, &manifest_raw, &digest, etag.as_deref()) {
                Ok(rest) => staged.extend(rest),
                Err(stop) => {
                    discard(&staged);

                    return Err(stop);
                }
            }

            commit(&staged)?;

            Ok(Done { bytes_on_disk: bytes.len() as u64, manifest, up_to_date: false, duration_ms: elapsed() })
        }
    }
}

/// `formatDuration`, for whole milliseconds.
fn format_duration(ms: u64) -> String {
    if ms < 1000 {
        return format!("{ms}ms");
    }

    // `toFixed(1)` rounds an exact tie (1.25) up where the formatter rounds it to even; any other value is decided by
    // the double, which the formatter reads exactly.
    if ms % 500 == 250 {
        let tenths = (ms + 50) / 100;

        return format!("{}.{}s", tenths / 10, tenths % 10);
    }

    format!("{:.1}s", ms as f64 / 1000.0)
}

/// `formatBytes`: `toFixed(1)` of an exact binary fraction, which is rounded half up.
fn format_bytes(bytes: u64) -> String {
    let scaled = |unit: u64| {
        let tenths = (u128::from(bytes) * 10 + u128::from(unit) / 2) / u128::from(unit);

        format!("{}.{}", tenths / 10, tenths % 10)
    };

    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{} KB", scaled(1024))
    } else {
        format!("{} MB", scaled(1024 * 1024))
    }
}

/// `Number.prototype.toLocaleString()` in an American locale for a count it writes without a fraction or an exponent:
/// a whole number from 0 up to 2^53 - 1. `None` for any other number.
fn locale_count(value: f64) -> Option<String> {
    if !(value.is_finite() && value.fract() == 0.0 && (0.0..9_007_199_254_740_992.0).contains(&value))
        || (value == 0.0 && value.is_sign_negative())
    {
        return None;
    }

    let digits = format!("{}", value as u64);
    let mut grouped = String::new();

    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push(',');
        }

        grouped.push(digit);
    }

    Some(grouped)
}

/// The output of a run that ended without a hand-over.
fn render(source: &str, cache_dir: &str, outcome: Result<Done, String>) -> Step<Output> {
    let (glyph, summary, fields, code) = match outcome {
        Ok(done) => {
            let summary = if done.up_to_date {
                format!("up to date \u{b7} {}", format_duration(done.duration_ms))
            } else {
                let entries = locale_count(done.manifest.number("entryCount")).ok_or(Stop::Handover(
                    "an entry count `toLocaleString` formats in a way this does not reproduce",
                ))?;

                format!(
                    "{entries} entries \u{b7} {} \u{b7} {}",
                    format_bytes(done.bytes_on_disk),
                    format_duration(done.duration_ms)
                )
            };
            let fields = vec![
                ("bytesOnDisk", done.bytes_on_disk.to_string()),
                ("cacheDir", json_string(cache_dir)),
                ("durationMs", done.duration_ms.to_string()),
                ("error", "null".to_owned()),
                ("manifest", done.manifest.json()),
                ("source", json_string(source)),
                ("upToDate", done.up_to_date.to_string()),
            ];

            ("\u{2713}", summary, fields, 0)
        }
        Err(message) => {
            let fields = vec![
                ("bytesOnDisk", "0".to_owned()),
                ("cacheDir", "null".to_owned()),
                ("durationMs", "0".to_owned()),
                ("error", json_string(&message)),
                ("manifest", "null".to_owned()),
                ("source", json_string(source)),
                ("upToDate", "false".to_owned()),
            ];

            ("\u{2717}", message, fields, 1)
        }
    };

    Ok(Output {
        stdout: pretty_document(&fields),
        stderr: format!("  {glyph} {LABEL} \u{2014} {summary}\n"),
        exit_code: code,
    })
}

/// Whether `dir` can be written into and entered by this process.
#[cfg(unix)]
fn writable(dir: &Path) -> bool {
    let Ok(text) = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()) else {
        return false;
    };

    // SAFETY: `text` is a NUL-terminated string that lives for the whole call.
    unsafe { libc::access(text.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}

/// The whole run for an already parsed request: the output, or the reason it is Node's.
fn execute(request: &Request, fetch: &dyn Fetch) -> Step<Output> {
    let started = Instant::now();
    let source_text = request.source.as_deref().unwrap_or(DEFAULT_SOURCE);
    let classified =
        classify(source_text).ok_or(Stop::Handover("a --source this crate does not read as the URL parser does"))?;
    // `path.join` drops the `.` and empty parts of the directory the files are named under (and `parse` refuses a `..`).
    let normal: PathBuf =
        Path::new(&request.cache_dir).components().filter(|part| !matches!(part, Component::CurDir)).collect();
    let dir = normal.as_path();

    // `syncOsvBloom` makes the directory before it looks at the source, so a refused source leaves it behind.
    fs::create_dir_all(dir).map_err(|_| Stop::Handover("the cache directory cannot be made"))?;

    let outcome = match classified {
        Source::Rejected(message) => Err(message),
        Source::Allowed(base) => {
            if !writable(dir) {
                return Err(Stop::Handover("the cache directory is not writable"));
            }

            match sync(dir, &base, request.force, fetch, started) {
                Ok(done) => Ok(done),
                Err(Stop::Failed(message)) => Err(message),
                Err(handover @ Stop::Handover(_)) => return Err(handover),
            }
        }
    };

    render(source_text, &request.cache_dir, outcome)
}

/// Answer the invocation, or delegate to Node, with the raw argv so no byte changes on the way. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let hand_over =
        |reason: &str| -> ! { crate::process::delegate_because(reason, crate::process::Kind::Parity, raw_args) };

    let Some(request) = parse(args) else {
        hand_over("not `advisories bloom sync --format json --cache-dir <dir>` in a shape the binary answers");
    };

    if let Some(reason) = context_decline(args) {
        hand_over(reason);
    }

    let client = HttpClient::new(fetch_config(HttpConfig::from_env(FETCH_TIMEOUT, FETCH_TIMEOUT), FETCH_TIMEOUT));

    match execute(&request, &client) {
        Ok(output) => output.emit("advisories bloom sync"),
        Err(Stop::Handover(reason)) => hand_over(reason),
        Err(Stop::Failed(_)) => hand_over("an error outside the sync"),
    }
}
