//! The resolution paths of the `json` report: `loadLockfileGraph` of `src/security/dependency-scan.ts` and
//! `buildDependencyPaths` of `src/security/dependency-paths.ts`.
//!
//! The graph is the entries of `pnpm-lock.yaml` (read by [`crate::pnpm_lock`], the port of the parser the handler uses) and
//! the roots: every dependency the workspace's `package.json` files declare. A path is found by a breadth-first walk from
//! each root that resolves to an installed version, the shortest first, at most five per package. Every step that
//! depends on node-semver goes through [`crate::sbom::semver::satisfies_range`], which declines a range outside the
//! grammar it reproduces: the run then goes to Node.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use super::report::Hop;
use crate::json::{self, Json};
use crate::pnpm_lock::{DependencyMap, Entry};
use crate::sbom::semver::satisfies_range;
use crate::workspace::directories_of_workspace;

const MAX_PATHS: usize = 5;
const MAX_DEPTH: usize = 64;

const UNSUPPORTED: &str = "a version range outside what this crate reads as node-semver does";

type Node = (String, String);

/// `name -> versions`, and `name@version -> children`.
type Adjacency = (HashMap<String, Vec<String>>, HashMap<String, Vec<Node>>);

/// What `buildDependencyPaths` walks.
pub(super) struct Graph {
    /// `name -> versions`, in lockfile order.
    versions: HashMap<String, Vec<String>>,
    /// `name@version -> children`, edges in the order the lockfile gives them (dependencies, then peers, then optional).
    children: HashMap<String, Vec<Node>>,
    /// The declared dependencies of the workspace: a name and the specifier as written.
    roots: Vec<Node>,
}

fn key(name: &str, version: &str) -> String {
    format!("{name}@{version}")
}

/// `resolveSpecifierVersions`: the installed versions a list of specifiers stands for.
fn resolve_specifiers(specifiers: &[String], candidates: &[String]) -> Result<Vec<String>, String> {
    let mut resolved: Vec<String> = Vec::new();

    if candidates.is_empty() {
        return Ok(resolved);
    }

    let mut add = |version: &String| {
        if !resolved.contains(version) {
            resolved.push(version.clone());
        }
    };

    for specifier in specifiers {
        if candidates.contains(specifier) {
            add(specifier);

            continue;
        }

        let mut matched = false;

        for candidate in candidates {
            if satisfies_range(candidate, specifier).map_err(|_| UNSUPPORTED.to_owned())? {
                add(candidate);

                matched = true;
            }
        }

        if !matched && candidates.len() == 1 {
            add(&candidates[0]);
        }
    }

    Ok(resolved)
}

/// `resolveRootNode`: the installed version a workspace declaration stands for, or `None`.
fn resolve_root(root: &Node, versions: &HashMap<String, Vec<String>>) -> Result<Option<Node>, String> {
    let Some(candidates) = versions.get(&root.0).filter(|candidates| !candidates.is_empty()) else {
        return Ok(None);
    };

    if candidates.contains(&root.1) {
        return Ok(Some(root.clone()));
    }

    for candidate in candidates {
        if satisfies_range(candidate, &root.1).map_err(|_| UNSUPPORTED.to_owned())? {
            return Ok(Some((root.0.clone(), candidate.clone())));
        }
    }

    Ok((candidates.len() == 1).then(|| (root.0.clone(), candidates[0].clone())))
}

/// A `dependencies`-like block of a manifest: a missing, `null` or object value (`Object.entries` of anything else is not
/// reproduced), with string specifiers.
fn declared(manifest: &Json, field: &str) -> Result<Vec<Node>, String> {
    match manifest.get(field) {
        None | Some(Json::Null) => Ok(Vec::new()),
        Some(Json::Object(entries)) => entries
            .iter()
            .map(|(name, specifier)| {
                specifier
                    .as_str()
                    .map(|specifier| (name.clone(), specifier.to_owned()))
                    .ok_or_else(|| format!("a specifier of {name} in a package.json is not a string"))
            })
            .collect(),
        Some(_) => Err(format!("`{field}` of a package.json is not an object")),
    }
}

/// `collectWorkspacePackageJsons` and the roots of `loadLockfileGraph`: every dependency, development, peer and optional
/// dependency of the root manifest and the workspace packages, each name and specifier once.
fn roots_of(root: &Path) -> Result<Vec<Node>, String> {
    let directories =
        directories_of_workspace(root).ok_or("the workspace is one this crate does not list the packages of")?;
    let mut manifests = vec![root.to_path_buf()];

    manifests.extend(directories.iter().map(|directory| root.join(directory)));

    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut roots = Vec::new();

    for directory in &manifests {
        let path = directory.join("package.json");
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            // A missing manifest is skipped, as `readPackageJsonShape` skips it; the root one may be missing too.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("{} cannot be read: {error}", path.display())),
        };
        let manifest = json::parse(&text).ok_or_else(|| format!("{} is not strict JSON", path.display()))?;

        if !matches!(manifest, Json::Object(_)) {
            // `JSON.parse` of an array or a scalar still gives a value; its fields are all `undefined`.
            return Err(format!("{} is not an object", path.display()));
        }

        for field in ["dependencies", "devDependencies", "peerDependencies", "optionalDependencies"] {
            for (name, specifier) in declared(&manifest, field)? {
                if seen.insert((name.clone(), specifier.clone())) {
                    roots.push((name, specifier));
                }
            }
        }
    }

    Ok(roots)
}

/// `buildAdjacency` over the entries of the lockfile.
fn adjacency(entries: &[Entry]) -> Result<Adjacency, String> {
    let mut versions: HashMap<String, Vec<String>> = HashMap::new();

    for entry in entries {
        let bucket = versions.entry(entry.name.clone()).or_default();

        if !bucket.contains(&entry.version) {
            bucket.push(entry.version.clone());
        }
    }

    let mut children: HashMap<String, Vec<Node>> = HashMap::new();

    for entry in entries {
        let merged = children.entry(key(&entry.name, &entry.version)).or_default();

        for map in [&entry.dependencies, &entry.peer_dependencies, &entry.optional_dependencies] as [&DependencyMap; 3]
        {
            for (name, specifiers) in map {
                let candidates = versions.get(name).map_or(&[][..], Vec::as_slice);

                for version in resolve_specifiers(specifiers, candidates)? {
                    if !merged.iter().any(|(existing, other)| existing == name && *other == version) {
                        merged.push((name.clone(), version));
                    }
                }
            }
        }
    }

    Ok((versions, children))
}

impl Graph {
    /// A graph of these entries and declared roots (the corpus replay supplies both).
    #[cfg(test)]
    pub(super) fn from_parts(entries: &[Entry], roots: Vec<Node>) -> Result<Self, String> {
        let (versions, children) = adjacency(entries)?;

        Ok(Self { versions, children, roots })
    }

    /// `loadLockfileGraph(root, "pnpm")` for the entries of `pnpm-lock.yaml`, or the reason this crate cannot build it.
    pub(super) fn load(root: &Path, entries: &[Entry]) -> Result<Self, String> {
        let (versions, children) = adjacency(entries)?;

        Ok(Self { versions, children, roots: roots_of(root)? })
    }

    /// `buildDependencyPaths(graph, target)` with the defaults: up to five paths from the roots to `target`, shortest first.
    pub(super) fn paths(&self, target: (&str, &str)) -> Result<Vec<Vec<Hop>>, String> {
        let target_key = key(target.0, target.1);
        let mut found: Vec<Vec<Hop>> = Vec::new();
        let mut starts: Vec<Node> = Vec::new();
        let mut started: HashSet<String> = HashSet::new();

        for root in &self.roots {
            if let Some(resolved) = resolve_root(root, &self.versions)? {
                if started.insert(key(&resolved.0, &resolved.1)) {
                    starts.push(resolved);
                }
            }
        }

        struct Frame {
            node: Node,
            path: Vec<Node>,
            visited: HashSet<String>,
        }

        let mut queue: Vec<Frame> = Vec::new();

        for start in starts {
            let start_key = key(&start.0, &start.1);

            if start_key == target_key {
                found.push(vec![start]);

                if found.len() >= MAX_PATHS {
                    return Ok(found);
                }

                continue;
            }

            queue.push(Frame { path: vec![start.clone()], visited: HashSet::from([start_key]), node: start });
        }

        let mut head = 0;

        while head < queue.len() && found.len() < MAX_PATHS {
            head += 1;

            let frame = &queue[head - 1];

            if frame.path.len() >= MAX_DEPTH {
                continue;
            }

            let mut next: Vec<Frame> = Vec::new();

            for child in self.children.get(&key(&frame.node.0, &frame.node.1)).map_or(&[][..], Vec::as_slice) {
                let child_key = key(&child.0, &child.1);

                if frame.visited.contains(&child_key) {
                    continue;
                }

                let mut path = frame.path.clone();

                path.push(child.clone());

                if child_key == target_key {
                    found.push(path);

                    if found.len() >= MAX_PATHS {
                        return Ok(found);
                    }

                    continue;
                }

                let mut visited = frame.visited.clone();

                visited.insert(child_key);
                next.push(Frame { node: child.clone(), path, visited });
            }

            queue.extend(next);
        }

        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, version: &str, dependencies: &[(&str, &str)]) -> Entry {
        Entry {
            name: name.to_owned(),
            version: version.to_owned(),
            hash: None,
            dependencies: dependencies
                .iter()
                .map(|(name, range)| ((*name).to_owned(), vec![(*range).to_owned()]))
                .collect(),
            peer_dependencies: Vec::new(),
            optional_dependencies: Vec::new(),
        }
    }

    fn graph(entries: &[Entry], roots: &[(&str, &str)]) -> Graph {
        let (versions, children) = adjacency(entries).unwrap();

        Graph {
            versions,
            children,
            roots: roots.iter().map(|(name, range)| ((*name).to_owned(), (*range).to_owned())).collect(),
        }
    }

    fn names(paths: &[Vec<Hop>]) -> Vec<String> {
        paths
            .iter()
            .map(|path| path.iter().map(|(name, version)| format!("{name}@{version}")).collect::<Vec<_>>().join(" > "))
            .collect()
    }

    #[test]
    fn walks_from_the_roots_shortest_first() {
        let entries = [
            entry("a", "1.0.0", &[("b", "^1.0.0"), ("c", "1.0.0")]),
            entry("b", "1.2.0", &[("c", "^1.0.0")]),
            entry("c", "1.0.0", &[]),
            entry("d", "1.0.0", &[("c", "1.0.0")]),
        ];
        let graph = graph(&entries, &[("a", "^1.0.0"), ("d", "1.0.0"), ("missing", "1.0.0")]);

        assert_eq!(
            names(&graph.paths(("c", "1.0.0")).unwrap()),
            ["a@1.0.0 > c@1.0.0", "d@1.0.0 > c@1.0.0", "a@1.0.0 > b@1.2.0 > c@1.0.0"]
        );
        // The root is the target: a path of one.
        assert_eq!(names(&graph.paths(("a", "1.0.0")).unwrap()), ["a@1.0.0"]);
        assert!(graph.paths(("x", "1.0.0")).unwrap().is_empty());
    }

    #[test]
    fn a_cycle_is_not_walked_again_and_five_paths_are_the_most() {
        let mut entries = vec![entry("a", "1.0.0", &[("b", "1.0.0")]), entry("b", "1.0.0", &[("a", "1.0.0")])];
        let mut deps: Vec<String> = Vec::new();

        for number in 0..8 {
            let name = format!("m{number}");

            entries.push(entry(&name, "1.0.0", &[("t", "1.0.0")]));
            deps.push(name);
        }

        entries.push(entry("t", "1.0.0", &[]));

        let roots: Vec<(&str, &str)> = deps.iter().map(|name| (name.as_str(), "1.0.0")).collect();
        let graph = graph(&entries, &roots);

        assert_eq!(graph.paths(("t", "1.0.0")).unwrap().len(), MAX_PATHS);
        assert!(graph.paths(("b", "1.0.0")).unwrap().is_empty());
    }

    #[test]
    fn a_single_installed_version_is_the_fallback_for_a_specifier_that_is_no_range() {
        let entries = [entry("a", "1.0.0", &[("b", "workspace:*")]), entry("b", "2.0.0", &[])];
        let graph = graph(&entries, &[("a", "latest")]);

        assert_eq!(names(&graph.paths(("b", "2.0.0")).unwrap()), ["a@1.0.0 > b@2.0.0"]);
    }
}
