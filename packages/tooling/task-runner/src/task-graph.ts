import type { NativeBindings, NativeDependsOnRule, NativeProjectFacts, NativeTargetFacts } from "./native-binding";
import { loadNativeBindings } from "./native-binding";
import type { NamedInputs, OutputSpec, ProjectGraph, TargetConfiguration, TargetDependencyConfig, Task, TaskGraph, TaskTarget, WorkspaceConfiguration } from "./types";

interface CreateTaskGraphOptions {
    /** The named inputs of the workspace, so a `dependsOn` that names one is refused (see {@link assertDependsOnNamesTargets}). */
    namedInputs?: NamedInputs;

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
 * Refuses a `dependsOn` entry that names a named input and no target. `dependsOn` takes target names; a named input
 * (`namedInputs.production`) belongs in `inputs`. The entry used to resolve to no task and was dropped without a word,
 * so the files it meant to track never reached the hash.
 */
const assertDependsOnNamesTargets = (options: CreateTaskGraphOptions): void => {
    const { namedInputs, targetDefaults, workspace } = options;

    if (!namedInputs || Object.keys(namedInputs).length === 0) {
        return;
    }

    const isTargetName = (name: string): boolean =>
        targetDefaults?.[name] !== undefined || Object.values(workspace.projects).some((project) => Object.hasOwn(project?.targets ?? {}, name));

    const check = (owner: string, dependsOn: ReadonlyArray<string | TargetDependencyConfig> | undefined): void => {
        for (const dep of dependsOn ?? []) {
            const entry = typeof dep === "string" ? dep : dep.target;

            if (typeof entry !== "string") {
                continue;
            }

            const name = entry.startsWith("^") ? entry.slice(1) : entry;

            if (Object.hasOwn(namedInputs, name) && !isTargetName(name)) {
                throw new Error(
                    `dependsOn entry "${entry}" on ${owner}: "${name}" is a named input, not a target name; put it in inputs, where its files are tracked for caching.`,
                );
            }
        }
    };

    for (const [targetName, targetDefault] of Object.entries(targetDefaults ?? {})) {
        check(`the \`${targetName}\` target default`, targetDefault.dependsOn);
    }

    for (const [projectName, project] of Object.entries(workspace.projects)) {
        for (const [targetName, target] of Object.entries(project?.targets ?? {})) {
            check(`${projectName}:${targetName}`, target.dependsOn);
        }
    }
};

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
 * Roots a bare output entry (`dist/**`, `!dist/cache/**`) at the project it belongs to, so it means
 * `{projectRoot}/dist/**`. Without this a bare entry is matched against the workspace root and a
 * package's own `dist` is never stored or restored. Entries that already carry a token, an `@` marker or an
 * absolute path are returned unchanged.
 */
const rootBareOutput = (output: string, projectRoot: string): string => {
    const negated = output.startsWith("!");
    const body = negated ? output.slice(1) : output;

    if (body.length === 0 || body.startsWith("{") || body.startsWith("@") || body.startsWith("/") || body.includes("{projectRoot}") || /^[a-z]:[\\/]/i.test(body)) {
        return output;
    }

    return `${negated ? "!" : ""}${projectRoot}/${body.replace(/^\.\//, "")}`;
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

    // A bare entry is rooted at the project before tokens are substituted, so a `{projectRoot}` entry is never
    // prefixed twice. The workspace-root project is skipped: there bare already means the project root.
    return outputs.map((output) => {
        if (typeof output !== "string") {
            return output;
        }

        const rooted = projectRoot === "." ? output : rootBareOutput(output, projectRoot);

        return rooted.replaceAll("{projectRoot}", projectRoot).replaceAll("{projectName}", projectName);
    });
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
 * The fields of a {@link Task} that are not read from a target's configuration: what identifies the task, what the
 * caller supplies for it, what the run fills in, and `priority`, which no target setting carries yet.
 */
type TaskFieldsNotFromTarget = "hash" | "hashDetails" | "id" | "outputs" | "overrides" | "priority" | "projectRoot" | "satisfied" | "segment" | "target";

/**
 * Every {@link Task} field a target configures, each present (its value `undefined` when unset). The mapped type makes a
 * field added to `Task` a compile error in {@link taskSettingsOf} until it is either mapped there or listed in
 * {@link TaskFieldsNotFromTarget}, so it cannot reach dependency tasks and not requested ones (or the reverse).
 */
type TaskSettings = { [Key in Exclude<keyof Task, TaskFieldsNotFromTarget>]-?: Task[Key] | undefined };

/**
 * The settings of a task that come from its target `config`, or else from the `tasks` default for that target.
 *
 * Dependency tasks (`buildTask`) and the tasks a command was asked for (`vis run build`) both take their settings
 * from here; what each sets beside them (`id`, `target`, `overrides`, `outputs`, `projectRoot`, and for a requested task
 * the `--hash-mode` override) stays with the caller. A caller that is not ready to carry a setting (the requested task
 * of `vis run` holds back a few) unsets it by name, so the others still follow this mapping.
 */
const taskSettingsOf = (config: Omit<Partial<TargetConfiguration>, "options"> | undefined, defaults?: Partial<TargetConfiguration>): TaskSettings => {
    return {
        always: config?.always ?? defaults?.always,
        cache: config?.cache ?? defaults?.cache,
        cacheOnWarning: config?.cacheOnWarning ?? defaults?.cacheOnWarning,
        cacheRestore: config?.cacheRestore ?? defaults?.cacheRestore,
        concurrencyGroup: config?.concurrencyGroup ?? defaults?.concurrencyGroup,
        concurrencyWeight: config?.concurrencyWeight ?? defaults?.concurrencyWeight,
        declaresInputs: (config?.inputs ?? defaults?.inputs) !== undefined,
        fingerprintEnv: config?.fingerprintEnv ?? defaults?.fingerprintEnv,
        hashMode: config?.hashMode ?? defaults?.hashMode,
        maxConcurrent: config?.maxConcurrent ?? defaults?.maxConcurrent,
        parallelism: config?.parallelism ?? defaults?.parallelism,
        pty: config?.pty ?? defaults?.pty,
        splitCompound: config?.splitCompound ?? defaults?.splitCompound,
        untrackedEnv: config?.untrackedEnv ?? defaults?.untrackedEnv,
        warningPattern: normalizeWarningPattern(config?.warningPattern ?? defaults?.warningPattern),
        when: config?.when ?? defaults?.when,
    };
};

/**
 * The task for `targetName` on `projectName`, its settings taken from the target or else the `tasks` default.
 */
const buildTask = (
    projectName: string,
    targetName: string,
    overrides: Record<string, unknown>,
    workspace: WorkspaceConfiguration,
    targetDefaults?: Record<string, Partial<TargetConfiguration>>,
): Task => {
    const project = workspace.projects[projectName];
    const target: TaskTarget = {
        project: projectName,
        target: targetName,
    };

    return {
        ...taskSettingsOf(project?.targets?.[targetName], targetDefaults?.[targetName]),
        id: getTaskId(target),
        outputs: getTaskOutputs(projectName, targetName, workspace, targetDefaults),
        overrides,
        projectRoot: project?.root,
        target,
    };
};

/**
 * One `dependsOn` entry in the shape the native resolver reads.
 *
 * String-form deps (`"build"`, `"^build"`) **do not inherit** the parent task's overrides, matching the config-form
 * default (`params: "forward"` must be set explicitly to propagate). This is what lets consumers scope extra CLI args
 * to the user-invoked target only. (Same fix as vite-task PR #324.)
 */
const toNativeRule = (dep: string | TargetDependencyConfig): NativeDependsOnRule => {
    if (typeof dep === "string") {
        return dep.startsWith("^") ? { kind: "dependencies", target: dep.slice(1) } : { kind: "same", target: dep };
    }

    const forward = dep.params === "forward";

    if (dep.dependencies) {
        return { forward, kind: "dependencies", target: dep.target };
    }

    if (dep.projects) {
        return { forward, kind: "projects", selectors: Array.isArray(dep.projects) ? dep.projects : [dep.projects], target: dep.target };
    }

    return { forward, kind: "same", target: dep.target };
};

/**
 * What the native resolver needs to know about the workspace, looked up here because JavaScript decides it: a
 * `targets` object answers through its prototype, and a target's `dependsOn` falls back to the `tasks` default.
 * Covers every project a walk can reach and every target name a `dependsOn` can name.
 */
const collectProjectFacts = (initialTasks: Task[], options: CreateTaskGraphOptions): NativeProjectFacts[] => {
    const { projectGraph, targetDefaults, workspace } = options;
    const names = new Set([...Object.keys(workspace.projects), ...initialTasks.map((task) => task.target.project)]);

    for (const name of names) {
        const dependencies = projectGraph.dependencies[name];

        if (Array.isArray(dependencies)) {
            for (const dependency of dependencies) {
                names.add(dependency.target);
            }
        }
    }

    const existing = [...names].filter((name) => Boolean(workspace.projects[name]));

    // The projects that can answer each target name, so the facts cover only the pairs a target or a `tasks` default
    // exists for: a narrow run in a workspace where every target depends on a differently named one stays linear. A
    // name only a non-enumerable inherited property answers (`constructor`, a custom prototype) checks every project.
    const answering = new Map<string, string[]>();
    const everyProject: string[] = [];

    for (const projectName of existing) {
        const targets = workspace.projects[projectName]?.targets;

        if (!targets) {
            continue;
        }

        const prototype = Object.getPrototypeOf(targets) as unknown;

        if (prototype !== Object.prototype && prototype !== null) {
            everyProject.push(projectName);

            continue;
        }

        for (const targetName of Object.getOwnPropertyNames(targets)) {
            const list = answering.get(targetName);

            if (list) {
                list.push(projectName);
            } else {
                answering.set(targetName, [projectName]);
            }
        }
    }

    const projectsFor = (targetName: string): string[] =>
        targetDefaults?.[targetName] !== undefined || targetName in Object.prototype
            ? existing
            : [...(answering.get(targetName) ?? []), ...everyProject];
    const targetNames = new Set(initialTasks.map((task) => task.target.target));
    const facts = new Map<string, NativeTargetFacts[]>();

    for (const targetName of targetNames) {
        for (const projectName of projectsFor(targetName)) {
            const project = workspace.projects[projectName];
            const dependsOn = (project?.targets?.[targetName]?.dependsOn ?? targetDefaults?.[targetName]?.dependsOn ?? []).map((dep) => toNativeRule(dep));
            const has = projectHasTarget(project, targetName, targetDefaults);

            for (const rule of dependsOn) {
                targetNames.add(rule.target);
            }

            if (has || dependsOn.length > 0) {
                const list = facts.get(projectName);

                if (list) {
                    list.push({ dependsOn, has, name: targetName });
                } else {
                    facts.set(projectName, [{ dependsOn, has, name: targetName }]);
                }
            }
        }
    }

    return [...names].map((name) => {
        const project = workspace.projects[name];
        const targets = facts.get(name) ?? [];

        return { exists: Boolean(project), name, own: Object.hasOwn(workspace.projects, name), targets };
    });
};

/**
 * Creates a task graph from a list of tasks, resolving all dependencies.
 *
 * The native resolver walks the graph breadth first from the seeds. A dependency on `^t` is `t` on every project
 * this one depends on: self edges are skipped, and so are `peerDependency` edges, which pnpm and turbo leave out of
 * build order too (they often form bidirectional cycles; affected detection still sees them through the full graph,
 * see voidzero-dev/vite-task#411). A `devDependency` edge is soft: a cycle made of soft edges only is broken with
 * `onCycleBroken` rather than left to deadlock, as pnpm tolerates it; any cycle with a hard edge stays for the
 * orchestrator to report. A `dependsOn.projects` glob never matches the declaring task itself.
 */
const createTaskGraph = (initialTasks: Task[], options: CreateTaskGraphOptions): TaskGraph => {
    const { projectGraph, targetDefaults, workspace } = options;

    assertDependsOnNamesTargets(options);

    const projects = collectProjectFacts(initialTasks, options);
    const resolved = (loadNativeBindings() as NativeBindings).resolveTaskGraph({
        edges: projects.map(({ name }) => {
            const dependencies = projectGraph.dependencies[name];

            return { dependencies: Array.isArray(dependencies) ? dependencies.map(({ target, type }) => { return { target, type }; }) : [], project: name };
        }),
        projectOrder: Object.keys(workspace.projects),
        projects,
        seeds: initialTasks.map((task) => { return { id: task.id, project: task.target.project, target: task.target.target }; }),
    });

    for (const selector of resolved.unmatchedSelectors) {
        options.onUnmatchedProjectSelector?.(selector);
    }

    const tasks: Record<string, Task> = {};
    const dependencies: Record<string, string[]> = {};

    for (const entry of resolved.tasks) {
        tasks[entry.id]
            = entry.seed === undefined || entry.seed === null
                ? buildTask(entry.project, entry.target, entry.forward ? (tasks[entry.parent as string] as Task).overrides : {}, workspace, targetDefaults)
                : (initialTasks[entry.seed] as Task);
        dependencies[entry.id] = entry.dependencies;
    }

    for (const cycle of resolved.brokenCycles) {
        options.onCycleBroken?.(cycle);
    }

    return { dependencies, roots: resolved.roots, tasks };
};

export { createTaskGraph, getTaskId, parseTaskId, taskSettingsOf };
