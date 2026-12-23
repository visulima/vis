import { stripVTControlCharacters } from "node:util";

import { describe, expect, it, vi } from "vitest";

import { createOrderedRenderer } from "../../src/staged/renderer/ordered";
import { runTasks } from "../../src/staged/tasks/run";
import type { CommandDescriptor, PatternDescriptor, Renderer, TaskStatus } from "../../src/staged/types";

const isWindows = process.platform === "win32";
const cwd = process.cwd();

/** Every event that reached the wrapped renderer, as one line each, in the order it arrived. */
const recorder = (): { events: string[]; renderer: Renderer } => {
    const events: string[] = [];
    const noop = (): void => {};

    return {
        events,
        renderer: {
            commandEnd: ({ commandId, status }) => {
                events.push(`end ${commandId} ${status}`);
            },
            commandStart: ({ commandId }) => {
                events.push(`start ${commandId}`);
            },
            error: noop,
            info: noop,
            patternEnd: ({ patternId, status }) => {
                events.push(`done ${patternId} ${status}`);
            },
            patternStart: ({ patternId }) => {
                events.push(`open ${patternId}`);
            },
            start: noop,
            stop: noop,
            warn: noop,
        },
    };
};

const wait = (ms: number): Promise<void> =>
    new Promise((resolve) => {
        setTimeout(resolve, ms);
    });

const custom = (id: string, run: () => unknown): CommandDescriptor => {
    return { files: [], id: `${id}-cmd`, run, source: "custom", title: id };
};

const pattern = (id: string, commands: CommandDescriptor[]): PatternDescriptor => {
    return { commands, files: [], id, pattern: id, title: id };
};

const timed = (id: string, delay: () => number): PatternDescriptor =>
    pattern(id, [
        custom(id, async () => {
            await wait(delay());
        }),
    ]);

const declared = (ids: string[], status: TaskStatus = "success"): string[] =>
    ids.flatMap((id) => [`open ${id}`, `start ${id}-cmd`, `end ${id}-cmd ${status}`, `done ${id} ${status}`]);

const run = async (patterns: PatternDescriptor[], concurrent: boolean | number, continueOnError = false): Promise<string[]> => {
    const { events, renderer } = recorder();
    const sink = createOrderedRenderer(renderer);

    sink.start({ patterns });
    await runTasks(patterns, sink, { concurrent, continueOnError, cwd });
    await sink.stop();

    return events;
};

describe("staged ordered output", () => {
    it("prints one order across many runs of the same multi-pattern config", async () => {
        expect.assertions(1);

        const orders = new Set<string>();

        for (let attempt = 0; attempt < 25; attempt += 1) {
            // A different finish time for every pattern on every attempt: left to themselves the patterns end in another order each time.
            const events = await run(["a", "b", "c", "d", "e"].map((id, position) => timed(id, () => ((attempt * 7 + position * 5) % 11) * 2)), true);

            orders.add(events.join("\n"));
        }

        expect([...orders]).toStrictEqual([declared(["a", "b", "c", "d", "e"]).join("\n")]);
    });

    it("matches the serial run line for line", async () => {
        expect.assertions(1);

        const ids = ["a", "b", "c"];
        const make = (): PatternDescriptor[] => ids.map((id, position) => timed(id, () => (ids.length - position) * 8));

        await expect(run(make(), true)).resolves.toStrictEqual(await run(make(), false));
    });

    it("holds a fast pattern behind a slow one declared before it, and streams the slow one live", async () => {
        expect.assertions(3);

        const { events, renderer } = recorder();
        const sink = createOrderedRenderer(renderer);
        const finished: string[] = [];
        const patterns = [
            pattern("slow", [
                custom("slow", async () => {
                    await wait(80);
                    finished.push("slow");
                }),
            ]),
            pattern("fast", [
                custom("fast", () => {
                    finished.push("fast");
                }),
            ]),
        ];

        sink.start({ patterns });

        const running = runTasks(patterns, sink, { concurrent: true, continueOnError: false, cwd });

        await wait(30);

        // The head is printed as it happens; the fast pattern has run but printed nothing yet.
        expect(events).toStrictEqual(["open slow", "start slow-cmd"]);

        await running;
        await sink.stop();

        expect(finished).toStrictEqual(["fast", "slow"]);
        expect(events).toStrictEqual(declared(["slow", "fast"]));
    });

    it("shows a pattern the run never finished when it stops", async () => {
        expect.assertions(1);

        const { events, renderer } = recorder();
        const sink = createOrderedRenderer(renderer);
        const patterns = [pattern("a", []), pattern("b", [])];

        sink.start({ patterns });
        sink.patternStart({ patternId: "b" });
        sink.patternStart({ patternId: "a" });
        await sink.stop();

        expect(events).toStrictEqual(["open a", "open b"]);
    });

    it.skipIf(isWindows)("cancels the other workers at once when a task fails, and still prints in declaration order", async () => {
        expect.assertions(4);

        const node = JSON.stringify(process.execPath);
        const command = (id: string, source: string): CommandDescriptor => {
            return { command: `${node} -e ${JSON.stringify(source)}`, files: [], id: `${id}-cmd`, source: "string", title: id, verbatim: true };
        };
        const patterns = [
            pattern("slow", [command("slow", "setTimeout(() => {}, 30000)")]),
            pattern("broken", [command("broken", "process.exit(3)")]),
            pattern("later", [command("later", "setTimeout(() => {}, 30000)")]),
        ];
        const { events, renderer } = recorder();
        const sink = createOrderedRenderer(renderer);
        const started = Date.now();

        sink.start({ patterns });

        const result = await runTasks(patterns, sink, { concurrent: true, continueOnError: false, cwd });

        await sink.stop();

        // The slow task, ahead of the failure in the output, was ended by the cancel rather than waited for.
        expect(Date.now() - started).toBeLessThan(20_000);
        expect(result.failedCommands).toStrictEqual(["broken"]);
        expect(events).toStrictEqual([
            "open slow",
            "start slow-cmd",
            "end slow-cmd skipped",
            "done slow skipped",
            "open broken",
            "start broken-cmd",
            "end broken-cmd failed",
            "done broken failed",
            "open later",
            "start later-cmd",
            "end later-cmd skipped",
            "done later skipped",
        ]);

        // And the order is the one a serial run prints for the same outcome.
        expect(events.filter((event) => event.startsWith("done"))).toStrictEqual(["done slow skipped", "done broken failed", "done later skipped"]);
    });
});

describe("staged ordered output — the renderer a run gets", () => {
    it("orders the lines the plain renderer writes", async () => {
        expect.assertions(1);

        const { pickRenderer } = await import("../../src/staged/renderer");
        const written: string[] = [];
        const spy = vi.spyOn(process.stderr, "write").mockImplementation((chunk) => {
            written.push(String(chunk));

            return true;
        });
        const patterns = [pattern("first", []), pattern("second", [])];

        try {
            const renderer = await pickRenderer({ quiet: false });

            renderer.start({ patterns });
            renderer.patternStart({ patternId: "second" });
            renderer.patternEnd({ patternId: "second", status: "success" });
            renderer.patternStart({ patternId: "first" });
            renderer.patternEnd({ patternId: "first", status: "success" });
            await renderer.stop();
        } finally {
            spy.mockRestore();
        }

        // Titles are only known to the plain renderer after `start`, which names them by pattern id here.
        expect(written.filter((line) => /first|second/u.test(line)).map((line) => stripVTControlCharacters(line).trim())).toStrictEqual([
            "> first",
            "✓ first",
            "> second",
            "✓ second",
        ]);
    });
});
