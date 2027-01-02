import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { appendFileSync, closeSync, existsSync, lstatSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, readlinkSync, realpathSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve as resolvePath } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliDecompressSync } from "node:zlib";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { resolveNativeBinary } from "../../bin/resolve-binary.mjs";

/**
 * `vis run &lt;target>` for a workspace whose tasks depend on each other: project edges (a package that depends on another),
 * `dependsOn` in a static `vis.config` (`"^t"`, `"t"`, `{ target, dependencies }`, a dependency of another target) and the
 * scheduler settings that sit beside them. The suite records what the Node CLI does with those shapes (the header, the order
 * tasks start in, what a skipped task writes, which keys a dependent gets, the warnings). For the shapes the binary answers
 * (project edges, and `^t` or `{ target, dependencies }` on the run target over script targets) each case runs a copy of the
 * workspace through Node and another through the binary and compares what they printed, wrote and ended with
 * (`expectNativeEqualsNode`). The other shapes run the binary with a stub as its fallback and assert that the stub answered
 * with the arguments the binary was given (stdout is the marker and those arguments, status 99), that the workspace is left
 * byte for byte as it was (no task ran, nothing was written) and that the decline log names the reason. Those assertions
 * flip to "native equals Node" in the change that ships a shape.
 *
 * Node's order for tasks that become ready together is fixed; the order in which tasks that run side by side END is not
 * (it is the order their processes happen to finish). So the start order and the first batch are compared exactly where
 * they are fixed, the end lines of tasks that run side by side as a set, and the summary's tasks by `taskId`. The
 * scheduling invariants (a task starts after all its dependencies ended, no more tasks in flight than `--parallel`) are
 * checked on every Node run.
 */

const packageRoot = resolvePath(dirname(fileURLToPath(import.meta.url)), "..", "..");
const binary = resolveNativeBinary(packageRoot);
const nodeEntry = join(packageRoot, "dist", "bin.js");
const marker = "NATIVE-DELEGATED";
const { version } = JSON.parse(readFileSync(join(packageRoot, "package.json"), "utf8")) as { version: string };

/** The reason for a static `vis.config` with a `tasks` entry the binary does not read (anything but `outputs` and `description`). */
const CONFIG_REASON = "a vis.config with a setting that can change a cached run";

/** The reason for a task graph the config builds that the binary does not answer (a cycle, a selector that matches nothing, a warning). */
const TASK_GRAPH_REASON = "a task graph of the config that the binary does not answer";

/** The reason for a run of several cached tasks when projects depend on each other. */
const HIT_DEPENDENCIES_REASON = "a run of several cached tasks in a workspace whose projects depend on each other";

/** The reason for a run of several tasks that misses the cache or takes a flag when projects depend on each other. */
const MISS_DEPENDENCIES_REASON = "a run of several tasks that misses the cache or takes a flag, in a workspace whose projects depend on each other";

const write = (root: string, file: string, content: string): void => {
    mkdirSync(dirname(join(root, file)), { recursive: true });
    writeFileSync(join(root, file), content);
};

/** Each task appends its id here, outside the files its key covers: the lines are the runs, in order. */
const LOG = (id: string): string => `echo ${id} >> "$INIT_CWD/runs.log"`;

interface Project {
    /** `dependencies` on other projects of the workspace. */
    deps?: string[];
    /** `devDependencies` on other projects of the workspace. */
    dev?: string[];
    /** `peerDependencies` on other projects of the workspace: no edge that orders tasks. */
    peer?: string[];
    scripts: Record<string, string>;
}

/** A project whose `build` logs `id` (and runs `extra` scripts), depending on `deps`. */
const project = (id: string, deps: string[] = [], extra: Record<string, string> = {}, dev: string[] = []): Project => {
    return { deps, dev, scripts: { build: LOG(id), ...extra } };
};

/** A pnpm workspace with a fresh install marker, one package per entry of `projects`, and `files` written last. */
const generate = (root: string, projects: Record<string, Project>, files: Record<string, string> = {}): string => {
    write(root, "package.json", JSON.stringify({ name: "root", private: true }, undefined, 2));
    write(root, "pnpm-workspace.yaml", 'packages:\n  - "packages/*"\n');
    write(root, "pnpm-lock.yaml", "lockfileVersion: '9.0'\n");
    write(root, "node_modules/.modules.yaml", "layoutVersion: 5\n");

    const now = Date.now() / 1000;

    utimesSync(join(root, "pnpm-lock.yaml"), now - 60, now - 60);
    utimesSync(join(root, "node_modules/.modules.yaml"), now - 30, now - 30);

    for (const [name, spec] of Object.entries(projects)) {
        const edges = (names: string[] = []): Record<string, string> => Object.fromEntries(names.map((dependency) => [dependency, "workspace:*"]));

        write(
            root,
            `packages/${name}/package.json`,
            JSON.stringify({ dependencies: edges(spec.deps), devDependencies: edges(spec.dev), name, peerDependencies: edges(spec.peer), scripts: spec.scripts, version: "1.0.0" }, undefined, 2),
        );
        write(root, `packages/${name}/src/index.ts`, "export const value = 1;\n");
    }

    for (const [file, content] of Object.entries(files)) {
        write(root, file, content);
    }

    return root;
};

/** A `vis.config.ts` with the given `tasks` entries. */
const config = (tasks: Record<string, unknown>): Record<string, string> => {
    return { "vis.config.ts": `export default { tasks: ${JSON.stringify(tasks)} };\n` };
};

/** `build` waits for `build` of every project the project depends on. */
const BUILD_AFTER_DEPENDENCIES = config({ build: { dependsOn: ["^build"] } });

const home = mkdtempSync(join(tmpdir(), "vis-run-depends-on-home-"));

const baseEnvironment = (): Record<string, string> => {
    const env: Record<string, string> = { CI: "1", HOME: home, PATH: process.env["PATH"] ?? "" };
    const encoding = process.env["__CF_USER_TEXT_ENCODING"];

    if (encoding !== undefined) {
        env["__CF_USER_TEXT_ENCODING"] = encoding;
    }

    return env;
};

/** Durations, which differ from run to run. */
const mask = (text: string): string =>
    text
        .replaceAll(/\(\d+ (?:h|ms|[ms])(?: \d+ (?:h|ms|[ms]))?\)/g, "(N)")
        .replaceAll(/Took \d+ (?:h|ms|[ms])(?: \d+ (?:h|ms|[ms]))?/g, "Took N")
        .replaceAll(/· \d+\.\ds/g, "· Ns");

interface TaskSummary {
    cacheSkipReason?: string;
    cacheStatus: string;
    dependencies: string[];
    exitCode: number;
    hash?: string;
    hashDetails?: { command?: string; implicitDeps?: Record<string, string>; nodes?: Record<string, string> };
    outputs: string[];
    taskId: string;
    terminalOutput?: string;
}

interface RunSummary {
    stats: { cached: number; failed: number; skipped: number; succeeded: number; total: number };
    taskGraph: { dependencies: Record<string, string[]>; roots: string[] };
    tasks: TaskSummary[];
}

/** One line of the run's progress: a task starts, or ends (done, failed, skipped, each with its cache note). */
interface Event {
    cached: boolean;
    id: string;
    kind: "done" | "fail" | "skip" | "start";
}

const eventsOf = (stdout: string): Event[] => {
    const events: Event[] = [];

    for (const line of stdout.split("\n")) {
        const start = /^> (\S+)$/.exec(line);

        if (start) {
            events.push({ cached: false, id: start[1]!, kind: "start" });

            continue;
        }

        const end = /^([✓✖—]) {2}(\S+)( \[cache\])? \(N\)$/.exec(line);

        if (end) {
            events.push({ cached: end[3] !== undefined, id: end[2]!, kind: end[1] === "✓" ? "done" : end[1] === "✖" ? "fail" : "skip" });
        }
    }

    return events;
};

/** The ids of the `>` lines before the first end line: the first batch. */
const firstBatch = (events: Event[]): string[] => {
    const end = events.findIndex((event) => event.kind !== "start");

    return events.slice(0, end === -1 ? events.length : end).map((event) => event.id);
};

const startOrder = (events: Event[]): string[] => events.filter((event) => event.kind === "start").map((event) => event.id);

/** The end lines as `mark id`, sorted: tasks that run side by side end in the order their processes finish. */
const endSet = (events: Event[]): string[] =>
    events
        .filter((event) => event.kind !== "start")
        .map((event) => `${event.kind}${event.cached ? "-cache" : ""} ${event.id}`)
        .toSorted();

/** The lines from the closing banner to the end of the output. */
const footerOf = (stdout: string): string[] => {
    const lines = stdout.split("\n");
    const at = lines.findIndex((line) => /^ VIS {2}• {2}(?:Ran|Successfully ran) /.test(line));

    return at === -1 ? [] : lines.slice(at);
};

/**
 * What every Node run must satisfy, whatever the timing: a task starts after the end line of each of its dependencies,
 * no more tasks are in flight than `limit`, and every task that started ended.
 */
const expectSchedule = (events: Event[], dependencies: Record<string, string[]>, limit: number): void => {
    const endAt = new Map<string, number>();
    const started = new Set<string>();

    for (const [index, event] of events.entries()) {
        if (event.kind !== "start") {
            endAt.set(event.id, index);
        }
    }

    let inFlight = 0;
    let peak = 0;

    for (const [index, event] of events.entries()) {
        if (event.kind === "start") {
            started.add(event.id);
            inFlight += 1;
            peak = Math.max(peak, inFlight);

            for (const dependency of dependencies[event.id] ?? []) {
                expect(endAt.get(dependency), `${event.id} started before ${dependency} ended`).toBeLessThan(index);
            }
        } else if (started.has(event.id)) {
            inFlight -= 1;
        }
    }

    expect(peak).toBeLessThanOrEqual(limit);
    expect(inFlight).toBe(0);
};

/**
 * A slot freed by a task that ended is filled before the next end line is printed, whenever a task is ready: the line
 * after an end line is a `>` line while a free slot and a task whose dependencies all ended exist. Seen on every end line
 * of 405 checked runs of hits and misses, with one to three tasks in flight.
 */
const expectSlotsRefilled = (events: Event[], dependencies: Record<string, string[]>, limit: number): void => {
    const started = new Set<string>();
    const ended = new Set<string>();
    let inFlight = 0;

    for (const [index, event] of events.entries()) {
        if (event.kind === "start") {
            started.add(event.id);
            inFlight += 1;

            continue;
        }

        ended.add(event.id);

        if (started.has(event.id)) {
            inFlight -= 1;
        }

        const ready = Object.keys(dependencies).filter((id) => !started.has(id) && !ended.has(id) && (dependencies[id] ?? []).every((dependency) => ended.has(dependency)));

        if (ready.length > 0 && inFlight < limit && event.kind !== "skip") {
            expect(events[index + 1]?.kind, `after the end of ${event.id}`).toBe("start");
        }
    }
};

const runnable = Boolean(binary) && process.platform !== "win32" && existsSync(nodeEntry);

/**
 * The decline census of the CI job (`VIS_DECLINE_LOG`), when there is one. Each case reads the binary's reasons from a log
 * of its own, so the records are appended here once they were read.
 */
const censusLog = process.env["VIS_DECLINE_LOG"];

/** How long one CLI process may run: shorter than the timeout of a case, so a stuck child fails the case that started it. */
const SPAWN_DEADLINE_MS = 60_000;

/** The stub that stands in for the Node CLI: the marker, then the arguments it was started with. */
const STUB = `console.log("${marker}");\nconsole.log(JSON.stringify(process.argv.slice(2)));\nprocess.exit(99);\n`;

describe.skipIf(!runnable)("vis run with dependsOn and project edges: what Node does, what the binary answers and what it hands over", { timeout: 120_000 }, () => {
    const paths = { declineLog: "", scratch: "", stub: "" };
    let counter = 0;
    let captures = 0;

    beforeAll(() => {
        paths.scratch = realpathSync(mkdtempSync(join(tmpdir(), "vis-run-depends-on-")));
        paths.stub = join(paths.scratch, "stub.mjs");
        paths.declineLog = join(paths.scratch, "declines.log");

        writeFileSync(paths.stub, STUB);
    });

    afterAll(() => {
        rmSync(paths.scratch, { force: true, recursive: true });
        rmSync(home, { force: true, recursive: true });
    }, 180_000);

    const workspace = (projects: Record<string, Project>, files: Record<string, string> = {}): string => {
        counter += 1;

        return generate(join(paths.scratch, `w${String(counter)}`), projects, files);
    };

    /** A copy of `root` with its times, modes and links (`cp -a`). */
    const copyTree = (root: string): string => {
        counter += 1;

        const to = join(paths.scratch, `w${String(counter)}`);

        expect(spawnSync("cp", ["-a", root, to], { killSignal: "SIGKILL", timeout: SPAWN_DEADLINE_MS }).status).toBe(0);

        return to;
    };

    /**
     * Runs `command` with stdout and stderr in files, so a large output is complete (see the miss suite). The process has a
     * deadline and is killed when it passes; a process that cannot start or is killed fails the case with the command, its
     * arguments and what it wrote to stderr.
     */
    const capture = (command: string, argv: string[], options: { cwd: string; env: Record<string, string> }): { status: number | null; stderr: string; stdout: string } => {
        captures += 1;

        const files = { stderr: join(paths.scratch, `stderr-${String(captures)}`), stdout: join(paths.scratch, `stdout-${String(captures)}`) };
        const descriptors = { stderr: openSync(files.stderr, "w"), stdout: openSync(files.stdout, "w") };
        let result: ReturnType<typeof spawnSync>;

        try {
            result = spawnSync(command, argv, { ...options, killSignal: "SIGKILL", stdio: ["ignore", descriptors.stdout, descriptors.stderr], timeout: SPAWN_DEADLINE_MS });
        } finally {
            closeSync(descriptors.stdout);
            closeSync(descriptors.stderr);
        }

        const output = { status: result.status, stderr: readFileSync(files.stderr, "utf8"), stdout: readFileSync(files.stdout, "utf8") };

        if (result.error !== undefined) {
            throw new Error(`${command} ${argv.join(" ")} (in ${options.cwd}) did not finish: ${result.error.message}\nstderr:\n${output.stderr}`, { cause: result.error });
        }

        return output;
    };

    const readSummary = (root: string): RunSummary => JSON.parse(readFileSync(join(root, ".vis", "last-summary.json"), "utf8")) as RunSummary;

    /** The Node CLI, with the facts of the run that every case reads. */
    const runNode = (root: string, args: string[] = ["run", "build"]) => {
        const result = capture(process.execPath, [nodeEntry, ...args], { cwd: root, env: baseEnvironment() });
        const stdout = mask(result.stdout);
        const summary = existsSync(join(root, ".vis", "last-summary.json")) ? readSummary(root) : undefined;
        const tasks = Object.fromEntries((summary?.tasks ?? []).map((task) => [task.taskId, task]));
        const events = eventsOf(stdout);
        const limit = Number(/--parallel=(\d+)/.exec(args.join(" "))?.[1] ?? 3);

        if (summary !== undefined) {
            expectSchedule(events, summary.taskGraph.dependencies, limit);
        }

        return { events, footer: footerOf(stdout), header: stdout.split("\n")[0], status: result.status, stderr: result.stderr, stdout, summary, tasks };
    };

    const takeDeclines = (): string => {
        const text = existsSync(paths.declineLog) ? readFileSync(paths.declineLog, "utf8") : "";

        rmSync(paths.declineLog, { force: true });

        return text;
    };

    /**
     * Every path under `directory` (symbolic links not followed): a file with its mode, size and a digest of its bytes (no
     * decoding, no trimming), a link with its target, an empty directory with a trailing `/`.
     */
    const tree = (root: string, directory: string): string[] => {
        const out: string[] = [];
        const walk = (relative: string): void => {
            const info = lstatSync(join(root, relative));

            if (info.isSymbolicLink()) {
                out.push(`${relative} -> ${readlinkSync(join(root, relative))}`);
            } else if (info.isDirectory()) {
                const items = readdirSync(join(root, relative)).toSorted();

                if (items.length === 0) {
                    out.push(`${relative}/`);
                }

                for (const item of items) {
                    walk(`${relative}/${item}`);
                }
            } else {
                const bytes = readFileSync(join(root, relative));

                out.push(`${relative} ${info.mode.toString(8).slice(-3)} ${String(bytes.length)} ${createHash("sha256").update(bytes).digest("hex")}`);
            }
        };

        walk(directory);

        return out;
    };

    /** Every path under the workspace with its mode and content, to show that a run changed nothing. */
    const snapshot = (root: string): string[] =>
        readdirSync(root)
            .toSorted()
            .flatMap((name) => tree(root, name));

    /** The environment the launcher gives the binary, with the stub as its fallback. */
    const nativeEnvironment = (): Record<string, string> => {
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
        };
    };

    const runNative = (root: string, args: string[]) => {
        takeDeclines();

        const result = capture(binary as string, args, { cwd: root, env: nativeEnvironment() });
        const declines = takeDeclines();

        // The records also go to the census of the CI job, which these runs bypass with a log of their own.
        if (censusLog !== undefined && censusLog !== "" && declines !== "") {
            appendFileSync(censusLog, declines);
        }

        return { ...result, declines };
    };

    /**
     * The binary hands `args` to Node before any task starts: the stub answers with the marker and exactly `args` (status
     * 99), the workspace (its cache, its summary, the run log, every file a task could have written) is left byte for byte
     * as it was, and the decline log names `reason`. Every case's reason is decided before the check of npm's shell
     * setting, so it holds on any machine.
     */
    const expectHandedOver = (root: string, args: string[], reason: string): void => {
        const before = snapshot(root);
        const native = runNative(root, args);

        expect(native.stdout).toBe(`${marker}\n${JSON.stringify(args)}\n`);
        expect(native.status).toBe(99);
        expect(snapshot(root)).toStrictEqual(before);
        expect(native.declines).toContain(reason);
    };

    /** The flags a run can take that change how tasks are started: each is handed over with the same reason. */
    const FLAG_VARIANTS: string[][] = [[], ["--parallel=1"], ["--parallel=2"], ["--no-cache"]];

    /** Hands over `vis run &lt;target>` plain and with each flag, from the state `root` is in. */
    const expectHandedOverWithFlags = (root: string, reason: string, target = "build"): void => {
        for (const flags of FLAG_VARIANTS) {
            expectHandedOver(root, ["run", target, ...flags], reason);
        }
    };

    /**
     * Runs `vis run &lt;target>` plain and with each flag from the state `root` is in, through Node on a copy and through the
     * binary on another, and checks that they printed, wrote and ended alike. `root` itself is not run.
     */
    const expectNativeWithFlags = (root: string, { exact = false, flags = FLAG_VARIANTS, target = "build" }: { exact?: boolean; flags?: string[][]; target?: string } = {}): void => {
        for (const variant of flags) {
            expectNativeEqualsNode(twins(root), ["run", target, ...variant], { exact: exact || variant[0] === "--parallel=1" });
        }
    };

    /** The `dep:` keys a task folded into its key, as the ids they name. */
    const foldedDependencies = (task: TaskSummary | undefined): string[] =>
        Object.keys(task?.hashDetails?.implicitDeps ?? {})
            .filter((key) => key.startsWith("dep:"))
            .map((key) => key.slice("dep:".length))
            .toSorted();

    /** The text of every failure log of the last run. */
    const failureLogs = (root: string): string[] => {
        const directory = join(root, ".vis", "last-failures");

        return existsSync(directory) ? readdirSync(directory).map((name) => readFileSync(join(directory, name), "utf8")) : [];
    };

    const runLog = (root: string): string[] => (existsSync(join(root, "runs.log")) ? readFileSync(join(root, "runs.log"), "utf8").split("\n").filter(Boolean) : []);

    /** A run of hits over project edges: handed over before any task starts, whatever the shape of the edges. */
    const expectHandsHitsOver = (root: string): void => {
        expectHandedOver(root, ["run", "build"], HIT_DEPENDENCIES_REASON);
    };

    /** The names, modes and bytes of the files a `outputs.tar.br` holds, without the times in its headers (which are the seconds the files were written in). */
    const archiveListing = (file: string): string => {
        const tar = brotliDecompressSync(readFileSync(file));
        const entries: string[] = [];

        for (let offset = 0; offset + 512 <= tar.length && tar[offset] !== 0;) {
            const name = tar.toString("utf8", offset, offset + 100).replace(/\0.*$/s, "");
            const mode = tar.toString("utf8", offset + 100, offset + 107).replace(/\0.*$/s, "");
            const size = Number.parseInt(tar.toString("utf8", offset + 124, offset + 135).replace(/\0.*$/s, "") || "0", 8);

            entries.push(`${name} ${mode} ${tar.subarray(offset + 512, offset + 512 + size).toString("base64")}`);
            offset += 512 + Math.ceil(size / 512) * 512;
        }

        return entries.join("\n");
    };

    /**
     * The cache entries of a workspace: each entry's name and each file's name and bytes (an archive by what it holds). A
     * replaced entry's trash is left out, and so is the directory of a restore's locks, whose file names are random.
     */
    const cacheEntries = (root: string): { files: { content: string; name: string }[]; name: string }[] => {
        const directory = join(root, "node_modules", ".cache", "vis");

        if (!existsSync(directory)) {
            return [];
        }

        return readdirSync(directory)
            .filter((name) => !name.includes(".trash-") && name !== ".outputs-locks")
            .toSorted()
            .map((name) => {
                return {
                    files: readdirSync(join(directory, name))
                        .toSorted()
                        .map((file) => {
                            const path = join(directory, name, file);

                            return { content: file === "outputs.tar.br" ? archiveListing(path) : readFileSync(path).toString("base64"), name: file };
                        }),
                    name,
                };
            });
    };

    /** The summary with every run-specific value replaced and the tasks by id: tasks that start together are listed in start order. */
    const normalisedSummary = (root: string): unknown => {
        const summary = readSummary(root) as unknown as Record<string, unknown> & { tasks: Record<string, unknown>[] };

        for (const field of ["startTime", "endTime", "id", "duration"]) {
            summary[field] = "MASKED";
        }

        for (const task of summary.tasks) {
            for (const field of ["startTime", "endTime", "duration"]) {
                task[field] = "MASKED";
            }
        }

        summary.tasks = summary.tasks.toSorted((a, b) => String(a["taskId"]).localeCompare(String(b["taskId"])));

        return summary;
    };

    /** A Node copy and a binary copy of `root`, in the same state. */
    const twins = (root: string): { native: string; node: string } => {
        return { native: copyTree(root), node: copyTree(root) };
    };

    /**
     * Runs `args` through Node in `pair.node` and through the binary in `pair.native` (which must not hand it over) and checks
     * that they printed, wrote and ended alike. What runs side by side ends in the order the processes finish, so the end
     * lines are compared as a set, and the start order exactly where Node's is fixed (`fixedStarts`: the tasks ready together
     * start in the scheduler's sort order whichever of the running ones ends first) and the whole output where it all is
     * (`exact`: a chain, or one slot). Everything else is compared exactly: the header, the first
     * batch, the footer, the status, stderr, the summary (tasks by id, times masked), the cache entries, the run log as a
     * set and the failure logs.
     */
    const expectNativeEqualsNode = (pair: { native: string; node: string }, args: string[], { exact = false, fixedStarts = false } = {}): { native: ReturnType<typeof runNative>; node: ReturnType<typeof runNode> } => {
        const node = runNode(pair.node, args);

        takeDeclines();

        const native = runNative(pair.native, args);
        const nativeStdout = mask(native.stdout);
        const nativeEvents = eventsOf(nativeStdout);

        expect(native.declines).toBe("");
        expect(native.stdout).not.toContain(marker);
        expect(native.status).toBe(node.status);
        expect(native.stderr).toBe(node.stderr);
        expect(nativeStdout.split("\n")[0]).toBe(node.header);
        expect(footerOf(nativeStdout)).toStrictEqual(node.footer);
        expect(firstBatch(nativeEvents)).toStrictEqual(firstBatch(node.events));
        expect(endSet(nativeEvents)).toStrictEqual(endSet(node.events));

        if (exact || fixedStarts) {
            expect(startOrder(nativeEvents)).toStrictEqual(startOrder(node.events));
        } else {
            expect(startOrder(nativeEvents).toSorted()).toStrictEqual(startOrder(node.events).toSorted());
        }

        expect(normalisedSummary(pair.native)).toStrictEqual(normalisedSummary(pair.node));

        // The binary's own schedule: a task starts after the end line of each task it waits for, no more tasks are in flight than
        // slots, and a free slot is filled before the next end line, whatever Node did.
        const limit = Number(/--parallel=(\d+)/.exec(args.join(" "))?.[1] ?? 3);
        const { dependencies } = readSummary(pair.native).taskGraph;

        expectSchedule(nativeEvents, dependencies, limit);
        expectSlotsRefilled(nativeEvents, dependencies, limit);

        // A task that was skipped is followed by the other skipped tasks and then by the failed task that caused it.
        for (const [index, event] of nativeEvents.entries()) {
            if (event.kind === "skip") {
                expect(["skip", "fail"], `after the end of ${event.id}`).toContain(nativeEvents[index + 1]?.kind);
            }
        }

        // The binary's own schedule: a task starts after the end line of each task it waits for, and no more tasks are in flight
        // than slots, whatever Node did.
        expectSchedule(nativeEvents, readSummary(pair.native).taskGraph.dependencies, Number(/--parallel=(\d+)/.exec(args.join(" "))?.[1] ?? 3));

        expect(cacheEntries(pair.native)).toStrictEqual(cacheEntries(pair.node));
        expect(runLog(pair.native).toSorted()).toStrictEqual(runLog(pair.node).toSorted());

        const failures = (root: string): Record<string, string> => {
            const directory = join(root, ".vis", "last-failures");

            return existsSync(directory) ? Object.fromEntries(readdirSync(directory).map((name) => [name, readFileSync(join(directory, name), "utf8").replace(/"timestamp": "[^"]+"/, '"timestamp": "T"')])) : {};
        };

        expect(failures(pair.native)).toStrictEqual(failures(pair.node));

        if (exact) {
            expect(nativeEvents.map((event) => `${event.kind} ${event.id}`)).toStrictEqual(node.events.map((event) => `${event.kind} ${event.id}`));
        }

        return { native, node };
    };

    const CHAIN = { a: project("a"), b: project("b", ["a"]), c: project("c", ["b"]) };
    const DIAMOND = { a: project("a"), b: project("b", ["a"]), c: project("c", ["a"]), d: project("d", ["b", "c"]) };
    const TWO_CHAINS = { a: project("a"), b: project("b", ["a"]), x: project("x"), y: project("y", ["x"]) };

    /** The footer of a clean run of `count` tasks of `projects` projects: banner, tasks line, timing line. */
    const successFooter = (target: string, projects: string, count: number, timing: string, note = ""): string[] => [
        ` VIS  •  Successfully ran target ${target} for ${projects}`,
        "",
        `   ✓  ${String(count)} tasks completed${note}  ·  Took N`,
        "",
        `  ${timing} · Ns`,
        "",
    ];

    describe("project edges with no dependsOn", () => {
        /** `b` depends on `a`, `c` on `b`, and so on: the deepest project starts first in Node. */
        const FIVE = { a: project("a"), b: project("b", ["a"]), c: project("c", ["b"]), d: project("d", ["c"]), e: project("e", ["d"]) };
        const ids = ["a:build", "b:build", "c:build", "d:build", "e:build"];

        it("starts the deepest project first, keys no task by another and lists no edge, on a miss and on a hit", () => {
            expect.hasAssertions();

            const root = workspace(FIVE);
            const miss = runNode(root);

            expect(miss.status).toBe(0);
            expect(miss.header).toBe(" VIS  •  Running target build for 5 projects");
            expect(firstBatch(miss.events)).toStrictEqual(["e:build", "d:build", "c:build"]);
            // The ready tasks start in this order whichever of the first three ends first.
            expect(startOrder(miss.events)).toStrictEqual(["e:build", "d:build", "c:build", "b:build", "a:build"]);
            expect(endSet(miss.events)).toStrictEqual(ids.map((id) => `done ${id}`));
            expect(miss.footer).toStrictEqual(successFooter("build", "5 projects", 5, "5 succeeded"));
            // No task depends on another: the edges of the projects order the start and nothing else.
            expect(miss.summary?.taskGraph.roots.toSorted()).toStrictEqual(ids);
            expect(Object.values(miss.summary?.taskGraph.dependencies ?? {}).flat()).toStrictEqual([]);
            expect(miss.summary?.stats).toStrictEqual({ cached: 0, failed: 0, skipped: 0, succeeded: 5, total: 5 });

            for (const id of ids) {
                expect(foldedDependencies(miss.tasks[id])).toStrictEqual([]);
                expect(miss.tasks[id]?.dependencies).toStrictEqual([]);
            }

            const hit = runNode(root);

            expect(startOrder(hit.events)).toStrictEqual(["e:build", "d:build", "c:build", "b:build", "a:build"]);
            expect(endSet(hit.events)).toStrictEqual(ids.map((id) => `done-cache ${id}`));
            expect(hit.summary?.stats).toStrictEqual({ cached: 5, failed: 0, skipped: 0, succeeded: 0, total: 5 });
            expect(hit.tasks["c:build"]?.hash).toBe(miss.tasks["c:build"]?.hash);
        });

        it("starts one task at a time in the same order under --parallel=1, and two at a time under --parallel=2", () => {
            expect.hasAssertions();

            const root = workspace(FIVE);

            runNode(root);

            const one = runNode(root, ["run", "build", "--parallel=1"]);

            expect(one.events.map((event) => `${event.kind} ${event.id}`)).toStrictEqual(
                ["e", "d", "c", "b", "a"].flatMap((name) => [`start ${name}:build`, `done ${name}:build`]),
            );

            const two = runNode(root, ["run", "build", "--parallel=2"]);

            expect(firstBatch(two.events)).toStrictEqual(["e:build", "d:build"]);
            expect(startOrder(two.events)).toStrictEqual(["e:build", "d:build", "c:build", "b:build", "a:build"]);
        });

        it("answers a fresh workspace, a warm one with each flag, and a miss after a change, as Node does", () => {
            expect.hasAssertions();

            const pair = twins(workspace(FIVE));

            expectNativeEqualsNode(pair, ["run", "build"], { fixedStarts: true });

            // Every task hits: the run is answered in the order Node starts them in, and each flag is a run of its own.
            expectNativeEqualsNode(pair, ["run", "build"], { fixedStarts: true });
            expectNativeEqualsNode(pair, ["run", "build", "--parallel=1"], { exact: true });
            expectNativeEqualsNode(pair, ["run", "build", "--parallel=2"], { fixedStarts: true });
            expectNativeEqualsNode(pair, ["run", "build", "--no-cache"], { fixedStarts: true });

            // One task misses.
            for (const root of [pair.node, pair.native]) {
                write(root, "packages/c/src/index.ts", "export const value = 2;\n");
            }

            expectNativeEqualsNode(pair, ["run", "build"], { fixedStarts: true });
        });

        it("answers a run of hits in the order Node starts the deepest project first, for the shapes of the capture", () => {
            expect.hasAssertions();

            const shapes: Record<string, Record<string, Project>> = {
                // A project that only bridges two others still adds a level, and one without the target is not a task.
                "a bridge without the target": { a: project("a"), gap: { deps: ["a"], scripts: {} }, lone: project("lone"), top: project("top", ["gap"]) },
                chain: FIVE,
                diamond: DIAMOND,
                // Three levels and a project beside them: the ids alone would order them w, x, y, z.
                "y over x beside w, z over y": { w: project("w"), x: project("x"), y: project("y", ["x"]), z: project("z", ["y"]) },
            };

            for (const [name, projects] of Object.entries(shapes)) {
                const root = workspace(projects);

                runNode(root);

                const node = runNode(copyTree(root));

                expect(node.status, name).toBe(0);

                expectNativeEqualsNode(twins(root), ["run", "build"], { fixedStarts: true });
            }
        });

        it("orders nothing by a peer dependency, and lists the tasks by id as Node starts them", () => {
            expect.hasAssertions();

            // `core-utils:build` sorts before `core:build` (`-` before `:`), which project order does not.
            const root = workspace({ core: project("core"), "core-utils": { peer: ["core"], scripts: { build: LOG("core-utils") } } });
            const pair = twins(root);

            for (const state of ["miss", "hit"]) {
                const { node } = expectNativeEqualsNode(pair, ["run", "build"], { fixedStarts: true });

                expect(startOrder(node.events), state).toStrictEqual(["core-utils:build", "core:build"]);
            }
        });

        it("orders a run whose ids and depths disagree by depth first and by id within a depth", () => {
            expect.hasAssertions();

            // Depths: a 0, c 0, b 1 (over a), z 2 (over b): the ids alone would start a, b, c, z.
            const root = workspace({ a: project("a"), b: project("b", ["a"]), c: project("c"), z: project("z", ["b"]) });

            for (const flags of [[], ["--parallel=1"]]) {
                const pair = twins(root);

                for (const state of ["miss", "hit"]) {
                    const { node } = expectNativeEqualsNode(pair, ["run", "build", ...flags], { exact: flags.length > 0, fixedStarts: true });

                    expect(startOrder(node.events), state).toStrictEqual(["z:build", "b:build", "a:build", "c:build"]);
                }
            }
        });

        it("keeps a project-edge cycle on devDependencies out of the task graph in Node, and hands a miss over", () => {
            expect.hasAssertions();

            const root = workspace({ a: project("a", [], {}, ["b"]), b: project("b", [], {}, ["a"]) });

            expectHandedOver(root, ["run", "build"], MISS_DEPENDENCIES_REASON);

            const node = runNode(root);

            // No task edge, so no cycle in the task graph: nothing is broken and nothing is printed.
            expect(node.status).toBe(0);
            expect(node.stderr).toBe("");
            expect(startOrder(node.events)).toStrictEqual(["a:build", "b:build"]);

            expectHandedOver(root, ["run", "build", "--parallel=1"], MISS_DEPENDENCIES_REASON);
            expectHandsHitsOver(root);
        });
    });

    describe("^build over project edges", () => {
        it("runs a chain a -> b -> c in order, folds each dependency's key, and counts every task", () => {
            expect.hasAssertions();

            const root = workspace(CHAIN, BUILD_AFTER_DEPENDENCIES);

            // Before Node has run, and after it has stored every entry.
            expectNativeWithFlags(root);

            const miss = runNode(root);

            expect(miss.status).toBe(0);
            expect(runLog(root)).toStrictEqual(["a", "b", "c"]);
            expect(miss.header).toBe(" VIS  •  Running target build for 3 projects");
            // A chain has one ready task at a time: the whole output is fixed.
            expect(miss.events.map((event) => `${event.kind} ${event.id}`)).toStrictEqual(["a", "b", "c"].flatMap((name) => [`start ${name}:build`, `done ${name}:build`]));
            expect(miss.footer).toStrictEqual(successFooter("build", "3 projects", 3, "3 succeeded"));
            expect(miss.summary?.tasks.map((task) => task.taskId)).toStrictEqual(["a:build", "b:build", "c:build"]);
            expect(miss.summary?.taskGraph).toStrictEqual({ dependencies: { "a:build": [], "b:build": ["a:build"], "c:build": ["b:build"] }, roots: ["c:build"] });
            expect(miss.summary?.stats).toStrictEqual({ cached: 0, failed: 0, skipped: 0, succeeded: 3, total: 3 });

            // A dependent's key folds the hash of each direct dependency, which is that dependency's own key.
            expect(foldedDependencies(miss.tasks["a:build"])).toStrictEqual([]);
            expect(miss.tasks["b:build"]?.hashDetails?.implicitDeps?.["dep:a:build"]).toBe(miss.tasks["a:build"]?.hash);
            expect(miss.tasks["c:build"]?.hashDetails?.implicitDeps?.["dep:b:build"]).toBe(miss.tasks["b:build"]?.hash);
            expect(foldedDependencies(miss.tasks["c:build"])).toStrictEqual(["b:build"]);

            expectNativeWithFlags(root);

            const hit = runNode(root);

            expect(hit.events.map((event) => `${event.kind}${event.cached ? "-cache" : ""} ${event.id}`)).toStrictEqual(
                ["a", "b", "c"].flatMap((name) => [`start ${name}:build`, `done-cache ${name}:build`]),
            );
            expect(hit.footer).toStrictEqual(successFooter("build", "3 projects", 3, "3 cached", " (3 read from cache)"));
            expect(hit.tasks["c:build"]?.hash).toBe(miss.tasks["c:build"]?.hash);
            expect(runLog(root)).toStrictEqual(["a", "b", "c"]);

            expectNativeWithFlags(root);
        });

        it("starts a dependent in the next tick after its dependency's end line, for a hit as for a miss", () => {
            expect.hasAssertions();

            const root = workspace(CHAIN, BUILD_AFTER_DEPENDENCIES);

            for (const state of ["miss", "hit"] as const) {
                const run = runNode(root, ["run", "build", "--parallel=2"]);
                const lines = run.events.map((event) => `${event.kind} ${event.id}`);

                // The dependent's start line is the very next line after the end line of its dependency, so a slot freed
                // by a hit is used before any other line is printed.
                for (const [dependency, dependent] of [["a", "b"], ["b", "c"]] as const) {
                    const end = lines.findIndex((line) => line.endsWith(` ${dependency}:build`) && line.startsWith("done"));

                    expect(lines[end + 1], `${state}: ${dependent} after ${dependency}`).toBe(`start ${dependent}:build`);
                }
            }
        });

        it("refills a freed slot at once with the next ready task, with several tasks in flight, for a miss and for a hit", () => {
            expect.hasAssertions();

            const wide = { a: project("a"), b: project("b", ["a"]), c: project("c", ["a"]), d: project("d", ["a"]), e: project("e", ["a"]), f: project("f", ["a"]), g: project("g", ["b", "c", "d", "e", "f"]) };

            for (const projects of [wide, { ...DIAMOND, ...TWO_CHAINS, z: project("z", ["y"]) }]) {
                const root = workspace(projects, BUILD_AFTER_DEPENDENCIES);

                for (const flags of [[], ["--parallel=2"]]) {
                    rmSync(join(root, "node_modules", ".cache", "vis"), { force: true, recursive: true });

                    // The first run of each pair misses (no entry), the second hits.
                    for (const cacheStatus of ["MISS", "HIT"]) {
                        const run = runNode(root, ["run", "build", ...flags]);

                        expect(new Set(run.summary?.tasks.map((task) => task.cacheStatus))).toStrictEqual(new Set([cacheStatus]));

                        expectSlotsRefilled(run.events, run.summary?.taskGraph.dependencies ?? {}, flags.length === 0 ? 3 : 2);
                    }
                }
            }
        });

        it("runs everything again under --no-cache with the same keys, and re-keys the chain when a source changes", () => {
            expect.hasAssertions();

            const root = workspace(CHAIN, BUILD_AFTER_DEPENDENCIES);
            const first = runNode(root);
            const again = runNode(root, ["run", "build", "--no-cache"]);

            expect(runLog(root)).toStrictEqual(["a", "b", "c", "a", "b", "c"]);
            expect(again.summary?.tasks.map((task) => task.cacheStatus)).toStrictEqual(["MISS", "MISS", "MISS"]);
            expect(again.tasks["c:build"]?.hash).toBe(first.tasks["c:build"]?.hash);

            write(root, "packages/a/src/index.ts", "export const value = 5;\n");

            const changed = runNode(root);

            // The first project's change reaches the last one through the folded keys.
            for (const id of ["a:build", "b:build", "c:build"]) {
                expect(changed.tasks[id]?.cacheStatus).toBe("MISS");
                expect(changed.tasks[id]?.hash).not.toBe(first.tasks[id]?.hash);
            }
        });

        it("starts a diamond a -> (b, c) -> d with b and c side by side, and d after both", () => {
            expect.hasAssertions();

            const root = workspace(DIAMOND, BUILD_AFTER_DEPENDENCIES);

            expectNativeWithFlags(root);

            for (const state of ["miss", "hit"] as const) {
                const run = runNode(root);
                const cache = state === "hit" ? "-cache" : "";

                expect(run.header).toBe(" VIS  •  Running target build for 4 projects");
                expect(firstBatch(run.events)).toStrictEqual(["a:build"]);
                expect(startOrder(run.events)).toStrictEqual(["a:build", "b:build", "c:build", "d:build"]);
                // b and c end in the order their processes finish.
                expect(endSet(run.events)).toStrictEqual(["a", "b", "c", "d"].map((name) => `done${cache} ${name}:build`));
                expect(run.summary?.taskGraph).toStrictEqual({
                    dependencies: { "a:build": [], "b:build": ["a:build"], "c:build": ["a:build"], "d:build": ["b:build", "c:build"] },
                    roots: ["d:build"],
                });
                expect(foldedDependencies(run.tasks["d:build"])).toStrictEqual(["b:build", "c:build"]);
                expect(run.tasks["d:build"]?.hashDetails?.implicitDeps?.["dep:b:build"]).toBe(run.tasks["b:build"]?.hash);
                expect(run.tasks["d:build"]?.hashDetails?.implicitDeps?.["dep:c:build"]).toBe(run.tasks["c:build"]?.hash);

                expectNativeWithFlags(root);
            }

            // With two slots the first batch is the same and b, c fill them; with one, the order is fixed.
            const one = runNode(root, ["run", "build", "--parallel=1"]);

            expect(one.events.map((event) => event.id).filter((_id, index) => index % 2 === 0)).toStrictEqual(["a:build", "b:build", "c:build", "d:build"]);
        });

        it("starts the first task of each of two independent chains together, and the rest as slots and dependencies allow", () => {
            expect.hasAssertions();

            const root = workspace(TWO_CHAINS, BUILD_AFTER_DEPENDENCIES);

            expectNativeWithFlags(root);

            for (const flags of [[], ["--parallel=1"], ["--parallel=2"]]) {
                const run = runNode(root, ["run", "build", ...flags]);
                const { events } = run;

                // Which chain advances first depends on which task ends first; the first batch and the set do not.
                expect(firstBatch(events)).toStrictEqual(flags[0] === "--parallel=1" ? ["a:build"] : ["a:build", "x:build"]);
                expect(new Set(startOrder(events))).toStrictEqual(new Set(["a:build", "b:build", "x:build", "y:build"]));
                expect(endSet(events).filter((line) => line.startsWith("done"))).toHaveLength(4);
                expect(run.summary?.taskGraph.roots.toSorted()).toStrictEqual(["b:build", "y:build"]);
            }
        });

        it("reads a cache entry the binary wrote as Node does, and the other way round, for every task of a chain", () => {
            expect.hasAssertions();

            const root = workspace(CHAIN, BUILD_AFTER_DEPENDENCIES);

            // The binary runs and stores each task; Node then finds every key in the cache.
            const native = runNative(root, ["run", "build"]);

            expect(native.declines).toBe("");
            expect(native.status).toBe(0);
            expect(cacheEntries(root)).toHaveLength(3);

            const fromNative = runNode(root);

            expect(fromNative.summary?.tasks.map((task) => task.cacheStatus)).toStrictEqual(["HIT", "HIT", "HIT"]);
            expect(runLog(root)).toStrictEqual(["a", "b", "c"]);

            // Node runs and stores each task in another copy; the binary then answers every task from the cache.
            const other = workspace(CHAIN, BUILD_AFTER_DEPENDENCIES);
            const stored = runNode(other);

            expect(stored.summary?.tasks.map((task) => task.cacheStatus)).toStrictEqual(["MISS", "MISS", "MISS"]);

            const hit = runNative(other, ["run", "build"]);

            expect(hit.declines).toBe("");
            expect(hit.stdout).toContain("3 read from cache");
            expect(runLog(other)).toStrictEqual(["a", "b", "c"]);
            expect(normalisedSummary(other)).toStrictEqual(normalisedSummary(root));
        });

        it("counts a duplicated dependency twice in the dependency list and folds it once, as Node does", () => {
            expect.hasAssertions();

            const root = workspace({ a: project("a"), b: project("b", ["a"]) }, config({ build: { dependsOn: ["^build", "^build"] } }));

            expectNativeWithFlags(root);

            const run = runNode(root);

            expect(run.status).toBe(0);
            expect(run.summary?.taskGraph.dependencies["b:build"]).toStrictEqual(["a:build", "a:build"]);
            expect(run.tasks["b:build"]?.dependencies).toStrictEqual(["a:build", "a:build"]);
            expect(foldedDependencies(run.tasks["b:build"])).toStrictEqual(["a:build"]);

            expectNativeWithFlags(root);
        });

        it("keys `{ target, dependencies: true }` like `^build`", () => {
            expect.hasAssertions();

            const caret = runNode(workspace(CHAIN, BUILD_AFTER_DEPENDENCIES));
            const object = workspace(CHAIN, config({ build: { dependsOn: [{ dependencies: true, target: "build" }] } }));

            expectNativeWithFlags(object);

            const run = runNode(object);

            expect(run.summary?.taskGraph).toStrictEqual(caret.summary?.taskGraph);
            expect(run.tasks["c:build"]?.hash).toBe(caret.tasks["c:build"]?.hash);
            expect(run.stdout.split("\n").slice(0, 3)).toStrictEqual(caret.stdout.split("\n").slice(0, 3));

            expectNativeWithFlags(object);
        });
    });

    describe("a failing task", () => {
        const FAIL = (id: string): string => `${LOG(id)}; echo boom-${id}; exit 3`;
        /** `a` passes, `b` fails, `c` and `d` wait for `b`, `x` is unrelated. */
        const PROJECTS = { a: project("a"), b: { deps: ["a"], scripts: { build: FAIL("b") } }, c: project("c", ["b"]), d: project("d", ["c"]), x: project("x") };

        it("skips the transitive dependents of a failed task and runs the rest, in Node", () => {
            expect.hasAssertions();

            const root = workspace(PROJECTS, BUILD_AFTER_DEPENDENCIES);

            expectNativeWithFlags(root);

            const run = runNode(root, ["run", "build", "--parallel=1"]);

            expect(run.status).toBe(1);
            // Under one slot the order is fixed. The skipped tasks are written before the failed task's own end line,
            // breadth first from the failed task.
            expect(run.events.map((event) => `${event.kind} ${event.id}`)).toStrictEqual([
                "start a:build",
                "done a:build",
                "start b:build",
                "skip c:build",
                "skip d:build",
                "fail b:build",
                "start x:build",
                "done x:build",
            ]);
            expect(runLog(root)).toStrictEqual(["a", "b", "x"]);
            expect(run.header).toBe(" VIS  •  Running target build for 5 projects");
            // The footer does not list the skipped tasks (it lists them only when a deadlock left tasks unrun).
            expect(run.footer).toStrictEqual([" VIS  •  Ran target build for 5 projects", "", "   1 task failed:", "      ✖  b:build", "       Took N", "", "  2 succeeded · 1 failed · Ns", ""]);
            expect(run.stderr.startsWith("Some tasks failed.\n  b:build (exit 3):\n")).toBe(true);

            // The binary starts nothing after the failed task that waits for it: no marker of `c` or `d`, the same lines, the same error.
            const pair = twins(workspace(PROJECTS, BUILD_AFTER_DEPENDENCIES));
            const { native } = expectNativeEqualsNode(pair, ["run", "build", "--parallel=1"], { exact: true });

            expect(runLog(pair.native)).toStrictEqual(["a", "b", "x"]);
            expect(native.status).toBe(1);
            expect(native.stderr.startsWith("Some tasks failed.\n  b:build (exit 3):\n")).toBe(true);

            expectNativeWithFlags(root);
        });

        it("writes a skipped task as SKIPPED with no key, no status text and no reason, and counts it in the total only", () => {
            expect.hasAssertions();

            const root = workspace(PROJECTS, BUILD_AFTER_DEPENDENCIES);
            const run = runNode(root, ["run", "build", "--parallel=1"]);
            const skipped = run.tasks["c:build"];

            expect(skipped).toBeDefined();
            expect(skipped?.cacheStatus).toBe("SKIPPED");
            expect(skipped?.exitCode).toBe(0);
            expect(skipped?.dependencies).toStrictEqual(["b:build"]);
            // A task that never ran has no key, no key details and no terminal output; its dependency's failure is not recorded.
            expect(skipped?.hash).toBeUndefined();
            expect(skipped?.hashDetails).toBeUndefined();
            expect(skipped?.terminalOutput).toBeUndefined();
            expect(run.tasks["d:build"]?.cacheStatus).toBe("SKIPPED");
            expect(run.tasks["d:build"]?.hash).toBeUndefined();

            // The summary lists tasks by the time they started (a skipped task's time is the moment it was skipped), not
            // in graph order.
            const times = (run.summary?.tasks ?? []).map((task) => Date.parse((task as TaskSummary & { startTime: string }).startTime));

            expect(times).toStrictEqual(times.toSorted((a, b) => a - b));
            expect(run.summary?.tasks.map((task) => task.taskId).toSorted()).toStrictEqual(["a:build", "b:build", "c:build", "d:build", "x:build"]);
            // `total` and `skipped` count them; the timing line leaves them out.
            expect(run.summary?.stats).toStrictEqual({ cached: 0, failed: 1, skipped: 2, succeeded: 2, total: 5 });

            // The text a skipped task carries inside Node is written nowhere a user or a script can read it.
            const written = [run.stdout, run.stderr, readFileSync(join(root, ".vis", "last-summary.json"), "utf8"), ...failureLogs(root)];

            for (const text of written) {
                expect(text).not.toContain("upstream dependency failed");
            }

            // The failed task's key is set, and nothing is stored for it.
            expect(run.tasks["b:build"]?.hash).toBeDefined();
            expect(readdirSync(join(root, "node_modules", ".cache", "vis")).filter((name) => /^[\da-f]{32}$/.test(name))).toHaveLength(2);
        });

        it("lists the failed task's skipped dependents before it when tasks run side by side, with the others ending in any order", () => {
            expect.hasAssertions();

            const root = workspace(PROJECTS, BUILD_AFTER_DEPENDENCIES);

            runNode(root, ["run", "build"]);

            // The second run: a and x hit, b runs and fails again (a failure is never stored), c and d are skipped again.
            const run = runNode(root, ["run", "build"]);
            const lines = run.events.filter((event) => event.kind !== "start").map((event) => `${event.kind} ${event.id}`);
            const failed = lines.indexOf("fail b:build");

            expect(lines.slice(failed - 2, failed + 1)).toStrictEqual(["skip c:build", "skip d:build", "fail b:build"]);
            expect(endSet(run.events)).toStrictEqual(["done-cache a:build", "done-cache x:build", "fail b:build", "skip c:build", "skip d:build"]);
            // The first run started `a` and `x` together, so the order of their lines is the order the processes got there.
            expect(runLog(root).toSorted()).toStrictEqual(["a", "b", "b", "x"]);
            expect(run.summary?.stats).toStrictEqual({ cached: 2, failed: 1, skipped: 2, succeeded: 0, total: 5 });
            expect(run.tasks["b:build"]?.cacheStatus).toBe("MISS");

            expectNativeWithFlags(root);
        });
    });

    describe("a dependency that hits while its dependent misses, and the reverse", () => {
        it("ends each hit on its own and fills the slot it frees before the next end line, beside tasks that run", () => {
            expect.hasAssertions();

            // Two chains, `z` after `a` and `b` after `x`: `a` and `x` hit, `z` and `b` changed and run.
            const root = workspace({ a: project("a"), b: project("b", ["x"]), x: project("x"), z: project("z", ["a"]) }, BUILD_AFTER_DEPENDENCIES);

            runNode(root);
            write(root, "packages/z/src/index.ts", "export const value = 2;\n");
            write(root, "packages/b/src/index.ts", "export const value = 2;\n");

            for (const args of [["run", "build"], ["run", "build", "--parallel=2"]]) {
                expectNativeEqualsNode(twins(root), args);
            }
        });

        it("runs only the dependent when its own source changed", () => {
            expect.hasAssertions();

            const root = workspace({ app: project("app", ["lib"]), lib: project("lib") }, BUILD_AFTER_DEPENDENCIES);
            const first = runNode(root);

            write(root, "packages/app/src/index.ts", "export const value = 2;\n");
            expectNativeWithFlags(root);

            const run = runNode(root);

            expect(run.tasks["lib:build"]?.cacheStatus).toBe("HIT");
            expect(run.tasks["app:build"]?.cacheStatus).toBe("MISS");
            expect(run.tasks["lib:build"]?.hash).toBe(first.tasks["lib:build"]?.hash);
            expect(run.tasks["app:build"]?.hash).not.toBe(first.tasks["app:build"]?.hash);
            expect(runLog(root)).toStrictEqual(["lib", "app", "app"]);
            expect(run.footer.slice(0, 3)).toStrictEqual([" VIS  •  Successfully ran target build for 2 projects", "", "   ✓  2 tasks completed (1 read from cache)  ·  Took N"]);
            // The timing line names the counts that are not zero: succeeded first, then cached.
            expect(run.footer.at(-2)).toBe("  1 succeeded · 1 cached · Ns");

            expectNativeWithFlags(root);
        });

        it("hits the dependent while its dependency runs again, when only the dependency's entry is gone", () => {
            expect.hasAssertions();

            const root = workspace({ app: project("app", ["lib"]), lib: project("lib") }, BUILD_AFTER_DEPENDENCIES);
            const first = runNode(root);
            const libKey = first.tasks["lib:build"]?.hash ?? "";

            rmSync(join(root, "node_modules", ".cache", "vis", libKey), { force: true, recursive: true });
            expectNativeWithFlags(root);

            const run = runNode(root);

            // The dependent's key folds the dependency's key, not its entry: both keys are unchanged.
            expect(run.tasks["lib:build"]?.cacheStatus).toBe("MISS");
            expect(run.tasks["app:build"]?.cacheStatus).toBe("HIT");
            expect(run.tasks["lib:build"]?.hash).toBe(libKey);
            expect(run.tasks["app:build"]?.hash).toBe(first.tasks["app:build"]?.hash);
            expect(runLog(root)).toStrictEqual(["lib", "app", "lib"]);
            expect(run.events.map((event) => `${event.kind}${event.cached ? "-cache" : ""} ${event.id}`)).toStrictEqual(["start lib:build", "done lib:build", "start app:build", "done-cache app:build"]);
            expect(run.footer.at(-2)).toBe("  1 succeeded · 1 cached · Ns");

            expectNativeWithFlags(root);
        });

        it("misses both when the dependency's source changed", () => {
            expect.hasAssertions();

            const root = workspace({ app: project("app", ["lib"]), lib: project("lib") }, BUILD_AFTER_DEPENDENCIES);

            runNode(root);
            write(root, "packages/lib/src/index.ts", "export const value = 3;\n");

            const run = runNode(root);

            expect(run.summary?.tasks.map((task) => task.cacheStatus)).toStrictEqual(["MISS", "MISS"]);
            expect(runLog(root)).toStrictEqual(["lib", "app", "lib", "app"]);
        });
    });

    describe("the key of a dependent after its dependency self-modified its inputs or failed", () => {
        const DEPENDENT = (script: string) => { return { app: project("app", ["lib"]), lib: project("lib", [], { build: `${LOG("lib")}; ${script}` }) }; };

        it("folds the dependency's declared key although the dependency stored nothing, and misses each run while that key moves", () => {
            expect.hasAssertions();

            // Appending a line changes the input's bytes on every run.
            const root = workspace(DEPENDENT("echo line >> src/index.ts"), BUILD_AFTER_DEPENDENCIES);

            expectNativeWithFlags(root);

            for (let attempt = 0; attempt < 3; attempt += 1) {
                const run = runNode(root);
                const lib = run.tasks["lib:build"];
                const app = run.tasks["app:build"];

                expect(lib?.cacheStatus).toBe("MISS");
                expect(lib?.cacheSkipReason).toBe("self-modified");
                expect(run.stdout).toContain("caching skipped — task modified its own input");
                // The dependency's `hash` is set (the declared one), and the dependent folds exactly it and runs.
                expect(lib?.hash).toBeDefined();
                expect(app?.hashDetails?.implicitDeps?.["dep:lib:build"]).toBe(lib?.hash);
                expect(app?.cacheStatus).toBe("MISS");
                expect(app?.cacheSkipReason).toBeUndefined();
                expect(run.status).toBe(0);
            }

            // Nothing was stored for the dependency; the dependent's entries are keyed by keys that never come back.
            expect(runLog(root)).toStrictEqual(["lib", "app", "lib", "app", "lib", "app"]);

            expectNativeWithFlags(root);
        });

        it("settles once the dependency rewrites its input with the same content", () => {
            expect.hasAssertions();

            const root = workspace(DEPENDENT("echo same > src/index.ts"), BUILD_AFTER_DEPENDENCIES);
            const runs = [runNode(root), runNode(root), runNode(root)];

            expect(runs.map((run) => run.tasks["lib:build"]?.cacheStatus)).toStrictEqual(["MISS", "MISS", "HIT"]);
            expect(runs.map((run) => run.tasks["lib:build"]?.cacheSkipReason)).toStrictEqual(["self-modified", undefined, undefined]);
            expect(runs.map((run) => run.tasks["app:build"]?.cacheStatus)).toStrictEqual(["MISS", "MISS", "HIT"]);

            for (const run of runs) {
                expect(run.tasks["app:build"]?.hashDetails?.implicitDeps?.["dep:lib:build"]).toBe(run.tasks["lib:build"]?.hash);
            }

            expect(runLog(root)).toStrictEqual(["lib", "app", "lib", "app"]);
        });

        it("gives a dependent of a failed task no key at all", () => {
            expect.hasAssertions();

            const root = workspace({ app: project("app", ["lib"]), lib: { scripts: { build: `${LOG("lib")}; exit 3` } } }, BUILD_AFTER_DEPENDENCIES);
            const run = runNode(root);

            expect(run.status).toBe(1);
            expect(run.tasks["lib:build"]?.hash).toBeDefined();
            expect(run.tasks["app:build"]?.cacheStatus).toBe("SKIPPED");
            expect(run.tasks["app:build"]?.hash).toBeUndefined();
            expect(run.tasks["app:build"]?.hashDetails).toBeUndefined();
            expect(runLog(root)).toStrictEqual(["lib"]);

            expectNativeWithFlags(root);
        });
    });

    describe("same-project dependsOn: test after build", () => {
        const TEST_AFTER_BUILD = config({ test: { dependsOn: ["build"] } });
        const PAIR = (extra: string) => { return { p: { scripts: { build: `${LOG("build")}${extra}`, test: LOG("test") } } }; };

        it("counts the dependency tasks in the total but not in the header, and starts every project's build first", () => {
            expect.hasAssertions();

            const root = workspace({ a: { scripts: { build: LOG("a-build"), test: LOG("a-test") } }, b: { scripts: { build: LOG("b-build"), test: LOG("b-test") } } }, TEST_AFTER_BUILD);

            expectNativeWithFlags(root, { target: "test" });

            const run = runNode(root, ["run", "test"]);

            // Question 1: "projects" is the projects that have the run target, however many dependency tasks run.
            expect(run.header).toBe(" VIS  •  Running target test for 2 projects");
            expect(run.footer.slice(0, 3)).toStrictEqual([" VIS  •  Successfully ran target test for 2 projects", "", "   ✓  4 tasks completed  ·  Took N"]);
            expect(run.summary?.stats).toStrictEqual({ cached: 0, failed: 0, skipped: 0, succeeded: 4, total: 4 });
            expect(firstBatch(run.events)).toStrictEqual(["a:build", "b:build"]);
            expect(run.summary?.taskGraph.roots.toSorted()).toStrictEqual(["a:test", "b:test"]);
            expect(run.tasks["a:test"]?.dependencies).toStrictEqual(["a:build"]);
            expect(foldedDependencies(run.tasks["b:test"])).toStrictEqual(["b:build"]);

            expectNativeWithFlags(root, { target: "test" });

            const hit = runNode(root, ["run", "test"]);

            expect(hit.summary?.stats).toStrictEqual({ cached: 4, failed: 0, skipped: 0, succeeded: 0, total: 4 });
            expect(startOrder(hit.events).slice(0, 2)).toStrictEqual(["a:build", "b:build"]);
        });

        it("re-keys the dependent and then the dependency when the dependency writes a file the dependent's inputs cover", () => {
            expect.hasAssertions();

            const root = workspace(PAIR("; echo gen > generated.txt"), TEST_AFTER_BUILD);
            const runs = Array.from({ length: 4 }, () => runNode(root, ["run", "test"]));
            const status = (run: (typeof runs)[number], id: string): string | undefined => run.tasks[id]?.cacheStatus;

            // Run 1: the dependent is keyed after the dependency ran, so its inputs already hold the file the dependency
            // wrote, while the dependency was keyed before the file existed. Neither entry is found again: run 2 keys the
            // dependency over the file. Run 3 hits both.
            expect(runs.map((run) => [status(run, "p:build"), status(run, "p:test")])).toStrictEqual([["MISS", "MISS"], ["MISS", "MISS"], ["HIT", "HIT"], ["HIT", "HIT"]]);
            expect(Object.keys(runs[0]?.tasks["p:build"]?.hashDetails?.nodes ?? {})).not.toContain("packages/p/generated.txt");
            expect(Object.keys(runs[0]?.tasks["p:test"]?.hashDetails?.nodes ?? {})).toContain("packages/p/generated.txt");
            expect(Object.keys(runs[1]?.tasks["p:build"]?.hashDetails?.nodes ?? {})).toContain("packages/p/generated.txt");
            expect(runs[1]?.tasks["p:build"]?.hash).not.toBe(runs[0]?.tasks["p:build"]?.hash);
            expect(runs[2]?.tasks["p:build"]?.hash).toBe(runs[1]?.tasks["p:build"]?.hash);
            expect(runs[2]?.tasks["p:test"]?.hash).toBe(runs[1]?.tasks["p:test"]?.hash);

            // The dependent always folds the key its dependency has in that run.
            for (const run of runs) {
                expect(run.tasks["p:test"]?.hashDetails?.implicitDeps?.["dep:p:build"]).toBe(run.tasks["p:build"]?.hash);
            }

            expect(runLog(root)).toStrictEqual(["build", "test", "build", "test"]);

            // The binary keys the dependent when it starts, after the dependency rewrote its inputs: four runs, four equal answers.
            const pair = twins(workspace(PAIR("; echo gen > generated.txt"), TEST_AFTER_BUILD));

            for (const state of ["MISS, MISS", "MISS, MISS", "HIT, HIT", "HIT, HIT"]) {
                const { native } = expectNativeEqualsNode(pair, ["run", "test"], { exact: true });

                expect(native.stdout.includes("[cache]"), state).toBe(state.startsWith("HIT"));
            }

            expectNativeWithFlags(root, { target: "test" });
        });

        it("answers a warm run whose dependency's outputs the key cannot see, and hands it over when they could change the key", () => {
            expect.hasAssertions();

            const workspaceWithOutputs = (directory: string): string =>
                workspace(
                    { p: { scripts: { build: `mkdir -p ${directory} && echo x > ${directory}/o.txt && ${LOG("build")}`, test: LOG("test") } } },
                    config({ build: { outputs: [`{projectRoot}/${directory}`] }, test: { dependsOn: ["build"] } }),
                );

            // `dist` is a directory the key's walk skips: restoring it cannot change the key of the task that waits for it.
            const skipped = twins(workspaceWithOutputs("dist"));

            expectNativeEqualsNode(skipped, ["run", "test"]);
            expectNativeEqualsNode(skipped, ["run", "test"]);

            // A directory the walk reads can: Node keys `test` after the restore, so a run of hits keyed up front is Node's.
            const read = workspaceWithOutputs("generated");

            for (let run = 0; run < 3; run += 1) {
                runNode(read, ["run", "test"]);
            }

            expectHandedOver(read, ["run", "test"], "a cache hit whose outputs the binary cannot restore as Node does");
        });

        it("never settles when the dependency writes new content each run, and says so from the second run on", () => {
            expect.hasAssertions();

            // The file is absent before the first run, then grows by one line per run: the bytes differ each time.
            const root = workspace(PAIR("; echo line >> generated.txt"), TEST_AFTER_BUILD);
            const runs = Array.from({ length: 3 }, () => runNode(root, ["run", "test"]));

            expect(runs.map((run) => [run.tasks["p:build"]?.cacheStatus, run.tasks["p:build"]?.cacheSkipReason])).toStrictEqual([["MISS", undefined], ["MISS", "self-modified"], ["MISS", "self-modified"]]);
            expect(runs.map((run) => run.tasks["p:test"]?.cacheStatus)).toStrictEqual(["MISS", "MISS", "MISS"]);
            expect(runs.map((run) => run.stdout.includes("caching skipped — task modified its own input"))).toStrictEqual([false, true, true]);
            expect(new Set(runs.map((run) => run.tasks["p:test"]?.hash)).size).toBe(3);
            expect(runLog(root)).toHaveLength(6);

            // The same three runs through the binary: the notice, the keys and the entries are Node's.
            const pair = twins(workspace(PAIR("; echo line >> generated.txt"), TEST_AFTER_BUILD));

            for (let run = 0; run < 3; run += 1) {
                expectNativeEqualsNode(pair, ["run", "test"], { exact: true });
            }
        });
    });

    describe("a dependency of another target", () => {
        const GEN_BEFORE_BUILD = config({ build: { dependsOn: ["gen"] } });

        it("runs gen in front of build in each project, and counts only projects with the run target in the header", () => {
            expect.hasAssertions();

            const scripts = (id: string) => { return { build: LOG(`${id}-build`), gen: LOG(`${id}-gen`) }; };
            const root = workspace({ a: { scripts: scripts("a") }, b: { scripts: scripts("b") } }, GEN_BEFORE_BUILD);

            expectNativeWithFlags(root);

            const run = runNode(root);

            expect(run.header).toBe(" VIS  •  Running target build for 2 projects");
            expect(run.footer.slice(0, 3)).toStrictEqual([" VIS  •  Successfully ran target build for 2 projects", "", "   ✓  4 tasks completed  ·  Took N"]);
            expect(firstBatch(run.events)).toStrictEqual(["a:gen", "b:gen"]);
            expect(run.summary?.taskGraph.dependencies).toStrictEqual({ "a:build": ["a:gen"], "a:gen": [], "b:build": ["b:gen"], "b:gen": [] });
            expect(run.summary?.stats).toStrictEqual({ cached: 0, failed: 0, skipped: 0, succeeded: 4, total: 4 });
            expect(foldedDependencies(run.tasks["a:build"])).toStrictEqual(["a:gen"]);

            expectNativeWithFlags(root);
        });

        it("names a project that only has the dependency's target in no header count, and skips a project without the target", () => {
            expect.hasAssertions();

            // lib has only `gen`, so `build` of app waits for lib:gen and the header counts one project.
            const root = workspace({ app: { deps: ["lib"], scripts: { build: LOG("app-build") } }, lib: { scripts: { gen: LOG("lib-gen") } } }, config({ build: { dependsOn: ["^gen"] } }));

            expectNativeWithFlags(root);

            const run = runNode(root);

            expect(run.header).toBe(" VIS  •  Running target build for project app");
            expect(run.footer.slice(0, 3)).toStrictEqual([" VIS  •  Successfully ran target build for project app", "", "   ✓  2 tasks completed  ·  Took N"]);
            expect(run.events.map((event) => `${event.kind} ${event.id}`)).toStrictEqual(["start lib:gen", "done lib:gen", "start app:build", "done app:build"]);

            // `^build` through a project that has no build: `top` depends on `mid` (no build), which depends on `leaf`.
            // The project without the target is skipped, not walked through, so `top` and `leaf` have no edge.
            const throughRoot = workspace({ leaf: project("leaf"), mid: { deps: ["leaf"], scripts: { other: "true" } }, top: project("top", ["mid"]) }, BUILD_AFTER_DEPENDENCIES);

            expectNativeWithFlags(throughRoot);

            const through = runNode(throughRoot);

            expect(through.header).toBe(" VIS  •  Running target build for 2 projects");
            expect(through.summary?.taskGraph.dependencies).toStrictEqual({ "leaf:build": [], "top:build": [] });
            expect(Object.keys(through.tasks).toSorted()).toStrictEqual(["leaf:build", "top:build"]);
            expect(through.tasks["top:build"]?.dependencies).not.toContain("leaf:build");
        });

        it("keys a task by its own project and target, not by the target the run named", () => {
            expect.hasAssertions();

            // Same script text in the same project under two targets, and in two projects under one target.
            const projects = { p: { scripts: { build: "echo same", gen: "echo same" } }, q: { scripts: { build: "echo same", gen: "echo same" } } };
            const asDependency = runNode(workspace(projects, GEN_BEFORE_BUILD));
            const asTarget = runNode(workspace(projects, GEN_BEFORE_BUILD), ["run", "gen"]);

            // Question 6: the command part of the key differs per project and per target, and a gen task has the same
            // key whether it is run for itself or as a dependency of build.
            expect(asDependency.tasks["p:gen"]?.hashDetails?.command).not.toBe(asDependency.tasks["p:build"]?.hashDetails?.command);
            expect(asDependency.tasks["p:gen"]?.hashDetails?.command).not.toBe(asDependency.tasks["q:gen"]?.hashDetails?.command);
            expect(asDependency.tasks["p:gen"]?.hashDetails?.command).toBe(asTarget.tasks["p:gen"]?.hashDetails?.command);
            expect(asDependency.tasks["p:gen"]?.hash).toBe(asTarget.tasks["p:gen"]?.hash);
            expect(asDependency.tasks["q:gen"]?.hash).toBe(asTarget.tasks["q:gen"]?.hash);
            // The dependent's key folds the dependency's: it is not the key it has without the edge.
            expect(foldedDependencies(asDependency.tasks["p:build"])).toStrictEqual(["p:gen"]);

            // The binary gives the same keys, and as a run of its own target a gen task reads the entry a dependency run stored.
            const pair = twins(workspace(projects, GEN_BEFORE_BUILD));

            expectNativeEqualsNode(pair, ["run", "build"]);
            expectNativeEqualsNode(pair, ["run", "gen"]);
        });
    });

    describe("{ target, projects } selectors", () => {
        const scripts = (id: string, ...targets: string[]): Project => {
            return { scripts: Object.fromEntries(targets.map((target) => [target, LOG(`${id}-${target}`)])) };
        };

        it("waits for the target of the project a selector names, and of every project a glob matches", () => {
            expect.hasAssertions();

            const projects = { app: scripts("app", "build"), "lib-a": scripts("lib-a", "build", "gen"), "lib-b": scripts("lib-b", "build", "gen"), tool: scripts("tool", "build", "gen") };

            for (const selectors of [["tool"], ["lib-*"], ["tool", "lib-?"]]) {
                const root = workspace(projects, config({ build: { dependsOn: [{ projects: selectors, target: "gen" }] } }));
                const { node } = expectNativeEqualsNode(twins(root), ["run", "build"]);

                expect(node.status).toBe(0);
                expect(node.stderr).toBe("");

                expectNativeWithFlags(root);
            }
        });

        it("keeps a selector beside ^build, and drops the declaring task from its own matches", () => {
            expect.hasAssertions();

            const root = workspace({ a: scripts("a", "build", "gen"), b: { deps: ["a"], ...scripts("b", "build") }, c: scripts("c", "build", "gen") }, config({ build: { dependsOn: ["^build", { projects: ["a", "c"], target: "gen" }] } }));
            const pair = twins(root);
            const { node } = expectNativeEqualsNode(pair, ["run", "build"]);

            expect(node.summary?.taskGraph.dependencies["a:build"]).toStrictEqual(["a:gen", "c:gen"]);

            expectNativeEqualsNode(pair, ["run", "build"]);
            expectNativeWithFlags(root);

            // A project that names itself has no edge to itself and no warning.
            expectNativeWithFlags(workspace({ p: scripts("p", "build") }, config({ build: { dependsOn: [{ projects: ["p"], target: "build" }] } })));
        });

        it("counts overlapping selectors twice, keeps a selector on projects without the target silent, and lets an unmatched one on an unreached target be", () => {
            expect.hasAssertions();

            const projects = { app: scripts("app", "build"), "lib-a": scripts("lib-a", "build", "gen"), tool: scripts("tool", "build", "gen") };
            const overlapping = workspace(projects, config({ build: { dependsOn: [{ projects: ["tool", "*"], target: "gen" }] } }));
            const { node } = expectNativeEqualsNode(twins(overlapping), ["run", "build"]);

            expect(node.summary?.taskGraph.dependencies["app:build"]).toStrictEqual(["tool:gen", "lib-a:gen", "tool:gen"]);
            expectNativeWithFlags(overlapping);

            // `*` also names `app`, which has no `gen`: no edge and no warning.
            expect(node.stderr).toBe("");

            expectNativeWithFlags(workspace(projects, config({ build: { dependsOn: ["^build"] }, lint: { dependsOn: [{ projects: ["nope"], target: "build" }] } })));
        });

        it("skips the dependents of a failed task a selector reached, in Node's order", () => {
            expect.hasAssertions();

            const root = workspace({ app: scripts("app", "build"), tool: { scripts: { build: LOG("tool-build"), gen: `${LOG("tool-gen")}; echo broken; exit 2` } } }, config({ build: { dependsOn: [{ projects: ["tool"], target: "gen" }] } }));
            const { node } = expectNativeEqualsNode(twins(root), ["run", "build", "--parallel=1"], { exact: true });

            expect(node.status).toBe(1);
            expect(node.events.filter((event) => event.kind === "skip").map((event) => event.id)).toStrictEqual(["app:build", "tool:build"]);
        });

        it("hands over a cycle of selectors, which Node stops on with a deadlock", () => {
            expect.hasAssertions();

            const root = workspace({ a: project("a"), b: project("b") }, config({ build: { dependsOn: [{ projects: ["*"], target: "build" }] } }));

            expectHandedOver(root, ["run", "build"], TASK_GRAPH_REASON);
        });
    });

    describe("what a graph of several targets must not take from the config", () => {
        const WRITES = (id: string, directory: string): string => `mkdir -p ${directory} && echo ${id} > ${directory}/o.txt && ${LOG(id)}`;

        it("hands over a dependsOn that forwards the parameters of the task that declares it", () => {
            expect.hasAssertions();

            const root = workspace({ p: { scripts: { build: LOG("build"), test: LOG("test") } } }, config({ test: { dependsOn: [{ params: "forward", target: "build" }] } }));

            expectHandedOverWithFlags(root, CONFIG_REASON, "test");
        });

        it("keys and stores a bare output of the run target as Node does, or hands the run over", () => {
            expect.hasAssertions();

            const root = workspace({ p: { scripts: { build: WRITES("build", "dist"), gen: LOG("gen") } } }, config({ build: { dependsOn: ["gen"], outputs: ["dist"] } }));
            const pair = twins(root);
            const node = runNode(pair.node);

            takeDeclines();

            const native = runNative(pair.native, ["run", "build"]);

            // Either the binary answered and wrote what Node wrote, or it handed the run over untouched.
            const answered = !native.stdout.startsWith(marker);

            expect(answered || native.status === 99).toBe(true);
            expect(answered ? normalisedSummary(pair.native) : undefined).toStrictEqual(answered ? normalisedSummary(pair.node) : undefined);
            expect(answered ? cacheEntries(pair.native) : []).toStrictEqual(answered ? cacheEntries(pair.node) : []);

            expect(node.status).toBe(0);
        });

        it("hands over a target whose name a selector reads as a project and a target", () => {
            expect.hasAssertions();

            const root = workspace({ p: { scripts: { build: LOG("build"), "test-e2e:ci": LOG("ci") } } }, config({ "test-e2e:ci": { dependsOn: ["build"] } }));

            expectHandedOver(root, ["run", "test-e2e:ci"], TASK_GRAPH_REASON);
        });

        it("hands over a cycle that runs through another target", () => {
            expect.hasAssertions();

            const root = workspace({ p: { scripts: { build: LOG("build"), gen: LOG("gen") } } }, config({ build: { dependsOn: ["gen"] }, gen: { dependsOn: ["build"] } }));

            expectHandedOver(root, ["run", "build"], TASK_GRAPH_REASON);
        });

        it("answers a project selector on a target the run does not reach as Node does", () => {
            expect.hasAssertions();

            const root = workspace({ a: project("a"), b: project("b") }, config({ build: { dependsOn: ["^build"] }, lint: { dependsOn: [{ projects: ["a"], target: "build" }] } }));

            expectNativeWithFlags(root);
        });

        it("hands a run of hits over when two tasks of a project have no edge and one restores into files the other's key reads", () => {
            expect.hasAssertions();

            const scripts = { build: LOG("lib-build"), gen: WRITES("lib-gen", "generated") };
            const root = workspace({ app: { deps: ["lib"], scripts: { build: LOG("app-build") } }, lib: { scripts } }, config({ build: { dependsOn: ["^gen"] }, gen: { outputs: ["{projectRoot}/generated"] } }));

            for (let run = 0; run < 3; run += 1) {
                runNode(root);
            }

            expectHandedOver(root, ["run", "build"], "a cache hit whose outputs the binary cannot restore as Node does");
        });

        it("restores the outputs of a dependency in a skipped directory before the dependent's line, as Node does", () => {
            expect.hasAssertions();

            const root = workspace({ p: { scripts: { build: WRITES("build", "dist"), test: LOG("test") } } }, config({ build: { outputs: ["{projectRoot}/dist"] }, test: { dependsOn: ["build"] } }));
            const pair = twins(root);

            expectNativeEqualsNode(pair, ["run", "test"]);
            expectNativeEqualsNode(pair, ["run", "test"]);

            for (const side of [pair.node, pair.native]) {
                rmSync(join(side, "packages", "p", "dist"), { force: true, recursive: true });
            }

            expectNativeEqualsNode(pair, ["run", "test"]);

            expect(tree(pair.native, "packages")).toStrictEqual(tree(pair.node, "packages"));
            expect(readFileSync(join(pair.native, "packages", "p", "dist", "o.txt"), "utf8")).toBe("build\n");
        });
    });

    describe("the warnings Node prints for a graph, and the shapes that stay Node's", () => {
        it("warns for each selector that matches no project, once for each task that declares it, and creates no edge", () => {
            expect.hasAssertions();

            const root = workspace({ a: project("a"), b: project("b") }, config({ build: { dependsOn: [{ projects: ["nope", "ghost-*"], target: "build" }] } }));

            expectHandedOverWithFlags(root, TASK_GRAPH_REASON);

            const run = runNode(root);
            const warning = (selector: string): string => `dependsOn.projects entry "${selector}" matched no project — that dependency edge was not created.`;

            expect(run.status).toBe(0);
            // The resolver warns each time a task resolves the entry: two projects have `build`, so each warning is printed twice.
            expect(run.stderr.split("\n").filter(Boolean)).toStrictEqual([warning("nope"), warning("ghost-*"), warning("nope"), warning("ghost-*")]);
            expect(Object.values(run.summary?.taskGraph.dependencies ?? {}).flat()).toStrictEqual([]);

            expectHandedOverWithFlags(root, TASK_GRAPH_REASON);
        });

        it("warns about nothing for a dependency target no project has", () => {
            expect.hasAssertions();

            for (const dependsOn of [["nope"], ["^nope"]]) {
                const root = workspace({ a: project("a"), b: project("b", ["a"]) }, config({ build: { dependsOn } }));

                expectNativeWithFlags(root);

                const run = runNode(root);

                expect(run.status).toBe(0);
                expect(run.stderr).toBe("");
                expect(Object.values(run.summary?.taskGraph.dependencies ?? {}).flat()).toStrictEqual([]);

                expectNativeWithFlags(root);
            }
        });

        it("breaks a devDependencies cycle with a warning and starts the project that others depend on first", () => {
            expect.hasAssertions();

            const root = workspace({ a: project("a", [], {}, ["b"]), b: project("b", [], {}, ["a"]) }, BUILD_AFTER_DEPENDENCIES);

            expectHandedOverWithFlags(root, MISS_DEPENDENCIES_REASON);

            const run = runNode(root);

            expect(run.status).toBe(0);
            expect(run.stderr).toBe("Ignoring dev-only dependency cycle (build order is ambiguous): a:build → b:build → a:build\n");
            expect(run.events.map((event) => `${event.kind} ${event.id}`)).toStrictEqual(["start b:build", "done b:build", "start a:build", "done a:build"]);

            // A devDependencies edge that is not part of a cycle is an ordinary edge.
            const chain = runNode(workspace({ a: project("a", [], {}, ["b"]), b: project("b") }, BUILD_AFTER_DEPENDENCIES));

            expect(chain.stderr).toBe("");
            expect(chain.summary?.taskGraph.dependencies).toStrictEqual({ "a:build": ["b:build"], "b:build": [] });

            expectHandedOverWithFlags(root, MISS_DEPENDENCIES_REASON);
        });

        it("stops a dependencies cycle with a deadlock error, no summary, and lists every task as skipped", () => {
            expect.hasAssertions();

            const root = workspace({ a: project("a", ["b"]), b: project("b", ["a"]) }, BUILD_AFTER_DEPENDENCIES);

            expectHandedOverWithFlags(root, MISS_DEPENDENCIES_REASON);

            const run = runNode(root);

            expect(run.status).toBe(1);
            // The first lines only: the rest of the error is a stack trace with paths.
            expect(run.stderr.split("\n").slice(0, 5)).toStrictEqual([
                "Error: Deadlock detected: tasks remain but none can be scheduled.",
                "Circular dependency found: a:build → b:build → a:build",
                "Stranded tasks (id → unmet deps):",
                "  - a:build → b:build",
                "  - b:build → a:build",
            ]);
            expect(run.events).toStrictEqual([]);
            expect(run.footer).toStrictEqual([" VIS  •  Ran target build for 2 projects", "", "   2 tasks skipped (dependency failed or --bail)", "      -  a:build", "      -  b:build", "       Took N", ""]);
            expect(existsSync(join(root, ".vis", "last-summary.json"))).toBe(false);
            expect(runLog(root)).toStrictEqual([]);

            // Nothing was stored, so this is still the fresh state.
            expectHandedOverWithFlags(root, MISS_DEPENDENCIES_REASON);
        });

        it("runs a project-edge cycle with no dependsOn and no warning", () => {
            expect.hasAssertions();

            const root = workspace({ a: project("a", ["b"]), b: project("b", ["a"]) });

            expectHandedOverWithFlags(root, MISS_DEPENDENCIES_REASON);

            const run = runNode(root);

            expect(run.status).toBe(0);
            expect(run.stderr).toBe("");
            expect(startOrder(run.events)).toStrictEqual(["a:build", "b:build"]);

            expectHandedOver(root, ["run", "build", "--parallel=1"], MISS_DEPENDENCIES_REASON);
            expectHandsHitsOver(root);
        });
    });

    describe("the scheduler settings beside dependsOn", () => {
        const THREE = { a: project("a"), b: project("b"), c: project("c") };

        /** A `vis.config.ts` with `build: setting` (and `dependsOn`), and the `taskRunner` options when given. */
        const withSetting = (setting: Record<string, unknown>, dependsOn: string[] | undefined, taskRunner?: Record<string, unknown>): Record<string, string> => {
            const task = { ...(dependsOn === undefined ? {} : { dependsOn }), ...setting };

            return { "vis.config.ts": `export default { ${taskRunner === undefined ? "" : `taskRunner: ${JSON.stringify(taskRunner)}, `}tasks: ${JSON.stringify({ build: task })} };\n` };
        };

        /**
         * What Node admits in the first batch under each of these (the `>` lines before the first end line: what the
         * scheduler decided, not how fast the processes started). A priority (every task here has the same one) and an
         * undeclared group (documented as uncapped) leave all three tasks in it. A weight of 2 with three slots, a cap of 1
         * on the target and a declared group cap of 1 each allow one, and the requested tasks are held to them the way
         * dependency tasks are.
         */
        it.each([
            ["a priority", { priority: "high" }, undefined, ["a:build", "b:build", "c:build"]],
            ["an undeclared concurrency group", { concurrencyGroup: "db" }, undefined, ["a:build", "b:build", "c:build"]],
            ["a weight", { concurrencyWeight: 2 }, undefined, ["a:build"]],
            ["a cap on a target", { maxConcurrent: 1 }, undefined, ["a:build"]],
            ["a declared concurrency group with a cap of 1", { concurrencyGroup: "db" }, { concurrencyGroups: { db: 1 } }, ["a:build"]],
        ])("hands %s over to Node, with and without dependsOn", (_name, setting, taskRunner, admitted) => {
            expect.hasAssertions();

            for (const dependsOn of [["^build"], undefined]) {
                const root = workspace(THREE, withSetting(setting, dependsOn, taskRunner));

                expectHandedOverWithFlags(root, CONFIG_REASON);

                const run = runNode(root);

                expect(run.status).toBe(0);
                expect(run.stderr).toBe("");
                expect(firstBatch(run.events)).toStrictEqual(admitted);

                expectHandedOverWithFlags(root, CONFIG_REASON);
            }
        });

        /**
         * The same settings written on a `project.json` target instead of in the config. The binary does not read a
         * `project.json`, so it hands the run over; Node holds the requested tasks to the setting of one project's target
         * for that target in every project (the smallest `maxConcurrent` applies to the target name).
         */
        it.each([
            ["a cap on a target", { maxConcurrent: 1 }],
            ["a weight", { concurrencyWeight: 2 }],
            ["a concurrency group", { concurrencyGroup: "db" }],
        ])("hands %s of a project.json target over to Node", (_name, setting) => {
            expect.hasAssertions();

            const root = workspace(THREE, { "packages/a/project.json": JSON.stringify({ name: "a", targets: { build: setting } }) });

            expectHandedOverWithFlags(root, "a `run` the binary cannot answer from the cache");
        });

        it("holds every project's target to a cap that one project's project.json target sets", () => {
            expect.hasAssertions();

            const root = workspace(THREE, { "packages/a/project.json": JSON.stringify({ name: "a", targets: { build: { maxConcurrent: 1 } } }) });
            const run = runNode(root);

            expect(run.status).toBe(0);
            expect(firstBatch(run.events)).toStrictEqual(["a:build"]);
        });

        it("hands `parallelism: false` over to Node, which then runs one task at a time", () => {
            expect.hasAssertions();

            const root = workspace(THREE, config({ build: { dependsOn: ["^build"], parallelism: false } }));

            expectHandedOverWithFlags(root, CONFIG_REASON);

            const run = runNode(root);

            // One task at a time: each start line is followed by its own end line.
            expect(run.events.map((event) => `${event.kind} ${event.id}`)).toStrictEqual(["a", "b", "c"].flatMap((name) => [`start ${name}:build`, `done ${name}:build`]));

            expectHandedOverWithFlags(root, CONFIG_REASON);
        });
    });

    describe("declared outputs beside dependsOn", () => {
        const WRITES_DIST = (id: string, from = ""): string => `mkdir -p dist && ${from}echo ${id} >> dist/out.js && ${LOG(id)}`;
        const OUTPUTS = config({ build: { dependsOn: ["^build"], outputs: ["{projectRoot}/dist"] } });
        // `b` reads the file `a` wrote, so a restore of `a` must precede it.
        const PROJECTS = { a: { scripts: { build: WRITES_DIST("a") } }, b: { deps: ["a"], scripts: { build: WRITES_DIST("b", "cat ../a/dist/out.js > dist/out.js && ") } } };

        it("stores outputs of a chain, restores them on a hit, and answers each state as Node does", () => {
            expect.hasAssertions();

            const root = workspace(PROJECTS, OUTPUTS);

            expectNativeWithFlags(root);

            const runs = [runNode(root), runNode(root), runNode(root)];

            expect(runs.map((run) => run.summary?.tasks.map((task) => task.cacheStatus))).toStrictEqual([["MISS", "MISS"], ["HIT", "HIT"], ["HIT", "HIT"]]);
            expect(runs[1]?.tasks["a:build"]?.outputs).toStrictEqual(["packages/a/dist"]);
            expect(runs[1]?.tasks["b:build"]?.hash).toBe(runs[0]?.tasks["b:build"]?.hash);
            expect(runLog(root)).toStrictEqual(["a", "b"]);
            // The outputs are in the dependent's key only through the dependency's key: `dist` is not an input.
            expect(foldedDependencies(runs[0]?.tasks["b:build"])).toStrictEqual(["a:build"]);

            // A flag over hits that hold outputs is Node's: it restores them beside the tasks that run.
            expectNativeWithFlags(root, { flags: [[], ["--no-cache"]] });
            expectHandedOver(root, ["run", "build", "--parallel=2"], "a cache hit that restores outputs in a run that is not only hits, or that takes a flag");

            // A hit restores the files of both tasks.
            rmSync(join(root, "packages", "a", "dist"), { force: true, recursive: true });
            rmSync(join(root, "packages", "b", "dist"), { force: true, recursive: true });

            const pair = twins(root);

            expectNativeEqualsNode(pair, ["run", "build"], { fixedStarts: true });

            expect(tree(pair.native, "packages")).toStrictEqual(tree(pair.node, "packages"));

            const restored = runNode(root);

            expect(restored.summary?.tasks.map((task) => task.cacheStatus)).toStrictEqual(["HIT", "HIT"]);
            expect(readFileSync(join(root, "packages", "a", "dist", "out.js"), "utf8")).toBe("a\n");
            expect(readFileSync(join(root, "packages", "b", "dist", "out.js"), "utf8")).toBe("a\nb\n");
            expect(runLog(root)).toStrictEqual(["a", "b"]);
        });

        // A glob lists different files on different Nodes: the binary follows the releases it was compared on (24.22 and later 24.x,
        // 26.12 and later 26.x) and hands a run that would store a glob's files to Node on any other.
        it("answers a glob output beside dependsOn as Node does on a Node it follows, and hands the run over on any other", () => {
            expect.hasAssertions();

            const followed = /^v(?:24\.(?:2[2-9]|[3-9]\d)|26\.(?:1[2-9]|[2-9]\d))\./.test(process.version);
            const root = workspace(PROJECTS, config({ build: { dependsOn: ["^build"], outputs: ["{projectRoot}/dist/**"] } }));

            if (followed) {
                const pair = twins(root);

                expectNativeEqualsNode(pair, ["run", "build"]);
                expectNativeEqualsNode(pair, ["run", "build"]);
            } else {
                expectHandedOver(root, ["run", "build"], "a glob among the declared task outputs on a Node the binary does not follow");
            }
        });

        it("answers project edges with plain outputs as Node does: it stores them, restores them on a hit, and starts b before a", () => {
            expect.hasAssertions();

            // Outputs without dependsOn read as plain `outputs`, which the binary answers (see the outputs suite); the edge between the
            // projects only orders the start. A literal directory, so that the answer does not depend on the Node's `fs.glob`.
            const root = workspace({ a: { scripts: { build: WRITES_DIST("a") } }, b: { deps: ["a"], scripts: { build: WRITES_DIST("b") } } }, config({ build: { outputs: ["{projectRoot}/dist"] } }));
            const pair = twins(root);
            const miss = expectNativeEqualsNode(pair, ["run", "build"], { fixedStarts: true });

            expect(miss.node.status).toBe(0);
            // Node starts the project that depends on another first: b before a.
            expect(startOrder(miss.node.events)).toStrictEqual(["b:build", "a:build"]);

            expectNativeEqualsNode(pair, ["run", "build"], { fixedStarts: true });
            // A flag over hits that hold outputs is Node's: it restores them beside the tasks that run.
            expectHandedOver(pair.native, ["run", "build", "--parallel=1"], "a cache hit that restores outputs in a run that is not only hits, or that takes a flag");
            expectNativeEqualsNode(pair, ["run", "build", "--no-cache"], { fixedStarts: true });

            // A hit restores the files of both tasks.
            for (const side of [pair.node, pair.native]) {
                rmSync(join(side, "packages", "a", "dist"), { force: true, recursive: true });
                rmSync(join(side, "packages", "b", "dist"), { force: true, recursive: true });
            }

            expectNativeEqualsNode(pair, ["run", "build"], { fixedStarts: true });

            expect(tree(pair.native, "packages")).toStrictEqual(tree(pair.node, "packages"));
            expect(readFileSync(join(pair.native, "packages", "b", "dist", "out.js"), "utf8")).toBe(readFileSync(join(pair.node, "packages", "b", "dist", "out.js"), "utf8"));
        });
    });
});
