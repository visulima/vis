import { flushCiOutput } from "../tui/ci-output-writer";

/**
 * The stream surface {@link exitAfterFlush} needs. `process.stdout` and `process.stderr`
 * satisfy it structurally, and tests pass small fakes.
 */
export interface FlushableStream {
    destroyed?: boolean;
    off: (event: "error", listener: () => void) => unknown;
    on: (event: "error", listener: () => void) => unknown;
    /** Bytes handed to the stream that the descriptor has not taken yet. */
    writableLength?: number;
    /** An empty write: its callback runs once every earlier write has finished (or failed). */
    write: (chunk: string, callback: () => void) => unknown;
}

/**
 * How long the process waits for a reader to take what is already written before it exits
 * anyway. A pipe whose reader stopped reading must not hold the process forever; the CI output
 * writer's own stall handling (warn after 10 s, reroute after 30 s) covers the log while a run
 * is going, so this only has to bound the last wait.
 */
export const EXIT_FLUSH_TIMEOUT_MS = 10_000;

/**
 * Resolve once everything written to `stream` has left the process, the stream is gone, or
 * `timeoutMs` has passed. Never rejects: a pipe that closed under a pending write (`EPIPE`)
 * ends the wait instead of raising an `error` event nobody listens to.
 */
export const drainStream = (stream: FlushableStream, timeoutMs: number): Promise<void> =>
    new Promise<void>((resolve) => {
        if (stream.destroyed || !stream.writableLength) {
            resolve();

            return;
        }

        const finish = (): void => {
            clearTimeout(timer);
            resolve();
            // A failed write runs its callback before the stream emits `error` (on the next tick), so the
            // listener has to outlive the callback or the `EPIPE` it is here to absorb becomes an uncaught error.
            setImmediate(() => {
                stream.off("error", finish);
            });
        };
        const timer = setTimeout(finish, timeoutMs);

        stream.on("error", finish);
        stream.write("", finish);
    });

/**
 * Wait for the output the process has written to reach its readers: the CI output writer's
 * queue first, then the pending writes of `stdout` and `stderr`. Bounded by `timeoutMs` as a
 * whole.
 */
export const flushOutput = async (
    timeoutMs: number = EXIT_FLUSH_TIMEOUT_MS,
    streams: ReadonlyArray<FlushableStream> = [process.stdout, process.stderr],
): Promise<void> => {
    let timer: ReturnType<typeof setTimeout> | undefined;

    const deadline = new Promise<void>((resolve) => {
        timer = setTimeout(resolve, timeoutMs);
    });

    try {
        await Promise.race([
            deadline,
            flushCiOutput().then(() => Promise.all(streams.map((stream) => drainStream(stream, timeoutMs)))),
        ]);
    } finally {
        clearTimeout(timer);
    }
};

/**
 * End the process with `code` once what it wrote has been handed to its readers.
 *
 * `process.exit()` discards writes that a pipe has not taken yet: stdout and stderr are
 * asynchronous when they are pipes, so a command that printed a lot (a 300 KB task output)
 * and then exits loses the end of its own output, the final status lines. The CLI entry
 * points (`runAndExit`, `visx --version`) and `vis ci ignore` end through here. The sites
 * that still call `process.exit` write a line or two at most (usage errors, the shim's
 * refusal, `__emit-config`), or must stop at once (the interrupt handler of the dynamic UI).
 *
 * The exit itself stays explicit because interactive commands can leave handles that keep
 * the event loop alive.
 */
export const exitAfterFlush = async (code: Parameters<typeof process.exit>[0]): Promise<never> => {
    if (code !== undefined && code !== null) {
        process.exitCode = code;
    }

    await flushOutput();

    // eslint-disable-next-line unicorn/no-process-exit -- the explicit exit is the reliable termination path (TUI commands can keep the loop alive); the output is flushed above
    return process.exit(code);
};
