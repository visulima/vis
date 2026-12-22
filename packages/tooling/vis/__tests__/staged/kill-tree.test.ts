import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";

import { join } from "@visulima/path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { runStaged } from "../../src/staged";
import {
    createRepoWithStagedFiles,
    failAfterCommand,
    git,
    isAlive,
    isolateGitEnvironment,
    leaderCommand,
    readPid,
    sleep,
    waitFor,
    writeTaskScripts,
} from "./helpers/process-tree";

// Process groups are a unix feature; Windows ends the tree with `taskkill /T` (see process-group.test.ts).
const isWindows = process.platform === "win32";

describe.skipIf(isWindows)("runStaged — ends the whole process tree of its tasks", () => {
    let root: string;
    let restoreGitEnvironment: () => void;
    const spawnedPids: number[] = [];

    beforeEach(() => {
        restoreGitEnvironment = isolateGitEnvironment();
        root = createRepoWithStagedFiles();
    });

    afterEach(() => {
        // A failing assertion must not leave a stray `setInterval` process behind to keep the worker alive.
        for (const pid of spawnedPids.splice(0)) {
            try {
                process.kill(pid, "SIGKILL");
            } catch {
                // Already gone.
            }
        }

        rmSync(root, { force: true, recursive: true });
        restoreGitEnvironment();
    });

    /** A task directory the leader writes its pid files into. */
    const taskDirectory = (name: string): string => {
        const directory = join(root, name);

        mkdirSync(directory, { recursive: true });

        return directory;
    };

    const grandchildOf = async (directory: string): Promise<number> => {
        // `grandchild.ready` is written once the grandchild has installed its signal handlers.
        await waitFor(() => existsSync(join(directory, "grandchild.ready")) && existsSync(join(directory, "leader.pid")));

        const pid = readPid(join(directory, "grandchild.pid"));

        spawnedPids.push(pid, readPid(join(directory, "leader.pid")));

        return pid;
    };

    /** Calls the handlers `runStaged` registered for `signal`, without delivering it to the vitest worker. */
    const interruptListenersFor = (signal: NodeJS.Signals): { fire: () => void; registered: () => number } => {
        const before = new Set(process.listeners(signal));
        const added = (): ((received: NodeJS.Signals) => void)[] => process.listeners(signal).filter((listener) => !before.has(listener)) as ((received: NodeJS.Signals) => void)[];

        return {
            fire: () => {
                const [handler, ...rest] = added();

                if (handler === undefined || rest.length > 0) {
                    throw new Error(`Expected exactly one new ${signal} handler, found ${String(rest.length + (handler === undefined ? 0 : 1))}.`);
                }

                handler(signal);
            },
            registered: () => added().length,
        };
    };

    it("kills a grandchild when another task fails and cancels it", async () => {
        expect.assertions(3);

        const { fail, leader } = writeTaskScripts(root);
        const directory = taskDirectory("a");

        const result = await runStaged({
            config: {
                "a.txt": leaderCommand(leader, directory, "wait", root),
                "b.txt": failAfterCommand(fail, join(directory, "grandchild.ready")),
            },
            cwd: root,
            stash: false,
        });

        const grandchild = await grandchildOf(directory);

        expect(result.success).toBe(false);
        expect(result.failedCommands).toHaveLength(1);
        // Dead by the time `runStaged` returns, not eventually.
        expect(isAlive(grandchild)).toBe(false);
    });

    it("kills a grandchild a failed task left behind, before the rollback", async () => {
        expect.assertions(3);

        const { leader } = writeTaskScripts(root);
        const directory = taskDirectory("a");

        writeFileSync(join(root, "a.txt"), "touched\nunstaged\n");

        const result = await runStaged({
            config: { "a.txt": leaderCommand(leader, directory, "leave-writer", root) },
            cwd: root,
            revert: true,
            stash: true,
        });

        await grandchildOf(directory);
        // Long enough for a writer that survived to overwrite the restored file.
        await sleep(300);

        expect(result.success).toBe(false);
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("touched\nunstaged\n");
        expect(git(["status", "--porcelain", "a.txt"], root)).toContain("a.txt");
    });

    it("leaves what a successful task started alone", async () => {
        expect.assertions(2);

        const { leader } = writeTaskScripts(root);
        const directory = taskDirectory("a");

        const result = await runStaged({
            config: { "a.txt": leaderCommand(leader, directory, "leave-ok", root) },
            cwd: root,
            stash: false,
        });

        const grandchild = await grandchildOf(directory);

        expect(result.success).toBe(true);
        expect(isAlive(grandchild)).toBe(true);
    });

    describe("first signal", () => {
        it.each(["SIGINT", "SIGTERM", "SIGHUP"] as const)("forwards %s to the group, kills the grandchild and restores state", async (signal) => {
            expect.assertions(4);

            const { leader } = writeTaskScripts(root);
            const directory = taskDirectory("a");
            const interrupt = interruptListenersFor(signal);

            const run = runStaged({
                config: { "a.txt": leaderCommand(leader, directory, "wait", root) },
                cwd: root,
                revert: true,
                stash: true,
            });

            const grandchild = await grandchildOf(directory);

            await waitFor(() => interrupt.registered() > 0);
            interrupt.fire();

            const result = await run;

            expect(result.success).toBe(false);
            expect(isAlive(grandchild)).toBe(false);
            // The leader saw the signal the terminal would have delivered, not a generic SIGTERM.
            expect(readFileSync(join(directory, signal === "SIGTERM" ? "sigterm.txt" : "signal.txt"), "utf8")).toBe(signal);
            expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("touched\n");
        });

        it("kills the group even with --continue-on-error, which does not abort in-flight tasks on its own", async () => {
            expect.assertions(2);

            const { leader } = writeTaskScripts(root);
            const directory = taskDirectory("a");
            const interrupt = interruptListenersFor("SIGINT");

            const run = runStaged({
                config: { "a.txt": leaderCommand(leader, directory, "wait", root) },
                continueOnError: true,
                cwd: root,
                stash: false,
            });

            const grandchild = await grandchildOf(directory);

            await waitFor(() => interrupt.registered() > 0);
            interrupt.fire();

            const result = await run;

            expect(result.success).toBe(false);
            expect(isAlive(grandchild)).toBe(false);
        });
    });

    describe("second signal", () => {
        it("kills every group at once, without waiting for the grace period, and re-raises the signal", async () => {
            expect.assertions(4);

            const { leader } = writeTaskScripts(root);
            const directory = taskDirectory("a");
            const interrupt = interruptListenersFor("SIGINT");
            const realKill = process.kill.bind(process);
            const raised: unknown[][] = [];
            const kill = vi.spyOn(process, "kill").mockImplementation(((pid: number, signal?: NodeJS.Signals | number) => {
                if (pid === process.pid && signal !== 0) {
                    raised.push([pid, signal]);

                    return true;
                }

                return realKill(pid, signal);
            }) as typeof process.kill);

            try {
                const run = runStaged({
                    config: { "a.txt": leaderCommand(leader, directory, "stubborn", root) },
                    cwd: root,
                    stash: false,
                });

                const grandchild = await grandchildOf(directory);

                await waitFor(() => interrupt.registered() > 0);
                // The first one asks politely; a stubborn leader and grandchild ignore it.
                interrupt.fire();
                await sleep(100);

                expect(isAlive(grandchild)).toBe(true);

                interrupt.fire();

                await waitFor(() => !isAlive(grandchild), 1000);

                expect(raised).toStrictEqual([[process.pid, "SIGINT"]]);
                expect(interrupt.registered()).toBe(0);

                const result = await run;

                expect(result.success).toBe(false);
            } finally {
                kill.mockRestore();
            }
        });
    });

    describe("--force-kill", () => {
        it("sends SIGKILL to the whole group, so a task that ignores SIGTERM is gone at once", async () => {
            expect.assertions(4);

            const { fail, leader } = writeTaskScripts(root);
            const directory = taskDirectory("a");

            const result = await runStaged({
                config: {
                    "a.txt": leaderCommand(leader, directory, "stubborn", root),
                    "b.txt": failAfterCommand(fail, join(directory, "grandchild.ready")),
                },
                cwd: root,
                killSignal: "SIGKILL",
                stash: false,
            });

            const grandchild = await grandchildOf(directory);

            expect(result.success).toBe(false);
            expect(isAlive(grandchild)).toBe(false);
            expect(isAlive(readPid(join(directory, "leader.pid")))).toBe(false);
            expect(existsSync(join(directory, "sigterm.txt"))).toBe(false);
        });
    });

    describe("grace period", () => {
        it("escalates to SIGKILL for a group that ignores SIGTERM", async () => {
            expect.assertions(3);

            const { fail, leader } = writeTaskScripts(root);
            const directory = taskDirectory("a");

            const result = await runStaged({
                config: {
                    "a.txt": leaderCommand(leader, directory, "stubborn", root),
                    "b.txt": failAfterCommand(fail, join(directory, "grandchild.ready")),
                },
                cwd: root,
                stash: false,
            });

            const grandchild = await grandchildOf(directory);

            expect(result.success).toBe(false);
            // The leader got its SIGTERM first (and ignored it) …
            expect(readFileSync(join(directory, "sigterm.txt"), "utf8")).toBe("SIGTERM");
            // … and the group is gone once `runStaged` returned.
            expect(isAlive(grandchild)).toBe(false);
        });
    });
});
