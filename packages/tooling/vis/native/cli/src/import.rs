//! `vis import <source> --prefix <dir> [--dry-run] [--ref <ref>] [-m <message>] [--squash] [--no-register]` — the native
//! fast path.
//!
//! The Node handler (`src/commands/import/handler.ts`) checks the arguments and the target, and for `--dry-run` prints the
//! `git subtree add` line it would run, plus the registration line, through the plain `logger` of the toolbox (info to
//! stdout, no header, the text as it is). It changes nothing and runs no mutating git command in that shape, so this
//! module answers it in full.
//!
//! A run without `--dry-run` merges the history of the source in with `git subtree add` (a commit carrying the clock and the
//! identity of the user's git configuration, and possibly the network) and then edits the workspace config, so the binary
//! answers it only up to the point where the handler would start git: the mistakes below, and a working tree with
//! uncommitted changes, which the handler refuses with `git status --porcelain` before it imports. A run that gets past
//! them, a clean tree, goes to Node before anything is written.
//!
//! The mistakes a user can make are `VisUserError`s, which Node prints as the message alone on stderr with exit status 1.
//! They are answered here in the order the handler checks them: a missing `<source>`, a missing `--prefix`, a root that is
//! not inside a git working tree (see [`crate::subtree`]), a target that exists and, without `--dry-run`, a dirty tree.
//!
//! The run is worked out before anything is printed, and goes to Node, whenever one of these holds:
//!
//! - the arguments are anything but the flags above, each at most once, with a non-empty value that does not start with a
//!   dash, and at most one positional;
//! - a value holds a control character, which a terminal would act on;
//! - the context is not the one the other read-only commands answer (see [`crate::docker`]);
//! - the prefix is not a path of plain segments below the root, which `join` would normalise;
//! - `git` cannot be started, which Node reports as an error of its own;
//! - the text to print is too long for Node to deliver whole on a pipe.

use std::env;
use std::ffi::OsString;
use std::process::exit;

use crate::cache::flags::{split, take_value};
use crate::docker::{docker_context, plain_relative};
use crate::output::{node_may_cut_short, write_streams};
use crate::subtree::{inside_work_tree, not_a_repository, worktree_state, Repository, Worktree, DIRTY_WORKTREE};

/// What the arguments ask for.
#[derive(Default)]
struct Request<'a> {
    dry_run: bool,
    source: Option<&'a str>,
    prefix: Option<&'a str>,
    reference: Option<&'a str>,
    message: Option<&'a str>,
    squash: bool,
    no_register: bool,
}

/// A word the parser of the Node CLI may read as the value of a flag that takes none (`true`, `false`, `1` and `0` are
/// read so; the rest of the spellings of a yes or a no are named too, so a change of parser cannot make them a source).
fn is_boolean_word(word: &str) -> bool {
    ["true", "false", "1", "0", "yes", "no", "on", "off", "t", "f", "y", "n"]
        .iter()
        .any(|known| word.eq_ignore_ascii_case(known))
}

/// The flags of [`Request`], or `None` for any other shape: a flag given twice (Node keeps the last
/// value, and a boolean given twice may be read as a count), a flag or alias form this does not read, an empty
/// positional, a second positional.
fn parse(args: &[String]) -> Option<Request<'_>> {
    let mut request = Request::default();
    let mut after_boolean = false;
    let mut tokens = args.iter().skip(1);

    while let Some(token) = tokens.next() {
        let (name, inline) = split(token);
        let follows_boolean = std::mem::replace(&mut after_boolean, false);

        match (name, inline) {
            ("--dry-run", None) if !request.dry_run => (request.dry_run, after_boolean) = (true, true),
            ("--squash", None) if !request.squash => (request.squash, after_boolean) = (true, true),
            ("--no-register", None) if !request.no_register => (request.no_register, after_boolean) = (true, true),
            ("--prefix", _) | ("-p", None) => take_value(&mut request.prefix, inline, &mut tokens)?,
            ("--ref", _) | ("-r", None) => take_value(&mut request.reference, inline, &mut tokens)?,
            ("--message", _) | ("-m", None) => take_value(&mut request.message, inline, &mut tokens)?,
            // An empty source reads as a missing one in the handler, but the parser may drop it before it gets there.
            _ if token.is_empty() || token.starts_with('-') || request.source.is_some() => return None,
            // A flag without a value may take the word after it as one: `--squash false` is no source.
            _ if follows_boolean && is_boolean_word(token) => return None,
            _ => request.source = Some(token),
        }
    }

    Some(request)
}

/// What the run prints, decided before anything is printed.
struct Plan {
    stdout: String,
    stderr: String,
    exit_code: i32,
}

impl Plan {
    fn failed(message: String) -> Self {
        Self { stdout: String::new(), stderr: message, exit_code: 1 }
    }
}

/// `normalizeWorkspacePath`: a leading `./` and trailing slashes dropped.
fn normalized(prefix: &str) -> &str {
    prefix.strip_prefix("./").unwrap_or(prefix).trim_end_matches('/')
}

fn plan(args: &[String]) -> Option<Plan> {
    let request = parse(args)?;

    // Every value is printed as it is, which is only the same text when no terminal control is in it.
    if [request.source, request.prefix, request.reference, request.message]
        .into_iter()
        .flatten()
        .any(|value| value.chars().any(char::is_control))
    {
        return None;
    }

    let cwd = env::current_dir().ok()?;
    let root = docker_context(&cwd)?.root;

    let Some(source) = request.source else {
        return Some(Plan::failed("Missing <source>. Pass a git repository URL or local path to import.\n".to_owned()));
    };

    let Some(prefix) = request.prefix else {
        return Some(Plan::failed(
            "Missing --prefix <dir>. Pass the target directory in the monorepo (e.g. packages/tooling/foo).\n"
                .to_owned(),
        ));
    };

    // `join(root, prefix)` leaves a path of plain segments as it is. `plain_relative` also drops a leading `./`, which the
    // handler has dropped already and prints again when a second one is left (`././q`), so that shape is Node's.
    let prefix = normalized(prefix);
    let prefix = plain_relative(prefix).filter(|plain| *plain == prefix)?;
    let shown_root = root.to_str().filter(|shown| !shown.chars().any(char::is_control))?;

    match inside_work_tree(&root) {
        Repository::Inside => {}
        Repository::Outside => return Some(Plan::failed(not_a_repository(shown_root))),
        Repository::Unavailable => return None,
    }

    // `fs.access` of the target: any failure, a missing entry or one that cannot be looked at, reads as "does not exist".
    if root.join(prefix).exists() {
        return Some(Plan::failed(format!(
            "Target \"{prefix}\" already exists. git subtree add requires a non-existent prefix.\n"
        )));
    }

    // Past this point the handler starts git: a clean tree is imported into, which is Node's to do.
    if !request.dry_run {
        return match worktree_state(&root) {
            Worktree::Dirty => Some(Plan::failed(DIRTY_WORKTREE.to_owned())),
            Worktree::Clean | Worktree::Unavailable => None,
        };
    }

    let squash = if request.squash { " --squash" } else { "" };
    let message = request.message.map_or_else(String::new, |message| format!(" -m \"{message}\""));
    let reference = request.reference.unwrap_or("HEAD");
    let mut stdout = format!(
        "Dry run \u{2014} no changes will be made. Planned steps:\n  git subtree add --prefix={prefix}{squash}{message} {source} {reference}\n"
    );

    if !request.no_register {
        stdout.push_str(&format!(
            "  register {prefix} into the workspace config (skipped if already covered by an existing glob)\n"
        ));
    }

    // Node cuts a document that is too long short on a pipe.
    if node_may_cut_short(stdout.len()) {
        return None;
    }

    Some(Plan { stdout, stderr: String::new(), exit_code: 0 })
}

/// Answers `vis import` natively as far as it is read-only, or hands the whole invocation to Node.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let Some(plan) = plan(args) else {
        crate::process::delegate_because(
            "an `import` shape the binary does not answer",
            crate::process::Kind::Parity,
            raw_args,
        )
    };

    write_streams("import", &plan.stdout, &plan.stderr);

    exit(plan.exit_code);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(args: &[&str]) -> Vec<String> {
        std::iter::once("import").chain(args.iter().copied()).map(str::to_owned).collect()
    }

    #[test]
    fn the_flags_are_read_in_any_spelling_and_order() {
        let owned = words(&[
            "-p",
            "packages/foo",
            "src",
            "--ref=main",
            "--message",
            "hi",
            "--squash",
            "--no-register",
            "--dry-run",
        ]);
        let request = parse(&owned).expect("a native shape");

        assert_eq!(
            (request.source, request.prefix, request.reference, request.message, request.squash, request.no_register),
            (Some("src"), Some("packages/foo"), Some("main"), Some("hi"), true, true)
        );
    }

    #[test]
    fn a_run_without_a_dry_run_is_read_too() {
        let owned = words(&["src", "--prefix", "p"]);

        assert!(parse(&owned).is_some_and(|request| !request.dry_run));
        assert!(parse(&words(&[])).is_some_and(|request| !request.dry_run && request.source.is_none()));
        assert!(parse(&words(&["--dry-run"])).is_some_and(|request| request.dry_run));
    }

    #[test]
    fn every_shape_node_may_read_differently_is_nodes() {
        for rejected in [
            &["--dry-run", "--dry-run"][..],
            &["--dry-run", "--squash", "--squash"],
            &["--dry-run", "--no-register", "--no-register"],
            &["--dry-run", "--prefix", "a", "-p", "b"],
            &["--dry-run", "--ref", "a", "--ref=b"],
            &["--dry-run", "-m", "a", "--message", "b"],
            &["--dry-run", "--prefix"],
            &["--dry-run", "--prefix="],
            &["--dry-run", "--prefix", "-x"],
            &["--dry-run", "--prefix", "--squash"],
            &["--dry-run", "-p=a"],
            &["--dry-run", "-pa"],
            &["--dry-run=false"],
            &["--dry-run", "--squash=true"],
            &["--dry-run", "--no-dry-run"],
            &["--dry-run", "--register"],
            &["--dry-run", "--force"],
            &["--dry-run", "a", "b"],
            &["--dry-run", "-"],
            &["--dry-run", ""],
            &["", "--dry-run"],
            &["--dry-run", "--", "a"],
        ] {
            assert!(parse(&words(rejected)).is_none(), "{rejected:?}");
        }
    }

    #[test]
    fn a_word_after_a_flag_without_a_value_may_be_its_value() {
        for word in ["true", "false", "1", "0", "TRUE", "No"] {
            for flag in ["--dry-run", "--squash", "--no-register"] {
                assert!(parse(&words(&["--prefix", "p", "--dry-run", flag, word])).is_none(), "{flag} {word}");
            }
        }

        // Anywhere else the same word is a source, and any other word after a flag is one too.
        assert_eq!(parse(&words(&["true", "--dry-run"])).expect("a native shape").source, Some("true"));
        assert_eq!(parse(&words(&["--dry-run", "--squash", "src"])).expect("a native shape").source, Some("src"));
        assert_eq!(parse(&words(&["--dry-run", "--prefix", "true"])).expect("a native shape").prefix, Some("true"));
    }

    #[test]
    fn a_source_with_an_equals_sign_is_a_source() {
        let owned = words(&["a=b", "--dry-run"]);

        assert_eq!(parse(&owned).expect("a native shape").source, Some("a=b"));
    }

    #[test]
    fn a_prefix_is_normalised_like_the_handler_does() {
        assert_eq!(normalized("./packages/foo///"), "packages/foo");
        assert_eq!(normalized("packages/foo"), "packages/foo");
        assert_eq!(normalized("././a"), "./a");
        assert_eq!(normalized("./"), "");
    }
}
