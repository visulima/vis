import type { Toolbox } from "@visulima/cerebro";
import { describe, expect, it } from "vitest";

import execute from "../../../src/commands/sort-package-json/handler";
import { VisUserError } from "../../../src/errors/vis-user-error";

const run = async (options: Record<string, unknown>, argument: string[] = []): Promise<void> => {
    await (execute as unknown as (toolbox: Partial<Toolbox>) => Promise<void>)({ argument, options, workspaceRoot: process.cwd() });
};

describe("sort-package-json --current-dir flag combinations", () => {
    it("is rejected together with a path, which names its own files", async () => {
        expect.assertions(2);

        await expect(run({ currentDir: true }, ["packages/a/package.json"])).rejects.toThrow(VisUserError);
        await expect(run({ currentDir: true }, ["packages/a/package.json"])).rejects.toThrow("Use one or the other");
    });

    it("is rejected together with the global --cwd, which moves the workspace root", async () => {
        expect.assertions(1);

        await expect(run({ currentDir: true, cwd: "../other" })).rejects.toThrow("--cwd moves the workspace root");
    });
});
