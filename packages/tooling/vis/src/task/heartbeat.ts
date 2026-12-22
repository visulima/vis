import { VisUserError } from "../errors/vis-user-error";

/** Silence, in seconds, after which a running task gets a `still running` line. */
export const DEFAULT_HEARTBEAT_SECONDS = 120;

/**
 * Resolves the heartbeat interval: the `--heartbeat` flag, then `run.heartbeat` from vis.config, then the default.
 * `0` disables the heartbeat.
 */
export const resolveHeartbeatSeconds = (flag: number | undefined, configured: number | undefined): number => {
    const value = flag ?? configured ?? DEFAULT_HEARTBEAT_SECONDS;

    if (!Number.isFinite(value) || value < 0) {
        throw new VisUserError(`Heartbeat interval must be a number of seconds, 0 or more (got ${String(value)}). Use 0 to disable the heartbeat.`);
    }

    return value;
};

/** `59s`, `5m`, `1h5m`: the shape of the heartbeat's elapsed-time column. */
export const formatHeartbeatElapsed = (ms: number): string => {
    const totalSeconds = Math.floor(Math.max(0, ms) / 1000);

    if (totalSeconds < 60) {
        return `${String(totalSeconds)}s`;
    }

    const totalMinutes = Math.floor(totalSeconds / 60);

    if (totalMinutes < 60) {
        return `${String(totalMinutes)}m`;
    }

    return `${String(Math.floor(totalMinutes / 60))}h${String(totalMinutes % 60)}m`;
};

interface RunningEntry {
    lastOutputAt: number;
    readonly startedAt: number;
}

/**
 * Prints `still running: project:target, elapsed` for each running task that has produced no
 * output for the interval. Output activity comes from the executor's stdout/stderr chunks.
 *
 * The timer is unref'd, so a heartbeat never keeps the process alive, and the clock and writer are
 * injected so the behaviour can be tested without real time.
 */
export class HeartbeatMonitor {
    readonly #intervalMs: number;

    readonly #now: () => number;

    readonly #write: (line: string) => void;

    readonly #running = new Map<string, RunningEntry>();

    #timer: ReturnType<typeof setInterval> | undefined;

    public constructor({ now = Date.now, seconds, write }: { now?: () => number; seconds: number; write: (line: string) => void }) {
        this.#intervalMs = seconds * 1000;
        this.#now = now;
        this.#write = write;
    }

    public get enabled(): boolean {
        return this.#intervalMs > 0;
    }

    public taskStarted(id: string): void {
        const now = this.#now();

        this.#running.set(id, { lastOutputAt: now, startedAt: now });
    }

    public taskOutput(id: string): void {
        const entry = this.#running.get(id);

        if (entry) {
            entry.lastOutputAt = this.#now();
        }
    }

    public taskFinished(id: string): void {
        this.#running.delete(id);
    }

    public start(): void {
        if (!this.enabled || this.#timer !== undefined) {
            return;
        }

        this.#timer = setInterval(() => {
            this.tick();
        }, this.#intervalMs);
        this.#timer.unref?.();
    }

    public stop(): void {
        if (this.#timer !== undefined) {
            clearInterval(this.#timer);
            this.#timer = undefined;
        }

        this.#running.clear();
    }

    /** Emits one line per running task silent for at least the interval. Exposed for tests; the timer calls it. */
    public tick(): void {
        const now = this.#now();

        for (const [id, entry] of this.#running.entries()) {
            if (now - entry.lastOutputAt >= this.#intervalMs) {
                this.#write(`still running: ${id}, ${formatHeartbeatElapsed(now - entry.startedAt)}`);
            }
        }
    }
}
