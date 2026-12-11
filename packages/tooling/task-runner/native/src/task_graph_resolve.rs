use napi::bindgen_prelude::*;
use napi_derive::napi;
use task_runner_core as core;

/// One `dependsOn` entry, normalised by the caller.
#[napi(object)]
pub struct NativeDependsOnRule {
    /// `"same"`, `"dependencies"` or `"projects"`.
    pub kind: String,
    pub target: String,
    pub selectors: Option<Vec<String>>,
    pub forward: Option<bool>,
}

#[napi(object)]
pub struct NativeTargetFacts {
    pub name: String,
    pub has: bool,
    pub depends_on: Vec<NativeDependsOnRule>,
}

#[napi(object)]
pub struct NativeProjectFacts {
    pub name: String,
    pub exists: bool,
    pub own: bool,
    pub targets: Vec<NativeTargetFacts>,
}

#[napi(object)]
pub struct NativeProjectEdge {
    pub target: String,
    /// The project-graph edge type: `"static"`, `"devDependency"`, `"peerDependency"`, …
    #[napi(js_name = "type")]
    pub kind: String,
}

#[napi(object)]
pub struct NativeProjectEdges {
    pub project: String,
    pub dependencies: Vec<NativeProjectEdge>,
}

#[napi(object)]
pub struct NativeSeed {
    pub id: String,
    pub project: String,
    pub target: String,
}

#[napi(object)]
pub struct NativeResolveInput {
    pub seeds: Vec<NativeSeed>,
    pub project_order: Vec<String>,
    pub projects: Vec<NativeProjectFacts>,
    pub edges: Vec<NativeProjectEdges>,
}

#[napi(object, object_from_js = false)]
pub struct NativeResolvedTask {
    pub id: String,
    pub project: String,
    pub target: String,
    /// Set when the task is a seed: its index in the seeds.
    pub seed: Option<u32>,
    /// Set when the task was reached as a dependency: the task that first declared it.
    pub parent: Option<String>,
    pub forward: bool,
    pub dependencies: Vec<String>,
}

#[napi(object, object_from_js = false)]
pub struct NativeResolvedGraph {
    pub tasks: Vec<NativeResolvedTask>,
    pub roots: Vec<String>,
    pub broken_cycles: Vec<Vec<String>>,
    pub unmatched_selectors: Vec<String>,
}

fn rule(rule: NativeDependsOnRule) -> Result<core::DependsOnRule> {
    let kind = match rule.kind.as_str() {
        "same" => core::DependsOnKind::SameProject,
        "dependencies" => core::DependsOnKind::Dependencies,
        "projects" => core::DependsOnKind::Projects,
        other => return Err(Error::new(Status::InvalidArg, format!("unknown dependsOn kind {other:?}"))),
    };

    Ok(core::DependsOnRule {
        kind,
        target: rule.target,
        selectors: rule.selectors.unwrap_or_default(),
        forward: rule.forward.unwrap_or(false),
    })
}

fn edge_kind(kind: &str) -> core::EdgeKind {
    match kind {
        "devDependency" => core::EdgeKind::DevDependency,
        "peerDependency" => core::EdgeKind::PeerDependency,
        _ => core::EdgeKind::Dependency,
    }
}

/// The dependency resolution of `createTaskGraph`: the tasks reached from the seeds, their edges, the broken
/// dev-only cycles and the unmatched `dependsOn.projects` selectors.
#[napi(catch_unwind)]
pub fn resolve_task_graph(input: NativeResolveInput) -> Result<NativeResolvedGraph> {
    let mut projects = Vec::with_capacity(input.projects.len());

    for project in input.projects {
        let mut targets = Vec::with_capacity(project.targets.len());

        for target in project.targets {
            targets.push(core::TargetFacts {
                name: target.name,
                has: target.has,
                depends_on: target.depends_on.into_iter().map(rule).collect::<Result<_>>()?,
            });
        }

        projects.push(core::ProjectFacts { name: project.name, exists: project.exists, own: project.own, targets });
    }

    let input = core::ResolveInput {
        seeds: input
            .seeds
            .into_iter()
            .map(|seed| core::Seed { id: seed.id, project: seed.project, target: seed.target })
            .collect(),
        project_order: input.project_order,
        projects,
        edges: input
            .edges
            .into_iter()
            .map(|edges| core::ProjectEdges {
                project: edges.project,
                dependencies: edges.dependencies.into_iter().map(|edge| (edge.target, edge_kind(&edge.kind))).collect(),
            })
            .collect(),
    };
    let graph = core::resolve_task_graph(&input);

    Ok(NativeResolvedGraph {
        tasks: graph
            .tasks
            .into_iter()
            .map(|task| {
                let (seed, parent, forward) = match task.origin {
                    core::Origin::Seed(index) => (Some(index as u32), None, false),
                    core::Origin::Dependency { parent, forward } => (None, Some(parent), forward),
                };

                NativeResolvedTask {
                    id: task.id,
                    project: task.project,
                    target: task.target,
                    seed,
                    parent,
                    forward,
                    dependencies: task.dependencies,
                }
            })
            .collect(),
        roots: graph.roots,
        broken_cycles: graph.broken_cycles,
        unmatched_selectors: graph.unmatched_selectors,
    })
}

/// `walkTaskGraph`'s order: dependencies before dependents. The graph's dependency map comes as its keys
/// (`dependency_ids`) and their lists (`dependency_lists`), in entry order.
#[napi(catch_unwind)]
pub fn task_walk_order(
    task_ids: Vec<String>,
    dependency_ids: Vec<String>,
    dependency_lists: Vec<Vec<String>>,
) -> Vec<String> {
    let dependencies: Vec<(String, Vec<String>)> = dependency_ids.into_iter().zip(dependency_lists).collect();

    core::walk_order(&task_ids, &dependencies)
}
