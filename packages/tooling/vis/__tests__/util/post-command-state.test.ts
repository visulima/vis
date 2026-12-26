import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock(import("is-in-ci"), () => {
    return { default: false };
});

/**
 * The notices keep their rate limits in `~/.vis/state/*.json`, and the paths are fixed when each module is loaded:
 * every test here gives the process a home of its own and loads the modules afterwards.
 */
describe("the state the notices after a command keep", () => {
    const originalHome = process.env["HOME"];
    const originalIsTty = process.stderr.isTTY;
    let home: string;
    let state: string;
    let stderr: ReturnType<typeof vi.spyOn>;

    beforeEach(() => {
        home = mkdtempSync(join(tmpdir(), "vis-state-"));
        state = join(home, ".vis", "state");
        mkdirSync(state, { recursive: true });
        process.env["HOME"] = home;
        delete process.env["VIS_CLI_TEST"];
        delete process.env["VIS_NO_UPDATE_CHECK"];
        process.stderr.isTTY = true;
        stderr = vi.spyOn(process.stderr, "write").mockReturnValue(true);
        vi.resetModules();
    });

    afterEach(() => {
        stderr.mockRestore();
        process.stderr.isTTY = originalIsTty;
        process.env["HOME"] = originalHome;
        vi.unstubAllGlobals();
        rmSync(home, { force: true, recursive: true });
    });

    it.each([["tips.json"], ["sponsor.json"], ["mcp-promote.json"]])("treats %s that holds `null` or a shape it does not write as no state at all", async (file) => {
        expect.assertions(4);

        const { showTip } = await import("../../src/util/tips");
        const { showSponsorNotice } = await import("../../src/util/sponsor");
        const { showMcpPromote } = await import("../../src/util/mcp-promote");

        for (const text of ["null", "[]", "{}", "42"]) {
            writeFileSync(join(state, file), text);

            // A file the notices cannot use must not stop the command that follows from ending quietly.
            expect(() => {
                showTip({ args: ["run", "build"], command: "run", success: true });
                showSponsorNotice({ success: true });
                showMcpPromote({ command: "run", success: true });
            }).not.toThrow();
        }
    });

    it("waits for the registry in a process that only prints the notices, and prints what it learns", async () => {
        expect.assertions(4);

        const fetched = vi.fn(async (_url: string, init: { signal: AbortSignal }) => {
            await new Promise((resolve) => {
                setTimeout(resolve, 30);
            });

            return { json: async () => { return { version: "99.0.0" }; }, ok: true, signal: init.signal };
        });

        vi.stubGlobal("fetch", fetched);

        const { startUpgradeCheck } = await import("../../src/util/upgrade-check");
        const check = startUpgradeCheck("1.0.0", "run", { settleQuery: true });

        await check?.();

        expect(fetched).toHaveBeenCalledTimes(1);
        // The request has a deadline that covers the body as well.
        expect(fetched.mock.calls[0]?.[1].signal).toBeInstanceOf(AbortSignal);
        expect(stderr.mock.calls.map(([text]) => String(text)).join("")).toContain("99.0.0");
        expect(JSON.parse(readFileSync(join(state, "upgrade-check.json"), "utf8"))).toMatchObject({ latestVersion: "99.0.0" });
    });

    it("notes a query that failed, so that the next day's runs do not repeat it, and says nothing", async () => {
        expect.assertions(3);

        const before = { lastNoticeAt: 5, lastQueryAt: 1, latestVersion: "1.0.0" };

        writeFileSync(join(state, "upgrade-check.json"), JSON.stringify(before));
        vi.stubGlobal("fetch", async () => {
            throw new Error("offline");
        });

        const { startUpgradeCheck } = await import("../../src/util/upgrade-check");
        const started = Date.now();

        await startUpgradeCheck("1.0.0", "run", { settleQuery: true })?.();

        const after = JSON.parse(readFileSync(join(state, "upgrade-check.json"), "utf8"));

        expect(after).toMatchObject({ lastNoticeAt: 5, latestVersion: "1.0.0" });
        expect(after.lastQueryAt).toBeGreaterThanOrEqual(started);
        expect(stderr).not.toHaveBeenCalled();
    });

    it("does not wait for the registry in a command that overlaps the query with its own work", async () => {
        expect.assertions(2);

        vi.stubGlobal("fetch", () => new Promise(() => {}));

        const { startUpgradeCheck } = await import("../../src/util/upgrade-check");

        // The query never ends, and the callback does: it shows what the cache holds, which is nothing here.
        await startUpgradeCheck("1.0.0", "run")?.();

        expect(stderr).not.toHaveBeenCalled();
        expect(() => readFileSync(join(state, "upgrade-check.json"), "utf8")).toThrow(/ENOENT/u);
    });
});
