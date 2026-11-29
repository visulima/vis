//! Replays `release-plan-corpus.json`, which `__tests__/native/release-plan-corpus.test.ts` generates from the
//! TypeScript implementation, and checks the pieces the corpus cannot reach (the directory reader, the key rule).
//!
//! The rule for every section: where Node threw, the native side must hand over; where Node answered, the native side
//! must give the same answer or decline with a reason that names a grammar it does not reproduce (a glob, a range, a
//! version form, a change-file shape). Plans carry the structural reasons (`replay`, `non-ascii`, `integer-key`) in the
//! corpus itself, so for a plan the hand-over must be exactly the one tagged. Floors on the answered counts keep a
//! reader that declines everything from passing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::change_file::{parse_change_file, parse_with_body, read_change_files, ChangeFile, Payload};
use super::channels::{resolve_channel, ChannelConfig};
use super::config::{check_keys, class_of, rules, Class, ReleaseSettings, Shape};
use super::graph::{Package, KINDS};
use super::plan::{
    assemble_unchecked, CatalogConsumer, DevDependencies, Input, Options, PackageConfig, Plan, PlanConfig,
    UpdateInternalDependencies,
};
use super::pre_mode::{effective_prerelease, parse_pre_mode, read_pre_mode, Mode};
use super::semver::{bump_version, satisfies_range, BumpInput};
use super::{glob, Bump, HandOver};

fn corpus() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/release-plan-corpus.json");

    serde_json::from_str(&std::fs::read_to_string(path).expect("release-plan-corpus.json is there"))
        .expect("release-plan-corpus.json is valid")
}

fn text(value: &Value) -> String {
    value.as_str().expect("a string").to_owned()
}

fn pairs(value: &Value) -> Vec<(String, &Value)> {
    value.as_array().map(|array| array.iter().map(|pair| (text(&pair[0]), &pair[1])).collect()).unwrap_or_default()
}

fn bump(value: &Value) -> Bump {
    Bump::parse(value.as_str().expect("a level")).expect("a known level")
}

fn level_pairs(value: &Value) -> Vec<(String, Bump)> {
    pairs(value).into_iter().map(|(name, level)| (name, bump(level))).collect()
}

fn rule_of(value: &Value) -> super::plan::Rule {
    rules("rule", &json!({ "dependencies": value })).expect("a rule").0[0].flatten().expect("a rule, not false")
}

fn package_of(value: &Value) -> Package {
    let mut package = Package { name: text(&value["name"]), version: text(&value["version"]), ..Package::default() };

    for (slot, kind) in KINDS.iter().enumerate() {
        package.blocks[slot] =
            pairs(&value[kind.name()]).into_iter().map(|(name, range)| (name, text(range))).collect();
    }

    package
}

fn change_file_of(value: &Value) -> ChangeFile {
    let payload = &value["payload"];

    ChangeFile {
        body: String::new(),
        path: text(&value["path"]),
        payload: if payload.get("bumps").is_some() {
            Payload::Bumps(level_pairs(&payload["bumps"]))
        } else {
            Payload::Nested {
                bump: bump(&payload["bump"]),
                cascade: payload.get("cascade").map(level_pairs),
                package: text(&payload["package"]),
                release_as: payload.get("releaseAs").map(text),
                replay: payload["replay"].as_array().is_some_and(|replay| !replay.is_empty()),
            }
        },
    }
}

fn input_of(case: &Value) -> Input {
    let config = &case["config"];
    let options = &case["options"];
    let groups = |value: &Value| -> Vec<Vec<String>> {
        value
            .as_array()
            .map(|groups| {
                groups.iter().map(|group| group.as_array().expect("a group").iter().map(text).collect()).collect()
            })
            .unwrap_or_default()
    };

    let plan = PlanConfig {
        bump_dev_dependencies: match &config["bumpDevDependencies"] {
            Value::Bool(true) => DevDependencies::All,
            Value::Array(names) => DevDependencies::Only(names.iter().map(text).collect()),
            _ => DevDependencies::Off,
        },
        dependency_bump_rules: config
            .get("dependencyBumpRules")
            .map(|value| rules("dependencyBumpRules", value).expect("rules"))
            .unwrap_or_default(),
        fixed: groups(&config["fixed"]),
        linked: groups(&config["linked"]),
        update_internal_dependencies: match config["updateInternalDependencies"].as_str() {
            Some("patch") => UpdateInternalDependencies::Patch,
            Some("minor") => UpdateInternalDependencies::Minor,
            _ => UpdateInternalDependencies::OutOfRange,
        },
    };

    let per_package: HashMap<String, PackageConfig> = pairs(&options["perPackageConfig"])
        .into_iter()
        .map(|(name, config)| {
            let cascade_to = config
                .get("cascadeTo")
                .map(|entries| pairs(entries).into_iter().map(|(glob, rule)| (glob, rule_of(rule))).collect());
            let dependency_bump_rules =
                config.get("dependencyBumpRules").map(|value| rules("dependencyBumpRules", value).expect("rules"));

            (name, PackageConfig { cascade_to, dependency_bump_rules })
        })
        .collect();

    let options = Options {
        bump_minor_pre_major: options["bumpMinorPreMajor"].as_bool().unwrap_or(false),
        bump_patch_for_minor_pre_major: options["bumpPatchForMinorPreMajor"].as_bool().unwrap_or(false),
        catalog_consumers: options["catalogConsumers"]
            .as_array()
            .map(|entries| {
                entries
                    .iter()
                    .map(|entry| CatalogConsumer {
                        catalog: text(&entry["catalog"]),
                        dep: text(&entry["dep"]),
                        new_version: entry.get("newVersion").map(text),
                        package_name: text(&entry["packageName"]),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        current_versions: pairs(&options["currentVersions"])
            .into_iter()
            .map(|(name, version)| (name, text(version)))
            .collect(),
        per_package,
        prerelease: options.get("prerelease").map(text),
    };

    Input {
        change_files: case["changeFiles"].as_array().expect("change files").iter().map(change_file_of).collect(),
        config: plan,
        options,
        packages: case["packages"].as_array().expect("packages").iter().map(package_of).collect(),
    }
}

fn plan_value(plan: &Plan) -> Value {
    json!({
        "consumed": plan.consumed_change_files,
        "releases": plan.releases.iter().map(|release| json!({
            "cascade": release.is_cascade_bump,
            "dependency": release.is_dependency_bump,
            "files": release.change_files,
            "group": release.is_group_bump,
            "name": release.name,
            "new": release.new_version,
            "old": release.old_version,
            "reasons": release.reasons.iter().map(|reason| reason.as_str()).collect::<Vec<_>>(),
            "sources": release.sources.iter().map(|source| json!([source.name, source.bump_type.as_str(), source.new_version])).collect::<Vec<_>>(),
            "type": release.bump.as_str(),
        })).collect::<Vec<_>>(),
        "warnings": plan.warnings,
    })
}

#[test]
fn plans_agree_with_the_typescript_implementation() {
    let corpus = corpus();
    let (mut answered, mut declined, mut handed_over, mut threw) = (0, 0, 0, 0);

    for case in corpus["plans"].as_array().expect("plans") {
        let name = text(&case["name"]);
        let result = assemble_unchecked(&input_of(&case["input"]));

        if let Some(expected) = case["expected"].get("threw") {
            assert!(result.is_err(), "{name}: Node throws {expected} and the native side answered");
            threw += 1;

            continue;
        }

        if let Some(tag) = case.get("handOver") {
            assert_eq!(result.as_ref().err().map(HandOver::code), tag.as_str(), "{name}: the structural hand-over");
            handed_over += 1;

            continue;
        }

        match result {
            Ok(plan) => {
                assert_eq!(plan_value(&plan), case["expected"]["ok"], "{name}");
                answered += 1;
            }
            Err(reason) => {
                assert!(
                    reason.is_decline(),
                    "{name}: handed over for a reason that is not a grammar decline: {reason}"
                );
                declined += 1;
            }
        }
    }

    // The generator draws some globs on purpose from outside the subset (`**`, `!a`): those are the declines.
    assert!(answered >= 1700, "answered {answered}, declined {declined}, handed over {handed_over}, threw {threw}");
    assert!(declined * 8 <= answered, "declined {declined} of {answered}");
    assert!(handed_over > 5 && threw > 5);
}

#[test]
fn versions_bump_as_node_does() {
    let corpus = corpus();
    let (mut answered, mut declined) = (0, 0);

    for case in corpus["bump"].as_array().expect("bump") {
        let input = &case["input"];
        let result = bump_version(&BumpInput {
            bump: bump(&input["bump"]),
            bump_minor_pre_major: input["bumpMinorPreMajor"].as_bool().unwrap_or(false),
            bump_patch_for_minor_pre_major: input["bumpPatchForMinorPreMajor"].as_bool().unwrap_or(false),
            current: input["current"].as_str().expect("current"),
            prerelease: input["prerelease"].as_str(),
        });

        if case["expected"].get("threw").is_some() {
            assert!(result.is_err(), "{input}: Node throws");

            continue;
        }

        match result {
            Ok(version) => {
                assert_eq!(Value::String(version), case["expected"]["ok"], "{input}");
                answered += 1;
            }
            Err(reason) => {
                assert!(reason.is_decline(), "{input}: {reason}");
                declined += 1;
            }
        }
    }

    // `v1.0.0` is the one current version here that node-semver accepts and the parser declines.
    assert!(answered > 1200 && declined <= 64, "answered {answered}, declined {declined}");
}

#[test]
fn ranges_are_satisfied_as_node_does() {
    let corpus = corpus();
    let (mut answered, mut declined) = (0, 0);

    for case in corpus["satisfies"].as_array().expect("satisfies") {
        let (version, range) = (text(&case["version"]), text(&case["range"]));

        match satisfies_range(&version, &range) {
            Ok(satisfied) => {
                assert_eq!(Value::Bool(satisfied), case["expected"], "{version} {range:?}");
                answered += 1;
            }
            Err(reason) => {
                assert!(reason.is_decline(), "{version} {range:?}: {reason}");
                declined += 1;
            }
        }
    }

    assert!(answered > 700, "answered {answered}, declined {declined}");
}

#[test]
fn prerelease_versions_satisfy_ranges_that_name_none() {
    // `satisfiesRange` runs with `includePrerelease`: the default semantics would say `false` for the first and the third.
    assert_eq!(satisfies_range("1.1.0-alpha.0", "^1.0.0"), Ok(true));
    assert_eq!(satisfies_range("1.1.0-alpha.0", "~1.0.0"), Ok(false));
    assert_eq!(satisfies_range("2.0.0-rc.1", "^1.0.0"), Ok(false));
    assert_eq!(satisfies_range("1.0.0-alpha.0", "^1.0.0"), Ok(false));
    assert_eq!(satisfies_range("1.2.0-alpha.0", "^1.0.0"), Ok(true));
}

#[test]
fn globs_match_as_the_matcher_does() {
    let corpus = corpus();
    let (mut answered, mut declined) = (0, 0);

    for case in corpus["globs"].as_array().expect("globs") {
        let (pattern, name) = (text(&case["pattern"]), text(&case["name"]));

        match glob::matches(&pattern, &name) {
            Ok(matched) => {
                assert_eq!(case["expected"], Value::Bool(matched), "{pattern:?} against {name:?}");
                answered += 1;
            }
            Err(reason) => {
                assert!(reason.is_decline(), "{pattern:?}: {reason}");
                declined += 1;
            }
        }
    }

    assert!(answered > 1500, "answered {answered}, declined {declined}");
}

#[test]
fn globs_outside_the_subset_are_handed_over() {
    for pattern in [
        "**",
        "a**",
        "**/a",
        "!a",
        "a\\b",
        "{a}",
        "{}",
        "[]",
        "[a",
        "{a",
        "{1..3}",
        "{a..c}",
        "a{b,{c,d}}",
        "[a-Z]",
        "[-a]",
        "[a-]",
        "é",
        "[!]",
    ] {
        assert_eq!(glob::matches(pattern, "a"), Err(HandOver::UnsupportedGlob), "{pattern:?}");
    }

    assert_eq!(glob::matches("a", "é"), Err(HandOver::UnsupportedGlob));
    assert_eq!(glob::matches("a", "a\\b"), Err(HandOver::UnsupportedGlob));
}

#[test]
fn channels_resolve_as_node_does() {
    let corpus = corpus();
    let mut answered = 0;

    for case in corpus["channels"].as_array().expect("channels") {
        let channels: Vec<(String, ChannelConfig)> = pairs(&case["channels"])
            .into_iter()
            .map(|(pattern, config)| {
                let optional = |key: &str| config.get(key).map(text);

                (
                    pattern,
                    ChannelConfig {
                        mode: optional("mode"),
                        prerelease: optional("prerelease"),
                        range: optional("range"),
                        tag: text(&config["tag"]),
                    },
                )
            })
            .collect();
        let branch = text(&case["branch"]);
        let result = resolve_channel(&branch, &channels);

        if case["expected"].get("threw").is_some() {
            assert!(result.is_err(), "{branch}: Node throws");

            continue;
        }

        match result {
            Ok(resolved) => {
                let value = resolved.map_or(Value::Null, |resolved| {
                    let mut object = serde_json::Map::new();

                    object.insert("branch".into(), resolved.branch.into());
                    object.insert("mode".into(), resolved.mode.into());

                    if !resolved.overlapping.is_empty() {
                        object.insert("overlapping".into(), resolved.overlapping.into());
                    }

                    if let Some(prerelease) = resolved.prerelease {
                        object.insert("prerelease".into(), prerelease.into());
                    }

                    if let Some(range) = resolved.range {
                        object.insert("range".into(), range.into());
                    }

                    object.insert("tag".into(), resolved.tag.into());

                    Value::Object(object)
                });

                assert_eq!(value, case["expected"], "{branch} against {:?}", case["channels"]);
                answered += 1;
            }
            Err(reason) => assert!(reason.is_decline(), "{branch}: {reason}"),
        }
    }

    assert!(answered > 100, "answered {answered}");
}

#[test]
fn pre_mode_reads_as_node_does() {
    let corpus = corpus();
    let mut answered = 0;

    for case in corpus["preMode"].as_array().expect("preMode") {
        let content = text(&case["content"]);
        let result = parse_pre_mode(&content);

        if case["expected"].get("threw").is_some() {
            assert!(result.is_err(), "{content:?}: Node throws");

            continue;
        }

        // `1.0` and an integer key are JSON that `JSON.parse` reads and the strict reader hands over.
        if let Ok(pre) = result {
            assert_eq!(
                json!({ "mode": if pre.mode == Mode::Pre { "pre" } else { "exit-pending" }, "tag": pre.tag }),
                case["expected"]["ok"],
                "{content:?}"
            );
            answered += 1;
        }
    }

    assert!(answered >= 4, "answered {answered}");
}

#[test]
fn the_prerelease_identifier_follows_pre_mode_then_the_channel() {
    let pre = |mode, tag: &str| super::pre_mode::PreMode { mode, tag: tag.to_owned() };

    assert_eq!(effective_prerelease(Some(&pre(Mode::Pre, "beta")), Some("alpha")).as_deref(), Some("beta"));
    assert_eq!(effective_prerelease(Some(&pre(Mode::ExitPending, "beta")), Some("alpha")), None);
    assert_eq!(effective_prerelease(None, Some("alpha")).as_deref(), Some("alpha"));
    assert_eq!(effective_prerelease(None, None), None);
}

#[test]
fn change_files_parse_as_node_does() {
    let corpus = corpus();
    let (mut answered, mut declined) = (0, 0);

    for case in corpus["parse"].as_array().expect("parse") {
        let content = text(&case["content"]);
        let result = parse_change_file(&content);

        if case["expected"].get("threw").is_some() {
            assert!(result.is_err(), "{} {content:?}: Node throws", case["name"]);

            continue;
        }

        match result {
            Ok(Payload::Bumps(bumps)) => {
                let entries: Vec<Value> = bumps.iter().map(|(name, level)| json!([name, level.as_str()])).collect();

                assert_eq!(json!({ "bumps": entries }), case["expected"]["ok"], "{} {content:?}", case["name"]);
                answered += 1;
            }
            Ok(other) => panic!("{content:?}: the reader produced {other:?}"),
            // Every shape the reader does not take: nested, implicit, replay, an odd YAML spelling, an integer-like key.
            Err(_) => declined += 1,
        }
    }

    assert!(answered >= 60, "answered {answered}, declined {declined}");
}

#[test]
fn the_flat_shape_every_add_command_writes_is_read() {
    let text = "---\n\"@s/core\": minor\npkg-a: patch\n'b': none\n# note\n\nc: major\n---\nBody\n";

    assert_eq!(
        parse_change_file(text),
        Ok(Payload::Bumps(vec![
            ("@s/core".into(), Bump::Minor),
            ("pkg-a".into(), Bump::Patch),
            ("b".into(), Bump::None),
            ("c".into(), Bump::Major)
        ]))
    );
    assert_eq!(
        parse_change_file("---\r\na: minor\r\n---\r\nBody"),
        Ok(Payload::Bumps(vec![("a".into(), Bump::Minor)]))
    );
    // The body is the second capture of the frontmatter regex: after the closing marker and one optional `\r` and `\n`.
    for (text, body) in [
        ("---\na: minor\n---\nBody\n", "Body\n"),
        ("---\r\na: minor\r\n---\r\n\r\n Body \r\n", "\r\n Body \r\n"),
        ("---\na: minor\n---", ""),
        ("---\na: minor\n---\n\n\nBody", "\n\nBody"),
        ("---\na: minor\n---x\nBody", "x\nBody"),
        ("---\na: minor\n---\rBody", "Body"),
        ("---\na: minor\n---\n---\nlater", "---\nlater"),
    ] {
        assert_eq!(parse_with_body(text).map(|(_, body)| body), Ok(body.to_owned()), "{text:?}");
    }

    assert_eq!(parse_change_file("---\n---\nBody"), Err(HandOver::ChangeFile("no frontmatter")));
    assert_eq!(parse_change_file("---\n\n---\nBody"), Ok(Payload::Bumps(Vec::new())));
}

#[test]
fn what_the_reader_does_not_reproduce_is_handed_over() {
    for text in [
        "---\na:\n---\n## minor\n",
        "---\na:\n  bump: minor\n---\n",
        "---\na: minor # why\n---\n",
        "---\na: minor\na: patch\n---\n",
        "---\n\"1\": minor\n---\n",
        "---\ntrue: minor\n---\n",
        "---\na: Minor\n---\n",
        "---\n_a: minor\n---\n",
        "no frontmatter",
        "---\na: minor\n",
        "---\n\ta: minor\n---\n",
    ] {
        assert!(parse_change_file(text).is_err(), "{text:?}");
    }
}

/// A directory of its own per test, removed afterwards.
struct Workspace(PathBuf);

impl Workspace {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("vis-release-{name}-{}", std::process::id()));

        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("a temp dir");

        Self(path)
    }

    fn write(&self, relative: &str, content: &str) {
        let path = self.0.join(relative);

        std::fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
        std::fs::write(path, content).expect("a file");
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_change_files_directory_is_read_like_the_reader_does() {
    let workspace = Workspace::new("reader");

    assert_eq!(read_change_files(&workspace.0, ".vis/release"), Ok(Vec::new()));

    workspace.write(".vis/release/second.md", "---\npkg-b: patch\n---\nB\n");
    workspace.write(".vis/release/first.md", "---\npkg-a: minor\n---\nA\n");
    workspace.write(".vis/release/README.md", "# Change files");
    workspace.write(".vis/release/readme.md", "# Change files");
    workspace.write(".vis/release/config.json", "{}");
    workspace.write(".vis/release/pre.json", "{}");

    let files = read_change_files(&workspace.0, ".vis/release").expect("two files");

    assert_eq!(
        files
            .iter()
            .map(|file| Path::new(&file.path).file_name().and_then(|name| name.to_str()).unwrap_or_default().to_owned())
            .collect::<Vec<_>>(),
        ["first.md", "second.md"]
    );
    assert_eq!(files[0].payload, Payload::Bumps(vec![("pkg-a".into(), Bump::Minor)]));

    workspace.write(".changes/x.md", "---\npkg-a: minor\n---\nA\n");

    assert_eq!(read_change_files(&workspace.0, ".changes").map(|files| files.len()), Ok(1));
}

#[test]
fn a_changes_dir_outside_the_workspace_or_a_bad_file_is_handed_over() {
    let workspace = Workspace::new("reader-bad");

    assert!(read_change_files(&workspace.0, "../elsewhere").is_err());
    // An absolute directory outside the workspace (unix paths; the native commands delegate on Windows).
    #[cfg(unix)]
    assert!(read_change_files(&workspace.0, "/tmp").is_err());

    workspace.write(".vis/release/bad.md", "no frontmatter");

    assert!(read_change_files(&workspace.0, ".vis/release").is_err());
}

#[test]
fn pre_json_is_read_from_the_changes_dir() {
    let workspace = Workspace::new("pre");

    assert_eq!(read_pre_mode(&workspace.0, ".vis/release"), Ok(None));

    workspace.write(".vis/release/pre.json", "{\"mode\":\"pre\",\"tag\":\"alpha\",\"version\":1}");

    let pre = read_pre_mode(&workspace.0, ".vis/release").expect("readable").expect("present");

    assert_eq!((pre.mode, pre.tag.as_str()), (Mode::Pre, "alpha"));

    workspace.write(".vis/release/pre.json", "{");

    assert!(read_pre_mode(&workspace.0, ".vis/release").is_err());
}

#[test]
fn the_key_classes_cover_each_key_once() {
    let document: Value = serde_json::from_str(include_str!("../release-plan-config.json")).expect("valid");
    let mut all: Vec<String> = document["implemented"].as_object().expect("implemented").keys().cloned().collect();

    all.extend(document["notImplemented"].as_object().expect("notImplemented").keys().cloned());
    all.extend(document["neverRead"].as_array().expect("neverRead").iter().map(text));

    let mut sorted = all.clone();

    sorted.sort();
    sorted.dedup();

    assert_eq!(sorted.len(), all.len(), "a key is in two classes");
    assert!(all.len() >= 60);
    assert_eq!(class_of("fixed"), Class::Implemented);
    assert_eq!(class_of("detectCatalogChanges"), Class::NotImplemented);
    assert_eq!(class_of("notifications"), Class::NeverRead);
    assert_eq!(class_of("notAKey"), Class::Unknown);
}

#[test]
fn a_key_that_is_read_and_not_implemented_delegates_unless_it_is_inert() {
    let plan_shape = Shape { skip_registry_lookup: true, strict: false, reads_changelog: false };
    let check_shape = Shape::default();

    for (release, shape) in [
        (json!({ "detectCatalogChanges": true }), plan_shape),
        (json!({ "cargo": { "discover": true } }), plan_shape),
        (json!({ "currentVersionResolver": "git-tag" }), check_shape),
        (json!({ "publish": { "provenance": true } }), check_shape),
        (json!({ "plugins": [{ "name": "x" }] }), plan_shape),
        (json!({ "changelog": "./my-formatter.js" }), plan_shape),
        (json!({ "preVersionCommand": "make" }), plan_shape),
        (json!({ "baseBranch": "main" }), Shape { skip_registry_lookup: true, strict: true, reads_changelog: false }),
        (json!({ "packages": { "a": {} } }), plan_shape),
        (json!({ "somethingNew": true }), plan_shape),
    ] {
        assert!(check_keys(&release, shape).is_err(), "{release}");
    }

    for (release, shape) in [
        (json!({ "detectCatalogChanges": false }), plan_shape),
        (json!({ "cargo": { "discover": false } }), plan_shape),
        (json!({ "currentVersionResolver": "git-tag" }), plan_shape),
        (json!({ "currentVersionResolver": "disk" }), check_shape),
        (json!({ "publish": { "provenance": true } }), plan_shape),
        (json!({ "baseBranch": "main" }), plan_shape),
        (json!({ "notifications": { "slack": {} }, "versionPr": {}, "githubHost": "x" }), check_shape),
        (json!({ "changelog": "github", "plugins": [] }), plan_shape),
    ] {
        assert_eq!(check_keys(&release, shape), Ok(()), "{release}");
    }
}

#[test]
fn settings_are_read_from_a_literal_release_block() {
    let release = json!({
        "acknowledgeUnstable": true,
        "bumpDevDependencies": ["a"],
        "bumpMinorPreMajor": true,
        "changesDir": ".changes",
        "channels": { "main": { "tag": "latest" } },
        "defaultManaged": true,
        "dependencyBumpRules": { "dependencies": { "bumpAs": "match", "trigger": "minor" }, "devDependencies": false },
        "fixed": [["a", "b"], { "name": "g", "packages": ["c"] }],
        "ignore": ["x"],
        "updateInternalDependencies": "minor",
        "privatePackages": { "tag": false, "version": true }
    });
    let settings = ReleaseSettings::from_value(
        &release,
        Shape { skip_registry_lookup: true, strict: false, reads_changelog: false },
    )
    .expect("readable");

    assert!(
        settings.acknowledge_unstable
            && settings.bump_minor_pre_major
            && settings.default_managed
            && settings.private_version
    );
    assert_eq!(settings.changes_dir, ".changes");
    assert_eq!(settings.plan.bump_dev_dependencies, DevDependencies::Only(vec!["a".into()]));
    assert_eq!(settings.plan.fixed, vec![vec!["a".to_owned(), "b".to_owned()], vec!["c".to_owned()]]);
    assert_eq!(settings.plan.update_internal_dependencies, UpdateInternalDependencies::Minor);
    assert_eq!(settings.ignore, ["x"]);
    assert_eq!(settings.channels.len(), 1);
    assert_eq!(
        ReleaseSettings::from_value(&json!({}), Shape::default()).map(|settings| settings.changes_dir),
        Ok(".vis/release".to_owned())
    );
}

#[test]
fn a_value_of_the_wrong_type_or_an_unordered_channel_list_is_handed_over() {
    let shape = Shape { skip_registry_lookup: true, strict: false, reads_changelog: false };

    for release in [
        json!({ "fixed": "a" }),
        json!({ "bumpDevDependencies": 1 }),
        json!({ "updateInternalDependencies": "always" }),
        json!({ "dependencyBumpRules": { "dependencies": { "bumpAs": "huge", "trigger": "minor" } } }),
        json!({ "dependencyBumpRules": { "unknown": false } }),
        json!({ "channels": { "main": { "tag": "latest" }, "next": { "tag": "next" } } }),
        json!({ "channels": { "main": { "tag": 1 } } }),
        json!({ "channels": { "main": { "tag": "x", "extra": true } } }),
        json!({ "channels": { "1": { "tag": "x" } } }),
        json!({ "privatePackages": { "version": "yes" } }),
        json!({ "changesDir": null }),
    ] {
        assert!(ReleaseSettings::from_value(&release, shape).is_err(), "{release}");
    }
}

#[test]
fn the_iteration_cap_warns_and_releases_the_best_plan() {
    let corpus = corpus();
    let case = corpus["plans"]
        .as_array()
        .expect("plans")
        .iter()
        .find(|case| text(&case["name"]).starts_with("iteration cap"))
        .expect("the cap case");
    let plan = assemble_unchecked(&input_of(&case["input"])).expect("a plan");

    assert!(
        plan.warnings.iter().any(|warning| warning.starts_with("Release plan did not converge after 100 iterations")),
        "{:?}",
        plan.warnings
    );
}

#[test]
fn duplicate_package_names_and_replay_files_are_handed_over() {
    let package = |name: &str| Package { name: name.into(), version: "1.0.0".into(), ..Package::default() };
    let input = |packages: Vec<Package>, change_files: Vec<ChangeFile>| Input {
        change_files,
        config: PlanConfig::default(),
        options: Options::default(),
        packages,
    };

    assert_eq!(
        assemble_unchecked(&input(vec![package("a"), package("a")], Vec::new())).err(),
        Some(HandOver::DuplicatePackage)
    );

    let replay = ChangeFile {
        body: String::new(),
        path: "x.md".into(),
        payload: Payload::Nested {
            bump: Bump::None,
            cascade: None,
            package: "a".into(),
            release_as: None,
            replay: true,
        },
    };

    assert_eq!(assemble_unchecked(&input(vec![package("a")], vec![replay])).err(), Some(HandOver::Replay));
    assert_eq!(assemble_unchecked(&input(vec![package("é")], Vec::new())).err(), Some(HandOver::NonAscii));
}
