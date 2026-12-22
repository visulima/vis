import type { ProjectGraph, WorkspaceConfiguration } from "@visulima/task-runner";
import { describe, expect, it } from "vitest";

import { explainWhy, parseWhyArgument } from "../../../src/commands/graph/why";
import { VisUserError } from "../../../src/errors/vis-user-error";

const projectGraph: ProjectGraph = {
    dependencies: {
        replica: [
            { source: "replica", target: "server", type: "static" },
            { source: "replica", target: "core", type: "devDependency" },
            { source: "replica", target: "shared", type: "implicit" },
            { source: "replica", target: "parser", type: "dynamic" },
        ],
        server: [],
    },
    nodes: {
        core: { name: "core", type: "library" },
        parser: { name: "parser", type: "library" },
        replica: { name: "replica", type: "library" },
        server: { name: "server", type: "application" },
        shared: { name: "shared", type: "library" },
    },
};

const workspace = {
    projects: {
        replica: {
            root: "packages/replica",
            targets: {
                build: {
                    dependsOn: ["^build", "lint", { dependencies: true, projects: "core", target: "codegen" }],
                },
            },
        },
    },
} as unknown as WorkspaceConfiguration;

describe("commands/graph explainWhy", () => {
    it("lists each project edge with its origin", () => {
        expect.assertions(4);

        const text = explainWhy({ project: "replica", projectGraph, target: undefined, workspace });

        expect(text).toContain("server  manifest dependency (package.json dependencies, or a Cargo path dependency)");
        expect(text).toContain("core    manifest dependency (package.json devDependencies)");
        expect(text).toContain("shared  implicitDependencies (project.json)");
        expect(text).toContain("parser  inferred import");
    });

    it("lists the target's dependsOn entries and what each expands to", () => {
        expect.assertions(4);

        const text = explainWhy({ project: "replica", projectGraph, target: "build", workspace });

        expect(text).toContain('Target "replica:build" dependsOn');
        expect(text).toContain("^build  ->  build of each direct dependency: build of server, core, shared, parser");
        expect(text).toContain("lint  ->  lint of replica itself");
        expect(text).toContain('{"dependencies":true,"projects":"core","target":"codegen"}  ->  codegen on core (and its dependencies)');
    });

    it("says when a project has no edges or the target has no dependsOn", () => {
        expect.assertions(2);

        const none = explainWhy({ project: "server", projectGraph, target: "test", workspace });

        expect(none).toContain("(none)");
        expect(none).toContain('(none) "server:test" has no dependsOn entries');
    });

    it("rejects an unknown project with a pointer to the graph command", () => {
        expect.assertions(2);

        expect(() => explainWhy({ project: "nope", projectGraph, target: undefined, workspace })).toThrow(VisUserError);
        expect(() => explainWhy({ project: "nope", projectGraph, target: undefined, workspace })).toThrow("Unknown project \"nope\"");
    });
});

describe("commands/graph parseWhyArgument", () => {
    it("splits project and target and rejects empty halves", () => {
        expect.assertions(3);

        expect(parseWhyArgument("replica")).toEqual({ project: "replica", target: undefined });
        expect(parseWhyArgument("replica:build")).toEqual({ project: "replica", target: "build" });
        expect(() => parseWhyArgument(":build")).toThrow("--why expects");
    });
});
