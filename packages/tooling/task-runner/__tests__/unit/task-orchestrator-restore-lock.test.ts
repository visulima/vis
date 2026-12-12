import { mkdir, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { RestoreOutcome } from "../../src/cache";
import { Cache } from "../../src/cache";
import { EmptyLifeCycle } from "../../src/life-cycle";
import { InProcessTaskHasher } from "../../src/task-hasher";
import { TaskOrchestrator } from "../../src/task-orchestrator";
import { TaskScheduler } from "../../src/task-scheduler";
import type { ProjectGraph, Task, TaskExecutor, TaskGraph } from "../../src/types";

/** A cache whose restore answers what a test says, so no native lock has to be held. */
class ScriptedCache extends Cache {
    public restores = 0;

    public puts = 0;

    public outcome: RestoreOutcome = { status: "restored" };

    public override async restoreOutputsDetailed(...arguments_: Parameters<Cache["restoreOutputsDetailed"]>): Promise<RestoreOutcome> {
        this.restores += 1;

        // The real restore still runs, so a restored outcome leaves the tree as the entry holds it.
        return this.outcome.status === "restored" ? super.restoreOutputsDetailed(...arguments_) : this.outcome;
    }

    public override async put(...arguments_: Parameters<Cache["put"]>): Promise<void> {
        this.puts += 1;

        return super.put(...arguments_);
    }
}

const task = (): Task => {
    return {
        id: "app:build",
        outputs: [],
        overrides: {},
        projectRoot: "packages/app",
        target: { project: "app", target: "build" },
    };
};

describe("a cache hit whose restore cannot take its locks", () => {
    let workspaceRoot: string;

    beforeEach(async () => {
        // eslint-disable-next-line sonarjs/pseudo-random
        workspaceRoot = join(tmpdir(), `orch-restore-lock-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`);

        await mkdir(join(workspaceRoot, "packages/app/src"), { recursive: true });
        await writeFile(join(workspaceRoot, "packages/app/src/index.ts"), "const x = 1;");
    });

    afterEach(async () => {
        await rm(workspaceRoot, { force: true, recursive: true });
    });

    const run = async (cache: Cache, executor: TaskExecutor, options: { autoFingerprint?: boolean; satisfied?: boolean; throwingNotice?: boolean } = {}) => {
        const subject: Task = { ...task(), ...(options.satisfied ? { satisfied: true } : {}) };
        const taskGraph: TaskGraph = { dependencies: { [subject.id]: [] }, roots: [subject.id], tasks: { [subject.id]: subject } };
        const projectGraph: ProjectGraph = {
            dependencies: { app: [] },
            nodes: { app: { data: { root: "packages/app" }, name: "app", type: "application" } },
        };
        const skipped: [string, string][] = [];
        const refused: [string, string][] = [];
        const lifeCycle = new EmptyLifeCycle();

        lifeCycle.printRestoreRefused = (refusedTask, reason) => {
            refused.push([refusedTask.id, reason]);

            if (options.throwingNotice) {
                throw new Error("renderer failed");
            }
        };

        lifeCycle.printRestoreSkipped = (skippedTask, reason) => {
            skipped.push([skippedTask.id, reason]);

            if (options.throwingNotice) {
                throw new Error("renderer failed");
            }
        };

        const orchestrator = new TaskOrchestrator({
            autoFingerprint: options.autoFingerprint,
            cache,
            lifeCycle,
            scheduler: new TaskScheduler(taskGraph, projectGraph, 1),
            taskExecutor: executor,
            taskGraph,
            taskHasher: new InProcessTaskHasher({ projects: { app: { root: "packages/app" } }, workspaceRoot }),
            workspaceRoot,
        });
        const results = await orchestrator.run();

        return { refused, result: results.get(subject.id), skipped };
    };

    const executions = () => {
        const executor = vi.fn<TaskExecutor>(async () => {
            return { code: 0, terminalOutput: "built" };
        });

        return executor;
    };

    /** Runs the task once, so that the cache holds its entry. */
    const seed = async (cache: ScriptedCache, options: { autoFingerprint?: boolean } = {}) => {
        const executor = executions();

        await run(cache, executor, options);

        expect(executor).toHaveBeenCalledTimes(1);

        cache.puts = 0;
        cache.restores = 0;
    };

    it("runs the task instead, does not store over the entry, and says why once", async () => {
        expect.hasAssertions();

        const cache = new ScriptedCache({ workspaceRoot });

        await seed(cache);

        cache.outcome = { busy: true, message: "another restore of these outputs holds a lock", refused: false, stage: "lock", status: "failed" };

        const executor = executions();
        const { result, skipped } = await run(cache, executor);

        expect(executor).toHaveBeenCalledTimes(1);
        expect(cache.restores).toBe(1);
        expect(result?.status).toBe("success");
        expect(result?.terminalOutput).toBe("built");
        expect(cache.puts).toBe(0);
        expect(skipped).toStrictEqual([["app:build", "another restore of these outputs holds a lock"]]);

        // The entry is as it was: the next run, with a restore that works, is a hit.
        cache.outcome = { status: "restored" };

        const again = executions();
        const second = await run(cache, again);

        expect(again).not.toHaveBeenCalled();
        expect(second.result?.status).toBe("local-cache");
    });

    it("keeps the result of the task when the notice throws", async () => {
        expect.hasAssertions();

        const cache = new ScriptedCache({ workspaceRoot });

        await seed(cache);

        cache.outcome = { busy: true, message: "another restore of these outputs holds a lock", refused: false, stage: "lock", status: "failed" };

        const executor = executions();
        const { result, skipped } = await run(cache, executor, { throwingNotice: true });

        expect(executor).toHaveBeenCalledTimes(1);
        expect(skipped).toHaveLength(1);
        expect(result?.status).toBe("success");
        expect(result?.terminalOutput).toBe("built");
    });

    it.each<[string, RestoreOutcome]>([
        ["entry", { busy: false, message: "the entry is unusable", refused: false, stage: "entry", status: "failed" }],
        ["workspace", { busy: false, message: "a swap step failed", refused: false, stage: "workspace", status: "failed" }],
    ])("keeps the hit when the failure is of the %s class", async (_stage, outcome) => {
        expect.hasAssertions();

        const cache = new ScriptedCache({ workspaceRoot });

        await seed(cache);

        cache.outcome = outcome;

        const executor = executions();
        const { refused, result, skipped } = await run(cache, executor);

        expect(executor).not.toHaveBeenCalled();
        expect(result?.status).toBe("local-cache-kept-existing");
        expect(result?.terminalOutput).toBe("built");
        expect(skipped).toStrictEqual([]);
        // Only a refusal says anything: an entry or a swap that failed keeps the hit silently.
        expect(refused).toStrictEqual([]);
        expect(cache.puts).toBe(0);
    });

    it("replays the hit and says that its outputs were not restored when the restore was refused", async () => {
        expect.hasAssertions();

        const cache = new ScriptedCache({ workspaceRoot });

        await seed(cache);

        const reason = "/ws/packages/app/dist is reached through /ws/packages/app, which leads outside the workspace to /outside";

        cache.outcome = { busy: false, message: reason, refused: true, stage: "workspace", status: "failed" };

        const executor = executions();
        const { refused, result, skipped } = await run(cache, executor);

        expect(executor).not.toHaveBeenCalled();
        expect(result?.status).toBe("local-cache-kept-existing");
        expect(result?.terminalOutput).toBe("built");
        expect(refused).toStrictEqual([["app:build", reason]]);
        expect(skipped).toStrictEqual([]);
        expect(cache.puts).toBe(0);
    });

    it("keeps the hit when the notice of a refused restore throws", async () => {
        expect.hasAssertions();

        const cache = new ScriptedCache({ workspaceRoot });

        await seed(cache);

        cache.outcome = { busy: false, message: "a link leaves the workspace", refused: true, stage: "workspace", status: "failed" };

        const executor = executions();
        const { refused, result } = await run(cache, executor, { throwingNotice: true });

        expect(executor).not.toHaveBeenCalled();
        expect(refused).toHaveLength(1);
        expect(result?.status).toBe("local-cache-kept-existing");
        expect(result?.terminalOutput).toBe("built");
    });

    it("does not restore for a satisfied task, and does not run it", async () => {
        expect.hasAssertions();

        const cache = new ScriptedCache({ workspaceRoot });

        await seed(cache);

        cache.outcome = { busy: true, message: "a lock", refused: false, stage: "lock", status: "failed" };

        const executor = executions();
        const { result, skipped } = await run(cache, executor, { satisfied: true });

        expect(cache.restores).toBe(0);
        expect(executor).not.toHaveBeenCalled();
        expect(result?.status).toBe("local-cache-kept-existing");
        expect(skipped).toStrictEqual([]);
    });

    it("runs a fingerprinted task instead, without indexing or storing", async () => {
        expect.hasAssertions();

        const cache = new ScriptedCache({ workspaceRoot });

        await seed(cache, { autoFingerprint: true });

        cache.outcome = { busy: true, message: "another restore of these outputs holds a lock", refused: false, stage: "lock", status: "failed" };

        const executor = executions();
        const { result, skipped } = await run(cache, executor, { autoFingerprint: true });

        expect(executor).toHaveBeenCalledTimes(1);
        expect(result?.status).toBe("success");
        expect(cache.puts).toBe(0);
        expect(skipped).toStrictEqual([["app:build", "another restore of these outputs holds a lock"]]);

        // The entry and its index are as they were: the next run, with a restore that works, is a hit.
        cache.outcome = { status: "restored" };

        const again = executions();
        const second = await run(cache, again, { autoFingerprint: true });

        expect(again).not.toHaveBeenCalled();
        expect(second.result?.status).toBe("local-cache");
    });
});
