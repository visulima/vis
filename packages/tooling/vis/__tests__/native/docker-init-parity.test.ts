import { chmodSync, existsSync } from "node:fs";
import { join } from "node:path";

import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Fixture, Side } from "./destructive-parity-harness";
import { DestructiveSuite } from "./destructive-parity-harness";
import { binary, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis docker init` exists twice: the Node handler (`src/commands/docker/handler.ts`, with the template of
 * `src/util/dockerfile.ts`) and the native path (`native/cli/src/docker_init.rs`). It creates a file, so every case runs both
 * sides on identical throwaway workspaces and compares stdout, stderr, the exit status and the whole state left on disk (see
 * `destructive-parity-harness.ts`). A run the binary declines must hand the call to Node before it prints or writes anything.
 * The one shape that needs a terminal on stdin (an existing file with no `--force`, where Node asks) cannot be run here.
 */

const suite = new DestructiveSuite(["docker", "init"]);

const lockfiles: [string, Fixture][] = [
    ["pnpm", {}],
    ["npm", { workspace: { "package-lock.json": "{}\n" } }],
    ["npm (shrinkwrap)", { workspace: { "npm-shrinkwrap.json": "{}\n" } }],
    ["yarn", { workspace: { "yarn.lock": "" } }],
    ["bun", { workspace: { "bun.lock": "" } }],
    ["bun (binary)", { workspace: { "bun.lockb": "" } }],
    ["aube", { workspace: { "aube-lock.yaml": "" } }],
    ["aube over bun, npm and yarn", { workspace: { "aube-lock.yaml": "", "bun.lock": "", "package-lock.json": "{}\n", "yarn.lock": "" } }],
    ["bun over npm and yarn", { workspace: { "bun.lock": "", "package-lock.json": "{}\n", "yarn.lock": "" } }],
    ["npm over yarn", { workspace: { "package-lock.json": "{}\n", "yarn.lock": "" } }],
];

const existing: Fixture = { workspace: { Dockerfile: "FROM scratch\n" } };

const decline = (fixture: Fixture, args: string[], extra: Record<string, string> = {}, options: { ci?: boolean; prepare?: (side: Side) => void } = {}): void => {
    suite.expectDelegation(fixture, args, extra, options);
};

/** Directories made read-only by a case; they are made writable again so the scratch directory can be removed. */
const locked: string[] = [];

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis docker init: native vs Node", () => {
    beforeAll(() => {
        suite.setup("vis-docker-init-parity-");
    });

    afterEach(() => {
        for (const directory of locked.splice(0)) {
            if (existsSync(directory)) {
                chmodSync(directory, 0o755);
            }
        }
    });

    afterAll(() => {
        suite.teardown();
    });

    describe("answered natively", () => {
        it.each(lockfiles)("creates the Dockerfile for %s", (_name, fixture) => {
            expect.hasAssertions();

            const result = suite.expectParity(fixture, []);

            expect(result.stdout).toContain("Created ");
            expect(result.status).toBe(0);
        });

        it.each(lockfiles)("prints the Dockerfile for %s with --dry-run", (_name, fixture) => {
            expect.hasAssertions();

            suite.expectParity(fixture, ["--dry-run", "--focus=app"]);
        });

        it("prints the closing hint with the focus", () => {
            expect.hasAssertions();

            const result = suite.expectParity({}, ["--focus=app"]);

            expect(result.stdout).toContain("Next: vis docker scaffold --focus=app --include-sources");
        });

        it.each([
            [["--focus=app,other"]],
            [["--focus", "app"]],
            [["--focus=@scope/app"]],
            [["--node=24"]],
            [["--node", "20.11"]],
            [["--node=22", "--focus=app", "--dry-run"]],
            [["--dry-run"]],
            [["--dry-run", "--force"]],
            [["--force"]],
            [["--node=lts-alpine"]],
        ])("takes %j", (args) => {
            expect.hasAssertions();

            suite.expectParity({}, args);
        });

        it("prints the template and leaves an existing file alone with --dry-run", () => {
            expect.hasAssertions();

            suite.expectParity(existing, ["--dry-run"]);
        });

        it("refuses to overwrite a file when stdin is not a terminal", () => {
            expect.hasAssertions();

            const result = suite.expectParity(existing, []);

            expect(result.status).toBe(1);
            expect(result.stdout).toBe("");
            expect(result.stderr).toContain("already exists. Re-run with --force to overwrite.");
        });

        it("overwrites an existing file with --force and keeps its mode", () => {
            expect.hasAssertions();

            const result = suite.expectParity(existing, ["--force", "--focus=app"], {}, { prepare: (side) => chmodSync(join(side.root, "Dockerfile"), 0o600) });

            expect(result.stdout).toContain("Created ");
        });

        it("creates the file with the mode of a plain write", () => {
            expect.hasAssertions();

            // The tree of both sides is compared mode for mode, so this is what proves it.
            suite.expectParity({}, []);
        });

        it("writes to a path below the workspace root", () => {
            expect.hasAssertions();

            suite.expectParity({ workspace: { "build/.keep": "" } }, ["build/Dockerfile.prod"]);
            suite.expectParity({ workspace: { "build/.keep": "" } }, ["./build/Dockerfile"]);
            suite.expectParity({ workspace: { "packages/app/.keep": "" } }, ["packages/app/Dockerfile", "--focus=app"]);
        });

        it("writes to an absolute path", () => {
            expect.hasAssertions();

            suite.expectParity({ workspace: { "out/.keep": "" } }, (side) => [join(side.root, "out", "Dockerfile")]);
            suite.expectParity({ workspace: { "out/Dockerfile": "x" } }, (side) => [join(side.root, "out", "Dockerfile")]);
            suite.expectParity({ workspace: { "out/Dockerfile": "x" } }, (side) => [join(side.root, "out", "Dockerfile"), "--force"]);
        });

        it("puts the file at the workspace root from a project directory", () => {
            expect.hasAssertions();

            suite.expectParity({}, ["--focus=app"], {}, { cwd: "packages/app" });
            suite.expectParity({}, ["--dry-run"], {}, { cwd: "packages/app" });
        });

        it("answers with a literal vis.config", () => {
            expect.hasAssertions();

            suite.expectParity({ workspace: { "vis.config.ts": "export default { sponsor: { enabled: false } };\n" } }, ["--focus=app"]);
            suite.expectParity({ workspace: { "vis.config.ts": "export default { sponsor: { enabled: false } };\n" } }, ["--dry-run"]);
        });

        it("takes a long path", () => {
            expect.hasAssertions();

            suite.expectParity({ workspace: { [`${"d".repeat(60)}/.keep`]: "" } }, [`${"d".repeat(60)}/Dockerfile`]);
        });

        it.each([...COLOUR_ENVIRONMENTS, { NODE_ENV: "production" }, { COLUMNS: "20" }])("prints the same in %j", (environment) => {
            expect.hasAssertions();

            suite.expectParity({}, ["--focus=app"], environment);
            suite.expectParity({}, ["--dry-run"], environment);
            suite.expectParity(existing, [], environment);
        });
    });

    describe("handed to Node", () => {
        it("outside CI", () => {
            expect.hasAssertions();

            decline({}, [], {}, { ci: false });
            decline({}, ["--dry-run"], {}, { ci: false });
        });

        // Node's output here is plain, but the binary keeps the gate of the commands next to it: any of these settings is Node's.
        it.each([{ DEBUG: "1" }, { CEREBRO_OUTPUT_LEVEL: "16" }, { NODE_ENV: "test" }, { NODE_ENV: "debug" }, { PAIL_LOG_LEVEL: "error" }])("with %j", (environment) => {
            expect.hasAssertions();

            decline({}, ["--dry-run"], environment);
            decline({}, [], environment);
        });

        it("with a vis.config that is not a literal", () => {
            expect.hasAssertions();

            decline({ workspace: { "vis.config.ts": "export default { ...process.env.X };\n" } }, ["--dry-run"]);
        });

        it("with a flag or a value the binary does not read", () => {
            expect.hasAssertions();

            for (const args of [["--force=false"], ["--no-force"], ["--dry-run=false"], ["--focus"], ["--node=24", "--node=22"], ["a", "b"], ["--unknown"], ["--focus=a b"], ["--focus="], ["--focus=,"], ["--focus= , app"], ["--node=-1"], ["-f"]]) {
                decline({}, args);
            }
        });

        it("with a path the binary would have to normalise", () => {
            expect.hasAssertions();

            for (const path of ["build//Dockerfile", "./", "build/../Dockerfile", "-Dockerfile"]) {
                decline({ workspace: { "build/.keep": "" } }, [path]);
            }
        });

        it("into a directory that does not exist", () => {
            expect.hasAssertions();

            decline({}, ["missing/Dockerfile"]);
        });

        it("over a directory", () => {
            expect.hasAssertions();

            decline({ workspace: { "Dockerfile/.keep": "" } }, ["--force"]);
            decline({ workspace: { "Dockerfile/.keep": "" } }, []);
        });

        it("over a symbolic link", () => {
            expect.hasAssertions();

            decline({ workspace: { Dockerfile: { link: "other" }, other: "x" } }, ["--force"]);
        });

        it("onto a file it may not write", () => {
            expect.hasAssertions();

            decline({ workspace: { Dockerfile: "x" } }, ["--force"], {}, { prepare: (side) => chmodSync(join(side.root, "Dockerfile"), 0o444) });
        });

        it("into a directory it may not write", () => {
            expect.hasAssertions();

            decline({ workspace: { "ro/.keep": "" } }, ["ro/Dockerfile"], {}, {
                prepare: (side) => {
                    locked.push(join(side.root, "ro"));
                    chmodSync(join(side.root, "ro"), 0o555);
                },
            });
        });
    });
});
