//! The binary's half of the routing fixture shared with the Node launcher
//! (`__tests__/native/routing-fixture.test.ts`): for every case that names a `binary` route, the
//! binary must answer natively or hand the call to Node, as the fixture says.
//!
//! A delegation is seen through an unlaunchable Node: the binary then exits 127 with "this run
//! needs Node, but ...", while a native answer never gets that far. Unix only: the launcher keeps
//! the Windows cases away from the binary, and the empty `PATH` trick is a Unix one.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<Case>,
}

/// Where a call ends up: the binary answers it itself, or it hands it to the Node CLI.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Route {
    Native,
    Node,
}

/// What running the binary on a case showed.
enum Outcome {
    Route(Route),
    /// Neither a native answer nor a Node hand-off: killed by a signal, a panic, or an exit 70 (the
    /// parity tests' silent decline, which this test never asks for).
    Unexpected(String),
}

// `launcher` and `note` belong to the Node half of the fixture; they are named here so that
// `deny_unknown_fields` still catches a misspelt key.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    args: Vec<String>,
    binary: Option<Route>,
    /// A directory below the project root to run in.
    directory: Option<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    files: BTreeMap<String, String>,
    #[serde(default)]
    interactive: bool,
    #[serde(rename = "launcher")]
    _launcher: Route,
    #[serde(rename = "note")]
    _note: Option<String>,
    platform: Option<String>,
    /// stdin is a terminal: the launcher's half of a case that outside CI would stop at a prompt. The binary cannot be given one.
    #[serde(default, rename = "stdinIsTerminal")]
    stdin_is_terminal: bool,
    /// Put an executable `pnpm`, `npm`, `yarn` and `bun` that exit 0 on `PATH`. A command that runs the
    /// package manager natively then answers instead of failing to find one and handing over to Node.
    #[serde(default, rename = "stubPackageManagers")]
    stub_package_managers: bool,
    /// Put a `git` on `PATH` that answers `rev-parse --is-inside-work-tree` the way the case needs, so a command that
    /// asks git whether the root is a repository answers instead of failing to start git and handing over to Node.
    git: Option<GitStub>,
}

/// What the stub `git` says to `rev-parse --is-inside-work-tree`.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum GitStub {
    /// `true`, exit 0: the root is a working tree.
    Inside,
    /// `fatal: not a git repository`, exit 128.
    Outside,
    /// A working tree with no change: `true` for the working-tree question and nothing for `status --porcelain`. Any other
    /// call of the `Inside` stub prints `true`, which reads as a change.
    Clean,
}

/// A JS-only workspace that the gated commands (`list`, `clean`) accept; a case's `files` come on top.
const PROJECT: [(&str, &str); 4] = [
    ("package.json", "{\"name\":\"t\"}"),
    ("pnpm-lock.yaml", "lockfileVersion: 9\n"),
    ("pnpm-workspace.yaml", "packages:\n  - \"packages/*\"\n"),
    ("packages/a/package.json", "{\"name\":\"a\",\"version\":\"1.0.0\",\"scripts\":{\"build\":\"x\"}}"),
];

/// Writes a project file. One that starts with `#!` is a script and is made executable, so a case can put a
/// command in `node_modules/.bin` that actually starts.
fn write_file(directory: &Path, name: &str, content: &str) {
    use std::os::unix::fs::PermissionsExt;

    let path = directory.join(name);

    fs::create_dir_all(path.parent().expect("file has a parent")).expect("create project directory");
    fs::write(&path, content).expect("write project file");

    if content.starts_with("#!") {
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("make script executable");
    }
}

/// A directory holding a `pnpm`, `npm`, `yarn` and `bun` that do nothing and succeed.
fn stub_package_managers(directory: &Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let stubs = directory.join("stub-package-managers");

    fs::create_dir_all(&stubs).expect("create stub directory");

    for name in ["pnpm", "npm", "yarn", "bun"] {
        let path = stubs.join(name);

        fs::write(&path, "#!/bin/sh\nexit 0\n").expect("write stub package manager");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("make stub executable");
    }

    stubs
}

/// A directory holding a `git` that only answers the working-tree question (and, for `Clean`, the status one).
fn stub_git(directory: &Path, answer: GitStub) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let stub = directory.join("stub-git");
    let script = match answer {
        GitStub::Inside => "#!/bin/sh\necho true\n",
        GitStub::Outside => "#!/bin/sh\necho 'fatal: not a git repository' >&2\nexit 128\n",
        GitStub::Clean => "#!/bin/sh\ncase \"$1\" in\n  status) exit 0 ;;\nesac\necho true\n",
    };

    fs::create_dir_all(&stub).expect("create stub git directory");
    fs::write(stub.join("git"), script).expect("write stub git");
    fs::set_permissions(stub.join("git"), fs::Permissions::from_mode(0o755)).expect("make stub git executable");

    stub
}

fn run_case(case: &Case, directory: &Path, empty_path: &Path) -> Outcome {
    for (name, content) in PROJECT {
        write_file(directory, name, content);
    }

    for (name, content) in &case.files {
        write_file(directory, name, content);
    }

    let working_directory =
        case.directory.as_ref().map_or_else(|| directory.to_path_buf(), |below| directory.join(below));

    fs::create_dir_all(&working_directory).expect("create working directory");

    let output = Command::new(env!("CARGO_BIN_EXE_vis"))
        .args(&case.args)
        .current_dir(&working_directory)
        .env_clear()
        // No package manager on PATH: a native pm command fails to spawn instead of running one.
        .env("PATH", {
            let mut stubs = Vec::new();

            if case.stub_package_managers {
                stubs.push(stub_package_managers(directory));
            }

            if let Some(answer) = case.git {
                stubs.push(stub_git(directory, answer));
            }

            if stubs.is_empty() {
                stubs.push(empty_path.to_path_buf());
            }

            std::env::join_paths(stubs).expect("join PATH")
        })
        .env("VIS_NODE", "/nonexistent/node")
        .env("VIS_FALLBACK_ENTRY", "/nonexistent/bin.js")
        // A terminal size, so help is not handed to Node to look the width up.
        .env("COLUMNS", "80")
        .env("LINES", "24")
        .envs(&case.env)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run binary");

    let stderr = String::from_utf8_lossy(&output.stderr);

    match output.status.code() {
        // A native pm command on the empty `PATH` also ends 127, so the hand-over is told by its own line.
        Some(127) if stderr.contains("this run needs Node, but") => Outcome::Route(Route::Node),
        Some(70 | 101) | None => Outcome::Unexpected(format!("{:?}: {stderr}", output.status)),
        Some(_) => Outcome::Route(Route::Native),
    }
}

#[test]
fn binary_routes_match_the_shared_fixture() {
    let fixture: Fixture = serde_json::from_str(include_str!("fixtures/routing.json")).expect("routing fixture parses");
    let base = std::env::temp_dir().join(format!("vis-routing-{}", std::process::id()));
    let empty_path = base.join("empty");
    let mut failures = Vec::new();
    let mut checked = 0;

    fs::create_dir_all(&empty_path).expect("create empty PATH directory");

    for (index, case) in fixture.cases.iter().enumerate() {
        // The launcher's platform and terminal rules have no counterpart here: the binary cannot be
        // given a terminal, and on Windows the launcher keeps the call away from it.
        let Some(expected) = case.binary.filter(|_| {
            case.platform.as_deref().unwrap_or("linux") == "linux" && !case.interactive && !case.stdin_is_terminal
        }) else {
            continue;
        };

        // A fresh project per case: `clean` and `ignore --write` change the directory they run in.
        let directory = base.join(index.to_string());

        fs::create_dir_all(&directory).expect("create case directory");

        checked += 1;

        match run_case(case, &directory, &empty_path) {
            Outcome::Route(actual) if actual == expected => {}
            Outcome::Route(actual) => failures.push(format!(
                "vis {:?} with {:?}: fixture says {expected:?}, binary went {actual:?}",
                case.args, case.env
            )),
            Outcome::Unexpected(detail) => failures.push(format!(
                "vis {:?} with {:?}: binary neither answered nor delegated ({detail})",
                case.args, case.env
            )),
        }
    }

    fs::remove_dir_all(&base).ok();

    assert!(checked > 0, "no case names a binary route");
    assert!(failures.is_empty(), "routes differ from the fixture:\n{}", failures.join("\n"));
}
