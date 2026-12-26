//! The full-screen `Screen` of `src/tty/` (driven through `examples/tty_screen.rs`) against a real pseudo-terminal: the
//! alternate screen is entered and left exactly once, and the terminal is what it was before after every way out (a quit
//! key, SIGINT, SIGTERM, SIGHUP, SIGQUIT, a panic, a hang-up, with a resize in between).
//!
//! The pty and the terminal's part are played by `tests/support/pty_driver.py` (Python's `pty` module: std cannot open
//! one, and `libc::openpty` would need `-lutil` on Linux); the tests skip, with a note, where `python3` is missing, and
//! fail there when `CI` is set.

#![cfg(unix)]

#[path = "support/pty.rs"]
mod pty;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use pty::{assert_restored, group_alive, run_driver, Run, Setup, Step};

/// The example binary: Cargo builds it with `cargo test`, but not for `cargo test --test screen_pty` alone.
fn example() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();

    PATH.get_or_init(|| {
        let profile = Path::new(env!("CARGO_BIN_EXE_vis")).parent().unwrap().to_owned();
        let path = profile.join("examples").join(format!("tty_screen{}", std::env::consts::EXE_SUFFIX));

        if !path.exists() {
            let mut build = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));

            build.args([
                "build",
                "--example",
                "tty_screen",
                "--manifest-path",
                concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
            ]);

            if profile.file_name().is_some_and(|name| name == "release") {
                build.arg("--release");
            }

            assert!(build.status().unwrap().success(), "building the tty_screen example failed");
        }

        path
    })
    .clone()
}

fn screen(mode: &str, setup: &Setup, steps: Vec<Step>) -> Option<Run> {
    run_driver(setup, &[example().to_string_lossy().into_owned(), mode.to_owned()], steps)
}

const SIGHUP: i32 = -1;
const SIGQUIT: i32 = -3;

#[test]
fn a_quit_key_leaves_the_alternate_screen_once_and_hands_back_a_cooked_terminal() {
    let Some(run) =
        screen("quit", &Setup::default(), vec![Step::wait("ready 80x24"), Step::snapshot("up"), Step::send("q")])
    else {
        return;
    };

    assert_eq!(run.status, 0);
    assert_eq!(run.snapshots["up"]["alt_active"], true);
    assert_eq!(run.snapshots["up"]["raw_mode"], true, "the view reads keys one at a time");
    assert_eq!(run.title.as_deref(), Some("screen-example"));
    assert_eq!(run.main, ["bye"], "the cooked terminal returns the carriage for the line the caller prints");
    assert_restored(&run);

    // The bytes Node's renderer writes: the title, the alternate screen, the cursor, then the colour queries, with the
    // first synchronised frame straight after them.
    let queries: String = ["10", "11", "12"]
        .iter()
        .map(|kind| format!("\x1b]{kind};?\x07"))
        .chain((0..16).map(|index| format!("\x1b]4;{index};?\x07")))
        .collect();

    assert!(
        run.terminal
            .starts_with(&format!("\x1b]0;screen-example\x07\x1b[?1049h\x1b[1;1H\x1b[?25l{queries}\x1b[?2026h")),
        "{:?}",
        run.terminal
    );

    // And the way out: the cursor shown, the rows of the last frame erased, the screen left, the cursor shown once more.
    let erase = "\x1b[2K\x1b[1A".repeat(23);

    assert!(
        run.terminal.contains(&format!("\x1b[?25h{erase}\x1b[2K\x1b[G\x1b[?25h\x1b[?1049l\x1b[?25hbye\r\n")),
        "{:?}",
        run.terminal
    );
}

#[test]
fn a_typed_ctrl_c_is_a_key_and_leaves_like_q() {
    let Some(run) = screen("quit", &Setup::default(), vec![Step::wait("ready"), Step::send("\\x03")]) else { return };

    assert_eq!(run.status, 0);
    assert_eq!(run.main, ["bye"]);
    assert_restored(&run);
}

#[test]
fn sigint_and_sigterm_restore_the_terminal_and_end_with_status_one_and_the_others_by_the_signal() {
    for (name, expected) in [("INT", 1), ("TERM", 1), ("HUP", SIGHUP), ("QUIT", SIGQUIT)] {
        let Some(run) = screen("hang", &Setup::default(), vec![Step::wait("ready"), Step::signal(name)]) else {
            return;
        };

        assert_eq!(run.status, expected, "{name}");
        assert_eq!(run.snapshots.len(), 1, "{name}: only the 'during' note");
        assert_restored(&run);
    }
}

#[test]
fn a_signal_in_a_burst_of_resizes_still_leaves_one_clean_exit() {
    // A signal arrives while frames are being drawn: nothing may be written after the restore.
    let steps = vec![
        Step::wait("ready 80x24"),
        Step::resize(30, 100),
        Step::resize(24, 80),
        Step::resize(40, 120),
        Step::signal("TERM"),
    ];
    let Some(run) = screen("hang", &Setup::default(), steps) else { return };

    assert_eq!(run.status, 1);
    assert_restored(&run);

    let left = run.terminal.rfind("\x1b[?1049l").unwrap();

    assert_eq!(
        &run.terminal[left..],
        "\x1b[?1049l\x1b[?25h",
        "nothing may follow the restore: {:?}",
        &run.terminal[left.saturating_sub(80)..]
    );
    assert!(run.terminal[..left].ends_with("\x18\x1b[0m\x1b[?2026l"), "the restore ends a frame that was cut short");
}

#[test]
fn a_panic_restores_the_terminal_before_its_message() {
    let Some(run) = screen("panic", &Setup::default(), vec![]) else { return };

    assert_eq!(run.status, 101);
    assert!(run.main.iter().any(|line| line.contains("screen panic")), "{:?}", run.main);
    assert_restored(&run);

    let message = run.terminal.find("screen panic").unwrap();

    assert!(
        run.terminal[..message].contains("\x1b[?1049l"),
        "the message must be on the normal screen: {:?}",
        run.terminal
    );
}

#[test]
fn a_resize_draws_the_frame_again_at_the_new_size_inside_one_synchronised_block() {
    let steps = vec![
        Step::wait("ready 80x24"),
        Step::resize(30, 100).then_wait("ready 100x30"),
        Step::resize(20, 60).then_wait("ready 60x20"),
        Step::snapshot("small"),
        Step::send("q"),
    ];
    let Some(run) = screen("quit", &Setup::default(), steps) else { return };

    assert_eq!(run.status, 0);
    assert!(run.snapshots["small"]["screen"].as_str().unwrap().contains("ready 60x20"));
    assert_restored(&run);

    // Every frame is a block: the begin and end marks pair up, and a clear never stands outside one.
    assert_eq!(run.terminal.matches("\x1b[?2026h").count(), run.terminal.matches("\x1b[?2026l").count());
}

#[test]
fn replies_to_the_colour_queries_are_not_keys_however_they_arrive() {
    // The driver answers the queries as a terminal does; then a late reply arrives whole, and others cut at several bytes.
    let mut steps = vec![Step::wait("ready")];

    for cut in [0, 1, 2, 5, 11, 20] {
        steps.push(Step::osc_reply(cut));
        steps.push(Step::sleep(0.1));
    }

    steps.push(Step::snapshot("after replies"));
    steps.push(Step::send("x"));
    steps.push(Step::wait("key Text \"x\" ctrl=false meta=false"));
    steps.push(Step::send("q"));

    let setup = Setup { answer_queries: true, ..Setup::default() };
    let Some(run) = screen("echo", &setup, steps) else { return };

    assert_eq!(run.status, 0);
    assert!(
        !run.snapshots["after replies"]["screen"].as_str().unwrap().contains("key "),
        "a reply was taken for a key: {:?}",
        run.snapshots["after replies"]
    );
    assert_restored(&run);
}

#[test]
fn a_hung_up_terminal_ends_the_view_instead_of_spinning_on_it() {
    // The kernel sends SIGHUP when the master closes; with SIGHUP ignored (a `nohup` run) the reads fail instead, and the
    // view must end rather than wait for keys that cannot come.
    let setup = Setup { ignore_hup: true, ..Setup::default() };
    let Some(run) = screen("quit", &setup, vec![Step::wait("ready"), Step::close_master()]) else { return };

    assert_eq!(run.status, 0, "it ends normally: {:?}", run.terminal);

    // And with the default SIGHUP the signal handler restores and re-raises it.
    let Some(run) = screen("quit", &Setup::default(), vec![Step::wait("ready"), Step::close_master()]) else {
        return;
    };

    // Linux hangs up the foreground group too, macOS only the session leader: both ways the child is gone and clean.
    assert!(run.status == SIGHUP || run.status == 0, "{}", run.status);
}

#[test]
fn a_signal_while_frames_are_being_drawn_never_leaves_a_frame_behind_the_restore() {
    // The view draws as fast as it can; a TERM or a HUP arrives at a different moment each time. Whatever was being written,
    // the last thing on the terminal is the restore, and the terminal is clean.
    for (index, name) in ["TERM", "INT", "HUP", "TERM", "QUIT", "INT"].into_iter().enumerate() {
        let steps = vec![
            Step::wait("ready 80x24"),
            Step::wait_raw("\x1b[2;5H"),
            Step::sleep(0.01 * index as f64),
            Step::signal(name),
        ];
        let Some(run) = screen("spin", &Setup::default(), steps) else { return };
        let expected = match name {
            "HUP" => SIGHUP,
            "QUIT" => SIGQUIT,
            _ => 1,
        };

        assert_eq!(run.status, expected, "{name}");
        assert_restored(&run);

        let left = run.terminal.rfind("\x1b[?1049l").unwrap();

        assert!(
            run.terminal[left..] == *"\x1b[?1049l\x1b[?25h",
            "{name}: nothing may follow the restore: {:?}",
            &run.terminal[left..]
        );
        assert!(
            run.terminal[..left].ends_with("\x18\x1b[0m\x1b[?2026l"),
            "{name}: the restore ends a frame the signal may have cut short"
        );
    }
}

#[test]
fn ctrl_c_still_leaves_after_a_string_that_never_ended() {
    // `Alt-]` is `ESC ]`, which opens a string the terminal is expected to end; nothing does here. The view must not hang.
    let steps = vec![Step::wait("ready"), Step::send("\\x1b]hello"), Step::sleep(0.1), Step::send("\\x03")];
    let Some(run) = screen("quit", &Setup::default(), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_eq!(run.main, ["bye"]);
    assert_restored(&run);
}

#[test]
fn a_string_that_never_ended_is_given_up_on_and_keys_work_again() {
    let steps = vec![
        Step::wait("ready"),
        Step::send("\\x1b]hello"),
        Step::sleep(0.6),
        Step::send("x"),
        Step::wait("key Text \"x\" ctrl=false meta=false"),
        Step::send("q"),
    ];
    let Some(run) = screen("echo", &Setup::default(), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
}

/// The keys the view takes, one write each, and what the echo example says the decoder made of them.
fn echoed(keys: &[(&str, &str)]) {
    let mut steps = vec![Step::wait("ready")];

    for (bytes, expected) in keys {
        steps.push(Step::send(bytes));
        steps.push(Step::wait(&format!("key {expected}")));
    }

    steps.push(Step::send("q"));

    let Some(run) = screen("echo", &Setup::default(), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
}

#[test]
fn named_keys_arrive_as_one_key_each_whatever_their_encoding() {
    echoed(&[
        ("\\x1b[A", "Up \"\" ctrl=false"),
        ("\\x1bOB", "Down \"\" ctrl=false"),
        ("\\x1b[6~", "PageDown \"\" ctrl=false"),
        ("\\x1b[5~", "PageUp \"\" ctrl=false"),
        ("\\x1b[H", "Home \"\" ctrl=false"),
        ("\\x1b[4~", "End \"\" ctrl=false"),
        ("\\x1b[1;5C", "Right \"\" ctrl=true"),
        ("\\x7f", "Backspace \"\" ctrl=false"),
        ("\\r", "Return \"\\r\" ctrl=false"),
        ("\\t", "Tab \"\" ctrl=false"),
        ("\\x04", "Text \"d\" ctrl=true"),
        ("\\x1bx", "None \"x\" ctrl=false meta=true"),
    ]);
}

#[test]
fn a_lone_escape_is_the_escape_key_while_something_wakes_the_wait_every_few_milliseconds() {
    // The view of a run that executes tasks is woken by whatever they print; the wait for the rest of a sequence is counted
    // from when the `ESC` arrived, not from the start of each wait, or `Esc` (the way out of the input mode) never came.
    let steps = vec![
        Step::wait("ready"),
        Step::send("\\x1b"),
        Step::wait("key Escape"),
        // And the key after it is a key of its own, not an `Alt` key made with the `ESC` before.
        Step::send("x"),
        Step::wait("key Text \"x\" ctrl=false meta=false"),
        Step::send("q"),
    ];
    let Some(run) = screen("echo-busy", &Setup::default(), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
}

#[test]
fn keys_are_read_before_the_wake_up_while_it_is_readable_all_the_time_and_ctrl_c_still_leaves() {
    // `echo-flood` never empties the descriptor the wait is woken through: it is readable at every call, as the wake-ups of a task
    // that prints are while the view takes longer than the gap between two of them. The keys must not wait behind it.
    let mut steps = vec![Step::wait("ready")];

    for _ in 0..20 {
        steps.push(Step::send("a"));
        steps.push(Step::sleep(0.02));
    }

    steps.push(Step::wait("key Text \"a\""));
    steps.push(Step::send("\\x03"));

    let Some(run) = screen("echo-flood", &Setup::default(), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
}

#[test]
fn an_alt_key_that_looks_like_the_start_of_a_string_is_typed_once_nothing_follows_it() {
    let steps = vec![
        Step::wait("ready"),
        Step::send("\\x1b]"),
        Step::wait("key None \"]\""),
        Step::send("\\x1bP"),
        Step::wait("key None \"P\""),
        Step::send("q"),
    ];
    let Some(run) = screen("echo", &Setup::default(), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
}

#[test]
fn the_keys_of_one_read_are_one_input_and_a_sequence_split_across_reads_is_one_key() {
    let steps = vec![
        Step::wait("ready"),
        // Two letters in one write are one text; a letter and an arrow are two keys.
        Step::send("ab"),
        Step::wait("key None \"ab\""),
        Step::send("x\\x1b[B"),
        Step::wait("key Down"),
        // `ESC [ B` cut at every byte, with a gap shorter than the wait a lone ESC gets.
        Step::send_split(&["\\x1b", "[", "D"]),
        Step::wait("key Left"),
        // A lone ESC is the Esc key once the wait is over.
        Step::send("\\x1b"),
        Step::wait("key Escape"),
        Step::send("q"),
    ];
    let Some(run) = screen("echo", &Setup::default(), steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
}

#[test]
fn replies_to_the_colour_queries_do_not_swallow_the_keys_around_them() {
    // A reply cut inside its string, then a key in the next write, then a whole reply: the key is the only input.
    let steps = vec![
        Step::wait("ready"),
        Step::osc_reply(9),
        Step::sleep(0.1),
        Step::send("\\x1b[A"),
        Step::wait("key Up"),
        Step::osc_reply(0),
        Step::sleep(0.1),
        Step::send("q"),
    ];
    let setup = Setup { answer_queries: true, ..Setup::default() };
    let Some(run) = screen("echo", &setup, steps) else { return };

    assert_eq!(run.status, 0, "{:?}", run.terminal);
    assert_restored(&run);
}

// ---------------------------------------------------------------------------------------------- the tasks of a view

/// The pid a task wrote to `file`, once it has.
fn pid_of(file: &Path) -> Option<i32> {
    for _ in 0..100 {
        if let Some(pid) = std::fs::read_to_string(file).ok().and_then(|text| text.trim().parse().ok()) {
            return Some(pid);
        }

        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    None
}

/// Waits (up to `seconds`) for the group of `pid` to be gone.
fn group_gone(pid: i32, seconds: u64) -> bool {
    for _ in 0..seconds * 20 {
        if !group_alive(pid) {
            return true;
        }

        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    false
}

fn child_setup(file: &Path, trap: bool) -> Setup {
    let mut setup = Setup::default();

    setup.env.push(("TTY_CHILD_FILE".to_owned(), file.to_string_lossy().into_owned()));

    if trap {
        setup.env.push(("TTY_CHILD_TRAP".to_owned(), "1".to_owned()));
    }

    setup
}

fn child_file(tag: &str) -> PathBuf {
    let file = std::env::temp_dir().join(format!("vis-screen-child-{}-{tag}", std::process::id()));

    let _ = std::fs::remove_file(&file);

    file
}

#[test]
fn every_signal_and_a_panic_stop_the_task_groups_of_the_view_before_the_process_ends() {
    for (name, expected) in [("INT", 1), ("TERM", 1), ("HUP", SIGHUP), ("QUIT", SIGQUIT)] {
        let file = child_file(name);
        let steps = vec![Step::wait("ready"), Step::sleep(0.5), Step::signal(name)];
        let Some(run) = screen("child", &child_setup(&file, false), steps) else { return };

        assert_eq!(run.status, expected, "{name}");
        assert_restored(&run);

        let pid = pid_of(&file).unwrap_or_else(|| panic!("{name}: the task never started"));

        assert!(group_gone(pid, 3), "{name}: the task's group {pid} is still alive");
    }

    let file = child_file("panic");
    let Some(run) = screen("child-panic", &child_setup(&file, false), vec![]) else { return };

    assert_eq!(run.status, 101);
    assert_restored(&run);

    let pid = pid_of(&file).expect("the task started");

    assert!(group_gone(pid, 3), "the task's group {pid} is still alive after a panic");
}

#[test]
fn a_task_that_ignores_sigterm_is_killed_after_the_grace_period_and_the_exit_is_not_held_longer() {
    let file = child_file("trap");
    let began = std::time::Instant::now();
    let steps = vec![Step::wait("ready"), Step::sleep(0.5), Step::signal("TERM")];
    let Some(run) = screen("child", &child_setup(&file, true), steps) else { return };

    assert_eq!(run.status, 1);
    assert_restored(&run);

    let pid = pid_of(&file).expect("the task started");

    assert!(group_gone(pid, 1), "SIGKILL has come by the time the process ended");
    assert!(began.elapsed() < std::time::Duration::from_secs(15), "{:?}", began.elapsed());
}

#[test]
fn a_second_signal_while_the_first_is_handled_does_not_cut_the_sweep_short() {
    let file = child_file("twice");
    // Both at once, as a launcher that passes on a signal and the terminal's own copy do.
    let steps = vec![Step::wait("ready"), Step::sleep(0.5), Step::signal("TERM"), Step::signal("INT")];
    let Some(run) = screen("child", &child_setup(&file, true), steps) else { return };

    assert_eq!(run.status, 1);
    assert_restored(&run);

    let pid = pid_of(&file).expect("the task started");

    assert!(group_gone(pid, 1), "the task that ignores SIGTERM was killed before the process ended");
}

#[test]
fn a_panic_on_another_thread_gives_the_terminal_back_ends_the_process_and_stops_the_drawing() {
    let Some(run) = screen("panic-elsewhere", &Setup::default(), vec![Step::sleep(1.0)]) else { return };

    assert_eq!(run.status, 101, "{:?}", run.terminal);
    assert!(run.main.iter().any(|line| line.contains("elsewhere panic")), "{:?}", run.main);
    assert_restored(&run);

    let left = run.terminal.rfind("\x1b[?1049l").unwrap();

    assert!(
        !run.terminal[left..].contains("\x1b[?2026h"),
        "no frame is drawn after the terminal was given back: {:?}",
        &run.terminal[left..]
    );
}

#[test]
fn text_made_of_escape_sequences_control_characters_and_wide_glyphs_is_drawn_as_text_and_never_as_a_command() {
    let Some(run) = screen(
        "hostile",
        &Setup::default(),
        vec![Step::wait("ready 80x24"), Step::snapshot("up"), Step::send("x").then_wait("key"), Step::send("q")],
    ) else {
        return;
    };
    let end = run.terminal.rfind("\x1b[?1049l").unwrap_or(run.terminal.len());
    let drawn = &run.terminal[..end];

    assert_eq!(run.status, 0);
    assert_restored(&run);
    assert_eq!(run.alt_entered, 1, "the screen switch in the text did not reach the terminal");
    assert_eq!(run.alt_left, 1);
    assert_eq!(drawn.matches("\x1b[?1049h").count(), 1);
    assert!(!drawn.contains("\x1b[?1000h") && !drawn.contains("\x1b[2J"), "{drawn:?}");
    assert!(!drawn.contains("\x1b]0;hijacked"), "no title but the view's own");
    assert!(
        !drawn.contains('\u{9b}') && !drawn.contains('\u{85}') && !drawn.contains('\x08') && !drawn.contains('\x7f')
    );
    assert!(!drawn.contains("\x1b[31mnot"), "colours in the text are text");
    assert_eq!(
        drawn.matches('\x07').count(),
        1 + 19,
        "the title and the 19 colour queries end in BEL, and nothing else does"
    );
    assert!(run.snapshots["up"]["screen"].as_str().unwrap().contains("after"));
}
