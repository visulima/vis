import { afterEach, describe, expect, it, vi } from "vitest";

// The task runner is only needed to execute tasks; these tests stop before any task starts.
vi.mock("@visulima/task-runner", () => ({ runConcurrently: vi.fn(), TerminalBuffer: class {} }));

import affectedCommand from "../../../src/commands/affected";
import runExecute from "../../../src/commands/run/handler";
import { runOptionDefinitions } from "../../../src/commands/run/index";
import { VisUserError } from "../../../src/errors/vis-user-error";

const toolboxFor = (overrides: Record<string, unknown>): never =>
    ({
        argument: ["build"],
        logger: { debug: vi.fn(), error: vi.fn(), info: vi.fn(), warn: vi.fn() },
        options: {},
        runtime: {},
        visConfig: undefined,
        workspaceRoot: "/nonexistent-vis-workspace",
        ...overrides,
    }) as never;

describe("vis run rejects flags it does not declare", () => {
    afterEach(() => {
        vi.restoreAllMocks();
    });

    it("fails with a did-you-mean instead of dropping a misspelt flag", async () => {
        expect.assertions(2);

        const error = await runExecute(toolboxFor({ rawUnknown: ["--fail-fats"] })).catch((caught: unknown) => caught);

        expect(error).toBeInstanceOf(VisUserError);
        expect((error as Error).message).toContain('Found unknown option "--fail-fats", did you mean --fail-fast?');
    });

    it("names the -- separator as the way to pass options to a task", async () => {
        expect.assertions(1);

        const error = await runExecute(toolboxFor({ rawUnknown: ["--reporter=verbose"] })).catch((caught: unknown) => caught);

        expect((error as Error).message).toContain("vis run test -- --reporter=verbose");
    });
});

describe("vis run without a workspace root", () => {
    it("reports the missing workspace as a user error, which prints no stack", async () => {
        expect.assertions(2);

        const error = await runExecute(toolboxFor({ workspaceRoot: undefined })).catch((caught: unknown) => caught);

        expect(error).toBeInstanceOf(VisUserError);
        expect((error as Error).message).toBe("Could not determine workspace root. Run this command inside a monorepo.");
    });
});

describe("vis affected forwards every vis run option", () => {
    it("declares no option that vis run lacks, so forwarding never drops one", () => {
        expect.assertions(1);

        const runNames = new Set(Object.keys(runOptionDefinitions));
        const affectedOnly = Object.keys(affectedCommand.options ?? {}).filter((name) => !runNames.has(name));

        expect(affectedOnly).toStrictEqual(["sparse-checkout"]);
    });

    it("says in its description that it accepts every vis run option", () => {
        expect.assertions(1);

        expect(affectedCommand.description).toContain("Accepts every `vis run` option");
    });
});
