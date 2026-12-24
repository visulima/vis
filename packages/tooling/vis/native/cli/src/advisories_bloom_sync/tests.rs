//! The native sync against the record of Node's answers (`tests/fixtures/advisories-bloom-sync.json`, written by
//! `__tests__/native/advisories-bloom-sync-parity.test.ts`). Each case there names the routes of a mirror, the cache the run
//! starts with and what Node printed, wrote and requested; here the same routes are served by a stub on 127.0.0.1, the
//! mirror's `https://endevco.github.io` URLs are sent to it, and the code that answers for the binary must print, write
//! and request the same, or hand the run over where the record says Node answers it.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use serde::Deserialize;
use serde_json::Value;

use super::source::{classify, Source};
use super::*;

#[derive(Deserialize)]
struct Record {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Case {
    name: String,
    flags: Option<Vec<String>>,
    initial: Option<BTreeMap<String, String>>,
    initial_directories: Option<Vec<String>>,
    routes: Option<BTreeMap<String, Route>>,
    expected: Expected,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
struct Route {
    body: Option<String>,
    body_base64: Option<String>,
    body_repeat: Option<Repeat>,
    headers: Option<BTreeMap<String, Value>>,
    on_if_none_match: Option<String>,
    status: Option<u16>,
    truncate: Option<usize>,
}

#[derive(Deserialize, Clone)]
struct Repeat {
    times: usize,
    unit: String,
}

#[derive(Deserialize)]
struct Expected {
    files: BTreeMap<String, String>,
    handover: bool,
    requests: Vec<Seen>,
    status: i32,
    stderr: String,
    stdout: String,
}

#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Seen {
    if_none_match: Option<String>,
    path: String,
}

fn record() -> Record {
    serde_json::from_str(include_str!("../../tests/fixtures/advisories-bloom-sync.json")).expect("the record parses")
}

fn base64_decode(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    let (mut buffer, mut bits) = (0_u32, 0_u32);

    for character in text.bytes().filter(|byte| *byte != b'=') {
        let value = match character {
            b'A'..=b'Z' => character - b'A',
            b'a'..=b'z' => character - b'a' + 26,
            b'0'..=b'9' => character - b'0' + 52,
            b'+' => 62,
            _ => 63,
        };

        buffer = (buffer << 6) | u32::from(value);
        bits += 6;

        if bits >= 8 {
            bits -= 8;
            bytes.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }

    bytes
}

fn body(route: &Route) -> Vec<u8> {
    if let Some(text) = &route.body_base64 {
        return base64_decode(text);
    }

    if let Some(repeat) = &route.body_repeat {
        return repeat.unit.repeat(repeat.times).into_bytes();
    }

    route.body.clone().unwrap_or_default().into_bytes()
}

struct Stub {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
}

fn answer(stream: &mut TcpStream, routes: &BTreeMap<String, Route>, seen: &Mutex<Vec<Seen>>) {
    let mut data = Vec::new();
    let mut chunk = [0_u8; 1024];

    while !data.windows(4).any(|window| window == b"\r\n\r\n") {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(read) => data.extend_from_slice(&chunk[..read]),
        }
    }

    let head = String::from_utf8_lossy(&data).into_owned();
    let path = head.split_whitespace().nth(1).unwrap_or("").split('?').next().unwrap_or("").to_owned();
    let if_none_match = head
        .lines()
        .find_map(|line| line.split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("if-none-match")))
        .map(|(_, value)| value.trim().to_owned());

    seen.lock().unwrap().push(Seen { if_none_match: if_none_match.clone(), path: path.clone() });

    let route = routes.get(&path);

    if let Some(expected) = route.and_then(|route| route.on_if_none_match.as_ref()) {
        if if_none_match.as_ref() == Some(expected) {
            let _ = stream.write_all(b"HTTP/1.1 304 Not Modified\r\nconnection: close\r\ncontent-length: 0\r\n\r\n");

            return;
        }
    }

    let Some(route) = route else {
        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nconnection: close\r\ncontent-length: 0\r\n\r\n");

        return;
    };

    let bytes = body(route);
    let status = route.status.unwrap_or(200);
    let mut response = format!("HTTP/1.1 {status} X\r\nconnection: close\r\n").into_bytes();

    for (name, value) in route.headers.iter().flatten() {
        let values: Vec<String> = match value {
            Value::Array(items) => items.iter().filter_map(|item| item.as_str().map(str::to_owned)).collect(),
            other => vec![other.as_str().unwrap_or("").to_owned()],
        };

        for value in values {
            response.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
        }
    }

    let sent = route.truncate.map_or(bytes.len(), |limit| limit.min(bytes.len()));

    // The 1xx, 204, 205 and 304 answers have no body, and no length either.
    if !matches!(status, 204 | 205 | 304) {
        response.extend_from_slice(format!("content-length: {}\r\n", bytes.len()).as_bytes());
    }

    response.extend_from_slice(b"\r\n");

    if !matches!(status, 204 | 205 | 304) {
        response.extend_from_slice(&bytes[..sent]);
    }

    let _ = stream.write_all(&response);
}

fn serve(routes: BTreeMap<String, Route>) -> Stub {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (routes, log) = (Arc::new(routes), Arc::clone(&seen));

    thread::spawn(move || {
        for stream in listener.incoming() {
            let (routes, log) = (Arc::clone(&routes), Arc::clone(&log));

            thread::spawn(move || {
                if let Ok(mut stream) = stream {
                    answer(&mut stream, &routes, &log);
                }
            });
        }
    });

    Stub { port, seen }
}

/// Sends the mirror's URLs to the stub, through the client the binary uses.
struct Mirror {
    client: HttpClient,
    port: u16,
}

impl Fetch for Mirror {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Response, HttpError> {
        let local = url.replacen("https://endevco.github.io", &format!("http://127.0.0.1:{}", self.port), 1);

        self.client.get(&local, headers)
    }
}

fn client() -> HttpClient {
    HttpClient::new(fetch_config(HttpConfig::default(), FETCH_TIMEOUT))
}

fn scratch(label: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!("vis-bloom-sync-{}-{label}", std::process::id()));

    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();

    directory
}

fn mask_time(text: &str) -> String {
    let marker = "\"fetchedAtIso\": \"";
    let mut masked = String::new();
    let mut rest = text;

    while let Some(start) = rest.find(marker) {
        let value = start + marker.len();
        let end = rest[value..].find('"').map_or(rest.len(), |end| value + end);

        masked.push_str(&rest[..value]);
        masked.push_str("<ISO>");
        rest = &rest[end..];
    }

    masked.push_str(rest);
    masked
}

fn mask_duration(stdout: &str) -> String {
    let marker = "\"durationMs\": ";
    let mut masked = String::new();
    let mut rest = stdout;

    while let Some(start) = rest.find(marker) {
        let value = start + marker.len();
        let digits = rest[value..].bytes().take_while(u8::is_ascii_digit).count();

        masked.push_str(&rest[..value]);
        masked.push_str("\"<MS>\"");
        rest = &rest[value + digits..];
    }

    masked.push_str(rest);
    masked
}

/// `· 12ms` or `· 1.2s` at the end of a line of the row.
fn mask_row(stderr: &str) -> String {
    stderr
        .split_inclusive('\n')
        .map(|line| {
            let Some(index) = line.rfind("\u{b7} ") else {
                return line.to_owned();
            };
            let tail = line[index + 3..].trim_end_matches('\n');
            let is_duration = tail
                .strip_suffix("ms")
                .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
                || tail.strip_suffix('s').is_some_and(|number| {
                    number.split_once('.').is_some_and(|(whole, tenth)| {
                        !whole.is_empty()
                            && whole.bytes().all(|byte| byte.is_ascii_digit())
                            && tenth.len() == 1
                            && tenth.bytes().all(|byte| byte.is_ascii_digit())
                    })
                });

            if is_duration {
                format!("{}<DUR>{}", &line[..index + 3], if line.ends_with('\n') { "\n" } else { "" })
            } else {
                line.to_owned()
            }
        })
        .collect()
}

fn file_record(bytes: &[u8]) -> String {
    if bytes.len() > 400 {
        return format!("sha256:{}:{}", sha256_hex(bytes), bytes.len());
    }

    mask_time(&String::from_utf8_lossy(bytes))
}

fn files_of(directory: &Path) -> BTreeMap<String, String> {
    let Ok(entries) = fs::read_dir(directory) else {
        return BTreeMap::from([("<no directory>".to_owned(), String::new())]);
    };

    entries
        .map(|entry| {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            let content = if entry.path().is_dir() {
                "<directory>".to_owned()
            } else {
                file_record(&fs::read(entry.path()).unwrap())
            };

            (name, content)
        })
        .collect()
}

fn argv(cache: &Path, flags: &[String]) -> Vec<String> {
    ["advisories", "bloom", "sync", "--format", "json", "--cache-dir"]
        .iter()
        .map(|word| (*word).to_owned())
        .chain(std::iter::once(cache.to_string_lossy().into_owned()))
        .chain(flags.iter().cloned())
        .collect()
}

#[test]
fn every_case_of_the_record_ends_as_node_does() {
    let record = record();

    assert!(record.cases.len() > 100, "the record is not empty");

    for (index, case) in record.cases.iter().enumerate() {
        let root = scratch(&index.to_string());
        let cache = root.join("cache");

        if let Some(initial) = &case.initial {
            fs::create_dir_all(&cache).unwrap();

            for (name, content) in initial {
                fs::write(cache.join(name), content).unwrap();
            }

            for name in case.initial_directories.iter().flatten() {
                fs::create_dir_all(cache.join(name)).unwrap();
            }
        }

        let before = files_of(&cache);
        let stub = serve(case.routes.clone().unwrap_or_default());
        let mirror = Mirror { client: client(), port: stub.port };
        let request = parse(&argv(&cache, case.flags.as_deref().unwrap_or(&[])))
            .unwrap_or_else(|| panic!("{}: the flags parse", case.name));
        let outcome = execute(&request, &mirror);
        let seen = stub.seen.lock().unwrap().clone();

        match outcome {
            Err(Stop::Handover(reason)) => {
                assert!(case.expected.handover, "{}: handed over ({reason}) but Node's answer is native", case.name);
                // `syncOsvBloom` makes the directory first, so an empty one is what a hand-over after the decision may leave.
                let after = files_of(&cache);
                let made_empty = before.contains_key("<no directory>") && after.is_empty();

                assert!(
                    after == before || made_empty,
                    "{}: a hand-over leaves the cache as it was: {after:?}",
                    case.name
                );

                // A source this crate does not read is declined before the directory is made.
                if case.initial.is_none() && !cache.exists() {
                    assert!(seen.is_empty(), "{}: no request before the decision", case.name);
                }
            }
            Err(Stop::Failed(message)) => panic!("{}: a failure escaped: {message}", case.name),
            Ok(output) => {
                assert!(!case.expected.handover, "{}: answered where the record hands over", case.name);

                let cache_text = cache.to_string_lossy().into_owned();
                let stdout = mask_duration(&output.stdout.replace(&cache_text, "cache"));

                assert_eq!(stdout, case.expected.stdout, "{}: stdout", case.name);
                assert_eq!(mask_row(&output.stderr), case.expected.stderr, "{}: stderr", case.name);
                assert_eq!(output.exit_code, case.expected.status, "{}: exit status", case.name);
                assert_eq!(files_of(&cache), case.expected.files, "{}: files", case.name);
                assert_eq!(seen, case.expected.requests, "{}: requests", case.name);
            }
        }

        let _ = fs::remove_dir_all(&root);
    }
}

#[test]
fn a_refused_connection_is_fetch_failed_and_writes_nothing() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    drop(listener);

    let root = scratch("refused");
    let cache = root.join("cache");
    let mirror = Mirror { client: client(), port };
    let request = parse(&argv(&cache, &[])).unwrap();
    let output = execute(&request, &mirror).ok().expect("answered");

    assert_eq!(output.exit_code, 1);
    assert!(
        output.stdout.contains("\"error\": \"osv-bloom fetch failed for https://endevco.github.io/osv-bloom/manifest.json: fetch failed. Check connectivity, proxy env vars, or --source.\""),
        "{}",
        output.stdout
    );
    assert_eq!(files_of(&cache), BTreeMap::new());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_slow_answer_is_the_clients_limit_not_a_failure_text() {
    // The fixed 30 second limit of `fetch` ends in a text this does not word, so the run is Node's.
    assert!(matches!(refused("u", HttpError::Timeout("global".to_owned())), Stop::Handover(_)));
    assert!(matches!(refused("u", HttpError::Tls("x".to_owned())), Stop::Handover(_)));
    assert!(matches!(refused("u", HttpError::Connect("connection reset by peer".to_owned())), Stop::Handover(_)));
    assert!(matches!(refused("u", HttpError::Dns { host: "h".to_owned() }), Stop::Failed(_)));
    assert!(matches!(
        refused("u", HttpError::Connect("Connection refused (os error 111)".to_owned())),
        Stop::Failed(_)
    ));
}

#[test]
fn durations_are_formatted_as_javascript_formats_them() {
    for (ms, text) in [
        (0, "0ms"),
        (999, "999ms"),
        (1000, "1.0s"),
        (1049, "1.0s"),
        (1050, "1.1s"),
        (1150, "1.1s"),
        (1250, "1.3s"),
        (2250, "2.3s"),
        (9950, "9.9s"),
        (59_999, "60.0s"),
        (125_000, "125.0s"),
    ] {
        assert_eq!(format_duration(ms), text, "{ms} ms");
    }
}

#[test]
fn sizes_are_formatted_as_javascript_formats_them() {
    for (bytes, text) in [
        (0, "0 B"),
        (1023, "1023 B"),
        (1024, "1.0 KB"),
        (1280, "1.3 KB"),
        (380_000, "371.1 KB"),
        (1_048_575, "1024.0 KB"),
        (1_048_576, "1.0 MB"),
        (1_310_720, "1.3 MB"),
        (2_359_296, "2.3 MB"),
    ] {
        assert_eq!(format_bytes(bytes), text, "{bytes} B");
    }
}

#[test]
fn counts_are_grouped_by_thousands_or_left_to_node() {
    assert_eq!(locale_count(0.0).as_deref(), Some("0"));
    assert_eq!(locale_count(999.0).as_deref(), Some("999"));
    assert_eq!(locale_count(1000.0).as_deref(), Some("1,000"));
    assert_eq!(locale_count(1_234_567_890.0).as_deref(), Some("1,234,567,890"));
    assert_eq!(locale_count(9_007_199_254_740_991.0).as_deref(), Some("9,007,199,254,740,991"));

    for odd in [1234.5, -5.0, -0.0, 9_007_199_254_740_992.0, 1e21, f64::INFINITY, f64::NAN] {
        assert_eq!(locale_count(odd), None, "{odd}");
    }
}

fn arguments(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

#[test]
fn the_flags_are_read_in_either_spelling() {
    let request = parse(&arguments(&[
        "advisories",
        "bloom",
        "sync",
        "--cache-dir=c",
        "--format=json",
        "--force",
        "--source=https://x.test",
    ]))
    .unwrap();

    assert_eq!(
        (request.cache_dir.as_str(), request.force, request.source.as_deref()),
        ("c", true, Some("https://x.test"))
    );

    let request = parse(&arguments(&["advisories", "bloom", "sync", "--format", "json", "--cache-dir", "d"])).unwrap();

    assert_eq!((request.cache_dir.as_str(), request.force, request.source), ("d", false, None));
}

#[test]
fn every_other_shape_of_the_flags_is_nodes() {
    let shapes: [&[&str]; 16] = [
        &["advisories", "bloom", "sync"],
        &["advisories", "bloom", "sync", "--cache-dir", "c"],
        &["advisories", "bloom", "sync", "--format", "json"],
        &["advisories", "bloom", "sync", "--format", "table", "--cache-dir", "c"],
        &["advisories", "bloom", "sync", "--format", "json", "--cache-dir", "c", "--cache-dir", "d"],
        &["advisories", "bloom", "sync", "--format", "json", "--cache-dir", "-x"],
        &["advisories", "bloom", "sync", "--format", "json", "--cache-dir="],
        &["advisories", "bloom", "sync", "--format", "json", "--cache-dir", "c", "--force=true"],
        &["advisories", "bloom", "sync", "--format", "json", "--cache-dir", "c", "--force", "--force"],
        &["advisories", "bloom", "sync", "--format", "json", "--cache-dir", "c", "--force", "yes"],
        &["advisories", "bloom", "sync", "--format", "json", "--cache-dir", "c", "--source"],
        &["advisories", "bloom", "sync", "--format", "json", "--cache-dir", "c", "extra"],
        &["advisories", "bloom", "sync", "--format", "json", "--cache-dir", "c", "--cwd", "x"],
        &["advisories", "bloom", "sync", "--format", "json", "--cache-dir", "/\u{FFFD}"],
        &["advisories", "bloom", "sync", "--format", "json", "--cache-dir", "link/../cache"],
        &["advisories", "bloom", "sync", "--format", "json", "--cache-dir", ".."],
    ];

    for words in shapes {
        assert!(parse(&arguments(words)).is_none(), "{words:?}");
    }
}

#[test]
fn the_source_is_read_as_the_url_parser_reads_it() {
    let allowed = |base: &str| Some(Source::Allowed(base.to_owned()));
    let refused_host = |host: &str| {
        Some(Source::Rejected(format!(
            "osv-bloom source host '{host}' is not in the built-in allowlist. Add it to `security.audit.advisories.bloom.allowedHosts` if intentional."
        )))
    };

    assert_eq!(classify("https://endevco.github.io/osv-bloom"), allowed("https://endevco.github.io/osv-bloom/"));
    assert_eq!(classify("https://endevco.github.io/osv-bloom/"), allowed("https://endevco.github.io/osv-bloom/"));
    assert_eq!(classify("https://endevco.github.io"), allowed("https://endevco.github.io/"));
    assert_eq!(classify("https://endevco.github.io/"), allowed("https://endevco.github.io/"));
    assert_eq!(classify("https://endevco.github.io:443/a/b.c"), allowed("https://endevco.github.io/a/b.c/"));
    assert_eq!(classify("HTTPS://endevco.github.io/x"), allowed("https://endevco.github.io/x/"));
    assert_eq!(classify("http://endevco.github.io/osv-bloom"), refused_host("http://endevco.github.io"));
    assert_eq!(classify("https://example.com/x"), refused_host("example.com"));
    assert_eq!(classify("https://example.com:8443"), refused_host("example.com:8443"));
    assert_eq!(classify("http://example.com:80"), refused_host("http://example.com"));
    assert_eq!(classify("https://127.0.0.1:4433"), refused_host("127.0.0.1:4433"));
    assert_eq!(classify("not a url"), refused_host("not a url"));
    assert_eq!(classify("localhost:8080"), refused_host("localhost:8080"));
    assert_eq!(classify("https://"), refused_host("https://"));

    for node in [
        "",
        " https://endevco.github.io",
        "https://endevco.github.io ",
        "https://EndEvCo.github.io",
        "https://endevco.github.io/osv-bloom?x=1",
        "https://endevco.github.io/osv-bloom#x",
        "https://endevco.github.io/a/../b",
        "https://endevco.github.io/a//b",
        "https://endevco.github.io/a b",
        "https://endevco.github.io/%41",
        "https://u@endevco.github.io",
        "https://endevco.github.io:0443",
        "https://endevco.github.io:99999",
        "https://endevco.github.io:",
        "https:endevco.github.io",
        "https:///endevco.github.io",
        "https://[::1]",
        "https://1.2.3/x",
        "https://0x7f.1",
        "https://example.com:0443",
        "https://xn--exmple-cua.com",
        "https://exämple.com",
        "ftp://example.com",
        "file:///x",
        "ws://example.com",
        "foo://bar",
        "https://a..b",
        "https://.a",
        "http://a b",
    ] {
        assert_eq!(classify(node), None, "{node:?}");
    }
}

#[test]
fn a_manifest_is_read_in_the_order_javascript_reads_it() {
    let good = r#"{"format_version":1,"advisory_count":1,"bloom_byte_len":2,"bloom_k_hashes":3,"bloom_m_bits":4,"built_at_rfc3339":"t","built_at_unix":5,"entry_count":6,"filter_sha256":"f","set_digest_sha256":"s","source_url":"u","target_fpr":0.5}"#;
    let manifest = parse_manifest(good).ok().expect("parses");

    assert_eq!(manifest.number("entryCount"), 6.0);
    assert_eq!(manifest.string("setDigestSha256"), "s");
    assert!(manifest.json().starts_with("{\n    \"advisoryCount\": 1,\n    \"bloomByteLen\": 2,"));

    let failure = |text: &str| match parse_manifest(text) {
        Err(Stop::Failed(message)) => message,
        Err(Stop::Handover(reason)) => format!("handover: {reason}"),
        Ok(_) => "ok".to_owned(),
    };

    assert_eq!(failure("[]"), "osv-bloom manifest invalid: field 'format_version' missing or non-numeric");
    assert_eq!(
        failure(r#"{"format_version":2}"#),
        "osv-bloom manifest invalid: unsupported format_version 2 (this build expects v1)"
    );
    assert_eq!(
        failure(r#"{"format_version":1}"#),
        "osv-bloom manifest invalid: field 'advisory_count' missing or non-numeric"
    );
    assert_eq!(
        failure(&good.replace("\"built_at_rfc3339\":\"t\",", "").replace("\"entry_count\":6,", "")),
        "osv-bloom manifest invalid: field 'built_at_rfc3339' missing or empty"
    );
    assert!(failure("null").starts_with("handover"));
    assert!(failure("{").starts_with("handover"));
    assert!(failure("").starts_with("handover"));
}

#[test]
fn a_state_file_is_read_like_read_state() {
    let directory = scratch("state");
    let path = directory.join("state.json");
    let read = |text: &str| {
        fs::write(&path, text).unwrap();

        match read_state(&path) {
            Ok(Some(state)) => format!("state {} {:?}", state.digest, state.etag),
            Ok(None) => "none".to_owned(),
            Err(_) => "handover".to_owned(),
        }
    };

    assert_eq!(
        read(r#"{"fetchedAtIso":"t","setDigestSha256":"d","filterEtag":"\"e\""}"#),
        "state d Some(\"\\\"e\\\"\")"
    );
    assert_eq!(read(r#"{"fetchedAtIso":"t","setDigestSha256":"d"}"#), "state d None");
    assert_eq!(read(r#"{"fetchedAtIso":"t","setDigestSha256":"d","filterEtag":5}"#), "state d None");
    assert_eq!(read(r#"{"fetchedAtIso":1,"setDigestSha256":"d"}"#), "none");
    assert_eq!(read("[]"), "none");
    assert_eq!(read("null"), "none");
    assert_eq!(read("not json"), "handover");
    assert_eq!(read(r#"{"fetchedAtIso":"\ud800","setDigestSha256":"d"}"#), "handover");
    assert_eq!(read(""), "none");
    assert_eq!(read("  \n"), "none");
    assert_eq!(read("garbage"), "none");
    assert_eq!(read(r#"{"fetchedAtIso":"t","setDigestSha256":"d","x":1e999}"#), "handover");
    assert_eq!(read("{ not json"), "handover");
    assert_eq!(read_state(&directory.join("absent.json")).ok().flatten().map(|state| state.digest), None);

    let _ = fs::remove_dir_all(&directory);
}

#[test]
fn the_row_and_the_document_of_a_failure_are_the_ones_node_prints() {
    let output = render("https://x.test", "cache", Err("boom".to_owned())).ok().unwrap();

    assert_eq!(output.stderr, "  \u{2717} Sync osv-bloom prefilter \u{2014} boom\n");
    assert_eq!(
        output.stdout,
        "{\n  \"bytesOnDisk\": 0,\n  \"cacheDir\": null,\n  \"durationMs\": 0,\n  \"error\": \"boom\",\n  \"manifest\": null,\n  \"source\": \"https://x.test\",\n  \"upToDate\": false\n}\n"
    );
    assert_eq!(output.exit_code, 1);
}

#[test]
fn a_rename_that_fails_after_a_file_is_in_place_is_an_error_and_one_before_is_nodes() {
    let directory = scratch("commit");
    let target = |name: &str| directory.join(name);

    // The second target is a directory: the first file is in place when its rename fails.
    fs::create_dir_all(target("b")).unwrap();

    let staged = vec![stage(&target("a"), b"A").ok().unwrap(), stage(&target("b"), b"B").ok().unwrap()];

    match commit(&staged) {
        Err(Stop::Failed(message)) => {
            assert!(message.starts_with("EISDIR: illegal operation on a directory, rename '"), "{message}");
            assert!(message.contains(&format!("' -> '{}'", target("b").display())), "{message}");
        }
        other => {
            panic!("expected the rename error, got {:?}", other.err().map(|stop| matches!(stop, Stop::Handover(_))))
        }
    }

    assert_eq!(fs::read(target("a")).unwrap(), b"A");
    assert!(staged.iter().all(|file| !file.temporary.exists()), "no temporary file is left");

    // The first target is a directory: nothing is in place, so the run is Node's and leaves nothing behind.
    let _ = fs::remove_file(target("a"));
    fs::create_dir_all(target("a")).unwrap();

    let staged = vec![stage(&target("a"), b"A").ok().unwrap(), stage(&target("c"), b"C").ok().unwrap()];

    assert!(matches!(commit(&staged), Err(Stop::Handover(_))));
    assert!(!target("c").exists());
    assert!(staged.iter().all(|file| !file.temporary.exists()), "no temporary file is left");

    let _ = fs::remove_dir_all(&directory);
}

#[test]
fn a_file_that_cannot_be_staged_leaves_nothing_and_is_nodes() {
    let directory = scratch("stage");

    assert!(matches!(stage(&directory.join("missing").join("file"), b"x"), Err(Stop::Handover(_))));
    assert_eq!(fs::read_dir(&directory).unwrap().count(), 0);

    let _ = fs::remove_dir_all(&directory);
}

#[test]
fn a_redirect_whose_location_is_not_text_is_nodes() {
    let root = scratch("location");
    let cache = root.join("cache");
    let routes = BTreeMap::from([(
        "/osv-bloom/manifest.json".to_owned(),
        Route {
            headers: Some(BTreeMap::from([(
                "location".to_owned(),
                Value::String("/osv-bloom/caf\u{e9}.json".to_owned()),
            )])),
            status: Some(302),
            ..Route::default()
        },
    )]);
    let stub = serve(routes);
    let mirror = Mirror { client: client(), port: stub.port };
    let request = parse(&argv(&cache, &[])).unwrap();

    assert!(matches!(execute(&request, &mirror), Err(Stop::Handover(_))));
    assert_eq!(stub.seen.lock().unwrap().len(), 1, "the redirect is not followed");

    let _ = fs::remove_dir_all(&root);
}
