import { VisUserError } from "../errors/vis-user-error";
import { suggestTargets } from "./target-discovery";

/**
 * Flags vis reads before a command's own option table (global options and the
 * output switches handled by the entry point). They reach a handler as unknown
 * tokens even though they are valid, so they are never reported.
 */
const ENTRY_FLAGS = new Set(["--ca-cert", "--config", "--cwd", "--debug", "--help", "--no-color", "--runtime", "--version", "-h", "-V"]);

/**
 * The flags cerebro could not assign to a declared option, i.e. the tokens it
 * left in `rawUnknown` before any `--` separator. Tokens after `--` are the
 * command's own positional arguments and are not flags.
 * @param rawUnknown cerebro's `rawUnknown` for the command.
 * @returns The unknown flag tokens, as typed (e.g. `--fail-fats=1`).
 */
export const findUnknownFlags = (rawUnknown: ReadonlyArray<string> | undefined): string[] => {
    const tokens = rawUnknown ?? [];
    const separator = tokens.indexOf("--");
    const beforeSeparator = separator === -1 ? tokens : tokens.slice(0, separator);

    return beforeSeparator.filter((token) => token.startsWith("-") && token !== "-" && !ENTRY_FLAGS.has(token.replace(/=.*$/su, "")));
};

/**
 * Reject flags the command does not declare, with a did-you-mean for each one.
 *
 * A flag that parses and does nothing is how a CI job passes without running
 * anything, so an unknown flag fails the command instead of being dropped. The
 * one place a command passes flags on purpose is after `--`, which the caller
 * names in `passThroughHint`.
 * @param rawUnknown cerebro's `rawUnknown` for the command.
 * @param knownFlags The option names the command declares, without the leading `--`.
 * @param passThroughHint Sentence telling the user how to pass the flag through, when the command supports it.
 * @throws VisUserError naming each unknown flag.
 */
export const assertNoUnknownFlags = (rawUnknown: ReadonlyArray<string> | undefined, knownFlags: ReadonlyArray<string>, passThroughHint?: string): void => {
    const unknown = findUnknownFlags(rawUnknown);

    if (unknown.length === 0) {
        return;
    }

    const lines = unknown.map((token) => {
        const name = token.replace(/=.*$/su, "").replace(/^-+/u, "");
        const suggestions = suggestTargets(name, [...knownFlags], 3);
        const hint = suggestions.length > 0 ? `, did you mean ${suggestions.map((suggestion) => `--${suggestion}`).join(" or ")}?` : "";

        return `Found unknown option "${token.replace(/=.*$/su, "")}"${hint}`;
    });

    if (passThroughHint) {
        lines.push(passThroughHint);
    }

    throw new VisUserError(lines.join("\n"));
};
