//! `vis advisories status --db <path> [--format json|table]` — the native fast path.
//!
//! Mirrors the Node handler (`src/commands/advisories/status.ts`): it reads the advisory database read-only and prints the
//! path, the schema version, the size and one row per ecosystem, as a JSON document or as pail blocks. The read is the
//! shared `vis_core::advisories::status` that the Node path reaches through the addon, so the two see the same rows.
//!
//! The binary answers only what it reproduces byte for byte and hands everything else to Node before it prints anything:
//!
//! - the flags of [`crate::advisories_db::parse`]; without `--db` the handler resolves the cache directory and creates it;
//! - the quiet context of the other commands that print pail blocks (see [`crate::advisories_db::context`]);
//! - a database that cannot be read the way Node reads it: any SQLite failure (a corrupt or empty file, a lock, a missing
//!   table, a path that is a directory) is a stack trace in Node that names the installed bundle, so it is Node's. The
//!   read waits for no lock, so a locked database is handed over at once and Node waits for it only once;
//! - text output that this module cannot lay out the way pail does: a colour, a name, a time or an ETag outside the
//!   printable ASCII the layout counts exactly, a time that is not the form the ingest writes, any locale but en-US or C
//!   (it decides the digits of a count), and a size that sits on a power of 1024.
//!
//! A database that is absent is answered too: nothing is created for it. Reading a database in WAL mode, which is how the
//! ingest leaves every database, creates its `-wal` and `-shm` files when they are not there, even read-only, and that
//! happens before the output can be judged; a run handed to Node after it leaves the files Node's own read leaves too,
//! and the parity suite compares the files of both sides.

use std::ffi::OsString;
use std::process::exit;
use std::time::Duration;

use serde_json::json;
use vis_core::advisories::{status_waiting, DbStatus};

use crate::advisories_db::{
    context, format_bytes, grouped, now_ms, number_locale_is_en_us, parse, parse_iso_seconds, Flags,
};
use crate::output::{write_streams, Output};
use crate::pail::{Layout, Level};
use crate::text::is_ascii_printable;

/// The widest number the addon hands to JavaScript: its `u32` fields are clamped to it.
const JS_LIMIT: u64 = u32::MAX as u64;

/// Answers `vis advisories status --db <path>` natively or hands the whole invocation to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    match answer(args) {
        Ok(output) => {
            write_streams("advisories status", &output.stdout, &output.stderr);

            exit(0)
        }
        Err(reason) => crate::process::delegate_because(&reason, crate::process::Kind::of(&reason), raw_args),
    }
}

fn answer(args: &[String]) -> Result<Output, String> {
    let flags = parse(args, false).ok_or("not `advisories status --db <path>` with only --format json|table")?;

    context(false).map_err(str::to_owned)?;

    // The JSON document is plain text; the table is a run of pail blocks, which needs a layout and no colour.
    let layout = if flags.json {
        None
    } else {
        Some(
            Layout::detect(args)
                .filter(|layout| !layout.colour)
                .ok_or("pail's layout is not decided by the environment, or colour is on")?,
        )
    };

    let status = status_waiting(&flags.db, Some(Duration::ZERO))
        .map_err(|error| format!("the database cannot be read the way Node reads it: {error}"))?;

    render(&flags, &status, layout, now_ms()).ok_or_else(|| "the table cannot be laid out the way pail does".to_owned())
}

/// The output of a run for `status`: JSON when `layout` is `None`, else the table.
fn render(flags: &Flags, status: &DbStatus, layout: Option<Layout>, now: i64) -> Option<Output> {
    let size = status.size_bytes.min(JS_LIMIT);

    match layout {
        None => Some(Output {
            stdout: format!("{}\n", serde_json::to_string_pretty(&document(flags, status, size)).ok()?),
            ..Output::default()
        }),
        Some(layout) => table(&flags.db, status, size, layout, now),
    }
}

/// `JSON.stringify({ dbPath, ecosystems, exists, schemaVersion, sizeBytes }, undefined, 2)`; the keys are in
/// alphabetical order, which is the order the handler writes them and the order `serde_json` keeps.
fn document(flags: &Flags, status: &DbStatus, size: u64) -> serde_json::Value {
    let ecosystems: Vec<_> = status
        .ecosystems
        .iter()
        .map(|ecosystem| {
            json!({
                "advisoryCount": ecosystem.advisory_count.min(JS_LIMIT),
                "lastSyncIso": ecosystem.last_sync_iso,
                "manifestEtag": ecosystem.manifest_etag,
                "name": ecosystem.name,
            })
        })
        .collect();

    json!({
        "dbPath": flags.db,
        "ecosystems": ecosystems,
        "exists": status.exists,
        "schemaVersion": status.schema_version,
        "sizeBytes": size,
    })
}

/// The pail blocks of the table output, in the order the handler logs them.
fn table(db: &str, status: &DbStatus, size: u64, layout: Layout, now: i64) -> Option<Output> {
    let mut output = Output::default();
    let mut say = |level: Level, message: &str| -> Option<()> {
        let block = layout.block_report(level, message)?;

        if level.to_stderr() {
            output.stderr.push_str(&block)
        } else {
            output.stdout.push_str(&block)
        }

        Some(())
    };

    say(Level::Info, &format!("DB: {db}"))?;

    if !status.exists {
        say(Level::Warning, "No advisory DB yet. Run vis advisories sync to populate.")?;

        return Some(output);
    }

    say(Level::Info, &format!("Schema: v{}   Size: {}", status.schema_version, format_bytes(size)?))?;

    if status.ecosystems.is_empty() {
        say(Level::Warning, "DB exists but contains no ecosystems. Run `vis advisories sync`.")?;

        return Some(output);
    }

    say(Level::Info, "")?;
    say(Level::Info, "Ecosystem    Advisories   Last sync           ETag")?;
    say(Level::Info, "──────────   ──────────   ─────────────────   ──────")?;

    for ecosystem in &status.ecosystems {
        let count = ecosystem.advisory_count.min(JS_LIMIT);

        // Every digit the count prints is the locale's: `ar_EG` writes a small number in its own digits too.
        if !number_locale_is_en_us() {
            return None;
        }

        let last = format!("{} ({})", or_never(&ecosystem.last_sync_iso), relative(&ecosystem.last_sync_iso, now)?);
        let etag = ecosystem.manifest_etag.as_deref().unwrap_or("—");

        // `padEnd` and `padStart` count UTF-16 units and the layout counts columns, which agree for printable ASCII. An
        // ETag is printed unpadded, but pail breaks a token of wide or box-drawing characters differently.
        let printable = |text: &str| is_ascii_printable(text);

        if !printable(&ecosystem.name)
            || !printable(&ecosystem.last_sync_iso)
            || !ecosystem.manifest_etag.as_deref().is_none_or(printable)
        {
            return None;
        }

        say(Level::Info, &format!("{:<10}   {:>10}   {last:<19}   {etag}", ecosystem.name, grouped(count)))?;
    }

    Some(output)
}

/// `iso || "never"`.
fn or_never(iso: &str) -> &str {
    if iso.is_empty() {
        "never"
    } else {
        iso
    }
}

/// `formatRelative(iso)`: the age of a time the ingest wrote. `None` for a text only JavaScript's `Date.parse` can judge.
fn relative(iso: &str, now: i64) -> Option<String> {
    if iso.is_empty() {
        return Some("never".to_owned());
    }

    let delta = now - parse_iso_seconds(iso)?;

    if delta < 0 {
        return Some(iso.to_owned());
    }

    let minutes = delta / 60_000;

    Some(if minutes < 1 {
        "just now".to_owned()
    } else if minutes < 60 {
        format!("{minutes}m ago")
    } else if minutes / 60 < 24 {
        format!("{}h ago", minutes / 60)
    } else {
        format!("{}d ago", minutes / 60 / 24)
    })
}

#[cfg(test)]
mod tests {
    use serde_json::Value;
    use vis_core::advisories::EcosystemStatus;

    use super::*;

    const GOLDEN: &str = include_str!("../tests/fixtures/advisories/status-golden.json");

    fn ecosystem(name: &str, count: u64, last: &str, etag: Option<&str>) -> EcosystemStatus {
        EcosystemStatus {
            name: name.to_owned(),
            advisory_count: count,
            last_sync_iso: last.to_owned(),
            manifest_etag: etag.map(str::to_owned),
        }
    }

    /// The database of the golden scenarios `current` and `current-json`: two ecosystems, schema 2, 36 KiB.
    fn current() -> DbStatus {
        DbStatus {
            exists: true,
            schema_version: 2,
            size_bytes: 36_864,
            ecosystems: vec![
                ecosystem("PyPI", 5, "2024-01-01T00:00:00Z", Some("\"abc\"")),
                ecosystem("npm", 123_456, "2024-06-01T12:34:56Z", Some("\"0123456789abcdef0123456789abcdef\"")),
            ],
        }
    }

    fn flags(db: &str, json: bool) -> Flags {
        Flags { db: db.to_owned(), json, ..Flags::default() }
    }

    /// What the golden run printed on `stream`, with the root of its workspace named `<ROOT>`.
    fn golden(scenario: &str, stream: &str) -> String {
        let document: Value = serde_json::from_str(GOLDEN).unwrap();

        document[scenario][stream].as_str().unwrap().to_owned()
    }

    /// The same text with what depends on the clock replaced the way the golden capture replaced it.
    fn masked(text: &str) -> String {
        let mut lines = Vec::new();

        for line in text.split('\n') {
            let line = match line.split_once(' ') {
                Some((clock, rest)) if clock.len() == 8 && clock.as_bytes()[2] == b':' => format!("HH:MM:SS {rest}"),
                _ => line.to_owned(),
            };

            lines.push(line);
        }

        let text = lines.join("\n");
        let mut result = String::new();
        let mut rest = text.as_str();

        while let Some(open) = rest.find('(') {
            let after = &rest[open + 1..];
            let digits = after.chars().take_while(char::is_ascii_digit).count();

            if digits > 0 && after[digits..].starts_with("d ago)") {
                result.push_str(&rest[..open]);
                result.push_str("(Nd ago)");
                rest = &after[digits + "d ago)".len()..];
            } else {
                result.push_str(&rest[..=open]);
                rest = after;
            }
        }

        result.push_str(rest);

        result
    }

    /// A root long enough that the path wraps onto a line of its own, as it did in the captured runs.
    fn long_root() -> String {
        format!("/{}", "r".repeat(90))
    }

    fn run_table(status: &DbStatus, root: &str) -> Output {
        let layout = Layout { width: 80, colour: false };
        let now = parse_iso_seconds("2026-12-24T00:00:00Z").unwrap();
        let output = render(&flags(&format!("{root}/cache/db.sqlite"), false), status, Some(layout), now).unwrap();

        Output {
            stdout: output.stdout.replace(root, "<ROOT>"),
            stderr: output.stderr.replace(root, "<ROOT>"),
            exit_code: 0,
        }
    }

    #[test]
    fn the_table_is_what_node_printed_for_two_ecosystems() {
        let output = run_table(&current(), &long_root());

        assert_eq!(masked(&output.stdout), golden("current", "stdout"));
        assert_eq!(output.stderr, "");
    }

    #[test]
    fn a_database_without_ecosystems_warns_on_stderr() {
        let status = DbStatus { exists: true, schema_version: 2, size_bytes: 36_864, ecosystems: Vec::new() };
        let output = run_table(&status, &long_root());

        assert_eq!(masked(&output.stdout), golden("no-ecosystems", "stdout"));
        assert_eq!(masked(&output.stderr), golden("no-ecosystems", "stderr"));
    }

    #[test]
    fn a_missing_database_prints_the_path_and_the_hint() {
        let status = DbStatus { exists: false, schema_version: 0, size_bytes: 0, ecosystems: Vec::new() };
        let output = run_table(&status, &long_root());

        assert_eq!(masked(&output.stdout), golden("missing", "stdout"));
        assert_eq!(masked(&output.stderr), golden("missing", "stderr"));
    }

    #[test]
    fn the_rows_that_have_no_etag_or_no_sync_time_print_a_dash_and_never() {
        let cases = [
            ("no-etag", ecosystem("npm", 10, "2024-06-01T12:34:56Z", None)),
            ("never-synced", ecosystem("npm", 10, "", None)),
            ("ecosystem-only-junk-row", ecosystem("npm", 0, "", None)),
            ("long-ecosystem-name", ecosystem("a-very-long-ecosystem-name", 1, "2024-06-01T12:34:56Z", None)),
        ];

        for (scenario, row) in cases {
            let status = DbStatus { exists: true, schema_version: 2, size_bytes: 36_864, ecosystems: vec![row] };

            assert_eq!(masked(&run_table(&status, &long_root()).stdout), golden(scenario, "stdout"), "{scenario}");
        }
    }

    #[test]
    fn a_time_in_the_future_prints_as_typed() {
        let status = DbStatus {
            exists: true,
            schema_version: 2,
            size_bytes: 36_864,
            ecosystems: vec![ecosystem("npm", 10, "2999-01-01T00:00:00Z", None)],
        };

        assert_eq!(masked(&run_table(&status, &long_root()).stdout), golden("future-date", "stdout"));
    }

    #[test]
    fn the_json_document_is_what_node_printed() {
        let output = render(&flags("<ROOT>/cache/db.sqlite", true), &current(), None, 0).unwrap();

        assert_eq!(output.stdout, golden("current-json", "stdout"));

        let missing = DbStatus { exists: false, schema_version: 0, size_bytes: 0, ecosystems: Vec::new() };

        assert_eq!(
            render(&flags("<ROOT>/cache/db.sqlite", true), &missing, None, 0).unwrap().stdout,
            golden("missing-json", "stdout")
        );
    }

    #[test]
    fn a_count_past_what_the_addon_hands_to_javascript_is_clamped() {
        let status = DbStatus {
            exists: true,
            schema_version: 2,
            size_bytes: 36_864,
            ecosystems: vec![ecosystem("npm", 5_000_000_000, "2024-06-01T12:34:56Z", None)],
        };

        assert_eq!(
            render(&flags("<ROOT>/cache/db.sqlite", true), &status, None, 0).unwrap().stdout,
            golden("count-big", "stdout")
        );
    }

    #[test]
    fn what_the_layout_cannot_count_is_node_s() {
        let layout = Layout { width: 80, colour: false };
        let row = |name: &str, last: &str, etag: Option<&str>| DbStatus {
            exists: true,
            schema_version: 2,
            size_bytes: 36_864,
            ecosystems: vec![ecosystem(name, 1, last, etag)],
        };
        let table = |status: &DbStatus| render(&flags("a", false), status, Some(layout), 0);

        assert!(table(&row("npm", "2024-06-01T12:34:56Z", None)).is_some());
        // A name or an ETag outside printable ASCII, and times only `Date.parse` can read.
        assert!(table(&row("n\u{e9}m", "2024-06-01T12:34:56Z", None)).is_none());
        assert!(table(&row("npm", "2024-06-01T12:34:56Z", Some("\u{e9}"))).is_none());
        // An ETag of the symbols the layout does know the width of, which pail breaks differently inside a token.
        for etag in ["\u{2014}\u{2014}", "\u{2192}", "\u{2500}\u{2500}", "\u{2717}"] {
            assert!(table(&row("npm", "2024-06-01T12:34:56Z", Some(etag))).is_none(), "{etag}");
        }
        assert!(table(&row("npm", "yesterday", None)).is_none());
        assert!(table(&row("npm", "2024-06-01", None)).is_none());
        // A size on a power of 1024 is where `Math.log` is not trusted.
        let mut status = row("npm", "2024-06-01T12:34:56Z", None);

        status.size_bytes = 1 << 20;
        assert!(table(&status).is_none());
    }

    #[test]
    fn the_age_of_a_sync_counts_in_the_unit_the_handler_picks() {
        let then = parse_iso_seconds("2024-01-01T00:00:00Z").unwrap();
        let after = |milliseconds: i64| relative("2024-01-01T00:00:00Z", then + milliseconds);

        assert_eq!(after(0).as_deref(), Some("just now"));
        assert_eq!(after(59_999).as_deref(), Some("just now"));
        assert_eq!(after(60_000).as_deref(), Some("1m ago"));
        assert_eq!(after(59 * 60_000 + 59_999).as_deref(), Some("59m ago"));
        assert_eq!(after(3_600_000).as_deref(), Some("1h ago"));
        assert_eq!(after(23 * 3_600_000 + 3_599_999).as_deref(), Some("23h ago"));
        assert_eq!(after(24 * 3_600_000).as_deref(), Some("1d ago"));
        assert_eq!(after(-1).as_deref(), Some("2024-01-01T00:00:00Z"));
        assert_eq!(relative("", 0).as_deref(), Some("never"));
        assert_eq!(relative("garbage", 0), None);
    }
}
