//! `vis split <package> [--dry-run] [--output <dir>] [--branch <name>] [--remote <url>] [--annotate] [--push] [--remove]
//! [--force]` — the native fast path.
//!
//! The Node handler (`src/commands/split/handler.ts`) resolves the package to a workspace directory and, under
//! `--dry-run`, prints the git commands a real run would execute. This module prints the same lines; it never runs a
//! mutating git command.
//!
//! A real run (`git subtree split`, the new repository, the push and the removal) commits with the identity and the clock of
//! the user's git configuration, so it stays in Node. The binary answers only the part of it that precedes git, where the
//! handler refuses with a `VisUserError`: no `--output`, an `--output` that holds files (without `--force`), and a working
//! tree with uncommitted changes under `--remove`. The last one comes after the handler has made the output directory, so the
//! binary makes it too (`mkdir -p`, the default mode, only in that answer and only when it is missing, and never in a
//! repository with a gitlink, where the directory itself can change what `git status` says). A directory that cannot be made
//! is taken away again before the run goes to Node. A run that gets past the checks goes to Node, with nothing written.
//!
//! The commands it runs are the checks the handler makes, `git rev-parse --is-inside-work-tree` and, for `--remove`,
//! `git status --porcelain` in the workspace root, which write nothing but the refreshed index a `git status` leaves.
//! Everything is worked out before the first byte is printed, and the run goes to Node whenever one of these holds:
//!
//! - the arguments are anything but at most one plain package word and each of `--dry-run`, `--annotate`, `--push`,
//!   `--remove` and `--force` at most once, and `--output`/`-o`, `--branch`/`-b` and `--remote` at most once with a
//!   plain value (see [`parse`]);
//! - the context is not the one the docker commands answer in (see [`crate::docker`]), or `git` cannot be started,
//!   which Node reports as an error of its own;
//! - the workspace is not one [`crate::workspace`] reads, a project directory is not made of plain segments, or the
//!   `defaultBase` of the config is anything but a plain string (a dry run only: a real run does not print it);
//! - a path or a name in the output is not printable ASCII, or the output directory is a path `join` would treat in a way
//!   this does not reproduce, or one that cannot be read as a directory, which Node reports as an error of its own.
//!
//! The mistakes of the handler (no package, no output, an unknown package, an output that is not empty, a dirty tree) and the
//! two of `assertGitRepo` are `VisUserError`s, which the CLI prints as the message alone on stderr with exit status 1.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::{exit, Command, Stdio};

use crate::cache::flags::{split, take_value};
use crate::config_workspace::module_config;
use crate::docker::{docker_context, plain_relative, Context};
use crate::docker_prune::directories_by_name;
use crate::output::write_streams;
use crate::subtree::{has_gitlink, worktree_state, Worktree, DIRTY_WORKTREE};
use crate::text::{is_ascii_graphic, is_ascii_printable};
use crate::workspace::{project_packages, project_packages_vetted};

/// The branch of the new repository when neither `--branch` nor the config names one.
const DEFAULT_BRANCH: &str = "main";

/// What the arguments ask for.
#[derive(Default)]
struct Request<'a> {
    package: Option<&'a str>,
    annotate: bool,
    dry_run: bool,
    force: bool,
    push: bool,
    remove: bool,
    branch: Option<&'a str>,
    output: Option<&'a str>,
    remote: Option<&'a str>,
}

/// The request of `split …`, or `None` for any other shape: a flag the command does not read or that is given in a form
/// the parser of the Node CLI reads differently (`-o=x`, `-ox`, `--`), a repeated flag, an empty or dash-led value and a
/// second positional.
fn parse(args: &[String]) -> Option<Request<'_>> {
    let mut request = Request::default();
    let mut tokens = args.iter().skip(1);

    while let Some(token) = tokens.next() {
        let (name, inline) = split(token);

        match (name, inline) {
            ("--dry-run", None) if !request.dry_run => request.dry_run = true,
            ("--annotate", None) if !request.annotate => request.annotate = true,
            ("--force", None) if !request.force => request.force = true,
            ("--push", None) if !request.push => request.push = true,
            ("--remove", None) if !request.remove => request.remove = true,
            ("--output", _) => take_value(&mut request.output, inline, &mut tokens)?,
            ("-o", None) => take_value(&mut request.output, None, &mut tokens)?,
            ("--branch", _) => take_value(&mut request.branch, inline, &mut tokens)?,
            ("-b", None) => take_value(&mut request.branch, None, &mut tokens)?,
            ("--remote", _) => take_value(&mut request.remote, inline, &mut tokens)?,
            _ if token.starts_with('-') || request.package.is_some() => return None,
            _ => request.package = Some(token),
        }
    }

    Some(request)
}

/// Text the logger prints as it is: printable ASCII, and no `%`, which `console` formats.
fn prints_as_is(text: &str) -> bool {
    is_ascii_printable(text) && !text.contains('%')
}

/// A value or package word that prints as it is and that the parser of the Node CLI hands over as the text it is: non-empty
/// printable ASCII without a space, no `%`, and not led by a dash (a flag). Options and the package are strings there, so
/// `123`, `true` and `.5` arrive as written.
fn plain_text(value: &str) -> bool {
    !value.is_empty() && is_ascii_graphic(value) && !value.contains('%') && !value.starts_with('-')
}

/// `sanitizeGitRefComponent`: a string made into one valid git refname component.
fn sanitize_ref_component(value: &str) -> String {
    let forbidden = |character: char| {
        matches!(character, '\u{0}'..='\u{1f}' | '\u{7f}' | ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\')
    };
    let replaced: String =
        value.replace("@{", "-").replace("..", "-").chars().map(|c| if forbidden(c) { '-' } else { c }).collect();
    let unlocked = match replaced.len().checked_sub(5) {
        Some(start) if replaced.is_char_boundary(start) && replaced[start..].eq_ignore_ascii_case(".lock") => {
            &replaced[..start]
        }
        _ => replaced.as_str(),
    };
    let trimmed = unlocked.trim_start_matches(['.', '/', '-']).trim_end_matches(['.', '/', '-']);

    if trimmed.is_empty() {
        "split".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// `normalizeWorkspacePath`: a leading `./` and trailing slashes dropped.
fn normalize_workspace_path(value: &str) -> &str {
    value.strip_prefix("./").unwrap_or(value).trim_end_matches('/')
}

/// `join(root, output)` of `@visulima/path` for a relative `output`: the segments of both, `.` and empty ones dropped
/// and `..` taking the segment before it. A trailing slash is kept, except on the root itself.
fn join_below(root: &str, output: &str) -> String {
    let mut segments: Vec<&str> = root.split('/').filter(|segment| !segment.is_empty()).collect();

    for segment in output.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }

    let mut joined = format!("/{}", segments.join("/"));

    if output.ends_with('/') && joined != "/" {
        joined.push('/');
    }

    joined
}

/// The output directory as the handler computes it: an absolute `--output` as given, a relative one joined to the
/// workspace root. `None` for a path whose handling this does not reproduce: a backslash, a drive letter and a `//`
/// start, which `isAbsolute` of `@visulima/path` reads as Windows and UNC paths even on Unix.
fn output_directory(root: &str, output: &str) -> Option<String> {
    if output.contains('\\') || output.starts_with("//") {
        return None;
    }

    if output.starts_with('/') {
        return Some(output.to_owned());
    }

    // `C:/x` is absolute to `isAbsolute`, which Node then prints as it is; `C:x` is relative.
    if matches!(output.as_bytes(), [drive, b':', b'/', ..] if drive.is_ascii_alphabetic()) {
        return None;
    }

    Some(join_below(root, output))
}

/// What the run prints.
struct Plan {
    stdout: String,
    stderr: String,
    exit_code: i32,
}

impl Plan {
    fn failed(message: &str) -> Self {
        Self { stdout: String::new(), stderr: format!("{message}\n"), exit_code: 1 }
    }
}

/// Whether `root` is inside a git working tree, as `assertGitRepo` asks; `None` when `git` cannot be run at all.
fn inside_work_tree(root: &Path) -> Option<bool> {
    let output = Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(root)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;

    Some(output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "true")
}

/// `path` when it is made of plain segments and `join` would print it as it is: no leading `./` either, which
/// [`plain_relative`] drops.
fn plain_path(path: &str) -> Option<&str> {
    plain_relative(path).filter(|plain| *plain == path)
}

/// The project a package word names: its name and directory, as `resolvePackageDirectory` finds them.
fn resolve(root: &Path, requested: &str, projects: &[(String, String)]) -> Option<Option<(String, String)>> {
    if let Some((_, directory)) = projects.iter().find(|(name, _)| name == requested) {
        return Some(Some((requested.to_owned(), plain_path(normalize_workspace_path(directory))?.to_owned())));
    }

    let candidate = normalize_workspace_path(requested);

    // `join` would normalise anything but plain segments, and the handler prints the candidate as it is.
    let candidate = plain_path(candidate)?;

    if !root.join(candidate).join("package.json").exists() {
        return Some(None);
    }

    Some(Some((candidate.rsplit('/').next().unwrap_or(candidate).to_owned(), candidate.to_owned())))
}

/// The base branch the handler uses when `--branch` is not given: `defaultBase` of the config, else `main`.
fn default_base(root: &Path, has_config: bool) -> Option<String> {
    if !has_config {
        return Some(DEFAULT_BRANCH.to_owned());
    }

    let (_, config) = module_config(root)?;

    match config.get("defaultBase") {
        None | Some(serde_json::Value::Null) => Some(DEFAULT_BRANCH.to_owned()),
        Some(serde_json::Value::String(base)) if plain_text(base) => Some(base.clone()),
        Some(_) => None,
    }
}

/// `mkdir -p` of `destination`, as `fs.mkdir` with `recursive` makes it (the default mode). When it fails partway the
/// directories this call made are removed again (each only if it is still empty), so the run that is handed to Node
/// starts from the tree it was given, and `false` is returned.
fn make_directory(destination: &Path) -> bool {
    // The deepest directory that is there already; a dangling link counts as there, which `create_dir_all` refuses.
    let missing: Vec<&Path> = destination
        .ancestors()
        .take_while(|path| fs::symlink_metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound))
        .collect();

    if fs::create_dir_all(destination).is_ok() {
        return true;
    }

    // From the deepest down to the shallowest one this call may have made.
    for directory in missing {
        fs::remove_dir(directory).ok();
    }

    false
}

/// What a real run does before it starts git, when that ends in a mistake of the user; `None` when it goes on to git (or
/// to an error of its own), which is Node's.
fn before_git(root: &Path, root_text: &str, request: &Request<'_>) -> Option<Plan> {
    let output = output_directory(root_text, request.output?).filter(|text| prints_as_is(text))?;
    let destination = Path::new(&output);
    // `fs.access` of the destination: anything that cannot be looked at reads as "does not exist".
    let exists = destination.exists();

    if exists {
        // `readdir` fails for a file, which Node reports as an error of its own.
        let occupied = fs::read_dir(destination).ok()?.next().is_some();

        if occupied && !request.force {
            return Some(Plan::failed(&format!("{output} is not empty. Re-run with --force to use it anyway.")));
        }
    }

    // Everything after this is `git`; the one check before it is the working tree under `--remove`.
    if !request.remove {
        return None;
    }

    match worktree_state(root) {
        Worktree::Dirty => {
            // The handler has made the destination by now (`mkdir -p`, the default mode), and the error leaves it there. Node
            // makes it before it asks git, so a repository where a directory changes what `git status` says (a gitlink)
            // is Node's, and so is a destination that cannot be made.
            if !exists && (has_gitlink(root) != Some(false) || !make_directory(destination)) {
                return None;
            }

            Some(Plan::failed(DIRTY_WORKTREE.trim_end()))
        }
        Worktree::Clean | Worktree::Unavailable => None,
    }
}

/// What the run prints, or `None` when Node must answer.
fn plan(args: &[String]) -> Option<Plan> {
    let request = parse(args)?;
    let cwd = env::current_dir().ok()?;
    let Context { root, vetted } = docker_context(&cwd)?;
    let root_text = root.to_str().filter(|text| prints_as_is(text))?;

    if !request.package.is_none_or(plain_text)
        || ![request.branch, request.output, request.remote].into_iter().flatten().all(plain_text)
    {
        return None;
    }

    let Some(requested) = request.package else {
        return Some(Plan::failed("Missing <package>. Pass a project name or a workspace-relative path."));
    };

    if !request.dry_run && request.output.is_none() {
        return Some(Plan::failed(
            "Missing --output <dir>. Pass the destination directory for the new repo (or use --dry-run).",
        ));
    }

    if !inside_work_tree(&root)? {
        return Some(Plan::failed(&format!("Not a git repository: {root_text}. Run inside a git working tree.")));
    }

    let found = match &vetted {
        Some(vetted) => project_packages_vetted(&root, &vetted.ignore)?,
        None => project_packages(&root)?,
    };
    let projects = directories_by_name(found)?;

    let Some((package_name, relative_dir)) = resolve(&root, requested, &projects)? else {
        let mut names: Vec<&str> = projects.iter().map(|(name, _)| name.as_str()).collect();

        names.sort_unstable();

        let known = if names.is_empty() { "(none)".to_owned() } else { names.join(", ") };
        let message = format!("Unknown package \"{requested}\". Known projects: {known}.");

        return prints_as_is(&message).then(|| Plan::failed(&message));
    };

    if !prints_as_is(&relative_dir) {
        return None;
    }

    if !request.dry_run {
        return before_git(&root, root_text, &request);
    }

    let branch = match request.branch {
        Some(branch) => branch.to_owned(),
        None => default_base(&root, vetted.is_some())?,
    };
    let temp_branch = format!("vis/split/{}", sanitize_ref_component(&relative_dir.replace('/', "-")));
    let output = match request.output {
        Some(output) => Some(output_directory(root_text, output).filter(|text| prints_as_is(text))?),
        None => None,
    };
    let annotate = if request.annotate { format!(" --annotate=({package_name}) ") } else { String::new() };
    let mut lines = vec![
        "Dry run \u{2014} no changes will be made. Planned git commands:".to_owned(),
        format!("  git subtree split --prefix={relative_dir}{annotate} -b {temp_branch}"),
    ];

    if let Some(directory) = &output {
        lines.push(format!("  git -C {directory} init -b {branch}"));
        lines.push(format!("  git -C {directory} pull {root_text} {temp_branch}"));
    }

    let target = output.as_deref().unwrap_or("<output>");

    if let Some(remote) = request.remote {
        lines.push(format!("  git -C {target} remote add origin {remote}"));
    }

    if request.push {
        lines.push(format!("  git -C {target} push -u origin {branch}"));
    }

    if request.remove {
        lines.push(format!("  git rm -r {relative_dir} && git commit (in {root_text})"));
    }

    Some(Plan { stdout: lines.iter().map(|line| format!("{line}\n")).collect(), stderr: String::new(), exit_code: 0 })
}

/// Answers `vis split` natively as far as it is read-only, or hands the whole invocation to Node.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let Some(plan) = plan(args) else {
        crate::process::delegate_because(
            "a `split` shape the binary does not answer",
            crate::process::Kind::Parity,
            raw_args,
        )
    };

    write_streams("split", &plan.stdout, &plan.stderr);

    exit(plan.exit_code);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(args: &[&str]) -> Vec<String> {
        std::iter::once("split").chain(args.iter().copied()).map(str::to_owned).collect()
    }

    #[test]
    fn only_the_flags_it_reads_are_answered() {
        let given = words(&["app", "--dry-run", "-o", "../out", "--branch=dev", "--annotate"]);
        let request = parse(&given).expect("parses");

        assert_eq!(request.package, Some("app"));
        assert_eq!(request.output, Some("../out"));
        assert_eq!(request.branch, Some("dev"));
        assert!(request.annotate && !request.push && !request.remove && !request.force);
        assert!(parse(&words(&["--dry-run"])).is_some_and(|request| request.package.is_none() && request.dry_run));
        assert!(parse(&words(&["app", "-o", "x", "--force"])).is_some_and(|request| !request.dry_run && request.force));

        for rejected in [
            &["app", "extra"][..],
            &["app", "--dry-run", "--dry-run"],
            &["app", "--dry-run", "--dry-run=true"],
            &["app", "--dry-run", "extra"],
            &["app", "--dry-run", "-o"],
            &["app", "--dry-run", "-o="],
            &["app", "--dry-run", "-o=x"],
            &["app", "--dry-run", "-ox"],
            &["app", "--dry-run", "-o", "a", "--output", "b"],
            &["app", "--dry-run", "--output", "-a"],
            &["app", "--dry-run", "--no-dry-run"],
            &["app", "--dry-run", "--annotate=false"],
            &["app", "--dry-run", "--"],
            &["app", "--dry-run", "--unknown"],
        ] {
            assert!(parse(&words(rejected)).is_none(), "{rejected:?}");
        }
    }

    #[test]
    fn a_name_is_made_into_one_refname_component() {
        for (value, expected) in [
            ("packages-app", "packages-app"),
            ("a b~c^d:e?f*g[h\\i", "a-b-c-d-e-f-g-h-i"),
            ("a@{b", "a-b"),
            ("a..b", "a-b"),
            ("a...b", "a-.b"),
            ("x.lock", "x"),
            ("x.LOCK", "x"),
            ("x.lock.lock", "x.lock"),
            (".-/x-./", "x"),
            ("...", "split"),
            ("", "split"),
            (".lock", "split"),
            ("a\tb", "a-b"),
        ] {
            assert_eq!(sanitize_ref_component(value), expected, "{value:?}");
        }
    }

    #[test]
    fn a_path_is_made_workspace_relative() {
        assert_eq!(normalize_workspace_path("./packages/a/"), "packages/a");
        assert_eq!(normalize_workspace_path("packages/a///"), "packages/a");
        assert_eq!(normalize_workspace_path("."), ".");
        assert_eq!(normalize_workspace_path("././a"), "./a");
        assert_eq!(plain_path("packages/a"), Some("packages/a"));
        assert_eq!(plain_path("./a"), None);
        assert_eq!(plain_path("a//b"), None);
    }

    #[test]
    fn the_output_directory_is_joined_to_the_root() {
        assert_eq!(output_directory("/r/ws", "/abs//x/").as_deref(), Some("/abs//x/"));
        assert_eq!(output_directory("/r/ws", "../out").as_deref(), Some("/r/out"));
        assert_eq!(output_directory("/r/ws", "out/").as_deref(), Some("/r/ws/out/"));
        assert_eq!(output_directory("/r/ws", "./a/../b//c").as_deref(), Some("/r/ws/b/c"));
        assert_eq!(output_directory("/r/ws", "c:x").as_deref(), Some("/r/ws/c:x"));
        assert_eq!(output_directory("/r/ws", "../../../..").as_deref(), Some("/"));

        for other in ["a\\b", "//host/x", "C:/x", "c:/x"] {
            assert_eq!(output_directory("/r/ws", other), None, "{other}");
        }
    }

    #[test]
    fn a_value_is_plain_when_it_prints_as_it_is() {
        for plain in
            ["main", "../out", "/abs/x", "@s/p", "git@h:x/y.git", "a.b", "_x", "123", "1e3", ".5", "true", "a=b", "~/x"]
        {
            assert!(plain_text(plain), "{plain}");
        }

        for other in ["", "-x", "a b", "\u{e9}", "a%s", "a\tb"] {
            assert!(!plain_text(other), "{other:?}");
        }
    }
}

#[cfg(test)]
mod directory_tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(format!("vis-split-dir-{}-{name}", std::process::id()));

        fs::remove_dir_all(&directory).ok();
        fs::create_dir_all(&directory).expect("create scratch");

        directory
    }

    #[test]
    fn every_missing_directory_is_made() {
        let root = scratch("made");

        assert!(make_directory(&root.join("a/b/c")));
        assert!(root.join("a/b/c").is_dir());

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_directory_that_cannot_be_made_leaves_nothing_behind() {
        let root = scratch("failed");

        fs::write(root.join("file"), "x").expect("write file");
        std::os::unix::fs::symlink("nowhere", root.join("link")).expect("link");

        // A file is in the way, and a dangling link is there already, which `create_dir_all` does not take for a directory.
        assert!(!make_directory(&root.join("file/sub")));
        assert!(!make_directory(&root.join("link")));
        assert!(fs::symlink_metadata(root.join("link")).is_ok());
        // The directories above a name too long for the file system are made first, and taken away again.
        assert!(!make_directory(&root.join("new/deeper").join("x".repeat(300))));
        assert!(!root.join("new").exists());

        let mut names: Vec<_> =
            fs::read_dir(&root).expect("read").map(|entry| entry.expect("entry").file_name()).collect();

        names.sort();

        assert!(names.iter().any(|name| name == "file") && names.iter().any(|name| name == "link"));

        fs::remove_dir_all(&root).ok();
    }
}
