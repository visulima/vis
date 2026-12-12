import { spawn, spawnSync } from "node:child_process";
import { closeSync, cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, readlinkSync, realpathSync, rmSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve as resolvePath } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliDecompressSync } from "node:zlib";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

// The addon loader is not an export of the package (the probes are not part of its API), so the suite reaches it by path.
// eslint-disable-next-line import/no-relative-packages
import { nativeRunGlobNodeProven } from "../../../task-runner/index.js";
import { resolveNativeBinary } from "../../bin/resolve-binary.mjs";

/**
 * `vis run &lt;target>` for a task that declares `outputs` and misses the cache: the native binary runs the task, lists the
 * files its outputs name as Node's `resolveOutputs` does and stores them in the cache entry (`miss.rs`, `store_entry`).
 * Each case generates a workspace twice and runs Node in one copy and the binary in the other; stdout (durations
 * masked), stderr, the exit status, `.vis/last-summary.json`, the files the run left and the cache entry (every file; the
 * archive by content, since the mtimes in its headers are the times the task wrote the files) must match, and Node must
 * hit the entry the binary stored and restore what it holds to the tree Node's own entry gives.
 *
 * Every output form the binary does not resolve as Node does must reach Node before the task starts: such a task
 * writes a marker file, which must not exist after the binary handed the run over. A glob is only answered on a Node
 * whose `fs.glob` the binary follows (the cases that need one are skipped on another, and the hand-over for it is
 * checked by naming a version to the binary).
 *
 * The binary's fallback entry is a stub that prints a marker, so a run that quietly delegated is caught: that is what
 * makes each case fail against a binary that does not store outputs (it hands every one of these runs over).
 */

const packageRoot = resolvePath(dirname(fileURLToPath(import.meta.url)), "..", "..");
const binary = resolveNativeBinary(packageRoot);
const nodeEntry = join(packageRoot, "dist", "bin.js");
const marker = "NATIVE-DELEGATED";
const { version } = JSON.parse(readFileSync(join(packageRoot, "package.json"), "utf8")) as { version: string };
const runnable = Boolean(binary) && process.platform !== "win32" && existsSync(nodeEntry);
const globsAreAnswered = nativeRunGlobNodeProven(process.version);

const FORM_REASON = "a declared task output the binary cannot resolve as Node does";
const GLOB_NODE_REASON = "a glob among the declared task outputs on a Node the binary does not follow";
const CONFIG_REASON = "a vis.config with a setting that can change a cached run";

const write = (root: string, file: string, content: string): void => {
    mkdirSync(dirname(join(root, file)), { recursive: true });
    writeFileSync(join(root, file), content);
};

/** Each task appends a line here, outside the files its key covers: the number of lines is the number of runs. */
const RUN_LOG = 'echo ran >> "$INIT_CWD/runs.log"';

const configOf = (outputs: unknown[], extra: Record<string, unknown> = {}): string => `export default { tasks: { build: ${JSON.stringify({ outputs, ...extra })} } };\n`;

/** A pnpm workspace with a fresh install marker, one package per entry of `projects` (each with a `build` script) and `files` written last. */
const generate = (root: string, projects: Record<string, string>, files: Record<string, string> = {}): string => {
    write(root, "package.json", JSON.stringify({ name: "root", private: true }, undefined, 2));
    write(root, "pnpm-workspace.yaml", 'packages:\n  - "packages/*"\n');
    write(root, "pnpm-lock.yaml", "lockfileVersion: '9.0'\n");
    write(root, "node_modules/.modules.yaml", "layoutVersion: 5\n");

    const now = Date.now() / 1000;

    utimesSync(join(root, "pnpm-lock.yaml"), now - 60, now - 60);
    utimesSync(join(root, "node_modules/.modules.yaml"), now - 30, now - 30);

    for (const [name, script] of Object.entries(projects)) {
        write(root, `packages/${name}/package.json`, JSON.stringify({ name, scripts: { build: script }, version: "1.0.0" }, undefined, 2));
        write(root, `packages/${name}/src/index.ts`, "export const value = 1;\n");
    }

    for (const [file, content] of Object.entries(files)) {
        write(root, file, content);
    }

    return root;
};

const home = mkdtempSync(join(tmpdir(), "vis-run-store-home-"));

const baseEnvironment = (extra: Record<string, string> = {}): Record<string, string> => {
    const env: Record<string, string> = { CI: "1", HOME: home, PATH: process.env["PATH"] ?? "" };
    const encoding = process.env["__CF_USER_TEXT_ENCODING"];

    if (encoding !== undefined) {
        env["__CF_USER_TEXT_ENCODING"] = encoding;
    }

    return { ...env, ...extra };
};

/** Durations and times, which differ from run to run, and a nanosecond clock reading a task wrote. */
const mask = (text: string): string =>
    text
        .replaceAll(/\(\d+ (?:h|ms|[ms])(?: \d+ (?:h|ms|[ms]))?\)/g, "(N)")
        .replaceAll(/Took \d+ (?:h|ms|[ms])(?: \d+ (?:h|ms|[ms]))?/g, "Took N")
        .replaceAll(/· \d+\.\ds/g, "· Ns")
        .replaceAll(/\b\d{19}\b/g, "STAMP");

const normaliseSummary = (text: string, byTask = false): string => {
    const summary = JSON.parse(text) as Record<string, unknown> & { tasks: Record<string, unknown>[] };

    if (byTask) {
        summary.tasks.sort((a, b) => String(a.taskId).localeCompare(String(b.taskId)));
    }

    for (const field of ["startTime", "endTime", "id", "duration"]) {
        summary[field] = "MASKED";
    }

    for (const task of summary.tasks) {
        for (const field of ["startTime", "endTime", "duration"]) {
            task[field] = "MASKED";
        }
    }

    return JSON.stringify(summary, undefined, 2);
};

const readSummary = (root: string): string => readFileSync(join(root, ".vis", "last-summary.json"), "utf8");
const cacheDirectory = (root: string): string => join(root, "node_modules", ".cache", "vis");

/** The tar bytes with the checksum and the mtime of each header zeroed, and a clock reading masked. */
const normaliseTar = (compressed: Buffer): string => {
    const tar = brotliDecompressSync(compressed);
    const parts: Buffer[] = [];
    let offset = 0;

    while (offset + 512 <= tar.length) {
        const header = Buffer.from(tar.subarray(offset, offset + 512));

        if (header.every((byte) => byte === 0)) {
            parts.push(header);
            offset += 512;

            continue;
        }

        const size = Number.parseInt(header.toString("utf8", 124, 135).replace(/\0.*$/, "").trim() || "0", 8);
        const length = Math.ceil(size / 512) * 512;

        header.fill(0, 136, 156);
        parts.push(header, tar.subarray(offset + 512, offset + 512 + length));
        offset += 512 + length;
    }

    return mask(Buffer.concat(parts).toString("latin1"));
};

/** Each committed entry of the cache and each of its files: text as it is, an archive by content, with the manifest of the entry. */
const entries = (root: string): { files: [string, string][]; manifest?: string[]; name: string }[] => {
    const directory = cacheDirectory(root);

    if (!existsSync(directory)) {
        return [];
    }

    return readdirSync(directory)
        .filter((name) => /^[\da-f]{32}$/.test(name))
        .toSorted()
        .map((name) => {
            const entry = join(directory, name);
            const manifest = join(entry, "outputs-manifest.json");

            return {
                files: readdirSync(entry)
                    .toSorted()
                    .map((file): [string, string] => {
                        const bytes = readFileSync(join(entry, file));

                        return [file, file === "outputs.tar.br" ? normaliseTar(bytes) : mask(bytes.toString("utf8"))];
                    }),
                name,
                ...(existsSync(manifest) ? { manifest: JSON.parse(readFileSync(manifest, "utf8")) as string[] } : {}),
            };
        });
};

/** Every path under `directory` (links not followed): a file with its mode and content, a link with its target, an empty directory with a trailing `/`. */
const tree = (root: string, directory: string): string[] => {
    const out: string[] = [];
    const walk = (relative: string): void => {
        const absolute = join(root, relative);
        const info = lstatSync(absolute);

        if (info.isSymbolicLink()) {
            out.push(`${relative} -> ${readlinkSync(absolute)}`);
        } else if (info.isDirectory()) {
            const items = readdirSync(absolute).toSorted();

            if (items.length === 0) {
                out.push(`${relative}/`);
            }

            for (const item of items) {
                walk(`${relative}/${item}`);
            }
        } else {
            out.push(`${relative} ${info.mode.toString(8).slice(-3)} ${mask(readFileSync(absolute, "utf8").trim())}`);
        }
    };

    if (existsSync(join(root, directory)) || lstatSync(join(root, directory), { throwIfNoEntry: false })?.isSymbolicLink()) {
        walk(directory);
    }

    return out;
};

/** The files of a workspace (modes and contents, no mtimes) but for `.vis` and `node_modules`. */
const workspaceFiles = (root: string): string[] =>
    readdirSync(root)
        .filter((name) => name !== ".vis" && name !== "node_modules")
        .toSorted()
        .flatMap((name) => tree(root, name));

/** The swap, staging and trash paths a store or a restore leaves behind when it does not clean up. */
const leftovers = (root: string): string[] => {
    const found: string[] = [];
    const walk = (directory: string): void => {
        for (const item of readdirSync(directory, { withFileTypes: true })) {
            if (/\.(?:restoring|old|failed|trash)-|^\.restore-|^\.outputs-stage-|^\.tmp-/.test(item.name)) {
                found.push(join(directory, item.name).slice(root.length));
            }

            if (item.isDirectory()) {
                walk(join(directory, item.name));
            }
        }
    };

    walk(root);

    return found;
};

const runCount = (root: string): number => (existsSync(join(root, "runs.log")) ? readFileSync(join(root, "runs.log"), "utf8").split("\n").filter(Boolean).length : 0);

describe.skipIf(!runnable)("vis run, tasks that miss under declared outputs: native vs Node", { timeout: 120_000 }, () => {
    const paths = { declineLog: "", scratch: "", stub: "" };
    let counter = 0;
    let captures = 0;

    beforeAll(() => {
        paths.scratch = realpathSync(mkdtempSync(join(tmpdir(), "vis-run-store-")));
        paths.stub = join(paths.scratch, "stub.mjs");
        paths.declineLog = join(paths.scratch, "declines.log");

        writeFileSync(paths.stub, `console.log("${marker}");\nprocess.exit(99);\n`);
    });

    afterAll(() => {
        spawnSync("chmod", ["-R", "u+rwX", paths.scratch]);
        rmSync(paths.scratch, { force: true, recursive: true });
        rmSync(home, { force: true, recursive: true });
    }, 180_000);

    const workspace = (projects: Record<string, string>, files: Record<string, string> = {}): string => {
        counter += 1;

        return generate(join(paths.scratch, `w${String(counter)}`), projects, files);
    };

    const copy = (from: string): string => {
        counter += 1;

        const to = join(paths.scratch, `w${String(counter)}`);

        cpSync(from, to, { preserveTimestamps: true, recursive: true, verbatimSymlinks: true });

        return to;
    };

    /** One package `p1` whose `build` runs `script` and counts its runs, under a config whose `tasks.build` has `outputs`. */
    const single = (script: string, outputs: unknown[], files: Record<string, string> = {}, extra: Record<string, unknown> = {}): string =>
        workspace({ p1: `${script} && ${RUN_LOG}` }, { "vis.config.ts": configOf(outputs, extra), ...files });

    /** Runs `command` with stdout and stderr in files, so a large output is complete. */
    const capture = (command: string, argv: string[], options: { cwd: string; env: Record<string, string> }): { status: number | null; stderr: string; stdout: string } => {
        captures += 1;

        const files = { stderr: join(paths.scratch, `stderr-${String(captures)}`), stdout: join(paths.scratch, `stdout-${String(captures)}`) };
        const descriptors = { stderr: openSync(files.stderr, "w"), stdout: openSync(files.stdout, "w") };
        const { status } = spawnSync(command, argv, { ...options, stdio: ["ignore", descriptors.stdout, descriptors.stderr] });

        closeSync(descriptors.stdout);
        closeSync(descriptors.stderr);

        return { status, stderr: readFileSync(files.stderr, "utf8"), stdout: readFileSync(files.stdout, "utf8") };
    };

    const nativeEnvironment = (extra: Record<string, string> = {}): Record<string, string> => {
        return {
            ...baseEnvironment(),
            VIS_DECLINE_LOG: paths.declineLog,
            VIS_FALLBACK_ENTRY: paths.stub,
            VIS_FALLBACK_ENTRY_OVERRIDE: paths.stub,
            VIS_HANDOFF: "launcher",
            VIS_LAUNCHER: "node",
            VIS_NODE: process.execPath,
            VIS_NODE_VERSION: process.version,
            VIS_VERSION: version,
            ...extra,
        };
    };

    const runNode = (cwd: string, args: string[] = ["run", "build"]) => capture(process.execPath, [nodeEntry, ...args], { cwd, env: baseEnvironment() });
    const runNative = (cwd: string, args: string[] = ["run", "build"], extra: Record<string, string> = {}) => capture(binary as string, args, { cwd, env: nativeEnvironment(extra) });

    const takeDeclines = (): string => {
        const text = existsSync(paths.declineLog) ? readFileSync(paths.declineLog, "utf8") : "";

        rmSync(paths.declineLog, { force: true });

        return text;
    };

    const taskOf = (root: string, id = "p1:build") => (JSON.parse(readSummary(root)) as { tasks: { cacheSkipReason?: string; cacheStatus: string; hash: string; taskId: string }[] }).tasks.find((task) => task.taskId === id);

    /**
     * The same fresh workspace through Node and the binary, in two copies, and everything the run prints, writes and
     * leaves must be equal (see the top of the file). With `restore` the paths of each entry's manifest are removed and
     * Node's next run must hit and restore the same tree from both entries.
     */
    const expectParity = (root: string, args: string[] = ["run", "build"], options: { asSet?: boolean; restore?: boolean } = {}) => {
        const { asSet = false, restore = true } = options;
        const nodeRoot = copy(root);
        const nativeRoot = copy(root);
        const node = runNode(nodeRoot, args);
        // The status of the first run, before the restore below runs Node once more in the same copy.
        const first = existsSync(join(nodeRoot, ".vis", "last-summary.json")) ? taskOf(nodeRoot) : undefined;

        takeDeclines();

        const native = runNative(nativeRoot, args);

        expect(takeDeclines()).toBe("");
        expect(native.stdout).not.toContain(marker);

        const text = (value: string, directory: string): string => mask(value.replaceAll(directory, "ROOT"));
        const lines = (value: string, directory: string): string[] => (asSet ? text(value, directory).split("\n").toSorted() : text(value, directory).split("\n"));

        expect(lines(native.stdout, nativeRoot)).toStrictEqual(lines(node.stdout, nodeRoot));
        expect(text(native.stderr, nativeRoot)).toBe(text(node.stderr, nodeRoot));
        expect(native.status).toBe(node.status);

        if (existsSync(join(nodeRoot, ".vis", "last-summary.json"))) {
            expect(normaliseSummary(readSummary(nativeRoot), asSet)).toBe(normaliseSummary(readSummary(nodeRoot), asSet));
        }

        expect(entries(nativeRoot)).toStrictEqual(entries(nodeRoot));
        expect(workspaceFiles(nativeRoot)).toStrictEqual(workspaceFiles(nodeRoot));
        // Node does not wait for the removal of an entry it replaced, so its trash may still be there; the binary waits.
        expect(leftovers(nativeRoot)).toStrictEqual([]);
        expect(leftovers(nodeRoot).filter((path) => !path.includes(".trash-"))).toStrictEqual([]);

        if (restore && entries(nodeRoot).some((entry) => entry.manifest !== undefined)) {
            const afterRestore = (directory: string): { after: string[]; status: string | undefined } => {
                for (const path of entries(directory).flatMap((entry) => entry.manifest ?? [])) {
                    rmSync(join(directory, path), { force: true, recursive: true });
                }

                const hit = runNode(directory);

                expect(hit.status).toBe(0);

                return { after: workspaceFiles(directory), status: taskOf(directory)?.cacheStatus };
            };
            const restored = afterRestore(nativeRoot);

            expect(restored).toStrictEqual(afterRestore(nodeRoot));
            expect(restored.status).toBe("HIT");
        }

        return { first, native, nativeRoot, node, nodeRoot };
    };

    /** The binary hands `args` to Node before any task starts: the stub answers, the marker file the task would write does not exist, and the reason is named. */
    const expectHandedOver = (root: string, reason: string, args: string[] = ["run", "build"], extra: Record<string, string> = {}): void => {
        const before = [workspaceFiles(root), existsSync(join(root, ".vis", "last-summary.json")) ? readSummary(root) : undefined, entries(root)];

        takeDeclines();

        const native = runNative(root, args, extra);
        const declines = takeDeclines();

        expect(native.stdout).toBe(`${marker}\n`);
        expect(native.status).toBe(99);
        expect(existsSync(join(root, "marker"))).toBe(false);
        // Nothing was started, written, restored or stored.
        expect([workspaceFiles(root), existsSync(join(root, ".vis", "last-summary.json")) ? readSummary(root) : undefined, entries(root)]).toStrictEqual(before);
        expect(declines).toContain(reason);
    };

    /** Empty marker files, empty directories and a directory of files side by side. */
    const MARKERS = "mkdir -p dist/sub dist/cache && echo a > dist/a.js && : > dist/.nojekyll && : > dist/.gitkeep && : > dist/sub/py.typed && : > dist/sub/.keep && echo ok";

    const SCRIPT = "mkdir -p dist/sub && echo a > dist/a.js && echo b > dist/sub/b.js && echo h > dist/.h && echo ok";

    describe.skipIf(!globsAreAnswered)("globs, on a Node whose fs.glob the binary follows", () => {
        it.each([
            [["{projectRoot}/dist/**"], true],
            [["{projectRoot}/dist/*"], true],
            [["{projectRoot}/dist/**/*.js"], true],
            [["{projectRoot}/dist/{a,b}.js", "{projectRoot}/dist/sub/*.js"], true],
            [["{projectRoot}/dist/[ab].js"], true],
            [["{projectRoot}/dist/.*"], true],
            [["{projectRoot}/dist/**/.*", "{projectRoot}/dist/**/*.js"], true],
            [["{projectRoot}/dist/missing/**"], false],
            [["packages/{projectName}/dist/**"], true],
            [["dist/**"], false],
        ])("stores %j like Node", (outputs, stores) => {
            expect.hasAssertions();

            const { first, native, nativeRoot, node } = expectParity(single(SCRIPT, outputs));

            expect(node.status).toBe(0);
            expect(native.status).toBe(0);
            expect(first?.cacheStatus).toBe("MISS");

            // A case that lists files stores them: an archive and a manifest, not only the entry.
            const [entry] = entries(nativeRoot);

            expect(entry?.manifest !== undefined && entry.manifest.length > 0).toBe(stores);
            expect(entry?.files.some(([name]) => name === "outputs.tar.br")).toBe(stores);
        });
    });

    describe("literal outputs and tokens", () => {
        it.each([
            [["{projectRoot}/dist"], true],
            [["{projectRoot}/dist/"], true],
            [["./packages/p1/dist"], true],
            [["{projectRoot}/dist/a.js", "{projectRoot}/dist/sub/b.js"], true],
            [["{projectRoot}/dist", "{projectRoot}/missing"], true],
            [["{projectRoot}/dist/.h"], true],
            [["dist"], false],
        ])("stores %j like Node", (outputs, stores) => {
            expect.hasAssertions();

            const { first, nativeRoot } = expectParity(single(SCRIPT, outputs));
            const [entry] = entries(nativeRoot);

            expect(first?.cacheStatus).toBe("MISS");
            expect(entry?.manifest !== undefined && entry.manifest.length > 0).toBe(stores);
            expect(entry?.files.some(([name]) => name === "outputs.tar.br")).toBe(stores);
        });

        it("keeps the dotfiles and drops the links of a literal directory, like Node", () => {
            expect.hasAssertions();

            const { nativeRoot } = expectParity(single("mkdir -p dist && echo a > dist/a.js && echo h > dist/.h && ln -sf a.js dist/l.js", ["{projectRoot}/dist"]));

            expect(entries(nativeRoot)[0]?.manifest).toStrictEqual(["packages/p1/dist"]);
        });

        it("stores a literal that is a link or a directory of links, though no later hit can restore it, like Node", () => {
            expect.hasAssertions();

            for (const [script, output] of [
                ["mkdir -p dist && echo a > dist/a.js && ln -sf a.js dist/l.js", "{projectRoot}/dist/l.js"],
                ["mkdir -p dist/links && echo a > dist/a.js && ln -sf ../a.js dist/links/l.js", "{projectRoot}/dist/links"],
            ] as const) {
                const { nativeRoot } = expectParity(single(script, [output]), ["run", "build"], { restore: false });

                expect(entries(nativeRoot)[0]?.manifest).toStrictEqual([output.replace("{projectRoot}", "packages/p1")]);
            }
        });

        it("stores a literal that is an empty directory, and a hit restores it, like Node", () => {
            expect.hasAssertions();

            const { nativeRoot, nodeRoot } = expectParity(single("mkdir -p dist/empty", ["{projectRoot}/dist/empty"]));

            expect(entries(nativeRoot)[0]?.manifest).toStrictEqual(["packages/p1/dist/empty"]);
            expect(tree(nativeRoot, "packages/p1/dist")).toStrictEqual(["packages/p1/dist/empty/"]);
            expect(tree(nodeRoot, "packages/p1/dist")).toStrictEqual(["packages/p1/dist/empty/"]);
        });

        it("stores the empty files and empty directories of a literal directory and a hit brings them back, like Node", () => {
            expect.hasAssertions();

            const { first, nativeRoot, nodeRoot } = expectParity(single(MARKERS, ["{projectRoot}/dist"]));
            const expected = [
                "packages/p1/dist/.gitkeep 644 ",
                "packages/p1/dist/.nojekyll 644 ",
                "packages/p1/dist/a.js 644 a",
                "packages/p1/dist/cache/",
                "packages/p1/dist/sub/.keep 644 ",
                "packages/p1/dist/sub/py.typed 644 ",
            ];

            expect(first?.cacheStatus).toBe("MISS");
            // After the hit each tree is what the task made: the markers are back (the swap would have removed them).
            expect(tree(nativeRoot, "packages/p1/dist")).toStrictEqual(expected);
            expect(tree(nodeRoot, "packages/p1/dist")).toStrictEqual(expected);
        });

        it.skipIf(!globsAreAnswered)("stores an empty file a glob lists and restores it, and lists no empty directory, like Node", () => {
            expect.hasAssertions();

            const { nativeRoot, nodeRoot } = expectParity(single(MARKERS, ["{projectRoot}/dist/**"]));
            const manifest = entries(nativeRoot)[0]?.manifest ?? [];

            expect(manifest).toContain("packages/p1/dist/sub/py.typed");
            expect(manifest.some((path) => path.includes("/cache"))).toBe(false);
            // The listed files are removed and restored one by one: the empty one is back.
            expect(tree(nativeRoot, "packages/p1/dist/sub")).toContain("packages/p1/dist/sub/py.typed 644 ");
            expect(tree(nodeRoot, "packages/p1/dist/sub")).toContain("packages/p1/dist/sub/py.typed 644 ");
        });
    });

    describe("what the entry holds", () => {
        it("collapses outputs inside one another and repeated spellings of a path into one, like Node", () => {
            expect.hasAssertions();

            const root = single(SCRIPT, ["{projectRoot}/dist/sub", "{projectRoot}/dist", "./packages/p1/dist", "{projectRoot}/dist/", "{projectRoot}/dist/sub/b.js"]);

            // The same fresh workspace several times: Node's own store used to race on overlapping paths, so one run proves little.
            for (let round = 0; round < 3; round += 1) {
                const { nativeRoot } = expectParity(root);

                expect(entries(nativeRoot)[0]?.manifest).toStrictEqual(["packages/p1/dist"]);
                expect(tree(nativeRoot, "packages/p1/dist")).toStrictEqual(["packages/p1/dist/.h 644 h", "packages/p1/dist/a.js 644 a", "packages/p1/dist/sub/b.js 644 b"]);
                expect(leftovers(nativeRoot)).toStrictEqual([]);
            }
        });

        it("stores the same entry for two spellings of one directory as for one", () => {
            expect.hasAssertions();

            const { nativeRoot } = expectParity(single(SCRIPT, ["{projectRoot}/dist", "./packages/p1/dist", "packages/p1/dist/"]));

            expect(entries(nativeRoot)[0]?.manifest).toStrictEqual(["packages/p1/dist"]);
        });

        it("stores nothing but the entry for an output the task did not create, and for one it deleted", () => {
            expect.hasAssertions();

            const { nativeRoot } = expectParity(single("echo built", globsAreAnswered ? ["{projectRoot}/dist", "{projectRoot}/dist/**"] : ["{projectRoot}/dist"]));

            expect(entries(nativeRoot)[0]?.files.map(([name]) => name)).toStrictEqual([".commit", "code", "terminalOutput"]);

            // The output exists before the run, and the task removes it.
            const deleted = single("rm -rf dist && echo built", ["{projectRoot}/dist"], { "packages/p1/dist/old.js": "old\n" });
            const { nativeRoot: removed } = expectParity(deleted);

            expect(entries(removed)[0]?.files.map(([name]) => name)).toStrictEqual([".commit", "code", "terminalOutput"]);
        });

        it("stores what a task leaves from an earlier run too, with the nested outputs of two paths", () => {
            expect.hasAssertions();

            const root = single("mkdir -p dist lib && echo a > dist/a.js && echo l > lib/l.js", ["{projectRoot}/dist", "{projectRoot}/lib"], { "packages/p1/dist/stale.js": "stale\n" });
            const { nativeRoot } = expectParity(root);

            expect(entries(nativeRoot)[0]?.manifest).toStrictEqual(["packages/p1/dist", "packages/p1/lib"]);
        });

        it("stores a task that wrote read-only files and one that wrote an executable, with their modes", () => {
            expect.hasAssertions();

            const { nativeRoot } = expectParity(single(String.raw`mkdir -p dist && echo a > dist/a.js && printf '#!/bin/sh\n' > dist/x.sh && chmod 755 dist/x.sh && chmod 444 dist/a.js`, ["{projectRoot}/dist"]));

            spawnSync("chmod", ["-R", "u+rwX", nativeRoot]);
        });

        it("keeps a name with a space, a multibyte name and a name with brackets", () => {
            expect.hasAssertions();

            expectParity(single("mkdir -p dist && echo a > 'dist/a b.js' && echo e > 'dist/é.js' && echo x > 'dist/[x].js'", ["{projectRoot}/dist"]));
        });
    });

    describe("what stores no entry", () => {
        it("stores no outputs and no entry for a task that exits non-zero", () => {
            expect.hasAssertions();

            const { native, nativeRoot } = expectParity(single("mkdir -p dist && echo a > dist/a.js && echo bad && exit 2", ["{projectRoot}/dist"]));

            expect(native.status).toBe(1);
            expect(entries(nativeRoot)).toStrictEqual([]);
        });

        it("stores nothing for a task that modified its own inputs, and prints the notice Node prints", () => {
            expect.hasAssertions();

            // `build` is not one of the directories the input walk skips, so the second run reads the first run's output as an input and rewrites it.
            const root = single("mkdir -p build && date +%s%N > build/out.js", ["{projectRoot}/build"]);

            runNode(root);
            runNode(root);

            const { first, native, nativeRoot } = expectParity(root);

            expect(native.stdout).toContain("caching skipped — task modified its own input");
            expect(first?.cacheSkipReason).toBe("self-modified");
            expect(entries(nativeRoot).map((entry) => entry.name)).toHaveLength(entries(root).length);
        });

        it.each(["SIGINT", "SIGTERM"] as const)("stores no outputs and no entry when %s stops the task", async (signal) => {
            expect.hasAssertions();

            const script = 'mkdir -p dist && echo a > dist/a.js && touch "$INIT_CWD/started" && sleep 5 && touch "$INIT_CWD/late"';
            const stopped = async (root: string, command: string[], env: Record<string, string>) => {
                const child = spawn(command[0]!, command.slice(1), { cwd: root, env });
                const closed = new Promise<number | null>((resolve) => {
                    child.on("close", resolve);
                });
                const deadline = Date.now() + 20_000;

                while (!existsSync(join(root, "started")) && Date.now() < deadline) {
                    await new Promise((resolve) => {
                        setTimeout(resolve, 5);
                    });
                }

                child.kill(signal);

                return closed;
            };
            const nodeRoot = single(script, ["{projectRoot}/dist"]);
            const nativeRoot = copy(nodeRoot);
            const nodeStatus = await stopped(nodeRoot, [process.execPath, nodeEntry, "run", "build"], baseEnvironment());

            takeDeclines();

            const nativeStatus = await stopped(nativeRoot, [binary as string, "run", "build"], nativeEnvironment());

            expect(takeDeclines()).toBe("");
            expect(nativeStatus).toBe(nodeStatus);
            expect(entries(nativeRoot)).toStrictEqual([]);
            expect(entries(nodeRoot)).toStrictEqual([]);
            expect(existsSync(join(nativeRoot, ".vis", "last-summary.json"))).toBe(false);

            await new Promise((resolve) => {
                setTimeout(resolve, 1500);
            });

            expect(existsSync(join(nativeRoot, "late"))).toBe(false);
        });
    });

    describe("--no-cache and the entry that was there", () => {
        it("runs the task again over an existing entry that holds outputs and replaces it, like Node", () => {
            expect.hasAssertions();

            const root = single("mkdir -p dist && date +%s%N > dist/a.js && echo built", ["{projectRoot}/dist"]);

            runNode(root);

            expect(entries(root)).toHaveLength(1);

            const { nativeRoot, nodeRoot } = expectParity(root, ["run", "build", "--no-cache"]);

            expect(runCount(nativeRoot)).toBe(2);
            expect(runCount(nodeRoot)).toBe(2);
            expect(entries(nativeRoot)).toHaveLength(1);
            expect(leftovers(nativeRoot)).toStrictEqual([]);
        });

        it("hits the entry the binary stored for a second run, and replays it like the entry Node stored", () => {
            expect.hasAssertions();

            const root = single(SCRIPT, ["{projectRoot}/dist"]);
            const nodeRoot = copy(root);
            const nativeRoot = copy(root);

            runNode(nodeRoot);
            runNative(nativeRoot);

            // Each side hits the other's entry, after the output is gone.
            for (const directory of [nodeRoot, nativeRoot]) {
                rmSync(join(directory, "packages/p1/dist"), { recursive: true });
            }

            const nodeHit = runNode(nativeRoot);
            const nativeHit = runNative(nodeRoot);

            expect(nativeHit.stdout).not.toContain(marker);
            expect(mask(nativeHit.stdout)).toBe(mask(nodeHit.stdout));
            expect(tree(nodeRoot, "packages/p1/dist")).toStrictEqual(tree(nativeRoot, "packages/p1/dist"));
            expect(runCount(nodeRoot)).toBe(1);
            expect(runCount(nativeRoot)).toBe(1);
        });
    });

    describe("several tasks", () => {
        const script = (name: string): string => `mkdir -p dist && echo ${name} > dist/${name}.js && ${RUN_LOG} && echo built-${name}`;

        it("stores each project's outputs inside the project, like Node", () => {
            expect.hasAssertions();

            const root = workspace({ p1: script("p1"), p2: script("p2"), p3: script("p3") }, { "vis.config.ts": configOf(["{projectRoot}/dist"]) });
            const { nativeRoot } = expectParity(root, ["run", "build", "--parallel=2"], { asSet: true });

            expect(entries(nativeRoot)).toHaveLength(3);
            expect(runCount(nativeRoot)).toBe(3);
        });

        it("stores the outputs of the task that misses beside a task that replays an entry with no outputs", () => {
            expect.hasAssertions();

            // `p1` writes none of its outputs, so its entry holds none; `p2` misses once its entry is gone.
            const root = workspace({ p1: `echo p1 && ${RUN_LOG}`, p2: script("p2") }, { "vis.config.ts": configOf(["{projectRoot}/dist"]) });

            runNode(root);
            rmSync(join(cacheDirectory(root), taskOf(root, "p2:build")!.hash), { recursive: true });
            rmSync(join(root, "runs.log"));

            const { nativeRoot } = expectParity(root, ["run", "build", "--parallel=2"], { asSet: true });

            expect(runCount(nativeRoot)).toBe(1);
            expect(entries(nativeRoot)).toHaveLength(2);
        });

        it("starts the next task as soon as one has ended and its entry is written, with no wait between them", () => {
            expect.hasAssertions();

            // 25 trivial tasks one after the other. A task that ends with exit 1 stores no entry, one that ends with exit 0 does;
            // the scheduler must wake for the stored entry as it does for the end of a task, so the second run costs only the
            // writing of its entries more than the first. A wait of one poll (10 ms) after each task shows as 250 ms and more.
            const names = Array.from({ length: 25 }, (_, index) => `t${String(index).padStart(2, "0")}`);
            const roots = {
                failing: workspace(Object.fromEntries(names.map((name) => [name, "exit 1"])), { "vis.config.ts": configOf(["{projectRoot}/dist"]) }),
                stored: workspace(Object.fromEntries(names.map((name) => [name, "true"])), { "vis.config.ts": configOf(["{projectRoot}/dist"]) }),
            };
            // The fastest of three runs of a fresh copy, so one slow start does not decide.
            const fastest = (root: string): number => {
                const times = Array.from({ length: 3 }, () => {
                    const directory = copy(root);
                    const started = performance.now();
                    const native = runNative(directory, ["run", "build", "--parallel=1"]);
                    const elapsed = performance.now() - started;

                    expect(native.stdout).not.toContain(marker);

                    return elapsed;
                });

                return Math.min(...times);
            };
            const failing = fastest(roots.failing);
            const stored = fastest(roots.stored);

            expect(stored).toBeLessThan(failing + 300);
        });

        it("restores the outputs of a task that starts after the first batch and finds its entry, like Node", () => {
            expect.hasAssertions();

            // `p1` writes a file into `p2`, so `p2` is keyed anew when it starts, after `p1` ended (`--parallel=1`).
            // That key has an entry (from the first run), which the key `p2` had when the run was planned does not.
            const root = workspace(
                { p1: `mkdir -p dist && echo p1 > dist/p1.js && echo x > "$INIT_CWD/packages/p2/src/extra.ts" && ${RUN_LOG}`, p2: script("p2") },
                { "vis.config.ts": configOf(["{projectRoot}/dist"]) },
            );
            const args = ["run", "build", "--parallel=1"];

            runNode(root, args);

            expect(entries(root)).toHaveLength(2);

            const lateKey = taskOf(root, "p2:build")!.hash;

            // Back to the start, except that the entry of `p2` under its late key stays: `p1` misses, `p2` hits.
            rmSync(join(cacheDirectory(root), taskOf(root, "p1:build")!.hash), { recursive: true });
            rmSync(join(root, "packages/p2/src/extra.ts"));
            rmSync(join(root, "packages/p1/dist"), { recursive: true });
            rmSync(join(root, "packages/p2/dist"), { recursive: true });
            rmSync(join(root, "runs.log"));

            const { nativeRoot, nodeRoot } = expectParity(root, args, { restore: false });

            expect(taskOf(nodeRoot, "p2:build")).toMatchObject({ cacheStatus: "HIT", hash: lateKey });
            expect(taskOf(nativeRoot, "p2:build")).toMatchObject({ cacheStatus: "HIT", hash: lateKey });
            // `p1` ran, `p2` did not, and its outputs are back.
            expect(runCount(nativeRoot)).toBe(1);
            expect(tree(nativeRoot, "packages/p2/dist")).toStrictEqual(["packages/p2/dist/p2.js 644 p2"]);
            expect(leftovers(nativeRoot)).toStrictEqual([]);
        });

        it("hands a run over where a task outside its project, or one project inside another, would store", () => {
            expect.hasAssertions();

            const outside = workspace({ p1: script("p1"), p2: script("p2") }, { "vis.config.ts": configOf(["shared/**"]) });

            expectHandedOver(outside, FORM_REASON);
            expectHandedOver(outside, FORM_REASON, ["run", "build", "--parallel=2"]);

            const other = workspace({ p1: script("p1"), p2: script("p2") }, { "vis.config.ts": configOf(["packages/p2/dist"]) });

            expectHandedOver(other, FORM_REASON);
        });
    });

    describe("every form kept on Node reaches Node before the task starts", () => {
        const MARK = 'touch "$INIT_CWD/marker" && mkdir -p dist && echo a > dist/a.js';
        const kept: [string, unknown[], string][] = [
            ["an absolute path", ["/abs/dist"], FORM_REASON],
            ["a `..` segment", ["{projectRoot}/../p1/dist/**"], FORM_REASON],
            ["a `..` literal", ["../outside"], FORM_REASON],
            ["a `..` inside a path", ["{projectRoot}/dist/../dist"], FORM_REASON],
            ["a brace with one alternative", ["{projectRoot}/dist/{a}.js"], FORM_REASON],
            ["a workspace-root token", ["{workspaceRoot}/dist/**"], FORM_REASON],
            ["a nested brace", ["{projectRoot}/dist/{a,{b,c}}.js"], FORM_REASON],
            ["an empty alternative", ["{projectRoot}/dist/{a,}.js"], FORM_REASON],
            ["a numeric sequence", ["{projectRoot}/dist/{1..3}.js"], FORM_REASON],
            ["an unbalanced brace", ["{projectRoot}/dist/{a,b"], FORM_REASON],
            ["an extglob", ["{projectRoot}/dist/+(a|b).js*"], FORM_REASON],
            ["a negated extglob", ["{projectRoot}/dist/!(a).js*"], FORM_REASON],
            ["a POSIX class", ["{projectRoot}/dist/[[:alpha:]]*"], FORM_REASON],
            ["an unterminated class", ["{projectRoot}/dist/[a"], FORM_REASON],
            ["a class with a nested bracket", ["{projectRoot}/dist/[[]x].js"], FORM_REASON],
            ["a reversed range", ["{projectRoot}/dist/[z-a]*"], FORM_REASON],
            ["an escape", [String.raw`{projectRoot}/dist/\[x\].js`], FORM_REASON],
            ["a trailing slash after a glob", ["{projectRoot}/dist/*/"], FORM_REASON],
            ["a `.` segment inside a glob", ["{projectRoot}/dist/./*.js"], FORM_REASON],
            ["a glob that starts at the workspace root", ["**/dist/**"], FORM_REASON],
            ["every file of the workspace", ["**"], FORM_REASON],
            ["the workspace root", ["."], FORM_REASON],
            ["a wildcard first segment", ["*/dist"], FORM_REASON],
            ["the summary directory", [".vis/**"], FORM_REASON],
            ["the cache directory", ["node_modules/.cache/vis/**"], FORM_REASON],
            ["a directory above the cache", ["node_modules"], FORM_REASON],
            ["a negation", ["{projectRoot}/dist/**", "!{projectRoot}/dist/sub/**"], CONFIG_REASON],
            ["an auto entry", ["{projectRoot}/dist/**", { auto: true }], CONFIG_REASON],
            ["an inherit marker", ["@inherit", "{projectRoot}/dist/**"], CONFIG_REASON],
        ];

        it.each(kept)("%s", (_name, outputs, reason) => {
            expect.hasAssertions();

            const root = single(MARK, outputs);

            expectHandedOver(root, reason);
        });

        it.skipIf(process.platform !== "darwin")("compares the cache and summary guard without regard to case where the file system folds it", () => {
            expect.hasAssertions();

            for (const output of [".VIS/**", "Node_Modules/.cache/vis/**", "node_modules/.Cache/Vis"]) {
                expectHandedOver(single(MARK, [output]), FORM_REASON);
            }
        });

        it("judges an output directory that is a link where it leads", () => {
            expect.hasAssertions();

            const root = single(MARK, ["{projectRoot}/to-cache/**"]);

            mkdirSync(join(root, "node_modules/.cache/vis"), { recursive: true });
            symlinkSync("../../node_modules/.cache/vis", join(root, "packages/p1/to-cache"));
            expectHandedOver(root, FORM_REASON);

            // Inside its own project, a link to a directory of the project is as good as the directory.
            const own = single(MARK, ["{projectRoot}/to-dist"]);

            mkdirSync(join(own, "packages/p1/real"), { recursive: true });
            symlinkSync("real", join(own, "packages/p1/to-dist"));

            const native = runNative(own);

            expect(native.stdout).not.toContain(marker);
        });

        it("keeps a run with declared outputs on Node when the Node version is not one whose fs.glob the binary follows, for a glob only", () => {
            expect.hasAssertions();

            for (const nodeVersion of ["v22.14.0", "v22.23.4", "v23.11.1", "v24.16.0", "v24.19.0", "v24.21.9", "v25.0.0", "v26.11.0", "v27.0.0", "v24.22.1-nightly"]) {
                expectHandedOver(single(MARK, ["{projectRoot}/dist/**"]), GLOB_NODE_REASON, ["run", "build"], { VIS_NODE_VERSION: nodeVersion });
            }

            // A literal output does not depend on the version.
            for (const nodeVersion of ["v22.14.0", "v24.19.0", "v27.0.0"]) {
                takeDeclines();

                const root = single(MARK, ["{projectRoot}/dist"]);
                const native = runNative(root, ["run", "build"], { VIS_NODE_VERSION: nodeVersion });

                expect(native.stdout).not.toContain(marker);
                expect(takeDeclines()).toBe("");
                expect(existsSync(join(root, "marker"))).toBe(true);
            }

            // A glob is answered on the versions it follows.
            for (const nodeVersion of ["v24.22.0", "v24.22.1", "v24.30.0", "v26.12.0", "v26.13.0"]) {
                takeDeclines();

                const root = single(MARK, ["{projectRoot}/dist/**"]);
                const native = runNative(root, ["run", "build"], { VIS_NODE_VERSION: nodeVersion });

                expect(native.stdout).not.toContain(marker);
                expect(takeDeclines()).toBe("");
                expect(existsSync(join(root, "marker"))).toBe(true);
            }
        });

        it("hands over a hit that restores outputs in a run of the miss path, with nothing restored or run", () => {
            expect.hasAssertions();

            const root = single(SCRIPT, ["{projectRoot}/dist"]);

            runNode(root);
            rmSync(join(root, "packages/p1/dist"), { recursive: true });

            // `--parallel=2` for two tasks is the miss path, where Node restores beside the tasks that run.
            const two = workspace({ p1: SCRIPT, p2: SCRIPT }, { "vis.config.ts": configOf(["{projectRoot}/dist"]) });

            runNode(two);
            rmSync(join(two, "packages/p1/dist"), { recursive: true });
            rmSync(join(two, "packages/p2/dist"), { recursive: true });
            expectHandedOver(two, "a cache hit that restores outputs in a run that is not only hits, or that takes a flag", ["run", "build", "--parallel=2"]);

            expect(existsSync(join(two, "packages/p1/dist"))).toBe(false);
        });
    });

    describe("a link and a case variant", () => {
        it.skipIf(!globsAreAnswered)("walks a link only where the pattern names it, like Node", () => {
            expect.hasAssertions();

            const script = 'mkdir -p dist/sub "$INIT_CWD/linked" && echo a > dist/a.js && echo t > "$INIT_CWD/linked/t.js" && ln -sf a.js dist/l.js && ln -sfn ../../../linked dist/ld';

            for (const output of ["{projectRoot}/dist/**", "{projectRoot}/dist/**/*", "{projectRoot}/dist/ld/**", "{projectRoot}/dist/*.js"]) {
                const { nativeRoot } = expectParity(single(script, [output]));

                expect(entries(nativeRoot)[0]?.manifest).toBeDefined();
            }
        });

        it.skipIf(!globsAreAnswered)("lists a link that is the first segment of a pattern under the name of the link", () => {
            expect.hasAssertions();

            const root = single("mkdir -p dist && echo a > dist/a.js", ["{projectRoot}/out/**"]);

            symlinkSync("dist", join(root, "packages/p1/out"));
            expectParity(root, ["run", "build"], { restore: false });
        });
    });
});
