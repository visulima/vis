import { chmodSync, existsSync, symlinkSync } from "node:fs";
import { join } from "node:path";

import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";

import { SHORT_COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Fixture, Side } from "./destructive-parity-harness";
import { DestructiveSuite } from "./destructive-parity-harness";
import { binary, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis docker prune` exists twice: the Node handler (`src/commands/docker/handler.ts`, with `pruneDockerContext` in
 * `src/util/docker.ts`) and the native path (`native/cli/src/docker_prune.rs`). It deletes project directories, so every
 * case runs both sides on identical throwaway workspaces and compares stdout, stderr, the exit status and the whole state
 * left on disk (see `destructive-parity-harness.ts`). A run the binary declines must hand the call to Node before it prints
 * or removes anything.
 */

const suite = new DestructiveSuite(["docker", "prune"]);

const MANIFEST = ".vis/docker/vis-docker-manifest.json";

const manifest = (projects: unknown, extra: Record<string, unknown> = {}): string => `${JSON.stringify({ focus: ["app"], projects, ...extra }, null, 2)}\n`;

const pkg = (name: string): string => `{"name":"${name}"}\n`;

/** Three projects with sources and an install, and a manifest that keeps the first. */
const scaffolded = (projects: unknown = ["app"], extra: Fixture["workspace"] = {}): Fixture => {
    return {
        workspace: {
            [MANIFEST]: manifest(projects),
            "packages/lib/node_modules/dep/index.js": "x",
            "packages/lib/package.json": pkg("lib"),
            "packages/lib/src/index.ts": "export {};\n",
            "packages/util/package.json": pkg("util"),
            "packages/util/src/index.ts": "export {};\n",
            ...extra,
        },
    };
};

/** Directories made read-only by a case; they are made writable again so the scratch directory can be removed. */
const locked: string[] = [];

const decline = (fixture: Fixture, args: string[], extra: Record<string, string> = {}, options: { ci?: boolean; prepare?: (side: Side) => void } = {}): void => {
    suite.expectDelegation(fixture, args, extra, options);
};

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis docker prune: native vs Node", () => {
    beforeAll(() => {
        suite.setup("vis-docker-prune-parity-");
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
        it("removes every project the manifest does not list", () => {
            expect.hasAssertions();

            const result = suite.expectParity(scaffolded(), []);

            expect(result.stdout).toBe("Pruned 2 unfocused project(s)\n");
        });

        it("removes nothing when the manifest lists every project", () => {
            expect.hasAssertions();

            const result = suite.expectParity(scaffolded(["app", "lib", "util"]), []);

            expect(result.stdout).toBe("Pruned 0 unfocused project(s)\n");
        });

        it("removes everything when the manifest lists none", () => {
            expect.hasAssertions();

            suite.expectParity(scaffolded([]), []);
        });

        it("ignores what in the manifest is not a project name", () => {
            expect.hasAssertions();

            suite.expectParity(scaffolded(["app", "lib", 3, null, { name: "util" }, ["util"]]), []);
        });

        it("reads --context as a path below the root", () => {
            expect.hasAssertions();

            const fixture = scaffolded(["app"], { ".vis/docker/vis-docker-manifest.json": manifest(["app", "lib", "util"]), "ctx/a/vis-docker-manifest.json": manifest(["util"]) });

            suite.expectParity(fixture, ["--context=ctx/a"]);
            suite.expectParity(fixture, ["--context", "ctx/a"]);
            suite.expectParity(fixture, ["--context=./ctx/a"]);
        });

        it("keeps a project listed under its name, not its directory", () => {
            expect.hasAssertions();

            const fixture = scaffolded(["@scope/lib"], { "packages/lib/package.json": pkg("@scope/lib") });

            expect(suite.expectParity(fixture, []).stdout).toContain("Pruned 2 ");
            expect(suite.expectParity(scaffolded(["lib"], { "packages/lib/package.json": pkg("@scope/lib") }), []).stdout).toContain("Pruned 3 ");
        });

        it("prunes from a project directory", () => {
            expect.hasAssertions();

            suite.expectParity(scaffolded(), [], {}, { cwd: "packages/lib" });
            suite.expectParity(scaffolded(), [], {}, { cwd: "packages/app" });
        });

        it("keeps the earlier directory of a name that two projects share", () => {
            expect.hasAssertions();

            const twice = scaffolded(["app"], { "packages/lib/package.json": pkg("same"), "packages/util/package.json": pkg("same") });

            suite.expectParity(twice, []);
            suite.expectParity(scaffolded(["same"], twice.workspace), []);
        });

        it("removes nested projects and counts each", () => {
            expect.hasAssertions();

            const nested = {
                ...scaffolded(["app"]).workspace,
                "pnpm-workspace.yaml": 'packages:\n  - "packages/**"\n',
                "packages/lib/inner/package.json": pkg("inner"),
                "packages/lib/inner/src/x.ts": "x",
            };

            expect(suite.expectParity({ workspace: nested }, []).stdout).toBe("Pruned 3 unfocused project(s)\n");
        });

        it("prunes the projects of several patterns and a bare one", () => {
            expect.hasAssertions();

            const files = {
                ...scaffolded(["app"]).workspace,
                "apps/web/package.json": pkg("web"),
                "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n  - "apps/*"\n  - tools\n',
                "tools/package.json": pkg("tools"),
            };

            suite.expectParity({ workspace: files }, []);
        });

        it("never removes the workspace root or the project of a directory that starts with two dots", () => {
            expect.hasAssertions();

            const files = {
                ...scaffolded(["app"]).workspace,
                "..odd/package.json": pkg("odd"),
                "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n  - "*"\n',
            };

            suite.expectParity({ workspace: files }, []);
        });

        // Neither side lists a symbolic link as a project, so the link and its target are left as they are.
        it("leaves a symbolic link to a project alone", () => {
            expect.hasAssertions();

            const result = suite.expectParity(scaffolded(["app"], { "elsewhere/package.json": pkg("elsewhere") }), [], {}, {
                prepare: (side) => {
                    symlinkSync("../elsewhere", join(side.root, "packages", "linked"));
                },
            });

            expect(result.stdout).toBe("Pruned 2 unfocused project(s)\n");
        });

        it("leaves a directory without a project alone", () => {
            expect.hasAssertions();

            suite.expectParity(scaffolded(["app"], { "packages/docs/readme.md": "x" }), []);
        });

        it("answers with a literal vis.config, and applies its projectIgnore", () => {
            expect.hasAssertions();

            suite.expectParity(scaffolded(["app"], { "vis.config.ts": "export default { sponsor: { enabled: false } };\n" }), []);
            suite.expectParity(scaffolded(["app"], { "vis.config.ts": 'export default { projectIgnore: ["packages/lib"] };\n' }), []);
        });

        it.each([...SHORT_COLOUR_ENVIRONMENTS, { COLUMNS: "20" }, { NODE_ENV: "production" }])("prints the same in %j", (environment) => {
            expect.hasAssertions();

            suite.expectParity(scaffolded(), [], environment);
        });
    });

    describe("handed to Node", () => {
        it("without a manifest", () => {
            expect.hasAssertions();

            decline({ workspace: { "packages/lib/package.json": pkg("lib") } }, []);
        });

        it("with a manifest that Node cannot read as one", () => {
            expect.hasAssertions();

            for (const text of ["{ not json", "null", "[]", '{"focus":[]}', '{"projects":"app"}', '{"projects":{}}', ""]) {
                decline({ workspace: { ...scaffolded().workspace, [MANIFEST]: text } }, []);
            }
        });

        it("with a manifest that is a directory", () => {
            expect.hasAssertions();

            decline({ workspace: { ".vis/docker/vis-docker-manifest.json/.keep": "", "packages/lib/package.json": pkg("lib") } }, []);
        });

        it("outside CI", () => {
            expect.hasAssertions();

            decline(scaffolded(), [], {}, { ci: false });
        });

        // Node's output here is plain, but the binary keeps the gate of the commands next to it: any of these settings is Node's.
        it.each([{ DEBUG: "1" }, { CEREBRO_OUTPUT_LEVEL: "16" }, { NODE_ENV: "test" }, { NODE_ENV: "debug" }, { PAIL_LOG_LEVEL: "error" }])("with %j", (environment) => {
            expect.hasAssertions();

            decline(scaffolded(), [], environment);
        });

        it("with a flag or a value the binary does not read", () => {
            expect.hasAssertions();

            for (const args of [["--context"], ["--context="], ["--context=a", "--context=b"], ["--context=/abs"], ["--context=a//b"], ["--context=a/"], ["--context=-x"], ["--unknown"], ["extra"], ["--no-context"]]) {
                decline(scaffolded(), args);
            }
        });

        it("with a vis.config that is not a literal, or that changes the projects", () => {
            expect.hasAssertions();

            decline(scaffolded(["app"], { "vis.config.ts": "export default { ...process.env.X };\n" }), []);
            decline(scaffolded(["app"], { "vis.config.ts": 'export default { python: { discover: true } };\n' }), []);
            decline(scaffolded(["app"], { "vis.config.ts": 'export default { runtime: "node" };\n' }), []);
        });

        it("in a workspace of another kind", () => {
            expect.hasAssertions();

            decline(scaffolded(["app"], { "Cargo.toml": '[workspace]\nmembers = []\n' }), []);
            decline(scaffolded(["app"], { "project.json": '{"name":"root"}\n' }), []);
            decline(scaffolded(["app"], { "pnpm-workspace.yaml": 'packages:\n  - "packages/!(lib)"\n' }), []);
        });

        it("with a project that has no name, a project.json or an overlay", () => {
            expect.hasAssertions();

            decline(scaffolded(["app"], { "packages/anon/package.json": "{}\n" }), []);
            decline(scaffolded(["app"], { "packages/lib/project.json": '{"name":"renamed"}\n' }), []);
            decline(scaffolded(["app"], { "packages/lib/vis.task.ts": "export default { tasks: {} };\n" }), []);
        });

        it("with a project directory it cannot remove", () => {
            expect.hasAssertions();

            decline(scaffolded(), [], {}, {
                prepare: (side) => {
                    locked.push(join(side.root, "packages", "lib", "src"));
                    chmodSync(join(side.root, "packages", "lib", "src"), 0o555);
                },
            });
        });
    });
});
