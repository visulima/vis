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

use pty::{assert_restored, run_driver, Run, Setup, Step};

const VIS: &str = env!("CARGO_BIN_EXE_vis");
const DECLINED: i32 = 70;

struct Workspace {
    base: PathBuf,
    root: PathBuf,
    home: PathBuf,
}

impl Drop for Workspace {
    fn drop(&mut self) {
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
        "the plain run that fills the cache failed: {} {} {:?}",
        String::from_utf8_lossy(&status.stdout),
        String::from_utf8_lossy(&status.stderr),
        std::fs::read_to_string(workspace.base.join("decline.log"))
    );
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
    assert_eq!(selected(&run, "split arrow"), "core:build", "j, then the arrow up that came in three reads");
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
            "a title that is wider than the terminal leaves room for (60 columns)",
            NOT_DRAWN_LIKE_NODE,
            Box::new(|s: &mut Setup| s.columns = 60),
        ),
        (
            "a footer that would wrap with the widest status summary (77 columns)",
            NOT_DRAWN_LIKE_NODE,
            Box::new(|s: &mut Setup| s.columns = 77),
        ),
        (
            "a terminal that reports no size (0x0): Node draws at 80x24",
            NOT_DRAWN_LIKE_NODE,
            Box::new(|s: &mut Setup| (s.columns, s.rows) = (0, 0)),
        ),
        (
            "too few rows for the help popup and the filter bar (80x13)",
            NOT_DRAWN_LIKE_NODE,
            Box::new(|s: &mut Setup| s.rows = 13),
        ),
        ("a terminal with no room for the dialog (80x11)", NOT_DRAWN_LIKE_NODE, Box::new(|s: &mut Setup| s.rows = 11)),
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
fn a_start_below_the_minimum_is_for_a_run_that_fits_the_usual_size() {
    // Twenty-five projects: the list would scroll at 80x24, where a terminal that is 30x8 is probably going to be grown.
    let Some(workspace) = workspace("many", false) else { return };

    for index in 0..25 {
        write(
            &workspace.root.join(format!("packages/p{index:02}/package.json")),
            &format!("{{ \"name\": \"p{index:02}\", \"version\": \"1.0.0\", \"scripts\": {{ \"build\": \"echo p{index:02}\" }} }}\n"),
        );
    }

    fill(&workspace);

    let before = effects(&workspace);
    let setup = Setup { rows: 8, columns: 30, ..setup(&workspace) };
    let Some(run) = view(&setup, vec![Step::sleep(0.3)]) else { return };

    assert_handed_over("30x8 with 28 tasks", &workspace, &before, &run, NOT_DRAWN_LIKE_NODE);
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
fn a_run_that_does_not_only_hit_is_handed_over_whatever_the_terminal() {
    // No entry at all: every task misses.
    let Some(workspace) = workspace("miss", false) else { return };
    let before = effects(&workspace);
    let Some(run) = view(&setup(&workspace), vec![Step::sleep(0.3)]) else { return };

    assert_handed_over("tasks that miss", &workspace, &before, &run, NOT_ONLY_HITS);

    // A flag the view does not take.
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
