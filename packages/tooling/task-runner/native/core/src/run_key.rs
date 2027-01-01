//! The cache key of every task of a `run <target>` in the supported shape,
//! computed the way the declared-hash path of the TypeScript orchestrator does:
//! `InProcessTaskHasher.hashTask`, then the dependency fold of
//! `#foldDependencyHashes`, then `computeTaskHash`.

use std::collections::HashMap;

use crate::file_hasher::{collect_files, hash_files_batch};
use crate::js::json_string;
use crate::key_parts::{canonical_outputs_json, hash_global_inputs, hash_task_command};
use crate::run_graph::{
    build_task_graph, has_glob_magic, unkeyed_tasks, DependsOn, NotReproducible, RunProject, RunTask, RunTaskGraph,
};
use crate::task_hasher::{compute_task_hash, TaskHashDetails};

/// The workspace-root files every task key covers, in this order
/// (`DEFAULT_GLOBAL_INPUTS` in `task-hasher.ts`).
const GLOBAL_INPUTS: [&str; 6] =
    ["package-lock.json", "pnpm-lock.yaml", "yarn.lock", "tsconfig.base.json", "tsconfig.json", ".env"];

/// The key of one task and what it was computed from.
#[derive(Clone, Debug)]
pub struct TaskKey {
    pub id: String,
    /// The target the task runs.
    pub target: String,
    /// The cache key: the name of the task's cache entry directory.
    pub hash: String,
    /// False when a dependency could not be keyed, so a cache hit could not vouch
    /// for the run (never the case in a plain run).
    pub keyed: bool,
    /// The parts the key hashes, as Node records them in `hashDetails`.
    pub details: TaskHashDetails,
    /// The declared outputs the key covers, expanded, in the order they were declared: what the summary records.
    pub outputs: Vec<String>,
}

/// The task graph of a run and the key of each of its tasks, in graph order.
#[derive(Clone, Debug)]
pub struct TaskKeys {
    pub graph: RunTaskGraph,
    pub keys: Vec<TaskKey>,
}

impl TaskKeys {
    pub fn key(&self, id: &str) -> Option<&TaskKey> {
        self.keys.iter().find(|key| key.id == id)
    }
}

/// The command hash of a plain script task, which covers the target the task runs (not the run's): the overrides the run builds for it are
/// `{"command":…,"visOptions":{}}`, and its outputs are the declared ones, canonicalised as the Node hasher does.
fn command_hash(task: &RunTask) -> String {
    let command = json_string(&task.command);

    hash_task_command(
        &task.project,
        &task.target,
        None,
        &command,
        &canonical_outputs_json(&task.outputs),
        &format!(r#"{{"command":{command},"visOptions":{{}}}}"#),
    )
}

/// `__global__`: the hash of the global input files, `None` when none exists. A file that exists but cannot be
/// read is not reproducible (the Node hasher would leave it out; the native run hands such a workspace to Node).
fn global_hash(workspace_root: &str) -> Result<Option<String>, NotReproducible> {
    let names = GLOBAL_INPUTS.map(str::to_owned);
    let global = hash_global_inputs(workspace_root, &names, &[]);

    match global.unreadable {
        Some((path, reason)) => Err(NotReproducible::UnreadableFile { path, reason }),
        None => Ok(global.hash),
    }
}

/// `nodes`: the files of the project, keyed by workspace-relative path.
///
/// The default input is `{projectRoot}/**/*`. The directory walk is the one the
/// addon runs (`collect_files`); the pattern then drops every file with a path
/// segment under the project root that starts with `.`, which is how the glob
/// matcher treats `*` and `**`.
fn project_nodes(workspace_root: &str, task: &RunTask) -> Result<Vec<Vec<String>>, NotReproducible> {
    let directory = format!("{workspace_root}/{}", task.root);
    let prefix = format!("{directory}/");
    let mut files = Vec::new();

    for path in collect_files(&directory) {
        if path.contains('\u{FFFD}') {
            return Err(NotReproducible::NonUtf8Path(path));
        }

        // The walk joins each entry to the directory with the platform's separator, so on Windows a path is
        // `C:/ws/packages/a\src\index.ts`; no file name holds a `\` there. On Unix a `\` is part of a name.
        let path = if cfg!(windows) { path.replace('\\', "/") } else { path };
        let Some(relative) = path.strip_prefix(&prefix) else { continue };

        if relative.split('/').all(|segment| !segment.starts_with('.')) {
            files.push(path);
        }
    }

    if files.is_empty() {
        return Err(NotReproducible::NoInputFiles(task.id.clone()));
    }

    let mut nodes = Vec::with_capacity(files.len());

    for file in hash_files_batch(&files, workspace_root) {
        if file.hash.starts_with("ERR:") {
            return Err(NotReproducible::UnreadableFile { path: file.path, reason: "read failed".to_owned() });
        }

        nodes.push(vec![file.path, file.hash]);
    }

    Ok(nodes)
}

/// The part of every key that does not depend on a task: the checked workspace root, the task graph and the
/// `__global__` hash.
#[derive(Clone, Debug)]
struct Prepared {
    root: String,
    graph: RunTaskGraph,
    global: Option<String>,
}

fn prepare(
    workspace_root: &str,
    target: &str,
    projects: &[RunProject],
    depends_on: DependsOn,
) -> Result<Prepared, NotReproducible> {
    prepare_graph(workspace_root, build_task_graph(target, projects, depends_on)?)
}

/// [`prepare`] for a task graph that is already built.
fn prepare_graph(workspace_root: &str, graph: RunTaskGraph) -> Result<Prepared, NotReproducible> {
    let root = if cfg!(windows) { windows_root(workspace_root) } else { posix_root(workspace_root) }
        .ok_or_else(|| NotReproducible::UnsafeWorkspaceRoot(workspace_root.to_owned()))?;
    let global = global_hash(&root)?;

    Ok(Prepared { root, graph, global })
}

/// The workspace root as every path below it is built from: absolute, no trailing `/`, no glob magic. `None` for a
/// root that is not one.
fn posix_root(workspace_root: &str) -> Option<String> {
    let root = workspace_root.trim_end_matches('/');

    (root.starts_with('/') && !has_glob_magic(root)).then(|| root.to_owned())
}

/// The workspace root of a Windows run: a drive-letter path (`C:\ws`, `c:/ws`, `C:\ws\`), spelt with `/` from here on
/// so every path built below it has one separator and the walk's prefix matches. `None` for every other spelling,
/// which Node resolves in its own way and which therefore stays Node's: a verbatim root (`\\?\C:\ws`, what
/// `canonicalize` returns), a network root (`\\server\share`), a device root (`\\.\C:`), a drive-relative one
/// (`C:ws`), a root with no drive (`\ws`, `/ws`) and a drive root with nothing below it (`C:\`).
///
/// The drive letter's case is kept: the key reads workspace-relative paths only, so it does not depend on it.
fn windows_root(workspace_root: &str) -> Option<String> {
    let root = workspace_root.replace('\\', "/");
    let root = root.trim_end_matches('/');
    let mut chars = root.chars();
    let (Some(drive), Some(':'), Some('/')) = (chars.next(), chars.next(), chars.next()) else { return None };
    let below = chars.as_str();

    // A `:` past the drive is a stream name, not a directory.
    (drive.is_ascii_alphabetic() && !below.is_empty() && !below.contains(':') && !has_glob_magic(root))
        .then(|| root.to_owned())
}

/// What a task's key hashes: the global inputs, the keys of the tasks it depends on (already in `hashes`), the
/// command and the files of its project.
fn task_details(
    prepared: &Prepared,
    task: &RunTask,
    hashes: &HashMap<String, String>,
) -> Result<TaskHashDetails, NotReproducible> {
    let mut implicit_deps: Vec<Vec<String>> = Vec::new();

    if let Some(global) = &prepared.global {
        implicit_deps.push(vec!["__global__".to_owned(), global.clone()]);
    }

    // Node folds into an object keyed by `dep:<id>`: an edge listed twice is one key, at the place of its first mention.
    let mut folded: Vec<&str> = Vec::new();

    for dependency in &task.dependencies {
        if folded.contains(&dependency.as_str()) {
            continue;
        }

        let hash = hashes.get(dependency).ok_or_else(|| NotReproducible::DependencyNotKeyed {
            task: task.id.clone(),
            dependency: dependency.clone(),
        })?;

        folded.push(dependency);
        implicit_deps.push(vec![format!("dep:{dependency}"), hash.clone()]);
    }

    Ok(TaskHashDetails {
        command: command_hash(task),
        nodes: project_nodes(&prepared.root, task)?,
        implicit_deps: (!implicit_deps.is_empty()).then_some(implicit_deps),
        runtime: None,
    })
}

/// Computes the key of every task of `run <target>`.
///
/// `workspace_root` is the absolute workspace directory (on Windows a drive-letter path, spelt with either
/// separator), `projects` the workspace in project order. See [`build_task_graph`] for the supported shape and
/// [`NotReproducible`] for everything outside it.
pub fn compute_task_keys(
    workspace_root: &str,
    target: &str,
    projects: &[RunProject],
    depends_on: DependsOn,
) -> Result<TaskKeys, NotReproducible> {
    let prepared = prepare(workspace_root, target, projects, depends_on)?;
    let graph = &prepared.graph;
    let unkeyed = unkeyed_tasks(graph, &Default::default())?;
    let by_id: HashMap<&str, &RunTask> = graph.tasks.iter().map(|task| (task.id.as_str(), task)).collect();
    let mut hashes: HashMap<String, String> = HashMap::new();
    let mut details_by_id: HashMap<String, TaskHashDetails> = HashMap::new();

    for id in graph.execution_order()? {
        // A dependency's hash is already known: the order puts dependencies first.
        let details = task_details(&prepared, by_id[id.as_str()], &hashes)?;

        hashes.insert(id.clone(), compute_task_hash(&details));
        details_by_id.insert(id, details);
    }

    let keys = graph
        .tasks
        .iter()
        .map(|task| TaskKey {
            id: task.id.clone(),
            target: task.target.clone(),
            hash: hashes[&task.id].clone(),
            keyed: !unkeyed.contains(&task.id),
            details: details_by_id.remove(&task.id).expect("every task was hashed"),
            outputs: task.outputs.clone(),
        })
        .collect();

    Ok(TaskKeys { graph: prepared.graph, keys })
}

/// The keys of a run, one task at a time, so a caller that needs every key to be a cache hit can stop at the first one
/// that is not, and a caller that runs the tasks can key each one when it starts. A task's key folds the keys of the
/// tasks it depends on (`hashes` of [`Self::key_with`]); a run whose tasks depend on nothing reads only its own project's
/// files and the global inputs.
///
/// `key` takes `&self` and the keyer is `Sync`, so tasks can be keyed from several threads.
#[derive(Clone, Debug)]
pub struct TaskKeyer {
    prepared: Prepared,
    target: String,
    depends_on: DependsOn,
}

impl TaskKeyer {
    /// Checks the workspace root and builds the task graph, in the shape [`compute_task_keys`] does with
    /// [`DependsOn::Nothing`].
    pub fn new(workspace_root: &str, target: &str, projects: &[RunProject]) -> Result<Self, NotReproducible> {
        Self::with_depends_on(workspace_root, target, projects, DependsOn::Nothing)
    }

    /// [`Self::new`] for a target whose `dependsOn` is `depends_on`.
    pub fn with_depends_on(
        workspace_root: &str,
        target: &str,
        projects: &[RunProject],
        depends_on: DependsOn,
    ) -> Result<Self, NotReproducible> {
        let prepared = prepare(workspace_root, target, projects, depends_on)?;

        Ok(Self { prepared, target: target.to_owned(), depends_on })
    }

    /// A keyer for an already built task graph (`run_graph_from_configured`): the tasks may be of several targets, `target`
    /// being the one the run asked for. Its [`Self::depends_on`] is [`DependsOn::Nothing`]: the graph holds the edges.
    pub fn from_graph(workspace_root: &str, target: &str, graph: RunTaskGraph) -> Result<Self, NotReproducible> {
        let prepared = prepare_graph(workspace_root, graph)?;

        Ok(Self { prepared, target: target.to_owned(), depends_on: DependsOn::Nothing })
    }

    /// The same tasks keyed again from the files as they are now: the global inputs are read again. What a caller that
    /// must know nothing changed between two reads of the workspace asks for.
    pub fn refreshed(&self) -> Result<Self, NotReproducible> {
        let prepared = prepare_graph(&self.prepared.root, self.prepared.graph.clone())?;

        Ok(Self { prepared, target: self.target.clone(), depends_on: self.depends_on })
    }

    /// The `dependsOn` the tasks were built with.
    pub fn depends_on(&self) -> DependsOn {
        self.depends_on
    }

    /// The target the run asked for.
    pub fn target(&self) -> &str {
        &self.target
    }

    /// The tasks in project order.
    pub fn tasks(&self) -> &[RunTask] {
        &self.prepared.graph.tasks
    }

    /// The task indexes in layers: every task of a layer depends only on tasks of the layers before it, so the tasks of
    /// a layer can be keyed side by side once the layers before it have keys.
    pub fn layers(&self) -> Vec<Vec<usize>> {
        let tasks = self.tasks();
        let position: HashMap<&str, usize> =
            tasks.iter().enumerate().map(|(index, task)| (task.id.as_str(), index)).collect();
        let mut level: Vec<Option<usize>> = vec![None; tasks.len()];
        let mut layers: Vec<Vec<usize>> = Vec::new();

        fn level_of(
            index: usize,
            tasks: &[RunTask],
            position: &HashMap<&str, usize>,
            level: &mut Vec<Option<usize>>,
        ) -> usize {
            if let Some(known) = level[index] {
                return known;
            }

            // The graph is acyclic (`build_task_graph` checked), so this ends.
            let deepest = tasks[index]
                .dependencies
                .iter()
                .filter_map(|dependency| position.get(dependency.as_str()).copied())
                .map(|dependency| level_of(dependency, tasks, position, level) + 1)
                .max()
                .unwrap_or(0);

            level[index] = Some(deepest);

            deepest
        }

        for index in 0..tasks.len() {
            let at = level_of(index, tasks, &position, &mut level);

            if layers.len() <= at {
                layers.resize_with(at + 1, Vec::new);
            }

            layers[at].push(index);
        }

        layers
    }

    /// The key of the task at `index` of [`Self::tasks`], for a task that depends on nothing (a task with a dependency
    /// has none here: see [`Self::key_with`]).
    pub fn key(&self, index: usize) -> Result<TaskKey, NotReproducible> {
        self.key_with(index, &HashMap::new())
    }

    /// The key of the task at `index`, with `hashes` holding the key of each task it depends on, by task id: the keys
    /// of this run, which is where a dependency that rewrote its dependent's files (or failed to store) shows.
    pub fn key_with(&self, index: usize, hashes: &HashMap<String, String>) -> Result<TaskKey, NotReproducible> {
        let task = &self.prepared.graph.tasks[index];
        let details = task_details(&self.prepared, task, hashes)?;

        Ok(TaskKey {
            id: task.id.clone(),
            target: task.target.clone(),
            hash: compute_task_hash(&details),
            keyed: true,
            details,
            outputs: task.outputs.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_hasher::hash_bytes;
    use crate::run_graph::{DependencyKind, ProjectDependency};
    use std::fs;
    use std::path::{Path, PathBuf};

    /// `xxh3_128` of the parts joined without a separator, the `__global__` layout.
    fn concat_hash(parts: &[&str]) -> String {
        hash_bytes(parts.concat().as_bytes())
    }

    fn write(root: &Path, relative: &str, content: &str) {
        let path = root.join(relative);

        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn workspace(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("run-key-{name}-{}", std::process::id()));

        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        // `canonicalize` gives a verbatim `\\?\C:\…` root on Windows, which the keyer leaves to Node on purpose; the
        // temp directory is already an absolute drive-letter path there.
        if cfg!(windows) {
            root
        } else {
            root.canonicalize().unwrap()
        }
    }

    fn project(name: &str, script: &str, dependencies: &[&str]) -> RunProject {
        RunProject {
            name: name.to_owned(),
            root: format!("packages/{name}"),
            script: Some(script.to_owned()),
            dependencies: dependencies
                .iter()
                .map(|d| ProjectDependency { project: (*d).to_owned(), kind: DependencyKind::Static })
                .collect(),
            ..Default::default()
        }
    }

    /// Golden values of a real `vis run build` (a script `true`, no outputs, a
    /// workspace with no global input file): the overrides string hashes to the
    /// command hash recorded in its summary, and with the two recorded node hashes
    /// the final key is the name of the task's cache directory.
    #[test]
    fn matches_the_values_of_a_recorded_run() {
        let task = RunTask {
            id: "p2:build".into(),
            project: "p2".into(),
            target: "build".into(),
            root: "packages/p2".into(),
            command: "true".into(),
            outputs: Vec::new(),
            dependencies: Vec::new(),
        };
        let command = command_hash(&task);

        assert_eq!(command, "d75e4fcbc4e2e3070ddf198b6c714098");

        let details = TaskHashDetails {
            command,
            nodes: vec![
                vec!["packages/p2/package.json".into(), "e7c29c236bc93f52ea7f6bef83fe2f16".into()],
                vec!["packages/p2/src/index.ts".into(), "9eb34a2c237edc25b5511383254ae976".into()],
            ],
            implicit_deps: None,
            runtime: None,
        };

        assert_eq!(compute_task_hash(&details), "0bf3560be734757197a4fee351196867");
    }

    #[test]
    fn global_hash_concatenates_name_and_file_hash_without_separator() {
        let root = workspace("global");

        write(&root, "tsconfig.json", "{}");

        let expected = concat_hash(&["tsconfig.json", &hash_bytes(b"{}")]);

        assert_eq!(global_hash(root.to_str().unwrap()).unwrap(), Some(expected));

        write(&root, "pnpm-lock.yaml", "lock");

        let both = concat_hash(&["pnpm-lock.yaml", &hash_bytes(b"lock"), "tsconfig.json", &hash_bytes(b"{}")]);

        assert_eq!(global_hash(root.to_str().unwrap()).unwrap(), Some(both));
    }

    #[test]
    fn global_hash_skips_missing_files_and_directories() {
        let root = workspace("global-none");

        fs::create_dir_all(root.join("yarn.lock")).unwrap();

        assert_eq!(global_hash(root.to_str().unwrap()).unwrap(), None);
    }

    #[test]
    fn keys_depend_on_content_command_and_dependency_keys() {
        let root = workspace("keys");

        write(&root, "packages/a/package.json", "{}");
        write(&root, "packages/a/src/index.ts", "a");
        write(&root, "packages/b/package.json", "{}");

        let root_str = root.to_str().unwrap();
        let projects = [project("a", "tsc", &[]), project("b", "tsc", &["a"])];
        let keys = |depends_on| compute_task_keys(root_str, "build", &projects, depends_on).unwrap();
        let plain = keys(DependsOn::Nothing);
        let chained = keys(DependsOn::DependenciesSameTarget);

        assert_eq!(plain.keys.len(), 2);
        assert!(plain.keys.iter().all(|key| key.keyed && key.hash.len() == 32));
        assert_eq!(plain.key("a:build").unwrap().hash, chained.key("a:build").unwrap().hash);
        assert_ne!(plain.key("b:build").unwrap().hash, chained.key("b:build").unwrap().hash);

        let folded = chained.key("b:build").unwrap();

        assert_eq!(
            folded.details.implicit_deps.as_ref().unwrap(),
            &[vec!["dep:a:build".to_owned(), chained.key("a:build").unwrap().hash.clone()]]
        );

        write(&root, "packages/a/src/index.ts", "a2");

        let changed = keys(DependsOn::DependenciesSameTarget);

        assert_ne!(changed.key("a:build").unwrap().hash, chained.key("a:build").unwrap().hash);
        assert_ne!(
            changed.key("b:build").unwrap().hash,
            chained.key("b:build").unwrap().hash,
            "a changed dependency changes the dependent"
        );
    }

    #[test]
    fn the_keyer_gives_the_key_of_each_task_that_compute_task_keys_gives() {
        let root = workspace("keyer");

        write(&root, "tsconfig.json", "{}");

        for name in ["a", "b", "c"] {
            write(&root, &format!("packages/{name}/package.json"), "{}");
            write(&root, &format!("packages/{name}/src/index.ts"), name);
        }

        let root_str = root.to_str().unwrap();
        // `b` is chained to `a`, which a keyer that ignores edges must not fold in.
        let projects = [project("a", "tsc", &[]), project("b", "tsc", &["a"]), project("c", "other", &[])];
        let all = compute_task_keys(root_str, "build", &projects, DependsOn::Nothing).unwrap();
        let keyer = TaskKeyer::new(root_str, "build", &projects).unwrap();

        assert_eq!(keyer.tasks(), all.graph.tasks.as_slice());

        for (index, expected) in all.keys.iter().enumerate() {
            let key = keyer.key(index).unwrap();

            assert_eq!((key.id, key.hash, key.keyed), (expected.id.clone(), expected.hash.clone(), expected.keyed));
            assert_eq!(key.details.command, expected.details.command);
            assert_eq!(key.details.nodes, expected.details.nodes);
            assert_eq!(key.details.implicit_deps, expected.details.implicit_deps);
        }
    }

    #[test]
    fn a_keyer_with_edges_gives_each_task_the_key_compute_task_keys_gives_when_fed_the_keys_of_its_dependencies() {
        let root = workspace("keyer-edges");

        for name in ["a", "b", "c", "d"] {
            write(&root, &format!("packages/{name}/package.json"), "{}");
            write(&root, &format!("packages/{name}/src/index.ts"), name);
        }

        let root_str = root.to_str().unwrap();
        let projects = [
            project("a", "tsc", &[]),
            project("b", "tsc", &["a"]),
            project("c", "tsc", &["a"]),
            project("d", "tsc", &["b", "c"]),
        ];
        let all = compute_task_keys(root_str, "build", &projects, DependsOn::DependenciesSameTarget).unwrap();
        let keyer =
            TaskKeyer::with_depends_on(root_str, "build", &projects, DependsOn::DependenciesSameTarget).unwrap();
        let mut hashes: HashMap<String, String> = HashMap::new();

        assert_eq!(keyer.layers(), vec![vec![0], vec![1, 2], vec![3]]);

        for layer in keyer.layers() {
            for index in layer {
                let key = keyer.key_with(index, &hashes).unwrap();

                assert_eq!(key.hash, all.keys[index].hash, "{}", key.id);
                assert_eq!(key.details.implicit_deps, all.keys[index].details.implicit_deps);
                hashes.insert(key.id, key.hash);
            }
        }

        // A task with a dependency cannot be keyed from nothing, and a dependency with no key is not guessed.
        assert_eq!(
            keyer.key(3).unwrap_err(),
            NotReproducible::DependencyNotKeyed { task: "d:build".into(), dependency: "b:build".into() }
        );
    }

    #[test]
    fn a_task_of_another_target_is_keyed_by_its_own_target_whatever_the_run_asked_for() {
        let root = workspace("keyer-targets");

        write(&root, "packages/p/package.json", "{}");
        write(&root, "packages/p/src/index.ts", "p");

        let task = |target: &str, dependencies: &[&str]| RunTask {
            id: format!("p:{target}"),
            project: "p".into(),
            target: target.into(),
            root: "packages/p".into(),
            command: "echo same".into(),
            outputs: Vec::new(),
            dependencies: dependencies.iter().map(|id| (*id).to_owned()).collect(),
        };
        let graph =
            || RunTaskGraph { tasks: vec![task("build", &["p:gen"]), task("gen", &[])], roots: vec!["p:build".into()] };
        let root_str = root.to_str().unwrap();
        let keyer_for = |target: &str| TaskKeyer::from_graph(root_str, target, graph()).unwrap();
        let hashes = |keyer: &TaskKeyer| {
            let gen = keyer.key_with(1, &HashMap::new()).unwrap();
            let build = keyer.key_with(0, &[("p:gen".to_owned(), gen.hash.clone())].into()).unwrap();

            (gen, build)
        };
        let (gen_a, build_a) = hashes(&keyer_for("build"));
        let (gen_b, build_b) = hashes(&keyer_for("gen"));

        // The same script text under two targets keys differently, and a task keys alike as the run's target or as a dependency.
        assert_ne!(gen_a.details.command, build_a.details.command);
        assert_eq!((gen_a.hash.clone(), build_a.hash.clone()), (gen_b.hash, build_b.hash));
        assert_eq!((gen_a.target.as_str(), build_a.target.as_str()), ("gen", "build"));
        assert_eq!(
            build_a.details.implicit_deps.as_ref().unwrap().last().unwrap(),
            &vec!["dep:p:gen".to_owned(), gen_a.hash]
        );
        assert_eq!(keyer_for("build").layers(), vec![vec![1], vec![0]]);
        assert!(keyer_for("build").refreshed().is_ok());
    }

    #[test]
    fn an_edge_listed_twice_is_folded_once_at_its_first_place() {
        let root = workspace("keyer-dup");

        for name in ["a", "b"] {
            write(&root, &format!("packages/{name}/package.json"), "{}");
            write(&root, &format!("packages/{name}/src/index.ts"), name);
        }

        let root_str = root.to_str().unwrap();
        let projects = [project("a", "tsc", &[]), project("b", "tsc", &["a"])];
        let mut keyer =
            TaskKeyer::with_depends_on(root_str, "build", &projects, DependsOn::DependenciesSameTarget).unwrap();
        let hashes: HashMap<String, String> = [("a:build".to_owned(), "h".repeat(32))].into();
        let once = keyer.key_with(1, &hashes).unwrap();

        keyer.prepared.graph.tasks[1].dependencies.push("a:build".to_owned());

        let twice = keyer.key_with(1, &hashes).unwrap();

        assert_eq!(twice.hash, once.hash);
        assert_eq!(twice.details.implicit_deps, once.details.implicit_deps);
    }

    #[test]
    fn the_keyer_reports_what_compute_task_keys_reports() {
        let root = workspace("keyer-errors");

        write(&root, "packages/a/.hidden", "x");
        write(&root, "packages/b/package.json", "{}");

        let root_str = root.to_str().unwrap();
        let projects = [project("a", "tsc", &[]), project("b", "tsc", &[])];
        let keyer = TaskKeyer::new(root_str, "build", &projects).unwrap();

        assert_eq!(keyer.key(0).unwrap_err(), NotReproducible::NoInputFiles("a:build".into()));
        assert!(keyer.key(1).is_ok());
        assert_eq!(
            TaskKeyer::new("relative", "build", &projects).unwrap_err(),
            NotReproducible::UnsafeWorkspaceRoot("relative".into())
        );
        assert_eq!(TaskKeyer::new(root_str, "build", &[]).unwrap_err(), NotReproducible::NoTasks);
    }

    #[test]
    fn hidden_files_and_ignored_directories_do_not_enter_the_key() {
        let root = workspace("hidden");

        write(&root, "packages/a/package.json", "{}");

        let root_str = root.to_str().unwrap();
        let projects = [project("a", "tsc", &[])];
        let before = compute_task_keys(root_str, "build", &projects, DependsOn::Nothing).unwrap().keys[0].hash.clone();

        write(&root, "packages/a/.hidden", "x");
        write(&root, "packages/a/src/.dot/x.ts", "x");
        write(&root, "packages/a/node_modules/x/i.js", "x");
        write(&root, "packages/a/dist/out.js", "x");

        assert_eq!(compute_task_keys(root_str, "build", &projects, DependsOn::Nothing).unwrap().keys[0].hash, before);

        write(&root, "packages/a/visible.ts", "x");

        assert_ne!(compute_task_keys(root_str, "build", &projects, DependsOn::Nothing).unwrap().keys[0].hash, before);
    }

    #[test]
    fn a_project_without_files_is_not_reproducible() {
        let root = workspace("empty");

        write(&root, "packages/a/.hidden", "x");

        assert_eq!(
            compute_task_keys(root.to_str().unwrap(), "build", &[project("a", "tsc", &[])], DependsOn::Nothing)
                .unwrap_err(),
            NotReproducible::NoInputFiles("a:build".into())
        );
    }

    #[test]
    fn an_unsafe_workspace_root_is_not_reproducible() {
        for root in ["relative/path", "/tmp/with[bracket]", "/tmp/a*b", "/tmp/{a,b}"] {
            assert!(matches!(
                compute_task_keys(root, "build", &[project("a", "tsc", &[])], DependsOn::Nothing),
                Err(NotReproducible::UnsafeWorkspaceRoot(_))
            ));
        }
    }

    #[test]
    fn a_posix_root_is_absolute_without_glob_magic_and_loses_its_trailing_slashes() {
        assert_eq!(posix_root("/ws"), Some("/ws".to_owned()));
        assert_eq!(posix_root("/ws//"), Some("/ws".to_owned()));
        assert_eq!(posix_root("/a b/c.d"), Some("/a b/c.d".to_owned()));

        for root in
            ["", "/", "relative", "./ws", "C:/ws", "/ws/a*b", "/ws/[x]", "/ws/{a,b}", "/ws/(x)", "/ws/a!b", r"/ws\a"]
        {
            assert_eq!(posix_root(root), None, "{root}");
        }
    }

    #[test]
    fn a_drive_letter_root_is_taken_with_either_separator_and_spelt_with_slashes() {
        for (root, expected) in [
            (r"C:\ws", "C:/ws"),
            ("C:/ws", "C:/ws"),
            (r"c:\ws", "c:/ws"),
            (r"C:\ws\", "C:/ws"),
            (r"C:\ws\\", "C:/ws"),
            ("C:/ws/", "C:/ws"),
            (r"D:\a b\c.d", "D:/a b/c.d"),
            (r"C:\Users\vis\AppData\Local\Temp\run-key-1", "C:/Users/vis/AppData/Local/Temp/run-key-1"),
        ] {
            assert_eq!(windows_root(root), Some(expected.to_owned()), "{root}");
        }
    }

    #[test]
    fn every_other_windows_root_is_left_to_node() {
        for root in [
            // What `canonicalize` returns, and the other prefixes Node resolves differently.
            r"\\?\C:\ws",
            r"\\?\UNC\server\share\ws",
            r"\\server\share\ws",
            r"\\.\C:\ws",
            "//?/C:/ws",
            "//server/share/ws",
            // No drive, or no absolute path below it.
            "C:ws",
            r"\ws",
            "/ws",
            "ws",
            "",
            "C:",
            "C:/",
            r"C:\",
            "1:/ws",
            // A stream name, and the characters that are glob magic to the matcher Node filters files with.
            r"C:\ws:stream",
            r"C:\ws\a[b]",
            r"C:\ws\a{b}",
            r"C:\ws\a(b)",
            r"C:\ws\a!b",
        ] {
            assert_eq!(windows_root(root), None, "{root}");
        }
    }

    #[test]
    fn a_refused_root_is_reported_as_given() {
        let root = if cfg!(windows) { r"\\?\C:\ws" } else { "relative" };

        assert_eq!(
            compute_task_keys(root, "build", &[project("a", "tsc", &[])], DependsOn::Nothing).unwrap_err(),
            NotReproducible::UnsafeWorkspaceRoot(root.to_owned())
        );
    }

    /// The bytes of the fixed workspace of `native-run-task-key-parity.test.ts`: no line ending is translated, a
    /// CRLF file and the CRLF global input are hashed as they are.
    fn fixed_workspace(name: &str) -> PathBuf {
        let root = workspace(name);

        write(&root, "packages/a/package.json", r#"{"name":"a","scripts":{"build":"tsc"}}"#);
        write(&root, "packages/a/src/index.ts", "export const a = 1;\n");
        write(&root, "packages/a/src/crlf.txt", "one\r\ntwo\r\n");
        write(&root, "packages/a/src/nested/deep/last.ts", "export {};\n");
        write(&root, "tsconfig.json", "{\r\n}\r\n");

        root
    }

    /// The key Node computes for that workspace on macOS, Linux and Windows (`FIXED_KEY` of the parity test, which
    /// runs the real hasher). Neither value is derived from this code.
    const FIXED_KEY: &str = "c9bceef8fcb8fd885b8f8f3f5d57deb4";

    #[test]
    fn a_fixed_workspace_has_the_key_node_computes() {
        let root = fixed_workspace("fixed");
        let keys = compute_task_keys(root.to_str().unwrap(), "build", &[project("a", "tsc", &[])], DependsOn::Nothing)
            .unwrap();

        assert_eq!(keys.key("a:build").unwrap().hash, FIXED_KEY);
    }

    #[cfg(windows)]
    #[test]
    fn the_key_does_not_depend_on_how_a_windows_root_is_spelt() {
        let root = fixed_workspace("spelling");
        let native = root.to_str().unwrap().to_owned();
        let projects = [project("a", "tsc", &[])];
        let key = |root: &str| {
            compute_task_keys(root, "build", &projects, DependsOn::Nothing).map(|keys| keys.keys[0].hash.clone())
        };
        let lowercase_drive = format!("{}{}", native[..1].to_lowercase(), &native[1..]);

        assert!(native.contains('\\'), "{native}");

        for spelling in [
            native.clone(),
            native.replace('\\', "/"),
            lowercase_drive,
            format!("{native}\\"),
            format!("{}/", native.replace('\\', "/")),
        ] {
            assert_eq!(key(&spelling).as_deref(), Ok(FIXED_KEY), "{spelling}");
        }

        // The spellings Node resolves in its own way stay Node's, and so does the one `canonicalize` makes.
        let verbatim = root.canonicalize().unwrap();

        assert!(verbatim.to_str().unwrap().starts_with(r"\\?\"));
        assert_eq!(
            key(verbatim.to_str().unwrap()),
            Err(NotReproducible::UnsafeWorkspaceRoot(verbatim.to_str().unwrap().to_owned()))
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_keyer_takes_a_drive_letter_root() {
        let root = fixed_workspace("keyer");
        let keyer = TaskKeyer::new(root.to_str().unwrap(), "build", &[project("a", "tsc", &[])]).unwrap();

        assert_eq!(keyer.key(0).unwrap().hash, FIXED_KEY);
    }
}
