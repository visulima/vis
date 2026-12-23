import { describe, expect, it } from "vitest";

import { validateConfig } from "../../src/staged/config";
import { createOrderedRenderer } from "../../src/staged/renderer/ordered";
import { patternWaits } from "../../src/staged/tasks/access";
import { buildTaskGraph } from "../../src/staged/tasks/build";
import { runTasks } from "../../src/staged/tasks/run";
import type { CommandAccess, CommandDescriptor, PatternDescriptor, Renderer } from "../../src/staged/types";

const cwd = process.cwd();

const wait = (ms: number): Promise<void> =>
    new Promise((resolve) => {
        setTimeout(resolve, ms);
    });

interface Spec {
    readonly access?: CommandAccess;
    readonly files?: string[];
    readonly id: string;
    readonly run?: () => unknown;
}

const pattern = ({ access, files = ["a.ts"], id, run = () => {} }: Spec): PatternDescriptor => {
    const command: CommandDescriptor = { files, id: `${id}-cmd`, run, source: "custom", title: id, ...(access ? { access: { files, mode: access } } : {}) };

    return { commands: [command], files, id, pattern: id, title: id };
};

const waitsOf = (...specs: Spec[]): ReadonlyArray<ReadonlyArray<number>> => patternWaits(specs.map((spec) => pattern(spec)));

describe("staged access classes — what waits for what", () => {
    it("makes a writer wait for an earlier writer of the same file", () => {
        expect.assertions(1);

        expect(waitsOf({ access: "write", id: "a" }, { access: "write", id: "b" })).toStrictEqual([[], [0]]);
    });

    it("makes a reader wait for an earlier writer, and a writer for an earlier reader", () => {
        expect.assertions(2);

        expect(waitsOf({ access: "write", id: "a" }, { access: "read", id: "b" })).toStrictEqual([[], [0]]);
        expect(waitsOf({ access: "read", id: "a" }, { access: "write", id: "b" })).toStrictEqual([[], [0]]);
    });

    it("never makes an earlier pattern wait for a later one", () => {
        expect.assertions(1);

        const waits = waitsOf({ access: "read", id: "a" }, { access: "write", id: "b" }, { access: "write", id: "c" });

        expect(waits.every((earlier, position) => earlier.every((index) => index < position))).toBe(true);
    });

    it("lets readers of one file run together", () => {
        expect.assertions(1);

        expect(waitsOf({ access: "read", id: "a" }, { access: "read", id: "b" })).toStrictEqual([[], []]);
    });

    it("keeps an unclassified command out of every wait, on both sides", () => {
        expect.assertions(1);

        expect(waitsOf({ access: "write", id: "a" }, { id: "b" }, { access: "write", id: "c" }, { id: "d" })).toStrictEqual([[], [], [0], []]);
    });

    it("only orders patterns that share a file", () => {
        expect.assertions(1);

        expect(waitsOf({ access: "write", files: ["a.ts"], id: "a" }, { access: "write", files: ["b.ts"], id: "b" })).toStrictEqual([[], []]);
    });

    it("counts a pattern that both reads and writes as a writer", () => {
        expect.assertions(1);

        const mixed: PatternDescriptor = {
            commands: [
                { access: { files: ["a.ts"], mode: "read" }, files: ["a.ts"], id: "m1", source: "custom", title: "m1" },
                { access: { files: ["a.ts"], mode: "write" }, files: ["a.ts"], id: "m2", source: "custom", title: "m2" },
            ],
            files: ["a.ts"],
            id: "mixed",
            pattern: "mixed",
            title: "mixed",
        };

        expect(patternWaits([pattern({ access: "read", id: "r" }), mixed, pattern({ access: "read", id: "s" })])).toStrictEqual([[], [0], [1]]);
    });
});

describe("staged access classes — task graph", () => {
    const files = ["/repo/packages/a/x.ts", "/repo/packages/b/y.ts"];
    const workspacePackages = ["/repo/packages/a", "/repo/packages/b"];

    it("carries the declared access with absolute files, whatever the view", async () => {
        expect.assertions(2);

        const patterns = await buildTaskGraph({
            config: { "*.ts": { access: "write", command: "prettier --write" }, "x.ts": "tsc" },
            cwd: "/repo",
            files,
            relative: true,
        });

        expect(patterns[0]?.commands[0]?.access).toStrictEqual({ files: ["/repo/packages/a/x.ts", "/repo/packages/b/y.ts"], mode: "write" });
        expect(patterns[1]?.commands[0]?.access).toBeUndefined();
    });

    it("gives each perPackage command the files of its own package", async () => {
        expect.assertions(1);

        const [first] = await buildTaskGraph({
            config: { "*.ts": { access: "read", command: "eslint", perPackage: true } },
            cwd: "/repo",
            files,
            workspacePackages,
        });

        expect(first?.commands.map((command) => command.access?.files)).toStrictEqual([["/repo/packages/a/x.ts"], ["/repo/packages/b/y.ts"]]);
    });

    it("reads the access of a command task a task function returns", async () => {
        expect.assertions(1);

        const [first] = await buildTaskGraph({ config: { "*.ts": () => [{ access: "write", command: "fix" }] }, cwd: "/repo", files });

        expect(first?.commands[0]?.access?.mode).toBe("write");
    });

    it.each([["rw"], ["WRITE"], [true]])("rejects the access %j", async (access) => {
        expect.assertions(2);

        const config = { "*.ts": { access, command: "prettier" } } as never;

        expect(() => validateConfig(config)).toThrow(/access/u);
        await expect(buildTaskGraph({ config, cwd: "/repo", files })).rejects.toThrow(/access/u);
    });

    it("accepts read and write", () => {
        expect.assertions(1);

        expect(() => validateConfig({ "*.ts": [{ access: "read", command: "a" }, { access: "write", command: "b" }] })).not.toThrow();
    });
});

describe("staged access classes — run order", () => {
    const events = (): { log: string[]; renderer: Renderer } => {
        const log: string[] = [];
        const noop = (): void => {};

        return {
            log,
            renderer: {
                commandEnd: ({ commandId, status }) => {
                    log.push(`end ${commandId} ${status}`);
                },
                commandStart: noop,
                error: noop,
                info: noop,
                patternEnd: noop,
                patternStart: noop,
                start: noop,
                stop: noop,
                warn: noop,
            },
        };
    };

    const traced = (log: string[], id: string, delay: number, fail = false): (() => Promise<void>) => async () => {
        log.push(`begin ${id}`);
        await wait(delay);
        log.push(`finish ${id}`);

        if (fail) {
            throw new Error(`${id} failed`);
        }
    };

    it("runs two writers of one file in declaration order, though the second would finish first", async () => {
        expect.assertions(1);

        const { renderer } = events();
        const trace: string[] = [];

        await runTasks(
            [pattern({ access: "write", id: "slow", run: traced(trace, "slow", 60) }), pattern({ access: "write", id: "fast", run: traced(trace, "fast", 0) })],
            renderer,
            { concurrent: true, continueOnError: false, cwd },
        );

        expect(trace).toStrictEqual(["begin slow", "finish slow", "begin fast", "finish fast"]);
    });

    it("runs writers of different files side by side", async () => {
        expect.assertions(1);

        const { renderer } = events();
        const trace: string[] = [];

        await runTasks(
            [
                pattern({ access: "write", files: ["a.ts"], id: "a", run: traced(trace, "a", 40) }),
                pattern({ access: "write", files: ["b.ts"], id: "b", run: traced(trace, "b", 0) }),
            ],
            renderer,
            { concurrent: true, continueOnError: false, cwd },
        );

        expect(trace).toStrictEqual(["begin a", "begin b", "finish b", "finish a"]);
    });

    it("makes a reader wait for the writer declared before it, and leaves an unclassified pattern alone", async () => {
        expect.assertions(1);

        const { renderer } = events();
        const trace: string[] = [];

        await runTasks(
            [
                pattern({ access: "write", id: "format", run: traced(trace, "format", 50) }),
                pattern({ access: "read", id: "typecheck", run: traced(trace, "typecheck", 0) }),
                pattern({ id: "other", run: traced(trace, "other", 0) }),
            ],
            renderer,
            { concurrent: true, continueOnError: false, cwd },
        );

        expect(trace).toStrictEqual(["begin format", "begin other", "finish other", "finish format", "begin typecheck", "finish typecheck"]);
    });

    it("keeps a waiting pattern from claiming a worker slot that a ready one could use", async () => {
        expect.assertions(1);

        const { renderer } = events();
        const trace: string[] = [];

        // Two workers: `second` waits for `first`, so `third` (no shared file) takes the free worker at once.
        await runTasks(
            [
                pattern({ access: "write", id: "first", run: traced(trace, "first", 50) }),
                pattern({ access: "write", id: "second", run: traced(trace, "second", 0) }),
                pattern({ access: "write", files: ["b.ts"], id: "third", run: traced(trace, "third", 0) }),
            ],
            renderer,
            { concurrent: 2, continueOnError: false, cwd },
        );

        expect(trace).toStrictEqual(["begin first", "begin third", "finish third", "finish first", "begin second", "finish second"]);
    });

    it("skips the patterns still waiting when the writer they wait for fails, and prints in declaration order", async () => {
        expect.assertions(3);

        const { log, renderer } = events();
        const sink = createOrderedRenderer(renderer);
        const patterns = [
            pattern({ access: "write", id: "fix", run: traced([], "fix", 10, true) }),
            pattern({ access: "write", id: "format", run: () => log.push("format ran") }),
            pattern({ access: "read", id: "lint", run: () => log.push("lint ran") }),
        ];

        sink.start({ patterns });

        const result = await runTasks(patterns, sink, { concurrent: true, continueOnError: false, cwd });

        await sink.stop();

        expect(result.failedCommands).toStrictEqual(["fix"]);
        expect(log).toStrictEqual(["end fix-cmd failed", "end format-cmd skipped", "end lint-cmd skipped"]);
        expect(log.some((line) => line.endsWith("ran"))).toBe(false);
    });

    it("lets a cancel reach patterns that are waiting, even from an external signal", async () => {
        expect.assertions(2);

        const { log, renderer } = events();
        const controller = new AbortController();
        const trace: string[] = [];
        const running = runTasks(
            [pattern({ access: "write", id: "a", run: traced(trace, "a", 40) }), pattern({ access: "write", id: "b", run: traced(trace, "b", 0) })],
            renderer,
            { concurrent: true, continueOnError: false, cwd, externalSignal: controller.signal },
        );

        await wait(10);
        controller.abort();

        const result = await running;

        expect(result.success).toBe(false);
        expect(log).toContain("end b-cmd skipped");
    });
});
