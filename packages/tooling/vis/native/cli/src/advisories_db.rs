//! What `vis advisories status` needs beyond its own module (`advisories_status.rs`): the flags of the shapes the binary
//! answers, the context it answers them in, and the JavaScript forms of numbers and times its output uses
//! (`toLocaleString`, `toFixed`, `Date.parse`).
//!
//! Both commands read the advisory database through `vis_core::advisories`, the code the Node path reaches through the
//! addon, so what is read or written is the same by construction; this crate only has to decide, before it touches the file,
//! whether Node would print and leave on disk exactly what it is about to.

use std::env;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::cache::flags;
use crate::node_context::config_context_is_native;
use crate::process::reason;
use crate::text::is_ascii_graphic;
use crate::vis_config::{self, ConfigState};

/// The flags of `advisories status` this crate reads.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Flags {
    pub(crate) db: String,
    pub(crate) json: bool,
}

/// The flags of a run, or `None` for a shape that is Node's. `args` is the full argv, so the first two words are the
/// command (`advisories status`).
///
/// `--db` is required: without it the handler resolves the cache directory through `findCacheDirSync`, which creates it.
/// Each flag is given once, as `--name value` or `--name=value`, with a value that does not start with a dash (the parser
/// would read it as another flag) and, for the path, is printable ASCII without spaces (pail wraps the path it prints, and
/// counts anything else differently). `--format` is `json` or `table`: any other word is the text output in Node, which
/// the binary does not claim.
pub(crate) fn parse(args: &[String]) -> Option<Flags> {
    let (mut db, mut format) = (None, None);
    let mut tokens = args.iter().skip(2);

    while let Some(token) = tokens.next() {
        let (name, inline) = flags::split(token);

        match name {
            "--db" => flags::take_value(&mut db, inline, &mut tokens)?,
            "--format" => flags::take_value(&mut format, inline, &mut tokens)?,
            _ => return None,
        }
    }

    let json = match format {
        None | Some("table") => false,
        Some("json") => true,
        Some(_) => return None,
    };

    Some(Flags { db: db.filter(|value| is_ascii_graphic(value))?.to_owned(), json })
}

/// The working directory and the config of a run Node would answer the way the binary does, or the reason it would not:
/// a unix CI run off a terminal at the root of a pnpm workspace with none of the settings that change what Node prints,
/// and a `vis.config` that is absent or a literal (Node still loads it, but nothing in it changes these commands except what
/// `sync` reads from it itself).
pub(crate) fn context() -> Result<(PathBuf, ConfigState), &'static str> {
    if !config_context_is_native() {
        return Err("not a CI run at the root of a pnpm workspace with default output");
    }

    let cwd = env::current_dir().map_err(|_| "the working directory is unreadable")?;
    let state = vis_config::read(&cwd);

    if vis_config::requires_node(&state) {
        return Err(crate::process::config_reason(&state, reason::CONFIG_NEEDS_NODE, reason::CONFIG_STATIC_NODE_ONLY));
    }

    Ok((cwd, state))
}

/// Whether `toLocaleString()` of a number in the default locale of the Node process is what en-US prints. ICU takes the
/// default locale from the first of `LC_ALL`, `LC_MESSAGES` and `LANG` that is set and not empty. The C locale and en-US
/// group digits by thousands with commas and write Latin digits; every other locale is Node's to print, small numbers
/// included (`ar_EG` has its own digits, `de_DE` groups with a dot, `en_IN` groups unevenly, `C@x` not at all).
pub(crate) fn number_locale_is_en_us() -> bool {
    locale_is_en_us(|name| env::var_os(name))
}

fn locale_is_en_us(lookup: impl Fn(&str) -> Option<OsString>) -> bool {
    match ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|name| lookup(name).filter(|value| !value.is_empty())) {
        None => true,
        Some(value) => matches!(
            value.to_str(),
            Some("C" | "POSIX" | "C.UTF-8" | "C.utf8" | "en_US" | "en_US.UTF-8" | "en_US.utf8" | "en_US.UTF8")
        ),
    }
}

/// `n.toLocaleString()` for an integer in en-US.
pub(crate) fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);

    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }

        text.push(digit);
    }

    text
}

/// `formatBytes` of `commands/advisories/status.ts`: `B`, `KB`, `MB` or `GB` over 1024 steps, one decimal below 10 (above
/// the first unit) and none otherwise, `toFixed` rounding ties up. `None` for the sizes where `Math.log(n) / Math.log(1024)`
/// can fall either side of the unit (the exact powers of 1024), which only Node's floating point settles.
///
/// `bytes` is at most `u32::MAX`: the addon clamps the size it hands to JavaScript to that.
pub(crate) fn format_bytes(bytes: u64) -> Option<String> {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];

    if bytes == 0 {
        return Some("0 B".to_owned());
    }

    if bytes.is_power_of_two() && bytes.trailing_zeros() > 0 && bytes.trailing_zeros().is_multiple_of(10) {
        return None;
    }

    let exponent = ((bytes.ilog2() / 10) as usize).min(UNITS.len() - 1);
    let divisor = 1u64 << (10 * exponent);

    // `toFixed` takes the integer n with n / 10^digits closest to the value and the larger one of two; the value is
    // exact (a quotient by a power of two), so that is a round half up on the integer quotient.
    let half_up = |scaled: u64| -> u64 { (scaled * 2 + divisor) / (divisor * 2) };

    let text = if exponent > 0 && bytes < 10 * divisor {
        let tenths = half_up(bytes * 10);

        format!("{}.{}", tenths / 10, tenths % 10)
    } else {
        half_up(bytes).to_string()
    };

    Some(format!("{text} {}", UNITS[exponent]))
}

/// Milliseconds since the epoch, as `Date.now()`.
pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

/// `Date.parse(iso)` in milliseconds for the one form the ingest writes, `YYYY-MM-DDTHH:MM:SSZ`, with real calendar
/// values. `None` for any other text, which the JavaScript parser may accept or refuse in ways only it knows.
pub(crate) fn parse_iso_seconds(iso: &str) -> Option<i64> {
    let bytes = iso.as_bytes();

    if bytes.len() != 20 || iso.len() != iso.chars().count() {
        return None;
    }

    let number = |from: usize, to: usize| -> Option<i64> {
        let digits = &iso[from..to];

        digits.bytes().all(|byte| byte.is_ascii_digit()).then(|| digits.parse().ok()).flatten()
    };

    let separators = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':'), (19, b'Z')];

    if separators.iter().any(|(index, byte)| bytes[*index] != *byte) {
        return None;
    }

    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let month_days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

    if !(1..=12).contains(&month)
        || day < 1
        || day > month_days[month as usize - 1]
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }

    Some((days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second) * 1000)
}

/// The day count since 1970-01-01 of a civil date (the inverse of `vis_core::date::civil_from_days`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;

    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn a_status_run_needs_a_database_path_and_takes_only_the_format() {
        let flags = parse(&argv(&["advisories", "status", "--db", "a/db.sqlite", "--format=json"])).unwrap();

        assert_eq!((flags.db.as_str(), flags.json), ("a/db.sqlite", true));
        assert!(
            parse(&argv(&["advisories", "status", "--db", "x", "--format", "table"])).is_some_and(|flags| !flags.json)
        );

        for words in [
            &["advisories", "status"][..],
            &["advisories", "status", "--db", "x", "--force"],
            &["advisories", "status", "--db", "x", "--ecosystem", "npm"],
            &["advisories", "status", "--db", "x", "--db", "y"],
            &["advisories", "status", "--db", "x", "--format", "json", "--format", "json"],
            &["advisories", "status", "--db", "x", "--format", "yaml"],
            &["advisories", "status", "--db", "x", "--format", "JSON"],
            &["advisories", "status", "--db", "x", "--format"],
            &["advisories", "status", "--db", "x", "extra"],
            &["advisories", "status", "--db", "x", "--bogus"],
            &["advisories", "status", "--db", "a b"],
            &["advisories", "status", "--db", "caf\u{e9}"],
            &["advisories", "status", "--db", "-x"],
            &["advisories", "status", "--db", ""],
            &["advisories", "status", "--db"],
        ] {
            assert_eq!(parse(&argv(words)), None, "{words:?}");
        }
    }

    #[test]
    fn digits_group_in_threes() {
        for (number, text) in
            [(0, "0"), (999, "999"), (1000, "1,000"), (123_456, "123,456"), (4_294_967_295, "4,294,967,295")]
        {
            assert_eq!(grouped(number), text);
        }
    }

    #[test]
    fn sizes_print_the_way_the_handler_does() {
        // The values are the golden captures of the Node CLI (`status-golden.json`) and the rounding cases of `toFixed`.
        for (bytes, text) in [
            (0, "0 B"),
            (1, "1 B"),
            (1023, "1023 B"),
            (1025, "1.0 KB"),
            (1280, "1.3 KB"),
            (36_864, "36 KB"),
            (10_240 - 1, "10.0 KB"),
            (10_752, "11 KB"),
            (10 * 1024 + 511, "10 KB"),
            (1_310_720, "1.3 MB"),
            (11_010_048, "11 MB"),
            (4_294_967_295, "4.0 GB"),
        ] {
            assert_eq!(format_bytes(bytes).as_deref(), Some(text), "{bytes}");
        }

        // The exact powers are where `Math.log(n) / Math.log(1024)` is not trusted.
        for bytes in [1024, 1 << 20, 1 << 30] {
            assert_eq!(format_bytes(bytes), None);
        }
    }

    #[test]
    fn the_locale_gate_takes_en_us_and_the_c_locale_only() {
        let gate = |entries: &[(&str, &str)]| {
            locale_is_en_us(|name| {
                entries.iter().find(|(key, _)| *key == name).map(|(_, value)| OsString::from(*value))
            })
        };

        assert!(gate(&[]));
        assert!(gate(&[("LANG", "")]));
        assert!(gate(&[("LANG", "C")]));
        assert!(gate(&[("LANG", "en_US.UTF-8")]));
        assert!(gate(&[("LC_ALL", "C.UTF-8"), ("LANG", "de_DE")]));
        // The first of the three that is set and not empty decides.
        assert!(gate(&[("LC_ALL", ""), ("LC_MESSAGES", "en_US"), ("LANG", "de_DE")]));
        assert!(gate(&[("LC_ALL", "en_US.UTF-8"), ("LC_MESSAGES", "fr_FR"), ("LANG", "de_DE")]));
        assert!(!gate(&[("LC_ALL", "de_DE.UTF-8"), ("LANG", "en_US.UTF-8")]));

        for other in ["de_DE.UTF-8", "en_IN", "en_GB", "C@x", "ar_EG.UTF-8", "fa_IR", "POSIX.UTF-8"] {
            assert!(!gate(&[("LANG", other)]), "{other}");
        }
    }

    #[test]
    fn the_ingest_timestamp_is_read_as_javascript_reads_it() {
        assert_eq!(parse_iso_seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso_seconds("2024-01-15T12:34:56Z"), Some(1_705_322_096_000));
        assert_eq!(parse_iso_seconds("2024-02-29T00:00:00Z"), Some(1_709_164_800_000));
        assert_eq!(parse_iso_seconds("1969-12-31T23:59:59Z"), Some(-1000));

        for text in [
            "",
            "yesterday",
            "2024-02-30T00:00:00Z",
            "2023-02-29T00:00:00Z",
            "2024-13-01T00:00:00Z",
            "2024-01-01T24:00:00Z",
            "2024-01-01T00:60:00Z",
            "2024-01-01 00:00:00Z",
            "2024-01-01T00:00:00.000Z",
            "2024-01-01T00:00:00+00:00",
            "2024-01-01T00:00:00",
            "+024-01-01T00:00:00Z",
        ] {
            assert_eq!(parse_iso_seconds(text), None, "{text}");
        }
    }
}
