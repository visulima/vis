//! Replays `release-changelog-corpus.json`, which `__tests__/native/release-changelog-corpus.test.ts` generates from the
//! TypeScript implementation, and checks the pieces the corpus cannot reach (the clock, the option reader).
//!
//! The rule for every section: a case the corpus tags with a hand-over must produce exactly that hand-over, and every
//! other case must produce Node's answer exactly. There is no "declined for a grammar reason" slack here, so a port that
//! hands over more than the corpus says fails. Floors on the answered counts say the same from the other side.

use std::path::Path;

use serde_json::{json, Value};

use super::date::utc_date;
use super::default::{format_default, ChangeFile, Context, Options, Release, Source, Target};
use super::header::{has_bullet_marker, is_breaking_change, parse_conventional_header, strip_bullet_marker};
use super::heading::{build_compare_url, render_release_heading, CompareUrlInput, HeadingTokens};
use super::js::{collapse_blank_lines, is_js_space, trim};
use super::sections::{render_grouped_entries, BreakingSection, Entry, EntryStyle, GroupedOptions, TypeRule};
use super::HandOver;

fn corpus() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/release-changelog-corpus.json");

    serde_json::from_str(&std::fs::read_to_string(path).expect("release-changelog-corpus.json is there"))
        .expect("release-changelog-corpus.json is valid")
}

fn text(value: &Value) -> String {
    value.as_str().expect("a string").to_owned()
}

fn optional_text(value: &Value, key: &str) -> Option<String> {
    value.get(key).map(text)
}

fn cases<'a>(corpus: &'a Value, section: &str) -> &'a Vec<Value> {
    corpus[section].as_array().unwrap_or_else(|| panic!("section {section}"))
}

/// Checks one case against the hand-over the corpus tags it with, and returns the answer when there is none.
fn expect_answer<T>(name: &str, tag: Option<&Value>, result: Result<T, HandOver>) -> Option<T> {
    match (tag.and_then(Value::as_str), result) {
        (Some(code), Err(reason)) => {
            assert_eq!(reason.code(), code, "{name}: the hand-over");

            None
        }
        (Some(code), Ok(_)) => panic!("{name}: the corpus says hand over for {code} and the native side answered"),
        (None, Ok(answer)) => Some(answer),
        (None, Err(reason)) => panic!("{name}: handed over for {reason} where Node answers"),
    }
}

fn context_of(value: &Value) -> Context {
    let release = &value["release"];

    Context {
        change_files: value["changeFiles"]
            .as_array()
            .expect("change files")
            .iter()
            .map(|file| ChangeFile { author: optional_text(file, "author"), body: text(&file["body"]) })
            .collect(),
        date: text(&value["date"]),
        release: Release {
            is_cascade_bump: release["cascade"].as_bool().expect("a flag"),
            is_dependency_bump: release["dependency"].as_bool().expect("a flag"),
            is_group_bump: release["group"].as_bool().expect("a flag"),
            name: text(&release["name"]),
            new_version: text(&release["new"]),
            old_version: text(&release["old"]),
            sources: release["sources"]
                .as_array()
                .expect("sources")
                .iter()
                .map(|source| Source { name: text(&source[0]), new_version: text(&source[1]) })
                .collect(),
        },
        target: if value["target"] == "github-release" { Target::GithubRelease } else { Target::Changelog },
    }
}

#[test]
fn the_default_formatter_agrees_with_the_typescript_implementation() {
    let corpus = corpus();
    let (mut answered, mut handed_over) = (0, 0);

    for case in cases(&corpus, "format") {
        let name = text(&case["name"]);
        let result = Options::from_value(&case["input"]["options"])
            .and_then(|options| format_default(&context_of(&case["input"]["context"]), &options));

        if case["expected"].get("threw").is_some() {
            assert!(result.is_err(), "{name}: Node throws and the native side answered");
            handed_over += 1;

            continue;
        }

        match expect_answer(&name, case.get("handOver"), result) {
            Some(answer) => {
                assert_eq!(answer, text(&case["expected"]["ok"]), "{name}");
                answered += 1;
            }
            None => handed_over += 1,
        }
    }

    assert!(answered >= 1400 && handed_over >= 200, "answered {answered}, handed over {handed_over}");
}

#[test]
fn without_options_the_formatter_never_hands_over() {
    let corpus = corpus();
    let mut checked = 0;

    for case in cases(&corpus, "format") {
        if case["input"]["options"].as_object().is_some_and(|options| !options.is_empty()) {
            continue;
        }

        let context = context_of(&case["input"]["context"]);

        assert!(format_default(&context, &Options::default()).is_ok(), "{}", text(&case["name"]));
        checked += 1;
    }

    assert!(checked >= 100, "{checked} cases without options");
}

#[test]
fn headings_render_as_node_does() {
    let corpus = corpus();
    let section = cases(&corpus, "heading");

    for case in section {
        let tokens = &case["tokens"];
        let rendered = render_release_heading(
            &text(&case["template"]),
            &HeadingTokens {
                compare_url: tokens.get("compareUrl").and_then(Value::as_str),
                date: tokens["date"].as_str().expect("a date"),
                name: tokens["name"].as_str().expect("a name"),
                version: tokens["version"].as_str().expect("a version"),
            },
        );

        assert_eq!(rendered, text(&case["expected"]), "{}", text(&case["name"]));
    }

    assert!(section.len() >= 300);
}

#[test]
fn the_compare_link_unwrap_loop_finds_a_tail_a_removal_creates() {
    let tokens = HeadingTokens { compare_url: None, date: "d", name: "n", version: "v" };

    // Removing `[]({compareUrl})` joins `]({compare` and `Url})` into a new tail, which the next pass removes.
    assert_eq!(render_release_heading("]({compare[]({compareUrl})Url})", &tokens), "");
    assert_eq!(render_release_heading("## {name} [{version}]({compareUrl}) ({date})", &tokens), "## n v (d)");
    assert_eq!(render_release_heading("]({compareUrl}) x", &tokens), " x");
    assert_eq!(render_release_heading("[a[b]({compareUrl})]({compareUrl})", &tokens), "ab");
    // The token values are not scanned again.
    assert_eq!(
        render_release_heading(
            "{name}",
            &HeadingTokens { compare_url: Some("u"), date: "d", name: "{version}", version: "v" }
        ),
        "{version}"
    );
}

#[test]
fn a_placeholder_that_closes_beyond_the_longest_token_stays_as_written() {
    let tokens = HeadingTokens { compare_url: Some("u"), date: "d", name: "n", version: "v" };

    assert_eq!(render_release_heading("{compareUrl}{name}", &tokens), "un");
    assert_eq!(render_release_heading("{compareUrlx}{name}", &tokens), "{compareUrlx}n");
    assert_eq!(render_release_heading("{name  }{name}", &tokens), "{name  }n");

    // A tag pattern's longest token, `unscopedName`, still closes: its `}` is the 14th byte of the placeholder.
    let input = CompareUrlInput {
        compare_url_prefix: Some("p"),
        name: "@s/x",
        new_version: "2.0.0",
        old_version: Some("1.0.0"),
        provider: None,
        repo: None,
        tag_pattern: Some("{unscopedName}-{unscopedNamex}"),
    };

    assert_eq!(build_compare_url(&input), Ok(Some("p/compare/x-{unscopedNamex}...x-{unscopedNamex}".to_owned())));

    // Many opening braces and one closing brace far away: every brace stays, the pass is linear.
    let template = format!("{}{{name}}", "{".repeat(200_000));

    assert_eq!(render_release_heading(&template, &tokens), format!("{}n", "{".repeat(200_000)));
}

#[test]
fn compare_urls_are_built_as_node_builds_them() {
    let corpus = corpus();
    let section = cases(&corpus, "compareUrl");
    let (mut answered, mut handed_over) = (0, 0);

    for case in section {
        let name = text(&case["name"]);
        let input = &case["input"];
        let (prefix, old_version, provider, repo, tag_pattern) = (
            optional_text(input, "compareUrlPrefix"),
            optional_text(input, "oldVersion"),
            optional_text(input, "provider"),
            optional_text(input, "repo"),
            optional_text(input, "tagPattern"),
        );
        let result = build_compare_url(&CompareUrlInput {
            compare_url_prefix: prefix.as_deref(),
            name: input["name"].as_str().expect("a name"),
            new_version: input["newVersion"].as_str().expect("a version"),
            old_version: old_version.as_deref(),
            provider: provider.as_deref(),
            repo: repo.as_deref(),
            tag_pattern: tag_pattern.as_deref(),
        });

        match expect_answer(&name, case.get("handOver"), result) {
            Some(answer) => {
                let expected = case["expected"].as_str().map(str::to_owned);

                assert_eq!(answer, expected, "{name}");
                answered += 1;
            }
            None => handed_over += 1,
        }
    }

    assert!(answered >= 300 && handed_over >= 50, "answered {answered}, handed over {handed_over}");
}

#[test]
fn a_gitlab_remote_nests_the_comparison_and_an_unknown_forge_is_handed_over() {
    let input = |provider| CompareUrlInput {
        name: "@s/p",
        new_version: "2.0.0",
        old_version: Some("1.0.0"),
        provider,
        repo: Some("g/sub/p"),
        ..CompareUrlInput::default()
    };

    assert_eq!(
        build_compare_url(&input(Some("gitlab"))),
        Ok(Some("https://gitlab.com/g/sub/p/-/compare/@s/p@1.0.0...@s/p@2.0.0".to_owned()))
    );
    assert_eq!(
        build_compare_url(&input(None)),
        Ok(Some("https://github.com/g/sub/p/compare/@s/p@1.0.0...@s/p@2.0.0".to_owned()))
    );
    assert_eq!(build_compare_url(&input(Some("bitbucket"))), Err(HandOver::Provider));
    assert_eq!(build_compare_url(&input(Some("GitHub"))), Err(HandOver::Provider));
}

#[test]
fn header_lines_parse_as_node_parses_them() {
    let corpus = corpus();
    let section = cases(&corpus, "lines");
    let (mut parsed_count, mut handed_over) = (0, 0);

    for case in section {
        let name = text(&case["name"]);
        let line = text(&case["line"]);
        let expected = &case["expected"];

        // The bullet predicates do not depend on the emoji tables, so they are checked on every line.
        assert_eq!(has_bullet_marker(&line), expected["bullet"].as_bool().expect("a flag"), "{name}: bullet");
        assert_eq!(strip_bullet_marker(&line), text(&expected["stripped"]), "{name}: stripped");

        let Some(parsed) = expect_answer(&name, case.get("handOver"), parse_conventional_header(&line)) else {
            handed_over += 1;

            continue;
        };

        let actual = parsed.map(|parsed| {
            json!({
                "breakingMarker": parsed.breaking_marker,
                "breakingNote": parsed.breaking_note,
                "scope": parsed.scope,
                "subject": parsed.subject,
                "type": parsed.kind,
            })
        });

        assert_eq!(actual.unwrap_or(Value::Null), expected["parsed"], "{name}");
        parsed_count += 1;
    }

    assert!(parsed_count >= 600 && handed_over >= 30, "parsed {parsed_count}, handed over {handed_over}");
}

#[test]
fn breaking_changes_follow_the_marker_and_the_note() {
    let by_note = parse_conventional_header("fix: BREAKING CHANGE inside").unwrap().unwrap();
    let by_marker = parse_conventional_header("fix!: plain").unwrap().unwrap();
    let neither = parse_conventional_header("fix: plain").unwrap().unwrap();

    assert!(is_breaking_change(&by_note) && !by_note.breaking_marker);
    assert!(is_breaking_change(&by_marker) && !by_marker.breaking_note);
    assert!(!is_breaking_change(&neither));
}

#[test]
fn a_header_with_a_line_terminator_inside_does_not_parse() {
    // `.` stops at a return, so `$` is never reached; U+2028 and U+2029 behave the same.
    for line in ["feat: a\rb", "feat: a\u{2028}b", "feat: a\u{2029}b"] {
        assert_eq!(parse_conventional_header(line), Ok(None), "{line:?}");
    }

    // The scope is `[^()]*`, which does take a line break.
    assert_eq!(parse_conventional_header("feat(a\nb): c").unwrap().unwrap().scope.as_deref(), Some("a\nb"));
    // Long s and the Kelvin sign do not fold onto ASCII letters in a regular expression without the `u` flag.
    assert_eq!(parse_conventional_header("ſix: a"), Err(HandOver::EmojiPrefix));
    assert_eq!(parse_conventional_header("fiK: a").unwrap().unwrap().kind, "fik");
    assert_eq!(parse_conventional_header("fi\u{212a}: a").unwrap(), None);
    assert_eq!(parse_conventional_header("fi\u{17f}: a").unwrap(), None);
}

fn grouped_options_of(value: &Value) -> GroupedOptions {
    let mut options = GroupedOptions::default();

    if let Some(section) = value.get("breakingSection") {
        options.breaking_section = match section.as_str() {
            Some(heading) => BreakingSection::Heading(heading.to_owned()),
            None => BreakingSection::Off,
        };
    }

    options.breaking_type = optional_text(value, "breakingType");

    if let Some(bullet) = optional_text(value, "bullet") {
        options.bullet = bullet;
    }

    if let Some(style) = value.get("entryStyle") {
        options.entry_style = if style == "verbatim" { EntryStyle::Verbatim } else { EntryStyle::Scope };
    }

    if let Some(types) = value.get("types") {
        options.types = types
            .as_array()
            .expect("rules")
            .iter()
            .map(|rule| {
                TypeRule::new(
                    &text(&rule["section"]),
                    &text(&rule["type"]),
                    rule.get("hidden").and_then(Value::as_bool).unwrap_or(false),
                )
            })
            .collect();
    }

    if let Some(section) = optional_text(value, "uncategorizedSection") {
        options.uncategorized_section = section;
    }

    options
}

#[test]
fn grouped_entries_render_as_node_renders_them() {
    let corpus = corpus();
    let section = cases(&corpus, "grouped");
    let (mut answered, mut handed_over) = (0, 0);

    for case in section {
        let name = text(&case["name"]);
        let entries: Vec<Entry> = case["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .map(|entry| Entry {
                line: text(&entry["line"]),
                suffix: optional_text(entry, "suffix").unwrap_or_default(),
            })
            .collect();
        let result = render_grouped_entries(&entries, &grouped_options_of(&case["options"]));

        match expect_answer(&name, case.get("handOver"), result) {
            Some(lines) => {
                let expected: Vec<String> = case["expected"].as_array().expect("lines").iter().map(text).collect();

                assert_eq!(lines, expected, "{name}");
                answered += 1;
            }
            None => handed_over += 1,
        }
    }

    assert!(answered >= 300 && handed_over >= 50, "answered {answered}, handed over {handed_over}");
}

#[test]
fn the_whitespace_set_is_the_one_node_reports() {
    let corpus = corpus();
    let node: Vec<u32> = cases(&corpus, "whitespace")
        .iter()
        .map(|unit| u32::try_from(unit.as_u64().expect("a code unit")).expect("small"))
        .collect();

    for unit in 0..=0x10_ffff_u32 {
        let Some(c) = char::from_u32(unit) else {
            continue;
        };

        assert_eq!(is_js_space(c), node.contains(&unit), "U+{unit:04X}");
    }

    // Where Rust and JavaScript differ.
    assert!('\u{85}'.is_whitespace() && !is_js_space('\u{85}'));
    assert!(!'\u{feff}'.is_whitespace() && is_js_space('\u{feff}'));
    assert_eq!(trim("\u{feff}\u{85}a\u{3000}"), "\u{85}a");
}

#[test]
fn runs_of_line_feeds_collapse_to_one_blank_line() {
    assert_eq!(collapse_blank_lines("a\n\n\n\nb\n\nc\nd\n\n\n"), "a\n\nb\n\nc\nd\n\n");
    assert_eq!(collapse_blank_lines("\n\n\n"), "\n\n");
    assert_eq!(collapse_blank_lines("a\r\n\r\n\r\nb"), "a\r\n\r\n\r\nb");
    assert_eq!(collapse_blank_lines(""), "");
}

#[test]
fn utc_dates_match_the_ones_node_writes() {
    let corpus = corpus();
    let section = cases(&corpus, "dates");
    let mut out_of_range = 0;

    for case in section {
        let seconds = case["seconds"].as_i64().expect("seconds");

        match case["expected"].as_str() {
            Some(date) => assert_eq!(utc_date(seconds), Ok(date.to_owned()), "{seconds}"),
            None => {
                assert_eq!(utc_date(seconds), Err(HandOver::Date), "{seconds}");
                out_of_range += 1;
            }
        }
    }

    assert!(section.len() >= 600 && out_of_range >= 2);
}

#[test]
fn utc_dates_of_fixed_instants() {
    // 2024-02-29 is a leap day; 2000-02-29 is one by the 400-year rule; 2100 has no leap day.
    assert_eq!(utc_date(1_709_164_800), Ok("2024-02-29".to_owned()));
    assert_eq!(utc_date(1_709_164_799), Ok("2024-02-28".to_owned()));
    assert_eq!(utc_date(951_782_400), Ok("2000-02-29".to_owned()));
    assert_eq!(utc_date(4_107_542_399), Ok("2100-02-28".to_owned()));
    assert_eq!(utc_date(4_107_542_400), Ok("2100-03-01".to_owned()));
    // A year boundary, to the second.
    assert_eq!(utc_date(1_704_067_199), Ok("2023-12-31".to_owned()));
    assert_eq!(utc_date(1_704_067_200), Ok("2024-01-01".to_owned()));
    // The epoch, and the day before it.
    assert_eq!(utc_date(0), Ok("1970-01-01".to_owned()));
    assert_eq!(utc_date(-1), Ok("1969-12-31".to_owned()));
    // The first and last instants whose year has four digits.
    assert_eq!(utc_date(-62_167_219_200), Ok("0000-01-01".to_owned()));
    assert_eq!(utc_date(-62_167_219_201), Err(HandOver::Date));
    assert_eq!(utc_date(253_402_300_799), Ok("9999-12-31".to_owned()));
    assert_eq!(utc_date(253_402_300_800), Err(HandOver::Date));
}

#[test]
fn the_clock_gives_a_date_in_the_shape_of_an_iso_day() {
    let today = super::date::today().expect("a clock after 1970");
    let bytes = today.as_bytes();

    assert_eq!(bytes.len(), 10, "{today}");
    assert!(
        bytes.iter().enumerate().all(|(index, byte)| if index == 4 || index == 7 {
            *byte == b'-'
        } else {
            byte.is_ascii_digit()
        }),
        "{today}"
    );
}

#[test]
fn options_outside_the_declared_shapes_are_handed_over() {
    for options in [
        json!(null),
        json!([]),
        json!({ "colour": true }),
        json!({ "authorCredit": "yes" }),
        json!({ "authorCredit": 1 }),
        json!({ "heading": 3 }),
        json!({ "repo": null }),
        json!({ "sections": {} }),
        json!({ "sections": [1] }),
        json!({ "sections": [{ "section": "S" }] }),
        json!({ "sections": [{ "type": "feat" }] }),
        json!({ "sections": [{ "section": "S", "type": "feat", "hidden": "yes" }] }),
        json!({ "sections": [{ "section": "S", "type": "feat", "extra": true }] }),
    ] {
        assert_eq!(Options::from_value(&options), Err(HandOver::Option), "{options}");
    }

    let read = Options::from_value(&json!({
        "authorCredit": true,
        "compareUrlPrefix": "https://h/p",
        "heading": "## {version}",
        "repo": "o/r",
        "sections": [{ "section": "S", "type": "feat", "hidden": true }],
        "tagPattern": "v{version}",
    }))
    .expect("every declared key");

    assert!(read.author_credit);
    assert_eq!(read.sections, Some(vec![TypeRule::new("S", "feat", true)]));
    assert_eq!(Options::from_value(&json!({})), Ok(Options::default()));
}

#[test]
fn the_default_formatter_renders_the_documented_shapes() {
    let context = |body: &str, target| Context {
        change_files: vec![ChangeFile { author: None, body: body.to_owned() }],
        date: "2026-05-02".to_owned(),
        release: Release {
            name: "@scope/pkg".to_owned(),
            new_version: "1.1.0".to_owned(),
            old_version: "1.0.0".to_owned(),
            ..Release::default()
        },
        target,
    };
    let mixed = "feat: add tab completion\nfeat!: drop legacy API\nfix(cli): handle empty input\nchore: bump linter\ndocs: tweak readme\nbanana: peel it\nUntagged note here.";
    let sections = Options { sections: Some(Vec::new()), ..Options::default() };

    assert_eq!(
        format_default(&context(mixed, Target::Changelog), &sections).as_deref(),
        Ok([
            "## 1.1.0",
            "<sub>2026-05-02</sub>",
            "",
            "### Breaking Changes",
            "",
            "- feat!: drop legacy API",
            "",
            "### Features",
            "",
            "- feat: add tab completion",
            "",
            "### Bug Fixes",
            "",
            "- fix(cli): handle empty input",
            "",
            "### Documentation",
            "",
            "- docs: tweak readme",
            "",
            "### Miscellaneous",
            "",
            "- banana: peel it",
            "- Untagged note here."
        ]
        .join("\n")
        .as_str())
    );
    assert_eq!(
        format_default(&context("- a\n* b", Target::GithubRelease), &Options::default()).as_deref(),
        Ok("- a\n* b")
    );
    assert_eq!(
        format_default(
            &context("a", Target::Changelog),
            &Options { heading: Some("## [{version}]({compareUrl})".to_owned()), ..Options::default() }
        )
        .as_deref(),
        Ok("## 1.1.0\n\n- a")
    );
}
