import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { formatHeartbeatElapsed, HeartbeatMonitor, resolveHeartbeatSeconds } from "../../src/task/heartbeat";

describe("task/resolveHeartbeatSeconds", () => {
    it("prefers the flag, then the config, then the 120 second default", () => {
        expect.assertions(3);

        expect(resolveHeartbeatSeconds(30, 60)).toBe(30);
        expect(resolveHeartbeatSeconds(undefined, 60)).toBe(60);
        expect(resolveHeartbeatSeconds(undefined, undefined)).toBe(120);
    });

    it("treats 0 as disabled and rejects negative or non-finite values", () => {
        expect.assertions(3);

        expect(resolveHeartbeatSeconds(0, 60)).toBe(0);
        expect(() => resolveHeartbeatSeconds(-1, undefined)).toThrow("Heartbeat interval must be a number of seconds");
        expect(() => resolveHeartbeatSeconds(Number.NaN, undefined)).toThrow("Use 0 to disable");
    });
});

describe("task/formatHeartbeatElapsed", () => {
    it("renders seconds, minutes and hours", () => {
        expect.assertions(4);

        expect(formatHeartbeatElapsed(42_000)).toBe("42s");
        expect(formatHeartbeatElapsed(5 * 60_000)).toBe("5m");
        expect(formatHeartbeatElapsed(3_900_000)).toBe("1h5m");
        expect(formatHeartbeatElapsed(-5)).toBe("0s");
    });
});

describe("task/HeartbeatMonitor", () => {
    let clock: number;
    let lines: string[];
    const now = (): number => clock;
    const write = (line: string): void => {
        lines.push(line);
    };

    beforeEach(() => {
        clock = 0;
        lines = [];
    });

    it("prints a line only for a task silent for the whole interval", () => {
        expect.assertions(2);

        const monitor = new HeartbeatMonitor({ now, seconds: 60, write });

        monitor.taskStarted("web:build");
        monitor.taskStarted("api:test");

        clock = 30_000;
        monitor.taskOutput("api:test");

        clock = 60_000;
        monitor.tick();

        expect(lines).toEqual(["still running: web:build, 1m"]);

        clock = 5 * 60_000;
        monitor.tick();

        expect(lines).toEqual(["still running: web:build, 1m", "still running: web:build, 5m", "still running: api:test, 5m"]);
    });

    it("drops a task once it finishes", () => {
        expect.assertions(1);

        const monitor = new HeartbeatMonitor({ now, seconds: 60, write });

        monitor.taskStarted("web:build");
        monitor.taskFinished("web:build");

        clock = 10 * 60_000;
        monitor.tick();

        expect(lines).toEqual([]);
    });

    it("is disabled with 0 seconds and never starts a timer", () => {
        expect.assertions(2);

        vi.useFakeTimers();

        try {
            const monitor = new HeartbeatMonitor({ now, seconds: 0, write });

            monitor.taskStarted("web:build");
            monitor.start();

            expect(monitor.enabled).toBe(false);

            vi.advanceTimersByTime(10 * 60_000);

            expect(lines).toEqual([]);
        } finally {
            vi.useRealTimers();
        }
    });

    describe("timer", () => {
        beforeEach(() => {
            vi.useFakeTimers();
        });

        afterEach(() => {
            vi.useRealTimers();
        });

        it("ticks on the interval until stop() is called", () => {
            expect.assertions(2);

            // Fake timers drive the clock too, so `now` follows the advancing time.
            const monitor = new HeartbeatMonitor({ now: () => Date.now(), seconds: 2, write });

            monitor.taskStarted("web:test");
            monitor.start();

            vi.advanceTimersByTime(5000);

            expect(lines.length).toBeGreaterThan(0);

            monitor.stop();
            const countAfterStop = lines.length;

            vi.advanceTimersByTime(10_000);

            expect(lines).toHaveLength(countAfterStop);
        });
    });
});
