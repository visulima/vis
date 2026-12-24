import { closeSync, fsyncSync, openSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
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

    /**
     * How many runs in a row looked at this leftover and found the working tree and the index equal to the backup (see
     * `recover.ts`). A run writes 0; the backup is dropped when a second clean look follows the first.
     */
    readonly cleanLooks: number;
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
    /** Hidden paths that recovery already put back once: a hunk the user removed again afterwards is not put back again. */
    readonly restoredPaths: ReadonlyArray<string>;
    /** Milliseconds since the epoch at which the state was written. */
    readonly startedAt: number;

    /**
     * The process group of every task the run spawned, recorded when it was spawned (unix only). A run that finds one of
     * them alive puts nothing back and deletes nothing: a task process may still be writing.
     */
    readonly taskGroups: ReadonlyArray<number>;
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
 * reader never sees half a file. `at` names the file when it is not the one the backup ref gives. Throws on any failure
 * and leaves no temporary file behind.
 */
export const writeRecoveryState = (gitDirectory: string, state: RecoveryState, at?: string): string => {
    const path = at ?? recoveryStatePath(gitDirectory, state.backupRef);
    const temporary = `${path}${TEMPORARY_SUFFIX}`;

    try {
        // `wx`: a leftover temporary file of another run is never overwritten.
        const descriptor = openSync(temporary, "wx", 0o644);

        try {
            // Every byte: `writeSync` may write less than it is given.
            writeFileSync(descriptor, `${JSON.stringify(state, undefined, 2)}\n`);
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
        // A file from before the restore rules has none of the three: it has had no look, put nothing back and spawned no group.
        || (record.cleanLooks !== undefined && !(isInteger(record.cleanLooks) && record.cleanLooks >= 0))
        || (record.restoredPaths !== undefined && !isStringArray(record.restoredPaths))
        || (record.taskGroups !== undefined && !(Array.isArray(record.taskGroups) && record.taskGroups.every((group) => isInteger(group) && group > 1)))
    ) {
        return { problem: "corrupt" };
    }

    return {
        state: {
            backupCommit: record.backupCommit,
            backupRef: record.backupRef,
            cleanLooks: typeof record.cleanLooks === "number" ? record.cleanLooks : 0,
            foreignIndex: record.foreignIndex,
            hiddenPaths: record.hiddenPaths,
            hideAll: record.hideAll,
            indexTree: record.indexTree,
            pid: record.pid,
            restoredPaths: (record.restoredPaths) ?? [],
            startedAt: record.startedAt,
            taskGroups: (record.taskGroups as number[] | undefined) ?? [],
            unborn: record.unborn,
            unstagedPaths: record.unstagedPaths,
            version: STATE_VERSION,
        },
    };
};

/**
 * The state files of runs that did not finish, in the order to recover them: the newest run first (by `startedAt`, then
 * by name, last first), then the files that hold no state, by name. Call it only while holding the run lock of the worktree: every run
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

    const started = (leftover: Leftover): number => leftover.state?.startedAt ?? 0;

    return [...leftovers.filter((leftover) => leftover.state !== undefined).toSorted((a, b) => started(b) - started(a) || (a.path < b.path ? 1 : a.path > b.path ? -1 : 0)), ...leftovers.filter((leftover) => leftover.state === undefined)];
};

/** A path as a shell reads it back: plain when it is made of safe characters, else in single quotes. */
const shellQuote = (path: string): string => (/^[\w@%+=:,./-]+$/.test(path) ? path : `'${path.replaceAll("'", String.raw`'\''`)}'`);

const listPaths = (paths: ReadonlyArray<string>): string => {
    const shown = paths.slice(0, LISTED_PATHS).join(", ");

    return paths.length > LISTED_PATHS ? `${shown} and ${paths.length - LISTED_PATHS} more` : shown;
};

/** How many clean looks, in as many runs, end a leftover: the backup and the record are deleted by the second. */
export const CLEAN_LOOKS_TO_DROP = 2;

/**
 * What a run that holds the lock found when it looked at the working tree and the index of a leftover:
 *
 *  - `clean`: both trees equal the backup's. `looks` counts this look; the backup and the record are gone when `dropped`
 *    (`refError` is the reason when the record went and the ref could not).
 *  - `dirty`: the working tree or the index differs from the backup in `paths`, so everything is kept.
 *  - `missing`: the backup ref is gone or names another commit, so there is nothing to compare with.
 *  - `busy`: a task process group of the dead run still exists, so nothing was touched.
 *  - `failed`: git or the file system failed after files were put back, so everything is kept.
 *  - `untouched`: the run moved its unstaged changes into a stash entry (`--hide-all`), which is not restored from here.
 */
export type Look
    = | { readonly dropped: boolean; readonly kind: "clean"; readonly looks: number; readonly refError?: string }
        | { readonly groups: ReadonlyArray<number>; readonly kind: "busy"; readonly records: ReadonlyArray<string> }
        | { readonly kind: "dirty"; readonly paths: ReadonlyArray<string> }
        | { readonly kind: "failed"; readonly message: string }
        | { readonly kind: "missing" }
        | { readonly kind: "untouched" };

/** What recovering a leftover did, which is what its report tells. */
export interface Recovery {
    /** Hidden paths whose file is not what the run left and not what the backup holds: reported, never touched. */
    readonly left: ReadonlyArray<string>;
    readonly look: Look;
    /** Hidden paths whose unstaged changes were put back. */
    readonly restored: ReadonlyArray<string>;
}

/**
 * The one message a leftover is reported with, one fact to a line: what was left, which ref, what was put back, what
 * was not and why, and what the look at the working tree found. The native `vis staged` prints the same text.
 */
export const describeLeftover = (leftover: Leftover, recovery?: Recovery): string => {
    const quoted = shellQuote(leftover.path);

    if (leftover.state === undefined) {
        if (leftover.problem === "version") {
            return `The \`vis staged\` recovery state ${leftover.path} has format version ${leftover.version ?? 0}, which this vis does not know, so it was left in place. Use a vis that reads it, or delete it with: rm ${quoted}`;
        }

        const why = leftover.problem === "unreadable" ? "cannot be read" : "is corrupt";

        return `The \`vis staged\` recovery state ${leftover.path} ${why}, so it was left in place. Look at it, and delete it with: rm ${quoted}`;
    }

    const { state } = leftover;
    // Without a recovery nothing was attempted: the report is the plain one.
    const { left, look, restored } = recovery ?? { left: [], look: { kind: "untouched" } as const, restored: [] };
    const dropped = look.kind === "clean" && look.dropped && look.refError === undefined;
    const backup: Backup = { foreignIndex: state.foreignIndex, indexTree: state.indexTree, ref: state.backupRef, sha: state.backupCommit, unborn: state.unborn };
    const parts = [`A previous \`vis staged\` run in this worktree did not finish (pid ${state.pid}, started ${new Date(state.startedAt).toISOString()}).`];

    // A backup that was just deleted is not "preserved", and its restore command would fail.
    if (!dropped) {
        parts.push(describeBackup(backup));
    }

    if (state.hideAll) {
        parts.push("It ran with --hide-all, which moved every unstaged change and untracked file into a stash entry (see git stash list).");
    } else if (state.hiddenPaths.length > 0) {
        parts.push(`It took the unstaged changes of these files out of the working tree: ${listPaths(state.hiddenPaths)}.`);
    }

    if (state.unstagedPaths.length > 0) {
        parts.push(`Unstaged changes it left in the working tree: ${listPaths(state.unstagedPaths)}.`);
    }

    if (restored.length > 0) {
        parts.push(`Put back the unstaged changes of: ${listPaths(restored)}.`);
    }

    if (left.length > 0) {
        parts.push(`Not put back: the file is not what the run left behind, cannot be written back byte for byte, or was already settled (a task, a filter or you changed it, it is deleted or no plain file, or an earlier look or a newer leftover dealt with it): ${listPaths(left)}. The backup holds their content from before the run.`);
    }

    const deleteRecord = `Delete this record with: rm ${quoted}`;

    switch (look.kind) {
        case "busy": {
            parts.push(`Task processes of a run that did not finish may still be writing (process group ${look.groups.join(", ")}), so nothing was put back and nothing was deleted. The next run that holds the lock tries again. To stop waiting for them, delete the record that lists them: rm ${look.records.map((record) => shellQuote(record)).join(" ")}`);
            break;
        }
        case "clean": {
            const matches = `Clean look ${look.looks} of ${CLEAN_LOOKS_TO_DROP}: the working tree and the index match the backup.`;

            if (!look.dropped) {
                parts.push(`${matches} The next run that holds the lock looks again, and deletes the backup and this record if both still match.`);
            } else if (look.refError === undefined) {
                parts.push(`${matches} Deleted the backup ref ${state.backupRef} and this record.`);
            } else {
                parts.push(`${matches} Deleted this record, but not the backup ref ${state.backupRef} (${look.refError}). Delete it with: git update-ref -d ${state.backupRef}`);
            }

            break;
        }
        case "dirty": {
            parts.push(`The working tree or the index differs from the backup in: ${listPaths(look.paths)}. The backup and this record were kept. ${deleteRecord}`);
            break;
        }
        case "failed": {
            parts.push(`Could not look at the working tree and the index (${look.message}). The backup and this record were kept. ${deleteRecord}`);
            break;
        }
        case "missing": {
            parts.push(`The backup ref ${state.backupRef} is gone or names another commit, so nothing was restored. ${deleteRecord}`);
            break;
        }
        default: {
            parts.push(`Nothing was restored automatically. ${deleteRecord}`);
        }
    }

    return parts.join("\n");
};
