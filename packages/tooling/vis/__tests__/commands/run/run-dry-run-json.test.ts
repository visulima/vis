import { mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { delimiter as pathDelimiter } from "node:path";

import { join } from "@visulima/path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import runExecute from "../../../src/commands/run/handler";
import { routeLogsToStderr } from "../../../src/commands/run/run-dry-run";
import { cleanupTemporaryDirectory, createTemporaryDirectory } from "../../test-helpers";

interface PlanTask {
    cache: string | null;
    cacheable: boolean;
    command: string | null;
    dependencies: string[];
    hash: string | null;
    id: string;
    project: string;
    target: string;
    traced: boolean;
}

interface Plan {
    persistentTasks: unknown[];
    roots: string[];
    tasks: PlanTask[];
}

interface LastRunSummary {
    tasks: { hash?: string; taskId: string }[];
}

const makeLogger = (): {
    infoCalls: unknown[][];
    logger: { debug: (...args: unknown[]) => void; error: (...args: unknown[]) => void; info: (...args: unknown[]) => void; warn: (...args: unknown[]) => void };
} => {
    const infoCalls: unknown[][] = [];

    return {
        infoCalls,
        logger: {
            debug: () => undefined,
            error: () => undefined,
            info: (...args) => infoCalls.push(args),
            warn: () => undefined,
        },
    };
};

/** Every file under `directory` with its size and mtime, so a before/after comparison catches any write. */
const snapshotTree = (directory: string, base = directory): string[] => {
    const entries: string[] = [];

    for (const name of readdirSync(directory).sort()) {
        const path = join(directory, name);
        const stats = statSync(path);

        entries.push(`${path.slice(base.length)}:${stats.isDirectory() ? "dir" : `${String(stats.size)}:${String(stats.mtimeMs)}`}`);

        if (stats.isDirectory()) {
            entries.push(...snapshotTree(path, base));
        }
    }

    return entries;
};

// `@my/app` depends on `@my/lib` through `^build`, so the plan is lib then app.
const seedWorkspace = (workspaceRoot: string): void => {
    writeFileSync(join(workspaceRoot, "pnpm-workspace.yaml"), "packages:\n  - 'packages/*'\n");
    writeFileSync(join(workspaceRoot, "package.json"), JSON.stringify({ name: "root" }));

    const appDir = join(workspaceRoot, "packages", "app");
    const libDir = join(workspaceRoot, "packages", "lib");

    mkdirSync(appDir, { recursive: true });
    mkdirSync(libDir, { recursive: true });

    writeFileSync(join(appDir, "package.json"), JSON.stringify({ dependencies: { "@my/lib": "*" }, name: "@my/app", scripts: { build: "echo app" } }));
    writeFileSync(join(appDir, "project.json"), JSON.stringify({ targets: { build: { command: "echo app", dependsOn: ["^build"], outputs: [] } } }));

    writeFileSync(join(libDir, "package.json"), JSON.stringify({ name: "@my/lib", scripts: { build: "echo lib" } }));
    writeFileSync(join(libDir, "project.json"), JSON.stringify({ targets: { build: { command: "echo lib", outputs: [] } } }));
};

describe("vis run --dry-run --json", () => {
    let workspaceRoot: string;
    let originalPath: string | undefined;

    const invoke = async (argument: string[], options: Record<string, unknown>, logger: ReturnType<typeof makeLogger>["logger"]): Promise<void> => {
        await runExecute({
            argument,
            logger,
            options: { cache: true, parallel: 1, skipToolchain: true, ...options },
            runtime: {} as never,
            visConfig: undefined,
            workspaceRoot,
        } as never);
    };

    /** Runs the dry run with stdout captured and returns what was written there. */
    const dryRunJson = async (options: Record<string, unknown> = {}, argument = ["build"]): Promise<{ infoCalls: unknown[][]; stdout: string }> => {
        const chunks: string[] = [];
        const spy = vi.spyOn(process.stdout, "write").mockImplementation((chunk: string | Uint8Array) => {
            chunks.push(String(chunk));

            return true;
        });
        const { infoCalls, logger } = makeLogger();

        try {
            await invoke(argument, { dryRun: true, json: true, ...options }, logger);
        } finally {
            spy.mockRestore();
        }

        return { infoCalls, stdout: chunks.join("") };
    };

    beforeEach(() => {
        workspaceRoot = createTemporaryDirectory("vis-run-dry-json-");
        originalPath = process.env["PATH"];

        const binDir = join(workspaceRoot, "bin");

        mkdirSync(binDir, { recursive: true });
        process.env["PATH"] = `${binDir}${pathDelimiter}${process.env["PATH"] ?? ""}`;

        seedWorkspace(workspaceRoot);
    });

    afterEach(() => {
        vi.restoreAllMocks();

        if (originalPath === undefined) {
            delete process.env["PATH"];
        } else {
            process.env["PATH"] = originalPath;
        }

        cleanupTemporaryDirectory(workspaceRoot);
    });

    it("lists tasks dependencies-first with command, dependency edges and a miss on a cold cache", async () => {
        expect.assertions(8);

        const { infoCalls, stdout } = await dryRunJson();
        const plan = JSON.parse(stdout) as Plan;

        expect(plan.tasks.map((task) => task.id)).toStrictEqual(["@my/lib:build", "@my/app:build"]);
        expect(plan.roots).toContain("@my/app:build");

        const [lib, app] = plan.tasks as [PlanTask, PlanTask];

        expect(app.dependencies).toStrictEqual(["@my/lib:build"]);
        expect(lib.dependencies).toStrictEqual([]);
        expect(app).toMatchObject({ cache: "miss", cacheable: true, command: "echo app", project: "@my/app", target: "build", traced: false });
        expect(lib.cache).toBe("miss");
        expect(lib.hash).toMatch(/^[\da-f]+$/);
        // Human text stays off the plan's channel.
        expect(infoCalls).toStrictEqual([]);
    });

    it("reports a hit for a task that already ran, with the hash the real run stored", async () => {
        expect.assertions(5);

        const { logger } = makeLogger();

        await invoke(["@my/lib:build"], {}, logger);

        const summary = JSON.parse(readFileSync(join(workspaceRoot, ".vis", "last-summary.json"), "utf8")) as LastRunSummary;
        const recordedHash = summary.tasks.find((task) => task.taskId === "@my/lib:build")?.hash;
        const { stdout } = await dryRunJson();
        const plan = JSON.parse(stdout) as Plan;
        const lib = plan.tasks.find((task) => task.id === "@my/lib:build");
        const app = plan.tasks.find((task) => task.id === "@my/app:build");

        expect(recordedHash).toBeDefined();
        expect(lib?.cache).toBe("hit");
        expect(lib?.hash).toBe(recordedHash);
        expect(app?.cache).toBe("miss");
        expect(app?.hash).not.toBe(lib?.hash);
    });

    it("writes nothing: no cache directory on a fresh workspace and no change after a warm run", async () => {
        expect.assertions(4);

        const before = snapshotTree(workspaceRoot);

        await dryRunJson();

        expect(snapshotTree(workspaceRoot)).toStrictEqual(before);
        expect(() => readFileSync(join(workspaceRoot, ".vis", "last-summary.json"))).toThrow(/ENOENT/);

        const { logger } = makeLogger();

        await invoke(["build"], {}, logger);

        const warm = snapshotTree(workspaceRoot);

        const { stdout } = await dryRunJson();

        expect(snapshotTree(workspaceRoot)).toStrictEqual(warm);
        expect(JSON.parse(stdout)).toMatchObject({ tasks: [{ cache: "hit" }, { cache: "hit" }] });
    });

    it("keeps the hash but reports unknown for a local miss when a remote cache is configured", async () => {
        expect.assertions(3);

        const saved = { api: process.env["TURBO_API"], team: process.env["TURBO_TEAM"], token: process.env["TURBO_TOKEN"] };

        process.env["TURBO_API"] = "http://127.0.0.1:9";
        process.env["TURBO_TEAM"] = "team";
        process.env["TURBO_TOKEN"] = "token";

        try {
            const { stdout } = await dryRunJson();
            const [lib] = (JSON.parse(stdout) as Plan).tasks;

            expect(lib?.cache).toBe("unknown");
            expect(lib?.hash).toMatch(/^[\da-f]+$/);
            expect(() => readFileSync(join(workspaceRoot, ".vis", "last-summary.json"))).toThrow(/ENOENT/);
        } finally {
            for (const [key, name] of [["api", "TURBO_API"], ["team", "TURBO_TEAM"], ["token", "TURBO_TOKEN"]] as const) {
                if (saved[key] === undefined) {
                    delete process.env[name];
                } else {
                    process.env[name] = saved[key];
                }
            }
        }
    });

    it("prints only the JSON document on stdout, indented with --pretty", async () => {
        expect.assertions(3);

        const { stdout: compact } = await dryRunJson();
        const { stdout: pretty } = await dryRunJson({ pretty: true });

        expect(compact.trimEnd().split("\n")).toHaveLength(1);
        expect(pretty.trimEnd().split("\n").length).toBeGreaterThan(1);
        expect(JSON.parse(pretty)).toStrictEqual(JSON.parse(compact));
    });

    it("accepts --format=json as the long form of --json", async () => {
        expect.assertions(1);

        const { stdout } = await dryRunJson({ format: "json", json: false });
        const plan = JSON.parse(stdout) as Plan;

        expect(plan.tasks).toHaveLength(2);
    });

    it("routes informational log calls to stderr and leaves warn and error alone", () => {
        expect.assertions(4);

        const written: string[] = [];
        const stderr = vi.spyOn(process.stderr, "write").mockImplementation((chunk: string | Uint8Array) => {
            written.push(String(chunk));

            return true;
        });
        const stdout = vi.spyOn(process.stdout, "write");
        const { infoCalls, logger } = makeLogger();
        const routed = routeLogsToStderr(logger as never) as unknown as typeof logger;

        routed.info("planning", 2);
        routed.warn("careful");

        expect(written).toStrictEqual(["planning 2\n"]);
        expect(stdout).not.toHaveBeenCalled();
        expect(infoCalls).toStrictEqual([]);
        expect(stderr).toHaveBeenCalledTimes(1);
    });

    it("leaves the text plan unchanged", async () => {
        expect.assertions(3);

        const { infoCalls, logger } = makeLogger();

        await invoke(["build"], { dryRun: true }, logger);

        const text = infoCalls.map((call) => call.join(" ")).join("\n");

        expect(text).toContain("Execution plan (2 task(s), 1 root(s)):");
        expect(text).toContain("    @my/lib:build");
        expect(text).toContain("  @my/app:build");
    });

    it("rejects the JSON flags without --dry-run, and an unknown format", async () => {
        expect.assertions(4);

        const { logger } = makeLogger();

        await expect(invoke(["build"], { json: true }, logger)).rejects.toThrow("--json only applies to the plan printed by --dry-run");
        await expect(invoke(["build"], { pretty: true }, logger)).rejects.toThrow("--pretty only applies");
        await expect(invoke(["build"], { dryRun: true, format: "yaml" }, logger)).rejects.toThrow('--format must be one of: text, json (got "yaml")');
        await expect(invoke(["build"], { dryRun: true, pretty: true }, logger)).rejects.toThrow("--pretty only applies with --json");
    });
});
