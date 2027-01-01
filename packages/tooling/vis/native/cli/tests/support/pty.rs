//! The pty helpers the full-screen view tests share: the Python driver (`pty_driver.py`) and the Rust side that starts it
//! and reads what it reports. Included by `tests/screen_pty.rs` and `tests/run_view_pty.rs` with `#[path]`.

#![allow(dead_code)]

use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde::Deserialize;

const DRIVER: &str = include_str!("pty_driver.py");

#[derive(Deserialize)]
pub struct Run {
    /// The child's return code: negative when a signal ended it.
    pub status: i32,
    pub timed_out: bool,
    /// Everything the child wrote to the pty.
    pub terminal: String,
    /// The rows of the alternate screen at the end of the run, and the text of the normal screen (what scrolled off, then
    /// the rows that are not empty).
    pub alt_screen: Vec<String>,
    pub main: Vec<String>,
    pub in_alt_at_end: bool,
    pub alt_entered: u32,
    pub alt_left: u32,
    pub cursor_visible: bool,
    pub title: Option<String>,
    pub snapshots: std::collections::BTreeMap<String, serde_json::Value>,
    /// The milliseconds the driver left, after the child had read a part of a cut key or reply, before it wrote the next one.
    #[serde(default)]
    pub split_gaps_ms: Vec<f64>,
    /// Whether the settings are as the child found them; `None` where the terminal could not be read any more (the master
    /// was closed, and Linux then refuses to read the slave).
    pub termios_restored: Option<bool>,
    /// What the child wrote to a stdout that was not the terminal.
    #[serde(default)]
    pub stdout: String,
    pub termios_diff: Vec<(usize, String, String)>,
}

#[derive(Clone)]
pub struct Step(serde_json::Value);

impl Step {
    pub fn wait(text: &str) -> Self {
        Step(serde_json::json!({ "wait": text }))
    }

    pub fn wait_raw(text: &str) -> Self {
        Step(serde_json::json!({ "wait_raw": text }))
    }

    pub fn send(keys: &str) -> Self {
        Step(serde_json::json!({ "send": keys }))
    }

    /// Writes each part on its own, a few milliseconds apart: a key sequence cut across reads.
    pub fn send_split(parts: &[&str]) -> Self {
        Step(serde_json::json!({ "send_split": parts }))
    }

    pub fn signal(name: &str) -> Self {
        Step(serde_json::json!({ "signal": name }))
    }

    pub fn resize(rows: u16, columns: u16) -> Self {
        Step(serde_json::json!({ "resize": [rows, columns] }))
    }

    /// Creates the file (a gate that a task waits for), once the step's own waits have passed.
    pub fn touch(path: &std::path::Path) -> Self {
        Step(serde_json::json!({ "touch": path }))
    }

    pub fn sleep(seconds: f64) -> Self {
        Step(serde_json::json!({ "sleep": seconds }))
    }

    pub fn close_master() -> Self {
        Step(serde_json::json!({ "close_master": true }))
    }

    pub fn snapshot(name: &str) -> Self {
        Step(serde_json::json!({ "snapshot": name }))
    }

    pub fn osc_reply(cut: u32) -> Self {
        Step(serde_json::json!({ "osc_reply": true, "osc_cut": cut }))
    }

    /// The step with a wait for text that follows its action: `Step::resize(30, 100).then_wait("ready 100x30")`.
    pub fn then_wait(mut self, wait: &str) -> Self {
        self.0["then_wait"] = wait.into();

        self
    }
}

pub struct Setup {
    pub rows: u16,
    pub columns: u16,
    pub env: Vec<(String, String)>,
    /// The child gets `env` and nothing of this process's environment.
    pub clean_env: bool,
    pub cwd: Option<PathBuf>,
    pub answer_queries: bool,
    pub ignore_hup: bool,
    pub tty: Vec<&'static str>,
}

impl Default for Setup {
    fn default() -> Self {
        Setup {
            rows: 24,
            columns: 80,
            env: vec![("TERM".into(), "xterm-256color".into()), ("CI".into(), String::new())],
            clean_env: false,
            cwd: None,
            answer_queries: false,
            ignore_hup: false,
            tty: vec!["stdin", "stdout", "stderr"],
        }
    }
}

fn has_python() -> bool {
    Command::new("python3").args(["-c", "import pty, termios"]).status().is_ok_and(|status| status.success())
}

/// The most often a run is made again because the driver was stalled between the parts of a cut key or reply.
const ATTEMPTS: usize = 3;

/// Runs the steps against the command on a pty. A run in which the driver left more than a few milliseconds between the
/// child reading a part of a cut key or reply and writing the next (a stall of a loaded host) did not give the child the
/// input the steps name: such a run, and only such a run, is made again, up to [`ATTEMPTS`] times in all.
pub fn run_driver(setup: &Setup, command: &[String], steps: Vec<Step>) -> Option<Run> {
    let mut attempt = 1;

    let run = loop {
        let run = drive(setup, command, steps.clone())?;

        if run.splits_held() || attempt == ATTEMPTS {
            break run;
        }

        eprintln!(
            "the driver was stalled between cut writes ({:?} ms): run {attempt} is made again",
            run.split_gaps_ms
        );
        attempt += 1;
    };

    assert!(
        !run.timed_out,
        "the child did not finish, or a wait never saw its text: {:?}; terminal output: {:?}; gaps after the child's reads, in ms: {:?}",
        run.snapshots, run.terminal, run.split_gaps_ms
    );

    Some(run)
}

/// One run of the driver, as it ended.
fn drive(setup: &Setup, command: &[String], steps: Vec<Step>) -> Option<Run> {
    if !has_python() {
        // A runner without python3 must not turn the whole suite into a silent pass.
        assert!(
            std::env::var_os("CI").is_none_or(|value| value.is_empty()),
            "python3 with the pty module is required in CI"
        );
        eprintln!("skipped: python3 with the pty module is not available");

        return None;
    }

    let options = serde_json::json!({
        "command": command,
        "cwd": setup.cwd,
        "env": setup.env.iter().cloned().collect::<std::collections::BTreeMap<_, _>>(),
        "clean_env": setup.clean_env,
        "size": [setup.rows, setup.columns],
        "steps": steps.into_iter().map(|step| step.0).collect::<Vec<_>>(),
        "answer_queries": setup.answer_queries,
        "ignore_hup": setup.ignore_hup,
        "tty": setup.tty,
        "timeout": 40,
    });
    let output = Command::new("python3")
        .args(["-I", "-c", DRIVER, &options.to_string()])
        .stderr(Stdio::inherit())
        .output()
        .unwrap();

    assert!(output.status.success(), "the pty driver failed");

    Some(serde_json::from_slice(&output.stdout).unwrap())
}

impl Run {
    /// Whether the driver wrote every part of a cut key or reply within a few milliseconds of the child reading the one before,
    /// well inside the 20 ms a lone ESC waits for the rest of a sequence (`ESCAPE_WAIT` in `tty/input.rs`).
    pub fn splits_held(&self) -> bool {
        self.split_gaps_ms.iter().all(|gap| *gap < 15.0)
    }
}

/// The terminal is as the child found it, back on the normal screen, and the alternate screen was left exactly once.
pub fn assert_restored(run: &Run) {
    assert!(
        run.termios_restored == Some(true),
        "the terminal settings differ after the run or could not be read: {:?}; output: {:?}",
        run.termios_diff,
        run.terminal
    );
    assert!(run.cursor_visible, "the cursor was left hidden; output: {:?}", run.terminal);
    assert!(!run.in_alt_at_end, "the run ended on the alternate screen; output: {:?}", run.terminal);
    assert_eq!(run.alt_entered, 1, "{:?}", run.terminal);
    assert_eq!(run.terminal.matches("\x1b[?1049l").count(), 1, "one leave, however it ended: {:?}", run.terminal);

    for takeover in ["\x1b[?1000h", "\x1b[?1002h", "\x1b[?1003h", "\x1b[?2004h", "\x1b[?47h"] {
        assert!(!run.terminal.contains(takeover), "{takeover:?} was written: {:?}", run.terminal);
    }
}

/// The processes of the system as `(pid, process group, state)`, from `ps` (the same flags answer on Linux and macOS).
fn processes() -> Vec<(i32, i32, String)> {
    let output = Command::new("ps").args(["-A", "-o", "pid=,pgid=,stat="]).output().expect("ps runs");

    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();

            Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?, fields.next()?.to_owned()))
        })
        .collect()
}

/// Whether the process is there and doing something: a zombie, which a parent that never waits (the init of a container)
/// leaves behind, is gone as far as a test is concerned.
pub fn process_alive(pid: i32) -> bool {
    processes().iter().any(|(found, _, state)| *found == pid && !state.starts_with('Z'))
}

/// The same for any process of the group.
pub fn group_alive(pgid: i32) -> bool {
    processes().iter().any(|(_, group, state)| *group == pgid && !state.starts_with('Z'))
}
