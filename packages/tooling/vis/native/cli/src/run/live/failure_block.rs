//! The block Node's panel puts in front of a failed task's output (`src/tui/failure-render.ts`): `✖ Name: message`, the location,
//! a code frame of the source (through its source map), the stack, a rule, then the output.
//!
//! It reads source files and source maps and parses stacks, so it is not ported: the binary runs Node's own function. A task that
//! has failed with text that holds a JavaScript error with `at` frames is handed to the Node CLI's internal entry
//! (`vis __render-failure`: the text on standard input, the rendered text on standard output) on a thread of its own. The view
//! never waits for it: the panel shows the output as it is until the answer arrives, and goes on showing it when no answer
//! comes (Node cannot start, fails, answers after [`LIMIT`], or answers what it was given). The exit summary prints the raw
//! output in Node, and here (the text of the panel is the only one that changes).
//!
//! **No process is left behind.** The entry runs in a group of its own that the process records ([`crate::tty::children`]), so
//! a signal, a panic and the tail of a run stop it with the tasks; a job that is dropped (a rerun replaces the scheduler) or
//! cancelled (the view is over) stops its entry; and the thread kills it at [`LIMIT`].
//!
//! **Which answers are used.** A result carries the row, the generation of the request and the text it was made for; the
//! view applies it only if the row has not started again (a retry bumps the generation, a rerun makes a new renderer) and still
//! holds that text.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::tty::children;

/// How long the entry may take (the start of Node and the rendering) before it is stopped.
const LIMIT: Duration = Duration::from_secs(10);

/// The most text that is handed over: more than the output buffer of a task holds.
const MAX_INPUT: usize = 4 * 1024 * 1024;

/// How much the block may add to the text it comes with. A source line is printed whole, so an answer past this is a file this view
/// does not want to lay out: the output is shown as it is.
const MAX_BLOCK: u64 = 1024 * 1024;

/// The answer to one request.
pub(super) struct Rendered {
    pub(super) row: usize,
    pub(super) generation: u64,
    /// The text the request was made for.
    pub(super) raw: String,
    /// What Node's function made of it.
    pub(super) text: String,
}

/// The jobs of one scheduler: at most one runs at a time, and only for the task whose output the panel would show.
pub(super) struct Renderer {
    sender: mpsc::Sender<Rendered>,
    receiver: mpsc::Receiver<Rendered>,
    generation: Vec<u64>,
    /// Whether a request was made for the row's present text (it is made once, whatever comes of it).
    asked: Vec<bool>,
    /// A job is running.
    busy: Arc<AtomicBool>,
    /// The process groups of the entries that run now, so that dropping or cancelling the renderer stops them.
    running: Arc<Mutex<Running>>,
}

/// What `cancel` and the jobs share, under one lock: a job that has not recorded its entry yet finds the renderer cancelled when it
/// does, and stops it itself.
#[derive(Default)]
struct Running {
    cancelled: bool,
    groups: Vec<u32>,
}

impl Renderer {
    pub(super) fn new(rows: usize) -> Renderer {
        let (sender, receiver) = mpsc::channel();

        Renderer {
            sender,
            receiver,
            generation: vec![0; rows],
            asked: vec![false; rows],
            busy: Arc::new(AtomicBool::new(false)),
            running: Arc::new(Mutex::new(Running::default())),
        }
    }

    /// `row` starts again: an answer for what it held before is no answer any more, and its next failure asks again.
    pub(super) fn forget(&mut self, row: usize) {
        self.generation[row] += 1;
        self.asked[row] = false;
    }

    /// Whether a request for `row` can be made now.
    pub(super) fn wants(&self, row: usize) -> bool {
        !self.asked[row] && !self.busy.load(Ordering::Acquire)
    }

    /// Asks for the block of a task that has failed with `raw`, when `raw` holds a JavaScript error with frames. Once for
    /// each text of a row: an entry that fails or answers nothing new is not asked again.
    pub(super) fn request(&mut self, row: usize, raw: &str) {
        self.asked[row] = true;

        if raw.len() > MAX_INPUT || !has_javascript_error(raw) {
            return;
        }

        self.generation[row] += 1;
        self.busy.store(true, Ordering::Release);

        let (sender, running, busy, generation, raw) = (
            self.sender.clone(),
            Arc::clone(&self.running),
            Arc::clone(&self.busy),
            self.generation[row],
            raw.to_owned(),
        );

        // The thread that draws handles the signals: the thread of a job must not take one.
        let started = std::thread::Builder::new().name("failure-block".into()).spawn(move || {
            super::exec::block_view_signals();

            let answer = render(&raw, &running).filter(|text| text != &raw);

            if let Some(text) = answer {
                let _ = sender.send(Rendered { row, generation, raw, text });
            }

            busy.store(false, Ordering::Release);
            super::exec::wake();
        });

        if started.is_err() {
            self.busy.store(false, Ordering::Release);
        }
    }

    /// Whether `answer` is still the one the row waits for.
    pub(super) fn is_current(&self, answer: &Rendered) -> bool {
        self.generation[answer.row] == answer.generation
    }

    /// The answers that have come in.
    pub(super) fn answers(&self) -> Vec<Rendered> {
        self.receiver.try_iter().collect()
    }

    /// Stops every entry that still runs.
    pub(super) fn cancel(&self) {
        if let Ok(mut running) = self.running.lock() {
            running.cancelled = true;

            for pid in running.groups.drain(..) {
                children::kill_group(pid);
            }
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Runs the entry on `raw` and returns what it wrote, `None` when it could not be started, failed, took longer than
/// [`LIMIT`] or wrote something that is no text.
fn render(raw: &str, running: &Mutex<Running>) -> Option<String> {
    let entry = std::env::var_os("VIS_FALLBACK_ENTRY").filter(|entry| !entry.is_empty())?;

    if running.lock().ok()?.cancelled {
        return None;
    }

    let mut child = Command::new(crate::process::node_program())
        .arg(entry)
        .arg("__render-failure")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // A group of its own, led by the entry: one `kill` reaches everything it started.
        .process_group(0)
        .spawn()
        .ok()?;
    let pid = child.id();

    if !children::register(pid) {
        children::kill_group(pid);
        let _ = child.wait();

        return None;
    }

    {
        // Under the lock `cancel` takes: either it has run (this entry is stopped here) or it will find the group recorded.
        let mut running = running.lock().ok()?;

        if running.cancelled {
            children::kill_group(pid);
            let _ = child.wait();
            children::unregister(pid);

            return None;
        }

        running.groups.push(pid);
    }

    let mut stdin = child.stdin.take()?;
    let mut stdout = child.stdout.take()?;
    let (done, watch) = mpsc::channel::<()>();
    let text = std::thread::scope(|scope| {
        // The input goes in on a thread of its own: an entry that writes before it has read everything would otherwise wait for
        // this one, which waits for it.
        scope.spawn(move || {
            let _ = stdin.write_all(raw.as_bytes());
        });
        // The limit: the group is stopped when the answer has not come by then (which ends the read below).
        scope.spawn(move || {
            if watch.recv_timeout(LIMIT).is_err() {
                children::kill_group(pid);
            }
        });

        let mut answer = Vec::new();
        let limit = raw.len() as u64 + MAX_BLOCK;
        let read = (&mut stdout).take(limit + 1).read_to_end(&mut answer);

        let _ = done.send(());

        // An answer that fills the limit is cut: the entry is stopped (it would wait for a pipe nobody reads), it is not one that
        // is used.
        if answer.len() as u64 > limit {
            children::kill_group(pid);

            return None;
        }

        read.ok().map(|_| answer)
    });
    let status = child.wait();

    // The group is gone (or about to be): forget it, and the pid may mean something else.
    if let Ok(mut running) = running.lock() {
        running.groups.retain(|&other| other != pid);
    }

    children::unregister(pid);

    if !status.ok()?.success() {
        return None;
    }

    // The block comes first and the output follows it as it was: an answer that does not end with it was cut (the entry's
    // standard output is a pipe, and a process that ends does not always take what it wrote with it).
    String::from_utf8(text?).ok().filter(|text| text.ends_with(raw))
}

/// What the text holds that Node's `extractErrorBlock` looks for: a line that opens a JavaScript error (`SomeError`, `Some.Error:
/// message` in the form its expression takes) followed, after blank lines, by a line that starts with `at `. The decision is the
/// entry's; this one only has to be no stricter, and it is the same test on the text with its escape sequences taken out.
pub(super) fn has_javascript_error(text: &str) -> bool {
    let plain = strip_escapes(text);
    let lines: Vec<&str> = plain.split('\n').collect();

    for (index, line) in lines.iter().enumerate() {
        if !is_error_header(trim(line)) {
            continue;
        }

        for next in &lines[index + 1..lines.len().min(index + 201)] {
            if is_frame(next) {
                return true;
            }

            if !trim(next).is_empty() {
                break;
            }
        }
    }

    false
}

/// `String.prototype.trim`: white space and the byte order mark (and a character more than JavaScript's, which only makes
/// this test the looser one).
fn trim(line: &str) -> &str {
    line.trim_matches(|character: char| character.is_whitespace() || character == '\u{feff}')
}

/// `^(?:[A-Z][\w$]*)?(?:Error|Exception)(?::[ \t].*)?$` of `ERROR_HEADER_REGEX`.
fn is_error_header(line: &str) -> bool {
    let (name, rest) = match line.split_once(':') {
        Some((name, message)) => (name, Some(message)),
        None => (line, None),
    };

    if let Some(message) = rest {
        if !message.starts_with([' ', '\t']) {
            return false;
        }
    }

    name.chars().all(|character| character.is_ascii_alphanumeric() || character == '_' || character == '$')
        && ["Error", "Exception"].iter().any(|suffix| {
            name.strip_suffix(suffix)
                .is_some_and(|prefix| prefix.is_empty() || prefix.starts_with(|c: char| c.is_ascii_uppercase()))
        })
}

/// `^\s*at\s+` of `STACK_FRAME_REGEX`.
fn is_frame(line: &str) -> bool {
    line.trim_start_matches(|character: char| character.is_whitespace() || character == '\u{feff}')
        .strip_prefix("at")
        .is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

/// The text without its escape sequences: CSI, OSC (ended by BEL or `ESC \`) and the two-character ones.
fn strip_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();

    while let Some(character) = characters.next() {
        if character != '\u{1b}' {
            out.push(character);

            continue;
        }

        match characters.next() {
            Some('[') => {
                for next in characters.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&next) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(next) = characters.next() {
                    if next == '\u{7}' || (next == '\u{1b}' && characters.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_followed_by_a_frame_is_a_javascript_error() {
        for text in [
            "Error: boom\n    at run (file.js:1:1)\n",
            "TypeError: x is not a function\n  at a (b.js:2:3)",
            "\u{1b}[31mRangeError: Maximum call stack size exceeded\u{1b}[39m\r\n    at recurse (/x.js:3:3)",
            "some output\nValidationException\n\n    at f (g.js:1:1)",
            "  Error  \nat x",
            "ENOENT: no such file\nMyCustom.Error: nope\nError\n    at last (z.js:1:1)",
        ] {
            assert!(has_javascript_error(text), "{text:?}");
        }
    }

    #[test]
    fn what_is_no_header_or_has_no_frame_is_not() {
        for text in [
            "",
            "docs: error: page `guide.md` has a broken link\n  at render (docs/render.js:41:9)",
            "Error: boom",
            "Error: boom\nsomething else\n    at f (g.js:1:1)",
            "Error:boom\n    at f (g.js:1:1)",
            "error: boom\n    at f (g.js:1:1)",
            "xError: boom\n    at f (g.js:1:1)",
            "Error: boom\n    attached (g.js:1:1)",
            "Some.Error: boom\n    at f (g.js:1:1)",
        ] {
            assert!(!has_javascript_error(text), "{text:?}");
        }
    }

    #[test]
    fn the_last_header_is_not_special_any_header_with_frames_counts() {
        assert!(has_javascript_error("Error: first\n    at a (b.js:1:1)\nError: second"));
        assert!(has_javascript_error("Error: first\nnot a frame\nError: second\n    at a (b.js:1:1)"));
    }

    #[test]
    fn frames_further_than_two_hundred_lines_away_do_not_count() {
        let blanks = "\n".repeat(205);

        assert!(!has_javascript_error(&format!("Error: boom{blanks}    at f (g.js:1:1)")));
        assert!(has_javascript_error(&format!("Error: boom{}    at f (g.js:1:1)", "\n".repeat(150))));
    }

    #[test]
    fn escape_sequences_are_taken_out_whole() {
        assert_eq!(strip_escapes("a\u{1b}[1;31mb\u{1b}[0mc\u{1b}]0;title\u{7}d\u{1b}]8;;x\u{1b}\\e\u{1b}Mf"), "abcdef");
    }

    #[test]
    fn a_renderer_that_cannot_start_the_entry_gives_no_answer_and_counts_generations() {
        let mut renderer = Renderer::new(2);

        // No entry is set in this process's environment for the tests: the job ends without an answer.
        renderer.request(1, "Error: boom\n    at f (g.js:1:1)\n");

        assert!(!renderer.wants(1), "asked once");

        renderer.forget(1);

        assert!(renderer.wants(1) || renderer.busy.load(Ordering::Acquire), "asked again after a restart");

        renderer.request(0, "no error here");

        assert_eq!(renderer.generation, [0, 2]);

        // No entry is set: the job ends and gives no answer.
        for _ in 0..200 {
            if !renderer.busy.load(Ordering::Acquire) {
                break;
            }

            std::thread::sleep(Duration::from_millis(10));
        }

        assert!(renderer.answers().is_empty());
        renderer.cancel();
    }
}
