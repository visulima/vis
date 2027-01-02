//! `vis run` on a terminal, for a run whose tasks all hit the cache: the native live view against a real pseudo-terminal.
//!
//! What the replay harness of `tests/run_tui/` compares with Node (the head and tail bytes, every screen and style of
//! `cached-view`) is not repeated here; this file holds what only the binary's own tests can: that the terminal is
//! given back after every way out, that nothing is written or created when the run is handed to Node instead, and that
//! the gates of `preflight.rs` (`VIS_CLI_TEST`, `TERM`, the size, the streams) are the ones that decide.
//!
//! The cache is filled by the binary itself: a plain run off a terminal (`CI` set, the miss path of `run`) that stores an
//! entry per task, then the run under test hits all of them. A hand-over is observed with `VIS_PARITY_DECLINE=1`, which
//! turns "hand the run to Node" into a silent exit 70, so a native answer cannot be mistaken for Node's.

#![cfg(unix)]

#[path = "support/pty.rs"]
mod pty;

use std::path::{Path, PathBuf};
use std::process::Command;

use pty::{assert_restored, process_alive, run_driver, Run, Setup, Step};

const VIS: &str = env!("CARGO_BIN_EXE_vis");
const DECLINED: i32 = 70;

struct Workspace {
    base: PathBuf,
    root: PathBuf,
    home: PathBuf,
}

impl Drop for Workspace {
    fn drop(&mut self) {
        // A test that failed halfway leaves its tasks running: whatever pid they wrote down goes with the workspace.
        if let Ok(entries) = std::fs::read_dir(self.root.join(".probe")) {
            for entry in entries.flatten() {
                for pid in std::fs::read_to_string(entry.path())
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|line| line.trim().parse::<i32>().ok())
                {
                    // SAFETY: a signal to a process this test started (or one that is gone).
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                }
            }
        }

        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// What the Node CLI leaves in the environment of its tasks that the native miss path asks for.
fn launcher_environment() -> Vec<(String, String)> {
    let mut environment = vec![
        // The plain run that fills the cache asks where npm is, to be sure its `script-shell` is unset.
        ("PATH".to_owned(), std::env::var("PATH").unwrap_or_default()),
        ("VIS_VERSION".to_owned(), "0.0.0-test".to_owned()),
        ("VIS_NODE_VERSION".to_owned(), "v22.1.0".to_owned()),
        ("LANG".to_owned(), "en_US.UTF-8".to_owned()),
    ];

    if cfg!(target_os = "macos") {
        // SAFETY: `getuid` cannot fail.
        let uid = unsafe { libc::getuid() };

        environment.push(("__CF_USER_TEXT_ENCODING".to_owned(), format!("0x{uid:X}:0:0")));
    }

    environment
}

/// Where the first `npm` and `node` of `PATH` lead and which of the files npm reads exist: what a hand-over for npm's
/// `script-shell` setting depends on, for the message of a plain run that was handed over.
fn npm_found() -> String {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let find = |name: &str| {
        std::env::split_paths(&path).map(|directory| directory.join(name)).find(|candidate| candidate.is_file())
    };
    let npm = find("npm").and_then(|link| std::fs::canonicalize(link).ok());
    let node = find("node").and_then(|link| std::fs::canonicalize(link).ok());
    let package = npm.as_deref().and_then(Path::parent).and_then(Path::parent);
    let version = package
        .and_then(|package| std::fs::read_to_string(package.join("package.json")).ok())
        .map(|text| text.lines().find(|line| line.contains("\"version\"")).unwrap_or_default().trim().to_owned());
    let present = |file: Option<PathBuf>| file.map(|file| (file.exists(), file));

    format!(
        "npm {npm:?} ({version:?}), node {node:?}, builtin npmrc {:?}, global npmrc {:?}",
        present(package.map(|package| package.join("npmrc"))),
        present(
            node.as_deref()
                .and_then(Path::parent)
                .and_then(Path::parent)
                .map(|prefix| prefix.join("etc").join("npmrc"))
        )
    )
}

/// The plain run that stores an entry per task (a run off a terminal, the miss path of `run`).
fn fill(workspace: &Workspace) {
    let status = Command::new(VIS)
        .args(["run", "build"])
        .current_dir(&workspace.root)
        .env_clear()
        .envs(launcher_environment())
        .env("HOME", &workspace.home)
        .env("CI", "1")
        .env("VIS_PARITY_DECLINE", "1")
        .env("VIS_DECLINE_LOG", workspace.base.join("decline.log"))
        .output()
        .unwrap();

    assert!(
        status.status.success(),
        "the plain run that fills the cache failed: {} {} {:?}; the npm it looked for: {}",
        String::from_utf8_lossy(&status.stdout),
        String::from_utf8_lossy(&status.stderr),
        std::fs::read_to_string(workspace.base.join("decline.log")),
        npm_found()
    );
}

/// Every notice recently shown and the upgrade cache naming the version in use: the binary prints nothing of its own after
/// the run, so that a test sees only what it is about. Written with the workspace, before a test takes its snapshot of the home.
fn seed_quiet_state(workspace: &Workspace) {
    let state = workspace.home.join(".vis/state");
    let now = now_ms();

    for (name, text) in [
        ("tips.json", format!("{{\"lastGlobal\":{now},\"perTip\":{{}}}}")),
        ("sponsor.json", format!("{{\"lastShown\":{now}}}")),
        ("mcp-promote.json", format!("{{\"lastShown\":{now}}}")),
        (
            "upgrade-check.json",
            format!("{{\"lastNoticeAt\":{now},\"lastQueryAt\":{now},\"latestVersion\":\"0.0.0-test\"}}"),
        ),
    ] {
        if !state.join(name).exists() {
            write(&state.join(name), &text);
        }
    }
}

/// A pnpm workspace of three script projects with a literal config, a lockfile that matches its install, and (with
/// `cached`) one cache entry per task, made by a plain run of the binary.
fn workspace(tag: &str, cached: bool) -> Option<Workspace> {
    // The plain run that fills the cache needs to find npm (its `script-shell` setting must be certainly unset).
    let npm = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .any(|directory| directory.join("npm").is_file());

    if cached && !npm {
        assert!(std::env::var_os("CI").is_none_or(|value| value.is_empty()), "npm is required in CI");
        eprintln!("skipped: npm is not on PATH");

        return None;
    }

    let base = std::env::temp_dir().join(format!("vis-view-{}-{tag}", std::process::id()));
    let root = base.join("ws");
    let home = base.join("home");

    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&home).unwrap();
    write(&root.join("package.json"), "{ \"name\": \"view-fixture\", \"private\": true }\n");
    write(&root.join("pnpm-workspace.yaml"), "packages:\n  - packages/*\n");
    write(&root.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n\nimporters:\n  .: {}\n");
    write(&root.join("node_modules/.pnpm/lock.yaml"), "lockfileVersion: '9.0'\n\nimporters:\n  .: {}\n");
    write(&root.join("vis.config.mjs"), "export default { defaultBase: \"main\" };\n");

    for name in ["app", "core", "docs"] {
        write(
            &root.join(format!("packages/{name}/package.json")),
            &format!("{{ \"name\": \"{name}\", \"version\": \"1.0.0\", \"scripts\": {{ \"build\": \"echo {name}: bundling\" }} }}\n"),
        );
    }

    let workspace = Workspace { base, root, home };

    if cached {
        fill(&workspace);
    }

    seed_quiet_state(&workspace);

    Some(workspace)
}

/// The environment of a terminal run the view answers.
fn view_environment(workspace: &Workspace) -> Vec<(String, String)> {
    let mut environment = launcher_environment();

    environment.extend([
        ("HOME".to_owned(), workspace.home.to_string_lossy().into_owned()),
        ("TERM".to_owned(), "xterm-256color".to_owned()),
        ("COLORTERM".to_owned(), "truecolor".to_owned()),
        ("VIS_CLI_TEST".to_owned(), "1".to_owned()),
        // The route still needs `VIS_CLI_TEST`, which silences the notices; the step after the run ignores it for these tests.
        ("VIS_PARITY_NOTICES".to_owned(), "1".to_owned()),
        // A port nobody listens on: the refresh of the upgrade cache that a run may start never reaches the real registry.
        ("VIS_PARITY_UPGRADE_REGISTRY".to_owned(), "http://127.0.0.1:9".to_owned()),
        ("VIS_PARITY_DECLINE".to_owned(), "1".to_owned()),
        ("VIS_DECLINE_LOG".to_owned(), workspace.base.join("view-decline.log").to_string_lossy().into_owned()),
    ]);

    environment
}

fn setup(workspace: &Workspace) -> Setup {
    Setup { clean_env: true, cwd: Some(workspace.root.clone()), env: view_environment(workspace), ..Setup::default() }
}

fn view(setup: &Setup, steps: Vec<Step>) -> Option<Run> {
    run_driver(setup, &[VIS.to_owned(), "run".to_owned(), "build".to_owned()], steps)
}

/// The two quits: `q` opens the dialog, and a second `q` after the 200 ms the dialog ignores keys for.
fn quit_steps() -> Vec<Step> {
    vec![Step::send("q").then_wait("Exiting in"), Step::sleep(0.4), Step::send("q")]
}

#[test]
fn a_run_of_hits_is_drawn_natively_and_ends_with_the_summary_on_the_normal_screen() {
    let Some(workspace) = workspace("quit", true) else { return };
    let mut steps = vec![Step::wait("Completed"), Step::snapshot("view")];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_eq!(run.title.as_deref(), Some("view-fixture"));
    assert_restored(&run);

    let screen = run.snapshots["view"]["screen"].as_str().unwrap();

    assert!(screen.contains("Completed target build for 3 projects ("), "{screen}");
    assert!(screen.contains("app:build") && screen.contains("core:build") && screen.contains("docs:build"), "{screen}");
    assert!(screen.contains("q QUIT  r RERUN  ? HELP  ↑↓   NAV  F FILTER  ⏎ OUTPUT"), "{screen}");
    assert!(screen.contains("✓ 3 3 total"), "{screen}");

    // After `?1049l`: the cursor, then Node's summary, byte for byte but for the time.
    let left = run.terminal.rfind("\x1b[?1049l").unwrap() + "\x1b[?1049l".len();
    let after = &run.terminal[left..];
    let after = took_as_placeholder(after);

    let status = |id: &str| format!("   \x1b[32m✓\x1b[39m  vis run {id}\x1b[2m   [local cache]\x1b[22m");
    let output = |id: &str, name: &str| {
        format!("\r\n\x1b[1m\x1b[32m  ✓  vis run {id}\x1b[22m\x1b[39m\r\n\r\n     {name}: bundling\r\n")
    };
    let expected = [
        "\x1b[?25h\r\n".to_owned(),
        [status("app:build"), status("core:build"), status("docs:build")].join("\r\n"),
        "\r\n\r\n\x1b[1m\x1b[7m VIS \x1b[22m\x1b[27m \x1b[1m\x1b[32m•\x1b[22m\x1b[39m  Successfully ran target build for 3 projects\r\n\r\n".to_owned(),
        "   \x1b[32m✓\x1b[39m  3 tasks completed\x1b[2m (3 read from cache)  ·  Took <D>\x1b[22m\r\n".to_owned(),
        output("app:build", "app"),
        output("core:build", "core"),
        output("docs:build", "docs"),
    ]
    .concat();

    assert_eq!(after, expected);

    // What Node writes when the runner ends, before the view waits for a key.
    assert!(workspace.root.join(".vis/last-summary.json").is_file());
}

/// `Took 1 s 59 ms` as `Took <D>`.
fn took_as_placeholder(text: &str) -> String {
    let start = text.find("Took ").unwrap() + "Took ".len();
    let end = start + text[start..].find('\x1b').unwrap();

    format!("{}<D>{}", &text[..start], &text[end..])
}

#[test]
fn the_dialog_counts_down_and_closes_the_view_when_it_reaches_zero() {
    let Some(workspace) = workspace("countdown", true) else { return };
    let steps = vec![Step::wait("Completed"), Step::send("q").then_wait("Exiting in 3"), Step::wait("Exiting in 2")];
    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "the dialog runs out and the view closes by itself: {:?}", run.terminal);
    assert!(
        run.main.iter().any(|line| line.contains("Successfully ran target build for 3 projects")),
        "{:?}",
        run.main
    );
    assert_restored(&run);
}

#[test]
fn any_other_key_closes_the_dialog_and_a_key_inside_the_first_200_ms_is_ignored() {
    let Some(workspace) = workspace("keys", true) else { return };
    let steps = vec![
        Step::wait("Completed"),
        // Two presses: the second one arrives while the dialog ignores keys.
        Step::send("q").then_wait("Exiting in"),
        Step::send("q"),
        Step::sleep(0.1),
        Step::snapshot("still open"),
        Step::sleep(0.3),
        Step::send("x"),
        Step::sleep(0.3),
        Step::snapshot("stayed"),
        Step::send("\\x1b[B"),
        Step::send("q").then_wait("Exiting in"),
        Step::sleep(0.4),
        Step::send("\\x03"),
    ];
    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert!(run.snapshots["still open"]["screen"].as_str().unwrap().contains("Exiting in"));
    assert!(!run.snapshots["stayed"]["screen"].as_str().unwrap().contains("Exiting in"), "any other key stays");
    assert_eq!(run.status, 0, "Ctrl-C leaves at once, dialog or not: {:?}", run.terminal);
    assert_restored(&run);
}

#[test]
fn the_terminal_is_given_back_after_a_signal_and_the_summary_is_not_printed() {
    for (name, expected) in [("INT", 1), ("TERM", 1), ("HUP", -1), ("QUIT", -3)] {
        let Some(workspace) = workspace(&format!("signal-{name}"), true) else { return };
        let steps = vec![Step::wait("Completed"), Step::signal(name)];
        let Some(run) = view(&setup(&workspace), steps) else { return };

        assert_eq!(run.status, expected, "{name}");
        assert_restored(&run);
        assert!(!run.main.iter().any(|line| line.contains("Successfully ran")), "{name}: {:?}", run.main);
    }
}

#[test]
fn a_resize_draws_the_list_again_at_the_new_size() {
    let Some(workspace) = workspace("resize", true) else { return };
    let mut steps = vec![
        Step::wait("Completed"),
        Step::resize(30, 100).then_wait("Completed"),
        Step::sleep(0.2),
        Step::snapshot("wider"),
    ];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };
    let screen = run.snapshots["wider"]["screen"].as_str().unwrap();
    let rows: Vec<&str> = screen.lines().collect();

    assert_eq!(rows.len(), 30, "{screen}");
    assert_eq!(rows[0].chars().count(), 100, "the panel's top edge spans the new width: {screen}");
    assert!(rows[29].contains("3 total"), "the footer is on the last row: {screen}");
    assert_eq!(run.status, 0);
    assert_restored(&run);
}

#[test]
fn replies_to_the_colour_queries_do_not_close_the_dialog() {
    let Some(workspace) = workspace("replies", true) else { return };
    let setup = Setup { answer_queries: true, ..setup(&workspace) };
    let steps = vec![
        Step::wait("Completed"),
        Step::send("q").then_wait("Exiting in"),
        Step::sleep(0.3),
        // A reply that arrives late, split inside its string.
        Step::osc_reply(7),
        Step::sleep(0.2),
        Step::snapshot("after reply"),
        Step::send("q"),
    ];
    let Some(run) = view(&setup, steps) else { return };

    assert!(run.snapshots["after reply"]["screen"].as_str().unwrap().contains("Exiting in"));
    assert_eq!(run.status, 0);
    assert_restored(&run);
}

/// The text of a snapshot's screen.
fn text<'a>(run: &'a Run, name: &str) -> &'a str {
    run.snapshots[name]["screen"].as_str().unwrap()
}

/// The row of a snapshot that holds `needle`.
fn row<'a>(run: &'a Run, name: &str, needle: &str) -> &'a str {
    text(run, name)
        .lines()
        .find(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("{needle:?} is not on the screen {name}: {}", text(run, name)))
}

/// Which task row carries the selection mark.
fn selected(run: &Run, name: &str) -> String {
    let marked: Vec<&str> = text(run, name).lines().filter(|line| line.contains(" >  ")).collect();

    assert_eq!(marked.len(), 1, "{}", text(run, name));

    ["app:build", "core:build", "docs:build"].into_iter().find(|id| marked[0].contains(id)).unwrap_or("none").to_owned()
}

#[test]
fn the_list_navigates_filters_pins_and_shows_the_help_through_a_real_terminal() {
    let Some(workspace) = workspace("keys-list", true) else { return };
    let mut steps = vec![
        Step::wait("Completed"),
        Step::send("j"),
        Step::sleep(0.15),
        Step::snapshot("j"),
        Step::send("\\x1b[B"),
        Step::sleep(0.15),
        Step::snapshot("down"),
        Step::send("\\x1bOA"),
        Step::sleep(0.1),
        Step::send("k"),
        Step::sleep(0.15),
        Step::snapshot("up"),
        // Pins: slot 1 on app, slot 2 on core; `0` clears them.
        Step::send("1"),
        Step::sleep(0.1),
        Step::send("j"),
        Step::sleep(0.1),
        Step::send("2"),
        Step::sleep(0.15),
        Step::snapshot("pins"),
        Step::send("0"),
        Step::sleep(0.15),
        Step::snapshot("unpinned"),
        // The status filter: no task failed, so `failed` and `running` empty the list.
        Step::send("F").then_wait("[failed]"),
        Step::sleep(0.15),
        Step::snapshot("failed"),
        Step::send("F").then_wait("[running]"),
        Step::sleep(0.1),
        Step::send("F").then_wait("[passed]"),
        Step::sleep(0.15),
        Step::snapshot("passed"),
        Step::sleep(0.1),
        Step::send("F"),
        Step::sleep(0.15),
        Step::snapshot("all"),
        // The text filter: the two letters of one write are one input and are typed as a whole.
        Step::send("/").then_wait("/ "),
        Step::send("co").then_wait("/ co"),
        Step::sleep(0.15),
        Step::snapshot("bar"),
        Step::send("\\x7f"),
        Step::sleep(0.15),
        Step::snapshot("backspace"),
        Step::send("\\r"),
        Step::sleep(0.15),
        Step::snapshot("closed"),
        // The help popup: End, PageUp and Home move it, Esc closes it.
        Step::send("?").then_wait("KEYBOARD SHORTCUTS"),
        Step::sleep(0.15),
        Step::snapshot("help"),
        Step::send("\\x1b[F"),
        Step::sleep(0.15),
        Step::snapshot("help-end"),
        Step::send("\\x1b[5~"),
        Step::sleep(0.1),
        Step::send("\\x1b[H"),
        Step::sleep(0.15),
        Step::snapshot("help-top"),
        Step::send("\\x1b"),
        Step::sleep(0.3),
        Step::snapshot("help-closed"),
    ];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(selected(&run, "j"), "core:build");
    assert_eq!(selected(&run, "down"), "docs:build");
    assert_eq!(selected(&run, "up"), "app:build", "an application-mode arrow and k");
    assert!(row(&run, "pins", "app:build").contains("app:build [1]"), "{}", text(&run, "pins"));
    assert!(row(&run, "pins", "core:build").contains("core:build [2]"));
    assert!(!text(&run, "unpinned").contains(" [1]") && !text(&run, "unpinned").contains(" [2]"));
    assert!(!text(&run, "failed").contains("app:build") && row(&run, "failed", "total").contains("3 total [failed]"));
    assert!(text(&run, "passed").contains("app:build") && row(&run, "passed", "total").contains("[passed]"));
    assert!(text(&run, "all").contains("docs:build") && !text(&run, "all").contains('['), "{}", text(&run, "all"));
    assert!(row(&run, "bar", "/ co").contains("│ / co"), "{}", text(&run, "bar"));
    assert!(text(&run, "bar").contains("core:build") && !text(&run, "bar").contains("app:build"));
    assert!(row(&run, "backspace", "/ c").ends_with('│') && !text(&run, "backspace").contains("app:build"));
    assert!(
        text(&run, "closed").contains("app:build") && !text(&run, "closed").contains("/ "),
        "Enter closes the bar and drops its text"
    );
    assert!(text(&run, "help").contains("── NAVIGATION") && text(&run, "help").contains("↑↓ scroll ?/Esc close"));
    assert!(text(&run, "help-end").contains("? Toggle help") && !text(&run, "help-end").contains("── NAVIGATION"));
    assert!(text(&run, "help-top").contains("── NAVIGATION"));
    assert!(!text(&run, "help-closed").contains("KEYBOARD SHORTCUTS"), "a lone Esc closes the popup");
    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
}

#[test]
fn keys_of_one_read_are_one_input_and_a_key_sequence_cut_across_reads_is_one_key() {
    let Some(workspace) = workspace("keys-reads", true) else { return };
    let mut steps = vec![
        Step::wait("Completed"),
        // `jj` is the text `jj`: no key. A letter and an arrow in one write are two keys, but both see the state the read
        // started from, so the selection moves once.
        Step::send("jj"),
        Step::sleep(0.15),
        Step::snapshot("jj"),
        Step::send("j\\x1b[B"),
        Step::sleep(0.15),
        Step::snapshot("j and arrow"),
        // `qq` is no `q`.
        Step::send("qq"),
        Step::sleep(0.3),
        Step::snapshot("qq"),
        // An arrow cut at every byte, with a gap well inside the wait a lone ESC gets.
        Step::send("j"),
        Step::sleep(0.1),
        Step::send_split(&["\\x1b", "[", "A"]),
        Step::sleep(0.15),
        Step::snapshot("split arrow"),
        // In the filter bar the text of one read is typed whole.
        Step::send("/").then_wait("/ "),
        Step::send("ab").then_wait("/ ab"),
        Step::sleep(0.15),
        Step::snapshot("bar"),
        Step::send_split(&["\\x1b", "[", "B"]),
        Step::sleep(0.15),
        Step::snapshot("bar after arrow"),
        Step::send("\\x1b"),
        Step::sleep(0.3),
        Step::snapshot("bar closed"),
    ];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(selected(&run, "jj"), "app:build");
    assert_eq!(selected(&run, "j and arrow"), "core:build", "both keys of the read are 'the row after the first'");
    assert!(!text(&run, "qq").contains("Exiting in"), "{}", text(&run, "qq"));
    assert_eq!(
        selected(&run, "split arrow"),
        "core:build",
        "j, then the arrow up that came in three reads (the driver's gaps after the child's reads, in ms: {:?})",
        run.split_gaps_ms
    );
    assert!(row(&run, "bar", "/ ab").contains("│ / ab"));
    assert!(row(&run, "bar after arrow", "/ ab").contains("│ / ab"), "an arrow is not text");
    assert!(!text(&run, "bar closed").contains("/ ab"), "a lone Esc closes the bar");
    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
}

#[test]
fn replies_to_the_colour_queries_are_not_typed_into_the_bar_and_do_not_close_the_help() {
    let Some(workspace) = workspace("replies-bar", true) else { return };
    let setup = Setup { answer_queries: true, ..setup(&workspace) };
    let mut steps = vec![
        Step::wait("Completed"),
        Step::send("/").then_wait("/ "),
        Step::osc_reply(7),
        Step::sleep(0.2),
        Step::snapshot("bar"),
        Step::osc_reply(0),
        Step::sleep(0.2),
        Step::send("a"),
        Step::sleep(0.15),
        Step::snapshot("bar typed"),
        Step::send("\\x1b"),
        Step::sleep(0.15),
        Step::send("?").then_wait("KEYBOARD SHORTCUTS"),
        Step::osc_reply(11),
        Step::sleep(0.2),
        Step::snapshot("help"),
        Step::send("?"),
        Step::sleep(0.2),
        Step::snapshot("closed"),
    ];

    steps.extend(quit_steps());

    let Some(run) = view(&setup, steps) else { return };

    assert!(row(&run, "bar", "/ ").ends_with('│') && !text(&run, "bar").contains("rgb"), "{}", text(&run, "bar"));
    assert!(row(&run, "bar typed", "/ a").contains("│ / a"), "{}", text(&run, "bar typed"));
    assert!(text(&run, "help").contains("KEYBOARD SHORTCUTS"), "a reply did not close the popup");
    assert!(!text(&run, "closed").contains("KEYBOARD SHORTCUTS"));
    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
}

#[test]
fn the_terminal_is_given_back_after_every_way_out_with_the_help_or_the_filter_bar_open() {
    // A signal, with the popup open and with the bar open.
    for (open, name, expected) in [
        ("?", "INT", 1),
        ("?", "TERM", 1),
        ("?", "HUP", -1),
        ("?", "QUIT", -3),
        ("/", "INT", 1),
        ("/", "TERM", 1),
        ("/", "HUP", -1),
        ("/", "QUIT", -3),
    ] {
        let Some(workspace) = workspace(&format!("signal-open-{name}"), true) else { return };
        let steps = vec![
            Step::wait("Completed"),
            Step::send(open).then_wait(if open == "?" { "KEYBOARD" } else { "/ " }),
            Step::signal(name),
        ];
        let Some(run) = view(&setup(&workspace), steps) else { return };

        assert_eq!(run.status, expected, "{open} {name}");
        assert_restored(&run);
        assert!(!run.main.iter().any(|line| line.contains("Successfully ran")), "{open} {name}: {:?}", run.main);
    }

    // Ctrl-C as a key leaves at once from the popup, the bar and the dialog, and the summary is printed.
    for open in ["?", "/", "q"] {
        let Some(workspace) = workspace("ctrl-c-open", true) else { return };
        let wait = match open {
            "?" => "KEYBOARD",
            "/" => "/ ",
            _ => "Exiting in",
        };
        let steps = vec![Step::wait("Completed"), Step::send(open).then_wait(wait), Step::send("\\x03")];
        let Some(run) = view(&setup(&workspace), steps) else { return };

        assert_eq!(run.status, 0, "{open}: {:?}", run.terminal);
        assert!(run.main.iter().any(|line| line.contains("Successfully ran target build")), "{open}: {:?}", run.main);
        assert_restored(&run);
    }

    // A panic is covered where the screen is: `tests/screen_pty.rs`. A resize with the popup open draws it again, centred.
    let Some(workspace) = workspace("resize-help", true) else { return };
    let mut steps = vec![
        Step::wait("Completed"),
        Step::send("?").then_wait("KEYBOARD SHORTCUTS"),
        Step::resize(40, 120).then_wait("KEYBOARD SHORTCUTS"),
        Step::sleep(0.3),
        Step::snapshot("wide"),
        Step::send("\\x1b"),
        Step::sleep(0.2),
    ];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };
    let title = row(&run, "wide", "KEYBOARD SHORTCUTS");

    assert_eq!(title.chars().position(|c| c == 'K'), Some((120 - 52) / 2 + 3), "{}", text(&run, "wide"));
    assert_eq!(text(&run, "wide").lines().count(), 40);
    assert_eq!(run.status, 0);
    assert_restored(&run);
}

#[test]
fn the_quit_dialog_is_not_mounted_while_the_notice_is_up_and_starts_over_when_the_terminal_grows() {
    let Some(workspace) = workspace("notice-dialog", true) else { return };
    let setup = Setup { rows: 8, columns: 30, ..setup(&workspace) };
    let steps = vec![
        Step::wait("too small"),
        // Node's handler opens the dialog and then ignores every key but Ctrl-C; no countdown runs behind the notice.
        Step::send("q"),
        Step::sleep(0.4),
        Step::send("q"),
        Step::sleep(3.6),
        Step::snapshot("still the notice"),
        Step::send("x"),
        Step::sleep(0.3),
        // Grown: the dialog is mounted now, from 3, and keys inside its first 200 ms are ignored.
        Step::resize(24, 80).then_wait("Exiting in 3"),
        Step::send("x"),
        Step::sleep(0.1),
        Step::snapshot("grown"),
        Step::sleep(0.4),
        Step::send("q"),
    ];
    let Some(run) = view(&setup, steps) else { return };

    assert!(text(&run, "still the notice").contains("Terminal too small"), "{}", text(&run, "still the notice"));
    assert!(text(&run, "grown").contains("Exiting in"), "a key inside the debounce did not cancel it");
    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
}

#[test]
fn a_terminal_below_the_minimum_shows_the_notice_and_asks_for_the_colours_once_it_has_grown() {
    let Some(workspace) = workspace("too-small", true) else { return };
    let setup = Setup { rows: 8, columns: 30, ..setup(&workspace) };
    let mut steps = vec![
        Step::wait("too small"),
        Step::snapshot("notice"),
        Step::resize(24, 80).then_wait("Completed"),
        Step::sleep(0.2),
        Step::snapshot("list"),
    ];

    steps.extend(quit_steps());

    let Some(run) = view(&setup, steps) else { return };

    assert!(row(&run, "notice", "Terminal too small").starts_with(" Terminal too small (30x8)."));
    assert!(text(&run, "list").contains("app:build"));
    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);

    let first_frame = run.terminal.find("\x1b[?2026h").unwrap();
    let queries = run.terminal.find("\x1b]10;?\x07").unwrap();

    assert!(
        queries > first_frame,
        "the notice comes first, the colour queries when the list is drawn: {:?}",
        run.terminal
    );
    assert_eq!(run.terminal.matches("\x1b]10;?\x07").count(), 1);
}

/// Every file of the workspace and of the home (the summary, the cache and its lock directory, the service registry) with
/// its size and modification time: a run that is handed over leaves all of it as it was.
fn effects(workspace: &Workspace) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
    fn walk(directory: &Path, found: &mut Vec<(PathBuf, u64, std::time::SystemTime)>) {
        let Ok(entries) = std::fs::read_dir(directory) else { return };

        for entry in entries.flatten() {
            let metadata = entry.metadata().unwrap();

            if metadata.is_dir() {
                walk(&entry.path(), found);
            } else {
                found.push((entry.path(), metadata.len(), metadata.modified().unwrap()));
            }
        }
    }

    let mut found = Vec::new();

    // The whole workspace (the cache is in it) but the installed packages, and the home (the service registry).
    walk(&workspace.root, &mut found);
    walk(&workspace.home, &mut found);
    found.retain(|(path, ..)| {
        !path.components().any(|part| part.as_os_str() == "node_modules" || part.as_os_str() == ".git")
    });
    found.sort();

    found
}

/// The four reasons a terminal run is handed over for (`process::reason`), as the decline log spells them.
const NOTICES: &str = "a run on a terminal: Node prints a tip or notice after the view";
const ENVIRONMENT: &str = "a run on a terminal the native live view was not compared with";
const NOT_ONLY_HITS: &str = "a run on a terminal that is not only cache hits";
const NOT_DRAWN_LIKE_NODE: &str = "a run on a terminal that the native live view does not draw as Node does";
/// What the binary says when no gate named a reason.
const CONFIG_NOT_INERT: &str = "a vis.config with a setting that can change a cached run";
const UNNAMED: &str = "a `run` the binary cannot answer from the cache";

/// The hand-overs the run logged (`VIS_DECLINE_LOG`): `command<TAB>kind<TAB>reason` per line.
fn declines(workspace: &Workspace) -> Vec<String> {
    std::fs::read_to_string(workspace.base.join("view-decline.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// A run that Node answers writes nothing to the terminal and changes nothing: no title, no alternate screen, no summary
/// file, no service registry (`before` is [`effects`] taken before the run), and it says why in the decline log: one line,
/// a parity gap, with this reason.
fn assert_handed_over(
    label: &str,
    workspace: &Workspace,
    before: &[(PathBuf, u64, std::time::SystemTime)],
    run: &Run,
    reason: &str,
) {
    assert_eq!(run.status, DECLINED, "{label}: {:?}", run.terminal);
    assert_eq!(run.terminal, "", "{label}: nothing is written before the hand-over");
    assert_eq!(effects(workspace), before, "{label}: no file is written or changed");
    assert_eq!(declines(workspace), [format!("run\tP\t{reason}")], "{label}: the decline log names the reason");
}

#[test]
fn every_run_the_view_does_not_draw_exactly_is_handed_over_before_anything_is_written() {
    type Change = Box<dyn Fn(&mut Setup)>;

    let drop_variable =
        |name: &'static str| -> Change { Box::new(move |setup: &mut Setup| setup.env.retain(|(key, _)| key != name)) };
    let set_variable = |name: &'static str, value: &'static str| -> Change {
        Box::new(move |setup: &mut Setup| {
            setup.env.retain(|(key, _)| key != name);
            setup.env.push((name.to_owned(), value.to_owned()));
        })
    };
    let cases: Vec<(&str, &str, Change)> = vec![
        ("no VIS_CLI_TEST: Node prints a tip or a notice after the view", NOTICES, drop_variable("VIS_CLI_TEST")),
        ("an empty VIS_CLI_TEST", NOTICES, set_variable("VIS_CLI_TEST", "")),
        ("TERM=xterm", ENVIRONMENT, set_variable("TERM", "xterm")),
        ("TERM=dumb", ENVIRONMENT, set_variable("TERM", "dumb")),
        ("no COLORTERM", ENVIRONMENT, drop_variable("COLORTERM")),
        ("COLORTERM=yes", ENVIRONMENT, set_variable("COLORTERM", "yes")),
        (
            "COLORTERM=24bit: Node writes the dialog background as 256 colours",
            ENVIRONMENT,
            set_variable("COLORTERM", "24bit"),
        ),
        ("a CI agent variable that lowers Node's colour level", ENVIRONMENT, {
            let agent = set_variable("TF_BUILD", "True");
            let name = set_variable("AGENT_NAME", "a");

            Box::new(move |setup: &mut Setup| {
                agent(setup);
                name(setup);
            })
        }),
        ("INK_SCREEN_READER: Node draws another view", ENVIRONMENT, set_variable("INK_SCREEN_READER", "true")),
        ("NO_COLOR", ENVIRONMENT, set_variable("NO_COLOR", "1")),
        ("FORCE_COLOR", ENVIRONMENT, set_variable("FORCE_COLOR", "1")),
        ("CI", ENVIRONMENT, set_variable("CI", "true")),
        ("a registered Node-only variable", UNNAMED, set_variable("VIS_CACHE_DIRECTORY", "/nowhere")),
        (
            "a terminal narrower than the widest line of the exit summary (60 columns)",
            NOT_DRAWN_LIKE_NODE,
            Box::new(|s: &mut Setup| s.columns = 60),
        ),
        (
            "a terminal that reports no size (0x0): Node draws at 80x24",
            NOT_DRAWN_LIKE_NODE,
            Box::new(|s: &mut Setup| (s.columns, s.rows) = (0, 0)),
        ),
        ("stdout that is not the terminal", ENVIRONMENT, Box::new(|s: &mut Setup| s.tty = vec!["stdin", "stderr"])),
        ("stderr that is not the terminal", ENVIRONMENT, Box::new(|s: &mut Setup| s.tty = vec!["stdin", "stdout"])),
        ("stdin that is not the terminal", ENVIRONMENT, Box::new(|s: &mut Setup| s.tty = vec!["stdout", "stderr"])),
    ];

    for (label, reason, change) in cases {
        let Some(workspace) = workspace("handover", true) else { return };
        let mut setup = setup(&workspace);

        change(&mut setup);

        let before = effects(&workspace);

        // The terminal is not asked for keys: the run is declined, or (a case that is not) there would be a view to quit.
        let Some(run) = view(&setup, vec![Step::sleep(0.3)]) else { return };

        if label.starts_with("stdout") || label.starts_with("stderr") || label.starts_with("stdin") {
            // A stream that is not the terminal: the file it went to is empty, too.
            assert_eq!(run.stdout, "", "{label}");
        }

        assert_handed_over(label, &workspace, &before, &run, reason);
    }
}

#[test]
fn a_workspace_the_view_cannot_draw_as_node_does_is_handed_over() {
    // The vite client in a project manifest, and installed at the root: Node asks to alias it before the run.
    let Some(manifest_ws) = workspace("vite-manifest", false) else { return };

    write(
        &manifest_ws.root.join("packages/app/package.json"),
        "{ \"name\": \"app\", \"scripts\": { \"build\": \"echo app: bundling\" }, \"dependencies\": { \"@voidzero-dev/vite-task-client\": \"1\" } }\n",
    );

    fill(&manifest_ws);

    let before = effects(&manifest_ws);
    let Some(run) = view(&setup(&manifest_ws), vec![Step::sleep(0.3)]) else { return };

    assert_handed_over("the vite client in a manifest", &manifest_ws, &before, &run, NOT_DRAWN_LIKE_NODE);

    let Some(installed) = workspace_with_cache("vite-installed") else { return };

    write(&installed.root.join("node_modules/@voidzero-dev/vite-task-client/package.json"), "{}\n");

    let before = effects(&installed);
    let Some(run) = view(&setup(&installed), vec![Step::sleep(0.3)]) else { return };

    assert_handed_over("the vite client installed at the root", &installed, &before, &run, NOT_DRAWN_LIKE_NODE);
}

#[test]
fn a_flag_the_view_does_not_take_is_handed_over_whatever_the_terminal() {
    let Some(workspace) = workspace_with_cache("flag") else { return };
    let before = effects(&workspace);
    let Some(run) = run_driver(
        &setup(&workspace),
        &[VIS.to_owned(), "run".to_owned(), "build".to_owned(), "--no-cache".to_owned()],
        vec![Step::sleep(0.3)],
    ) else {
        return;
    };

    assert_handed_over("--no-cache", &workspace, &before, &run, NOT_ONLY_HITS);
}

fn workspace_with_cache(tag: &str) -> Option<Workspace> {
    workspace(tag, true)
}

#[test]
fn a_window_title_that_is_not_plain_text_is_not_written_and_the_run_is_handed_over() {
    let Some(workspace) = workspace("title", true) else { return };

    write(&workspace.root.join("package.json"), "{ \"name\": \"bad\\u0007name\", \"private\": true }\n");

    let before = effects(&workspace);
    let Some(run) = view(&setup(&workspace), vec![Step::sleep(0.3)]) else { return };

    assert_handed_over("a title with a control character", &workspace, &before, &run, NOT_DRAWN_LIKE_NODE);
}

#[test]
fn a_run_off_a_terminal_still_prints_exactly_what_it_printed_before() {
    // Piped stdout and stderr, no `VIS_CLI_TEST`: the static renderer, not the view.
    let Some(workspace) = workspace("piped", true) else { return };
    let output = Command::new(VIS)
        .args(["run", "build"])
        .current_dir(&workspace.root)
        .env_clear()
        .envs(launcher_environment())
        .env("HOME", &workspace.home)
        .env("CI", "1")
        .env("VIS_PARITY_DECLINE", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();

    assert!(output.status.success(), "{stdout}");
    assert!(!stdout.contains("\x1b[?1049h") && !stdout.contains("\x1b]0;"), "{stdout:?}");
    assert!(stdout.contains("Successfully ran target build for 3 projects"), "{stdout}");
    assert!(stdout.contains("(3 read from cache)"), "{stdout}");
}

// ------------------------------------------------------------------------------------------------ tasks that run

/// A workspace of three script projects (`app`, `core`, `docs`) whose `build` scripts are `scripts`, no cache entry. A task
/// finds the workspace root in `$INIT_CWD`; the tests keep what a task wants to tell them under `.probe/` there.
fn live_workspace(tag: &str, scripts: [&str; 3]) -> Option<Workspace> {
    // Not the directory of another test's workspace of the same tag (the base is named after the process and the tag).
    let workspace = workspace(&format!("live-{tag}"), false)?;

    for (name, script) in ["app", "core", "docs"].into_iter().zip(scripts) {
        write(
            &workspace.root.join(format!("packages/{name}/package.json")),
            &format!(
                "{{ \"name\": \"{name}\", \"version\": \"1.0.0\", \"scripts\": {{ \"build\": {} }} }}\n",
                serde_json::to_string(script).unwrap()
            ),
        );
    }

    std::fs::create_dir_all(workspace.root.join(".probe")).unwrap();

    Some(workspace)
}

/// Every pid in `.probe/` (a task's shell and what it started): waits up to `seconds` for them all to be gone and says
/// which are not.
fn survivors(workspace: &Workspace, seconds: u64) -> Vec<i32> {
    let mut pids: Vec<i32> = std::fs::read_dir(workspace.root.join(".probe"))
        .unwrap()
        .flatten()
        .flat_map(|entry| {
            std::fs::read_to_string(entry.path())
                .unwrap_or_default()
                .lines()
                .filter_map(|line| line.trim().parse::<i32>().ok())
                .collect::<Vec<_>>()
        })
        .collect();

    pids.sort_unstable();
    pids.dedup();

    for _ in 0..seconds * 20 {
        pids.retain(|&pid| process_alive(pid));

        if pids.is_empty() {
            break;
        }

        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    pids
}

/// A task that tells the test its pid and its child's, then waits for good.
const LONG: &str =
    "echo $$ >> \"$INIT_CWD/.probe/pids\"; echo started; sleep 300 & echo $! >> \"$INIT_CWD/.probe/pids\"; wait";

fn summary_of(workspace: &Workspace) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(workspace.root.join(".vis/last-summary.json")).unwrap()).unwrap()
}

fn entries_in_cache(workspace: &Workspace) -> usize {
    std::fs::read_dir(workspace.root.join("node_modules/.cache/vis"))
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| {
                    entry.file_name().len() == 32
                        && entry.file_name().to_string_lossy().chars().all(|c| c.is_ascii_hexdigit())
                })
                .count()
        })
        .unwrap_or(0)
}

#[test]
fn a_run_that_misses_runs_its_tasks_on_ptys_and_leaves_what_node_leaves_but_a_cache_entry() {
    let Some(workspace) = live_workspace(
        "ran",
        [
            "if [ -t 1 ]; then t=yes; fi; echo \"app: tty=$t term=$TERM color=$FORCE_COLOR\"; printf '\\033[32mgreen\\033[0m\\n'",
            "echo core: done",
            "echo docs: out; echo docs: err >&2; exit 3",
        ],
    ) else {
        return;
    };
    let mut steps = vec![Step::wait("Completed"), Step::snapshot("view")];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    // Node exits 1 after `q` while a task is failed (docs exits 3), as the same run without a terminal does.
    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);

    let screen = text(&run, "view");

    assert!(screen.contains("Completed target build for 3 projects ("), "{screen}");
    assert!(screen.contains("✖   docs:build") && screen.contains("✓ 2 ✗ 1 3 total"), "{screen}");
    assert!(screen.contains("R RETRY"), "the failed row is selected: {screen}");

    let after = &run.terminal[run.terminal.rfind("\x1b[?1049l").unwrap()..];

    assert!(after.contains("Ran target build for 3 projects"), "{after:?}");
    assert!(
        after.contains("\x1b[31m1\x1b[39m task failed:") && after.contains("\x1b[31m✖\x1b[39m  docs:build"),
        "{after:?}"
    );
    assert!(after.contains("app: tty=yes term=xterm-256color color=1"), "the task ran on a terminal: {after:?}");
    assert!(after.contains("\x1b[32mgreen\x1b[0m"), "colours stay in the output: {after:?}");
    assert!(after.contains("docs: out\r\n     docs: err"), "the streams are one: {after:?}");

    // The summary says what ran, and that nothing could be cached.
    let summary = summary_of(&workspace);

    assert_eq!(
        summary["stats"],
        serde_json::json!({ "cached": 0, "failed": 1, "skipped": 0, "succeeded": 2, "total": 3 })
    );

    for task in summary["tasks"].as_array().unwrap() {
        assert_eq!(task["cacheable"], false, "{task}");
        assert_eq!(task["cacheStatus"], "MISS");
    }

    assert!(summary["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|task| task["taskId"] == "docs:build" && task["exitCode"] == 3));

    // The failure with its output is logged, and no cache entry is written.
    let log: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(workspace.root.join(".vis/last-failures/docs%3Abuild.json")).unwrap(),
    )
    .unwrap();

    assert!(log["terminalOutput"].as_str().unwrap().contains("docs: err"), "{log}");
    assert!(!workspace.root.join(".vis/last-failures/app%3Abuild.json").exists());
    assert_eq!(entries_in_cache(&workspace), 0, "a terminal run never writes the cache");
}

#[test]
fn a_second_terminal_run_runs_the_tasks_again_because_the_first_stored_nothing() {
    let counted = |name: &str| format!("echo x >> \"$INIT_CWD/.probe/runs-{name}\"; echo ran");
    let Some(workspace) = live_workspace("again", [&counted("app"), &counted("core"), &counted("docs")]) else {
        return;
    };

    for _ in 0..2 {
        let mut steps = vec![Step::wait("Completed")];

        steps.extend(quit_steps());

        let Some(run) = view(&setup(&workspace), steps) else { return };

        assert_eq!(run.status, 0);
        assert_restored(&run);
    }

    for name in ["app", "core", "docs"] {
        let runs = std::fs::read_to_string(workspace.root.join(format!(".probe/runs-{name}"))).unwrap_or_default();

        assert_eq!(runs.lines().count(), 2, "{name} ran once per run");
    }

    assert_eq!(entries_in_cache(&workspace), 0);
}

#[test]
fn tasks_that_hit_are_replayed_beside_the_one_that_runs() {
    let Some(workspace) = workspace("mixed", true) else { return };

    // One project changes: its key is another, so it runs while the other two hit.
    write(&workspace.root.join("packages/core/src/index.ts"), "export const changed = true;\n");

    let mut steps = vec![Step::wait("Completed"), Step::snapshot("view")];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);

    let screen = text(&run, "view");

    assert!(
        row(&run, "view", "app:build").contains("Local") && row(&run, "view", "docs:build").contains("Local"),
        "{screen}"
    );
    assert!(row(&run, "view", "core:build").contains('—'), "{screen}");
    assert!(screen.contains("✓ 1 ✓ 2 3 total"), "{screen}");

    let after = &run.terminal[run.terminal.rfind("\x1b[?1049l").unwrap()..];

    assert!(after.contains("vis run app:build\x1b[2m   [local cache]"), "{after:?}");
    assert!(after.contains("3 tasks completed\x1b[2m (2 read from cache)"), "{after:?}");

    let summary = summary_of(&workspace);

    assert_eq!(summary["stats"]["cached"], 2);
    assert_eq!(summary["stats"]["succeeded"], 1);
}

#[test]
fn ctrl_c_as_a_key_stops_every_task_prints_the_summary_and_the_run_ends_by_itself_with_nothing_left_behind() {
    let Some(workspace) = live_workspace("ctrl-c", [LONG, LONG, LONG]) else { return };
    let steps = vec![Step::wait("Running target build"), Step::sleep(1.0), Step::send("\\x03")];
    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "Node exits 0 after Ctrl-C: {:?}", run.terminal);
    assert_restored(&run);

    for name in ["app", "core", "docs"] {
        assert!(
            run.terminal.contains(&format!("\x1b[38;5;8m?\x1b[39m  vis run {name}:build\x1b[2m   [skipped]\x1b[22m")),
            "{name}: {:?}",
            run.terminal
        );
    }

    assert!(
        run.terminal.contains("Successfully ran target build for 3 projects")
            && run.terminal.contains("0 tasks completed")
    );
    assert_eq!(survivors(&workspace, 3), Vec::<i32>::new(), "no process of a task survives");

    // The tasks ended by SIGTERM (143) and the run wrote its summary once they had.
    let summary = summary_of(&workspace);

    for task in summary["tasks"].as_array().unwrap() {
        assert_eq!(task["exitCode"], 143, "{task}");
    }

    assert_eq!(summary["stats"]["failed"], 3);
    assert!(
        workspace.root.join(".vis/last-failures/app%3Abuild.json").is_file(),
        "a killed task that printed is logged"
    );
}

#[test]
fn q_then_q_while_tasks_run_ends_the_run_with_its_killed_tasks_failed_where_ctrl_c_does_not() {
    let Some(workspace) = live_workspace("q-q", [LONG, LONG, LONG]) else { return };
    let mut steps = vec![Step::wait("Running target build"), Step::sleep(1.0)];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(run.terminal.matches("[skipped]").count(), 3, "{:?}", run.terminal);
    assert_eq!(survivors(&workspace, 3), Vec::<i32>::new());
}

#[test]
fn tasks_that_were_waiting_for_a_slot_still_start_after_the_view_is_gone() {
    // The first three tasks end when told to; the fourth is waiting for a slot and runs after Ctrl-C, as in Node.
    let Some(workspace) = live_workspace("pending", [LONG, LONG, LONG]) else { return };

    write(
        &workspace.root.join("packages/zeta/package.json"),
        "{ \"name\": \"zeta\", \"version\": \"1.0.0\", \"scripts\": { \"build\": \"echo late >> \\\"$INIT_CWD/.probe/late\\\"\" } }\n",
    );

    let steps = vec![Step::wait("Running target build"), Step::sleep(1.0), Step::send("\\x03")];
    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(
        std::fs::read_to_string(workspace.root.join(".probe/late")).unwrap_or_default().lines().count(),
        1,
        "the waiting task ran once the slots were free"
    );
    assert_eq!(survivors(&workspace, 3), Vec::<i32>::new());
}

#[test]
fn a_signal_to_the_process_restores_the_terminal_and_leaves_no_process_of_any_task() {
    for (name, expected) in [("INT", 1), ("TERM", 1), ("HUP", -1), ("QUIT", -3)] {
        let Some(workspace) = live_workspace(&format!("signal-{name}"), [LONG, LONG, LONG]) else { return };
        let steps = vec![Step::wait("Running target build"), Step::sleep(1.0), Step::signal(name)];
        let Some(run) = view(&setup(&workspace), steps) else { return };

        assert_eq!(run.status, expected, "{name}: {:?}", run.terminal);
        assert_restored(&run);
        assert!(!run.terminal.contains("Successfully ran"), "{name}: no summary after a signal");
        assert!(!workspace.root.join(".vis/last-summary.json").exists(), "{name}: no summary file either");
        assert_eq!(survivors(&workspace, 4), Vec::<i32>::new(), "{name}: a task process survived");
    }
}

#[test]
fn a_task_that_ignores_sigterm_does_not_outlive_a_signal_to_the_process() {
    let trapped = "trap '' TERM; echo $$ >> \"$INIT_CWD/.probe/pids\"; while :; do sleep 1; done";
    let Some(workspace) = live_workspace("trap", [trapped, trapped, LONG]) else { return };
    let steps = vec![Step::wait("Running target build"), Step::sleep(1.0), Step::signal("TERM")];
    let began = std::time::Instant::now();
    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(survivors(&workspace, 2), Vec::<i32>::new(), "SIGKILL followed the SIGTERM that was ignored");
    assert!(began.elapsed() < std::time::Duration::from_secs(20));
}

#[test]
fn a_signal_after_the_view_is_gone_aborts_the_tasks_that_still_run_as_the_runner_does() {
    // The task ignores SIGTERM, so the key's termination does not end it, and the run goes on without a view; a SIGINT then
    // aborts it (its process group is killed once the runner's grace has passed) and the process ends with the summary
    // left unwritten.
    let trapped = "trap '' TERM; echo $$ >> \"$INIT_CWD/.probe/pids\"; while :; do sleep 1; done";
    let Some(workspace) = live_workspace("headless-signal", [trapped, "echo core: done", "echo docs: done"]) else {
        return;
    };
    let steps = vec![
        Step::wait("Running target build"),
        Step::sleep(1.0),
        Step::send("\\x03"),
        Step::wait("Successfully ran"),
        Step::sleep(0.5),
        Step::signal("INT"),
    ];
    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(survivors(&workspace, 8), Vec::<i32>::new());
    assert!(!workspace.root.join(".vis/last-summary.json").exists(), "a run a signal stopped writes no summary");
}

#[test]
fn what_a_task_writes_to_its_terminal_never_reaches_the_view_and_a_burst_does_not_stall_it() {
    // Escape sequences that would take the screen over if they were passed on, a long line and a long stream.
    let escapes = "printf '\\033[?1049h\\033[2J\\033[?1000h\\033[?25l\\033]0;hijacked\\007visible\\n\\033[?1049l'";
    let burst = "head -c 600000 /dev/zero | tr '\\0' x; echo; yes abcdefghijklmnopqrstuvwxyz | head -c 2400000; echo end-of-burst";
    let Some(workspace) = live_workspace("escapes", [escapes, burst, "echo docs: done"]) else { return };
    let mut steps = vec![Step::wait("Completed"), Step::snapshot("view")];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", &run.terminal[run.terminal.len().saturating_sub(300)..]);
    assert_restored(&run);
    assert_eq!(run.title.as_deref(), Some("view-fixture"), "the window title is the view's");
    assert!(!run.terminal.contains("\x1b]0;hijacked"), "{:?}", run.terminal.find("hijacked"));

    let after = &run.terminal[run.terminal.rfind("\x1b[?1049l").unwrap()..];

    assert!(after.contains("end-of-burst"), "the end of the burst was kept");
    assert!(
        !after.contains("\x1b[?1000h") && !after.contains("\x1b[?1049h"),
        "no sequence of the task's reaches the terminal"
    );
}

#[test]
fn a_task_that_ends_just_as_the_view_closes_never_breaks_the_exit() {
    // The race between a task's end and the view's: each delay puts the key at another moment of a short task's life.
    for delay in [0.0, 0.05, 0.1, 0.15, 0.2, 0.25, 0.3, 0.4] {
        let quick = "echo $$ >> \"$INIT_CWD/.probe/pids\"; sleep 0.25; echo done";
        let Some(workspace) = live_workspace("race", [quick, quick, quick]) else { return };
        let steps = vec![Step::wait("Running target build"), Step::sleep(delay), Step::send("\\x03")];
        let Some(run) = view(&setup(&workspace), steps) else { return };

        assert_eq!(run.status, 0, "{delay}: {:?}", run.terminal);
        assert_restored(&run);
        assert_eq!(
            run.terminal.matches("Successfully ran").count() + run.terminal.matches("Ran target").count(),
            1,
            "{delay}"
        );
        assert_eq!(survivors(&workspace, 3), Vec::<i32>::new(), "{delay}");
    }
}

#[test]
fn the_pty_of_the_selected_running_task_takes_the_size_of_the_terminal_less_four_rows_when_it_changes() {
    let watcher = "trap 'stty size >> \"$INIT_CWD/.probe/sizes\"' WINCH; stty size >> \"$INIT_CWD/.probe/sizes\"; \
                   echo $$ >> \"$INIT_CWD/.probe/pids\"; while :; do sleep 0.1; done";
    let Some(workspace) = live_workspace("winch", [watcher, "echo core: done", "echo docs: done"]) else { return };
    let steps = vec![
        Step::wait("Running target build"),
        Step::sleep(0.8),
        Step::resize(30, 100),
        Step::sleep(0.8),
        Step::send("\\x03"),
    ];
    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);

    // The task starts at the whole terminal's size (24 rows, 80 columns), and is resized to the panel's after the resize:
    // 100 columns and 26 rows.
    let sizes = std::fs::read_to_string(workspace.root.join(".probe/sizes")).unwrap_or_default();

    assert!(sizes.lines().next() == Some("24 80"), "{sizes:?}");
    assert!(sizes.lines().any(|line| line == "26 100"), "{sizes:?}");
}

#[test]
fn a_signal_after_the_view_is_gone_does_not_wait_for_tasks_that_never_started() {
    // Three tasks that ignore the key's SIGTERM keep every slot, so the fourth waits; a SIGINT then ends the run without it.
    let trapped = "trap '' TERM; echo $$ >> \"$INIT_CWD/.probe/pids\"; while :; do sleep 1; done";
    let Some(workspace) = live_workspace("headless-queue", [trapped, trapped, trapped]) else { return };

    write(
        &workspace.root.join("packages/zeta/package.json"),
        "{ \"name\": \"zeta\", \"version\": \"1.0.0\", \"scripts\": { \"build\": \"echo late >> \\\"$INIT_CWD/.probe/late\\\"\" } }\n",
    );

    let steps = vec![
        Step::wait("Running target build"),
        Step::sleep(1.0),
        Step::send("\\x03"),
        Step::wait("Successfully ran"),
        Step::sleep(0.5),
        Step::signal("INT"),
    ];
    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(survivors(&workspace, 8), Vec::<i32>::new());
    assert!(!workspace.root.join(".probe/late").exists(), "the waiting task never started");
    assert!(!workspace.root.join(".vis/last-summary.json").exists());
}

#[test]
fn a_process_that_ignores_sigterm_in_the_group_of_a_task_that_dies_of_it_is_still_killed() {
    // The shell dies of SIGTERM at once; what it started in its group does not.
    let nested = "sh -c 'trap \"\" TERM; echo $$ >> \"$INIT_CWD/.probe/pids\"; while :; do sleep 1; done' & wait";
    let Some(workspace) = live_workspace("nested", [nested, "echo core: done", "echo docs: done"]) else { return };
    let steps = vec![Step::wait("Running target build"), Step::sleep(1.0), Step::signal("TERM")];
    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(survivors(&workspace, 3), Vec::<i32>::new(), "SIGKILL reached what the group still held");
}

#[test]
fn a_run_of_hits_with_auto_exit_and_quiet_output_closes_by_itself_and_leaves_the_output_out() {
    let Some(workspace) = workspace("hits-config", true) else { return };

    write(
        &workspace.root.join("vis.config.mjs"),
        "export default { defaultBase: \"main\", tui: { autoExit: 2 }, run: { quietOnSuccess: true } };\n",
    );

    // The dialog is open as soon as the run is over, counts down from the config's 2 and closes the view.
    let Some(run) = view(&setup(&workspace), vec![Step::wait("Exiting in 2"), Step::wait("Exiting in 1")]) else {
        return;
    };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);

    let after = &run.terminal[run.terminal.rfind("\x1b[?1049l").unwrap()..];

    assert!(after.contains("3 tasks completed"), "{after:?}");
    assert!(!after.contains("app: bundling"), "quiet leaves the output out: {after:?}");
}

#[test]
fn a_key_cancels_the_countdown_of_a_run_of_hits_and_it_does_not_come_back_by_itself() {
    let Some(workspace) = workspace("hits-stay", true) else { return };

    write(&workspace.root.join("vis.config.mjs"), "export default { defaultBase: \"main\", tui: { autoExit: 2 } };\n");

    let steps = vec![
        Step::wait("Exiting in 2"),
        Step::sleep(0.4),
        Step::send("x"),
        Step::sleep(2.6),
        Step::snapshot("after the countdown"),
        Step::send("q").then_wait("Exiting in 2"),
        Step::sleep(0.4),
        Step::send("q"),
    ];
    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert!(
        run.snapshots["after the countdown"]["screen"].as_str().unwrap().contains("Completed target build"),
        "the view is still open after the seconds the countdown had"
    );
    assert!(!run.snapshots["after the countdown"]["screen"].as_str().unwrap().contains("Exiting in"));
    assert_restored(&run);
}

#[test]
fn an_output_style_flag_is_read_on_a_terminal_and_a_key_node_does_not_read_is_handed_over() {
    let Some(workspace) = workspace("hits-style", true) else { return };
    let quiet =
        vec![Step::wait("Completed"), Step::send("q").then_wait("Exiting in"), Step::sleep(0.4), Step::send("q")];
    let argv =
        |style: &str| vec![VIS.to_owned(), "run".to_owned(), "build".to_owned(), format!("--output-style={style}")];

    // `QUIET` in any case leaves the output out; `normal` beside `run.quietOnSuccess` repeats it.
    let Some(run) = run_driver(&setup(&workspace), &argv("QUIET"), quiet.clone()) else { return };
    let after = &run.terminal[run.terminal.rfind("\x1b[?1049l").unwrap()..];

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert!(after.contains("3 tasks completed") && !after.contains("app: bundling"), "{after:?}");
    assert_restored(&run);

    write(
        &workspace.root.join("vis.config.mjs"),
        "export default { defaultBase: \"main\", run: { quietOnSuccess: true } };\n",
    );

    let Some(run) =
        run_driver(&setup(&workspace), &argv("normal"), vec![Step::wait("Exiting in 3"), Step::wait("Exiting in 2")])
    else {
        return;
    };
    let after = &run.terminal[run.terminal.rfind("\x1b[?1049l").unwrap()..];

    assert!(after.contains("app: bundling"), "the flag wins the output side: {after:?}");
    assert_restored(&run);

    // `run.outputStyle` is not a key Node reads: the run is Node's, before anything is written.
    write(
        &workspace.root.join("vis.config.mjs"),
        "export default { defaultBase: \"main\", run: { outputStyle: \"quiet\" } };\n",
    );

    let before = effects(&workspace);
    let Some(run) = view(&setup(&workspace), vec![Step::sleep(0.3)]) else { return };

    assert_handed_over("run.outputStyle", &workspace, &before, &run, CONFIG_NOT_INERT);
}

#[test]
fn a_run_that_runs_tasks_reads_auto_exit_and_quiet_output_from_the_config() {
    let Some(workspace) = live_workspace("config-keys", ["echo app: out", "echo core: out", "echo docs: out"]) else {
        return;
    };

    write(
        &workspace.root.join("vis.config.mjs"),
        "export default { defaultBase: \"main\", tui: { autoExit: 2 }, run: { quietOnSuccess: true } };\n",
    );

    // The view closes by itself after two seconds, and the output of the tasks is not repeated.
    let Some(run) = view(&setup(&workspace), vec![Step::wait("Exiting in 2"), Step::wait("Exiting in 1")]) else {
        return;
    };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);

    let after = &run.terminal[run.terminal.rfind("\x1b[?1049l").unwrap()..];

    assert!(after.contains("3 tasks completed"), "{after:?}");
    assert!(!after.contains("app: out"), "quiet leaves the output out: {after:?}");
}

// ------------------------------------------------------------------------------------------------ the output panel

/// The terminal of the output panel tests: wide enough for the side-by-side layout (a narrower one keeps the list).
fn wide(workspace: &Workspace) -> Setup {
    Setup { rows: 30, columns: 120, ..setup(workspace) }
}

/// How often `needle` is in what the view wrote to the terminal while the alternate screen was on (before it was left).
fn on_the_alternate_screen(run: &Run, needle: &str) -> usize {
    let end = run.terminal.rfind("\x1b[?1049l").unwrap_or(run.terminal.len());

    run.terminal[..end].matches(needle).count()
}

#[test]
fn the_output_of_a_finished_task_is_drawn_without_what_it_asked_the_terminal_to_do() {
    // The output holds a screen switch, mouse reporting, a title, a clear and the cursor moved away: none reaches the terminal.
    let escapes =
        "printf '\\033[?1049h\\033[2J\\033[?1000h\\033]0;hijacked\\007visible \\033[31mred\\033[0m\\n\\033[?1049l'";
    let Some(workspace) = live_workspace("panel-escapes", [escapes, "echo core: done", "echo docs: done"]) else {
        return;
    };
    let mut steps = vec![
        Step::wait("Completed"),
        Step::send("\r").then_wait("full screen"),
        Step::snapshot("split"),
        Step::send("\r").then_wait("BACK"),
        Step::snapshot("fullscreen"),
        Step::send("\x1b").then_wait("full screen"),
    ];

    steps.extend(quit_steps());

    let Some(run) = run_driver(&wide(&workspace), &[VIS.to_owned(), "run".to_owned(), "build".to_owned()], steps)
    else {
        return;
    };

    assert_eq!(run.status, 0, "{:?}", &run.terminal[run.terminal.len().saturating_sub(300)..]);
    assert_restored(&run);
    assert!(text(&run, "split").contains("visible red"), "{}", text(&run, "split"));
    assert!(text(&run, "fullscreen").contains("visible red"), "{}", text(&run, "fullscreen"));
    assert_eq!(run.title.as_deref(), Some("view-fixture"));
    assert_eq!(run.alt_entered, 1, "the task's screen switch never reached the terminal");
    assert_eq!(on_the_alternate_screen(&run, "\x1b[?1000h"), 0);
    assert_eq!(
        on_the_alternate_screen(&run, "\x1b]0;"),
        1,
        "only the view's own title, written before the alternate screen"
    );
    // Its text is drawn as the text it is (the buffer keeps no sequence but the colours), never as a sequence.
    assert!(text(&run, "split").contains("hijacked"));
}

#[test]
fn a_task_that_prints_escapes_and_wide_and_broken_text_while_its_panel_is_open_leaves_the_terminal_as_it_found_it() {
    // A task that keeps printing for as long as it runs: a screen switch, mouse and bracketed paste, a title, invalid UTF-8
    // and wide characters, over and over, with a record of its pid and its child's.
    let noisy = "echo $$ >> \"$INIT_CWD/.probe/pids\"; (sleep 120 & echo $! >> \"$INIT_CWD/.probe/pids\"; wait) & \
                 while :; do printf '\\033[?1049h\\033[?1000h\\033[?2004h\\033]0;hijacked\\007\\377\\376 wide: 日本語😀\\n'; sleep 0.05; done";
    let Some(workspace) = live_workspace("panel-noisy", [noisy, "echo core: done", "echo docs: done"]) else { return };
    let steps = vec![
        Step::wait("Running target build"),
        Step::send("\r").then_wait("wide:"),
        Step::sleep(0.5),
        Step::snapshot("split"),
        Step::send("\r").then_wait("BACK"),
        Step::sleep(0.5),
        Step::snapshot("fullscreen"),
        Step::send("\x03"),
    ];
    let Some(run) = run_driver(&wide(&workspace), &[VIS.to_owned(), "run".to_owned(), "build".to_owned()], steps)
    else {
        return;
    };

    assert_eq!(run.status, 0, "{:?}", &run.terminal[run.terminal.len().saturating_sub(300)..]);
    assert_restored(&run);
    for name in ["split", "fullscreen"] {
        // The terminal of the test draws each wide character with an empty cell after it.
        let screen = text(&run, name).replace(' ', "");

        assert!(screen.contains("wide:日本語😀"), "{name}: {}", text(&run, name));
    }

    assert_eq!(run.alt_entered, 1);
    assert_eq!(on_the_alternate_screen(&run, "\x1b[?1000h"), 0);
    assert_eq!(on_the_alternate_screen(&run, "\x1b[?2004h"), 0);
    assert_eq!(on_the_alternate_screen(&run, "\x1b]0;"), 1, "only the view's own title");
    assert_eq!(survivors(&workspace, 4), Vec::<i32>::new(), "no process of the task survives");
}

#[test]
fn a_signal_while_a_panel_shows_a_running_task_gives_the_terminal_back_and_stops_the_task() {
    for signal in ["TERM", "INT", "HUP"] {
        let watcher =
            "echo $$ >> \"$INIT_CWD/.probe/pids\"; (sleep 120 & echo $! >> \"$INIT_CWD/.probe/pids\"; wait) & \
                       while :; do echo tick; sleep 0.1; done";
        let Some(workspace) =
            live_workspace(&format!("panel-signal-{signal}"), [watcher, "echo core: done", "echo docs: done"])
        else {
            return;
        };
        let steps = vec![
            Step::wait("Running target build"),
            Step::send("\r").then_wait("tick"),
            Step::send("\r").then_wait("BACK"),
            Step::signal(signal),
        ];
        let Some(run) = run_driver(&wide(&workspace), &[VIS.to_owned(), "run".to_owned(), "build".to_owned()], steps)
        else {
            return;
        };

        assert_restored(&run);
        assert_eq!(run.alt_left, 1, "{signal}");
        assert_eq!(survivors(&workspace, 4), Vec::<i32>::new(), "{signal}: no process of the task survives");
    }
}

#[test]
fn a_burst_of_output_in_a_panel_is_capped_at_what_node_keeps_and_the_view_stays_responsive() {
    // The first line is long gone from the buffer (it keeps 256 KB, the last of the text) when the burst is over.
    let burst = "echo first-marker; yes abcdefghijklmnopqrstuvwxyz | head -c 1200000; echo end-of-burst";
    let Some(workspace) = live_workspace("panel-burst", [burst, "echo core: done", "echo docs: done"]) else { return };
    let steps = vec![
        Step::wait("Completed"),
        Step::send("\r").then_wait("full screen"),
        Step::send("\r").then_wait("BACK"),
        Step::send("\x1b[F").then_wait("end-of-burst"),
        Step::snapshot("end"),
        Step::send("\x1b[H"),
        Step::sleep(0.3),
        Step::snapshot("top"),
        Step::send("\x03"),
    ];
    let Some(run) = run_driver(&wide(&workspace), &[VIS.to_owned(), "run".to_owned(), "build".to_owned()], steps)
    else {
        return;
    };

    assert_eq!(run.status, 0, "{:?}", &run.terminal[run.terminal.len().saturating_sub(300)..]);
    assert_restored(&run);
    assert!(text(&run, "end").contains("end-of-burst"));
    assert!(!text(&run, "top").contains("first-marker"), "the buffer dropped its oldest lines");
    assert!(text(&run, "top").contains("abcdefghijklmnopqrstuvwxyz"));
}

#[test]
fn the_pty_of_a_task_takes_the_size_of_its_panel_as_the_layout_changes() {
    // Node resizes the task whose output is shown to an approximation of the panel: what is left of the width after the
    // list's 40 % and the borders in the split view, the width less the borders in fullscreen, and four rows less than the terminal.
    let watcher = "trap 'stty size >> \"$INIT_CWD/.probe/sizes\"' WINCH; stty size >> \"$INIT_CWD/.probe/sizes\"; \
                   echo $$ >> \"$INIT_CWD/.probe/pids\"; while :; do sleep 0.1; done";
    let Some(workspace) = live_workspace("panel-winch", [watcher, "echo core: done", "echo docs: done"]) else {
        return;
    };
    let steps = vec![
        Step::wait("Running target build"),
        Step::sleep(0.8),
        Step::send("\r"),
        Step::sleep(0.8),
        Step::send("\r").then_wait("BACK"),
        Step::sleep(0.8),
        Step::send("\x1b"),
        Step::sleep(0.8),
        Step::send("\x03"),
    ];
    let Some(run) = run_driver(&wide(&workspace), &[VIS.to_owned(), "run".to_owned(), "build".to_owned()], steps)
    else {
        return;
    };

    assert_restored(&run);

    let sizes = std::fs::read_to_string(workspace.root.join(".probe/sizes")).unwrap_or_default();
    let lines: Vec<&str> = sizes.lines().collect();

    // The task starts at the terminal's size, is resized for the list view, then for the split view (120 - 48 - 2 columns), for
    // fullscreen (120 - 2) and back.
    assert_eq!(lines.first().copied(), Some("30 120"), "{sizes:?}");
    assert_eq!(&lines[lines.len().saturating_sub(3)..], ["26 70", "26 118", "26 70"], "{sizes:?}");
    assert_eq!(survivors(&workspace, 3), Vec::<i32>::new());
}

// ---- Slice 5: the stacked layout, a list that scrolls, and the terminal resized while the view is open ----

fn cached_projects(tag: &str, count: usize) -> Option<Workspace> {
    let workspace = workspace(tag, false)?;

    for index in 0..count {
        write(
            &workspace.root.join(format!("packages/p{index:02}/package.json")),
            &format!("{{ \"name\": \"p{index:02}\", \"version\": \"1.0.0\", \"scripts\": {{ \"build\": \"echo p{index:02}\" }} }}\n"),
        );
    }

    fill(&workspace);

    Some(workspace)
}

#[test]
fn a_run_with_more_tasks_than_rows_starts_natively_and_scrolls_its_list_with_a_bar() {
    // Twenty-eight tasks do not fit 80x24: Node draws the list in a scroll view with a bar, and so does the view (the start
    // never asks whether the layout fits: every size from 40x10 up is laid out as Node does).
    let Some(workspace) = cached_projects("scrolls", 25) else { return };
    let mut steps = vec![Step::wait("Completed"), Step::sleep(0.2), Step::snapshot("top")];

    // One key per read (the bytes of one read are one input, which `jjj` is not).
    for _ in 0..12 {
        steps.push(Step::send("j"));
        steps.push(Step::sleep(0.08));
    }

    steps.push(Step::sleep(0.2));
    steps.push(Step::snapshot("scrolled"));
    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };
    let top = run.snapshots["top"]["screen"].as_str().unwrap();
    let scrolled = run.snapshots["scrolled"]["screen"].as_str().unwrap();

    assert!(top.contains("28 total"), "{top}");
    assert!(top.contains('\u{2588}') || top.contains('\u{2591}'), "a scrollbar: {top}");
    assert!(top.contains("app:build") && !top.contains("p24:build"), "the first rows are on screen: {top}");
    assert_ne!(top, scrolled, "moving the selection down moves the window");
    assert_eq!(run.status, 0);
    assert_restored(&run);
}

#[test]
fn enter_below_100_columns_opens_the_stacked_panel_and_escape_walks_back() {
    let Some(workspace) = workspace("stacked", true) else { return };
    let mut steps = vec![
        Step::wait("Completed"),
        Step::send("\r").then_wait("full screen"),
        Step::sleep(0.2),
        Step::snapshot("stacked"),
        Step::send("\r").then_wait("BACK"),
        Step::send("\x1b").then_wait("full screen"),
        Step::sleep(0.1),
        Step::send("\x1b"),
        Step::sleep(0.1),
        Step::send("\x1b").then_wait("OUTPUT"),
        Step::sleep(0.2),
        Step::snapshot("list"),
    ];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };
    let stacked = run.snapshots["stacked"]["screen"].as_str().unwrap();
    let rows: Vec<&str> = stacked.lines().collect();

    // The panel is under the list, over the whole width (80 columns), and the footer is on the last rows.
    let panel = rows.iter().position(|row| row.starts_with('\u{250f}')).unwrap_or_else(|| panic!("a panel: {stacked}"));

    assert!(panel >= 6 && rows[panel].chars().count() == 80, "{stacked}");
    assert!(rows[panel + 1..].iter().any(|row| row.starts_with('\u{2517}')), "{stacked}");
    assert!(run.snapshots["list"]["screen"].as_str().unwrap().contains("OUTPUT"));
    assert_eq!(run.status, 0);
    assert_restored(&run);
}

#[test]
fn a_resize_storm_across_every_layout_leaves_the_terminal_as_it_found_it() {
    // Side by side, stacked, below the minimum and back, thirty times without a pause, with the panel open: nothing is lost,
    // nothing is left on the terminal, and the last size is drawn.
    let Some(workspace) = workspace("storm", true) else { return };
    let mut steps = vec![Step::wait("Completed"), Step::send("\r").then_wait("full screen")];
    let sizes = [(40, 120), (24, 80), (9, 60), (30, 99), (12, 40), (45, 140), (20, 60), (10, 100), (50, 200), (24, 80)];

    for round in 0..3 {
        for (rows, columns) in sizes {
            steps.push(Step::resize(rows, columns));

            if round == 1 {
                steps.push(Step::sleep(0.01));
            }
        }
    }

    steps.push(Step::resize(24, 80));
    steps.push(Step::sleep(0.5));
    steps.push(Step::snapshot("settled"));
    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };
    let screen = run.snapshots["settled"]["screen"].as_str().unwrap();
    let rows: Vec<&str> = screen.lines().collect();

    assert!((22..=24).contains(&rows.len()), "{screen}");
    assert!(rows.iter().all(|row| row.chars().count() <= 80), "{screen}");
    assert!(screen.contains("full screen") && screen.contains("3 total"), "{screen}");
    assert_eq!(run.status, 0);
    assert_restored(&run);
}

#[test]
fn a_resize_to_one_cell_draws_the_notice_and_the_view_comes_back() {
    // (The driver's terminal emulator cannot hold a screen of no rows; 0x0 is drawn by the unit test of `render`.)
    let Some(workspace) = workspace("nothing", true) else { return };
    let mut steps = vec![
        Step::wait("Completed"),
        Step::resize(1, 1),
        Step::sleep(0.4),
        Step::resize(24, 80).then_wait("Completed"),
        Step::sleep(0.2),
        Step::snapshot("back"),
    ];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert!(run.snapshots["back"]["screen"].as_str().unwrap().contains("3 total"));
    assert_eq!(run.status, 0);
    assert_restored(&run);
}

#[test]
fn a_resize_while_the_help_and_the_quit_dialog_are_open_draws_them_at_the_new_size() {
    let Some(workspace) = workspace("dialogs", true) else { return };
    let mut steps = vec![
        Step::wait("Completed"),
        Step::send("?").then_wait("KEYBOARD SHORTCUTS"),
        Step::resize(40, 120),
        Step::sleep(0.3),
        Step::snapshot("help-wide"),
        Step::resize(14, 60),
        Step::sleep(0.3),
        Step::snapshot("help-small"),
        Step::send("\x1b"),
        Step::send("q").then_wait("Exiting in"),
        Step::resize(30, 100),
        Step::sleep(0.3),
        Step::snapshot("quit-wide"),
        Step::send("x"),
    ];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };
    let wide = run.snapshots["help-wide"]["screen"].as_str().unwrap();
    let quit = run.snapshots["quit-wide"]["screen"].as_str().unwrap();

    assert_eq!(wide.lines().count(), 40, "{wide}");
    assert!(
        wide.contains("KEYBOARD SHORTCUTS")
            && run.snapshots["help-small"]["screen"].as_str().unwrap().contains("KEYBOARD")
    );
    assert_eq!(quit.lines().count(), 30, "{quit}");
    assert!(quit.contains("Exiting in"), "{quit}");
    assert_eq!(run.status, 0);
    assert_restored(&run);
}

#[test]
fn the_pty_of_a_task_takes_the_size_of_its_stacked_panel() {
    // Below 100 columns Node sizes the viewed task's terminal to the width less the borders and four rows less than the terminal.
    let watcher = "trap 'stty size >> \"$INIT_CWD/.probe/sizes\"' WINCH; stty size >> \"$INIT_CWD/.probe/sizes\"; \
                   echo $$ >> \"$INIT_CWD/.probe/pids\"; while :; do sleep 0.1; done";
    let Some(workspace) = live_workspace("stacked-winch", [watcher, "echo core: done", "echo docs: done"]) else {
        return;
    };
    let steps = vec![
        Step::wait("Running target build"),
        Step::sleep(0.8),
        Step::send("\r"),
        Step::sleep(0.8),
        Step::resize(30, 90),
        Step::sleep(0.8),
        Step::resize(30, 130),
        Step::sleep(0.8),
        Step::send("\x03"),
    ];
    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_restored(&run);

    let sizes = std::fs::read_to_string(workspace.root.join(".probe/sizes")).unwrap_or_default();
    let lines: Vec<&str> = sizes.lines().collect();

    // 80x24 at the start, then the stacked panel (78 columns, 20 rows), 90 columns stacked (88, 26), 130 columns side by side
    // (130 - 52 - 2 = 76, 26).
    assert_eq!(lines.first().copied(), Some("24 80"), "{sizes:?}");
    assert!(lines.contains(&"20 78"), "{sizes:?}");
    assert!(lines.contains(&"26 88"), "{sizes:?}");
    assert_eq!(lines.last().copied(), Some("26 76"), "{sizes:?}");
    assert_eq!(survivors(&workspace, 3), Vec::<i32>::new());
}

// ------------------------------------------------------------------------------------------------------ slice 6
//
// The input mode (`i`), the rerun (`r`) and the retry (`R`), through a real terminal: where the bytes go, what a rerun and a retry
// leave and start, and that every way out of all of it gives the terminal back and leaves no process of any task.

/// `live_workspace` with the three scripts as they come.
fn live(tag: &str, app: &str, core: &str, docs: &str) -> Option<Workspace> {
    live_workspace(tag, [app, core, docs])
}

/// What a task wrote into `.probe/<name>` (nothing when the file is not there).
fn probe(workspace: &Workspace, name: &str) -> String {
    std::fs::read_to_string(workspace.root.join(".probe").join(name)).unwrap_or_default()
}

/// A task that tells the test its pid.
const PID: &str = "echo $$ >> \"$INIT_CWD/.probe/pids\"";

/// A task that reads one line from its terminal and writes what it got to `.probe/<name>`.
fn reader(name: &str) -> String {
    format!(
        "{PID}; echo {name}: ready; IFS= read -r line; printf '%s' \"$line\" > \"$INIT_CWD/.probe/{name}-typed\"; echo \"{name}: got [$line]\"; sleep 300 & echo $! >> \"$INIT_CWD/.probe/pids\"; wait"
    )
}

/// Enter on the selected task opens its panel (side by side at 120 columns), `i` starts the input mode.
fn open_and_type_mode(ready: &str) -> Vec<Step> {
    vec![
        Step::wait("Running target build"),
        Step::send("\r").then_wait(ready),
        Step::send("i").then_wait("INTERACTIVE"),
    ]
}

#[test]
fn the_input_mode_types_into_the_task_shown_and_into_no_other_and_esc_leaves_it() {
    let Some(workspace) = live("i-types", &reader("app"), &reader("core"), &reader("docs")) else {
        return;
    };
    let mut steps = open_and_type_mode("app: ready");

    steps.extend([
        Step::send("hi").then_wait("hi"),
        Step::send("\r").then_wait("app: got [hi]"),
        Step::snapshot("typing"),
        Step::send("\\x1b").then_wait("f FOLLOW"),
        Step::snapshot("left"),
    ]);
    steps.extend(quit_steps());

    let Some(run) = run_driver(&wide(&workspace), &[VIS.to_owned(), "run".to_owned(), "build".to_owned()], steps)
    else {
        return;
    };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(probe(&workspace, "app-typed"), "hi");
    assert!(!workspace.root.join(".probe/core-typed").exists(), "nothing was typed into core");
    assert!(!workspace.root.join(".probe/docs-typed").exists(), "nothing was typed into docs");
    assert_eq!(survivors(&workspace, 4), Vec::<i32>::new());

    let typing = text(&run, "typing");

    assert!(
        typing.contains("Esc cancel | Enter send")
            && typing.contains("INTERACTIVE | keystrokes forwarded to task | Esc to exit")
    );
    assert!(!text(&run, "left").contains("INTERACTIVE"), "the mode is off after Esc");
}

#[test]
fn esc_leaves_the_mode_while_the_task_prints_all_the_time_and_is_not_glued_to_the_key_after_it() {
    let ticker = format!("{PID}; while :; do echo tick; sleep 0.01; done");
    let Some(workspace) = live("i-esc-busy", &ticker, "echo core: done", "echo docs: done") else { return };
    let mut steps = open_and_type_mode("tick");

    steps.extend([
        Step::send("\\x1b").then_wait("f FOLLOW"),
        // If the Esc had been waiting for the next byte, this `q` would be Alt-q and the dialog would not open.
        Step::send("q").then_wait("Exiting in"),
        Step::sleep(0.4),
        Step::send("q"),
    ]);

    let Some(run) = run_driver(&wide(&workspace), &[VIS.to_owned(), "run".to_owned(), "build".to_owned()], steps)
    else {
        return;
    };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(survivors(&workspace, 4), Vec::<i32>::new());
}

#[test]
fn ctrl_c_in_the_mode_is_a_byte_for_the_task_and_the_view_goes_on() {
    let interruptible =
        format!("{PID}; trap 'echo int >> \"$INIT_CWD/.probe/int\"' INT; echo ready; while :; do sleep 0.1; done");
    let Some(workspace) = live("i-ctrl-c", &interruptible, "echo core: done", "echo docs: done") else {
        return;
    };
    let mut steps = open_and_type_mode("ready");

    steps.extend([
        Step::send("\\x03"),
        Step::sleep(0.5),
        Step::snapshot("after"),
        Step::send("\\x1b").then_wait("f FOLLOW"),
    ]);
    steps.extend(quit_steps());

    let Some(run) = run_driver(&wide(&workspace), &[VIS.to_owned(), "run".to_owned(), "build".to_owned()], steps)
    else {
        return;
    };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    assert!(text(&run, "after").contains("INTERACTIVE"), "the view did not leave: {:?}", text(&run, "after"));
    assert!(probe(&workspace, "int").lines().count() >= 1, "the task was interrupted");
    assert_eq!(survivors(&workspace, 4), Vec::<i32>::new());
}

#[test]
fn what_the_terminal_answers_is_never_typed_into_the_task() {
    let Some(workspace) = live("i-replies", &reader("app"), "echo core: done", "echo docs: done") else {
        return;
    };
    let mut steps = open_and_type_mode("app: ready");

    steps.extend([
        Step::osc_reply(0),
        Step::send("z"),
        // A reply cut in two reads, with the line after it.
        Step::osc_reply(7),
        Step::send("y\r").then_wait("app: got ["),
        Step::send("\\x1b").then_wait("f FOLLOW"),
    ]);
    steps.extend(quit_steps());

    let Some(run) = run_driver(&wide(&workspace), &[VIS.to_owned(), "run".to_owned(), "build".to_owned()], steps)
    else {
        return;
    };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    // `y\r` is one write: the text `y` and `\r` are one input that is forwarded whole.
    assert_eq!(probe(&workspace, "app-typed"), "zy", "only what was typed reached the task");
    assert_eq!(survivors(&workspace, 4), Vec::<i32>::new());
}

#[test]
fn the_bytes_each_key_becomes_are_the_ones_the_task_reads() {
    // The task's terminal is raw and silent, and it writes down the 18 bytes it is handed.
    let raw = format!(
        "{PID}; stty raw -echo; echo ready; dd bs=1 count=18 2>/dev/null | od -An -tx1 | tr -d ' \\n' > \"$INIT_CWD/.probe/bytes\"; sleep 300 & echo $! >> \"$INIT_CWD/.probe/pids\"; wait"
    );
    let Some(workspace) = live("i-bytes", &raw, "echo core: done", "echo docs: done") else { return };
    let mut steps = open_and_type_mode("ready");

    // A key that is an escape sequence stands between the keys that are text, so that a view that stalls and reads two of them in one read
    // still sees the events it should (text is one event, a sequence ends it).
    for keys in [
        "\\x1b[A",   // Up
        "\\x1b[3~",  // Delete
        "\\x7f",     // Backspace
        "\\x03",     // Ctrl-C
        "\\x1b[15~", // F5: no byte
        "\\x1bj",    // Alt-j: the j
        "\\x1b[H",   // Home
        "\\x1c",     // Ctrl-\: dropped
        "\\x1b[A",   // Up again
        "\u{e9}",    // a character beyond ASCII
    ] {
        steps.push(Step::send(keys));
        steps.push(Step::sleep(0.15));
    }

    steps.push(Step::send("\\x1b").then_wait("f FOLLOW"));
    steps.extend(quit_steps());

    let Some(run) = run_driver(&wide(&workspace), &[VIS.to_owned(), "run".to_owned(), "build".to_owned()], steps)
    else {
        return;
    };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(
        probe(&workspace, "bytes"),
        // Up, Delete, DEL, ETX, j, Home, Up, the two bytes of the character.
        "1b5b411b5b337e7f036a1b5b481b5b41c3a9",
        "the bytes the task read"
    );
    assert_eq!(survivors(&workspace, 4), Vec::<i32>::new());
}

#[test]
fn every_way_out_with_the_mode_on_gives_the_terminal_back_and_stops_the_task() {
    for signal in ["TERM", "INT", "HUP"] {
        let Some(workspace) = live(&format!("i-signal-{signal}"), &reader("app"), &reader("core"), "echo docs: done")
        else {
            return;
        };
        let mut steps = open_and_type_mode("app: ready");

        steps.push(Step::send("secret"));
        steps.push(Step::signal(signal));

        let Some(run) = run_driver(&wide(&workspace), &[VIS.to_owned(), "run".to_owned(), "build".to_owned()], steps)
        else {
            return;
        };

        assert_restored(&run);
        assert_eq!(run.alt_left, 1, "{signal}");
        assert_eq!(survivors(&workspace, 4), Vec::<i32>::new(), "{signal}: no process of a task survives");
    }
}

#[test]
fn a_terminal_that_goes_away_with_the_mode_on_ends_the_view_and_the_tasks() {
    let Some(workspace) = live("i-closed", &reader("app"), &reader("core"), "echo docs: done") else {
        return;
    };
    let mut steps = open_and_type_mode("app: ready");

    steps.push(Step::send("secret"));
    steps.push(Step::close_master());

    let Some(run) = run_driver(&wide(&workspace), &[VIS.to_owned(), "run".to_owned(), "build".to_owned()], steps)
    else {
        return;
    };

    assert!(!run.timed_out);
    assert_eq!(survivors(&workspace, 6), Vec::<i32>::new(), "no process of a task survives a terminal that is gone");
}

#[test]
fn nothing_typed_in_the_mode_is_left_for_the_shell_after_the_view_ends() {
    let Some(workspace) = live("i-no-leak", &reader("app"), "echo core: done", "echo docs: done") else {
        return;
    };
    let mut steps = open_and_type_mode("app: ready");

    steps.extend([Step::send("typed ahead").then_wait("typed ahead"), Step::send("\\x1b").then_wait("f FOLLOW")]);
    steps.extend(quit_steps());

    // The shell that started the view reads what is left on the terminal for a second.
    let command = format!("{VIS} run build; IFS= read -r -t 1 -n 100 left; echo \"LEFT=[$left]\"");
    let Some(run) = run_driver(&wide(&workspace), &["bash".to_owned(), "-c".to_owned(), command], steps) else {
        return;
    };

    assert!(run.terminal.contains("LEFT=[]"), "input was left on the terminal: {:?}", run.terminal);
    assert_eq!(survivors(&workspace, 4), Vec::<i32>::new());
}

/// A task that fails on its first runs and passes on the third (`.probe/runs` counts them), and takes two seconds.
const FLAKY: &str = "echo $$ >> \"$INIT_CWD/.probe/pids\"; echo x >> \"$INIT_CWD/.probe/runs\"; \
    n=$(wc -l < \"$INIT_CWD/.probe/runs\" | tr -d ' '); sleep 2; echo \"docs: run $n\"; [ \"$n\" -ge 3 ] || exit 3";

#[test]
fn a_retry_runs_the_task_again_in_place_and_leaves_the_summary_and_the_logs_as_they_were() {
    let Some(workspace) = live("retry", "echo app: done", "echo core: done", FLAKY) else { return };
    let mut steps = vec![Step::wait("Completed"), Step::snapshot("failed")];

    // The first retry fails again, the second passes.
    for name in ["again", "passes"] {
        steps.push(Step::send("R").then_wait("Running target"));
        steps.push(Step::snapshot(&format!("{name}-running")));
        steps.push(Step::wait("Completed"));
        steps.push(Step::snapshot(name));
    }

    steps.push(Step::send("R"));
    steps.push(Step::sleep(0.3));
    steps.push(Step::snapshot("passed-r"));
    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
    assert!(text(&run, "failed").contains("R RETRY"));
    assert!(text(&run, "again-running").contains("✓ 2 ◷ 1 3 total"), "{}", text(&run, "again-running"));
    assert!(
        text(&run, "again").contains("R RETRY"),
        "it failed again, and the row is still selected: {}",
        text(&run, "again")
    );
    assert!(!text(&run, "passes").contains("R RETRY") && text(&run, "passes").contains("✓ 3 3 total"));
    assert!(text(&run, "passed-r").contains("✓ 3 3 total"), "R on a task that passed does nothing");
    assert_eq!(probe(&workspace, "runs").lines().count(), 3, "the task ran once, and once for each retry");

    // The run's own files are those of the run: the summary says docs failed, and so does its log, of the first run.
    let summary = summary_of(&workspace);

    assert_eq!(
        summary["stats"],
        serde_json::json!({ "cached": 0, "failed": 1, "skipped": 0, "succeeded": 2, "total": 3 }),
        "a retry does not write the summary"
    );

    let log: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(workspace.root.join(".vis/last-failures/docs%3Abuild.json")).unwrap(),
    )
    .unwrap();
    let output = log["terminalOutput"].as_str().unwrap();

    assert!(
        output.contains("docs: run 1") && !output.contains("docs: run 2"),
        "a retry does not write the logs: {output}"
    );
    assert_eq!(entries_in_cache(&workspace), 0, "a retry stores nothing in the cache");

    // The exit summary is printed once, with the task that passed in the end.
    let after = &run.terminal[run.terminal.rfind("\x1b[?1049l").unwrap()..];

    assert_eq!(after.matches("Successfully ran target build for 3 projects").count(), 1, "{after:?}");
    assert!(after.contains("docs: run 3"), "{after:?}");
    assert_eq!(survivors(&workspace, 4), Vec::<i32>::new());
}

/// A task that takes two seconds and counts its runs.
fn counted(name: &str) -> String {
    format!(
        "echo $$ >> \"$INIT_CWD/.probe/pids\"; echo x >> \"$INIT_CWD/.probe/runs-{name}\"; \
         n=$(wc -l < \"$INIT_CWD/.probe/runs-{name}\" | tr -d ' '); sleep 2; echo \"{name}: run $n\""
    )
}

#[test]
fn a_rerun_runs_every_task_again_rewrites_the_summary_and_prints_the_exit_summary_once_more() {
    let Some(workspace) = live("rerun", &counted("app"), &counted("core"), &counted("docs")) else {
        return;
    };
    let mut steps = vec![Step::wait("Completed")];

    steps.push(Step::send("r").then_wait("Running target"));
    steps.push(Step::snapshot("running"));
    steps.push(Step::wait("Completed"));
    steps.push(Step::snapshot("again"));
    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
    assert!(text(&run, "running").contains("Running target build for 3 projects..."), "{}", text(&run, "running"));
    assert!(text(&run, "again").contains("✓ 3 3 total"));

    for name in ["app", "core", "docs"] {
        assert_eq!(probe(&workspace, &format!("runs-{name}")).lines().count(), 2, "{name} ran twice");
    }

    let after = &run.terminal[run.terminal.rfind("\x1b[?1049l").unwrap()..];

    assert_eq!(
        after.matches("Successfully ran target build for 3 projects").count(),
        2,
        "once for each start: {after:?}"
    );
    assert_eq!(after.matches("app: run 2").count(), 2, "{after:?}");
    assert_eq!(summary_of(&workspace)["stats"]["total"], 3);
    assert_eq!(entries_in_cache(&workspace), 0, "a rerun stores nothing in the cache either");
    assert_eq!(survivors(&workspace, 4), Vec::<i32>::new());
}

#[test]
fn leaving_while_a_retry_or_a_rerun_goes_stops_its_task_and_ends_by_itself() {
    // The first run is quick, the next ones never end.
    let long_after_first = |name: &str, fail: bool| {
        format!(
            "echo $$ >> \"$INIT_CWD/.probe/pids\"; echo x >> \"$INIT_CWD/.probe/runs-{name}\"; \
             n=$(wc -l < \"$INIT_CWD/.probe/runs-{name}\" | tr -d ' '); \
             if [ \"$n\" = 1 ]; then {}; fi; sleep 300 & echo $! >> \"$INIT_CWD/.probe/pids\"; wait",
            if fail { "exit 3" } else { "echo first; exit 0" }
        )
    };

    for (key, tasks) in [
        ("R", [long_after_first("app", false), "echo core: done".to_owned(), "echo docs: done".to_owned()]),
        ("r", [long_after_first("app", false), long_after_first("core", false), long_after_first("docs", false)]),
    ] {
        // `R` needs a failed row: app fails on its first run.
        let tasks =
            if key == "R" { [long_after_first("app", true), tasks[1].clone(), tasks[2].clone()] } else { tasks };
        let Some(workspace) = live(&format!("leave-{key}"), &tasks[0], &tasks[1], &tasks[2]) else { return };
        let mut steps = vec![Step::wait("Completed"), Step::send(key).then_wait("Running target"), Step::sleep(0.5)];

        steps.extend(quit_steps());

        let Some(run) = view(&setup(&workspace), steps) else { return };

        assert_eq!(run.status, 1, "{key}: {:?}", run.terminal);
        assert_restored(&run);
        assert!(run.terminal.contains("[skipped]"), "{key}: the rows still going are skipped: {:?}", run.terminal);
        assert_eq!(survivors(&workspace, 5), Vec::<i32>::new(), "{key}: no process of a task survives");
    }
}

#[test]
fn a_signal_while_a_retry_or_a_rerun_goes_restores_the_terminal_and_stops_every_task() {
    let long_after_first = |name: &str| {
        format!(
            "echo $$ >> \"$INIT_CWD/.probe/pids\"; echo x >> \"$INIT_CWD/.probe/runs-{name}\"; \
             n=$(wc -l < \"$INIT_CWD/.probe/runs-{name}\" | tr -d ' '); \
             if [ \"$n\" = 1 ]; then exit {}; fi; sleep 300 & echo $! >> \"$INIT_CWD/.probe/pids\"; wait",
            if name == "app" { 3 } else { 0 }
        )
    };

    for (key, signal) in [("R", "TERM"), ("r", "INT"), ("r", "HUP")] {
        let tasks = ["app", "core", "docs"].map(long_after_first);
        let Some(workspace) = live(&format!("sig-{key}-{signal}"), &tasks[0], &tasks[1], &tasks[2]) else {
            return;
        };
        let steps = vec![
            Step::wait("Completed"),
            Step::send(key).then_wait("Running target"),
            Step::sleep(0.5),
            Step::signal(signal),
        ];
        let Some(run) = view(&setup(&workspace), steps) else { return };

        assert_restored(&run);
        assert_eq!(run.alt_left, 1, "{key} {signal}");
        assert_eq!(survivors(&workspace, 6), Vec::<i32>::new(), "{key} {signal}: no process of a task survives");
    }
}

#[test]
fn a_view_of_cache_hits_runs_the_tasks_again_when_asked_and_a_hit_is_a_hit_again() {
    let Some(workspace) = workspace("hits-rerun", true) else { return };
    let mut steps = vec![Step::wait("Completed"), Step::snapshot("hits"), Step::send("r")];

    steps.push(Step::sleep(1.0));
    steps.push(Step::wait("Completed"));
    steps.push(Step::snapshot("again"));
    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
    assert!(
        text(&run, "hits").contains("✓ 3 3 total") && text(&run, "again").contains("Local"),
        "{}",
        text(&run, "again")
    );

    let after = &run.terminal[run.terminal.rfind("\x1b[?1049l").unwrap()..];

    assert_eq!(after.matches("(3 read from cache)").count(), 2, "{after:?}");
    assert_eq!(summary_of(&workspace)["stats"]["cached"], 3);
}

#[test]
fn a_retry_that_prints_nothing_leaves_the_text_of_the_attempt_before_it() {
    // The first run prints a line and fails; the retry prints nothing and passes. The panel of the task keeps the first run's text.
    let quiet_retry = "echo $$ >> \"$INIT_CWD/.probe/pids\"; echo x >> \"$INIT_CWD/.probe/runs\"; \
        n=$(wc -l < \"$INIT_CWD/.probe/runs\" | tr -d ' '); \
        if [ \"$n\" = 1 ]; then echo docs: first attempt; exit 3; fi; sleep 2";
    let Some(workspace) = live("retry-quiet", "echo app: done", "echo core: done", quiet_retry) else { return };
    let mut steps = vec![Step::wait("Completed"), Step::send("\r").then_wait("docs: first attempt")];

    steps.push(Step::send("R").then_wait("Running target"));
    steps.push(Step::snapshot("running"));
    steps.push(Step::wait("Completed"));
    steps.push(Step::sleep(0.5));
    steps.push(Step::snapshot("passed"));
    steps.extend(quit_steps());

    let Some(run) = run_driver(&wide(&workspace), &[VIS.to_owned(), "run".to_owned(), "build".to_owned()], steps)
    else {
        return;
    };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
    assert!(text(&run, "running").contains("docs: first attempt"), "{}", text(&run, "running"));
    assert!(
        text(&run, "passed").contains("docs: first attempt") && text(&run, "passed").contains("✓ 3 3 total"),
        "{}",
        text(&run, "passed")
    );

    // The row has no duration and the exit summary says the task passed, with the text of the first attempt.
    let after = &run.terminal[run.terminal.rfind("\x1b[?1049l").unwrap()..];

    assert!(after.contains("Successfully ran target build for 3 projects"), "{after:?}");
    assert!(after.contains("docs: first attempt"), "{after:?}");
    assert_eq!(survivors(&workspace, 4), Vec::<i32>::new());
}

#[test]
fn a_view_of_more_hits_than_slots_runs_them_again_in_batches() {
    let Some(workspace) = cached_projects("hits-rerun-batches", 5) else { return };
    let mut steps = vec![Step::wait("Completed"), Step::send("r")];

    steps.push(Step::sleep(1.0));
    steps.push(Step::wait("Completed"));
    steps.push(Step::snapshot("again"));
    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
    assert!(
        text(&run, "again").contains("8 total") || text(&run, "again").contains("total"),
        "{}",
        text(&run, "again")
    );

    let after = &run.terminal[run.terminal.rfind("\x1b[?1049l").unwrap()..];

    assert_eq!(after.matches("(8 read from cache)").count(), 2, "every task hit again, in two batches: {after:?}");
}

// ------------------------------------------------------------------------------------------------ persistent targets

/// A workspace whose three projects have a `dev` script and a config that makes `dev` persistent in every one of them.
fn persistent_workspace(tag: &str, scripts: [&str; 3]) -> Option<Workspace> {
    let workspace = live_workspace(tag, ["true", "true", "true"])?;

    for (name, script) in ["app", "core", "docs"].into_iter().zip(scripts) {
        write(
            &workspace.root.join(format!("packages/{name}/package.json")),
            &format!(
                "{{ \"name\": \"{name}\", \"version\": \"1.0.0\", \"scripts\": {{ \"dev\": {} }} }}\n",
                serde_json::to_string(script).unwrap()
            ),
        );
    }

    write(
        &workspace.root.join("vis.config.mjs"),
        "export default { defaultBase: \"main\", tasks: { dev: { options: { persistent: true } } } };\n",
    );

    Some(workspace)
}

fn dev(setup: &Setup, steps: Vec<Step>) -> Option<Run> {
    run_driver(setup, &[VIS.to_owned(), "run".to_owned(), "dev".to_owned()], steps)
}

/// A server: its pid and its child's are written down, it says it listens, and it runs until it is stopped.
fn server(name: &str) -> String {
    format!(
        "echo $$ >> \"$INIT_CWD/.probe/pids\"; echo x >> \"$INIT_CWD/.probe/runs-{name}\"; echo {name}: listening; \
         sleep 300 & echo $! >> \"$INIT_CWD/.probe/pids\"; wait"
    )
}

fn servers() -> [String; 3] {
    [server("app"), server("core"), server("docs")]
}

/// How many pids the servers had written down when the test looked: what makes "no process survives" mean something (the list is
/// empty, and the check trivially true, for servers that never got as far as writing theirs).
fn written_pids(workspace: &Workspace) -> usize {
    std::fs::read_to_string(workspace.root.join(".probe/pids")).unwrap_or_default().lines().count()
}

/// A server that fails on its first start only (and runs on afterwards): what a failed start and a start again look like without a race.
fn failing_once(name: &str) -> String {
    format!(
        "echo $$ >> \"$INIT_CWD/.probe/pids\"; echo x >> \"$INIT_CWD/.probe/runs-{name}\"; \
         if [ \"$(wc -l < \"$INIT_CWD/.probe/runs-{name}\" | tr -d ' ')\" = 1 ]; then echo {name}: boom; exit 3; fi; \
         echo {name}: listening; sleep 300 & echo $! >> \"$INIT_CWD/.probe/pids\"; wait"
    )
}

#[test]
fn servers_run_as_services_and_q_q_stops_every_one_and_nothing_is_left() {
    let scripts = servers();
    let Some(workspace) = persistent_workspace("p-quit", [&scripts[0], &scripts[1], &scripts[2]]) else { return };
    let mut steps = vec![Step::wait("app:dev"), Step::wait("running"), Step::sleep(1.0), Step::snapshot("up")];

    steps.extend(quit_steps());

    let Some(run) = dev(&setup(&workspace), steps) else { return };
    let up = run.snapshots["up"]["screen"].as_str().unwrap();

    // A service that is up: a dot where a task spins, `running` where its time is, the counts of work in flight.
    assert!(up.contains("\u{25cf}   app:dev") && up.contains("running"), "{up}");
    assert!(up.contains("Running target dev for 3 projects"), "{up}");
    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);

    let after = &run.terminal[run.terminal.rfind("\x1b[?1049l").unwrap()..];

    assert_eq!(after.matches("[stopped]").count(), 3, "{after:?}");
    assert!(
        after.contains("Successfully ran target dev for 3 projects") && after.contains("0 tasks completed"),
        "{after:?}"
    );
    assert_eq!(written_pids(&workspace), 6, "every server and its child had started");
    assert_eq!(survivors(&workspace, 6), Vec::<i32>::new(), "no server, and nothing a server started, survives");

    // Nothing is looked up or stored for a server, and the run's summary is the empty one Node writes before they start.
    assert_eq!(entries_in_cache(&workspace), 0);
    assert_eq!(summary_of(&workspace)["stats"]["total"], 0);
}

#[test]
fn a_server_that_ignores_sigterm_is_killed_and_the_view_still_ends() {
    let stubborn =
        "trap '' TERM; echo $$ >> \"$INIT_CWD/.probe/pids\"; echo core: listening; while :; do sleep 1; done";
    let scripts = servers();
    let Some(workspace) = persistent_workspace("p-stubborn", [&scripts[0], stubborn, &scripts[2]]) else { return };
    let mut steps = vec![Step::wait("running"), Step::sleep(1.0)];

    steps.extend(quit_steps());

    let Some(run) = dev(&setup(&workspace), steps) else { return };

    assert!(!run.timed_out);
    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(written_pids(&workspace), 5, "every server had started, the one that ignores SIGTERM too");
    assert_eq!(survivors(&workspace, 12), Vec::<i32>::new(), "SIGKILL ended what SIGTERM did not");
}

#[test]
fn a_child_a_server_leaves_behind_when_it_stops_is_stopped_too() {
    // The leader leaves at the first signal; its child ignores it and holds no terminal of its own any more.
    let leaving = "trap 'exit 0' TERM; echo $$ >> \"$INIT_CWD/.probe/pids\"; echo core: listening; \
                   (trap '' TERM HUP; exec sleep 300 >/dev/null 2>&1 </dev/null) & echo $! >> \"$INIT_CWD/.probe/pids\"; wait";
    let scripts = servers();
    let Some(workspace) = persistent_workspace("p-forked", [&scripts[0], leaving, &scripts[2]]) else { return };
    let mut steps = vec![Step::wait("running"), Step::sleep(1.0)];

    steps.extend(quit_steps());

    let Some(run) = dev(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(written_pids(&workspace), 6, "every server and the child that outlives its leader had started");
    assert_eq!(survivors(&workspace, 10), Vec::<i32>::new(), "the group is swept, not only its leader");
}

#[test]
fn every_way_out_of_a_run_of_servers_gives_the_terminal_back_and_leaves_no_process() {
    for (name, expected) in [("INT", 1), ("TERM", 1), ("HUP", -1)] {
        let scripts = servers();
        let Some(workspace) =
            persistent_workspace(&format!("p-signal-{name}"), [&scripts[0], &scripts[1], &scripts[2]])
        else {
            return;
        };
        let steps = vec![Step::wait("running"), Step::sleep(0.5), Step::signal(name)];
        let Some(run) = dev(&setup(&workspace), steps) else { return };

        assert!(!run.timed_out, "{name}");
        assert_eq!(run.status, expected, "{name}: {:?}", run.terminal);
        assert_restored(&run);
        assert_eq!(survivors(&workspace, 8), Vec::<i32>::new(), "{name}: no server survives");
    }

    // Ctrl-C typed as a key, a terminal that goes away, and the countdown of `tui.autoExit` (which only runs once every server is over).
    let scripts = servers();
    let Some(workspace) = persistent_workspace("p-ctrl-c", [&scripts[0], &scripts[1], &scripts[2]]) else { return };
    let Some(run) = dev(&setup(&workspace), vec![Step::wait("running"), Step::sleep(0.5), Step::send("\\x03")]) else {
        return;
    };

    assert_eq!(run.status, 0, "Ctrl-C as a key keeps its status: {:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(survivors(&workspace, 8), Vec::<i32>::new());

    let Some(workspace) = persistent_workspace("p-gone", [&scripts[0], &scripts[1], &scripts[2]]) else { return };
    let Some(run) = dev(&setup(&workspace), vec![Step::wait("running"), Step::sleep(0.5), Step::close_master()]) else {
        return;
    };

    assert!(!run.timed_out);
    assert_eq!(survivors(&workspace, 8), Vec::<i32>::new(), "no server survives a terminal that is gone");
}

#[test]
fn a_server_that_fails_stops_the_others_and_the_run_is_over_and_can_start_again() {
    // `docs` fails at once on its first start, maybe before the others have a process: they are stopped when they have one.
    let scripts = servers();
    let crashing = failing_once("docs");
    let Some(workspace) = persistent_workspace("p-crash", [&scripts[0], &scripts[1], &crashing]) else { return };
    let mut steps = vec![Step::wait("Completed"), Step::snapshot("over")];

    // `r` starts every server again, and this time `docs` stays up: the run is going again and nothing is failed.
    steps.extend([Step::send("r").then_wait("Running target dev"), Step::sleep(1.0), Step::snapshot("again")]);
    steps.extend(quit_steps());

    let Some(run) = dev(&setup(&workspace), steps) else { return };
    let over = run.snapshots["over"]["screen"].as_str().unwrap();
    let again = run.snapshots["again"]["screen"].as_str().unwrap();

    // The servers that were stopped have a tick (a signal is not a failure), the one that failed a cross, and `R` is offered.
    assert!(over.contains("\u{2716}   docs:dev") && over.contains("\u{2713}   app:dev"), "{over}");
    assert!(over.contains("R RETRY") && over.contains("r RERUN"), "{over}");
    assert!(again.contains("\u{25cf}   docs:dev") && !again.contains("\u{2716}"), "{again}");
    assert_eq!(probe(&workspace, "runs-docs").lines().count(), 2, "{:?}", probe(&workspace, "runs-docs"));
    assert_eq!(run.status, 0, "nothing is failed when the view closes: {:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(survivors(&workspace, 6), Vec::<i32>::new());
}

#[test]
fn a_server_that_is_failed_when_the_view_closes_gives_status_1() {
    let scripts = servers();
    let crashing = "echo $$ >> \"$INIT_CWD/.probe/pids\"; echo docs: boom; exit 3";
    let Some(workspace) = persistent_workspace("p-failed", [&scripts[0], &scripts[1], crashing]) else { return };
    let mut steps = vec![Step::wait("Completed")];

    steps.extend(quit_steps());

    let Some(run) = dev(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(survivors(&workspace, 6), Vec::<i32>::new());
}

#[test]
fn leaving_right_after_r_stops_the_servers_it_started_and_starts_none_after_the_view() {
    let scripts = servers();
    let crashing = failing_once("docs");
    let Some(workspace) = persistent_workspace("p-r-leave", [&scripts[0], &scripts[1], &crashing]) else { return };
    let steps = vec![Step::wait("Completed"), Step::send("r").then_wait("Running target dev"), Step::send("\\x03")];
    let Some(run) = dev(&setup(&workspace), steps) else { return };

    assert!(!run.timed_out);
    assert_eq!(run.status, 0, "Ctrl-C as a key: {:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(survivors(&workspace, 8), Vec::<i32>::new(), "what the rerun started is stopped");
}

#[test]
fn the_countdown_of_auto_exit_runs_only_once_every_server_is_over() {
    let quick = "echo $$ >> \"$INIT_CWD/.probe/pids\"; echo up; sleep 2";
    let Some(workspace) = persistent_workspace("p-auto-exit", [quick, quick, quick]) else { return };

    write(
        &workspace.root.join("vis.config.mjs"),
        "export default { defaultBase: \"main\", tui: { autoExit: 2 }, tasks: { dev: { options: { persistent: true } } } };\n",
    );

    let steps =
        vec![Step::wait("running"), Step::snapshot("going"), Step::wait("Exiting in 2"), Step::wait("Exiting in 1")];
    let Some(run) = dev(&setup(&workspace), steps) else { return };

    assert!(!run.snapshots["going"]["screen"].as_str().unwrap().contains("Exiting in"), "no countdown while they go");
    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(survivors(&workspace, 6), Vec::<i32>::new());
}

#[test]
fn r_and_the_retry_are_no_key_while_a_server_goes_and_the_retry_of_a_failed_server_starts_nothing() {
    let scripts = servers();
    let crashing =
        "echo $$ >> \"$INIT_CWD/.probe/pids\"; echo x >> \"$INIT_CWD/.probe/runs-docs\"; echo docs: boom; exit 3";
    let Some(workspace) = persistent_workspace("p-retry", [&scripts[0], &scripts[1], crashing]) else { return };
    let mut steps = vec![Step::wait("Completed"), Step::send("R"), Step::sleep(0.5), Step::snapshot("retried")];

    steps.extend(quit_steps());

    let Some(run) = dev(&setup(&workspace), steps) else { return };
    let retried = run.snapshots["retried"]["screen"].as_str().unwrap();

    // Node's retry looks the task up in two lists a long-lived task is in neither of: the row runs, with no process, and the run is
    // marked done again at once.
    assert!(retried.contains("Completed target dev") && retried.contains("\u{25cf}   docs:dev"), "{retried}");
    assert_eq!(probe(&workspace, "runs-docs").lines().count(), 1, "nothing was started");
    assert_eq!(run.status, 0, "nothing is failed any more: {:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(survivors(&workspace, 6), Vec::<i32>::new());
}

#[test]
fn a_long_lived_target_is_handed_over_when_it_is_not_exactly_persistent_true() {
    for (label, config) in [
        ("a preset", "export default { defaultBase: \"main\", tasks: { dev: { preset: \"server\" } } };\n"),
        (
            "another option beside it",
            "export default { defaultBase: \"main\", tasks: { dev: { options: { persistent: true, interactive: false } } } };\n",
        ),
        (
            "a service",
            "export default { defaultBase: \"main\", tasks: { dev: { options: { persistent: true, service: { port: 1 } } } } };\n",
        ),
        (
            "a dependency",
            "export default { defaultBase: \"main\", tasks: { dev: { options: { persistent: true }, dependsOn: [\"^build\"] } } };\n",
        ),
    ] {
        let scripts = servers();
        let Some(workspace) = persistent_workspace("p-declined", [&scripts[0], &scripts[1], &scripts[2]]) else { return };

        write(&workspace.root.join("vis.config.mjs"), config);

        let before = effects(&workspace);
        let Some(run) = dev(&setup(&workspace), vec![Step::sleep(0.3)]) else { return };

        assert_handed_over(label, &workspace, &before, &run, CONFIG_NOT_INERT);
    }
}

#[test]
fn a_task_that_waits_for_a_long_lived_one_is_handed_over_before_anything_is_written() {
    // `build` waits for `dev`, which the config marks persistent: Node starts such a task apart from the graph, so the run is its.
    let scripts = servers();
    let Some(workspace) = persistent_workspace("p-waits", [&scripts[0], &scripts[1], &scripts[2]]) else { return };

    for name in ["app", "core", "docs"] {
        write(
            &workspace.root.join(format!("packages/{name}/package.json")),
            &format!(
                "{{ \"name\": \"{name}\", \"version\": \"1.0.0\", \"scripts\": {{ \"dev\": \"sleep 300\", \"build\": \"true\" }} }}\n"
            ),
        );
    }

    write(
        &workspace.root.join("vis.config.mjs"),
        "export default { defaultBase: \"main\", tasks: { dev: { options: { persistent: true } }, build: { dependsOn: [\"dev\"] } } };\n",
    );

    let before = effects(&workspace);
    let Some(run) = view(&setup(&workspace), vec![Step::sleep(0.3)]) else { return };

    assert_handed_over("a task that waits for a long-lived one", &workspace, &before, &run, TERMINAL_DEPENDENCIES);
}

#[test]
fn a_service_with_a_task_that_depends_on_it_is_handed_over_before_anything_is_written() {
    // The service dock is drawn only for a service some task depends on; the native `run` reads neither a `project.json` nor a
    // `dependsOn`, so such a run is Node's with nothing written (slice 7, part 3: the dock is captured, not drawn natively).
    let scripts = servers();
    let Some(workspace) = persistent_workspace("p-service", [&scripts[0], &scripts[1], &scripts[2]]) else { return };

    write(
        &workspace.root.join("packages/app/project.json"),
        "{ \"name\": \"app\", \"targets\": { \"db\": { \"command\": \"sleep 300\", \"preset\": \"server\", \"options\": { \"service\": { \"port\": 47311 } } }, \"build\": { \"dependsOn\": [\"db\"] } } }\n",
    );
    write(&workspace.root.join("vis.config.mjs"), "export default { defaultBase: \"main\" };\n");

    let before = effects(&workspace);
    let Some(run) = view(&setup(&workspace), vec![Step::sleep(0.3)]) else { return };

    assert_eq!(run.status, DECLINED, "{:?}", run.terminal);
    assert_eq!(run.terminal, "", "nothing is written before the hand-over");
    assert_eq!(effects(&workspace), before, "no file is written or changed");
}

#[test]
fn a_child_left_behind_by_a_server_that_ended_long_before_is_stopped_when_the_view_is_left() {
    // The leader is done after a second (a tick, its group is gone from the runner's list); its child ignores TERM and HUP, and has
    // nothing to do with the terminal any more.
    let leaker = "echo $$ >> \"$INIT_CWD/.probe/pids\"; echo app: listening; \
                  (trap '' TERM HUP; exec sleep 300 >/dev/null 2>&1 </dev/null) & echo $! >> \"$INIT_CWD/.probe/pids\"; sleep 1";
    let scripts = servers();
    let Some(workspace) = persistent_workspace("p-leaker", [leaker, &scripts[1], &scripts[2]]) else { return };
    let mut steps = vec![Step::wait("running"), Step::sleep(2.5), Step::snapshot("leader gone")];

    steps.extend(quit_steps());

    let Some(run) = dev(&setup(&workspace), steps) else { return };

    assert!(run.snapshots["leader gone"]["screen"].as_str().unwrap().contains("\u{2713}   app:dev"));
    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(written_pids(&workspace), 6);
    assert_eq!(survivors(&workspace, 10), Vec::<i32>::new(), "the child of a server that ended is swept too");
}

// ---------------------------------------------------------------------------------------------------------------------
// The step after a terminal run (slice 8): what Node prints after a command, started by the binary as the Node CLI's
// internal entry once the view is closed and the summary printed (`src/run/post_command.rs`). The entry here is a stub
// that records how it was started and then does what its mode says; the real one is held to Node's by `__tests__/`.

/// What the stub entry does after it has written its line to the log: print a notice, fail, or never end (with or without
/// minding SIGTERM).
const STUB: &str = r#"
const fs = require("node:fs");
if (process.argv[2] === "__render-failure") {
    let input = "";
    process.stdin.setEncoding("utf8");
    process.stdin.on("data", (chunk) => { input += chunk; });
    process.stdin.on("end", () => {
        fs.appendFileSync(process.env.STUB_LOG, JSON.stringify({ args: process.argv.slice(2), pid: process.pid, input }) + "\n");
        const mode = process.env.STUB_RENDER ?? "block";
        const block = "BLOCK-OF-THE-FAILURE\n" + Array.from({ length: 40 }, (_, n) => `block line ${n}\n`).join("") + "--------\n";
        if (mode === "block") process.stdout.write(block + input);
        if (mode === "slow") setTimeout(() => process.stdout.write(block + input), 1500);
        if (mode === "same") process.stdout.write(input);
        if (mode === "cut") process.stdout.write(block + input.slice(0, 10));
        if (mode === "fail") process.exit(3);
        if (mode === "hang") { setInterval(() => {}, 1000); process.on("SIGTERM", () => {}); }
        if (mode === "block" || mode === "same" || mode === "cut") process.exit(0);
    });
    return;
}
const line = JSON.stringify({
    args: process.argv.slice(2),
    cwd: process.cwd(),
    pid: process.pid,
    stderrIsTerminal: Boolean(process.stderr.isTTY),
    stdinIsTerminal: Boolean(process.stdin.isTTY),
    path: process.env.PATH !== undefined,
});
fs.appendFileSync(process.env.STUB_LOG, line + "\n");
const mode = process.env.STUB_MODE ?? "print";
if (mode === "print") process.stderr.write("STUB-NOTICE\n");
if (mode === "fail") { process.stderr.write("STUB-FAILED\n"); process.exit(3); }
if (mode === "hang" || mode === "deaf") {
    if (mode === "deaf") process.on("SIGTERM", () => {});
    process.stderr.write("STUB-HANGING\n");
    setInterval(() => {}, 1000);
}
"#;

/// A run of the cached fixture whose terminal end starts the stub entry in `mode` when the binary hands the step to Node
/// (see [`force_entry`]).
fn with_stub(workspace: &Workspace, mode: &str) -> Setup {
    let entry = workspace.base.join("stub-entry.js");

    write(&entry, STUB);

    let mut setup = setup(workspace);

    setup.env.extend([
        ("VIS_FALLBACK_ENTRY".to_owned(), entry.to_string_lossy().into_owned()),
        ("STUB_LOG".to_owned(), stub_log(workspace).to_string_lossy().into_owned()),
        ("STUB_MODE".to_owned(), mode.to_owned()),
    ]);

    setup
}

/// State files that the binary does not reproduce (a sponsor file and an upgrade cache that are not what Node writes): the
/// binary hands the whole step to Node's entry, whatever the run's status.
fn force_entry(workspace: &Workspace) {
    let state = workspace.home.join(".vis/state");

    write(&state.join("sponsor.json"), "null");
    write(&state.join("upgrade-check.json"), "not json");
}

fn stub_log(workspace: &Workspace) -> PathBuf {
    workspace.base.join("stub.log")
}

/// What the stub wrote down, one object per start.
fn stub_starts(workspace: &Workspace) -> Vec<serde_json::Value> {
    std::fs::read_to_string(stub_log(workspace))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// The state files of a person who was shown every notice a moment ago, with `lastGlobal` etc. at `shown`
/// (milliseconds since the epoch) and the upgrade cache naming the version in use.
fn write_state(workspace: &Workspace, shown: u64) {
    let state = workspace.home.join(".vis/state");

    write(&state.join("tips.json"), &format!("{{\"lastGlobal\":{shown},\"perTip\":{{}}}}"));
    write(&state.join("sponsor.json"), &format!("{{\"lastShown\":{shown}}}"));
    write(&state.join("mcp-promote.json"), &format!("{{\"lastShown\":{shown}}}"));
    write(
        &state.join("upgrade-check.json"),
        &format!("{{\"lastNoticeAt\":{shown},\"lastQueryAt\":{shown},\"latestVersion\":\"0.0.0-test\"}}"),
    );
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64
}

#[test]
fn the_entry_is_started_once_the_view_is_closed_and_the_summary_printed_with_the_status_of_the_run() {
    let Some(workspace) = workspace("post-ok", true) else { return };
    let mut steps = vec![Step::wait("Completed")];

    steps.extend(quit_steps());

    force_entry(&workspace);

    let Some(run) = view(&with_stub(&workspace, "print"), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);

    let starts = stub_starts(&workspace);

    assert_eq!(starts.len(), 1, "{starts:?}");
    assert_eq!(starts[0]["args"], serde_json::json!(["__post-command", "0", "run", "build"]));
    assert_eq!(starts[0]["stderrIsTerminal"], true, "the notices are for the terminal");
    assert_eq!(starts[0]["stdinIsTerminal"], false, "the entry reads nothing");
    assert_eq!(
        std::fs::canonicalize(starts[0]["cwd"].as_str().unwrap()).unwrap(),
        std::fs::canonicalize(&workspace.root).unwrap()
    );

    // Last: after the screen is left, the cursor shown and the exit summary printed.
    let left = run.terminal.rfind("\x1b[?1049l").unwrap();
    let summary = run.terminal.find("Successfully ran").unwrap();
    let notice = run.terminal.find("STUB-NOTICE").expect("the notice is on the terminal");

    assert!(left < summary && summary < notice, "{:?}", run.terminal);
    assert!(run.terminal.trim_end().ends_with("STUB-NOTICE"), "nothing follows the notice: {:?}", run.terminal);
}

#[test]
fn a_run_that_fails_hands_the_entry_its_status_and_keeps_it_whatever_the_entry_does() {
    for mode in ["print", "fail", "hang"] {
        let Some(workspace) =
            live_workspace(&format!("post-failed-{mode}"), ["exit 3", "echo core: ok", "echo docs: ok"])
        else {
            return;
        };
        let began = std::time::Instant::now();
        let steps = vec![
            Step::wait("Running target build"),
            Step::wait("docs"),
            Step::sleep(1.0),
            Step::send("q"),
            Step::sleep(0.4),
            Step::send("q"),
        ];
        force_entry(&workspace);

        let Some(run) = view(&with_stub(&workspace, mode), steps) else { return };

        assert_eq!(run.status, 1, "{mode}: the status is the run's: {:?}", run.terminal);
        assert_restored(&run);

        let starts = stub_starts(&workspace);

        assert_eq!(starts.len(), 1, "{mode}: {starts:?}");
        assert_eq!(starts[0]["args"], serde_json::json!(["__post-command", "1", "run", "build"]), "{mode}");

        if mode == "hang" {
            let pid = starts[0]["pid"].as_i64().unwrap() as i32;

            assert!(began.elapsed() < std::time::Duration::from_secs(30));
            assert!(run.terminal.contains("STUB-HANGING"));
            assert!(!process_alive(pid), "the entry was stopped at its limit and reaped");
        }
    }
}

#[test]
fn a_run_with_no_entry_to_start_ends_as_it_did_before() {
    let Some(workspace) = workspace("post-noentry", true) else { return };
    force_entry(&workspace);

    let mut setup = with_stub(&workspace, "print");

    setup.env.retain(|(key, _)| key != "VIS_FALLBACK_ENTRY");

    let mut steps = vec![Step::wait("Completed")];

    steps.extend(quit_steps());

    let Some(run) = view(&setup, steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
    assert!(run.terminal.contains("Successfully ran"));
}

#[test]
fn nothing_is_started_when_every_notice_is_ruled_out_by_the_state_files_the_environment_or_the_status() {
    // Shown a moment ago: Node prints nothing after a run that succeeded or failed, so the binary starts nothing.
    for (label, ending) in [("succeeded", "echo app: ok"), ("failed", "exit 3")] {
        let Some(workspace) =
            live_workspace(&format!("post-quiet-{label}"), [ending, "echo core: ok", "echo docs: ok"])
        else {
            return;
        };

        write_state(&workspace, now_ms());

        let steps = vec![
            Step::wait("Running target build"),
            Step::wait("docs"),
            Step::sleep(1.0),
            Step::send("q"),
            Step::sleep(0.4),
            Step::send("q"),
        ];
        let Some(run) = view(&with_stub(&workspace, "print"), steps) else { return };

        assert_eq!(run.status, i32::from(label == "failed"), "{label}: {:?}", run.terminal);
        assert!(stub_starts(&workspace).is_empty(), "{label}: {:?}", stub_starts(&workspace));
        assert!(!run.terminal.contains("STUB"), "{label}");
    }

    // A failed run needs no tip, sponsor line or promo: only the upgrade notice can still be due, and a person who
    // switched the check off has none.
    let Some(workspace) = live_workspace("post-quiet-env", ["exit 3", "echo core: ok", "echo docs: ok"]) else {
        return;
    };
    let mut setup = with_stub(&workspace, "print");

    setup.env.push(("VIS_NO_UPDATE_CHECK".to_owned(), "1".to_owned()));

    let steps = vec![
        Step::wait("Running target build"),
        Step::wait("docs"),
        Step::sleep(1.0),
        Step::send("q"),
        Step::sleep(0.4),
        Step::send("q"),
    ];
    let Some(run) = view(&setup, steps) else { return };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert!(stub_starts(&workspace).is_empty(), "{:?}", stub_starts(&workspace));

    // The same state a day and a half on: the upgrade check is due again. The binary refreshes the cache itself, in a process
    // it does not wait for, and starts no Node for it; the registry here is a closed port, so the refresh records its failure.
    let Some(workspace) = live_workspace("post-quiet-day", ["exit 3", "echo core: ok", "echo docs: ok"]) else {
        return;
    };

    write_state(&workspace, now_ms() - 36 * 3_600_000);

    let steps = vec![
        Step::wait("Running target build"),
        Step::wait("docs"),
        Step::sleep(1.0),
        Step::send("q"),
        Step::sleep(0.4),
        Step::send("q"),
    ];
    let Some(run) = view(&with_stub(&workspace, "print"), steps) else { return };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert!(stub_starts(&workspace).is_empty(), "{:?}", stub_starts(&workspace));

    let cache = workspace.home.join(".vis/state/upgrade-check.json");
    let refreshed = (0..200).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(50));

        std::fs::read_to_string(&cache).is_ok_and(|text| {
            text.contains("\"latestVersion\":\"0.0.0-test\"")
                && !text.contains(&format!("\"lastQueryAt\":{}", now_ms() - 36 * 3_600_000))
                && {
                    let queried: serde_json::Value = serde_json::from_str(&text).unwrap();

                    now_ms() - queried["lastQueryAt"].as_u64().unwrap() < 600_000
                }
        })
    });

    assert!(refreshed, "the refresh noted the query in the cache: {:?}", std::fs::read_to_string(&cache));
}

#[test]
fn a_run_ended_by_a_signal_starts_no_entry() {
    for name in ["INT", "TERM"] {
        let Some(workspace) = live_workspace(&format!("post-signalled-{name}"), [LONG, LONG, LONG]) else { return };
        let steps = vec![Step::wait("Running target build"), Step::sleep(1.0), Step::signal(name)];
        let Some(run) = view(&with_stub(&workspace, "print"), steps) else { return };

        assert_eq!(run.status, 1, "{name}: {:?}", run.terminal);
        assert_restored(&run);
        assert!(stub_starts(&workspace).is_empty(), "{name}");
        assert_eq!(survivors(&workspace, 4), Vec::<i32>::new(), "{name}: a task process survived");
    }
}

#[test]
fn a_signal_while_the_entry_runs_stops_it_and_ends_the_process_by_that_signal_with_nothing_left_behind() {
    // The entry never ends; SIGINT, SIGTERM, SIGHUP and SIGQUIT go to the binary alone (the driver signals the child's pid), so
    // the entry could only be stopped by the binary.
    for (name, expected) in [("INT", -2), ("TERM", -15), ("HUP", -1), ("QUIT", -3)] {
        let Some(workspace) = workspace(&format!("post-signal-{name}"), true) else { return };
        let mut steps = vec![Step::wait("Completed")];

        steps.extend(quit_steps());
        steps.extend([Step::wait_raw("STUB-HANGING"), Step::sleep(0.3), Step::signal(name)]);

        force_entry(&workspace);

        let Some(run) = view(&with_stub(&workspace, "deaf"), steps) else { return };

        assert_eq!(run.status, expected, "{name}: ends as an interrupted command does: {:?}", run.terminal);
        assert_restored(&run);

        let starts = stub_starts(&workspace);

        assert_eq!(starts.len(), 1, "{name}");

        let pid = starts[0]["pid"].as_i64().unwrap() as i32;

        for _ in 0..40 {
            if !process_alive(pid) {
                break;
            }

            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        assert!(!process_alive(pid), "{name}: the entry, which ignores SIGTERM, was killed and reaped");
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The block Node's panel puts in front of a failed task's output (slice 8, `live/failure_block.rs`): made by Node's own function
// in the CLI's internal entry, never waited for. The stub entry above answers `__render-failure` as its mode (`STUB_RENDER`) says.

/// A task that fails with a JavaScript error: a header and frames.
const FAILS_WITH_STACK: &str =
    "echo docs: rendering; printf 'TypeError: boom\\n    at render (packages/docs/render.js:3:9)\\n' >&2; exit 1";

fn render_starts(workspace: &Workspace) -> Vec<serde_json::Value> {
    stub_starts(workspace).into_iter().filter(|start| start["args"][0] == "__render-failure").collect()
}

/// `render` is how the stub answers; the notices step stays quiet.
fn rendering(workspace: &Workspace, render: &str) -> Setup {
    let mut setup = with_stub(workspace, "quiet");

    setup.env.push(("STUB_RENDER".to_owned(), render.to_owned()));

    setup
}

fn failing(tag: &str) -> Option<Workspace> {
    live_workspace(tag, [FAILS_WITH_STACK, "echo core: ok", "echo docs: ok"])
}

/// Opens the panel of the failed task (the selection is on it) and waits for the text.
fn open_panel(then_wait: &str) -> Vec<Step> {
    vec![Step::wait("Completed"), Step::send("\\r").then_wait(then_wait)]
}

#[test]
fn the_panel_of_a_failed_task_shows_the_block_made_by_node_and_the_exit_summary_the_raw_output() {
    let Some(workspace) = failing("block") else { return };
    let mut steps = open_panel("BLOCK-OF-THE-FAILURE");

    steps.push(Step::snapshot("panel"));
    steps.extend(quit_steps());

    let Some(run) = view(&rendering(&workspace, "block"), steps) else { return };
    let screen = run.snapshots["panel"]["screen"].as_str().unwrap();

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    // The block (forty rows in front of the output) from its first row.
    assert!(screen.contains("BLOCK-OF-THE-FAILURE") && screen.contains("block line 0"), "{screen}");

    // One start, for the task the panel shows, with the text of that task as its input.
    let starts = render_starts(&workspace);

    assert_eq!(starts.len(), 1, "{starts:?}");
    assert!(starts[0]["input"].as_str().unwrap().contains("TypeError: boom"), "{starts:?}");

    // The summary after the view prints the output, not the block.
    let left = run.terminal.rfind("\x1b[?1049l").unwrap();

    assert!(!run.terminal[left..].contains("BLOCK-OF-THE-FAILURE"), "{:?}", &run.terminal[left..]);
    assert!(run.terminal[left..].contains("TypeError: boom"));
}

#[test]
fn a_block_that_comes_after_the_panel_is_open_replaces_the_output_without_a_key_and_the_panel_starts_at_its_top() {
    let Some(workspace) = failing("block-late") else { return };
    let mut steps = open_panel("TypeError: boom");

    steps.extend([Step::snapshot("raw"), Step::wait("BLOCK-OF-THE-FAILURE"), Step::snapshot("block")]);
    steps.extend(quit_steps());

    let Some(run) = view(&rendering(&workspace, "slow"), steps) else { return };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    assert!(!run.snapshots["raw"]["screen"].as_str().unwrap().contains("BLOCK-OF-THE-FAILURE"));
    assert!(run.snapshots["block"]["screen"].as_str().unwrap().contains("BLOCK-OF-THE-FAILURE"));
}

#[test]
fn a_block_that_comes_late_makes_the_panel_overflow_and_it_is_shown_from_its_top_as_a_panel_opened_on_it_would_be() {
    // The output fits the panel, so the panel follows it; the block (forty rows) comes 1.5 s later and the panel shows it from its
    // first row, not from the bottom of the new text.
    let script = "echo docs: one; echo docs: two; printf 'TypeError: boom\\n    at render (a.js:1:1)\\n' >&2; exit 1";
    let Some(workspace) = live_workspace("block-top", [script, "echo core: ok", "echo docs: ok"]) else { return };
    let mut steps = open_panel("TypeError: boom");

    steps.extend([Step::wait("BLOCK-OF-THE-FAILURE"), Step::sleep(0.3), Step::snapshot("block")]);
    steps.extend(quit_steps());

    let Some(run) = view(&rendering(&workspace, "slow"), steps) else { return };
    let screen = run.snapshots["block"]["screen"].as_str().unwrap();

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    assert!(screen.contains("BLOCK-OF-THE-FAILURE") && screen.contains("block line 0"), "{screen}");
}

#[test]
fn a_panel_that_was_open_when_the_task_failed_takes_the_block_in_place_and_is_not_moved_to_its_top() {
    // Node swaps the content of the scroll view that is mounted, and the scroll view's own rule decides where the window goes. A panel
    // opened after the failure opens on the block, at its top (the tests above).
    // The task prints nothing until the test has the panel open on it (a gate file), so that the panel is mounted before the output that
    // overflows it and follows it to the bottom: a panel opened on output that already overflows is drawn at its top, and which of
    // the two a run gets would be decided by how soon the key is read.
    let script = "echo $$ >> \"$INIT_CWD/.probe/pids\"; n=0; while [ ! -e \"$INIT_CWD/.probe/open\" ] && [ $n -lt 1500 ]; do sleep 0.02; n=$((n+1)); done; i=1; while [ $i -le 30 ]; do echo docs: line $i; i=$((i+1)); done; sleep 1.2; printf 'TypeError: boom\\n    at render (a.js:1:1)\\n' >&2; exit 1";
    let Some(workspace) = live_workspace("block-watched", [script, "echo core: ok", "echo docs: ok"]) else { return };
    let mut steps = vec![
        Step::wait("Running target"),
        Step::send("\\r").then_wait("f FOLLOW"),
        Step::touch(&workspace.root.join(".probe/open")).then_wait("docs: line 30"),
    ];

    steps.extend([Step::wait("Completed"), Step::sleep(2.5), Step::snapshot("after")]);
    steps.extend(quit_steps());

    let Some(run) = view(&rendering(&workspace, "slow"), steps) else { return };
    let screen = run.snapshots["after"]["screen"].as_str().unwrap();

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(render_starts(&workspace).len(), 1);
    assert!(!screen.contains("BLOCK-OF-THE-FAILURE"), "the mounted panel is not mounted anew on the block: {screen}");
}

#[test]
fn a_block_that_cannot_be_made_leaves_the_output_as_it_is_and_the_entry_is_not_asked_again() {
    for render in ["fail", "same", "cut"] {
        let Some(workspace) = failing(&format!("block-{render}")) else { return };
        let mut steps = open_panel("TypeError: boom");

        steps.extend([Step::sleep(1.0), Step::snapshot("panel")]);
        steps.extend(quit_steps());

        let Some(run) = view(&rendering(&workspace, render), steps) else { return };
        let screen = run.snapshots["panel"]["screen"].as_str().unwrap();

        assert_eq!(run.status, 1, "{render}: {:?}", run.terminal);
        assert_restored(&run);
        assert!(screen.contains("TypeError: boom") && !screen.contains("BLOCK-OF-THE-FAILURE"), "{render}: {screen}");
        assert_eq!(render_starts(&workspace).len(), 1, "{render}: asked once");
    }
}

#[test]
fn an_output_with_no_javascript_error_and_a_task_nobody_looks_at_never_start_the_entry() {
    // The selection goes to the first failure, which has no stack; the second failure has one and is not the task the panel
    // would show, so nothing is asked for either.
    let Some(workspace) = live_workspace(
        "block-none",
        [
            "echo app: broke >&2; : > \"$INIT_CWD/.probe/app-done\"; exit 1",
            // The second failure comes after the first, whatever the load (which of them the selection goes to is decided by the order).
            "n=0; while [ ! -e \"$INIT_CWD/.probe/app-done\" ] && [ $n -lt 1500 ]; do sleep 0.02; n=$((n+1)); done; sleep 0.3; printf 'TypeError: boom\\n    at render (a.js:1:1)\\n' >&2; exit 1",
            "echo docs: ok",
        ],
    ) else {
        return;
    };
    let mut steps = open_panel("app: broke");

    steps.push(Step::sleep(0.5));
    steps.extend(quit_steps());

    let Some(run) = view(&rendering(&workspace, "block"), steps) else { return };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert!(render_starts(&workspace).is_empty(), "{:?}", render_starts(&workspace));
}

#[test]
fn a_retry_shows_the_output_while_it_runs_and_the_block_again_when_it_fails() {
    let Some(workspace) = live_workspace(
        "block-retry",
        ["echo $$ >> \"$INIT_CWD/.probe/pids\"; sleep 1; printf 'TypeError: boom\\n    at render (a.js:1:1)\\n' >&2; exit 1", "echo core: ok", "echo docs: ok"],
    ) else {
        return;
    };
    let mut steps = open_panel("BLOCK-OF-THE-FAILURE");

    steps.extend([
        Step::send("\\t"),
        Step::send("\\x1b").then_wait("OUTPUT"),
        Step::send("R").then_wait("Running target"),
        Step::snapshot("retrying"),
        Step::wait("Completed"),
        Step::send("\\r").then_wait("BLOCK-OF-THE-FAILURE"),
        Step::snapshot("again"),
    ]);
    steps.extend(quit_steps());

    let Some(run) = view(&rendering(&workspace, "block"), steps) else { return };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    assert!(!run.snapshots["retrying"]["screen"].as_str().unwrap().contains("BLOCK-OF-THE-FAILURE"));
    assert_eq!(
        render_starts(&workspace).len(),
        2,
        "once for the task, once for the retry, whose output is the same: Node reads the files again"
    );
}

#[test]
fn leaving_the_view_while_the_entry_works_stops_it_and_the_view_does_not_wait_for_it() {
    for (label, leave) in [
        ("quit", vec![Step::send("q").then_wait("Exiting in"), Step::sleep(0.4), Step::send("q")]),
        ("signal", vec![Step::signal("TERM")]),
    ] {
        let Some(workspace) = failing(&format!("block-hang-{label}")) else { return };
        let mut steps = open_panel("TypeError: boom");

        steps.extend([Step::sleep(0.8)]);
        steps.extend(leave);

        let began = std::time::Instant::now();
        let Some(run) = view(&rendering(&workspace, "hang"), steps) else { return };

        // Printed for a failing run, which shows it for both cases: how long each took.
        eprintln!("{label}: the run took {:?}", began.elapsed());

        assert_restored(&run);
        assert!(
            began.elapsed() < std::time::Duration::from_secs(9),
            "{label}: nothing waited for the entry, and the run took {:?}: {:?}",
            began.elapsed(),
            run.terminal
        );

        let pids: Vec<i32> =
            render_starts(&workspace).iter().map(|start| start["pid"].as_i64().unwrap() as i32).collect();

        assert_eq!(pids.len(), 1, "{label}: the entry was started and hung: {:?}", stub_starts(&workspace));

        for _ in 0..60 {
            if !process_alive(pids[0]) {
                break;
            }

            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        assert!(!process_alive(pids[0]), "{label}: the entry, which ignores SIGTERM, is gone");
        assert_eq!(survivors(&workspace, 3), Vec::<i32>::new());
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Every hand-over a terminal run can still hit is decided before the alternate screen is entered and before any file is
// written (slice 8). Each case below is run twice on a real terminal: in the environment of the other tests (`VIS_CLI_TEST`
// set, which a terminal run needed until the gate was lifted) and without it, which is a person's environment. Where the
// binary still gates the run on `VIS_CLI_TEST` the second run is handed over for that (and the table is not looked at); where
// it does not, it must be handed over for the case's own reason, with nothing written and nothing drawn.

/// The reason a terminal run without `VIS_CLI_TEST` is handed over for, when the binary asks for the variable.
const REGISTERED_SERVICES: &str = "a service registered for the workspace";
const NODE_OPTIONS: &str = "a NODE_OPTIONS setting other than the heap sizes";
const OUTSIDE_CI_NO_CONFIG: &str = "a piped run outside CI with no vis.config: Node prints a notice";
const MISS_DEPENDENCIES: &str =
    "a run of several tasks that misses the cache or takes a flag, in a workspace whose projects depend on each other";
const TASK_GRAPH: &str = "a task graph of the config that the binary does not answer";
/// What the binary says for a terminal run of tasks that wait for a long-lived one.
const TERMINAL_DEPENDENCIES: &str = "a terminal run of tasks that depend on each other";
const SCRIPT_SHELL: &str = "an npm script-shell setting the binary cannot rule out";
const CONFIG_EVALUATED: &str = "a vis.config that Node must evaluate, or prints about";

/// Whether a terminal run is answered without `VIS_CLI_TEST`: asked once, with the plainest run the view answers.
fn answers_without_the_test_variable() -> Option<bool> {
    static ANSWER: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();

    *ANSWER.get_or_init(|| {
        let workspace = workspace("probe-gate", true)?;
        let mut setup = setup(&workspace);

        setup.env.retain(|(key, _)| key != "VIS_CLI_TEST");

        let steps = vec![Step::sleep(0.6), Step::send("q"), Step::sleep(0.4), Step::send("q")];
        let run = view(&setup, steps)?;

        Some(run.status != DECLINED)
    })
}

#[test]
fn every_hand_over_of_a_terminal_run_is_decided_before_the_screen_or_a_file_is_touched_with_or_without_vis_cli_test() {
    type Prepare = Box<dyn Fn(&Workspace)>;

    struct Case {
        label: &'static str,
        /// The workspace has a cache entry per task (the run is of hits) or not (the tasks run).
        cached: bool,
        prepare: Prepare,
        argv: Vec<&'static str>,
        env: Vec<(&'static str, &'static str)>,
        reason: &'static str,
    }

    let config = |text: &'static str| -> Prepare {
        Box::new(move |workspace| write(&workspace.root.join("vis.config.mjs"), text))
    };
    let case =
        |label, cached, prepare: Prepare, argv: Vec<&'static str>, env: Vec<(&'static str, &'static str)>, reason| {
            Case { label, cached, prepare, argv, env, reason }
        };
    let nothing = || -> Prepare { Box::new(|_| {}) };
    let build = || vec!["run", "build"];

    let cases = vec![
        // The arguments of the run.
        case("--no-cache", true, nothing(), vec!["run", "build", "--no-cache"], vec![], NOT_ONLY_HITS),
        case("--parallel=2", true, nothing(), vec!["run", "build", "--parallel=2"], vec![], NOT_ONLY_HITS),
        case(
            "--no-cache on a run that executes tasks",
            false,
            nothing(),
            vec!["run", "build", "--no-cache"],
            vec![],
            NOT_ONLY_HITS,
        ),
        case("a flag the view does not know", true, nothing(), vec!["run", "build", "--fail-fast"], vec![], UNNAMED),
        case("a second word", true, nothing(), vec!["run", "build", "extra"], vec![], UNNAMED),
        case("arguments for the task", true, nothing(), vec!["run", "build", "--", "--watch"], vec![], UNNAMED),
        // The environment.
        case(
            "a NODE_OPTIONS preload",
            true,
            nothing(),
            build(),
            vec![("NODE_OPTIONS", "--require=/nowhere.js")],
            NODE_OPTIONS,
        ),
        case("NODE_ENV=test", true, nothing(), build(), vec![("NODE_ENV", "test")], UNNAMED),
        case("a cerebro variable", true, nothing(), build(), vec![("CEREBRO_OUTPUT", "json")], UNNAMED),
        case("DEBUG", true, nothing(), build(), vec![("DEBUG", "vis:*")], UNNAMED),
        case("VIS_RUNTIME", true, nothing(), build(), vec![("VIS_RUNTIME", "node")], UNNAMED),
        case("VIS_CACHE_DIRECTORY", true, nothing(), build(), vec![("VIS_CACHE_DIRECTORY", "/nowhere")], UNNAMED),
        case("a remote cache token", true, nothing(), build(), vec![("CACHE_TOKEN", "x")], UNNAMED),
        // The config.
        case(
            "no config at all",
            true,
            Box::new(|w| std::fs::remove_file(w.root.join("vis.config.mjs")).unwrap()),
            build(),
            vec![],
            OUTSIDE_CI_NO_CONFIG,
        ),
        case(
            "a config that is computed",
            true,
            config("export default { defaultBase: String(Date.now()) };\n"),
            build(),
            vec![],
            CONFIG_EVALUATED,
        ),
        case(
            "an unknown key",
            true,
            config("export default { somethingNew: true };\n"),
            build(),
            vec![],
            CONFIG_NOT_INERT,
        ),
        case(
            "run.outputStyle",
            true,
            config("export default { run: { outputStyle: \"quiet\" } };\n"),
            build(),
            vec![],
            CONFIG_NOT_INERT,
        ),
        case(
            "an unknown tui key",
            true,
            config("export default { tui: { theme: \"dark\" } };\n"),
            build(),
            vec![],
            CONFIG_NOT_INERT,
        ),
        case(
            "tui.autoExit that is no number",
            true,
            config("export default { tui: { autoExit: \"soon\" } };\n"),
            build(),
            vec![],
            CONFIG_NOT_INERT,
        ),
        case(
            "tui.autoExit above an hour",
            true,
            config("export default { tui: { autoExit: 7200 } };\n"),
            build(),
            vec![],
            CONFIG_NOT_INERT,
        ),
        case(
            "run.quietOnSuccess that is no boolean",
            true,
            config("export default { run: { quietOnSuccess: \"yes\" } };\n"),
            build(),
            vec![],
            CONFIG_NOT_INERT,
        ),
        case(
            "a task option the view does not read",
            true,
            config("export default { tasks: { build: { command: \"x\" } } };\n"),
            build(),
            vec![],
            CONFIG_NOT_INERT,
        ),
        // A `dependsOn` the view answers (`terminal_dependencies_are_answered...`) is no hand-over; these are the task graphs it does not.
        case(
            "a dependsOn with a project selector that matches no project",
            true,
            config(
                "export default { tasks: { build: { dependsOn: [{ target: \"codegen\", projects: [\"a\"] }] } } };\n",
            ),
            build(),
            vec![],
            TASK_GRAPH,
        ),
        case(
            "a task that waits for itself",
            true,
            config("export default { tasks: { build: { dependsOn: [\"build\"] } } };\n"),
            build(),
            vec![],
            TASK_GRAPH,
        ),
        case(
            "a preset",
            true,
            config("export default { tasks: { build: { preset: \"server\" } } };\n"),
            build(),
            vec![],
            CONFIG_NOT_INERT,
        ),
        case(
            "persistent with another option",
            true,
            config("export default { tasks: { build: { options: { persistent: true, interactive: false } } } };\n"),
            build(),
            vec![],
            CONFIG_NOT_INERT,
        ),
        case(
            "a service in the config",
            true,
            config("export default { tasks: { build: { options: { persistent: true, service: { port: 1 } } } } };\n"),
            build(),
            vec![],
            CONFIG_NOT_INERT,
        ),
        case(
            "a JSON config",
            true,
            Box::new(|w| {
                std::fs::remove_file(w.root.join("vis.config.mjs")).unwrap();
                write(&w.root.join("vis.config.json"), "{}\n");
            }),
            build(),
            vec![],
            CONFIG_NOT_INERT,
        ),
        // The workspace.
        // A project that depends on another is no hand-over (the view starts the deeper project first); a cycle between projects is, for
        // Node's start order there depends on where its walk enters it.
        case(
            "a cycle between projects",
            false,
            Box::new(|w| {
                write(
                    &w.root.join("packages/app/package.json"),
                    "{ \"name\": \"app\", \"version\": \"1.0.0\", \"scripts\": { \"build\": \"echo app: bundling\" }, \"dependencies\": { \"core\": \"workspace:*\" } }\n",
                );
                write(
                    &w.root.join("packages/core/package.json"),
                    "{ \"name\": \"core\", \"version\": \"1.0.0\", \"scripts\": { \"build\": \"echo core: bundling\" }, \"dependencies\": { \"app\": \"workspace:*\" } }\n",
                );
            }),
            build(),
            vec![],
            MISS_DEPENDENCIES,
        ),
        case(
            "a project.json",
            true,
            Box::new(|w| {
                write(
                    &w.root.join("packages/app/project.json"),
                    "{ \"name\": \"app\", \"targets\": { \"build\": { \"dependsOn\": [\"^build\"] } } }\n",
                )
            }),
            build(),
            vec![],
            UNNAMED,
        ),
        case(
            "a task overlay",
            true,
            Box::new(|w| write(&w.root.join("packages/app/vis.task.mjs"), "export default { targets: {} };\n")),
            build(),
            vec![],
            UNNAMED,
        ),
        case(
            "a legacy task-runner directory",
            true,
            Box::new(|w| std::fs::create_dir_all(w.root.join(".task-runner")).unwrap()),
            build(),
            vec![],
            UNNAMED,
        ),
        case(
            "a lockfile that is newer than the install",
            true,
            Box::new(|w| {
                let lockfile = w.root.join("pnpm-lock.yaml");

                write(&lockfile, "lockfileVersion: '9.0'\n\nimporters:\n  .: {}\n  packages/app: {}\n");
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(&lockfile)
                    .unwrap()
                    .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(30))
                    .unwrap();
            }),
            build(),
            vec![],
            UNNAMED,
        ),
        case(
            "an npm script-shell",
            false,
            Box::new(|w| write(&w.root.join(".npmrc"), "script-shell=/bin/sh\n")),
            build(),
            vec![],
            SCRIPT_SHELL,
        ),
        case(
            "a registered service",
            true,
            Box::new(|w| {
                use sha2::{Digest, Sha256};

                // The binary names the workspace by its working directory, which the system reports with links resolved.
                let root = std::fs::canonicalize(&w.root).unwrap();
                let digest = Sha256::digest(root.to_string_lossy().as_bytes());
                let bucket: String = digest.iter().take(6).map(|byte| format!("{byte:02x}")).collect();

                write(&w.home.join(".vis/workspaces").join(bucket).join("services/db.json"), "{}\n");
            }),
            build(),
            vec![],
            REGISTERED_SERVICES,
        ),
    ];

    let mut table = Vec::new();

    for Case { label, cached, prepare, argv, env, reason } in cases {
        for with_the_variable in [true, false] {
            if !with_the_variable && answers_without_the_test_variable() != Some(true) {
                continue;
            }

            let Some(workspace) = workspace(&format!("table-{}", table.len()), cached) else { return };

            prepare(&workspace);

            let mut setup = setup(&workspace);

            if !with_the_variable {
                setup.env.retain(|(key, _)| key != "VIS_CLI_TEST");
            }

            setup.env.extend(env.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())));

            let before = effects(&workspace);

            eprintln!("case: {label} (variable: {with_the_variable})");

            let command: Vec<String> =
                std::iter::once(VIS.to_owned()).chain(argv.iter().map(|word| (*word).to_owned())).collect();
            let Some(run) = run_driver(&setup, &command, vec![Step::sleep(0.3)]) else { return };
            let label = format!("{label} ({} VIS_CLI_TEST)", if with_the_variable { "with" } else { "without" });

            assert_eq!(run.status, DECLINED, "{label}: {:?}", run.terminal);
            assert_eq!(run.terminal, "", "{label}: nothing is written to the terminal before the hand-over");
            assert_eq!(run.alt_entered, 0, "{label}: the alternate screen is never entered");
            assert_eq!(effects(&workspace), before, "{label}: no file is written or changed");
            // A config that only Node evaluates is user JavaScript (`J`); every other reason is a shape not answered yet (`P`).
            let kind = if reason == CONFIG_EVALUATED { 'J' } else { 'P' };

            assert_eq!(
                declines(&workspace),
                [format!("run\t{kind}\t{reason}")],
                "{label}: one hand-over, for this reason"
            );
            table.push(label);
        }
    }

    assert!(table.len() >= 30, "{table:?}");
}

#[test]
fn a_terminal_run_without_vis_cli_test_is_answered_when_the_binary_does_not_ask_for_it_and_handed_over_for_it_when_it_does(
) {
    let Some(workspace) = workspace("gate", true) else { return };
    let Some(answered) = answers_without_the_test_variable() else { return };
    let mut setup = setup(&workspace);

    setup.env.retain(|(key, _)| key != "VIS_CLI_TEST");

    // Either the view is up (a person's run) or the run was handed over for the notices, with nothing written. Both are
    // checked from outside; the first is the whole point of slice 8, the second is how the slices before it were held back.
    let steps = vec![Step::sleep(0.6), Step::send("q"), Step::sleep(0.4), Step::send("q")];
    let before = effects(&workspace);
    let Some(run) = view(&setup, steps) else { return };

    if answered {
        assert_eq!(run.status, 0, "{:?}", run.terminal);
        assert_restored(&run);
        assert!(run.terminal.contains("Successfully ran"), "{:?}", run.terminal);
    } else {
        // Handed over for the notices, with nothing written: the keys the test sent only echo.
        assert_eq!(run.status, DECLINED, "{:?}", run.terminal);
        assert!(run.terminal.chars().all(|c| c == 'q'), "{:?}", run.terminal);
        assert_eq!(run.alt_entered, 0);
        assert_eq!(effects(&workspace), before);
        assert_eq!(declines(&workspace), [format!("run\tP\t{NOTICES}")]);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Slice 12: tasks that wait for each other. The replay harness compares these runs with Node's (`edges-*` in `tests/run_tui/`); what
// is held here is what the binary's own tests can hold without Node: a task never starts before the tasks it waits for ended, one
// that waits for a failed task is never spawned, a dependent that is in the cache after its dependency ran is a hit, and nothing is
// left running.

/// A workspace in which `app` depends on `core` and `build` depends on `^build`: `core` goes first, `app` after it, `docs` beside them.
fn waiting(tag: &str, core: &str, app: &str, docs: &str) -> Option<Workspace> {
    let workspace = live_workspace(tag, [app, core, docs])?;

    write(
        &workspace.root.join("packages/app/package.json"),
        &format!(
            "{{ \"name\": \"app\", \"version\": \"1.0.0\", \"dependencies\": {{ \"core\": \"workspace:*\" }}, \"scripts\": {{ \"build\": {} }} }}\n",
            serde_json::to_string(app).unwrap()
        ),
    );
    write(
        &workspace.root.join("vis.config.mjs"),
        "export default { defaultBase: \"main\", tasks: { build: { dependsOn: [\"^build\"] } } };\n",
    );

    Some(workspace)
}

#[test]
fn a_task_starts_after_the_task_it_waits_for_has_ended_and_not_before() {
    let core = format!(
        "{PID}; echo core-start >> \"$INIT_CWD/.probe/order\"; sleep 1; echo core-end >> \"$INIT_CWD/.probe/order\""
    );
    let app = format!("{PID}; echo app-start >> \"$INIT_CWD/.probe/order\"; echo app: done");
    let Some(workspace) = waiting("waits", &core, &app, "echo docs: done") else { return };
    let mut steps =
        vec![Step::wait("Running target build"), Step::sleep(0.4), Step::snapshot("waiting"), Step::wait("Completed")];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
    assert_eq!(probe(&workspace, "order"), "core-start\ncore-end\napp-start\n");

    // While `core` runs, `app` is a pending row (a dot, no time) and is not counted as running.
    let waiting = text(&run, "waiting");

    assert!(waiting.contains("\u{b7}   app:build"), "{waiting}");
    assert!(waiting.contains("\u{25f7} 2") || waiting.contains("\u{25f7} 1"), "{waiting}");
    assert_eq!(survivors(&workspace, 3), Vec::<i32>::new());
}

#[test]
fn a_task_that_waits_for_a_failed_task_is_never_spawned_and_is_skipped() {
    let core = format!("{PID}; sleep 0.6; echo core: broke; exit 1");
    let app = format!("{PID}; echo started >> \"$INIT_CWD/.probe/app-ran\"; echo app: done");
    let Some(workspace) = waiting("skips", &core, &app, "echo docs: done") else { return };
    let mut steps = vec![Step::wait("Completed"), Step::snapshot("skipped")];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    assert!(!workspace.root.join(".probe/app-ran").exists(), "a task after a failed dependency is never spawned");

    let view = text(&run, "skipped");

    assert!(view.contains("\u{2014}   app:build"), "the skipped row has a dash: {view}");
    assert!(view.contains("\u{2717} 1") && view.contains("3 total"), "{view}");
    assert!(run.terminal.contains("vis run app:build") && run.terminal.contains("[skipped]"), "{:?}", run.terminal);
    assert!(run.terminal.contains("Skipped: upstream dependency failed (core:build)"), "{:?}", run.terminal);

    let summary = summary_of(&workspace);

    assert_eq!(summary["stats"]["skipped"], 1);
    assert_eq!(summary["stats"]["failed"], 1);
    assert_eq!(survivors(&workspace, 3), Vec::<i32>::new());
}

#[test]
fn leaving_while_a_dependent_waits_stops_the_task_it_waits_for_and_starts_nothing_after_it() {
    let core = format!("{PID}; sleep 30");
    let app = format!("{PID}; echo started >> \"$INIT_CWD/.probe/app-ran\"; echo app: done");
    let Some(workspace) = waiting("leaves", &core, &app, "echo docs: done") else { return };
    let mut steps = vec![Step::wait("Running target build"), Step::sleep(0.4)];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 1, "{:?}", run.terminal);
    assert_restored(&run);
    assert!(!workspace.root.join(".probe/app-ran").exists(), "the dependent of a stopped task is never spawned");
    assert_eq!(summary_of(&workspace)["stats"]["skipped"], 1);
    assert_eq!(survivors(&workspace, 3), Vec::<i32>::new());
}

#[test]
fn a_dependent_found_in_the_cache_after_its_dependency_ran_is_a_hit() {
    // Both tasks are in the cache; the entry of `core` is taken away, so `core` runs and `app`, keyed once `core` has ended with the
    // key `core` had, is found.
    let Some(workspace) = waiting("late-hit", "echo core: done", "echo app: done", "echo docs: done") else { return };

    fill(&workspace);

    let core_hash = summary_of(&workspace)["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["taskId"] == "core:build")
        .map(|task| task["hash"].as_str().unwrap().to_owned())
        .unwrap();

    std::fs::remove_dir_all(workspace.root.join("node_modules/.cache/vis").join(core_hash)).unwrap();

    let mut steps = vec![Step::wait("Completed"), Step::snapshot("done")];

    steps.extend(quit_steps());

    let Some(run) = view(&setup(&workspace), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);

    let done = text(&run, "done");
    let row = |id: &str| done.lines().find(|line| line.contains(id)).unwrap_or_default().to_owned();

    assert!(row("app:build").contains("Local"), "the dependent hit: {done}");
    assert!(!row("core:build").contains("Local"), "the dependency ran: {done}");
    assert!(row("docs:build").contains("Local"), "{done}");
}
