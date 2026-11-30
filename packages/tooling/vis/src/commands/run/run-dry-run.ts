import type { Toolbox } from "@visulima/cerebro";
import type { Task, TaskGraph } from "@visulima/task-runner";
import { defaultTaskRunner, EmptyLifeCycle } from "@visulima/task-runner";

import type { discoverWorkspace } from "../../config/workspace";
import { VisUserError } from "../../errors/vis-user-error";
import type { detectCurrentOs } from "../../task/target-options";
import type { RunOptions } from "./index";
import type { RunProjectGraph } from "./run-context";
import type { RunRuntime } from "./run-runtime";
import { resolveTaskCommand } from "./shell";
import { resolveTaskSpawn } from "./task-env";

export type DryRunFormat = "json" | "text";

/**
 * What the local cache would do with a task:
 * - `hit` / `miss`: a read-only lookup of the task's declared hash.
 * - `disabled`: the task never reads the cache (`cache: false` or `--no-cache`).
 * - `unknown`: the answer needs a run. Either no key exists before the task runs (a traced
 * task, or a task that depends on one; `hash` is `null`), or a remote cache is configured and
 * could still answer a local miss (`hash` is set).
 */
export type DryRunCacheState = "disabled" | "hit" | "miss" | "unknown";

export interface DryRunTask {
    /** Always set in JSON output. */
    cache: DryRunCacheState | null;
    /** True unless the target sets `cache: false`. */
    cacheable: boolean;
    /** The shell command the task would spawn, forwarded arguments included. */
    command: string | null;
    configuration?: string;
    /** Ids of the tasks that must finish first. */
    dependencies: string[];
    /** The declared task hash, as a real run would key it. `null` when no key exists before the run. */
    hash: string | null;
    id: string;
    project: string;
    /** Present on one step of a target that is split into a chain of commands. */
    segment?: { count: number; index: number };
    target: string;
    /** True when the task is keyed by the files it reads rather than by its declared inputs. */
    traced: boolean;
}

export interface DryRunPersistentTask {
    command: string | null;
    id: string;
    project: string;
    target: string;
}

export interface DryRunPlan {
    /** Long-running tasks that start after the graph completes. They have no hash or cache state. */
    persistentTasks: DryRunPersistentTask[];
    /** The tasks the run was asked for; the rest of the graph is what they depend on. */
    roots: string[];
    /** Every task, dependencies before the tasks that need them. */
    tasks: DryRunTask[];
}

/** The hash and cache state a read-only dry run of the runner found for one task. */
type DryRunLookup = Map<string, { cache: DryRunCacheState; hash: string | null }>;

/**
 * Reads `--format`, `--json` and `--pretty` the way `vis list` does, and rejects
 * them without `--dry-run`: a flag that parses but changes nothing hides a mistake.
 */
export const resolveDryRunFormat = (options: Pick<RunOptions, "dryRun" | "format" | "json" | "pretty">): DryRunFormat => {
    const raw = options.format?.toLowerCase();

    if (raw !== undefined && raw !== "json" && raw !== "text") {
        throw new VisUserError(`--format must be one of: text, json (got "${options.format}")`);
    }

    if (raw === "text" && options.json) {
        throw new VisUserError("--json and --format=text contradict each other; pick one.");
    }

    const format: DryRunFormat = raw ?? (options.json ? "json" : "text");

    if (!options.dryRun && (options.format !== undefined || options.json || options.pretty)) {
        const flag = options.format === undefined ? options.json ? "--json" : "--pretty" : "--format";

        throw new VisUserError(`${flag} only applies to the plan printed by --dry-run. Add --dry-run, or drop ${flag}.`);
    }

    if (options.pretty && format !== "json") {
        throw new VisUserError("--pretty only applies with --json or --format=json.");
    }

    return format;
};

/**
 * Hashes every task and looks it up in the local cache without running anything
 * and without writing to the cache: the runner's own dry-run mode, fed the same
 * options, hasher inputs and child environment as a real run.
 */
const lookUpCache = async ({
    initialTasks,
    projectGraph,
    runtime,
    taskGraph,
    workspaceRoot,
}: {
    initialTasks: Task[];
    projectGraph: RunProjectGraph;
    runtime: RunRuntime;
    taskGraph: TaskGraph;
    workspaceRoot: string;
}): Promise<DryRunLookup> => {
    const { childEnvPolicyFor, preTraceCheck, resolveCommand, runnerOptions, spawnContext } = runtime;
    const results = await defaultTaskRunner(
        initialTasks,
        { ...runnerOptions, dryRun: true },
        {
            childEnvPolicy: childEnvPolicyFor,
            lifeCycle: new EmptyLifeCycle(),
            preTraceCheck,
            projectGraph,
            resolveChildEnv: (task, spawnOptions) => resolveTaskSpawn(spawnContext, task, spawnOptions),
            resolveCommand,
            taskExecutor: () => {
                throw new Error("A dry run never executes a task.");
            },
            taskGraph,
            workspaceRoot,
        },
    );
    // Entries a remote cache holds are never fetched in a dry run, so a local miss is not final.
    const remoteMayAnswer = runnerOptions.remoteCache !== undefined;
    const lookup: DryRunLookup = new Map();

    for (const [id, result] of results) {
        const state = result.dryRunCache;

        if (state === undefined) {
            continue;
        }

        // The hash of a task that depends on a keyless one leaves that dependency out, so it is no key.
        // A local miss keeps its hash when a remote cache is configured: the key is right, only the answer is open.
        lookup.set(id, { cache: state === "miss" && remoteMayAnswer ? "unknown" : state, hash: state === "unknown" ? null : (result.task.hash ?? null) });
    }

    return lookup;
};

/**
 * Builds the dry-run plan: every task in dependency order with the data both
 * renderings print. `lookup` adds the declared hash and the cache state.
 */
export const buildDryRunPlan = ({
    affectedFiles,
    config,
    currentOs,
    lookup,
    persistentTasks,
    taskGraph,
}: Pick<ReturnType<typeof discoverWorkspace>, "config"> & {
    affectedFiles: string[] | undefined;
    currentOs: ReturnType<typeof detectCurrentOs>;
    lookup?: DryRunLookup;
    persistentTasks: Task[];
    taskGraph: TaskGraph;
}): { plan: DryRunPlan; walk: { depth: number; id: string }[] } => {
    const tasks: DryRunTask[] = [];
    const walk: { depth: number; id: string }[] = [];
    const visited = new Set<string>();

    const walkPlan = (id: string, depth: number): void => {
        if (visited.has(id)) {
            return;
        }

        visited.add(id);

        for (const dep of taskGraph.dependencies[id] ?? []) {
            walkPlan(dep, depth + 1);
        }

        walk.push({ depth, id });

        const task = taskGraph.tasks[id];

        if (!task) {
            return;
        }

        const found = lookup?.get(id);
        // With a lookup, a task the runner never reached is one it never caches (`always`) or skipped (`when`).
        const fallback: DryRunCacheState | null = lookup ? (task.always ? "disabled" : "unknown") : null;

        tasks.push({
            cache: found?.cache ?? fallback,
            cacheable: task.cache !== false,
            command: resolveTaskCommand(task, affectedFiles, currentOs) ?? null,
            ...(task.target.configuration ? { configuration: task.target.configuration } : {}),
            dependencies: [...(taskGraph.dependencies[id] ?? [])],
            hash: found?.hash ?? null,
            id,
            project: task.target.project,
            ...(task.segment ? { segment: { count: task.segment.count, index: task.segment.index } } : {}),
            target: task.target.target,
            // The engine traces every task under the workspace switch, so it is annotated like a per-target trace.
            traced: task.hashMode === "trace" || config.taskRunner?.autoFingerprint === true,
        });
    };

    for (const root of taskGraph.roots) {
        walkPlan(root, 0);
    }

    // Visit any tasks not reachable from `roots`. Two cases hit
    // this: disconnected graph components, and reversed graphs
    // where reverse-roots don't reach the original-leaves through
    // outbound `dependencies` (the printer recurses into deps,
    // and original-leaves are reverse-dependents — so we'd
    // otherwise drop them silently from the plan).
    for (const taskId of Object.keys(taskGraph.tasks)) {
        walkPlan(taskId, 0);
    }

    return {
        plan: {
            persistentTasks: persistentTasks.map((task) => {
                return {
                    command: resolveTaskCommand(task, affectedFiles, currentOs) ?? null,
                    id: task.id,
                    project: task.target.project,
                    target: task.target.target,
                };
            }),
            roots: [...taskGraph.roots],
            tasks,
        },
        walk,
    };
};

type DryRunLogger = Toolbox<Console, RunOptions>["logger"];

/** The `--dry-run` execution plan as text: one line per task in dependency order. */
const renderPlanText = ({ logger, plan, taskGraph, walk }: { logger: DryRunLogger; plan: DryRunPlan; taskGraph: TaskGraph; walk: { depth: number; id: string }[] }): void => {
    const byId = new Map(plan.tasks.map((task) => [task.id, task]));

    logger.info(`Execution plan (${String(Object.keys(taskGraph.tasks).length)} task(s), ${String(plan.roots.length)} root(s)):`);
    logger.info("");

    // A dependency the graph has no task for is still listed, bare, as it always was.
    for (const { depth, id } of walk) {
        const task = byId.get(id);
        const segmentNote = task?.segment ? ` (segment ${String(task.segment.index)}/${String(task.segment.count)}: ${String(taskGraph.tasks[id]?.overrides["command"])})` : "";
        const annotations = `${task?.cacheable === false ? " (no-cache)" : ""}${task?.traced ? " (trace)" : ""}${segmentNote}`;

        logger.info(`${"  ".repeat(depth + 1)}${id}${annotations}`);
    }

    if (plan.persistentTasks.length > 0) {
        logger.info("");
        logger.info(`  + ${String(plan.persistentTasks.length)} persistent task(s) (run after graph completes)`);
    }

    logger.info("");
};

/** Written directly, not through the logger: the document must reach stdout exactly as serialised. */
const writePlanJson = (plan: DryRunPlan, pretty: boolean): void => {
    process.stdout.write(`${JSON.stringify(plan, null, pretty ? 2 : undefined)}\n`);
};

/**
 * Prints the `--dry-run` execution plan. Text lists one line per task in
 * dependency order, annotated with its cache, trace and split-segment state.
 * JSON writes the same plan as one document, with each task's declared hash and
 * cache state when `runtime` is given, and nothing else on stdout.
 */
export const printDryRunPlan = async ({
    affectedFiles,
    config,
    currentOs,
    format,
    initialTasks,
    logger,
    persistentTasks,
    pretty,
    projectGraph,
    runtime,
    taskGraph,
    workspaceRoot,
}: Pick<ReturnType<typeof discoverWorkspace>, "config"> & {
    affectedFiles: string[] | undefined;
    currentOs: ReturnType<typeof detectCurrentOs>;
    format: DryRunFormat;
    initialTasks: Task[];
    logger: DryRunLogger;
    persistentTasks: Task[];
    pretty: boolean;
    projectGraph: RunProjectGraph;
    runtime: RunRuntime | undefined;
    taskGraph: TaskGraph;
    workspaceRoot: string;
}): Promise<void> => {
    const lookup = format === "json" && runtime ? await lookUpCache({ initialTasks, projectGraph, runtime, taskGraph, workspaceRoot }) : undefined;
    const { plan, walk } = buildDryRunPlan({ affectedFiles, config, currentOs, lookup, persistentTasks, taskGraph });

    if (format === "json") {
        writePlanJson(plan, pretty);

        return;
    }

    renderPlanText({ logger, plan, taskGraph, walk });
};

/** The plan JSON for a run that selected nothing to run. */
export const printEmptyDryRunPlan = (pretty: boolean): void => {
    writePlanJson({ persistentTasks: [], roots: [], tasks: [] }, pretty);
};

const STDOUT_LOG_METHODS: ReadonlySet<PropertyKey> = new Set(["debug", "info", "log", "success"]);

/**
 * A logger whose informational methods write to stderr, so a command that prints
 * one JSON document on stdout stays parseable. `warn` and `error` already go to stderr.
 */
export const routeLogsToStderr = (logger: DryRunLogger): DryRunLogger =>
    new Proxy(logger, {
        get: (target, property) => {
            if (STDOUT_LOG_METHODS.has(property)) {
                return (...parts: unknown[]): void => {
                    process.stderr.write(`${parts.map(String).join(" ")}\n`);
                };
            }

            const value = Reflect.get(target, property) as unknown;

            return typeof value === "function" ? (value as (...parts: unknown[]) => unknown).bind(target) : value;
        },
    });
