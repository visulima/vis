import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { getAffectedProjects } from "../../src/affected";
import type { ProjectConfiguration, ProjectGraph } from "../../src/types";

// A pre-commit hook exports GIT_DIR / GIT_INDEX_FILE / GIT_WORK_TREE for the
// hook-running repo; the fixture's git calls must not inherit them.
for (const key of Object.keys(process.env)) {
    if (key.startsWith("GIT_")) {
        Reflect.deleteProperty(process.env, key);
    }
}

const ONE_MIB = 1024 * 1024;

// Enough changed paths that `git diff --name-only` writes more than the 1 MiB
// `execFile` default `maxBuffer` (about 125 bytes a line, 1.5 MB in all).
const FILE_COUNT = 12_000;

const projects: Record<string, ProjectConfiguration> = {
    api: { root: "packages/api" },
};

const projectGraph: ProjectGraph = {
    dependencies: { api: [] },
    nodes: {
        api: { data: { root: "packages/api" }, name: "api", type: "library" },
    },
};

const git = (cwd: string, args: string[]): string =>
    execFileSync("git", ["-c", "user.email=test@example.com", "-c", "user.name=Test", ...args], {
        cwd,
        encoding: "utf8",
        maxBuffer: 64 * ONE_MIB,
        stdio: "pipe",
    });

describe("getAffectedProjects with a diff larger than the execFile default maxBuffer", () => {
    let root: string;

    beforeAll(() => {
        root = mkdtempSync(join(tmpdir(), "tr-affected-large-"));
        git(root, ["init", "--initial-branch=main"]);
        git(root, ["commit", "--allow-empty", "-m", "initial"]);
        git(root, ["checkout", "-b", "big"]);

        const directory = join(root, "packages/api/src/generated");

        mkdirSync(directory, { recursive: true });

        for (let index = 0; index < FILE_COUNT; index += 1) {
            writeFileSync(
                join(directory, `a-deliberately-very-long-generated-module-name-that-keeps-going-and-going-${String(index).padStart(6, "0")}.ts`),
                "export {};\n",
            );
        }

        git(root, ["add", "-A"]);
        git(root, ["commit", "-m", "many files"]);
    });

    afterAll(() => {
        rmSync(root, { force: true, recursive: true });
    });

    it("the fixture's diff is larger than 1 MiB, the size that used to abort the run", () => {
        expect.assertions(1);

        const diff = git(root, ["diff", "--name-only", "main...HEAD"]);

        expect(Buffer.byteLength(diff)).toBeGreaterThan(ONE_MIB);
    });

    it("lists every changed file and maps them to the owning project instead of failing with ERR_CHILD_PROCESS_STDIO_MAXBUFFER", async () => {
        expect.assertions(2);

        const result = await getAffectedProjects({ base: "main", head: "HEAD", projectGraph, projects, workspaceRoot: root });

        expect(result.affectedProjects).toStrictEqual(["api"]);
        expect(result.changedFiles.length).toBe(FILE_COUNT);
    });
});
