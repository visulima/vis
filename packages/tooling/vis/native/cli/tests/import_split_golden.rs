//! The native `vis import` and `vis split` against what the Node CLI did for the same workspaces (the `split` cases follow with the
//! native `split` answer)
//! (`tests/fixtures/import-split-golden.json`, written by `scripts/capture-import-split-golden.mjs`): the mistakes the two report
//! before they start git, and the directory a refused `split --remove` leaves behind. The exit status, stdout, stderr (the
//! directory of the case named `<BASE>`) and the whole tree the run ends in, with its modes, must be the capture's, with no Node
//! at hand. The binary is started with `VIS_PARITY_DECLINE`, so a case it hands to Node fails here (exit 70) instead of passing
//! through a missing fallback.
//!
//! The workspace is a real git repository of one commit (the identity and the clock fixed, no user configuration), and the
//! binary runs under the umask 022 the capture ran under.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs;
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
    command: String,
    args: Vec<String>,
    #[serde(default)]
    files: BTreeMap<String, String>,
    #[serde(default)]
    dirty: BTreeMap<String, String>,
    #[serde(default)]
    base_files: BTreeMap<String, String>,
    #[serde(default)]
    dirs: Vec<String>,
    #[serde(default)]
    dirs_base: Vec<String>,
    git: Option<bool>,
    expected: Expected,
}

#[derive(Deserialize)]
struct Expected {
    status: i32,
    stdout: String,
    stderr: String,
    tree: BTreeMap<String, String>,
}

const BASE: [(&str, &str); 5] = [
    ("package.json", "{\n  \"name\": \"root\",\n  \"private\": true\n}\n"),
    ("packages/app/package.json", "{\"name\":\"@s/app\"}\n"),
    ("packages/lib/package.json", "{\"name\":\"lib\"}\n"),
    ("pnpm-lock.yaml", "lockfileVersion: 9\n"),
    ("pnpm-workspace.yaml", "packages:\n  - \"packages/*\"\n"),
];

/// What the git of a case sees: no user configuration, a fixed identity and clock.
const GIT_ENVIRONMENT: [(&str, &str); 8] = [
    ("GIT_AUTHOR_DATE", "2020-01-01T00:00:00Z"),
    ("GIT_AUTHOR_EMAIL", "vis@example.test"),
    ("GIT_AUTHOR_NAME", "vis"),
    ("GIT_COMMITTER_DATE", "2020-01-01T00:00:00Z"),
    ("GIT_COMMITTER_EMAIL", "vis@example.test"),
    ("GIT_COMMITTER_NAME", "vis"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
];

fn write(directory: &Path, files: &BTreeMap<String, String>) {
    for (name, content) in files {
        let path = directory.join(name);

        fs::create_dir_all(path.parent().expect("a parent")).expect("create directory");
        fs::write(path, content).expect("write file");
    }
}

fn git(cwd: &Path, args: &[&str]) {
    let output = Command::new("git").args(args).current_dir(cwd).envs(GIT_ENVIRONMENT).output().expect("run git");

    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
}

/// The directory of the case and its workspace.
fn materialise(case: &Case, base: &Path) -> PathBuf {
    let root = base.join("w");
    let files: BTreeMap<String, String> = BASE
        .iter()
        .map(|(name, content)| ((*name).to_owned(), (*content).to_owned()))
        .chain(case.files.clone())
        .collect();

    fs::create_dir_all(&root).expect("create workspace");
    write(&root, &files);

    for directory in &case.dirs {
        fs::create_dir_all(root.join(directory)).expect("create directory");
    }

    if case.git != Some(false) {
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["add", "-A", "--force"]);
        git(&root, &["-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "fixture"]);
    }

    write(&root, &case.dirty);
    write(base, &case.base_files);

    for directory in &case.dirs_base {
        fs::create_dir_all(base.join(directory)).expect("create directory");
    }

    root
}

/// Every file and directory below `base` but the repository, as the capture lists them: `dir <mode>` or `file <mode> <hex>`.
fn tree(base: &Path) -> BTreeMap<String, String> {
    use std::os::unix::fs::PermissionsExt;

    fn walk(base: &Path, directory: &Path, entries: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(directory).expect("read directory") {
            let path = entry.expect("an entry").path();
            let name = path.strip_prefix(base).expect("below base").to_string_lossy().into_owned();

            if path.file_name().is_some_and(|file| file == ".git") {
                continue;
            }

            let metadata = fs::symlink_metadata(&path).expect("metadata");
            let mode = metadata.permissions().mode() & 0o777;

            if metadata.is_dir() {
                entries.insert(name, format!("dir {mode:o}"));
                walk(base, &path, entries);
            } else {
                let hex: String = fs::read(&path).expect("read").iter().map(|byte| format!("{byte:02x}")).collect();

                entries.insert(name, format!("file {mode:o} {hex}"));
            }
        }
    }

    let mut entries = BTreeMap::new();

    walk(base, base, &mut entries);

    entries
}

#[test]
fn the_binary_does_what_node_did() {
    let fixture: Fixture =
        serde_json::from_str(include_str!("fixtures/import-split-golden.json")).expect("the golden fixture parses");
    let mut failures = Vec::new();

    for (index, case) in fixture.cases.iter().enumerate() {
        // Under `/tmp` as the capture is.
        let base = fs::canonicalize("/tmp")
            .expect("/tmp")
            .join(format!("vig-{:06}", (u64::from(std::process::id()) * 100 + index as u64) % 1_000_000));
        let base_text = base.to_string_lossy().into_owned();

        fs::remove_dir_all(&base).ok();
        fs::create_dir_all(&base).expect("create case directory");

        let root = materialise(case, &base);
        let args: Vec<String> = case.args.iter().map(|argument| argument.replace("<BASE>", &base_text)).collect();
        let output = Command::new("/bin/sh")
            .args(["-c", "umask 022 && exec \"$0\" \"$@\"", env!("CARGO_BIN_EXE_vis"), &case.command])
            .args(&args)
            .current_dir(&root)
            .env_clear()
            .envs(GIT_ENVIRONMENT)
            .env("CI", "1")
            .env("HOME", base.join("h"))
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("VIS_NO_UPDATE_CHECK", "1")
            .env("VIS_PARITY_DECLINE", "1")
            .stdin(Stdio::null())
            .output()
            .expect("run binary");
        let stdout = String::from_utf8_lossy(&output.stdout).replace(&base_text, "<BASE>");
        let stderr = String::from_utf8_lossy(&output.stderr).replace(&base_text, "<BASE>");
        let mut problems = Vec::new();

        if output.status.code() != Some(case.expected.status) {
            problems.push(format!("status {:?}, expected {}", output.status.code(), case.expected.status));
        }

        if stdout != case.expected.stdout {
            problems.push(format!("stdout\n{stdout}\nexpected\n{}", case.expected.stdout));
        }

        if stderr != case.expected.stderr {
            problems.push(format!("stderr\n{stderr}\nexpected\n{}", case.expected.stderr));
        }

        let after = tree(&base);

        if after != case.expected.tree {
            let differing: Vec<&String> = after
                .keys()
                .chain(case.expected.tree.keys())
                .filter(|name| after.get(*name) != case.expected.tree.get(*name))
                .collect();

            problems.push(format!("tree differs at {differing:?}"));
        }

        if !problems.is_empty() {
            failures.push(format!("{}: {}", case.name, problems.join("\n")));
        }

        fs::remove_dir_all(&base).ok();
    }

    assert!(failures.is_empty(), "the binary differs from the capture of Node:\n{}", failures.join("\n\n"));
}
