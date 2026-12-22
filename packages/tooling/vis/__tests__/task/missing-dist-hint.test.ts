import { describe, expect, it } from "vitest";

import { distProducerHints } from "../../src/task/missing-dist-hint";

const projects = {
    core: { root: "packages/core" },
    replica: { root: "packages/replica" },
    server: { root: "packages/server" },
};

const workspaceRoot = "/work/monorepo";

describe("task/distProducerHints", () => {
    it("names the producer task when a dist/ file of another project is missing", () => {
        expect.assertions(1);

        const output = "error TS6053: File '/work/monorepo/packages/server/dist/index.d.ts' not found.\n  ENOENT: no such file or directory";

        expect(distProducerHints(output, { ownProject: "replica", projects, workspaceRoot })).toEqual([
            'packages/server/dist/index.d.ts is in the dist/ of "server"; build it first: vis run server:build',
        ]);
    });

    it("handles a workspace-relative path and deduplicates producers", () => {
        expect.assertions(1);

        const output = "Failed to resolve entry for package \"core\". Cannot find module 'packages/core/dist/index.js'\nENOENT packages/core/dist/a.js\n";

        expect(distProducerHints(output, { ownProject: "replica", projects, workspaceRoot })).toEqual([
            'packages/core/dist/index.js is in the dist/ of "core"; build it first: vis run core:build',
        ]);
    });

    it("does not name the failing task's own project", () => {
        expect.assertions(1);

        const output = "ENOENT: no such file '/work/monorepo/packages/replica/dist/index.js'";

        expect(distProducerHints(output, { ownProject: "replica", projects, workspaceRoot })).toEqual([]);
    });

    it("stays silent without a missing-path failure or outside any project dist/", () => {
        expect.assertions(3);

        expect(distProducerHints("packages/server/dist/index.js written\n", { ownProject: "replica", projects, workspaceRoot })).toEqual([]);
        expect(distProducerHints("ENOENT packages/unknown/dist/x.js", { ownProject: "replica", projects, workspaceRoot })).toEqual([]);
        expect(distProducerHints(undefined, { ownProject: "replica", projects, workspaceRoot })).toEqual([]);
    });
});
