//! Replays `audit-corpus.json`, which `__tests__/native/audit-corpus.test.ts` generates from the TypeScript
//! implementation: OSV answers, and the document and exit status the handler gives for each (see
//! `scripts/audit-corpus.ts`).
//!
//! The rule for every case: the native side gives the same document, exit status and count, or declines, and it may
//! decline only for a case the corpus flags `odd` (a record of a shape it does not read). A reader that declines
//! everything would pass an "equal or decline" rule, so every case that is not `odd` must be answered, and floors on the
//! answered counts per format keep the proof from being empty.

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

use super::finding::Level;
use super::formats::Format;
use super::osv::read_answer;
use super::paths::Graph;
use super::report::{Hop, Package};
use super::{render, Plan};
use crate::pnpm_lock::{DependencyMap, Entry};
use crate::sbom::semver::satisfies_range;

const NOW: &str = "2026-01-02T03:04:05.678Z";

fn corpus() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/audit-corpus.json");

    serde_json::from_str(&std::fs::read_to_string(path).expect("audit-corpus.json is there"))
        .expect("audit-corpus.json is valid")
}

fn level(value: &Value) -> Option<Level> {
    value.as_str().map(|text| Level::parse(text).expect("a level"))
}

fn text(value: &Value) -> &str {
    value.as_str().expect("a string")
}

#[test]
fn replays_the_corpus() {
    let corpus = corpus();
    let cases = corpus["cases"].as_array().expect("cases");
    let mut answered: HashMap<&str, usize> = HashMap::new();
    let mut with_findings: HashMap<&str, usize> = HashMap::new();
    let mut declined = 0;

    for case in cases {
        let number = case["n"].as_u64().expect("a number");
        let format = text(&case["format"]);
        let odd = case["odd"].as_bool().expect("a flag");
        let owned: Vec<(&str, &str)> =
            case["packages"].as_array().unwrap().iter().map(|pair| (text(&pair[0]), text(&pair[1]))).collect();
        let packages: Vec<Package<'_>> = owned.iter().map(|(name, version)| Package { name, version }).collect();
        let plan = Plan {
            format: Format::parse(format).expect("a format"),
            severity: level(&case["severity"]).unwrap_or(Level::LOW),
            fail_on: level(&case["failOn"]),
            exit_code: case["exitCode"].as_bool().unwrap(),
        };
        let expected = &case["expected"];

        let Some(answer) = read_answer(text(&case["answer"]), packages.len()) else {
            assert!(odd, "case {number} ({format}) was declined, and holds no record the corpus calls odd");

            declined += 1;

            continue;
        };
        let crashes = expected["exit"].as_i64() == Some(-1);
        let count = answer.count;
        let paths = |package: &Package<'_>| -> Result<Vec<Vec<Hop>>, String> {
            let index = owned.iter().position(|(name, version)| *name == package.name && *version == package.version);
            let listed = index.map(|index| &case["paths"][index]).expect("a package of the case");

            Ok(listed
                .as_array()
                .unwrap()
                .iter()
                .map(|path| {
                    path.as_array()
                        .unwrap()
                        .iter()
                        .map(|hop| (text(&hop[0]).to_owned(), text(&hop[1]).to_owned()))
                        .collect()
                })
                .collect())
        };

        match render(plan, &packages, answer.found, NOW, "/work/app", &paths) {
            Ok(_) if crashes => {
                panic!("case {number} ({format}): Node's handler ends in an uncaught error and this crate answered")
            }
            Ok((document, exit)) => {
                assert_eq!(document, text(&expected["document"]), "case {number} ({format})");
                assert_eq!(
                    i64::from(exit),
                    expected["exit"].as_i64().unwrap(),
                    "case {number} ({format}): exit status"
                );
                assert_eq!(count as u64, expected["count"].as_u64().unwrap(), "case {number} ({format}): count");

                *answered.entry(format).or_default() += 1;

                if count > 0 && !case["threw"].as_bool().unwrap() && !document.contains("\"results\": []") {
                    *with_findings.entry(format).or_default() += 1;
                }
            }
            Err(reason) => {
                assert!(
                    odd,
                    "case {number} ({format}) was declined ({reason}), and holds no record the corpus calls odd"
                );

                declined += 1;
            }
        }
    }

    assert!(cases.len() >= 1000, "{} cases", cases.len());
    assert!(declined < cases.len() / 3, "{declined} of {} cases declined", cases.len());

    for format in ["json", "sarif", "junit", "gitlab", "csaf"] {
        assert!(answered.get(format).copied().unwrap_or(0) >= 120, "{format}: {answered:?}");
        assert!(with_findings.get(format).copied().unwrap_or(0) >= 40, "{format}: {with_findings:?}");
    }
}

fn pairs(value: &Value) -> DependencyMap {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|pair| {
            (text(&pair[0]).to_owned(), pair[1].as_array().unwrap().iter().map(|spec| text(spec).to_owned()).collect())
        })
        .collect()
}

#[test]
fn replays_the_resolution_paths() {
    let corpus = corpus();
    let graphs = corpus["graphs"].as_array().expect("graphs");
    let (mut answered, mut declined, mut with_paths) = (0, 0, 0);

    for case in graphs {
        let entries: Vec<Entry> = case["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| Entry {
                name: text(&entry["name"]).to_owned(),
                version: text(&entry["version"]).to_owned(),
                hash: None,
                dependencies: pairs(&entry["dependencies"]),
                peer_dependencies: pairs(&entry["peerDependencies"]),
                optional_dependencies: pairs(&entry["optionalDependencies"]),
            })
            .collect();
        let roots = case["roots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|root| (text(&root[0]).to_owned(), text(&root[1]).to_owned()))
            .collect();
        let number = case["n"].as_u64().unwrap();
        let Ok(graph) = Graph::from_parts(&entries, roots) else {
            declined += 1;

            continue;
        };

        for (target, expected) in case["targets"].as_array().unwrap().iter().zip(case["expected"].as_array().unwrap()) {
            let Ok(paths) = graph.paths((text(&target[0]), text(&target[1]))) else {
                declined += 1;

                continue;
            };
            let expected: Vec<Vec<Hop>> = expected
                .as_array()
                .expect("the walk of the corpus does not throw")
                .iter()
                .map(|path| {
                    path.as_array()
                        .unwrap()
                        .iter()
                        .map(|hop| (text(&hop[0]).to_owned(), text(&hop[1]).to_owned()))
                        .collect()
                })
                .collect();

            assert_eq!(paths, expected, "graph {number}, target {target}");

            answered += 1;
            with_paths += usize::from(!paths.is_empty());
        }
    }

    assert!(graphs.len() >= 400);
    assert!(answered >= 1000 && declined * 10 < answered, "answered {answered}, declined {declined}");
    assert!(with_paths >= 300, "{with_paths} targets with a path");
}

#[test]
fn replays_node_semver_satisfies() {
    let corpus = corpus();
    let (mut answered, mut declined, mut matched) = (0, 0, 0);

    for case in corpus["satisfies"].as_array().expect("satisfies") {
        let (version, range) = (text(&case["version"]), text(&case["range"]));

        match satisfies_range(version, range) {
            Ok(result) => {
                assert_eq!(result, case["expected"].as_bool().unwrap(), "{version:?} satisfies {range:?}");

                answered += 1;
                matched += usize::from(result);
            }
            Err(_) => declined += 1,
        }
    }

    assert!(answered >= 1000 && declined * 4 < answered, "answered {answered}, declined {declined}");
    assert!(matched >= 150, "{matched} versions satisfy their range");
}
