//! The native `vis docker scaffold` against what the Node CLI did for the same workspaces
//! (`tests/fixtures/docker-scaffold-golden.json`, written by `__tests__/native/docker-scaffold-prune-golden.test.ts`): a case marked
//! `native` must end with the exit status, the two streams (the workspace named `<ROOT>`) and the files the capture recorded, and
//! any other must be handed to Node before the binary prints or writes a thing. The binary is started with `VIS_PARITY_DECLINE`, so
//! a case it hands to Node ends with exit 70 here instead of passing through a missing fallback. No Node is at hand.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<Case>,
    written: Vec<String>,
    workspace: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    args: Vec<String>,
    files: BTreeMap<String, String>,
    native: bool,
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

#[test]
fn the_binary_scaffolds_and_prunes_as_node_did() {
    let fixture: Fixture =
        serde_json::from_str(include_str!("fixtures/docker-scaffold-golden.json")).expect("the golden fixture parses");
    let mut failures = Vec::new();

    for (index, case) in fixture.cases.iter().enumerate() {
        let base = fs::canonicalize("/tmp")
            .expect("/tmp")
            .join(format!("vsg-{:06}", (u64::from(std::process::id()) * 100 + index as u64) % 1_000_000));
        let base_text = base.to_string_lossy().into_owned();
        let root = base.join("w");

        fs::create_dir_all(&root).expect("create case directory");
        write(&root.join("pnpm-lock.yaml"), "lockfileVersion: 9\n");

        for (name, content) in fixture.workspace.iter().chain(&case.files) {
            write(&root.join(name), content);
        }

        // What the written paths hold before the run, to see that a hand-over leaves them alone.
        let before: Vec<Option<String>> =
            fixture.written.iter().map(|name| fs::read_to_string(root.join(name)).ok()).collect();
        let output = Command::new(env!("CARGO_BIN_EXE_vis"))
            .args(["docker", "scaffold"])
            .args(&case.args)
            .current_dir(&root)
            .env_clear()
            .env("CI", "1")
            .env("HOME", base.join("h"))
            .env("PATH", "")
            .env("VIS_NO_UPDATE_CHECK", "1")
            .env("VIS_PARITY_DECLINE", "1")
            .stdin(Stdio::null())
            .output()
            .expect("run binary");
        let stdout = String::from_utf8_lossy(&output.stdout).replace(&base_text, "<ROOT>");
        let stderr = String::from_utf8_lossy(&output.stderr).replace(&base_text, "<ROOT>");
        let mut problems = Vec::new();

        if case.native {
            if output.status.code() != Some(case.expected.status) {
                problems.push(format!("status {:?}, expected {}", output.status.code(), case.expected.status));
            }

            if stdout != case.expected.stdout {
                problems.push(format!("stdout\n{stdout}\nexpected\n{}", case.expected.stdout));
            }

            if stderr != case.expected.stderr {
                problems.push(format!("stderr\n{stderr}\nexpected\n{}", case.expected.stderr));
            }

            for name in &fixture.written {
                let content = fs::read_to_string(root.join(name)).ok().map(|text| text.replace(&base_text, "<ROOT>"));

                if content != case.expected.files.get(name).cloned().flatten() {
                    problems.push(format!("{name}: {content:?}, expected {:?}", case.expected.files.get(name)));
                }
            }
        } else {
            if output.status.code() != Some(70) {
                problems.push(format!("status {:?}, expected a hand-over (70)", output.status.code()));
            }

            if !stdout.is_empty() {
                problems.push(format!("a hand-over printed\n{stdout}"));
            }

            // What an earlier scaffold left stays as it was, and nothing new is written.
            for (name, was) in fixture.written.iter().zip(&before) {
                if fs::read_to_string(root.join(name)).ok() != *was {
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
