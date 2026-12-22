import { describe, expect, it } from "vitest";

import { createTaskGraph } from "../../src/task-graph";
import type { OutputSpec, ProjectGraph, Task, WorkspaceConfiguration } from "../../src/types";

/**
 * Builds the graph for `app:build`, which depends on `^build`, so `lib:build` is expanded as a dependency task and
 * its outputs are populated. `libRoot` is the project root of `lib` (`""` for the workspace-root project).
 */
const outputsFor = (libRoot: string, outputs: OutputSpec[]): OutputSpec[] | undefined => {
    const workspace: WorkspaceConfiguration = {
        projects: {
            app: {
                root: "apps/app",
                targets: { build: { command: "vite build", dependsOn: ["^build"] } },
            },
            lib: {
                root: libRoot,
                targets: { build: { command: "tsc", outputs } },
            },
        },
    };

    const graph: ProjectGraph = {
        dependencies: { app: [{ source: "app", target: "lib", type: "static" }], lib: [] },
        nodes: {
            app: { data: workspace.projects["app"]!, name: "app", type: "application" },
            lib: { data: workspace.projects["lib"]!, name: "lib", type: "library" },
        },
    };

    const appBuild: Task = {
        id: "app:build",
        outputs: [],
        overrides: {},
        target: { project: "app", target: "build" },
    };

    return createTaskGraph([appBuild], { projectGraph: graph, workspace }).tasks["lib:build"]?.outputs;
};

describe("bare task outputs resolve against the project root", () => {
    it("roots a bare glob at the project root instead of the workspace root", () => {
        expect.assertions(1);

        expect(outputsFor("packages/a", ["dist/**/*"])).toStrictEqual(["packages/a/dist/**/*"]);
    });

    it("roots a bare negative pattern and keeps its leading '!'", () => {
        expect.assertions(1);

        expect(outputsFor("packages/a", ["dist/**", "!dist/cache/**"])).toStrictEqual(["packages/a/dist/**", "!packages/a/dist/cache/**"]);
    });

    it("drops a leading './' before rooting a bare entry", () => {
        expect.assertions(1);

        expect(outputsFor("packages/a", ["./build"])).toStrictEqual(["packages/a/build"]);
    });

    it("leaves entries that already carry a token, a marker or an absolute path unchanged", () => {
        expect.assertions(1);

        expect(
            outputsFor("packages/a", ["{projectRoot}/dist/**", "!{projectRoot}/dist/cache/**", "{workspaceRoot}/shared/**", "/abs/out", { auto: true }]),
        ).toStrictEqual(["packages/a/dist/**", "!packages/a/dist/cache/**", "{workspaceRoot}/shared/**", "/abs/out", { auto: true }]);
    });

    it("does not prefix a bare entry twice when it also uses {projectName}", () => {
        expect.assertions(1);

        expect(outputsFor("packages/a", ["dist/{projectName}.js"])).toStrictEqual(["packages/a/dist/lib.js"]);
    });

    it("keeps bare entries of the workspace-root project as they are", () => {
        expect.assertions(1);

        expect(outputsFor("", ["dist/**"])).toStrictEqual(["dist/**"]);
    });
});
