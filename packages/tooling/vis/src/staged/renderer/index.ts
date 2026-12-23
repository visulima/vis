import type { Renderer, RunOptions } from "../types";
import { createInkRenderer } from "./ink";
import { createOrderedRenderer } from "./ordered";
import { createPlainRenderer } from "./plain";

/** The plain renderer prints a line the moment it happens, so concurrent patterns go through the ordering sink. */
const plain = (options: RunOptions): Renderer => createOrderedRenderer(createPlainRenderer({ quiet: options.quiet, verbose: options.verbose }));

/**
 * Picks the right renderer for the runtime environment and option flags.
 * Plain renderer runs in CI, non-TTY terminals, and when `debug`, `quiet`,
 * or `TERM=dumb` is set. Everywhere else the Ink tree renderer engages.
 */
export const pickRenderer = async (options: RunOptions): Promise<Renderer> => {
    const { env } = process;
    const forcePlain
        = options.debug === true
            || options.quiet === true
            || env["NODE_ENV"] === "test"
            || env["TERM"] === "dumb"
            || env["CI"] !== undefined
            || !process.stderr.isTTY;

    if (forcePlain) {
        return plain(options);
    }

    try {
        return createInkRenderer({ verbose: options.verbose });
    } catch {
        return plain(options);
    }
};
