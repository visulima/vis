import { lstatSync, readFileSync, unlinkSync, writeFileSync } from "node:fs";

import { isAccessibleSync } from "@visulima/fs";
import { join, relative as relativePath } from "@visulima/path";

import { GitError, RestoreOriginalStateError } from "../errors";
import type { RecoveryState } from "../recovery-state";
import { describeKeptPatch, removeHiddenPatch, removeRecoveryState, shellQuote, STATE_VERSION, writeHiddenPatch, writeRecoveryState } from "../recovery-state";
import type { RunOptions } from "../types";
import {
    capturePatch,
    checkoutPaths,
    getFiles,
    getIntentToAddPaths,
    getMergeOwnPaths,
    getPartiallyStagedFiles,
    getUnstagedPaths,
    getUntrackedFiles,
    hasInsertionOnlyHunk,
    keepsLineNumbering,
    removeFromIndex,
    splitMergeIncoming,
    splitPatchByFile,
    updateIndexAgain,
} from "./diff";
import { assertGitVersion, getGitDirectory, getWorkTree, git, gitBytes, headTreeSha, isGitRepo, writeIndexTree } from "./exec";
import type { Backup } from "./stash";
import { applyBackup, createBackup, createHideAllStash, describeBackup, dropBackup, popHideAllStash, readBackupTrees, snapshotTrees, withPrivateIndex } from "./stash";

/**
 * The files git keeps in its directory while an operation is half done. A run must leave them as it found them:
 * they say which commit a `git commit` is about to finish.
 */
const MID_OPERATION_FILES = ["MERGE_HEAD", "MERGE_MODE", "MERGE_MSG", "CHERRY_PICK_HEAD", "REVERT_HEAD", "REBASE_HEAD"] as const;

/** The lines of context around each hunk of the patch that places the hidden hunks by content. */
const EXACT_PATCH_CONTEXT = 3;

/** The unstaged hunks of one hidden file, without context lines and with it (see `GitWorkflow.hiddenParts`). */
interface HiddenPart {
    readonly exact: Buffer;
    readonly numbered: Buffer;
    readonly path: string;
}

interface MergeFile {
    readonly body: Buffer | null;
    readonly existed: boolean;
    readonly name: string;
}

/**
 * Encapsulates the full git side-effect sequence around task execution:
 * take a backup (a private ref, not a stash entry), hide unstaged deltas, run tasks, re-stage fixes,
 * reapply hidden deltas, and revert on failure. Mirrors lint-staged's
 * GitWorkflow state machine with equivalent flag behavior.
 */
export class GitWorkflow {
    public stagedFiles: string[] = [];

    public partiallyStaged: string[] = [];

    /** Staged files left out because a merge in progress brought them in from the merged branch (0 outside a merge). */
    public mergeIncomingSkipped = 0;

    public workTree = "";

    public gitDir = "";

    /** Index tree sha captured at the end of `prepare()`, before tasks run. */
    public preTaskIndexTree = "";

    /** Index tree sha captured at the end of `applyModifications()`, after tasks' in-place edits are staged. */
    public postTaskIndexTree = "";

    /** HEAD tree sha captured in `prepare()` — used to detect empty-after-revert commits. */
    public headTree = "";

    /** Becomes true after a successful `revert()` so the caller can skip the unstaged-patch re-apply that would duplicate the restored deltas. */
    public revertApplied = false;

    /** Emitted by `prepare()` when we skip the backup but still have partially-staged files — the caller can surface this to the user. */
    public warnings: string[] = [];

    /**
     * Whether `prepare()` writes the recovery state of the run. Only a run that holds the run lock of the worktree may:
     * the files are told apart from a dead run's by the lock, so a run without it touches none.
     */
    public recordRecoveryState = false;

    /** Writes the recovery state; replaceable for tests. */
    public writeRecoveryState: (gitDirectory: string, state: RecoveryState) => string = writeRecoveryState;

    /** Writes the patch of the hidden hunks when there is no backup to hold them; replaceable for tests. */
    public writeHiddenPatch: (gitDirectory: string, patch: Buffer) => string = writeHiddenPatch;

    /** A line to show once the cleanup is done, when the state file could not be removed with the backup. */
    public cleanupWarning: string | undefined;

    private readonly cwd: string;

    /** The state file this run wrote, until it is removed together with the backup. */
    private statePath: string | null = null;

    /** True once `restoreUnstagedChanges()` has put the hidden hunks back. */
    private patchApplied = false;

    /** True once `applyModifications()` has refreshed the index after the tasks: from then on the tree differs from the backup on purpose. */
    private modificationsApplied = false;

    /**
     * The file that holds the hidden hunks of a run without a backup, from before they are taken out of the working tree
     * until they are back. It is the only copy of them outside the files themselves, so it is deleted only after a restore
     * that git reported as done, and kept (and named in the error) when the restore fails.
     */
    private hiddenPatchPath: string | null = null;

    /** What the state file holds, kept to rewrite it when a task group is added. */
    private recorded: RecoveryState | null = null;

    /** True once a warning about the task groups that could not be recorded was handed out. */
    private groupWarningGiven = false;

    /** True from the moment `hideUnstagedChanges()` starts taking the hunks out of the files: it may fail with some of them already out. */
    private hideInFlight = false;

    /** True once a `revert()` has begun writing. A cut-off rollback may already have put the unstaged deltas back. */
    private rollbackStarted = false;

    /** True once the intent-to-add markers are back in the index. */
    private intentToAddRestored = false;

    private readonly options: RunOptions;

    /** The unstaged hunks of the hidden files, without context lines. */
    private patch: Buffer | null = null;

    /** The same hunks with the lines around them, which pin each to its place by content. */
    private exactPatch: Buffer | null = null;

    /** The files `hideUnstagedChanges()` took the hunks out of. */
    private hiddenPaths: string[] = [];

    /** Without a backup: the hunks of each hidden file on its own, to tell after a cut-off hide which files still hold theirs. */
    private hiddenParts: HiddenPart[] = [];

    /**
     * The error of a restore that failed. The merge of a failed restore leaves conflict markers in the files, and a second
     * attempt would merge into those, so the run reports the first failure again and touches nothing.
     */
    private restoreFailure: RestoreOriginalStateError | null = null;

    private backup: Backup | null = null;

    private merge: MergeFile[] = [];

    private readonly shouldStash: boolean;

    private readonly shouldHidePartial: boolean;

    private readonly shouldHideUnstaged: boolean;

    private readonly shouldHideAll: boolean;

    /** Sha of the hide-all push stash (if `--hide-all` is set), tracked separately from the backup (a private ref, not a stash entry). */
    private hideAllStashSha: string | null = null;

    /** True once the hide-all stash was applied and dropped again. */
    private hideAllPopped = false;

    /** True once putting the hide-all stash back failed: the entry stays where it is, and a second try would only fail again. */
    private hideAllPopFailed = false;

    /** Paths that were `git add -N`'d (intent-to-add) — removed from the index before stashing, restored after. */
    private intentToAddPaths: string[] = [];

    /** Untracked files observed at the end of `prepare()`. Diffed post-run to detect task-created files for `--autoStage`. */
    private preTaskUntracked: ReadonlySet<string> = new Set();

    public constructor(options: RunOptions) {
        this.cwd = options.cwd ?? process.cwd();
        this.options = options;
        this.shouldStash = options.stash !== false && options.diff === undefined;
        this.shouldHidePartial = options.hidePartiallyStaged !== false;
        this.shouldHideUnstaged = options.hideUnstaged === true;
        this.shouldHideAll = options.hideAll === true;
    }

    public async prepare(): Promise<void> {
        if (!(await isGitRepo(this.cwd))) {
            throw new GitError(`Not a git repository: ${this.cwd}`);
        }

        await assertGitVersion(this.cwd);

        this.workTree = await getWorkTree(this.cwd);
        this.gitDir = await getGitDirectory(this.cwd);

        // Run path-discovery git commands from the worktree root so the output is consistently worktree-relative.
        // `git diff --name-only` and `git status --porcelain` both emit paths relative to cwd, and `diff.relative=true`
        // in a runner's global config (observed on GitHub Actions) makes a subdir cwd silently strip the prefix —
        // see the "subdirectory of the repo" integration test, which staged `pkg/child/a.txt` but received `a.txt`.
        const allStagedFiles = await getFiles({ cwd: this.workTree, diff: this.options.diff, diffFilter: this.options.diffFilter, workTree: this.workTree });

        // A merge commit stages the whole incoming diff. Only the merge's own changes (conflict resolutions, manual edits) are checked;
        // `--diff` runs compare a git range, not the index, so the merge filter does not apply there.
        const mergeOwn = this.options.diff === undefined ? await getMergeOwnPaths(this.workTree) : null;

        if (mergeOwn === null) {
            this.stagedFiles = allStagedFiles;
        } else {
            const split = splitMergeIncoming(allStagedFiles, mergeOwn, this.workTree);

            this.stagedFiles = split.kept;
            this.mergeIncomingSkipped = split.skipped;
        }

        this.partiallyStaged = this.stagedFiles.length === 0 ? [] : await getPartiallyStagedFiles(this.workTree);

        this.snapshotMergeState();

        this.intentToAddPaths = await getIntentToAddPaths(this.workTree);

        // The backup is written, and its ref exists, before anything below touches the index or a file: from here on
        // a run that dies at any point leaves the user's index and working tree recoverable from that ref.
        if (this.shouldStash) {
            this.backup = await createBackup(this.workTree, this.gitDir);

            // The record follows the backup and comes before the first change: the intent-to-add removal, the hide and every task.
            await this.recordState();
        } else if (this.partiallyStaged.length > 0) {
            // Without a backup the hunks rest in a patch file of the git directory, from before they leave the files until they are back.
            this.warnings.push(
                "Running with --no-stash on partially-staged files — unstaged changes are written to a patch file in the git directory before they are taken out of the working tree, "
                + "and kept there (the error names it) if putting them back after the tasks fails.",
            );
        }

        // Intent-to-add entries crash `git stash push` ("Entry '...' not uptodate. Cannot merge.", lint-staged issue #990)
        // and cannot be written to a tree. Remove them from the index; applyModifications re-marks them with
        // `--intent-to-add` afterwards so the user's "declared but not yet committed" state is preserved.
        if (this.intentToAddPaths.length > 0) {
            await removeFromIndex(this.intentToAddPaths, { cwd: this.workTree });
        }

        if (this.shouldHideAll) {
            // --hide-all captures untracked + unstaged via `git stash push --include-untracked`; popped in cleanup.
            this.hideAllStashSha = await createHideAllStash(this.workTree);
        } else {
            await this.hideUnstagedChanges();
        }

        // Snapshot trees AFTER hiding unstaged changes so the baseline is the content tasks will actually see.
        this.preTaskIndexTree = this.stagedFiles.length === 0 ? "" : await writeIndexTree(this.workTree);
        this.postTaskIndexTree = this.preTaskIndexTree;
        this.headTree = await headTreeSha(this.workTree);

        // Snapshot the untracked set so `applyModifications({ autoStage: true })` can diff before/after
        // and stage only the files that tasks created during this run.
        this.preTaskUntracked = new Set(await getUntrackedFiles(this.workTree));
    }

    /**
     * Refreshes the index against the working tree, so task edits
     * (including deletions of already-tracked files) are re-staged.
     * Uses `git update-index --again` for parity with lint-staged v17,
     * which behaves correctly when the original commit used a pathspec.
     */
    public async applyModifications({ autoStage = false }: { readonly autoStage?: boolean } = {}): Promise<void> {
        if (this.stagedFiles.length === 0) {
            return;
        }

        this.modificationsApplied = true;

        const worktreeRelative = this.stagedFiles.map((path) => relativePath(this.workTree, path));

        await updateIndexAgain(worktreeRelative, { cwd: this.workTree });

        // --autoStage: diff untracked set vs pre-run and stage anything new.
        // Only files that didn't exist as untracked before the run count — pre-existing untracked files stay untouched.
        if (autoStage) {
            const postUntracked = await getUntrackedFiles(this.workTree);
            const newFiles = postUntracked.filter((path) => !this.preTaskUntracked.has(path));

            if (newFiles.length > 0) {
                const pathspec = `${newFiles.join("\u0000")}\u0000`;

                await git(["add", "--pathspec-from-file=-", "--pathspec-file-nul", "--"], { cwd: this.workTree, input: pathspec });
            }
        }

        // Intent-to-add paths were removed from the index in prepare(), where git cannot stash them.
        // Re-mark them with `--intent-to-add` to preserve the user's original declaration — promoting them to a
        // real staged add would commit content the user hadn't yet approved for commit.
        await this.restoreIntentToAdd();

        this.postTaskIndexTree = await writeIndexTree(this.workTree);
    }

    /** True when tasks modified at least one staged file's content (index tree changed). */
    public indexTreeChanged(): boolean {
        return this.preTaskIndexTree.length > 0 && this.postTaskIndexTree.length > 0 && this.preTaskIndexTree !== this.postTaskIndexTree;
    }

    /** True when the post-task index tree matches HEAD — i.e. tasks reverted every staged change. */
    public postTaskIndexMatchesHead(): boolean {
        return this.postTaskIndexTree.length > 0 && this.headTree.length > 0 && this.postTaskIndexTree === this.headTree;
    }

    /**
     * Re-applies the hidden unstaged patch. Falls back to 3-way on conflict.
     * Skips silently when `revert()` already restored the working tree from the backup,
     * since the stash already carries those deltas and re-applying would duplicate them.
     * When `--hide-all` is active this is also a no-op — the `popHideAllStash()` call in
     * `cleanup()` handles restore for that mode.
     */
    public async restoreUnstagedChanges(): Promise<void> {
        if (this.revertApplied || this.patch === null || this.shouldHideAll) {
            return;
        }

        if (this.restoreFailure !== null) {
            throw this.restoreFailure;
        }

        const numberArguments: ReadonlyArray<string> = ["apply", "--whitespace=nowarn", "--recount", "--unidiff-zero"];
        // Without `--unidiff-zero`, a hunk at the start or the end of a file must match there: the check below is of content.
        const anchoredArguments: ReadonlyArray<string> = ["apply", "--whitespace=nowarn", "--recount"];
        let { exactPatch, patch } = this;

        this.patchApplied = true;

        // A rollback that was cut off may already have put the hidden hunks of some files back with the rest of the working
        // tree, and a hide that failed may not have taken them out of some; applying them again would duplicate them. A
        // file has its hunks when its patch can be taken out again: the context lines make the check one of content, where a
        // hunk of removed lines alone would be taken out of any file. It is made file by file, so that a file that still
        // needs its hunks does not hide that the others have them.
        if (this.backup === null && this.hideInFlight && this.hiddenParts.length > 0) {
            // With no backup the patch file is the only other copy of the hunks, and it is deleted once they are back: a guess that
            // they are back (a patch of lines identical to others can be taken out of a file that never had it) would lose them.
            // Nothing has run yet, so a file holds its hunks when git still sees them as the difference to the index, and has
            // them hidden when it sees none; anything else is not a state this can vouch for.
            const stillHidden = await this.hiddenPartsStillHidden();

            if (stillHidden.length === 0) {
                this.settleHidden();

                return;
            }

            patch = Buffer.concat(stillHidden.map((part) => part.numbered));
            exactPatch = Buffer.concat(stillHidden.map((part) => part.exact));
        } else if (this.rollbackStarted || this.hideInFlight) {
            const numbered = splitPatchByFile(patch);
            const exactParts = exactPatch === null ? [] : splitPatchByFile(exactPatch);
            const wanted: number[] = [];

            for (const [index, part] of exactParts.entries()) {
                const alreadyThere = await gitBytes([...anchoredArguments, "--reverse", "--check"], { cwd: this.workTree, input: part, lenient: true });

                if (alreadyThere.exitCode !== 0) {
                    wanted.push(index);
                }
            }

            if (wanted.length === 0 && exactParts.length > 0) {
                this.settleHidden();

                return;
            }

            // The two patches list the same files in the same order; when they do not, nothing is taken out.
            if (numbered.length === exactParts.length) {
                patch = Buffer.concat(wanted.map((index) => numbered[index] as Buffer));
                exactPatch = Buffer.concat(wanted.map((index) => exactParts[index] as Buffer));
            }
        }

        const exact = exactPatch ?? patch;

        // A hunk that only inserts lines is placed by its line number, so it goes where it was written only when no task added or
        // removed a line of the file. Otherwise it is placed by the lines around it.
        //
        // KNOWN LIMIT: a hunk that replaces or deletes lines is anchored by its old lines, searched outward from its old line number
        // (zero context). When a task added or removed lines above it, an identical line that sits nearer to that number than the
        // line the user changed takes the hunk, silently: the wrong line is replaced or deleted. Trying the context patch first
        // (as for an insertion) fixes that case and breaks another: in a file with identical blocks, where a task changed a line
        // next to the hunk, the context of a block the user never touched matches, and the hunk lands there. A merge first
        // (`git apply --3way`) places both, but it conflicts where a formatter appends right after the user's last-line edit, so it
        // needs a fallback that is a guess again. None of these is a rule that never misplaces a hunk, so the placement stays as it was.
        const byNumber = !hasInsertionOnlyHunk(patch) || (await this.tasksKeptLineNumbering());
        let firstError: string | undefined;

        try {
            await gitBytes(numberArguments, { cwd: this.workTree, input: byNumber ? patch : exact });

            this.settleHidden();

            return;
        } catch (error) {
            firstError = error instanceof GitError ? error.stderr : String(error);
        }

        try {
            await this.threeWayApply(numberArguments, exact);
        } catch (error) {
            const detail = error instanceof GitError && error.stderr ? error.stderr : String(error);

            // With a backup the hunks are in it; without one they are in the patch file `hideUnstagedChanges()` wrote, which stays.
            const kept = this.backup === null
                ? this.hiddenPatchPath === null ? "" : describeKeptPatch(this.workTree, this.hiddenPatchPath)
                : `Original changes remain in the backup. ${describeBackup(this.backup)}`;

            this.restoreFailure = new RestoreOriginalStateError(
                `Failed to re-apply unstaged changes after running tasks. ${kept}\n`
                + `First attempt: ${firstError ?? "(no stderr)"}\nSecond attempt: ${detail}`,
                { cause: error as Error },
            );

            throw this.restoreFailure;
        }

        this.settleHidden();
    }

    /**
     * Drops the backup once the working tree and index hold exactly what
     * the backup holds, so nothing is lost by dropping it. Otherwise the backup
     * is kept. Call only after the hidden unstaged changes have been put back.
     */
    public async releaseBackupIfRestored(): Promise<void> {
        if (this.backup === null) {
            return;
        }

        const backup = await readBackupTrees(this.workTree, this.backup.sha);
        const now = await snapshotTrees(this.workTree, this.gitDir);

        if (now.worktreeTree !== backup.worktreeTree || now.indexTree !== backup.indexTree) {
            return;
        }

        await this.dropBackup();
    }

    /**
     * Puts the original changes back from the backup before an emptied commit is aborted. Skipped under
     * --hide-all, where restoring the backup would collide with the hide-all stash popped in cleanup.
     */
    public async revertForEmptyCommit(): Promise<void> {
        if (this.shouldHideAll) {
            return;
        }

        await this.revert();
    }

    /** Restores index + working tree from the backup and drops it. */
    public async revert(): Promise<void> {
        if (this.backup === null) {
            return;
        }

        try {
            await applyBackup(this.workTree, this.backup, {
                beforeFirstChange: () => {
                    this.rollbackStarted = true;
                },
            });
        } catch (error) {
            throw new RestoreOriginalStateError(`Revert failed while restoring the backup. ${describeBackup(this.backup)}`, {
                cause: error as Error,
            });
        }

        await this.dropBackup();

        // Restore the intent-to-add markers we removed in prepare() — on a revert we want the
        // pre-run state exactly, including the declarative "planned to add" index entries.
        await this.restoreIntentToAdd();

        this.revertApplied = true;
    }

    /** Puts back everything the run set aside, so that a failure to do so fails the run: the hidden hunks and the `--hide-all` stash. */
    public async restoreHidden(): Promise<void> {
        await this.restoreUnstagedChanges();
        await this.popHideAll();
    }

    /**
     * What `runStaged` does when `prepare()` threw: the hunks it already hid, the files `--hide-all` stashed and the
     * intent-to-add markers it took out are put back, so that no way out of a failed preparation leaves the user's edits
     * anywhere but in their files (a backup, when there is one, stays and is pointed out). Returns what could not be put back.
     */
    public async rescueAfterFailedPrepare(): Promise<string[]> {
        const problems: string[] = [];

        try {
            await this.restoreUnstagedChanges();
        } catch (error) {
            problems.push(error instanceof Error ? error.message : String(error));
        }

        try {
            await this.popHideAll();
        } catch (error) {
            problems.push(error instanceof Error ? error.message : String(error));
        }

        await this.restoreIntentToAdd();
        // The record says the hunks are back, or the next run would put them over a later change of the user's.
        this.finishRecord();

        return problems;
    }

    /**
     * Puts back any hidden unstaged changes that are still hidden (on every way out, success included), pops the
     * hide-all stash (if any), then on success drops the backup; on failure it drops it
     * only if the repo is back at the state it holds. Otherwise the backup stays
     * so the user can recover manually.
     */
    public async cleanup(success: boolean): Promise<void> {
        this.restoreMergeState();

        // A run that threw, or that ended before its tasks (nothing matched, everything ignored), never reached the restore at
        // the end of the try body, so the hidden hunks are still in memory; one that did has nothing left (`patch` is null).
        let restoreError: unknown;

        if (!this.revertApplied) {
            try {
                await this.restoreUnstagedChanges();
            } catch (error) {
                // The rest of the cleanup still has to run; the failure is raised once it has, and the backup stays.
                restoreError = error;
            }
        }

        // Always try to restore the hide-all stash, even on failure — the untracked files belong to the user, not to us.
        // A failure is raised once the rest is done, and the stash entry stays where it is.
        try {
            await this.popHideAll();
        } catch (error) {
            restoreError ??= error;
        }

        // A run that ended before `applyModifications`, or while `--hide-all` kept the files away, has not marked them yet.
        await this.restoreIntentToAdd();

        if (restoreError !== undefined) {
            throw restoreError as Error;
        }

        // revert() already dropped the backup, so there is nothing left to decide.
        if (this.revertApplied) {
            return;
        }

        if (success) {
            // Hunks put back by a run whose tasks never changed anything (nothing matched, everything ignored) come from a
            // patch with nothing in between, so the tree must equal the backup: when it does not (the patch is text that
            // git decoded, and a file in another encoding or a textconv driver changes its bytes), the backup stays.
            await (this.patchApplied && !this.modificationsApplied ? this.releaseBackupIfRestored() : this.dropBackup());
            this.finishRecord();

            return;
        }

        await this.releaseBackupIfRestored();
        this.finishRecord();
    }

    /**
     * Returns a user-facing hint that points at the backup when
     * tasks failed and we kept it around (no --revert).
     */
    public recoveryHint(): string | null {
        return this.backup === null ? null : describeBackup(this.backup);
    }

    /**
     * Records the process group of a task in the state file, the moment the task is spawned: a run that is killed
     * leaves its tasks running, and the next run waits for the groups before it puts anything back. Fails open: the
     * answer is the one warning for the first failure, and `undefined` otherwise.
     */
    public recordTaskGroup(group: number): string | undefined {
        if (this.statePath === null || this.recorded === null) {
            return undefined;
        }

        // The group stays in memory when the write fails, so that the next write carries it.
        const next: RecoveryState = { ...this.recorded, taskGroups: [...this.recorded.taskGroups, group] };

        this.recorded = next;

        try {
            this.writeRecoveryState(this.gitDir, next);

            return undefined;
        } catch (error) {
            if (this.groupWarningGiven) {
                return undefined;
            }

            this.groupWarningGiven = true;

            return `Cannot record a task process group in the recovery state (${error instanceof Error ? error.message : String(error)}); continuing without it.`;
        }
    }

    /**
     * After a hide that failed, without a backup: the files whose hunks are still hidden, found by looking at each file's difference
     * to the index. An empty difference is a file that was taken out; the difference the hide captured, byte for byte, is a file that
     * still holds its hunks (and needs nothing); any other difference is a file this cannot vouch for, and the restore fails with the
     * patch file kept.
     */
    private async hiddenPartsStillHidden(): Promise<HiddenPart[]> {
        const hidden: HiddenPart[] = [];

        try {
            for (const part of this.hiddenParts) {
                const now = await capturePatch([part.path], { context: EXACT_PATCH_CONTEXT, cwd: this.workTree });

                if (now === null) {
                    hidden.push(part);
                } else if (!now.equals(part.exact)) {
                    throw new Error(`${part.path} is neither as the hide found it nor as it left it`);
                }
            }
        } catch (error) {
            this.restoreFailure = new RestoreOriginalStateError(
                `Cannot tell which unstaged changes are back in your files after the step that sets them aside failed (${error instanceof Error ? error.message : String(error)}). ${
                    this.hiddenPatchPath === null ? "" : describeKeptPatch(this.workTree, this.hiddenPatchPath)}`,
                { cause: error as Error },
            );

            throw this.restoreFailure;
        }

        return hidden;
    }

    /** True when no task added or removed a line of a hidden file, so a line number from before the tasks still names the same place. */
    private async tasksKeptLineNumbering(): Promise<boolean> {
        // The tree of the index is written once the preparation is done: without it no task has run.
        if (this.preTaskIndexTree === "") {
            return true;
        }

        try {
            return await keepsLineNumbering(this.preTaskIndexTree, this.hiddenPaths, { cwd: this.workTree });
        } catch {
            // Not knowing is the same as a task that moved lines: the hunks are placed by their content.
            return false;
        }
    }

    /**
     * The hunks merged three ways into the working tree. `git apply --3way` implies `--index`: it merges against the
     * entries of the index and writes the result back to it, which would stage the unstaged edit (and leave conflict entries
     * behind when the merge fails). It runs on a private copy of the index instead, so the real one stays what the tasks left
     * there. The copy is told what the working tree holds for the hidden files first, because the merge needs the two to match
     * and a failed task may have changed a file without staging it.
     *
     * A merge that fails writes conflict markers into the files, and nothing in the real index would say so: the files are
     * put back to what they held, and the hunks stay in the backup.
     */
    private async threeWayApply(applyArguments: ReadonlyArray<string>, patch: Buffer): Promise<void> {
        const before = this.hiddenPaths.flatMap((path): [string, Buffer][] => {
            const target = join(this.workTree, path);

            try {
                return lstatSync(target).isFile() ? [[target, readFileSync(target)]] : [];
            } catch {
                return [];
            }
        });

        try {
            await withPrivateIndex(this.workTree, this.gitDir, async (env) => {
                if (this.hiddenPaths.length > 0) {
                    await git(["update-index", "--add", "--remove", "--ignore-skip-worktree-entries", "-z", "--stdin"], {
                        cwd: this.workTree,
                        env,
                        input: `${this.hiddenPaths.join("\u0000")}\u0000`,
                    });
                }

                await gitBytes([...applyArguments, "--3way"], { cwd: this.workTree, env, input: patch });
            });
        } catch (error) {
            for (const [target, body] of before) {
                writeFileSync(target, body);
            }

            throw error;
        }
    }

    /** Pops the hide-all stash, once. */
    private async popHideAll(): Promise<void> {
        if (this.hideAllStashSha === null || this.hideAllPopped || this.hideAllPopFailed) {
            return;
        }

        try {
            await popHideAllStash(this.workTree, this.hideAllStashSha, this.gitDir);
            this.hideAllPopped = true;
        } catch (error) {
            this.hideAllPopFailed = true;

            const reason = error instanceof Error ? error.message : String(error);
            const sha = this.hideAllStashSha;

            // `--revert` restores the tracked files and the index from the backup, which holds the unstaged changes the stash
            // holds too: the stash no longer applies on top of them, and applying it by hand would fail the same way.
            throw new RestoreOriginalStateError(
                this.revertApplied
                    ? `The stash entry ${sha} that --hide-all made was not applied: ${reason}\n`
                    + `--revert had already put your tracked files and the index back from the backup, and the entry does not apply on top of them. The entry is kept, not dropped (see git stash list): `
                    + `it holds the same unstaged changes and the untracked files that were set aside. Check git status for your untracked files; `
                    + `if one is missing, list them with: git ls-tree -r --name-only ${sha}^3 and restore one with: git restore --source=${sha}^3 --worktree -- <path>. `
                    + "Drop the entry with git stash drop stash@{n} once you have everything."
                    : `Could not put back the unstaged changes and untracked files that --hide-all set aside: ${reason}\n`
                        + `They are still in the stash entry ${sha} (see git stash list). The working tree and the index are as the tasks left them. `
                        + `Put the entry back with: git stash apply ${sha}`,
                { cause: error as Error },
            );
        }
    }

    /**
     * The hidden hunks are back in the files: forget them, and delete the patch file that held them when there was no backup.
     * A file that cannot be deleted is one warning; it stays, and the next run reports it.
     */
    private settleHidden(): void {
        this.patch = null;
        this.exactPatch = null;

        const path = this.hiddenPatchPath;

        if (path === null) {
            return;
        }

        this.hiddenPatchPath = null;

        try {
            removeHiddenPatch(path);
        } catch (error) {
            this.cleanupWarning = `The unstaged changes are back in your files, but ${path} that held them could not be deleted (${error instanceof Error ? error.message : String(error)}); `
                + `the next run will report it. Do not apply it: delete it with: rm ${shellQuote(path)}`;
        }
    }

    /** The files whose unstaged changes `hideUnstagedChanges()` takes out of the working tree. */
    private hideCandidates(): string[] {
        // `stagedFiles` holds absolute paths; `partiallyStaged` holds worktree-relative paths from `git status`.
        // Match by normalized relative path to avoid basename collisions that would incorrectly flag siblings in other directories.
        const stagedRelative = new Set(this.stagedFiles.map((path) => relativePath(this.workTree, path)));

        return this.shouldHideUnstaged
            ? [...stagedRelative]
            : this.shouldHidePartial
                ? this.partiallyStaged.filter((path) => stagedRelative.has(path))
                : [];
    }

    /**
     * Writes the record of this run (see {@link RecoveryState}) next to the backup, before anything is changed. It
     * fails open: when the record cannot be written, the run goes on with one warning and without it, because the
     * backup ref protects the user's changes either way and a commit is never refused for this.
     */
    private async recordState(): Promise<void> {
        if (!this.recordRecoveryState || this.backup === null) {
            return;
        }

        try {
            const hidden = this.shouldHideAll ? [] : this.hideCandidates();
            const hiddenSet = new Set(hidden);
            const unstagedNow = await getUnstagedPaths(this.workTree);
            const unstaged = unstagedNow.filter((path) => !hiddenSet.has(path));

            const state: RecoveryState = {
                backupCommit: this.backup.sha,
                backupRef: this.backup.ref,
                cleanLooks: 0,
                foreignIndex: this.backup.foreignIndex === true,
                hiddenPaths: hidden,
                hideAll: this.shouldHideAll,
                indexTree: this.backup.indexTree,
                pid: process.pid,
                restoredPaths: [],
                startedAt: Date.now(),
                taskGroups: [],
                unborn: this.backup.unborn,
                unstagedPaths: this.shouldHideAll ? [] : unstaged,
                version: STATE_VERSION,
            };

            this.statePath = this.writeRecoveryState(this.gitDir, state);
            this.recorded = state;
        } catch (error) {
            this.warnings.push(`Cannot record the recovery state in ${this.gitDir} (${error instanceof Error ? error.message : String(error)}); continuing without it.`);
        }
    }

    private async hideUnstagedChanges(): Promise<void> {
        const candidatesRelative = this.hideCandidates();

        if (candidatesRelative.length === 0) {
            return;
        }

        // capturePatch and checkoutPaths need `cwd = workTree` for worktree-relative paths to resolve correctly.
        const patch = await capturePatch(candidatesRelative, { cwd: this.workTree });

        if (patch === null) {
            return;
        }

        const exactPatch = await capturePatch(candidatesRelative, { context: EXACT_PATCH_CONTEXT, cwd: this.workTree });

        // A run with a backup has the hunks in it. A run without one (`--no-stash`, `--diff`) would hold them only in memory,
        // and a restore that fails, or a process that is cut off, would lose them: they are written to the git directory
        // first, and when that cannot be done nothing is taken out of the files.
        if (this.backup === null) {
            if (exactPatch === null) {
                throw new GitError("Cannot keep the unstaged changes safe before setting them aside, so nothing was changed.");
            }

            const parts: HiddenPart[] = [];

            for (const path of candidatesRelative) {
                const numbered = await capturePatch([path], { cwd: this.workTree });
                const exact = await capturePatch([path], { context: EXACT_PATCH_CONTEXT, cwd: this.workTree });

                if (numbered !== null && exact !== null) {
                    parts.push({ exact, numbered, path });
                }
            }

            this.hiddenParts = parts;

            try {
                this.hiddenPatchPath = this.writeHiddenPatch(this.gitDir, exactPatch);
            } catch (error) {
                throw new GitError(`Cannot write the unstaged changes to ${this.gitDir} before setting them aside, so nothing was changed (${error instanceof Error ? error.message : String(error)}).`, undefined, { cause: error as Error });
            }
        }

        // Only the checkout changes the files: a failure before it leaves nothing to put back.
        this.patch = patch;
        this.exactPatch = exactPatch;
        this.hiddenPaths = candidatesRelative;
        this.hideInFlight = true;

        await checkoutPaths(candidatesRelative, { cwd: this.workTree });

        this.hideInFlight = false;
    }

    private snapshotMergeState(): void {
        if (this.gitDir.length === 0) {
            return;
        }

        this.merge = MID_OPERATION_FILES.map((name) => {
            const target = join(this.gitDir, name);

            if (isAccessibleSync(target)) {
                return { body: readFileSync(target), existed: true, name };
            }

            return { body: null, existed: false, name };
        });
    }

    private restoreMergeState(): void {
        if (this.gitDir.length === 0 || this.merge.length === 0) {
            return;
        }

        for (const entry of this.merge) {
            const target = join(this.gitDir, entry.name);

            try {
                if (entry.existed && entry.body !== null) {
                    writeFileSync(target, entry.body);
                } else if (isAccessibleSync(target)) {
                    // File didn't exist pre-run but does now — remove to restore the original state.
                    unlinkSync(target);
                }
            } catch {
                // Best effort — merge state is non-critical on cleanup.
            }
        }
    }

    /**
     * A run that ends normally and keeps its backup leaves a record that tells the truth about the run: the hunks it
     * hid are back (so the next run does not take them for a killed run's and put them back over a change of the
     * user's), and its tasks are gone (their group ids may be reused). Fails open, with a warning.
     */
    private finishRecord(): void {
        if (this.backup === null || this.statePath === null || this.recorded === null) {
            return;
        }

        const { hiddenPaths, restoredPaths } = this.recorded;
        // A `--hide-all` stash that was popped is not a stash this record still points at.
        const next: RecoveryState = {
            ...this.recorded,
            hideAll: this.recorded.hideAll && !this.hideAllPopped,
            restoredPaths: this.patch === null ? [...new Set([...restoredPaths, ...hiddenPaths])] : restoredPaths,
            taskGroups: [],
        };

        try {
            this.writeRecoveryState(this.gitDir, next);
            this.recorded = next;
        } catch (error) {
            this.cleanupWarning ??= `Cannot update the recovery state ${this.statePath} (${error instanceof Error ? error.message : String(error)}); the next run will take it for one of a run that was killed.`;
        }
    }

    /** Puts the `git add --intent-to-add` markers removed in `prepare()` back, once. A file that is gone has nothing to mark. */
    private async restoreIntentToAdd(): Promise<void> {
        if (this.intentToAddPaths.length === 0 || this.intentToAddRestored) {
            return;
        }

        try {
            await git(["add", "--intent-to-add", "--", ...this.intentToAddPaths], { cwd: this.workTree });
            this.intentToAddRestored = true;
        } catch {
            // Best effort: a file a task deleted has no target, and `--hide-all` may have the file away; cleanup tries again.
        }
    }

    /**
     * Deletes the state file and the backup ref, and forgets the backup, so later steps never try to drop it again. The
     * file goes first: a run that dies between the two leaves a ref without a record (what it always was), never a
     * record that points at a ref that is gone.
     */
    private async dropBackup(): Promise<void> {
        if (this.statePath !== null) {
            try {
                removeRecoveryState(this.statePath);
                this.statePath = null;
            } catch (error) {
                this.cleanupWarning = `Cannot remove the recovery state ${this.statePath} (${error instanceof Error ? error.message : String(error)}); the next run will report it. Delete it with: rm ${this.statePath}`;
            }
        }

        await dropBackup(this.workTree, this.backup);
        this.backup = null;
    }
}
