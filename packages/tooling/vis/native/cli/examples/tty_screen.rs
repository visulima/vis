//! A driver for the full-screen `Screen` of `src/tty/`, run by `tests/screen_pty.rs` through a pseudo-terminal. It is
//! not part of the `vis` binary and is not a command.
//!
//! ```text
//! tty_screen quit    draws `ready <columns>x<rows>`; `q` or Ctrl-C leaves, then `bye` is printed
//! tty_screen echo    the same, and every other key is drawn as `key <name> <text> ctrl=<bool> meta=<bool>` on the second row
//! tty_screen hang    like `quit`, but keys do nothing: only a signal, a hang-up or a resize does anything
//! tty_screen panic   draws once, then panics
//! tty_screen spin    draws as fast as it can, a different frame each time, until a signal ends it
//! ```

#[path = "../src/tty/mod.rs"]
mod tty;

use std::io::Write;
use std::process::ExitCode;

use ratatui::style::Style;
use tty::{Event, Screen};

fn draw(screen: &mut Screen, last_key: &str) -> std::io::Result<()> {
    screen.draw(|frame| {
        let area = frame.area();

        frame.buffer_mut().set_string(0, 0, format!("ready {}x{}", area.width, area.height), Style::new());

        if !last_key.is_empty() {
            frame.buffer_mut().set_string(0, 1, format!("key {last_key}"), Style::new());
        }
    })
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

    if mode == "spin" {
        let mut count = 0_u64;

        loop {
            let _ = draw(&mut screen, &count.to_string());

            count = count.wrapping_add(1);
        }
    }

    'wait: loop {
        for event in screen.wait(None) {
            match event {
                Event::Key(key) if mode != "hang" && (key.is_ctrl_c() || key.input == "q") => break 'wait,
                Event::Closed => break 'wait,
                Event::Resize => {
                    let _ = draw(&mut screen, &last_key);
                }
                Event::Redraw => {
                    let _ = screen.clear();
                    let _ = draw(&mut screen, &last_key);
                }
                Event::Key(key) => {
                    if mode == "echo" {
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
