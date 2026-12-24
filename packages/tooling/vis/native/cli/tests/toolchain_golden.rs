//! The native `vis toolchain status` and `vis toolchain use` against what the Node CLI did for the same workspaces
//! (`tests/fixtures/toolchain-golden.json`, written by `scripts/capture-toolchain-golden.mjs`): the exit status, stdout and stderr
//! (the clock of pail's header masked, the workspace named `<ROOT>`) and the files a case names must be the capture's, with no Node
//! at hand. The binary is started with `VIS_PARITY_DECLINE`, so a case it hands to Node fails here (exit 70) instead of passing
//! through a missing fallback.
//!
//! A tool of a case prints the version its entry of `tools` names; a manager answers `--version` (and, for the commands that start
//! one, records any other call in `.calls` of its working directory and ends with its entry of `managers`).

#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    args: Vec<String>,
    #[serde(default)]
    files: BTreeMap<String, String>,
    #[serde(default)]
    tools: BTreeMap<String, String>,
    #[serde(default)]
    managers: BTreeMap<String, i32>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    files_after: Vec<String>,
    expected: Expected,
}

#[derive(Deserialize)]
struct Expected {
    status: i32,
    stdout: String,
    stderr: String,
    files: BTreeMap<String, Option<String>>,
}

const BASE: [(&str, &str); 3] = [
    ("package.json", "{\n  \"name\": \"root\",\n  \"private\": true\n}\n"),
    ("pnpm-lock.yaml", "lockfileVersion: 9\n"),
    ("pnpm-workspace.yaml", "packages:\n  - \"packages/*\"\n"),
];

fn write(path: &Path, content: &str, mode: u32) {
    fs::create_dir_all(path.parent().expect("a parent")).expect("create directory");
    fs::write(path, content).expect("write file");
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set mode");
}

/// `HH:MM:SS` of pail's header, as `HH:MM:SS`.
fn mask(text: &str, base: &str) -> String {
    let text = text.replace(base, "<ROOT>");
    let bytes = text.as_bytes();
    let mut masked = String::with_capacity(text.len());
    let mut index = 0;

    while index < text.len() {
        let clock = bytes.get(index..index + 8).is_some_and(|window| {
            window
                .iter()
                .enumerate()
                .all(|(position, byte)| if matches!(position, 2 | 5) { *byte == b':' } else { byte.is_ascii_digit() })
        });

        if clock {
            masked.push_str("HH:MM:SS");
            index += 8;
        } else {
            let character = text[index..].chars().next().expect("a character");

            masked.push(character);
            index += character.len_utf8();
        }
    }

    masked
}

fn run(case: &Case, base: &Path) -> (std::process::Output, PathBuf) {
    let root = base.join("w");
    let stubs = base.join("s");

    for (name, content) in BASE {
        write(&root.join(name), content, 0o644);
    }

    for (name, content) in &case.files {
        write(&root.join(name), content, 0o644);
    }

    fs::create_dir_all(&stubs).expect("create stub directory");

    for (name, version) in &case.tools {
        write(&stubs.join(name), &format!("#!/bin/sh\necho {version}\n"), 0o755);
    }

    for (name, status) in &case.managers {
        let script = format!("#!/bin/sh\ncase \"$1\" in\n  --version) echo 1.2.3; exit 0 ;;\nesac\necho \"$@\" >> .calls\nexit {status}\n");

        write(&stubs.join(name), &script, 0o755);
    }

    let output = Command::new(env!("CARGO_BIN_EXE_vis"))
        .arg("toolchain")
        .args(&case.args)
        .current_dir(&root)
        .env_clear()
        .env("CI", "1")
        .env("HOME", base.join("h"))
        .env("PATH", &stubs)
        .env("VIS_NO_UPDATE_CHECK", "1")
        .env("VIS_PARITY_DECLINE", "1")
        .envs(&case.env)
        .stdin(Stdio::null())
        .output()
        .expect("run binary");

    (output, root)
}

#[test]
fn the_binary_does_what_node_did() {
    let fixture: Fixture =
        serde_json::from_str(include_str!("fixtures/toolchain-golden.json")).expect("the golden fixture parses");
    let mut failures = Vec::new();

    for (index, case) in fixture.cases.iter().enumerate() {
        // Under `/tmp` as the capture is, so that a path that pail prints is as long as it was there.
        let base = fs::canonicalize("/tmp")
            .expect("/tmp")
            .join(format!("vtg-{:06}", (u64::from(std::process::id()) * 100 + index as u64) % 1_000_000));
        let base_text = base.to_string_lossy().into_owned();

        fs::create_dir_all(&base).expect("create case directory");

        let (output, root) = run(case, &base);
        let mut problems = Vec::new();
        let stdout = mask(&String::from_utf8_lossy(&output.stdout), &base_text);
        let stderr = mask(&String::from_utf8_lossy(&output.stderr), &base_text);

        if output.status.code() != Some(case.expected.status) {
            problems.push(format!("status {:?}, expected {}", output.status.code(), case.expected.status));
        }

        if stdout != case.expected.stdout {
            problems.push(format!("stdout\n{stdout}\nexpected\n{}", case.expected.stdout));
        }

        if stderr != case.expected.stderr {
            problems.push(format!("stderr\n{stderr}\nexpected\n{}", case.expected.stderr));
        }

        for name in &case.files_after {
            let content = fs::read_to_string(root.join(name)).ok().map(|text| mask(&text, &base_text));

            if content != case.expected.files.get(name).cloned().flatten() {
                problems.push(format!("{name}: {content:?}, expected {:?}", case.expected.files.get(name)));
            }
        }

        if !problems.is_empty() {
            failures.push(format!("{}: {}", case.name, problems.join("\n")));
        }

        fs::remove_dir_all(&base).ok();
    }

    assert!(failures.is_empty(), "the binary differs from the capture of Node:\n{}", failures.join("\n\n"));
}
