import type { Task, TaskResult, TaskResults } from "@visulima/task-runner";
import { describe, expect, it, vi } from "vitest";

import { reportRunOutcome } from "../../../src/commands/run/run-summary";
import { VisUserError } from "../../../src/errors/vis-user-error";

const createResult = (id: string, terminalOutput: string, status: TaskResult["status"] = "success"): TaskResult => {
    const [project = id, target = "test"] = id.split(":");
    const task: Task = { id, outputs: [], overrides: {}, target: { project, target } };

    return { code: 0, status, task, terminalOutput } as TaskResult;
};

const runOutcome = (results: TaskResult[], options: Record<string, unknown>, hasFailure = false): { logger: { info: ReturnType<typeof vi.fn>; warn: ReturnType<typeof vi.fn> }; thrown: unknown } => {
    const logger = { info: vi.fn(), warn: vi.fn() };
    const map: TaskResults = new Map(results.map((result) => [result.task.id, result]));
    let thrown: unknown;

    try {
        reportRunOutcome({
            firstRun: { results: map, runHistory: [] as never },
            hasFailure,
            logger: logger as never,
            options: { failOnRetry: false, flaky: false, ...options } as never,
            workspaceRoot: "/nonexistent-workspace",
        });
    } catch (error) {
        thrown = error;
    }

    return { logger, thrown };
};

describe("commands/run reportRunOutcome --fail-on-zero-tests", () => {
    const zero = createResult("web:test", " Tests  233 skipped (233)\n");

    it("does not fail a zero-test run by default, the summary line is the only signal", () => {
        expect.assertions(1);

        const { thrown } = runOutcome([zero], {});

        expect(thrown).toBeUndefined();
    });

    it("fails the run with the target named when the flag is set", () => {
        expect.assertions(3);

        const { logger, thrown } = runOutcome([zero], { failOnZeroTests: true });

        expect(thrown).toBeInstanceOf(VisUserError);
        expect((thrown as Error).message).toContain("Some targets executed zero tests (--fail-on-zero-tests).");
        expect(logger.warn).toHaveBeenCalledWith("--fail-on-zero-tests: 1 target(s) executed zero tests: web:test");
    });

    it("leaves a run alone when every target executed tests", () => {
        expect.assertions(1);

        const ran = createResult("web:test", " Tests  4 passed (4)\n");
        const { thrown } = runOutcome([ran], { failOnZeroTests: true });

        expect(thrown).toBeUndefined();
    });

    it("keeps the ordinary failure headline when a task failed", () => {
        expect.assertions(1);

        const failed = createResult("api:build", "boom\n", "failure");
        const { thrown } = runOutcome([failed, zero], { failOnZeroTests: true }, true);

        expect((thrown as Error).message).toMatch(/^Some tasks failed\./u);
    });
});
