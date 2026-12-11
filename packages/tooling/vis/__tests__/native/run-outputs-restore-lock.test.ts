import type { ChildProcess } from "node:child_process";
import { spawn, spawnSync } from "node:child_process";
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve as resolvePath } from "node:path";
import { fileURLToPath } from "node:url";

import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";

// The addon loader is not an export of the package (the restore probe is not part of its API), so the suite reaches it by path.
// eslint-disable-next-line import/no-relative-packages
import { cacheRestoreOutputsDetailed } from "../../../task-runner/index.js";
import { resolveNativeBinary } from "../../bin/resolve-binary.mjs";

/**
 * A hit whose outputs cannot be restored because a restore lock is not available: another process holds one, or the lock
 * directory cannot be used. The outputs are not in place (and may be half way through another restore), so the hit is not
 * a hit: Node runs the task, does not store over the entry, and says why on one line. The native binary must give the same
 * answer: a run in which every task hits is handed to Node before the first restore, and a task that hits after the first
 * batch of a run that misses is run by the binary itself.
 *
 * `VIS_RESTORE_LOCK_WAIT_MS` shortens the wait for a held lock, on both sides. Each case also runs the same hit without the
 * lock, so that a run which passes only because the wait variable changed the key is caught.
 */

const packageRoot = resolvePath(dirname(fileURLToPath(import.meta.url)), "..", "..");
const binary = resolveNativeBinary(packageRoot);
const nodeEntry = join(packageRoot, "dist", "bin.js");
const marker = "NATIVE-DELEGATED";
const { version } = JSON.parse(readFileSync(join(packageRoot, "package.json"), "utf8")) as { version: string };
const runnable = Boolean(binary) && process.platform !== "win32" && existsSync(nodeEntry);

const LOCKED_REASON = "a cache hit whose outputs cannot be restored because a lock is not available";
const HELD_NOTICE = "p1:build: cache restore skipped — another restore of these outputs holds a lock; running the task";
const BROKEN_NOTICE = "p1:build: cache restore skipped — the outputs restore locks cannot be used; running the task";

const write = (root: string, file: string, content: string): void => {
    mkdirSync(dirname(join(root, file)), { recursive: true });
    writeFileSync(join(root, file), content);
};

/** Each task appends a line here, outside the files its key covers: the number of lines is the number of runs. */
const RUN_LOG = 'echo ran >> "$INIT_CWD/runs.log"';

const configOf = (outputs: unknown[]): string => `export default { tasks: { build: ${JSON.stringify({ outputs })} } };\n`;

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

const home = mkdtempSync(join(tmpdir(), "vis-run-lock-home-"));

const baseEnvironment = (): Record<string, string> => {
    const env: Record<string, string> = { CI: "1", HOME: home, PATH: process.env["PATH"] ?? "", VIS_RESTORE_LOCK_WAIT_MS: "300" };
    const encoding = process.env["__CF_USER_TEXT_ENCODING"];

    if (encoding !== undefined) {
        env["__CF_USER_TEXT_ENCODING"] = encoding;
    }

    return env;
};

const mask = (text: string): string =>
    text
        .replaceAll(/\(\d+ (?:h|ms|[ms])(?: \d+ (?:h|ms|[ms]))?\)/g, "(N)")
        .replaceAll(/Took \d+ (?:h|ms|[ms])(?: \d+ (?:h|ms|[ms]))?/g, "Took N")
        .replaceAll(/· \d+\.\ds/g, "· Ns");

interface TaskSummary {
    cacheStatus: string;
    hash: string;
    taskId: string;
}

/** The notice is wrapped at the width of the terminal, which does not matter for what it says. */
const unwrapped = (text: string): string => text.replaceAll(/\s*\n\s*/g, " ");

const readSummaryText = (root: string): string => readFileSync(join(root, ".vis", "last-summary.json"), "utf8");

const summaryTasks = (root: string): TaskSummary[] => (JSON.parse(readSummaryText(root)) as { tasks: TaskSummary[] }).tasks;

const taskOf = (root: string, id: string): TaskSummary | undefined => summaryTasks(root).find((task) => task.taskId === id);

const normaliseSummary = (text: string): string => {
    const summary = JSON.parse(text) as Record<string, unknown> & { tasks: Record<string, unknown>[] };

    summary.tasks.sort((a, b) => String(a.taskId).localeCompare(String(b.taskId)));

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

const cacheDirectory = (root: string): string => join(root, "node_modules", ".cache", "vis");

const locksPath = (root: string): string => join(cacheDirectory(root), ".outputs-locks");

/** The committed entries of the cache by name. */
const entryNames = (root: string): string[] =>
    readdirSync(cacheDirectory(root))
        .filter((name) => /^[\da-f]{32}$/.test(name))
        .toSorted();

/** The archive bytes of every entry, by name: a run that stores over an entry changes them. */
const archives = (root: string): Record<string, string> =>
    Object.fromEntries(entryNames(root).map((name) => [name, readFileSync(join(cacheDirectory(root), name, "outputs.tar.br")).toString("base64")]));

/** Every file under `directory` with its content, and an empty directory by name. */
const tree = (root: string, directory: string): string[] => {
    const out: string[] = [];
    const walk = (relative: string): void => {
        const info = lstatSync(join(root, relative));

        if (info.isDirectory()) {
            const items = readdirSync(join(root, relative)).toSorted();

            if (items.length === 0) {
                out.push(`${relative}/`);
            }

            for (const item of items) {
                walk(`${relative}/${item}`);
            }
        } else {
            out.push(`${relative} ${readFileSync(join(root, relative), "utf8").trim()}`);
        }
    };

    if (existsSync(join(root, directory))) {
        walk(directory);
    }

    return out;
};

/** The workspace as a hand-over must leave it: every file and directory but the lock files, which a probe may create. */
const snapshot = (root: string): string[] => {
    const out: string[] = [];
    const walk = (relative: string): void => {
        for (const item of readdirSync(join(root, relative)).toSorted()) {
            const path = relative === "" ? item : `${relative}/${item}`;

            if (item === ".outputs-locks") {
                continue;
            }

            const info = lstatSync(join(root, path));

            if (info.isDirectory()) {
                out.push(`${path}/`);
                walk(path);
            } else {
                out.push(`${path} ${info.mode.toString(8)} ${readFileSync(join(root, path)).toString("base64")}`);
            }
        }
    };

    walk("");

    return out;
};

const runCount = (root: string): number => (existsSync(join(root, "runs.log")) ? readFileSync(join(root, "runs.log"), "utf8").split("\n").filter(Boolean).length : 0);

/** The Python that holds `flock` on the files it is given until its stdin closes. `flock`, not `lockf`: the restore takes `flock`. */
const HOLDER = [
    "import fcntl, os, sys",
    "fds = []",
    "for path in sys.argv[1:]:",
    "    fd = os.open(path, os.O_RDWR | os.O_CREAT, 0o600)",
    "    fcntl.flock(fd, fcntl.LOCK_EX)",
    "    fds.append(fd)",
    'print("ready", flush=True)',
    "sys.stdin.read()",
].join("\n");

describe.skipIf(!runnable)("a hit whose restore cannot take its locks runs the task, as Node does", { timeout: 120_000 }, () => {
    const paths = { declineLog: "", scratch: "", stub: "" };
    const holders: ChildProcess[] = [];
    let counter = 0;

    beforeAll(() => {
        paths.scratch = realpathSync(mkdtempSync(join(tmpdir(), "vis-run-lock-")));
        paths.stub = join(paths.scratch, "stub.mjs");
        paths.declineLog = join(paths.scratch, "declines.log");

        writeFileSync(paths.stub, `console.log("${marker}");\nprocess.exit(99);\n`);
    });

    afterEach(() => {
        for (const holder of holders.splice(0)) {
            holder.kill("SIGKILL");
        }
    });

    afterAll(() => {
        rmSync(paths.scratch, { force: true, recursive: true });
        rmSync(home, { force: true, recursive: true });
    });

    const workspace = (projects: Record<string, string>, files: Record<string, string> = {}): string => {
        counter += 1;

        return generate(join(paths.scratch, `w${String(counter)}`), projects, files);
    };

    const copyOf = (root: string): string => {
        counter += 1;

        const copy = join(paths.scratch, `w${String(counter)}`);

        expect(spawnSync("cp", ["-a", root, copy]).status).toBe(0);

        return copy;
    };

    const capture = (command: string, argv: string[], cwd: string, env: Record<string, string>): { status: number | null; stderr: string; stdout: string } => {
        const result = spawnSync(command, argv, { cwd, encoding: "utf8", env, maxBuffer: 64 * 1024 * 1024 });

        return { status: result.status, stderr: result.stderr, stdout: result.stdout };
    };

    const runNode = (root: string, args = ["run", "build"]) => capture(process.execPath, [nodeEntry, ...args], root, baseEnvironment());

    /** What the launcher gives the binary: with `handOver` the fallback is the stub, else the real Node CLI. */
    const runBinary = (root: string, args: string[], handOver: "node" | "stub") => {
        rmSync(paths.declineLog, { force: true });

        const environment: Record<string, string> = {
            ...baseEnvironment(),
            VIS_DECLINE_LOG: paths.declineLog,
            VIS_FALLBACK_ENTRY: handOver === "stub" ? paths.stub : nodeEntry,
            VIS_FALLBACK_ENTRY_OVERRIDE: handOver === "stub" ? paths.stub : nodeEntry,
            VIS_NODE: process.execPath,
            VIS_NODE_VERSION: process.version,
            VIS_VERSION: version,
            ...(handOver === "stub" ? { VIS_HANDOFF: "launcher", VIS_LAUNCHER: "node" } : {}),
        };
        const result = capture(binary as string, args, root, environment);

        return { ...result, declines: existsSync(paths.declineLog) ? readFileSync(paths.declineLog, "utf8") : "" };
    };

    /**
     * The lock files a restore of the entry `hash` into `root` takes, found by restoring it once into an empty lock directory
     * (the files are made when they are first taken, and their names come from a hash of the path, so a test cannot know them).
     * The restored outputs are removed again.
     */
    const locksOf = async (root: string, hash: string, outputs: string[]): Promise<string[]> => {
        rmSync(locksPath(root), { force: true, recursive: true });

        const outcome = await cacheRestoreOutputsDetailed(root, join(cacheDirectory(root), hash));

        expect(outcome.status).toBe("restored");

        const names = readdirSync(locksPath(root)).toSorted();

        for (const output of outputs) {
            rmSync(join(root, output), { force: true, recursive: true });
        }

        return names;
    };

    /** Holds `flock` on the lock files `names` of `root` from another process, until the test ends. */
    const hold = async (root: string, names: string[]): Promise<void> => {
        const holder = spawn("python3", ["-I", "-c", HOLDER, ...names.map((name) => join(locksPath(root), name))], { stdio: ["pipe", "pipe", "inherit"] });

        holders.push(holder);

        await new Promise<void>((resolve, reject) => {
            holder.stdout?.once("data", (chunk: Buffer) => {
                if (chunk.toString().startsWith("ready")) {
                    resolve();
                } else {
                    reject(new Error(`the lock holder said ${chunk.toString()}`));
                }
            });
            holder.once("exit", () => {
                reject(new Error("the lock holder ended before it held the locks"));
            });
        });
    };

    /** A file where the lock directory goes: nothing can be locked. */
    const breakLockDirectory = (root: string): void => {
        rmSync(locksPath(root), { force: true, recursive: true });
        writeFileSync(locksPath(root), "in the way");
    };

    const SCRIPT = (name: string): string => `mkdir -p dist && echo ${name} > dist/${name}.js && ${RUN_LOG} && echo built-${name}`;

    /** A workspace Node ran once, so that it holds the entries; `dist` of every project is deleted again. */
    const stored = (names: string[], extra: Record<string, string> = {}, projectScripts: Record<string, string> = {}): string => {
        const root = workspace(Object.fromEntries(names.map((name) => [name, projectScripts[name] ?? SCRIPT(name)])), { "vis.config.ts": configOf(["{projectRoot}/dist"]), ...extra });
        const first = runNode(root);

        expect(first.status).toBe(0);
        expect(runCount(root)).toBe(names.length);

        for (const name of names) {
            rmSync(join(root, `packages/${name}/dist`), { force: true, recursive: true });
        }

        return root;
    };

    /** Each case: its name, the notice it gives, whether a task whose own locks are free is restored, and how the locks are made unavailable. */
    const scenarios: [string, string, boolean, (root: string, hash: string, outputs: string[]) => Promise<void>][] = [
        [
            "a lock another process holds",
            HELD_NOTICE,
            true,
            async (root, hash, outputs) => {
                await hold(root, await locksOf(root, hash, outputs));
            },
        ],
        [
            "a lock directory that cannot be used",
            BROKEN_NOTICE,
            false,
            async (root) => {
                breakLockDirectory(root);
            },
        ],
    ];

    it("restores the hit when no lock is in the way (the control for every case below)", () => {
        expect.hasAssertions();

        const root = stored(["p1"]);
        const nodeRoot = copyOf(root);
        const nativeRoot = copyOf(root);
        const node = runNode(nodeRoot);
        const native = runBinary(nativeRoot, ["run", "build"], "stub");

        expect(taskOf(nodeRoot, "p1:build")?.cacheStatus).toBe("HIT");
        expect(node.stdout).not.toContain("restore skipped");
        expect(tree(nodeRoot, "packages/p1/dist")).toStrictEqual(["packages/p1/dist/p1.js p1"]);
        expect(runCount(nodeRoot)).toBe(1);

        // The binary answers it itself: it did not hand the run to the stub, and what it printed is Node's.
        expect(native.stdout).not.toContain(marker);
        expect(native.declines).toBe("");
        expect(mask(native.stdout)).toBe(mask(node.stdout));
        expect(tree(nativeRoot, "packages/p1/dist")).toStrictEqual(["packages/p1/dist/p1.js p1"]);
    });

    describe.each(scenarios)("%s", (_name, notice, otherTaskRestores, apply) => {
        it("runs the task from Node, without storing, and the binary hands the run over before it restores anything", async () => {
            expect.hasAssertions();

            const root = stored(["p1"]);
            const [hash] = entryNames(root);
            const before = archives(root);
            const nodeRoot = copyOf(root);
            const nativeRoot = copyOf(root);
            const outputs = ["packages/p1/dist"];

            await apply(nodeRoot, hash!, outputs);

            const node = runNode(nodeRoot);

            expect(node.status).toBe(0);
            expect(node.stderr).toBe("");
            expect(unwrapped(node.stdout)).toContain(`ⓘ ${notice}`);
            expect(node.stdout.indexOf("ⓘ p1:build")).toBeLessThan(node.stdout.indexOf("✓  p1:build"));
            expect(node.stdout).not.toContain("[cache]");
            expect(taskOf(nodeRoot, "p1:build")).toMatchObject({ cacheStatus: "MISS", hash });
            expect(runCount(nodeRoot)).toBe(2);
            expect(tree(nodeRoot, "packages/p1/dist")).toStrictEqual(["packages/p1/dist/p1.js p1"]);
            // The entry is as it was.
            expect(archives(nodeRoot)).toStrictEqual(before);

            await apply(nativeRoot, hash!, outputs);

            const handedOver = snapshot(nativeRoot);
            const stubbed = runBinary(nativeRoot, ["run", "build"], "stub");

            expect(stubbed.stdout).toBe(`${marker}\n`);
            expect(stubbed.status).toBe(99);
            expect(stubbed.declines).toContain(LOCKED_REASON);
            expect(snapshot(nativeRoot)).toStrictEqual(handedOver);
            expect(existsSync(join(nativeRoot, "packages/p1/dist"))).toBe(false);

            // Handed to Node for real: what comes out is what Node gives.
            const native = runBinary(nativeRoot, ["run", "build"], "node");

            expect(native.status).toBe(node.status);
            expect(native.stderr).toBe(node.stderr);
            expect(mask(native.stdout)).toBe(mask(node.stdout));
            expect(normaliseSummary(readSummaryText(nativeRoot))).toBe(normaliseSummary(readSummaryText(nodeRoot)));
            expect(runCount(nativeRoot)).toBe(2);
            expect(archives(nativeRoot)).toStrictEqual(before);
        });

        it("hands a run of two tasks over before the first of them is restored", async () => {
            expect.hasAssertions();

            // Two projects whose lock files differ: the files come from a hash of the path, so a pair that shares one is made again.
            for (let attempt = 0; attempt < 8; attempt += 1) {
                const root = stored(["p1", "p2"]);
                const [first, second] = ["p1", "p2"].map((name) => taskOf(root, `${name}:build`)!.hash) as [string, string];
                const nodeRoot = copyOf(root);
                const nativeRoot = copyOf(root);

                if (otherTaskRestores) {
                    // Only the second entry's locks are held, so the first task could be restored if the run did not look first.
                    const held = async (target: string): Promise<boolean> => {
                        const firstLocks = await locksOf(target, first, ["packages/p1/dist"]);
                        const secondLocks = await locksOf(target, second, ["packages/p2/dist"]);
                        const only = secondLocks.filter((name) => !firstLocks.includes(name));

                        if (only.length === 0) {
                            return false;
                        }

                        await hold(target, only);

                        return true;
                    };

                    if (!(await held(nodeRoot)) || !(await held(nativeRoot))) {
                        rmSync(root, { force: true, recursive: true });

                        continue;
                    }
                } else {
                    breakLockDirectory(nodeRoot);
                    breakLockDirectory(nativeRoot);
                }

                const node = runNode(nodeRoot);

                expect(node.status).toBe(0);
                // The first task was restored (or ran) and the second ran: Node restores one after the other.
                expect(summaryTasks(nodeRoot).find((task) => task.taskId === "p2:build")?.cacheStatus).toBe("MISS");

                const stubbed = runBinary(nativeRoot, ["run", "build"], "stub");

                expect(stubbed.stdout).toBe(`${marker}\n`);
                expect(stubbed.status).toBe(99);
                expect(stubbed.declines).toContain(LOCKED_REASON);
                // Nothing was restored before the hand-over: not the first task's outputs, which a restore could have made.
                expect(existsSync(join(nativeRoot, "packages/p1/dist"))).toBe(false);
                expect(existsSync(join(nativeRoot, "packages/p2/dist"))).toBe(false);
                expect(runCount(nativeRoot)).toBe(2);

                const native = runBinary(nativeRoot, ["run", "build"], "node");

                expect(native.status).toBe(0);
                expect(taskOf(nativeRoot, "p2:build")?.cacheStatus).toBe("MISS");
                expect(taskOf(nativeRoot, "p2:build")?.hash).toBe(second);
                // With one lock held the other task is restored and only `p2` runs; with no usable lock directory both run.
                expect(runCount(nativeRoot)).toBe(otherTaskRestores ? 3 : 4);

                return;
            }

            throw new Error("the two projects shared a lock file every time");
        });

        it("runs a task that hits after the first batch, and says why, as Node does", async () => {
            expect.hasAssertions();

            // `p1` writes a file into `p2`, so `p2` is keyed anew when it starts, after `p1` ended (`--parallel=1`); that key has an entry.
            const root = workspace(
                { p1: `mkdir -p dist && echo p1 > dist/p1.js && echo x > "$INIT_CWD/packages/p2/src/extra.ts" && ${RUN_LOG}`, p2: SCRIPT("p2") },
                { "vis.config.ts": configOf(["{projectRoot}/dist"]) },
            );
            const args = ["run", "build", "--parallel=1"];

            expect(runNode(root, args).status).toBe(0);

            const lateKey = taskOf(root, "p2:build")!.hash;

            // Back to the start, but for the entry of `p2` under its late key: `p1` misses, `p2` hits.
            rmSync(join(cacheDirectory(root), taskOf(root, "p1:build")!.hash), { force: true, recursive: true });
            rmSync(join(root, "packages/p2/src/extra.ts"));
            rmSync(join(root, "packages/p1/dist"), { force: true, recursive: true });
            rmSync(join(root, "packages/p2/dist"), { force: true, recursive: true });
            rmSync(join(root, "runs.log"));

            const before = archives(root);
            const nodeRoot = copyOf(root);
            const nativeRoot = copyOf(root);
            const outputs = ["packages/p2/dist"];

            await apply(nodeRoot, lateKey, outputs);

            const node = runNode(nodeRoot, args);

            await apply(nativeRoot, lateKey, outputs);

            const native = runBinary(nativeRoot, args, "stub");

            const lateNotice = notice.replace("p1:build", "p2:build");

            expect(node.status).toBe(0);
            expect(unwrapped(node.stdout)).toContain(`ⓘ ${lateNotice}`);
            expect(taskOf(nodeRoot, "p2:build")).toMatchObject({ cacheStatus: "MISS", hash: lateKey });
            // `p1` ran and so did `p2`, which found its entry and could not restore it.
            expect(runCount(nodeRoot)).toBe(2);
            expect(archives(nodeRoot)[lateKey]).toBe(before[lateKey]);

            // The binary runs it itself: no hand-over, and what it prints and records is Node's.
            expect(native.stdout).not.toContain(marker);
            expect(native.declines).toBe("");
            expect(native.status).toBe(node.status);
            expect(native.stderr).toBe(node.stderr);
            expect(mask(native.stdout)).toBe(mask(node.stdout));
            expect(normaliseSummary(readSummaryText(nativeRoot))).toBe(normaliseSummary(readSummaryText(nodeRoot)));
            expect(runCount(nativeRoot)).toBe(2);
            expect(tree(nativeRoot, "packages/p2/dist")).toStrictEqual(tree(nodeRoot, "packages/p2/dist"));
            expect(archives(nativeRoot)[lateKey]).toBe(before[lateKey]);
        });
    });
});
