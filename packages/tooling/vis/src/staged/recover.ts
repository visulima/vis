import { randomBytes } from "node:crypto";
import { chmodSync, closeSync, fsyncSync, lstatSync, openSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { git, gitBytes } from "./git/exec";
import type { Backup } from "./git/stash";
import { dropBackup, readBackupTrees, refPointsAt, snapshotTrees } from "./git/stash";
import type { Leftover, Look, Recovery, RecoveryState } from "./recovery-state";
import { CLEAN_LOOKS_TO_DROP, removeRecoveryState, writeRecoveryState } from "./recovery-state";

/**
 * Putting back what a run that died took out of the working tree, and deciding when its backup can go.
 *
 * Everything here runs only in a run that holds the run lock of the worktree, before that run touches anything: no
 * other run is changing the repository, and none of this run's tasks exists yet. The native `vis staged` makes the same
 * decisions (`native/cli/src/staged/recover.rs`); a change here is a change there.
 *
 * The rules that keep the user's work safe:
 *
 *  1. **A hidden edit is put back only into a file that still holds exactly what the run left there**, the staged
 *     content (the blob of that path in the tree of the backup's index, compared byte for byte, no filter applied). Such
 *     a file holds nothing that is not also in the backup, so writing over it loses nothing. A file that differs in any
 *     way (a task rewrote it, a filter changed its line endings, the user edited it, it is gone, it is no plain file,
 *     its mode changed) is reported and left as it is. A file that already holds the content the backup has for it
 *     needs nothing. A record is acted on once: the first run that is free to look at it settles every path it hid
 *     (`restoredPaths`, whatever became of the path), and a settled path is never put back later, so a file that holds the
 *     staged content again (the user removed the hunk, or settled it some other way) does not get an old hunk at every run.
 *  2. **The backup and its record are deleted only after two clean looks.** A *look* is one run that holds the lock
 *     comparing the tracked working tree and the index, as they stand when it starts (after it put hidden edits back),
 *     with the two trees of the backup. The look is *clean* when both pairs are equal, tree for tree. Two looks are two
 *     runs: the first leaves its count in the record (`cleanLooks`), the next run adds the second and deletes, and any
 *     look that is not clean sets the count back to 0.
 *  3. **Nothing is put back or deleted while a task process of the dead run may still be writing.** Every task's process
 *     group is recorded in the record (`taskGroups`) right after it is spawned. A run that finds one of them alive, in
 *     any leftover, does nothing at all but say so: a process that outlives a SIGKILLed run is not ours to signal (a
 *     group id is reused), but it is ours to wait for. (A task that is killed in the instant between its spawn and its
 *     record is the one thing this does not see; where there are no process groups, on Windows, nothing is recorded.)
 *  4. **Leftovers are recovered newest first** (by `startedAt`), and a path that a newer leftover hid is never put back
 *     from an older one: it would be a stale edit over a newer one. A leftover of `--hide-all`, and a record that
 *     cannot be read, make the paths of every other one uncertain: nothing is put back while there is one.
 *
 * What a leftover of `--hide-all` holds is in a stash entry this record does not name, so it is only reported.
 */

/** A regular file's mode in a tree: plain, or executable. */
const REGULAR_MODES = new Set(["100644", "100755"]);

interface TreeEntry {
    readonly mode: string;
    readonly sha: string;
}

interface Trees {
    readonly indexTree: string;
    readonly worktreeTree: string;
}

/** The entry `path` has in `tree`, or `undefined` when the tree has none. */
const treeEntry = async (workTree: string, tree: string, path: string): Promise<TreeEntry | undefined> => {
    // `--literal-pathspecs`: a path with a `*` or a `:` in it is that file, not a pattern.
    const { stdout } = await git(["--literal-pathspecs", "ls-tree", "-z", tree, "--", path], { cwd: workTree });
    const record = stdout.split("\u0000").find((entry) => entry.endsWith(`\t${path}`));
    const [mode, , sha] = record?.split("\t", 1)[0]?.split(" ") ?? [];

    return mode === undefined || sha === undefined ? undefined : { mode, sha };
};

/**
 * The id git would give the file's bytes as they are on disk (`filters`: as a commit would store them, after the
 * clean filters and line-ending conversion), or `undefined` when it is not a plain file.
 */
const diskBlob = async (workTree: string, path: string, filters: boolean): Promise<string | undefined> => {
    try {
        if (!lstatSync(join(workTree, path)).isFile()) {
            return undefined;
        }
    } catch {
        return undefined;
    }

    const { stdout } = await git(["hash-object", ...filters ? [] : ["--no-filters"], "--", path], { cwd: workTree });

    return stdout.trim();
};

/** Whether the file's bytes, as they are or as a commit would store them, are the blob `sha`. */
const holdsBlob = async (workTree: string, path: string, sha: string): Promise<boolean> => (await diskBlob(workTree, path, false)) === sha || (await diskBlob(workTree, path, true)) === sha;

/**
 * Replaces the file with the content of `sha`, whole or not at all: a new file next to it (its name is new, so a file of
 * the user's is never overwritten or removed), flushed, then renamed over it. The file is looked at once more right
 * before the rename, so a save made while the content was being written is not replaced; the time between that look and
 * the rename is the one that stays.
 */
const replaceFile = async (workTree: string, path: string, staged: string, sha: string): Promise<boolean> => {
    const target = join(workTree, path);
    const temporary = `${target}.vis-staged-restore-${process.pid}-${randomBytes(4).toString("hex")}`;
    const { stdout } = await gitBytes(["cat-file", "blob", sha], { cwd: workTree });
    // The permission bits of the file it replaces (the low nine bits of the mode).
    const permissions = lstatSync(target).mode % 0o1000;
    // `wx` fails on a name that exists, and then there is nothing of ours to remove.
    const descriptor = openSync(temporary, "wx", permissions);

    try {
        try {
            // Every byte: a short write of a large file must not be renamed over the original.
            writeFileSync(descriptor, stdout);
            fsyncSync(descriptor);
        } finally {
            closeSync(descriptor);
        }

        // The creation mode is cut by the umask; the file it replaces had these bits.
        chmodSync(temporary, permissions);

        if ((await diskBlob(workTree, path, false)) !== staged) {
            rmSync(temporary, { force: true });

            return false;
        }

        renameSync(temporary, target);

        return true;
    } catch (error) {
        rmSync(temporary, { force: true });

        throw error;
    }
};

type Plan = { readonly kind: "left" } | { readonly kind: "nothing" } | { readonly kind: "restore"; readonly sha: string; readonly staged: string };

/** What the other leftovers of the worktree say about this one. */
export interface RecoveryContext {
    /** True when a leftover of `--hide-all`, or a record that cannot be read, makes the paths of every other one uncertain. */
    readonly blockAll: boolean;
    /** The task process groups of every leftover that still exist: while there is one, no leftover is touched. */
    readonly blockedBy: ReadonlyArray<number>;
    /** The records that list one of them. */
    readonly blockedRecords: ReadonlyArray<string>;
    /** The paths that newer leftovers hid: an older leftover never puts back a stale edit over theirs. */
    readonly claimed: ReadonlySet<string>;
}

/** What recovery would do with a hidden path. Reads only. */
const planHidden = async (workTree: string, trees: Trees, state: RecoveryState, path: string, context: RecoveryContext): Promise<Plan> => {
    const staged = await treeEntry(workTree, trees.indexTree, path);
    const original = await treeEntry(workTree, trees.worktreeTree, path);

    if (staged === undefined || original === undefined) {
        return { kind: "left" };
    }

    // A change of mode, a symlink, a submodule: not something this puts back.
    if (staged.mode !== original.mode || !REGULAR_MODES.has(original.mode)) {
        return { kind: "left" };
    }

    if (await holdsBlob(workTree, path, original.sha)) {
        return { kind: "nothing" };
    }

    // A hunk is put back once, and never after a clean look: a file that holds the staged content again then was changed back on purpose.
    const mayRestore = state.cleanLooks === 0 && !state.restoredPaths.includes(path) && !context.blockAll && !context.claimed.has(path);

    if (mayRestore && (await diskBlob(workTree, path, false)) === staged.sha) {
        return { kind: "restore", sha: original.sha, staged: staged.sha };
    }

    return { kind: "left" };
};

const byBytes = (a: string, b: string): number => Buffer.compare(Buffer.from(a), Buffer.from(b));

const changedPaths = async (workTree: string, from: string, to: string): Promise<string[]> => {
    if (from === to) {
        return [];
    }

    const { stdout } = await git(["diff-tree", "-r", "--name-only", "-z", "--no-renames", from, to], { cwd: workTree });

    return stdout.split("\u0000").filter((path) => path.length > 0);
};

const toBackup = (state: RecoveryState): Backup => {
    return { foreignIndex: state.foreignIndex, indexTree: state.indexTree, ref: state.backupRef, sha: state.backupCommit, unborn: state.unborn };
};

/** True while the process group `pid` leads has a member (one that cannot be signalled by us still counts). */
const groupExists = (pid: number): boolean => {
    try {
        process.kill(-pid, 0);

        return true;
    } catch (error) {
        return (error as NodeJS.ErrnoException).code === "EPERM";
    }
};

/** The recorded task process groups that still exist. There are none to wait for where there are no groups. */
export const livingGroups = (state: RecoveryState): number[] => (process.platform === "win32" ? [] : state.taskGroups.filter((group) => group > 1 && groupExists(group)));

/** The trees of the backup a record names, or `undefined` when its ref is gone or names another commit, or the record's index tree is not the backup's. */
const findBackup = async (workTree: string, state: RecoveryState): Promise<Trees | undefined> => {
    if (!(await refPointsAt(workTree, state.backupRef, state.backupCommit))) {
        return undefined;
    }

    const trees = await readBackupTrees(workTree, state.backupCommit);

    return trees.indexTree === state.indexTree ? trees : undefined;
};

/**
 * Recovers one leftover (see the rules above): puts back what may be put back, looks, and deletes the backup and the
 * record when this is the second clean look. Throws when git or the file system fails before anything was put back;
 * the caller reports that once and the leftover stays as it is. A failure after that is part of the result.
 */
export const recoverLeftover = async (workTree: string, gitDirectory: string, leftover: Leftover & { readonly state: RecoveryState }, context: RecoveryContext): Promise<Recovery> => {
    const { state } = leftover;
    const none = (look: Look): Recovery => {
        return { left: [], look, restored: [] };
    };

    if (state.hideAll) {
        return none({ kind: "untouched" });
    }

    const trees = await findBackup(workTree, state);

    if (trees === undefined) {
        return none({ kind: "missing" });
    }

    if (context.blockedBy.length > 0) {
        return none({ groups: context.blockedBy, kind: "busy", records: context.blockedRecords });
    }

    const plans: Plan[] = [];

    for (const path of state.hiddenPaths) {
        plans.push(await planHidden(workTree, trees, state, path, context));
    }

    const restored: string[] = [];
    const left: string[] = [];

    for (const [index, plan] of plans.entries()) {
        const path = state.hiddenPaths[index] as string;

        if (plan.kind === "left") {
            left.push(path);
        } else if (plan.kind === "nothing") {
            // Already where the backup has it.
        } else if ((await replaceFile(workTree, path, plan.staged, plan.sha).catch(() => false)) && (await diskBlob(workTree, path, false)) === plan.sha) {
            restored.push(path);
        } else {
            left.push(path);
        }
    }

    // What is left to do can fail, and the files are already back by now: that is part of the report, not an error.
    let look: Look;

    try {
        // A record is acted on once: every path it hid is settled by the first run that was free to look at it (one that was
        // not held back by the other leftovers), whatever became of it, and is never put back later. Its task groups are all gone.
        const restoredPaths = context.blockAll ? state.restoredPaths : [...new Set([...state.restoredPaths, ...state.hiddenPaths])];
        const current: RecoveryState = { ...state, restoredPaths, taskGroups: [] };

        if (restoredPaths.length !== state.restoredPaths.length || state.taskGroups.length > 0) {
            writeRecoveryState(gitDirectory, current, leftover.path);
        }

        const now = await snapshotTrees(workTree, gitDirectory);
        const clean = now.worktreeTree === trees.worktreeTree && now.indexTree === trees.indexTree;

        if (clean) {
            const looks = current.cleanLooks + 1;
            const dropped = looks >= CLEAN_LOOKS_TO_DROP;

            if (dropped) {
                // The record first: a run that dies between the two leaves a ref without a record, never the other way round.
                removeRecoveryState(leftover.path);
                look = { dropped, kind: "clean", looks };

                try {
                    await dropBackup(workTree, toBackup(state));
                } catch (error) {
                    look = { dropped, kind: "clean", looks, refError: error instanceof Error ? error.message : String(error) };
                }
            } else {
                writeRecoveryState(gitDirectory, { ...current, cleanLooks: looks }, leftover.path);
                look = { dropped, kind: "clean", looks };
            }
        } else {
            const paths = [...new Set([...(await changedPaths(workTree, trees.worktreeTree, now.worktreeTree)), ...(await changedPaths(workTree, trees.indexTree, now.indexTree))])].toSorted(byBytes);

            if (current.cleanLooks > 0) {
                writeRecoveryState(gitDirectory, { ...current, cleanLooks: 0 }, leftover.path);
            }

            look = { kind: "dirty", paths };
        }
    } catch (error) {
        look = { kind: "failed", message: error instanceof Error ? error.message : String(error) };
    }

    return { left, look, restored };
};
