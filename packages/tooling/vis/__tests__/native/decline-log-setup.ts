/**
 * Vitest setup for the decline census (`scripts/decline-census.ts`). The parity suites build the environment of the native
 * binary one by one, so a variable set for the test process does not reach it. When `VIS_DECLINE_LOG` is set, this puts it
 * into the environment of every `vis` binary a test starts (the resolved binary, or a copy named `vis`), and does nothing
 * otherwise. The binary appends a line to that file for each run it hands to Node.
 */
import childProcess from "node:child_process";
import { syncBuiltinESMExports } from "node:module";
import { basename } from "node:path";

const log = process.env["VIS_DECLINE_LOG"];

const isNativeBinary = (command: unknown): boolean =>
    typeof command === "string" && (command === process.env["VIS_NATIVE_BIN"] || ["vis", "vis-native-cli"].includes(basename(command).replace(/\.exe$/, "")));

/** The call's arguments with `VIS_DECLINE_LOG` added to an explicit `env` of the option bag (an absent `env` is inherited as it is). */
const withLog = (args: unknown[]): unknown[] => {
    if (!isNativeBinary(args[0])) {
        return args;
    }

    const at = args.findIndex((value, index) => index > 0 && typeof value === "object" && value !== null && !Array.isArray(value));
    const options = args[at] as { env?: Record<string, string | undefined> } | undefined;

    if (at < 1 || options?.env === undefined || "VIS_DECLINE_LOG" in options.env) {
        return args;
    }

    return args.map((value, index) => (index === at ? { ...options, env: { ...options.env, VIS_DECLINE_LOG: log } } : value));
};

if (log !== undefined && log !== "") {
    for (const name of ["execFileSync", "spawn", "spawnSync"] as const) {
        const original = childProcess[name] as (...args: unknown[]) => unknown;

        (childProcess as unknown as Record<string, unknown>)[name] = (...args: unknown[]) => original(...withLog(args));
    }

    syncBuiltinESMExports();
}
