//! The inline-terminal spike (`src/tty/`, driven through `examples/tty_spike.rs`) against a real pseudo-terminal:
//! the terminal must be exactly as it was found after every way the widgets can end (a result, a stop, a panic, SIGINT,
//! SIGTERM, SIGHUP), and a stream that is not a terminal must get plain text.
//!
//! The pty comes from `python3`'s `pty` module, the same way `__tests__/native/stdin-terminal.ts` gets one for the gate
//! tests: std cannot open one and `libc::openpty` would need `-lutil` on Linux. The script also plays the terminal's part:
//! it answers the cursor-position query (`ESC [ 6 n`) like a terminal does, types keys, sends signals, and compares the
//! terminal settings (`termios`) of the pty before and after the child ran. The tests skip, with a note, where `python3`
//! is missing.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use serde::Deserialize;

const SCRIPT: &str = r#"
import fcntl, json, os, pty, select, signal, struct, subprocess, sys, tempfile, termios, time


class Screen:
    """Just enough of a terminal to see what ends up on the screen: cursor moves, clears, text, scrolling."""

    def __init__(self, rows, columns, row):
        self.rows, self.columns = rows, columns
        self.grid = [[" "] * columns for _ in range(rows)]
        self.row, self.column = row, 0
        self.state = ""
        self.decoder = __import__("codecs").getincrementaldecoder("utf-8")("replace")

    def line_feed(self):
        if self.row == self.rows - 1:
            self.grid.pop(0)
            self.grid.append([" "] * self.columns)
        else:
            self.row += 1

    def feed(self, data):
        """Returns the cursor position (row, column; one-based) at each `ESC [ 6 n` in `data`."""
        queries = []
        for char in self.decoder.decode(data):
            if self.state == "":
                if char == "\x1b":
                    self.state = "esc"
                elif char == "\r":
                    self.column = 0
                elif char == "\n":
                    self.line_feed()
                elif char == "\b":
                    self.column = max(0, self.column - 1)
                elif char >= " ":
                    if self.column < self.columns:
                        self.grid[self.row][self.column] = char
                    self.column = min(self.column + 1, self.columns)
            elif self.state == "esc":
                self.state = "csi:" if char == "[" else ""
            else:
                if char.isdigit() or char in ";?":
                    self.state += char
                    continue
                params = self.state[4:].lstrip("?")
                numbers = [int(part) if part else 0 for part in params.split(";")] if params else []
                first = numbers[0] if numbers and numbers[0] else 1
                self.state = ""
                if char in "Hf":
                    self.row = min(self.rows - 1, max(0, (numbers[0] if numbers and numbers[0] else 1) - 1))
                    self.column = min(self.columns - 1, max(0, (numbers[1] if len(numbers) > 1 and numbers[1] else 1) - 1))
                elif char == "A":
                    self.row = max(0, self.row - first)
                elif char == "B":
                    self.row = min(self.rows - 1, self.row + first)
                elif char == "C":
                    self.column = min(self.columns - 1, self.column + first)
                elif char == "D":
                    self.column = max(0, self.column - first)
                elif char == "G":
                    self.column = min(self.columns - 1, first - 1)
                elif char == "K":
                    mode = numbers[0] if numbers else 0
                    low, high = (self.column, self.columns) if mode == 0 else (0, self.columns) if mode == 2 else (0, self.column + 1)
                    self.grid[self.row][low:high] = [" "] * (high - low)
                elif char == "J":
                    mode = numbers[0] if numbers else 0
                    if mode == 0:
                        self.grid[self.row][self.column:] = [" "] * (self.columns - self.column)
                        for index in range(self.row + 1, self.rows):
                            self.grid[index] = [" "] * self.columns
                    elif mode == 2:
                        self.grid = [[" "] * self.columns for _ in range(self.rows)]
                elif char == "n" and numbers == [6]:
                    queries.append((self.row + 1, self.column + 1))
        return queries

    def text(self):
        return [line for line in ("".join(row).rstrip() for row in self.grid) if line]

options = json.loads(sys.argv[1])
master, slave = pty.openpty()
rows, columns = options["size"]
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))
def settings():
    # PENDIN is set by the kernel itself when the mode changes with input pending; it is not a setting.
    value = termios.tcgetattr(slave)
    value[3] &= ~getattr(termios, "PENDIN", 0)
    return value

before = settings()
scratch = tempfile.mkdtemp()
files = {name: os.path.join(scratch, name) for name in ("stdout", "stderr")}
streams = {}
for name in ("stdin", "stdout", "stderr"):
    if name in options["tty"]:
        streams[name] = slave
    elif name == "stdin":
        streams[name] = subprocess.DEVNULL
    else:
        streams[name] = open(files[name], "wb")

# The script, not the child, owns the terminal: a session leader's exit would hang the pty up before the settings could be
# read back. The child gets its own process group, in the foreground, so a typed Ctrl-C reaches it and not the script.
os.setsid()
fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
signal.signal(signal.SIGINT, signal.SIG_IGN)
signal.signal(signal.SIGHUP, signal.SIG_IGN)

def control():
    os.setpgid(0, 0)
    signal.signal(signal.SIGINT, signal.SIG_DFL)
    signal.signal(signal.SIGHUP, signal.SIG_DFL)
    if not options["background"]:
        signal.signal(signal.SIGTTOU, signal.SIG_IGN)
        os.tcsetpgrp(slave, os.getpgrp())
        signal.signal(signal.SIGTTOU, signal.SIG_DFL)

env = dict(os.environ, **options["env"])
child = subprocess.Popen(options["command"], env=env, preexec_fn=control, pass_fds=(slave,), **streams)
output = b""
screen = Screen(max(rows, 1), max(columns, 1), min(options["row"], max(rows, 1)) - 1)
deadline = time.time() + 20
steps = list(options["steps"])
cursor_at = 0
timed_out = False
during = None

def pump(seconds):
    global output
    ready, _, _ = select.select([master], [], [], seconds)
    if ready:
        try:
            chunk = os.read(master, 65536)
        except OSError:
            return False
        if not chunk:
            return False
        output += chunk
        # Play the terminal: answer every cursor-position query with where the cursor is.
        for row, column in screen.feed(chunk):
            os.write(master, b"\x1b[%d;%dR" % (row, column))
    return True

while child.poll() is None:
    if time.time() > deadline:
        timed_out = True
        child.kill()
        break
    pump(0.02)
    if steps and steps[0]["wait_for"].encode() in output[cursor_at:]:
        step = steps.pop(0)
        cursor_at = len(output)
        during = settings()
        if "send" in step:
            os.write(master, step["send"].encode().decode("unicode_escape").encode("latin1"))
        if "signal" in step:
            time.sleep(0.05)
            os.kill(child.pid, getattr(signal, "SIG" + step["signal"]))

status = child.wait()
for _ in range(20):
    if not pump(0.02):
        break
after = settings()

def read(name):
    if name in options["tty"]:
        return ""
    return open(files[name], "rb").read().decode("utf-8", "replace")

shown = output.rfind(b"\x1b[?25h")
hidden = output.rfind(b"\x1b[?25l")
print(json.dumps({
    "status": status,
    "timed_out": timed_out,
    "pending_steps": len(steps),
    "terminal": output.decode("utf-8", "replace"),
    "stdout": read("stdout"),
    "stderr": read("stderr"),
    "screen": screen.text(),
    "changed_during": None if during is None else during != before,
    "termios_restored": before == after,
    "termios_diff": [[i, str(a), str(b)] for i, (a, b) in enumerate(zip(before, after)) if a != b],
    "cursor_visible": hidden <= shown,
}))
"#;

#[derive(Deserialize)]
struct Run {
    /// The child's return code: negative when a signal ended it.
    status: i32,
    timed_out: bool,
    pending_steps: usize,
    /// Everything the child wrote to the pty.
    terminal: String,
    /// What the child wrote to a stdout that was a file (empty when stdout was the terminal).
    stdout: String,
    /// The rows of text on the terminal's screen at the end.
    screen: Vec<String>,
    /// Whether the terminal settings differed from the start at the moment the first step ran (`None`: no step).
    changed_during: Option<bool>,
    termios_restored: bool,
    termios_diff: Vec<(usize, String, String)>,
    /// The last cursor command on the terminal was "show" (or there was none).
    cursor_visible: bool,
}

struct Step {
    wait_for: &'static str,
    send: Option<&'static str>,
    signal: Option<&'static str>,
}

fn send(wait_for: &'static str, keys: &'static str) -> Step {
    Step { wait_for, send: Some(keys), signal: None }
}

fn signal(wait_for: &'static str, name: &'static str) -> Step {
    Step { wait_for, send: None, signal: Some(name) }
}

fn has_python() -> bool {
    Command::new("python3").args(["-c", "import pty, termios"]).status().is_ok_and(|status| status.success())
}

/// The example binary: Cargo builds it with `cargo test`, but not for `cargo test --test tty_pty` alone.
fn example() -> PathBuf {
    static PATH: OnceLock<PathBuf> = OnceLock::new();

    PATH.get_or_init(|| {
        // The binary is a final artifact in the target directory, next to `examples/` (the test executable itself may
        // live in a separate build directory).
        let profile = Path::new(env!("CARGO_BIN_EXE_vis")).parent().unwrap().to_owned();
        let path = profile.join("examples").join(format!("tty_spike{}", std::env::consts::EXE_SUFFIX));

        if !path.exists() {
            let mut build = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));

            build.args([
                "build",
                "--example",
                "tty_spike",
                "--manifest-path",
                concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
            ]);

            if profile.file_name().is_some_and(|name| name == "release") {
                build.arg("--release");
            }

            assert!(build.status().unwrap().success(), "building the tty_spike example failed");
        }

        path
    })
    .clone()
}

/// Runs the example with `tty` of stdin/stdout/stderr on a pty (the others: stdin closed, stdout/stderr captured).
fn run(tty: &[&str], env: &[(&str, &str)], args: &[&str], steps: &[Step]) -> Option<Run> {
    run_with(Setup { rows: 24, columns: 80, background: false }, tty, env, args, steps)
}

/// The terminal's size, and whether the child is in the foreground of it.
struct Setup {
    rows: u16,
    columns: u16,
    background: bool,
}

fn run_with(setup: Setup, tty: &[&str], env: &[(&str, &str)], args: &[&str], steps: &[Step]) -> Option<Run> {
    if !has_python() {
        // A runner without python3 must not turn the whole suite into a silent pass.
        assert!(
            std::env::var_os("CI").is_none_or(|value| value.is_empty()),
            "python3 with the pty module is required in CI"
        );
        eprintln!("skipped: python3 with the pty module is not available");

        return None;
    }

    let mut command = vec![example().to_string_lossy().into_owned()];

    command.extend(args.iter().map(|arg| (*arg).to_owned()));

    let steps: Vec<serde_json::Value> = steps
        .iter()
        .map(|step| {
            let mut value = serde_json::json!({ "wait_for": step.wait_for });

            if let Some(keys) = step.send {
                value["send"] = keys.into();
            }

            if let Some(name) = step.signal {
                value["signal"] = name.into();
            }

            value
        })
        .collect();
    let options = serde_json::json!({
        "command": command,
        "tty": tty,
        "env": env.iter().copied().collect::<std::collections::BTreeMap<_, _>>(),
        "steps": steps,
        "row": 6,
        "size": [setup.rows, setup.columns],
        "background": setup.background,
    });
    let output = Command::new("python3")
        .args(["-I", "-c", SCRIPT, &options.to_string()])
        .stderr(Stdio::inherit())
        .output()
        .unwrap();

    assert!(output.status.success(), "the pty script failed");

    let run: Run = serde_json::from_slice(&output.stdout).unwrap();

    assert!(!run.timed_out, "the child did not finish; terminal output: {:?}", run.terminal);
    assert_eq!(run.pending_steps, 0, "a step never saw its text; terminal output: {:?}", run.terminal);

    Some(run)
}

const ALL: [&str; 3] = ["stdin", "stdout", "stderr"];
/// Environment of a terminal that is not CI, whatever runs these tests.
const TERMINAL: [(&str, &str); 2] = [("TERM", "xterm-256color"), ("CI", "")];
const SIGINT: i32 = -2;
const SIGTERM: i32 = -15;
const SIGHUP: i32 = -1;
const SIGQUIT: i32 = -3;

/// The terminal is as the child found it, and nothing outside the inline region was taken over.
fn assert_restored(run: &Run) {
    assert!(
        run.termios_restored,
        "the terminal settings differ after the run: {:?}; output: {:?}",
        run.termios_diff, run.terminal
    );
    assert!(run.cursor_visible, "the cursor was left hidden; output: {:?}", run.terminal);

    for takeover in ["\x1b[?1049h", "\x1b[?47h", "\x1b[?1000h", "\x1b[?1002h", "\x1b[?1003h", "\x1b[?2004h"] {
        assert!(!run.terminal.contains(takeover), "{takeover:?} was written: {:?}", run.terminal);
    }
}

#[test]
fn a_spinner_on_a_terminal_animates_in_place_and_leaves_its_result_line() {
    let Some(run) = run(&ALL, &TERMINAL, &["spinner", "stdout", "succeed"], &[]) else { return };

    assert_eq!(run.status, 0);
    assert!(run.terminal.contains("⠋") && run.terminal.contains("⠙"), "the frames advance: {:?}", run.terminal);
    assert_eq!(run.screen, ["✓ done"], "one row, updated in place, ends as the result line");
    assert!(
        run.terminal.ends_with("\r\n\x1b[?25h\x1b[?25h"),
        "the result row is ended, then the cursor shown: {:?}",
        run.terminal
    );
    assert_restored(&run);
}

#[test]
fn a_failed_spinner_leaves_a_cross_and_a_stopped_one_leaves_nothing() {
    let Some(failed) = run(&ALL, &TERMINAL, &["spinner", "stdout", "fail"], &[]) else { return };

    assert_eq!(failed.screen, ["✖ failed"]);
    assert_restored(&failed);

    let Some(stopped) = run(&ALL, &TERMINAL, &["spinner", "stdout", "stop"], &[]) else { return };

    assert_eq!(stopped.status, 0);
    assert_eq!(stopped.screen, Vec::<String>::new(), "the spinner row is gone");
    assert_restored(&stopped);
}

#[test]
fn a_spinner_on_stderr_asks_the_cursor_position_on_stderr_not_into_redirected_stdout() {
    // The widget draws to stderr (a terminal); stdout is a file. crossterm's own query would have written into it.
    let Some(run) = run(&["stderr"], &TERMINAL, &["spinner", "stderr", "succeed"], &[]) else { return };

    assert_eq!(run.status, 0);
    assert_eq!(run.stdout, "", "nothing may reach the redirected stdout");
    assert_eq!(run.screen, ["✓ done"]);
    assert_restored(&run);
}

#[test]
fn a_spinner_killed_by_sigint_restores_the_cursor_and_still_dies_of_sigint() {
    let Some(run) = run(&ALL, &TERMINAL, &["spinner", "stdout", "hang"], &[signal("⠋", "INT")]) else { return };

    assert_eq!(run.changed_during, Some(false), "a spinner leaves the terminal cooked between frames");
    assert_eq!(run.status, SIGINT, "the default action must still end the process");
    assert_restored(&run);
}

#[test]
fn a_typed_ctrl_c_on_a_spinner_is_a_sigint_too() {
    let Some(run) = run(&ALL, &TERMINAL, &["spinner", "stdout", "hang"], &[send("⠋", "\\x03")]) else { return };

    assert_eq!(run.status, SIGINT);
    assert_restored(&run);
}

#[test]
fn a_spinner_ended_by_sigterm_sighup_or_sigquit_restores_the_cursor() {
    for (name, expected) in [("TERM", SIGTERM), ("HUP", SIGHUP), ("QUIT", SIGQUIT)] {
        let Some(run) = run(&ALL, &TERMINAL, &["spinner", "stdout", "hang"], &[signal("⠋", name)]) else { return };

        assert_eq!(run.status, expected);
        assert_restored(&run);
    }
}

#[test]
fn a_panic_while_a_spinner_runs_restores_the_cursor_before_the_message() {
    let Some(run) = run(&ALL, &TERMINAL, &["spinner", "stdout", "panic"], &[]) else { return };

    assert_eq!(run.status, 101);
    assert!(run.terminal.contains("spike panic"), "{:?}", run.terminal);
    assert_restored(&run);

    let message = run.terminal.find("spike panic").unwrap();
    let before = &run.terminal[..message];

    assert!(
        before.rfind("\x1b[?25h") > before.rfind("\x1b[?25l"),
        "the cursor must be shown before the panic message is written: {:?}",
        run.terminal
    );
}

#[test]
fn raw_mode_is_undone_on_return_panic_and_every_signal() {
    // Raw mode is on for the whole life of the child, so `termios_restored` proves the undo.
    let hang = |name| run(&ALL, &TERMINAL, &["raw", "stderr", "hang"], &[signal("raw", name)]);

    for (name, expected) in [("INT", SIGINT), ("TERM", SIGTERM), ("HUP", SIGHUP)] {
        let Some(run) = hang(name) else { return };

        assert_eq!(run.changed_during, Some(true), "{name}: the session must have put the terminal in raw mode");
        assert_eq!(run.status, expected, "{name}");
        assert_restored(&run);
    }

    let Some(panicked) = run(&ALL, &TERMINAL, &["raw", "stderr", "panic"], &[]) else { return };

    assert_eq!(panicked.status, 101);
    assert!(panicked.terminal.contains("spike panic in raw mode"), "{:?}", panicked.terminal);
    assert_restored(&panicked);
}

#[test]
fn the_prompt_answers_like_the_node_prompt() {
    let cases = [
        ("y\\r", "n", "answer=Yes"),
        ("YES\\r", "n", "answer=Yes"),
        (" yes \\r", "n", "answer=Yes"),
        ("\\r", "n", "answer=No"),
        ("\\r", "y", "answer=Yes"),
        ("n\\r", "y", "answer=No"),
        ("maybe\\r", "y", "answer=No"),
        ("yex\\x7fs\\r", "n", "answer=Yes"),
        ("y\\n", "n", "answer=Yes"),
        ("yex\\x08s\\r", "n", "answer=Yes"),
        ("\\x03", "n", "answer=Interrupted"),
        ("\\x04", "n", "answer=Eof"),
    ];

    for (keys, default, expected) in cases {
        let Some(run) = run(&ALL, &TERMINAL, &["confirm", "stderr", default], &[send("Continue?", keys)]) else {
            return;
        };

        assert_eq!(run.status, 0, "{keys:?}");
        assert!(run.terminal.contains(expected), "{keys:?} should give {expected}: {:?}", run.terminal);
        assert_restored(&run);
    }
}

#[test]
fn the_prompt_shows_what_is_typed_and_stays_on_screen() {
    let Some(run) = run(&ALL, &TERMINAL, &["confirm", "stderr", "n"], &[send("Continue?", "yes\\r")]) else { return };

    assert_eq!(
        run.screen,
        ["Continue? (y/N) yes", "answer=Yes"],
        "the question and the typed line stay, the cursor row is below them"
    );
    assert_restored(&run);
}

#[test]
fn a_prompt_on_stderr_leaves_a_redirected_stdout_to_its_own_data() {
    // stdin and stderr are the terminal; stdout is a file that holds only the program's output.
    let Some(run) = run(&["stdin", "stderr"], &TERMINAL, &["confirm", "stderr", "n"], &[send("Continue?", "y\\r")])
    else {
        return;
    };

    assert_eq!(run.stdout, "answer=Yes\n");
    assert_restored(&run);
}

#[test]
fn a_terminal_too_small_for_the_question_gets_the_plain_prompt() {
    // 20 columns cannot hold the question and an answer on one inline row; 0x0 is a pty that never got a size.
    for (rows, columns) in [(24, 20), (0, 0)] {
        let setup = Setup { rows, columns, background: false };
        let Some(run) = run_with(setup, &ALL, &TERMINAL, &["confirm", "stderr", "n"], &[send("Continue?", "y\\r")])
        else {
            return;
        };

        assert!(!run.terminal.contains("\x1b[6n"), "{rows}x{columns}: no cursor query: {:?}", run.terminal);
        assert!(run.terminal.contains("Continue? (y/N) "), "{rows}x{columns}: {:?}", run.terminal);
        assert!(run.terminal.contains("answer=Yes"), "{rows}x{columns}: {:?}", run.terminal);
        assert_restored(&run);
    }
}

#[test]
fn a_background_job_gets_plain_text_and_is_not_stopped() {
    // A background process group that touches the terminal settings is stopped by SIGTTOU.
    let setup = Setup { rows: 24, columns: 80, background: true };
    let Some(run) = run_with(setup, &ALL, &TERMINAL, &["spinner", "stdout", "succeed"], &[]) else { return };

    assert_eq!(run.status, 0);
    assert_eq!(run.terminal, "✓ done\r\n");
    assert_restored(&run);
}

#[test]
fn a_terminal_that_is_dumb_or_in_ci_gets_plain_text() {
    for environment in [[("TERM", "dumb"), ("CI", "")], [("TERM", "xterm"), ("CI", "true")]] {
        let Some(run) = run(&ALL, &environment, &["spinner", "stdout", "succeed"], &[]) else { return };

        assert_eq!(run.terminal, "✓ done\r\n", "{environment:?}");
        assert_restored(&run);
    }
}

fn plain(args: &[&str], stdin: &[u8], env: &[(&str, &str)]) -> std::process::Output {
    use std::io::Write;

    let mut child = Command::new(example())
        .args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    child.stdin.take().unwrap().write_all(stdin).unwrap();

    child.wait_with_output().unwrap()
}

#[test]
fn without_a_terminal_a_spinner_prints_one_plain_line_or_nothing() {
    let done = plain(&["spinner", "stdout", "succeed"], b"", &[]);

    assert_eq!(String::from_utf8_lossy(&done.stdout), "✓ done\n");
    assert!(done.stderr.is_empty());

    let failed = plain(&["spinner", "stderr", "fail"], b"", &[]);

    assert_eq!(String::from_utf8_lossy(&failed.stderr), "✖ failed\n");
    assert!(failed.stdout.is_empty());

    let stopped = plain(&["spinner", "stdout", "stop"], b"", &[]);

    assert!(stopped.stdout.is_empty() && stopped.stderr.is_empty());
}

#[test]
fn without_a_terminal_the_prompt_reads_one_line_and_never_answers_at_end_of_input() {
    for (input, default, expected) in [
        ("yes\n", "n", "answer=Yes\n"),
        ("Y\r\n", "n", "answer=Yes\n"),
        ("\n", "n", "answer=No\n"),
        ("\n", "y", "answer=Yes\n"),
        ("nope\n", "y", "answer=No\n"),
        ("", "n", "answer=Eof\n"),
        ("y", "n", "answer=Eof\n"),
    ] {
        let output = plain(&["confirm", "stderr", default], input.as_bytes(), &[]);

        assert_eq!(String::from_utf8_lossy(&output.stdout), expected, "{input:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            format!("Continue? ({}) ", if default == "y" { "Y/n" } else { "y/N" }),
            "the question is written without a newline, to stderr"
        );
    }
}

#[test]
fn a_closed_stdout_is_an_error_not_a_panic() {
    let mut child = Command::new(example())
        .args(["spinner", "stdout", "succeed"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // The spinner prints only when it finishes, a fraction of a second from now.
    drop(child.stdout.take());

    let output = child.wait_with_output().unwrap();

    assert_eq!(output.status.code(), Some(4), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Broken pipe"));
}
