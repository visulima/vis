//! `vis hook add [secrets] [--hooks-dir <dir>]` — the native fast path.
//!
//! The Node handler (`executeAdd` in `src/commands/hook/handler.ts`) is plain file I/O on `<hooks dir>/pre-commit`:
//! it creates the file (mode 0755) with a managed secrets-scan block, appends that block to a hook that has none,
//! reports that it is "already present", or warns about a `vis secrets` line it did not write. The two mistakes a user
//! can make (an unknown target, a missing hooks directory) are `VisUserError`s, which the CLI prints as the message
//! alone on stderr with exit status 1. This module prints the same text and writes the same bytes.
//!
//! The appended block names `pnpm exec vis` whatever the package manager of the workspace is, as the handler does.
//!
//! Everything is decided before the first write, and the run goes to Node, before anything is printed or written,
//! whenever one of these holds:
//!
//! - the arguments are anything but one optional plain word and at most one plain `--hooks-dir` (see [`parse`]);
//! - the context is not the one the docker commands answer in (see [`crate::docker`]) or the working directory is not
//!   the workspace root, which is where the handler resolves the hooks directory from;
//! - the hooks directory exists but is not a directory, or the hook is anything but a readable, UTF-8 regular file
//!   (a directory, a dangling link, a file Node decodes lossily or fails to read);
//! - the file or its directory cannot be written by this process, or the file belongs to someone else (Node's `chmod`
//!   would fail after its write, which a hand-over could not undo);
//! - the path in the output is not plain ASCII.
//!
//! The one write is the hook file. A write that fails afterwards is Node's to report: a file this run created is
//! removed first, so the tree is as it was found.

use std::env;
use std::ffi::{CString, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::exit;

use super::common::{is_plain_directory, DEFAULT_HOOKS_DIRECTORY};
use super::install::write_file;
use crate::cache::flags::{split, take_value};
use crate::docker::docker_context;
use crate::output::write_streams;
use crate::text::is_ascii_printable;

/// `SECRETS_HOOK_MARKER`.
const MARKER: &str = "# vis:secrets-hook";

/// `SECRETS_HOOK_SCRIPT`.
const SCRIPT: &str = "#!/usr/bin/env sh\n# vis:secrets-hook\n# Scan staged files for secrets before each commit. Remove this block or the whole file to disable.\npnpm exec vis secrets --staged --quiet || exit 1\n";

/// The block the handler appends to a hook that has none.
const APPENDED_BLOCK: &str = "\n\n# vis:secrets-hook\npnpm exec vis secrets --staged --quiet || exit 1\n";

/// What the arguments ask for.
struct Request<'a> {
    /// The positional; `None` is what Node reads as `undefined`.
    target: Option<&'a str>,
    directory: &'a str,
}

/// A target word that cerebro hands over as the text it is and that prints as it is: ASCII letters, digits, `-` and
/// `_`, starting with a letter and not one of the words an argument parser turns into another type.
fn plain_target(word: &str) -> bool {
    let reserved = ["true", "false", "null", "undefined", "nan", "infinity"];

    word.bytes().next().is_some_and(|byte| byte.is_ascii_alphabetic())
        && word.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        && !reserved.iter().any(|reserved| word.eq_ignore_ascii_case(reserved))
}

/// The target and the hooks directory of `hook add …`, or `None` for any other shape (a second positional, a flag
/// the command does not read, a repeated or empty `--hooks-dir`, a directory the parser or `join` would change).
fn parse(args: &[String]) -> Option<Request<'_>> {
    let mut target = None;
    let mut directory = None;
    let mut tokens = args.iter().skip(2);

    while let Some(token) = tokens.next() {
        let (name, inline) = split(token);

        if name == "--hooks-dir" {
            take_value(&mut directory, inline, &mut tokens)?;
        } else if token.starts_with('-') || target.is_some() {
            return None;
        } else {
            target = Some(token.as_str());
        }
    }

    let directory = directory.unwrap_or(DEFAULT_HOOKS_DIRECTORY);

    (is_plain_directory(directory) && target.is_none_or(plain_target)).then_some(Request { target, directory })
}

/// Whether `character` is trimmed by `String.prototype.trimEnd`: JavaScript's white space (which has U+FEFF and not
/// U+0085) and line terminators, which is not Rust's `White_Space`.
fn is_js_space(character: char) -> bool {
    matches!(
        character,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// `/\bvis secrets\b/.test(text)`. JavaScript's `\b` is about ASCII word characters only, so a letter outside ASCII
/// next to the match does not count as one, unlike in Rust's regular expressions.
fn mentions_vis_secrets(text: &str) -> bool {
    const NEEDLE: &str = "vis secrets";

    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let bytes = text.as_bytes();

    text.match_indices(NEEDLE).any(|(start, _)| {
        let before = start.checked_sub(1).map(|index| bytes[index]);
        let after = bytes.get(start + NEEDLE.len()).copied();

        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

/// What the handler does with a hook that exists.
#[derive(Debug, PartialEq, Eq)]
enum Existing {
    /// The managed block is there.
    Managed,
    /// A `vis secrets` line the handler did not write.
    Unmanaged,
    /// Neither: the new content.
    Append(String),
}

fn classify(existing: &str) -> Existing {
    if existing.contains(MARKER) {
        Existing::Managed
    } else if mentions_vis_secrets(existing) {
        Existing::Unmanaged
    } else {
        Existing::Append(format!("{}{APPENDED_BLOCK}", existing.trim_end_matches(is_js_space)))
    }
}

/// `access(2)` of `path` for `mode`, which is also what Node's `accessSync` asks.
fn accessible(path: &Path, mode: libc::c_int) -> bool {
    CString::new(path.as_os_str().as_bytes()).is_ok_and(|path| {
        // SAFETY: `path` is a NUL-terminated string that lives through the call.
        unsafe { libc::access(path.as_ptr(), mode) == 0 }
    })
}

/// A write of the hook the run decided on.
struct Write {
    path: PathBuf,
    content: String,
    /// The file is created by this run; otherwise it is appended to and given mode 0755 afterwards.
    creates: bool,
}

/// What the run prints and writes, decided before anything is done.
struct Plan {
    stdout: String,
    stderr: String,
    exit_code: i32,
    write: Option<Write>,
}

impl Plan {
    fn said(stdout: String) -> Self {
        Self { stdout, stderr: String::new(), exit_code: 0, write: None }
    }

    fn warned(stderr: String) -> Self {
        Self { stdout: String::new(), stderr, exit_code: 0, write: None }
    }

    fn failed(message: String) -> Self {
        Self { stdout: String::new(), stderr: message, exit_code: 1, write: None }
    }
}

fn plan(args: &[String]) -> Option<Plan> {
    let request = parse(args)?;
    let cwd = env::current_dir().ok()?;

    // The handler resolves the hooks directory from the working directory, so only the workspace root is answered.
    if docker_context(&cwd)?.root != cwd {
        return None;
    }

    let directory = request.directory;

    match request.target {
        Some("secrets") => {}
        target => {
            return Some(Plan::failed(format!(
                "Unknown hook add target \"{}\". Currently supported: \"secrets\".\n",
                target.unwrap_or("undefined")
            )));
        }
    }

    let hooks = cwd.join(directory);

    match fs::metadata(&hooks) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return None,
        Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {
            return Some(Plan::failed(format!(
                "Hooks directory {directory}/ does not exist. Run `vis hook install` first.\n"
            )));
        }
        Err(_) => return None,
    }

    let path = hooks.join("pre-commit");
    // `console.log` formats a `%` in its first argument.
    let shown = path.to_str().filter(|shown| is_ascii_printable(shown) && !shown.contains('%'))?;

    match fs::metadata(&path) {
        Ok(metadata) => {
            if !metadata.is_file() {
                return None;
            }

            // `readFileSync(...).toString("utf8")` replaces what is not UTF-8, which this does not reproduce.
            let existing = String::from_utf8(fs::read(&path).ok()?).ok()?;

            match classify(&existing) {
                Existing::Managed => Some(Plan::said(format!("Secrets hook already present in {shown}.\n"))),
                Existing::Unmanaged => Some(Plan::warned(format!(
                    "Found a `vis secrets` invocation in {shown} without the managed marker \u{2014} leaving it untouched.\n"
                ))),
                Existing::Append(content) => {
                    // The `chmod` after the write needs the owner (or root); a failure there could not be undone.
                    // SAFETY: `geteuid` has no arguments and cannot fail.
                    let effective = unsafe { libc::geteuid() };

                    if !accessible(&path, libc::W_OK) || (effective != 0 && metadata.uid() != effective) {
                        return None;
                    }

                    Some(Plan {
                        stdout: format!("Appended secrets scan to {shown}.\n"),
                        stderr: String::new(),
                        exit_code: 0,
                        write: Some(Write { path, content, creates: false }),
                    })
                }
            }
        }
        // A dangling link is written through by Node, and anything else that cannot be looked at is Node's.
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                && fs::symlink_metadata(&path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound) =>
        {
            if !accessible(&hooks, libc::W_OK | libc::X_OK) {
                return None;
            }

            Some(Plan {
                stdout: format!("Created {shown} with a secrets-scan pre-commit check.\n"),
                stderr: String::new(),
                exit_code: 0,
                write: Some(Write { path, content: SCRIPT.to_owned(), creates: true }),
            })
        }
        Err(_) => None,
    }
}

/// Does the write of a plan; `false` when it failed and the tree is as it was found (or as Node can finish it).
fn write(planned: &Write) -> bool {
    if planned.creates {
        // `writeFileSync(path, script, { mode: 0o755 })`.
        if write_file(&planned.path, &planned.content, 0o755).is_err() {
            let _ = fs::remove_file(&planned.path);

            return false;
        }

        return true;
    }

    // `writeFileSync(path, appended)` keeps the mode, then `chmodSync(path, 0o755)`.
    write_file(&planned.path, &planned.content, 0o666).is_ok()
        && fs::set_permissions(&planned.path, fs::Permissions::from_mode(0o755)).is_ok()
}

/// Answers `vis hook add` natively or hands the whole invocation to Node.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let Some(plan) = plan(args) else {
        crate::process::delegate_because(
            "a `hook add` shape the binary does not answer",
            crate::process::Kind::Parity,
            raw_args,
        )
    };

    if plan.write.as_ref().is_some_and(|planned| !write(planned)) {
        crate::process::delegate_because(
            "the hook file could not be written, which only Node reports",
            crate::process::Kind::Parity,
            raw_args,
        );
    }

    write_streams("hook add", &plan.stdout, &plan.stderr);

    exit(plan.exit_code);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(args: &[&str]) -> Vec<String> {
        ["hook", "add"].iter().chain(args).map(|word| (*word).to_owned()).collect()
    }

    fn parsed(args: &[&str]) -> Option<(Option<String>, String)> {
        let owned = words(args);

        parse(&owned).map(|request| (request.target.map(str::to_owned), request.directory.to_owned()))
    }

    #[test]
    fn the_target_and_the_directory_are_read_in_any_order() {
        let secrets = Some(String::from("secrets"));

        assert_eq!(parsed(&["secrets"]), Some((secrets.clone(), ".vis/hooks".into())));
        assert_eq!(parsed(&[]), Some((None, ".vis/hooks".into())));
        assert_eq!(parsed(&["secrets", "--hooks-dir", ".githooks"]), Some((secrets.clone(), ".githooks".into())));
        assert_eq!(parsed(&["--hooks-dir=ci/hooks", "secrets"]), Some((secrets.clone(), "ci/hooks".into())));
        assert_eq!(parsed(&["--hooks-dir", "h", "secrets"]), Some((secrets, "h".into())));
        assert_eq!(parsed(&["Other-1"]), Some((Some("Other-1".into()), ".vis/hooks".into())));
    }

    #[test]
    fn any_other_shape_is_nodes() {
        for rejected in [
            &["secrets", "secrets"][..],
            &["secrets", "--hooks-dir"],
            &["secrets", "--hooks-dir="],
            &["secrets", "--hooks-dir", "a", "--hooks-dir", "b"],
            &["secrets", "--hooks-dir", "../x"],
            &["secrets", "--hooks-dir", "/abs"],
            &["secrets", "--hooks-dir", "a/./b"],
            &["secrets", "--hooks-dir", "1"],
            &["secrets", "--force"],
            &["secrets", "-h"],
            &["--no-hooks-dir", "secrets"],
            &["123"],
            &["true"],
            &["null"],
            &["a b"],
            &["a%s"],
            &["caf\u{e9}"],
            &["-secrets"],
        ] {
            assert!(parsed(rejected).is_none(), "{rejected:?}");
        }
    }

    #[test]
    fn trailing_space_is_the_javascript_set() {
        assert_eq!(classify("#!/bin/sh\n \t\n\n"), Existing::Append(format!("#!/bin/sh{APPENDED_BLOCK}")));
        assert_eq!(classify("x\u{feff}\u{a0}\u{2028}"), Existing::Append(format!("x{APPENDED_BLOCK}")));
        // U+0085 is white space to Rust and not to JavaScript.
        assert_eq!(classify("x\u{85}\n"), Existing::Append(format!("x\u{85}{APPENDED_BLOCK}")));
        assert_eq!(classify(""), Existing::Append(APPENDED_BLOCK.to_owned()));
    }

    #[test]
    fn the_marker_wins_over_an_unmanaged_line() {
        assert_eq!(classify("# vis:secrets-hook\nvis secrets\n"), Existing::Managed);
        assert_eq!(classify("pnpm exec vis secrets --staged\n"), Existing::Unmanaged);
        assert_eq!(classify("echo hi\n"), Existing::Append(format!("echo hi{APPENDED_BLOCK}")));
    }

    #[test]
    fn the_word_boundary_is_ascii() {
        assert!(mentions_vis_secrets("vis secrets"));
        assert!(mentions_vis_secrets("x vis secrets."));
        assert!(mentions_vis_secrets("\u{e9}vis secrets\u{e9}"), "a letter outside ASCII is no word character");
        assert!(mentions_vis_secrets("a-vis secrets-b"));
        assert!(!mentions_vis_secrets("revis secrets"));
        assert!(!mentions_vis_secrets("vis secretsx"));
        assert!(!mentions_vis_secrets("vis_secrets"));
        assert!(!mentions_vis_secrets("vis  secrets"));
        assert!(mentions_vis_secrets("revis secretsx vis secrets"), "a later match counts");
    }

    #[test]
    fn the_appended_text_and_the_script_agree_with_the_handler() {
        assert!(SCRIPT.contains(MARKER));
        assert!(SCRIPT.ends_with("pnpm exec vis secrets --staged --quiet || exit 1\n"));
        assert_eq!(APPENDED_BLOCK, "\n\n# vis:secrets-hook\npnpm exec vis secrets --staged --quiet || exit 1\n");
    }
}
