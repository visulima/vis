import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

import { RunLockError } from "./errors";

/** The file inside the git directory that carries the lock. Same name as the native `vis staged`, so the two exclude each other. */
const LOCK_FILE = "vis-staged.lock";

/** How long a run waits for another that is about to end before it gives up. */
const WAIT_MS = 500;

const POLL_MS = 20;

/** The part of the native addon's `RunLock` handle that this module uses. */
interface NativeRunLock {
    readonly detail: string;
    release: () => void;
    readonly status: string;
}

interface NativeRunLockApi {
    tryAcquireRunLock: (path: string) => NativeRunLock;
}

export interface RunLock {
    /** True when this run holds the lock. Only then may it read or write the recovery state of the worktree. */
    readonly held: boolean;
    /** Lets go of the lock. Safe to call twice (the addon's handle is), and a no-op when the run goes on without one. */
    release: () => void;
    /** A line to show, when the run goes on without the lock. */
    readonly warning?: string;
}

export interface AcquireRunLockOptions {
    /** Loads the native addon. Replaceable for tests. */
    readonly loadAddon?: () => Promise<NativeRunLockApi>;
    readonly waitMs?: number;
}

const loadNativeAddon = async (): Promise<NativeRunLockApi> => {
    const native = (await import("#native")) as unknown as Partial<NativeRunLockApi>;

    if (typeof native.tryAcquireRunLock !== "function") {
        throw new TypeError("the native addon is older than this vis");
    }

    return native as NativeRunLockApi;
};

const NO_LOCK = { held: false, release: () => {} } as const;

/** The path of the lock file of a git directory. */
export const runLockPath = (gitDirectory: string): string => join(gitDirectory, LOCK_FILE);

/** The one-line error of a run that found the lock held. */
export const busyMessage = (path: string): string => `Another \`vis staged\` is running in this worktree (lock file ${path}). Wait for it to finish, then run again.`;

/**
 * Takes the exclusive run lock of a worktree: an OS file lock on `&lt;git-dir>/vis-staged.lock`, which the kernel drops
 * when the process ends, so a crash leaves nothing stale. Waits up to 500 ms for a run that is about to end, then throws
 * {@link RunLockError}.
 *
 * Fails open: a missing or unloadable addon, or a file system that cannot lock, gives a handle that holds nothing and a
 * `warning` to show. A commit is never refused for that.
 *
 * The caller keeps the handle for the whole run and releases it on every way out.
 */
export const acquireRunLock = async (gitDirectory: string, options: AcquireRunLockOptions = {}): Promise<RunLock> => {
    const path = runLockPath(gitDirectory);
    let api: NativeRunLockApi;

    try {
        api = await (options.loadAddon ?? loadNativeAddon)();
    } catch (error) {
        return { ...NO_LOCK, warning: `Cannot lock ${path} (the native addon is not available: ${error instanceof Error ? error.message : String(error)}); running without the run lock.` };
    }

    const deadline = Date.now() + (options.waitMs ?? WAIT_MS);

    for (;;) {
        let attempt: NativeRunLock;

        try {
            attempt = api.tryAcquireRunLock(path);
        } catch (error) {
            return { ...NO_LOCK, warning: `Cannot lock ${path} (${error instanceof Error ? error.message : String(error)}); running without the run lock.` };
        }

        if (attempt.status === "acquired") {
            return {
                held: true,
                release: () => {
                    attempt.release();
                },
            };
        }

        if (attempt.status !== "busy") {
            return { ...NO_LOCK, warning: `Cannot lock ${path} (${attempt.detail}); running without the run lock.` };
        }

        const left = deadline - Date.now();

        if (left <= 0) {
            throw new RunLockError(busyMessage(path));
        }

        await sleep(Math.min(POLL_MS, left));
    }
};
