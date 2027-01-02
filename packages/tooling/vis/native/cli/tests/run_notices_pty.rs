//! What follows a terminal `vis run` (an upgrade notice, a tip, the sponsor line, the MCP promo), printed by the binary and
//! held to Node's, on a real pseudo-terminal: the bytes that reach the terminal, the state files afterwards, every opt-out,
//! what is left to Node, and the refresh of the upgrade cache.
//!
//! The reference is Node's own code: the CLI's internal entry (`vis __post-command`, which runs the function the Node CLI
//! runs after a command) started on a pty of its own with the same home, the same state and the same environment. The
//! native run answers through the route that still needs `VIS_CLI_TEST`, so `VIS_PARITY_NOTICES=1` makes its notice step
//! ignore that variable. A home is a scratch directory and the registry a stub on the loopback: nothing here reads the
//! real home or the network.
//!
//! These tests need a built Node package (`packages/tooling/vis/dist`); without one they skip, and in CI they fail.

#![cfg(unix)]

#[path = "support/pty.rs"]
mod pty;

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pty::{assert_restored, run_driver, Run, Setup, Step};

const VIS: &str = env!("CARGO_BIN_EXE_vis");
const MINUTE: u64 = 60_000;

/// The tests that start a refresh of the upgrade cache look for the processes it leaves, which another test's would confuse.
static REFRESH: Mutex<()> = Mutex::new(());

fn package_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap().to_path_buf()
}

/// The Node CLI's entry, when the package is built.
fn node_entry() -> Option<PathBuf> {
    let entry = package_dir().join("dist").join("bin.js");

    if entry.is_file() {
        return Some(entry);
    }

    assert!(std::env::var_os("CI").is_none_or(|value| value.is_empty()), "the Node package is not built (dist/bin.js)");
    eprintln!("skipped: the Node package is not built");

    None
}

fn package_version() -> String {
    let manifest = std::fs::read_to_string(package_dir().join("package.json")).unwrap();

    serde_json::from_str::<serde_json::Value>(&manifest).unwrap()["version"].as_str().unwrap().to_owned()
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A preload for the Node side: `Math.random` answers the numbers of `VIS_PARITY_RANDOM` (the native side reads the same
/// variable), and the registry is the stub of `VIS_PARITY_UPGRADE_REGISTRY`.
const PRELOAD: &str = r#"
const list = (process.env.VIS_PARITY_RANDOM ?? "").split(",").map((item) => Number(item.trim())).filter((number) => !Number.isNaN(number));
if (list.length > 0) {
    let taken = 0;
    Math.random = () => list[Math.min(taken++, list.length - 1)];
}
const registry = process.env.VIS_PARITY_UPGRADE_REGISTRY;
if (registry) {
    const real = globalThis.fetch;
    globalThis.fetch = (url, init) => real(String(url).replace("https://registry.npmjs.org", registry), init);
}
"#;

struct Scene {
    base: PathBuf,
    root: PathBuf,
    /// The home of the native run and the home of the Node reference: seeded alike, compared afterwards.
    native_home: PathBuf,
    node_home: PathBuf,
}

impl Drop for Scene {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn launcher_environment() -> Vec<(String, String)> {
    let mut environment = vec![
        ("PATH".to_owned(), std::env::var("PATH").unwrap_or_default()),
        ("VIS_VERSION".to_owned(), package_version()),
        ("VIS_NODE_VERSION".to_owned(), "v22.1.0".to_owned()),
        ("LANG".to_owned(), "en_US.UTF-8".to_owned()),
    ];

    if cfg!(target_os = "macos") {
        // The native miss path declines a run whose environment lacks what the Node CLI leaves there on macOS.
        // SAFETY: `getuid` cannot fail.
        let uid = unsafe { libc::getuid() };

        environment.push(("__CF_USER_TEXT_ENCODING".to_owned(), format!("0x{uid:X}:0:0")));
    }

    environment
}

/// A pnpm workspace of three script projects whose `vis.config.mjs` is `config`, with one cache entry per task, made by a
/// plain run of the binary, so that the run under test is a view of hits. `failing` makes the tasks end in a failure
/// instead (nothing is cached then).
fn make_scene(tag: &str, config: &str, failing: bool) -> Option<Scene> {
    let npm = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .any(|directory| directory.join("npm").is_file());

    if !npm {
        assert!(std::env::var_os("CI").is_none_or(|value| value.is_empty()), "npm is required in CI");
        eprintln!("skipped: npm is not on PATH");

        return None;
    }

    let base = std::env::temp_dir().join(format!("vis-notices-pty-{}-{tag}", std::process::id()));
    let root = base.join("ws");
    let scene = Scene { native_home: base.join("home-native"), node_home: base.join("home-node"), base, root };

    let _ = std::fs::remove_dir_all(&scene.base);
    std::fs::create_dir_all(&scene.native_home).unwrap();
    std::fs::create_dir_all(&scene.node_home).unwrap();
    write(&scene.root.join("package.json"), "{ \"name\": \"notices-fixture\", \"private\": true }\n");
    write(&scene.root.join("pnpm-workspace.yaml"), "packages:\n  - packages/*\n");
    write(&scene.root.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n\nimporters:\n  .: {}\n");
    write(&scene.root.join("node_modules/.pnpm/lock.yaml"), "lockfileVersion: '9.0'\n\nimporters:\n  .: {}\n");
    write(&scene.root.join("vis.config.mjs"), config);

    for (index, name) in ["app", "core", "docs"].into_iter().enumerate() {
        let script = if failing && index == 0 { "exit 3".to_owned() } else { format!("echo {name}: bundling") };

        write(
            &scene.root.join(format!("packages/{name}/package.json")),
            &format!(
                "{{ \"name\": \"{name}\", \"version\": \"1.0.0\", \"scripts\": {{ \"build\": \"{script}\" }} }}\n"
            ),
        );
    }

    if !failing {
        let filled = Command::new(VIS)
            .args(["run", "build"])
            .current_dir(&scene.root)
            .env_clear()
            .envs(launcher_environment())
            .env("HOME", &scene.native_home)
            .env("CI", "1")
            .env("VIS_PARITY_DECLINE", "1")
            .output()
            .unwrap();

        assert!(
            filled.status.success(),
            "the plain run that fills the cache failed: {} {}",
            String::from_utf8_lossy(&filled.stdout),
            String::from_utf8_lossy(&filled.stderr)
        );
        // Whatever that run wrote under the home is not part of the scene.
        let _ = std::fs::remove_dir_all(&scene.native_home);
        std::fs::create_dir_all(&scene.native_home).unwrap();
    }

    write(&scene.base.join("preload.cjs"), PRELOAD);

    Some(scene)
}

/// The state both homes start from: `files` are paths under the home, and a path of `.vis/state/` is a state file.
fn seed(scene: &Scene, files: &[(&str, String)]) {
    for home in [&scene.native_home, &scene.node_home] {
        for (path, text) in files {
            write(&home.join(path), text);
        }
    }
}

/// Every notice recently shown and the upgrade cache fresh and naming nothing newer: nothing is due.
fn quiet_state() -> Vec<(&'static str, String)> {
    let now = now_ms();

    vec![
        (".vis/state/tips.json", format!("{{\"lastGlobal\":{now},\"perTip\":{{}}}}")),
        (".vis/state/sponsor.json", format!("{{\"lastShown\":{now}}}")),
        (".vis/state/mcp-promote.json", format!("{{\"lastShown\":{now}}}")),
        (
            ".vis/state/upgrade-check.json",
            format!("{{\"lastNoticeAt\":{now},\"lastQueryAt\":{now},\"latestVersion\":\"{}\"}}", package_version()),
        ),
    ]
}

/// `quiet_state` with the entries of `changes` in place of the ones of the same path.
fn state_with(changes: Vec<(&'static str, String)>) -> Vec<(&'static str, String)> {
    let mut state = quiet_state();

    for (path, text) in changes {
        match state.iter_mut().find(|(name, _)| *name == path) {
            Some(entry) => entry.1 = text,
            None => state.push((path, text)),
        }
    }

    state
}

fn view_environment(scene: &Scene, extra: &[(&str, &str)], fallback: Option<&Path>) -> Vec<(String, String)> {
    let mut environment = launcher_environment();

    environment.extend([
        ("HOME".to_owned(), scene.native_home.to_string_lossy().into_owned()),
        ("TERM".to_owned(), "xterm-256color".to_owned()),
        ("COLORTERM".to_owned(), "truecolor".to_owned()),
        ("VIS_CLI_TEST".to_owned(), "1".to_owned()),
        ("VIS_PARITY_NOTICES".to_owned(), "1".to_owned()),
        ("VIS_PARITY_DECLINE".to_owned(), "1".to_owned()),
        // A port nobody listens on, unless a test names a stub: the real registry is never asked.
        ("VIS_PARITY_UPGRADE_REGISTRY".to_owned(), "http://127.0.0.1:9".to_owned()),
    ]);

    if let Some(entry) = fallback {
        environment.push(("VIS_FALLBACK_ENTRY".to_owned(), entry.to_string_lossy().into_owned()));
    }

    for (name, value) in extra {
        environment.retain(|(key, _)| key != name);
        environment.push(((*name).to_owned(), (*value).to_owned()));
    }

    environment
}

/// The native run of `vis run build` (a view of cache hits quit by `q q`, or a failing run left running and quit) on a pty.
fn run_native(scene: &Scene, extra: &[(&str, &str)], fallback: Option<&Path>, failing: bool) -> Run {
    let setup = Setup {
        clean_env: true,
        cwd: Some(scene.root.clone()),
        env: view_environment(scene, extra, fallback),
        ..Setup::default()
    };
    let steps = if failing {
        vec![
            Step::wait("Running target build"),
            Step::wait("docs"),
            Step::sleep(1.0),
            Step::send("q"),
            Step::sleep(0.4),
            Step::send("q"),
        ]
    } else {
        vec![Step::wait("Completed"), Step::send("q").then_wait("Exiting in"), Step::sleep(0.4), Step::send("q")]
    };
    let run = run_driver(&setup, &[VIS.to_owned(), "run".to_owned(), "build".to_owned()], steps).expect("a pty");

    assert_eq!(run.status, i32::from(failing), "{:?}", run.terminal);
    assert_restored(&run);

    run
}

/// Node's own step on a pty: the entry the native binary hands its step to, with Node's notices and no `VIS_CLI_TEST`.
fn run_node(scene: &Scene, entry: &Path, status: u8, extra: &[(&str, &str)]) -> Run {
    let mut environment = launcher_environment();

    environment.extend([
        ("HOME".to_owned(), scene.node_home.to_string_lossy().into_owned()),
        ("TERM".to_owned(), "xterm-256color".to_owned()),
        ("COLORTERM".to_owned(), "truecolor".to_owned()),
        ("VIS_PARITY_UPGRADE_REGISTRY".to_owned(), "http://127.0.0.1:9".to_owned()),
        ("NODE_OPTIONS".to_owned(), format!("--require {}", scene.base.join("preload.cjs").display())),
    ]);

    for (name, value) in extra {
        environment.retain(|(key, _)| key != name);
        environment.push(((*name).to_owned(), (*value).to_owned()));
    }

    let setup = Setup { clean_env: true, cwd: Some(scene.root.clone()), env: environment, ..Setup::default() };
    let command = [
        "node".to_owned(),
        entry.to_string_lossy().into_owned(),
        "__post-command".to_owned(),
        status.to_string(),
        "run".to_owned(),
        "build".to_owned(),
    ];
    let run = run_driver(&setup, &command, Vec::new()).expect("a pty");

    assert_eq!(run.status, 0, "{:?}", run.terminal);

    run
}

/// The state files under a home, each with the timestamps near now replaced by a name, so that two runs a moment apart can be
/// compared. A temporary file left behind is a failure.
fn state_of(home: &Path) -> BTreeMap<String, String> {
    let now = now_ms();
    let mut files = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(home.join(".vis").join("state")) else { return files };

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();

        assert!(!name.ends_with(".tmp"), "a temporary file was left behind: {name}");

        let text = std::fs::read_to_string(entry.path()).unwrap();
        let mut normalised = String::new();
        let mut digits = String::new();

        for character in text.chars().chain(std::iter::once('\0')) {
            if character.is_ascii_digit() {
                digits.push(character);

                continue;
            }

            match digits.parse::<u64>() {
                Ok(number) if digits.len() == 13 && number.abs_diff(now) < 10 * MINUTE => normalised.push_str("<now>"),
                _ => normalised.push_str(&digits),
            }

            digits.clear();

            if character != '\0' {
                normalised.push(character);
            }
        }

        files.insert(name, normalised);
    }

    files
}

/// Whether the text has any of the four notices in it.
fn has_notice(terminal: &str) -> bool {
    ["vis update available", "tip: ", "Enjoying visulima", "vis ships an MCP server"]
        .iter()
        .any(|marker| terminal.contains(marker))
}

/// The native run printed what Node's step printed, as the last thing on the terminal, and both left the same files.
fn assert_as_node(scene: &Scene, native: &Run, node: &Run, what: &str) {
    if node.terminal.is_empty() {
        assert!(!has_notice(&native.terminal), "{what}: Node prints nothing, the binary printed {:?}", native.terminal);
    } else {
        assert!(
            native.terminal.ends_with(&node.terminal),
            "{what}: the binary's terminal does not end with Node's notices.\nNode:   {:?}\nNative: {:?}",
            node.terminal,
            native.terminal
        );
    }

    assert_eq!(state_of(&scene.native_home), state_of(&scene.node_home), "{what}: the state files differ");
}

const CONFIG: &str = "export default { defaultBase: \"main\" };\n";

#[test]
fn every_notice_is_what_node_prints_and_leaves_the_files_node_leaves() {
    let Some(entry) = node_entry() else { return };
    let Some(scene) = make_scene("all", CONFIG, false) else { return };

    // The upgrade cache names a newer version (queried a moment ago), the sponsor line and the promo were never shown, an AI
    // CLI is installed with no vis-mcp entry, and the tip is in its pause.
    seed(
        &scene,
        &state_with(vec![
            (".vis/state/sponsor.json", "{\"lastShown\":0}".to_owned()),
            (".claude/settings.json", "{}".to_owned()),
            (
                ".vis/state/upgrade-check.json",
                format!("{{\"lastNoticeAt\":0,\"lastQueryAt\":{},\"latestVersion\":\"99.0.0\"}}", now_ms()),
            ),
        ]),
    );
    std::fs::remove_file(scene.native_home.join(".vis/state/mcp-promote.json")).unwrap();
    std::fs::remove_file(scene.node_home.join(".vis/state/mcp-promote.json")).unwrap();

    let node = run_node(&scene, &entry, 0, &[]);
    let native = run_native(&scene, &[], None, false);

    // Three notices, in Node's order, and the files that remember them.
    let (upgrade, sponsor, promo) = (
        native.terminal.find("vis update available").unwrap(),
        native.terminal.find("Enjoying visulima").unwrap(),
        native.terminal.find("vis ships an MCP server").unwrap(),
    );

    assert!(upgrade < sponsor && sponsor < promo, "{:?}", native.terminal);
    assert_as_node(&scene, &native, &node, "all three");
    assert!(state_of(&scene.native_home).contains_key("mcp-promote.json"));
}

#[test]
fn a_tip_is_what_node_prints_and_is_remembered_as_node_remembers_it() {
    let Some(entry) = node_entry() else { return };
    let Some(scene) = make_scene("tip", CONFIG, false) else { return };
    let now = now_ms();

    write(&scene.root.join("Dockerfile"), "FROM scratch\n");
    // Five candidates (the two that name `run`, the two of a Dockerfile without a `.dockerignore`, and the occasional
    // reminder) in a state that knows another tip too, and one draw: 0.35 passes only the fourth, `docker-ignore` (0.4).
    seed(
        &scene,
        &state_with(vec![(
            ".vis/state/tips.json",
            format!(
                "{{\"lastGlobal\":{},\"perTip\":{{\"old-tip\":{},\"use-exec\":7}}}}",
                now - 10 * MINUTE,
                now - MINUTE
            ),
        )]),
    );

    let node = run_node(&scene, &entry, 0, &[("VIS_PARITY_RANDOM", "0.35")]);
    let native = run_native(&scene, &[("VIS_PARITY_RANDOM", "0.35")], None, false);

    assert!(native.terminal.contains("tip: No .dockerignore next to your Dockerfile"), "{:?}", native.terminal);
    assert_as_node(&scene, &native, &node, "a tip");

    let state = state_of(&scene.native_home);

    assert!(state["tips.json"].contains("\"docker-ignore\":<now>"), "{state:?}");
    // The new tip goes last, the others keep their place and their values.
    assert!(
        state["tips.json"].contains("\"perTip\":{\"old-tip\":<now>,\"use-exec\":7,\"docker-ignore\":<now>}"),
        "{state:?}"
    );
}

#[test]
fn a_person_with_no_state_gets_the_tip_the_chance_allows_and_nothing_else_is_due_twice() {
    let Some(entry) = node_entry() else { return };
    let Some(scene) = make_scene("natural", CONFIG, false) else { return };

    write(&scene.root.join("Dockerfile"), "FROM scratch\n");
    write(&scene.root.join(".dockerignore"), "node_modules\n");

    // Without a fixed draw the tips of this workspace (graph 0.1, affected 0.2, docker-lint 0.3, reminder 0.05) come up at
    // random: the chance is the table's. Until one does, a run prints no tip and writes no tip file; when it does it is one
    // of the four, and the file holds exactly that one.
    let mut seen = None;

    for attempt in 0..60 {
        let state = state_with(vec![(".vis/state/tips.json", "{\"lastGlobal\":0,\"perTip\":{}}".to_owned())]);

        seed(&scene, &state);

        let run = run_native(&scene, &[], None, false);
        let terminal = run.terminal;

        if terminal.contains("tip: ") {
            seen = Some((attempt, terminal));

            break;
        }

        assert_eq!(state_of(&scene.native_home)["tips.json"], "{\"lastGlobal\":0,\"perTip\":{}}", "no tip, no write");
    }

    let (_, terminal) = seen.expect("in 60 runs of four tips of chance 0.1, 0.2, 0.3 and 0.05 one was shown");
    let tips = [
        ("vis graph", "graph-command"),
        ("vis affected", "affected-command"),
        ("vis docker lint", "docker-lint"),
        ("vis self-update --check", "upgrade-check"),
    ];
    let (_, id) = tips.iter().find(|(text, _)| terminal.contains(text)).expect("one of the four");
    let state = state_of(&scene.native_home);

    assert!(state["tips.json"].contains(&format!("\"perTip\":{{\"{id}\":<now>}}")), "{state:?}");

    // Node reads the file the binary wrote: its home gets that file, and the global pause holds.
    std::fs::copy(scene.native_home.join(".vis/state/tips.json"), scene.node_home.join(".vis/state/tips.json"))
        .unwrap();

    let again = run_node(&scene, &entry, 0, &[("VIS_PARITY_RANDOM", "0")]);

    assert!(
        !again.terminal.contains("tip: "),
        "the binary's own tips.json holds the global pause for Node: {:?}",
        again.terminal
    );
}

#[test]
fn each_opt_out_keeps_the_notice_it_names_and_only_that_one() {
    let Some(entry) = node_entry() else { return };
    let Some(scene) = make_scene("optouts", CONFIG, false) else { return };
    let due = || {
        state_with(vec![
            (".vis/state/sponsor.json", "{\"lastShown\":0}".to_owned()),
            (".vis/state/mcp-promote.json", "{\"lastShown\":0}".to_owned()),
            (".claude/settings.json", "{}".to_owned()),
            (
                ".vis/state/upgrade-check.json",
                format!("{{\"lastNoticeAt\":0,\"lastQueryAt\":{},\"latestVersion\":\"99.0.0\"}}", now_ms()),
            ),
        ])
    };

    for (variable, silenced) in [
        ("VIS_NO_SPONSOR", "Enjoying visulima"),
        ("VIS_NO_MCP_PROMOTE", "vis ships an MCP server"),
        ("VIS_NO_UPDATE_CHECK", "vis update available"),
    ] {
        let _ = std::fs::remove_dir_all(scene.native_home.join(".vis"));
        let _ = std::fs::remove_dir_all(scene.node_home.join(".vis"));

        seed(&scene, &due());

        let node = run_node(&scene, &entry, 0, &[(variable, "1")]);
        let native = run_native(&scene, &[(variable, "1")], None, false);

        assert!(!native.terminal.contains(silenced), "{variable}: {:?}", native.terminal);
        assert_as_node(&scene, &native, &node, variable);

        // Only the value `1` switches one off.
        let _ = std::fs::remove_dir_all(scene.native_home.join(".vis"));
        let _ = std::fs::remove_dir_all(scene.node_home.join(".vis"));

        seed(&scene, &due());

        let node = run_node(&scene, &entry, 0, &[(variable, "true")]);
        let native = run_native(&scene, &[(variable, "true")], None, false);

        assert!(native.terminal.contains(silenced), "{variable}=true: {:?}", native.terminal);
        assert_as_node(&scene, &native, &node, &format!("{variable}=true"));
    }
}

#[test]
fn the_config_switches_the_sponsor_line_and_the_promo_off_as_it_does_in_node() {
    let Some(entry) = node_entry() else { return };

    for (tag, config, silenced, kept) in [
        (
            "cfg-sponsor",
            "export default { defaultBase: \"main\", sponsor: { enabled: false } };\n",
            "Enjoying visulima",
            "vis ships an MCP server",
        ),
        (
            "cfg-promo",
            "export default { defaultBase: \"main\", mcpPromote: { enabled: false } };\n",
            "vis ships an MCP server",
            "Enjoying visulima",
        ),
    ] {
        let Some(scene) = make_scene(tag, config, false) else { return };

        seed(
            &scene,
            &state_with(vec![
                (".vis/state/sponsor.json", "{\"lastShown\":0}".to_owned()),
                (".vis/state/mcp-promote.json", "{\"lastShown\":0}".to_owned()),
                (".claude/settings.json", "{}".to_owned()),
            ]),
        );

        let node = run_node(&scene, &entry, 0, &[]);
        let native = run_native(&scene, &[], None, false);

        assert!(!native.terminal.contains(silenced), "{tag}: {:?}", native.terminal);
        assert!(native.terminal.contains(kept), "{tag}: {:?}", native.terminal);
        assert_as_node(&scene, &native, &node, tag);
    }
}

#[test]
fn a_run_under_the_test_switch_prints_nothing_and_writes_nothing_and_a_failed_run_only_the_upgrade_notice() {
    let Some(entry) = node_entry() else { return };
    let Some(scene) = make_scene("switch", CONFIG, false) else { return };
    let due = state_with(vec![
        (".vis/state/sponsor.json", "{\"lastShown\":0}".to_owned()),
        (".vis/state/mcp-promote.json", "{\"lastShown\":0}".to_owned()),
        (".vis/state/tips.json", "{\"lastGlobal\":0,\"perTip\":{}}".to_owned()),
        (".claude/settings.json", "{}".to_owned()),
        (
            ".vis/state/upgrade-check.json",
            format!("{{\"lastNoticeAt\":0,\"lastQueryAt\":{},\"latestVersion\":\"99.0.0\"}}", now_ms()),
        ),
    ]);

    // `VIS_CLI_TEST` is Node's switch for printing none of the four: the binary honours it, and starts nothing for it.
    seed(&scene, &due);

    let before = state_of(&scene.native_home);
    let silenced = run_native(&scene, &[("VIS_PARITY_NOTICES", "")], Some(&entry), false);
    let node_silenced = run_node(&scene, &entry, 0, &[("VIS_CLI_TEST", "1")]);

    assert!(!has_notice(&silenced.terminal), "{:?}", silenced.terminal);
    assert!(node_silenced.terminal.is_empty());
    assert_eq!(state_of(&scene.native_home), before, "the test switch writes nothing");

    // A failed run has no tip, sponsor line or promo: what is left is the upgrade notice.
    let Some(failing) = make_scene("failed", CONFIG, true) else { return };

    seed(&failing, &due);

    let node = run_node(&failing, &entry, 1, &[]);
    let native = run_native(&failing, &[], None, true);

    assert!(native.terminal.contains("vis update available"), "{:?}", native.terminal);
    assert!(!native.terminal.contains("Enjoying visulima"));
    assert_as_node(&failing, &native, &node, "a failed run");
}

#[test]
fn a_state_file_the_binary_does_not_reproduce_leaves_the_whole_step_to_node_and_prints_nothing_first() {
    let Some(entry) = node_entry() else { return };
    let Some(scene) = make_scene("odd", CONFIG, false) else { return };

    // A sponsor file that holds `null`: Node reads it as a corrupt file and shows the line. The promo and the upgrade notice
    // are due too, and none of them may come out twice or out of order.
    seed(
        &scene,
        &state_with(vec![
            (".vis/state/sponsor.json", "null".to_owned()),
            (".vis/state/mcp-promote.json", "{\"lastShown\":0}".to_owned()),
            (".claude/settings.json", "{}".to_owned()),
            (
                ".vis/state/upgrade-check.json",
                format!("{{\"lastNoticeAt\":0,\"lastQueryAt\":{},\"latestVersion\":\"99.0.0\"}}", now_ms()),
            ),
        ]),
    );

    let node = run_node(&scene, &entry, 0, &[]);
    let native = run_native(&scene, &[], Some(&entry), false);

    for marker in ["vis update available", "Enjoying visulima", "vis ships an MCP server"] {
        assert_eq!(native.terminal.matches(marker).count(), 1, "{marker}: {:?}", native.terminal);
    }

    // The entry's run is Node's, the native one the same.
    assert_as_node(&scene, &native, &node, "an odd sponsor file");
}

// ---------------------------------------------------------------------------------------------------------------------
// The refresh of the upgrade cache.

/// A registry on the loopback that answers as `mode` says and counts what it is asked.
struct Registry {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
    /// A client of a `Hang` stub went away.
    hung_up: Arc<AtomicBool>,
    /// When the last client of a `Hang` stub went away.
    hung_at: Arc<Mutex<Option<Instant>>>,
    /// When the last client connected.
    connected_at: Arc<Mutex<Option<Instant>>>,
    connections: Arc<AtomicUsize>,
}

#[derive(Clone, Copy)]
enum Mode {
    Version(&'static str),
    Status(u16),
    Hang,
}

fn registry(mode: Mode) -> Registry {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let hung_up = Arc::new(AtomicBool::new(false));
    let hung_at = Arc::new(Mutex::new(None));
    let connections = Arc::new(AtomicUsize::new(0));
    let (seen, gone, count) = (Arc::clone(&requests), Arc::clone(&hung_up), Arc::clone(&connections));
    let when = Arc::clone(&hung_at);
    let connected_at = Arc::new(Mutex::new(None));
    let connected = Arc::clone(&connected_at);

    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (seen, gone, count, when) =
                (Arc::clone(&seen), Arc::clone(&gone), Arc::clone(&count), Arc::clone(&when));

            *connected.lock().unwrap() = Some(Instant::now());
            count.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || serve(stream, mode, &seen, &gone, &when));
        }
    });

    Registry { url, requests, hung_up, hung_at, connected_at, connections }
}

fn serve(
    mut stream: TcpStream,
    mode: Mode,
    seen: &Mutex<Vec<String>>,
    gone: &AtomicBool,
    when: &Mutex<Option<Instant>>,
) {
    let mut head = Vec::new();
    let mut buffer = [0u8; 1024];

    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(read) => head.extend_from_slice(&buffer[..read]),
        }
    }

    let request = String::from_utf8_lossy(&head);

    seen.lock().unwrap().push(request.lines().next().unwrap_or_default().to_owned());

    let (status, body) = match mode {
        Mode::Version(version) => (200, format!("{{\"name\":\"@visulima/vis\",\"version\":\"{version}\"}}")),
        Mode::Status(code) => (code, "{}".to_owned()),
        Mode::Hang => {
            // Never answers: waits for the client to give up.
            while matches!(stream.read(&mut buffer), Ok(read) if read > 0) {}

            *when.lock().unwrap() = Some(Instant::now());
            gone.store(true, Ordering::SeqCst);

            return;
        }
    };
    let text = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );

    let _ = stream.write_all(text.as_bytes());
}

/// Processes whose command is the refresh of the upgrade cache.
fn refreshes() -> Vec<String> {
    let output = Command::new("ps").args(["-A", "-o", "pid=,command="]).output().unwrap();

    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| line.contains("__upgrade-refresh"))
        .map(str::to_owned)
        .collect()
}

/// Waits (up to `seconds`) for `done` and says whether it came true.
fn within(seconds: u64, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(seconds);

    while Instant::now() < deadline {
        if done() {
            return true;
        }

        std::thread::sleep(Duration::from_millis(50));
    }

    done()
}

fn cache_of(home: &Path) -> Option<String> {
    std::fs::read_to_string(home.join(".vis/state/upgrade-check.json")).ok()
}

#[test]
fn a_stale_cache_is_refreshed_after_the_prompt_is_back_and_the_next_run_announces_what_it_found() {
    let Some(entry) = node_entry() else { return };
    let _lock = REFRESH.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(scene) = make_scene("refresh", CONFIG, false) else { return };
    let stub = registry(Mode::Version("99.0.0"));
    let environment = [("VIS_PARITY_UPGRADE_REGISTRY", stub.url.as_str())];
    let stale = state_with(vec![(
        ".vis/state/upgrade-check.json",
        format!("{{\"lastNoticeAt\":0,\"lastQueryAt\":{},\"latestVersion\":\"1.0.0\"}}", now_ms() - 25 * 60 * MINUTE),
    )]);

    seed(&scene, &stale);

    // Node asks and waits (its step has no command to overlap with) and announces at once; the binary announces what it has.
    let node = run_node(&scene, &entry, 0, &environment);

    assert!(node.terminal.contains("99.0.0"), "{:?}", node.terminal);

    let native_run = run_native(&scene, &environment, None, false);

    assert!(
        !native_run.terminal.contains("vis update available"),
        "the binary does not wait for the registry: {:?}",
        native_run.terminal
    );

    // The refresh ran (the registry was asked once for each side) and left the cache Node leaves.
    assert!(
        within(10, || cache_of(&scene.native_home).is_some_and(|text| text.contains("99.0.0"))),
        "{:?}",
        cache_of(&scene.native_home)
    );
    assert!(within(10, || refreshes().is_empty()), "the refresh process did not end: {:?}", refreshes());
    assert_eq!(stub.requests.lock().unwrap().len(), 2);
    assert!(stub.requests.lock().unwrap().iter().all(|line| line.starts_with("GET /@visulima/vis/latest ")));

    // The cache holds what the registry said; the notice of it is the next run's (Node wrote `lastNoticeAt` when it announced).
    let cache: serde_json::Value = serde_json::from_str(&cache_of(&scene.native_home).unwrap()).unwrap();

    assert_eq!(cache["latestVersion"], "99.0.0");
    assert_eq!(cache["lastNoticeAt"], 0);
    assert!(now_ms().abs_diff(cache["lastQueryAt"].as_u64().unwrap()) < 10 * MINUTE);

    // The next run prints it, from the cache, the way Node printed it.
    let next = run_native(&scene, &environment, None, false);

    assert!(next.terminal.contains("vis update available"), "{:?}", next.terminal);
    assert!(next.terminal.contains("99.0.0"));

    // Asked at once again? No: the cache is fresh, and the registry is not asked by this run.
    assert_eq!(stub.requests.lock().unwrap().len(), 2);
}

#[test]
fn a_failed_query_is_noted_so_that_the_next_run_does_not_ask_again_and_a_stalled_one_ends_itself() {
    let Some(entry) = node_entry() else { return };
    let _lock = REFRESH.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

    for (tag, mode) in [("failed-500", Mode::Status(500)), ("failed-hang", Mode::Hang)] {
        let Some(scene) = make_scene(tag, CONFIG, false) else { return };
        let stub = registry(mode);
        let environment = [("VIS_PARITY_UPGRADE_REGISTRY", stub.url.as_str())];

        // No cache at all: a first run of a person who has never been asked.
        seed(
            &scene,
            &quiet_state().into_iter().filter(|(name, _)| !name.ends_with("upgrade-check.json")).collect::<Vec<_>>(),
        );

        let node = run_node(&scene, &entry, 0, &environment);
        let asked_by_node = stub.connections.load(Ordering::SeqCst);

        // Node's own query gives up on its own limit: what is recorded from here on is the binary's.
        if matches!(mode, Mode::Hang) {
            assert!(within(5, || stub.hung_up.load(Ordering::SeqCst)), "Node's query was given up");
            stub.hung_up.store(false, Ordering::SeqCst);
        }

        let began = Instant::now();
        let native = run_native(&scene, &environment, None, false);
        let returned = Instant::now();

        assert!(!has_notice(&native.terminal), "{tag}: {:?}", native.terminal);
        assert!(!has_notice(&node.terminal), "{tag}");

        if matches!(mode, Mode::Hang) {
            // The prompt did not wait: the run is over, and the refresh is still asking a registry that does not answer.
            assert!(
                within(5, || stub.connections.load(Ordering::SeqCst) > asked_by_node),
                "the refresh reached the registry"
            );
            // The registry has not seen the client give up: the refresh still holds the connection the run has left behind.
            // Not on macOS, where the driver takes 3 s and more to report the end of the terminal (measured: the client gave up
            // 0.7 s before the run was reported over, after its own 2.5 s); there the life of the refresh is checked below.
            if !cfg!(target_os = "macos") {
                assert!(
                    !stub.hung_up.load(Ordering::SeqCst),
                    "the refresh outlives the run by its own limit, not the run's: the run returned {:?} after it began, the client gave up {:?}, {} process(es) of the refresh",
                    returned.duration_since(began),
                    stub.hung_at.lock().unwrap().map(|at| at.saturating_duration_since(began)),
                    refreshes().len()
                );
            }
            assert!(began.elapsed() < Duration::from_secs(20), "the run did not wait for the registry");
        }

        // The cache records the query, so the next day (and not the next run) asks again, as Node's step records it.
        let written = within(15, || cache_of(&scene.native_home).is_some());

        assert!(written, "{tag}: the refresh left no record of the failed query");
        assert!(within(10, || refreshes().is_empty()), "{tag}: the refresh process is still there: {:?}", refreshes());
        assert!(began.elapsed() < Duration::from_secs(25), "{tag}");
        assert_eq!(state_of(&scene.native_home), state_of(&scene.node_home), "{tag}: the record is Node's");

        if matches!(mode, Mode::Hang) {
            assert!(stub.hung_up.load(Ordering::SeqCst), "the stalled connection was given up");

            // It was given up by the refresh's own limit (2.5 s, started a moment before the connection is made), not cut short
            // when the run ended: a refresh cut short at the end of the run would have lived well under this.
            let life = stub.hung_at.lock().unwrap().unwrap().duration_since(stub.connected_at.lock().unwrap().unwrap());

            assert!(
                life >= Duration::from_millis(1500),
                "the refresh gave its connection up after {life:?}, before its own limit"
            );
        }

        // A second run asks nothing.
        let asked = stub.connections.load(Ordering::SeqCst);
        let _ = run_native(&scene, &environment, None, false);

        assert_eq!(
            stub.connections.load(Ordering::SeqCst),
            asked,
            "{tag}: a failed query is not repeated on every run"
        );
    }
}

#[test]
fn an_environment_that_changes_how_the_registry_is_reached_leaves_the_query_to_node() {
    let _lock = REFRESH.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(scene) = make_scene("proxy", CONFIG, false) else { return };
    let stub = registry(Mode::Version("99.0.0"));
    let stale = state_with(vec![(
        ".vis/state/upgrade-check.json",
        format!("{{\"lastNoticeAt\":0,\"lastQueryAt\":{},\"latestVersion\":\"1.0.0\"}}", now_ms() - 25 * 60 * MINUTE),
    )]);

    // Node's entry is a stub that records that it was started (and prints nothing).
    let stub_entry = scene.base.join("stub-entry.js");

    write(
        &stub_entry,
        "require('node:fs').appendFileSync(process.env.STUB_LOG, JSON.stringify(process.argv.slice(2)) + '\\n');",
    );

    // A proxy, and Node's switch for trusting the system's certificate roots: the refresh's client does neither.
    for (variable, value) in [("HTTPS_PROXY", "http://127.0.0.1:9"), ("NODE_USE_SYSTEM_CA", "1")] {
        let log = scene.base.join(format!("stub-{variable}.log"));

        seed(&scene, &stale);

        let native = run_native(
            &scene,
            &[
                (variable, value),
                ("VIS_PARITY_UPGRADE_REGISTRY", stub.url.as_str()),
                ("STUB_LOG", log.to_str().unwrap()),
            ],
            Some(&stub_entry),
            false,
        );

        assert!(!has_notice(&native.terminal), "{variable}");
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "[\"__post-command\",\"0\",\"run\",\"build\"]\n",
            "{variable}"
        );
        assert!(refreshes().is_empty(), "{variable}: the binary started no refresh of its own");
        assert_eq!(stub.connections.load(Ordering::SeqCst), 0, "{variable}");
    }
}
