/**
 * `vis release ci release` — main CI release driver (RFC §16.1).
 *
 * Two modes (selectable per channel via `release.channels.&lt;name>.mode`,
 * overridable via --auto-publish flag):
 *
 *   version-pr (default for main/next):
 *     - Pending change files exist:
 *         1. Run version-apply in a temp branch
 *         2. Force-push to release.versionPr.branch (default `vis-release/
 *            version-packages`) using VIS_GH_TOKEN
 *         3. Open or update the "Versioned release" PR (sticky-comment
 *            via marker pattern)
 *     - No pending change files:
 *         1. Detect the current push as a release-PR merge
 *         2. Publish + tag + push tags + create GH releases
 *
 *   auto-publish (default for alpha/beta):
 *     - Always: version + publish inline. No PR step. Commit lands
 *       directly on the release branch.
 *
 * Token resolution:
 *   - For comments / reads: GH_TOKEN (default `${{ github.token }}`)
 *   - For force-pushing the version-PR branch: VIS_GH_TOKEN
 *     (the default token is anti-recursion-locked so it can't trigger
 *     downstream workflows on the version-PR)
 */

import { join } from "node:path";

import type { CerebroFs, CommandExecute, Toolbox } from "@visulima/cerebro";

import { DEFAULT_CHANGES_DIR } from "../../../../release/config";
import { readChangeFiles } from "../../../../release/core/change-file-reader";
import { runGenerate } from "../../../../release/core/generate/run";
import {
    getCurrentBranch,
    getCurrentSha,
    getShortSha,
    listUncommittedPaths,
    pushBranch,
    pushBranchWithRebase,
    stageAndCommit,
    toRepoRelativePath,
} from "../../../../release/core/git";
import {
    applyContext,
    applyUnreleasedDependencies,
    buildContext,
    describeUnreleasedDependencies,
    findMissingReleases,
    findUnreleasedDependencies,
    publishContext,
    publishMissing,
    syncLockfile,
    writeStrandedChangeFiles,
} from "../../../../release/core/orchestrator";
import { npmCliPackageNames } from "../../../../release/core/orchestrator/context";
import { createShellRunner } from "../../../../release/core/shell-runner";
import { stateFilePath } from "../../../../release/core/state";
import { detectRepoSlug } from "../../../../release/core/sticky-comment";
import { assertOidcPublishable } from "../../../../release/core/version-actions/auth";
import { mergeProtectedContent } from "../../../../release/core/version-pr-merge";
import { logError, logWarning, reportPublishResult, reportWarnings } from "../../publish-report";
import type { ReleaseCiReleaseOptions } from "./index";

/**
 * Detect whether `&lt;changesDir>/.state.json` exists — used by the C7
 * idempotency check. A present state file from a prior partial publish
 * means the next CI re-run should resume that wave instead of starting
 * a fresh publish loop (which would replay every package).
 */
const hasPriorStateFile = async (fs: CerebroFs, cwd: string, changesDir: string): Promise<boolean> => {
    try {
        await fs.access(stateFilePath(cwd, changesDir));

        return true;
    } catch {
        return false;
    }
};

const findOrCreateVersionPr = async (
    runner: ReturnType<typeof createShellRunner>,
    logger: Console,
    cwd: string,
    branch: string,
    title: string,
    body: string,
    baseBranch: string,
): Promise<{ existing: boolean; number: number } | undefined> => {
    // Check for existing PR head=<branch>
    const list = await runner.run("gh", ["pr", "list", "--head", branch, "--state", "open", "--json", "number"], { cwd, silent: true });

    if (list.exitCode === 0 && list.stdout.trim() !== "" && list.stdout.trim() !== "[]") {
        try {
            const parsed = JSON.parse(list.stdout) as { number: number }[];

            if (parsed[0]) {
                // Protected-edit merge (release-please #877). Read the
                // existing PR body and splice any operator-edited
                // `<!-- vis:user-content -->…<!-- /vis:user-content -->`
                // regions into the freshly-generated body before posting.
                // Best-effort: if the read fails (network, perms, etc.)
                // we proceed with the new body unmerged — losing the
                // protection is worse than not refreshing the PR.
                //
                // F7/F18: if the merger itself refuses (nested or
                // unbalanced markers — both fail-safes against silent
                // edit loss), surface the failure as a CI-tail
                // `logger.warn` so the operator sees it AND skip the
                // `gh pr edit --body` invocation entirely. Overwriting
                // with the freshly-generated body would destroy ALL
                // operator content in every previously well-formed
                // protected block — strictly worse than the pre-F18
                // behaviour. We still refresh the title/labels below.
                let mergedBody = body;
                let skipBodyUpdate = false;

                try {
                    const viewResult = await runner.run("gh", ["pr", "view", String(parsed[0].number), "--json", "body", "-q", ".body"], { cwd, silent: true });

                    if (viewResult.exitCode === 0) {
                        // `gh pr view -q .body` emits the raw body
                        // followed by a trailing newline.
                        try {
                            mergedBody = mergeProtectedContent(viewResult.stdout.replace(/\n$/, ""), body);
                        } catch (error) {
                            skipBodyUpdate = true;
                            logWarning(
                                logger,
                                `Skipping PR body update for #${parsed[0].number} — protected-content blocks are unbalanced, refusing to overwrite operator content. Please clean up markers manually. Cause: ${(error as Error).message}`,
                            );
                        }
                    }
                } catch (error) {
                    logWarning(
                        logger,
                        `Could not read existing body of PR #${parsed[0].number} for protected-edit merge: ${(error as Error).message}. Proceeding with the unmerged body.`,
                    );
                }

                // Edit existing. When the merger refused (unbalanced /
                // nested markers), drop the `--body` flag so the
                // existing PR description is left untouched — title and
                // metadata (labels/reviewers/etc.) can still refresh.
                const editArgs = skipBodyUpdate
                    ? ["pr", "edit", String(parsed[0].number), "--title", title]
                    : ["pr", "edit", String(parsed[0].number), "--title", title, "--body", mergedBody];
                const editResult = await runner.run("gh", editArgs, { cwd, silent: true });

                if (editResult.exitCode !== 0) {
                    throw new Error(`gh pr edit #${parsed[0].number} failed: ${editResult.stderr.trim()}`);
                }

                return { existing: true, number: parsed[0].number };
            }
        } catch {
            // fall through to create
        }
    }

    const create = await runner.run("gh", ["pr", "create", "--head", branch, "--base", baseBranch, "--title", title, "--body", body], { cwd, silent: true });

    if (create.exitCode !== 0) {
        return undefined;
    }

    // Output ends with the URL; extract the number.
    const match = /\/pull\/(\d+)/.exec(create.stdout);

    return match ? { existing: false, number: Number.parseInt(match[1] ?? "0", 10) } : undefined;
};

/**
 * Apply labels, reviewers, and assignees to the version PR. Each call
 * is best-effort — labels that already exist are no-ops, reviewers that
 * already reviewed are skipped by gh. Failures are logged but don't
 * abort the release (the PR itself is the deliverable).
 */
const applyPrMetadata = async (
    runner: ReturnType<typeof createShellRunner>,
    cwd: string,
    prNumber: number,
    metadata: { assignees?: string[]; labels?: string[]; reviewers?: string[] },
): Promise<void> => {
    const labels = metadata.labels ?? ["autorelease: pending"];

    if (labels.length > 0) {
        await runner.run("gh", ["pr", "edit", String(prNumber), ...labels.flatMap((l) => ["--add-label", l])], { cwd, silent: true });
    }

    if (metadata.reviewers && metadata.reviewers.length > 0) {
        // gh pr edit --add-reviewer accepts comma-separated values.
        await runner.run("gh", ["pr", "edit", String(prNumber), "--add-reviewer", metadata.reviewers.join(",")], { cwd, silent: true });
    }

    if (metadata.assignees && metadata.assignees.length > 0) {
        await runner.run("gh", ["pr", "edit", String(prNumber), "--add-assignee", metadata.assignees.join(",")], { cwd, silent: true });
    }
};

/**
 * The exact filename shape `--generate` writes: `ci-&lt;short sha>.md`, or
 * `ci-head.md` when the sha probe failed — suffixed `-&lt;package slug>`
 * when the run bumps more than one package (one file each). Anchored and
 * narrow on purpose — it is the only thing the clean-tree guard is
 * allowed to forgive, so it must not match a hand-written change file.
 */
const GENERATED_CHANGE_FILE_NAME = /^ci-(?:head|[\da-f]{4,40})(?:-[a-z\d-]+)?\.md$/;

/** True for a repo-relative path that is this command's own generated change file. */
const isGeneratedChangeFile = (path: string, changesDirRelative: string): boolean => {
    const prefix = changesDirRelative === "" ? "" : `${changesDirRelative}/`;

    return path.startsWith(prefix) && GENERATED_CHANGE_FILE_NAME.test(path.slice(prefix.length));
};

/** What the run has to report on exit, whichever way it exits. */
interface RunWarnings {
    /** The current wave's plan warnings; set once the run is past `--print-config`. */
    plan?: () => string[];
    /** Post-publish warnings of the `--publish-missing` recovery, whose plan is not the wave's. */
    recovery: string[];
}

const runRelease = async ({ fs, logger, options, workspaceRoot }: Toolbox<Console, ReleaseCiReleaseOptions>, warnings: RunWarnings): Promise<void> => {
    const cwd = workspaceRoot ?? process.cwd();
    const runner = createShellRunner();

    let ctx = await buildContext({ channel: options.channel, cwd });

    const { printConfigIfRequested } = await import("../../../../release/core/print-config");

    if (printConfigIfRequested(options, ctx, logger)) {
        return;
    }

    // A getter, not the array: `ctx` is rebuilt after recovery and `--generate`.
    warnings.plan = () => ctx.plan.warnings;

    const changesDirectory = ctx.config.changesDir ?? DEFAULT_CHANGES_DIR;
    const generating = options.generate === true;

    // Clean-tree guard — runs BEFORE `--generate` writes anything.
    //
    // It used to run after, which made an aborted run poison every run
    // that followed: the abort left `ci-<old sha>.md` behind, the next
    // run at a new HEAD generated `ci-<new sha>.md`, and the leftover
    // was then "unexpected dirt" forever (issue #864 F2).
    //
    // The only thing forgiven, and only under `--generate`, is a
    // leftover matching the name this command itself writes, inside the
    // change dir. That file is a genuine pending change file describing
    // commits that were never released, so the wave consumes it like any
    // other. With `--generate` off nothing is forgiven and this is
    // exactly the old "is the tree clean?" boolean.
    const changesDirRelative = generating ? await toRepoRelativePath({ cwd, runner }, join(cwd, changesDirectory)) : "";
    const dirtyPaths = await listUncommittedPaths({ cwd, runner });
    const leftoverGenerated = generating ? dirtyPaths.filter((path) => isGeneratedChangeFile(path, changesDirRelative)) : [];
    const unexpectedPaths = dirtyPaths.filter((path) => !leftoverGenerated.includes(path));

    if (unexpectedPaths.length > 0) {
        const preview = unexpectedPaths.slice(0, 5).join(", ");
        const more = unexpectedPaths.length > 5 ? ` (+${unexpectedPaths.length - 5} more)` : "";

        logWarning(logger, `Working tree has uncommitted changes. CI mode requires a clean tree. Offending paths: ${preview}${more}`);
        process.exitCode = 1;

        return;
    }

    if (leftoverGenerated.length > 0) {
        logWarning(logger, `Keeping ${leftoverGenerated.length} change file(s) left behind by an interrupted --generate run: ${leftoverGenerated.join(", ")}.`);
    }

    const mode: "version-pr" | "auto-publish" = options.autoPublish === true ? "auto-publish" : (ctx.channel?.mode ?? "auto-publish");
    const sourceTags = ctx.config.tagTarget === "source";
    const { pushRetries } = ctx.config;

    if (pushRetries !== undefined && (!sourceTags || !Number.isInteger(pushRetries) || pushRetries < 0)) {
        logger.error(
            sourceTags
                ? `release.pushRetries must be a non-negative integer, got ${String(pushRetries)}.`
                : `release.pushRetries needs release.tagTarget: "source": a rebased release commit would put the commits that moved the branch below its tags.`,
        );
        process.exitCode = 1;

        return;
    }

    // The commit this wave is planned from; the version commit goes on top of it.
    const source = await getCurrentSha({ cwd, runner });
    const currentBranch = await getCurrentBranch({ cwd, runner });

    // Auto-publish keeps the branch to ONE push (each one rebuilds a merge
    // queue): the publish steps commit their bookkeeping (publish lock, staged
    // registry, walk / notify dedupe, workspace changelog) without pushing,
    // and this pushes whatever they left above `base` in one go.
    const flushBookkeeping = async (base: string | undefined): Promise<void> => {
        if (!currentBranch || base === undefined || (await getCurrentSha({ cwd, runner })) === base) {
            return;
        }

        try {
            // Always safe to rebase: no tag points at these commits.
            const rebases = await pushBranchWithRebase({ cwd, runner }, currentBranch, {
                author: ctx.config.gitUser,
                retries: pushRetries ?? 3,
                source: base,
            });

            if (rebases > 0) {
                logger.info(`${currentBranch} moved during the release; pushed the bookkeeping commits after ${rebases} rebase(s).`);
            }
        } catch (error) {
            logWarning(logger, `Could not push the release bookkeeping commits (cross-runner state): ${(error as Error).message}`);
        }
    };

    // Publishes (or, for a version the registry has and private packages, tags) what a release commit set and
    // no wave finished, and reports it. Returns what it recovered, and whether one of them failed.
    const recoverMissing = async (recovery: { deferRecovery: boolean; includeUntaggedInPush: boolean; noBranchPush: boolean }): Promise<{ failed: boolean; found: number }> => {
        const recovered = await publishMissing(ctx, { ...recovery, tag: ctx.channel?.tag });

        // Only what actually landed: a failed entry is reported with the failures below.
        for (const entry of recovered.completed) {
            logger.info(
                `Recovered ${entry.name}@${entry.version} from release commit ${entry.commit.slice(0, 7)} (${entry.private ? "private, tagged and nothing published" : entry.onRegistry ? "tagged" : `published to dist-tag ${ctx.channel?.tag ?? "latest"}`}).`,
            );
        }

        for (const entry of recovered.skipped) {
            if (entry.reason.includes("untagged")) {
                logWarning(logger, `Not recovering ${entry.name}: ${entry.reason}.`);
            } else {
                logger.info(`Recovery skipped ${entry.name}: ${entry.reason}.`);
            }
        }

        for (const entry of recovered.failed) {
            logError(logger, `Recovering ${entry.name} failed: ${entry.reason}`);
        }

        // Auto-publish releases these from HEAD through its own change files; on the merged-PR path nothing does.
        const unreleased = recovery.includeUntaggedInPush ? recovered.stranded : [];

        for (const entry of unreleased) {
            logError(
                logger,
                `${entry.name}@${entry.version} was versioned by ${entry.sha.slice(0, 7)} but never released, and the package changed since, so it cannot be rebuilt from that commit. Release it from HEAD with a change file (releaseAs: ${entry.version}).`,
            );
        }

        warnings.recovery.push(...recovered.warnings);

        return { failed: recovered.failed.length > 0 || unreleased.length > 0, found: recovered.missing.length };
    };

    // A wave that failed part-way left versions committed but never published
    // (tags only follow a successful publish), and its change file is gone, so
    // nothing else would ever retry them. Publish those first: the plan below
    // reads current versions from the tags this creates, and a dependent must
    // not be released against a dependency version missing from the registry.
    // Auto-publish only: on a version-PR channel publishing is refused while
    // the release PR is open, which would block maintaining that PR. The push
    // that merges the release PR recovers on its own, below.
    if (mode === "auto-publish" && options.publishMissing) {
        const { stranded } = await findMissingReleases(ctx);

        if (stranded.length > 0) {
            await writeStrandedChangeFiles(ctx, stranded);
            logger.info(`Releasing ${stranded.map((entry) => `${entry.name}@${entry.version}`).join(", ")} from HEAD: set by a release commit, never published.`);
            ctx = await buildContext({ channel: options.channel, cwd });
        }

        // While stranded versions publish in this run, recovery waits: a dependent recovered first could reach the
        // registry ahead of the stranded version it depends on. The next run recovers what this one deferred.
        const recovered = await recoverMissing({ deferRecovery: stranded.length > 0, includeUntaggedInPush: false, noBranchPush: true });

        if (recovered.failed) {
            logger.error("Fix the failed recovery above before a new wave is released (or pass --no-publish-missing).");
            process.exitCode = 2;
            await flushBookkeeping(source);

            return;
        }

        if (recovered.found > 0) {
            ctx = await buildContext({ channel: options.channel, cwd });
        }
    }

    // The push that merges a release PR has no change file to plan from, and `--generate` would derive the same bumps
    // again from the last tag (the merge's own tag does not exist yet): recover what the release commit versioned first,
    // so the range starts after it.
    let recoveredMerged = false;

    if (mode === "version-pr" && generating && options.publishMissing) {
        const { files: beforeGenerating } = await readChangeFiles({ changesDir: ctx.config.changesDir, cwd });

        if (beforeGenerating.length === 0) {
            const recovered = await recoverMissing({ deferRecovery: false, includeUntaggedInPush: true, noBranchPush: false });

            recoveredMerged = true;

            if (recovered.failed) {
                process.exitCode = 2;

                return;
            }

            if (recovered.found > 0) {
                ctx = await buildContext({ channel: options.channel, cwd });
            }
        }
    }

    // `--generate` (issue #864): derive the change files in-process so a
    // commit-driven repo needs ONE CI step instead of
    // `generate` → `git commit` → `ci release`. The generated files are
    // staged (never committed on its own) so `applyContext`'s
    // `git add -- <consumed change file>` can stage the deletion —
    // `git add` refuses a path that was never in the index.
    if (generating) {
        const shortSha = await getShortSha({ cwd, runner });
        const result = await runGenerate({
            allowFullHistory: options.allowFullHistory === true,
            channelPrerelease: ctx.channelPrerelease,
            config: ctx.config,
            cwd,
            from: options.generateFrom,
            fs,
            name: `ci-${shortSha ?? "head"}`,
            packages: ctx.packages,
            perPackageConfig: ctx.perPackageConfig,
            runner,
            // No explicit `--generate-from`? Walk from the last release
            // tag — on the release branch itself the merge-base with
            // baseBranch is HEAD, which would always yield nothing.
            sinceLastRelease: options.generateFrom === undefined,
            workspaceDirs: ctx.workspaceDirs,
        });

        for (const note of result.notes) {
            logger.info(note);
        }

        for (const warning of result.warnings) {
            logWarning(logger, warning);
        }

        if (result.status === "failed") {
            logger.error(result.error);
            process.exitCode = 1;

            return;
        }

        if (result.status === "written") {
            const createdPaths = result.files.map((file) => file.path);
            const relativePaths = await Promise.all(createdPaths.map(async (path) => await toRepoRelativePath({ cwd, runner }, path)));
            const stage = await runner.run("git", ["add", "--", ...createdPaths], { cwd, silent: true });

            if (stage.exitCode !== 0) {
                logger.error(`Could not stage the generated change files ${relativePaths.join(", ")}: ${stage.stderr.trim() || `exit ${stage.exitCode}`}`);

                // The guard above passed, so these files are the only thing
                // this run added to the tree. Drop them again rather than
                // leaving them for the next run to trip over.
                try {
                    await Promise.all(
                        createdPaths.map(async (path) => {
                            await fs.rm(path, { force: true });
                        }),
                    );
                } catch {
                    logWarning(logger, `Could not clean up ${relativePaths.join(", ")} after the staging failure — remove them before the next run.`);
                }

                process.exitCode = 1;

                return;
            }

            logger.info(`Generated ${relativePaths.join(", ")} from ${result.fromRef}..HEAD (${result.bumps.size} package(s)).`);

            // The plan was assembled before the change file existed —
            // rebuild so the release wave actually sees it.
            ctx = await buildContext({ channel: options.channel, cwd });
        } else {
            logger.info(`--generate derived no bumps from ${result.fromRef}..HEAD.`);
        }
    }

    // An internal dependency of the release that is not in it but has commits since its own tag: warn, or release it too.
    {
        const checked = await applyUnreleasedDependencies(ctx, {
            fileNamePrefix: `ci-${(await getShortSha({ cwd, runner })) ?? "head"}-unreleased`,
            rebuild: async () => await buildContext({ channel: options.channel, cwd }),
            runner,
        });

        ctx = checked.context;

        if (checked.warning !== undefined) {
            logWarning(logger, checked.warning);
        }

        if (checked.written.length > 0) {
            logger.info(`Added ${checked.written.length} change file(s) for dependencies with unreleased changes.`);
        }
    }

    const { files: pendingFiles } = await readChangeFiles({ changesDir: ctx.config.changesDir, cwd });

    if (mode === "auto-publish") {
        if (pendingFiles.length === 0) {
            logger.info("No pending change files. Nothing to release.");
            await flushBookkeeping(source);

            return;
        }

        logger.info(`Auto-publish mode — versioning + publishing ${ctx.plan.releases.length} package(s).`);

        // Checked before the version commit exists, so a missing trusted publisher leaves nothing to undo.
        try {
            await assertOidcPublishable(await npmCliPackageNames(ctx), process.env, ctx.config);
        } catch (error) {
            const { hint } = error as { hint?: string };

            logger.error(`The OIDC check failed, nothing was published: ${(error as Error).message}${hint ? ` ${hint}` : ""}`);
            process.exitCode = 1;

            return;
        }

        // Also before the version commit: once it exists, its dependents' ranges already name the missing versions.
        const unreleased = await findUnreleasedDependencies(ctx, ctx.plan.releases, { runner });

        if (unreleased.size > 0) {
            logger.error(
                `These releases depend on versions that are not on the registry, nothing was versioned or published:\n  - ${describeUnreleasedDependencies(unreleased)}\nRelease those dependencies first (add a change file for them) or fix the range.`,
            );
            process.exitCode = 1;

            return;
        }

        // A recovery publish above may have left a bookkeeping commit on HEAD
        // that never reached the remote; the trailer must name the commit the
        // rebase below replays onto, which is on the branch.
        try {
            await applyContext(ctx, { commit: true, releaseSource: source });
        } catch (error) {
            const { hint } = error as { hint?: string };

            logger.error(`The version step failed, nothing was published: ${(error as Error).message}${hint ? ` ${hint}` : ""}`);
            process.exitCode = 1;

            return;
        }

        // Land the version commit BEFORE publishing. The tags are created
        // after the publish, so pushing the branch afterwards (as this used
        // to, once, logging a failure and exiting 0) stranded them on a
        // commit that never landed whenever the branch had moved: the git-tag
        // resolver then recomputed the same versions on every later run and
        // failed on the tag collision. A rejected push stops here with nothing
        // published.
        //
        // When the branch moved, rebasing the version commit onto it is only
        // safe with `tagTarget: "source"`: tags on the (rebased) version commit
        // would put the commits that moved the branch below them, out of the
        // next `--generate` range. Tags on the source commit leave them in it.
        if (currentBranch) {
            try {
                const rebases = await pushBranchWithRebase({ cwd, runner }, currentBranch, {
                    author: ctx.config.gitUser,
                    packageManager: ctx.pm.id,
                    retries: sourceTags && source !== undefined ? (pushRetries ?? 3) : 0,
                    source: source ?? "HEAD",
                    // Same as the version step: regenerate, then verify (throws,
                    // so a lockfile the branch cannot install is never pushed).
                    syncLockfile: async () => {
                        await syncLockfile(ctx);
                    },
                });

                if (rebases > 0) {
                    logger.info(`${currentBranch} moved during the release; pushed the version commit after ${rebases} rebase(s).`);
                }
            } catch (error) {
                const { hint } = error as { hint?: string };

                logger.error(`Failed to push the version commit, so this wave published nothing: ${(error as Error).message}${hint ? ` ${hint}` : ""}`);
                process.exitCode = 1;

                return;
            }
        }

        // C7 fix: pass `resume: true` so a partial-failure re-run picks
        // up where the prior wave left off. A package that fails here stays
        // committed but untagged; the next run's publish-missing step
        // publishes it.
        const versionCommit = await getCurrentSha({ cwd, runner });
        // Named explicitly: the publish step commits bookkeeping (the
        // lockInGit lock) on top before tagging, and the flush below rebases it.
        const publishResult = await publishContext(ctx, {
            defaultTagTarget: sourceTags ? source : versionCommit,
            noBranchPush: true,
            resume: true,
            tag: ctx.channel?.tag,
        });

        reportPublishResult(logger, publishResult, ctx.channel?.tag ?? "latest");

        process.exitCode = publishResult.failed.length > 0 ? 2 : 0;
        await flushBookkeeping(versionCommit);

        return;
    }

    // version-pr mode
    if (pendingFiles.length === 0) {
        // C7 fix: distinguish "fresh merge-detected → publish from scratch"
        // from "prior wave was mid-publish → resume". `.state.json` only
        // exists when a publish step was interrupted (we clear it on
        // success). State-file present → pass `resume: true` so we
        // don't replay every package and either crash on already-
        // published versions or create parallel stages.
        const resumeWave = await hasPriorStateFile(fs, cwd, changesDirectory);

        if (resumeWave) {
            logger.info("No pending change files but `.state.json` is present — resuming the prior wave's publish.");
        } else {
            logger.info("No pending change files — assuming this push is a merged release PR. Publishing.");
        }

        // The release PR's merge left no change file, so the plan above is empty: what it versioned is
        // found by the version the release commit set in each manifest, which no tag follows yet.
        const recovered = resumeWave || recoveredMerged || !options.publishMissing ? undefined : await recoverMissing({ deferRecovery: false, includeUntaggedInPush: true, noBranchPush: false });

        const publishResult = await publishContext(ctx, { resume: resumeWave, tag: ctx.channel?.tag });

        reportPublishResult(logger, publishResult, ctx.channel?.tag ?? "latest");

        process.exitCode = publishResult.failed.length > 0 || recovered?.failed === true ? 2 : 0;

        return;
    }

    logger.info(`Version-PR mode — maintaining release PR for ${ctx.plan.releases.length} package(s).`);

    const branch = options.branch ?? ctx.config.versionPr?.branch ?? "vis-release/version-packages";
    const title = ctx.config.versionPr?.title ?? "🚀 Versioned release";
    const repo = await detectRepoSlug(runner, cwd);

    if (!repo) {
        logger.error("Could not detect repository slug via gh CLI. Cannot maintain version PR.");
        process.exitCode = 1;

        return;
    }

    // Apply versions in a temp branch
    const switchResult = await runner.run("git", ["switch", "-C", branch], { cwd, silent: true });

    if (switchResult.exitCode !== 0) {
        logger.error(`Could not switch to ${branch}: ${switchResult.stderr}`);
        process.exitCode = 1;

        return;
    }

    const applied = await applyContext(ctx, { commit: false });

    const stageList = [...applied.changedFiles, ...applied.deletedFiles];

    if (stageList.length === 0) {
        logWarning(logger, "Apply produced no file changes. Aborting version PR.");

        return;
    }

    await stageAndCommit(
        { cwd, runner },
        stageList,
        ctx.config.gitUser ? `release(${ctx.channel?.tag ?? "main"}): version packages [skip ci]` : "release: version packages [skip ci]",
        { author: ctx.config.gitUser },
    );

    // pushBranch authenticates with VIS_GH_TOKEN / GITHUB_TOKEN / GH_TOKEN from
    // the env (the generated workflow checks out with persist-credentials: false).
    try {
        await pushBranch({ cwd, runner }, branch, { force: true });
    } catch (error) {
        logger.error(`Could not push ${branch}: ${(error as Error).message}`);
        process.exitCode = 1;

        return;
    }

    // Open / update the PR
    const baseBranch = ctx.branch ?? ctx.config.baseBranch ?? "main";
    const body = `${ctx.config.versionPr?.preamble ?? ""}\n\n## Pending releases\n\n${ctx.plan.releases.map((r) => `- \`${r.name}\`: ${r.oldVersion} → **${r.newVersion}**`).join("\n")}\n`;
    const pr = await findOrCreateVersionPr(runner, logger, cwd, branch, title, body, baseBranch);

    if (pr) {
        logger.info(`${pr.existing ? "Updated" : "Opened"} version PR #${pr.number}.`);

        // Apply labels every refresh (idempotent — gh swallows duplicates),
        // reviewers / assignees only on first creation (avoid spamming
        // existing reviewers with re-request notifications).
        await applyPrMetadata(runner, cwd, pr.number, {
            assignees: pr.existing ? undefined : ctx.config.versionPr?.assignees,
            labels: ctx.config.versionPr?.labels,
            reviewers: pr.existing ? undefined : ctx.config.versionPr?.reviewers,
        });

        // Enable auto-merge once status checks pass. Idempotent: if it's
        // already on, gh exits 0; if the repo doesn't allow auto-merge,
        // gh prints a clear error and we log + carry on (the PR itself
        // is the deliverable).
        if (ctx.config.versionPr?.autoMerge && !pr.existing) {
            const method = ctx.config.versionPr.autoMergeMethod ?? "squash";
            const enable = await runner.run("gh", ["pr", "merge", String(pr.number), "--auto", `--${method}`], { cwd, silent: true });

            if (enable.exitCode === 0) {
                logger.info(`Auto-merge enabled (${method}).`);
            } else {
                logWarning(logger, `Could not enable auto-merge on PR #${pr.number}: ${enable.stderr.trim() || `exit ${enable.exitCode}`}`);
            }
        }
    } else {
        logger.error("Failed to create / update version PR.");
        process.exitCode = 1;
    }

    // Post-publish label transition. If we're in the "no pending change
    // files → assume PR-merge" branch and the publish step succeeded,
    // bump the label from "autorelease: pending" to "autorelease: tagged"
    // on the merged release PR. Skipped silently when we can't detect
    // the PR (e.g. workflow_dispatch invocation rather than push).
    // NB: this path is unreachable here — the publish-then-tag-then-label
    // transition happens in publishContext (orchestrator) since that's
    // where tagging completes. Labels for the merge PR are handled there.
};

const execute = async (toolbox: Toolbox<Console, ReleaseCiReleaseOptions>): Promise<void> => {
    const warnings: RunWarnings = { recovery: [] };

    // Every exit path, failures included: the warnings (success-walk comments,
    // notifications, forge releases, extra files) are often why the run failed.
    try {
        await runRelease(toolbox, warnings);
    } finally {
        reportWarnings(toolbox.logger, [...warnings.recovery, ...(warnings.plan?.() ?? [])]);
    }
};

export default execute as CommandExecute<Toolbox>;
