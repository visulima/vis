import { strip } from "@visulima/colorize";
import type { Task, TaskResult } from "@visulima/task-runner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { StaticOutputLifeCycle } from "../../src/tui/static-life-cycle";

const createTask = (project: string, target: string): Task => {
    return {
        id: `${project}:${target}`,
        outputs: [],
        overrides: {},
        target: { project, target },
    };
};

const createResult = (task: Task, terminalOutput: string, status: TaskResult["status"] = "success"): TaskResult => {
    return {
        code: status === "failure" ? 1 : 0,
        endTime: 2000,
        startTime: 1000,
        status,
        task,
        terminalOutput,
    };
};

describe("tui/StaticOutputLifeCycle run signals", () => {
    let writeSpy: ReturnType<typeof vi.spyOn>;

    const output = (): string => writeSpy.mock.calls.map((c) => strip(String(c[0]))).join("");

    beforeEach(() => {
        writeSpy = vi.spyOn(process.stdout, "write").mockImplementation(() => true);
    });

    afterEach(() => {
        writeSpy.mockRestore();
        vi.useRealTimers();
    });

    it("prints a `0 tests executed` line for a target whose runner executed nothing, and keeps the exit path untouched", () => {
        expect.assertions(1);

        const task = createTask("web", "test");
        const lc = new StaticOutputLifeCycle({ args: { targets: ["test"] }, projectNames: ["web"], tasks: [task] });

        lc.startCommand();
        writeSpy.mockClear();

        lc.endTasks([createResult(task, " Tests  233 skipped (233)\n")]);
        lc.endCommand();

        expect(output()).toContain("0 tests executed: web:test");
    });

    it("does not print the zero-test line for a target that ran tests", () => {
        expect.assertions(1);

        const task = createTask("web", "test");
        const lc = new StaticOutputLifeCycle({ args: { targets: ["test"] }, projectNames: ["web"], tasks: [task] });

        lc.startCommand();
        writeSpy.mockClear();

        lc.endTasks([createResult(task, " Tests  4 passed (4)\n")]);
        lc.endCommand();

        expect(output()).not.toContain("tests executed");
    });

    it("prints `still running` for a silent task and resets the silence on output", () => {
        expect.assertions(3);

        vi.useFakeTimers();

        const build = createTask("web", "build");
        const lc = new StaticOutputLifeCycle({ args: { targets: ["build"] }, heartbeatSeconds: 60, projectNames: ["web"], tasks: [build] });

        lc.startCommand();
        lc.startTasks([build]);
        writeSpy.mockClear();

        vi.advanceTimersByTime(30_000);
        lc.onTaskStdout(build);

        // The 60s tick finds only 30s of silence since the last output, so nothing yet.
        vi.advanceTimersByTime(30_000);

        expect(output()).not.toContain("still running");

        // The 120s tick finds 90s of silence and the task has been running for 2m.
        vi.advanceTimersByTime(60_000);

        expect(output()).toContain("still running: web:build, 2m");

        lc.endTasks([createResult(build, "built\n")]);
        lc.endCommand();
        writeSpy.mockClear();

        vi.advanceTimersByTime(5 * 60_000);

        expect(output()).not.toContain("still running");
    });

    it("prints nothing extra when the heartbeat is disabled (the default for direct construction)", () => {
        expect.assertions(1);

        vi.useFakeTimers();

        const build = createTask("web", "build");
        const lc = new StaticOutputLifeCycle({ args: { targets: ["build"] }, projectNames: ["web"], tasks: [build] });

        lc.startCommand();
        lc.startTasks([build]);
        writeSpy.mockClear();

        vi.advanceTimersByTime(10 * 60_000);

        expect(output()).not.toContain("still running");

        lc.endTasks([createResult(build, "built\n")]);
        lc.endCommand();
    });
});
