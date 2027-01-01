//! The colour the notices are written in. A notice is printed only on a terminal the live view was compared with
//! (`TERM=xterm-256color` and true colour, no `NO_COLOR` or `FORCE_COLOR`), where `@visulima/colorize` writes each style
//! as its opening code, the text, and its closing code. `tests/run_notices_pty.rs` holds these to the bytes Node writes.

fn wrap(open: u8, close: u8, text: &str) -> String {
    format!("\u{1b}[{open}m{text}\u{1b}[{close}m")
}

pub(super) fn bold(text: &str) -> String {
    wrap(1, 22, text)
}

pub(super) fn dim(text: &str) -> String {
    wrap(2, 22, text)
}

pub(super) fn yellow(text: &str) -> String {
    wrap(33, 39, text)
}

pub(super) fn green(text: &str) -> String {
    wrap(32, 39, text)
}

pub(super) fn magenta(text: &str) -> String {
    wrap(35, 39, text)
}

pub(super) fn cyan(text: &str) -> String {
    wrap(36, 39, text)
}
