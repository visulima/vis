import { spawnSync } from "node:child_process";
import {
    chmodSync,
    closeSync,
    existsSync,
    lstatSync,
    mkdirSync,
    mkdtempSync,
    openSync,
    readdirSync,
    readFileSync,
    readlinkSync,
    realpathSync,
    rmSync,
    statSync,
    symlinkSync,
    utimesSync,
    writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve as resolvePath } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliDecompressSync } from "node:zlib";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

// The addon loader is not an export of the package (the probes are not part of its API), so the suite reaches it by path.
// eslint-disable-next-line import/no-relative-packages
import { nativeRunGlobNodeProven, nativeRunOutputsForm } from "../../../task-runner/index.js";
import { resolveNativeBinary } from "../../bin/resolve-binary.mjs";

/**
 * `vis run &lt;target>` for a task that declares `outputs`. This suite records what the Node CLI does with outputs
 * (which paths it stores, what a hit restores and prints, how outputs meet the key and the self-modified check) and
 * holds the native binary to it. A run in which every task hits the cache, under a config that reads as plain
 * `outputs` (and `description`), is answered natively, and its case asserts that the binary's stdout, stderr, exit
 * code, summary and tree (contents, modes, mtimes, leftover swap paths) equal Node's from the same starting state.
 * So is a run whose tasks miss, for the output forms the binary resolves as Node does (`nativeRunOutputsForm`, and for a
 * glob a Node whose `fs.glob` it follows): the entry it stores has the same files, the same manifest and an archive with
 * the same content (the mtimes in its headers are the times the task wrote the files), and Node restores it. Every
 * other shape is handed over, and its case asserts that: the fallback stub prints a marker and the workspace is left
 * exactly as it was, so the suite cannot pass by comparing Node with Node.
 *
 * Some answers depend on the Node version that runs the CLI (`fs.glob` and symbolic links): those cases name the
 * versions they were seen on and accept either known answer on a version in between.
 */

const packageRoot = resolvePath(dirname(fileURLToPath(import.meta.url)), "..", "..");
const binary = resolveNativeBinary(packageRoot);
const nodeEntry = join(packageRoot, "dist", "bin.js");
const marker = "NATIVE-DELEGATED";
const { version } = JSON.parse(readFileSync(join(packageRoot, "package.json"), "utf8")) as { version: string };

const [nodeMajor = 0, nodeMinor = 0] = process.versions.node.split(".").map(Number);

/**
 * Whether `fs.glob` on this Node walks past a symbolic link inside a `**` walk without failing. On 22.14.0 and 23.11.1
 * it throws there (`Cannot read properties of null`), the store fails and no entry is written.
 */
const globSurvivesLinks = (nodeMajor === 22 && nodeMinor >= 23) || nodeMajor >= 24;

/**
 * Whether `dist/**\/*` lists the files under a symbolic link to a directory inside `dist`: yes on 22.23.x, 24.16.0
 * and 24.19.0, no on 24.22.1 and 26.12.0; `undefined` on a version that was not checked.
 */
const globFollowsLinkedDirectory = ((): boolean | undefined => {
    if (nodeMajor < 24 || (nodeMajor === 24 && nodeMinor <= 19)) {
        return true;
    }

    return nodeMajor === 24 && nodeMinor < 22 ? undefined : false;
})();

const write = (root: string, file: string, content: string): void => {
    mkdirSync(dirname(join(root, file)), { recursive: true });
    writeFileSync(join(root, file), content);
};

/** Each task appends a line here, outside the files its key covers: the number of lines is the number of runs. */
const RUN_LOG = 'echo ran >> "$INIT_CWD/runs.log"';

/** A `vis.config.ts` whose `tasks.build` is `task`. */
const configOf = (task: Record<string, unknown>): string => `export default { tasks: { build: ${JSON.stringify(task)} } };\n`;

/**
 * A pnpm workspace with a fresh install marker and one package per entry of `projects`, each with a `build` script,
 * and `files` written last.
 */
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

const home = mkdtempSync(join(tmpdir(), "vis-run-outputs-home-"));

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
    hash: string;
    hashDetails?: { nodes?: Record<string, string> };
    outputs: unknown[];
    taskId: string;
}

const readSummaryText = (root: string): string => readFileSync(join(root, ".vis", "last-summary.json"), "utf8");

/**
 * The summary with its times masked, for comparing two runs. With `byTask` the tasks are put in id order: Node lists
 * tasks in the order they finish, and the cache reads of tasks that hit side by side finish in no fixed order.
 */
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

const cacheDirectory = (root: string): string => join(root, "node_modules", ".cache", "vis");

/** The committed entries of the cache, by name, with their file names and their manifest when they hold one. */
const entries = (root: string): { files: string[]; manifest?: string[]; name: string }[] => {
    const directory = cacheDirectory(root);

    if (!existsSync(directory)) {
        return [];
    }

    return readdirSync(directory)
        .filter((name) => /^[\da-f]{32}$/.test(name))
        .toSorted()
        .map((name) => {
            const manifest = join(directory, name, "outputs-manifest.json");

            return {
                files: readdirSync(join(directory, name)).toSorted(),
                name,
                ...(existsSync(manifest) ? { manifest: JSON.parse(readFileSync(manifest, "utf8")) as string[] } : {}),
            };
        });
};

/** The one entry of the cache. */
const onlyEntry = (root: string): string => {
    const all = entries(root);

    expect(all).toHaveLength(1);

    return join(cacheDirectory(root), all[0]!.name);
};

/**
 * Every path under `directory` (symbolic links not followed): a file with its mode and content, a link with its
 * target, an empty directory with a trailing `/`.
 */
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
            out.push(`${relative} ${info.mode.toString(8).slice(-3)} ${readFileSync(absolute, "utf8").trim()}`);
        }
    };

    if (existsSync(join(root, directory)) || isLink(join(root, directory))) {
        walk(directory);
    }

    return out;
};

const isLink = (path: string): boolean => {
    try {
        return lstatSync(path).isSymbolicLink();
    } catch {
        return false;
    }
};

/** The swap and staging paths a restore or a store leaves behind when it does not clean up. */
const leftovers = (root: string): string[] => {
    const found: string[] = [];
    const walk = (directory: string): void => {
        for (const item of readdirSync(directory, { withFileTypes: true })) {
            if (/\.(?:restoring|old|failed)-|^\.restore-|^\.outputs-stage-|^\.tmp-/.test(item.name)) {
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

const runnable = Boolean(binary) && process.platform !== "win32" && existsSync(nodeEntry);

/**
 * Whether the binary can rule out npm's `script-shell` setting on this machine. Where it cannot, it hands every run
 * to Node for that reason first, so the cases below still see a hand-over but not the reason they name.
 */
const readsNpmConfig = ((): boolean => {
    if (!runnable) {
        return false;
    }

    const root = generate(mkdtempSync(join(tmpdir(), "vis-run-outputs-probe-")), { p1: "true" });
    const log = join(root, "declines.log");

    spawnSync(binary as string, ["run", "build"], {
        cwd: root,
        env: { ...baseEnvironment(), VIS_DECLINE_LOG: log, VIS_FALLBACK_ENTRY: join(root, "none.mjs"), VIS_HANDOFF: "launcher", VIS_NODE_VERSION: process.version, VIS_VERSION: version },
    });

    const declined = existsSync(log) && readFileSync(log, "utf8").includes("an npm script-shell setting the binary cannot rule out");

    rmSync(root, { force: true, recursive: true });

    return !declined;
})();

/** The reason the binary gives for a static `vis.config` with a `tasks` entry it does not read. */
const CONFIG_REASON = "a vis.config with a setting that can change a cached run";

/** The reason it gives for an output it cannot resolve as Node does (or that reaches into another project). */
const FORM_REASON = "a declared task output the binary cannot resolve as Node does";

/** The reason it gives for a glob output on a Node whose `fs.glob` it does not follow. */
const GLOB_NODE_REASON = "a glob among the declared task outputs on a Node the binary does not follow";

/** The reason it gives for a hit that restores outputs in a run that is not only hits, or takes a flag. */
const BESIDE_MISS_REASON = "a cache hit that restores outputs in a run that is not only hits, or that takes a flag";

/** The reason it gives for a hit it cannot restore as Node does. */
const RESTORE_REASON = "a cache hit whose outputs the binary cannot restore as Node does";

/**
 * Whether the binary reads the `vis.config.ts` of `root` (written by `configOf`): `tasks.build` has keys among
 * `outputs`, `description` and `dependsOn` only, and `outputs` are plain strings with no negative.
 */
const configIsRead = (root: string): boolean => {
    if (!existsSync(join(root, "vis.config.ts"))) {
        return false;
    }

    const found = /\{ tasks: \{ build: (.*) \} \};/s.exec(readFileSync(join(root, "vis.config.ts"), "utf8"));
    const task = JSON.parse(found?.[1] ?? "null") as { outputs?: unknown[] } | null;

    return (
        task !== null
        && Object.keys(task).every((key) => key === "outputs" || key === "description" || key === "dependsOn")
        && (task.outputs ?? []).every((output) => typeof output === "string" && output !== "" && !output.startsWith("!"))
    );
};

/** The outputs of `tasks.build` in the `vis.config.ts` written by `configOf`, `{projectRoot}` and `{projectName}` expanded for `project`. */
const outputsOf = (root: string, project = "p1"): string[] => {
    const found = /\{ tasks: \{ build: (.*) \} \};/s.exec(readFileSync(join(root, "vis.config.ts"), "utf8"));
    const task = JSON.parse(found?.[1] ?? "null") as { outputs?: string[] } | null;

    return (task?.outputs ?? []).map((output) => output.replaceAll("{projectRoot}", `packages/${project}`).replaceAll("{projectName}", project));
};

/** The names before the first one with a glob character, as `static_prefix` of the resolver reads them. */
const staticPrefix = (text: string): string => {
    const parts: string[] = [];

    for (const part of text.split("/")) {
        if (part === "" || part === ".") {
            continue;
        }

        if (/[*?[\]{}]/.test(part)) {
            break;
        }

        parts.push(part);
    }

    return parts.join("/");
};

/**
 * What the binary does with a run of `root` that misses: `undefined` when it runs the tasks and stores their outputs
 * itself, else the reason it hands the run over for. This mirrors `settle_outputs` and the Node check of `miss.rs`.
 */
const missVerdict = (root: string): string | undefined => {
    if (!configIsRead(root)) {
        return CONFIG_REASON;
    }

    const projects = readdirSync(join(root, "packages")).toSorted();
    let hasGlob = false;

    for (const project of projects) {
        const outputs = outputsOf(root, project);
        const form = nativeRunOutputsForm(outputs);

        if (!form.supported) {
            return FORM_REASON;
        }

        hasGlob ||= form.hasGlob;

        for (const output of outputs) {
            const prefix = staticPrefix(output);

            // Never from the workspace root (it reaches the cache and `.vis`), and in a run of several tasks never outside the project.
            if (prefix === "" || prefix === ".vis" || prefix.startsWith("node_modules") || (projects.length > 1 && !prefix.startsWith(`packages/${project}/`))) {
                return FORM_REASON;
            }
        }
    }

    return hasGlob && !nativeRunGlobNodeProven(process.version) ? GLOB_NODE_REASON : undefined;
};

// In CI the reasons are asserted anyway, so a runner where the binary hands every run over for the npm reason fails.
const inCi = Boolean(process.env["CI"]);

describe.skipIf(!runnable)("vis run with declared outputs: what Node does, and that the binary hands it over", { timeout: 120_000 }, () => {
    const paths = { declineLog: "", scratch: "", stub: "" };
    let counter = 0;
    let captures = 0;

    beforeAll(() => {
        paths.scratch = realpathSync(mkdtempSync(join(tmpdir(), "vis-run-outputs-")));
        paths.stub = join(paths.scratch, "stub.mjs");
        paths.declineLog = join(paths.scratch, "declines.log");

        writeFileSync(paths.stub, `console.log("${marker}");\nprocess.exit(99);\n`);
    });

    afterAll(() => {
        rmSync(paths.scratch, { force: true, recursive: true });
        rmSync(home, { force: true, recursive: true });
    });

    const workspace = (projects: Record<string, string>, files: Record<string, string> = {}): string => {
        counter += 1;

        return generate(join(paths.scratch, `w${String(counter)}`), projects, files);
    };

    /** One package `p1` whose `build` runs `script` and counts its runs, under a config whose `tasks.build` is `task`. */
    const single = (script: string, task: Record<string, unknown>, files: Record<string, string> = {}): string =>
        workspace({ p1: `${script} && ${RUN_LOG}` }, { "vis.config.ts": configOf(task), ...files });

    /** Runs `command` with stdout and stderr in files, so a large output is complete (see the miss suite). */
    const capture = (command: string, argv: string[], options: { cwd: string; env: Record<string, string> }): { status: number | null; stderr: string; stdout: string } => {
        captures += 1;

        const files = { stderr: join(paths.scratch, `stderr-${String(captures)}`), stdout: join(paths.scratch, `stdout-${String(captures)}`) };
        const descriptors = { stderr: openSync(files.stderr, "w"), stdout: openSync(files.stdout, "w") };
        const { status } = spawnSync(command, argv, { ...options, stdio: ["ignore", descriptors.stdout, descriptors.stderr] });

        closeSync(descriptors.stdout);
        closeSync(descriptors.stderr);

        return { status, stderr: readFileSync(files.stderr, "utf8"), stdout: readFileSync(files.stdout, "utf8") };
    };

    /** The Node CLI, and the task of `p1` as the summary records it. */
    const runNode = (root: string, args: string[] = ["run", "build"]) => {
        const result = capture(process.execPath, [nodeEntry, ...args], { cwd: root, env: baseEnvironment() });
        const summary = existsSync(join(root, ".vis", "last-summary.json")) ? (JSON.parse(readSummaryText(root)) as { tasks: TaskSummary[] }) : undefined;

        return { ...result, task: summary?.tasks.find((task) => task.taskId === "p1:build"), tasks: summary?.tasks ?? [] };
    };

    const takeDeclines = (): string => {
        const text = existsSync(paths.declineLog) ? readFileSync(paths.declineLog, "utf8") : "";

        rmSync(paths.declineLog, { force: true });

        return text;
    };

    /** Every path under the workspace with its mode and content, to show that a run changed nothing. */
    const snapshot = (root: string): string[] =>
        readdirSync(root)
            .toSorted()
            .flatMap((name) => tree(root, name));

    /**
     * The binary hands `vis run build` to Node before any task starts: the stub answers, and the workspace (its
     * outputs, its cache, its summary, the run log) is left exactly as it was.
     */
    const expectHandedOver = (root: string, reason = configIsRead(root) ? (missVerdict(root) ?? FORM_REASON) : CONFIG_REASON, args = ["run", "build"]): void => {
        const before = snapshot(root);

        takeDeclines();

        const native = capture(binary as string, args, {
            cwd: root,
            env: {
                ...baseEnvironment(),
                VIS_DECLINE_LOG: paths.declineLog,
                VIS_FALLBACK_ENTRY: paths.stub,
                VIS_FALLBACK_ENTRY_OVERRIDE: paths.stub,
                VIS_HANDOFF: "launcher",
                VIS_LAUNCHER: "node",
                VIS_NODE: process.execPath,
                VIS_NODE_VERSION: process.version,
                VIS_VERSION: version,
            },
        });

        expect(native.stdout).toBe(`${marker}\n`);
        expect(native.status).toBe(99);
        expect(snapshot(root)).toStrictEqual(before);

        const declines = takeDeclines();

        expect(declines).not.toBe("");

        if (readsNpmConfig || inCi) {
            expect(declines).toContain(reason);
        }
    };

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

    /** `cp -a`: modes, times and links are kept, and a read-only directory is copied. */
    const copyTree = (from: string, to: string): void => {
        expect(spawnSync("cp", ["-a", from, to]).status).toBe(0);
    };

    const removeTree = (path: string): void => {
        // A read-only directory cannot be emptied.
        spawnSync("chmod", ["-R", "u+rwX", path]);
        rmSync(path, { force: true, recursive: true });
    };

    /**
     * Everything under `root` but `.vis` (the summary is compared on its own): a file with its mode, mtime and content,
     * a link with its target, a directory by name. A directory's own mtime is not part of it: a swap changes it.
     */
    const treeState = (root: string): string[] => {
        const out: string[] = [];
        const walk = (relative: string): void => {
            for (const item of readdirSync(join(root, relative)).toSorted()) {
                const path = relative === "" ? item : `${relative}/${item}`;

                // The restore keeps its lock files in `.outputs-locks` beside the cache entries: bookkeeping like `.vis`.
                if (path === ".vis" || item === ".outputs-locks") {
                    continue;
                }

                const info = lstatSync(join(root, path));

                if (info.isSymbolicLink()) {
                    out.push(`${path} -> ${readlinkSync(join(root, path))}`);
                } else if (info.isDirectory()) {
                    out.push(`${path}/ ${info.mode.toString(8)}`);
                    walk(path);
                } else {
                    out.push(`${path} ${info.mode.toString(8)} ${String(info.mtimeMs)} ${readFileSync(join(root, path)).toString("base64")}`);
                }
            }
        };

        walk("");

        return out;
    };

    /**
     * The same invocation through Node and through the binary, each from the state `root` is in, and the binary must
     * answer it itself: its stdout, stderr, exit code, summary and the tree it leaves (contents, modes, mtimes, no
     * swap path) equal Node's. `root` is left as it was found. With `asSet` the lines of the output are compared as a
     * set: Node prints the lines of tasks that run side by side in the order they finish.
     */
    const expectNativeEqualsNode = (root: string, args = ["run", "build"], asSet = false): void => {
        counter += 1;

        const backup = join(paths.scratch, `backup-${String(counter)}`);

        copyTree(root, backup);

        const node = runNode(root, args);
        const nodeTree = treeState(root);
        const nodeLeftovers = leftovers(root);
        const nodeSummary = normaliseSummary(readSummaryText(root), asSet);

        removeTree(root);
        copyTree(backup, root);
        takeDeclines();

        const native = capture(binary as string, args, { cwd: root, env: nativeEnvironment() });
        const declines = takeDeclines();

        expect(declines).toBe("");
        expect(native.stdout).not.toContain(marker);

        const lines = (text: string): string[] => (asSet ? mask(text).split("\n").toSorted() : mask(text).split("\n"));

        expect(lines(native.stdout)).toStrictEqual(lines(node.stdout));
        expect(native.stderr).toBe(node.stderr);
        expect(native.status).toBe(node.status);
        expect(normaliseSummary(readSummaryText(root), asSet)).toBe(nodeSummary);
        expect(treeState(root)).toStrictEqual(nodeTree);
        expect(leftovers(root)).toStrictEqual(nodeLeftovers);

        removeTree(root);
        copyTree(backup, root);
        removeTree(backup);
    };

    /** A run that hits: native when the binary reads the config, Node's (and the stub answers) when it does not. */
    const expectHit = (root: string): void => {
        if (configIsRead(root)) {
            expectNativeEqualsNode(root);
        } else {
            expectHandedOver(root);
        }
    };

    /** A nanosecond clock reading (`date +%s%N`), which a task that writes new content each run writes differently on each side. */
    const maskStamps = (text: string): string => text.replaceAll(/\b\d{19}\b/g, "STAMP");

    /** The files of a tree with their modes and contents (no mtimes: a run that stores writes its own), but for `.vis` and `node_modules`, which are compared on their own. */
    const workspaceFiles = (root: string): string[] =>
        readdirSync(root)
            .filter((name) => name !== ".vis" && name !== "node_modules")
            .toSorted()
            .flatMap((name) => tree(root, name))
            .map((line) => maskStamps(line));

    /**
     * The tar bytes of an archive with the checksum and the mtime of each header zeroed: two runs write the files at
     * different times, so those two fields are the only part of the archive that may differ.
     */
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

            header.fill(0, 136, 156);
            parts.push(header, tar.subarray(offset + 512, offset + 512 + Math.ceil(size / 512) * 512));
            offset += 512 + Math.ceil(size / 512) * 512;
        }

        return maskStamps(Buffer.concat(parts).toString("latin1"));
    };

    /** Each committed entry with its files: text as it is, an archive by its normalised content. */
    const entryState = (root: string): { files: [string, string][]; name: string }[] =>
        entries(root).map(({ files, name }) => {
            return {
                files: files.map((file): [string, string] => {
                    const bytes = readFileSync(join(cacheDirectory(root), name, file));

                    return [file, file === "outputs.tar.br" ? normaliseTar(bytes) : bytes.toString("utf8")];
                }),
                name,
            };
        });

    /**
     * The same invocation through Node and through the binary, each in a copy of `root`, for a run that misses (or takes
     * `--no-cache`): the binary runs the task itself and stores its outputs. Its stdout, stderr, exit code, summary, the
     * files the run left and the entry it stored (every file, the archive by content) equal Node's, no swap path is left,
     * and Node hits the entry the binary stored, restoring what it holds to the tree Node's own entry gives. `root` is
     * left as it was found.
     */
    const expectNativeMissEqualsNode = (root: string, args = ["run", "build"]): void => {
        counter += 1;

        const nodeRoot = join(paths.scratch, `miss-node-${String(counter)}`);
        const nativeRoot = join(paths.scratch, `miss-native-${String(counter)}`);

        copyTree(root, nodeRoot);
        copyTree(root, nativeRoot);

        const node = runNode(nodeRoot, args);

        takeDeclines();

        const native = capture(binary as string, args, { cwd: nativeRoot, env: nativeEnvironment() });
        const declines = takeDeclines();

        expect(declines).toBe("");
        expect(native.stdout).not.toContain(marker);

        const text = (value: string, directory: string): string => mask(value.replaceAll(directory, "ROOT"));

        expect(text(native.stdout, nativeRoot)).toBe(text(node.stdout, nodeRoot));
        expect(text(native.stderr, nativeRoot)).toBe(text(node.stderr, nodeRoot));
        expect(native.status).toBe(node.status);
        expect(normaliseSummary(readSummaryText(nativeRoot))).toBe(normaliseSummary(readSummaryText(nodeRoot)));
        expect(entryState(nativeRoot)).toStrictEqual(entryState(nodeRoot));
        expect(workspaceFiles(nativeRoot)).toStrictEqual(workspaceFiles(nodeRoot));
        expect(leftovers(nativeRoot).filter((path) => !path.includes(".trash-"))).toStrictEqual(leftovers(nodeRoot).filter((path) => !path.includes(".trash-")));

        // Node restores what each side stored: every path of the manifest is removed, and Node's next run hits.
        const afterRestore = (directory: string): { after: string[]; statuses: (string | undefined)[] } | undefined => {
            const manifests = entries(directory).flatMap((entry) => entry.manifest ?? []);

            if (manifests.length === 0) {
                return undefined;
            }

            for (const path of manifests) {
                rmSync(join(directory, path), { force: true, recursive: true });
            }

            const hit = runNode(directory);

            return { after: workspaceFiles(directory), statuses: [hit.task?.cacheStatus] };
        };

        const restored = afterRestore(nativeRoot);

        expect(restored).toStrictEqual(afterRestore(nodeRoot));

        if (restored !== undefined) {
            expect(restored.statuses).toStrictEqual(["HIT"]);
        }

        removeTree(nodeRoot);
        removeTree(nativeRoot);
    };

    /** A run that misses: native where the binary stores the outputs as Node does, else Node's, handed over before the task starts. */
    const expectMiss = (root: string, args = ["run", "build"]): void => {
        const verdict = missVerdict(root);

        if (verdict === undefined) {
            expectNativeMissEqualsNode(root, args);
        } else {
            expectHandedOver(root, verdict, args);
        }
    };

    /**
     * Runs `build` with Node `times` times in `root`, after the binary answered the fresh workspace (a miss: natively
     * for the forms it stores, else it handed it to Node), and the binary again once the last run stored its entry: a
     * hit is native where the binary reads the config, and still Node's where it does not. A last run that stored no
     * entry is a miss again.
     */
    const runNodeTimes = (root: string, times: number, endsInHit = true) => {
        expectMiss(root);

        const results = Array.from({ length: times }, () => runNode(root));

        if (endsInHit) {
            expectHit(root);
        } else {
            expectMiss(root);
        }

        return results;
    };

    describe("declared outputs and the key (question 1)", () => {
        /**
         * Each case runs three times: the first run writes the outputs, the second shows whether they changed the
         * key, the third whether the run settled. `[status, skip reason, same key as run n]` per run.
         */
        const cases: [string, string, Record<string, unknown>, [string, string?][], number][] = [
            ["dist/** under default inputs, the same content each run", "mkdir -p dist && echo built > dist/out.js", { outputs: ["{projectRoot}/dist/**"] }, [["MISS"], ["HIT"], ["HIT"]], 1],
            ["dist/** under default inputs, new content each run", "mkdir -p dist && date +%s%N > dist/out.js", { outputs: ["{projectRoot}/dist/**"] }, [["MISS"], ["HIT"], ["HIT"]], 1],
            ["coverage/** under default inputs, new content each run", "mkdir -p coverage && date +%s%N > coverage/out.js", { outputs: ["{projectRoot}/coverage/**"] }, [["MISS"], ["HIT"], ["HIT"]], 1],
            ["a dot directory under default inputs, new content each run", "mkdir -p .out && date +%s%N > .out/out.js", { outputs: ["{projectRoot}/.out/**"] }, [["MISS"], ["HIT"], ["HIT"]], 1],
            ["build/** under default inputs, the same content each run", "mkdir -p build && echo built > build/out.js", { outputs: ["{projectRoot}/build/**"] }, [["MISS"], ["MISS"], ["HIT"]], 2],
            [
                "build/** under default inputs, new content each run",
                "mkdir -p build && date +%s%N > build/out.js",
                { outputs: ["{projectRoot}/build/**"] },
                [["MISS"], ["MISS", "self-modified"], ["MISS", "self-modified"]],
                3,
            ],
            [
                "dist/** with inputs that name dist, the same content each run",
                "mkdir -p dist && echo built > dist/out.js",
                { inputs: ["{projectRoot}/src/**/*", "{projectRoot}/dist/**/*"], outputs: ["{projectRoot}/dist/**"] },
                [["MISS"], ["MISS"], ["HIT"]],
                2,
            ],
            [
                "dist/** with inputs that name dist, new content each run",
                "mkdir -p dist && date +%s%N > dist/out.js",
                { inputs: ["{projectRoot}/src/**/*", "{projectRoot}/dist/**/*"], outputs: ["{projectRoot}/dist/**"] },
                [["MISS"], ["MISS", "self-modified"], ["MISS", "self-modified"]],
                3,
            ],
            ["a build directory with no outputs declared", "mkdir -p build && echo built > build/out.js", {}, [["MISS"], ["MISS"], ["HIT"]], 2],
        ];

        it.each(cases)("%s", (_name, script, task, expected, runs) => {
            expect.hasAssertions();

            const root = single(script, task);
            const results = runNodeTimes(root, 3, expected[2]?.[0] === "HIT");

            expect(results.map((result) => [result.task?.cacheStatus, result.task?.cacheSkipReason].filter(Boolean))).toStrictEqual(expected);
            expect(runCount(root)).toBe(runs);

            // A self-modified run names the file it rewrote, and writes no entry.
            for (const [index, result] of results.entries()) {
                expect(result.status).toBe(0);
                expect(result.stdout.includes("caching skipped — task modified its own input")).toBe(expected[index]?.[1] === "self-modified");
            }

            const hashes = results.map((result) => result.task?.hash);

            // A run that hits uses the key of the run before it. A miss has a key of its own: the output the run before
            // it wrote is one of its inputs, so a task that writes new content each run is keyed anew each run.
            expect(hashes[1] === hashes[0]).toBe(expected[1]?.[0] === "HIT");
            expect(hashes[2] === hashes[1]).toBe(expected[2]?.[0] === "HIT");
        });

        it("keeps a directory named dist, coverage or .cache and every dot path out of the default inputs, but not build", () => {
            expect.hasAssertions();

            const root = single("mkdir -p dist coverage .cache build .out && for d in dist coverage .cache build .out; do echo x > $d/f.js; done && echo x > .dotfile", {
                outputs: ["{projectRoot}/dist/**"],
            });

            runNode(root);

            const second = runNode(root);

            expect(Object.keys(second.task?.hashDetails?.nodes ?? {}).toSorted()).toStrictEqual(["packages/p1/build/f.js", "packages/p1/package.json", "packages/p1/src/index.ts"]);
        });

        it.skipIf(spawnSync("git", ["--version"]).status !== 0)("does not read .gitignore for the default inputs: an ignored build directory still re-keys the next run", () => {
            expect.hasAssertions();

            const root = single("mkdir -p build && echo built > build/out.js", { outputs: ["{projectRoot}/build/**"] }, { ".gitignore": "build\nnode_modules\n.vis\nruns.log\n" });

            spawnSync("git", ["init", "-q"], { cwd: root });

            const [first, second, third] = runNodeTimes(root, 3);

            expect([first?.task?.cacheStatus, second?.task?.cacheStatus, third?.task?.cacheStatus]).toStrictEqual(["MISS", "MISS", "HIT"]);
            expect(second?.task?.hashDetails?.nodes).toHaveProperty(["packages/p1/build/out.js"]);
        });

        it("hits the first entry again once the output that re-keyed the run is deleted, and restores it", () => {
            expect.hasAssertions();

            const root = single("mkdir -p build && echo built > build/out.js", { outputs: ["{projectRoot}/build/**"] });
            const [first, second] = [runNode(root), runNode(root), runNode(root)];

            rmSync(join(root, "packages/p1/build"), { recursive: true });
            expectNativeEqualsNode(root);

            const fourth = runNode(root);
            const fifth = runNode(root);

            expect([fourth.task?.cacheStatus, fourth.task?.hash]).toStrictEqual(["HIT", first.task?.hash]);
            expect([fifth.task?.cacheStatus, fifth.task?.hash]).toStrictEqual(["HIT", second.task?.hash]);
            expect(tree(root, "packages/p1/build")).toStrictEqual(["packages/p1/build/out.js 644 built"]);
            expect(runCount(root)).toBe(2);
        });
    });

    describe("the form of an output, and the key (question 2)", () => {
        const SCRIPT = "mkdir -p dist/sub && echo a > dist/a.js && echo b > dist/sub/b.js && echo h > dist/.h";

        /** `outputs` as declared, as the summary records them, and the manifest Node stores (`undefined`: no archive). */
        const forms: [string, unknown[], unknown[], string[] | undefined][] = [
            ["{projectRoot}/dist/**", ["{projectRoot}/dist/**"], ["packages/p1/dist/**"], ["packages/p1/dist/a.js", "packages/p1/dist/sub/b.js"]],
            ["packages/{projectName}/dist/**", ["packages/{projectName}/dist/**"], ["packages/p1/dist/**"], ["packages/p1/dist/a.js", "packages/p1/dist/sub/b.js"]],
            ["{projectRoot}/dist", ["{projectRoot}/dist"], ["packages/p1/dist"], ["packages/p1/dist"]],
            ["{projectRoot}/dist/ (a trailing slash)", ["{projectRoot}/dist/"], ["packages/p1/dist/"], ["packages/p1/dist"]],
            ["./packages/p1/dist", ["./packages/p1/dist"], ["./packages/p1/dist"], ["packages/p1/dist"]],
            ["{projectRoot}/../p1/dist/**", ["{projectRoot}/../p1/dist/**"], ["packages/p1/../p1/dist/**"], ["packages/p1/dist/a.js", "packages/p1/dist/sub/b.js"]],
            ["dist/** (relative to the workspace root, not the project)", ["dist/**"], ["dist/**"], undefined],
            ["dist (relative to the workspace root)", ["dist"], ["dist"], undefined],
            ["{workspaceRoot}/packages/p1/dist (not a token)", ["{workspaceRoot}/packages/p1/dist"], ["{workspaceRoot}/packages/p1/dist"], undefined],
            ["../outside (outside the workspace)", ["../outside"], ["../outside"], undefined],
            ["a negative", ["{projectRoot}/dist/**", "!{projectRoot}/dist/sub/**"], ["packages/p1/dist/**", "!packages/p1/dist/sub/**"], ["packages/p1/dist/a.js"]],
            ["a glob next to { auto: true }", ["{projectRoot}/dist/**", { auto: true }], ["packages/p1/dist/**", { auto: true }], ["packages/p1/dist/a.js", "packages/p1/dist/sub/b.js"]],
        ];

        it.each(forms)("%s", (_name, outputs, recorded, manifest) => {
            expect.hasAssertions();

            const root = single(SCRIPT, { outputs });
            const [result] = runNodeTimes(root, 1);

            expect(result?.task?.outputs).toStrictEqual(recorded);
            expect(entries(root)[0]?.manifest).toStrictEqual(manifest);
        });

        it("keys the expanded text: a token and its expansion share a key, order does not count, a duplicate and another spelling of the same path do", () => {
            expect.hasAssertions();

            const keyOf = (outputs: unknown[]): string | undefined => runNode(single(SCRIPT, { outputs })).task?.hash;
            const expanded = keyOf(["packages/p1/dist/**"]);

            expect(keyOf(["{projectRoot}/dist/**"])).toBe(expanded);
            expect(keyOf(["packages/{projectName}/dist/**"])).toBe(expanded);
            expect(keyOf(["b/**", "a/**"])).toBe(keyOf(["a/**", "b/**"]));
            expect(keyOf(["{projectRoot}/dist/**", "{projectRoot}/dist/**"])).not.toBe(expanded);
            expect(keyOf(["./packages/p1/dist"])).not.toBe(keyOf(["packages/p1/dist"]));
            expect(keyOf(["{projectRoot}/dist/"])).not.toBe(keyOf(["{projectRoot}/dist"]));
            expect(keyOf([])).not.toBe(keyOf(["{projectRoot}/dist"]));
        });

        it("matches {workspaceRoot} and a brace with one alternative as literal names, not as a token or a choice", () => {
            expect.hasAssertions();

            const root = single('mkdir -p "$INIT_CWD/{workspaceRoot}/dist" dist && echo w > "$INIT_CWD/{workspaceRoot}/dist/w.js" && echo a > "dist/{a}.js"', {
                outputs: ["{workspaceRoot}/dist/**", "{projectRoot}/dist/{a}.js"],
            });
            const [result] = runNodeTimes(root, 1);

            expect(result?.task?.outputs).toStrictEqual(["{workspaceRoot}/dist/**", "packages/p1/dist/{a}.js"]);
            expect(entries(root)[0]?.manifest).toStrictEqual(["packages/p1/dist/{a}.js", "{workspaceRoot}/dist/w.js"]);
        });

        it("keys an absolute output path as it is written, so the key differs between two checkouts, and stores it relative to the workspace", () => {
            expect.hasAssertions();

            const roots = [workspace({ p1: SCRIPT }), workspace({ p1: SCRIPT })];

            for (const root of roots) {
                write(root, "vis.config.ts", configOf({ outputs: [`${root}/packages/p1/dist`] }));
            }

            const [first, second] = roots.map((root) => runNode(root));

            expect(first?.task?.outputs).toStrictEqual([`${roots[0]}/packages/p1/dist`]);
            expect(first?.task?.hash).not.toBe(second?.task?.hash);
            expect(entries(roots[0]!)[0]?.manifest).toStrictEqual(["packages/p1/dist"]);

            expectHit(roots[0]!);
        });

        it("stores no entry for { auto: true } alone, and says so", () => {
            expect.hasAssertions();

            const root = single("echo built", { outputs: [{ auto: true }] });
            const [result] = runNodeTimes(root, 1);

            expect(result?.stdout).toContain("p1:build: caching skipped — Outputs are `{ auto: true }` only");
            expect(entries(root)).toStrictEqual([]);
        });

        it("reads outputs from a project.json target as well, which the binary hands over for another reason", () => {
            expect.hasAssertions();

            const root = workspace(
                { p1: "mkdir -p dist && echo a > dist/a.js" },
                { "packages/p1/project.json": JSON.stringify({ name: "p1", targets: { build: { outputs: ["{projectRoot}/dist/**"] } } }) },
            );

            expectHandedOver(root, "a `run` the binary cannot answer from the cache");

            const result = runNode(root);

            expect(result.task?.outputs).toStrictEqual(["packages/p1/dist/**"]);
            expect(entries(root)[0]?.manifest).toStrictEqual(["packages/p1/dist/a.js"]);
        });
    });

    describe("what a hit with outputs prints, records and restores (question 3)", () => {
        const SCRIPT = `mkdir -p dist/sub && echo a > dist/a.js && echo b > dist/sub/b.js && ${RUN_LOG} && echo built`;

        /** A workspace whose single entry Node stored, with its first run. */
        const stored = (outputs: unknown[]) => {
            const root = workspace({ p1: SCRIPT }, { "vis.config.ts": configOf({ outputs }) });
            const miss = runNode(root);

            return { miss, root };
        };

        it("prints the usual cache hit and nothing about the restore, and restores a deleted output", () => {
            expect.hasAssertions();

            const { miss, root } = stored(["{projectRoot}/dist/**"]);

            rmSync(join(root, "packages/p1/dist"), { recursive: true });
            expectNativeEqualsNode(root);

            const hit = runNode(root);

            expect(hit.task?.cacheStatus).toBe("HIT");
            expect(mask(hit.stdout)).toBe(
                mask(miss.stdout)
                    .replace("✓  p1:build (N)", "✓  p1:build [cache] (N)")
                    .replace("✓ p1:build\n", "✓ [cache] p1:build\n")
                    .replace("✓  1 tasks completed  ·", "✓  1 tasks completed (1 read from cache)  ·")
                    .replace("1 succeeded", "1 cached"),
            );
            expect(hit.stdout).not.toMatch(/restor/i);
            expect(hit.stderr).toBe("");
            expect(tree(root, "packages/p1/dist")).toStrictEqual(["packages/p1/dist/a.js 644 a", "packages/p1/dist/sub/b.js 644 b"]);
            expect(runCount(root)).toBe(1);
            expect(leftovers(root)).toStrictEqual([]);
        });

        it("replaces only the manifest's files for a glob, so an extra file survives, and the whole directory for a literal", () => {
            expect.hasAssertions();

            for (const [outputs, after] of [
                [["{projectRoot}/dist/**"], ["packages/p1/dist/a.js 644 a", "packages/p1/dist/extra.js 644 extra", "packages/p1/dist/sub/b.js 644 b"]],
                [["{projectRoot}/dist"], ["packages/p1/dist/a.js 644 a", "packages/p1/dist/sub/b.js 644 b"]],
            ] as const) {
                const { root } = stored([...outputs]);

                writeFileSync(join(root, "packages/p1/dist/a.js"), "stale");
                writeFileSync(join(root, "packages/p1/dist/extra.js"), "extra");
                expectNativeEqualsNode(root);

                expect(runNode(root).task?.cacheStatus).toBe("HIT");
                expect(tree(root, "packages/p1/dist")).toStrictEqual(after);
                expect(leftovers(root)).toStrictEqual([]);
            }
        });

        it("restores the mode and the mtime to the second", () => {
            expect.hasAssertions();

            const root = workspace(
                { p1: String.raw`mkdir -p dist && echo a > dist/a.js && printf '#!/bin/sh\n' > dist/x.sh && chmod 755 dist/x.sh && chmod 600 dist/a.js` },
                { "vis.config.ts": configOf({ outputs: ["{projectRoot}/dist"] }) },
            );

            runNode(root);

            const before = ["a.js", "x.sh"].map((file) => statSync(join(root, "packages/p1/dist", file)));

            rmSync(join(root, "packages/p1/dist"), { recursive: true });
            // The binary restores the same modes and mtimes (the tree it leaves is compared with Node's, modes and mtimes included).
            expectNativeEqualsNode(root);
            runNode(root);

            const after = ["a.js", "x.sh"].map((file) => statSync(join(root, "packages/p1/dist", file)));

            expect(after.map((info) => info.mode.toString(8).slice(-3))).toStrictEqual(["600", "755"]);
            expect(after.map((info) => info.mtimeMs)).toStrictEqual(before.map((info) => Math.floor(info.mtimeMs / 1000) * 1000));
        });

        /**
         * Ways to change a stored entry: the restore fails (the tree is kept, the status is kept-existing), or it
         * succeeds with nothing to do (no archive, or an empty manifest). Neither shows in the output or the summary. A
         * restore that cannot take its locks is the exception: it runs the task (see `run-outputs-restore-lock.test.ts`).
         */
        const broken: [string, (entry: string) => void, boolean?][] = [
            ["fails on a corrupted archive", (entry) => { writeFileSync(join(entry, "outputs.tar.br"), "garbage"); }],
            ["fails on a missing manifest", (entry) => { rmSync(join(entry, "outputs-manifest.json")); }],
            ["fails on a manifest naming a path the archive lacks", (entry) => { writeFileSync(join(entry, "outputs-manifest.json"), JSON.stringify(["packages/p1/dist/a.js", "packages/p1/nope.js"])); }],
            // A manifest the binary does not read as plain paths below the root is Node's before it restores anything.
            ["fails on a manifest naming the workspace root", (entry) => { writeFileSync(join(entry, "outputs-manifest.json"), '["."]'); }, false],
            ["has nothing to do with an empty manifest", (entry) => { writeFileSync(join(entry, "outputs-manifest.json"), "[]"); }],
            ["has nothing to do without an archive next to the manifest", (entry) => { rmSync(join(entry, "outputs.tar.br")); }],
        ];

        it.each(broken)("keeps the existing tree when the restore %s, prints and records a hit as usual, and does not run the task", (_name, breakEntry, native = true) => {
            expect.hasAssertions();

            const { root } = stored(["{projectRoot}/dist/**"]);
            const restored = runNode(root);

            breakEntry(onlyEntry(root));
            writeFileSync(join(root, "packages/p1/dist/a.js"), "existing");

            if (native) {
                expectNativeEqualsNode(root);
            } else {
                expectHandedOver(root, RESTORE_REASON);
            }

            const kept = runNode(root);

            expect(mask(kept.stdout)).toBe(mask(restored.stdout));
            expect(kept.stderr).toBe("");
            expect(normaliseSummary(readSummaryText(root))).toContain('"cacheStatus": "HIT"');
            expect(tree(root, "packages/p1/dist")).toStrictEqual(["packages/p1/dist/a.js 644 existing", "packages/p1/dist/sub/b.js 644 b"]);
            expect(runCount(root)).toBe(1);
            expect(leftovers(root)).toStrictEqual([]);
        });

        /** Literal outputs whose manifest names a path the archive cannot hold (a link): every later hit fails its restore. */
        const unrestorable: [string, string, string][] = [
            ["a symbolic link to a file", "mkdir -p dist && echo a > dist/a.js && ln -sf a.js dist/l.js", "{projectRoot}/dist/l.js"],
            ["a directory that holds only a symbolic link", "mkdir -p dist/links && echo a > dist/a.js && ln -sf ../a.js dist/links/l.js", "{projectRoot}/dist/links"],
        ];

        it.each(unrestorable)("stores a literal output that is %s, and every hit after keeps the tree and leaves the parent it created", (_name, script, output) => {
            expect.hasAssertions();

            const root = single(script, { outputs: [output] });

            runNode(root);

            expect(entries(root)[0]?.manifest).toStrictEqual([output.replace("{projectRoot}", "packages/p1")]);

            rmSync(join(root, "packages/p1/dist"), { recursive: true });
            expectNativeEqualsNode(root);

            for (let index = 0; index < 2; index += 1) {
                expect(runNode(root).task?.cacheStatus).toBe("HIT");
                // The restore made the parent directory before it failed, and its rollback leaves it.
                expect(tree(root, "packages/p1/dist")).toStrictEqual(["packages/p1/dist/"]);
            }

            expect(runCount(root)).toBe(1);
            expect(leftovers(root)).toStrictEqual([]);
        });

        it("restores the empty files and empty directories of a literal directory, and keeps the empty directory that is the output itself", () => {
            expect.hasAssertions();

            const script = "mkdir -p dist/cache dist/sub empty && echo a > dist/a.js && : > dist/.nojekyll && : > dist/sub/py.typed && ln -sf a.js dist/l.js";
            const root = single(script, { outputs: ["{projectRoot}/dist", "{projectRoot}/empty"] });

            runNode(root);
            rmSync(join(root, "packages/p1/dist"), { recursive: true });
            rmSync(join(root, "packages/p1/empty"), { recursive: true });

            // The binary restores the hit itself (no decline) to the tree Node gives, which the checks below spell out.
            expectNativeEqualsNode(root);

            expect(runNode(root).task?.cacheStatus).toBe("HIT");
            expect(tree(root, "packages/p1/dist")).toStrictEqual([
                "packages/p1/dist/.nojekyll 644 ",
                "packages/p1/dist/a.js 644 a",
                "packages/p1/dist/cache/",
                "packages/p1/dist/sub/py.typed 644 ",
            ]);
            expect(tree(root, "packages/p1/empty")).toStrictEqual(["packages/p1/empty/"]);
            expect(leftovers(root)).toStrictEqual([]);
        });

        it("restores the dotfiles of a literal directory and drops its symbolic links", () => {
            expect.hasAssertions();

            const root = single("mkdir -p dist && echo a > dist/a.js && echo h > dist/.h && ln -sf a.js dist/l.js", { outputs: ["{projectRoot}/dist"] });

            runNode(root);
            rmSync(join(root, "packages/p1/dist"), { recursive: true });

            expect(runNode(root).task?.cacheStatus).toBe("HIT");
            expect(tree(root, "packages/p1/dist")).toStrictEqual(["packages/p1/dist/.h 644 h", "packages/p1/dist/a.js 644 a"]);
        });

        it("runs and stores again with --no-cache over an entry that holds outputs", () => {
            expect.hasAssertions();

            const root = single("mkdir -p dist && date +%s%N > dist/a.js && echo built", { outputs: ["{projectRoot}/dist/**"] });

            runNode(root);

            const before = readFileSync(join(onlyEntry(root), "outputs.tar.br"));
            const result = runNode(root, ["run", "build", "--no-cache"]);

            expect(result.task?.cacheStatus).toBe("MISS");
            expect(runCount(root)).toBe(2);
            expect(entries(root)).toHaveLength(1);
            expect(readFileSync(join(onlyEntry(root), "outputs.tar.br")).equals(before)).toBe(false);
            expect(leftovers(root)).toStrictEqual([]);
        });

        it("stores nothing for a task that fails, and an entry with no archive for one that wrote no output", () => {
            expect.hasAssertions();

            const failed = single("mkdir -p dist && echo a > dist/a.js && echo bad && exit 2", { outputs: ["{projectRoot}/dist/**"] });
            const [failure] = runNodeTimes(failed, 1, false);

            expect(failure?.status).toBe(1);
            expect(entries(failed)).toStrictEqual([]);

            const empty = single("echo nothing", { outputs: ["{projectRoot}/dist/**"] });
            const [, hit] = runNodeTimes(empty, 2);

            expect(entries(empty).map((entry) => entry.files)).toStrictEqual([[".commit", "code", "terminalOutput"]]);
            expect(hit?.task?.cacheStatus).toBe("HIT");
        });

        it("restores two projects that hit side by side, and prints each start line before its end line", () => {
            expect.hasAssertions();

            const script = (name: string): string => `mkdir -p dist && echo ${name} > dist/${name}.js && ${RUN_LOG} && echo built-${name}`;
            const root = workspace({ p1: script("p1"), p2: script("p2") }, { "vis.config.ts": configOf({ outputs: ["{projectRoot}/dist/**"] }) });

            runNode(root, ["run", "build", "--parallel=2"]);
            rmSync(join(root, "packages/p1/dist"), { recursive: true });
            rmSync(join(root, "packages/p2/dist"), { recursive: true });
            // With a flag the run is the miss path's, where a hit that restores outputs is Node's (Node restores it beside tasks that run); without one it is a run of hits.
            expectHandedOver(root, BESIDE_MISS_REASON, ["run", "build", "--parallel=2"]);
            expectNativeEqualsNode(root, ["run", "build"], true);

            const hit = runNode(root, ["run", "build", "--parallel=2"]);
            const lines = hit.stdout.split("\n");

            expect(hit.tasks.map((task) => task.cacheStatus)).toStrictEqual(["HIT", "HIT"]);
            expect([...tree(root, "packages/p1/dist"), ...tree(root, "packages/p2/dist")]).toStrictEqual(["packages/p1/dist/p1.js 644 p1", "packages/p2/dist/p2.js 644 p2"]);
            expect(runCount(root)).toBe(2);

            for (const id of ["p1:build", "p2:build"]) {
                expect(lines.indexOf(`> ${id}`)).toBeGreaterThan(-1);
                expect(lines.indexOf(`> ${id}`)).toBeLessThan(lines.findIndex((line) => line.startsWith(`✓  ${id} [cache]`)));
            }
        });
    });

    describe("which paths a glob stores (question 4)", () => {
        /**
         * One tree with each kind of path: nested files, a dotfile and a dot directory, an empty directory, a name with
         * brackets, a symbolic link to a file, one to a directory outside the project, and a dangling one.
         */
        const SCRIPT = [
            // The linked directory is outside the project, so it is no input of the next run and the entry can be hit.
            'mkdir -p dist/sub dist/.d dist/empty "$INIT_CWD/linked"',
            "echo a > dist/a.js && echo ab > dist/ab.js && echo b > dist/b.ts && echo m > dist/c.js.map && echo h > dist/.h && echo x > dist/.d/x.js",
            "echo d > dist/sub/d.js && echo br > 'dist/[x].js' && echo t > \"$INIT_CWD/linked/t.js\"",
            "ln -sf a.js dist/l.js && ln -sfn ../../../linked dist/ld && ln -sf nope dist/br.js",
        ].join(" && ");
        const P = "packages/p1/dist";
        const ALL = [`${P}/[x].js`, `${P}/a.js`, `${P}/ab.js`, `${P}/b.ts`, `${P}/c.js.map`, `${P}/sub/d.js`];

        /** `outputs` (with `{projectRoot}` for `packages/p1`) and the manifest, `undefined` for no archive. */
        const globs: [string[], string[] | undefined][] = [
            [["{projectRoot}/dist/**"], ALL],
            [["{projectRoot}/dist/*"], [`${P}/[x].js`, `${P}/a.js`, `${P}/ab.js`, `${P}/b.ts`, `${P}/c.js.map`]],
            [["{projectRoot}/dist/**/*.js"], [`${P}/[x].js`, `${P}/a.js`, `${P}/ab.js`, `${P}/sub/d.js`]],
            [["{projectRoot}/dist/?.js"], [`${P}/a.js`]],
            [["{projectRoot}/dist/[a-b].*"], [`${P}/a.js`, `${P}/b.ts`]],
            [["{projectRoot}/dist/[!a].ts"], [`${P}/b.ts`]],
            [["{projectRoot}/dist/{a,b}.*"], [`${P}/a.js`, `${P}/b.ts`]],
            [["{projectRoot}/dist/[[]x].js"], [`${P}/[x].js`]],
            [[String.raw`{projectRoot}/dist/\[x\].js`], undefined],
            [["{projectRoot}/dist/.*"], [`${P}/.h`]],
            [["{projectRoot}/dist/**/.*"], [`${P}/.h`]],
            [["{projectRoot}/dist/.d/**"], [`${P}/.d/x.js`]],
            [["{projectRoot}/dist/ld/**"], [`${P}/ld/t.js`]],
            [["{projectRoot}/dist/empty/**"], undefined],
            [["{projectRoot}/dist/missing/**"], undefined],
            [["{projectRoot}/dist/*/"], undefined],
            [["{projectRoot}/dist/**", "!**/*.map"], ALL.filter((path) => !path.endsWith(".map"))],
            [["{projectRoot}/dist/**", "!*.map"], ALL],
            [["{projectRoot}/dist/**", "!{projectRoot}/dist/*"], [`${P}/sub/d.js`]],
            [["{projectRoot}/dist/**", "!{projectRoot}/dist/sub"], ALL],
            [["{projectRoot}/dist", "!{projectRoot}/dist/sub/**"], ALL.filter((path) => !path.includes("/sub/"))],
            [["{projectRoot}/dist", "!{projectRoot}/dist/sub"], ALL],
            [["{projectRoot}/dist", "!{projectRoot}/dist/empty"], ALL],
            [["{projectRoot}/dist/l.js"], [`${P}/l.js`]],
            [["{projectRoot}/dist/br.js"], undefined],
            [["{projectRoot}/dist/ld"], [`${P}/ld`]],
        ];

        it.skipIf(!globSurvivesLinks).each(globs)("stores %j as the manifest Node lists", (outputs, manifest) => {
            expect.hasAssertions();

            const root = single(SCRIPT, { outputs });
            const [result] = runNodeTimes(root, 1);

            expect(result?.status).toBe(0);
            expect(result?.stderr).toBe("");
            expect(entries(root)[0]?.manifest).toStrictEqual(manifest);
        });

        it.skipIf(!globSurvivesLinks)("lists the files under a linked directory for dist/**/* on some Node versions and not on others, but never for dist/**", () => {
            expect.hasAssertions();

            const root = single(SCRIPT, { outputs: ["{projectRoot}/dist/**/*"] });

            runNode(root);

            const linked = [...ALL, `${P}/ld/t.js`].toSorted();
            const manifest = entries(root)[0]?.manifest;

            // A version that was not checked may give either answer.
            const known = { false: [ALL], true: [linked], undefined: [ALL, linked] }[String(globFollowsLinkedDirectory) as "false" | "true" | "undefined"];

            expect(known).toContainEqual(manifest);
        });

        // Seen on 22.14.0 and 23.11.1 only; the versions between them and 22.23 were not checked.
        it.runIf(["22.14.0", "23.11.1"].includes(process.versions.node))("fails the store with `cache write failed` when fs.glob meets a link on this Node version", () => {
            expect.hasAssertions();

            const root = single(SCRIPT, { outputs: ["{projectRoot}/dist/**/*.js"] });
            const result = runNode(root);

            expect(result.stderr).toContain("cache write failed: Cannot read properties of null (reading 'length')");
            expect(entries(root)).toStrictEqual([]);
        });
    });

    describe("which hits the binary answers, and which it leaves to Node before any restore", () => {
        const SCRIPT = `mkdir -p dist/sub && echo a > dist/a.js && echo b > dist/sub/b.js && ${RUN_LOG} && echo built`;

        /** A workspace whose entries Node stored, with `outputs` under `config` (default: the outputs alone). */
        const stored = (outputs: unknown[], config: Record<string, unknown> = {}, script = SCRIPT) => {
            const root = workspace({ p1: script }, { "vis.config.ts": configOf({ outputs, ...config }) });

            runNode(root);

            return root;
        };

        it("answers the same under a description, which is no part of the key", () => {
            expect.hasAssertions();

            const withDescription = stored(["{projectRoot}/dist/**"], { description: "builds the package" });
            const without = stored(["{projectRoot}/dist/**"]);

            expect(runNode(withDescription).task?.hash).toBe(runNode(without).task?.hash);

            rmSync(join(withDescription, "packages/p1/dist"), { recursive: true });
            expectNativeEqualsNode(withDescription);
        });

        it("answers next to the keys that cannot change a cached run", () => {
            expect.hasAssertions();

            const root = workspace({ p1: SCRIPT }, { "vis.config.ts": `export default { sponsor: {}, tasks: { build: { outputs: ["{projectRoot}/dist/**"] }, test: { description: "x" } }, lint: {} };\n` });

            runNode(root);
            rmSync(join(root, "packages/p1/dist"), { recursive: true });
            expectNativeEqualsNode(root);
        });

        it.each([
            ["a command", { command: "echo x", outputs: ["{projectRoot}/dist/**"] }],
            ["inputs", { inputs: ["{projectRoot}/src/**/*"], outputs: ["{projectRoot}/dist/**"] }],
            ["a cache setting", { cache: true, outputs: ["{projectRoot}/dist/**"] }],
            ["a trace mode", { hashMode: "trace", outputs: ["{projectRoot}/dist/**"] }],
            ["a negative output", { outputs: ["{projectRoot}/dist/**", "!{projectRoot}/dist/sub/**"] }],
            ["an auto output", { outputs: ["{projectRoot}/dist/**", { auto: true }] }],
            ["an inherit marker", { outputs: ["@inherit", "{projectRoot}/dist/**"] }],
        ] as [string, Record<string, unknown>][])("hands a run over for %s in a tasks entry, before anything is read or written", (_name, task) => {
            expect.hasAssertions();

            const root = single(SCRIPT, task);

            expectHandedOver(root, CONFIG_REASON);

            expect(existsSync(join(root, "runs.log"))).toBe(false);
        });

        it("answers a dependsOn of ^build beside outputs: it stores them in dependency order and restores them on a hit, as Node does", () => {
            expect.hasAssertions();

            // `p2` depends on `p1` and its `build` waits for the one of `p1`; a directory output does not depend on how Node lists a glob.
            const root = workspace({ p1: SCRIPT, p2: SCRIPT }, { "vis.config.ts": configOf({ dependsOn: ["^build"], outputs: ["{projectRoot}/dist"] }) });

            write(root, "packages/p2/package.json", JSON.stringify({ dependencies: { p1: "workspace:*" }, name: "p2", scripts: { build: SCRIPT }, version: "1.0.0" }, undefined, 2));

            expectMiss(root);
            runNode(root);

            for (const name of ["p1", "p2"]) {
                rmSync(join(root, "packages", name, "dist"), { recursive: true });
            }

            expectNativeEqualsNode(root, ["run", "build"], true);
        });

        it("answers a hit on a project whose outputs sit outside it when it is the only task", () => {
            expect.hasAssertions();

            const root = workspace({ p1: 'mkdir -p "$INIT_CWD/shared" && echo s > "$INIT_CWD/shared/s.js"' }, { "vis.config.ts": configOf({ outputs: ["shared/**"] }) });

            runNode(root);
            rmSync(join(root, "shared"), { recursive: true });
            expectNativeEqualsNode(root);
        });

        it("runs and stores again for `--no-cache` over an entry that holds outputs, and answers `--parallel` for the one task", () => {
            expect.hasAssertions();

            const root = stored(["{projectRoot}/dist/**"]);

            expectMiss(root, ["run", "build", "--no-cache"]);
            expectNativeEqualsNode(root, ["run", "build", "--parallel=2"]);
        });

        /** Every file under `directory` with its content, links not followed, for a directory outside the workspace. */
        const outsideState = (directory: string): string[] => tree(directory, ".");

        it("refuses a restore through a parent link that leaves the workspace, in Node and in the binary alike, and keeps everything as it was", () => {
            expect.hasAssertions();

            // `dist` is excluded from the default inputs, so making it a link leaves the key alone.
            const root = stored(["{projectRoot}/dist/sub"]);
            const outside = realpathSync(mkdtempSync(join(paths.scratch, "outside-")));

            write(outside, "keep.txt", "outside");
            rmSync(join(root, "packages/p1/dist"), { recursive: true });
            symlinkSync(outside, join(root, "packages/p1/dist"));

            const before = outsideState(outside);
            const linked = tree(root, "packages/p1/dist");

            // The binary answers the hit itself, with a tree, summary and output equal to Node's.
            expectNativeEqualsNode(root);

            expect(outsideState(outside)).toStrictEqual(before);

            const node = runNode(root);

            expect(node.task?.cacheStatus).toBe("HIT");
            expect(node.stderr).toBe("");
            // The hit is replayed, and a notice before the task's line says its outputs were not restored; the binary printed
            // the same one (the comparison above).
            expect(node.stdout).toMatch(/p1:build: cache restore refused — \s*packages\/p1\/dist\/sub is reached through\s+packages\/p1\/dist, which leads outside the workspace to[\s\S]+?outside-\S+; the outputs were not restored\n/u);
            expect(runCount(root)).toBe(1);
            // Neither side wrote through the link: the outside directory, the link and the workspace are as they were.
            expect(outsideState(outside)).toStrictEqual(before);
            expect(tree(root, "packages/p1/dist")).toStrictEqual(linked);
            expect(isLink(join(root, "packages/p1/dist"))).toBe(true);
            expect(leftovers(root)).toStrictEqual([]);
            expect(leftovers(outside)).toStrictEqual([]);

            // A link that stays inside the workspace is still followed, by Node and by the binary.
            const inside = stored(["{projectRoot}/dist/sub"]);

            rmSync(join(inside, "packages/p1/dist"), { recursive: true });
            mkdirSync(join(inside, "packages/p1/real"));
            symlinkSync("real", join(inside, "packages/p1/dist"));
            expectNativeEqualsNode(inside);
            const followed = runNode(inside);

            expect(followed.task?.cacheStatus).toBe("HIT");
            expect(followed.stdout).not.toContain("cache restore refused");
            expect(tree(inside, "packages/p1/real")).toStrictEqual(["packages/p1/real/sub/b.js 644 b"]);
            expect(leftovers(inside)).toStrictEqual([]);
        });

        it("hands over a hit whose entry names a path the binary does not restore, with nothing restored", () => {
            expect.hasAssertions();

            for (const manifest of ['{"a":1}', '["packages/p1/dist/a.js", 1]', '["../outside"]', '["/tmp/outside"]', '["packages/p1/dist/../../x"]', '[".vis/last-summary.json"]', '["node_modules/.cache/vis"]', '["packages//p1"]']) {
                const root = stored(["{projectRoot}/dist/**"]);

                writeFileSync(join(onlyEntry(root), "outputs-manifest.json"), manifest);
                rmSync(join(root, "packages/p1/dist"), { recursive: true });
                expectHandedOver(root, RESTORE_REASON);
            }
        });

        it("restores over a read-only file and over a tree of read-only files like Node", () => {
            expect.hasAssertions();

            const root = stored(["{projectRoot}/dist/**"]);

            writeFileSync(join(root, "packages/p1/dist/a.js"), "old");
            chmodSync(join(root, "packages/p1/dist/a.js"), 0o444);
            chmodSync(join(root, "packages/p1/dist/sub/b.js"), 0o444);
            expectNativeEqualsNode(root);
        });

        it("restores over a read-only directory like Node, with no old tree left behind", () => {
            expect.hasAssertions();

            const root = stored(["{projectRoot}/dist"]);
            const dist = join(root, "packages/p1/dist");

            writeFileSync(join(dist, "a.js"), "old");
            chmodSync(join(dist, "sub"), 0o555);
            counter += 1;

            const backup = join(paths.scratch, `backup-${String(counter)}`);

            copyTree(root, backup);

            try {
                // Node restores through the same native swap as the binary, which clears the read-only old tree.
                expect(runNode(root).task?.cacheStatus).toBe("HIT");

                const nodeLeft = leftovers(root);
                const nodeTree = tree(root, "packages/p1/dist");

                expect(nodeLeft).toStrictEqual([]);

                removeTree(root);
                copyTree(backup, root);

                const native = capture(binary as string, ["run", "build"], { cwd: root, env: nativeEnvironment() });

                expect(native.stdout).not.toContain(marker);
                expect(native.status).toBe(0);
                expect(tree(root, "packages/p1/dist")).toStrictEqual(nodeTree);
                expect(nodeTree).toStrictEqual(["packages/p1/dist/a.js 644 a", "packages/p1/dist/sub/b.js 644 b"]);
                expect(leftovers(root)).toStrictEqual([]);
            } finally {
                removeTree(backup);
                // A read-only directory left by a failed run would stop the suite from removing the scratch directory.
                spawnSync("chmod", ["-R", "u+rwX", root]);
            }
        });

        it("restores four projects whose outputs are inputs of their own projects, the fourth keyed after the first three", () => {
            expect.hasAssertions();

            const script = (name: string): string => `mkdir -p build && echo ${name} > build/out.js && ${RUN_LOG}`;
            const root = workspace({ p1: script("p1"), p2: script("p2"), p3: script("p3"), p4: script("p4") }, { "vis.config.ts": configOf({ outputs: ["{projectRoot}/build/**"] }) });

            // The first run keys each project without `build`, the second with it, the third hits.
            for (let run = 0; run < 3; run += 1) {
                runNode(root);
            }

            expect(runCount(root)).toBe(8);

            // Every output is gone: each task hits the entry of the first run, and its restore brings `build` back, which
            // is an input of the project the next run keys.
            for (const name of ["p1", "p2", "p3", "p4"]) {
                rmSync(join(root, `packages/${name}/build`), { recursive: true });
            }

            expectNativeEqualsNode(root, ["run", "build"], true);
            // And over trees that are all in place.
            expectNativeEqualsNode(root, ["run", "build"], true);
        });

        it("hands over two projects when one project is inside the other, and when an output is outside its own project", () => {
            expect.hasAssertions();

            const nested = workspace(
                { p1: SCRIPT },
                {
                    "packages/p1/inner/package.json": JSON.stringify({ name: "inner", scripts: { build: "mkdir -p dist && echo i > dist/i.js" }, version: "1.0.0" }),
                    "packages/p1/inner/src/index.ts": "export const value = 1;\n",
                    "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n  - "packages/*/inner"\n',
                    "vis.config.ts": configOf({ outputs: ["{projectRoot}/dist/**"] }),
                },
            );

            // A project inside another one is not a workspace the binary reads at all.
            runNode(nested);
            rmSync(join(nested, "packages/p1/dist"), { recursive: true });
            expectHandedOver(nested, "a `run` the binary cannot answer from the cache");

            const script = (name: string): string => `mkdir -p "$INIT_CWD/shared" && echo ${name} > "$INIT_CWD/shared/${name}.js"`;
            const outside = workspace({ p1: script("p1"), p2: script("p2") }, { "vis.config.ts": configOf({ outputs: ["shared/**"] }) });

            runNode(outside);
            rmSync(join(outside, "shared"), { recursive: true });
            expectHandedOver(outside, RESTORE_REASON);
        });
    });
});
