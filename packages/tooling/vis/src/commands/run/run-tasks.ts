import type { Task, TaskGraph } from "@visulima/task-runner";
import { parsePartition } from "@visulima/task-runner";

import type { VisTargetConfiguration } from "../../task/target-options";
import type { RunOptions } from "./index";
import { resolveRunArguments } from "./run-arguments";
import type { DiscoveredWorkspace, RunLogger, RunProjectGraph } from "./run-context";
import { resolveDryRunFormat } from "./run-dry-run";
import { buildInitialTasks } from "./run-initial-tasks";
import { createRunTaskGraph } from "./run-task-graph";
import { applyGraphScope, resolveGraphScope } from "./scope-task-graph";

/**
 * Builds the run's tasks: validates the forwarded arguments, creates the
 * requested tasks (applying `--partition`) and then the dependency graph.
 * Returns `undefined` when `--help` was printed or the partition (or a
 * `--deps-only` / `--skip-deps` scope) leaves nothing to run.
 */
export const buildRunTasks = ({
    affectedFiles,
    config,
    forwardedArgs,
    logger,
    options,
    projectGraph,
    projectOptions,
    projectsWithTarget,
    projectTargetIndex,
    target,
    workspace,
}: {
    affectedFiles: string[] | undefined;
    config: DiscoveredWorkspace["config"];
    forwardedArgs: string[];
    logger: RunLogger;
    options: RunOptions;
    projectGraph: RunProjectGraph;
    projectOptions: DiscoveredWorkspace["projectOptions"];
    projectsWithTarget: string[];
    projectTargetIndex: Map<string, VisTargetConfiguration>;
    target: string;
    workspace: DiscoveredWorkspace["workspace"];
}): { initialTasks: Task[]; persistentTasks: Task[]; taskGraph: TaskGraph } | undefined => {
    const taskArguments = resolveRunArguments({
        forwardedArgs,
        helpIsError: options.dryRun && resolveDryRunFormat(options) === "json",
        logger,
        projectsWithTarget,
        projectTargetIndex,
        target,
    });

    if (!taskArguments) {
        return undefined;
    }

    const scope = resolveGraphScope(options);

    const initialSelection = buildInitialTasks({
        affectedFiles,
        forwardedArgs,
        logger,
        options,
        projectsWithTarget,
        projectTargetIndex,
        target,
        taskArgumentEnvVars: taskArguments.env,
        workspace,
    });

    if (!initialSelection) {
        return undefined;
    }

    const { persistentTasks } = initialSelection;
    const { initialTasks } = initialSelection;

    const taskGraph = createRunTaskGraph({
        affectedFiles,
        config,
        initialTasks,
        logger,
        options,
        persistentTasks,
        projectGraph,
        projectOptions,
        workspace,
    });

    const built = { initialTasks, persistentTasks, taskGraph };

    return scope ? applyGraphScope(built, { logger, partitioned: parsePartition(options.partition) !== undefined, scope, target }) : built;
};
