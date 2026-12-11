//! The graph work of affected detection (`src/affected.ts`): which project owns each changed file, and how far the
//! change spreads through the project graph. Running git and matching the `ignoredFiles` globs stay with the caller.

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

/// Who a changed file belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileOwner {
    /// Listed in `fileOwners`: exactly these projects, possibly none.
    Listed(Vec<String>),
    /// Inside this project's root, the most specific one.
    Project(String),
    /// Outside every project root; the caller decides between ignored and a global change.
    Nobody,
}

/// `findProjectForFile`, with `fileOwners` first: the longest root the file is in or equal to wins, the first project
/// in `roots` among roots of one length, and a workspace-root project (`""` or `"."`) never owns a file.
pub fn classify_changed_files(
    files: &[String],
    roots: &[(String, String)],
    owners: &[(String, Vec<String>)],
) -> Vec<FileOwner> {
    let listed: HashMap<&str, &Vec<String>> = owners.iter().map(|(file, projects)| (file.as_str(), projects)).collect();
    let mut by_root: HashMap<&str, &str> = HashMap::default();

    for (name, root) in roots {
        if !root.is_empty() && root != "." {
            by_root.entry(root.as_str()).or_insert(name.as_str());
        }
    }

    files
        .iter()
        .map(|file| {
            if let Some(projects) = listed.get(file.as_str()) {
                return FileOwner::Listed((*projects).clone());
            }

            // The file itself, then each ancestor, longest first: the first root found is the longest match.
            let mut candidate = file.as_str();

            loop {
                if let Some(name) = by_root.get(candidate) {
                    return FileOwner::Project((*name).to_owned());
                }

                match candidate.rfind('/') {
                    Some(slash) => candidate = &candidate[..slash],
                    None => return FileOwner::Nobody,
                }
            }
        })
        .collect()
}

/// How far a change spreads in one direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    None,
    Direct,
    Deep,
}

/// What `expandAffected` returns, each list in the order its projects were added.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Expansion {
    pub affected: Vec<String>,
    pub downstream: Vec<String>,
    pub upstream: Vec<String>,
}

/// An insertion-ordered set.
#[derive(Default)]
struct Ordered {
    items: Vec<String>,
    seen: HashSet<String>,
}

impl Ordered {
    fn add(&mut self, item: &str) {
        if self.seen.insert(item.to_owned()) {
            self.items.push(item.to_owned());
        }
    }
}

/// `expandInDirection`: breadth first from the seeds; `Direct` expands the seeds only.
fn expand(affected: &mut Ordered, seeds: &[String], adjacency: &HashMap<String, Ordered>, scope: Scope) -> Vec<String> {
    let mut added = Ordered::default();
    let mut visited: HashSet<String> = seeds.iter().cloned().collect();
    let mut queue: std::collections::VecDeque<String> = seeds.iter().cloned().collect();

    while let Some(project) = queue.pop_front() {
        let Some(neighbours) = adjacency.get(&project) else {
            continue;
        };

        for neighbour in &neighbours.items {
            if visited.insert(neighbour.clone()) {
                affected.add(neighbour);
                added.add(neighbour);

                if scope == Scope::Deep {
                    queue.push_back(neighbour.clone());
                }
            }
        }
    }

    added.items
}

/// `expandAffected`: `changed` plus its dependents (downstream) and dependencies (upstream) as far as each scope
/// says. `graph` is the project graph's dependency map in entry order.
pub fn expand_affected(
    changed: &[String],
    graph: &[(String, Vec<String>)],
    downstream: Scope,
    upstream: Scope,
) -> Expansion {
    let mut affected = Ordered::default();

    for project in changed {
        affected.add(project);
    }

    let seeds = affected.items.clone();
    let mut result = Expansion::default();

    if downstream != Scope::None {
        let mut reverse: HashMap<String, Ordered> = HashMap::default();

        for (project, dependencies) in graph {
            for dependency in dependencies {
                reverse.entry(dependency.clone()).or_default().add(project);
            }
        }

        result.downstream = expand(&mut affected, &seeds, &reverse, downstream);
    }

    if upstream != Scope::None {
        let mut forward: HashMap<String, Ordered> = HashMap::default();

        for (project, dependencies) in graph {
            let mut targets = Ordered::default();

            for dependency in dependencies {
                targets.add(dependency);
            }

            if !targets.items.is_empty() {
                forward.insert(project.clone(), targets);
            }
        }

        result.upstream = expand(&mut affected, &seeds, &forward, upstream);
    }

    result.affected = affected.items;

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn the_most_specific_root_owns_a_file() {
        let roots = vec![
            ("root".to_owned(), ".".to_owned()),
            ("app".to_owned(), "packages/app".to_owned()),
            ("nested".to_owned(), "packages/app/nested".to_owned()),
        ];
        let owners = vec![("Cargo.lock".to_owned(), strings(&["crate"]))];
        let files = strings(&[
            "packages/app/src/a.ts",
            "packages/app/nested/b.ts",
            "packages/app",
            "package.json",
            "Cargo.lock",
            "packages/application/x",
        ]);

        assert_eq!(
            classify_changed_files(&files, &roots, &owners),
            vec![
                FileOwner::Project("app".into()),
                FileOwner::Project("nested".into()),
                FileOwner::Project("app".into()),
                FileOwner::Nobody,
                FileOwner::Listed(strings(&["crate"])),
                FileOwner::Nobody,
            ]
        );
    }

    #[test]
    fn expands_downstream_deep_and_upstream_direct() {
        let graph = vec![
            ("app".to_owned(), strings(&["lib"])),
            ("lib".to_owned(), strings(&["core"])),
            ("core".to_owned(), strings(&["base"])),
            ("tool".to_owned(), strings(&["app"])),
        ];
        let result = expand_affected(&strings(&["lib"]), &graph, Scope::Deep, Scope::Direct);

        assert_eq!(result.downstream, strings(&["app", "tool"]));
        assert_eq!(result.upstream, strings(&["core"]));
        assert_eq!(result.affected, strings(&["lib", "app", "tool", "core"]));
    }
}
