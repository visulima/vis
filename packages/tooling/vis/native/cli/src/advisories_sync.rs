//! `vis advisories sync --db <path> --format json` — the native fast path.
//!
//! Mirrors the Node handler (`src/commands/advisories/sync.ts` over `syncAdvisories` in `src/security/advisories.ts`) for
//! one ecosystem: a HEAD that compares the ETag of the dump with the stored one, else a GET that is streamed to a temporary
//! zip next to the database, then the shared `vis_core::advisories::ingest` the addon runs, so the database written is the
//! same one. The JSON payload goes to stdout and the progress row to stderr, byte for byte, but for the milliseconds a run
//! takes, which depend on the clock.
//!
//! The binary answers only what it reproduces, and hands everything else to Node before it has written anything:
//!
//! - the flags of [`crate::advisories_db::parse`] with `--format json` (the text output drives a live renderer, even off a
//!   terminal, whose number of spinner frames depends on timing) and one ecosystem (several would have committed the
//!   first before the second could fail), a name Node's alias table maps, and a source that is a plain `https` URL on an
//!   allowed host (the built-in one, or one the literal `vis.config` names);
//! - the quiet context of [`crate::advisories_db::context`], with no colour, a locale that writes digits as en-US does (the
//!   row counts the advisories with `toLocaleString`), and a network environment with no proxy and no CA variable but
//!   `NODE_EXTRA_CA_CERTS` naming a PEM file that holds only certificates (the connection then trusts that file alone, which
//!   is never more than Node trusts);
//! - a database that is absent, or readable at exactly the schema version this build writes: an older one is rebuilt by
//!   Node, a newer or unreadable one is Node's to report, and a locked one is handed over without waiting;
//! - a directory for the database that exists and takes a new file: the temporary zip is created before the first request;
//! - any request that does not end in what `fetch` would call a success: a refused or reset connection, a certificate that
//!   does not verify, a redirect, a status but 200 for the GET, an `etag` or encoding that is not plain. The temporary zip is
//!   removed, nothing else was written, and Node repeats the requests.
//!
//! From the first byte handed to the ingest on, the run is the ingest's own, which the addon shares: a zip that does not
//! parse, an entry that is not JSON, a schema that changed meanwhile all end the way Node's run ends, with the same message.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::exit;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use vis_core::advisories::schema::NATIVE_KNOWN_VERSION;
use vis_core::advisories::{ingest, status_waiting};

use crate::advisories_db::{context, format_duration, grouped, number_locale_is_en_us, parse, Flags};
use crate::http::node_fetch::{extra_ca_file_is_plain, plain_environment_with_extra_ca, url_is_plain};
use crate::http::{HttpClient, HttpConfig};
use crate::output::{write_streams_after_notice, Output};
use crate::vis_config::ConfigState;

const DEFAULT_SOURCE: &str = "https://osv-vulnerabilities.storage.googleapis.com";
const BUILTIN_HOST: &str = "osv-vulnerabilities.storage.googleapis.com";

/// `ECOSYSTEM_ALIASES` of `src/security/multi-eco-lockfiles.ts`: the lower-case name to the one OSV's bucket uses.
const ALIASES: [(&str, &str); 16] = [
    ("cargo", "crates.io"),
    ("composer", "Packagist"),
    ("crates.io", "crates.io"),
    ("dart", "Pub"),
    ("go", "Go"),
    ("gradle", "Maven"),
    ("hex", "Hex"),
    ("maven", "Maven"),
    ("npm", "npm"),
    ("nuget", "NuGet"),
    ("packagist", "Packagist"),
    ("pub", "Pub"),
    ("pypi", "PyPI"),
    ("rubygems", "RubyGems"),
    ("swift", "SwiftURL"),
    ("swifturl", "SwiftURL"),
];

/// The headers `fetch` sends that this client does not send on its own (the user agent is the agent's setting). The one
/// difference is `accept-encoding`: `fetch` of the CLI offers what its undici decodes, brotli and zstd among it, and this client
/// offers only what it decodes itself.
const FETCH_HEADERS: [(&str, &str); 4] =
    [("accept", "*/*"), ("accept-encoding", "gzip, deflate"), ("accept-language", "*"), ("sec-fetch-mode", "cors")];

/// How one ecosystem ended.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// The stored ETag is the dump's: nothing was downloaded.
    UpToDate {
        elapsed_ms: u64,
    },
    Ingested {
        advisories: u64,
        duration_ms: u64,
    },
    /// The ingest failed with this message (the run's exit status is 1).
    Failed {
        message: String,
    },
}

/// Answers `vis advisories sync --db <path> --format json` natively or hands the whole invocation to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    match answer(args) {
        Ok(output) => {
            // The progress row is written while the run goes on and the payload when it is over: stderr first.
            write_streams_after_notice("advisories sync", &output.stderr, &output.stdout, "");

            exit(output.exit_code)
        }
        Err(reason) => crate::process::delegate_because(&reason, crate::process::Kind::of(&reason), raw_args),
    }
}

/// The settings of the config that `sync` reads: `security.audit.advisories.{source, allowedHosts}`.
#[derive(Debug, Default, PartialEq, Eq)]
struct Advisories {
    allowed_hosts: Vec<String>,
    source: Option<String>,
}

/// The two settings from a literal config, or `None` when the config holds them in a shape Node reads differently.
fn advisories_config(state: &ConfigState) -> Option<Advisories> {
    let ConfigState::Static(config) = state else {
        return Some(Advisories::default());
    };

    let mut node = config;

    for key in ["security", "audit", "advisories"] {
        match node.get(key) {
            None => return Some(Advisories::default()),
            Some(Value::Object(_)) => node = &node[key],
            Some(_) => return None,
        }
    }

    let settings = node.as_object()?;

    if settings.keys().any(|key| key != "source" && key != "allowedHosts") {
        return None;
    }

    let source = match settings.get("source") {
        None => None,
        Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
        Some(_) => return None,
    };
    let allowed_hosts = match settings.get("allowedHosts") {
        None => Vec::new(),
        Some(Value::Array(hosts)) => {
            hosts.iter().map(|host| host.as_str().map(str::to_owned)).collect::<Option<_>>()?
        }
        Some(_) => return None,
    };

    Some(Advisories { allowed_hosts, source })
}

/// The canonical OSV name of the one ecosystem named, as `canonicalEcosystem` maps it. Several names, spaces and every name
/// the table does not know are Node's (an unknown one is used as typed there, and the table is an object, so a name such
/// as `constructor` is not an unknown one).
fn canonical_ecosystem(flag: Option<&str>) -> Option<&'static str> {
    let name = flag.unwrap_or("npm");

    if !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'.') {
        return None;
    }

    ALIASES.iter().find(|(alias, _)| alias.eq_ignore_ascii_case(name)).map(|(_, canonical)| *canonical)
}

/// The host (with its port) and the base URL, ending in a slash, of a source `new URL(source)` leaves as it is: `https`,
/// a lower-case host name or a dotted-quad address, a port from 10081 on, and a path of plain segments. Anything the URL
/// parser would rewrite (case, a default port, dot segments, percent signs, a query) is `None`.
fn plain_source(source: &str) -> Option<(String, String)> {
    if !url_is_plain(source) || source.contains(['?', '#', '%']) {
        return None;
    }

    let rest = source.strip_prefix("https://")?;
    let (authority, path) = rest.find('/').map_or((rest, ""), |index| rest.split_at(index));
    let (host, port) = authority.split_once(':').map_or((authority, None), |(host, port)| (host, Some(port)));

    if let Some(port) = port {
        let number: u32 = port.parse().ok()?;

        if port != number.to_string() || number > 65_535 {
            return None;
        }
    }

    let labels: Vec<&str> = host.split('.').collect();

    if host.len() > 253
        || labels.iter().any(|label| {
            label.is_empty()
                || label.starts_with('-')
                || label.ends_with('-')
                || !label.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        })
    {
        return None;
    }

    // A host whose last label starts with a digit is an IPv4 address to the URL parser, in any of its short spellings.
    if labels.last().is_some_and(|label| label.starts_with(|byte: char| byte.is_ascii_digit()))
        && !(labels.len() == 4
            && labels.iter().all(|label| label.parse::<u8>().is_ok_and(|number| label == &number.to_string())))
    {
        return None;
    }

    let segments: Vec<&str> = path.split('/').skip(1).collect();

    for (index, segment) in segments.iter().enumerate() {
        let last = index + 1 == segments.len();
        let plain =
            segment.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'-'));

        // The only empty segment is the one after a closing slash.
        if !(plain && (!segment.is_empty() || last) && *segment != "." && *segment != "..") {
            return None;
        }
    }

    let mut base = format!("https://{authority}{path}");

    if !base.ends_with('/') {
        base.push('/');
    }

    Some((authority.to_owned(), base))
}

/// The ETag of a response from the values of its `etag` headers: none, or the one. `fetch` joins several, which this
/// does not reproduce.
fn single_etag(values: Vec<String>) -> Result<Option<String>, String> {
    let mut values = values.into_iter();

    match (values.next(), values.next()) {
        (value, None) => Ok(value),
        _ => Err("the response has more than one etag header".to_owned()),
    }
}

/// The temporary zip, created before the first request and removed whichever way the run ends.
struct TempZip {
    file: Option<File>,
    path: PathBuf,
}

impl TempZip {
    /// `<db>.<ecosystem>.<pid>.<uuid>.zip.tmp`, as the handler names it, created new and empty in the database's directory.
    fn create(db: &str, ecosystem: &str) -> Result<Self, String> {
        let uuid = crate::js::random_uuid().ok_or("no random bytes for a temporary name")?;
        let path = PathBuf::from(format!("{db}.{ecosystem}.{}.{uuid}.zip.tmp", std::process::id()));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|error| format!("the database directory takes no new file: {error}"))?;

        Ok(Self { file: Some(file), path })
    }

    /// The file to write the download to; closed with [`Self::finish`].
    fn sink(&mut self) -> Result<&mut File, String> {
        self.file.as_mut().ok_or_else(|| "the temporary zip is closed".to_owned())
    }

    /// Closes the file, so the ingest, which reads it back in this process, sees all of it.
    fn finish(&mut self) -> Result<(), String> {
        self.file.take().map(drop).ok_or_else(|| "the temporary zip is closed".to_owned())
    }
}

impl Drop for TempZip {
    fn drop(&mut self) {
        self.file = None;

        // The handler's `unlink(zipPath).catch(() => undefined)`.
        let _ = fs::remove_file(&self.path);
    }
}

/// The request headers for a GET or HEAD: `fetch`'s own.
fn headers() -> &'static [(&'static str, &'static str)] {
    &FETCH_HEADERS
}

/// A client whose agent is `fetch`'s: its user agent, its limits, no proxy, no redirects, and the one CA file Node was told
/// of (alone, never beside the bundled roots) when there is one.
fn client(ca: Option<&Path>) -> HttpClient {
    HttpClient::new(HttpConfig {
        connect_timeout: Duration::from_secs(10),
        extra_ca_files: ca.map(Path::to_path_buf).into_iter().collect(),
        extra_roots_only: ca.is_some(),
        follow_redirects: false,
        proxy: None,
        user_agent: "node".to_owned(),
        ..HttpConfig::default()
    })
}

/// Everything the run needs once the gates have passed.
struct Plan {
    ca: Option<PathBuf>,
    ecosystem: &'static str,
    flags: Flags,
    source: String,
    stored_etag: Option<String>,
    zip_url: String,
}

/// Decides, without a request and without writing, whether the binary answers this run; the reason if it does not.
fn plan(args: &[String]) -> Result<Plan, String> {
    let flags = parse(args, true).ok_or("not `advisories sync --db <path>` with the flags the binary reads")?;

    if !flags.json {
        return Err(
            "the text output of `advisories sync` drives a live renderer whose frames depend on timing".to_owned()
        );
    }

    let (_cwd, state) = context(true).map_err(str::to_owned)?;
    let config =
        advisories_config(&state).ok_or("the `security.audit.advisories` config is not in a shape the binary reads")?;

    if crate::term::piped_colour_level(args) != Some(0) || std::env::var_os("TERM").is_some_and(|term| term == "linux")
    {
        return Err("colour is on, or the terminal changes the symbols of the progress row".to_owned());
    }

    if !number_locale_is_en_us() {
        return Err("the locale decides the digits of the advisory count".to_owned());
    }

    let ca = match plain_environment_with_extra_ca() {
        None => return Err("a proxy or a certificate variable changes how `fetch` connects".to_owned()),
        Some(None) => None,
        Some(Some(file)) if extra_ca_file_is_plain(&file) => Some(file),
        Some(Some(_)) => return Err("NODE_EXTRA_CA_CERTS does not name a PEM file of certificates only".to_owned()),
    };

    let source = flags.source.clone().or(config.source).unwrap_or_else(|| DEFAULT_SOURCE.to_owned());
    let (host, base) = plain_source(&source).ok_or("the source is not a plain https URL")?;

    if host != BUILTIN_HOST && !config.allowed_hosts.contains(&host) {
        return Err("the source host is not allowed".to_owned());
    }

    let ecosystem = canonical_ecosystem(flags.ecosystem.as_deref()).ok_or("not one ecosystem the alias table names")?;
    let parent =
        Path::new(&flags.db).parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));

    if !fs::metadata(parent).is_ok_and(|metadata| metadata.is_dir()) {
        return Err("the directory of the database does not exist".to_owned());
    }

    // A zero wait: a locked database goes to Node at once, which waits for it only once.
    let status = status_waiting(&flags.db, Some(Duration::ZERO))
        .map_err(|error| format!("the database cannot be read the way Node reads it: {error}"))?;

    if status.exists && status.schema_version != NATIVE_KNOWN_VERSION {
        return Err("the database is not at the schema version this build writes".to_owned());
    }

    let stored_etag =
        status.ecosystems.iter().find(|row| row.name == ecosystem).and_then(|row| row.manifest_etag.clone());

    Ok(Plan { ca, ecosystem, flags, source, stored_etag, zip_url: format!("{base}{ecosystem}/all.zip") })
}

fn answer(args: &[String]) -> Result<Output, String> {
    let plan = plan(args)?;
    let started = Instant::now();
    let mut zip = TempZip::create(&plan.flags.db, plan.ecosystem)?;
    let client = client(plan.ca.as_deref());
    let describe = |error: crate::http::HttpError| format!("the request is not one the binary answers: {error}");

    // The handler's ETag short-circuit: `etag` stays null for a HEAD that is not ok, or without the header.
    let mut etag = None;

    if !plan.flags.force {
        let head = client.head(&plan.zip_url, headers()).map_err(describe)?;

        if head.is_ok() {
            etag = single_etag(head.etags)?;

            if let (Some(fresh), Some(stored)) = (&etag, &plan.stored_etag) {
                if !fresh.is_empty() && fresh == stored {
                    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

                    return Ok(render(&plan, &Outcome::UpToDate { elapsed_ms }));
                }
            }
        }
    }

    let fetched = single_etag(client.download(&plan.zip_url, headers(), zip.sink()?).map_err(describe)?)?;

    zip.finish()?;

    let etag = etag.or(fetched);
    let outcome = match ingest(
        Path::new(&plan.flags.db),
        zip.path.as_path(),
        plan.ecosystem,
        etag.as_deref(),
        |_: usize, _: usize| {},
    ) {
        Ok(stats) => Outcome::Ingested {
            advisories: stats.advisories_ingested as u64,
            // The addon hands the milliseconds to JavaScript as a `u32`.
            duration_ms: u64::try_from(stats.duration_ms).unwrap_or(u64::MAX).min(u64::from(u32::MAX)),
        },
        Err(error) => Outcome::Failed { message: error.to_string() },
    };

    Ok(render(&plan, &outcome))
}

/// The progress row on stderr, the payload on stdout and the exit status of a run that ended as `outcome`.
fn render(plan: &Plan, outcome: &Outcome) -> Output {
    let label = format!("Sync {} advisories", plan.ecosystem);
    let (row, entry) = match outcome {
        Outcome::UpToDate { elapsed_ms } => (
            format!("  ✓ {label} — up to date · {}\n", format_duration(*elapsed_ms)),
            json!({
                "advisoriesIngested": 0,
                "dbPath": plan.flags.db,
                "durationMs": 0,
                "ecosystem": plan.ecosystem,
                "error": null,
                "upToDate": true,
            }),
        ),
        Outcome::Ingested { advisories, duration_ms } => (
            format!("  ✓ {label} — {} advisories · {}\n", grouped(*advisories), format_duration(*duration_ms)),
            json!({
                "advisoriesIngested": advisories,
                "dbPath": plan.flags.db,
                "durationMs": duration_ms,
                "ecosystem": plan.ecosystem,
                "error": null,
                "upToDate": false,
            }),
        ),
        Outcome::Failed { message } => (
            format!("  ✗ {label} — {message}\n"),
            json!({
                "advisoriesIngested": 0,
                "dbPath": null,
                "durationMs": 0,
                "ecosystem": plan.ecosystem,
                "error": message,
                "upToDate": false,
            }),
        ),
    };
    let payload = json!({ "ecosystems": [entry], "source": plan.source });

    Output {
        // The keys are in alphabetical order, which is the order the handler writes them and `serde_json` keeps.
        stdout: format!("{}\n", serde_json::to_string_pretty(&payload).unwrap_or_default()),
        stderr: row,
        exit_code: i32::from(matches!(outcome, Outcome::Failed { .. })),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const GOLDEN: &str = include_str!("../tests/fixtures/advisories/sync-golden.json");

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn a_source_is_plain_only_where_the_url_parser_would_leave_it_alone() {
        for (source, host, base) in [
            (
                "https://osv-vulnerabilities.storage.googleapis.com",
                BUILTIN_HOST,
                "https://osv-vulnerabilities.storage.googleapis.com/",
            ),
            ("https://mirror.example.test/", "mirror.example.test", "https://mirror.example.test/"),
            ("https://127.0.0.1:49152", "127.0.0.1:49152", "https://127.0.0.1:49152/"),
            ("https://127.0.0.1:49152/mirror", "127.0.0.1:49152", "https://127.0.0.1:49152/mirror/"),
            ("https://m.example.test/a/b.c_d~e-f/", "m.example.test", "https://m.example.test/a/b.c_d~e-f/"),
            ("https://a.b.c.example.test:10081", "a.b.c.example.test:10081", "https://a.b.c.example.test:10081/"),
        ] {
            assert_eq!(plain_source(source), Some((host.to_owned(), base.to_owned())), "{source}");
        }

        for source in [
            "",
            "http://mirror.example.test",
            "HTTPS://mirror.example.test",
            "https://Mirror.example.test",
            "https://mirror.example.test:443",
            "https://mirror.example.test:080",
            "https://mirror.example.test:70000",
            "https://mirror.example.test:6667",
            "https://user@mirror.example.test",
            "https://mirror.example.test/?q=1",
            "https://mirror.example.test/#f",
            "https://mirror.example.test/a/../b",
            "https://mirror.example.test/./a",
            "https://mirror.example.test/a//b",
            "https://mirror.example.test//a",
            "https://mirror.example.test/a%41",
            "https://mirror.example.test/a b",
            "https://mirror.example.test/caf\u{e9}",
            "https://mirror..example.test",
            "https://.example.test",
            "https://example.test.",
            "https://-a.example.test",
            "https://exa_mple.test",
            "https://127.1:49152",
            "https://127.0.0.01:49152",
            "https://127.0.0.256:49152",
            "https://0x7f.0.0.1:49152",
            "https://1.2.3.4.5:49152",
            "https://example.1:49152",
            "https://[::1]:49152",
            "https://mirror.example.test\\a",
        ] {
            assert_eq!(plain_source(source), None, "{source}");
        }
    }

    #[test]
    fn an_ecosystem_is_one_name_of_the_alias_table() {
        assert_eq!(canonical_ecosystem(None), Some("npm"));

        for (name, canonical) in [
            ("npm", "npm"),
            ("NPM", "npm"),
            ("pypi", "PyPI"),
            ("PyPI", "PyPI"),
            ("Cargo", "crates.io"),
            ("crates.io", "crates.io"),
            ("gradle", "Maven"),
            ("swift", "SwiftURL"),
        ] {
            assert_eq!(canonical_ecosystem(Some(name)), Some(canonical), "{name}");
        }

        for name in [
            "",
            "foo",
            "npm,PyPI",
            " npm",
            "npm ",
            "constructor",
            "__proto__",
            "toString",
            "../x",
            "np\u{6d}\u{301}",
            "n pm",
        ] {
            assert_eq!(canonical_ecosystem(Some(name)), None, "{name:?}");
        }
    }

    #[test]
    fn the_alias_table_is_the_one_of_the_typescript_source() {
        let source = include_str!("../../../src/security/multi-eco-lockfiles.ts");
        let table = &source[source.find("const ECOSYSTEM_ALIASES").unwrap()..];
        let table = &table[..table.find("};").unwrap()];
        let mut from_source: Vec<(String, String)> = table
            .lines()
            .filter_map(|line| line.trim().strip_suffix(',')?.split_once(':'))
            .map(|(key, value)| (key.trim().trim_matches('"').to_owned(), value.trim().trim_matches('"').to_owned()))
            .collect();

        from_source.sort();

        let mut ours: Vec<(String, String)> = ALIASES.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect();

        ours.sort();

        assert_eq!(ours, from_source);
    }

    #[test]
    fn the_config_holds_the_two_settings_or_is_node_s() {
        let read = |config: Value| advisories_config(&ConfigState::Static(config));

        assert_eq!(advisories_config(&ConfigState::Absent), Some(Advisories::default()));
        assert_eq!(read(json!({})), Some(Advisories::default()));
        assert_eq!(read(json!({ "security": {} })), Some(Advisories::default()));
        assert_eq!(read(json!({ "security": { "audit": { "offline": true } } })), Some(Advisories::default()));
        assert_eq!(
            read(
                json!({ "security": { "audit": { "advisories": { "source": "https://a.test", "allowedHosts": ["a.test", "b.test"] } } } })
            ),
            Some(Advisories {
                allowed_hosts: vec!["a.test".to_owned(), "b.test".to_owned()],
                source: Some("https://a.test".to_owned())
            })
        );

        for config in [
            json!({ "security": 1 }),
            json!({ "security": null }),
            json!({ "security": { "audit": [] } }),
            json!({ "security": { "audit": { "advisories": { "verify": true } } } }),
            json!({ "security": { "audit": { "advisories": { "source": 1 } } } }),
            json!({ "security": { "audit": { "advisories": { "source": "" } } } }),
            json!({ "security": { "audit": { "advisories": { "allowedHosts": "a.test" } } } }),
            json!({ "security": { "audit": { "advisories": { "allowedHosts": ["a.test", 1] } } } }),
        ] {
            assert_eq!(read(config.clone()), None, "{config}");
        }
    }

    #[test]
    fn a_response_has_at_most_one_etag() {
        assert_eq!(single_etag(Vec::new()), Ok(None));
        assert_eq!(single_etag(vec!["\"a\"".to_owned()]), Ok(Some("\"a\"".to_owned())));
        assert_eq!(single_etag(vec![String::new()]), Ok(Some(String::new())));
        assert!(single_etag(vec!["a".to_owned(), "b".to_owned()]).is_err());
    }

    #[test]
    fn only_a_json_text_run_with_a_database_is_answered() {
        for words in [
            &["advisories", "sync", "--db", "x"][..],
            &["advisories", "sync", "--db", "x", "--format", "table"],
            &["advisories", "sync", "--format", "json"],
            &["advisories", "sync", "--db", "x", "--format", "json", "--ecosystem", "npm,PyPI"],
        ] {
            let reason = plan(&argv(words)).err().unwrap_or_default();

            assert!(!reason.is_empty(), "{words:?}");
        }
    }

    #[test]
    fn the_temporary_zip_is_named_like_the_handlers_and_removed_when_dropped() {
        let directory = std::env::temp_dir().join(format!("vis-advisories-sync-zip-{}", std::process::id()));

        fs::create_dir_all(&directory).unwrap();

        let db = directory.join("db.sqlite").to_string_lossy().into_owned();
        let path = {
            let zip = TempZip::create(&db, "npm").unwrap();
            let name = zip.path.file_name().unwrap().to_string_lossy().into_owned();

            assert!(
                name.starts_with(&format!("db.sqlite.npm.{}.", std::process::id())) && name.ends_with(".zip.tmp"),
                "{name}"
            );
            assert!(zip.path.exists());

            zip.path.clone()
        };

        assert!(!path.exists());
        assert!(TempZip::create(&directory.join("missing/db.sqlite").to_string_lossy(), "npm").is_err());

        fs::remove_dir_all(&directory).unwrap();
    }

    /// What the golden run printed on `stream`, with the clock out of it.
    fn golden(scenario: &str, stream: &str) -> String {
        let document: Value = serde_json::from_str(GOLDEN).unwrap();

        document[scenario][stream].as_str().unwrap().to_owned()
    }

    /// The milliseconds of a run, as the golden capture masked them.
    fn masked(text: &str) -> String {
        let mut result = String::new();
        let mut rest = text;

        while let Some(index) = rest.find(|character: char| character.is_ascii_digit()) {
            result.push_str(&rest[..index]);

            let digits = rest[index..].chars().take_while(char::is_ascii_digit).count();
            let after = &rest[index + digits..];

            let milliseconds =
                after.starts_with("ms") && !result.ends_with(|character: char| character.is_ascii_alphanumeric());

            if milliseconds || result.ends_with("\"durationMs\": ") {
                result.push_str("<N>");
            } else {
                result.push_str(&rest[index..index + digits]);
            }

            rest = after;
        }

        result.push_str(rest);

        result
    }

    fn plan_for(db: &str, ecosystem: &'static str) -> Plan {
        Plan {
            ca: None,
            ecosystem,
            flags: Flags { db: db.to_owned(), json: true, ..Flags::default() },
            source: "https://<HOST>".to_owned(),
            stored_etag: None,
            zip_url: String::new(),
        }
    }

    #[test]
    fn the_rows_and_payloads_are_what_node_printed() {
        let plan = plan_for("<ROOT>/cache/db.sqlite", "npm");

        for (scenario, outcome) in [
            ("fresh-json", Outcome::Ingested { advisories: 2, duration_ms: 25 }),
            ("empty-zip", Outcome::Ingested { advisories: 0, duration_ms: 3 }),
            ("uptodate-json", Outcome::UpToDate { elapsed_ms: 14 }),
            ("bad-zip", Outcome::Failed { message: "zip error: invalid Zip archive: Could not find EOCD".to_owned() }),
            (
                "new-schema",
                Outcome::Failed {
                    message: "schema error: Advisory DB schema is v999, this build of vis only knows up to v2. Upgrade vis, or run 'vis advisories prune --force', then 'vis advisories sync'.".to_owned(),
                },
            ),
        ] {
            let output = render(&plan, &outcome);

            assert_eq!(masked(&output.stdout), golden(scenario, "stdout"), "{scenario}: stdout");
            assert_eq!(masked(&output.stderr), golden(scenario, "stderr"), "{scenario}: stderr");
            assert_eq!(output.exit_code, i32::from(matches!(outcome, Outcome::Failed { .. })), "{scenario}: status");
        }
    }

    #[test]
    fn a_count_over_a_thousand_is_grouped_in_the_row() {
        let output = render(&plan_for("a", "npm"), &Outcome::Ingested { advisories: 123_456, duration_ms: 1_250 });

        assert_eq!(output.stderr, "  ✓ Sync npm advisories — 123,456 advisories · 1.3s\n");
    }
}
