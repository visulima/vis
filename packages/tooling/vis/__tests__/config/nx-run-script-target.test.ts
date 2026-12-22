import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { discoverWorkspace, loadVisTaskConfigsForWorkspace } from "../../src/config/workspace";

const writeProject = (root: string, name: string, packageScripts: Record<string, string>, projectJson: Record<string, unknown>): void => {
    const directory = join(root, "packages", name);

    mkdirSync(directory, { recursive: true });
    writeFileSync(join(directory, "package.json"), JSON.stringify({ name: `@fix/${name}`, scripts: packageScripts }, undefined, 2));
    writeFileSync(join(directory, "project.json"), JSON.stringify(projectJson, undefined, 2));
};

describe("project.json target with executor nx:run-script", () => {
    let scratch: string;

    beforeEach(() => {
        scratch = mkdtempSync(join(realpathSync(tmpdir()), "nx-run-script-"));
        mkdirSync(join(scratch, "node_modules"), { recursive: true });
        writeFileSync(join(scratch, "pnpm-workspace.yaml"), "packages:\n  - 'packages/*'\n");
        writeFileSync(join(scratch, "package.json"), JSON.stringify({ name: "fixture-root", private: true }, undefined, 2));
    });

    afterEach(() => {
        rmSync(scratch, { force: true, recursive: true });
    });

    const discover = async () => {
        const taskConfigs = await loadVisTaskConfigsForWorkspace(scratch);

        return discoverWorkspace(scratch, {}, taskConfigs).workspace;
    };

    it("runs the package.json script named by options.script as the target's command", async () => {
        expect.assertions(1);

        writeProject(
            scratch,
            "alpha",
            { "lint:eslint": "eslint . --max-warnings 0" },
            { name: "@fix/alpha", targets: { "lint:eslint": { executor: "nx:run-script", options: { script: "lint:eslint" } } } },
        );

        const workspace = await discover();

        expect(workspace.projects["@fix/alpha"]?.targets?.["lint:eslint"]?.command).toBe("eslint . --max-warnings 0");
    });

    it("maps a target whose name differs from the script it runs", async () => {
        expect.assertions(1);

        writeProject(scratch, "beta", { "test:unit": "vitest run" }, { name: "@fix/beta", targets: { test: { executor: "nx:run-script", options: { script: "test:unit" } } } });

        const workspace = await discover();

        expect(workspace.projects["@fix/beta"]?.targets?.test?.command).toBe("vitest run");
    });

    it("leaves the command unset when the named script does not exist", async () => {
        expect.assertions(1);

        writeProject(scratch, "gamma", {}, { name: "@fix/gamma", targets: { lint: { executor: "nx:run-script", options: { script: "lint:missing" } } } });

        const workspace = await discover();

        expect(workspace.projects["@fix/gamma"]?.targets?.lint?.command).toBeUndefined();
    });

    it("does not map other executors, which still have no command to run", async () => {
        expect.assertions(1);

        writeProject(
            scratch,
            "delta",
            { build: "tsc -p ." },
            { name: "@fix/delta", targets: { build: { executor: "@nx/js:tsc", options: { script: "build" } } } },
        );

        const workspace = await discover();

        expect(workspace.projects["@fix/delta"]?.targets?.build?.command).toBeUndefined();
    });

    it("keeps an explicit command over the mapped script", async () => {
        expect.assertions(1);

        writeProject(
            scratch,
            "epsilon",
            { lint: "eslint ." },
            { name: "@fix/epsilon", targets: { lint: { command: "oxlint .", executor: "nx:run-script", options: { script: "lint" } } } },
        );

        const workspace = await discover();

        expect(workspace.projects["@fix/epsilon"]?.targets?.lint?.command).toBe("oxlint .");
    });
});
