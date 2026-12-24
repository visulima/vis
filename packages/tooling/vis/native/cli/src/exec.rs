//! Native `vis exec <command> [args...]` — run a local `node_modules/.bin`
//! command: directly when it is in the `.bin` chain of the working directory, else
//! via the project's package manager (no remote fallback).
//!
//! Matches the Node *lean* exec path (`src/cli-exec.ts` → `src/commands/exec`):
//! the runtime is resolved from `--runtime` / `VIS_RUNTIME` / lockfile detection,
//! and `vis.config.ts` is intentionally NOT read (same trade-off the lean path
//! documents). Flag surface mirrors `src/commands/exec/index.ts`.
//!
//! A bare command name that is in the `node_modules/.bin` of the working directory or an ancestor runs directly,
//! the way Node's `runLocalExec` runs it, and never reaches a package manager: the file is started without a
//! shell, every argument is one `argv` entry, `PATH` gets the `.bin` chain in front (`withEnhancedPath`), the
//! working directory and stdio are the caller's, and the exit status is the child's (1 for a child killed by a
//! signal). Neither the runtime nor the installer is looked at on this path, as in Node. It is answered on unix
//! only: on Windows Node itself starts only a `.exe` shim directly, so the run stays with Node there.
//!
//! The arguments are read by the tree `manifest.json` describes (see [`crate::clap_tree`], `parse_trailing`): options
//! up to the command, and from the command on every word is the program's. What Node does that this path does not
//! reproduce goes to Node before anything is started or printed: an option or word the tree does not know before the
//! command (Node answers it with its own error), a global output option (`--verbose`, `--no-color`, ...), a word after
//! the command that Node's own option parser reads (`-v`, `--no-color`, a `--`, ...), a file that cannot be started
//! (Node prints the error), and, for a command that is not a local binary, a runtime that is neither `node` nor
//! `bun` (Node's error text) and an installer chosen by `VIS_INSTALLER`, `aube` on `PATH` or Corepack.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use vis_core::detect::detect_package_manager;
use vis_core::resolve::{resolve_exec, ExecOptions};

use crate::clap_tree::{self, Outcome};
use crate::error::{self, WrapperError};
use crate::pm_run::run_resolved;
use crate::process::{delegate_because, node_exit_code, reason, Kind};

struct Parsed {
    runtime: Option<String>,
    opts: ExecOptions,
}

/// Entry point. `args` is the full invocation including the leading `exec`, `raw_args` the same argv as
/// the OS gave it (what a hand-off to Node replays). Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    // `DEBUG` and `CEREBRO_*` make Node trace the command before it runs; this path prints none of that.
    if !crate::node_context::debug_output_is_default() {
        crate::process::delegate_because(
            "`DEBUG` or `CEREBRO_*` makes Node trace the command",
            crate::process::Kind::Parity,
            raw_args,
        );
    }

    error::finish(try_run(args, raw_args))
}

/// How many directories `collectNodeModulesBinDirs` walks up from the working directory at most.
const MAX_ANCESTOR_WALK: usize = 64;

/// The `node_modules/.bin` of `cwd` and of each ancestor, nearest first: the chain Node puts in front of `PATH`
/// and searches for the command (`collectNodeModulesBinDirs`). Not checked for existence.
fn bin_directories(cwd: &Path) -> Vec<PathBuf> {
    cwd.ancestors().take(MAX_ANCESTOR_WALK).map(|directory| directory.join("node_modules").join(".bin")).collect()
}

/// The file `command` names in the `.bin` chain of `cwd`, as Node's `resolveLocalBin` finds it: the first
/// directory, nearest first, that holds an entry of that name (a symlink counts when its target exists). A name
/// with a path separator is an explicit path and never matches.
fn local_bin(command: &str, cwd: &Path) -> Option<PathBuf> {
    let extensions: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat", ".ps1", ""] } else { &[""] };

    if command.contains(['/', '\\']) {
        return None;
    }

    bin_directories(cwd).iter().find_map(|bin| {
        extensions
            .iter()
            .map(|extension| bin.join(format!("{command}{extension}")))
            .find(|candidate| candidate.exists())
    })
}

/// Whether the call targets one package, which is what lets Node run a local binary directly.
fn single_package(opts: &ExecOptions) -> bool {
    !opts.recursive
        && !opts.workspace_root
        && !opts.parallel
        && !opts.reverse
        && !opts.shell_mode
        && opts.filter.is_empty()
}

/// Whether Node, not this path, must pick the package manager for a command that is no local binary: it rejects
/// a runtime that is neither node nor bun, and it picks the installer from `VIS_INSTALLER`, `aube` on `PATH` and
/// Corepack, where this path reads the lockfile.
fn installer_left_to_node(parsed: &Parsed, cwd: &Path) -> bool {
    let unknown_runtime = crate::x::requested_runtime(parsed.runtime.as_deref())
        .is_some_and(|(_, runtime)| runtime != "node" && runtime != "bun");

    unknown_runtime
        || env::var_os("VIS_INSTALLER").is_some()
        || crate::pm_detect::binary_on_path("aube")
        || crate::pm_detect::corepack_applies(cwd)
}

/// Whether Node's option parser reads `word` after the command, or changes how it reaches the command: the `--` that
/// follows the command, `--env-file`, which the Node runtime itself reads from the command line, and every option
/// the command or the lean entry declares ([`clap_tree::names_an_option`]). Over-inclusive on purpose: a word that is
/// handed over only costs the fast path, one that is run wrongly costs a wrong answer.
fn node_reads_any(words: &[String]) -> bool {
    words.iter().any(|word| word == "--" || word.strip_prefix("--").is_some_and(|name| name.starts_with("env-file")))
        || clap_tree::names_an_option(&["exec"], words)
}

/// `PATH` as Node builds it for a command in `cwd` (`buildEnhancedPath`): the `.bin` chain joined with `:`, then
/// the caller's `PATH` unless it is unset or empty.
fn enhanced_path(directories: &[PathBuf], existing: Option<&OsStr>) -> OsString {
    let mut path = OsString::new();

    for (index, directory) in directories.iter().enumerate() {
        if index > 0 {
            path.push(":");
        }

        path.push(directory);
    }

    if let Some(existing) = existing.filter(|existing| !existing.is_empty()) {
        path.push(":");
        path.push(existing);
    }

    path
}

/// The first bytes of the executable formats the kernel starts without help: ELF, Mach-O (both byte orders, 32
/// and 64 bit) and the universal Mach-O header.
const NATIVE_EXECUTABLE_HEADERS: [[u8; 4]; 7] = [
    [0x7f, b'E', b'L', b'F'],
    [0xfe, 0xed, 0xfa, 0xce],
    [0xfe, 0xed, 0xfa, 0xcf],
    [0xce, 0xfa, 0xed, 0xfe],
    [0xcf, 0xfa, 0xed, 0xfe],
    [0xca, 0xfe, 0xba, 0xbe],
    [0xbe, 0xba, 0xfe, 0xca],
];

/// Whether `file` starts with a `#!` line or a native executable header, which is what makes the kernel start it. A
/// file with neither (a script without an interpreter line) is started by Node with an error and by this
/// process's spawn through `sh` on some platforms, so it is not run here.
fn starts_as_program(file: &Path) -> bool {
    // Opening a FIFO (or a link to one) for reading waits for a writer, so only a regular file is ever opened.
    if !std::fs::metadata(file).is_ok_and(|metadata| metadata.is_file()) {
        return false;
    }

    let mut head = [0_u8; 4];
    let Ok(length) = File::open(file).and_then(|mut opened| opened.read(&mut head)) else {
        return false;
    };

    head[..length].starts_with(b"#!") || NATIVE_EXECUTABLE_HEADERS.iter().any(|header| head[..length] == header[..])
}

/// Starts the local binary the way Node's `runLocalExec` does and returns the exit status to adopt. What Node
/// would not do the same way goes to Node before anything is started: a platform where only a `.exe` shim starts
/// directly, text that is not UTF-8 (Node decodes it), a `Path` variable (Node rewrites it too), a command that starts
/// with a dash, and a file that cannot be started (Node prints the error).
fn run_local(binary: &Path, parsed: &Parsed, directory: &Path, raw_args: &[OsString]) -> i32 {
    if !cfg!(unix) {
        delegate_because(reason::EXEC_LOCAL_BIN_PLATFORM, Kind::of(reason::EXEC_LOCAL_BIN_PLATFORM), raw_args);
    }

    let existing = env::var_os("PATH");

    if raw_args.iter().any(|argument| argument.to_str().is_none())
        || directory.to_str().is_none()
        || existing.as_deref().is_some_and(|path| path.to_str().is_none())
        || env::var_os("Path").is_some()
        || env::vars_os().any(|(name, value)| name.to_str().is_none() || value.to_str().is_none())
    {
        delegate_because(reason::EXEC_LOCAL_BIN_TEXT, Kind::of(reason::EXEC_LOCAL_BIN_TEXT), raw_args);
    }

    let opts = &parsed.opts;

    // A command that starts with a dash (only after a `--`) is found in `.bin` only as a file of that name, which Node
    // reads as an option when it looks at its own arguments.
    if opts.command.starts_with('-') {
        delegate_because(reason::EXEC_OPTION, Kind::of(reason::EXEC_OPTION), raw_args);
    }

    // A file the kernel does not start by itself fails in Node; the library call this path makes would hand it
    // to `sh` on some platforms.
    if !starts_as_program(binary) {
        delegate_because(reason::EXEC_LOCAL_BIN_START, Kind::of(reason::EXEC_LOCAL_BIN_START), raw_args);
    }

    // Node sets cerebro's default output level in its own environment, which the child inherits.
    let status = Command::new(binary)
        .args(&opts.args)
        .current_dir(directory)
        .env("PATH", enhanced_path(&bin_directories(directory), existing.as_deref()))
        .env("CEREBRO_OUTPUT_LEVEL", "32")
        .status();

    match status {
        Ok(status) => node_exit_code(status),
        Err(_) => delegate_because(reason::EXEC_LOCAL_BIN_START, Kind::of(reason::EXEC_LOCAL_BIN_START), raw_args),
    }
}

/// Runs the command and returns the exit status to adopt, or the failure to report.
fn try_run(args: &[String], raw_args: &[OsString]) -> Result<i32, WrapperError> {
    let Some(parsed) = parse(&args[1..]) else {
        delegate_because(reason::EXEC_OPTION, Kind::of(reason::EXEC_OPTION), raw_args);
    };
    let opts = &parsed.opts;

    if opts.command.is_empty() {
        return Err(WrapperError::usage("exec", "No command specified. Usage: vis exec <command> [args...]"));
    }

    // Node's `process.cwd()` throws when there is no working directory, with a report only it prints.
    let Ok(directory) = env::current_dir() else {
        delegate_because(reason::EXEC_LOCAL_BIN_TEXT, Kind::of(reason::EXEC_LOCAL_BIN_TEXT), raw_args);
    };

    // A local binary is started directly, before any package manager is chosen (Node's `runLocalExec`).
    if single_package(opts) {
        if let Some(binary) = local_bin(&opts.command, &directory) {
            return Ok(run_local(&binary, &parsed, &directory, raw_args));
        }
    }

    if installer_left_to_node(&parsed, &directory) {
        delegate_because("an `exec` directory or installer choice that Node decides", Kind::Parity, raw_args);
    }

    let Parsed { runtime, opts } = parsed;
    let cwd = directory.to_string_lossy().into_owned();
    let (pm, version) = resolve_pm(runtime.as_deref(), &cwd);

    let resolved = resolve_exec(&pm, &version, opts).map_err(|error| WrapperError::usage("exec", error.to_string()))?;

    run_resolved("exec", &resolved, Path::new(&cwd))
}

/// Resolve the package manager + version to drive `resolve_exec`. A `bun` runtime
/// (flag or VIS_RUNTIME) forces bun; otherwise the PM is detected from the cwd.
fn resolve_pm(runtime: Option<&str>, cwd: &str) -> (String, String) {
    if crate::x::requested_runtime(runtime).is_some_and(|(_, runtime)| runtime == "bun") {
        return ("bun".to_owned(), String::new());
    }

    let detected = detect_package_manager(cwd, None);

    (detected.name, detected.version.unwrap_or_default())
}

/// Whether the tokens before the command name one of the options that take a single value (a boolean, or `--runtime`)
/// twice, by name, by alias or inside a cluster (`-r -r`, `-cc`, `--r -r`): Node reads a repeated one as a list and fails.
fn repeats_a_flag(head: &[String]) -> bool {
    const FLAGS: [(&str, Option<char>); 6] = [
        ("recursive", Some('r')),
        ("parallel", None),
        ("reverse", None),
        ("shell-mode", Some('c')),
        ("workspace-root", Some('w')),
        ("runtime", None),
    ];

    let mut seen = [0_u8; FLAGS.len()];

    for token in head {
        let mut bump = |index: usize| seen[index] = seen[index].saturating_add(1);

        if let Some(long) = token.strip_prefix("--") {
            let name = long.split('=').next().unwrap_or(long);

            for (index, (flag, alias)) in FLAGS.iter().enumerate() {
                if name == *flag || alias.is_some_and(|letter| name.len() == 1 && name.starts_with(letter)) {
                    bump(index);
                }
            }
        } else if let Some(short) = token.strip_prefix('-') {
            for letter in short.chars() {
                for (index, (_, alias)) in FLAGS.iter().enumerate() {
                    if *alias == Some(letter) {
                        bump(index);
                    }
                }
            }
        }
    }

    seen.iter().any(|count| *count > 1)
}

/// The ids of the options and the positional the tree reports that this path reproduces; any other the command or
/// the lean entry declares (`--verbose`, `--debug`, `--quiet`, `--color`, `--no-color`, `--version`, `--help`) changes
/// what Node prints or sets for the program, so the run is Node's.
const NATIVE_IDS: [&str; 8] =
    ["filter", "parallel", "positional:command", "recursive", "reverse", "runtime", "shell-mode", "workspace-root"];

/// Reads the arguments after `exec` with the tree the manifest describes. `None` is a hand-over to Node, decided before
/// anything is started: a token before the command that the command does not know (Node reports a missing command), a
/// value that is missing or that clap and Node read differently (`--filter` with no value, `--filter=a`, which Node goes on
/// to extend with the next words), an option this path does not reproduce, and a word after the command that
/// Node's own option parser reads.
fn parse(tokens: &[String]) -> Option<Parsed> {
    let Outcome::Parsed(found) = clap_tree::parse_trailing(&["exec"], tokens) else { return None };

    if !found.passed().iter().all(|id| NATIVE_IDS.contains(id)) {
        return None;
    }

    let mut words = found.positionals("command").into_iter();
    let command = words.next().unwrap_or_default().to_owned();
    let rest: Vec<String> = words.map(str::to_owned).collect();

    // With no command at all, only the bare `vis exec` is reported here (see `try_run`): an option that took the
    // words (`-F a eslint`) is Node's to read.
    if (command.is_empty() && !tokens.is_empty())
        || node_reads_any(&rest)
        // The lean entry turns its debug output on for a `--debug` anywhere in the arguments, after a `--` too.
        || command == "--debug"
        || repeats_a_flag(&tokens[..tokens.len() - rest.len() - usize::from(!command.is_empty())])
    {
        return None;
    }

    let opts = ExecOptions {
        command,
        args: rest,
        shell_mode: found.flag("shell-mode"),
        recursive: found.flag("recursive"),
        workspace_root: found.flag("workspace-root"),
        parallel: found.flag("parallel"),
        reverse: found.flag("reverse"),
        filter: found.values("filter").into_iter().map(str::to_owned).collect(),
    };

    Some(Parsed { opts, runtime: found.value("runtime").map(str::to_owned) })
}

#[cfg(test)]
mod tests {
    use std::ffi::{OsStr, OsString};
    use std::path::{Path, PathBuf};

    use super::{
        bin_directories, enhanced_path, local_bin, node_reads_any, parse, single_package, starts_as_program,
        MAX_ANCESTOR_WALK,
    };

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn first_positional_is_the_command() {
        let parsed = parse(&args(&["eslint"])).unwrap();

        assert_eq!(parsed.opts.command, "eslint");
        assert!(parsed.opts.args.is_empty());
    }

    #[test]
    fn vis_flags_before_the_command_are_consumed() {
        let parsed = parse(&args(&["-r", "-w", "eslint"])).unwrap();

        assert!(parsed.opts.recursive);
        assert!(parsed.opts.workspace_root);
        assert_eq!(parsed.opts.command, "eslint");
    }

    #[test]
    fn filter_before_the_command_takes_the_command_too_unless_a_separator_ends_it() {
        // `--filter=a` and `-F a` are Node's `multiple` option: it takes the command after them too, so both are Node's.
        assert!(parse(&args(&["-F", "@scope/a", "--filter=@scope/b", "eslint"])).is_none());
        assert!(parse(&args(&["--filter=a", "eslint"])).is_none());
        assert!(parse(&args(&["-F", "a", "eslint"])).is_none());

        let parsed = parse(&args(&["-F", "@scope/a", "--", "eslint"])).unwrap();

        assert_eq!(parsed.opts.filter, ["@scope/a"]);
        assert_eq!(parsed.opts.command, "eslint");
    }

    #[test]
    fn a_cluster_of_known_flags_is_read_as_node_reads_it() {
        let parsed = parse(&args(&["-rc", "eslint"])).unwrap();

        assert!(parsed.opts.recursive && parsed.opts.shell_mode);
        assert_eq!(parsed.opts.command, "eslint");
    }

    #[test]
    fn what_node_reads_or_refuses_beyond_the_plain_shapes_is_node_s() {
        for shape in [
            &["-r", "-r", "eslint"][..],
            &["--parallel", "--parallel", "eslint"],
            &["-cc", "eslint"],
            &["-c", "--shell-mode", "eslint"],
            &["--r", "-r", "eslint"],
            &["--runtime=bun", "--runtime=node", "eslint"],
            &["eslint", "--r"],
            &["eslint", "--c"],
            &["eslint", "--V=1"],
            &["eslint", "-a-b"],
            &["--", "--debug"],
        ] {
            assert!(parse(&args(shape)).is_none(), "{shape:?}");
        }

        // Each flag once, and the same letters as the tool's words.
        assert!(parse(&args(&["-r", "-c", "eslint", "-x"])).is_some());
        assert!(parse(&args(&["eslint", "--rr", "-k=a-b"])).is_some());
    }

    #[test]
    fn a_command_after_a_double_dash_may_start_with_a_dash() {
        let parsed = parse(&args(&["--", "--help"])).unwrap();

        assert_eq!(parsed.opts.command, "--help");
        assert!(parsed.opts.args.is_empty());
    }

    #[test]
    fn double_dash_separates_the_command() {
        let parsed = parse(&args(&["-r", "--", "eslint", "."])).unwrap();

        assert!(parsed.opts.recursive);
        assert_eq!(parsed.opts.command, "eslint");
        assert_eq!(parsed.opts.args, ["."]);
    }

    #[test]
    fn runtime_flag_in_both_forms() {
        assert_eq!(parse(&args(&["--runtime", "bun", "x"])).unwrap().runtime.as_deref(), Some("bun"));
        assert_eq!(parse(&args(&["--runtime=bun", "x"])).unwrap().runtime.as_deref(), Some("bun"));
        assert_eq!(parse(&args(&["--runtime=", "x"])).unwrap().runtime.as_deref(), Some(""));
    }

    #[test]
    fn tokens_after_the_command_are_forwarded_verbatim() {
        // Tool flags after the command are forwarded to the tool, as the Node handler does with `rawUnknown`.
        let parsed = parse(&args(&["eslint", "--fix", "src"])).unwrap();

        assert_eq!(parsed.opts.command, "eslint");
        assert_eq!(parsed.opts.args, ["--fix", "src"]);

        let parsed = parse(&args(&["-c", "tool", "-x", "--y=1", "-1", "a & b"])).unwrap();

        assert!(parsed.opts.shell_mode);
        assert_eq!(parsed.opts.args, ["-x", "--y=1", "-1", "a & b"]);
    }

    #[test]
    fn what_node_answers_for_an_option_before_the_command_is_node_s() {
        for shape in [
            &["--frobnicate", "eslint"][..],
            &["-z", "eslint"],
            &["-r", "--frobnicate", "eslint"],
            &["--filter"],
            &["-F"],
            &["--runtime"],
            &["--parallel=1", "eslint"],
            &["--parallel", "true", "eslint"],
        ] {
            assert!(parse(&args(shape)).is_none(), "{shape:?}");
        }
    }

    #[test]
    fn a_global_option_this_path_does_not_reproduce_is_node_s() {
        for shape in [
            &["--verbose", "eslint"][..],
            &["-v", "eslint"],
            &["--debug", "eslint"],
            &["-q", "eslint"],
            &["--no-color", "eslint"],
            &["--color", "eslint"],
            &["--version", "eslint"],
            &["-V", "eslint"],
            &["eslint", "--no-color"],
            &["eslint", "-v"],
        ] {
            assert!(parse(&args(shape)).is_none(), "{shape:?}");
        }
    }

    #[test]
    fn a_bare_exec_is_left_to_the_caller_and_any_other_missing_command_is_node_s() {
        assert!(parse(&args(&[])).unwrap().opts.command.is_empty());
        assert!(parse(&args(&["-r"])).is_none());
        assert!(parse(&args(&["-F", "a", "eslint"])).is_none());
    }

    #[test]
    fn a_local_bin_is_found_in_the_nearest_ancestor_and_never_by_path() {
        let root = std::env::temp_dir().join(format!("vis-exec-bin-{}", std::process::id()));
        let app = root.join("packages").join("app");
        let bin = root.join("node_modules").join(".bin");

        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(bin.join("eslint"), "").unwrap();

        assert_eq!(local_bin("eslint", &app), Some(bin.join("eslint")));
        assert_eq!(local_bin("prettier", &app), None);
        assert_eq!(local_bin("./node_modules/.bin/eslint", &app), None);
        assert_eq!(local_bin("../eslint", &app), None);

        // The nearest directory that holds the name wins.
        let near = app.join("node_modules").join(".bin");

        std::fs::create_dir_all(&near).unwrap();
        std::fs::write(near.join("eslint"), "").unwrap();

        assert_eq!(local_bin("eslint", &app), Some(near.join("eslint")));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_bin_chain_walks_up_to_the_root_and_stops_at_sixty_four_directories() {
        let chain = bin_directories(Path::new("/a/b"));

        assert_eq!(
            chain,
            [
                PathBuf::from("/a/b/node_modules/.bin"),
                PathBuf::from("/a/node_modules/.bin"),
                PathBuf::from("/node_modules/.bin"),
            ]
        );
        assert_eq!(bin_directories(Path::new("/")), [PathBuf::from("/node_modules/.bin")]);

        let deep: PathBuf = std::iter::once("/".to_owned()).chain((0..80).map(|level| format!("d{level}"))).collect();

        assert_eq!(bin_directories(&deep).len(), MAX_ANCESTOR_WALK);
    }

    #[test]
    fn path_is_the_bin_chain_then_the_callers_path_with_no_trailing_separator() {
        let chain = [PathBuf::from("/a/node_modules/.bin"), PathBuf::from("/node_modules/.bin")];

        assert_eq!(
            enhanced_path(&chain, Some(OsStr::new("/usr/bin:/bin"))),
            OsString::from("/a/node_modules/.bin:/node_modules/.bin:/usr/bin:/bin")
        );
        assert_eq!(
            enhanced_path(&chain, Some(OsStr::new(""))),
            OsString::from("/a/node_modules/.bin:/node_modules/.bin")
        );
        assert_eq!(enhanced_path(&chain, None), OsString::from("/a/node_modules/.bin:/node_modules/.bin"));
    }

    #[test]
    fn only_a_file_the_kernel_starts_by_itself_is_run_here() {
        let directory = std::env::temp_dir().join(format!("vis-exec-head-{}", std::process::id()));
        let write = |name: &str, content: &[u8]| {
            let path = directory.join(name);

            std::fs::write(&path, content).unwrap();

            path
        };

        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();

        assert!(starts_as_program(&write("script", b"#!/bin/sh\nexit 0\n")));
        assert!(starts_as_program(&write("short", b"#!x")));
        assert!(starts_as_program(&write("elf", b"\x7fELF\x02\x01")));
        assert!(starts_as_program(&write("macho", &[0xcf, 0xfa, 0xed, 0xfe, 0, 0])));
        assert!(!starts_as_program(&write("plain", b"echo hi\n")));
        assert!(!starts_as_program(&write("empty", b"")));
        assert!(!starts_as_program(&directory));
        assert!(!starts_as_program(&directory.join("missing")));

        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn a_call_targets_one_package_unless_a_workspace_option_says_otherwise() {
        let plain = parse(&args(&["eslint", "."])).unwrap().opts;

        assert!(single_package(&plain));

        for flag in [&["-r"][..], &["-w"], &["--parallel"], &["--reverse"], &["-c"], &["-F", "a", "--"]] {
            let words: Vec<&str> = flag.iter().copied().chain(["eslint"]).collect();

            assert!(!single_package(&parse(&args(&words)).unwrap().opts), "{flag:?}");
        }
    }

    #[test]
    fn node_reads_the_option_words_cerebro_owns_and_forwards_the_rest() {
        for word in [
            "--",
            "-v",
            "-q",
            "-h",
            "-V",
            "-c",
            "-r",
            "-w",
            "-F",
            "-rc",
            "-xv",
            "-c=1",
            "--verbose",
            "--quiet",
            "--debug",
            "--help",
            "--version",
            "--color",
            "--no-color",
            "--runtime",
            "--runtime=bun",
            "--filter=a",
            "--shell-mode",
            "--recursive",
            "--parallel",
            "--reverse",
            "--workspace-root",
            "--no-verbose",
            "--no-quiet",
            "--no-recursive",
            "--no-workspace-root=x",
            "--env-file=x",
            "--env-file-if-exists=x",
        ] {
            assert!(node_reads_any(&args(&[word])), "{word}");
        }

        for word in [
            "a & b",
            "$HOME",
            "*",
            "",
            "-",
            "-x",
            "-p",
            "-fix",
            "-1",
            "--fix",
            "--no-cache",
            "--Verbose",
            "--camelCase",
            "--shellMode",
            "--verb",
            "--list=a",
            "src/**/*.ts",
            "--flag=value with spaces",
        ] {
            assert!(!node_reads_any(&args(&[word])), "{word}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_in_bin_is_not_opened() {
        let path = std::env::temp_dir().join(format!("vis-exec-fifo-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);

        assert!(std::process::Command::new("mkfifo").arg(&path).status().is_ok_and(|status| status.success()));
        // Opening it for reading would wait for a writer forever.
        assert!(!starts_as_program(&path));
        assert!(!starts_as_program(Path::new("/definitely/not/a/file")));

        std::fs::remove_file(&path).unwrap();
    }
}
