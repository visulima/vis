import type { createCerebro } from "@visulima/cerebro";

import { exitAfterFlush } from "./util/exit-after-flush";

/** A configured cerebro instance, as returned by `createCerebro`. */
type Cli = ReturnType<typeof createCerebro>;

/**
 * Run a configured cerebro CLI and exit with its recorded code. Shared by all
 * three entry points (`cli-main`, `cli-exec`, `binx`) so the run/exit contract
 * lives once.
 *
 * The error-handler plugin is added with `exitOnError: false`, so it renders any
 * error and the `catch` only has to preserve a non-zero `exitCode`. The `finally`
 * forces an explicit exit because interactive (TUI) commands can leave stray
 * handles that keep the event loop from draining on its own, but only after the
 * output has reached its readers: `process.exit` drops what a pipe has not taken yet.
 */
export const runAndExit = async (cli: Cli): Promise<void> => {
    try {
        await cli.run({ shouldExitProcess: false });
    } catch {
        // errorHandlerPlugin already rendered the error
        process.exitCode = process.exitCode || 1;
    } finally {
        await exitAfterFlush(process.exitCode ?? 0);
    }
};
