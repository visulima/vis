//! What the `hook` commands share: the hooks directory, the standard stages and the arguments that name them.

use crate::cache::flags;

pub(super) const DEFAULT_HOOKS_DIRECTORY: &str = ".vis/hooks";

/// The standard git hooks, `HOOKS` in `src/commands/hook/constants.ts`. Sorted by byte order, which is also the
/// order `localeCompare` gives these names (the parity suite lists all of them).
pub(super) const STAGES: [&str; 14] = [
    "applypatch-msg",
    "commit-msg",
    "post-applypatch",
    "post-checkout",
    "post-commit",
    "post-merge",
    "post-rewrite",
    "pre-applypatch",
    "pre-auto-gc",
    "pre-commit",
    "pre-merge-commit",
    "pre-push",
    "pre-rebase",
    "prepare-commit-msg",
];

/// What `hook list` and `hook uninstall` ask for: the hooks directory, and the lines Node prints for the tokens the
/// command does not declare (it takes no positional, so it rejects them).
pub(super) struct Request {
    pub(super) directory: String,
    pub(super) rejection: Option<String>,
}

/// What a `hook` command ends a run with.
pub(super) enum Reply {
    /// The text Node prints on stdout.
    Text(String),
    /// The lines Node prints on stderr for a token the command does not know; the run exits 1.
    Rejection(String),
}

/// Parses the arguments of `hook <subcommand>` with the tree `manifest.json` describes (see [`crate::clap_tree`]).
///
/// `None` is a hand-over to Node: a flag or word the tree does not decide, a global option, a `--hooks-dir` given twice
/// (an array in Node), and a directory that is not [`is_plain_directory`] (empty, dash-led, number-like, absolute...).
pub(super) fn request(args: &[String], subcommand: &str) -> Option<Request> {
    if args.first().map(String::as_str) != Some("hook") || args.get(1).map(String::as_str) != Some(subcommand) {
        return None;
    }

    let arguments = flags::parse_command(&["hook", subcommand], args.get(2..)?, &[], &["hooks-dir"], None)?;
    let directory = match arguments.parsed.value("hooks-dir") {
        Some(value) if is_plain_directory(value) => value.to_owned(),
        Some(_) => return None,
        None => DEFAULT_HOOKS_DIRECTORY.to_owned(),
    };

    Some(Request { directory, rejection: arguments.rejection })
}

/// The hooks directory the arguments of `hook <subcommand>` ask for, or `None` when the invocation is not a shape this
/// module (`validate` and `install`, which take the same option) answers.
#[cfg_attr(not(unix), allow(dead_code))]
pub(super) fn parse(args: &[String], subcommand: &str) -> Option<String> {
    match args {
        [command, name] if command == "hook" && name == subcommand => Some(DEFAULT_HOOKS_DIRECTORY.to_owned()),
        [command, name, flag, value] if command == "hook" && name == subcommand && flag == "--hooks-dir" => {
            is_plain_directory(value).then(|| value.clone())
        }
        [command, name, flag] if command == "hook" && name == subcommand => {
            let value = flag.strip_prefix("--hooks-dir=")?;

            is_plain_directory(value).then(|| value.to_owned())
        }
        _ => None,
    }
}

/// A relative path of plain segments that the argument parser keeps as the string it is: no segment is empty, `.`
/// or `..` (the handler normalises the path it reads and prints the one it was given), and the value could not be
/// read as a number, a boolean or a flag.
pub(super) fn is_plain_directory(value: &str) -> bool {
    let first = value.chars().next();
    let starts_plain = first.is_some_and(|character| character.is_ascii_alphabetic() || character == '_')
        || (first == Some('.')
            && value.chars().nth(1).is_some_and(|character| character.is_ascii_alphabetic() || character == '_'));
    let reserved = ["true", "false", "null", "undefined", "nan", "infinity"];

    starts_plain
        && !reserved.iter().any(|word| value.eq_ignore_ascii_case(word))
        && value.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        })
}
