import { execFileSync, spawn } from "node:child_process";

import { x } from "tinyexec";
import { afterEach, describe, expect, it } from "vitest";

import { TaskProcessGroups } from "../../src/staged/tasks/process-group";
import { isAlive, sleep, waitFor } from "./helpers/process-tree";

const isWindows = process.platform === "win32";

const spawned: number[] = [];

/** A detached leader that starts one plain child and prints its pid; `ignoreTerm` makes both ignore SIGTERM. */
const startTree = async (ignoreTerm: boolean): Promise<{ grandchild: number; leader: number }> => {
    const ignore = ignoreTerm ? "process.on('SIGTERM', () => {});" : "";
    const source = [
        "const { spawn } = require('node:child_process');",
        ignore,
        `const child = spawn(process.execPath, ['-e', ${JSON.stringify(`${ignore} setInterval(() => {}, 1000)`)}], { stdio: 'ignore' });`,
        "console.log(String(child.pid));",
        "setInterval(() => {}, 1000);",
    ].join("\n");

    const child = spawn(process.execPath, ["-e", source], { detached: true, stdio: ["ignore", "pipe", "ignore"] });
    const leader = child.pid as number;
    const grandchild = await new Promise<number>((resolve) => {
        child.stdout.once("data", (chunk: Buffer) => {
            resolve(Number(chunk.toString().trim()));
        });
    });

    child.unref();
    spawned.push(leader, grandchild);
    // Give the grandchild time to install its SIGTERM handler.
    await sleep(150);

    return { grandchild, leader };
};

afterEach(() => {
    for (const pid of spawned.splice(0)) {
        try {
            process.kill(pid, "SIGKILL");
        } catch {
            // Already gone.
        }
    }
});

describe.skipIf(isWindows)("tinyexec", () => {
    it("passes `detached` through to spawn, which makes the task the leader of its own process group", async () => {
        expect.assertions(2);

        const detached = x(process.execPath, ["-e", "setTimeout(() => {}, 1500)"], { nodeOptions: { detached: true, stdio: ["ignore", "pipe", "pipe"] } });
        const attached = x(process.execPath, ["-e", "setTimeout(() => {}, 1500)"], { nodeOptions: { stdio: ["ignore", "pipe", "pipe"] } });
        const groupOf = (pid: number | undefined): number => Number(execFileSync("ps", ["-o", "pgid=", "-p", String(pid)], { encoding: "utf8" }).trim());

        await waitFor(() => detached.pid !== undefined && attached.pid !== undefined);

        expect(groupOf(detached.pid)).toBe(detached.pid);
        expect(groupOf(attached.pid)).not.toBe(attached.pid);

        detached.kill();
        attached.kill();
        await Promise.all([detached, attached]);
    });
});

describe.skipIf(isWindows)(TaskProcessGroups, () => {
    it("ends the leader and its grandchild with one terminate", async () => {
        expect.assertions(3);

        const groups = new TaskProcessGroups({ graceMs: 1000 });
        const { grandchild, leader } = await startTree(false);

        groups.track(leader);
        await groups.terminate(leader);

        expect(isAlive(leader)).toBe(false);
        expect(isAlive(grandchild)).toBe(false);
        expect(groups.size).toBe(0);
    });

    it("sends SIGKILL after the grace period to a group that ignores SIGTERM", async () => {
        expect.assertions(4);

        const groups = new TaskProcessGroups({ graceMs: 300 });
        const { grandchild, leader } = await startTree(true);
        const started = Date.now();

        groups.track(leader);

        const termination = groups.terminate(leader);

        await sleep(100);

        expect(isAlive(grandchild)).toBe(true);

        await termination;

        expect(Date.now() - started).toBeGreaterThanOrEqual(280);
        expect(isAlive(leader)).toBe(false);
        expect(isAlive(grandchild)).toBe(false);
    });

    it("hands the same termination to a second caller instead of signalling the leader again", async () => {
        expect.assertions(1);

        const groups = new TaskProcessGroups({ graceMs: 1000 });
        const { leader } = await startTree(false);

        groups.track(leader);

        expect(groups.terminate(leader)).toBe(groups.terminate(leader, "SIGKILL"));

        await groups.terminate(leader);
    });

    it("keeps a group whose leader closed while a member is still running, and forgets an empty one", async () => {
        expect.assertions(3);

        const groups = new TaskProcessGroups({ graceMs: 1000 });
        const { grandchild, leader } = await startTree(false);

        groups.track(leader);
        // The leader goes away on its own; the grandchild stays in the group.
        process.kill(leader, "SIGKILL");
        await waitFor(() => !isAlive(leader));
        groups.settle(leader);

        expect(groups.size).toBe(1);

        await groups.terminateAll();

        expect(isAlive(grandchild)).toBe(false);
        expect(groups.size).toBe(0);
    });

    it("ends a group that is tracked after terminateAll, so a late spawn cannot escape a cancel", async () => {
        expect.assertions(1);

        const groups = new TaskProcessGroups({ graceMs: 1000 });
        const { leader } = await startTree(false);

        await groups.terminateAll("SIGTERM");
        groups.track(leader);
        await groups.terminateAll();

        expect(isAlive(leader)).toBe(false);
    });

    it("kills every group synchronously with SIGKILL", async () => {
        expect.assertions(2);

        const groups = new TaskProcessGroups({ graceMs: 1000 });
        const { grandchild, leader } = await startTree(true);

        groups.track(leader);
        groups.killAllSync();

        await waitFor(() => !isAlive(leader) && !isAlive(grandchild), 1000);

        expect(isAlive(grandchild)).toBe(false);
        expect(groups.size).toBe(0);
    });

    it("leaves groups alone on clear, which is what a successful run does", async () => {
        expect.assertions(2);

        const groups = new TaskProcessGroups();
        const { leader } = await startTree(false);

        groups.track(leader);
        groups.clear();
        await groups.terminateAll();

        expect(isAlive(leader)).toBe(true);
        expect(groups.size).toBe(0);
    });
});

describe("taskProcessGroups on Windows", () => {
    it("does not detach tasks, and ends the tree of the leader with taskkill /T /F", async () => {
        expect.assertions(4);

        const calls: string[][] = [];
        const groups = new TaskProcessGroups({
            platform: "win32",
            taskkill: (args) => {
                calls.push(args);
            },
        });

        expect(groups.usesProcessGroups).toBe(false);

        groups.track(4242);
        await groups.terminate(4242, "SIGTERM");

        expect(calls).toStrictEqual([["/T", "/F", "/PID", "4242"]]);

        groups.track(4343);
        groups.killAllSync();

        expect(calls.at(-1)).toStrictEqual(["/T", "/F", "/PID", "4343"]);
        expect(groups.size).toBe(0);
    });
});
