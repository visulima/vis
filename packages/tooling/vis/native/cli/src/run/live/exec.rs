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
    /// The task is over: its exit code (the runner's, which is `1` for a command that could not start), what its output
    /// is once the terminal buffer has played it, in UTF-16 units, and whether it printed anything at all (a retry that prints
    /// nothing leaves the text of the attempt before it).
    Ended { index: usize, code: i32, closed: Closed, output: Vec<u16>, printed: bool },
    /// The outputs of the entry a task that started after the first batch hit are restored (`sched.rs`): why they were refused
    /// (a link above them leaves the workspace; the hit is replayed with the tree as it is), or the reason the restore could not take
    /// its locks, which makes the task run.
    Restored { index: usize, result: Result<Option<String>, String> },
}

/// What the runner's close event said about the process, as it said it (the run's result may rewrite it when the run is torn
/// down): the exit code (`128 + n` for a signal) and whether a signal ended it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Closed {
    pub(super) code: i32,
    pub(super) killed: bool,
}

/// A task to run.
struct Start {
    index: usize,
    config: ConcurrentCommandConfig,
    control: mpsc::UnboundedReceiver<ControlMessage>,
    /// A server or a watcher (a persistent target): its group may outlive its leader, and a start that fails says why in its text.
    long_lived: bool,
}

/// The write end of the pipe the view waits on. It is never closed: a late write goes into the pipe, not into a descriptor
/// that something else has reused.
static WAKE: AtomicI32 = AtomicI32::new(-1);

pub(super) fn wake() {
    let fd = WAKE.load(Ordering::Acquire);

    if fd >= 0 {
        // SAFETY: a one-byte write to a non-blocking pipe; a full pipe already holds a wake-up.
        unsafe { libc::write(fd, b"x".as_ptr().cast(), 1) };
    }
}

/// Blocks the signals the view handles on the calling thread, so that a handler always runs on the thread that draws (the
/// threads this one starts inherit the mask).
pub(super) fn block_view_signals() {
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
    /// For the threads of the scheduler that report as the runner thread does (a restore).
    reporter: std_mpsc::Sender<Message>,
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
        let reporter = sender.clone();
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

        Some(Executor { shared, starter, messages, reporter, thread, wake_read: ends[0] })
    }

    /// A sender for the messages of a thread that is not the runner's: it wakes the view with [`wake`] after it sends.
    pub(super) fn reporter(&self) -> std_mpsc::Sender<Message> {
        self.reporter.clone()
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
        self.start_as(index, config, false)
    }

    /// [`Executor::start`] for a long-lived task.
    pub(super) fn start_long_lived(
        &self,
        index: usize,
        config: ConcurrentCommandConfig,
    ) -> mpsc::UnboundedSender<ControlMessage> {
        self.start_as(index, config, true)
    }

    fn start_as(
        &self,
        index: usize,
        config: ConcurrentCommandConfig,
        long_lived: bool,
    ) -> mpsc::UnboundedSender<ControlMessage> {
        let (control_sender, control) = mpsc::unbounded_channel();

        // A text the task before this one published and nobody took (it ended first) is not this task's.
        if let Some(Ok(mut slot)) = self.shared.texts.get(index).map(Mutex::lock) {
            *slot = None;
        }

        let _ = self.starter.send(Start { index, config, control, long_lived });

        control_sender
    }
}

/// The login shell of the user database if it can be run, else `/bin/sh` (the choice of the pty library's `get_shell`).
#[cfg(unix)]
fn login_shell() -> String {
    let shell = (|| {
        // The entry's strings live in the buffer, which grows (up to a megabyte) for a user database entry that does not fit.
        for size in [4096_usize, 65_536, 1_048_576] {
            let mut buffer = vec![0_u8; size];

            // SAFETY: `getpwuid_r` fills `entry` and `buffer` (which outlive the reads below) or reports that it found nothing.
            let (status, shell) = unsafe {
                let mut entry: libc::passwd = std::mem::zeroed();
                let mut found: *mut libc::passwd = std::ptr::null_mut();
                let status =
                    libc::getpwuid_r(libc::getuid(), &mut entry, buffer.as_mut_ptr().cast(), buffer.len(), &mut found);

                (
                    status,
                    (status == 0 && !found.is_null() && !entry.pw_shell.is_null())
                        .then(|| std::ffi::CStr::from_ptr(entry.pw_shell).to_str().ok().map(str::to_owned))
                        .flatten(),
                )
            };

            if status != libc::ERANGE {
                return shell;
            }
        }

        None
    })();

    match shell {
        Some(shell)
            if std::ffi::CString::new(shell.as_bytes())
                // SAFETY: a NUL-terminated path for the call's duration.
                .is_ok_and(|path| unsafe { libc::access(path.as_ptr(), libc::X_OK) } == 0) =>
        {
            shell
        }
        _ => "/bin/sh".to_owned(),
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
    // The pty library gives a command `SHELL` when its environment has none (the user's login shell, or `/bin/sh`): Node's child has it
    // because its environment is inherited, and this one is complete, so it is given here as the library would.
    environment.entry("SHELL".to_owned()).or_insert_with(login_shell);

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

/// What one task's events have shown so far.
struct Seen {
    /// The process group, once the runner said the task started and the group was recorded.
    pid: Option<u32>,
    /// Anything was printed at all.
    printed: bool,
    /// How the process ended, as the runner's close event said.
    closed: Option<Closed>,
    /// A server or a watcher: a start that fails says why in the text.
    long_lived: bool,
}

/// Takes the events of one batch: the start is recorded and reported, the output goes into the buffer. Whether any event had text
/// (Node's panel is handed the buffer's text only for those: a start or a close changes nothing in it).
fn feed(
    events: Vec<ProcessEvent>,
    buffer: &mut TerminalBuffer,
    seen: &mut Seen,
    messages: &std_mpsc::Sender<Message>,
    index: usize,
) -> bool {
    let mut had_text = false;

    for event in events {
        match event {
            ProcessEvent::Started { pid: started, .. } => {
                if let Some(started) = started {
                    // A sweep that has begun refuses the group: it must not outlive this process.
                    if children::register(started) {
                        seen.pid = Some(started);
                    } else {
                        children::kill_group(started);
                    }
                }

                let _ = messages.send(Message::Started { index });
                wake();
            }
            ProcessEvent::Stdout { text, .. } | ProcessEvent::Stderr { text, .. } => {
                if !text.is_empty() {
                    had_text = true;
                    seen.printed = true;
                }

                buffer.write(&text);
            }
            ProcessEvent::Lines { text, .. } => {
                had_text = true;
                seen.printed = true;
                buffer.write(&text);
                buffer.write("\n");
            }
            ProcessEvent::Close { exit_code, killed, .. } => seen.closed = Some(Closed { code: exit_code, killed }),
            // The runner could not start the command: Node's runner of long-lived tasks writes its message into the task's text.
            ProcessEvent::Error { message, .. } if seen.long_lived => {
                had_text = true;
                seen.printed = true;
                buffer.write(&format!("{message}\n"));
            }
            ProcessEvent::Error { .. } => {}
        }
    }

    had_text
}

/// The text of the buffer as the view shows it (a lone surrogate is a replacement character).
fn text_of(buffer: &TerminalBuffer) -> String {
    crate::run::output::lossy(&buffer.units())
}

/// Runs one task to its end and reports it.
async fn run_task(start: Start, messages: std_mpsc::Sender<Message>, shared: Arc<Shared>) {
    let Start { index, config, control, long_lived } = start;
    let runner = ConcurrentRunner::new(
        vec![config],
        &ConcurrentRunnerOptions { kill_others: vec![KillOthers::Failure], ..ConcurrentRunnerOptions::default() },
    );
    let (sink, mut stream) = event_channel(CREDITS);
    let mut buffer = TerminalBuffer::new(MAX_UNITS);
    let mut seen = Seen { pid: None, printed: false, closed: None, long_lived };
    let run = runner.run(sink, control);
    // The text goes out when output arrives and none went out in the last `PUBLISH`, else once that time is up: a chunk that comes
    // after a quiet spell is shown at once (Node commits every chunk, and where the window follows the text depends on how many
    // rows each commit adds), a burst costs one hand-over per `PUBLISH`, and a task that is quiet costs nothing.
    let timer = tokio::time::sleep(PUBLISH);
    let mut armed = false;
    let mut dirty = false;
    let mut last: Option<tokio::time::Instant> = None;
    let publish = |buffer: &TerminalBuffer| {
        if let Some(Ok(mut slot)) = shared.texts.get(index).map(Mutex::lock) {
            *slot = Some(text_of(buffer));
        }

        wake();
    };

    tokio::pin!(timer);
    tokio::pin!(run);

    let result = loop {
        tokio::select! {
            result = &mut run => break result,
            Some(mut batch) = stream.next_batch(BATCH) => {
                let had_text = feed(std::mem::take(&mut batch.events), &mut buffer, &mut seen, &messages, index);
                let now = tokio::time::Instant::now();

                if !had_text {
                    // A start, a close: nothing in the text changed, and nothing is handed over (a retry keeps the text it had until it prints).
                } else if last.is_none_or(|at| now.duration_since(at) >= PUBLISH) {
                    publish(&buffer);
                    last = Some(now);
                    dirty = false;
                    armed = false;
                } else {
                    dirty = true;

                    if !armed {
                        timer.as_mut().reset(last.map_or(now, |at| at + PUBLISH));
                        armed = true;
                    }
                }
            }
            () = &mut timer, if armed => {
                armed = false;

                if dirty {
                    publish(&buffer);
                    last = Some(tokio::time::Instant::now());
                    dirty = false;
                }
            }
        }
    };

    while let Some(mut batch) = stream.try_next_batch(BATCH) {
        feed(std::mem::take(&mut batch.events), &mut buffer, &mut seen, &messages, index);
    }

    if let Some(pid) = seen.pid {
        // A server's child can outlive it with its output elsewhere and a signal ignored: the group stays recorded while any member
        // is there, so that leaving the view (or the end of the run) still finds it.
        // SAFETY: signal 0 only checks that the group has a member.
        let group_has_members = long_lived && i32::try_from(pid).is_ok_and(|pid| unsafe { libc::kill(-pid, 0) } == 0);

        if !group_has_members {
            children::unregister(pid);
        }
    }

    let code = result.close_events.first().map_or(1, |close| close.exit_code);
    // A command that could not start has no close event of its own to speak of: the runner's result says it ended with 1.
    let closed = seen.closed.unwrap_or(Closed { code, killed: false });
    let _ = messages.send(Message::Ended { index, code, closed, output: buffer.units(), printed: seen.printed });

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

/// A `ControlMessage` that types `bytes` into the task's terminal.
pub(super) fn write(bytes: Vec<u8>) -> ControlMessage {
    ControlMessage::Write { index: 0, data: bytes }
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn command(environment: &[(&str, &str)]) -> ConcurrentCommandConfig {
        let environment = environment.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();

        command_of("true", std::path::Path::new("/"), environment, "p:build", 80, 24)
    }

    #[test]
    fn a_task_gets_the_shell_of_the_user_database_when_the_environment_has_none_and_keeps_its_own() {
        let shell = |config: ConcurrentCommandConfig| config.env.and_then(|env| env.get("SHELL").cloned());

        // What the pty library gives a command without one: an absolute path that can be run.
        let given = shell(command(&[])).expect("a shell");

        assert!(given.starts_with('/'), "{given}");
        assert!(std::path::Path::new(&given).exists(), "{given}");

        // A value the run has is the child's, runnable or not.
        assert_eq!(shell(command(&[("SHELL", "/custom/sh")])).as_deref(), Some("/custom/sh"));
    }
}
