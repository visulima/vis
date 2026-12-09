import type { NativeBindings, NativeTaskGraph } from "./native-binding";
import { loadNativeBindings } from "./native-binding";
import type { TaskGraph } from "./types";

const native = (): NativeBindings => loadNativeBindings() as NativeBindings;

/** The graph as the native graph functions take it: the tasks, and every entry of the dependency map as edges. */
const toNativeGraph = (taskGraph: TaskGraph, keepEdge?: (to: string) => boolean): NativeTaskGraph => {
    const edges: string[][] = [];

    for (const [taskId, deps] of Object.entries(taskGraph.dependencies)) {
        for (const dep of deps) {
            if (!keepEdge || keepEdge(dep)) {
                edges.push([taskId, dep]);
            }
        }
    }

    return { edges, taskIds: Object.keys(taskGraph.tasks) };
};

/**
 * Finds a single cycle in the task graph, if one exists.
 * Returns the cycle as a closed path of task IDs (`[a, …, a]`), or undefined if no cycle exists.
 */
export const findCycle = (taskGraph: TaskGraph): string[] | undefined => {
    const result = native().findCycle(toNativeGraph(taskGraph));

    return result.hasCycle ? result.cycle : undefined;
};

/**
 * Finds all cycles in the task graph.
 */
export const findCycles = (taskGraph: TaskGraph): string[][] => native().findAllCycles(toNativeGraph(taskGraph));

/**
 * Walks the task graph in topological order (dependencies before dependents),
 * calling the callback for each task.
 *
 * Note: If the graph contains cycles, tasks involved in cycles will not be visited.
 * Use `findCycle` to detect cycles before walking if complete traversal is required.
 */
export const walkTaskGraph = (taskGraph: TaskGraph, callback: (taskId: string) => void): void => {
    const entries = Object.entries(taskGraph.dependencies);
    const order = native().taskWalkOrder(
        Object.keys(taskGraph.tasks),
        entries.map(([taskId]) => taskId),
        entries.map(([, deps]) => deps),
    );

    for (const taskId of order) {
        callback(taskId);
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
    const edgesToRemove = native().findBackEdges(toNativeGraph(taskGraph));
    const newDependencies: Record<string, string[]> = {};

    for (const [taskId, deps] of Object.entries(taskGraph.dependencies)) {
        newDependencies[taskId] = deps.filter((dep) => !edgesToRemove.some(([from, to]) => from === taskId && to === dep));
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
    // Only an edge into a task can be walked backwards, as in `reverseTaskGraph`.
    if (!Object.hasOwn(taskGraph.tasks, taskId)) {
        return [];
    }

    return native().getDependentTasks(
        toNativeGraph(taskGraph, (to) => Object.hasOwn(taskGraph.tasks, to)),
        taskId,
    );
};

/**
 * Gets all tasks that the given task depends on (directly or transitively).
 */
export const getTransitiveDependencies = (taskGraph: TaskGraph, taskId: string): string[] => native().getTransitiveDeps(toNativeGraph(taskGraph), taskId);
