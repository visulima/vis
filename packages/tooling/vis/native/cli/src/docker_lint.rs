//! `vis docker lint [file] [--json]` — the native fast path.
//!
//! The Node handler (`lintExecute` in `src/commands/docker/handler.ts`, with `runDockerLint` and `runHadolint`) does
//! not hand the terminal to `hadolint`. It finds the Dockerfile, looks for `hadolint` on `PATH`, runs
//! `hadolint --format json --no-fail <file>` with stdin ignored and both output streams piped, parses the JSON array
//! that comes back, and prints a report of its own (or the findings as JSON with `--json`). `hadolint` exits 0 with
//! `--no-fail`, whatever it found, and the exit status of the run is 1 only when a finding has the level `error`.
//! This module runs the same child with the same arguments, working directory and environment (the one Node's startup leaves, see
//! [`node_environment`]), and prints the same report.
//!
//! The run goes to Node, before anything is printed and before `hadolint` is started, whenever one of these holds:
//!
//! - the arguments are anything but `--json` once and at most one plain path (`--fix` writes the Dockerfile, `--install`
//!   downloads `hadolint`, `--config` is the config loader's global option, and a second path is Node's list);
//! - the context is not the one the other read-only commands answer (see [`crate::docker`]), the colour of the Node
//!   CLI cannot be told, or the environment is not one [`node_environment`] can reproduce (no `VIS_VERSION`, a value that
//!   is not text);
//! - the path is not one whose text Node and this module read the same way (plain ASCII segments, no `%` problem, not
//!   empty), or the file it names is not a regular file this process can see;
//! - `hadolint` is not found on `PATH` the way Node's search and the kernel's agree on (an empty or relative entry, a
//!   `..` segment, a first match that is not an executable regular file that starts as a program). A missing
//!   `hadolint` is Node's too: it may use a downloaded copy, ask to download one, or print its notice.
//!
//! A Dockerfile that is not there is answered here: Node prints one line on stderr and exits 1 without looking for
//! `hadolint`.
//!
//! What `hadolint` prints cannot be known before it ran, so a few shapes are handed over after the child has exited and
//! nothing has been printed: output Node reports with an error and a stack trace that names its bundle (output that is
//! not JSON, nothing on stdout and something on stderr, a child that cannot be started), and findings this module does
//! not render byte for byte (a field of another type, a missing or extra field, a text that is not printable ASCII,
//! a document Node may cut short on a pipe). `hadolint` is a linter run with `--no-fail`: it reads the Dockerfile and
//! changes nothing, so Node runs it once more and prints what it makes of it.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{exit, Command, Stdio};

use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::clap_tree::{self, Outcome};
use crate::collation::{collate, root_collation};
use crate::docker::{docker_context, plain_relative, Context};
use crate::output::{node_may_cut_short, write_streams};
use crate::run::child_env::node_environment;
use crate::term::{piped_stdout_colour_level, Style};
use crate::text::is_ascii_printable;

/// The executable Node looks for on `PATH` and starts.
const HADOLINT: &str = "hadolint";

/// The patterns `src/util/hadolint/fixers.ts` can rewrite; a finding with one of them is marked `(fixable)`.
const AUTOFIXABLE_CODES: [&str; 4] = ["DL3014", "DL3015", "DL3020", "DL3027"];

/// Node's ceiling for an integer it prints as it was written (`Number.MAX_SAFE_INTEGER`).
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// What the arguments ask for.
struct Request {
    json: bool,
    path: Option<String>,
}

/// The request of the arguments after `docker lint`, or `None` for any other shape.
fn parse(args: &[String]) -> Option<Request> {
    let tokens = args.get(2..)?;

    // What follows a `--` is read by Node's parser in a way the tree does not model.
    if tokens.iter().any(|token| token == "--") {
        return None;
    }

    // A tolerant command: a token the tree does not know is `Passthrough`, and a second path is one too.
    let Outcome::Parsed(parsed) = clap_tree::parse(&["docker", "lint"], tokens) else { return None };

    if !parsed.passed().iter().all(|id| matches!(*id, "json" | "positional:file")) {
        return None;
    }

    Some(Request { json: parsed.flag("json"), path: parsed.positionals("file").first().map(|file| (*file).to_owned()) })
}

/// The path a Dockerfile argument names, the way `join(root, file)` and `isAbsolute` of `@visulima/path` read it: an
/// absolute path as it is, a relative one below `root`. `None` for a path those would normalise or read otherwise.
fn target_of(root: &Path, file: &str) -> Option<PathBuf> {
    // Starts with a letter, a dot, a slash or an underscore: not a number or a dash-led word the parser reads otherwise.
    if !file.bytes().next().is_some_and(|byte| byte.is_ascii_alphabetic() || matches!(byte, b'.' | b'/' | b'_')) {
        return None;
    }

    if !is_ascii_printable(file) || file.contains('\\') {
        return None;
    }

    // `isAbsolute` of `@visulima/path` takes `C:/x` for an absolute path on every system, so Node leaves it as it is.
    if file.as_bytes().get(1) == Some(&b':') {
        return None;
    }

    match file.strip_prefix('/') {
        Some(rest) => (!rest.is_empty() && rest.split('/').all(|segment| !matches!(segment, "" | "." | "..")))
            .then(|| PathBuf::from(file)),
        None => plain_relative(file).map(|relative| root.join(relative)),
    }
}

/// Whether the file starts as a program the kernel runs itself: a `#!` line, or the magic of an ELF or Mach-O image.
/// A file with neither goes through `sh` in some `exec` libraries and fails in others.
fn starts_as_program(path: &Path) -> bool {
    let mut head = [0_u8; 4];

    File::open(path).and_then(|mut file| file.read_exact(&mut head)).is_ok()
        && (head.starts_with(b"#!")
            || head == *b"\x7fELF"
            || matches!(
                head,
                [0xfe, 0xed, 0xfa, 0xce | 0xcf] | [0xce | 0xcf, 0xfa, 0xed, 0xfe] | [0xca, 0xfe, 0xba, 0xbe]
            ))
}

/// Whether the current user may execute the file.
fn executable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;

    let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };

    // SAFETY: `name` is a NUL-terminated string that outlives the call.
    unsafe { libc::access(name.as_ptr(), libc::X_OK) == 0 }
}

/// The `hadolint` Node starts: the first `PATH` entry that holds a file of that name (`existsSync`, which follows
/// links), provided that is also the one the kernel's search starts. `None` for a `PATH` where the two could part:
/// an entry that is empty (the current directory to `exec`, skipped by Node), relative, or has a `..` segment, and a
/// first match that is no executable regular file that starts as a program.
fn find_hadolint(path: &OsStr) -> Option<PathBuf> {
    for entry in path.to_str()?.split(':') {
        if !entry.starts_with('/') || entry.split('/').any(|segment| segment == "..") {
            return None;
        }

        // The kernel's search joins the entry and the name with a slash and nothing else, so `$0` of a script keeps a trailing slash.
        let candidate = PathBuf::from(format!("{entry}/{HADOLINT}"));

        if !candidate.exists() {
            continue;
        }

        let metadata = fs::metadata(&candidate).ok()?;

        return (metadata.is_file()
            && metadata.mode() & 0o111 != 0
            && executable(&candidate)
            && starts_as_program(&candidate))
        .then_some(candidate);
    }

    None
}

/// `JSON.stringify`'s text for a string of printable ASCII.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Error,
    Warning,
    Info,
    Style,
}

impl Level {
    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "error" => Self::Error,
            "warning" => Self::Warning,
            "info" => Self::Info,
            "style" => Self::Style,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
            Self::Style => "style",
        }
    }

    /// `LEVEL_RANK`.
    fn rank(self) -> u8 {
        match self {
            Self::Error => 0,
            Self::Warning => 1,
            Self::Info => 2,
            Self::Style => 3,
        }
    }
}

/// The six keys of a finding, which `--json` prints in the order `hadolint` wrote them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Code,
    Column,
    File,
    Level,
    Line,
    Message,
}

impl Key {
    fn name(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Column => "column",
            Self::File => "file",
            Self::Level => "level",
            Self::Line => "line",
            Self::Message => "message",
        }
    }
}

/// A finding of the exact shape this module prints: each of the six keys once, no other, with the types Node reads.
struct Finding {
    order: Vec<Key>,
    code: String,
    column: u64,
    file: String,
    level: Level,
    line: u64,
    message: String,
}

struct FindingVisitor;

impl<'de> Visitor<'de> for FindingVisitor {
    type Value = Finding;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a finding")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Finding, A::Error> {
        let mut order = Vec::new();
        let (mut code, mut column, mut file, mut level, mut line, mut message) = (None, None, None, None, None, None);

        while let Some(name) = map.next_key::<String>()? {
            let key = match name.as_str() {
                "code" => Key::Code,
                "column" => Key::Column,
                "file" => Key::File,
                "level" => Key::Level,
                "line" => Key::Line,
                "message" => Key::Message,
                _ => return Err(de::Error::custom("a field the report does not show")),
            };

            if order.contains(&key) {
                return Err(de::Error::custom("a field given twice"));
            }

            order.push(key);

            match key {
                Key::Code => code = Some(map.next_value::<String>()?),
                Key::Column => column = Some(map.next_value::<u64>()?),
                Key::File => file = Some(map.next_value::<String>()?),
                Key::Level => {
                    level =
                        Some(Level::parse(&map.next_value::<String>()?).ok_or_else(|| de::Error::custom("a level"))?)
                }
                Key::Line => line = Some(map.next_value::<u64>()?),
                Key::Message => message = Some(map.next_value::<String>()?),
            }
        }

        let missing = || de::Error::custom("a missing field");

        Ok(Finding {
            order,
            code: code.ok_or_else(missing)?,
            column: column.ok_or_else(missing)?,
            file: file.ok_or_else(missing)?,
            level: level.ok_or_else(missing)?,
            line: line.ok_or_else(missing)?,
            message: message.ok_or_else(missing)?,
        })
    }
}

impl<'de> Deserialize<'de> for Finding {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(FindingVisitor)
    }
}

impl Finding {
    /// Whether every text is printable ASCII (so `padEnd`, the sort and the JSON escapes agree with Node's) and every
    /// number is one Node prints as it is written.
    fn is_plain(&self) -> bool {
        [&self.code, &self.file, &self.message].into_iter().all(|text| is_ascii_printable(text))
            && self.line <= MAX_SAFE_INTEGER
            && self.column <= MAX_SAFE_INTEGER
    }

    fn fixable(&self) -> bool {
        AUTOFIXABLE_CODES.contains(&self.code.as_str())
    }
}

/// The findings in the JSON `hadolint` wrote, `None` for output this module does not render.
///
/// Node reads the text as UTF-8 piece by piece, so only ASCII is read the same way whatever the pieces are. Blank
/// output (white space is the six characters `trim` strips) and any JSON that is not an array are no findings.
fn findings_of(stdout: &[u8], stderr: &[u8]) -> Option<Vec<Finding>> {
    let blank = |bytes: &[u8]| bytes.iter().all(|byte| matches!(byte, b'\t' | b'\n' | 0x0b | 0x0c | b'\r' | b' '));

    if !stdout.is_ascii() || !stderr.is_ascii() {
        return None;
    }

    if blank(stdout) {
        // Node rejects with the text of stderr when it holds more than white space.
        return blank(stderr).then(Vec::new);
    }

    let text = std::str::from_utf8(stdout).ok()?;

    match serde_json::from_str::<Value>(text).ok()? {
        Value::Array(_) => {}
        // Valid JSON that is no array is "no findings".
        _ => return Some(Vec::new()),
    }

    let findings: Vec<Finding> = serde_json::from_str(text).ok()?;

    findings.iter().all(Finding::is_plain).then_some(findings)
}

/// The report, as Node's `renderFindings` and the summary print it.
fn report(findings: &mut [Finding], style: Style) -> String {
    let mut text = String::new();

    // Files are ordered by `localeCompare`; the caller has seen to it that `collate` agrees when they differ.
    findings.sort_by(|a, b| {
        let by_file = if a.file == b.file { Ordering::Equal } else { collate(&a.file, &b.file) };

        by_file
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.column.cmp(&b.column))
            .then_with(|| a.level.rank().cmp(&b.level.rank()))
    });

    let mut current = "";

    for finding in findings.iter() {
        if finding.file != current {
            current = &finding.file;
            text.push_str(&format!("\n{}\n", style.bold(current)));
        }

        let location = style.dim(&format!("{}:{}", finding.line, finding.column));
        let padded = format!("{:<7}", finding.level.name());
        let level = match finding.level {
            Level::Error => style.red(&padded),
            Level::Info => style.cyan(&padded),
            Level::Warning => style.yellow(&padded),
            Level::Style => style.dim(&padded),
        };
        let fixable = if finding.fixable() { style.dim(" (fixable)") } else { String::new() };

        text.push_str(&format!("  {location}  {level}  {}  {}{fixable}\n", style.cyan(&finding.code), finding.message));
    }

    let count = |level: Level| findings.iter().filter(|finding| finding.level == level).count();
    let total = findings.len();

    text.push_str(&format!(
        "\n{} issue{}: {}, {}, {}, {}\n",
        style.bold(&total.to_string()),
        if total == 1 { "" } else { "s" },
        style.red(&format!("{} error", count(Level::Error))),
        style.yellow(&format!("{} warning", count(Level::Warning))),
        style.cyan(&format!("{} info", count(Level::Info))),
        style.dim(&format!("{} style", count(Level::Style))),
    ));

    let fixable = findings.iter().filter(|finding| finding.fixable()).count();

    if fixable > 0 {
        text.push_str(&format!(
            "{}\n",
            style.dim(&format!("Run 'vis docker lint --fix' to auto-fix {fixable} of them."))
        ));
    }

    text
}

/// `JSON.stringify({ findings, fixed: 0 }, null, 2)` and its newline, the findings in the order they came and each
/// with its keys in the order `hadolint` wrote them.
fn json_report(findings: &[Finding]) -> String {
    if findings.is_empty() {
        return "{\n  \"findings\": [],\n  \"fixed\": 0\n}\n".to_owned();
    }

    let objects: Vec<String> = findings
        .iter()
        .map(|finding| {
            let fields: Vec<String> = finding
                .order
                .iter()
                .map(|key| {
                    let value = match key {
                        Key::Code => quoted(&finding.code),
                        Key::Column => finding.column.to_string(),
                        Key::File => quoted(&finding.file),
                        Key::Level => quoted(finding.level.name()),
                        Key::Line => finding.line.to_string(),
                        Key::Message => quoted(&finding.message),
                    };

                    format!("      \"{}\": {value}", key.name())
                })
                .collect();

            format!("    {{\n{}\n    }}", fields.join(",\n"))
        })
        .collect();

    format!("{{\n  \"findings\": [\n{}\n  ],\n  \"fixed\": 0\n}}\n", objects.join(",\n"))
}

/// What the run prints and the status it ends with.
struct Reply {
    stdout: String,
    stderr: String,
    exit_code: i32,
}

/// What `hadolint` has to be run on, decided before it is started.
enum Plan {
    /// The Dockerfile is not there: Node prints this and exits 1 without looking for `hadolint`.
    Missing(String),
    Lint {
        binary: PathBuf,
        target: PathBuf,
        environment: HashMap<String, String>,
        json: bool,
        style: Style,
    },
}

fn plan(args: &[String]) -> Option<Plan> {
    let request = parse(args)?;
    let cwd = env::current_dir().ok()?;
    let Context { root, .. } = docker_context(&cwd)?;

    // The root is part of every path printed or passed on, and Node reads it as text.
    if !root.to_str().is_some_and(is_ascii_printable) {
        return None;
    }

    let style = Style { colour: piped_stdout_colour_level(args)? > 0 };

    let target = match request.path.as_deref() {
        Some(file) => target_of(&root, file)?,
        None => root.join("Dockerfile"),
    };

    match fs::metadata(&target) {
        Ok(metadata) if metadata.is_file() => {}
        // A directory or a special file: Node hands it to `hadolint` all the same, and the binary leaves that to Node.
        Ok(_) => return None,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let place = request
                .path
                .as_deref()
                .map_or_else(|| format!(" in {}", root.display()), |file| format!(" at: {file}"));

            return Some(Plan::Missing(format!("No Dockerfile found{place}. Pass a path: vis docker lint <path>\n")));
        }
        Err(_) => return None,
    }

    // What `hadolint` inherits from the Node process.
    let environment = node_environment(&root)?;

    // Node resolves the program once, from the `PATH` it was started with.
    let binary = find_hadolint(&env::var_os("PATH")?)?;

    Some(Plan::Lint { binary, target, environment, json: request.json, style })
}

/// Runs `hadolint` as Node does and works out the reply, or `None` for output this module does not render.
fn lint(
    binary: &Path,
    target: &Path,
    environment: &HashMap<String, String>,
    json: bool,
    style: Style,
) -> Option<Reply> {
    let output = Command::new(binary)
        .arg0(HADOLINT)
        .args(["--format", "json", "--no-fail"])
        .arg(target)
        .env_clear()
        .envs(environment)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .ok()?;

    let mut findings = findings_of(&output.stdout, &output.stderr)?;

    if findings.iter().any(|finding| finding.file != findings[0].file) && !root_collation() {
        return None;
    }

    let has_error = findings.iter().any(|finding| finding.level == Level::Error);
    let stdout = if json {
        json_report(&findings)
    } else if findings.is_empty() {
        format!("{}\n", style.green("\u{2714} No Dockerfile issues found."))
    } else {
        report(&mut findings, style)
    };

    // Node's stdout on a pipe loses what the reader has not taken of a large document.
    if node_may_cut_short(stdout.len()) {
        return None;
    }

    Some(Reply { stdout, stderr: String::new(), exit_code: i32::from(has_error) })
}

/// Answers `vis docker lint` natively or hands the whole invocation to Node.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let reply = match plan(args) {
        Some(Plan::Missing(message)) => Some(Reply { stdout: String::new(), stderr: message, exit_code: 1 }),
        Some(Plan::Lint { binary, target, environment, json, style }) => {
            let reply = lint(&binary, &target, &environment, json, style);

            if reply.is_none() {
                crate::process::delegate_because(
                    "a `hadolint` answer the binary does not render (nothing is printed yet)",
                    crate::process::Kind::Parity,
                    raw_args,
                );
            }

            reply
        }
        None => None,
    };

    let Some(reply) = reply else {
        crate::process::delegate_because(
            "a `docker lint` shape the binary does not answer",
            crate::process::Kind::Parity,
            raw_args,
        )
    };

    write_streams("docker lint", &reply.stdout, &reply.stderr);

    exit(reply.exit_code);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(args: &[&str]) -> Vec<String> {
        ["docker", "lint"].iter().chain(args).map(|word| (*word).to_owned()).collect()
    }

    fn finding(order: &str) -> String {
        let fields = [
            ("code", "\"DL3006\""),
            ("column", "1"),
            ("file", "\"a/Dockerfile\""),
            ("level", "\"warning\""),
            ("line", "2"),
            ("message", "\"m\""),
        ];
        let body: Vec<String> = order
            .split(',')
            .map(|name| {
                let (key, value) = fields.iter().find(|(key, _)| *key == name).expect("a key");

                format!("\"{key}\":{value}")
            })
            .collect();

        format!("{{{}}}", body.join(","))
    }

    const PLAIN: Style = Style { colour: false };

    #[test]
    fn the_arguments_are_json_and_at_most_one_path() {
        for (given, json, path) in [
            (&[][..], false, None),
            (&["--json"], true, None),
            (&["apps/web/Dockerfile"], false, Some("apps/web/Dockerfile")),
            (&["--json", "Dockerfile.prod"], true, Some("Dockerfile.prod")),
            (&["Dockerfile", "--json", "--json"], true, Some("Dockerfile")),
        ] {
            let owned = words(given);
            let request = parse(&owned).unwrap_or_else(|| panic!("{given:?}"));

            assert_eq!((request.json, request.path.as_deref()), (json, path), "{given:?}");
        }

        for rejected in [
            &["--fix"][..],
            &["--install"],
            &["--config", "c.yaml"],
            &["--config=c.yaml"],
            &["--json=1"],
            &["--no-json"],
            &["a", "b"],
            &["--unknown"],
            &["--"],
            &["--", "Dockerfile"],
            &["--cwd", "x"],
            &["--debug"],
            &["-v"],
        ] {
            assert!(parse(&words(rejected)).is_none(), "{rejected:?}");
        }
    }

    #[test]
    fn a_path_is_joined_when_it_is_plain() {
        let root = Path::new("/ws");

        assert_eq!(target_of(root, "Dockerfile"), Some(PathBuf::from("/ws/Dockerfile")));
        assert_eq!(target_of(root, "./a/Dockerfile.prod"), Some(PathBuf::from("/ws/a/Dockerfile.prod")));
        assert_eq!(target_of(root, "/abs/Dockerfile"), Some(PathBuf::from("/abs/Dockerfile")));
        assert_eq!(target_of(root, "_x"), Some(PathBuf::from("/ws/_x")));

        for rejected in [
            "", "123", "-d", "a//b", "a/../b", "a/", "../x", "./", "/", "a/./b", "a b\\c", "é", "a\tb", "@x", "/a//b",
            "/a/..",
        ] {
            assert_eq!(target_of(root, rejected), None, "{rejected:?}");
        }
    }

    #[test]
    fn findings_are_read_only_when_the_report_shows_them_exactly() {
        assert!(findings_of(b"[]", b"").is_some_and(|found| found.is_empty()));
        assert_eq!(findings_of(b"[]\n", b"noise").map(|found| found.len()), Some(0));
        assert_eq!(findings_of(b"", b"").map(|found| found.len()), Some(0));
        assert_eq!(findings_of(b" \n\t\x0b\x0c\r", b" \n").map(|found| found.len()), Some(0));
        assert_eq!(findings_of(b"{\"a\":1}", b"").map(|found| found.len()), Some(0));
        assert_eq!(findings_of(b"null", b"").map(|found| found.len()), Some(0));
        assert_eq!(findings_of(b"12", b"").map(|found| found.len()), Some(0));

        let one = format!("[{}]", finding("code,column,file,level,line,message"));

        assert_eq!(findings_of(one.as_bytes(), b"").map(|found| found.len()), Some(1));

        let rejected: [(&[u8], &[u8]); 9] = [
            (b"", b"boom"),
            (b"", "é".as_bytes()),
            (b"not json", b""),
            (b"[1]", b""),
            (b"[", b""),
            ("[\"\u{e9}\"]".as_bytes(), b""),
            (b"\x0b[]", b""),
            (b"[{}]", b""),
            (b"[{\"code\":\"a\",\"column\":1,\"file\":\"f\",\"level\":\"bogus\",\"line\":1,\"message\":\"m\"}]", b""),
        ];

        for (stdout, stderr) in rejected {
            assert!(findings_of(stdout, stderr).is_none(), "{}", String::from_utf8_lossy(stdout));
        }
    }

    #[test]
    fn a_finding_with_another_field_type_count_or_text_is_not_rendered() {
        // A key the report does not show, and a key given twice.
        let extra = r#"{"code":"a","column":1,"extra":true,"file":"f","level":"info","line":1,"message":"m"}"#;

        assert!(findings_of(format!("[{extra}]").as_bytes(), b"").is_none());
        assert!(
            findings_of(format!("[{}]", finding("code,column,file,level,line,message,code")).as_bytes(), b"").is_none()
        );

        for bad in [
            r#"{"code":"a","column":1.0,"file":"f","level":"info","line":1,"message":"m"}"#,
            r#"{"code":"a","column":1e2,"file":"f","level":"info","line":1,"message":"m"}"#,
            r#"{"code":"a","column":-1,"file":"f","level":"info","line":1,"message":"m"}"#,
            r#"{"code":"a","column":1,"file":"f","level":"info","line":9007199254740992,"message":"m"}"#,
            r#"{"code":1,"column":1,"file":"f","level":"info","line":1,"message":"m"}"#,
            r#"{"code":"a","column":1,"file":"f","level":"info","line":1,"message":"line\nbreak"}"#,
            r#"{"code":"a","column":1,"file":"f","level":"Info","line":1,"message":"m"}"#,
            r#"{"code":"a","column":1,"file":null,"level":"info","line":1,"message":"m"}"#,
        ] {
            assert!(findings_of(format!("[{bad}]").as_bytes(), b"").is_none(), "{bad}");
        }
    }

    fn parsed(items: &[&str]) -> Vec<Finding> {
        findings_of(format!("[{}]", items.join(",")).as_bytes(), b"").expect("findings")
    }

    fn item(file: &str, line: u32, column: u32, level: &str, code: &str) -> String {
        format!(
            r#"{{"code":"{code}","column":{column},"file":"{file}","level":"{level}","line":{line},"message":"m {code}"}}"#
        )
    }

    #[test]
    fn the_report_sorts_groups_and_counts_like_node() {
        let mut found = parsed(&[
            &item("b/Dockerfile", 1, 1, "error", "DL3000"),
            &item("a/Dockerfile", 3, 1, "style", "DL3015"),
            &item("a/Dockerfile", 2, 5, "info", "SC1"),
            &item("a/Dockerfile", 2, 1, "warning", "DL3014"),
            &item("a/Dockerfile", 2, 1, "error", "DL4000"),
        ]);

        assert_eq!(
            report(&mut found, PLAIN),
            "\na/Dockerfile\n  2:1  error    DL4000  m DL4000\n  2:1  warning  DL3014  m DL3014 (fixable)\n  2:5  info     SC1  m SC1\n  3:1  style    DL3015  m DL3015 (fixable)\n\nb/Dockerfile\n  1:1  error    DL3000  m DL3000\n\n5 issues: 2 error, 1 warning, 1 info, 1 style\nRun 'vis docker lint --fix' to auto-fix 2 of them.\n"
        );
    }

    #[test]
    fn a_single_issue_is_singular_and_no_fixable_one_means_no_hint() {
        let mut found = parsed(&[&item("Dockerfile", 1, 1, "info", "DL3006")]);

        assert_eq!(
            report(&mut found, PLAIN),
            "\nDockerfile\n  1:1  info     DL3006  m DL3006\n\n1 issue: 0 error, 0 warning, 1 info, 0 style\n"
        );
    }

    #[test]
    fn colour_wraps_each_piece_as_the_node_report_does() {
        let mut found = parsed(&[&item("Dockerfile", 1, 1, "warning", "DL3014")]);

        assert_eq!(
            report(&mut found, Style { colour: true }),
            "\n\x1b[1mDockerfile\x1b[22m\n  \x1b[2m1:1\x1b[22m  \x1b[33mwarning\x1b[39m  \x1b[36mDL3014\x1b[39m  m DL3014\x1b[2m (fixable)\x1b[22m\n\n\x1b[1m1\x1b[22m issue: \x1b[31m0 error\x1b[39m, \x1b[33m1 warning\x1b[39m, \x1b[36m0 info\x1b[39m, \x1b[2m0 style\x1b[22m\n\x1b[2mRun 'vis docker lint --fix' to auto-fix 1 of them.\x1b[22m\n"
        );
    }

    #[test]
    fn the_json_keeps_the_order_of_the_findings_and_of_their_keys() {
        assert_eq!(json_report(&[]), "{\n  \"findings\": [],\n  \"fixed\": 0\n}\n");

        let found =
            parsed(&[&finding("line,message,code,level,file,column"), &finding("code,column,file,level,line,message")]);

        assert_eq!(
            json_report(&found),
            "{\n  \"findings\": [\n    {\n      \"line\": 2,\n      \"message\": \"m\",\n      \"code\": \"DL3006\",\n      \"level\": \"warning\",\n      \"file\": \"a/Dockerfile\",\n      \"column\": 1\n    },\n    {\n      \"code\": \"DL3006\",\n      \"column\": 1,\n      \"file\": \"a/Dockerfile\",\n      \"level\": \"warning\",\n      \"line\": 2,\n      \"message\": \"m\"\n    }\n  ],\n  \"fixed\": 0\n}\n"
        );
    }

    #[test]
    fn a_json_text_is_escaped_as_json_stringify_does() {
        assert_eq!(quoted("a\"b\\c %s"), "\"a\\\"b\\\\c %s\"");
    }

    #[test]
    fn hadolint_is_the_first_executable_program_on_a_plain_path() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let scratch = env::temp_dir().join(format!("vis-docker-lint-find-{}", std::process::id()));
        let (empty, script, plain, binary, shebangless, directory) = (
            scratch.join("empty"),
            scratch.join("script"),
            scratch.join("plain"),
            scratch.join("binary"),
            scratch.join("shebangless"),
            scratch.join("directory"),
        );

        for path in [&empty, &script, &plain, &binary, &shebangless, &directory.join("hadolint")] {
            fs::create_dir_all(path).expect("directory");
        }

        fs::remove_dir_all(binary.join("hadolint")).ok();
        fs::write(script.join("hadolint"), "#!/bin/sh\nexit 0\n").expect("script");
        fs::write(plain.join("hadolint"), "#!/bin/sh\nexit 0\n").expect("plain");
        fs::write(binary.join("hadolint"), b"\x7fELF\x02\x01").expect("binary");
        fs::write(shebangless.join("hadolint"), "echo hi\n").expect("shebangless");

        for path in [&script, &binary, &shebangless] {
            fs::set_permissions(path.join("hadolint"), fs::Permissions::from_mode(0o755)).expect("mode");
        }

        fs::set_permissions(plain.join("hadolint"), fs::Permissions::from_mode(0o644)).expect("mode");

        let find = |entries: &[&Path]| -> Option<PathBuf> {
            let joined = env::join_paths(entries).expect("PATH");

            find_hadolint(&joined)
        };

        assert_eq!(find(&[&empty, &script, &binary]), Some(script.join("hadolint")));
        assert_eq!(find(&[&binary]), Some(binary.join("hadolint")));
        // The first file of that name is the one Node starts, whether or not it can be.
        assert_eq!(find(&[&plain, &script]), None);
        assert_eq!(find(&[&shebangless, &script]), None);
        assert_eq!(find(&[&directory, &script]), None);
        assert_eq!(find(&[&empty]), None);
        assert_eq!(find(&[]), None);

        symlink(script.join("hadolint"), empty.join("hadolint")).expect("link");
        assert_eq!(find(&[&empty]), Some(empty.join("hadolint")));
        fs::remove_file(empty.join("hadolint")).expect("unlink");

        // A dangling link is not there, to either search.
        symlink(scratch.join("nowhere"), empty.join("hadolint")).expect("dangling");
        assert_eq!(find(&[&empty, &script]), Some(script.join("hadolint")));

        // An empty, relative or `..` entry ahead of any match is where the two searches can part ways.
        for path in
            [":/usr/bin", "/usr/bin:", "/usr/bin::/bin", "relative", &format!("{}/../script", scratch.display())]
        {
            assert_eq!(find_hadolint(OsStr::new(path)), None, "{path}");
        }

        assert_eq!(find_hadolint(OsStr::new("")), None);

        fs::remove_dir_all(&scratch).ok();
    }
}
