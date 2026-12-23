import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { stripVTControlCharacters } from "node:util";

import { join } from "@visulima/path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { runStaged } from "../../src/staged";
import { RunLockError } from "../../src/staged/errors";
import { acquireRunLock, busyMessage, runLockPath } from "../../src/staged/run-lock";

const addonEntry = fileURLToPath(new URL("../../index.js", import.meta.url));

const addonLoads = await import("#native").then(
    (native) => typeof (native as { tryAcquireRunLock?: unknown }).tryAcquireRunLock === "function",
    () => false,
);

const sh = (args: string[], cwd: string): string => execFileSync("git", args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();

const GIT_ENV_VARS = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_COMMON_DIR", "GIT_NAMESPACE", "GIT_PREFIX", "GIT_CEILING_DIRECTORIES"] as const;

const handle = (status: string, detail = "") => {
    return { detail, release: vi.fn(), status };
};

describe("acquireRunLock — failing open and waiting", () => {
    it("runs without the lock, with one warning, when the addon cannot be loaded", async () => {
        expect.assertions(3);

        const lock = await acquireRunLock("/repo/.git", {
            loadAddon: async () => {
                throw new Error("no binding for this platform");
            },
        });

        expect(lock.warning).toBe(`Cannot lock ${runLockPath("/repo/.git")} (the native addon is not available: no binding for this platform); running without the run lock.`);
        expect(lock.warning?.includes("\n")).toBe(false);
        expect(() => {
            lock.release();
        }).not.toThrow();
    });

    it("runs without the lock, with one warning, when the file system cannot lock", async () => {
        expect.assertions(2);

        const lock = await acquireRunLock("/repo/.git", { loadAddon: async () => { return { tryAcquireRunLock: () => handle("unsupported", "Operation not supported (os error 45)") }; } });

        expect(lock.warning).toBe(`Cannot lock ${runLockPath("/repo/.git")} (Operation not supported (os error 45)); running without the run lock.`);
        expect(lock.warning?.includes("\n")).toBe(false);
    });

    it("waits for a holder that ends within the wait and then holds the lock", async () => {
        expect.assertions(3);

        const attempts = [handle("busy"), handle("busy"), handle("acquired")];
        const tryAcquireRunLock = vi.fn(() => attempts.shift() as ReturnType<typeof handle>);
        const lock = await acquireRunLock("/repo/.git", { loadAddon: async () => { return { tryAcquireRunLock }; } });

        expect(lock.warning).toBeUndefined();
        expect(tryAcquireRunLock).toHaveBeenCalledTimes(3);

        lock.release();
        lock.release();

        // Only the handle that holds the lock is released.
        expect(vi.mocked(tryAcquireRunLock).mock.results.filter((result) => result.value.release.mock.calls.length > 0)).toHaveLength(1);
    });

    it("throws the one-line error when the lock stays held for the whole wait", async () => {
        expect.assertions(3);

        const started = Date.now();
        const error = await acquireRunLock("/repo/.git", { loadAddon: async () => { return { tryAcquireRunLock: () => handle("busy") }; }, waitMs: 150 }).catch((error_: unknown) => error_);

        expect(error).toBeInstanceOf(RunLockError);
        expect((error as Error).message).toBe(busyMessage(runLockPath("/repo/.git")));
        expect(Date.now() - started).toBeGreaterThanOrEqual(140);
    });
});

describe.skipIf(!addonLoads)("acquireRunLock and runStaged — the real lock", () => {
    let root: string;
    let gitDirectory: string;
    let saved: Record<string, string | undefined>;

    const stderr: string[] = [];

    beforeEach(() => {
        saved = {};

        for (const key of GIT_ENV_VARS) {
            saved[key] = process.env[key];
            Reflect.deleteProperty(process.env, key);
        }

        // eslint-disable-next-line sonarjs/pseudo-random -- temp-dir suffix in tests
        const directory = join(tmpdir(), `vis-staged-lock-${process.pid}-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`);

        mkdirSync(directory, { recursive: true });
        root = realpathSync.native(directory);

        sh(["init", "-q", "-b", "main"], root);
        sh(["config", "user.email", "test@example.com"], root);
        sh(["config", "user.name", "Vis Test"], root);
        sh(["config", "commit.gpgsign", "false"], root);
        sh(["config", "core.autocrlf", "false"], root);
        writeFileSync(join(root, "README.md"), "initial\n");
        sh(["add", "README.md"], root);
        sh(["commit", "-q", "-m", "chore: init"], root);
        gitDirectory = sh(["rev-parse", "--absolute-git-dir"], root);

        stderr.length = 0;
        vi.spyOn(process.stderr, "write").mockImplementation((chunk: string | Uint8Array) => {
            stderr.push(String(chunk));

            return true;
        });
    });

    afterEach(() => {
        vi.restoreAllMocks();
        rmSync(root, { force: true, recursive: true });

        for (const key of GIT_ENV_VARS) {
            if (saved[key] === undefined) {
                Reflect.deleteProperty(process.env, key);
            } else {
                process.env[key] = saved[key];
            }
        }
    });

    const stage = (name = "note.txt"): void => {
        writeFileSync(join(root, name), "hello\n");
        sh(["add", name], root);
    };

    const isFree = async (directory = gitDirectory): Promise<boolean> => {
        const lock = await acquireRunLock(directory, { waitMs: 0 }).catch(() => undefined);

        lock?.release();

        return lock !== undefined && lock.warning === undefined;
    };

    it("refuses a second holder after waiting about half a second", async () => {
        expect.assertions(4);

        const first = await acquireRunLock(gitDirectory);
        const started = Date.now();
        const error = await acquireRunLock(gitDirectory).catch((error_: unknown) => error_);
        const waited = Date.now() - started;

        expect(error).toBeInstanceOf(RunLockError);
        expect((error as Error).message).toBe(busyMessage(join(gitDirectory, "vis-staged.lock")));
        expect(waited).toBeGreaterThanOrEqual(450);
        expect(waited).toBeLessThan(3000);

        first.release();
    });

    it("lets a second run in when the first lets go during the wait", async () => {
        expect.assertions(1);

        const first = await acquireRunLock(gitDirectory);

        setTimeout(() => {
            first.release();
        }, 100);

        const second = await acquireRunLock(gitDirectory);

        expect(second.warning).toBeUndefined();

        second.release();
    });

    it("is not stopped by a lock file that a crashed run left behind", async () => {
        expect.assertions(1);

        writeFileSync(runLockPath(gitDirectory), "left behind");

        await expect(isFree()).resolves.toBe(true);
    });

    it("is released when the holder is killed", async () => {
        expect.assertions(3);

        const holder = spawn(
            process.execPath,
            [
                "--input-type=module",
                "-e",
                `import { tryAcquireRunLock } from ${JSON.stringify(`file://${addonEntry}`)};
                 const lock = tryAcquireRunLock(${JSON.stringify(runLockPath(gitDirectory))});
                 console.log(lock.status);
                 setInterval(() => {}, 1000);`,
            ],
            { stdio: ["ignore", "pipe", "inherit"] },
        );
        const ready = await new Promise<string>((resolve) => {
            holder.stdout.once("data", (data: Buffer) => {
                resolve(String(data).trim());
            });
        });

        expect(ready).toBe("acquired");
        await expect(isFree()).resolves.toBe(false);

        const exited = new Promise((resolve) => {
            holder.once("exit", resolve);
        });

        holder.kill("SIGKILL");
        await exited;

        await expect(isFree()).resolves.toBe(true);
    });

    it("does not block a run in a sibling worktree of the same repository", async () => {
        expect.assertions(4);

        const sibling = `${root}-sibling`;

        sh(["worktree", "add", "-q", "-b", "other", sibling], root);

        try {
            const siblingGitDirectory = sh(["rev-parse", "--absolute-git-dir"], sibling);

            expect(siblingGitDirectory).not.toBe(gitDirectory);

            const mainLock = await acquireRunLock(gitDirectory);

            writeFileSync(join(sibling, "other.txt"), "x\n");
            sh(["add", "other.txt"], sibling);

            const ran: string[] = [];
            const result = await runStaged({
                config: { "*.txt": { task: (files) => { ran.push(...files); }, title: "record" } },
                cwd: sibling,
                quiet: true,
                stash: false,
            });

            expect(result.success).toBe(true);
            expect(ran).toHaveLength(1);
            expect(stderr.join("")).not.toContain("vis staged");

            mainLock.release();
        } finally {
            rmSync(sibling, { force: true, recursive: true });
        }
    });

    describe(runStaged, () => {
        it("answers a run that finds the worktree locked with one line, no stack and a failed result", async () => {
            expect.assertions(4);

            stage();

            const holder = await acquireRunLock(gitDirectory);
            const ran = vi.fn();
            const result = await runStaged({ config: { "*.txt": { task: ran, title: "record" } }, cwd: root, quiet: true });

            expect(result.success).toBe(false);
            expect(ran).not.toHaveBeenCalled();
            // The renderer colours an error when the runner forces colour (CI sets FORCE_COLOR).
            expect(stripVTControlCharacters(stderr.join(""))).toBe(`${busyMessage(join(gitDirectory, "vis-staged.lock"))}\n`);
            // The run that holds the lock is untouched.
            await expect(isFree()).resolves.toBe(false);

            holder.release();
        });

        it("holds the lock for the whole run and lets go after a success", async () => {
            expect.assertions(3);

            stage();

            const seen: boolean[] = [];
            const result = await runStaged({
                config: {
                    "*.txt": {
                        task: async () => {
                            seen.push(await isFree());
                        },
                        title: "probe",
                    },
                },
                cwd: root,
                quiet: true,
            });

            expect(result.success).toBe(true);
            expect(seen).toStrictEqual([false]);
            await expect(isFree()).resolves.toBe(true);
        });

        it("lets go after a failed task", async () => {
            expect.assertions(2);

            stage();

            const result = await runStaged({
                config: {
                    "*.txt": {
                        task: () => {
                            throw new Error("the task failed");
                        },
                        title: "fail",
                    },
                },
                cwd: root,
                quiet: true,
            });

            expect(result.success).toBe(false);
            await expect(isFree()).resolves.toBe(true);
        });

        it("lets go when the run throws", async () => {
            expect.assertions(2);

            stage();

            // A config function that throws ends the run with the error rethrown, past the StagedError path.
            await expect(runStaged({ config: () => { throw new TypeError("config broke"); }, cwd: root, quiet: true })).rejects.toThrow("config broke");
            await expect(isFree()).resolves.toBe(true);
        });

        it.skipIf(process.platform === "win32")("does not leak the lock to the commands the run starts", async () => {
            expect.assertions(3);

            stage();

            const probe = join(root, "probe.cjs");
            const lockFile = runLockPath(gitDirectory);

            writeFileSync(
                probe,
                `const fs = require("node:fs");
                 const lock = fs.statSync(${JSON.stringify(lockFile)});
                 const leaked = [];
                 for (let fd = 3; fd < 256; fd++) {
                     try { const s = fs.fstatSync(fd); if (s.ino === lock.ino && s.dev === lock.dev) leaked.push(fd); } catch {}
                 }
                 fs.writeFileSync(${JSON.stringify(join(root, "leaked.txt"))}, JSON.stringify(leaked));`,
            );

            const result = await runStaged({ config: { "*.txt": `node ${probe}` }, cwd: root, quiet: true });

            expect(result.success).toBe(true);
            expect(existsSync(join(root, "leaked.txt"))).toBe(true);
            expect(statSync(join(root, "leaked.txt")).size).toBe(2);
        });
    });
});
