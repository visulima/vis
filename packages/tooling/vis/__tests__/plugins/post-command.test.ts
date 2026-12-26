import { afterEach, describe, expect, it, vi } from "vitest";

import postCommandPlugin, { runPostCommand } from "../../src/plugins/post-command";
import { showMcpPromote } from "../../src/util/mcp-promote";
import { showSponsorNotice } from "../../src/util/sponsor";
import { showTip } from "../../src/util/tips";

vi.mock(import("../../src/util/mcp-promote"), () => {
    return { showMcpPromote: vi.fn() };
});
vi.mock(import("../../src/util/sponsor"), () => {
    return { showSponsorNotice: vi.fn() };
});
vi.mock(import("../../src/util/tips"), () => {
    return { showTip: vi.fn() };
});

const runAfterCommand = async (effectiveArgs?: string[]) => {
    const upgradeCheck = vi.fn();
    const plugin = postCommandPlugin(upgradeCheck, effectiveArgs);

    await plugin.afterCommand?.({ visConfig: undefined, workspaceRoot: "/work/app" } as never, undefined);

    return upgradeCheck;
};

describe("post-command plugin", () => {
    const originalArgv = process.argv;

    afterEach(() => {
        process.argv = originalArgv;
        vi.clearAllMocks();
    });

    it("hands the hooks the command that ran when it is not the one on the command line", async () => {
        expect.assertions(3);

        // `vis cache` runs as `vis help cache`, so the `help` opt-outs have to apply to it.
        process.argv = ["node", "vis", "cache"];

        await runAfterCommand(["help", "cache"]);

        expect(showMcpPromote).toHaveBeenCalledWith(expect.objectContaining({ command: "help" }));
        expect(showTip).toHaveBeenCalledWith(expect.objectContaining({ args: ["help", "cache"], command: "help" }));
        expect(showMcpPromote).toHaveBeenCalledTimes(1);
    });

    it("reads the command line when no other arguments are given", async () => {
        expect.assertions(1);

        process.argv = ["node", "vis", "status"];

        await runAfterCommand();

        expect(showMcpPromote).toHaveBeenCalledWith(expect.objectContaining({ command: "status" }));
    });

    it("leaves the tip, the sponsor line and the promo out when asked, and keeps the upgrade notice", async () => {
        expect.assertions(4);

        const upgradeCheck = vi.fn();

        await runPostCommand({ args: ["run", "build"], skipHints: true, success: true, visConfig: undefined, workspaceRoot: "/work/app" }, upgradeCheck);

        expect(upgradeCheck).toHaveBeenCalledTimes(1);
        expect(showTip).not.toHaveBeenCalled();
        expect(showSponsorNotice).not.toHaveBeenCalled();
        expect(showMcpPromote).not.toHaveBeenCalled();
    });

    it("lets a failing hook reach the caller, unless the caller isolates them, and then runs the others", async () => {
        expect.assertions(4);

        const input = { args: ["run", "build"], success: true, visConfig: {}, workspaceRoot: "/work/app" };

        vi.mocked(showTip).mockImplementation(() => {
            throw new Error("broken state");
        });

        await expect(runPostCommand(input)).rejects.toThrow("broken state");

        vi.clearAllMocks();
        vi.mocked(showTip).mockImplementation(() => {
            throw new Error("broken state");
        });

        await expect(runPostCommand(input, undefined, { isolate: true })).resolves.toBeUndefined();

        expect(showSponsorNotice).toHaveBeenCalledTimes(1);
        expect(showMcpPromote).toHaveBeenCalledTimes(1);

        vi.mocked(showTip).mockReset();
    });

    it("takes whether a config exists from the caller when the config was not loaded", async () => {
        expect.assertions(2);

        await runPostCommand({ args: ["run", "build"], hasVisConfig: true, success: true, visConfig: undefined, workspaceRoot: "/work/app" });

        expect(showTip).toHaveBeenLastCalledWith(expect.objectContaining({ hasVisConfig: true }));

        await runPostCommand({ args: ["run", "build"], success: true, visConfig: undefined, workspaceRoot: "/work/app" });

        expect(showTip).toHaveBeenLastCalledWith(expect.objectContaining({ hasVisConfig: false }));
    });
});
