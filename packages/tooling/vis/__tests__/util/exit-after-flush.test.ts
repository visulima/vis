import { Writable } from "node:stream";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { flushCiOutput } from "../../src/tui/ci-output-writer";
import { drainStream, EXIT_FLUSH_TIMEOUT_MS, exitAfterFlush, flushOutput } from "../../src/util/exit-after-flush";

vi.mock(import("../../src/tui/ci-output-writer"), () => {
    return { flushCiOutput: vi.fn(() => Promise.resolve()) };
});

/** A stream whose underlying sink takes a chunk only when the test says so, like a pipe whose reader is slow. */
const createSink = (): { release: () => void; stream: Writable; written: string[] } => {
    const pending: (() => void)[] = [];
    const written: string[] = [];
    let open = false;
    const stream = new Writable({
        write(chunk: Buffer, _encoding, callback) {
            written.push(chunk.toString());

            if (open) {
                callback();
            } else {
                pending.push(callback);
            }
        },
    });

    return {
        // Opens the sink for good: the writes held so far and every later one complete.
        release: () => {
            open = true;

            for (const callback of pending.splice(0)) {
                callback();
            }
        },
        stream,
        written,
    };
};

describe(drainStream, () => {
    afterEach(() => {
        vi.useRealTimers();
    });

    it("should resolve without writing when nothing is pending", async () => {
        expect.assertions(2);

        const { stream, written } = createSink();

        await drainStream(stream, 1000);

        expect(written).toStrictEqual([]);
        expect(stream.writableLength).toBe(0);
    });

    it("should resolve without writing when the stream is already destroyed", async () => {
        expect.assertions(1);

        const { stream } = createSink();

        stream.destroy();

        await expect(drainStream(stream, 1000)).resolves.toBeUndefined();
    });

    it("should wait for a pending write to finish", async () => {
        expect.assertions(3);

        const { release, stream } = createSink();
        let done = false;

        stream.write("a".repeat(1024));

        const drained = drainStream(stream, 60_000).then(() => {
            done = true;

            return undefined;
        });

        await new Promise((resolve) => {
            setImmediate(resolve);
        });

        expect(done).toBe(false);

        release();
        await drained;

        expect(done).toBe(true);
        expect(stream.writableLength).toBe(0);
    });

    it("should resolve instead of throwing when the pipe closes under a pending write", async () => {
        expect.assertions(2);

        const stream = new Writable({
            write(_chunk, _encoding, callback) {
                setImmediate(() => {
                    callback(Object.assign(new Error("write EPIPE"), { code: "EPIPE" }));
                });
            },
        });

        stream.write("lost");

        await expect(drainStream(stream, 60_000)).resolves.toBeUndefined();

        // The `error` event follows the write callback; it must find a listener, and the listener must be gone afterwards.
        await new Promise((resolve) => {
            setImmediate(resolve);
        });
        await new Promise((resolve) => {
            setImmediate(resolve);
        });

        expect(stream.listenerCount("error")).toBe(0);
    });

    it("should give up after the timeout when the reader never takes the data", async () => {
        expect.assertions(2);

        vi.useFakeTimers();

        const { stream } = createSink();

        stream.write("stalled");

        let done = false;
        const drained = drainStream(stream, 10_000).then(() => {
            done = true;

            return undefined;
        });

        await vi.advanceTimersByTimeAsync(9999);

        expect(done).toBe(false);

        await vi.advanceTimersByTimeAsync(1);
        await drained;

        expect(done).toBe(true);
    });
});

describe(flushOutput, () => {
    beforeEach(() => {
        vi.mocked(flushCiOutput).mockReset();
        vi.mocked(flushCiOutput).mockResolvedValue();
    });

    afterEach(() => {
        vi.useRealTimers();
    });

    it("should drain the CI writer, then every stream", async () => {
        expect.assertions(2);

        const out = createSink();
        const err = createSink();

        out.stream.write("out");
        err.stream.write("err");

        let done = false;
        const flushed = flushOutput(60_000, [out.stream, err.stream]).then(() => {
            done = true;

            return undefined;
        });

        await new Promise((resolve) => {
            setImmediate(resolve);
        });

        expect(done).toBe(false);

        out.release();
        err.release();
        await flushed;

        expect(done).toBe(true);
    });

    it("should not wait past the timeout for a CI writer that never settles", async () => {
        expect.assertions(1);

        vi.useFakeTimers();
        vi.mocked(flushCiOutput).mockReturnValue(new Promise(() => {}));

        const flushed = flushOutput(10_000, []);

        await vi.advanceTimersByTimeAsync(10_000);

        await expect(flushed).resolves.toBeUndefined();
    });

    it("should bound the wait for a stalled stream by the same timeout", async () => {
        expect.assertions(1);

        vi.useFakeTimers();

        const { stream } = createSink();

        stream.write("stalled");

        const flushed = flushOutput(10_000, [stream]);

        await vi.advanceTimersByTimeAsync(10_000);

        await expect(flushed).resolves.toBeUndefined();
    });
});

describe(exitAfterFlush, () => {
    const originalExitCode = process.exitCode;

    afterEach(() => {
        process.exitCode = originalExitCode;
        vi.restoreAllMocks();
    });

    it("should exit with the code only after the CI writer has flushed", async () => {
        expect.assertions(4);

        const order: string[] = [];
        let finishFlush = (): void => {};

        vi.mocked(flushCiOutput).mockImplementation(
            () =>
                new Promise<void>((resolve) => {
                    finishFlush = () => {
                        order.push("flushed");
                        resolve();
                    };
                }),
        );
        vi.spyOn(process, "exit").mockImplementation(((code?: number) => {
            order.push(`exit ${String(code)}`);

            return undefined as never;
        }) as typeof process.exit);

        const exiting = exitAfterFlush(3);

        await new Promise((resolve) => {
            setImmediate(resolve);
        });

        expect(order).toStrictEqual([]);
        expect(process.exitCode).toBe(3);

        finishFlush();
        await exiting;

        expect(order).toStrictEqual(["flushed", "exit 3"]);
        expect(EXIT_FLUSH_TIMEOUT_MS).toBe(10_000);
    });

    it("should keep the exit code a command already recorded when called without one", async () => {
        expect.assertions(2);

        vi.mocked(flushCiOutput).mockResolvedValue();

        const exit = vi.spyOn(process, "exit").mockImplementation(() => undefined as never);

        process.exitCode = 2;

        await exitAfterFlush(undefined);

        expect(process.exitCode).toBe(2);
        expect(exit).toHaveBeenCalledWith(undefined);
    });
});
