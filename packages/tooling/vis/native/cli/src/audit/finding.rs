//! One OSV record as the handler reads it: `mapOsvVuln` of `src/util/catalog/osv.ts` and the severity table of
//! `src/security/severity.ts`.
//!
//! The mapping is a pure function of the record, so it is reproduced for the shapes whose every step this crate knows
//! exactly. A record with a field of another type, a letter outside ASCII where `toUpperCase` would fold it, or a number
//! `Number.prototype.toString` writes in a form not covered here is `None`, and the run goes to Node. Node itself maps
//! such a record by throwing (a `catch` then turns the whole scan into an empty one) or by passing the value through;
//! neither is worth a second implementation.

use serde_json::{Map, Value};

use crate::js::is_js_whitespace;

/// `SecurityVulnerability["severity"]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Severity {
    Critical,
    High,
    Moderate,
    Low,
    Unknown,
}

impl Severity {
    /// `SEVERITY_ORDER` of `src/security/severity.ts`: lower is more severe.
    const fn level(self) -> u8 {
        match self {
            Self::Critical => 0,
            Self::High => 1,
            Self::Moderate => 2,
            Self::Low => 3,
            Self::Unknown => 4,
        }
    }

    /// `severityPassesFilter(severity, filter)`.
    pub(super) fn passes(self, filter: Level) -> bool {
        self.level() <= filter.0
    }

    /// `severityLabel`: the lowercase name CSAF, SARIF and JUnit print.
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::High => "high",
            Self::Moderate => "medium",
            Self::Low => "low",
            Self::Unknown => "none",
        }
    }

    /// The value of the `severity` field of a finding in the JSON report.
    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Critical => "CRITICAL",
            Self::High => "HIGH",
            Self::Moderate => "MODERATE",
            Self::Low => "LOW",
            Self::Unknown => "UNKNOWN",
        }
    }

    /// `severityToSarifLevel`.
    pub(super) const fn sarif_level(self) -> &'static str {
        match self {
            Self::Critical | Self::High => "error",
            Self::Moderate => "warning",
            Self::Low => "note",
            Self::Unknown => "none",
        }
    }

    /// `SEVERITY_TO_GITLAB`.
    pub(super) const fn gitlab(self) -> &'static str {
        match self {
            Self::Critical => "Critical",
            Self::High => "High",
            Self::Moderate => "Medium",
            Self::Low => "Low",
            Self::Unknown => "Unknown",
        }
    }

    /// `SEVERITY_TO_CVSS_LABEL` of the CSAF emitter.
    pub(super) const fn csaf_base(self) -> &'static str {
        match self {
            Self::Critical => "CRITICAL",
            Self::High => "HIGH",
            Self::Moderate => "MEDIUM",
            Self::Low => "LOW",
            Self::Unknown => "NONE",
        }
    }

    /// `SEVERITY_TO_FALLBACK_SCORE`.
    const fn fallback_score(self) -> f64 {
        match self {
            Self::Critical => 9.5,
            Self::High => 8.0,
            Self::Moderate => 5.5,
            Self::Low => 2.5,
            Self::Unknown => 0.0,
        }
    }
}

/// The level a `--severity` or `--fail-on` value stands for: `SEVERITY_ORDER[value.toUpperCase()] ?? MODERATE_LEVEL`.
/// `medium` is not a key of the table, so it reads as `MODERATE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Level(u8);

impl Level {
    /// The default of `--severity`.
    pub(super) const LOW: Self = Self(3);

    /// `None` for a value this crate does not take (only `low`, `medium`, `high` and `critical` are taken).
    pub(super) fn parse(value: &str) -> Option<Self> {
        match value {
            "critical" => Some(Self(0)),
            "high" => Some(Self(1)),
            "medium" => Some(Self(2)),
            "low" => Some(Self(3)),
            _ => None,
        }
    }
}

/// A finding after `mapOsvVuln`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Vuln {
    /// `vuln.aliases?.length ? vuln.aliases : undefined`: empty when `undefined`.
    pub(super) aliases: Vec<String>,
    /// `mapOsvCvss`: `Some(NaN)` when the score text starts with no number.
    pub(super) cvss: Option<f64>,
    pub(super) fixed: Vec<String>,
    pub(super) id: String,
    pub(super) severity: Severity,
    pub(super) summary: String,
}

impl Vuln {
    /// `cvssScore(vulnerability)` of `src/report/finding.ts`: the advisory's score when it is a finite number, the
    /// middle of its severity band otherwise.
    pub(super) fn score(&self) -> f64 {
        self.cvss.filter(|score| score.is_finite()).unwrap_or_else(|| self.severity.fallback_score())
    }
}

/// `Number.parseFloat(text)`, or `None` for a result this crate leaves to Node: an infinite one (`Infinity`, a
/// number that overflows) and one whose `toString` or `toFixed` is not the plain decimal form. `Some(NaN)` is an
/// answer: a text that does not start with a number.
fn parse_float(text: &str) -> Option<f64> {
    let text = text.trim_start_matches(is_js_whitespace);
    let bytes = text.as_bytes();
    let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));

    if text[end..].starts_with("Infinity") {
        return None;
    }

    let digits = |from: usize| bytes[from..].iter().take_while(|byte| byte.is_ascii_digit()).count();
    let whole = digits(end);

    end += whole;

    let mut fraction = 0;

    if bytes.get(end) == Some(&b'.') {
        fraction = digits(end + 1);

        if whole > 0 || fraction > 0 {
            end += 1 + fraction;
        }
    }

    if whole == 0 && fraction == 0 {
        return Some(f64::NAN);
    }

    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let exponent = digits(end + 1 + sign);

        if exponent > 0 {
            end += 1 + sign + exponent;
        }
    }

    let value: f64 = text[..end].parse().ok()?;

    // `toString` writes the plain decimal form up to 1e21; `toFixed` falls back to it from there too.
    (value.is_finite() && value.abs() < 1e21).then_some(value)
}

/// `(value).toFixed(1)` for a finite value of magnitude below 1e21: the larger of two equally near tenths, which
/// differs from Rust's round-half-even only when `value` is an odd multiple of a quarter.
pub(super) fn to_fixed_1(value: f64) -> String {
    let quarters = value.abs() * 4.0;

    if quarters.fract() == 0.0 && quarters % 2.0 == 1.0 {
        let tenths = (value.abs() * 10.0).floor() + 1.0;
        let sign = if value < 0.0 { "-" } else { "" };

        return format!("{sign}{}.{}", (tenths / 10.0).floor(), tenths % 10.0);
    }

    // `toFixed` of `-0` has no sign (`-0.04` keeps it: `-0.0`); Rust prints `-0.0` for both.
    if value == 0.0 {
        "0.0".to_owned()
    } else {
        format!("{value:.1}")
    }
}

/// The text of an optional string field: `Ok(None)` when absent or `null`, `Err` for any other type.
fn string_field<'a>(record: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, ()> {
    match record.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(()),
    }
}

/// The records of an optional array field: `Ok(None)` when absent or `null`, `Err` for any other type.
fn array_field<'a>(record: &'a Map<String, Value>, key: &str) -> Result<Option<&'a [Value]>, ()> {
    match record.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => Ok(Some(items)),
        Some(_) => Err(()),
    }
}

/// `mapOsvSeverity` and `mapOsvCvss` together: the severity of the record and its CVSS score.
fn severity_of(record: &Map<String, Value>) -> Result<(Severity, Option<f64>), ()> {
    // The first CVSS v3 entry decides, even when its score is empty. Another kind of entry is not read.
    let mut score_text = None;

    for entry in array_field(record, "severity")?.unwrap_or_default() {
        let Value::Object(entry) = entry else { return Err(()) };

        if matches!(entry.get("type"), Some(Value::String(kind)) if kind == "CVSS_V3") {
            score_text = string_field(entry, "score")?;

            break;
        }
    }

    let cvss = match score_text.filter(|text| !text.is_empty()) {
        Some(text) => Some(parse_float(text).ok_or(())?),
        None => None,
    };

    let database = match record.get("database_specific") {
        None | Some(Value::Null) => None,
        Some(Value::Object(database)) => string_field(database, "severity")?,
        Some(_) => return Err(()),
    };

    if let Some(text) = database {
        // `toUpperCase` folds letters outside ASCII into ASCII ones (`ı`, `ſ`); the text is not read past ASCII.
        if !text.is_ascii() {
            return Err(());
        }

        match text.to_ascii_uppercase().as_str() {
            "CRITICAL" => return Ok((Severity::Critical, cvss)),
            "HIGH" => return Ok((Severity::High, cvss)),
            "MODERATE" => return Ok((Severity::Moderate, cvss)),
            "LOW" => return Ok((Severity::Low, cvss)),
            _ => {}
        }
    }

    let severity = match cvss {
        None => Severity::Unknown,
        Some(score) if score >= 9.0 => Severity::Critical,
        Some(score) if score >= 7.0 => Severity::High,
        Some(score) if score >= 4.0 => Severity::Moderate,
        Some(_) => Severity::Low,
    };

    Ok((severity, cvss))
}

/// `mapOsvFixedVersions`: every `fixed` of every event of every range of every `affected`.
fn fixed_versions(record: &Map<String, Value>) -> Result<Vec<String>, ()> {
    let mut fixed = Vec::new();

    for affected in array_field(record, "affected")?.unwrap_or_default() {
        let Value::Object(affected) = affected else { return Err(()) };

        for range in array_field(affected, "ranges")?.unwrap_or_default() {
            let Value::Object(range) = range else { return Err(()) };

            for event in array_field(range, "events")?.unwrap_or_default() {
                let Value::Object(event) = event else { return Err(()) };

                // A `fixed` of another type is pushed as it is; only text is reproduced.
                if let Some(version) = string_field(event, "fixed")?.filter(|version| !version.is_empty()) {
                    fixed.push(version.to_owned());
                }
            }
        }
    }

    Ok(fixed)
}

/// `mapOsvVuln(record)`, or `None` where this crate does not read the record exactly (see the module comment).
pub(super) fn map_record(record: &Value) -> Option<Vuln> {
    let Value::Object(record) = record else { return None };
    let id = string_field(record, "id").ok()??;

    // The advisory ids are sorted with `localeCompare` (CSAF), which is reproduced for printable ASCII.
    if id.is_empty() || !crate::text::is_ascii_graphic(id) {
        return None;
    }

    let aliases = match array_field(record, "aliases").ok()? {
        None => Vec::new(),
        Some(items) => items
            .iter()
            .map(|alias| match alias {
                Value::String(text) => Some(text.clone()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?,
    };
    let (severity, cvss) = severity_of(record).ok()?;

    Some(Vuln {
        aliases,
        cvss,
        fixed: fixed_versions(record).ok()?,
        id: id.to_owned(),
        severity,
        summary: string_field(record, "summary").ok()?.unwrap_or_default().to_owned(),
    })
}

/// `(summary.split("\n")[0] ?? "").slice(0, 200)`: the first line cut at 200 UTF-16 units, or `None` when the cut falls
/// inside a surrogate pair (JavaScript keeps half of it; a Rust string cannot).
pub(super) fn first_line_200(summary: &str) -> Option<String> {
    let line = summary.split('\n').next().unwrap_or_default();
    let mut units = 0;

    for (index, character) in line.char_indices() {
        let width = character.len_utf16();

        if units + width > 200 {
            return (units == 200).then(|| line[..index].to_owned());
        }

        units += width;
    }

    Some(line.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_float_reads_the_leading_number() {
        for (text, expected) in [
            ("9.8", 9.8),
            ("  7", 7.0),
            ("+4.5abc", 4.5),
            ("-3", -3.0),
            (".5", 0.5),
            ("5.", 5.0),
            ("1e2", 100.0),
            ("1e", 1.0),
            ("1e+", 1.0),
            ("2.5E-1x", 0.25),
            ("0x10", 0.0),
        ] {
            assert_eq!(parse_float(text), Some(expected), "{text:?}");
        }

        for text in ["", "CVSS:3.1/AV:N", "-", ".", "e5", "abc"] {
            assert!(parse_float(text).is_some_and(f64::is_nan), "{text:?}");
        }

        for text in ["Infinity", "-Infinity", "1e999"] {
            assert_eq!(parse_float(text), None, "{text:?}");
        }
    }

    #[test]
    fn to_fixed_rounds_a_tie_up_in_magnitude() {
        for (value, text) in [
            (9.8, "9.8"),
            (7.0, "7.0"),
            (0.25, "0.3"),
            (0.75, "0.8"),
            (2.25, "2.3"),
            (-0.25, "-0.3"),
            (0.35, "0.3"),
            (0.45, "0.5"),
            (-0.0, "0.0"),
            (-0.04, "-0.0"),
            (-0.06, "-0.1"),
            (1e20, "100000000000000000000.0"),
        ] {
            assert_eq!(to_fixed_1(value), text, "{value}");
        }
    }

    #[test]
    fn a_line_is_cut_in_utf16_units() {
        assert_eq!(first_line_200("one\ntwo").as_deref(), Some("one"));
        assert_eq!(first_line_200("").as_deref(), Some(""));
        assert_eq!(first_line_200(&"a".repeat(250)).map(|text| text.len()), Some(200));
        // 199 units and one pair: the pair would end at 201.
        assert_eq!(first_line_200(&format!("{}\u{1f600}", "a".repeat(199))), None);
        assert_eq!(
            first_line_200(&format!("{}\u{1f600}", "a".repeat(198))).map(|text| text.chars().count()),
            Some(199)
        );
    }
}
