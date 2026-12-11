//! The dependency resolution of `createTaskGraph` (`src/task-graph.ts`): which tasks a run reaches from its seeds,
//! the edges between them, the cycles that run only through `devDependency` edges (broken, as pnpm does) and the
//! `dependsOn.projects` selectors that matched nothing.
//!
//! The caller does every lookup JavaScript semantics decide: whether a project exists and has a target (a
//! `targets` object answers through its prototype too), and the `dependsOn` a target ends up with after the
//! `tasks` defaults. Those answers come in as tables, so the walk here is plain graph work. Building the task
//! objects stays with the caller; [`Origin`] says which task each one inherits its overrides from.

use std::collections::VecDeque;

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

use crate::graph::{find_cycle, TaskGraph};

/// How a `dependsOn` entry picks the tasks it depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DependsOnKind {
    /// `"t"`, or `{ target }` with neither `dependencies` nor `projects`: the target on the same project.
    SameProject,
    /// `"^t"`, or `{ target, dependencies: true }`: the target on every project this one depends on.
    Dependencies,
    /// `{ target, projects }`: the target on every project a selector names.
    Projects,
}

/// One `dependsOn` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependsOnRule {
    pub kind: DependsOnKind,
    pub target: String,
    /// The selectors of a [`DependsOnKind::Projects`] entry, exact names or `*`/`?` globs.
    pub selectors: Vec<String>,
    /// `params: "forward"`: the dependency inherits the overrides of the task that declares it.
    pub forward: bool,
}

/// What the caller found for one target of one project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TargetFacts {
    pub name: String,
    /// The project implements the target: it declares it, or a `tasks` default gives it a command.
    pub has: bool,
    /// The target's `dependsOn`, or the `tasks` default's when the target has none.
    pub depends_on: Vec<DependsOnRule>,
}

/// What the caller found for one project name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectFacts {
    pub name: String,
    /// `workspace.projects[name]` is set.
    pub exists: bool,
    /// `Object.hasOwn(workspace.projects, name)`: an exact `dependsOn.projects` selector matches it.
    pub own: bool,
    pub targets: Vec<TargetFacts>,
}

/// The kind of a project-graph edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeKind {
    Dependency,
    DevDependency,
    PeerDependency,
}

/// The project-graph edges of one project, in the order of the graph.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectEdges {
    pub project: String,
    pub dependencies: Vec<(String, EdgeKind)>,
}

/// A task the run starts from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seed {
    pub id: String,
    pub project: String,
    pub target: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolveInput {
    pub seeds: Vec<Seed>,
    /// `Object.keys(workspace.projects)`: the order a glob selector lists its matches in.
    pub project_order: Vec<String>,
    pub projects: Vec<ProjectFacts>,
    pub edges: Vec<ProjectEdges>,
}

/// Where a task of the graph comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The seed at this index.
    Seed(usize),
    /// First reached as a dependency of `parent`; `forward` says whether it inherits that task's overrides.
    Dependency { parent: String, forward: bool },
}

/// One task of the graph, in the order the walk reached it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedTask {
    pub id: String,
    pub project: String,
    pub target: String,
    pub origin: Origin,
    /// The ids this task depends on, in declaration order; an edge reached twice is listed twice.
    pub dependencies: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolvedGraph {
    pub tasks: Vec<ResolvedTask>,
    /// The tasks no other task depends on, in walk order.
    pub roots: Vec<String>,
    /// Each cycle that was broken because it ran only through `devDependency` edges, as a closed path.
    pub broken_cycles: Vec<Vec<String>>,
    /// Every `dependsOn.projects` selector that matched no project, once per time it was resolved.
    pub unmatched_selectors: Vec<String>,
}

struct Candidate {
    id: String,
    project: String,
    target: String,
    soft: bool,
    forward: bool,
}

struct Tables<'a> {
    projects: HashMap<&'a str, &'a ProjectFacts>,
    edges: HashMap<&'a str, &'a [(String, EdgeKind)]>,
    project_order: &'a [String],
}

impl<'a> Tables<'a> {
    fn project(&self, name: &str) -> Option<&'a ProjectFacts> {
        self.projects.get(name).copied().filter(|project| project.exists)
    }

    fn target(&self, project: &str, target: &str) -> Option<&'a TargetFacts> {
        self.project(project)?.targets.iter().find(|facts| facts.name == target)
    }

    fn has_target(&self, project: &str, target: &str) -> bool {
        self.target(project, target).is_some_and(|facts| facts.has)
    }

    /// `getSameProjectTask`.
    fn same_project(&self, project: &str, target: &str, forward: bool, out: &mut Vec<Candidate>) {
        if self.has_target(project, target) {
            out.push(Candidate {
                id: task_id(project, target),
                project: project.to_owned(),
                target: target.to_owned(),
                soft: false,
                forward,
            });
        }
    }

    /// `getDependencyProjectTasks`: self and peer edges are skipped, `devDependency` edges are soft.
    fn dependency_projects(&self, project: &str, target: &str, forward: bool, out: &mut Vec<Candidate>) {
        for (dependency, kind) in self.edges.get(project).copied().unwrap_or_default() {
            if dependency == project || *kind == EdgeKind::PeerDependency {
                continue;
            }

            if self.has_target(dependency, target) {
                out.push(Candidate {
                    id: task_id(dependency, target),
                    project: dependency.clone(),
                    target: target.to_owned(),
                    soft: *kind == EdgeKind::DevDependency,
                    forward,
                });
            }
        }
    }

    /// `expandProjectSelector`: an own project name wins, otherwise a selector with `*` or `?` is a glob.
    fn expand_selector(&self, selector: &str) -> Vec<&'a str> {
        if self.projects.get(selector).is_some_and(|project| project.own) {
            return vec![self.projects[selector].name.as_str()];
        }

        if !selector.contains(['*', '?']) {
            return Vec::new();
        }

        let pattern: Vec<u16> = selector.encode_utf16().collect();

        self.project_order.iter().map(String::as_str).filter(|name| glob_matches(&pattern, name)).collect()
    }
}

fn task_id(project: &str, target: &str) -> String {
    format!("{project}:{target}")
}

/// The JavaScript regex `expandProjectSelector` compiles: `*` is `.*`, `?` is `.`, anything else is literal, and
/// `.` matches every UTF-16 code unit (the regex has no `u` flag) except a line terminator.
fn glob_matches(pattern: &[u16], name: &str) -> bool {
    const STAR: u16 = b'*' as u16;
    const QUESTION: u16 = b'?' as u16;

    let text: Vec<u16> = name.encode_utf16().collect();
    let any = |unit: u16| !matches!(unit, 0x0A | 0x0D | 0x2028 | 0x2029);
    // matched[j]: the pattern so far matches the first j characters of the text.
    let mut matched = vec![false; text.len() + 1];

    matched[0] = true;

    for &token in pattern {
        let mut next = vec![false; text.len() + 1];

        match token {
            STAR => {
                for j in 0..=text.len() {
                    next[j] = matched[j] || (j > 0 && next[j - 1] && any(text[j - 1]));
                }
            }
            _ => {
                for j in 1..=text.len() {
                    let fits = if token == QUESTION { any(text[j - 1]) } else { text[j - 1] == token };

                    next[j] = matched[j - 1] && fits;
                }
            }
        }

        matched = next;
    }

    matched[text.len()]
}

/// Walks the graph from the seeds, breadth first, as `createTaskGraph` does.
pub fn resolve_task_graph(input: &ResolveInput) -> ResolvedGraph {
    let tables = Tables {
        projects: input.projects.iter().map(|project| (project.name.as_str(), project)).collect(),
        edges: input.edges.iter().map(|edges| (edges.project.as_str(), edges.dependencies.as_slice())).collect(),
        project_order: &input.project_order,
    };
    let mut unmatched_selectors = Vec::new();
    let mut tasks: Vec<ResolvedTask> = Vec::new();
    let mut visited: HashSet<String> = HashSet::default();
    let mut queued: HashSet<String> = input.seeds.iter().map(|seed| seed.id.clone()).collect();
    let mut queue: VecDeque<(String, String, String, Origin)> = input
        .seeds
        .iter()
        .enumerate()
        .map(|(index, seed)| (seed.id.clone(), seed.project.clone(), seed.target.clone(), Origin::Seed(index)))
        .collect();
    let mut soft_edges: HashSet<(String, String)> = HashSet::default();
    let mut hard_edges: HashSet<(String, String)> = HashSet::default();

    while let Some((id, project, target, origin)) = queue.pop_front() {
        if !visited.insert(id.clone()) {
            continue;
        }

        let mut candidates = Vec::new();
        let rules = tables.target(&project, &target).map(|facts| facts.depends_on.as_slice()).unwrap_or_default();

        for rule in rules.iter().filter(|_| tables.project(&project).is_some()) {
            match rule.kind {
                DependsOnKind::SameProject => {
                    tables.same_project(&project, &rule.target, rule.forward, &mut candidates)
                }
                DependsOnKind::Dependencies => {
                    tables.dependency_projects(&project, &rule.target, rule.forward, &mut candidates)
                }
                DependsOnKind::Projects => {
                    for selector in &rule.selectors {
                        let matched = tables.expand_selector(selector);

                        if matched.is_empty() {
                            unmatched_selectors.push(selector.clone());

                            continue;
                        }

                        for name in matched {
                            let mut found = Vec::new();

                            tables.same_project(name, &rule.target, rule.forward, &mut found);
                            candidates.extend(found.into_iter().filter(|candidate| candidate.id != id));
                        }
                    }
                }
            }
        }

        let mut dependencies = Vec::with_capacity(candidates.len());

        for candidate in candidates {
            let edge = (id.clone(), candidate.id.clone());

            if candidate.soft {
                soft_edges.insert(edge);
            } else {
                hard_edges.insert(edge);
            }

            if !visited.contains(&candidate.id) && queued.insert(candidate.id.clone()) {
                let origin = Origin::Dependency { parent: id.clone(), forward: candidate.forward };

                queue.push_back((candidate.id.clone(), candidate.project, candidate.target, origin));
            }

            dependencies.push(candidate.id);
        }

        tasks.push(ResolvedTask { id, project, target, origin, dependencies });
    }

    let broken_cycles = break_soft_only_cycles(&mut tasks, soft_edges, &hard_edges);
    let depended_on: HashSet<&str> =
        tasks.iter().flat_map(|task| task.dependencies.iter().map(String::as_str)).collect();
    let roots = tasks.iter().map(|task| task.id.clone()).filter(|id| !depended_on.contains(id.as_str())).collect();

    ResolvedGraph { tasks, roots, broken_cycles, unmatched_selectors }
}

/// `breakSoftOnlyCycles`: drops the closing edge of every cycle whose edges are all soft and none of them also hard,
/// until the first cycle that is not; that one stays for the orchestrator to report.
fn break_soft_only_cycles(
    tasks: &mut [ResolvedTask],
    mut soft_edges: HashSet<(String, String)>,
    hard_edges: &HashSet<(String, String)>,
) -> Vec<Vec<String>> {
    let mut broken = Vec::new();

    if soft_edges.is_empty() {
        return broken;
    }

    let index: HashMap<String, usize> =
        tasks.iter().enumerate().map(|(position, task)| (task.id.clone(), position)).collect();

    for _ in 0..=soft_edges.len() {
        let graph = TaskGraph {
            task_ids: tasks.iter().map(|task| task.id.clone()).collect(),
            edges: tasks
                .iter()
                .flat_map(|task| task.dependencies.iter().map(|dependency| vec![task.id.clone(), dependency.clone()]))
                .collect(),
        };
        let cycle = find_cycle(&graph).cycle;

        if cycle.len() < 2 {
            break;
        }

        let all_soft = cycle.windows(2).all(|pair| {
            let edge = (pair[0].clone(), pair[1].clone());

            soft_edges.contains(&edge) && !hard_edges.contains(&edge)
        });

        if !all_soft {
            break;
        }

        let from = cycle[cycle.len() - 2].clone();
        let to = cycle[cycle.len() - 1].clone();

        if let Some(&position) = index.get(&from) {
            tasks[position].dependencies.retain(|dependency| *dependency != to);
        }

        soft_edges.remove(&(from, to));
        broken.push(cycle);
    }

    broken
}

/// `walkTaskGraph`'s visiting order: dependencies before dependents, breadth first from the tasks without
/// dependencies. `dependencies` are the entries of the graph's dependency map, which may name ids that are no task;
/// a task waiting on one of those is never visited, and a map key that is no task is visited once its count reaches
/// zero, as in the TypeScript.
pub fn walk_order(task_ids: &[String], dependencies: &[(String, Vec<String>)]) -> Vec<String> {
    // Signed, as the TypeScript counted: a map key that is no task reaches zero once and then goes below it, so it is
    // queued once however many of its dependencies finish.
    let mut remaining: HashMap<&str, isize> = HashMap::default();

    for id in task_ids {
        remaining.insert(id, 0);
    }

    for (id, deps) in dependencies {
        if let Some(count) = remaining.get_mut(id.as_str()) {
            *count = deps.len() as isize;
        }
    }

    let mut dependents: HashMap<&str, Vec<&str>> = HashMap::default();

    for (id, deps) in dependencies {
        for dependency in deps {
            dependents.entry(dependency.as_str()).or_default().push(id.as_str());
        }
    }

    let mut queue: VecDeque<&str> = task_ids.iter().map(String::as_str).filter(|id| remaining[id] == 0).collect();
    let mut order = Vec::new();

    while let Some(id) = queue.pop_front() {
        order.push(id.to_owned());

        for &dependent in dependents.get(id).map(Vec::as_slice).unwrap_or_default() {
            let count = remaining.entry(dependent).or_insert(1);

            *count -= 1;

            if *count == 0 {
                queue.push_back(dependent);
            }
        }
    }

    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(target: &str) -> DependsOnRule {
        DependsOnRule { kind: DependsOnKind::SameProject, target: target.into(), selectors: vec![], forward: false }
    }

    fn deps(target: &str) -> DependsOnRule {
        DependsOnRule { kind: DependsOnKind::Dependencies, target: target.into(), selectors: vec![], forward: false }
    }

    fn project(name: &str, targets: Vec<TargetFacts>) -> ProjectFacts {
        ProjectFacts { name: name.into(), exists: true, own: true, targets }
    }

    fn target(name: &str, depends_on: Vec<DependsOnRule>) -> TargetFacts {
        TargetFacts { name: name.into(), has: true, depends_on }
    }

    fn seed(project: &str, target: &str) -> Seed {
        Seed { id: task_id(project, target), project: project.into(), target: target.into() }
    }

    #[test]
    fn glob_matches_like_the_javascript_regex() {
        let glob = |pattern: &str, name: &str| glob_matches(&pattern.encode_utf16().collect::<Vec<_>>(), name);

        assert!(glob("*", "@scope/name"));
        assert!(glob("@scope/*", "@scope/a"));
        assert!(!glob("@scope/*", "@other/a"));
        assert!(glob("a?c", "abc"));
        assert!(!glob("a?c", "ac"));
        assert!(!glob("*", "line\nbreak"));
        assert!(glob("a.b*", "a.bc"));
        assert!(!glob("a.b", "axb"));
        // `.` is one UTF-16 code unit, and a character outside the basic plane is two.
        assert!(glob("a??", "a\u{1f600}"));
        assert!(!glob("a?", "a\u{1f600}"));
    }

    #[test]
    fn walks_dependencies_breadth_first_and_breaks_dev_only_cycles() {
        let input = ResolveInput {
            seeds: vec![seed("a", "build")],
            project_order: vec!["a".into(), "b".into()],
            projects: vec![
                project("a", vec![target("build", vec![deps("build")])]),
                project("b", vec![target("build", vec![deps("build")])]),
            ],
            edges: vec![
                ProjectEdges { project: "a".into(), dependencies: vec![("b".into(), EdgeKind::DevDependency)] },
                ProjectEdges { project: "b".into(), dependencies: vec![("a".into(), EdgeKind::DevDependency)] },
            ],
        };
        let graph = resolve_task_graph(&input);

        assert_eq!(graph.tasks.iter().map(|task| task.id.as_str()).collect::<Vec<_>>(), ["a:build", "b:build"]);
        assert_eq!(graph.broken_cycles, vec![vec!["a:build".to_owned(), "b:build".to_owned(), "a:build".to_owned()]]);
        assert_eq!(graph.tasks[0].dependencies, ["b:build"]);
        assert!(graph.tasks[1].dependencies.is_empty());
        assert_eq!(graph.roots, ["a:build"]);
    }

    #[test]
    fn keeps_a_cycle_with_a_hard_edge() {
        let input = ResolveInput {
            seeds: vec![seed("a", "build")],
            project_order: vec!["a".into()],
            projects: vec![project(
                "a",
                vec![target("build", vec![same("lint")]), target("lint", vec![same("build")])],
            )],
            edges: vec![],
        };
        let graph = resolve_task_graph(&input);

        assert!(graph.broken_cycles.is_empty());
        assert_eq!(graph.tasks[0].dependencies, ["a:lint"]);
        assert_eq!(graph.tasks[1].dependencies, ["a:build"]);
        assert!(graph.roots.is_empty());
    }

    #[test]
    fn reports_unmatched_selectors_and_drops_the_self_edge_of_a_glob() {
        let rule = DependsOnRule {
            kind: DependsOnKind::Projects,
            target: "check".into(),
            selectors: vec!["*".into(), "nope".into()],
            forward: true,
        };
        let input = ResolveInput {
            seeds: vec![seed("a", "check")],
            project_order: vec!["a".into(), "b".into()],
            projects: vec![
                project("a", vec![target("check", vec![rule])]),
                project("b", vec![target("check", vec![])]),
            ],
            edges: vec![],
        };
        let graph = resolve_task_graph(&input);

        assert_eq!(graph.tasks[0].dependencies, ["b:check"]);
        assert_eq!(graph.unmatched_selectors, ["nope"]);
        assert_eq!(graph.tasks[1].origin, Origin::Dependency { parent: "a:check".into(), forward: true });
    }

    #[test]
    fn skips_self_and_peer_edges() {
        let input = ResolveInput {
            seeds: vec![seed("a", "build")],
            project_order: vec!["a".into(), "b".into()],
            projects: vec![
                project("a", vec![target("build", vec![deps("build")])]),
                project("b", vec![target("build", vec![])]),
            ],
            edges: vec![ProjectEdges {
                project: "a".into(),
                dependencies: vec![("a".into(), EdgeKind::Dependency), ("b".into(), EdgeKind::PeerDependency)],
            }],
        };

        assert!(resolve_task_graph(&input).tasks[0].dependencies.is_empty());
    }

    #[test]
    fn walk_order_visits_dependencies_first() {
        let ids = vec!["a".to_owned(), "b".to_owned(), "c".to_owned()];
        let dependencies = vec![
            ("a".to_owned(), vec!["b".to_owned()]),
            ("b".to_owned(), vec!["c".to_owned()]),
            ("c".to_owned(), vec![]),
        ];

        assert_eq!(walk_order(&ids, &dependencies), ["c", "b", "a"]);
    }

    #[test]
    fn walk_order_never_visits_a_task_waiting_on_an_unknown_id() {
        let ids = vec!["a".to_owned()];
        let dependencies = vec![("a".to_owned(), vec!["ghost".to_owned()])];

        assert!(walk_order(&ids, &dependencies).is_empty());
    }
}
