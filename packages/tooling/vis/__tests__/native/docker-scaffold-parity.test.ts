import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, readdirSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";

import { SHORT_COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Fixture, Side } from "./destructive-parity-harness";
import { DestructiveSuite, tree } from "./destructive-parity-harness";
import { binary, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis docker scaffold` exists twice: the Node handler (`src/commands/docker/handler.ts`, with `scaffoldDockerContext` in
 * `src/util/docker.ts`) and the native path (`native/cli/src/docker_scaffold.rs`). It clears two directories and writes a tree,
 * so every case runs both sides on identical throwaway workspaces and compares stdout, stderr, the exit status and the whole
 * state left on disk: every path with its type, mode and content (see `destructive-parity-harness.ts`). A run the binary declines
 * must hand the call to Node before it prints, clears or writes anything: the declined run leaves the tree exactly as it was.
 *
 * The binary answers `--no-prune-lockfile` and a root with no lockfile; pruning a lockfile is Node's.
 */

const suite = new DestructiveSuite(["docker", "scaffold"]);

const json = (value: unknown): string => `${JSON.stringify(value, null, 2)}\n`;

const pkg = (name: string, deps: Record<string, string> = {}, extra: Record<string, unknown> = {}): string => json({ dependencies: deps, name, ...extra });

const OUT = ".vis/docker";

/** A workspace where app depends on lib, lib has util as a devDependency, and nothing reaches `other`. */
const graph = (extra: Fixture["workspace"] = {}): Fixture => {
    return {
        workspace: {
            "packages/app/package.json": pkg("app", { lib: "workspace:*" }, { bin: "x.js" }),
            "packages/app/src/index.ts": "export {};\n",
            "packages/lib/package.json": json({ devDependencies: { util: "workspace:*" }, name: "lib" }),
            "packages/lib/src/lib.ts": "export {};\n",
            "packages/other/package.json": pkg("other"),
            "packages/util/package.json": pkg("util"),
            ...extra,
        },
    };
};

const withoutLockfile = (side: Side): void => {
    rmSync(join(side.root, "pnpm-lock.yaml"));
};

/** Directories made read-only by a case; they are made writable again so the scratch directory can be removed. */
const locked: string[] = [];

const lock = (path: string, mode = 0o555): void => {
    locked.push(path);
    chmodSync(path, mode);
};

const native = (fixture: Fixture, args: string[], extra: Record<string, string> = {}, options: { cwd?: string; prepare?: (side: Side) => void } = {}) => suite.expectParity(fixture, args, extra, options);

const decline = (fixture: Fixture, args: string[], extra: Record<string, string> = {}, options: { ci?: boolean; prepare?: (side: Side) => void } = {}): void => {
    suite.expectDelegation(fixture, args, extra, options);
};

/** Every path under `root` that can be listed: a file that cannot be read cannot be hashed, and a directory that cannot be read has no list. A write adds or removes a path. */
const paths = (root: string): string[] => {
    const found: string[] = [];

    for (const entry of readdirSync(root, { withFileTypes: true })) {
        found.push(entry.name);

        if (entry.isDirectory()) {
            try {
                found.push(...paths(join(root, entry.name)).map((name) => `${entry.name}/${name}`));
            } catch {
                // A directory that cannot be listed.
            }
        }
    }

    return found.sort();
};

/**
 * The native side must decline and leave the tree as it was. Node is not run: it copies a link as a link to an absolute path, which
 * differs between the two sides, and it blocks on a pipe.
 */
const declinedAlone = (fixture: Fixture, args: string[], prepare: (side: Side) => void): void => {
    const { native: side } = suite.sides(fixture);

    prepare(side);

    const before = paths(side.root);
    const run = suite.harness.runNative(args, side.root, { HOME: side.home });

    expect(run.status, `stdout: ${run.stdout}`).toBe(70);
    expect(run.stdout, "a declined run prints nothing").toBe("");
    expect(paths(side.root), "a declined run must not touch the disk").toStrictEqual(before);
};

const KEEP = ["--no-prune-lockfile"];

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis docker scaffold: native vs Node", () => {
    beforeAll(() => {
        suite.setup("vis-docker-scaffold-parity-");
    });

    afterEach(() => {
        for (const path of locked.splice(0)) {
            if (existsSync(path)) {
                chmodSync(path, 0o755);
            }
        }
    });

    afterAll(() => {
        suite.teardown();
    });

    describe("answered natively", () => {
        it("scaffolds the focus closure and copies the lockfile verbatim with --no-prune-lockfile", () => {
            expect.hasAssertions();

            const result = native(graph(), ["--focus=app", ...KEEP]);

            expect(result.stdout).toMatch(/^Scaffolded 3 project\(s\) into .*\/\.vis\/docker\nFocus closure: app, lib, util\n$/);
            expect(result.status).toBe(0);
        });

        it("copies the focus source trees with --include-sources", () => {
            expect.hasAssertions();

            const fixture = graph({
                "packages/app/.hidden": "h",
                "packages/app/deep/er/file.txt": "x",
                "packages/app/node_modules/dep/index.js": "x",
                "packages/app/src/nested/node_modules/x.js": "x",
            });

            native(fixture, ["--focus=app", "--include-sources", ...KEEP], {}, {
                prepare: (side) => {
                    const app = join(side.root, "packages", "app");

                    mkdirSync(join(app, ".git"));
                    writeFileSync(join(app, ".git", "HEAD"), "ref: x\n");
                    mkdirSync(join(app, "empty", "inner"), { recursive: true });
                    symlinkSync("index.ts", join(app, "src", "link.ts"));
                    symlinkSync("../lib", join(app, "linked-dir"));
                    chmodSync(join(app, "src", "index.ts"), 0o755);
                    writeFileSync(join(app, "readonly.txt"), "r");
                    chmodSync(join(app, "readonly.txt"), 0o444);
                },
            });
        });

        it("copies the source tree of each focus project, and only of the focus", () => {
            expect.hasAssertions();

            native(graph(), ["--focus=app,util", "--include-sources", ...KEEP]);
            native(graph(), ["--focus=lib", "--include-sources", ...KEEP]);
        });

        it("takes the focus in any spelling Node reads the same", () => {
            expect.hasAssertions();

            native(graph(), ["--focus", "app", ...KEEP]);
            native(graph(), ["--focus=app,,lib", ...KEEP]);
            native(graph(), ["--focus=app,app", ...KEEP]);
            native(graph(), ["--focus=util,app", ...KEEP]);
            native(graph(), ["--focus=other", ...KEEP]);
            native(graph(), [...KEEP, "--include-sources", "--focus=lib"]);
        });

        it("replaces what an earlier scaffold left and keeps the rest of the directory", () => {
            expect.hasAssertions();

            const fixture = graph({
                [`${OUT}/keep.txt`]: "mine",
                [`${OUT}/sources/stale/file.txt`]: "old",
                [`${OUT}/vis-docker-manifest.json`]: "old\n",
                [`${OUT}/workspace/packages/gone/package.json`]: "{}",
            });

            native(fixture, ["--focus=app", ...KEEP], {}, {
                prepare: (side) => {
                    chmodSync(join(side.root, OUT, "vis-docker-manifest.json"), 0o600);
                },
            });
            // A `sources` directory is cleared even when the run does not write one.
            native(fixture, ["--focus=app", "--include-sources", ...KEEP]);
        });

        it("scaffolds over the output of an earlier scaffold", () => {
            expect.hasAssertions();

            native(graph(), ["--focus=app,other", "--include-sources", ...KEEP], {}, {
                prepare: (side) => {
                    const earlier = spawnSync(binary ?? "", ["docker", "scaffold", "--focus=lib", "--include-sources", ...KEEP], { cwd: side.root, env: { CI: "1", HOME: side.home, PATH: process.env["PATH"] ?? "", VIS_NO_UPDATE_CHECK: "1" } });

                    expect(earlier.status).toBe(0);
                },
            });
        });

        it("reads --out as a path below the root", () => {
            expect.hasAssertions();

            native(graph(), ["--focus=app", "--out=ctx", ...KEEP]);
            native(graph(), ["--focus=app", "--out", "ctx/a/b", ...KEEP]);
            native(graph(), ["--focus=app", "--out=./ctx", ...KEEP]);
            native(graph(), ["--focus=app", "--out=_out", "--include-sources", ...KEEP]);
            native(graph({ "ctx/a/keep": "x" }), ["--focus=app", "--out=ctx/a", ...KEEP]);
        });

        it("scaffolds from a project directory, into the workspace root", () => {
            expect.hasAssertions();

            native(graph(), ["--focus=app", ...KEEP], {}, { cwd: "packages/lib" });
        });

        it("copies every kind of lockfile as it is, and the root manifests that exist", () => {
            expect.hasAssertions();

            const files = {
                ".npmrc": "registry=x\n",
                "bun.lock": "{}\n",
                "bun.lockb": Buffer.from([0, 1, 2, 255]),
                "npm-shrinkwrap.json": "{}\n",
                "package-lock.json": "{}\n",
                "yarn.lock": "# yarn\n",
            };

            native(graph(files), ["--focus=app", ...KEEP]);
            // The lockfiles of the managers that were not asked for are the same as any other lockfile with pruning off.
            native(graph({ "yarn.lock": "# yarn\n" }), ["--focus=lib", ...KEEP]);
        });

        it("keeps the mode of every file it copies", () => {
            expect.hasAssertions();

            native(graph(), ["--focus=app", "--include-sources", ...KEEP], {}, {
                prepare: (side) => {
                    chmodSync(join(side.root, "pnpm-lock.yaml"), 0o600);
                    chmodSync(join(side.root, "package.json"), 0o640);
                    chmodSync(join(side.root, "packages", "app", "package.json"), 0o755);
                    chmodSync(join(side.root, "packages", "lib", "package.json"), 0o400);
                },
            });
        });

        it("follows dependencies, devDependencies and peerDependencies, and ignores the rest", () => {
            expect.hasAssertions();

            const fixture = graph({
                "packages/app/package.json": json({
                    dependencies: { external: "1", lib: "workspace:*" },
                    devDependencies: { other: "workspace:*" },
                    name: "app",
                    optionalDependencies: { util: "workspace:*" },
                }),
                "packages/lib/package.json": json({ name: "lib", peerDependencies: { app: "workspace:*" } }),
            });

            native(fixture, ["--focus=app", ...KEEP]);
            native(fixture, ["--focus=lib", ...KEEP]);
        });

        it("keeps a scoped name and sorts the closure by name", () => {
            expect.hasAssertions();

            const fixture = graph({
                "packages/app/package.json": pkg("@scope/app", { "@scope/b": "1", a: "1", Zed: "1" }),
                "packages/b/package.json": pkg("@scope/b"),
                "packages/lib/package.json": pkg("a"),
                "packages/util/package.json": pkg("Zed"),
            });

            native(fixture, ["--focus=@scope/app", ...KEEP]);
        });

        it("prints a long closure on one line", () => {
            expect.hasAssertions();

            const names = Array.from({ length: 30 }, (_value, index) => `package-with-a-long-name-${index}`);
            const files: Record<string, string> = { "packages/app/package.json": pkg("app", Object.fromEntries(names.map((name) => [name, "1"]))) };

            for (const name of names) {
                files[`packages/${name}/package.json`] = pkg(name);
            }

            native({ workspace: files }, ["--focus=app", ...KEEP]);
            native({ workspace: files }, ["--focus=app", ...KEEP], { COLUMNS: "20" });
        });

        it("answers with a literal vis.config, copies it and applies its projectIgnore", () => {
            expect.hasAssertions();

            native(graph({ "vis.config.ts": "export default { sponsor: { enabled: false } };\n" }), ["--focus=app", ...KEEP]);
            native(graph({ "vis.config.ts": 'export default { projectIgnore: ["packages/other"] };\n' }), ["--focus=app", ...KEEP]);
        });

        it("keeps a project whose directory differs from its name", () => {
            expect.hasAssertions();

            native(graph({ "packages/app-dir/package.json": pkg("renamed", { lib: "1" }) }), ["--focus=renamed", ...KEEP]);
        });

        it("makes the directory of a project that has no manifest of the kind Node looks for", () => {
            expect.hasAssertions();

            native(graph(), ["--focus=util", ...KEEP]);
        });

        it("does not look at a source tree it is not asked to copy", () => {
            expect.hasAssertions();

            native(graph({ "packages/app/é.ts": "x" }), ["--focus=app", ...KEEP]);
            native(graph({ "packages/app/src/ü/a.ts": "x" }), ["--focus=app", ...KEEP]);
        });

        it("answers an unknown option or word with Node's error and leaves the tree alone", () => {
            expect.hasAssertions();

            for (const args of [["--focus=app", "--bogus"], ["--focus=app", "extra"], ["--focus=app", "--bogus", "--out=x"], ["--no-include-sources"], ["--bogus"], ["--focus=app", "--"], ["--focus=app", "--", "--no-prune-lockfile"]]) {
                const result = native(graph(), args);

                expect(result.status).toBe(1);
                expect(result.stdout).toBe("");
                expect(result.stderr).toContain("Found unknown");
            }
        });

        it.each([...SHORT_COLOUR_ENVIRONMENTS, { COLUMNS: "20" }, { NODE_ENV: "production" }])("prints the same in %j", (environment) => {
            expect.hasAssertions();

            native(graph(), ["--focus=app", ...KEEP], environment);
            native(graph(), ["--focus=app", "--bogus"], environment);
        });
    });

    describe("handed to Node, before anything is cleared or written", () => {
        it("with a lockfile to prune", () => {
            expect.hasAssertions();

            decline(graph(), ["--focus=app"]);
            decline(graph(), ["--focus=app", "--include-sources"]);
            decline(graph(), ["--focus=app", "--prune-lockfile"]);

            for (const lockfile of ["bun.lock", "bun.lockb", "npm-shrinkwrap.json", "package-lock.json", "yarn.lock"]) {
                decline(graph({ [lockfile]: "{}\n" }), ["--focus=app"]);
            }
        });

        // The binary finds a workspace root by its pnpm lockfile, so a root with none is Node's whole, pruning or not.
        it("with no lockfile at all", () => {
            expect.hasAssertions();

            decline(graph(), ["--focus=app"], {}, { prepare: withoutLockfile });
            decline(graph(), ["--focus=app", ...KEEP], {}, { prepare: withoutLockfile });
        });

        it("with --no-prune-lockfile and then --prune-lockfile", () => {
            expect.hasAssertions();

            decline(graph(), ["--focus=app", "--no-prune-lockfile", "--prune-lockfile"]);
        });

        it("without a focus, or with one that names no project", () => {
            expect.hasAssertions();

            for (const args of [[], ["--focus="], ["--focus=,"], ["--focus=nope"], ["--focus=app,nope"], ["--focus=constructor"], ["--focus=toString"], ["--focus=APP"], ["--focus=packages/app"]]) {
                decline(graph(), [...args, ...KEEP]);
            }
        });

        it("with a flag or a value the binary does not read", () => {
            expect.hasAssertions();

            for (const args of [
                ["--focus"],
                ["--focus=app", "--focus=lib"],
                ["--focus=app", "--out"],
                ["--focus=app", "--out="],
                ["--focus=app", "--out=/abs"],
                ["--focus=app", "--out=a//b"],
                ["--focus=app", "--out=a/"],
                ["--focus=app", "--out=a/../b"],
                ["--focus=app", "--out=-x"],
                ["--focus=app", "--out=5"],
                ["--focus=app", "--out=.5"],
                ["--focus=app", String.raw`--out=a\b`],
                ["--focus=app", "--out=."],
                ["--focus=app", "--include-sources=false"],
                ["--focus=app", "--include-sources", "--include-sources"],
                ["--focus=a b"],
                ["--focus=app", "--cwd", "."],
                ["--focus=app", "--debug"],
                ["--focus=app", "--quiet"],
                ["--focus=app", "--bogus", "--debug"],
            ]) {
                decline(graph(), [...args, ...KEEP]);
            }
        });

        it("with an output directory that overlaps a project or that is not a plain directory", () => {
            expect.hasAssertions();

            for (const out of ["packages", "packages/app", "packages/app/out", "packages/other/x", ".git/x", "node_modules/x", "a/node_modules"]) {
                decline(graph(), ["--focus=app", `--out=${out}`, "--include-sources", ...KEEP]);
            }

            decline(graph({ "ctx/file": "x" }), ["--focus=app", "--out=ctx/file", ...KEEP]);
            decline(graph({ "ctx/file": "x" }), ["--focus=app", "--out=ctx/file/x", ...KEEP]);
            decline(graph(), ["--focus=app", "--out=linked", ...KEEP], {}, { prepare: (side) => { symlinkSync("elsewhere", join(side.root, "linked")); mkdirSync(join(side.root, "elsewhere")); } });
            decline(graph(), ["--focus=app", "--out=linked/x", ...KEEP], {}, { prepare: (side) => { mkdirSync(join(side.root, "elsewhere")); symlinkSync("elsewhere", join(side.root, "linked")); } });
        });

        it("with a directory it would clear that is not a plain directory, or cannot be emptied", () => {
            expect.hasAssertions();

            decline(graph({ [`${OUT}/workspace`]: "a file" }), ["--focus=app", ...KEEP]);
            decline(graph({ [`${OUT}/sources`]: "a file" }), ["--focus=app", ...KEEP]);
            decline(graph(), ["--focus=app", ...KEEP], {}, { prepare: (side) => { mkdirSync(join(side.root, OUT), { recursive: true }); symlinkSync("../../packages/lib", join(side.root, OUT, "workspace")); } });
            decline(graph({ [`${OUT}/workspace/a/b.txt`]: "x" }), ["--focus=app", ...KEEP], {}, { prepare: (side) => { lock(join(side.root, OUT, "workspace", "a")); } });
            decline(graph({ [`${OUT}/sources/a/b.txt`]: "x" }), ["--focus=app", ...KEEP], {}, { prepare: (side) => { lock(join(side.root, OUT, "sources", "a")); } });
            decline(graph({ [`${OUT}/keep.txt`]: "x" }), ["--focus=app", ...KEEP], {}, { prepare: (side) => { lock(join(side.root, OUT)); } });
        });

        it("with a manifest to replace that is not a plain file", () => {
            expect.hasAssertions();

            decline(graph({ [`${OUT}/vis-docker-manifest.json/.keep`]: "" }), ["--focus=app", ...KEEP]);
            decline(graph(), ["--focus=app", ...KEEP], {}, { prepare: (side) => { mkdirSync(join(side.root, OUT), { recursive: true }); symlinkSync("../../package.json", join(side.root, OUT, "vis-docker-manifest.json")); } });
        });

        it("with a root manifest or a lockfile that is not a plain file", () => {
            expect.hasAssertions();

            decline(graph({ ".npmrc/inner": "x" }), ["--focus=app", ...KEEP]);
            declinedAlone(graph(), ["--focus=app", ...KEEP], (side) => { symlinkSync("package.json", join(side.root, ".npmrc")); });
            declinedAlone(graph(), ["--focus=app", ...KEEP], (side) => { symlinkSync("missing", join(side.root, ".npmrc")); });
            declinedAlone(graph({ "yarn.lock": "" }), ["--focus=app", ...KEEP], (side) => { rmSync(join(side.root, "yarn.lock")); symlinkSync("package.json", join(side.root, "yarn.lock")); });
            decline(graph({ "yarn.lock/inner": "x" }), ["--focus=app", ...KEEP]);
            declinedAlone(graph({ ".npmrc": "x\n" }), ["--focus=app", ...KEEP], (side) => { chmodSync(join(side.root, ".npmrc"), 0o000); });
        });

        it("with a manifest of a project that is not a plain file", () => {
            expect.hasAssertions();

            declinedAlone(graph(), ["--focus=app", ...KEEP], (side) => { symlinkSync("package.json", join(side.root, "packages", "lib", "project.json")); });
            declinedAlone(graph(), ["--focus=app", ...KEEP], (side) => { chmodSync(join(side.root, "packages", "util", "package.json"), 0o000); });
        });

        it("with a source tree it does not copy as Node does", () => {
            expect.hasAssertions();

            const sources = ["--focus=app", "--include-sources", ...KEEP];

            decline(graph({ "packages/app/é.ts": "x" }), sources);
            decline(graph({ "packages/app/src/ü/a.ts": "x" }), sources);
            decline(graph(), sources, {}, { prepare: (side) => { chmodSync(join(side.root, "packages", "app", "src", "index.ts"), 0o4755); } });
            declinedAlone(graph(), sources, (side) => { chmodSync(join(side.root, "packages", "app", "src", "index.ts"), 0o000); });
            declinedAlone(graph(), sources, (side) => { lock(join(side.root, "packages", "app", "src"), 0o000); });
            declinedAlone(graph(), sources, (side) => { spawnSync("mkfifo", [join(side.root, "packages", "app", "pipe")]); });
            // A manifest of the project that cannot be read.
            declinedAlone(graph(), sources, (side) => { chmodSync(join(side.root, "packages", "app", "package.json"), 0o000); });
        });

        it("outside CI", () => {
            expect.hasAssertions();

            decline(graph(), ["--focus=app", ...KEEP], {}, { ci: false });
        });

        // Node's output here is plain, but the binary keeps the gate of the commands next to it: any of these settings is Node's.
        it.each([{ DEBUG: "1" }, { CEREBRO_OUTPUT_LEVEL: "16" }, { NODE_ENV: "test" }, { NODE_ENV: "debug" }, { PAIL_LOG_LEVEL: "error" }])("with %j", (environment) => {
            expect.hasAssertions();

            decline(graph(), ["--focus=app", ...KEEP], environment);
        });

        it("with focus projects of which one holds the other", () => {
            expect.hasAssertions();

            const nested = graph({
                "packages/app/sub/package.json": pkg("sub"),
                "packages/app/sub/readonly.txt": "r",
                "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n  - "packages/app/*"\n',
            });

            decline(nested, ["--focus=app,sub", "--include-sources", ...KEEP]);
            // The same workspace is the binary's when the trees do not overlap.
            native(nested, ["--focus=app", ...KEEP]);
        });

        it("with a focus named twice and sources to copy, whose files take another mode the second time", () => {
            expect.hasAssertions();

            decline(graph(), ["--focus=app,app", "--include-sources", ...KEEP], {}, { prepare: (side) => { chmodSync(join(side.root, "packages", "app", "src", "index.ts"), 0o664); } });
        });

        it("with an output directory named like a root file Node copies", () => {
            expect.hasAssertions();

            for (const out of ["yarn.lock", "YARN.LOCK/x", ".npmrc", "package.json", "vis.config.ts"]) {
                decline(graph(), ["--focus=app", `--out=${out}`, ...KEEP]);
            }
        });

        it("with a name in the source tree that has a backslash", () => {
            expect.hasAssertions();

            decline(graph({ "packages/app/src/a\\b.txt": "x" }), ["--focus=app", "--include-sources", ...KEEP]);
        });

        it("with an output directory below a link that leads into a project", () => {
            expect.hasAssertions();

            declinedAlone(graph(), ["--focus=app", "--include-sources", "--out=real/app/ctx", ...KEEP], (side) => {
                renameSync(join(side.root, "packages"), join(side.root, "real"));
                symlinkSync("real", join(side.root, "packages"));
            });
        });

        it("with an output directory that differs from a project only in case", () => {
            expect.hasAssertions();

            decline(graph(), ["--focus=app", "--out=Packages/app/out", "--include-sources", ...KEEP]);
        });

        it("with a vis.config that is not a literal, or that changes the projects", () => {
            expect.hasAssertions();

            decline(graph({ "vis.config.ts": "export default { ...process.env.X };\n" }), ["--focus=app", ...KEEP]);
            decline(graph({ "vis.config.ts": "export default { python: { discover: true } };\n" }), ["--focus=app", ...KEEP]);
            decline(graph({ "vis.config.ts": 'export default { runtime: "node" };\n' }), ["--focus=app", ...KEEP]);
        });

        it("in a workspace of another kind", () => {
            expect.hasAssertions();

            decline(graph({ "Cargo.toml": "[workspace]\nmembers = []\n" }), ["--focus=app", ...KEEP]);
            decline(graph({ "project.json": '{"name":"root"}\n' }), ["--focus=app", ...KEEP]);
            decline(graph({ "pnpm-workspace.yaml": 'packages:\n  - "packages/!(lib)"\n' }), ["--focus=app", ...KEEP]);
        });

        it("with projects whose names clash, or that carry a project.json or an overlay", () => {
            expect.hasAssertions();

            decline(graph({ "packages/other/package.json": pkg("util") }), ["--focus=app", ...KEEP]);
            decline(graph({ "packages/lib/project.json": '{"name":"renamed"}\n' }), ["--focus=app", ...KEEP]);
            decline(graph({ "packages/lib/vis.task.ts": "export default { tasks: {} };\n" }), ["--focus=app", ...KEEP]);
            decline(graph({ "packages/anon/package.json": "{}\n" }), ["--focus=app", ...KEEP]);
        });

        it("with a project name this run would not print", () => {
            expect.hasAssertions();

            decline(graph({ "packages/app/package.json": pkg("app", { "with space": "1" }), "packages/other/package.json": pkg("with space") }), ["--focus=app", ...KEEP]);
            decline(graph({ "packages/app/package.json": pkg("app", { ünï: "1" }), "packages/other/package.json": pkg("ünï") }), ["--focus=app", ...KEEP]);
            decline(graph({ "packages/app/package.json": pkg("app", { "100%": "1" }), "packages/other/package.json": pkg("100%") }), ["--focus=app", ...KEEP]);
        });

        it("hands the stale directories to Node untouched", () => {
            expect.hasAssertions();

            // The tree of an earlier scaffold is as it was when the binary declines.
            decline(graph({ [`${OUT}/sources/old.txt`]: "old", [`${OUT}/vis-docker-manifest.json`]: "old\n", [`${OUT}/workspace/old.txt`]: "old" }), ["--focus=nope", ...KEEP]);
            decline(graph({ [`${OUT}/sources/old.txt`]: "old", [`${OUT}/vis-docker-manifest.json`]: "old\n", [`${OUT}/workspace/old.txt`]: "old" }), ["--focus=app"]);
        });
    });

    describe("the tree it writes", () => {
        it("holds the closure and nothing of the projects it does not reach", () => {
            expect.hasAssertions();

            const { native: side } = suite.sides(graph());
            const run = suite.harness.runNative(["--focus=app", "--include-sources", ...KEEP], side.root, { HOME: side.home });
            const written = Object.keys(tree(join(side.root, OUT)));

            expect(run.status).toBe(0);
            expect(written).toContain("workspace/packages/app/package.json");
            expect(written).toContain("workspace/packages/util/package.json");
            expect(written).toContain("sources/packages/app/src/index.ts");
            expect(written).toContain("vis-docker-manifest.json");
            expect(written.filter((path) => path.includes("other") || path.includes("sources/packages/lib"))).toStrictEqual([]);
        });
    });
});
