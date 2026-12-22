//! `vis docker prune [--context <dir>]` — the native fast path.
//!
//! The Node handler (`pruneExecute` in `src/commands/docker/handler.ts`, with `pruneDockerContext`) reads the
//! `vis-docker-manifest.json` of the scaffold, discovers the workspace and removes the directory of every project the
//! manifest does not list, then logs how many it removed. This module removes the same directories and prints the same
//! line.
//!
//! The whole run is worked out before anything is removed, and goes to Node, before it prints or removes anything,
//! whenever one of these holds:
//!
//! - the arguments are anything but one plain `--context` value (a relative path of plain segments);
//! - the context is not the one the other read-only commands answer, or the workspace is not one [`crate::workspace`]
//!   reads (a config or a non-JavaScript project that changes the projects, a pattern it does not reproduce);
//! - the manifest is missing, is not a file, or is not an object with a `projects` array of the strict JSON this reads:
//!   Node fails there with an error of its own;
//! - a project directory is not a plain directory this process can remove in full (see [`crate::removal`]).
//!
//! Projects are keyed by name, so two directories with one name leave the earlier one alone, as in Node. The guard of
//! `pruneDockerContext` (`rel === "" || rel === "." || rel.startsWith("..")`) is kept as it is, so a directory whose
//! name starts with two dots is skipped too.
//!
//! A removal that fails despite the checks (a race, or a restriction no check sees) is handed to Node after the fact:
//! the directories already removed are gone, so what Node then reports is the rest.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::exit;

use serde_json::Value;

use crate::cache::flags::{split, take_value};
use crate::docker::{docker_context, plain_relative, Context};
use crate::output::write_stdout;
use crate::removal::removable_directory;
use crate::workspace::{project_packages, project_packages_vetted};

const MANIFEST_FILENAME: &str = "vis-docker-manifest.json";

/// The scaffold root when `--context` is not given.
const DEFAULT_CONTEXT: &str = ".vis/docker";

/// The value of `--context`, given at most once; `None` for any other argument.
fn parse(args: &[String]) -> Option<Option<&str>> {
    let mut context = None;
    let mut tokens = args.iter().skip(2);

    while let Some(token) = tokens.next() {
        match split(token) {
            ("--context", inline) => take_value(&mut context, inline, &mut tokens)?,
            _ => return None,
        }
    }

    Some(context)
}

/// The names of `projects` in the manifest at `path`, or `None` for a manifest Node does not read the same way.
fn kept_names(path: &Path) -> Option<Vec<String>> {
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }

    let manifest: Value = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
    let projects = manifest.as_object()?.get("projects")?.as_array()?;

    // `new Set(manifest.projects)`: only a string can equal a project name.
    Some(projects.iter().filter_map(|name| name.as_str().map(str::to_owned)).collect())
}

/// The directory each project name ends up with: JavaScript keeps the last project of a name, in the place of the first.
pub(crate) fn directories_by_name(
    found: Vec<(String, crate::package_json::PackageJson)>,
) -> Option<Vec<(String, String)>> {
    let mut projects: Vec<(String, String)> = Vec::new();

    for (directory, package) in found {
        let name = package.name()?;

        match projects.iter_mut().find(|(known, _)| *known == name) {
            Some(entry) => entry.1 = directory,
            None => projects.push((name, directory)),
        }
    }

    Some(projects)
}

/// The directories to remove, in the order Node removes them; `None` when Node must answer.
fn plan(args: &[String]) -> Option<Vec<PathBuf>> {
    let context = parse(args)?;
    let cwd = env::current_dir().ok()?;
    let Context { root, vetted } = docker_context(&cwd)?;
    let manifest = root.join(plain_relative(context.unwrap_or(DEFAULT_CONTEXT))?).join(MANIFEST_FILENAME);
    let keep = kept_names(&manifest)?;
    let found = match &vetted {
        Some(vetted) => project_packages_vetted(&root, &vetted.ignore)?,
        None => project_packages(&root)?,
    };
    let mut doomed = Vec::new();

    for (name, directory) in directories_by_name(found)? {
        if keep.contains(&name) {
            continue;
        }

        // `relative(root, join(root, directory))`: a directory of plain segments is its own relative path.
        let relative = plain_relative(&directory)?;

        if relative.starts_with("..") {
            continue;
        }

        doomed.push(root.join(relative));
    }

    // Only a real directory that can be emptied is removed; what is left to Node is left before the first removal.
    for directory in &doomed {
        if !removable_directory(directory, directory.parent()?) {
            return None;
        }
    }

    Some(doomed)
}

/// Answers `vis docker prune` natively or hands the whole invocation to Node.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let Some(doomed) = plan(args) else {
        crate::process::delegate_because(
            "a `docker prune` shape the binary does not answer",
            crate::process::Kind::Parity,
            raw_args,
        )
    };

    for directory in &doomed {
        // A project inside another one that was removed first is gone already; `rmSync` forces.
        match fs::remove_dir_all(directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => crate::process::delegate_because(
                "a removal failed, which only Node reports",
                crate::process::Kind::Parity,
                raw_args,
            ),
        }
    }

    write_stdout("docker prune", "the prune summary", format!("Pruned {} unfocused project(s)\n", doomed.len()));

    exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(args: &[&str]) -> Vec<String> {
        ["docker", "prune"].iter().chain(args).map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn only_one_plain_context_flag_is_read() {
        assert_eq!(parse(&words(&[])), Some(None));
        assert_eq!(parse(&words(&["--context=ctx"])), Some(Some("ctx")));
        assert_eq!(parse(&words(&["--context", "ctx"])), Some(Some("ctx")));

        for rejected in [
            &["--context"][..],
            &["--context="],
            &["--context=a", "--context=b"],
            &["--dry-run"],
            &["x"],
            &["--context", "-a"],
        ] {
            assert_eq!(parse(&words(rejected)), None, "{rejected:?}");
        }
    }

    #[test]
    fn the_manifest_names_what_to_keep() {
        let directory = std::env::temp_dir().join(format!("vis-docker-prune-test-{}", std::process::id()));

        fs::create_dir_all(&directory).expect("create the scratch directory");

        let manifest = directory.join(MANIFEST_FILENAME);
        let read = |text: &str| {
            fs::write(&manifest, text).expect("write the manifest");
            kept_names(&manifest)
        };

        assert_eq!(read(r#"{"focus":["a"],"projects":["a","b",3,null]}"#), Some(vec!["a".to_owned(), "b".to_owned()]));
        assert_eq!(read(r#"{"projects":[]}"#), Some(Vec::new()));
        assert_eq!(read(r#"{"projects":"a"}"#), None, "Node fails on a manifest whose projects is no array");
        assert_eq!(read(r#"["a"]"#), None);
        assert_eq!(read("null"), None);
        assert_eq!(read("{ not json"), None);
        assert_eq!(kept_names(&directory.join("missing.json")), None);
        assert_eq!(kept_names(&directory), None, "a directory is no manifest");

        fs::remove_dir_all(&directory).expect("remove the scratch directory");
    }

    #[test]
    fn the_last_project_of_a_name_wins_in_the_place_of_the_first() {
        let package = |name: &str| {
            let directory = std::env::temp_dir().join(format!("vis-docker-prune-names-{}-{name}", std::process::id()));

            fs::create_dir_all(&directory).expect("create the package directory");
            fs::write(directory.join("package.json"), format!(r#"{{"name":"{name}"}}"#)).expect("write package.json");

            let package = crate::package_json::PackageJson::read(&directory).expect("read package.json");

            fs::remove_dir_all(&directory).expect("remove the package directory");

            package
        };
        let found = vec![
            ("packages/a".to_owned(), package("x")),
            ("packages/b".to_owned(), package("y")),
            ("packages/c".to_owned(), package("x")),
        ];

        assert_eq!(
            directories_by_name(found),
            Some(vec![("x".to_owned(), "packages/c".to_owned()), ("y".to_owned(), "packages/b".to_owned())])
        );
    }
}
