import { randomBytes } from "node:crypto";
import { copyFileSync, existsSync, lstatSync, rmSync, statSync, unlinkSync, utimesSync } from "node:fs";

import { join } from "@visulima/path";

import { GetBackupStashError, GitError } from "../errors";
import { getIntentToAddPaths } from "./diff";
import { getGitDirectory, git, gitBytes, gitOut } from "./exec";

/**
 * Message prefix of every backup. A per-run suffix is appended at creation time so
 * concurrent `vis staged` invocations don't collide.
 *
 * `refs/stash` lives in the *common* git directory, so every linked worktree
 * pushes onto one shared stack. The hide-all stash below still goes there, which
 * is why every lookup of it matches an entry by identity rather than by position.
 * The backup does not: it is a commit under a private per-worktree ref.
 */
const STASH_MESSAGE_PREFIX = "vis_staged_automatic_backup";

/** The namespace of the backup refs. `refs/worktree/` is per worktree: no other checkout sees it and `git stash list` never lists it. */
const BACKUP_REF_PREFIX = "refs/worktree/vis-staged";

export const buildRunId = (): string => `${process.pid}-${Date.now()}-${randomBytes(3).toString("hex")}`;

const buildMessage = (): string => `${STASH_MESSAGE_PREFIX}-${buildRunId()}`;

/** The identity of the backup commits: `git commit-tree` fails without one, and the backup must not depend on the user's config. */
const BACKUP_IDENTITY: Record<string, string> = {
    GIT_AUTHOR_EMAIL: "vis-staged@localhost",
    GIT_AUTHOR_NAME: "vis staged",
    GIT_COMMITTER_EMAIL: "vis-staged@localhost",
    GIT_COMMITTER_NAME: "vis staged",
};

/** Commands that can touch a submodule must leave it alone: the backup knows nothing of a submodule's own state. */
const NO_SUBMODULE_RECURSE = ["-c", "submodule.recurse=false"] as const;

/** A backup of the index and the tracked working tree: a stash-shaped commit that a private ref points at. */
export interface Backup {
    /** True when the index it holds is not the index of the worktree: a commit hook's temporary index (`GIT_INDEX_FILE`). */
    readonly foreignIndex?: boolean;
    /** The tree of the index the backup holds (its second parent's tree). */
    readonly indexTree: string;
    /** The private per-worktree ref that keeps `sha` reachable. */
    readonly ref: string;
    /** The stash-shaped commit: its tree is the working tree, its second parent's tree the index. */
    readonly sha: string;
    /** True when the repository had no commit yet, so the commit rests on an empty root commit. */
    readonly unborn: boolean;
}

/** The two trees of a snapshot. */
export interface Trees {
    readonly indexTree: string;
    readonly worktreeTree: string;
}

/** The NUL-terminated records of `-z` output, as bytes. */
const splitNul = (bytes: Buffer): Buffer[] => {
    const records: Buffer[] = [];
    let start = 0;

    for (let index = bytes.indexOf(0); index !== -1; index = bytes.indexOf(0, start)) {
        if (index > start) {
            records.push(bytes.subarray(start, index));
        }

        start = index + 1;
    }

    return records;
};

const joinNul = (records: ReadonlyArray<Buffer>): Buffer => Buffer.concat(records.flatMap((record) => [record, Buffer.from([0])]));

/** The absolute path, as bytes, of a worktree-relative path git printed. */
const absolutePath = (cwd: string, path: Buffer): Buffer => Buffer.concat([Buffer.from(`${cwd}/`), path]);

/**
 * A directory that holds plain files now: a path git still has as a file (or lists as deleted) that was replaced by a
 * directory. `update-index --add` refuses it ("is a directory - add individual files instead"), and the files inside
 * are listed under their own names. A directory with its own `.git` is a submodule and stays.
 */
const isPlainDirectory = (cwd: string, path: Buffer): boolean => {
    const target = absolutePath(cwd, path);

    try {
        return lstatSync(target).isDirectory() && !existsSync(Buffer.concat([target, Buffer.from("/.git")]));
    } catch {
        return false;
    }
};

/** The empty tree of this repository's hash algorithm (also writes it, so every command can resolve it). */
const emptyTree = async (cwd: string): Promise<string> => {
    const { stdout } = await git(["mktree"], { cwd, input: "" });

    return stdout.trim();
};

/** The commit `HEAD` names, or `null` while the branch is unborn. */
const headCommit = async (cwd: string): Promise<string | null> => {
    const { exitCode, stdout } = await git(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"], { cwd, lenient: true });

    return exitCode === 0 && stdout.trim() !== "" ? stdout.trim() : null;
};

/**
 * Copies the live index to a private file next to it and runs `callback` with `GIT_INDEX_FILE` pointing there. The
 * live index may itself be an inherited `GIT_INDEX_FILE` (a `git commit -a` or `git commit &lt;path>` hook gets a
 * temporary index), and `git rev-parse --git-path index` answers with whichever one the commit will read.
 *
 * The copy keeps the modification time of the original: git calls an entry "racy" when it is not older than its
 * index file, and then compares content instead of trusting size and time. A fresh copy would be newer than every
 * entry, so an edit made in the same second as the last `git add`, with the same size, would look clean.
 */
export const withPrivateIndex = async <T>(cwd: string, gitDirectory: string, callback: (environment: Record<string, string>) => Promise<T>): Promise<T> => {
    const live = await gitOut(["rev-parse", "--path-format=absolute", "--git-path", "index"], { cwd });
    const copy = join(gitDirectory, `vis-staged-${buildRunId()}.index`);

    try {
        try {
            const times = statSync(live);

            copyFileSync(live, copy);
            // A microsecond earlier than the original: rounding may only ever make entries look *more* racy.
            utimesSync(copy, times.atimeMs / 1000, times.mtimeMs / 1000 - 0.000_001);
        } catch (error) {
            // No index file yet is an empty index; git reads a missing file as one.
            if ((error as NodeJS.ErrnoException).code !== "ENOENT") {
                throw error;
            }
        }

        return await callback({ GIT_INDEX_FILE: copy });
    } finally {
        rmSync(copy, { force: true });
        rmSync(`${copy}.lock`, { force: true });
    }
};

/**
 * The trees of the index and of the tracked working tree as they stand now, built in a private copy of the index so
 * neither the index nor the working tree is touched. What `git stash create` captures, without the stash: the index
 * as `write-tree` writes it, then every path that differs between `HEAD` and the working tree (modifications and
 * deletions, and a path that was unstaged but is still on disk) added to the copy. Untracked files are not part of
 * it. Intent-to-add entries are left out of both, as they cannot be written to a tree.
 */
export const snapshotTrees = async (cwd: string, gitDirectory: string): Promise<Trees> =>
    withPrivateIndex(cwd, gitDirectory, async (env) => {
        const intentToAdd = await getIntentToAddPaths(cwd, env);

        if (intentToAdd.length > 0) {
            await git(["update-index", "--force-remove", "-z", "--stdin"], { cwd, env, input: `${intentToAdd.join("\u0000")}\u0000` });
        }

        const indexTree = await gitOut(["write-tree"], { cwd, env });
        const head = (await headCommit(cwd)) ?? (await emptyTree(cwd));
        const { stdout: changed } = await gitBytes(["diff-index", "--name-only", "-z", head, "--"], { cwd, env });
        const paths = splitNul(changed).filter((path) => !isPlainDirectory(cwd, path));

        // `--ignore-skip-worktree-entries`: a skip-worktree path is not in the working tree by design (sparse checkout,
        // or the user said so), and `--remove` would take its entry out of the snapshot, as if the user had deleted it.
        if (paths.length > 0) {
            await gitBytes(["update-index", "--add", "--remove", "--ignore-skip-worktree-entries", "-z", "--stdin"], { cwd, env, input: joinNul(paths) });
        }

        return { indexTree, worktreeTree: await gitOut(["write-tree"], { cwd, env }) };
    });

/**
 * Writes the backup: a stash-shaped commit (the working tree as its tree, `HEAD` and a commit of the index as its
 * parents, so `git stash apply --index &lt;sha>` restores it) and a private ref pointing at it. Neither the index nor
 * the working tree is touched, and the ref exists when this returns: the caller may change anything after that.
 *
 * Returns `null` when the index and the working tree both equal `HEAD` (nothing to lose). A repository without a
 * commit has no `HEAD` to hang the commit on, so it rests on an empty root commit.
 */
export const createBackup = async (cwd: string, gitDirectory: string): Promise<Backup | null> => {
    const trees = await snapshotTrees(cwd, gitDirectory);
    const head = await headCommit(cwd);
    const headTree = head === null ? await emptyTree(cwd) : await gitOut(["rev-parse", `${head}^{tree}`], { cwd });

    if (trees.indexTree === headTree && trees.worktreeTree === headTree) {
        return null;
    }

    const commit = (tree: string, parents: ReadonlyArray<string>, message: string): Promise<string> =>
        gitOut(["-c", "commit.gpgsign=false", "commit-tree", tree, ...parents.flatMap((parent) => ["-p", parent]), "-m", message], { cwd, env: BACKUP_IDENTITY });

    const base = head ?? (await commit(headTree, [], "vis staged: empty base of a repository without a commit"));
    const indexCommit = await commit(trees.indexTree, [base], "vis staged: index");
    const id = buildRunId();
    const sha = await commit(trees.worktreeTree, [base, indexCommit], `${STASH_MESSAGE_PREFIX}-${id}`);
    const ref = `${BACKUP_REF_PREFIX}/${id}`;

    // The empty old value makes git refuse to overwrite a ref that exists.
    await git(["update-ref", ref, sha, ""], { cwd });

    // `git commit -a` and `git commit <path>` run their hook on an index of their own; the real one holds more.
    const live = await gitOut(["rev-parse", "--path-format=absolute", "--git-path", "index"], { cwd });
    const foreignIndex = live !== join(gitDirectory, "index");

    return { foreignIndex, indexTree: trees.indexTree, ref, sha, unborn: head === null };
};

/** Does this ref still resolve to this commit? */
export const refPointsAt = async (cwd: string, ref: string, sha: string): Promise<boolean> => {
    const { exitCode, stdout } = await git(["rev-parse", "--verify", "--quiet", ref], { cwd, lenient: true });

    return exitCode === 0 && stdout.trim() === sha;
};

/** Deletes the backup ref, and with it the only reason to keep the commit. A ref that is already gone is fine. */
export const dropBackup = async (cwd: string, backup: Backup | null): Promise<void> => {
    if (backup === null) {
        return;
    }

    const { exitCode } = await git(["update-ref", "-d", backup.ref, backup.sha], { cwd, lenient: true });

    if (exitCode !== 0 && (await refPointsAt(cwd, backup.ref, backup.sha))) {
        throw new GetBackupStashError(`Could not delete the backup ref ${backup.ref}. Delete it with: git update-ref -d ${backup.ref}`);
    }
};

/** What to tell the user about a backup that was kept: where it is, how to restore it, how to get rid of it. */
export const describeBackup = (backup: Backup): string => {
    const base = backup.unborn ? " The repository has no commit yet, so the backup rests on an empty root commit." : "";
    const head = `Backup is preserved under ${backup.ref} (commit ${backup.sha.slice(0, 7)}).${base}`;
    const tail = `Delete it with: git update-ref -d ${backup.ref}`;

    if (backup.foreignIndex === true) {
        // `git reset --hard` would act on the real index, which holds what this commit leaves out.
        return `${head} It was taken from the temporary index of a commit, so do not run git reset --hard (it would drop what is staged outside that commit). Restore a file with: git restore --source=${backup.sha} --worktree -- <path> (name the files: with '.' git would also delete every file the backup does not hold). ${tail}`;
    }

    return `${head} Restore with: git reset --hard && git stash apply --index ${backup.sha} (the reset discards uncommitted changes). ${tail}`;
};

/**
 * Resolves the stash commit sha for the entry carrying `message`, using the
 * `refs/stash` reflog so the match is on our own unique message rather than on
 * a stack position another checkout can shift.
 */
const findStashShaByMessage = async (cwd: string, message: string): Promise<string | null> => {
    const { exitCode, stdout } = await git(["reflog", "--format=%H %gs", "refs/stash"], { cwd, lenient: true });

    if (exitCode !== 0) {
        return null;
    }

    for (const line of stdout.split(/\r?\n/)) {
        const separator = line.indexOf(" ");

        if (separator !== -1 && line.slice(separator + 1).includes(message)) {
            return line.slice(0, separator);
        }
    }

    return null;
};

/**
 * Stashes every unstaged change and untracked file on top of the index,
 * leaving only staged content in the working tree. Unlike
 * {@link createBackup}, this uses `git stash push --include-untracked`
 * because the backup does not capture untracked files.
 *
 * Returns the stash commit sha so the caller can drop or apply it later.
 */
export const createHideAllStash = async (cwd: string): Promise<string | null> => {
    const message = buildMessage();
    const { exitCode, stderr, stdout } = await git(["stash", "push", "--keep-index", "--include-untracked", "--quiet", "-m", message], { cwd, lenient: true });

    if (exitCode !== 0) {
        // A stash that was made before the command failed holds the user's changes and is as good as one that was not reported
        // as failed; otherwise nothing was hidden, and a run that went on as if it had would run the tasks over the unstaged edits.
        const made = await findStashShaByMessage(cwd, message);

        if (made !== null) {
            return made;
        }

        throw new GitError(`Could not set the unstaged changes and untracked files aside (git stash push failed with exit code ${String(exitCode)}): ${stderr.trim()}`, stderr);
    }

    const note = stdout.trim();
    // A "No local changes to save" message means nothing was stashed — signal that to the caller.

    if (note.length > 0 && /no local changes/i.test(note)) {
        return null;
    }

    // Resolve by our unique message, never `stash@{0}`: the stash stack is
    // shared with every linked worktree, so a concurrent `vis staged` there can
    // push between our own push and this lookup. Taking index 0 would then hand
    // back *their* stash, and the pop below would restore their working tree
    // into ours.
    return findStashShaByMessage(cwd, message);
};

/**
 * The trees a backup holds: the working tree it was taken from, and the index (stored as the second parent's tree).
 */
export const readBackupTrees = async (cwd: string, sha: string): Promise<Trees> => {
    const [worktreeTree, indexTree] = await Promise.all([
        gitOut(["rev-parse", `${sha}^{tree}`], { cwd }),
        gitOut(["rev-parse", `${sha}^2^{tree}`], { cwd }),
    ]);

    return { indexTree, worktreeTree };
};

/**
 * Resolves a stash commit sha to the live `stash@{N}` reference.
 * Uses the reflog for `refs/stash` rather than `git stash list` so
 * matching is exact (sha equality) and robust against concurrent
 * pushes/drops shifting entry indices.
 */
const findStashRefBySha = async (cwd: string, sha: string): Promise<string | null> => {
    const { exitCode, stdout } = await git(["reflog", "--format=%H %gd", "refs/stash"], { cwd, lenient: true });

    if (exitCode !== 0) {
        return null;
    }

    for (const line of stdout.split(/\r?\n/)) {
        const [entrySha, ref] = line.split(/\s+/, 2);

        if (entrySha === sha && ref !== undefined) {
            return ref;
        }
    }

    return null;
};

/** Is the stash commit still in the object database? */
const isReachable = async (cwd: string, sha: string): Promise<boolean> => {
    const { exitCode } = await git(["rev-parse", "--verify", "--quiet", `${sha}^{commit}`], { cwd, lenient: true });

    return exitCode === 0;
};

/**
 * Resolves `sha` to its live `stash@{N}` reference and re-checks that the
 * reference still points at it.
 *
 * `drop` is the one operation git refuses to take a raw commit for, so it needs
 * a stack position — and positions shift whenever any checkout of this
 * repository pushes or drops a stash. Re-reading immediately before use keeps
 * us from deleting an entry that became someone else's between the two calls.
 */
const resolveDroppableRef = async (cwd: string, sha: string): Promise<string | null> => {
    const reference = await findStashRefBySha(cwd, sha);

    if (reference === null) {
        return null;
    }

    const { exitCode, stdout } = await git(["rev-parse", "--verify", "--quiet", reference], { cwd, lenient: true });

    return exitCode === 0 && stdout.trim() === sha ? reference : null;
};

/** Drops the stash entry that resolves to `sha`, if one is present. */
const dropStashEntry = async (cwd: string, sha: string): Promise<void> => {
    const reference = await resolveDroppableRef(cwd, sha);

    if (reference === null) {
        return;
    }

    await git(["stash", "drop", "--quiet", reference], { cwd });
};

/** One record of `git diff-tree -r --raw -z`. */
interface TreeChange {
    readonly dstMode: string;
    readonly dstSha: string;
    readonly path: Buffer;
    readonly status: string;
}

const parseTreeChanges = (output: Buffer): TreeChange[] => {
    const tokens = splitNul(output);
    const changes: TreeChange[] = [];

    // `:<src mode> <dst mode> <src sha> <dst sha> <status>` then the path, each NUL-terminated.
    for (let index = 0; index + 1 < tokens.length; index += 2) {
        const header = tokens[index]?.toString("latin1");
        const path = tokens[index + 1];

        if (header?.startsWith(":") && path !== undefined) {
            const [, dstMode = "", , dstSha = "", status = ""] = header.slice(1).split(" ");

            changes.push({ dstMode, dstSha, path, status: status.charAt(0) });
        }
    }

    return changes;
};

/**
 * Puts the index and the tracked working tree back to what the backup holds, without `git reset --hard` and without
 * the stash. Untracked files are never touched, except that a file a task staged but the original state did not
 * track is unstaged and left on disk.
 *
 *  1. Entries the tasks added to the index (and intent-to-add entries) that the backup's working tree does not hold
 *     are taken out of the index, so the next step cannot delete their files.
 *  2. `git read-tree --reset -u &lt;working tree>` makes the index and the files the working tree of the backup: this
 *     is where the user's unstaged edits come back, in one step, and it re-applies sparse-checkout.
 *  3. Files the original state had deleted from the working tree (still in the index) are deleted again.
 *  4. The index entries that differ between the working tree and the index of the backup are set to the index's.
 *
 * An interrupted rollback leaves the backup ref in place, and nothing runs before the files are back: after step 2
 * everything the user had is on disk, and only the index is not yet what it was. `beforeFirstChange` runs once
 * everything is read and before the first write, so the caller knows from then on that the state is the rollback's.
 */
export const applyBackup = async (cwd: string, backup: Backup | null, hooks: { readonly beforeFirstChange?: () => void } = {}): Promise<void> => {
    if (backup === null) {
        throw new GetBackupStashError("Backup was not found — can't revert working tree.");
    }

    const { exitCode } = await git(["rev-parse", "--verify", "--quiet", `${backup.sha}^{commit}`], { cwd, lenient: true });

    if (exitCode !== 0) {
        throw new GetBackupStashError(`Backup ${backup.sha} is no longer reachable — can't revert working tree.`);
    }

    await restoreTrees(cwd, await readBackupTrees(cwd, backup.sha), hooks);
};

/** Puts the index and the tracked working tree back to the two trees of a snapshot; the steps are those of {@link applyBackup}. */
export const restoreTrees = async (cwd: string, { indexTree, worktreeTree }: Trees, hooks: { readonly beforeFirstChange?: () => void } = {}): Promise<void> => {
    const { stdout: added } = await gitBytes(["diff-index", "--cached", "--name-only", "--diff-filter=A", "-z", "--no-renames", worktreeTree, "--"], { cwd });

    hooks.beforeFirstChange?.();

    if (added.length > 0) {
        await gitBytes(["update-index", "--force-remove", "-z", "--stdin"], { cwd, input: added });
    }

    await git([...NO_SUBMODULE_RECURSE, "read-tree", "--reset", "-u", worktreeTree], { cwd });

    const { stdout: raw } = await gitBytes(["diff-tree", "-r", "--raw", "-z", "--no-renames", worktreeTree, indexTree], { cwd });
    const changes = parseTreeChanges(raw);

    for (const change of changes) {
        // In the index but not in the working tree: the user had deleted the file, and a task may have written it again.
        if (change.status === "A" && change.dstMode !== "160000") {
            const target = absolutePath(cwd, change.path);

            try {
                if (!lstatSync(target).isDirectory()) {
                    unlinkSync(target);
                }
            } catch {
                // Already gone.
            }
        }
    }

    if (changes.length > 0) {
        // A removal is a record with mode 0 and the all-zero id, which `diff-tree` already prints for a deletion.
        const records = Buffer.concat(changes.map((change) => Buffer.concat([Buffer.from(`${change.dstMode} ${change.dstSha} 0\t`, "latin1"), change.path, Buffer.from([0])])));

        await gitBytes(["update-index", "--add", "--replace", "-z", "--index-info"], { cwd, input: records });
    }

    // Best effort: only makes the next `git status` quick again.
    await git(["update-index", "-q", "--refresh"], { cwd, lenient: true });
};

/**
 * Pops the hide-all stash back onto the working tree — restoring
 * previously-hidden unstaged edits and untracked files. The index is
 * left untouched so task-driven edits that we already re-staged
 * survive the restore.
 */
export const popHideAllStash = async (cwd: string, sha: string | null, gitDirectory?: string): Promise<void> => {
    if (sha === null) {
        return;
    }

    if (!(await isReachable(cwd, sha))) {
        return;
    }

    // `git stash apply` merges the stash into what the tasks left, and a merge that conflicts leaves markers in the files and
    // conflict entries in the index. The state before it is taken first, so a failed apply can be undone.
    const before = await snapshotTrees(cwd, gitDirectory ?? (await getGitDirectory(cwd)));

    // `pop` is apply-then-drop, and only the drop half needs a stack position.
    // Splitting it means the restore is pinned to our own commit. Throws on a
    // conflicting apply exactly as `git stash pop` did, leaving the entry in
    // place for the user to resolve.
    try {
        await git(["stash", "apply", "--quiet", sha], { cwd });
    } catch (error) {
        try {
            await restoreTrees(cwd, before);
        } catch {
            // The stash entry is untouched, and so is the rest of what the user has; the caller says where it is.
        }

        throw error;
    }

    await dropStashEntry(cwd, sha);
};

export { STASH_MESSAGE_PREFIX };
