// The full `vis` CLI: cerebro construction, all 60+ command registrations, and
// the plugin lifecycle. Split out of `bin.ts` so the entry can stay a thin
// dispatcher — lightweight commands (notably `vis x`) skip importing this whole
// module graph (the dominant ~180ms of vis's cold-start). Only the heavy,
// orchestration path loads it, via a dynamic import in `bin.ts`.
import { createCerebro } from "@visulima/cerebro";
import { errorHandlerPlugin } from "@visulima/cerebro/plugins/error-handler";
import { readJsonSync } from "@visulima/fs";
import { findMonorepoRootSync } from "@visulima/package";
import { join } from "@visulima/path";

import { groupListing } from "../bin/group-listing.mjs";
import { runAndExit } from "./cli-run";
import { isBareMigrateInvocation } from "./commands/migrate/detect-bare";
import { isUserError } from "./errors/vis-user-error";
import { setTerminalTitle } from "./io/terminal";
import configLoaderPlugin from "./plugins/config-loader";
import postCommandPlugin from "./plugins/post-command";
import securityEnforcementPlugin from "./plugins/security-enforcement";
import registerCommands from "./register-commands";
import { parseEarlyCaCert } from "./util/ca-cert";
import addLazyHelp from "./util/lazy-help";
import getPackageVersion from "./util/package-version";
import { startUpgradeCheck } from "./util/upgrade-check";

/**
 * Construct and run the full vis CLI. Invoked from `bin.ts` for every command
 * except the lean fast-paths (e.g. `vis x`). The universal early setup that
 * must run before ANY command (heap tuning, --no-color, version env, compile
 * cache) lives in `bin.ts`; the heavier, non-fast-path setup (CA cert, monorepo
 * root discovery, the background upgrade check) lives here.
 */

export const runCli = async (): Promise<void> => {
    // Honor --ca-cert before any TLS handshake fires. NODE_EXTRA_CA_CERTS is
    // read once on the first `tls.createSecureContext` call (lazy, not at
    // require time). A user-set NODE_EXTRA_CA_CERTS takes precedence.
    const earlyCaCert = parseEarlyCaCert(process.argv);

    if (earlyCaCert !== undefined && !process.env["NODE_EXTRA_CA_CERTS"]) {
        process.env["NODE_EXTRA_CA_CERTS"] = earlyCaCert;
    }

    // Set terminal title to the project name and stash the resolved root on an
    // env var so `config-loader.ts` doesn't walk the tree a second time.
    try {
        const rootDir = findMonorepoRootSync(process.cwd()).path;

        process.env["VIS_MONOREPO_ROOT"] = rootDir;

        const rootPkg = readJsonSync(join(rootDir, "package.json")) as { name?: string };

        if (rootPkg.name) {
            setTerminalTitle(rootPkg.name);
        }
    } catch {
        // No workspace root or package.json found — skip
    }

    // A command group has no command of its own, so cerebro would print nothing for `vis cache`: run
    // `vis help cache` instead, and finish with the exit code the group invocation calls for.
    const groupHelp = groupListing(process.argv.slice(2));
    // The command the hooks below see is the one that runs, so `help` keeps its opt-outs.
    const effectiveArgs = groupHelp?.argv ?? process.argv.slice(2);

    if (groupHelp !== undefined) {
        process.exitCode = groupHelp.exitCode;
    }

    // Start background upgrade check immediately (non-blocking)
    const upgradeCheckCallback = startUpgradeCheck(getPackageVersion(), effectiveArgs[0] ?? "");

    if (groupHelp?.exitCode === 1) {
        // The bare group is a usage error: its listing goes to stderr and leaves stdout empty. The help
        // output is formatted by the logger, which holds this stream, so only the write is redirected.
        process.stdout.write = process.stderr.write.bind(process.stderr);
    }

    const cli = createCerebro("vis", {
        argv: groupHelp?.argv,
        packageName: "vis",
        packageVersion: getPackageVersion(),
    });

    // Enhanced error handling
    const isDebug = process.argv.includes("--debug") || Boolean(process.env["DEBUG"]);

    cli.addPlugin(
        errorHandlerPlugin({
            concise: isUserError,
            detailed: isDebug,
            exitOnError: false,
        }),
    );

    // Global --cwd option available to all commands
    cli.addGlobalOption({
        description: "Override workspace root directory",
        name: "cwd",
        type: String,
    });

    // Surfaced for `--help` and consumed by `resolveRuntime`.
    cli.addGlobalOption({
        description: "Target JS runtime: node (default) or bun. Overrides VIS_RUNTIME and config; falls back to lockfile detection.",
        name: "runtime",
        type: String,
    });

    cli.addGlobalOption({
        description: "Path to a vis config file (overrides discovery)",
        name: "config",
        type: String,
    });

    // Surfaced for `vis --help`; the env-var plumbing is applied in bin.ts.
    cli.addGlobalOption({
        description: "Path to a CA bundle (PEM) to trust for HTTPS — for corporate proxies. Equivalent to NODE_EXTRA_CA_CERTS.",
        name: "ca-cert",
        type: String,
    });

    // Plugins
    cli.addPlugin(configLoaderPlugin);
    cli.addPlugin(securityEnforcementPlugin);

    registerCommands(cli);
    // After every other command, where `Cli.run` would have appended the built-in one.
    addLazyHelp(cli);

    // Post-command: upgrade notice + tips
    cli.addPlugin(postCommandPlugin(upgradeCheckCallback, effectiveArgs));

    if (isBareMigrateInvocation(process.argv.slice(2))) {
        const { loadVisConfig } = await import("./config/config");
        const workspaceRoot = process.env["VIS_MONOREPO_ROOT"] || process.cwd();

        let visConfig: Awaited<ReturnType<typeof loadVisConfig>> | undefined;

        try {
            visConfig = await loadVisConfig(workspaceRoot);
        } catch {
            visConfig = undefined;
        }

        try {
            // The interactive migration drags in every migrator and the TUI; only a bare `vis migrate` needs it.
            const { runMigrateInteractive } = await import("./commands/migrate/interactive");

            await runMigrateInteractive({
                logger: {
                    info: (message: string) => {
                        process.stdout.write(`${message}\n`);
                    },
                    warn: (message: string) => {
                        process.stderr.write(`${message}\n`);
                    },
                },
                visConfig,
                workspaceRoot,
            });
        } catch (error) {
            // This path never reaches errorHandlerPlugin, so it has to honour
            // `--debug` itself — otherwise the one command that most needs a
            // stack (an interactive migration that blew up mid-rewrite) is
            // also the one command that can never print one.
            const rendered = isDebug ? ((error as Error).stack ?? (error as Error).message) : (error as Error).message;

            process.stderr.write(`${rendered}\n`);
            process.exitCode = 1;
        }

        return;
    }

    await runAndExit(cli);
};
