// The TypeScript implementation of the task graph and its utilities as they were before the graph work moved to the
// native addon, kept as the oracle `task-graph-parity.test.ts` compares the native path against. Not used at runtime.
/* eslint-disable */
import type { TaskGraph } from "../../../src/types";

/**
 * Finds a single cycle in the task graph, if one exists.
 * Returns the cycle as an array of task IDs, or null if no cycle exists.
 */

export const findCycle = (taskGraph: TaskGraph): string[] | undefined => {
    const visited = new Set<string>();
    const inStack = new Set<string>();
    const parent = new Map<string, string>();

    for (const taskId of Object.keys(taskGraph.tasks)) {
        if (visited.has(taskId)) {
            continue;
        }

        const stack = [taskId];

        while (stack.length > 0) {
            const current = stack.at(-1) as string;

            if (!visited.has(current)) {
                visited.add(current);
                inStack.add(current);
            }

            const deps = taskGraph.dependencies[current] ?? [];
            let foundUnvisited = false;

            for (const dep of deps) {
                if (inStack.has(dep)) {
                    // Found a cycle - reconstruct it
                    const cycle: string[] = [dep];
                    let node = current;

                    while (node !== dep) {
                        cycle.push(node);
                        node = parent.get(node) ?? dep;
                    }

                    cycle.push(dep);
                    cycle.reverse();

                    return cycle;
                }

                if (!visited.has(dep)) {
                    parent.set(dep, current);
                    stack.push(dep);
                    foundUnvisited = true;
                    break;
                }
            }

            if (!foundUnvisited) {
                stack.pop();
                inStack.delete(current);
            }
        }
    }

    return undefined;
};

/**
 * Finds all cycles in the task graph.
 */
export const findCycles = (taskGraph: TaskGraph): string[][] => {
    const cycles: string[][] = [];
    const visited = new Set<string>();
    const inStack = new Set<string>();
    const stack: string[] = [];

    const dfs = (taskId: string): void => {
        visited.add(taskId);
        inStack.add(taskId);
        stack.push(taskId);

        const deps = taskGraph.dependencies[taskId] ?? [];

        for (const dep of deps) {
            if (inStack.has(dep)) {
                const cycleStart = stack.indexOf(dep);
                const cycle = [...stack.slice(cycleStart), dep];

                cycles.push(cycle);
            } else if (!visited.has(dep)) {
                dfs(dep);
            }
        }

        stack.pop();
        inStack.delete(taskId);
    };

    for (const taskId of Object.keys(taskGraph.tasks)) {
        if (!visited.has(taskId)) {
            dfs(taskId);
        }
    }

    return cycles;
};

/**
 * Walks the task graph in topological order (dependencies before dependents),
 * calling the callback for each task.
 *
 * Note: If the graph contains cycles, tasks involved in cycles will not be visited.
 * Use `findCycle` to detect cycles before walking if complete traversal is required.
 */

export const walkTaskGraph = (taskGraph: TaskGraph, callback: (taskId: string) => void): void => {
    // Build a reverse map: for each task, count how many dependencies it has
    const dependencyCount = new Map<string, number>();

    for (const taskId of Object.keys(taskGraph.tasks)) {
        dependencyCount.set(taskId, (taskGraph.dependencies[taskId] ?? []).length);
    }

    // Build reverse dependency map: dep → tasks that depend on dep
    const dependents = new Map<string, string[]>();

    for (const [taskId, deps] of Object.entries(taskGraph.dependencies)) {
        for (const dep of deps) {
            let list = dependents.get(dep);

            if (!list) {
                list = [];
                dependents.set(dep, list);
            }

            list.push(taskId);
        }
    }

    // Start with tasks that have no dependencies (leaf tasks)
    const queue: string[] = [];

    for (const [taskId, count] of dependencyCount) {
        if (count === 0) {
            queue.push(taskId);
        }
    }

    while (queue.length > 0) {
        const taskId = queue.shift() as string;

        callback(taskId);

        // Decrement dependency count for tasks that depend on this one
        const taskDependents = dependents.get(taskId) ?? [];

        for (const dependent of taskDependents) {
            const newCount = (dependencyCount.get(dependent) ?? 1) - 1;

            dependencyCount.set(dependent, newCount);

            if (newCount === 0) {
                queue.push(dependent);
            }
        }
    }
};

/**
 * Returns a reversed copy of the task graph (edges point in the opposite direction).
 */
export const reverseTaskGraph = (taskGraph: TaskGraph): TaskGraph => {
    const reversedDependencies: Record<string, string[]> = {};

    for (const taskId of Object.keys(taskGraph.tasks)) {
        reversedDependencies[taskId] = [];
    }

    for (const [taskId, deps] of Object.entries(taskGraph.dependencies)) {
        for (const dep of deps) {
            reversedDependencies[dep]?.push(taskId);
        }
    }

    const roots = Object.keys(taskGraph.tasks).filter((taskId) => (reversedDependencies[taskId]?.length ?? 0) === 0);

    return {
        dependencies: reversedDependencies,
        roots,
        tasks: { ...taskGraph.tasks },
    };
};

/**
 * Returns the leaf tasks (tasks with no dependencies of their own).
 */
export const getLeafTasks = (taskGraph: TaskGraph): string[] =>
    Object.keys(taskGraph.tasks).filter((taskId) => (taskGraph.dependencies[taskId]?.length ?? 0) === 0);

/**
 * Removes edges that form cycles, making the graph acyclic.
 * Returns a new task graph without the cycle-forming edges.
 */
export const makeAcyclic = (taskGraph: TaskGraph): TaskGraph => {
    const visited = new Set<string>();
    const inStack = new Set<string>();
    const edgesToRemove: { from: string; to: string }[] = [];

    const dfs = (taskId: string): void => {
        visited.add(taskId);
        inStack.add(taskId);

        const deps = taskGraph.dependencies[taskId] ?? [];

        for (const dep of deps) {
            if (inStack.has(dep)) {
                edgesToRemove.push({ from: taskId, to: dep });
            } else if (!visited.has(dep)) {
                dfs(dep);
            }
        }

        inStack.delete(taskId);
    };

    for (const taskId of Object.keys(taskGraph.tasks)) {
        if (!visited.has(taskId)) {
            dfs(taskId);
        }
    }

    const newDependencies: Record<string, string[]> = {};

    for (const [taskId, deps] of Object.entries(taskGraph.dependencies)) {
        newDependencies[taskId] = deps.filter((dep) => !edgesToRemove.some((edge) => edge.from === taskId && edge.to === dep));
    }

    const allDeps = new Set<string>();

    for (const deps of Object.values(newDependencies)) {
        for (const dep of deps) {
            allDeps.add(dep);
        }
    }

    const roots = Object.keys(taskGraph.tasks).filter((taskId) => !allDeps.has(taskId));

    return {
        dependencies: newDependencies,
        roots,
        tasks: { ...taskGraph.tasks },
    };
};

/**
 * Gets all tasks that depend on the given task (directly or transitively).
 */
export const getDependentTasks = (taskGraph: TaskGraph, taskId: string): string[] => {
    const reversed = reverseTaskGraph(taskGraph);
    const result: string[] = [];
    const visited = new Set<string>();
    const queue = [taskId];

    while (queue.length > 0) {
        const current = queue.shift() as string;

        if (visited.has(current)) {
            continue;
        }

        visited.add(current);

        if (current !== taskId) {
            result.push(current);
        }

        const deps = reversed.dependencies[current] ?? [];

        for (const dep of deps) {
            if (!visited.has(dep)) {
                queue.push(dep);
            }
        }
    }

    return result;
};

/**
 * Gets all tasks that the given task depends on (directly or transitively).
 */
export const getTransitiveDependencies = (taskGraph: TaskGraph, taskId: string): string[] => {
    const result: string[] = [];
    const visited = new Set<string>();
    const queue = [taskId];

    while (queue.length > 0) {
        const current = queue.shift() as string;

        if (visited.has(current)) {
            continue;
        }

        visited.add(current);

        if (current !== taskId) {
            result.push(current);
        }

        const deps = taskGraph.dependencies[current] ?? [];

        for (const dep of deps) {
            if (!visited.has(dep)) {
                queue.push(dep);
            }
        }
    }

    return result;
};
import type { OutputSpec, ProjectGraph, TargetConfiguration, TargetDependencyConfig, Task, TaskGraph, TaskTarget, WorkspaceConfiguration } from "../../../src/types";

interface CreateTaskGraphOptions {
    /**
     * Invoked once per dependency cycle that {@link createTaskGraph}
     * breaks because it runs *solely* through soft (devDependency)
     * edges. The argument is the cycle as a closed path of task ids
     * (`[a, b, …, a]`). Consumers can surface this as a warning; cycles
     * that contain a hard (static) edge are left intact and never
     * reported here.
     */
    onCycleBroken?: (cycle: string[]) => void;

    /**
     * Invoked once per `dependsOn.projects` entry that matched no project
     * in the workspace. A selector that resolves to nothing produces no
     * edge at all, so without this the task simply runs alone and the
     * declared ordering is silently absent.
     */
    onUnmatchedProjectSelector?: (selector: string) => void;
    /** The project graph */
    projectGraph: ProjectGraph;
    /** Target default configurations */
    targetDefaults?: Record<string, Partial<TargetConfiguration>>;
    /** The workspace configuration */
    workspace: WorkspaceConfiguration;
}

/**
 * A dependency task plus the provenance of the edge that produced it.
 */
interface ResolvedDependency {
    /**
     * `true` when the edge originates from a `devDependency` project-graph
     * edge. Soft edges are honoured for build ordering like any other, but
     * a cycle composed *entirely* of soft edges is broken (with a warning)
     * rather than treated as a fatal deadlock — matching pnpm, which
     * tolerates cycles that run only through devDependencies. Peer-dependency
     * edges never reach here (they are dropped from build ordering entirely;
     * see {@link getDependencyProjectTasks}).
     */
    soft: boolean;
    /** The resolved dependency task. */
    task: Task;
}

/**
 * Creates a unique task ID from a target.
 */
const getTaskId = (target: TaskTarget): string => {
    const parts = [target.project, target.target];

    if (target.configuration) {
        parts.push(target.configuration);
    }

    return parts.join(":");
};

/**
 * Parses a task ID into its component parts.
 */
const parseTaskId = (taskId: string): TaskTarget => {
    const parts = taskId.split(":");

    if (parts.length < 2) {
        throw new Error(`Invalid task ID: ${taskId}`);
    }

    return {
        configuration: parts[2],
        project: parts[0] as string,
        target: parts[1] as string,
    };
};

const normalizeWarningPattern = (value: string | string[] | undefined): string[] | undefined => {
    if (value === undefined) {
        return undefined;
    }

    const list = typeof value === "string" ? [value] : value;

    return list.length === 0 ? undefined : list;
};

/**
 * Extracts the output patterns for a task.
 */
const getTaskOutputs = (
    projectName: string,
    targetName: string,
    workspace: WorkspaceConfiguration,
    targetDefaults?: Record<string, Partial<TargetConfiguration>>,
): OutputSpec[] => {
    const project = workspace.projects[projectName];
    const targetConfig = project?.targets?.[targetName];
    const defaultConfig = targetDefaults?.[targetName];

    const outputs = targetConfig?.outputs ?? defaultConfig?.outputs ?? [];

    // Only string entries carry `{projectRoot}`/`{projectName}` tokens;
    // `{ auto: true }` is an opaque marker resolved later against the
    // file-access tracker, so it passes through verbatim. An empty
    // `project.root` (the workspace-root project) maps `{projectRoot}` to `.`
    // rather than `""` — otherwise `{projectRoot}/dist` becomes the absolute
    // `/dist`, which escapes the workspace and silently resolves to nothing
    // (an empty cache entry). `replaceAll` covers patterns that repeat a token.
    const projectRoot = project?.root && project.root.length > 0 ? project.root : ".";

    return outputs.map((output) =>
        typeof output === "string" ? output.replaceAll("{projectRoot}", projectRoot).replaceAll("{projectName}", projectName) : output,
    );
};

/**
 * True when `projectName` actually implements `targetName`.
 *
 * A `targetDefaults` entry is a default *for* a target, not a declaration
 * of one. Treating its mere presence as "this project has the target"
 * gave every project in the workspace a task for every key in the root
 * `tasks` config — including projects with no matching script. Those
 * tasks ran nothing, printed "No command configured for …", and were
 * still reported as successes, so the run summary's task count stopped
 * matching reality.
 *
 * A default that supplies its own `command`/`executor` *is* runnable
 * everywhere, so it still counts as a declaration.
 */
const projectHasTarget = (
    project: WorkspaceConfiguration["projects"][string] | undefined,
    targetName: string,
    targetDefaults?: Record<string, Partial<TargetConfiguration>>,
): boolean => {
    if (project?.targets?.[targetName] !== undefined) {
        return true;
    }

    const defaults = targetDefaults?.[targetName];

    return defaults?.command !== undefined || defaults?.executor !== undefined;
};

/**
 * Gets a task for a target on the same project.
 */
const getSameProjectTask = (
    projectName: string,
    targetName: string,
    overrides: Record<string, unknown>,
    workspace: WorkspaceConfiguration,
    targetDefaults?: Record<string, Partial<TargetConfiguration>>,
): Task[] => {
    const project = workspace.projects[projectName];

    if (!project) {
        return [];
    }

    if (!projectHasTarget(project, targetName, targetDefaults)) {
        return [];
    }

    const target: TaskTarget = {
        project: projectName,
        target: targetName,
    };

    return [
        {
            always: project.targets?.[targetName]?.always ?? targetDefaults?.[targetName]?.always,
            cache: project.targets?.[targetName]?.cache ?? targetDefaults?.[targetName]?.cache,
            cacheOnWarning: project.targets?.[targetName]?.cacheOnWarning ?? targetDefaults?.[targetName]?.cacheOnWarning,
            cacheRestore: project.targets?.[targetName]?.cacheRestore ?? targetDefaults?.[targetName]?.cacheRestore,
            concurrencyGroup: project.targets?.[targetName]?.concurrencyGroup ?? targetDefaults?.[targetName]?.concurrencyGroup,
            concurrencyWeight: project.targets?.[targetName]?.concurrencyWeight ?? targetDefaults?.[targetName]?.concurrencyWeight,
            declaresInputs: (project.targets?.[targetName]?.inputs ?? targetDefaults?.[targetName]?.inputs) !== undefined,
            fingerprintEnv: project.targets?.[targetName]?.fingerprintEnv ?? targetDefaults?.[targetName]?.fingerprintEnv,
            hashMode: project.targets?.[targetName]?.hashMode ?? targetDefaults?.[targetName]?.hashMode,
            id: getTaskId(target),
            maxConcurrent: project.targets?.[targetName]?.maxConcurrent ?? targetDefaults?.[targetName]?.maxConcurrent,
            outputs: getTaskOutputs(projectName, targetName, workspace, targetDefaults),
            overrides,
            parallelism: project.targets?.[targetName]?.parallelism ?? targetDefaults?.[targetName]?.parallelism,
            projectRoot: project.root,
            pty: project.targets?.[targetName]?.pty ?? targetDefaults?.[targetName]?.pty,
            splitCompound: project.targets?.[targetName]?.splitCompound ?? targetDefaults?.[targetName]?.splitCompound,
            target,
            untrackedEnv: project.targets?.[targetName]?.untrackedEnv ?? targetDefaults?.[targetName]?.untrackedEnv,
            warningPattern: normalizeWarningPattern(project.targets?.[targetName]?.warningPattern ?? targetDefaults?.[targetName]?.warningPattern),
            when: project.targets?.[targetName]?.when ?? targetDefaults?.[targetName]?.when,
        },
    ];
};

/**
 * Gets tasks for the dependency projects of a given project.
 */
const getDependencyProjectTasks = (
    projectName: string,
    targetName: string,
    overrides: Record<string, unknown>,
    workspace: WorkspaceConfiguration,
    projectGraph: ProjectGraph,
    targetDefaults?: Record<string, Partial<TargetConfiguration>>,
): ResolvedDependency[] => {
    const tasks: ResolvedDependency[] = [];
    const deps = projectGraph.dependencies[projectName] ?? [];

    for (const dep of deps) {
        // Skip self-edges. A package that lists itself as a workspace
        // dependency (a real and easy-to-make mistake in package.json)
        // would otherwise produce `pkg:build → pkg:build` and the
        // orchestrator's deadlock detector would surface it as a
        // circular dependency — pointing the operator at the task
        // graph when the real bug is in the project graph.
        if (dep.target === projectName) {
            continue;
        }

        // Skip peer-dependency edges for *build ordering*. Peers are
        // declarations that the depending package needs the peer at
        // runtime, but they don't imply that the peer must build first
        // (and they often form bidirectional cycles: an eslint plugin
        // peer-deps eslint while eslint workspace-deps the plugin via
        // tests). pnpm/turbo intentionally exclude peer-deps from
        // build order. Affected-detection still uses the full graph
        // through a separate code path, so a code change in the peer
        // still propagates. See voidzero-dev/vite-task#411.
        if (dep.type === "peerDependency") {
            continue;
        }

        const depProject = workspace.projects[dep.target];

        if (!depProject) {
            continue;
        }

        if (projectHasTarget(depProject, targetName, targetDefaults)) {
            const target: TaskTarget = {
                project: dep.target,
                target: targetName,
            };

            tasks.push({
                // devDependency edges are real build-order constraints, but
                // a cycle made up only of them is broken instead of fatal.
                soft: dep.type === "devDependency",
                task: {
                    always: depProject.targets?.[targetName]?.always ?? targetDefaults?.[targetName]?.always,
                    cache: depProject.targets?.[targetName]?.cache ?? targetDefaults?.[targetName]?.cache,
                    cacheOnWarning: depProject.targets?.[targetName]?.cacheOnWarning ?? targetDefaults?.[targetName]?.cacheOnWarning,
                    cacheRestore: depProject.targets?.[targetName]?.cacheRestore ?? targetDefaults?.[targetName]?.cacheRestore,
                    concurrencyGroup: depProject.targets?.[targetName]?.concurrencyGroup ?? targetDefaults?.[targetName]?.concurrencyGroup,
                    concurrencyWeight: depProject.targets?.[targetName]?.concurrencyWeight ?? targetDefaults?.[targetName]?.concurrencyWeight,
                    declaresInputs: (depProject.targets?.[targetName]?.inputs ?? targetDefaults?.[targetName]?.inputs) !== undefined,
                    fingerprintEnv: depProject.targets?.[targetName]?.fingerprintEnv ?? targetDefaults?.[targetName]?.fingerprintEnv,
                    hashMode: depProject.targets?.[targetName]?.hashMode ?? targetDefaults?.[targetName]?.hashMode,
                    id: getTaskId(target),
                    maxConcurrent: depProject.targets?.[targetName]?.maxConcurrent ?? targetDefaults?.[targetName]?.maxConcurrent,
                    outputs: getTaskOutputs(dep.target, targetName, workspace, targetDefaults),
                    overrides,
                    parallelism: depProject.targets?.[targetName]?.parallelism ?? targetDefaults?.[targetName]?.parallelism,
                    projectRoot: depProject.root,
                    pty: depProject.targets?.[targetName]?.pty ?? targetDefaults?.[targetName]?.pty,
                    splitCompound: depProject.targets?.[targetName]?.splitCompound ?? targetDefaults?.[targetName]?.splitCompound,
                    target,
                    untrackedEnv: depProject.targets?.[targetName]?.untrackedEnv ?? targetDefaults?.[targetName]?.untrackedEnv,
                    warningPattern: normalizeWarningPattern(depProject.targets?.[targetName]?.warningPattern ?? targetDefaults?.[targetName]?.warningPattern),
                    when: depProject.targets?.[targetName]?.when ?? targetDefaults?.[targetName]?.when,
                },
            });
        }
    }

    return tasks;
};

/**
 * Wraps plain dependency tasks as hard edges. Used for same-project and
 * explicitly-listed (`projects`) dependencies, which always impose a real
 * ordering constraint regardless of the package.json dependency kind.
 */
const asHardDependencies = (tasks: Task[]): ResolvedDependency[] =>
    tasks.map((task) => {
        return { soft: false, task };
    });

/**
 * Resolves a string-format dependency like "build" or "^build".
 *
 * String-form deps **do not inherit** the parent task's overrides —
 * matching the config-form default (`params: "forward"` must be set
 * explicitly to propagate). This is what lets consumers scope extra
 * CLI args to the user-invoked target only. (Same fix as vite-task PR #324.)
 */
const resolveStringDependency = (
    task: Task,
    dep: string,
    workspace: WorkspaceConfiguration,
    projectGraph: ProjectGraph,
    targetDefaults?: Record<string, Partial<TargetConfiguration>>,
): ResolvedDependency[] => {
    // "^targetName" means the target on dependency projects
    if (dep.startsWith("^")) {
        const targetName = dep.slice(1);

        return getDependencyProjectTasks(task.target.project, targetName, {}, workspace, projectGraph, targetDefaults);
    }

    // "targetName" means the target on the same project — same-project
    // ordering is always a hard edge.
    return asHardDependencies(getSameProjectTask(task.target.project, dep, {}, workspace, targetDefaults));
};

const GLOB_CHARACTERS = /[*?]/;
const compiledGlobs = new Map<string, RegExp>();
const REGEXP_SPECIALS = /[.+^${}()|[\]\\]/g;

/**
 * Expands one `dependsOn.projects` entry into concrete project names.
 *
 * Exact names win outright. Anything containing `*` or `?` is treated as a
 * glob over the workspace's project names: `projects: ["*"]` and
 * `projects: ["@scope/*"]` read like "every project" and "every project in
 * this scope", and previously matched nothing at all because the entry was
 * only ever used as a literal object key.
 *
 * Hand-rolled rather than `path.matchesGlob` on purpose: project names are
 * not paths, and `matchesGlob`'s `*` refuses to cross `/`, which would make
 * `["*"]` miss every `@scope/name` in the workspace — the exact case this
 * exists to serve. Here `*` crosses everything.
 * @param selector One entry from `dependsOn.projects`.
 * @param workspace The workspace whose project names are matched against.
 * @returns Every matching project name; empty when nothing matched.
 */
const expandProjectSelector = (selector: string, workspace: WorkspaceConfiguration): string[] => {
    // `Object.hasOwn`, not a bare lookup: `projects["constructor"]` resolves
    // through the prototype and is never `undefined`, so a selector named
    // after an `Object.prototype` member would be accepted as an exact
    // project name, produce no task, and skip the unmatched-selector
    // warning below — the exact silent no-op this expansion exists to end.
    if (Object.hasOwn(workspace.projects, selector)) {
        return [selector];
    }

    if (!GLOB_CHARACTERS.test(selector)) {
        return [];
    }

    // Memoised: a selector is re-expanded for every task that declares it,
    // so an un-cached compile is O(tasks x deps) `new RegExp` calls.
    let pattern = compiledGlobs.get(selector);

    if (!pattern) {
        pattern = new RegExp(`^${selector.replaceAll(REGEXP_SPECIALS, String.raw`\$&`).replaceAll("*", ".*").replaceAll("?", ".")}$`);
        compiledGlobs.set(selector, pattern);
    }

    return Object.keys(workspace.projects).filter((name) => pattern.test(name));
};

/**
 * Resolves a config-format dependency.
 */
const resolveConfigDependency = (
    task: Task,
    dep: TargetDependencyConfig,
    workspace: WorkspaceConfiguration,
    projectGraph: ProjectGraph,
    targetDefaults?: Record<string, Partial<TargetConfiguration>>,
    onUnmatchedProjectSelector?: (selector: string) => void,
): ResolvedDependency[] => {
    const tasks: ResolvedDependency[] = [];

    if (dep.dependencies) {
        tasks.push(
            ...getDependencyProjectTasks(
                task.target.project,
                dep.target,
                dep.params === "forward" ? task.overrides : {},
                workspace,
                projectGraph,
                targetDefaults,
            ),
        );
    } else if (dep.projects) {
        const selectors = Array.isArray(dep.projects) ? dep.projects : [dep.projects];

        for (const selector of selectors) {
            const matched = expandProjectSelector(selector, workspace);

            if (matched.length === 0) {
                onUnmatchedProjectSelector?.(selector);

                continue;
            }

            for (const projectName of matched) {
                const resolved = getSameProjectTask(projectName, dep.target, dep.params === "forward" ? task.overrides : {}, workspace, targetDefaults);

                // Drop the self-edge. `dependsOn: [{ projects: ["*"], target:
                // "check" }]` reads as "after everyone else's check" and is a
                // natural thing to write, but a glob necessarily includes the
                // declaring project itself. The edge is *hard*, so
                // the soft-cycle breaker won't touch it and the orchestrator
                // deadlocks. `getDependencyProjectTasks` skips self-edges for
                // the same reason.
                tasks.push(...asHardDependencies(resolved.filter((candidate) => candidate.id !== task.id)));
            }
        }
    } else {
        tasks.push(
            ...asHardDependencies(
                getSameProjectTask(task.target.project, dep.target, dep.params === "forward" ? task.overrides : {}, workspace, targetDefaults),
            ),
        );
    }

    return tasks;
};

/**
 * Resolves a single dependency declaration into concrete tasks.
 */
const resolveDependency = (
    task: Task,
    dep: string | TargetDependencyConfig,
    workspace: WorkspaceConfiguration,
    projectGraph: ProjectGraph,
    targetDefaults?: Record<string, Partial<TargetConfiguration>>,
    onUnmatchedProjectSelector?: (selector: string) => void,
): ResolvedDependency[] => {
    if (typeof dep === "string") {
        return resolveStringDependency(task, dep, workspace, projectGraph, targetDefaults);
    }

    return resolveConfigDependency(task, dep, workspace, projectGraph, targetDefaults, onUnmatchedProjectSelector);
};

/**
 * Resolves the dependencies of a task based on target configuration.
 */
const resolveTaskDependencies = (task: Task, options: CreateTaskGraphOptions): ResolvedDependency[] => {
    const { onUnmatchedProjectSelector, projectGraph, targetDefaults, workspace } = options;
    const project = workspace.projects[task.target.project];

    if (!project) {
        return [];
    }

    const targetConfig = project.targets?.[task.target.target];
    const defaultConfig = targetDefaults?.[task.target.target];
    const dependsOn = targetConfig?.dependsOn ?? defaultConfig?.dependsOn ?? [];

    const depTasks: ResolvedDependency[] = [];

    for (const dep of dependsOn) {
        const resolved = resolveDependency(task, dep, workspace, projectGraph, targetDefaults, onUnmatchedProjectSelector);

        depTasks.push(...resolved);
    }

    return depTasks;
};

// Task ids are `project:target[:config]` and never contain whitespace,
// so a space is a safe separator for a `from`-`to` edge key.
const EDGE_SEPARATOR = " ";

const edgeKey = (from: string, to: string): string => `${from}${EDGE_SEPARATOR}${to}`;

/**
 * Breaks dependency cycles that run *solely* through soft (devDependency)
 * edges, mutating `dependencies` in place. This mirrors pnpm: a dev-only
 * cycle between sibling packages is a tolerable ordering ambiguity, not a
 * fatal deadlock. A cycle that contains at least one hard (static) edge —
 * or any soft edge that is *also* backed by a hard edge — is left intact so
 * the orchestrator still surfaces it as a real circular dependency.
 */
const breakSoftOnlyCycles = (
    tasks: Record<string, Task>,
    dependencies: Record<string, string[]>,
    softEdges: Set<string>,
    hardEdges: Set<string>,
    onCycleBroken?: (cycle: string[]) => void,
): void => {
    // No soft edges means nothing is breakable; skip the cycle scan entirely
    // so a pure-static graph keeps its original, untouched code path. Any real
    // cycle is then reported by the orchestrator's deadlock detector as before.
    if (softEdges.size === 0) {
        return;
    }

    const isSoftEdge = (from: string, to: string): boolean => {
        const key = edgeKey(from, to);

        // A hard contributor anywhere on the same edge makes the ordering
        // mandatory, so the edge is never eligible for breaking.
        return softEdges.has(key) && !hardEdges.has(key);
    };

    // Each iteration removes at most one edge, so the soft-edge count is a
    // safe upper bound that also terminates if findCycle keeps surfacing
    // fresh soft cycles.
    for (let guard = softEdges.size; guard >= 0; guard -= 1) {
        const cycle = findCycle({ dependencies, roots: [], tasks });

        if (!cycle || cycle.length < 2) {
            return;
        }

        // findCycle returns a closed path `[a, …, a]`; its edges are the
        // consecutive pairs. Only break it when every edge is purely soft.
        let allSoft = true;

        for (let index = 0; index < cycle.length - 1; index += 1) {
            if (!isSoftEdge(cycle[index] as string, cycle[index + 1] as string)) {
                allSoft = false;

                break;
            }
        }

        if (!allSoft) {
            // A hard edge is involved — leave the cycle for the
            // orchestrator's deadlock reporter to surface fatally.
            return;
        }

        // Drop the closing edge to break this cycle, then re-scan for more.
        const from = cycle.at(-2) as string;
        const to = cycle.at(-1) as string;

        dependencies[from] = (dependencies[from] ?? []).filter((dep) => dep !== to);
        softEdges.delete(edgeKey(from, to));

        onCycleBroken?.(cycle);
    }
};

/**
 * Creates a task graph from a list of tasks, resolving all dependencies.
 */
const createTaskGraph = (initialTasks: Task[], options: CreateTaskGraphOptions): TaskGraph => {
    const tasks: Record<string, Task> = {};
    const dependencies: Record<string, string[]> = {};
    const softEdges = new Set<string>();
    const hardEdges = new Set<string>();
    const visited = new Set<string>();
    const queued = new Set<string>(initialTasks.map((task) => task.id));
    const queue: Task[] = [...initialTasks];

    while (queue.length > 0) {
        const task = queue.shift();

        if (!task) {
            break;
        }

        if (visited.has(task.id)) {
            continue;
        }

        visited.add(task.id);
        tasks[task.id] = task;
        dependencies[task.id] = [];

        const deps = resolveTaskDependencies(task, options);

        for (const { soft, task: depTask } of deps) {
            dependencies[task.id]?.push(depTask.id);

            // Record edge provenance for soft-cycle breaking below. An edge
            // can be reached as both soft and hard (e.g. a devDependency that
            // is *also* an explicit dependsOn); the hard contributor wins,
            // so we track both sets and let the cycle-breaking pass decide.
            (soft ? softEdges : hardEdges).add(edgeKey(task.id, depTask.id));

            // Dedup at queue-time, not just at dequeue-time. Diamond
            // graphs (multiple parents sharing a dep) used to push the
            // same dep onto the queue once per parent; the visited
            // check inside the while loop made each extra entry a
            // no-op but still allocated. Track `queued` separately so
            // we don't accidentally mark the dep as fully processed
            // before its own deps are resolved.
            if (!visited.has(depTask.id) && !queued.has(depTask.id)) {
                queue.push(depTask);
                queued.add(depTask.id);
            }
        }
    }

    // Tolerate cycles that run only through devDependency edges (pnpm does
    // the same): break them with a warning instead of letting the scheduler
    // deadlock. Cycles with any hard edge are left for the orchestrator to
    // report fatally. Runs before root computation so roots reflect the
    // post-break graph.
    breakSoftOnlyCycles(tasks, dependencies, softEdges, hardEdges, options.onCycleBroken);

    const allDeps = new Set<string>();

    for (const deps of Object.values(dependencies)) {
        for (const dep of deps) {
            allDeps.add(dep);
        }
    }

    const roots = Object.keys(tasks).filter((taskId) => !allDeps.has(taskId));

    return { dependencies, roots, tasks };
};

export { createTaskGraph as legacyCreateTaskGraph };