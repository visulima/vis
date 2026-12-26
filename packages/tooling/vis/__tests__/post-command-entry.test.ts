import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { loadVisConfig } from "../src/config/config";
import { runPostCommand } from "../src/plugins/post-command";
import { runPostCommandEntry } from "../src/post-command-entry";
import { mcpPromoteIsDue } from "../src/util/mcp-promote";
import { sponsorNoticeIsDue } from "../src/util/sponsor";
import { startUpgradeCheck } from "../src/util/upgrade-check";

vi.mock(import("../src/config/config"), () => {
    return { loadVisConfig: vi.fn() };
});
vi.mock(import("../src/plugins/post-command"), () => {
    return { runPostCommand: vi.fn() };
});
vi.mock(import("../src/util/mcp-promote"), () => {
    return { mcpPromoteIsDue: vi.fn() };
});
vi.mock(import("../src/util/package-version"), () => {
    return { default: () => "1.2.3" };
});
vi.mock(import("../src/util/sponsor"), () => {
    return { sponsorNoticeIsDue: vi.fn() };
});
vi.mock(import("../src/util/upgrade-check"), () => {
    return { startUpgradeCheck: vi.fn(() => "the upgrade check" as never) };
});

describe("the internal entry the native binary starts after a terminal run", () => {
    const originalArgv = process.argv;
    const originalIsTty = process.stderr.isTTY;
    const originalCliTest = process.env["VIS_CLI_TEST"];

    beforeEach(() => {
        delete process.env["VIS_CLI_TEST"];
        process.stderr.isTTY = true;
        process.argv = ["node", "vis", "__post-command"];
        vi.mocked(sponsorNoticeIsDue).mockReturnValue(false);
        vi.mocked(mcpPromoteIsDue).mockReturnValue(false);
    });

    afterEach(() => {
        process.argv = originalArgv;
        process.stderr.isTTY = originalIsTty;

        if (originalCliTest === undefined) {
            delete process.env["VIS_CLI_TEST"];
        } else {
            process.env["VIS_CLI_TEST"] = originalCliTest;
        }

        vi.clearAllMocks();
    });

    it("runs the hooks of Node's after-command step with the status and the arguments it is given", async () => {
        expect.assertions(5);

        await runPostCommandEntry(["0", "run", "build", "--no-cache"]);

        expect(runPostCommand).toHaveBeenCalledWith(
            expect.objectContaining({ args: ["run", "build", "--no-cache"], hasVisConfig: true, skipHints: false, success: true, workspaceRoot: process.cwd() }),
            "the upgrade check",
            { isolate: true },
        );
        // The opt-outs that read `process.argv` (`--silent`, `--json`) see the arguments of the run.
        expect(process.argv.slice(2)).toStrictEqual(["run", "build", "--no-cache"]);
        // The registry query is awaited here, where there is no command for it to overlap with.
        expect(startUpgradeCheck).toHaveBeenCalledWith("1.2.3", "run", { settleQuery: true });
        // Nothing the config could switch off is due, so it is not loaded.
        expect(loadVisConfig).not.toHaveBeenCalled();

        await runPostCommandEntry(["1", "run", "build"]);

        expect(runPostCommand).toHaveBeenLastCalledWith(expect.objectContaining({ success: false }), "the upgrade check", { isolate: true });
    });

    it.each([
        ["a notice that the sponsor line is due", sponsorNoticeIsDue],
        ["a promo that is due", mcpPromoteIsDue],
    ])("loads the config only when %s", async (_name, due) => {
        expect.assertions(2);

        vi.mocked(due).mockReturnValue(true);
        vi.mocked(loadVisConfig).mockResolvedValue({ sponsor: { enabled: false } });

        await runPostCommandEntry(["0", "run", "build"]);

        expect(loadVisConfig).toHaveBeenCalledWith(process.cwd());
        expect(runPostCommand).toHaveBeenCalledWith(expect.objectContaining({ skipHints: false, visConfig: { sponsor: { enabled: false } } }), expect.anything(), expect.anything());
    });

    it("prints no tip, sponsor line or promo when the config it needs cannot be loaded", async () => {
        expect.assertions(1);

        vi.mocked(sponsorNoticeIsDue).mockReturnValue(true);
        vi.mocked(loadVisConfig).mockRejectedValue(new Error("broken config"));

        await runPostCommandEntry(["0", "run", "build"]);

        expect(runPostCommand).toHaveBeenCalledWith(expect.objectContaining({ skipHints: true, visConfig: undefined }), expect.anything(), expect.anything());
    });

    it.each([
        ["no arguments", []],
        ["a status that is no number", ["x", "run", "build"]],
        ["a status with a sign", ["-1", "run", "build"]],
        ["a status with a leading zero", ["01", "run", "build"]],
        ["a status above 255", ["256", "run", "build"]],
        ["a command that is not `run`", ["0", "install"]],
        ["a status and nothing else", ["0"]],
    ])("does nothing for %s", async (_name, argv) => {
        expect.assertions(2);

        await runPostCommandEntry(argv);

        expect(runPostCommand).not.toHaveBeenCalled();
        expect(startUpgradeCheck).not.toHaveBeenCalled();
    });

    it("does nothing without a terminal for the notices or where Node prints none", async () => {
        expect.assertions(2);

        process.stderr.isTTY = false;

        await runPostCommandEntry(["0", "run", "build"]);

        process.stderr.isTTY = true;
        process.env["VIS_CLI_TEST"] = "1";

        await runPostCommandEntry(["0", "run", "build"]);

        expect(runPostCommand).not.toHaveBeenCalled();
        expect(startUpgradeCheck).not.toHaveBeenCalled();
    });
});
