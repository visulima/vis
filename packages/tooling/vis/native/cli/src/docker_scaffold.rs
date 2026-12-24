//! `vis docker scaffold --focus <names> [--out <dir>] [--include-sources] [--no-prune-lockfile]` — the native fast path.
//!
//! The Node handler (`scaffoldExecute` in `src/commands/docker/handler.ts`, with `scaffoldDockerContext` in
//! `src/util/docker.ts`) clears `<out>/workspace` and `<out>/sources`, copies the root manifests, the `package.json`
//! and `project.json` of every project in the focus closure and (with `--include-sources`) the source tree of each
//! focus project, writes `<out>/vis-docker-manifest.json` and prints two lines. This module writes the same tree and
//! prints the same lines.
//!
//! With `--no-prune-lockfile` every lockfile is copied verbatim. Without it Node prunes each lockfile it finds, one pruner
//! per package manager, and the binary answers the run only when the root holds no lockfile but a `pnpm-lock.yaml` that
//! [`crate::docker_lockfile`] reads, prunes and writes as Node does (it logs a line for the lockfile before the two lines
//! below). The root the binary finds is the one with a `pnpm-lock.yaml` (see [`crate::node_context::monorepo_root`]), so a
//! root without any lockfile has no native root and goes to Node whole, and any other lockfile next to the pnpm one is
//! Node's, because its pruner is.
//!
//! The whole run is worked out before anything is removed or written, and goes to Node, before it prints or touches the
//! disk, whenever one of these holds:
//!
//! - the arguments are anything but `--focus`, `--out`, `--include-sources` and `--no-prune-lockfile`, each at most once,
//!   with plain values (an unknown option or word is Node's error, printed here in Node's words as `vis list` does);
//! - the lockfile to prune is not a plain UTF-8 file in the subset [`crate::docker_lockfile`] reads, or is one Node's pruner
//!   fails on (it then logs the failure and copies the file);
//! - the context is not the one the other read-only commands answer, or the workspace is not one [`crate::graph`]
//!   reads (a config or a non-JavaScript project that changes the projects, a pattern it does not reproduce);
//! - `--focus` names no project, or one that does not exist (Node fails with a stack trace);
//! - `--out` is not a relative path of plain segments, has a symbolic link, `.git` or `node_modules` in it, or
//!   overlaps the directory of any project;
//! - something that is copied is not a plain file or directory this process can read: a symbolic link (a lockfile and
//!   a manifest are copied as links by Node, the entries of a source tree are skipped), a special file, a file with a
//!   set-user-id, set-group-id or sticky bit, a name that is not ASCII, a directory or file it cannot open;
//! - a directory it would clear is not a plain directory this process can remove in full (see [`crate::removal`]), or
//!   the manifest it would replace is not a plain file.
//!
//! A write that fails despite the checks (a race, or a restriction no check sees) is handed to Node after the fact:
//! the run is idempotent, since Node clears the same two directories first, so what it then reports is its own.

use std::collections::HashSet;
use std::env;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::exit;

use crate::clap_tree::{self, Outcome};
use crate::docker::{docker_context, plain_relative, plain_value, Context};
use crate::docker_lockfile;
use crate::graph::{project_graph_vetted_with_manifests, project_graph_with_manifests, ProjectGraph};
use crate::output::write_streams;
use crate::removal::{may_modify, removable_directory};
use crate::text::is_ascii_printable;

/// The manifest `prune` reads, written next to the two directories.
const MANIFEST_FILENAME: &str = "vis-docker-manifest.json";

/// The output directory when `--out` is not given.
const DEFAULT_OUT: &str = ".vis/docker";

/// The files of the workspace root that go into `workspace/`, in `ROOT_MANIFEST_FILES` order.
const ROOT_MANIFEST_FILES: [&str; 9] = [
    "package.json",
    "pnpm-workspace.yaml",
    ".npmrc",
    "vis.config.ts",
    "vis.config.mts",
    "vis.config.cts",
    "vis.config.js",
    "vis.config.mjs",
    "vis.config.cjs",
];

/// The lockfiles a pruner exists for (`LOCKFILE_FILES`): with pruning on, one of them present is Node's, but for the pnpm one,
/// which [`crate::docker_lockfile`] prunes.
const LOCKFILES: [&str; 6] =
    ["bun.lock", "bun.lockb", "npm-shrinkwrap.json", "package-lock.json", "pnpm-lock.yaml", "yarn.lock"];

/// The files of a project that go into `workspace/<project>/`.
const PROJECT_MANIFEST_FILES: [&str; 2] = ["package.json", "project.json"];

/// The options a run may carry; any other one given (a global option too) is Node's.
const ALLOWED: [&str; 4] = ["focus", "include-sources", "no-prune-lockfile", "out"];

/// What the arguments ask for.
struct Request {
    focus: String,
    out: String,
    include_sources: bool,
    prune_lockfile: bool,
}

/// What the arguments come to.
enum Parsed {
    Request(Request),
    /// A strict command was given tokens it does not know: the lines Node prints on stderr (no final newline).
    Rejection(String),
}

/// A value Node's parser hands over as the text it is, and that names a path: no empty or dash-led text, printable
/// ASCII with no space, and a first character that cannot start a number.
fn plain_path_value(value: &str) -> bool {
    let mut bytes = value.bytes();
    let first = bytes.next();

    crate::text::is_ascii_graphic(value)
        && match first {
            Some(byte) if byte.is_ascii_alphabetic() || byte == b'_' => true,
            // `.vis`, `./out`: a dot that is not the start of a number (`.5`).
            Some(b'.') => bytes.next().is_some_and(|second| !second.is_ascii_digit()),
            _ => false,
        }
}

/// The request in `args` (`["docker", "scaffold", ...]`), a rejection, or `None` for a shape Node must answer.
fn parse(args: &[String]) -> Option<Parsed> {
    let tokens = args.get(2..)?;
    let mut seen: HashSet<&str> = HashSet::new();

    // A repeated option is an array or the last value in Node's parser; either way it is not the binary's.
    for token in tokens {
        if token.starts_with("--") && !seen.insert(token.split_once('=').map_or(token.as_str(), |(name, _)| name)) {
            return None;
        }
    }

    match clap_tree::parse(&["docker", "scaffold"], tokens) {
        Outcome::Parsed(parsed) => {
            if !parsed.passed().iter().all(|name| ALLOWED.contains(name)) {
                return None;
            }

            let focus = parsed.value("focus").filter(|focus| plain_value(focus))?.to_owned();
            let out = match parsed.value("out") {
                Some(out) if plain_path_value(out) => out.to_owned(),
                Some(_) => return None,
                None => DEFAULT_OUT.to_owned(),
            };

            Some(Parsed::Request(Request {
                focus,
                out,
                include_sources: parsed.flag("include-sources"),
                prune_lockfile: !parsed.flag("no-prune-lockfile"),
            }))
        }
        Outcome::Rejected(rejection) => rejection
            .before
            .passed()
            .iter()
            .all(|name| ALLOWED.contains(name))
            .then_some(Parsed::Rejection(rejection.text)),
        Outcome::Passthrough | Outcome::Decline => None,
    }
}

/// The projects of the focus closure in the order Node's set holds them: the focus names, then what each of them
/// reaches through `dependencies`, `devDependencies` and `peerDependencies`, breadth first (`resolveFocusProjects`).
fn closure(focus: &[String], graph: &ProjectGraph) -> Vec<String> {
    let mut projects: Vec<String> = Vec::new();

    for name in focus {
        if !projects.contains(name) {
            projects.push(name.clone());
        }
    }

    for start in focus {
        let mut visited: HashSet<&str> = HashSet::from([start.as_str()]);
        let mut queue: Vec<&str> = vec![start.as_str()];
        let mut next = 0;

        while let Some(current) = queue.get(next).copied() {
            next += 1;

            for edge in graph.projects.get(current).map_or(&[][..], |project| project.edges.as_slice()) {
                if visited.insert(edge.target.as_str()) {
                    queue.push(edge.target.as_str());

                    if !projects.contains(&edge.target) {
                        projects.push(edge.target.clone());
                    }
                }
            }
        }
    }

    projects
}

/// A project name this run may print and write: the characters of a package name, which no formatter and no JSON
/// escape treats in a way of its own.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'@' | b'/' | b'.' | b'_' | b'-' | b'~' | b'+'))
}

/// Whether `path` is a file this run copies as Node does: a plain file (not a link, a directory or a special file),
/// with no set-user-id, set-group-id or sticky bit, that this process can open. `Ok(false)` when it does not exist.
fn copyable_file(path: &Path) -> Option<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => (metadata.is_file() && metadata.permissions().mode() & 0o7000 == 0 && File::open(path).is_ok())
            .then_some(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

/// What the run writes, decided before anything is done.
struct Plan {
    out_dir: PathBuf,
    /// The directories to create, in order; each is created with its parents.
    directories: Vec<PathBuf>,
    /// The files to copy, source and destination, whose parent directories are in `directories`.
    files: Vec<(PathBuf, PathBuf)>,
    /// The lockfile as pruned, with the place it is written to: Node writes it in place of the copy.
    pruned: Option<(PathBuf, String)>,
    manifest: String,
    stdout: String,
}

/// Whether one of two relative paths is the other or below it, component-wise (`ab` is not below `a`). Case is ignored,
/// because on a case-insensitive file system `Packages/a` and `packages/a` are one directory.
fn overlaps(first: &Path, second: &Path) -> bool {
    let lower = |path: &Path| PathBuf::from(path.to_string_lossy().to_ascii_lowercase());
    let (first, second) = (lower(first), lower(second));

    first.starts_with(&second) || second.starts_with(&first)
}

/// The path with every link resolved: the nearest directory that exists is resolved and the parts that do not yet exist
/// follow it as they are.
fn real_path(path: &Path) -> Option<PathBuf> {
    let existing = path.ancestors().find(|ancestor| ancestor.exists())?;
    let rest = path.strip_prefix(existing).ok()?;

    Some(existing.canonicalize().ok()?.join(rest))
}

/// `root/out`, when no part of it that exists is a link or a file, none is `.git` or `node_modules`, and the directory
/// that would hold the first new part can be written to.
fn output_directory(root: &Path, out: &str) -> Option<PathBuf> {
    let relative = plain_relative(out)?;
    let mut path = root.to_path_buf();
    let mut missing = false;

    for component in Path::new(relative).components() {
        let Component::Normal(name) = component else { return None };

        if name == ".git" || name == "node_modules" {
            return None;
        }

        path.push(name);

        if missing {
            continue;
        }

        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return None,
            Err(error) if error.kind() == io::ErrorKind::NotFound => missing = true,
            Err(_) => return None,
        }
    }

    // The nearest directory that exists is the one a new directory is made in.
    let existing = path.ancestors().find(|ancestor| ancestor.is_dir())?;

    may_modify(existing).then_some(path)
}

/// The directories and files of the source tree `source` that Node copies to `destination`
/// (`copyTreeExcludingNodeModules`), or `None` for anything it would not copy as this does.
fn source_tree(
    source: &Path,
    destination: &Path,
    directories: &mut Vec<PathBuf>,
    files: &mut Vec<(PathBuf, PathBuf)>,
) -> Option<()> {
    directories.push(destination.to_path_buf());

    for entry in fs::read_dir(source).ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name().into_string().ok()?;

        // `join` of Node reads a backslash as a separator, and the entry is then one it cannot find.
        if !name.is_ascii() || name.contains('\\') {
            return None;
        }

        if name == "node_modules" || name == ".git" {
            continue;
        }

        let kind = entry.file_type().ok()?;

        if kind.is_symlink() {
            continue;
        }

        if kind.is_dir() {
            source_tree(&entry.path(), &destination.join(&name), directories, files)?;
        } else if kind.is_file() && copyable_file(&entry.path())? {
            files.push((entry.path(), destination.join(&name)));
        } else {
            return None;
        }
    }

    Some(())
}

fn plan(args: &[String]) -> Option<Result<Plan, String>> {
    let parsed = parse(args)?;
    let cwd = env::current_dir().ok()?;
    let Context { root, vetted } = docker_context(&cwd)?;

    let request = match parsed {
        Parsed::Rejection(text) => return Some(Err(text)),
        Parsed::Request(request) => request,
    };

    let (graph, _) = match &vetted {
        Some(vetted) => project_graph_vetted_with_manifests(&root, &vetted.ignore)?,
        None => project_graph_with_manifests(&root)?,
    };

    // `focus.split(",").map(trim).filter(Boolean)`; a value of plain text has nothing to trim.
    let focus: Vec<String> = request.focus.split(',').filter(|name| !name.is_empty()).map(str::to_owned).collect();

    if focus.is_empty() || focus.iter().any(|name| !graph.projects.contains_key(name)) {
        return None;
    }

    // Node copies a tree once per name, and a file copied over its own copy takes the mode the umask leaves.
    if request.include_sources && focus.iter().enumerate().any(|(index, name)| focus[..index].contains(name)) {
        return None;
    }

    let projects = closure(&focus, &graph);

    if !projects.iter().all(|name| plain_name(name)) {
        return None;
    }

    let out_dir = output_directory(&root, &request.out)?;
    let out_relative = out_dir.strip_prefix(&root).ok()?.to_path_buf();

    // A directory named like a root file Node copies would be copied into itself.
    let first = out_relative.components().next()?.as_os_str().to_str()?.to_ascii_lowercase();

    if ROOT_MANIFEST_FILES.iter().chain(&LOCKFILES).any(|name| name.to_ascii_lowercase() == first) {
        return None;
    }

    // The scaffold clears and fills directories of its own; a project inside or around them would be read and cleared,
    // by its name and by where the directories really are (a linked parent leads to the same place under another name).
    let real_out = real_path(&out_dir)?;

    for project in graph.projects.values() {
        let directory = Path::new(&project.directory);

        if overlaps(&out_relative, directory) || overlaps(&real_out, &real_path(&root.join(directory))?) {
            return None;
        }
    }

    // A project tree that holds another focus tree is copied over itself, which `cpSync` and `fs::copy` do not agree on
    // for a read-only file.
    let focus_directories: Vec<&Path> = focus
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|name| graph.projects.get(name).map(|project| Path::new(project.directory.as_str())))
        .collect::<Option<_>>()?;

    if focus_directories
        .iter()
        .enumerate()
        .any(|(index, first)| focus_directories[index + 1..].iter().any(|second| overlaps(first, second)))
    {
        return None;
    }

    let workspace_dir = out_dir.join("workspace");
    let sources_dir = out_dir.join("sources");
    let manifest_path = out_dir.join(MANIFEST_FILENAME);

    // What is cleared is a plain directory this process can empty, and what is replaced is a plain file.
    for directory in [&workspace_dir, &sources_dir] {
        match fs::symlink_metadata(directory) {
            Ok(_) if !removable_directory(directory, &out_dir) => return None,
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }

    match fs::symlink_metadata(&manifest_path) {
        Ok(metadata) if !metadata.is_file() => return None,
        Ok(_) if !may_modify(&out_dir) => return None,
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }

    let mut directories = vec![workspace_dir.clone()];
    let mut files: Vec<(PathBuf, PathBuf)> = Vec::new();

    for name in ROOT_MANIFEST_FILES {
        if copyable_file(&root.join(name))? {
            files.push((root.join(name), workspace_dir.join(name)));
        }
    }

    for name in &projects {
        let directory = &graph.projects.get(name)?.directory;

        // `ensureDir` runs before each copy, so the directory is made even for a manifest that is not there.
        directories.push(workspace_dir.join(directory));

        for manifest in PROJECT_MANIFEST_FILES {
            let source = root.join(directory).join(manifest);

            if copyable_file(&source)? {
                files.push((source, workspace_dir.join(directory).join(manifest)));
            }
        }
    }

    let mut pruned = None;
    let mut notice = String::new();

    for lockfile in LOCKFILES {
        let source = root.join(lockfile);
        let exists = fs::symlink_metadata(&source).is_ok();

        if exists && request.prune_lockfile {
            // The other pruners are Node's, and so is a lockfile that only exists as a link.
            if lockfile != "pnpm-lock.yaml" || !copyable_file(&source)? {
                return None;
            }

            let text = String::from_utf8(fs::read(&source).ok()?).ok()?;
            let roots: Vec<&str> = projects
                .iter()
                .map(|name| graph.projects.get(name).map(|project| project.directory.as_str()))
                .collect::<Option<_>>()?;

            // The importers of the closure are matched as the text Node holds, which is the plain path of each project.
            if !roots.iter().all(|directory| directory.is_empty() || plain_relative(directory) == Some(directory)) {
                return None;
            }

            let result = docker_lockfile::prune(&text, &roots)?;

            notice = format!("{}\n", result.message);
            pruned = Some((workspace_dir.join(lockfile), result.content));

            continue;
        }

        if copyable_file(&source)? {
            files.push((source, workspace_dir.join(lockfile)));
        }
    }

    if request.include_sources {
        directories.push(sources_dir.clone());

        for name in &focus {
            let directory = &graph.projects.get(name)?.directory;
            let source = root.join(directory);

            // Node skips a link and copies a directory; the project directory is one of the two.
            if !fs::symlink_metadata(&source).ok()?.is_dir() {
                return None;
            }

            source_tree(&source, &sources_dir.join(directory), &mut directories, &mut files)?;
        }
    }

    let mut sorted = projects.clone();

    sorted.sort();

    let shown = out_dir.to_str().filter(|shown| is_ascii_printable(shown) && !shown.contains('%'))?;
    // `JSON.stringify(value, null, 2)` and the newline `writeFileSync` is given.
    let manifest =
        format!("{}\n", serde_json::to_string_pretty(&serde_json::json!({ "focus": focus, "projects": sorted })).ok()?);
    let stdout = format!(
        "{notice}Scaffolded {} project(s) into {shown}\nFocus closure: {}\n",
        projects.len(),
        sorted.join(", ")
    );

    Some(Ok(Plan { out_dir, directories, files, pruned, manifest, stdout }))
}

/// Writes the scaffold; an error is a write Node must report.
fn write(plan: &Plan) -> io::Result<()> {
    for directory in [plan.out_dir.join("workspace"), plan.out_dir.join("sources")] {
        match fs::remove_dir_all(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }

    for directory in &plan.directories {
        fs::create_dir_all(directory)?;
    }

    for (source, destination) in &plan.files {
        // The mode of the source is the mode of the copy, as `cpSync` leaves it.
        fs::copy(source, destination)?;
    }

    // `writeFileSync` leaves the mode the umask allows.
    if let Some((destination, content)) = &plan.pruned {
        fs::write(destination, content)?;
    }

    // `@visulima/fs` stages the write in a sibling and renames it over the target.
    let target = plan.out_dir.join(MANIFEST_FILENAME);
    let staged = plan.out_dir.join(format!(".{MANIFEST_FILENAME}.{}.tmp", std::process::id()));
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged)
        .and_then(|mut file| file.write_all(plan.manifest.as_bytes()))
        .and_then(|()| fs::rename(&staged, &target));

    if written.is_err() {
        let _ = fs::remove_file(&staged);
    }

    written
}

/// Answers `vis docker scaffold` natively or hands the whole invocation to Node.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    // The words are printed and compared as text, which one that is not UTF-8 would not survive.
    let planned = if raw_args.iter().all(|argument| argument.to_str().is_some()) { plan(args) } else { None };

    let Some(planned) = planned else {
        crate::process::delegate_because(
            "a `docker scaffold` shape the binary does not answer",
            crate::process::Kind::Parity,
            raw_args,
        )
    };

    match planned {
        Err(text) => {
            write_streams("docker scaffold", "", &format!("{text}\n"));

            exit(1);
        }
        Ok(plan) => {
            if write(&plan).is_err() {
                crate::process::delegate_because(
                    "a write failed, which only Node reports",
                    crate::process::Kind::Parity,
                    raw_args,
                );
            }

            write_streams("docker scaffold", &plan.stdout, "");

            exit(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::graph::{Edge, EdgeKind, Project, ProjectType};

    fn words(args: &[&str]) -> Vec<String> {
        ["docker", "scaffold"].iter().chain(args).map(|word| (*word).to_owned()).collect()
    }

    fn request(args: &[&str]) -> Option<(String, String, bool, bool)> {
        let owned = words(args);

        match parse(&owned)? {
            Parsed::Request(request) => {
                Some((request.focus, request.out, request.include_sources, request.prune_lockfile))
            }
            Parsed::Rejection(_) => None,
        }
    }

    #[test]
    fn the_four_options_are_read_once_each() {
        assert_eq!(request(&["--focus=app"]), Some(("app".into(), ".vis/docker".into(), false, true)));
        assert_eq!(
            request(&["--focus", "a,b", "--out=ctx", "--include-sources", "--no-prune-lockfile"]),
            Some(("a,b".into(), "ctx".into(), true, false))
        );
        // The one given last of `--x` and `--no-x` wins, so a `--prune-lockfile` is Node's.
        assert_eq!(request(&["--focus=a", "--prune-lockfile"]), None);
        assert_eq!(request(&["--focus=a", "--no-prune-lockfile", "--prune-lockfile"]), None);
    }

    #[test]
    fn any_other_shape_is_nodes() {
        for rejected in [
            &[][..],
            &["--focus"],
            &["--focus="],
            &["--focus=-a"],
            &["--focus=a", "--focus=b"],
            &["--focus=a b"],
            &["--focus=é"],
            &["--focus=a", "--out"],
            &["--focus=a", "--out=/abs"],
            &["--focus=a", "--out=-x"],
            &["--focus=a", "--out=5"],
            &["--focus=a", "--out=.5"],
            &["--focus=a", "--out="],
            &["--focus=a", "--include-sources=false"],
            &["--focus=a", "--no-prune-lockfile", "--no-prune-lockfile"],
            &["--focus=a", "--cwd", "."],
            &["--focus=a", "--debug"],
            &["--focus=a", "--quiet"],
        ] {
            assert!(request(rejected).is_none(), "{rejected:?}");
        }
    }

    #[test]
    fn an_unknown_token_is_rejected_in_nodes_words() {
        let owned = words(&["--focus=app", "--bogus"]);

        match parse(&owned) {
            Some(Parsed::Rejection(text)) => assert_eq!(text, "Found unknown option \"--bogus\""),
            _ => panic!("a rejection"),
        }

        assert!(parse(&words(&["--focus=app", "extra"])).is_some_and(|parsed| matches!(parsed, Parsed::Rejection(_))));
        assert!(
            parse(&words(&["--bogus", "--debug"])).is_none(),
            "a global option changes what Node does around the error"
        );
    }

    #[test]
    fn a_path_value_starts_with_a_letter_an_underscore_or_a_dot_that_is_no_number() {
        for plain in ["out", "_x", ".vis/docker", "./ctx", "a/b.c"] {
            assert!(plain_path_value(plain), "{plain}");
        }

        for other in ["", "-x", "5", ".5", ".", "/abs", "a b", "é", "@a"] {
            assert!(!plain_path_value(other), "{other:?}");
        }
    }

    fn project(directory: &str, edges: &[&str]) -> Project {
        Project {
            directory: directory.to_owned(),
            project_type: ProjectType::Library,
            edges: edges
                .iter()
                .map(|target| Edge { source: String::new(), target: (*target).to_owned(), kind: EdgeKind::Static })
                .collect(),
        }
    }

    #[test]
    fn the_closure_is_the_focus_then_what_each_reaches_breadth_first() {
        let projects: BTreeMap<String, Project> = [
            ("a", project("a", &["b", "c"])),
            ("b", project("b", &["d"])),
            ("c", project("c", &["d", "a"])),
            ("d", project("d", &[])),
            ("e", project("e", &["d"])),
        ]
        .into_iter()
        .map(|(name, project)| (name.to_owned(), project))
        .collect();
        let graph = ProjectGraph { order: projects.keys().cloned().collect(), projects };
        let names = |focus: &[&str]| closure(&focus.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>(), &graph);

        assert_eq!(names(&["a"]), ["a", "b", "c", "d"]);
        assert_eq!(names(&["e", "a"]), ["e", "a", "d", "b", "c"]);
        assert_eq!(names(&["a", "a"]), ["a", "b", "c", "d"]);
    }

    #[test]
    fn paths_overlap_by_component_and_without_regard_to_case() {
        for (first, second) in [("a", "a"), ("a/b", "a"), ("a", "a/b"), ("Packages/a", "packages/a/out")] {
            assert!(overlaps(Path::new(first), Path::new(second)), "{first} {second}");
        }

        for (first, second) in [("ab", "a"), ("a/b", "a/c"), ("packages", "apps")] {
            assert!(!overlaps(Path::new(first), Path::new(second)), "{first} {second}");
        }
    }

    #[test]
    fn only_the_characters_of_a_package_name_are_printed() {
        for plain in ["app", "@scope/app", "a.b_c-d", "a~b+c"] {
            assert!(plain_name(plain), "{plain}");
        }

        for other in ["", "a b", "a\"b", "a\\b", "a%b", "é", "a,b"] {
            assert!(!plain_name(other), "{other:?}");
        }
    }

    #[test]
    fn the_output_directory_stays_clear_of_links_and_what_is_not_a_directory() {
        let root = std::env::temp_dir().join(format!("vis-docker-scaffold-out-{}", std::process::id()));

        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("real")).expect("create the scratch directory");
        fs::write(root.join("file"), "x").expect("write a file");
        std::os::unix::fs::symlink("real", root.join("link")).expect("make a link");

        assert_eq!(output_directory(&root, "a/b"), Some(root.join("a/b")));
        assert_eq!(output_directory(&root, "real/b"), Some(root.join("real/b")));

        for rejected in ["link", "link/x", "file", "file/x", ".git/x", "a/node_modules", "", "/abs", "a/../b", "."] {
            assert_eq!(output_directory(&root, rejected), None, "{rejected:?}");
        }

        fs::remove_dir_all(&root).expect("remove the scratch directory");
    }

    #[test]
    fn only_a_plain_readable_file_is_copied() {
        let root = std::env::temp_dir().join(format!("vis-docker-scaffold-copy-{}", std::process::id()));

        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("dir")).expect("create the scratch directory");
        fs::write(root.join("plain"), "x").expect("write a file");
        fs::write(root.join("sticky"), "x").expect("write a file");
        fs::set_permissions(root.join("sticky"), fs::Permissions::from_mode(0o1644)).expect("set the sticky bit");
        std::os::unix::fs::symlink("plain", root.join("link")).expect("make a link");

        assert_eq!(copyable_file(&root.join("plain")), Some(true));
        assert_eq!(copyable_file(&root.join("missing")), Some(false));
        assert_eq!(copyable_file(&root.join("dir")), None);
        assert_eq!(copyable_file(&root.join("link")), None);
        assert_eq!(copyable_file(&root.join("sticky")), None);

        fs::remove_dir_all(&root).expect("remove the scratch directory");
    }

    #[test]
    fn a_source_tree_skips_links_node_modules_and_git() {
        let root = std::env::temp_dir().join(format!("vis-docker-scaffold-tree-{}", std::process::id()));

        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src/node_modules/x")).expect("create the scratch directory");
        fs::create_dir_all(root.join("src/.git")).expect("create .git");
        fs::create_dir_all(root.join("src/empty")).expect("create an empty directory");
        fs::write(root.join("src/a.ts"), "x").expect("write a file");
        fs::write(root.join("src/node_modules/x/i.js"), "x").expect("write a file");
        std::os::unix::fs::symlink("a.ts", root.join("src/link.ts")).expect("make a link");

        let (mut directories, mut files) = (Vec::new(), Vec::new());

        assert!(source_tree(&root.join("src"), Path::new("out/src"), &mut directories, &mut files).is_some());

        directories.sort();

        assert_eq!(directories, [PathBuf::from("out/src"), PathBuf::from("out/src/empty")]);
        assert_eq!(files, [(root.join("src/a.ts"), PathBuf::from("out/src/a.ts"))]);

        // A name that is not ASCII, and a special file, are Node's.
        fs::write(root.join("src/é.ts"), "x").expect("write a file");
        assert!(source_tree(&root.join("src"), Path::new("out/src"), &mut Vec::new(), &mut Vec::new()).is_none());
        fs::remove_file(root.join("src/é.ts")).expect("remove the file");

        fs::remove_dir_all(&root).expect("remove the scratch directory");
    }
}
