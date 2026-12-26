import type { CommandExecute, Toolbox } from "@visulima/cerebro";
import type { ProcessEvent, TaskResults } from "@visulima/task-runner";
import { runConcurrently, TerminalBuffer } from "@visulima/task-runner";

import { resolveRunCacheDirectory } from "../../cache/cache-directory";
import { buildProjectGraph, discoverWorkspace, loadVisTaskConfigsForWorkspace } from "../../config/workspace";
import { VisUserError } from "../../errors/vis-user-error";
import { resolveCommandRuntime } from "../../runtime/command-runtime";
import { invalidateExternalInputState, persistExternalInputHashes } from "../../task/affected-selection";
import { assertNoUnknownFlags } from "../../task/unknown-flags";
import { viewExitCode } from "../../tui/components/task-store";
import { cleanupLegacyTaskRunnerLayout } from "../../util/vis-paths";
import type { RunOptions } from "./index";
import { runOptionDefinitions } from "./index";
import { MAX_OUTPUT_BYTES } from "./output";
import { renderLastRunSummary } from "./parse";
import { prepareRun } from "./prepare-run";
import { createRunCleanup } from "./run-cleanup";
import type { PlanWriter } from "./run-dry-run";
import { guardStdoutForJson, printDryRunPlan, printEmptyDryRunPlan, resolveDryRunFormat, routeLogsToStderr } from "./run-dry-run";
import { runStartupPreflights } from "./run-preflight";
import { createRunRuntime } from "./run-runtime";
import { wireRunServices } from "./run-services";
import { runStaticMode } from "./run-static";
import { logRegistryServiceHint } from "./run-summary";
import { finalizeRunTaskGraph } from "./run-task-graph";
import { resolveTaskCommand } from "./shell";
import { resolveRetrySpawn } from "./task-env";

const executeRun = async (
    { argument, logger: toolboxLogger, options, rawUnknown, visConfig, workspaceRoot: wsRoot }: Toolbox<Console, RunOptions>,
    writePlan: PlanWriter | undefined,
): Promise<void> => {
    if (!wsRoot) {
        throw new VisUserError("Could not determine workspace root. Run this command inside a monorepo.");
    }

    // A misspelt flag would otherwise be dropped and the task would run without it.
    assertNoUnknownFlags(
        rawUnknown,
        Object.keys(runOptionDefinitions),
        "Arguments for the task go after `--`, e.g. `vis run test -- --reporter=verbose`.",
    );

    const dryRunFormat = resolveDryRunFormat(options);
    const jsonPlan = dryRunFormat === "json";

    // The plan is the only thing on stdout in JSON mode; every log line goes to stderr.
    const logger = jsonPlan ? routeLogsToStderr(toolboxLogger) : toolboxLogger;

    if (jsonPlan && !argument[0]) {
        throw new VisUserError("--json needs a target to plan, e.g. `vis run build --dry-run --json`.");
    }

    // `--last-details` prints the previous run and exits, so it would leave stdout without a plan.
    if (jsonPlan && options.lastDetails) {
        throw new VisUserError("--last-details prints the previous run, not a plan. Drop --last-details or --json.");
    }

    const workspaceRoot = wsRoot;

    // Validate the selected runtime (--runtime / VIS_RUNTIME / config). `run`
    // orchestrates tool binaries (tsc, vite, eslint, …) that are runtime-agnostic,
    // so it deliberately does NOT change task execution based on the runtime — and
    // must not inject it into the task env, which would rotate every task's cache
    // hash. We only validate and resolve the runtime, matching the PM verbs.
    // Runtime-specific *execution* lives in `vis x` (file runner) and the PM verbs,
    // not in task orchestration.
    resolveCommandRuntime({ options, visConfig }, workspaceRoot);

    // Vis used to write its run state under `.task-runner/` and the cache
    // under `.task-runner-cache/`. After the cutover to `.vis/` those paths
    // are no longer read, so silently sweep them away on the next run.
    // A dry run changes nothing, so it leaves them for a real run to sweep.
    if (!options.dryRun) {
        cleanupLegacyTaskRunnerLayout(workspaceRoot);
    }

    // `--last-details` short-circuits execution: render the
    // persisted last-run summary and exit. Handles the common
    // "I ran tests 30s ago, show me what happened" case without
    // re-running and (more importantly) without needing the
    // workspace to be in a runnable state.
    if (options.lastDetails) {
        await renderLastRunSummary(workspaceRoot, logger);

        return;
    }

    // The directory the user invoked `vis` from, captured before any
    // workspace resolution. Propagated as INIT_CWD to every task —
    // matches pnpm/npm/yarn semantics so scripts can resolve paths
    // relative to where the user actually ran the command.
    const invocationCwd = process.cwd();
    const taskConfigs = await loadVisTaskConfigsForWorkspace(workspaceRoot, visConfig);
    const { config, fileOwners, packageJsons, projectOptions, workspace } = discoverWorkspace(workspaceRoot, visConfig, taskConfigs);
    const projectGraph = buildProjectGraph(workspaceRoot, workspace, packageJsons);
    const configTaskRunner = (config.taskRunner ?? {}) as { cacheDirectory?: string };
    const runCacheDirectory = resolveRunCacheDirectory({
        branchScopedCache: config.branchScopedCache,
        configCacheDir: configTaskRunner.cacheDirectory,
        optionsCacheDir: options.cacheDir,
        sharedWorktreeCache: config.sharedWorktreeCache,
        workspaceRoot,
    });

    const prepared = await prepareRun({
        argument,
        cacheDirectory: runCacheDirectory,
        config,
        fileOwners,
        logger,
        options,
        packageJsons,
        projectGraph,
        projectOptions,
        visConfig,
        workspace,
        workspaceRoot,
    });

    if (!prepared) {
        if (jsonPlan) {
            printEmptyDryRunPlan(options.pretty, writePlan);
        }

        return;
    }

    const { affectedExternalInputState, affectedFiles, currentOs, persistentTasks, projectsWithTarget, targets } = prepared;
    let { initialTasks, taskGraph } = prepared;

    // A dry run keeps only the read-only lockfile check; see `runStartupPreflights`.
    await runStartupPreflights({ config, logger, options, packageJsons, workspaceRoot });

    const services = await wireRunServices({ config, initialTasks, logger, options, persistentTasks, target: targets.join(","), taskGraph, workspaceRoot });

    initialTasks = services.initialTasks;
    taskGraph = services.taskGraph;

    const {
        ephemeralPidFiles,
        injectedServiceIdSet,
        registryStartedCount,
        registryStartedIds,
        registryStartedPids,
        serviceDockStore,
        serviceEnvByTaskId,
        serviceEventBridge,
        serviceResult,
        serviceRunDir,
    } = services;

    // Arm before anything that can throw: services may already be booted by
    // now, so a failure in finalizing, the dry run, the runtime hooks or the
    // modes must still tear them down.
    const stopServicesOnExit = options.stopServices;
    const cleanup = createRunCleanup({
        ephemeralPidFiles,
        registryStartedIds,
        registryStartedPids,
        serviceEventBridge,
        serviceRunDir,
        stopServicesOnExit,
        workspaceRoot,
    });

    cleanup.install();

    try {
        taskGraph = finalizeRunTaskGraph({ logger, options, projectOptions, taskGraph });

        const runtimeArguments = {
            affectedFiles,
            config,
            currentOs,
            initialTasks,
            invocationCwd,
            logger,
            options,
            persistentTasks,
            projectsWithTarget,
            runCacheDirectory,
            serviceEnvByTaskId,
            serviceResult,
            targets,
            taskGraph,
            visConfig,
            workspaceRoot,
        };

        if (options.dryRun) {
            await printDryRunPlan({
                affectedFiles,
                config,
                currentOs,
                format: dryRunFormat,
                initialTasks,
                logger,
                persistentTasks,
                pretty: options.pretty,
                projectGraph,
                // The text plan needs no hashes, so only the JSON plan pays for them.
                runtime: jsonPlan ? await createRunRuntime(runtimeArguments) : undefined,
                taskGraph,
                workspaceRoot,
                write: writePlan,
            });

            return;
        }

        const runtime = await createRunRuntime(runtimeArguments);

        // A --deps-only / --skip-deps run is one of several steps over the same
        // change; saving the snapshot here would hide the change from the steps after it.
        if (affectedExternalInputState && !options.depsOnly && !options.skipDeps) {
            runtime.hooks.hook("run:after", async (results) => {
                const failed = [...results.values()].some((result) => result.code !== 0);

                if (!failed) {
                    await persistExternalInputHashes(affectedExternalInputState.path, affectedExternalInputState.hashes);
                }
            });

            // Persistent tasks start after `run:after` and never appear in the
            // results map. If one exits non-zero, drop the snapshot written
            // above so the next selection re-checks those external inputs.
            const persistentTaskIds = new Set(persistentTasks.map((task) => task.id));

            runtime.hooks.hook("task:failure", async (task) => {
                if (persistentTaskIds.has(task.id)) {
                    await invalidateExternalInputState(affectedExternalInputState.path);
                }
            });
        }

        await runtime.hooks.callHook("run:before", { tasks: initialTasks, workspaceRoot });

        if (runtime.isTTY) {
            // The interactive renderer brings in the React/TUI stack, which a plain (CI, piped) run never uses.
            const { createInteractiveSession, runInteractiveRerun, waitForInteractiveAction } = await import("./run-interactive");
            const { spawnContext } = runtime;
            const { dynamic, lifeCycle, stdinRegistry, store, taskExecutor } = createInteractiveSession({
                injectedServiceIdSet,
                runtime,
                serviceDockStore,
                serviceEventBridge,
                workspaceRoot,
            });

            let loopAction: "quit" | "rerun" | "retry" = "rerun";
            let retryTaskId: string | null = null;

            let lastResults: TaskResults = new Map();

            while (loopAction !== "quit") {
                if (loopAction === "rerun") {
                    lastResults = await runInteractiveRerun({
                        dynamic,
                        initialTasks,
                        lifeCycle,
                        options,
                        persistentTasks,
                        projectGraph,
                        runtime,
                        stdinRegistry,
                        store,
                        taskExecutor,
                        taskGraph,
                        workspaceRoot,
                    });
                } else if (loopAction === "retry" && retryTaskId) {
                    // A split target retries by segment id, which only the graph knows.
                    const task = taskGraph.tasks[retryTaskId] ?? initialTasks.find((t) => t.id === retryTaskId);
                    // Same command the first attempt ran, so a retry keeps its forwarded arguments and shell.
                    const command = task ? resolveTaskCommand(task, spawnContext.affectedFiles, currentOs) : undefined;

                    if (task && command) {
                        lifeCycle.startTasks?.([task]);

                        const retryTermBuf = new TerminalBuffer(MAX_OUTPUT_BYTES);

                        // Same cwd and child environment as the first attempt.
                        const retrySpawn = resolveRetrySpawn(spawnContext, task);

                        const retryResult = await runConcurrently(
                            [
                                {
                                    command,
                                    cwd: retrySpawn.cwd,
                                    env: retrySpawn.env,
                                    inheritEnv: retrySpawn.inheritEnv,
                                    name: task.id,
                                    ptySize: { cols: process.stdout.columns ?? 80, rows: process.stdout.rows ?? 24 },
                                    stdin: "pty",
                                },
                            ],
                            {
                                onEvent: (event: ProcessEvent) => {
                                    if (event.kind === "started" && event.write) {
                                        stdinRegistry.set(task.id, { kill: event.kill, resize: event.resize, write: event.write });
                                    }

                                    if ((event.kind === "stdout" || event.kind === "stderr") && event.text) {
                                        retryTermBuf.write(event.text);
                                        store.setOutput(task.id, retryTermBuf.toString());
                                    }

                                    if (event.kind === "close") {
                                        stdinRegistry.delete(task.id);
                                    }
                                },
                            },
                        );

                        const closeEvent = retryResult.closeEvents[0];

                        lifeCycle.endTasks?.([
                            {
                                code: closeEvent?.exitCode ?? 1,
                                status: closeEvent?.exitCode === 0 ? "success" : "failure",
                                task,
                                terminalOutput: store.getSnapshot().outputs.get(task.id),
                            },
                        ]);
                    } else if (task) {
                        lifeCycle.endTasks?.([
                            {
                                code: 1,
                                status: "failure",
                                task,
                                terminalOutput: `No command configured for ${task.id}`,
                            },
                        ]);
                    }

                    retryTaskId = null;

                    // Mark done after retry so user can rerun/retry again
                    store.markDone();
                }

                const next = await waitForInteractiveAction({ dynamic, store });

                loopAction = next.action;
                retryTaskId = next.retryTaskId;
            }

            await dynamic.renderIsDone;

            // The view is closed: the status is that of the tasks as they stand, as a run without a terminal ends by it (the
            // summary is already printed, so nothing is thrown that would print the failures again). Ctrl-C keeps its own.
            if (viewExitCode(store.getSnapshot()) !== 0) {
                process.exitCode = 1;
            }

            await runtime.hooks.callHook("run:after", lastResults);
            await runtime.maybeWriteProfile(lastResults);

            logRegistryServiceHint({ logger, registryStartedCount, stopServicesOnExit });
        } else {
            await runStaticMode({
                initialTasks,
                logger,
                options,
                persistentTasks,
                projectGraph,
                projectsWithTarget,
                registryStartedCount,
                runtime,
                serviceEventBridge,
                stopServicesOnExit,
                taskGraph,
                visConfig,
                workspace,
                workspaceRoot,
            });
        }
    } finally {
        await cleanup.finish();
    }
};

/**
 * In JSON mode the plan is the only thing allowed on stdout, so anything else a
 * plugin or a child process prints there while the plan is built goes to stderr.
 */
const execute = async (toolbox: Toolbox<Console, RunOptions>): Promise<void> => {
    const { options } = toolbox;
    const guard = options.dryRun && (options.json || options.format?.toLowerCase() === "json") ? guardStdoutForJson() : undefined;

    try {
        await executeRun(toolbox, guard?.write);
    } finally {
        guard?.release();
    }
};

export default execute as CommandExecute<Toolbox>;
