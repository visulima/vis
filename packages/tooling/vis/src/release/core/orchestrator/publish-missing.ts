import { mkdir, writeFile } from "node:fs/promises";
import { relative, resolve } from "node:path";

import semver from "semver";

import { DEFAULT_CHANGES_DIR } from "../../config";
import type { PlannedRelease } from "../../types";
import { formatChangeFile } from "../change-file";
import { DEFAULT_RELEASE_COMMIT_PATTERNS } from "../generate/conventional-commits";
import { createTag, defaultTagFor, pushTags, renderTagPattern, resolveReleaseSource } from "../git";
import { resolveSyncTagGroups } from "../group-tags";
import type { CommandRunner } from "../package-managers/interface";
import { createShellRunner } from "../shell-runner";
import { clearCurrentVersionMemo, resolveCurrentVersion } from "../version-resolver";
import type { OrchestratorContext } from "./context";
import { publishContext } from "./publish";
import type { RegistryProbe } from "./publish-dependencies";
import { npmRegistryProbe } from "./publish-dependencies";
import type { PublishContextOptions, PublishContextResult } from "./publish-types";

/**
 * A version that a release commit wrote to a manifest but that never got its
 * release tag — the trace a wave leaves when a package fails to publish
 * (tags are only created after a successful publish).
 */
export interface MissingRelease {
    /** The release commit that set `version`. */
    commit: string;
    name: string;
    /** `true` when the registry already has `version` (published, never tagged): tag only. */
    onRegistry: boolean;
    /** Highest version already tagged for the package. */
    previousVersion: string;
    /** `true` for a private package (`privatePackages.tag`): its version is only tagged, and the registry is never asked. */
    private?: true;
    /** Where the tag goes: the commit the release commit's `Release-Source` trailer names, else the release commit. */
    target: string;
    version: string;
}

/**
 * A version a release commit set, never published, whose package changed since: the commit's
 * content can't be rebuilt from HEAD, so the next wave releases the version from HEAD as a patch.
 */
export interface StrandedRelease {
    name: string;
    previousVersion: string;
    sha: string;
    version: string;
}

export interface FindMissingReleasesResult {
    missing: MissingRelease[];
    /** Packages that looked unreleased but were left alone, and why. */
    skipped: { name: string; reason: string }[];
    /** Versions to release from HEAD with the next wave, see {@link StrandedRelease}. */
    stranded: StrandedRelease[];
}

/**
 * The commit that last changed the manifest's `version` field, with its
 * subject. `-G` matches diffs whose added/removed lines match, so a range
 * rewrite elsewhere in the manifest does not count.
 */
const findVersionCommit = async (runner: CommandRunner, cwd: string, manifestPath: string): Promise<{ sha: string; subject: string } | undefined> => {
    const result = await runner.run("git", ["log", "-1", "--format=%H%x00%s", String.raw`-G"version"[[:space:]]*:`, "--", manifestPath], { cwd, silent: true });
    const [sha, subject] = result.stdout.trim().split("\0");

    return result.exitCode === 0 && sha ? { sha, subject: subject ?? "" } : undefined;
};

/** The commits the push at HEAD brought in: HEAD, and what it merged in when it is a merge commit. */
const commitsOfPush = async (runner: CommandRunner, cwd: string): Promise<Set<string>> => {
    const range = await runner.run("git", ["rev-list", "HEAD^..HEAD"], { cwd, silent: true });
    const list = range.exitCode === 0 ? range : await runner.run("git", ["rev-list", "-1", "HEAD"], { cwd, silent: true });

    return new Set(list.exitCode === 0 ? list.stdout.split("\n").filter(Boolean) : []);
};

/** The version the manifest had before `commit`, for a package with no tag to read it from. */
const versionBefore = async (runner: CommandRunner, cwd: string, commit: string, manifestPath: string): Promise<string> => {
    const shown = await runner.run("git", ["show", `${commit}^:./${relative(cwd, manifestPath).replaceAll("\\", "/")}`], { cwd, silent: true });

    try {
        const { version } = JSON.parse(shown.stdout) as { version?: string };

        return shown.exitCode === 0 && semver.valid(version) ? version! : "0.0.0";
    } catch {
        return "0.0.0";
    }
};

/**
 * Find npm packages whose manifest version was set by a release commit but
 * never tagged. Guards — each one skips rather than publishes:
 *   - npm packages only, not private (unless `privatePackages.tag`: those are only tagged), not `skipNpmPublish`;
 *   - the package already has a release tag and the manifest version is
 *     greater than the highest one (keeps `0.0.0-development`-style and
 *     registry-resolved manifests out);
 *   - the commit that set the version is a release commit (a hand-edited
 *     version is not published behind anyone's back);
 *   - the package dir is unchanged since that commit, so what is packed is
 *     what was versioned;
 *   - the registry gives a definite answer.
 */
export const findMissingReleases = async (
    context: OrchestratorContext,
    options: {
        /**
         * Also consider a package that has no release tag at all, when the commit that set its version is part of the
         * push at HEAD (HEAD itself, or what HEAD merged in). A merged release PR of a repo that was never tagged
         * is the case: an older release commit that no tag follows is left alone, it may be a version nobody meant to release.
         */
        includeUntaggedInPush?: boolean;
        projects?: string[];
        registryProbe?: RegistryProbe;
        runner?: CommandRunner;
    } = {},
): Promise<FindMissingReleasesResult> => {
    const runner = options.runner ?? createShellRunner();
    const probe = options.registryProbe ?? npmRegistryProbe(runner, context.cwd);
    const result: FindMissingReleasesResult = { missing: [], skipped: [], stranded: [] };
    const versionedBy = context.config.versionPr?.title ?? "🚀 Versioned release";
    const isReleaseCommit = (subject: string): boolean =>
        subject.startsWith(versionedBy) || DEFAULT_RELEASE_COMMIT_PATTERNS.some((pattern) => pattern.test(subject));
    const { default: zeptomatch } = await import("zeptomatch");
    const globs = options.projects ?? [];
    let pushed = options.includeUntaggedInPush === true ? await commitsOfPush(runner, context.cwd) : new Set<string>();
    const groupedTags = resolveSyncTagGroups(
        context.config,
        context.packages.map(({ name, version }) => {
            return { name, version };
        }),
    ).grouped;

    // A shallow clone has no tags, so every package would look untagged, and HEAD would be the commit that set every version.
    const shallow = pushed.size > 0 ? await runner.run("git", ["rev-parse", "--is-shallow-repository"], { cwd: context.cwd, silent: true }) : undefined;

    if (shallow?.stdout.trim() === "true") {
        result.skipped.push({
            name: "*",
            reason: "the repository is a shallow clone, so release tags may be missing and no package without one is recovered; fetch the full history (fetch-depth: 0)",
        });
        pushed = new Set<string>();
    }

    for (const pkg of context.packages) {
        const perPkg = context.perPackageConfig.get(pkg.name);

        // A private package is never on the registry; with `privatePackages.tag` its versions are tagged like any other.
        const privateTagged = pkg.private && context.config.privatePackages?.tag === true;

        if (pkg.ecosystem !== undefined || (pkg.private && !privateTagged) || perPkg?.skipNpmPublish === true || !semver.valid(pkg.version)) {
            continue;
        }

        if (globs.length > 0 && !globs.some((glob) => glob === pkg.name || zeptomatch(glob, pkg.name))) {
            continue;
        }

        const tagged = await resolveCurrentVersion(pkg, "git-tag", context.depGraph, {
            channelPrerelease: context.channelPrerelease,
            cwd: context.cwd,
            perPackageConfig: perPkg,
            pm: context.pm,
            runner,
            workspaceConfig: context.config,
        });

        const hasTag = tagged.resolvedFrom === "git-tag";

        if (hasTag ? !semver.gt(pkg.version, tagged.version) : pushed.size === 0) {
            continue;
        }

        const skip = (reason: string): void => {
            result.skipped.push({ name: pkg.name, reason: `${pkg.version} is untagged but ${reason}` });
        };

        const commit = await findVersionCommit(runner, context.cwd, pkg.manifestPath);

        // A package that was never tagged is a candidate only through the push at HEAD: anything else about it
        // (an old commit, a version set by hand, a group's shared tag) is not a release that failed, so it is not reported.
        if (!hasTag && (!commit || !pushed.has(commit.sha) || !isReleaseCommit(commit.subject) || groupedTags.has(pkg.name))) {
            continue;
        }

        if (!commit) {
            skip("the commit that set it could not be found");
            continue;
        }

        if (!isReleaseCommit(commit.subject)) {
            skip(`it was set by ${commit.sha.slice(0, 7)} ("${commit.subject}"), which is not a release commit`);
            continue;
        }

        const onRegistry = privateTagged ? false : await probe(pkg, pkg.version, perPkg?.registry);

        if (onRegistry === undefined) {
            skip("the registry could not confirm whether it is published");
            continue;
        }

        const diff = await runner.run("git", ["diff", "--quiet", commit.sha, "--", pkg.dir], { cwd: context.cwd, silent: true });

        // ponytail: only the package dir is compared; content inlined from outside it (a shared
        // source dir, a catalog version) can drift unnoticed. Compare the packed tarball if that bites.
        // The push that merged a release PR brought the version commit in with whatever else landed on the branch
        // meanwhile; HEAD is then what is released, so a change since that commit is no reason to hold it back.
        if (diff.exitCode !== 0 && !pushed.has(commit.sha)) {
            // The commit's content is no longer on HEAD, so it can't be published as set. Release the
            // version from HEAD as the next patch instead. If the registry already has it, tag by hand.
            if (onRegistry) {
                skip(`${pkg.dir} changed since ${commit.sha.slice(0, 7)} and the registry has it; tag it by hand`);
            } else {
                result.stranded.push({ name: pkg.name, previousVersion: tagged.version, sha: commit.sha, version: pkg.version });
            }

            continue;
        }

        // A wave released with `tagTarget: "source"` tagged the commit it was
        // planned from; once its release commit was rebased, the commits under
        // it are not in that wave and must stay in the next range.
        let target: string;

        try {
            target = (await resolveReleaseSource({ cwd: context.cwd, runner }, commit.sha)) ?? commit.sha;
        } catch (error) {
            skip((error as Error).message);
            continue;
        }

        const previousVersion = hasTag ? tagged.version : await versionBefore(runner, context.cwd, commit.sha, pkg.manifestPath);

        result.missing.push({ commit: commit.sha, name: pkg.name, onRegistry, previousVersion, ...(privateTagged ? { private: true as const } : {}), target, version: pkg.version });
    }

    return result;
};

/**
 * Write one change file per stranded version into the changes directory, pinned with `releaseAs`
 * so the next plan releases exactly that version from HEAD. The body records which release commit set the version.
 */
export const writeStrandedChangeFiles = async (context: OrchestratorContext, stranded: ReadonlyArray<StrandedRelease>): Promise<string[]> => {
    const dir = resolve(context.cwd, context.config.changesDir ?? DEFAULT_CHANGES_DIR);
    const runner = createShellRunner();
    const written: string[] = [];

    await mkdir(dir, { recursive: true });

    for (const entry of stranded) {
        const file = resolve(dir, `stranded-${encodeURIComponent(entry.name)}-${entry.version}.md`);
        const body = `Release ${entry.version}. Commit ${entry.sha.slice(0, 7)} set this version and it was never published, so it is released from HEAD.`;

        await writeFile(file, formatChangeFile({ bump: "patch", package: entry.name, releaseAs: entry.version }, body));
        written.push(file);
    }

    // Staged, as the `--generate` path stages its files: applying the plan deletes these change files,
    // and git can only stage that deletion of a path it tracks.
    const staged = await runner.run("git", ["add", "--", ...written], { cwd: context.cwd, silent: true });

    if (staged.exitCode !== 0) {
        throw new Error(`could not stage the stranded change files: ${staged.stderr.trim() || `exit ${staged.exitCode}`}`);
    }

    return written;
};

/** The release tag of `name@version` under the package's (or workspace's) `releaseTagPattern`. */
export const releaseTagFor = (context: OrchestratorContext, name: string, version: string): string => {
    const pattern = context.perPackageConfig.get(name)?.releaseTagPattern ?? context.config.releaseTagPattern;

    return pattern ? renderTagPattern(pattern, { channel: context.channel?.tag, name, version }) : defaultTagFor(name, version);
};

/** The bump a recovered version represents, as the plan would have labelled it. */
const bumpLevelOf = (from: string, to: string): PlannedRelease["type"] => {
    const diff = semver.diff(from, to);

    if (diff === "major" || diff === "premajor") {
        return "major";
    }

    return diff === "minor" || diff === "preminor" ? "minor" : "patch";
};

export interface PublishMissingOptions extends PublishContextOptions {
    /**
     * Publish nothing this run: the missing versions are reported as skipped. Used while stranded versions
     * of the same release are about to publish, so a dependent is never published ahead of its dependency.
     */
    deferRecovery?: boolean;
    /** See `findMissingReleases`: also recover a package that was never tagged, when its release commit is part of this push. */
    includeUntaggedInPush?: boolean;
    /** Limit to packages matching these globs. */
    projects?: string[];
}

export interface PublishMissingResult extends PublishContextResult {
    /** The `missing` entries that were published, or tagged and (unless `noPush`) pushed; a failed one is in `failed` instead. */
    completed: MissingRelease[];
    /** Versions found missing (published, or tagged when already on the registry). */
    missing: MissingRelease[];
    /** Versions a release commit set that cannot be rebuilt from HEAD: the package changed since, and nothing has released them. */
    stranded: StrandedRelease[];
    /** The context's plan warnings, then the post-publish ones (forge releases, success walk, notifications) for the recovered versions. */
    warnings: string[];
}

/**
 * Publish every version a release commit wrote but no wave finished — the
 * self-heal for a partly failed publish. Versions already on the registry
 * only get their tag. Tags go on the release commit (or the commit its
 * `Release-Source` trailer names), not HEAD, so the
 * "last release tag" boundary `generate --since-last-release` walks from
 * does not jump over commits made after it.
 *
 * Run it before planning a new wave: the plan's current versions come from
 * these tags, and a cascade would otherwise recompute a missing version and
 * collide with it.
 */
export const publishMissing = async (context: OrchestratorContext, options: PublishMissingOptions = {}): Promise<PublishMissingResult> => {
    const runner = createShellRunner();
    const found = await findMissingReleases(context, {
        includeUntaggedInPush: options.includeUntaggedInPush,
        projects: options.projects,
        registryProbe: options.registryProbe,
        runner,
    });

    if (options.deferRecovery) {
        for (const entry of found.missing) {
            found.skipped.push({ name: entry.name, reason: `${entry.version} waits until the stranded versions of this release are published` });
        }

        found.missing = [];
    }

    const result: PublishMissingResult = {
        completed: [],
        failed: [],
        missing: found.missing,
        published: [],
        skipped: [...found.skipped],
        stranded: found.stranded,
        tags: [],
        tagsPushed: false,
        warnings: [...context.plan.warnings],
    };

    // The next `buildContext` in this process must read the tags created below.
    if (found.missing.length > 0) {
        clearCurrentVersionMemo();
    }

    const toPublish = found.missing.filter((entry) => !entry.onRegistry);
    const tagOnly = found.missing.filter((entry) => entry.onRegistry);

    if (toPublish.length > 0) {
        const releases: PlannedRelease[] = toPublish.map((entry) => {
            return {
                changeFiles: [],
                isCascadeBump: false,
                isDependencyBump: false,
                isGroupBump: false,
                name: entry.name,
                newVersion: entry.version,
                oldVersion: entry.previousVersion,
                reasons: [],
                sources: [],
                type: bumpLevelOf(entry.previousVersion, entry.version),
            };
        });
        const published = await publishContext(
            // The post-publish steps report through `plan.warnings`; this plan is
            // thrown away, so they are handed back on the result.
            { ...context, plan: { consumedChangeFiles: [], releases, warnings: result.warnings } },
            { ...options, tagTargets: new Map(toPublish.map((entry) => [entry.name, entry.target])) },
        );

        result.failed.push(...published.failed);
        result.published.push(...published.published);
        result.completed.push(...toPublish.filter((entry) => published.published.some((item) => item.name === entry.name && item.version === entry.version)));
        result.skipped.push(...published.skipped);
        result.tags.push(...published.tags);
        result.tagsPushed = published.tagsPushed;
    }

    if (tagOnly.length === 0 || options.dryRun || options.noTag) {
        return result;
    }

    const tagged: string[] = [];
    const taggedEntries: MissingRelease[] = [];

    for (const entry of tagOnly) {
        const tag = releaseTagFor(context, entry.name, entry.version);

        try {
            await createTag({ cwd: context.cwd, runner }, tag, `Release ${entry.name}@${entry.version}`, {
                signing: context.config.signing,
                target: entry.target,
            });
            tagged.push(tag);
            taggedEntries.push(entry);
            result.skipped.push({ name: entry.name, reason: `already-published: tagged ${tag}` });
        } catch (error) {
            result.failed.push({ name: tag, reason: `tag-creation: ${(error as Error).message}` });
        }
    }

    result.tags.push(...tagged);

    if (tagged.length > 0 && !options.noPush) {
        try {
            await pushTags({ cwd: context.cwd, runner });
            result.tagsPushed = true;
        } catch (error) {
            result.tagsPushed = false;
            result.failed.push({ name: "_pushTags", reason: `git push --tags failed: ${(error as Error).message}. Retry with: git push --tags` });
        }
    }

    if (options.noPush || result.tagsPushed) {
        result.completed.push(...taggedEntries);
    }

    return result;
};
