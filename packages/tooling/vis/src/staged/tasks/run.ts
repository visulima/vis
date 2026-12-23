import { availableParallelism } from "node:os";

import { TaskError } from "../errors";
import type { CommandDescriptor, PatternDescriptor, Renderer, TaskStatus } from "../types";
import { patternWaits } from "./access";
import { execCommand } from "./exec";
import type { TaskProcessGroups } from "./process-group";

export interface RunTasksOptions {
    readonly concurrent: boolean | number;
    readonly continueOnError: boolean;
    readonly cwd: string;
    /** External cancellation (e.g. SIGINT handler). When fired, cancels like a task failure. */
    readonly externalSignal?: AbortSignal;
    /** Tracks the process group of every spawned task, so the caller can end them all on any exit path. */
    readonly groups?: TaskProcessGroups;
    /** Signal delivered to the process group of in-flight tasks when the run cancels. Defaults to `SIGTERM`. */
    readonly killSignal?: NodeJS.Signals;
    readonly maxArgLength?: number;
    readonly verbose?: boolean;
}

export interface RunTasksResult {
    readonly failedCommands: string[];
    readonly success: boolean;
}

/**
 * Runs pattern tasks with pattern-level concurrency and command-level
 * serial execution. Emits lifecycle events through the renderer.
 *
 * Patterns start in declaration order. One whose commands declare `access` to a
 * file an earlier pattern writes (or, for a writer, reads) waits until that
 * pattern has ended; see {@link patternWaits}. The renderer decides in what order
 * concurrent patterns print; the plain one holds them back to declaration order.
 *
 * When a command fails and `continueOnError` is off, the shared
 * `AbortController` is aborted so any child processes currently running
 * in other workers exit promptly rather than running to completion on
 * a doomed run.
 */
export const runTasks = async (patterns: ReadonlyArray<PatternDescriptor>, renderer: Renderer, options: RunTasksOptions): Promise<RunTasksResult> => {
    const limit = concurrencyLimit(options.concurrent, patterns.length);
    const failedCommands: string[] = [];
    const abortController = new AbortController();
    let cancelled = false;
    let index = 0;
    // Workers that found nothing ready and sleep until a pattern ends or the run cancels.
    let sleepers: (() => void)[] = [];

    const wakeSleepers = (): void => {
        const woken = sleepers;

        sleepers = [];

        for (const wake of woken) {
            wake();
        }
    };

    const cancel = (): void => {
        if (cancelled) {
            return;
        }

        cancelled = true;
        wakeSleepers();

        if (!options.continueOnError) {
            abortController.abort();
        }
    };

    if (options.externalSignal) {
        if (options.externalSignal.aborted) {
            cancel();
        } else {
            options.externalSignal.addEventListener(
                "abort",
                () => {
                    cancel();
                },
                { once: true },
            );
        }
    }

    const emitSkippedCommands = (pattern: PatternDescriptor): void => {
        for (const command of pattern.commands) {
            renderer.commandEnd({
                commandId: command.id,
                durationMs: 0,
                patternId: pattern.id,
                status: "skipped",
            });
        }
    };

    const runOne = async (pattern: PatternDescriptor): Promise<void> => {
        if (cancelled) {
            emitSkippedCommands(pattern);
            renderer.patternEnd({ patternId: pattern.id, status: "skipped" });

            return;
        }

        renderer.patternStart({ patternId: pattern.id });

        let patternStatus: TaskStatus = "success";

        for (const command of pattern.commands) {
            if (cancelled) {
                renderer.commandEnd({
                    commandId: command.id,
                    durationMs: 0,
                    patternId: pattern.id,
                    status: "skipped",
                });
                patternStatus = patternStatus === "success" ? "skipped" : patternStatus;

                continue;
            }

            renderer.commandStart({ commandId: command.id, patternId: pattern.id });

            const outcome = await runCommand(command, options, abortController.signal);
            // A task that failed only because cancellation reached it counts as "skipped", not "failed" —
            // the caller already has the root-cause failure from the task that triggered the cancel, and
            // surfacing cancellation-fallout as extra failedCommands entries is noise.
            const classified: CommandOutcome = outcome.status === "failed" && abortController.signal.aborted ? { ...outcome, status: "skipped" } : outcome;

            renderer.commandEnd({
                commandId: command.id,
                durationMs: classified.durationMs,
                error: classified.error,
                output: classified.output,
                patternId: pattern.id,
                status: classified.status,
            });

            if (classified.status === "failed") {
                failedCommands.push(command.title);
                patternStatus = "failed";
                cancel();

                break;
            }

            if (classified.status === "skipped") {
                patternStatus = patternStatus === "success" ? "skipped" : patternStatus;
                break;
            }
        }

        renderer.patternEnd({ patternId: pattern.id, status: patternStatus });
    };

    const waits = patternWaits(patterns);
    const finished = new Set<number>();
    const pending: number[] = [];

    // A pattern is ready once every earlier pattern it shares a written file with has ended. A cancelled
    // run makes every pattern ready, so the rest are skipped at once instead of waiting for a turn.
    const isReady = (position: number): boolean => cancelled || (waits[position] ?? []).every((earlier) => finished.has(earlier));

    const pickNext = async (): Promise<void> => {
        while (pending.length > 0) {
            const slot = pending.findIndex((position) => isReady(position));

            if (slot === -1) {
                await new Promise<void>((resolve) => {
                    sleepers.push(resolve);
                });

                continue;
            }

            const [position] = pending.splice(slot, 1) as [number];

            try {
                await runOne(patterns[position] as PatternDescriptor);
            } finally {
                finished.add(position);
                wakeSleepers();
            }
        }
    };

    // Prerequisites (the `dependsOn` builds) run one at a time and finish
    // before any worker starts, so no command reads a `dist/` a build is still
    // rewriting. A failure skips the rest through the usual `cancel()` path.
    while (index < patterns.length && patterns[index]?.prerequisite === true) {
        const prerequisite = patterns[index] as PatternDescriptor;

        index += 1;
        await runOne(prerequisite);
    }

    const workers: Promise<void>[] = [];

    for (let position = index; position < patterns.length; position += 1) {
        pending.push(position);
    }

    const workerCount = Math.min(limit, pending.length);

    for (let i = 0; i < workerCount; i += 1) {
        workers.push(pickNext());
    }

    await Promise.all(workers);

    // External cancellation (SIGINT / SIGTERM) counts as an overall failure
    // even when no individual task raised a real error — the run was aborted
    // by the user and the exit status should reflect that.
    const externallyCancelled = options.externalSignal?.aborted === true;

    return { failedCommands, success: failedCommands.length === 0 && !externallyCancelled };
};

interface CommandOutcome {
    readonly durationMs: number;
    readonly error?: Error;
    readonly output?: string;
    readonly status: TaskStatus;
}

const runCommand = async (command: CommandDescriptor, options: RunTasksOptions, signal: AbortSignal): Promise<CommandOutcome> => {
    const started = Date.now();

    try {
        if (command.source === "custom" && command.run) {
            await command.run([...command.files]);

            return { durationMs: Date.now() - started, status: "success" };
        }

        if (command.command) {
            const result = await execCommand(command.command, command.files, {
                cwd: command.cwd ?? options.cwd,
                groups: options.groups,
                killSignal: options.killSignal,
                maxArgLength: options.maxArgLength,
                signal,
                verbatim: command.verbatim === true,
            });

            return { durationMs: result.durationMs, output: options.verbose ? result.output : undefined, status: "success" };
        }

        return {
            durationMs: Date.now() - started,
            error: new TaskError(command.title, `Command has no invocation target.`),
            status: "failed",
        };
    } catch (error_) {
        const error = error_ instanceof Error ? error_ : new Error(String(error_));

        return {
            durationMs: Date.now() - started,
            error,
            output: error instanceof TaskError ? error.message : undefined,
            status: "failed",
        };
    }
};

const concurrencyLimit = (concurrent: boolean | number, patternCount: number): number => {
    if (concurrent === false) {
        return 1;
    }

    if (concurrent === true) {
        // Cap at available CPU parallelism to avoid spawning hundreds of concurrent child processes on pattern-heavy configs.
        const reasonable = Math.max(1, typeof availableParallelism === "function" ? availableParallelism() : 4);

        return Math.min(Math.max(1, patternCount), reasonable);
    }

    const value = Math.floor(concurrent);

    return value > 0 ? value : 1;
};
