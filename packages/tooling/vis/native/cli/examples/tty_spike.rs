//! A driver for the inline-terminal spike (`src/tty/`), run by `tests/tty_pty.rs` through a pseudo-terminal. It is not
//! part of the `vis` binary and is not a command.
//!
//! ```text
//! tty_spike spinner <stdout|stderr> <succeed|fail|stop|hang|panic>
//! tty_spike confirm <stdout|stderr> <y|n>
//! tty_spike raw <stdout|stderr> <hang|panic>
//! ```
//!
//! `confirm` prints `answer=<Answer>` on stdout; `hang` waits for a signal; `raw` holds a raw-mode session without a
//! widget, to prove the restore of raw mode itself.

#[path = "../src/tty/mod.rs"]
mod tty;

use std::io::Write;
use std::process::ExitCode;
use std::thread::sleep;
use std::time::Duration;

use tty::{Session, Spinner, Stream};

fn stream(name: &str) -> Stream {
    if name == "stdout" {
        Stream::Stdout
    } else {
        Stream::Stderr
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [mode, stream_name, action] = args.as_slice() else {
        eprintln!("usage: tty_spike <spinner|confirm|raw> <stdout|stderr> <action>");

        return ExitCode::from(2);
    };
    let stream = stream(stream_name);

    match mode.as_str() {
        "spinner" => {
            let mut spinner = Spinner::start(stream, "working");

            let ticks = if action == "hang" { u32::MAX } else { 5 };

            for tick in 0..ticks {
                if action == "panic" && tick == 2 {
                    panic!("spike panic");
                }

                if spinner.tick().is_err() {
                    return ExitCode::from(3);
                }

                sleep(Duration::from_millis(30));
            }

            let finished = match action.as_str() {
                "fail" => spinner.fail("failed"),
                "stop" => spinner.stop(),
                _ => spinner.succeed("done"),
            };

            if let Err(error) = finished {
                // A closed pipe is the one error a spinner on a redirected stream can meet.
                eprintln!("spinner: {error}");

                return ExitCode::from(4);
            }
        }
        "confirm" => {
            let answer = match tty::confirm("Continue?", action == "y", stream) {
                Ok(answer) => answer,
                Err(error) => {
                    eprintln!("confirm: {error}");

                    return ExitCode::from(4);
                }
            };

            println!("answer={answer:?}");
            let _ = std::io::stdout().flush();
        }
        "raw" => {
            let _session = Session::enter(stream, true).expect("a terminal session");

            if action == "panic" {
                panic!("spike panic in raw mode");
            }

            println!("raw");

            loop {
                sleep(Duration::from_millis(20));
            }
        }
        _ => return ExitCode::from(2),
    }

    ExitCode::SUCCESS
}
