import type { Plugin } from "@visulima/cerebro";
import { isAccessibleSync } from "@visulima/fs";
import { join } from "@visulima/path";

import type { VisConfig } from "../config/types";
import { showMcpPromote } from "../util/mcp-promote";
import { showSponsorNotice } from "../util/sponsor";
import { showTip } from "../util/tips";

/** What the after-command hooks need to know about the command that ran. */
interface PostCommandInput {
    /** The arguments of the command that ran. */
    args: string[];

    /**
     * The workspace has a vis config, when `visConfig` was not loaded. The tips only ask whether one exists.
     */
    hasVisConfig?: boolean;

    /**
     * Leave out the tip, the sponsor line and the MCP promo: they depend on the config, which could not be loaded, and
     * defaults would show them to a person whose config switches them off.
     */
    skipHints?: boolean;
    /** Whether the command succeeded (its exit code is unset or 0). */
    success: boolean;
    /** The loaded vis config, when there is one. */
    visConfig: VisConfig | undefined;
    /** The workspace root the Docker and Vercel tips look at. */
    workspaceRoot: string;
}

/**
 * The hooks that run after a command: the upgrade notice, a tip, the sponsor line and the MCP promo. One place for the
 * plugin below and for the internal entry that the native binary starts after a terminal `run`
 * (`src/post-command-entry.ts`), so both print exactly the same.
 */
const runPostCommand = async (
    input: PostCommandInput,
    upgradeCheckCallback?: () => Promise<void> | void,
    options: { isolate?: boolean } = {},
): Promise<void> => {
    const { args, skipHints, success, visConfig, workspaceRoot } = input;
    const hasVisConfig = input.hasVisConfig ?? (visConfig !== undefined && Object.keys(visConfig).length > 0);
    const command = args[0] ?? "";
    // The plugin lets an error reach the error handler of the CLI. A process that exists only for these hooks has no
    // such handler and must not print a stack of its own: each hook is then left alone when it fails.
    const step = async (hook: () => Promise<void> | void): Promise<void> => {
        if (options.isolate) {
            try {
                await hook();
            } catch {
                // A notice is not worth a message of its own.
            }

            return;
        }

        await hook();
    };

    if (upgradeCheckCallback) {
        await step(upgradeCheckCallback);
    }

    if (skipHints) {
        return;
    }

    await step(() => {
        showTip({
            args,
            command,
            hasDockerfile: isAccessibleSync(join(workspaceRoot, "Dockerfile")),
            hasDockerignore: isAccessibleSync(join(workspaceRoot, ".dockerignore")),
            hasVercelConfig: isAccessibleSync(join(workspaceRoot, "vercel.json")) || isAccessibleSync(join(workspaceRoot, ".vercel")),
            hasVisConfig,
            success,
        });
    });
    await step(() => {
        showSponsorNotice({ success, visConfig });
    });
    await step(() => {
        showMcpPromote({ command, success, visConfig });
    });
};

/**
 * After-command hooks (upgrade notice, tip, sponsor and MCP notices).
 *
 * `effectiveArgs` are the arguments of the command that actually ran, when they differ from
 * `process.argv`: a command group runs as `vis help` plus the group, so it gets the `help` opt-outs.
 */
const postCommandPlugin = (upgradeCheckCallback?: () => Promise<void> | void, effectiveArgs?: string[]): Plugin => {
    return {
        afterCommand: async (toolbox) => {
            await runPostCommand(
                {
                    args: effectiveArgs ?? process.argv.slice(2),
                    success: process.exitCode === undefined || process.exitCode === 0,
                    visConfig: toolbox.visConfig,
                    workspaceRoot: (toolbox as { workspaceRoot?: string }).workspaceRoot ?? process.cwd(),
                },
                upgradeCheckCallback,
            );
        },
        name: "post-command",
    };
};

export type { PostCommandInput };
export { runPostCommand };
export default postCommandPlugin;
