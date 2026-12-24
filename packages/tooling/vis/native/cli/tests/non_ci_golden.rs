//! The native commands outside CI against what the Node CLI did for the same workspaces with `CI` unset and no terminal on stdin,
//! stdout or stderr (`tests/fixtures/non-ci-golden.json`, written by `__tests__/native/non-ci-golden.test.ts`; plan 025, decision 1b):
//! a case marked `native` must end with the exit status, the two streams (the workspace named `<ROOT>`, the clock of a pail line
//! `<TIME>`) and the files the capture recorded, except that Node prints one warning on stderr outside CI for a workspace root with no
//! config (`FIRST_RUN_WARNING`) which the binary leaves out, and any other case must be handed to Node before the binary prints or
//! writes a thing. The binary is started with `VIS_PARITY_DECLINE`, so a case it hands to Node ends with exit 70 here instead of
//! passing through a missing fallback. No Node is at hand.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use serde::Deserialize;

/// What Node prints on stderr, outside CI, for a workspace root that has no `vis.config` (`config-loader.ts`).
const FIRST_RUN_WARNING: &str =
    "No vis.config.ts found. Run 'vis init' to create one with best-practice security defaults.\n";

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<Case>,
    workspace: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    files: BTreeMap<String, String>,
    #[serde(default)]
    home: BTreeMap<String, String>,
    native: bool,
    #[serde(default)]
    written: Vec<String>,
    expected: Expected,
}

#[derive(Deserialize)]
struct Expected {
    status: i32,
    stdout: String,
    stderr: String,
    files: BTreeMap<String, Option<String>>,
}

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("create directory");
    fs::write(path, content).expect("write file");
}

/// The clock of a pail line, which differs between the capture and this run.
fn mask_clock(text: &str) -> String {
    regex::Regex::new(r"(?-u:\b\d{2}:\d{2}:\d{2}\b)").expect("a valid pattern").replace_all(text, "<TIME>").into_owned()
}

#[test]
fn the_binary_answers_outside_ci_as_node_did() {
    let fixture: Fixture =
        serde_json::from_str(include_str!("fixtures/non-ci-golden.json")).expect("the golden fixture parses");
    let mut failures = Vec::new();

    for (index, case) in fixture.cases.iter().enumerate() {
        let base = fs::canonicalize("/tmp")
            .expect("/tmp")
            .join(format!("vng-{:06}", (u64::from(std::process::id()) * 100 + index as u64) % 1_000_000));
        let base_text = base.to_string_lossy().into_owned();
        let root = base.join("w");

        fs::create_dir_all(&root).expect("create case directory");
        fs::create_dir_all(base.join("h")).expect("create home directory");

        for (name, content) in &case.home {
            write(&base.join("h").join(name), content);
        }

        for (name, content) in fixture.workspace.iter().chain(&case.files) {
            write(&root.join(name), content);
        }

        // What the paths hold before the run, to see that a hand-over leaves them alone.
        let location =
            |name: &str| name.strip_prefix("~/").map_or_else(|| root.join(name), |rest| base.join("h").join(rest));
        let before: Vec<Option<String>> =
            case.written.iter().map(|name| fs::read_to_string(location(name)).ok()).collect();

        let output = Command::new(env!("CARGO_BIN_EXE_vis"))
            .args(&case.args)
            .current_dir(&root)
            .env_clear()
            // A terminal size, as in the capture: a pail line wraps the same whatever the length of the workspace path.
            .env("COLUMNS", "200")
            .env("HOME", base.join("h"))
            .env("LINES", "50")
            .env("PATH", "")
            .env("VIS_NO_UPDATE_CHECK", "1")
            .env("VIS_PARITY_DECLINE", "1")
            .envs(&case.env)
            .stdin(Stdio::null())
            .output()
            .expect("run binary");
        let mask = |bytes: &[u8]| mask_clock(&String::from_utf8_lossy(bytes).replace(&base_text, "<ROOT>"));
        let stdout = mask(&output.stdout);
        let stderr = mask(&output.stderr);
        let mut problems = Vec::new();

        if case.native {
            let expected_stderr = case.expected.stderr.replacen(FIRST_RUN_WARNING, "", 1);

            if output.status.code() != Some(case.expected.status) {
                problems.push(format!("status {:?}, expected {}", output.status.code(), case.expected.status));
            }

            if stdout != case.expected.stdout {
                problems.push(format!("stdout\n{stdout}\nexpected\n{}", case.expected.stdout));
            }

            if stderr != expected_stderr {
                problems.push(format!("stderr\n{stderr}\nexpected\n{expected_stderr}"));
            }

            for name in &case.written {
                let content = fs::read_to_string(location(name)).ok().map(|text| text.replace(&base_text, "<ROOT>"));

                if content != case.expected.files.get(name).cloned().flatten() {
                    problems.push(format!("{name}: {content:?}, expected {:?}", case.expected.files.get(name)));
                }
            }
        } else {
            if output.status.code() != Some(70) {
                problems.push(format!("status {:?}, expected a hand-over (70)", output.status.code()));
            }

            if !stdout.is_empty() || !stderr.is_empty() {
                problems.push(format!("a hand-over printed\n{stdout}\n{stderr}"));
            }

            for (name, was) in case.written.iter().zip(&before) {
                if fs::read_to_string(location(name)).ok() != *was {
                    problems.push(format!("{name} was changed by a run that hands over"));
                }
            }
        }

        if !problems.is_empty() {
            failures.push(format!("{}: {}", case.name, problems.join("\n")));
        }

        fs::remove_dir_all(&base).ok();
    }

    assert!(failures.is_empty(), "the binary differs from the capture of Node:\n{}", failures.join("\n\n"));
}
