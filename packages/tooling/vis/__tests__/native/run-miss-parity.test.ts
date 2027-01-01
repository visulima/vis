import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
    chmodSync,
    closeSync,
    cpSync,
    existsSync,
    mkdirSync,
    mkdtempSync,
    openSync,
    readdirSync,
    readFileSync,
    realpathSync,
    rmSync,
    statSync,
    utimesSync,
    writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve as resolvePath } from "node:path";
import { fileURLToPath } from "node:url";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { resolveNativeBinary } from "../../bin/resolve-binary.mjs";
import { COLOUR_ENVIRONMENTS } from "./colour-environments";

/**
 * `vis run &lt;target>` for a run whose tasks miss the cache: the native binary runs the tasks itself
 * (`native/cli/src/run/miss.rs`) and must print, write and exit like the Node CLI. Each case generates a workspace (one
 * package, or several under "several tasks") twice and runs Node in one copy and the binary in the other: stdout (durations masked), stderr, the exit
 * status, `.vis/last-summary.json` field by field, `.vis/last-failures/` and the cache entry byte by byte must match.
 * The entries each side writes must replay on the other side. Every shape the binary does not answer must reach
 * Node before the task starts: such a task writes a marker file, which must not exist after the binary handed over.
 *
 * Tasks print to one stream only: the order in which the lines of two pipes arrive is not fixed, in Node either. Tasks
 * that run side by side end in the order they happen to, so their lines are compared as sets unless one slot or a
 * marker file fixes that order.
 *
 * The binary's fallback entry is a stub that prints a marker, so a run that quietly delegated is caught.
 */

const packageRoot = resolvePath(dirname(fileURLToPath(import.meta.url)), "..", "..");
const binary = resolveNativeBinary(packageRoot);
const nodeEntry = join(packageRoot, "dist", "bin.js");
const marker = "NATIVE-DELEGATED";
const { version } = JSON.parse(readFileSync(join(packageRoot, "package.json"), "utf8")) as { version: string };

const write = (root: string, file: string, content: string): void => {
    mkdirSync(dirname(join(root, file)), { recursive: true });
    writeFileSync(join(root, file), content);
};

/** A pnpm workspace with one package whose `build` script is `script`, a fresh install marker and no config. */
const generate = (root: string, script: string, extra: Record<string, string> = {}): string => {
    write(root, "package.json", JSON.stringify({ name: "root", private: true }, undefined, 2));
    write(root, "pnpm-workspace.yaml", 'packages:\n  - "packages/*"\n');
    write(root, "pnpm-lock.yaml", "lockfileVersion: '9.0'\n");
    write(root, "node_modules/.modules.yaml", "layoutVersion: 5\n");

    const now = Date.now() / 1000;

    utimesSync(join(root, "pnpm-lock.yaml"), now - 60, now - 60);
    utimesSync(join(root, "node_modules/.modules.yaml"), now - 30, now - 30);

    write(root, "packages/p1/package.json", JSON.stringify({ name: "p1", scripts: { build: script }, version: "1.0.0" }, undefined, 2));
    write(root, "packages/p1/src/index.ts", "export const value = 1;\n");

    for (const [file, content] of Object.entries(extra)) {
        write(root, file, content);
    }

    return root;
};

const home = mkdtempSync(join(tmpdir(), "vis-run-miss-home-"));

/**
 * An environment built from scratch: CI, the `PATH` that finds `node` and `npm`, and on macOS the text encoding variable
 * the Node runtime would otherwise rewrite (which the binary then leaves to Node).
 */
const baseEnvironment = (extra: Record<string, string> = {}, ci = true): Record<string, string> => {
    const env: Record<string, string> = { HOME: home, PATH: process.env["PATH"] ?? "" };

    if (ci) {
        env["CI"] = "1";
    }

    const encoding = process.env["__CF_USER_TEXT_ENCODING"];

    if (encoding !== undefined) {
        env["__CF_USER_TEXT_ENCODING"] = encoding;
    }

    return { ...env, ...extra };
};

/** How a case starts its two sides. */
interface Start {
    /** The binary is started on its own (installed as `bin/vis`), not by the launcher. */
    alone?: boolean;
    /** A soft limit of open files both sides start under. */
    openFiles?: number;
}

/** The helper script a case with a soft limit of open files starts the program through: the limit and the program are its arguments. */
const OPEN_FILES_HELPER = 'ulimit -S -n "$1" && shift && exec "$@"\n';

/** `command` and `args` as `spawnSync` takes them, under the soft limit of open files of `start`. */
const launch = (helper: string, command: string, args: string[], start: Start): [string, string[]] =>
    (start.openFiles === undefined ? [command, args] : ["/bin/sh", [helper, String(start.openFiles), command, ...args]]);

/**
 * The environment the binary hands to the Node CLI when it starts on its own: the one it was started with, and what it
 * fills in for itself.
 */
const aloneEnvironment = (stub: string, declineLog: string, env: Record<string, string>): Record<string, string> => {
    return { ...env, VIS_DECLINE_LOG: declineLog, VIS_FALLBACK_ENTRY: stub, VIS_FALLBACK_ENTRY_OVERRIDE: stub, VIS_VERSION: version };
};

/**
 * The binary's environment, with a stub as its fallback and a log of the reason it hands a run over for: as the
 * launcher starts it, or on its own.
 */
const nativeEnvironment = (stub: string, declineLog: string, env: Record<string, string>, start: Start = {}): Record<string, string> => {
    if (start.alone) {
        return aloneEnvironment(stub, declineLog, env);
    }

    return {
        ...env,
        VIS_DECLINE_LOG: declineLog,
        VIS_FALLBACK_ENTRY: stub,
        VIS_FALLBACK_ENTRY_OVERRIDE: stub,
        VIS_HANDOFF: "launcher",
        VIS_LAUNCHER: "node",
        VIS_NODE: process.execPath,
        VIS_NODE_VERSION: process.version,
        VIS_VERSION: version,
    };
};

/** Durations and times, which differ from run to run. */
const mask = (text: string): string =>
    text
        .replaceAll(/section_(start|end):\d+:/g, "section_$1:T:")
        .replaceAll(/\(\d+ (?:h|ms|[ms])(?: \d+ (?:h|ms|[ms]))?\)/g, "(N)")
        .replaceAll(/Took \d+ (?:h|ms|[ms])(?: \d+ (?:h|ms|[ms]))?/g, "Took N")
        .replaceAll(/· \d+\.\ds/g, "· Ns");

/** The summary with every run-specific value replaced; key order is kept. */
const normaliseSummary = (text: string): string => {
    const summary = JSON.parse(text) as Record<string, unknown> & { tasks: Record<string, unknown>[] };

    for (const field of ["startTime", "endTime", "id", "duration"]) {
        expect(summary[field]).toBeDefined();

        summary[field] = "MASKED";
    }

    for (const task of summary.tasks) {
        for (const field of ["startTime", "endTime", "duration"]) {
            expect(task[field]).toBeDefined();

            task[field] = "MASKED";
        }
    }

    return JSON.stringify(summary, undefined, 2);
};

const readSummary = (root: string): string => readFileSync(join(root, ".vis", "last-summary.json"), "utf8");

const cacheDirectory = (root: string): string => join(root, "node_modules", ".cache", "vis");

/**
 * Each entry of the cache: its name, and for each file its name, mode and bytes. A leftover temporary or trash entry
 * fails the test, except that Node's own replaced entry may still be on its way out (`Cache.put` does not wait for
 * its removal) when `nodeTrash` is set.
 */
const entries = (root: string, nodeTrash = false): { files: { content: string; mode: string; name: string }[]; name: string }[] => {
    const directory = cacheDirectory(root);

    if (!existsSync(directory)) {
        return [];
    }

    return readdirSync(directory)
        .filter((name) => !(nodeTrash && name.includes(".trash-")))
        .toSorted()
        .map((name) => {
            expect(name).toMatch(/^[\da-f]{32}$/);

            const entry = join(directory, name);

            return {
                files: readdirSync(entry)
                    .toSorted()
                    .map((file) => {
                        return { content: readFileSync(join(entry, file)).toString("base64"), mode: statSync(join(entry, file)).mode.toString(8).slice(-3), name: file };
                    }),
                name,
            };
        });
};

/** The failure logs, their times masked. */
const failureLogs = (root: string): Record<string, string> => {
    const directory = join(root, ".vis", "last-failures");

    if (!existsSync(directory)) {
        return {};
    }

    return Object.fromEntries(
        readdirSync(directory).map((name) => [name, readFileSync(join(directory, name), "utf8").replace(/"timestamp": "[^"]+"/, '"timestamp": "T"')]),
    );
};

/**
 * The inputs of the task a signal reaches after it ended: enough that the binary's reading them again after the task
 * outlasts the 20 ms the signal waits. Node is held by VIS_TEST_HOLD_BEFORE_SUMMARY_MS instead.
 */
const MANY_INPUTS = 20_000;

const runnable = Boolean(binary) && process.platform !== "win32" && existsSync(nodeEntry);

/**
 * Whether the binary can rule out npm's `script-shell` setting on this machine: it reads only the npm majors and the
 * config files it knows, and hands every run to Node elsewhere (an npm that is not 10 or 11, a built-in or global
 * npmrc that moves the files). The cases below then compare nothing, so they are skipped with that reason outside CI.
 */
const readsNpmConfig = ((): boolean => {
    if (!runnable) {
        return false;
    }

    const root = generate(mkdtempSync(join(tmpdir(), "vis-run-miss-probe-")), "true");
    const log = join(root, "declines.log");

    spawnSync(binary as string, ["run", "build"], {
        cwd: root,
        env: { ...baseEnvironment(), VIS_DECLINE_LOG: log, VIS_FALLBACK_ENTRY: join(root, "none.mjs"), VIS_HANDOFF: "launcher", VIS_NODE_VERSION: process.version, VIS_VERSION: version },
    });

    const declined = existsSync(log) && readFileSync(log, "utf8").includes("an npm script-shell setting the binary cannot rule out");

    rmSync(root, { force: true, recursive: true });

    return !declined;
})();

// In CI the suite runs anyway, so a runner where the binary hands every run to Node fails it instead of skipping it.
const inCi = Boolean(process.env["CI"]);

describe.skipIf(!runnable || (!readsNpmConfig && !inCi))("vis run, tasks that miss: native vs Node", { timeout: 120_000 }, () => {
    const paths = { declineLog: "", openFilesHelper: "", scratch: "", stub: "" };
    let counter = 0;

    beforeAll(() => {
        paths.scratch = realpathSync(mkdtempSync(join(tmpdir(), "vis-run-miss-")));
        paths.stub = join(paths.scratch, "stub.mjs");
        paths.declineLog = join(paths.scratch, "declines.log");
        paths.openFilesHelper = join(paths.scratch, "open-files.sh");

        writeFileSync(paths.stub, `console.log("${marker}");\nprocess.exit(99);\n`);
        writeFileSync(paths.openFilesHelper, OPEN_FILES_HELPER);
    });

    // Removing the many generated workspaces takes more than the default 30 s hook timeout on a busy runner.
    afterAll(() => {
        rmSync(paths.scratch, { force: true, recursive: true });
        rmSync(home, { force: true, recursive: true });
    }, 180_000);

    it("can rule out npm's script-shell setting on this machine", () => {
        expect.assertions(1);

        expect(readsNpmConfig).toBe(true);
    });

    const workspace = (script: string, extra?: Record<string, string>): string => {
        counter += 1;

        return generate(join(paths.scratch, `w${counter}`), script, extra);
    };

    const copy = (from: string): string => {
        counter += 1;

        const to = join(paths.scratch, `w${counter}`);

        cpSync(from, to, { preserveTimestamps: true, recursive: true });

        return to;
    };

    let captures = 0;

    /**
     * Runs `command` with stdout and stderr in files. Into a pipe, the Node CLI loses the end of a large output on
     * Linux: it ends with `process.exit` while its writes to the pipe are still pending. Writes to a file are
     * synchronous, so each side's output is complete and the comparison is of what each prints.
     */
    const capture = (command: string, argv: string[], options: { cwd: string; env: Record<string, string> }): { status: number | null; stderr: string; stdout: string } => {
        captures += 1;

        const files = { stderr: join(paths.scratch, `stderr-${String(captures)}`), stdout: join(paths.scratch, `stdout-${String(captures)}`) };
        const descriptors = { stderr: openSync(files.stderr, "w"), stdout: openSync(files.stdout, "w") };
        const { status } = spawnSync(command, argv, { ...options, stdio: ["ignore", descriptors.stdout, descriptors.stderr] });

        closeSync(descriptors.stdout);
        closeSync(descriptors.stderr);

        return { status, stderr: readFileSync(files.stderr, "utf8"), stdout: readFileSync(files.stdout, "utf8") };
    };

    /** The Node CLI; for a case that starts the binary on its own, with the environment the binary would hand it. */
    const runNode = (cwd: string, args: string[], env: Record<string, string> = baseEnvironment(), start: Start = {}) => {
        const [command, argv] = launch(paths.openFilesHelper, process.execPath, [nodeEntry, ...args], start);

        return capture(command, argv, { cwd, env: start.alone ? { ...aloneEnvironment(paths.stub, paths.declineLog, env), VIS_LAUNCHER: "native" } : env });
    };

    const runNative = (cwd: string, args: string[], env: Record<string, string> = baseEnvironment(), start: Start = {}) => {
        const [command, argv] = launch(paths.openFilesHelper, binary as string, args, start);

        return capture(command, argv, { cwd, env: nativeEnvironment(paths.stub, paths.declineLog, env, start) });
    };

    /** The reasons the binary named since the last call. */
    const takeDeclines = (): string => {
        const text = existsSync(paths.declineLog) ? readFileSync(paths.declineLog, "utf8") : "";

        rmSync(paths.declineLog, { force: true });

        return text;
    };

    /** Runs the same fresh workspace through Node and the binary, and checks that they printed, wrote and ended alike. */

    /**
     * What a run left under a home of its own: every path, the workspace's bucket (`workspaces/&lt;hash of the root>`)
     * named by what it is for.
     */
    const homeTree = (homeDirectory: string, root: string): string[] => {
        const bucket = createHash("sha256").update(root).digest("hex").slice(0, 12);

        return readdirSync(homeDirectory, { recursive: true })
            .map((name) => String(name).replace(bucket, "BUCKET"))
            .toSorted();
    };

    const expectParity = (
        script: string,
        args: string[] = ["run", "build"],
        env: Record<string, string> = baseEnvironment(),
        start: Start = {},
        files: Record<string, string> = {},
        // Each side gets a home of its own, and what the two runs leave there is compared.
        homes = false,
    ) => {
        const nodeRoot = workspace(script, files);
        const nativeRoot = copy(nodeRoot);
        const homeOf = (side: string): string => (homes ? mkdtempSync(join(paths.scratch, `home-${side}-`)) : env["HOME"] ?? home);
        const nodeHome = homeOf("node");
        const nativeHome = homeOf("native");
        const node = runNode(nodeRoot, args, { ...env, HOME: nodeHome }, start);

        takeDeclines();

        const native = runNative(nativeRoot, args, { ...env, HOME: nativeHome }, start);

        if (homes) {
            expect(homeTree(nativeHome, nativeRoot)).toStrictEqual(homeTree(nodeHome, nodeRoot));
        }

        expect(takeDeclines()).toBe("");
        expect(native.stdout).not.toContain(marker);
        expect(native.status).toBe(node.status);
        // Each side runs in a copy of its own, which a task may print.
        expect(mask(native.stdout.replaceAll(nativeRoot, "ROOT"))).toBe(mask(node.stdout.replaceAll(nodeRoot, "ROOT")));
        expect(native.stderr).toBe(node.stderr);
        expect(normaliseSummary(readSummary(nativeRoot))).toBe(normaliseSummary(readSummary(nodeRoot)));
        expect(entries(nativeRoot)).toStrictEqual(entries(nodeRoot, true));
        expect(failureLogs(nativeRoot)).toStrictEqual(failureLogs(nodeRoot));

        return { native, nativeRoot, node, nodeRoot };
    };

    const BOUNDARY = 256 * 1024;

    // Each script prints to one stream; `printf` with octal escapes keeps the bytes exact.
    const outputs: [string, string][] = [
        ["stdout only", "echo hello && echo world"],
        ["stderr only", "echo oops >&2 && echo again >&2"],
        ["no output", "true"],
        ["no trailing line break", "printf partial"],
        ["CRLF line ends", String.raw`printf 'one\r\ntwo\r\n'`],
        ["blank lines and indentation", String.raw`printf '\n\n  indented\n\n'`],
        ["multibyte text", String.raw`printf 'caf\303\251 \342\234\223 \360\237\230\200\n'`],
        ["a 300 KB output, cut to the last 256K", "awk 'BEGIN { for (i = 0; i < 30000; i++) print \"line-\" i }'"],
        // `a`, an emoji (two UTF-16 units) and a line break, then a line two units short of the limit: the cut falls
        // between the halves of the emoji.
        [
            "a cut between the halves of a surrogate pair",
            String.raw`printf 'a\360\237\230\200\n'; head -c ${String(BOUNDARY - 3)} /dev/zero | tr '\000' b; echo`,
        ],
    ];

    describe.each(outputs)("a task with %s", (_name, script) => {
        it("prints, writes and exits like Node", () => {
            expect.hasAssertions();

            const { nativeRoot, node, nodeRoot } = expectParity(script);

            expect(node.status).toBe(0);
            expect(entries(nativeRoot)).toHaveLength(1);
            expect(entries(nativeRoot)[0]?.files.map((file) => file.name)).toStrictEqual([".commit", "code", "terminalOutput"]);
            expect(JSON.parse(readSummary(nodeRoot)).tasks[0].cacheStatus).toBe("MISS");
        });

        it("writes an entry Node replays, and replays the entry Node wrote", () => {
            expect.hasAssertions();

            const nodeRoot = workspace(script);
            const nativeRoot = copy(nodeRoot);

            runNode(nodeRoot, ["run", "build"]);
            runNative(nativeRoot, ["run", "build"]);

            // Node hits the binary's entry, the binary hits Node's: both print the same hit.
            const nodeHit = runNode(nativeRoot, ["run", "build"]);
            const nativeHit = runNative(nodeRoot, ["run", "build"]);

            expect(nodeHit.status).toBe(0);
            expect(nodeHit.stdout).toContain("read from cache");
            expect(nativeHit.stdout).not.toContain(marker);
            expect(mask(nativeHit.stdout)).toBe(mask(nodeHit.stdout));
            expect(JSON.parse(readSummary(nativeRoot)).tasks[0].hash).toBe(JSON.parse(readSummary(nodeRoot)).tasks[0].hash);
        });
    });

    it("cuts the output between the halves of a surrogate pair, and writes the lone half like Node in the entry, the log and the error", () => {
        expect.hasAssertions();

        const notice = "[...output truncated, showing last 256KB...]\n";
        const script = String.raw`printf 'a\360\237\230\200\n'; head -c ${String(BOUNDARY - 3)} /dev/zero | tr '\000' b; echo`;
        const { nativeRoot } = expectParity(script);
        const [entry] = entries(nativeRoot);
        const output = Buffer.from(entry!.files.find((file) => file.name === "terminalOutput")!.content, "base64").toString("utf8");

        // The cut kept the low half of the pair, which UTF-8 writes as U+FFFD.
        expect(output.startsWith(`${notice}\uFFFD\nbbb`)).toBe(true);

        const { nativeRoot: failedRoot } = expectParity(`${script}; exit 1`);
        const log = Object.values(failureLogs(failedRoot))[0]!;

        expect(log).toContain(String.raw`"terminalOutput": "[...output truncated, showing last 256KB...]\n\ude00\nbbb`);
    });

    it.skipIf(process.getuid?.() === 0)("warns like Node when the entry or the summary cannot be written after the task", () => {
        expect.hasAssertions();

        // The task takes the write permission away; each side's root and the random name of the temporary entry
        // differ, so both are masked.
        const stderrOf = (root: string, text: string): string => text.replaceAll(root, "ROOT").replaceAll(/(\.tmp-[\da-f]{32})-[\da-f-]{36}/g, "$1-UUID");
        const compare = (script: string, directory: string, files: Record<string, string>): string => {
            const nodeRoot = workspace(script, files);
            const nativeRoot = copy(nodeRoot);
            const node = runNode(nodeRoot, ["run", "build"]);
            const native = runNative(nativeRoot, ["run", "build"]);

            for (const root of [nodeRoot, nativeRoot]) {
                chmodSync(join(root, directory), 0o755);
            }

            expect(native.stdout).not.toContain(marker);
            expect(native.status).toBe(node.status);
            expect(mask(native.stdout)).toBe(mask(node.stdout));
            expect(stderrOf(nativeRoot, native.stderr)).toBe(stderrOf(nodeRoot, node.stderr));

            return stderrOf(nativeRoot, native.stderr);
        };

        expect(compare('chmod 555 "$INIT_CWD/node_modules/.cache/vis"; echo hi', "node_modules/.cache/vis", { "node_modules/.cache/vis/.keep": "" })).toMatch(
            /^cache write failed: EACCES: permission denied, mkdir 'ROOT\/node_modules\/\.cache\/vis\/\.tmp-[\da-f]{32}-UUID'\n$/,
        );
        expect(compare('chmod 555 "$INIT_CWD/.vis"; echo hi', ".vis", { ".vis/.keep": "" })).toBe(
            "[task-runner] Failed to persist run summary: EACCES: permission denied, open 'ROOT/.vis/last-summary.json'\n",
        );
    });

    it("prints a task that exits with another code, its log and its error like Node", () => {
        expect.hasAssertions();

        const { native } = expectParity("echo out-line && echo second && exit 3");

        expect(native.status).toBe(1);
        expect(native.stderr).toBe("Some tasks failed.\n  p1:build (exit 3):\n    out-line\n    second\n    \n");
    });

    it("prints the error with the last 2000 characters of a long failed output like Node", () => {
        expect.hasAssertions();

        expectParity("awk 'BEGIN { for (i = 0; i < 400; i++) print \"failure-line-\" i; exit 2 }'");
    });

    it("prints the output of a failed task that holds a JavaScript error as it is, where Node prints a code frame", () => {
        expect.hasAssertions();

        const script = String.raw`printf 'TypeError: boom\n    at foo (/tmp/x.js:1:1)\n'; exit 1`;
        const root = workspace(script);
        const native = runNative(root, ["run", "build"]);

        expect(native.stdout).not.toContain(marker);
        expect(native.status).toBe(1);
        expect(native.stdout).toContain(`${"—".repeat(80)}\n✖ p1:build\nTypeError: boom\n    at foo (/tmp/x.js:1:1)\n${"—".repeat(80)}\n`);

        // The known difference: Node renders the error first, with a frame of its own.
        const node = runNode(workspace(script), ["run", "build"]);

        expect(node.stdout).toContain("✖ TypeError: boom");
        expect(native.stdout).not.toContain("✖ TypeError: boom");
    });

    it("runs a task that changes its own input and leaves the entry unwritten, like Node", () => {
        expect.hasAssertions();

        const { native, nativeRoot } = expectParity("echo changed >> src/index.ts && echo done");

        expect(native.stdout).toContain("caching skipped");
        expect(entries(nativeRoot)).toStrictEqual([]);
    });

    it("replaces an existing entry with --no-cache, as Node does, and leaves no temporary or trash entry", () => {
        expect.hasAssertions();

        const nodeRoot = workspace("echo fresh-output");

        // Node writes the entry; another output stored in it shows whether the next run replaced it.
        runNode(nodeRoot, ["run", "build"]);

        const [entry] = entries(nodeRoot);

        writeFileSync(join(cacheDirectory(nodeRoot), entry!.name, "terminalOutput"), "stale\n");

        const nativeRoot = copy(nodeRoot);
        const node = runNode(nodeRoot, ["run", "build", "--no-cache"]);
        const native = runNative(nativeRoot, ["run", "build", "--no-cache"]);

        expect(native.stdout).not.toContain(marker);
        expect(mask(native.stdout)).toBe(mask(node.stdout));
        expect(native.stdout).toContain("fresh-output");
        expect(readdirSync(cacheDirectory(nativeRoot))).toStrictEqual([entry!.name]);
        expect(readFileSync(join(cacheDirectory(nativeRoot), entry!.name, "terminalOutput"), "utf8")).toBe("fresh-output\n");
        expect(entries(nativeRoot)).toStrictEqual(entries(nodeRoot, true));
    });

    it("misses on both sides after a source change", () => {
        expect.hasAssertions();

        const nodeRoot = workspace("echo built");

        runNode(nodeRoot, ["run", "build"]);

        const nativeRoot = copy(nodeRoot);

        for (const root of [nodeRoot, nativeRoot]) {
            write(root, "packages/p1/src/index.ts", "export const value = 2;\n");
        }

        const node = runNode(nodeRoot, ["run", "build"]);
        const native = runNative(nativeRoot, ["run", "build"]);

        expect(node.stdout).not.toContain("[cache]");
        expect(mask(native.stdout)).toBe(mask(node.stdout));
        expect(entries(nativeRoot)).toStrictEqual(entries(nodeRoot, true));
        expect(entries(nativeRoot)).toHaveLength(2);
    });

    it("gives the task the same environment as Node", () => {
        expect.hasAssertions();

        const root = workspace("env | LC_ALL=C sort");
        // The decline log and the stub entry are this test's own variables on the binary's side.
        const own = /^(?:VIS_DECLINE_LOG|VIS_FALLBACK_ENTRY_OVERRIDE)=.*\n/gm;
        // Started like the launcher starts it, which runs the Node CLI in its own process when the run comes back.
        const native = runNative(root, ["run", "build", "--no-cache"], baseEnvironment({ VIS_HANDBACK_STATUS: "75", VIS_LAUNCHER: "node" }));
        const node = runNode(root, ["run", "build", "--no-cache"], baseEnvironment({ VIS_LAUNCHER: "node" }));

        expect(native.stdout).not.toContain(marker);
        expect(native.stdout).toContain("VIS_TASK_SLOTS=3\n");
        expect(mask(native.stdout.replaceAll(own, ""))).toBe(mask(node.stdout));
    });

    it("answers a binary started on its own like the Node CLI it would hand the run to", () => {
        expect.hasAssertions();

        expectParity("echo hello", ["run", "build"], baseEnvironment(), { alone: true });
        expectParity("echo bad && exit 4", ["run", "build"], baseEnvironment(), { alone: true });

        // The environment, in one workspace: the entry holds the paths the task printed.
        const root = workspace("env | LC_ALL=C sort");
        const native = runNative(root, ["run", "build", "--no-cache"], baseEnvironment(), { alone: true });
        const node = runNode(root, ["run", "build", "--no-cache"], baseEnvironment(), { alone: true });

        expect(native.stdout).not.toContain(marker);
        expect(native.stdout).toContain("VIS_LAUNCHER=native\n");
        expect(mask(native.stdout)).toBe(mask(node.stdout));
    });

    it("gives the task the limit of open files and the umask the Node runtime gives it", () => {
        expect.hasAssertions();

        const { native } = expectParity("ulimit -n; umask", ["run", "build"], baseEnvironment(), { openFiles: 512 });

        expect(native.stdout).not.toContain("\n512\n");
    });

    it("answers a run under a vis.config that cannot change it like Node", () => {
        expect.hasAssertions();

        const config = { "vis.config.ts": 'export default { defaultBase: "main", release: {}, sponsor: {} };\n' };

        expectParity("echo configured", ["run", "build"], baseEnvironment(), {}, config);
        expectParity("echo configured && exit 2", ["run", "build"], baseEnvironment(), {}, config);
    });

    it("answers a run whose NODE_OPTIONS only sets the heap sizes like Node", () => {
        expect.hasAssertions();

        expectParity("echo heap=$NODE_OPTIONS", ["run", "build"], baseEnvironment({ NODE_OPTIONS: "--max-old-space-size=4096 --max-semi-space-size=64" }));
    });

    it("leaves the time it takes to ask a pinned tool out of the run's duration, like Node", () => {
        expect.hasAssertions();

        // A pinned package manager that takes 300 ms to answer `--version`.
        const tools = join(paths.scratch, "slow-tools");

        mkdirSync(tools, { recursive: true });
        writeFileSync(join(tools, "pnpm"), "#!/bin/sh\nsleep 0.3\necho 9.0.0\n");
        chmodSync(join(tools, "pnpm"), 0o755);

        const { nativeRoot, nodeRoot } = expectParity(
            "true",
            ["run", "build"],
            baseEnvironment({ PATH: `${tools}:${process.env["PATH"] ?? ""}` }),
            {},
            { "package.json": JSON.stringify({ name: "root", packageManager: "pnpm@9.0.0", private: true }) },
        );
        const summary = (root: string) => JSON.parse(readSummary(root)) as { duration: number; endTime: string; startTime: string };

        for (const root of [nodeRoot, nativeRoot]) {
            const { duration, endTime, startTime } = summary(root);

            expect(duration).toBeLessThan(300);
            expect(Date.parse(endTime) - Date.parse(startTime)).toBeLessThan(300);
        }
    });

    it("gives the task the same signal dispositions as Node", () => {
        expect.hasAssertions();

        expectParity("(yes 2>/dev/null; echo $? > code) | head -n 1; cat code");
    });

    it.each([["--parallel=5"], ["--parallel=1"]])("passes %s on as VIS_TASK_SLOTS, like Node", (flag) => {
        expect.hasAssertions();

        expectParity("echo slots=$VIS_TASK_SLOTS", ["run", "build", "--no-cache", flag]);
        expectParity("echo slots=$VIS_TASK_SLOTS", ["run", "build", flag]);
    });

    it.each(COLOUR_ENVIRONMENTS.map((environment) => [JSON.stringify(environment), environment] as const))(
        "prints a success and a failure like Node under %s",
        (_name, environment) => {
            expect.hasAssertions();

            expectParity("echo hello", ["run", "build"], baseEnvironment(environment));
            expectParity("echo bad && exit 4", ["run", "build"], baseEnvironment(environment));
        },
    );

    /** Starts `command` in `cwd`, waits for the task's marker file, sends SIGINT and returns what the run ended with. */
    /** Starts `command` in `cwd`, waits for the file `readyFile` the task writes and `delay` ms more, then sends `signal`. */
    const interrupt = async (cwd: string, command: string[], env: Record<string, string>, signal: NodeJS.Signals, readyFile = "packages/p1/started", delay = 0) => {
        const child = spawn(command[0]!, command.slice(1), { cwd, env });
        let stdout = "";
        let stderr = "";

        child.stdout.on("data", (chunk: Buffer) => {
            stdout += chunk.toString();
        });
        child.stderr.on("data", (chunk: Buffer) => {
            stderr += chunk.toString();
        });

        const deadline = Date.now() + 20_000;

        while (!existsSync(join(cwd, readyFile)) && Date.now() < deadline) {
            await new Promise((resolve) => {
                setTimeout(resolve, 5);
            });
        }

        await new Promise((resolve) => {
            setTimeout(resolve, delay);
        });

        child.kill(signal);

        const status = await new Promise<number | null>((resolve) => {
            child.on("close", resolve);
        });

        // The task would write `late` after its sleep: a child that outlived the run writes it.
        await new Promise((resolve) => {
            setTimeout(resolve, 1500);
        });

        return { late: existsSync(join(cwd, "packages/p1/late")), status, stderr, stdout };
    };

    it.each([["SIGINT"], ["SIGTERM"]] as const)("stops the task on %s like Node: no entry, no summary, no orphan", async (signal) => {
        expect.hasAssertions();

        const script = "echo started > started; sleep 1; echo late > late";
        const nodeRoot = workspace(script);
        const nativeRoot = copy(nodeRoot);
        const node = await interrupt(nodeRoot, [process.execPath, nodeEntry, "run", "build"], baseEnvironment(), signal);
        const native = await interrupt(nativeRoot, [binary as string, "run", "build"], nativeEnvironment(paths.stub, paths.declineLog, baseEnvironment()), signal);

        expect(native.stdout).not.toContain(marker);
        expect(native.status).toBe(node.status);
        expect(mask(native.stdout)).toBe(mask(node.stdout));
        expect(native.stderr).toBe(node.stderr);
        expect(native.late).toBe(false);
        expect(node.late).toBe(false);
        expect(entries(nativeRoot)).toStrictEqual([]);
        expect(existsSync(join(nativeRoot, ".vis", "last-summary.json"))).toBe(false);
        expect(existsSync(join(nodeRoot, ".vis", "last-summary.json"))).toBe(false);
    });

    it.each([["SIGINT"], ["SIGTERM"]] as const)("passes %s sent to the launcher on to the binary, which stops the task like Node", async (signal) => {
        expect.hasAssertions();

        const script = "echo started > started; sleep 1; echo late > late";
        const nodeRoot = workspace(script);
        const nativeRoot = copy(nodeRoot);
        const launcher = join(packageRoot, "bin", "vis.mjs");
        const node = await interrupt(nodeRoot, [process.execPath, launcher, "run", "build"], { ...baseEnvironment(), VIS_NATIVE_BIN: join(paths.scratch, "no-binary") }, signal);
        const native = await interrupt(nativeRoot, [process.execPath, launcher, "run", "build"], { ...baseEnvironment(), VIS_FALLBACK_ENTRY_OVERRIDE: paths.stub, VIS_NATIVE_BIN: binary as string }, signal);

        expect(native.stdout).not.toContain(marker);
        expect(native.status).toBe(node.status);
        expect(mask(native.stdout)).toBe(mask(node.stdout));
        expect(native.late).toBe(false);
        expect(node.late).toBe(false);
        expect(entries(nativeRoot)).toStrictEqual([]);
        expect(existsSync(join(nativeRoot, ".vis", "last-summary.json"))).toBe(false);
    });

    // The start line is printed just before the task is started: a signal sent the moment it appears lands before or
    // while the task starts, and must still stop it once it exists.
    it.each([
        ["SIGINT", 0],
        ["SIGTERM", 1],
    ] as const)("stops a task that %s reaches while it is being started", async (signal, status) => {
        expect.hasAssertions();

        const root = workspace('echo $$ > "$INIT_CWD/pid"; sleep 2; echo late > "$INIT_CWD/late"');
        const child = spawn(binary as string, ["run", "build"], { cwd: root, env: nativeEnvironment(paths.stub, paths.declineLog, baseEnvironment()) });
        let stdout = "";

        let sent = false;

        const signalled = new Promise<void>((resolve) => {
            child.stdout.on("data", (chunk: Buffer) => {
                stdout += chunk.toString();

                // Once: a second signal after the footer is due would end the process, as it ends Node's.
                if (!sent && stdout.includes("> p1:build\n")) {
                    sent = true;
                    child.kill(signal);
                    resolve();
                }
            });
        });

        const closed = new Promise<number | null>((resolve) => {
            child.on("close", resolve);
        });

        await signalled;

        await expect(closed).resolves.toBe(status);

        // The task would write `late` after its sleep; a child that outlived the run writes it.
        await new Promise((resolve) => {
            setTimeout(resolve, 2500);
        });

        expect(existsSync(join(root, "late"))).toBe(false);
        expect(entries(root)).toStrictEqual([]);
        expect(existsSync(join(root, ".vis", "last-summary.json"))).toBe(false);
    });

    // The task ends at once and the signal follows 20 ms later: after the orchestrator decided to write the entry, and
    // before the summary, where VIS_TEST_HOLD_BEFORE_SUMMARY_MS keeps Node listening however fast it re-reads the inputs.
    it.each([["SIGINT"], ["SIGTERM"]] as const)("writes the entry but no summary when %s arrives after the task ended, like Node", async (signal) => {
        expect.hasAssertions();

        const files = Object.fromEntries(Array.from({ length: MANY_INPUTS }, (_, index) => [`packages/p1/src/many/f${String(index)}.ts`, `export const v${String(index)} = ${String(index)};\n`]));
        const nodeRoot = workspace('touch "$INIT_CWD/done"', files);
        const nativeRoot = copy(nodeRoot);
        const hold = { VIS_TEST_HOLD_BEFORE_SUMMARY_MS: "2000" };
        const node = await interrupt(nodeRoot, [process.execPath, nodeEntry, "run", "build"], baseEnvironment(hold), signal, "done", 20);
        const native = await interrupt(nativeRoot, [binary as string, "run", "build"], nativeEnvironment(paths.stub, paths.declineLog, baseEnvironment(hold)), signal, "done", 20);

        expect(native.stdout).not.toContain(marker);
        expect(node.status).toBe(0);
        expect(native.status).toBe(node.status);
        expect(mask(native.stdout)).toBe(mask(node.stdout));
        expect(native.stderr).toBe(node.stderr);
        expect(entries(nativeRoot)).toStrictEqual(entries(nodeRoot));
        expect(entries(nativeRoot)).toHaveLength(1);
        expect(existsSync(join(nodeRoot, ".vis", "last-summary.json"))).toBe(false);
        expect(existsSync(join(nativeRoot, ".vis", "last-summary.json"))).toBe(false);
    });

    /**
     * Starts `vis run build` through the launcher in a process group of its own, waits for the file `done` the task
     * writes and `delay` ms more, then sends `signal` to the whole group, as a terminal's Ctrl-C does.
     */
    const signalGroup = async (cwd: string, env: Record<string, string>, signal: NodeJS.Signals, delay: number) => {
        captures += 1;

        const files = { stderr: join(paths.scratch, `stderr-${String(captures)}`), stdout: join(paths.scratch, `stdout-${String(captures)}`) };
        const descriptors = { stderr: openSync(files.stderr, "w"), stdout: openSync(files.stdout, "w") };
        const child = spawn(process.execPath, [join(packageRoot, "bin", "vis.mjs"), "run", "build"], {
            cwd,
            detached: true,
            env,
            stdio: ["ignore", descriptors.stdout, descriptors.stderr],
        });
        const closed = new Promise<{ signal: NodeJS.Signals | null; status: number | null }>((resolve) => {
            child.on("close", (status, closedBy) => { resolve({ signal: closedBy, status }); });
        });
        const deadline = Date.now() + 30_000;

        while (!existsSync(join(cwd, "done")) && Date.now() < deadline) {
            await new Promise((resolve) => {
                setTimeout(resolve, 5);
            });
        }

        await new Promise((resolve) => {
            setTimeout(resolve, delay);
        });

        process.kill(-(child.pid as number), signal);

        const ended = await closed;

        closeSync(descriptors.stdout);
        closeSync(descriptors.stderr);

        return { ...ended, stderr: readFileSync(files.stderr, "utf8"), stdout: readFileSync(files.stdout, "utf8") };
    };

    // The launcher passes on what it receives, so a signal sent to the group reaches the binary twice: directly and
    // through the launcher. Neither copy may end the run where the one signal does not end Node's.
    it.each([["SIGINT"], ["SIGTERM"]] as const)("ends a run like Node when %s reaches the whole process group after the task ended", async (signal) => {
        expect.hasAssertions();

        const files = Object.fromEntries(Array.from({ length: MANY_INPUTS }, (_, index) => [`packages/p1/src/many/f${String(index)}.ts`, `export const v${String(index)} = ${String(index)};\n`]));
        const nodeRoot = workspace('touch "$INIT_CWD/done"', files);
        const nativeRoot = copy(nodeRoot);
        const hold = { VIS_TEST_HOLD_BEFORE_SUMMARY_MS: "2000" };
        const node = await signalGroup(nodeRoot, { ...baseEnvironment(hold), VIS_NATIVE_BIN: join(paths.scratch, "no-binary") }, signal, 20);
        const native = await signalGroup(nativeRoot, { ...baseEnvironment(hold), VIS_FALLBACK_ENTRY_OVERRIDE: paths.stub, VIS_NATIVE_BIN: binary as string }, signal, 20);

        expect(native.stdout).not.toContain(marker);
        expect(node.status).toBe(0);
        expect([native.status, native.signal]).toStrictEqual([node.status, node.signal]);
        expect(mask(native.stdout)).toBe(mask(node.stdout));
        expect(native.stdout).toContain(" succeeded \u00B7 ");
        expect(native.stderr).toBe(node.stderr);
        expect(entries(nativeRoot)).toStrictEqual(entries(nodeRoot));
        expect(existsSync(join(nodeRoot, ".vis", "last-summary.json"))).toBe(false);
        expect(existsSync(join(nativeRoot, ".vis", "last-summary.json"))).toBe(false);
    });

    /** The binary hands the run to Node before the task starts: the stub answers and the task's marker is never written. */
    const expectHandedOver = (root: string, args: string[], env: Record<string, string>, reason?: string): void => {
        takeDeclines();

        const native = runNative(root, args, env);

        expect(native.stdout).toBe(`${marker}\n`);
        expect(existsSync(join(root, "packages/p1/ran"))).toBe(false);
        expect(existsSync(join(root, ".vis", "last-summary.json"))).toBe(false);

        if (reason !== undefined) {
            expect(takeDeclines()).toContain(reason);
        }
    };

    const RAN = "echo ran > ran";

    describe("piped, outside CI, with a vis.config", () => {
        const outside = (extra: Record<string, string> = {}): Record<string, string> => baseEnvironment(extra, false);
        const configs: [string, string][] = [
            ["an empty config", "export default {};\n"],
            ["a config of keys that cannot change the run", 'export default { defaultBase: "main", release: {}, sponsor: { enabled: false } };\n'],
        ];

        it.each(configs)("answers a task that misses like Node under %s, and leaves the same home behind", (_name, config) => {
            expect.hasAssertions();

            const files = { "vis.config.ts": config };

            for (const [script, args] of [
                ["echo hello && echo world", ["run", "build"]],
                ["echo oops >&2", ["run", "build"]],
                ["echo bad && exit 3", ["run", "build"]],
                ["echo fresh", ["run", "build", "--no-cache"]],
            ] as const) {
                const { native, node } = expectParity(script, [...args], outside(), {}, files, true);

                // Node prints nothing of its own outside CI on a piped stderr: no tip, upgrade, sponsor or MCP notice.
                expect(node.stderr).toBe(native.stderr);
                expect(node.stderr === "" || node.stderr.startsWith("Some tasks failed.")).toBe(true);
            }
        });

        it.each([
            ["no vis.config", {}, {}, "a piped run outside CI with no vis.config: Node prints a notice"],
            ["CI set to 0", { "vis.config.ts": "export default {};\n" }, { CI: "0" }, undefined],
            ["CI set to nothing", { "vis.config.ts": "export default {};\n" }, { CI: "" }, undefined],
            ["only CONTINUOUS_INTEGRATION set", { "vis.config.ts": "export default {};\n" }, { CONTINUOUS_INTEGRATION: "1" }, undefined],
            ["a NODE_OPTIONS preload", { "preload.cjs": "process.env.PRELOAD_VAR = \"x\";\n", "vis.config.ts": "export default {};\n" }, { NODE_OPTIONS: "--require=./preload.cjs" }, "a NODE_OPTIONS setting other than the heap sizes"],
        ])("hands a miss with %s to Node before the task starts", (_name, files, extra, reason) => {
            expect.hasAssertions();

            expectHandedOver(workspace(RAN, files), ["run", "build"], outside(extra), reason);
        });

        it.skipIf(process.platform !== "darwin")("hands a miss on a terminal to Node before the task starts", () => {
            expect.hasAssertions();

            // `script` gives the binary a terminal on stdout and stderr, the way macOS takes it.
            const root = workspace(RAN, { "vis.config.ts": "export default {};\n" });
            const native = spawnSync("script", ["-q", "/dev/null", binary as string, "run", "build"], {
                cwd: root,
                encoding: "utf8",
                env: nativeEnvironment(paths.stub, paths.declineLog, outside()),
                stdio: ["ignore", "pipe", "pipe"],
            });

            expect(native.stdout).toContain(marker);
            expect(existsSync(join(root, "packages/p1/ran"))).toBe(false);
        });

        it("hands a run to Node while a service is registered for the workspace", () => {
            expect.hasAssertions();

            const root = workspace(RAN, { "vis.config.ts": "export default {};\n" });
            const homeDirectory = mkdtempSync(join(paths.scratch, "home-services-"));
            const registry = join(homeDirectory, ".vis", "workspaces", createHash("sha256").update(root).digest("hex").slice(0, 12), "services");

            mkdirSync(registry, { recursive: true });
            writeFileSync(join(registry, "db.json"), "{}");

            expectHandedOver(root, ["run", "build"], outside({ HOME: homeDirectory }), "a service registered for the workspace");
        });

        it("runs the task through the launcher and leaves what Node leaves", () => {
            expect.hasAssertions();

            const nodeRoot = workspace("echo through-the-launcher", { "vis.config.ts": "export default {};\n" });
            const nativeRoot = copy(nodeRoot);
            const homes = { native: mkdtempSync(join(paths.scratch, "home-launcher-native-")), node: mkdtempSync(join(paths.scratch, "home-launcher-node-")) };
            const launcher = join(packageRoot, "bin", "vis.mjs");
            const node = capture(process.execPath, [launcher, "run", "build"], { cwd: nodeRoot, env: { ...outside({ HOME: homes.node }), VIS_NATIVE_BIN: join(paths.scratch, "no-binary") } });
            // A hand-back would run the stub in the launcher's process and print the marker.
            const native = capture(process.execPath, [launcher, "run", "build"], {
                cwd: nativeRoot,
                env: { ...outside({ HOME: homes.native }), VIS_FALLBACK_ENTRY_OVERRIDE: paths.stub, VIS_NATIVE_BIN: binary as string },
            });

            expect(native.stdout).not.toContain(marker);
            expect(native.status).toBe(node.status);
            expect(mask(native.stdout)).toBe(mask(node.stdout));
            expect(native.stderr).toBe(node.stderr);
            expect(normaliseSummary(readSummary(nativeRoot))).toBe(normaliseSummary(readSummary(nodeRoot)));
            expect(entries(nativeRoot)).toStrictEqual(entries(nodeRoot));
            expect(homeTree(homes.native, nativeRoot)).toStrictEqual(homeTree(homes.node, nodeRoot));
        });
    });

    it.each([
        ["an npm_config_script_shell variable", {}, { npm_config_script_shell: "/bin/bash" }, "an npm script-shell setting the binary cannot rule out"],
        ["a script-shell in the project .npmrc", { ".npmrc": "script-shell=/bin/bash\n" }, {}, "an npm script-shell setting the binary cannot rule out"],
        ["a userconfig that moves the user .npmrc", {}, { npm_config_userconfig: "/elsewhere/.npmrc" }, "an npm script-shell setting the binary cannot rule out"],
        ["a PREFIX that moves the global npmrc", {}, { PREFIX: "/elsewhere" }, "an npm script-shell setting the binary cannot rule out"],
        ["an input path that is not ASCII", { "packages/p1/src/über.ts": "export {};\n" }, {}, "a task id or input path with characters the binary does not lay out"],
        ["a vis.config the binary cannot read", { "vis.config.ts": "export default { taskRunner: { parallel: 2 } };\n" }, {}, undefined],
        ["a remote cache", {}, { TURBO_API: "https://cache.example" }, undefined],
        // The Node CLI runs the preload in its own process, so the task inherits what it sets; the binary does not run it.
        ["a NODE_OPTIONS preload", { "preload.cjs": "process.env.PRELOAD_VAR = \"from-preload\";\n" }, { NODE_OPTIONS: "--require=./preload.cjs" }, "a NODE_OPTIONS setting other than the heap sizes"],
        ["a NODE_OPTIONS import", {}, { NODE_OPTIONS: "--import=data:text/javascript,0 --max-old-space-size=4096" }, "a NODE_OPTIONS setting other than the heap sizes"],
    ])("hands a run with %s to Node before the task starts", (_name, files, env, reason) => {
        expect.hasAssertions();

        expectHandedOver(workspace(RAN, files), ["run", "build"], baseEnvironment(env), reason);
    });

    it("hands a run to Node when an entry has expired, run history exists, or a pin is not met", () => {
        expect.hasAssertions();

        const expired = workspace(RAN, { "node_modules/.cache/vis/0123456789abcdef0123456789abcdef/code": "0" });
        const old = Date.now() / 1000 - 8 * 24 * 60 * 60;

        utimesSync(join(cacheDirectory(expired), "0123456789abcdef0123456789abcdef"), old, old);
        expectHandedOver(expired, ["run", "build"], baseEnvironment());
        expectHandedOver(workspace(RAN, { ".vis/runs/old.json": "{}" }), ["run", "build"], baseEnvironment());
        expectHandedOver(workspace(RAN, { "package.json": JSON.stringify({ engines: { node: "<1.0.0" }, name: "root", private: true }) }), ["run", "build"], baseEnvironment());
    });

    it("hands --no-cache over an entry that holds outputs to Node", () => {
        expect.hasAssertions();

        // The task counts its runs in the root, outside the files its key covers.
        const root = workspace('echo ran >> "$INIT_CWD/runs.log"');

        runNode(root, ["run", "build"]);

        const [entry] = entries(root);

        writeFileSync(join(cacheDirectory(root), entry!.name, "outputs-manifest.json"), "{}");

        const native = runNative(root, ["run", "build", "--no-cache"]);

        expect(native.stdout).toBe(`${marker}\n`);
        expect(readFileSync(join(root, "runs.log"), "utf8")).toBe("ran\n");
    });

    it("hands a run to Node when there is no VIS_VERSION to pass on to the task", () => {
        expect.hasAssertions();

        takeDeclines();

        const root = workspace(RAN);
        const native = spawnSync(binary as string, ["run", "build"], {
            cwd: root,
            encoding: "utf8",
            env: { ...baseEnvironment(), VIS_DECLINE_LOG: paths.declineLog, VIS_FALLBACK_ENTRY: paths.stub, VIS_FALLBACK_ENTRY_OVERRIDE: paths.stub },
        });

        expect(native.stdout).toBe(`${marker}\n`);
        expect(existsSync(join(root, "packages/p1/ran"))).toBe(false);
        expect(takeDeclines()).toContain("an environment the binary cannot hand a task the way Node does");
    });

    it.skipIf(process.platform !== "darwin")("hands a run to Node when the Node runtime would rewrite the macOS text encoding variable", () => {
        expect.hasAssertions();

        expectHandedOver(workspace(RAN), ["run", "build"], baseEnvironment({ __CF_USER_TEXT_ENCODING: "garbage" }), "an environment the binary cannot hand a task the way Node does");
    });

    // The manifest's tree reads `run` as tolerant: a token it does not know, a second word, a `--` (the task's own arguments)
    // and every declared option the binary does not reproduce are the handler's, and the task has not started when the
    // run is handed over.
    it.each([
        [["run", "build", "--parallel=0"]],
        [["run", "build", "--parallel=05"]],
        [["run", "build", "--no-cache", "--no-cache"]],
        [["run", "build", "--frobnicate"]],
        [["run", "build", "--no-chache"]],
        [["run", "build", "-x"]],
        [["run", "--frobnicate", "build"]],
        [["run", "build", "--no-cache", "--frobnicate"]],
        [["run", "build", "--", "--reporter=verbose"]],
        [["run", "build", "--"]],
        [["run", "build", "extra"]],
        [["run", "build", "--filter", "p1"]],
        [["run", "build", "--verbose"]],
        [["run", "build", "--parallel", "2"]],
        [["run", "build", "--cache"]],
        [["run"]],
    ])("hands `vis %j` to Node", (args) => {
        expect.hasAssertions();

        expectHandedOver(workspace(RAN), args, baseEnvironment());
    });

    it.skipIf(process.getuid?.() === 0)("hands a run whose .vis or cache directory cannot be written to Node", () => {
        expect.hasAssertions();

        const visRoot = workspace(RAN, { ".vis/keep": "" });

        chmodSync(join(visRoot, ".vis"), 0o555);
        expectHandedOver(visRoot, ["run", "build"], baseEnvironment(), "a cache or `.vis` directory the binary cannot write");
        chmodSync(join(visRoot, ".vis"), 0o755);

        const cacheRoot = workspace(RAN, { "node_modules/.cache/vis/.keep": "" });

        chmodSync(cacheDirectory(cacheRoot), 0o555);
        expectHandedOver(cacheRoot, ["run", "build"], baseEnvironment(), "a cache or `.vis` directory the binary cannot write");
        chmodSync(cacheDirectory(cacheRoot), 0o755);
    });

    it("keys a busier workspace exactly as Node does (the key layouts must not drift apart)", () => {
        expect.hasAssertions();

        const files = {
            ".env": "A=1\n",
            "packages/p1/A.md": "# a\n",
            "packages/p1/src/a-b.ts": "export {};\n",
            "packages/p1/src/a.b.ts": "export {};\n",
            "packages/p1/src/a_b.ts": "export {};\n",
            "packages/p1/src/Zed/inner.ts": "export {};\n",
            "tsconfig.json": '{ "compilerOptions": { "strict": true } }\n',
        };
        const nodeRoot = workspace("echo keyed", files);
        const nativeRoot = copy(nodeRoot);

        runNode(nodeRoot, ["run", "build"]);
        runNative(nativeRoot, ["run", "build"]);

        const task = (root: string) => JSON.parse(readSummary(root)).tasks[0] as { hash: string; hashDetails: Record<string, unknown> };

        expect(task(nativeRoot).hashDetails).toStrictEqual(task(nodeRoot).hashDetails);
        expect(task(nativeRoot).hash).toBe(task(nodeRoot).hash);
        expect(task(nativeRoot).hashDetails["layout"]).toBe(2);
        expect(entries(nativeRoot).map((entry) => entry.name)).toStrictEqual([task(nodeRoot).hash]);
    });
    describe("several tasks", () => {
        /** The files of the packages `p2`, `p3`, ... whose `build` scripts are `scripts`; `p1` is the workspace's own. */
        const packages = (scripts: string[]): Record<string, string> =>
            Object.fromEntries(
                scripts.flatMap((script, index) => {
                    const name = `p${String(index + 2)}`;

                    return [
                        [`packages/${name}/package.json`, JSON.stringify({ name, scripts: { build: script }, version: "1.0.0" }, undefined, 2)],
                        [`packages/${name}/src/index.ts`, `export const value = ${String(index + 2)};\n`],
                    ];
                }),
            );

        /** A workspace with one package per script, `p1` onwards. */
        const several = (scripts: string[], extra: Record<string, string> = {}): string => workspace(scripts[0]!, { ...packages(scripts.slice(1)), ...extra });

        /** The lines of a run, sorted: tasks that run side by side print in the order they happen to end, in Node too. */
        const sortedLines = (text: string, root: string): string[] => mask(text.replaceAll(root, "ROOT")).split("\n").toSorted();

        /** The failed tasks of the error, each with its tail, sorted: they are listed in the order they ended. */
        const failureChunks = (text: string): string[] => {
            const headline = "Some tasks failed.\n";

            if (!text.startsWith(headline)) {
                return [text];
            }

            return [headline, ...text.slice(headline.length).replace(/\n$/, "").split(/\n(?= {2}\S)/).toSorted()];
        };

        /** The summary with its run-specific values masked and, when the order is the tasks' timing, its tasks by id. */
        const summaryOf = (root: string, ordered: boolean): string => {
            const summary = JSON.parse(normaliseSummary(readSummary(root))) as { tasks: { taskId: string }[] };

            if (!ordered) {
                summary.tasks = summary.tasks.toSorted((a, b) => a.taskId.localeCompare(b.taskId));
            }

            return JSON.stringify(summary, undefined, 2);
        };

        /**
         * Runs Node in `nodeRoot` and the binary in a copy of it, and checks that they printed, wrote and ended alike: in
         * the same order when `ordered` (one slot, or tasks whose end order is forced), as sets of lines otherwise. The
         * summary lists tasks that started in the same millisecond in the order they ended, so its order is compared
         * only for a run of one slot.
         */
        const expectSeveral = (nodeRoot: string, args: string[], { env = baseEnvironment(), ordered = false } = {}) => {
            const oneSlot = args.includes("--parallel=1");
            const nativeRoot = copy(nodeRoot);
            const node = runNode(nodeRoot, args, env);

            takeDeclines();

            const native = runNative(nativeRoot, args, env);

            expect(takeDeclines()).toBe("");
            expect(native.stdout).not.toContain(marker);
            expect(native.status).toBe(node.status);

            if (ordered) {
                expect(mask(native.stdout.replaceAll(nativeRoot, "ROOT"))).toBe(mask(node.stdout.replaceAll(nodeRoot, "ROOT")));
                expect(native.stderr).toBe(node.stderr);
            } else {
                expect(sortedLines(native.stdout, nativeRoot)).toStrictEqual(sortedLines(node.stdout, nodeRoot));
                expect(failureChunks(native.stderr)).toStrictEqual(failureChunks(node.stderr));
            }

            if (existsSync(join(nodeRoot, ".vis", "last-summary.json"))) {
                expect(summaryOf(nativeRoot, oneSlot)).toBe(summaryOf(nodeRoot, oneSlot));
            } else {
                expect(existsSync(join(nativeRoot, ".vis", "last-summary.json"))).toBe(false);
            }

            expect(entries(nativeRoot)).toStrictEqual(entries(nodeRoot, true));
            expect(failureLogs(nativeRoot)).toStrictEqual(failureLogs(nodeRoot));

            return { native, nativeRoot, node, nodeRoot };
        };

        const echoes = (count: number): string[] => Array.from({ length: count }, (_, index) => `echo task-${String(index + 1)}`);

        it.each([[2], [3], [5], [20]])("runs %i tasks like Node", (count) => {
            expect.hasAssertions();

            const { native } = expectSeveral(several(echoes(count)), ["run", "build"]);

            expect(native.status).toBe(0);
            expect(native.stdout).toContain(`${String(count)} succeeded`);
        });

        it.each([["--parallel=1"], ["--parallel=2"], ["--parallel=50"]])("runs five tasks with %s like Node", (flag) => {
            expect.hasAssertions();

            const scripts = ["echo out-1", "echo err-2 >&2", "true", "echo out-4 && exit 4", "printf partial"];

            expectSeveral(several(scripts), ["run", "build", flag], { ordered: flag === "--parallel=1" });
        });

        it("passes the slots on to every task as VIS_TASK_SLOTS, like Node", () => {
            expect.hasAssertions();

            const script = 'echo "slots=$VIS_TASK_SLOTS"';

            expectSeveral(several([script, script, script]), ["run", "build", "--parallel=2"]);
            expectSeveral(several([script, script]), ["run", "build"]);
        });

        it.each([["one failing task among passing ones", ["echo a", "echo bad && exit 3", "echo c", "echo d"]], ["only failing tasks", ["echo a && exit 1", "echo b >&2 && exit 2", "exit 3"]]])(
            "runs %s to the end and reports every failure like Node",
            (_name, scripts) => {
                expect.hasAssertions();

                const { native } = expectSeveral(several(scripts), ["run", "build"]);

                expect(native.status).toBe(1);

                expectSeveral(several(scripts), ["run", "build", "--parallel=1"], { ordered: true });
            },
        );

        it("reports the last 2000 characters of each of two long failed outputs like Node", () => {
            expect.hasAssertions();

            const long = (tag: string) => `awk 'BEGIN { for (i = 0; i < 400; i++) print "${tag}-line-" i; exit 2 }'`;

            expectSeveral(several([long("first"), "echo fine", long("second")]), ["run", "build", "--parallel=1"], { ordered: true });
        });

        // Each failing task waits until the one before it has its failure log, which Node writes after it printed the
        // task's line: the tasks end in a fixed order, so the failures are listed in it on both sides.
        it("lists failures in the order the tasks ended, like Node", () => {
            expect.hasAssertions();

            const after = (previous: string) => `while [ ! -f "$INIT_CWD/.vis/last-failures/${previous}%3Abuild.json" ]; do sleep 0.01; done; sleep 0.2; `;
            const scripts = [`${after("p3")}echo first && exit 1`, "echo second && exit 2", `${after("p2")}echo third && exit 3`];

            const { native } = expectSeveral(several(scripts), ["run", "build"], { ordered: true });

            expect(native.stderr).toMatch(/^Some tasks failed\.\n {2}p2:build \(exit 2\):.*\n {2}p3:build \(exit 3\):.*\n {2}p1:build \(exit 1\):/s);
        });

        it("replays the hits and runs the misses of a run like Node", () => {
            expect.hasAssertions();

            const nodeRoot = several(echoes(5));

            // Node fills the cache; a source change in two projects makes them miss.
            runNode(nodeRoot, ["run", "build"]);

            for (const project of ["p2", "p4"]) {
                write(nodeRoot, `packages/${project}/src/index.ts`, "export const value = 0;\n");
            }

            const { native } = expectSeveral(nodeRoot, ["run", "build", "--parallel=1"], { ordered: true });

            expect(native.stdout).toContain("5 tasks completed");
            expect(native.stdout).toContain("(3 read from cache)");

            write(nodeRoot, "packages/p5/src/index.ts", "export const value = 9;\n");
            expectSeveral(nodeRoot, ["run", "build"]);
        });

        it("runs every task and replaces their entries with --no-cache, like Node", () => {
            expect.hasAssertions();

            const nodeRoot = several(echoes(4));

            runNode(nodeRoot, ["run", "build"]);

            const { native, nativeRoot } = expectSeveral(nodeRoot, ["run", "build", "--no-cache"]);

            expect(native.stdout).not.toContain("[cache]");
            expect(entries(nativeRoot)).toHaveLength(4);
        });

        it("answers a run of hits with --parallel like Node", () => {
            expect.hasAssertions();

            const nodeRoot = several(echoes(4));

            runNode(nodeRoot, ["run", "build"]);
            expectSeveral(nodeRoot, ["run", "build", "--parallel=1"], { ordered: true });
            expectSeveral(nodeRoot, ["run", "build", "--parallel=2"]);
        });

        // `p1` writes a file into `p3`, which starts after it under one slot: Node keys `p3` when it starts it, so the
        // file is in its key on both sides.
        it("keys a task that starts later with the files the tasks before it wrote, like Node", () => {
            expect.hasAssertions();

            const { nativeRoot, nodeRoot } = expectSeveral(several(['echo new > "$INIT_CWD/packages/p3/src/added.ts"', "echo two", "echo three"]), ["run", "build", "--parallel=1"], {
                ordered: true,
            });
            const nodes = (root: string) => (JSON.parse(readSummary(root)).tasks as { hashDetails: { nodes: Record<string, string> } }[])[2]!.hashDetails.nodes;

            expect(Object.keys(nodes(nodeRoot))).toContain("packages/p3/src/added.ts");
            expect(nodes(nativeRoot)).toStrictEqual(nodes(nodeRoot));
        });

        /** A task that marks the root with its project directory once it runs, sleeps, and would then write `late`: a task that outlived the run. */
        const SLEEPER = 'touch "$INIT_CWD/started-$(basename "$PWD")"; echo go; sleep 2; echo late > late';

        /** A workspace whose package `p&lt;i>` is named `names[i - 1]` and runs `scripts[i - 1]`, or prints its name. */
        const named = (names: string[], scripts: string[] = names.map((name) => `echo ${name}`)): string =>
            several(
                scripts,
                Object.fromEntries(names.map((name, index) => [`packages/p${String(index + 1)}/package.json`, JSON.stringify({ name, scripts: { build: scripts[index] }, version: "1.0.0" }, undefined, 2)])),
            );

        // The project directories sort differently from the task ids: Node starts by id, and lists the tasks of the
        // summary graph by project.
        it.each([[["z", "y", "a"]], [["B1", "b10", "b2", "a-b", "a_b", "@s/x"]]])("starts the tasks of projects named %j in Node's order", (names) => {
            expect.hasAssertions();

            const { native } = expectSeveral(named(names), ["run", "build", "--parallel=1"], { ordered: true });

            expect(native.stdout.indexOf(`> ${names.toSorted((a, b) => a.localeCompare(b))[0]!}:build`)).toBeLessThan(native.stdout.indexOf(`> ${names[0]!}:build`));
        });

        it("starts twenty tasks one at a time in Node's order", () => {
            expect.hasAssertions();

            expectSeveral(several(echoes(20)), ["run", "build", "--parallel=1"], { ordered: true });
        });

        // `a` (in `p3`) starts first; the skipped tasks are listed in project order, which is not the order of their ids.
        it.each([["SIGINT"], ["SIGTERM"]] as const)("lists the tasks %s kept from starting in project order, like Node", async (signal) => {
            expect.hasAssertions();

            const nodeRoot = named(["z", "y", "a"], [SLEEPER, SLEEPER, SLEEPER]);
            const nativeRoot = copy(nodeRoot);
            const args = ["run", "build", "--parallel=1"];
            const node = await interrupt(nodeRoot, [process.execPath, nodeEntry, ...args], baseEnvironment(), signal, "started-p3", 100);
            const native = await interrupt(nativeRoot, [binary as string, ...args], nativeEnvironment(paths.stub, paths.declineLog, baseEnvironment()), signal, "started-p3", 100);

            expect(native.stdout).not.toContain(marker);
            expect(native.status).toBe(node.status);
            expect(mask(native.stdout)).toBe(mask(node.stdout));
            expect(native.stdout).toContain("2 tasks skipped (dependency failed or --bail)\n      -  z:build\n      -  y:build\n");
            expect(native.stderr).toBe(node.stderr);
            expect(entries(nativeRoot)).toStrictEqual(entries(nodeRoot));
        });

        it.each(COLOUR_ENVIRONMENTS.map((environment) => [JSON.stringify(environment), environment] as const))("prints several tasks like Node under %s", (_name, environment) => {
            expect.hasAssertions();

            expectSeveral(several(["echo hello", "echo bad && exit 4", "true"]), ["run", "build", "--parallel=1"], { env: baseEnvironment(environment), ordered: true });
        });

        it("answers several tasks outside CI with a vis.config like Node", () => {
            expect.hasAssertions();

            const env = baseEnvironment({}, false);

            expectSeveral(several(["echo hello", "echo oops >&2", "echo bad && exit 3"], { "vis.config.ts": "export default {};\n" }), ["run", "build", "--parallel=1"], { env, ordered: true });
        });

        it.each([["SIGINT"], ["SIGTERM"]] as const)("stops the running tasks and skips the rest on %s like Node", async (signal) => {
            expect.hasAssertions();

            const nodeRoot = several(["echo fast", SLEEPER, SLEEPER, SLEEPER, SLEEPER]);
            const nativeRoot = copy(nodeRoot);
            const args = ["run", "build", "--parallel=2"];
            const node = await interrupt(nodeRoot, [process.execPath, nodeEntry, ...args], baseEnvironment(), signal, "started-p3", 100);
            const native = await interrupt(nativeRoot, [binary as string, ...args], nativeEnvironment(paths.stub, paths.declineLog, baseEnvironment()), signal, "started-p3", 100);
            const late = (root: string) => readdirSync(join(root, "packages")).filter((name) => existsSync(join(root, "packages", name, "late")));

            expect(native.stdout).not.toContain(marker);
            expect(native.status).toBe(node.status);
            expect(native.status).toBe(signal === "SIGINT" ? 0 : 1);
            expect(sortedLines(native.stdout, nativeRoot)).toStrictEqual(sortedLines(node.stdout, nodeRoot));
            expect(native.stdout).toContain("2 tasks skipped (dependency failed or --bail)\n      -  p4:build\n      -  p5:build\n");
            expect(failureChunks(native.stderr)).toStrictEqual(failureChunks(node.stderr));
            expect(late(nativeRoot)).toStrictEqual([]);
            expect(late(nodeRoot)).toStrictEqual([]);
            // Only the task that ended before the signal has an entry.
            expect(entries(nativeRoot)).toStrictEqual(entries(nodeRoot));
            expect(entries(nativeRoot)).toHaveLength(1);
            expect(failureLogs(nativeRoot)).toStrictEqual(failureLogs(nodeRoot));
            expect(existsSync(join(nativeRoot, ".vis", "last-summary.json"))).toBe(false);
            expect(existsSync(join(nodeRoot, ".vis", "last-summary.json"))).toBe(false);
        });

        it.each([["SIGINT"], ["SIGTERM"]] as const)("passes %s sent to the launcher on to the binary, which stops several tasks like Node", async (signal) => {
            expect.hasAssertions();

            const nodeRoot = several(["echo fast", SLEEPER, SLEEPER, SLEEPER]);
            const nativeRoot = copy(nodeRoot);
            const launcher = join(packageRoot, "bin", "vis.mjs");
            const args = [process.execPath, launcher, "run", "build", "--parallel=2"];
            const node = await interrupt(nodeRoot, args, { ...baseEnvironment(), VIS_NATIVE_BIN: join(paths.scratch, "no-binary") }, signal, "started-p3", 100);
            const native = await interrupt(nativeRoot, args, { ...baseEnvironment(), VIS_FALLBACK_ENTRY_OVERRIDE: paths.stub, VIS_NATIVE_BIN: binary as string }, signal, "started-p3", 100);
            const late = (root: string) => readdirSync(join(root, "packages")).filter((name) => existsSync(join(root, "packages", name, "late")));

            expect(native.stdout).not.toContain(marker);
            expect(native.status).toBe(node.status);
            expect(sortedLines(native.stdout, nativeRoot)).toStrictEqual(sortedLines(node.stdout, nodeRoot));
            expect(late(nativeRoot)).toStrictEqual([]);
            expect(entries(nativeRoot)).toStrictEqual(entries(nodeRoot));
            expect(existsSync(join(nativeRoot, ".vis", "last-summary.json"))).toBe(false);
        });

        /** The binary hands the run to Node before any task starts: no task's marker is written. */
        const expectNoneRan = (root: string, args: string[], env: Record<string, string>, reason?: string): void => {
            takeDeclines();

            const native = runNative(root, args, env);

            expect(native.stdout).toBe(`${marker}\n`);
            expect(readdirSync(join(root, "packages")).filter((name) => existsSync(join(root, "packages", name, "ran")))).toStrictEqual([]);
            expect(existsSync(join(root, ".vis", "last-summary.json"))).toBe(false);

            if (reason !== undefined) {
                expect(takeDeclines()).toContain(reason);
            }
        };

        it.each([
            ["a cycle between two projects", { "packages/p1/package.json": JSON.stringify({ dependencies: { p2: "workspace:*" }, name: "p1", scripts: { build: RAN }, version: "1.0.0" }), "packages/p2/package.json": JSON.stringify({ dependencies: { p1: "workspace:*" }, name: "p2", scripts: { build: RAN }, version: "1.0.0" }) }, "a run of several tasks that misses the cache or takes a flag, in a workspace whose projects depend on each other"],
            ["a project whose config sets dependsOn", { "packages/p2/project.json": '{ "targets": { "build": { "dependsOn": ["^build"] } } }' }, undefined],
            ["a project whose config sets cache: false", { "packages/p2/project.json": '{ "targets": { "build": { "cache": false } } }' }, undefined],
        ])("hands a run of several tasks with %s to Node before any task starts", (_name, files, reason) => {
            expect.hasAssertions();

            const root = several([RAN, RAN, RAN], files);

            expectNoneRan(root, ["run", "build"], baseEnvironment(), reason);
            expectNoneRan(root, ["run", "build", "--no-cache"], baseEnvironment(), reason);
            expectNoneRan(root, ["run", "build", "--parallel=2"], baseEnvironment(), reason);
        });

        it("hands several tasks to Node before any starts under a locale with a collation of its own, or with an entry it cannot replay", () => {
            expect.hasAssertions();

            expectNoneRan(several([RAN, RAN]), ["run", "build"], baseEnvironment({ LANG: "da_DK.UTF-8" }), "task ids whose start order the binary cannot decide");

            // Node writes the entries; a stored failure in one of them is a hit Node replays. The markers Node's run left
            // are removed, which gives each task its key back.
            const root = several([RAN, RAN]);

            runNode(root, ["run", "build"]);

            const [stored] = entries(root);

            writeFileSync(join(cacheDirectory(root), stored!.name, "code"), "1");

            for (const name of ["p1", "p2"]) {
                rmSync(join(root, "packages", name, "ran"));
            }

            rmSync(join(root, ".vis"), { force: true, recursive: true });
            expectNoneRan(root, ["run", "build"], baseEnvironment());
            expectNoneRan(root, ["run", "build", "--parallel=1"], baseEnvironment());
        });

        it.each([
            ["an npm script-shell setting", { ".npmrc": "script-shell=/bin/bash\n" }, {}, "an npm script-shell setting the binary cannot rule out"],
            ["a NODE_OPTIONS preload", { "preload.cjs": "process.env.PRELOAD_VAR = \"x\";\n" }, { NODE_OPTIONS: "--require=./preload.cjs" }, "a NODE_OPTIONS setting other than the heap sizes"],
            // Only the macOS Node runtime rewrites the variable; elsewhere the binary hands tasks the same one and runs them.
            ...(process.platform === "darwin"
                ? [["a text encoding the Node runtime rewrites", {}, { __CF_USER_TEXT_ENCODING: "garbage" }, "an environment the binary cannot hand a task the way Node does"] as const]
                : []),
            ["an input path the binary does not lay out", { "packages/p3/src/café.ts": "export {};\n" }, {}, "a task id or input path with characters the binary does not lay out"],
        ])("hands several tasks with %s to Node before any starts", (_name, files, extra, reason) => {
            expect.hasAssertions();

            expectNoneRan(several([RAN, RAN, RAN], files), ["run", "build"], baseEnvironment(extra), reason);
        });

        it.skipIf(process.getuid?.() === 0)("hands several tasks to Node before any starts when the cache cannot be written", () => {
            expect.hasAssertions();

            const root = several([RAN, RAN], { "node_modules/.cache/vis/.keep": "" });

            chmodSync(cacheDirectory(root), 0o555);
            expectNoneRan(root, ["run", "build"], baseEnvironment(), "a cache or `.vis` directory the binary cannot write");
            chmodSync(cacheDirectory(root), 0o755);
        });
    });
});
