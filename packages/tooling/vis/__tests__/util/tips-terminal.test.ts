import { rmSync } from "node:fs";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The module reads its state directory when it is imported, so the path is fixed before the import.
const state = vi.hoisted(() => {
    return { directory: `${process.env["TMPDIR"] ?? "/tmp"}/vis-tips-terminal-${process.pid}` };
});

vi.mock(import("is-in-ci"), () => {
    return { default: false };
});

vi.mock(import("../../src/util/vis-paths"), () => ({ getVisStateDir: () => state.directory } as never));

const { showTip } = await import("../../src/util/tips");

describe("showTip and the terminal", () => {
    let stderrSpy: ReturnType<typeof vi.spyOn>;
    const isTTY = Object.getOwnPropertyDescriptor(process.stderr, "isTTY");

    beforeEach(() => {
        rmSync(state.directory, { force: true, recursive: true });
        stderrSpy = vi.spyOn(process.stderr, "write").mockReturnValue(true);
        vi.spyOn(Math, "random").mockReturnValue(0);
        delete process.env.VIS_CLI_TEST;
    });

    afterEach(() => {
        vi.restoreAllMocks();

        if (isTTY === undefined) {
            delete (process.stderr as { isTTY?: boolean }).isTTY;
        } else {
            Object.defineProperty(process.stderr, "isTTY", isTTY);
        }

        rmSync(state.directory, { force: true, recursive: true });
    });

    it("prints a tip to a terminal", () => {
        expect.assertions(1);

        Object.defineProperty(process.stderr, "isTTY", { configurable: true, value: true });

        showTip({ args: [], command: "run", success: true });

        expect(stderrSpy).toHaveBeenCalledWith(expect.stringContaining("tip: "));
    });

    it("prints no tip when stderr is piped or redirected, and does not start the cooldown", () => {
        expect.assertions(2);

        Object.defineProperty(process.stderr, "isTTY", { configurable: true, value: false });

        showTip({ args: [], command: "run", success: true });

        expect(stderrSpy).not.toHaveBeenCalled();

        // The skipped call left no state behind: the next call at a terminal still shows a tip.
        Object.defineProperty(process.stderr, "isTTY", { configurable: true, value: true });

        showTip({ args: [], command: "run", success: true });

        expect(stderrSpy).toHaveBeenCalledWith(expect.stringContaining("tip: "));
    });
});
