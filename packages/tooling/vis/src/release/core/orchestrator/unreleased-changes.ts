import { join, relative, sep } from "node:path";

import zeptomatch from "zeptomatch";

import { DEFAULT_CHANGES_DIR } from "../../config";
import { VisReleaseError } from "../../errors";
import type { UnreleasedDependenciesMode } from "../../types";
import { collectExplicitBumps, formatChangeFile } from "../change-file";
import { buildIgnoreCommitMatchers, isIgnoredCommit } from "../generate/conventional-commits";
import type { CommandRunner } from "../package-managers/interface";
import { resolveCurrentVersion } from "../version-resolver";
import type { OrchestratorContext } from "./context";
import { runtimeDependencyEdges } from "./publish-dependencies";

/** A package outside the release whose own code changed since its last release tag, and a released package needs it. */
export interface DependencyWithUnreleasedChanges {
    dependency: string;
    /** The packages in the release that depend on it. */
    dependents: string[];
    /** Subjects of the commits since `tag` that touch more than tests or docs, oldest last. */
    subjects: string[];
    /** The dependency's own last release tag. */
    tag: string;
}

/** What counts as a change to a package when `changedFilePatterns` is left at its default: anything but these. */
const NON_RELEASE_FILES = [
    "**/*.md",
    "**/*.mdx",
    "**/*.{test,spec}.*",
    "**/__tests__/**",
    "**/__snapshots__/**",
    "**/__fixtures__/**",
    "**/__mocks__/**",
    "{test,tests,docs,doc,e2e}/**",
    "LICENSE*",
];

const DEFAULT_CHANGED_FILE_PATTERNS = ["**"];

/** The mode the config asks for; a value that is none of the three is an error, not a silent `"warn"`. */
export const resolveUnreleasedDependenciesMode = (mode: string | undefined): UnreleasedDependenciesMode => {
    if (mode === undefined) {
        return "warn";
    }

    if (mode === "off" || mode === "warn" || mode === "release") {
        return mode;
    }

    throw new VisReleaseError({
        code: "CONFIG_INVALID",
        hint: 'Use "off", "warn" or "release".',
        message: `release.unreleasedDependencies must be "off", "warn" or "release", got ${JSON.stringify(mode)}.`,
    });
};

/**
 * Commits since `tag` that touch `dir`, with the files they change there (relative to it). Read from `dir` so git
 * limits the paths to it and reports them relative to it.
 */
const commitsSince = async (runner: CommandRunner, dir: string, tag: string, nested: ReadonlyArray<string>): Promise<{ files: string[]; subject: string }[]> => {
    const marker = "@@VIS_UNRELEASED_COMMIT@@";
    // A package nested in this one has its own tag and its own changes: its files are not this package's.
    const excluded = nested.map((path) => `:(exclude)${relative(dir, path).replaceAll("\\", "/")}`);
    const log = await runner.run("git", ["log", `${tag}..HEAD`, `--pretty=format:${marker}%s`, "--name-only", "--relative", "--", ".", ...excluded], { cwd: dir, silent: true });

    if (log.exitCode !== 0) {
        return [];
    }

    return log.stdout
        .split(marker)
        .filter((section) => section.trim() !== "")
        .map((section) => {
            const [subject = "", ...files] = section.split("\n");

            return { files: files.map((file) => file.trim()).filter(Boolean), subject: subject.trim() };
        });
};

/**
 * The internal dependencies of a release that are not in it but changed after their own last release tag.
 *
 * The baseline is each dependency's own tag, not the range a `generate` walks: that range starts at the newest
 * tag of any package, so a commit falls out of it as soon as an unrelated package releases. Tests, docs and
 * release commits do not count, and neither does a dependency with no release tag to compare against.
 */
export const findDependenciesWithUnreleasedChanges = async (
    context: OrchestratorContext,
    releases: ReadonlyArray<{ name: string }>,
    options: { runner: CommandRunner },
): Promise<DependencyWithUnreleasedChanges[]> => {
    const { config, cwd, perPackageConfig } = context;
    const dependentsByDependency = new Map<string, Set<string>>();

    for (const edge of runtimeDependencyEdges(context, releases)) {
        // The package at the workspace root holds every file of the repository: there is no directory to compare.
        if (edge.dependency.dir !== cwd) {
            dependentsByDependency.set(edge.dependency.name, (dependentsByDependency.get(edge.dependency.name) ?? new Set()).add(edge.release.name));
        }
    }

    // A change file that names a package (`none` included) has decided about it.
    const decided = new Set(collectExplicitBumps(context.plan.consumedChangeFiles).keys());
    const workspaceDirs = [...context.packages.map((pkg) => pkg.dir), ...(context.workspaceDirs ?? [])];
    const releaseCommit = buildIgnoreCommitMatchers({ ignoreReleaseCommits: config.ignoreReleaseCommits });
    const versionedBy = config.versionPr?.title ?? "🚀 Versioned release";
    const found: DependencyWithUnreleasedChanges[] = [];

    for (const [name, dependents] of dependentsByDependency) {
        if (decided.has(name)) {
            continue;
        }

        const pkg = context.depGraph.getPackage(name)!;
        const perPkg = perPackageConfig.get(name);
        const last = await resolveCurrentVersion(pkg, "git-tag", context.depGraph, {
            channelPrerelease: context.channelPrerelease,
            cwd,
            perPackageConfig: perPkg,
            pm: context.pm,
            runner: options.runner,
            workspaceConfig: config,
        });

        if (last.resolvedFrom !== "git-tag" || last.tag === undefined) {
            continue;
        }

        const patterns = perPkg?.changedFilePatterns ?? config.changedFilePatterns ?? DEFAULT_CHANGED_FILE_PATTERNS;
        const byDefault = patterns.length === 1 && patterns[0] === "**";
        const counts = (file: string): boolean => (byDefault ? !NON_RELEASE_FILES.some((glob) => zeptomatch(glob, file)) : patterns.some((glob) => zeptomatch(glob, file)));
        const commits = await commitsSince(
            options.runner,
            pkg.dir,
            last.tag,
            workspaceDirs.filter((dir) => dir.startsWith(`${pkg.dir}${sep}`) || dir.startsWith(`${pkg.dir}/`)),
        );
        const subjects = commits
            .filter((commit) => !isIgnoredCommit(commit.subject, releaseCommit) && !commit.subject.startsWith(versionedBy) && commit.files.some((file) => counts(file)))
            .map((commit) => commit.subject);

        if (subjects.length > 0) {
            found.push({ dependency: name, dependents: [...dependents].toSorted(), subjects, tag: last.tag });
        }
    }

    return found.toSorted((a, b) => a.dependency.localeCompare(b.dependency));
};

/** The warning for what `findDependenciesWithUnreleasedChanges` found: the dependency, its dependents and the commits. */
export const describeDependenciesWithUnreleasedChanges = (found: ReadonlyArray<DependencyWithUnreleasedChanges>, adding: boolean): string =>
    found
        .map(({ dependency, dependents, subjects, tag }) => {
            const shown = subjects.slice(0, 5).map((subject) => `    - ${subject}`);

            if (subjects.length > shown.length) {
                shown.push(`    - … and ${subjects.length - shown.length} more`);
            }

            return [
                `${dependency} is not in this release but has ${subjects.length} commit(s) since ${tag}, and ${dependents.join(", ")} depend${dependents.length === 1 ? "s" : ""} on it.`,
                ...shown,
                adding ? "  A patch release for it is added." : '  Release it with them (add a change file), or set release.unreleasedDependencies to "release" to have this done for you.',
            ].join("\n");
        })
        .join("\n");

const fileSlug = (name: string): string =>
    name
        .toLowerCase()
        .replaceAll(/[^a-z0-9]+/g, "-")
        .replaceAll(/^-|-$/g, "");

/** Write one staged patch change file per dependency, its commit subjects as the changelog entry. Returns the paths. */
export const writeUnreleasedDependencyChangeFiles = async (
    context: OrchestratorContext,
    found: ReadonlyArray<DependencyWithUnreleasedChanges>,
    options: { fileNamePrefix: string; runner: CommandRunner },
): Promise<string[]> => {
    const { access, mkdir, writeFile } = await import("node:fs/promises");
    const exists = async (path: string): Promise<boolean> => await access(path).then(
        () => true,
        () => false,
    );
    const dir = join(context.cwd, context.config.changesDir ?? DEFAULT_CHANGES_DIR);
    const written: string[] = [];

    await mkdir(dir, { recursive: true });

    for (const entry of found) {
        // Two names can slugify alike (`@a/b-c`, `@a-b/c`): the second takes a counter rather than overwrite the first.
        const base = `${options.fileNamePrefix}-${fileSlug(entry.dependency)}`;
        let path = join(dir, `${base}.md`);
        let counter = 1;

        while (await exists(path)) {
            counter += 1;
            path = join(dir, `${base}-${counter}.md`);
        }

        await writeFile(path, formatChangeFile({ bumps: { [entry.dependency]: "patch" } }, entry.subjects.map((subject) => `- ${subject}`).join("\n")));
        written.push(path);
    }

    // Staged like the `--generate` files: applying the plan stages their deletion, and git only can for a tracked path.
    const staged = await options.runner.run("git", ["add", "--", ...written], { cwd: context.cwd, silent: true });

    if (staged.exitCode !== 0) {
        throw new Error(`could not stage the change files for ${found.map((entry) => entry.dependency).join(", ")}: ${staged.stderr.trim() || `exit ${staged.exitCode}`}`);
    }

    return written;
};

/** Most rounds `"release"` mode runs: each adds the dependencies found, whose own dependencies can in turn be found. */
const MAX_ROUNDS = 10;

export interface ApplyUnreleasedDependenciesResult {
    /** The context after the change files that were added, so it plans them. */
    context: OrchestratorContext;
    /** The message to print for what was found, or `undefined` when nothing was. */
    warning?: string;
    /** Change files written (`"release"` mode). */
    written: string[];
}

/**
 * Act on `release.unreleasedDependencies` for the plan of `context`: nothing (`off`), a warning (`warn`), or
 * a patch change file per dependency, repeated until no further dependency turns up (`release`). `rebuild` makes
 * the context that plans the files just written.
 */
export const applyUnreleasedDependencies = async (
    context: OrchestratorContext,
    options: { fileNamePrefix: string; rebuild: () => Promise<OrchestratorContext>; runner: CommandRunner },
): Promise<ApplyUnreleasedDependenciesResult> => {
    const mode = resolveUnreleasedDependenciesMode(context.config.unreleasedDependencies);
    let current = context;
    const written: string[] = [];
    const warnings: string[] = [];
    // A dependency written in an earlier round that the rebuilt plan still does not carry is not written again.
    const added = new Set<string>();

    if (mode === "off") {
        return { context, written };
    }

    for (let round = 0; round < MAX_ROUNDS; round += 1) {
        const candidates = await findDependenciesWithUnreleasedChanges(current, current.plan.releases, { runner: options.runner });
        const found = candidates.filter((entry) => !added.has(entry.dependency));

        if (found.length === 0) {
            break;
        }

        warnings.push(describeDependenciesWithUnreleasedChanges(found, mode === "release" && round < MAX_ROUNDS - 1));

        if (mode === "warn" || round === MAX_ROUNDS - 1) {
            break;
        }

        written.push(...(await writeUnreleasedDependencyChangeFiles(current, found, options)));

        for (const entry of found) {
            added.add(entry.dependency);
        }

        current = await options.rebuild();
    }

    return { context: current, warning: warnings.length > 0 ? warnings.join("\n") : undefined, written };
};
