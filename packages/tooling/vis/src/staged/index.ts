import { isFsCaseSensitive } from "@visulima/fs";
import { join } from "@visulima/path";

import { readWorkspacePatterns, resolveWorkspacePatterns } from "../config/workspace";
import { resolveConfig, validateConfig } from "./config";
import { ApplyEmptyCommitError, RunLockError, StagedError } from "./errors";
import { GitWorkflow } from "./git";
import { mergeIncomingNotice } from "./git/diff";
import { findGitDirectory, getWorkTree } from "./git/exec";
import { applyIgnore } from "./match";
import { livingGroups, recoverLeftover } from "./recover";
import { describeHiddenPatch, describeLeftover, findHiddenPatches, findLeftovers } from "./recovery-state";
import { pickRenderer } from "./renderer";
import type { RunLock } from "./run-lock";
import { acquireRunLock } from "./run-lock";
import { buildTaskGraph } from "./tasks/build";
import { TaskProcessGroups } from "./tasks/process-group";
import { runTasks } from "./tasks/run";
import type { Renderer, RunOptions, RunResult } from "./types";

const DEFAULT_CONCURRENT = true;

/** Signals that cancel the run and restore state. SIGHUP is the terminal closing under a running commit. */
const INTERRUPT_SIGNALS = ["SIGINT", "SIGTERM", "SIGHUP"] as const;

/**
 * True when the current cwd's filesystem is case-insensitive (HFS+/APFS on
 * macOS default, NTFS on Windows). Resolved once per run so the probe cost
 * stays off the hot path, then passed into the glob matcher to match
 * lint-staged's `picomatch({ nocase: true })` behavior on those platforms.
 */
const detectCaseInsensitive = (cwd: string): boolean => {
    try {
        return !isFsCaseSensitive(cwd);
    } catch {
        // Probe failed (permission error, path gone); assume case-sensitive — the POSIX default.
        return false;
    }
};

/**
 * Absolute workspace package directories used to fan out `perPackage`
 * command tasks. Best-effort: a missing or malformed workspace definition
 * yields an empty list, in which case `perPackage` collapses to a single
 * root-cwd run rather than failing the whole staged run.
 */
const resolveWorkspacePackages = (cwd: string): string[] => {
    try {
        const patterns = readWorkspacePatterns(cwd);

        if (!patterns) {
            return [];
        }

        return resolveWorkspacePatterns(cwd, patterns).map((directory) => join(cwd, directory));
    } catch {
        return [];
    }
};

/**
 * Recovers what runs that did not finish left in the git directory (their recovery state, see `recover.ts`) and
 * reports each once. Recovery fails open: a state that cannot be read or recovered is one warning and the run goes on.
 */
const recoverLeftovers = async (cwd: string, gitDirectory: string, renderer: Renderer): Promise<void> => {
    let leftovers: ReturnType<typeof findLeftovers>;
    let workTree: string;

    try {
        workTree = await getWorkTree(cwd);
        leftovers = findLeftovers(gitDirectory);
    } catch (error) {
        renderer.warn({ message: `Cannot look for recovery state in ${gitDirectory} (${error instanceof Error ? error.message : String(error)}).` });

        return;
    }

    // What the leftovers say about each other: a task process of any of them still writing, or a leftover whose
    // paths are not known, holds every restore back.
    const living = leftovers.map((leftover) => (leftover.state === undefined ? [] : livingGroups(leftover.state)));
    const blockedBy = [...new Set(living.flat())].toSorted((a, b) => a - b);
    const blockedRecords = leftovers.filter((_leftover, index) => (living[index] ?? []).length > 0).map((leftover) => leftover.path);
    const blockAll = leftovers.some((leftover) => leftover.state === undefined || leftover.state.hideAll);
    const claimed = new Set<string>();

    for (const leftover of leftovers) {
        if (leftover.state === undefined) {
            renderer.warn({ message: describeLeftover(leftover) });

            continue;
        }

        try {
            renderer.warn({ message: describeLeftover(leftover, await recoverLeftover(workTree, gitDirectory, { ...leftover, state: leftover.state }, { blockAll, blockedBy, blockedRecords, claimed })) });
        } catch (error) {
            renderer.warn({ message: `Cannot recover from the recovery state ${leftover.path} (${error instanceof Error ? error.message : String(error)}); it was kept.` });
        }

        // The newest leftover goes first: what it hid is not for an older one to put back.
        for (const path of leftover.state.hiddenPaths) {
            claimed.add(path);
        }
    }

    // A run without a backup (`--no-stash`, `--diff`) that did not put its hunks back left them in a patch file. It is
    // reported, every run, until the user deletes it: it is never put back from here, overwritten or deleted. Edits of the
    // user are missing from their files, so it is an error line, which a `--quiet` run (a commit hook) prints too.
    try {
        for (const path of findHiddenPatches(gitDirectory)) {
            renderer.error({ message: describeHiddenPatch(workTree, path) });
        }
    } catch (error) {
        renderer.warn({ message: `Cannot look for patch files of unstaged changes in ${gitDirectory} (${error instanceof Error ? error.message : String(error)}).` });
    }
};

/**
 * Runs staged tasks end-to-end: backup, hide unstaged, match files,
 * execute commands, re-stage fixes, reapply unstaged deltas, cleanup.
 * Returns `{ success, ranTasks, failedCommands }`.
 *
 * Throws on setup-level failures (no git repo, invalid config). Task
 * failures are reported via the return value when `continueOnError` is
 * enabled, otherwise they end the run with `success: false`.
 */
export const runStaged = async (options: RunOptions = {}): Promise<RunResult> => {
    const cwd = options.cwd ?? process.cwd();
    const renderer = await pickRenderer(options);

    const resolvedConfig = await resolveConfig(options);

    // Object configs validate up front; function configs defer until after `prepare()` collects staged files.
    if (typeof resolvedConfig !== "function") {
        validateConfig(resolvedConfig);
    }

    const workflow = new GitWorkflow({ ...options, cwd });

    // The process group of every spawned task. Tasks are detached from the terminal's foreground group, so a
    // Ctrl+C no longer reaches them by itself: every way out below ends their groups explicitly.
    const groups = new TaskProcessGroups({
        // Recorded in the recovery state as the task is spawned, so a run that is killed still names the groups it leaves running.
        onTrack: (group) => {
            const warning = workflow.recordTaskGroup(group);

            if (warning !== undefined) {
                renderer.warn({ message: warning });
            }
        },
    });

    // External abort — fired by SIGINT/SIGTERM/SIGHUP handlers so in-flight tasks cancel and the cleanup/restore path runs.
    const externalAborter = new AbortController();
    let interrupted = false;

    const removeSignalListeners = (): void => {
        for (const signal of INTERRUPT_SIGNALS) {
            process.removeListener(signal, onInterrupt);
        }
    };

    const onInterrupt = (signal: NodeJS.Signals): void => {
        if (interrupted) {
            // Second Ctrl+C — nothing may outlive vis, so kill every task group before falling through to the default behaviour.
            removeSignalListeners();
            groups.killAllSync();
            process.kill(process.pid, signal);

            return;
        }

        interrupted = true;

        try {
            renderer.warn({ message: `Received ${signal} — cancelling staged tasks and restoring state. Press Ctrl+C again to abort.` });
        } catch {
            // SIGHUP means the terminal is gone, so the message may have nowhere to go; cancelling matters more.
        }

        // Forward what the terminal would have delivered to the tasks (or `--force-kill`'s SIGKILL) to their whole group.
        // eslint-disable-next-line no-void -- awaited through `stopTaskGroups` on the way out; it never rejects
        void groups.terminateAll(options.killSignal ?? signal);
        externalAborter.abort();
    };

    for (const signal of INTERRUPT_SIGNALS) {
        process.on(signal, onInterrupt);
    }

    // Ends whatever a task left running. Called before anything rolls the working tree back, and for good on a failed run.
    const stopTaskGroups = async (): Promise<void> => {
        await groups.terminateAll(options.killSignal);
    };

    let runResult: RunResult = { failedCommands: [], ranTasks: false, success: true };
    let workflowPrepared = false;
    let finalSuccess = false;
    // Held from before the first read of the repository to after the cleanup, and let go on every way out of this function.
    let runLock: RunLock | undefined;

    try {
        const gitDirectory = await findGitDirectory(cwd);

        // Outside a repository there is nothing to lock; `prepare()` reports that.
        if (gitDirectory !== undefined) {
            runLock = await acquireRunLock(gitDirectory);

            if (runLock.warning !== undefined) {
                renderer.warn({ message: runLock.warning });
            }

            // Only under the lock: a state file of a run that holds it is live, and not ours to read or to report.
            if (runLock.held) {
                workflow.recordRecoveryState = true;
                await recoverLeftovers(cwd, gitDirectory, renderer);
            }
        }

        await workflow.prepare();
        workflowPrepared = true;

        for (const message of workflow.warnings) {
            renderer.warn({ message });
        }

        if (workflow.mergeIncomingSkipped > 0) {
            renderer.info({ message: mergeIncomingNotice(workflow.mergeIncomingSkipped) });
        }

        if (workflow.stagedFiles.length === 0) {
            if (options.allowEmpty !== true && workflow.mergeIncomingSkipped === 0) {
                renderer.info({ message: "No staged files found." });
            }

            await workflow.restoreHidden();
            finalSuccess = true;

            return { failedCommands: [], ranTasks: false, success: true };
        }

        const caseInsensitive = detectCaseInsensitive(cwd);
        const candidateFiles = applyIgnore(workflow.stagedFiles, options.ignore, cwd, { caseInsensitive });

        if (candidateFiles.length === 0 && workflow.stagedFiles.length > 0) {
            renderer.info({ message: "Every staged file was excluded by the `ignore` list." });
            // What `prepare()` hid is put back now, so that a failure to do so fails the run.
            await workflow.restoreHidden();
            finalSuccess = true;

            return { failedCommands: [], ranTasks: false, success: true };
        }

        const staticConfig = typeof resolvedConfig === "function" ? validateConfig(await resolvedConfig([...candidateFiles])) : resolvedConfig;

        const patterns = await buildTaskGraph({
            caseInsensitive,
            config: staticConfig,
            cwd,
            files: candidateFiles,
            relative: options.relative,
            // `vis staged` is the only caller, so the running entry is vis.
            visEntry: [process.execPath, process.argv[1] ?? "vis"],
            warn: (message) => {
                renderer.warn({ message });
            },
            workspacePackages: resolveWorkspacePackages(cwd),
        });

        renderer.start({ patterns });

        if (patterns.length === 0) {
            renderer.info({ message: "No staged files matched any pattern." });
            await workflow.restoreHidden();
            finalSuccess = true;

            return { failedCommands: [], ranTasks: false, success: true };
        }

        const { failedCommands, success } = await runTasks(patterns, renderer, {
            concurrent: options.concurrent ?? DEFAULT_CONCURRENT,
            continueOnError: options.continueOnError === true,
            cwd,
            externalSignal: externalAborter.signal,
            groups,
            killSignal: options.killSignal,
            maxArgLength: options.maxArgLength,
            verbose: options.verbose,
        });

        runResult = { failedCommands, ranTasks: true, success };

        if (!success) {
            // A failed or cancelled task may have left grandchildren behind; they must not write after the rollback below.
            await stopTaskGroups();
        }

        if (success) {
            // `--diff` operates on a git range, not the index, so there's nothing to re-stage and no meaningful empty-commit check.
            if (options.diff === undefined) {
                await workflow.applyModifications({ autoStage: options.autoStage === true });

                if (options.failOnChanges === true && workflow.indexTreeChanged()) {
                    renderer.warn({ message: "Tasks modified staged content — failing because --fail-on-changes is set." });
                    runResult = { failedCommands: [...failedCommands], ranTasks: true, success: false };
                }

                if (options.allowEmpty !== true && workflow.postTaskIndexMatchesHead()) {
                    // The commit would be empty and is aborted, so put the original changes back from the backup first.
                    await stopTaskGroups();
                    await workflow.revertForEmptyCommit();

                    throw new ApplyEmptyCommitError("All staged changes were reverted by tasks. Re-stage changes or rerun with --allow-empty.");
                }
            }
        } else if (options.revert === true) {
            renderer.info({ message: "Reverting working tree from backup stash." });
            await workflow.revert();
        }

        await workflow.restoreHidden();

        finalSuccess = runResult.success;

        return runResult;
    } catch (error_) {
        const message = error_ instanceof Error ? error_.message : String(error_);
        const error = error_ instanceof Error ? error_ : new Error(message);

        // A busy lock is a one-line answer; a stack would point at this file and tell the user nothing.
        renderer.error({ error: error_ instanceof RunLockError ? undefined : error, message });

        if (error_ instanceof StagedError) {
            return { failedCommands: runResult.failedCommands, ranTasks: runResult.ranTasks, success: false };
        }

        throw error_;
    } finally {
        if (finalSuccess) {
            // What a successful task left running is the task's own business, as it always was.
            groups.clear();
        } else {
            // Thrown error or any other unsuccessful end: nothing may keep writing while cleanup restores the tree.
            await stopTaskGroups();
        }

        // Only now: a Ctrl+C while a stubborn group is still being killed has to reach the handler above, not the default one.
        removeSignalListeners();

        if (workflowPrepared) {
            try {
                await workflow.cleanup(finalSuccess);
            } catch (error) {
                renderer.error({ error: error as Error, message: "Cleanup failed." });
            }

            if (workflow.cleanupWarning !== undefined) {
                renderer.warn({ message: workflow.cleanupWarning });
            }

            // Only a backup that is still there after cleanup needs pointing out: a failed run keeps it, and so does a successful one that could not prove the tree equals it.
            const hint = workflow.recoveryHint();

            if (hint) {
                renderer.warn({ message: hint });
            }
        } else if (!finalSuccess) {
            // `prepare()` threw: no cleanup runs, but what it had already hidden is put back, and a backup it wrote is still there.
            for (const message of await workflow.rescueAfterFailedPrepare()) {
                renderer.error({ message });
            }

            if (workflow.cleanupWarning !== undefined) {
                renderer.warn({ message: workflow.cleanupWarning });
            }

            const hint = workflow.recoveryHint();

            if (hint) {
                renderer.warn({ message: hint });
            }
        }

        try {
            await renderer.stop();
        } finally {
            runLock?.release();
        }
    }
};

export { ApplyEmptyCommitError, ConfigError } from "./errors";
export type { RunOptions, RunResult, StagedConfig } from "./types";
