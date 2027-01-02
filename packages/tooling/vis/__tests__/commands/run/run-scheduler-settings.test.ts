import { mkdirSync, readFileSync, writeFileSync } from "node:fs";

import { join } from "@visulima/path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import runExecute from "../../../src/commands/run/handler";
import { cleanupTemporaryDirectory, createTemporaryDirectory } from "../../test-helpers";

const logger = {
    debug: () => undefined,
    error: () => undefined,
    info: () => undefined,
    warn: () => undefined,
};

const PROJECTS = ["a", "b", "c"];

/**
 * Appends a start line, waits, then appends an end line. Each line is one small append, so the order of the lines in the
 * log is the order in which the tasks really began and finished, whatever the machine's load is.
 */
const PROBE = String.raw`
import { appendFileSync } from "node:fs";

const [log, id] = process.argv.slice(2);

appendFileSync(log, "start " + id + "\n");
await new Promise((resolve) => setTimeout(resolve, 600));
appendFileSync(log, "end " + id + "\n");
`;

/** The most tasks that were running at the same moment, read from the start and end lines of the probe (of `ids` when given). */
const maxOverlap = (logFile: string, ids?: string[]): number => {
    let running = 0;
    let peak = 0;

    for (const line of readFileSync(logFile, "utf8").split("\n").filter(Boolean)) {
        if (ids !== undefined && !ids.includes(line.split(" ")[1] as string)) {
            continue;
        }

        running += line.startsWith("start ") ? 1 : -1;
        peak = Math.max(peak, running);
    }

    return peak;
};

/** How many tasks started: a run that stopped early must not pass for one that was held back. */
const startCount = (logFile: string): number => readFileSync(logFile, "utf8").split("\n").filter((line) => line.startsWith("start ")).length;

describe("vis run: scheduler settings of a requested target", () => {
    let workspaceRoot: string;
    let logFile: string;

    /** Three projects whose `build` runs the probe, each with `setting` on the target, and a `test` that runs after its `build`. */
    const seed = (setting: Record<string, unknown>): void => {
        writeFileSync(join(workspaceRoot, "pnpm-workspace.yaml"), "packages:\n  - 'packages/*'\n");
        writeFileSync(join(workspaceRoot, "package.json"), JSON.stringify({ name: "root" }));
        writeFileSync(join(workspaceRoot, "probe.mjs"), PROBE);

        const probe = (id: string): string => `node "${join(workspaceRoot, "probe.mjs")}" "${logFile}" ${id}`;

        for (const id of PROJECTS) {
            const directory = join(workspaceRoot, "packages", id);

            mkdirSync(directory, { recursive: true });
            writeFileSync(join(directory, "package.json"), JSON.stringify({ name: id }));
            writeFileSync(
                join(directory, "project.json"),
                JSON.stringify({
                    targets: {
                        build: { cache: false, command: probe(id), outputs: [], ...setting },
                        test: { cache: false, command: probe(`t${id}`), dependsOn: ["build"], outputs: [] },
                    },
                }),
            );
        }
    };

    const run = async (visConfig?: Record<string, unknown>, cache = false, target = "build"): Promise<void> => {
        await runExecute({
            argument: [target],
            logger,
            options: { cache, parallel: 3, skipToolchain: true },
            runtime: {} as never,
            visConfig,
            workspaceRoot,
        } as never);
    };

    beforeEach(() => {
        workspaceRoot = createTemporaryDirectory("vis-run-scheduler-settings-");
        logFile = join(workspaceRoot, "probe.log");
    });

    afterEach(() => {
        cleanupTemporaryDirectory(workspaceRoot);
    });

    it("runs the three tasks side by side when the target sets nothing (the probe sees overlap)", async () => {
        expect.assertions(2);

        seed({});
        await run();

        // At least two: how many of the three overlap depends on how quickly the machine starts the processes.
        expect(maxOverlap(logFile)).toBeGreaterThan(1);
        expect(startCount(logFile)).toBe(3);
    });

    it("holds a requested target to its maxConcurrent", async () => {
        expect.assertions(2);

        seed({ maxConcurrent: 1 });
        await run();

        expect(maxOverlap(logFile)).toBe(1);
        expect(startCount(logFile)).toBe(3);
    });

    it("counts the concurrencyWeight of a requested target against the parallel limit", async () => {
        expect.assertions(2);

        // Weight 2 of 3 slots: a second task would need 4.
        seed({ concurrencyWeight: 2 });
        await run();

        expect(maxOverlap(logFile)).toBe(1);
        expect(startCount(logFile)).toBe(3);
    });

    it("holds a requested target to the cap of its concurrencyGroup", async () => {
        expect.assertions(2);

        seed({ concurrencyGroup: "db" });
        await run({ taskRunner: { concurrencyGroups: { db: 1 } } });

        expect(maxOverlap(logFile)).toBe(1);
        expect(startCount(logFile)).toBe(3);
    });

    it("changes no cache key: a dependent of a requested target hits the entry an earlier run stored", async () => {
        expect.assertions(3);

        const summaryOf = (): { cacheStatus: string; hash: string | undefined; taskId: string }[] =>
            (JSON.parse(readFileSync(join(workspaceRoot, ".vis", "last-summary.json"), "utf8")) as { tasks: { cacheStatus: string; hash: string | undefined; taskId: string }[] }).tasks.toSorted(
                (a, b) => a.taskId.localeCompare(b.taskId),
            );

        seed({ cache: true });

        // `d` depends on `a`, so its key folds the key of `a:build`: anything that takes `a:build` out of the graph or
        // skips it changes the key of `d:build`.
        const dependent = join(workspaceRoot, "packages", "d");

        mkdirSync(dependent, { recursive: true });
        writeFileSync(join(dependent, "package.json"), JSON.stringify({ dependencies: { a: "workspace:*" }, name: "d" }));
        writeFileSync(
            join(dependent, "project.json"),
            JSON.stringify({ targets: { build: { cache: true, command: `node "${join(workspaceRoot, "probe.mjs")}" "${logFile}" d`, dependsOn: ["^build"], outputs: [] } } }),
        );

        await run(undefined, true);

        const before = summaryOf();

        // Settings from the `tasks` default, not from `project.json`: that file is an input of the task, so rewriting
        // it would change the key. `always`, `when` and `pty` are dropped for a requested task on purpose (see
        // `NOT_CARRIED_YET`): carried, the first two would take `a:build` out of the graph or skip it.
        await run(
            {
                tasks: {
                    build: {
                        always: true,
                        cacheOnWarning: false,
                        cacheRestore: { preserveMtime: false },
                        concurrencyGroup: "db",
                        concurrencyWeight: 2,
                        maxConcurrent: 1,
                        pty: false,
                        warningPattern: "warning:",
                        when: { env: "VIS_SCHEDULER_SETTINGS_TEST_FLAG" },
                    },
                },
            },
            true,
        );

        const after = summaryOf();

        // A hit on the entry the first run stored is the strongest proof that the key is the same.
        expect(before.map((task) => task.cacheStatus)).toStrictEqual(["MISS", "MISS", "MISS", "MISS"]);
        expect(after.map((task) => task.cacheStatus)).toStrictEqual(["HIT", "HIT", "HIT", "HIT"]);
        expect(after.map((task) => task.hash)).toStrictEqual(before.map((task) => task.hash));
    });

    describe.each([
        ["a requested target", "build", 3],
        ["a dependency", "test", 6],
    ])("the values of the settings on %s", (_name, target, started) => {
        /** The settings come from the `tasks` default, so a value JSON cannot carry (NaN) can be tried too. */
        const runWith = async (setting: Record<string, unknown>, taskRunner?: Record<string, unknown>): Promise<void> => {
            seed({});
            await run({ ...(taskRunner === undefined ? {} : { taskRunner }), tasks: { build: setting } }, false, target);
        };

        const builds = PROJECTS;

        // What the scheduler makes of each value: a run that finishes, with every task started, and the most `build`
        // tasks together. Fractions are rounded down, and a weight above the slots runs the task alone.
        it.each([
            ["maxConcurrent 1.5 (rounded down to 1)", { maxConcurrent: 1.5 }, undefined],
            ["a concurrencyWeight above the slots", { concurrencyWeight: 5 }, undefined],
            ["a group cap of 1.5 (rounded down to 1)", { concurrencyGroup: "db" }, { concurrencyGroups: { db: 1.5 } }],
        ])("holds the builds to one at a time for %s", async (_setting, setting, taskRunner) => {
            expect.assertions(2);

            await runWith(setting, taskRunner);

            expect(maxOverlap(logFile, builds)).toBe(1);
            expect(startCount(logFile)).toBe(started);
        });

        // Ignored values leave the target uncapped: the run must finish, not wait for a slot that never opens.
        it.each([
            ["maxConcurrent 0.5", { maxConcurrent: 0.5 }, undefined],
            ["maxConcurrent 0", { maxConcurrent: 0 }, undefined],
            ["a negative maxConcurrent", { maxConcurrent: -2 }, undefined],
            ["maxConcurrent NaN", { maxConcurrent: Number.NaN }, undefined],
            ["a concurrencyWeight of 0.5", { concurrencyWeight: 0.5 }, undefined],
            ["a concurrencyWeight of 0", { concurrencyWeight: 0 }, undefined],
            ["a negative concurrencyWeight", { concurrencyWeight: -2 }, undefined],
            ["a concurrencyWeight of NaN", { concurrencyWeight: Number.NaN }, undefined],
            ["a group cap of 0.5", { concurrencyGroup: "db" }, { concurrencyGroups: { db: 0.5 } }],
            ["a group cap of 0", { concurrencyGroup: "db" }, { concurrencyGroups: { db: 0 } }],
        ])("runs every task for %s", async (_setting, setting, taskRunner) => {
            expect.assertions(1);

            await runWith(setting, taskRunner);

            expect(startCount(logFile)).toBe(started);
        });
    });
});
