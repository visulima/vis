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

/** The most tasks that were running at the same moment, read from the start and end lines of the probe. */
const maxOverlap = (logFile: string): number => {
    let running = 0;
    let peak = 0;

    for (const line of readFileSync(logFile, "utf8").split("\n").filter(Boolean)) {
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

    /** Three projects whose `build` runs the probe, each with `setting` on the target. */
    const seed = (setting: Record<string, unknown>): void => {
        writeFileSync(join(workspaceRoot, "pnpm-workspace.yaml"), "packages:\n  - 'packages/*'\n");
        writeFileSync(join(workspaceRoot, "package.json"), JSON.stringify({ name: "root" }));
        writeFileSync(join(workspaceRoot, "probe.mjs"), PROBE);

        for (const id of PROJECTS) {
            const directory = join(workspaceRoot, "packages", id);

            mkdirSync(directory, { recursive: true });
            writeFileSync(join(directory, "package.json"), JSON.stringify({ name: id }));
            writeFileSync(
                join(directory, "project.json"),
                JSON.stringify({ targets: { build: { cache: false, command: `node "${join(workspaceRoot, "probe.mjs")}" "${logFile}" ${id}`, outputs: [], ...setting } } }),
            );
        }
    };

    const run = async (visConfig?: Record<string, unknown>, cache = false): Promise<void> => {
        await runExecute({
            argument: ["build"],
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
});
