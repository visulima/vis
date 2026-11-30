import { mkdirSync, writeFileSync } from "node:fs";

import { join } from "@visulima/path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { enforceRunBoundaries } from "../../../src/commands/run/run-selection";
import type { VisConfig } from "../../../src/config/types";
import { buildProjectGraph, discoverWorkspace } from "../../../src/config/workspace";
import { cleanupTemporaryDirectory, createTemporaryDirectory } from "../../test-helpers";

const makeLogger = (): { errors: string[]; logger: never } => {
    const errors: string[] = [];

    return {
        errors,
        logger: { debug: () => {}, error: (message: string) => errors.push(message), info: () => {}, warn: () => {} } as never,
    };
};

describe(enforceRunBoundaries, () => {
    let workspaceRoot: string;

    const writePackage = (name: string, dependencies: Record<string, string>, source: string): void => {
        const directory = join(workspaceRoot, "packages", name);

        mkdirSync(join(directory, "src"), { recursive: true });
        writeFileSync(join(directory, "package.json"), JSON.stringify({ dependencies, name: `@my/${name}`, version: "1.0.0" }));
        writeFileSync(join(directory, "src", "index.ts"), source);
    };

    const run = async (config: VisConfig, options: Record<string, unknown> = {}): Promise<{ errors: string[]; result: Promise<void> }> => {
        const discovered = discoverWorkspace(workspaceRoot, config);
        const projectGraph = buildProjectGraph(workspaceRoot, discovered.workspace, discovered.packageJsons);
        const { errors, logger } = makeLogger();

        return {
            errors,
            result: enforceRunBoundaries({ config: discovered.config, logger, options: options as never, projectGraph, workspaceRoot }),
        };
    };

    beforeEach(() => {
        workspaceRoot = createTemporaryDirectory("vis-boundaries-");

        writeFileSync(join(workspaceRoot, "pnpm-workspace.yaml"), "packages:\n  - 'packages/*'\n");
        writeFileSync(join(workspaceRoot, "package.json"), JSON.stringify({ name: "root" }));
    });

    afterEach(() => {
        cleanupTemporaryDirectory(workspaceRoot);
    });

    it("passes a workspace whose imports are all declared and public", async () => {
        expect.assertions(2);

        writePackage("core", {}, "export const core = 1;\n");
        writePackage("app", { "@my/core": "workspace:*" }, 'import { core } from "@my/core";\n\nexport default core;\n');

        const { errors, result } = await run({ boundaries: {} });

        await expect(result).resolves.toBeUndefined();
        expect(errors).toStrictEqual([]);
    });

    it("fails on an undeclared import and a deep import, reporting each", async () => {
        expect.assertions(4);

        writePackage("core", {}, "export const core = 1;\n");
        writePackage("app", { "@my/core": "workspace:*" }, 'import { x } from "left-pad";\nimport { y } from "@my/core/src/internal";\n\nexport default [x, y];\n');

        const { errors, result } = await run({ boundaries: {} });

        await expect(result).rejects.toThrow(/2 import boundary violation\(s\) found/);
        expect(errors).toHaveLength(2);
        expect(errors.some((line) => line.startsWith("[import-boundary]") && line.includes("left-pad"))).toBe(true);
        expect(errors.some((line) => line.includes("@my/core/src/internal"))).toBe(true);
    });

    it("lets a relaxed policy through", async () => {
        expect.assertions(1);

        writePackage("core", {}, "export const core = 1;\n");
        writePackage("app", { "@my/core": "workspace:*" }, 'import { x } from "left-pad";\nimport { y } from "@my/core/src/internal";\n\nexport default [x, y];\n');

        const { result } = await run({ boundaries: { allowDeepImports: true, allowUndeclaredDependencies: true } });

        await expect(result).resolves.toBeUndefined();
    });

    it("scans nothing without a boundaries block", async () => {
        expect.assertions(1);

        writePackage("app", {}, 'import { x } from "left-pad";\n\nexport default x;\n');

        const { result } = await run({});

        await expect(result).resolves.toBeUndefined();
    });

    it("is bypassed by --skip-constraints", async () => {
        expect.assertions(1);

        writePackage("app", {}, 'import { x } from "left-pad";\n\nexport default x;\n');

        const { result } = await run({ boundaries: {} }, { skipConstraints: true });

        await expect(result).resolves.toBeUndefined();
    });

    it("honours ignore globs", async () => {
        expect.assertions(1);

        writePackage("app", {}, 'import { x } from "left-pad";\n\nexport default x;\n');

        const { result } = await run({ boundaries: { ignore: ["packages/app/**"] } });

        await expect(result).resolves.toBeUndefined();
    });
});
