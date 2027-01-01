import { loadVisConfig } from "./config/config";
import type { VisConfig } from "./config/types";
import { runPostCommand } from "./plugins/post-command";
import { mcpPromoteIsDue } from "./util/mcp-promote";
import getPackageVersion from "./util/package-version";
import { sponsorNoticeIsDue } from "./util/sponsor";
import { startUpgradeCheck } from "./util/upgrade-check";

/** An exit status as the native binary writes it: plain digits, no sign, no leading zero. */
const EXIT_STATUS = /^(?:0|[1-9]\d{0,2})$/u;

/**
 * The step after a `vis run` that the native binary ended on a terminal, for the cases the binary does not print itself: it
 * prints what Node prints after a command (the upgrade notice, a tip, the sponsor line, the MCP promo) and nothing else.
 * The binary prints the four notices on its own (`native/cli/src/run/notices/`) and starts this entry only when something
 * is not a shape it reproduces: a state file Node did not write, a version it does not compare, an AI CLI config it cannot
 * read, a registry query that would go through a proxy.
 *
 * Started by the binary as `vis __post-command STATUS run ARGUMENTS...`, once the terminal is
 * given back and the summary is printed. It is no command of the CLI: it is not registered, so help, completions and
 * the manifest do not list it. A call by hand prints at most a notice and updates the state files that rate-limit
 * them, which the next real run does too; it writes nothing else and starts nothing. Anything it does not recognise
 * is ignored, and so is every failure: the run it follows has ended and keeps its own exit status.
 * @param argv The arguments after `__post-command`.
 */
const runPostCommandEntry = async (argv: string[]): Promise<void> => {
    const [status, ...args] = argv;

    // Every notice is for a person at a terminal, and only a `run` is handed here. `VIS_CLI_TEST` is Node's switch for
    // printing none of them: the tests that start the binary under it get this far and no further.
    if (process.env["VIS_CLI_TEST"] || status === undefined || !EXIT_STATUS.test(status) || Number(status) > 255 || args[0] !== "run" || !process.stderr.isTTY) {
        return;
    }

    // The readers of the command line (the opt-outs for `--silent` and `--json`) look at `process.argv`.
    process.argv = [process.argv[0] ?? "node", process.argv[1] ?? "vis", ...args];

    // The binary answers a run only in a workspace root that is its working directory.
    const workspaceRoot = process.cwd();
    const upgradeCheck = startUpgradeCheck(getPackageVersion(), "run", { settleQuery: true });
    let visConfig: VisConfig | undefined;
    let configFailed = false;

    // The config holds only the opt-outs of the sponsor line and the MCP promo, and loading it (a TypeScript file) is
    // a third of the time this process takes: it is read when one of those two could show.
    if (sponsorNoticeIsDue() || mcpPromoteIsDue()) {
        try {
            visConfig = await loadVisConfig(workspaceRoot);
        } catch {
            configFailed = true;
        }
    }

    await runPostCommand(
        // A workspace the binary answers has a config, and a loaded one is never empty (the defaults are applied).
        { args, hasVisConfig: true, skipHints: configFailed, success: status === "0", visConfig, workspaceRoot },
        upgradeCheck,
        { isolate: true },
    );
};

export { runPostCommandEntry };
