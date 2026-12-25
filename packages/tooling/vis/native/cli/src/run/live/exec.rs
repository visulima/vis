//! Running the tasks of a live view: each on a pty of its own, through the runner the Node executor uses
//! (`task_runner_core::ConcurrentRunner`, one runner per task, `stdin: "pty"`), on a thread that does nothing else.
//!
//! The scheduler is the view's own thread (it starts a task when a slot frees, as Node's does); this thread only runs what
//! it is given. It plays each task's raw output into a [`TerminalBuffer`] and sends two messages back, one when the task has
//! started and one when it has ended with its exit code and its normalised output, and writes a byte to a pipe the view
//! waits on (beside the keys), so that an end is seen at once.
//!
//! **Output is bounded.** The runner's event stream hands a pty reader a credit per chunk; a task that writes faster than
//! the buffer is fed waits on its own `write` instead of filling memory.
//!
//! **Process groups.** A task that has started is recorded in [`crate::tty::children`] as soon as the runner says so, and
//! forgotten when it has ended; a signal handler, the panic hook and the tail of a run whose view is gone stop what is
//! recorded.

use std::os::fd::RawFd;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::time::Duration;

use task_runner_core::concurrent::events::event_channel;
use task_runner_core::concurrent::types::{
    ConcurrentCommandConfig, ConcurrentRunnerOptions, ControlMessage, KillOthers, ProcessEvent, PtySize, StdinMode,
};
use task_runner_core::ConcurrentRunner;
use tokio::sync::mpsc;

use super::termbuf::{TerminalBuffer, MAX_UNITS};
use crate::tty::children;

/// Output chunks a task may have queued, and the most a batch takes: each chunk is at most 8 KiB, so a task is at most
/// about half a megabyte ahead of the buffer.
const CREDITS: usize = 64;
const BATCH: usize = 256;

/// How often the text of a task that prints is handed to the view (Node replaces the panel's text with every chunk; a frame
/// at most every 16 ms shows the same).
const PUBLISH: Duration = Duration::from_millis(16);

/// What the view and the thread that runs the tasks share: the latest text of each task's terminal buffer, which the view takes.
struct Shared {
    texts: Vec<Mutex<Option<String>>>,
}

/// What the thread that runs the tasks tells the view.
pub(super) enum Message {
    /// The task has a process (`None` when it could not be started: its end follows at once).
    Started { index: usize },
    /// The task is over: its exit code (the runner's, which is `1` for a command that could not start) and what its output
    /// is once the terminal buffer has played it, in UTF-16 units.
    Ended { index: usize, code: i32, output: Vec<u16> },
}

/// A task to run.
struct Start {
    index: usize,
    config: ConcurrentCommandConfig,
    control: mpsc::UnboundedReceiver<ControlMessage>,
}

/// The write end of the pipe the view waits on. It is never closed: a late write goes into the pipe, not into a descriptor
/// that something else has reused.
static WAKE: AtomicI32 = AtomicI32::new(-1);

fn wake() {
    let fd = WAKE.load(Ordering::Acquire);

    if fd >= 0 {
        // SAFETY: a one-byte write to a non-blocking pipe; a full pipe already holds a wake-up.
        unsafe { libc::write(fd, b"x".as_ptr().cast(), 1) };
    }
}

/// Blocks the signals the view handles on the calling thread, so that a handler always runs on the thread that draws (the
/// threads this one starts inherit the mask).
fn block_view_signals() {
    // SAFETY: a signal set filled and applied to this thread only.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();

        libc::sigemptyset(&mut set);

        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT, libc::SIGWINCH, libc::SIGCONT] {
            libc::sigaddset(&mut set, signal);
        }

        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }
}

/// The runner thread and the ways to talk to it.
pub(super) struct Executor {
    shared: Arc<Shared>,
    starter: mpsc::UnboundedSender<Start>,
    pub(super) messages: std_mpsc::Receiver<Message>,
    thread: std::thread::JoinHandle<()>,
    wake_read: RawFd,
}

impl Executor {
    /// Starts the thread. `None` when the pipe, the runtime or the thread cannot be made (nothing has run).
    pub(super) fn spawn(tasks: usize) -> Option<Executor> {
        let mut ends = [0_i32; 2];

        // SAFETY: `pipe` fills two descriptors on success; each is made non-blocking and close-on-exec.
        unsafe {
            if libc::pipe(ends.as_mut_ptr()) != 0 {
                return None;
            }

            for fd in ends {
                libc::fcntl(fd, libc::F_SETFL, libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK);
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
        }

        WAKE.store(ends[1], Ordering::Release);

        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
        let (starter, mut starts) = mpsc::unbounded_channel::<Start>();
        let (sender, messages) = std_mpsc::channel();
        let shared = Arc::new(Shared { texts: (0..tasks).map(|_| Mutex::new(None)).collect() });
        let tasks_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("vis-run-tasks".to_owned())
            .spawn(move || {
                block_view_signals();

                runtime.block_on(async move {
                    while let Some(start) = starts.recv().await {
                        let sender = sender.clone();
                        let shared = Arc::clone(&tasks_shared);

                        tokio::spawn(async move {
                            // A panic inside the task ends the run (the panic hook stopped the tasks and gave the terminal
                            // back); this is for one that the hook did not end (no session was active).
                            if tokio::spawn(run_task(start, sender, shared)).await.is_err() {
                                children::terminate_all();
                                std::process::exit(1);
                            }
                        });
                    }
                });
            })
            .ok()?;

        Some(Executor { shared, starter, messages, thread, wake_read: ends[0] })
    }

    /// The latest text task `row` handed over since the last call.
    pub(super) fn take_text(&self, row: usize) -> Option<String> {
        self.shared.texts.get(row)?.lock().ok()?.take()
    }

    /// The descriptor that becomes readable when a message is waiting (for [`crate::tty::Screen::wake_on`]).
    pub(super) fn wake_fd(&self) -> RawFd {
        self.wake_read
    }

    /// Empties the wake-up pipe: call before looking at the messages, so that a message sent after the look wakes the next wait.
    pub(super) fn drain(&self) {
        let mut bytes = [0_u8; 64];

        // SAFETY: reads into a local buffer from a non-blocking descriptor this value owns.
        while unsafe { libc::read(self.wake_read, bytes.as_mut_ptr().cast(), bytes.len()) } > 0 {}
    }

    /// Waits up to `timeout` for a message (the pipe becomes readable); returns at once when one is waiting.
    pub(super) fn wait(&self, timeout: std::time::Duration) {
        let mut poll = libc::pollfd { fd: self.wake_read, events: libc::POLLIN, revents: 0 };

        // SAFETY: one valid `pollfd`; an interrupted wait is just a short one.
        unsafe { libc::poll(&mut poll, 1, i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX)) };
    }

    /// Whether the thread is gone (it panicked: the run cannot go on).
    pub(super) fn is_dead(&self) -> bool {
        self.thread.is_finished()
    }

    /// Starts `config` as task `index`. The returned sender asks the runner to stop it, resize its terminal or write to it.
    pub(super) fn start(&self, index: usize, config: ConcurrentCommandConfig) -> mpsc::UnboundedSender<ControlMessage> {
        let (control_sender, control) = mpsc::unbounded_channel();

        let _ = self.starter.send(Start { index, config, control });

        control_sender
    }
}

/// The command of a task: its script under `/bin/sh` in its project directory, on a pty of `size`, with the environment
/// Node's executor hands a pty command (the child environment, `TERM` and `FORCE_COLOR`).
pub(super) fn command_of(
    script: &str,
    directory: &std::path::Path,
    mut environment: std::collections::HashMap<String, String>,
    id: &str,
    columns: u16,
    rows: u16,
) -> ConcurrentCommandConfig {
    // `resolveEnv` of the native runner binding: a pty gets `TERM`, and `FORCE_COLOR=1` when the run's own output is a
    // terminal and nothing says otherwise (`NO_COLOR`, `FORCE_COLOR` set make a run Node's: see `preflight.rs`).
    environment.insert("TERM".to_owned(), "xterm-256color".to_owned());
    environment.entry("FORCE_COLOR".to_owned()).or_insert_with(|| "1".to_owned());

    ConcurrentCommandConfig {
        command: script.to_owned(),
        name: Some(id.to_owned()),
        cwd: Some(directory.to_string_lossy().into_owned()),
        env: Some(environment),
        shell: None,
        stdin: StdinMode::Pty,
        inherit_env: Some(false),
        pty_size: Some(PtySize {
            cols: if columns == 0 { 80 } else { columns },
            rows: if rows == 0 { 24 } else { rows },
        }),
    }
}

/// Takes the events of one batch: the start is recorded and reported, the output goes into the buffer.
fn feed(
    events: Vec<ProcessEvent>,
    buffer: &mut TerminalBuffer,
    pid: &mut Option<u32>,
    messages: &std_mpsc::Sender<Message>,
    index: usize,
) {
    for event in events {
        match event {
            ProcessEvent::Started { pid: started, .. } => {
                if let Some(started) = started {
                    // A sweep that has begun refuses the group: it must not outlive this process.
                    if children::register(started) {
                        *pid = Some(started);
                    } else {
                        children::kill_group(started);
                    }
                }

                let _ = messages.send(Message::Started { index });
                wake();
            }
            ProcessEvent::Stdout { text, .. } | ProcessEvent::Stderr { text, .. } => buffer.write(&text),
            ProcessEvent::Lines { text, .. } => {
                buffer.write(&text);
                buffer.write("\n");
            }
            ProcessEvent::Close { .. } | ProcessEvent::Error { .. } => {}
        }
    }
}

/// The text of the buffer as the view shows it (a lone surrogate is a replacement character).
fn text_of(buffer: &TerminalBuffer) -> String {
    crate::run::output::lossy(&buffer.units())
}

/// Runs one task to its end and reports it.
async fn run_task(start: Start, messages: std_mpsc::Sender<Message>, shared: Arc<Shared>) {
    let Start { index, config, control } = start;
    let runner = ConcurrentRunner::new(
        vec![config],
        &ConcurrentRunnerOptions { kill_others: vec![KillOthers::Failure], ..ConcurrentRunnerOptions::default() },
    );
    let (sink, mut stream) = event_channel(CREDITS);
    let mut buffer = TerminalBuffer::new(MAX_UNITS);
    let mut pid = None;
    let run = runner.run(sink, control);
    // Armed by the first output after a hand-over: the text goes out at most every `PUBLISH`, and a task that is quiet costs nothing.
    let timer = tokio::time::sleep(PUBLISH);
    let mut armed = false;
    let mut dirty = false;

    tokio::pin!(timer);
    tokio::pin!(run);

    let result = loop {
        tokio::select! {
            result = &mut run => break result,
            Some(mut batch) = stream.next_batch(BATCH) => {
                feed(std::mem::take(&mut batch.events), &mut buffer, &mut pid, &messages, index);
                dirty = true;

                if !armed {
                    timer.as_mut().reset(tokio::time::Instant::now() + PUBLISH);
                    armed = true;
                }
            }
            () = &mut timer, if armed => {
                armed = false;

                if dirty {
                    if let Some(Ok(mut slot)) = shared.texts.get(index).map(Mutex::lock) {
                        *slot = Some(text_of(&buffer));
                    }

                    dirty = false;
                    wake();
                }
            }
        }
    };

    while let Some(mut batch) = stream.try_next_batch(BATCH) {
        feed(std::mem::take(&mut batch.events), &mut buffer, &mut pid, &messages, index);
    }

    if let Some(pid) = pid {
        children::unregister(pid);
    }

    let code = result.close_events.first().map_or(1, |close| close.exit_code);
    let _ = messages.send(Message::Ended { index, code, output: buffer.units() });

    wake();
}

/// The size of the terminal the view is on, for a pty that starts now (Node reads `process.stdout.columns` as each task
/// starts).
pub(super) fn terminal_size() -> (u16, u16) {
    ratatui::crossterm::terminal::size().unwrap_or((80, 24))
}

/// A `ControlMessage` that asks a running task to stop as Node's kill closure does: SIGTERM to its process group.
pub(super) fn terminate() -> ControlMessage {
    ControlMessage::Kill { index: 0, signal: None }
}

/// A `ControlMessage` that resizes the task's pty.
pub(super) fn resize(columns: u16, rows: u16) -> ControlMessage {
    ControlMessage::Resize { index: 0, size: PtySize { cols: columns.max(1), rows: rows.max(1) } }
}

/// A `ControlMessage` that stops the run the way a signal to Node's runner does: `interrupt` for SIGINT (the tasks report
/// success: a user interrupt is not a failure), otherwise a termination.
pub(super) fn abort(interrupt: bool) -> ControlMessage {
    ControlMessage::Abort { graceful: interrupt }
}
