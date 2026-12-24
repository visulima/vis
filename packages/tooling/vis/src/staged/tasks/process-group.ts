import { spawnSync } from "node:child_process";

/**
 * How long a task's process group gets between the polite signal and `SIGKILL`.
 * Two seconds is enough for a linter or formatter to flush and exit, and short
 * enough that a Ctrl+C on a pre-commit run does not feel stuck.
 */
const GROUP_KILL_GRACE_MS = 2000;

const POLL_INTERVAL_MS = 25;

/** How long to wait for a group that was just sent `SIGKILL` to disappear from the process table. */
const KILL_SETTLE_MS = 250;

export interface TaskProcessGroupsOptions {
    /** Grace between the polite signal and `SIGKILL`. Defaults to {@link GROUP_KILL_GRACE_MS}. */
    readonly graceMs?: number;
    /** Called with the group id of every task as it is spawned, where tasks have groups of their own (not on Windows). */
    readonly onTrack?: (pid: number) => void;
    /** Platform to act for. Defaults to `process.platform`; tests set it to exercise the Windows branch. */
    readonly platform?: NodeJS.Platform;
    /** Runs `taskkill` with the given arguments. Defaults to a synchronous spawn. */
    readonly taskkill?: (args: string[]) => void;
}

const defaultTaskkill = (args: string[]): void => {
    spawnSync("taskkill", args, { stdio: "ignore", timeout: 10_000, windowsHide: true });
};

/** True while the process group `pid` leads still has a member (a zombie that nobody reaped yet counts). */
const groupExists = (pid: number): boolean => {
    try {
        process.kill(-pid, 0);

        return true;
    } catch {
        return false;
    }
};

const delay = async (ms: number): Promise<void> =>
    new Promise((resolve) => {
        setTimeout(resolve, ms);
    });

const waitUntilGone = async (pid: number, timeoutMs: number): Promise<boolean> => {
    const deadline = Date.now() + timeoutMs;

    while (groupExists(pid)) {
        if (Date.now() >= deadline) {
            return false;
        }

        await delay(POLL_INTERVAL_MS);
    }

    return true;
};

/**
 * Tracks the process group of every task a staged run spawns, so that every way
 * out of the run (a cancel, a signal, an error) can end the whole tree, not just
 * the direct child.
 *
 * On unix each task is spawned with `detached: true`, which makes it the leader
 * of its own session and process group; `kill(-pid)` then reaches the leader and
 * everything it forked (a package-manager wrapper, `sh -c`, type-checker workers).
 * A descendant that calls `setsid()` or `setpgid()` itself leaves the group and
 * is out of reach. On Windows there are no groups, so `taskkill /T /F` walks the
 * tree of the live leader instead.
 *
 * A group is tracked from spawn until its leader has closed with nothing left in
 * the group, so a leader that exits while a grandchild keeps running stays
 * tracked and can still be killed before the working tree is rolled back.
 */
export class TaskProcessGroups {
    readonly #entries = new Set<number>();

    readonly #graceMs: number;

    readonly #onTrack: ((pid: number) => void) | undefined;

    readonly #platform: NodeJS.Platform;

    #sealSignal: NodeJS.Signals | undefined;

    readonly #taskkill: (args: string[]) => void;

    readonly #terminating = new Map<number, Promise<void>>();

    public constructor(options: TaskProcessGroupsOptions = {}) {
        this.#graceMs = options.graceMs ?? GROUP_KILL_GRACE_MS;
        this.#onTrack = options.onTrack;
        this.#platform = options.platform ?? process.platform;
        this.#taskkill = options.taskkill ?? defaultTaskkill;
    }

    /** True when tasks must be spawned `detached` so each one gets its own process group. */
    public get usesProcessGroups(): boolean {
        return this.#platform !== "win32";
    }

    /** Number of groups still tracked. */
    public get size(): number {
        return this.#entries.size;
    }

    /**
     * Starts tracking the group led by `pid`. Once the tracker was sealed by
     * {@link terminateAll}, a late spawn is ended straight away instead.
     */
    public track(pid: number): void {
        this.#entries.add(pid);

        if (this.usesProcessGroups) {
            this.#onTrack?.(pid);
        }

        if (this.#sealSignal !== undefined) {
            // eslint-disable-next-line no-void -- awaited by whoever calls `terminateAll` next; it never rejects
            void this.terminate(pid, this.#sealSignal);
        }
    }

    /** Called once the leader has closed: stops tracking a group that is empty, keeps one that still has members. */
    public settle(pid: number): void {
        if (this.#terminating.has(pid)) {
            return;
        }

        if (this.#platform === "win32" || !groupExists(pid)) {
            this.#entries.delete(pid);
        }
    }

    /** Forgets every group without signalling any of them: the run succeeded and what tasks left behind is theirs. */
    public clear(): void {
        this.#entries.clear();
    }

    /**
     * Sends `signal` to the whole group, then `SIGKILL` once the grace period
     * ran out and the group is still there. Calling it again while a termination
     * is under way returns that one, so the leader never gets a second signal.
     */
    public terminate(pid: number, signal: NodeJS.Signals = "SIGTERM"): Promise<void> {
        const inFlight = this.#terminating.get(pid);

        if (inFlight !== undefined) {
            return inFlight;
        }

        if (!this.#entries.has(pid)) {
            return Promise.resolve();
        }

        const termination = this.#terminate(pid, signal).finally(() => {
            this.#entries.delete(pid);
            this.#terminating.delete(pid);
        });

        this.#terminating.set(pid, termination);

        return termination;
    }

    /**
     * Terminates every tracked group and seals the tracker, so a task that is
     * about to spawn is ended as well. Resolves once every group is gone.
     */
    public async terminateAll(signal: NodeJS.Signals = "SIGTERM"): Promise<void> {
        this.#sealSignal ??= signal;

        await Promise.all([...this.#entries].map(async (pid) => this.terminate(pid, signal)));
    }

    /**
     * `SIGKILL`s every tracked group synchronously. For the second Ctrl+C, where
     * the process is about to re-raise the signal and die: nothing may be left
     * running once it has, and there is no time for a grace period.
     */
    public killAllSync(): void {
        this.#sealSignal = "SIGKILL";

        for (const pid of this.#entries) {
            this.#send(pid, "SIGKILL");
        }

        this.#entries.clear();
    }

    async #terminate(pid: number, signal: NodeJS.Signals): Promise<void> {
        if (!this.#send(pid, signal) || this.#platform === "win32") {
            return;
        }

        if (signal !== "SIGKILL") {
            if (await waitUntilGone(pid, this.#graceMs)) {
                return;
            }

            this.#send(pid, "SIGKILL");
        }

        // A killed process counts as gone once it is reaped, which takes a moment. Do not wait for a zombie nobody reaps.
        await waitUntilGone(pid, KILL_SETTLE_MS);
    }

    /** Returns false when there was nothing left to signal. */
    #send(pid: number, signal: NodeJS.Signals): boolean {
        if (this.#platform === "win32") {
            // `taskkill` has no gentle form that reaches a console-less tree; `/F` ends it, `/T` takes the children along.
            this.#taskkill(["/T", "/F", "/PID", String(pid)]);

            return true;
        }

        try {
            process.kill(-pid, signal);

            return true;
        } catch {
            // ESRCH: the group is empty. EPERM: only zombies left. Either way there is nothing to kill.
            return false;
        }
    }
}
