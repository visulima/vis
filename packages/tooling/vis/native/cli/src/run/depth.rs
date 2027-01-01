//! The depth of each project in the project graph, which Node's scheduler uses to order tasks that are ready together
//! (`calculateProjectDepths` in `task-scheduler.ts`): a project that depends on nothing has depth 0, any other one more
//! than the deepest project it depends on, and the tasks of the deepest projects start first.
//!
//! The depth is taken over the whole project graph, projects without the run target included (a project that only
//! bridges two others still adds a level), and a peer dependency is no edge. A cycle of the remaining edges has no
//! depth that is independent of where Node's walk enters it, so a graph with one is not read here and the run is Node's.

use std::collections::HashMap;
use std::path::Path;

use task_runner_core::{DependencyKind, ProjectDependency};

use crate::collation::{collate, root_collation};
use crate::graph::{project_graph_vetted_with_manifests, EdgeKind};

/// The depth of every project of a workspace, and the edges the depths were taken from.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct ProjectDepths {
    depths: HashMap<String, usize>,
    /// What each project depends on, in the order of the project graph, a peer dependency included.
    edges: HashMap<String, Vec<ProjectDependency>>,
}

impl ProjectDepths {
    /// The depths of the workspace at `root`. `None` when the project graph is one this module does not read (the same
    /// graphs `vis graph` hands to Node) or has a cycle of non-peer edges.
    pub(super) fn read(root: &Path) -> Option<Self> {
        let (graph, _) = project_graph_vetted_with_manifests(root, &[])?;
        let dependencies = |project: &str| -> Vec<&str> {
            graph.projects.get(project).map_or_else(Vec::new, |project| {
                project
                    .edges
                    .iter()
                    .filter(|edge| edge.kind != EdgeKind::PeerDependency)
                    .map(|edge| edge.target.as_str())
                    .collect()
            })
        };

        let mut depths = Self::from_dependencies(graph.order.iter().map(String::as_str), dependencies)?;

        depths.edges = graph
            .projects
            .iter()
            .map(|(name, project)| {
                let edges = project
                    .edges
                    .iter()
                    .map(|edge| ProjectDependency {
                        project: edge.target.clone(),
                        kind: match edge.kind {
                            EdgeKind::Static => DependencyKind::Static,
                            EdgeKind::DevDependency => DependencyKind::Dev,
                            EdgeKind::PeerDependency => DependencyKind::Peer,
                        },
                    })
                    .collect();

                (name.clone(), edges)
            })
            .collect();

        Some(depths)
    }

    /// What `project` depends on, in the order of the project graph.
    pub(super) fn dependencies_of(&self, project: &str) -> Vec<ProjectDependency> {
        self.edges.get(project).cloned().unwrap_or_default()
    }

    /// The depths of `projects`, where `dependencies` lists what each depends on. `None` for a cycle.
    fn from_dependencies<'a>(
        projects: impl Iterator<Item = &'a str>,
        dependencies: impl Fn(&str) -> Vec<&'a str>,
    ) -> Option<Self> {
        enum Mark {
            Walking,
            Done(usize),
        }

        fn depth<'a>(
            project: &'a str,
            dependencies: &impl Fn(&str) -> Vec<&'a str>,
            marks: &mut HashMap<&'a str, Mark>,
        ) -> Option<usize> {
            match marks.get(project) {
                Some(Mark::Done(depth)) => return Some(*depth),
                Some(Mark::Walking) => return None,
                None => {}
            }

            marks.insert(project, Mark::Walking);

            let mut deepest = 0;

            for dependency in dependencies(project) {
                deepest = deepest.max(depth(dependency, dependencies, marks)? + 1);
            }

            marks.insert(project, Mark::Done(deepest));

            Some(deepest)
        }

        let mut marks = HashMap::new();

        for project in projects {
            depth(project, &dependencies, &mut marks)?;
        }

        Some(Self {
            depths: marks
                .into_iter()
                .filter_map(|(project, mark)| match mark {
                    Mark::Done(depth) => Some((project.to_owned(), depth)),
                    Mark::Walking => None,
                })
                .collect(),
            edges: HashMap::new(),
        })
    }

    /// The depth of `project`; 0 for a name the graph does not hold, as Node takes it.
    pub(super) fn of(&self, project: &str) -> usize {
        self.depths.get(project).copied().unwrap_or(0)
    }

    /// Whether no project sits above another, so that depth orders nothing.
    pub(super) fn is_flat(&self) -> bool {
        self.depths.values().all(|depth| *depth == 0)
    }
}

/// The order Node's scheduler starts the tasks with `ids` (project order) in (`#sortByPriority`), whichever of them are
/// ready together: the tasks the most others depend on first (`dependents` counts an edge listed twice twice), then the
/// tasks of the deepest project (`depth` is the depth of each task's project), then by `id.localeCompare`. Every task has
/// the same priority. `None` where this module cannot tell that order: a locale with a collation of its own, or two ids
/// that compare equal.
pub(super) fn start_order(ids: &[&str], depth: &[usize], dependents: &[usize]) -> Option<Vec<usize>> {
    if ids.len() > 1 && !root_collation() {
        return None;
    }

    let mut order: Vec<usize> = (0..ids.len()).collect();

    order.sort_by(|&a, &b| {
        dependents[b].cmp(&dependents[a]).then_with(|| depth[b].cmp(&depth[a])).then_with(|| collate(ids[a], ids[b]))
    });

    // Ids that compare equal are not ordered by anything here; they need not be next to each other in this order.
    let mut by_id: Vec<usize> = (0..ids.len()).collect();

    by_id.sort_by(|&a, &b| collate(ids[a], ids[b]));

    by_id.windows(2).all(|pair| collate(ids[pair[0]], ids[pair[1]]).is_lt()).then_some(order)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn depths(edges: &[(&'static str, &[&'static str])]) -> Option<ProjectDepths> {
        let lookup: HashMap<&str, Vec<&str>> = edges.iter().map(|(name, deps)| (*name, deps.to_vec())).collect();

        ProjectDepths::from_dependencies(edges.iter().map(|(name, _)| *name), |name| {
            lookup.get(name).cloned().unwrap_or_default()
        })
    }

    #[test]
    fn a_project_is_one_level_above_the_deepest_project_it_depends_on() {
        let depths = depths(&[("a", &[]), ("b", &["a"]), ("c", &["b", "a"]), ("d", &["a"]), ("e", &[])]).unwrap();

        assert_eq!(["a", "b", "c", "d", "e"].map(|name| depths.of(name)), [0, 1, 2, 1, 0]);
        assert!(!depths.is_flat());
    }

    #[test]
    fn a_dependency_listed_after_its_dependent_still_counts() {
        let depths = depths(&[("top", &["mid"]), ("mid", &["low"]), ("low", &[])]).unwrap();

        assert_eq!(["top", "mid", "low"].map(|name| depths.of(name)), [2, 1, 0]);
    }

    #[test]
    fn a_project_the_graph_does_not_hold_is_at_depth_zero() {
        let depths = depths(&[("a", &[])]).unwrap();

        assert_eq!(depths.of("missing"), 0);
        assert!(depths.is_flat());
    }

    #[test]
    fn a_cycle_has_no_depth() {
        assert_eq!(depths(&[("a", &["b"]), ("b", &["a"])]), None);
        assert_eq!(depths(&[("a", &["a"])]), None);
        assert_eq!(depths(&[("a", &["b"]), ("b", &["c"]), ("c", &["a"]), ("d", &[])]), None);
    }

    #[test]
    fn tasks_start_in_collation_order_and_ids_that_sort_alike_are_not_ordered() {
        let flat = |ids: &[&str]| start_order(ids, &vec![0; ids.len()], &vec![0; ids.len()]);

        assert_eq!(flat(&["z:build", "y:build", "a:build"]), Some(vec![2, 1, 0]));
        assert_eq!(flat(&["b10:build", "b2:build", "B1:build"]), Some(vec![2, 0, 1]));
        assert_eq!(flat(&["p1:build"]), Some(vec![0]));
        assert_eq!(flat(&["a:build", "a:build"]), None);
    }

    #[test]
    fn the_deepest_project_starts_first_and_the_id_breaks_a_tie_in_depth() {
        let ids = ["a:build", "b:build", "c:build", "d:build", "e:build"];
        let none = [0; 5];

        // A chain: `e` depends on `d`, and so on down to `a`.
        assert_eq!(start_order(&ids, &[0, 1, 2, 3, 4], &none), Some(vec![4, 3, 2, 1, 0]));
        // A diamond (`d` over `b` and `c` over `a`) and a project beside it.
        assert_eq!(start_order(&ids, &[0, 1, 1, 2, 0], &none), Some(vec![3, 1, 2, 0, 4]));
        // Ids that compare equal are Node's wherever depth would put them.
        assert_eq!(start_order(&["a:build", "b:build", "a:build"], &[1, 0, 2], &[0, 0, 0]), None);
    }

    #[test]
    fn the_task_the_most_others_wait_for_starts_before_a_deeper_one() {
        let ids = ["a:build", "b:build", "c:build", "d:build"];

        // `a` and `c` are each waited for by two listed edges (one task listing an edge twice counts twice), `d` by none.
        assert_eq!(start_order(&ids, &[0, 0, 0, 3], &[2, 0, 2, 0]), Some(vec![0, 2, 3, 1]));
        assert_eq!(start_order(&ids, &[0, 0, 0, 3], &[1, 0, 2, 0]), Some(vec![2, 0, 3, 1]));
    }
}
