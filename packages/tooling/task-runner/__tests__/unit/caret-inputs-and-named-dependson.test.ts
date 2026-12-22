import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { createTaskGraph } from "../../src/task-graph";
import { InProcessTaskHasher } from "../../src/task-hasher";
import type { NamedInputs, ProjectConfiguration, ProjectGraph, Task, WorkspaceConfiguration } from "../../src/types";

const namedInputs: NamedInputs = {
    default: ["{projectRoot}/**/*"],
    production: ["{projectRoot}/src/**/*"],
};

const projectGraph: ProjectGraph = {
    dependencies: {
        a: [],
        b: [{ source: "b", target: "a", type: "static" }],
    },
    nodes: {
        a: { data: { root: "packages/a" }, name: "a", type: "library" },
        b: { data: { root: "packages/b" }, name: "b", type: "library" },
    },
};

const checkTask: Task = {
    id: "b:check",
    outputs: [],
    overrides: {},
    target: { project: "b", target: "check" },
};

describe("inputs entries starting with ^ (#410)", () => {
    let root: string;

    const write = (path: string, content: string): void => {
        const absolute = join(root, path);

        mkdirSync(join(absolute, ".."), { recursive: true });
        writeFileSync(absolute, content);
    };

    const projectsWith = (inputs: (string | { fileset: string })[]): Record<string, ProjectConfiguration> => {
        return {
            a: { root: "packages/a", targets: { check: { command: "echo a" } } },
            b: { root: "packages/b", targets: { check: { command: "echo b", inputs } } },
        };
    };

    // `null` builds a hasher without a project graph (an explicit `undefined` would take the default).
    const hasher = (projects: Record<string, ProjectConfiguration>, graph: ProjectGraph | null = projectGraph) =>
        new InProcessTaskHasher({ namedInputs, projectGraph: graph ?? undefined, projects, workspaceRoot: root });

    beforeEach(() => {
        root = mkdtempSync(join(tmpdir(), "tr-caret-inputs-"));
        write("packages/a/src/a.ts", "export const a = 1;\n");
        write("packages/a/README.md", "docs\n");
        write("packages/b/src/b.ts", "export const b = 1;\n");
    });

    afterEach(() => {
        rmSync(root, { force: true, recursive: true });
    });

    it("hashes the files of the named input in every dependency project", async () => {
        expect.assertions(2);

        const details = await hasher(projectsWith(["default", "^production"])).hashTask(checkTask);

        expect(details.nodes).toHaveProperty("packages/a/src/a.ts");
        expect(details.nodes).toHaveProperty("packages/b/src/b.ts");
    });

    it("leaves out a dependency file the named input does not match", async () => {
        expect.assertions(1);

        const details = await hasher(projectsWith(["default", "^production"])).hashTask(checkTask);

        expect(details.nodes).not.toHaveProperty("packages/a/README.md");
    });

    it("changes the hash when a dependency file that the named input matches changes", async () => {
        expect.assertions(2);

        const inputs = ["default", "^production"];
        const before = await hasher(projectsWith(inputs)).hashTask(checkTask);

        write("packages/a/src/a.ts", "export const a = 2;\n");

        const after = await hasher(projectsWith(inputs)).hashTask(checkTask);

        expect(after.nodes["packages/a/src/a.ts"]).not.toBe(before.nodes["packages/a/src/a.ts"]);
        expect(after.nodes).not.toStrictEqual(before.nodes);
    });

    it("does not change the hash when a dependency file outside the named input changes", async () => {
        expect.assertions(2);

        const inputs = ["default", "^production"];
        const before = await hasher(projectsWith(inputs)).hashTask(checkTask);

        write("packages/a/README.md", "other docs\n");

        const after = await hasher(projectsWith(inputs)).hashTask(checkTask);

        expect(after.nodes).toStrictEqual(before.nodes);
        expect(after.nodes["packages/a/README.md"]).toBeUndefined();
    });

    it("follows a cycle of ^ references and terminates", async () => {
        expect.assertions(1);

        const cyclic: ProjectGraph = {
            dependencies: {
                a: [{ source: "a", target: "b", type: "static" }],
                b: [{ source: "b", target: "a", type: "static" }],
            },
            nodes: projectGraph.nodes,
        };

        const details = await hasher(projectsWith(["^production"]), cyclic).hashTask(checkTask);

        expect(details.nodes).toHaveProperty("packages/a/src/a.ts");
    });

    it("refuses a ^ entry when the hasher has no project graph, rather than hashing nothing", async () => {
        expect.assertions(1);

        await expect(hasher(projectsWith(["^production"]), null).hashTask(checkTask)).rejects.toThrow(/needs the project graph/);
    });

    it("refuses a ^ entry that names no named input", async () => {
        expect.assertions(1);

        await expect(hasher(projectsWith(["^missing"])).hashTask(checkTask)).rejects.toThrow(/names no namedInput "missing"/);
    });
});

describe("dependsOn entries that name a named input (#411)", () => {
    const buildTask = (project: string): Task => {
        return {
            id: `${project}:build`,
            outputs: [],
            overrides: {},
            target: { project, target: "build" },
        };
    };

    it("refuses a dependsOn entry that equals a namedInputs key and names no target", () => {
        expect.assertions(1);

        const workspace: WorkspaceConfiguration = {
            projects: {
                a: { root: "packages/a", targets: { build: { command: "tsc", dependsOn: ["production"] } } },
                b: { root: "packages/b", targets: { build: { command: "tsc" } } },
            },
        };

        expect(() => createTaskGraph([buildTask("a")], { namedInputs: { production: ["{projectRoot}/**/*"] }, projectGraph, workspace })).toThrow(
            /"production" is a named input, not a target name; put it in inputs/,
        );
    });

    it("refuses the object form { target } that names a named input", () => {
        expect.assertions(1);

        const workspace: WorkspaceConfiguration = {
            projects: {
                a: { root: "packages/a", targets: { build: { command: "tsc", dependsOn: [{ target: "production" }] } } },
            },
        };

        expect(() => createTaskGraph([buildTask("a")], { namedInputs: { production: ["x"] }, projectGraph, workspace })).toThrow(/named input/);
    });

    it("accepts the same name when some project has a target of that name", () => {
        expect.assertions(1);

        const workspace: WorkspaceConfiguration = {
            projects: {
                a: { root: "packages/a", targets: { build: { command: "tsc", dependsOn: ["production"] } } },
                b: { root: "packages/b", targets: { production: { command: "tsc" } } },
            },
        };

        expect(() => createTaskGraph([buildTask("a")], { namedInputs: { production: ["x"] }, projectGraph, workspace })).not.toThrow();
    });

    it("accepts a dependsOn that names a real target when no namedInputs are declared", () => {
        expect.assertions(1);

        const workspace: WorkspaceConfiguration = {
            projects: {
                a: { root: "packages/a", targets: { build: { command: "tsc", dependsOn: ["^build"] } } },
                b: { root: "packages/b", targets: { build: { command: "tsc" } } },
            },
        };

        expect(() => createTaskGraph([buildTask("a")], { projectGraph, workspace })).not.toThrow();
    });
});
