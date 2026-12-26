//! A driver for the full-screen `Screen` of `src/tty/`, run by `tests/screen_pty.rs` through a pseudo-terminal. It is
//! not part of the `vis` binary and is not a command.
//!
//! ```text
//! tty_screen quit    draws `ready <columns>x<rows>`; `q` or Ctrl-C leaves, then `bye` is printed
//! tty_screen echo    the same, and every other key is drawn as `key <name> <text> ctrl=<bool> meta=<bool>` on the second row
//! tty_screen hang    like `quit`, but keys do nothing: only a signal, a hang-up or a resize does anything
//! tty_screen panic   draws once, then panics
//! tty_screen spin    draws as fast as it can, a different frame each time, until a signal ends it
//! tty_screen panic-elsewhere  draws as fast as it can while another thread panics after a moment: the process must end
//! tty_screen child   like `hang`, with a task of its own in a session of its own (its pid is written to `$TTY_CHILD_FILE`,
//!                    it ignores SIGTERM when `$TTY_CHILD_TRAP` is set) recorded in `children`: what the handlers must stop
//! tty_screen child-panic  the same, then panics
//! tty_screen hostile like `echo`, with rows of text that is made of escape sequences, control characters and wide glyphs at the edge
//! tty_screen echo-busy  like `echo`, and a descriptor the view waits on is written to every few milliseconds (a task that prints)
//!                       and emptied after each wait; `echo-flood` is the same and is never emptied (it is readable all the time)
//! ```

#[path = "../src/tty/mod.rs"]
mod tty;

use std::io::Write;
use std::process::ExitCode;

use ratatui::style::Style;
use tty::{Event, Screen};

/// Text a task could print, handed to the buffer as it is: the screen must not pass any of it on as a command.
const HOSTILE: [&str; 5] = [
    "\x1b[?1049h\x1b[2J\x1b[?1000h\x1b]0;hijacked\x07 after",
    "tab\there \x08\x7f\u{9b}31m c1 \u{85}",
    "日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語",
    "e\u{301}\u{200d}\u{200b}\u{feff} 😀👨\u{200d}👩\u{200d}👧 end",
    "\x1b[31mnot a colour here\x1b[0m\r\n",
];

fn draw(screen: &mut Screen, last_key: &str) -> std::io::Result<()> {
    let hostile = std::env::args().nth(1).as_deref() == Some("hostile");

    screen.draw(|frame| {
        let area = frame.area();

        frame.buffer_mut().set_string(0, 0, format!("ready {}x{}", area.width, area.height), Style::new());

        if hostile {
            for (row, text) in HOSTILE.iter().enumerate() {
                // Up to the last column, where a wide glyph does not fit.
                frame.buffer_mut().set_stringn(0, 2 + row as u16, text, usize::from(area.width), Style::new());
            }
        }

        if !last_key.is_empty() {
            frame.buffer_mut().set_string(0, 1, format!("key {last_key}"), Style::new());
        }
    })
}

/// A task as the live view starts one: a shell that leads a session of its own, whose group is recorded for the handlers.
#[cfg(unix)]
fn start_child() {
    use std::os::unix::process::CommandExt;

    let file = std::env::var("TTY_CHILD_FILE").unwrap_or_default();
    let script = if std::env::var_os("TTY_CHILD_TRAP").is_some() {
        "trap '' TERM; echo $$ > \"$0\"; sleep 300 & while :; do sleep 1; done"
    } else {
        "echo $$ > \"$0\"; sleep 300 & sleep 300 & wait"
    };
    let mut command = std::process::Command::new("/bin/sh");

    command.args(["-c", script, &file]);
    command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());

    // SAFETY: `setsid` between fork and exec, as a pty child does.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();

            Ok(())
        });
    }

    let child = command.spawn().expect("the task starts");

    assert!(tty::children::register(child.id()));

    // The waiter thread of a task: it reaps the task when it ends.
    std::thread::spawn(move || {
        let mut child = child;
        let _ = child.wait();
    });
}

/// The tasks of the live view are started on unix only, and so is the test that drives this example (`tests/screen_pty.rs`).
#[cfg(not(unix))]
fn start_child() {}

/// A descriptor that a thread writes to every few milliseconds and the screen waits on, as the live view's tasks wake it. The
/// descriptor to empty after each wait (`None` for a flood, which is never emptied: it is readable all the time).
#[cfg(unix)]
fn wake_often(screen: &mut Screen, drained: bool) -> Option<i32> {
    let mut ends = [0_i32; 2];

    // SAFETY: `pipe` fills two descriptors; both stay open for the life of the process.
    unsafe {
        libc::pipe(ends.as_mut_ptr());
        libc::fcntl(ends[0], libc::F_SETFL, libc::fcntl(ends[0], libc::F_GETFL) | libc::O_NONBLOCK);
    }

    let writer = ends[1];

    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(4));

        // SAFETY: a one-byte write to a pipe this process owns (a full pipe already holds a wake-up).
        unsafe { libc::write(writer, b"x".as_ptr().cast(), 1) };
    });
    screen.wake_on(ends[0]);

    drained.then_some(ends[0])
}

#[cfg(not(unix))]
fn wake_often(_screen: &mut Screen, _drained: bool) -> Option<i32> {
    None
}

fn main() -> ExitCode {
    let mode = std::env::args().nth(1).unwrap_or_default();
    let Ok(mut screen) = Screen::enter(Some("screen-example"), true) else { return ExitCode::from(3) };

    let mut last_key = String::new();

    if draw(&mut screen, &last_key).is_err() {
        return ExitCode::from(4);
    }

    if mode == "panic" {
        panic!("screen panic");
    }

    if mode.starts_with("child") {
        start_child();

        if mode == "child-panic" {
            // Long enough for the shell to write its pid down.
            std::thread::sleep(std::time::Duration::from_millis(400));

            panic!("screen panic");
        }
    }

    if mode == "panic-elsewhere" {
        std::thread::Builder::new()
            .name("vis-run-elsewhere".to_owned())
            .spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(300));

                panic!("elsewhere panic");
            })
            .expect("a thread");

        let mut count = 0_u64;

        loop {
            let _ = draw(&mut screen, &count.to_string());

            count = count.wrapping_add(1);
        }
    }

    if mode == "spin" {
        let mut count = 0_u64;

        loop {
            let _ = draw(&mut screen, &count.to_string());

            count = count.wrapping_add(1);
        }
    }

    #[cfg_attr(not(unix), allow(unused_variables))]
    let busy =
        if mode == "echo-busy" || mode == "echo-flood" { wake_often(&mut screen, mode == "echo-busy") } else { None };

    'wait: loop {
        let events = screen.wait(None);

        #[cfg(unix)]
        if let Some(fd) = busy {
            let mut bytes = [0_u8; 64];

            // SAFETY: reads into a local buffer from a non-blocking descriptor this process owns.
            while unsafe { libc::read(fd, bytes.as_mut_ptr().cast(), bytes.len()) } > 0 {}
        }

        for event in events {
            match event {
                Event::Key(key)
                    if mode != "hang" && !mode.starts_with("child") && (key.is_ctrl_c() || key.input == "q") =>
                {
                    break 'wait
                }
                Event::Closed => break 'wait,
                Event::Resize => {
                    let _ = draw(&mut screen, &last_key);
                }
                Event::Redraw => {
                    let _ = screen.clear();
                    let _ = draw(&mut screen, &last_key);
                }
                Event::Key(key) => {
                    if mode == "echo" || mode == "echo-busy" || mode == "echo-flood" || mode == "hostile" {
                        last_key = format!("{:?} {:?} ctrl={} meta={}", key.name, key.input, key.ctrl, key.meta);

                        let _ = draw(&mut screen, &last_key);
                    }
                }
            }
        }
    }

    let _ = screen.leave();

    // A terminal that is gone makes `println!` panic; the exit status is what a hung-up run is judged by.
    let _ = writeln!(std::io::stdout(), "bye");

    ExitCode::SUCCESS
}
