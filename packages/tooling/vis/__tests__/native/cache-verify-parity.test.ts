import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

import { Cache } from "@visulima/task-runner";
import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";

import { SHORT_COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Fixture, Side } from "./destructive-parity-harness";
import { DestructiveSuite, normalized, snapshot } from "./destructive-parity-harness";
import { hasPython, runWithTerminalStdin } from "./stdin-terminal";
import type { Files, Result } from "./workspace-parity-harness";
import { binary, nodeEntry, withoutFirstRunWarning } from "./workspace-parity-harness";

/**
 * `vis cache verify` exists twice: the Node handler (`src/commands/cache/verify.ts`, `handler.ts`, with the task runner's
 * `Cache`) and the native path (`native/cli/src/cache_verify.rs`). It restores an entry into a temporary directory and
 * reads the live workspace, and the restore writes lock files into the cache directory, so every case runs both sides on
 * identical throwaway workspaces and compares stdout, stderr, the exit status and the whole state left on disk.
 *
 * The entries are written by the task runner's own `Cache.put` from a source workspace, and the live files are given the
 * source's modes and times (whole seconds) unless a case changes them, so the drift each case expects is the only drift.
 *
 * The restore takes one lock file per destination, named by a hash of the path of its temporary workspace, so the lock
 * files under `.outputs-locks` differ between any two runs. The comparison keeps the directory and drops what is in it.
 * A run the binary hands to Node must do so before it prints or writes anything, so there the disk is compared as it is.
 */

const suite = new DestructiveSuite(["cache", "verify"]);

/** Cache directories a case made read-only, made writable again after it so the temporary workspaces can be removed. */
const locked: string[] = [];

const TASK = "@scope/app:build";
const HASH = "0123456789abcdef";
const CACHE = "node_modules/.cache/vis";
const SECOND = 1_700_000_000;

/** A file of an entry or of the live workspace: content, a mode and a time in (possibly fractional) seconds. */
interface Source {
    content: string;
    mode?: number;
    mtime?: number;
}

const file = (content: string, extra: Omit<Source, "content"> = {}): Source => {
    return { content, ...extra };
};

const progress = { counter: 0, scratch: "" };

const place = (root: string, files: Record<string, Source>): void => {
    for (const [path, source] of Object.entries(files)) {
        mkdirSync(dirname(join(root, path)), { recursive: true });
        writeFileSync(join(root, path), source.content);
        chmodSync(join(root, path), source.mode ?? 0o644);
        utimesSync(join(root, path), source.mtime ?? SECOND, source.mtime ?? SECOND);
    }
};

const readTree = (directory: string, prefix: string, out: Files = {}): Files => {
    for (const item of readdirSync(directory, { withFileTypes: true })) {
        const path = join(directory, item.name);
        const key = `${prefix}/${item.name}`;

        if (item.isDirectory()) {
            readTree(path, key, out);
        } else {
            out[key] = readFileSync(path);
        }
    }

    return out;
};

interface EntryOptions {
    /** Empty directories of the source workspace. */
    directories?: string[];
    files: Record<string, Source>;
    hash?: string;
    outputs: string[];
    /** Where the cache directory is, relative to the workspace root. */
    prefix?: string;
    taskId?: string;
}

/** A cache directory holding one entry for the task, written by the task runner, as the files to place in a workspace. */
const buildEntry = async (options: EntryOptions): Promise<Files> => {
    progress.counter += 1;

    const source = join(progress.scratch, `source-${String(progress.counter)}`);
    const cacheDirectory = join(source, "cache");
    const hash = options.hash ?? HASH;

    mkdirSync(source, { recursive: true });
    place(source, options.files);

    for (const directory of options.directories ?? []) {
        mkdirSync(join(source, directory), { recursive: true });
        utimesSync(join(source, directory), SECOND, SECOND);
    }

    const cache = new Cache({ cacheDirectory, workspaceRoot: source });

    await cache.put(hash, "", options.outputs, 0);
    await cache.setTaskIndex(options.taskId ?? TASK, hash);

    return readTree(cacheDirectory, options.prefix ?? CACHE);
};

const without = (files: Files, path: string): Files => Object.fromEntries(Object.entries(files).filter(([name]) => name !== path));

/**
 * The workspace of a case: the entry, and the live files with their modes and times set on both sides. `directories` are
 * live paths that exist only because of a file inside them; their times are set too, as the clock differs per side.
 */
const workspace = (entry: Files, live: Record<string, Source>, directories: string[] = []): { fixture: Fixture; prepare: (side: Side) => void } => {
    const files: Files = { ...entry };

    for (const [path, source] of Object.entries(live)) {
        files[path] = source.content;
    }

    return {
        fixture: { workspace: files },
        prepare: (side) => {
            for (const [path, source] of Object.entries(live)) {
                chmodSync(join(side.root, path), source.mode ?? 0o644);
                utimesSync(join(side.root, path), source.mtime ?? SECOND, source.mtime ?? SECOND);
            }

            for (const directory of directories) {
                utimesSync(join(side.root, directory), SECOND, SECOND);
            }
        },
    };
};

/** What a run leaves on disk, without what is in `.outputs-locks` (see the header). */
const settled = (side: Side): Record<string, Record<string, string>> => {
    const state = snapshot(side);

    return Object.fromEntries(
        Object.entries(state).map(([area, tree]) => [area, Object.fromEntries(Object.entries(tree).filter(([path]) => !path.includes(".outputs-locks/")))]),
    );
};

const environmentOf = (side: Side, extra: Record<string, string>): Record<string, string> => {
    return { HOME: side.home, ...extra };
};

/** The native side must answer, and leave the same disk and output as Node. */
const expectParity = (
    built: { fixture: Fixture; prepare: (side: Side) => void },
    args: string[],
    extra: Record<string, string> = {},
    cwd = "",
    ci = true,
): Result => {
    const { native, node } = suite.sides(built.fixture, cwd);

    for (const side of [native, node]) {
        built.prepare(side);
    }

    const nodeResult = suite.harness.runNode(args, node.workspace, environmentOf(node, extra), ci);
    const nativeResult = suite.harness.runNative(args, native.workspace, environmentOf(native, extra), ci);
    // Outside CI Node also prints the first-run warning of a root with no config, which the binary leaves out.
    const expected = normalized(nodeResult, node);

    expect(nativeResult.status, `native stderr: ${nativeResult.stderr}`).not.toBe(70);
    expect(normalized(nativeResult, native)).toStrictEqual(ci ? expected : withoutFirstRunWarning(expected));
    expect(settled(native)).toStrictEqual(settled(node));

    return nativeResult;
};

/**
 * The native side must decline before it prints or writes anything (the disk is compared exactly, locks included), and the
 * hand-off must match Node.
 */
const expectHandover = (built: { fixture: Fixture; prepare: (side: Side) => void }, args: string[], extra: Record<string, string> = {}): Result => {
    const { native, node } = suite.sides(built.fixture);
    const { native: probe } = suite.sides(built.fixture);

    locked.push(...[native, node, probe].map((side) => join(side.root, CACHE)));

    for (const side of [native, node, probe]) {
        built.prepare(side);
    }

    const before = snapshot(probe);
    const declined = suite.harness.runNative(args, probe.workspace, environmentOf(probe, extra));

    expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
    expect(declined.stdout, "a declined run prints nothing").toBe("");
    expect(snapshot(probe), "a declined run must not touch the disk").toStrictEqual(before);

    const nodeResult = suite.harness.runNode(args, node.workspace, environmentOf(node, extra));
    const delegated = suite.harness.runNative(
        args,
        native.workspace,
        environmentOf(native, { ...extra, VIS_FALLBACK_ENTRY: nodeEntry, VIS_NODE: process.execPath }),
    );

    expect(normalized(delegated, native)).toStrictEqual(normalized(nodeResult, node));
    expect(settled(native)).toStrictEqual(settled(node));

    return delegated;
};

/** A workspace without a cache. */
const none = workspace({}, {});

const JSON_ARGS = [TASK, "--format", "json"];

const parsed = (result: Result): Record<string, unknown> => JSON.parse(result.stdout) as Record<string, unknown>;

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis cache verify: native vs Node", () => {
    // Entries the cases share, written once.
    const entries: Record<string, Files> = {};

    const dist = {
        "packages/app/dist/a.js": file("export const a = 1;\n"),
        "packages/app/dist/bin/run.sh": file("#!/bin/sh\necho hi\n", { mode: 0o755 }),
        "packages/app/dist/nested/deep/b.js": file("b\n"),
    };

    beforeAll(async () => {
        progress.scratch = mkdtempSync(join(tmpdir(), "vis-cache-verify-parity-"));
        suite.setup("vis-cache-verify-parity-");

        entries["dist"] = await buildEntry({ files: dist, outputs: ["packages/app/dist"] });
        entries["ordering"] = await buildEntry({
            files: Object.fromEntries(["B.js", "a.js", "a-b.js", "a_b.js", "a b.js", "Ab.js", ".dot.js", "@at.js", "~t.js", "#h.js", "x+y.js", "x=y.js", "10.js", "9.js", "sub/z.js", "Sup/y.js", "sub2/x.js"].map((name) => [`packages/app/dist/${name}`, file(`${name}\n`)])),
            outputs: ["packages/app/dist"],
        });
        entries["empty-directory"] = await buildEntry({
            directories: ["packages/app/empty"],
            files: { "packages/app/dist/a.js": file("a\n") },
            outputs: ["packages/app/dist", "packages/app/empty"],
        });
        entries["only-empty-directory"] = await buildEntry({
            directories: ["packages/app/empty"],
            files: {},
            outputs: ["packages/app/empty"],
        });
        entries["empty-file"] = await buildEntry({ files: { "packages/app/dist/.nojekyll": file("") }, outputs: ["packages/app/dist"] });
        entries["no-outputs"] = await buildEntry({ files: {}, outputs: [] });
        entries["custom"] = await buildEntry({ files: dist, outputs: ["packages/app/dist"], prefix: "custom-cache" });
        entries["format-characters"] = await buildEntry({
            files: Object.fromEntries(["100%s.txt", "a%d.js", "{x}.js", "$1.js", "50%.js"].map((name) => [`packages/app/dist/${name}`, file(`${name}\n`)])),
            outputs: ["packages/app/dist"],
        });
        entries["non-ascii"] = await buildEntry({ files: { "packages/app/dist/a.js": file("a\n"), "packages/app/dist/caf\u00E9.js": file("x\n") }, outputs: ["packages/app/dist"] });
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
        rmSync(progress.scratch, { force: true, recursive: true });
    });

    // Outside CI, off a terminal, where Node would not stop at its first-run prompt, Node prints what it prints in CI plus, for a root with no
    // config, one warning on stderr, which the binary leaves out (plan 025, decision 1b).
    describe("answered natively outside CI", () => {
        it("reports a faithful restore as a table and as JSON", () => {
            expect.hasAssertions();

            const built = workspace(entries["dist"], dist);

            expect(expectParity(built, [TASK], {}, "", false).stdout).toContain("Cache restore is faithful");
            expect(parsed(expectParity(built, JSON_ARGS, {}, "", false))).toMatchObject({ status: "ok", taskId: TASK });
        });

        it("reports drift with the exit status 1, and an unknown task", () => {
            expect.hasAssertions();

            const built = workspace(entries["dist"], { "packages/app/dist/a.js": file("export const a = 2;\n", { mtime: SECOND + 100 }) });

            expect(expectParity(built, [TASK], {}, "", false).status).toBe(1);
            expect(expectParity(built, JSON_ARGS, {}, "", false).status).toBe(1);

            expectParity(none, [TASK], {}, "", false);
        });

        it.each([{ COLUMNS: "40" }, ...SHORT_COLOUR_ENVIRONMENTS])("prints the same table in %j", (environment) => {
            expect.hasAssertions();

            expectParity(workspace(entries["dist"], dist), [TASK], environment, "", false);
        });

        it.skipIf(!hasPython)("hands the run to Node when stdin is a terminal and the root has no config, and answers in CI", () => {
            expect.hasAssertions();

            const { native } = suite.sides(workspace(entries["dist"], dist).fixture);

            workspace(entries["dist"], dist).prepare(native);

            const environment = { HOME: native.home, PATH: process.env["PATH"] ?? "", VIS_NO_UPDATE_CHECK: "1", VIS_PARITY_DECLINE: "1" };

            expect(runWithTerminalStdin([binary as string, "cache", "verify", ...JSON_ARGS], native.workspace, environment).status).toBe(70);
            expect(runWithTerminalStdin([binary as string, "cache", "verify", ...JSON_ARGS], native.workspace, { ...environment, CI: "1" }).status).toBe(0);
        });
    });

    describe("answered natively", () => {
        it("reports a faithful restore as a table", () => {
            expect.hasAssertions();

            const result = expectParity(workspace(entries["dist"], dist), [TASK]);

            expect(result.status).toBe(0);
            expect(result.stdout).toContain("Cache restore is faithful");
            expect(result.stdout).toContain("files:      3");
        });

        it("reports a faithful restore as JSON", () => {
            expect.hasAssertions();

            const result = expectParity(workspace(entries["dist"], dist), JSON_ARGS);

            expect(result.status).toBe(0);
            expect(parsed(result)).toMatchObject({ cachedFileCount: 3, diffs: [], hash: HASH, status: "ok", taskId: TASK });
        });

        it("reports each kind of drift, in a table and in JSON, with the exit status 1", () => {
            expect.hasAssertions();

            const live = {
                "packages/app/dist/a.js": file("export const a = 2;\n", { mtime: SECOND + 100 }),
                "packages/app/dist/bin/run.sh": file("#!/bin/sh\necho hi\n", { mode: 0o644 }),
                "packages/app/dist/nested/deep/b.js": file("b\n", { mtime: SECOND + 3600 }),
            };
            const built = workspace(entries["dist"], live);
            const table = expectParity(built, [TASK]);
            const json = expectParity(built, JSON_ARGS);

            expect(table.status).toBe(1);
            expect(table.stdout).toContain("[CONTENT,MTIME] packages/app/dist/a.js");
            expect(table.stdout).toContain("[MODE] packages/app/dist/bin/run.sh");
            expect(table.stdout).toContain("[MTIME] packages/app/dist/nested/deep/b.js");
            expect(table.stdout).toContain("expected mtime: 2023-11-14T");
            expect(json.status).toBe(1);
            expect(parsed(json)["status"]).toBe("drift");
        });

        it("reports a missing live file, and a live path that is a directory", () => {
            expect.hasAssertions();

            const built = workspace(
                entries["dist"],
                {
                    "packages/app/dist/a.js": file("export const a = 1;\n"),
                    "packages/app/dist/bin/run.sh/inner": file("x"),
                },
                ["packages/app/dist/bin/run.sh"],
            );

            for (const args of [[TASK], JSON_ARGS]) {
                const result = expectParity(built, args);

                expect(result.status).toBe(1);
            }

            expect(expectParity(built, [TASK]).stdout).toContain("[MISSING] packages/app/dist/nested/deep/b.js");
            expect(expectParity(built, [TASK]).stdout).toContain("actual   hash: (unreadable)");
        });

        it("prints a live mtime with a fraction as JavaScript prints it", () => {
            expect.hasAssertions();

            const built = workspace(entries["dist"], {
                ...dist,
                "packages/app/dist/a.js": file("export const a = 1;\n", { mtime: SECOND + 7200.123_456 }),
                "packages/app/dist/nested/deep/b.js": file("b\n", { mtime: SECOND + 10_800.5 }),
            });
            const result = expectParity(built, JSON_ARGS);

            expect(result.stdout).toMatch(/"mtimeMs": \d+\.\d+/);
        });

        it("lists the files in the order localeCompare gives, directories and files together", () => {
            expect.hasAssertions();

            const names = ["B.js", "a.js", "a-b.js", "a_b.js", "a b.js", "Ab.js", ".dot.js", "@at.js", "~t.js", "#h.js", "x+y.js", "x=y.js", "10.js", "9.js", "sub/z.js", "Sup/y.js", "sub2/x.js"];
            const result = expectParity(workspace(entries["ordering"], {}), [TASK]);
            const order = [...result.stdout.matchAll(/\[MISSING\] packages\/app\/dist\/(\S.*)/g)].map((match) => match[1]);

            expect(order).toHaveLength(names.length);
            expect(order).not.toStrictEqual(names);
        });

        it("keeps the empty-directory gap: an empty directory in an entry is restored and never compared", () => {
            expect.hasAssertions();

            const built = workspace(entries["empty-directory"], { "packages/app/dist/a.js": file("a\n") });
            const table = expectParity(built, [TASK]);
            const json = expectParity(built, JSON_ARGS);

            // The empty directory is missing from the workspace and is not drift.
            expect(table.status).toBe(0);
            expect(parsed(json)).toMatchObject({ cachedFileCount: 1, status: "ok" });
        });

        it("reports an entry whose only output is an empty directory as having no outputs", () => {
            expect.hasAssertions();

            for (const args of [[TASK], JSON_ARGS]) {
                const result = expectParity(workspace(entries["only-empty-directory"], {}), args);

                expect(result.status).toBe(0);
            }

            expect(expectParity(workspace(entries["only-empty-directory"], {}), [TASK]).stdout).toContain("has no recorded outputs");
        });

        it("compares an empty file", () => {
            expect.hasAssertions();

            const result = expectParity(workspace(entries["empty-file"], { "packages/app/dist/.nojekyll": file("") }), JSON_ARGS);

            expect(parsed(result)).toMatchObject({ cachedFileCount: 1, status: "ok" });
        });

        it("reports an entry that stored no outputs", () => {
            expect.hasAssertions();

            for (const args of [[TASK], JSON_ARGS]) {
                const result = expectParity(workspace(entries["no-outputs"], {}), args);

                expect(result.status).toBe(0);
            }

            expect(parsed(expectParity(workspace(entries["no-outputs"], {}), JSON_ARGS))).toMatchObject({ diffs: [], status: "no-outputs" });
        });

        it("reports a task that has no entry, on stderr for the table and on stdout for JSON", () => {
            expect.hasAssertions();

            const table = expectParity(none, [TASK]);
            const json = expectParity(none, JSON_ARGS);

            expect(table.status).toBe(1);
            expect(table.stdout).toBe("");
            expect(table.stderr).toContain(`No cached entry found for task "${TASK}"`);
            expect(parsed(json)).toMatchObject({ error: "no-cached-entry", taskId: TASK });
        });

        it("treats an index entry whose entry is incomplete as no entry", () => {
            expect.hasAssertions();

            const incomplete = without(entries["dist"], `${CACHE}/${HASH}/.commit`);

            for (const args of [[TASK], JSON_ARGS]) {
                expect(expectParity(workspace(incomplete, dist), args).status).toBe(1);
            }
        });

        it("treats a task the index does not name as no entry", () => {
            expect.hasAssertions();

            expect(expectParity(workspace(entries["dist"], dist), ["other:build", "--format", "json"]).status).toBe(1);
        });

        it("prints file names that hold format characters as they are", () => {
            expect.hasAssertions();

            const result = expectParity(workspace(entries["format-characters"], {}), [TASK]);

            expect(result.stdout).toContain("[MISSING] packages/app/dist/100%s.txt");
            expect(expectParity(workspace(entries["format-characters"], {}), JSON_ARGS).status).toBe(1);
            expect(expectParity(none, ["100%s:{x}", "--format=table"]).stderr).toContain("100%s:{x}");
        });

        it("resolves the workspace from a project directory below the root", () => {
            expect.hasAssertions();

            const drifted = workspace(entries["dist"], { ...dist, "packages/app/dist/a.js": file("changed\n") });

            expect(expectParity(drifted, [TASK], {}, "packages/app").status).toBe(1);
            expect(expectParity(drifted, JSON_ARGS, {}, "packages/app").status).toBe(1);
        });

        it("takes --cache-dir, --scope and the inline spellings", () => {
            expect.hasAssertions();

            const built = workspace(entries["custom"], dist);

            expect(expectParity(built, [TASK, "--cache-dir", "custom-cache", "--format=json"]).status).toBe(0);
            expect(expectParity(built, ["--cache-dir=custom-cache", TASK, "--scope", "all"]).status).toBe(0);
            expect(expectParity(built, [TASK, "--cache-dir=custom-cache", "--scope=worktree", "--format=table"]).status).toBe(0);
            expect(expectParity(built, [TASK, "--format=json"]).status).toBe(1);
        });

        it("reads the cache directory a literal config names", () => {
            expect.hasAssertions();

            const built = workspace({ ...entries["custom"], "vis.config.ts": 'export default { taskRunner: { cacheDirectory: "custom-cache" } };\n' }, dist);

            expect(expectParity(built, JSON_ARGS).status).toBe(0);
        });

        it("reads the cache directory VIS_CACHE_DIRECTORY names", () => {
            expect.hasAssertions();

            expect(expectParity(workspace(entries["custom"], dist), JSON_ARGS, { VIS_CACHE_DIRECTORY: "custom-cache" }).status).toBe(0);
        });

        it("wraps a message with a long task id as pail does", () => {
            expect.hasAssertions();

            for (const id of [`app:${"x".repeat(80)}`, `${"word-".repeat(20)}:build`]) {
                for (const environment of [{}, { COLUMNS: "60" }]) {
                    expect(expectParity(none, [id], environment).status).toBe(1);

                    expectParity(workspace(entries["no-outputs"], {}), [id], environment);
                }
            }
        });

        it.each([{ COLUMNS: "40" }, { COLUMNS: "200" }, ...SHORT_COLOUR_ENVIRONMENTS])("prints the same table in %j", (environment) => {
            expect.hasAssertions();

            const drifted = workspace(entries["dist"], { ...dist, "packages/app/dist/a.js": file("changed\n") });

            expectParity(workspace(entries["dist"], dist), [TASK], environment);
            expectParity(drifted, [TASK], environment);
            expectParity(none, [TASK], environment);
        });
    });

    describe("handed to Node", () => {
        it("hands over a file name that is not ASCII", () => {
            expect.hasAssertions();

            const built = workspace(entries["non-ascii"], { "packages/app/dist/a.js": file("a\n") });

            expectHandover(built, [TASK]);
            expectHandover(built, JSON_ARGS);
        });

        it("hands over a restore that fails: an archive that is not an archive, and a missing manifest", () => {
            expect.hasAssertions();

            const damaged = { ...entries["dist"], [`${CACHE}/${HASH}/outputs.tar.br`]: Buffer.from("not a brotli stream") };
            const withoutManifest = without(entries["dist"], `${CACHE}/${HASH}/outputs-manifest.json`);

            for (const entry of [damaged, withoutManifest]) {
                expectHandover(workspace(entry, dist), [TASK]);
                expectHandover(workspace(entry, dist), JSON_ARGS);
            }
        });

        it("hands over a task index it cannot read", () => {
            expect.hasAssertions();

            for (const index of ["{ not json", "[]", '"text"']) {
                const built = workspace({ ...entries["dist"], [`${CACHE}/.task-index.json`]: index }, dist);

                expectHandover(built, [TASK]);
                expectHandover(built, JSON_ARGS);
            }
        });

        it("hands over an index hash that is not a plain name", () => {
            expect.hasAssertions();

            for (const hash of ["../0123456789abcdef", "a/b", "a b", ".."]) {
                const built = workspace({ ...entries["dist"], [`${CACHE}/.task-index.json`]: JSON.stringify({ [TASK]: hash }) }, dist);

                expectHandover(built, JSON_ARGS);
            }
        });

        it("hands over a task id that is not plain ASCII", () => {
            expect.hasAssertions();

            expectHandover(none, ["caf\u00E9:build", "--format", "json"]);
            expectHandover(none, ["a b:build", "--format", "json"]);
        });

        it.skipIf(process.getuid?.() === 0)("hands over a cache directory the restore's locks cannot be made in", () => {
            expect.hasAssertions();

            const built = workspace(entries["dist"], dist);
            const locking = {
                fixture: built.fixture,
                prepare: (side: Side) => {
                    built.prepare(side);
                    chmodSync(join(side.root, CACHE), 0o555);
                },
            };

            expectHandover(locking, [TASK]);
            expectHandover(locking, JSON_ARGS);
        });

        it("hands over the shapes it does not know", () => {
            expect.hasAssertions();

            const built = workspace(entries["dist"], dist);

            expectHandover(built, []);
            expectHandover(built, [TASK, "other:build"]);
            expectHandover(built, [TASK, "--format", "yaml"]);
            expectHandover(built, [TASK, "--format=JSON"]);
            expectHandover(built, [TASK, "--scope", "bogus"]);
            expectHandover(built, [TASK, "--format", "json", "--format", "table"]);
            expectHandover(built, [TASK, "--json"]);
        });

        // The command has a positional, so a token it does not declare is its handler's, and the binary never judges it.
        it("hands over a token it does not declare, and the shapes clap reads differently from Node", () => {
            expect.hasAssertions();

            const built = workspace(entries["dist"], dist);

            for (const args of [
                [TASK, "--frobnicate"],
                ["--frobnicate", TASK],
                [TASK, "--formt", "json"],
                [TASK, "--format"],
                [TASK, "--cache-dir="],
                [TASK, "--cache-dir", "-x"],
                [TASK, "--format=json", "other:build"],
                [TASK, "--format", "json", "other:build"],
                ["--", TASK],
                ["-5"],
                [TASK, "--cwd", "."],
                [TASK, "--debug"],
                [TASK, "--frobnicate", "--no-color"],
                [TASK, "--format=json", "--no-color"],
            ]) {
                expectHandover(built, args);
            }
        });

        it("hands over a table in a colour context it cannot decide", () => {
            expect.hasAssertions();

            expectHandover(workspace(entries["dist"], dist), [TASK], { FORCE_COLOR: "1", NO_COLOR: "1" });
        });
    });
});
