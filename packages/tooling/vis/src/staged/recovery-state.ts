import { closeSync, fsyncSync, openSync, readdirSync, readFileSync, renameSync, rmSync, writeSync } from "node:fs";
import { join } from "node:path";

import type { Backup } from "./git/stash";
import { describeBackup } from "./git/stash";

/**
 * The record of a run that has a backup: written before the run touches a file, removed when the backup is dropped.
 * A run that is killed leaves it behind, and the next run that holds the lock reports it.
 *
 * The format is shared with the native `vis staged` (`native/cli/src/staged/state.rs`): a run killed under one may be
 * reported by the other, so a change here is a change there, and `version` goes up when the meaning of a field changes.
 * The file is JSON, one object, with these keys.
 */
export interface RecoveryState {
    /** The commit the backup ref points at. */
    readonly backupCommit: string;
    /** The private per-worktree ref that keeps the backup reachable. */
    readonly backupRef: string;
    /** True when the backup was taken from a commit hook's temporary index. */
    readonly foreignIndex: boolean;
    /** Paths whose unstaged hunks were taken out of the working tree for the run, worktree-relative. */
    readonly hiddenPaths: ReadonlyArray<string>;
    /** True when `--hide-all` moved every unstaged change and untracked file into a stash entry. */
    readonly hideAll: boolean;
    /** The tree of the index as the run found it. */
    readonly indexTree: string;
    /** The process id of the run. */
    readonly pid: number;
    /** Milliseconds since the epoch at which the state was written. */
    readonly startedAt: number;
    /** True when the repository had no commit yet, so the backup rests on an empty root commit. */
    readonly unborn: boolean;
    /** Tracked paths with unstaged changes that stayed in the working tree for the run, worktree-relative. */
    readonly unstagedPaths: ReadonlyArray<string>;
    readonly version: 1;
}

export const STATE_VERSION = 1;

const STATE_PREFIX = "vis-staged.state-";
const STATE_SUFFIX = ".json";
const TEMPORARY_SUFFIX = ".tmp";

/** How many paths a report names before it says how many more there are. */
const LISTED_PATHS = 10;

/** The state file of the backup `ref` names: its id is the last part of the ref. */
export const recoveryStatePath = (gitDirectory: string, ref: string): string => join(gitDirectory, `${STATE_PREFIX}${ref.slice(ref.lastIndexOf("/") + 1)}${STATE_SUFFIX}`);

/**
 * Writes the state atomically: a temporary file in the same directory, flushed, then renamed over the final name, so a
 * reader never sees half a file. Throws on any failure and leaves no temporary file behind.
 */
export const writeRecoveryState = (gitDirectory: string, state: RecoveryState): string => {
    const path = recoveryStatePath(gitDirectory, state.backupRef);
    const temporary = `${path}${TEMPORARY_SUFFIX}`;

    try {
        // `wx`: a leftover temporary file of another run is never overwritten.
        const descriptor = openSync(temporary, "wx", 0o644);

        try {
            writeSync(descriptor, `${JSON.stringify(state, undefined, 2)}\n`);
            fsyncSync(descriptor);
        } finally {
            closeSync(descriptor);
        }

        renameSync(temporary, path);
    } catch (error) {
        rmSync(temporary, { force: true });

        throw error;
    }

    return path;
};

/** Removes a state file. A file that is already gone is fine. */
export const removeRecoveryState = (path: string): void => {
    rmSync(path, { force: true });
};

export interface Leftover {
    readonly path: string;
    /** Why the file does not hold a state: it is not one (`corrupt`), is of a format this vis does not know (`version`), or could not be read. */
    readonly problem?: "corrupt" | "unreadable" | "version";
    readonly state?: RecoveryState;
    /** The `version` of a file with a format this vis does not know. */
    readonly version?: number;
}

const isStringArray = (value: unknown): value is string[] => Array.isArray(value) && value.every((item) => typeof item === "string");

const isNonEmptyString = (value: unknown): value is string => typeof value === "string" && value !== "";

const isInteger = (value: unknown): value is number => typeof value === "number" && Number.isSafeInteger(value);

/** The last millisecond of the year 9999: later times have no four-digit year in a report, and the two implementations would print them differently. */
const LAST_TIMESTAMP = 253_402_300_799_999;

const isTimestamp = (value: unknown): value is number => isInteger(value) && value >= 0 && value <= LAST_TIMESTAMP;

/** The state a file holds, or why it is not one. */
export const parseRecoveryState = (text: string): { problem: "corrupt" } | { problem: "version"; version: number } | { state: RecoveryState } => {
    let value: unknown;

    try {
        value = JSON.parse(text);
    } catch {
        return { problem: "corrupt" };
    }

    if (typeof value !== "object" || value === null || Array.isArray(value)) {
        return { problem: "corrupt" };
    }

    const record = value as Record<string, unknown>;

    if (!isInteger(record.version)) {
        return { problem: "corrupt" };
    }

    if (record.version !== STATE_VERSION) {
        return { problem: "version", version: record.version };
    }

    if (
        !isNonEmptyString(record.backupRef)
        || !isNonEmptyString(record.backupCommit)
        || !isNonEmptyString(record.indexTree)
        || typeof record.foreignIndex !== "boolean"
        || typeof record.hideAll !== "boolean"
        || typeof record.unborn !== "boolean"
        || !isStringArray(record.hiddenPaths)
        || !isStringArray(record.unstagedPaths)
        || !isInteger(record.pid)
        || !isTimestamp(record.startedAt)
    ) {
        return { problem: "corrupt" };
    }

    return {
        state: {
            backupCommit: record.backupCommit,
            backupRef: record.backupRef,
            foreignIndex: record.foreignIndex,
            hiddenPaths: record.hiddenPaths,
            hideAll: record.hideAll,
            indexTree: record.indexTree,
            pid: record.pid,
            startedAt: record.startedAt,
            unborn: record.unborn,
            unstagedPaths: record.unstagedPaths,
            version: STATE_VERSION,
        },
    };
};

/**
 * The state files of runs that did not finish. Call it only while holding the run lock of the worktree: every run
 * writes its file under that lock and removes it before it lets go, so under the lock any file that is there belongs to
 * a run that is gone, whatever its pid says now (a pid is reused). Nothing is deleted but the half-written temporary
 * files of such runs, which never held a state.
 */
export const findLeftovers = (gitDirectory: string): Leftover[] => {
    const leftovers: Leftover[] = [];

    for (const name of [...readdirSync(gitDirectory)].sort()) {
        if (!name.startsWith(STATE_PREFIX)) {
            continue;
        }

        const path = join(gitDirectory, name);

        if (name.endsWith(`${STATE_SUFFIX}${TEMPORARY_SUFFIX}`)) {
            rmSync(path, { force: true });

            continue;
        }

        if (!name.endsWith(STATE_SUFFIX)) {
            continue;
        }

        let text: string;

        try {
            text = readFileSync(path, "utf8");
        } catch {
            leftovers.push({ path, problem: "unreadable" });

            continue;
        }

        const parsed = parseRecoveryState(text);

        if ("state" in parsed) {
            leftovers.push({ path, state: parsed.state });
        } else if (parsed.problem === "version") {
            leftovers.push({ path, problem: "version", version: parsed.version });
        } else {
            leftovers.push({ path, problem: "corrupt" });
        }
    }

    return leftovers;
};

/** A path as a shell reads it back: plain when it is made of safe characters, else in single quotes. */
const shellQuote = (path: string): string => (/^[\w@%+=:,./-]+$/.test(path) ? path : `'${path.replaceAll("'", String.raw`'\''`)}'`);

const listPaths = (paths: ReadonlyArray<string>): string => {
    const shown = paths.slice(0, LISTED_PATHS).join(", ");

    return paths.length > LISTED_PATHS ? `${shown} and ${paths.length - LISTED_PATHS} more` : shown;
};

/**
 * The one message a leftover is reported with, one fact to a line: what was left, which ref, the command that applies the backup and how to
 * delete the ref and the state. The native `vis staged` prints the same text.
 */
export const describeLeftover = (leftover: Leftover): string => {
    const quoted = shellQuote(leftover.path);

    if (leftover.state === undefined) {
        if (leftover.problem === "version") {
            return `The \`vis staged\` recovery state ${leftover.path} has format version ${leftover.version ?? 0}, which this vis does not know, so it was left in place. Use a vis that reads it, or delete it with: rm ${quoted}`;
        }

        const why = leftover.problem === "unreadable" ? "cannot be read" : "is corrupt";

        return `The \`vis staged\` recovery state ${leftover.path} ${why}, so it was left in place. Look at it, and delete it with: rm ${quoted}`;
    }

    const { state } = leftover;
    const backup: Backup = { foreignIndex: state.foreignIndex, indexTree: state.indexTree, ref: state.backupRef, sha: state.backupCommit, unborn: state.unborn };
    const parts = [`A previous \`vis staged\` run in this worktree did not finish (pid ${state.pid}, started ${new Date(state.startedAt).toISOString()}).`, describeBackup(backup)];

    if (state.hideAll) {
        parts.push("It ran with --hide-all, which moved every unstaged change and untracked file into a stash entry (see git stash list).");
    } else if (state.hiddenPaths.length > 0) {
        parts.push(`It took the unstaged changes of these files out of the working tree: ${listPaths(state.hiddenPaths)}.`);
    }

    if (state.unstagedPaths.length > 0) {
        parts.push(`Unstaged changes it left in the working tree: ${listPaths(state.unstagedPaths)}.`);
    }

    parts.push(`Nothing was restored automatically. Delete this record with: rm ${quoted}`);

    return parts.join("\n");
};
