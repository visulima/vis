import { realpathSync } from "node:fs";

import { relative, resolve } from "@visulima/path";

import { getFiles, getMergeOwnPaths, splitMergeIncoming } from "../staged/git/diff";
import { getWorkTree } from "../staged/git/exec";

/**
 * The merge scope of `vis secrets --staged` during a merge: the files the merge changes itself, and how many staged
 * files the merged branch brought in. The rule is the one `vis staged` applies (see `getMergeOwnPaths`).
 */
export interface StagedMergeScope {
    /** Worktree-relative paths of the merge's own changes. */
    readonly own: ReadonlySet<string>;
    /** Staged files left out because the merged branch brought them in. */
    readonly skipped: number;
    /** The git worktree root that `own` is relative to. */
    readonly worktree: string;
}

/**
 * Resolves the merge scope for the staged content under `root`, or `null` when no merge is in progress.
 * @param root Directory the scan runs in.
 */
export const getStagedMergeScope = async (root: string): Promise<StagedMergeScope | null> => {
    const worktree = await getWorkTree(root);
    const own = await getMergeOwnPaths(worktree);

    if (own === null) {
        return null;
    }

    const staged = await getFiles({ cwd: worktree, workTree: worktree });
    const { skipped } = splitMergeIncoming(staged, own, worktree);

    return { own, skipped, worktree };
};

/**
 * True when a finding's file belongs to the merge's own changes.
 *
 * `file` is relative to `root`, as the scan reports it after rebasing. It is resolved against the realpath of `root`
 * because git reports the worktree by its realpath (`/private/var/…` on macOS for a `/var/…` spelling).
 * @param scope The scope from {@link getStagedMergeScope}.
 * @param file The finding's file, relative to `root`.
 * @param root The directory the scan ran in.
 */
export const isMergeOwnFile = (scope: StagedMergeScope, file: string, root: string): boolean => {
    const absolute = resolve(realpathSync(root), file);

    return scope.own.has(relative(realpathSync(scope.worktree), absolute));
};
