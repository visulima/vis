import type { ProjectGraph, WorkspaceConfiguration } from "@visulima/task-runner";
import { createTaskGraph, taskSettingsOf } from "@visulima/task-runner";
import { describe, expect, it } from "vitest";

import { buildInitialTasks } from "../../../src/commands/run/run-initial-tasks";
import type { VisTargetConfiguration } from "../../../src/task/types";

const logger = {
    debug: () => undefined,
    error: () => undefined,
    info: () => undefined,
    warn: () => undefined,
};

/** A target that sets every option a task takes from its target, each to a value other than its default. */
const EVERY_SETTING: VisTargetConfiguration = {
    always: true,
    cache: true,
    cacheOnWarning: false,
    cacheRestore: { preserveMtime: false },
    command: "tsc",
    concurrencyGroup: "db",
    concurrencyWeight: 2,
    fingerprintEnv: ["FINGERPRINT_ME"],
    hashMode: "trace",
    inputs: ["{projectRoot}/src/**"],
    maxConcurrent: 2,
    parallelism: false,
    pty: true,
    splitCompound: true,
    untrackedEnv: ["IGNORE_ME"],
    warningPattern: "warning:",
    when: { ci: true },
};

/** `lib:build` carries `EVERY_SETTING`; `app:build` depends on it, so `lib:build` is also a dependency task. */
const workspace: WorkspaceConfiguration = {
    projects: {
        app: { root: "apps/app", targets: { build: { command: "vite build", dependsOn: ["^build"] } } },
        lib: { root: "packages/lib", targets: { build: EVERY_SETTING } },
    },
};

const projectGraph: ProjectGraph = {
    dependencies: { app: [{ source: "app", target: "lib", type: "static" }], lib: [] },
    nodes: {},
};

const requestedLib = () => {
    const built = buildInitialTasks({
        affectedFiles: undefined,
        forwardedArgs: [],
        logger,
        options: {} as never,
        projectsWithTarget: ["lib"],
        projectTargetIndex: new Map([["lib", EVERY_SETTING]]),
        target: "build",
        taskArgumentEnvVars: {},
        workspace,
    });

    // A persistent or partitioned-out task is split off; `lib:build` is neither.
    return built!.initialTasks[0]!;
};

const dependencyLib = () => {
    const graph = createTaskGraph(
        [{ id: "app:build", outputs: [], overrides: {}, projectRoot: "apps/app", target: { project: "app", target: "build" } }],
        { projectGraph, workspace },
    );

    return graph.tasks["lib:build"]!;
};

/**
 * What a dependency task takes from its target and a requested task does not yet (`NOT_CARRIED_YET` in
 * `run-initial-tasks.ts`). Each changes the graph or what is cached, so carrying it is a change of its own; when one
 * is carried, move it out of this list.
 */
const NOT_CARRIED_YET = ["always", "cacheOnWarning", "cacheRestore", "pty", "warningPattern", "when"] as const;

describe("vis run: the task a target becomes", () => {
    it("sets every option of the target, so the fixture still covers every field a task takes from its target", () => {
        expect.assertions(1);

        const unset = Object.entries(taskSettingsOf(EVERY_SETTING))
            .filter(([, value]) => value === undefined)
            .map(([key]) => key);

        // A field added to `taskSettingsOf` shows up here until `EVERY_SETTING` sets it.
        expect(unset).toStrictEqual([]);
    });

    it("gives a requested task the settings of a dependency task, except the ones not carried yet", () => {
        expect.assertions(3);

        const requested = requestedLib();
        const dependency = dependencyLib();
        const carried = (Object.keys(taskSettingsOf(EVERY_SETTING)) as (keyof typeof requested)[]).filter((key) => !(NOT_CARRIED_YET as ReadonlyArray<string>).includes(key));
        const settingsOf = (task: typeof requested): Record<string, unknown> => Object.fromEntries(carried.map((key) => [key, task[key]]));

        expect(Object.keys(requested).toSorted()).toStrictEqual(Object.keys(dependency).toSorted());
        expect(settingsOf(requested)).toStrictEqual(settingsOf(dependency));

        // The three scheduler settings are among the carried ones.
        expect([requested.maxConcurrent, requested.concurrencyWeight, requested.concurrencyGroup]).toStrictEqual([2, 2, "db"]);
    });

    it("leaves the settings not carried yet unset on a requested task", () => {
        expect.assertions(1);

        const requested = requestedLib();

        expect(Object.fromEntries(NOT_CARRIED_YET.map((key) => [key, requested[key]]))).toStrictEqual({
            always: undefined,
            cacheOnWarning: undefined,
            cacheRestore: undefined,
            pty: undefined,
            warningPattern: undefined,
            when: undefined,
        });
    });

    it("keeps the values the requested task alone decides", () => {
        expect.assertions(3);

        const requested = requestedLib();

        expect(requested.id).toBe("lib:build");
        expect(requested.overrides["command"]).toBe("tsc");
        expect(requested.projectRoot).toBe("packages/lib");
    });
});
