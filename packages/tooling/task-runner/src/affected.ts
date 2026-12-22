import { execFile } from "node:child_process";
import { existsSync } from "node:fs";
// `path.matchesGlob` is flagged as experimental below Node 22.17 but is
// stable in the 22.x runtimes we ship against, and avoids pulling in a
// glob dependency.
// eslint-disable-next-line n/no-unsupported-features/node-builtins
import { matchesGlob } from "node:path";

// path utilities not needed - git returns workspace-relative paths
import type { ExternalInputDefinition } from "./external-inputs";
import { computeExternalInputHashes, findChangedExternalInputs, projectsForExternalPatterns } from "./external-inputs";
import type { NativeBindings } from "./native-binding";
import { loadNativeBindings } from "./native-binding";
import type { AffectedScope, ProjectConfiguration, ProjectGraph } from "./types";

/**
 * Validates a git ref to prevent command injection and `git` option injection.
 * Only allows characters valid in git refs (`\w`, `.`, `-`, `/`, `~`, `^`,
 * `@`, `{`, `}`) and rejects leading dashes so values like `--help` cannot
 * be interpreted as options when passed positionally to `git`.
 *
 * NOTE: This is intentionally mirrored in
 * `packages/tooling/vis/src/commands/ignore-helpers.ts` (`GIT_REF_RE` +
 * `validateGitRef`). If you change the regex or error message here, update
 * the mirror too — vis can't import from task-runner without breaking the
 * test isolation that keeps `vitest run __tests__/ignore.test.ts` runnable
 * without a pre-built task-runner dist.
 */
const validateGitRef = (ref: string): void => {
    if (!/^[\w./~^@{}][\w.\-/~^@{}]*$/.test(ref)) {
        throw new Error(
            `Invalid git ref: "${ref}". Refs must start with an alphanumeric character or one of _ . / ~ ^ @ { } and may only contain letters, digits, dots, dashes, underscores, slashes, tildes, carets, @, and braces.`,
        );
    }
};

/**
 * Options for determining affected projects.
 */
interface AffectedOptions {
    /**
     * Extra changed-file paths to fold into the git diff before mapping
     * files to projects — workspace-relative, same shape as `git diff
     * --name-only` output.
     *
     * Callers use this to account for changes git's ref-to-ref diff cannot
     * see, most importantly the uncommitted working tree (`git status
     * --porcelain`). Merged and deduped with the diff result, so a path
     * appearing in both is counted once.
     */
    additionalChangedFiles?: string[];

    /** The base ref to compare against (default: "main") */
    base?: string;

    /**
     * Control how far downstream (dependents of changed projects) to include.
     * @default "deep"
     */
    downstream?: AffectedScope;

    /**
     * File-set inputs that resolve outside `workspaceRoot`, together with the
     * projects that declared them. Built by `collectExternalInputs` so
     * affected detection maps external paths to the same owners the hasher
     * used for the cache key.
     */
    externalInputs?: ExternalInputDefinition[];

    /**
     * Owners for files that lie outside every project root but belong to
     * specific projects rather than the whole workspace, keyed by
     * workspace-relative path. A Cargo workspace's root `Cargo.lock` is the
     * motivating case: it changes the member crates, not the JS packages.
     * A listed file is attributed to exactly these projects, never treated
     * as a workspace-wide change.
     */
    fileOwners?: Record<string, string[]>;

    /** The head ref to compare (default: "HEAD") */
    head?: string;

    /**
     * Workspace-relative glob patterns (`path.matchesGlob` syntax) for
     * changed files that belong to no project and should not count as a
     * change at all.
     *
     * By default a changed file outside every project root is treated as a
     * global change and marks every project affected. A file matching one
     * of these patterns is skipped instead. The patterns are only checked
     * for files that belong to NO project: a file inside a project root is
     * never filtered, so a broad pattern like `*.md` cannot hide a real
     * package change. A workspace-root project (`root: "."`) does not count
     * as an owner here: a matching file marks only the root project affected.
     *
     * `*` does not cross `/`: `*.md` matches `README.md` but not
     * `docs/guide.md`; use `docs/**` for a whole folder.
     */
    ignoredFiles?: string[];

    /**
     * External-input content hashes from the previous run, keyed by pattern.
     * When omitted every external input counts as changed, because affected
     * detection has no baseline to compare against.
     */
    previousExternalInputHashes?: Record<string, string>;
    /** Project graph for dependency resolution */
    projectGraph: ProjectGraph;
    /** All project configurations keyed by name */
    projects: Record<string, ProjectConfiguration>;

    /**
     * Control how far upstream (dependencies of changed projects) to include.
     * @default "none"
     */
    upstream?: AffectedScope;
    /** The workspace root directory */
    workspaceRoot: string;
}

/**
 * Result of affected detection.
 */
interface AffectedResult {
    /** All affected projects (union of changed, downstream, and upstream) */
    affectedProjects: string[];
    /** External input patterns whose contents changed since the previous snapshot */
    changedExternalInputs: string[];
    /** Files that changed between base and head */
    changedFiles: string[];
    /** Projects that were directly changed */
    changedProjects: string[];
    /** Projects affected because they depend on changed projects */
    downstreamProjects: string[];

    /**
     * Current content hashes for every external input pattern. Callers
     * persist this as the next run's baseline.
     */
    externalInputHashes: Record<string, string>;
    /** Changed files outside every project that were skipped because they matched `ignoredFiles` */
    ignoredFiles: string[];
    /** Projects that changed projects depend on */
    upstreamProjects: string[];
}

const isWorkspaceRoot = (root: string): boolean => root === "" || root === ".";

/**
 * Builds a map from each project to the set of projects that depend on it (reverse/downstream).
 */
const buildReverseDependencyMap = (projectGraph: ProjectGraph): Map<string, Set<string>> => {
    const map = new Map<string, Set<string>>();

    for (const [project, dependencies] of Object.entries(projectGraph.dependencies)) {
        for (const dependency of dependencies) {
            let set = map.get(dependency.target);

            if (!set) {
                set = new Set();
                map.set(dependency.target, set);
            }

            set.add(project);
        }
    }

    return map;
};

/**
 * Builds a map from each project to the set of projects it depends on (forward/upstream).
 */
const buildForwardDependencyMap = (projectGraph: ProjectGraph): Map<string, Set<string>> => {
    const map = new Map<string, Set<string>>();

    for (const [project, dependencies] of Object.entries(projectGraph.dependencies)) {
        const set = new Set<string>();

        for (const dependency of dependencies) {
            set.add(dependency.target);
        }

        if (set.size > 0) {
            map.set(project, set);
        }
    }

    return map;
};

/**
 * Expands a set of changed projects based on upstream/downstream scope settings.
 * Returns a new set containing all affected projects.
 *
 * Breadth first from the changed projects, natively: downstream follows the projects that depend on a changed one,
 * upstream the projects a changed one depends on. A "direct" scope adds immediate neighbours only, "deep" every
 * transitive one.
 */
const expandAffected = (
    changedProjects: Set<string>,
    projectGraph: ProjectGraph,
    options: { downstream: AffectedScope; upstream: AffectedScope },
): { affected: Set<string>; downstream: Set<string>; upstream: Set<string> } => {
    const entries = Object.entries(projectGraph.dependencies);
    const expansion = (loadNativeBindings() as NativeBindings).expandAffected(
        [...changedProjects],
        entries.map(([project]) => project),
        entries.map(([, dependencies]) => dependencies.map((dependency) => dependency.target)),
        options.downstream,
        options.upstream,
    );

    return { affected: new Set(expansion.affected), downstream: new Set(expansion.downstream), upstream: new Set(expansion.upstream) };
};

/**
 * Gets the merge-base between two refs.
 */
const getMergeBase = (workspaceRoot: string, base: string, head: string): Promise<string> =>
    new Promise((resolve, reject) => {
        execFile("git", ["merge-base", base, head], { cwd: workspaceRoot }, (error, stdout) => {
            if (error) {
                reject(error);
            } else {
                resolve(stdout.trim());
            }
        });
    });

/**
 * Re-labels a spawn failure with the reason it actually happened, and passes
 * anything else through untouched.
 *
 * The bare `spawn git ENOENT` this replaces named neither git nor affected
 * detection nor what to install — and the usual CI base images (alpine node)
 * ship without git, so it is a common first encounter.
 *
 * `code`/`path`/`syscall` cannot tell the two ENOENT causes apart: spawning
 * into a directory that does not exist reports `path: "git"` and
 * `syscall: "spawn git"` exactly as a missing binary does. The workspace
 * root is therefore checked directly, so a bad `--cwd` is never answered
 * with "install git" when git is sitting right there.
 */
const withSpawnFailureHint = (error: unknown, workspaceRoot: string): unknown => {
    const failure = error as NodeJS.ErrnoException & { path?: string };

    if (failure?.code !== "ENOENT" || (failure.path !== "git" && failure.syscall !== "spawn git")) {
        return error;
    }

    if (!existsSync(workspaceRoot)) {
        return new Error(`Affected detection could not enter the workspace root: ${workspaceRoot} does not exist.`, { cause: error });
    }

    return new Error(
        "Affected detection needs the `git` binary, which was not found on PATH. "
        + "Install it (`apk add git` on alpine, `apt-get install -y git` on debian) "
        + "or run the target without `--affected`.",
        { cause: error },
    );
};

/**
 * Largest stdout `git diff --name-only` may produce. The `execFile` default
 * (1 MiB) cuts off a diff of a long-lived branch or a distant merge-queue base
 * (about 20k changed paths) and the run dies with ERR_CHILD_PROCESS_STDIO_MAXBUFFER.
 */
const GIT_DIFF_MAX_BUFFER = 512 * 1024 * 1024;

/**
 * Gets the list of files changed between two git refs.
 * Uses execFile with argument arrays to prevent command injection.
 */
const getChangedFiles = async (workspaceRoot: string, base: string, head: string): Promise<string[]> => {
    validateGitRef(base);
    validateGitRef(head);

    try {
        // Use merge-base to handle diverged branches correctly
        const mergeBase = await getMergeBase(workspaceRoot, base, head);

        return await new Promise((resolve, reject) => {
            execFile("git", ["diff", "--name-only", mergeBase, head], { cwd: workspaceRoot, maxBuffer: GIT_DIFF_MAX_BUFFER }, (error, stdout) => {
                if (error) {
                    reject(error);
                } else {
                    resolve(stdout.trim().split("\n").filter(Boolean));
                }
            });
        });
    } catch (error) {
        // A missing binary is not a diverged-branch problem, and the
        // fallback below cannot succeed either — both paths shell out to
        // the same missing executable. Fail here with the real reason.
        const relabelled = withSpawnFailureHint(error, workspaceRoot);

        if (relabelled !== error) {
            throw relabelled;
        }

        // Fallback: direct diff with ... syntax (for shallow clones)
        return new Promise((resolve, reject) => {
            execFile("git", ["diff", "--name-only", `${base}...${head}`], { cwd: workspaceRoot, maxBuffer: GIT_DIFF_MAX_BUFFER }, (diffError, stdout) => {
                if (diffError) {
                    reject(withSpawnFailureHint(diffError, workspaceRoot));
                } else {
                    resolve(stdout.trim().split("\n").filter(Boolean));
                }
            });
        });
    }
};

/**
 * Determines which projects are affected by changes between two git refs.
 *
 * Uses `git diff` to find changed files, maps them to projects based on
 * project roots, then walks the project dependency graph to find all
 * transitively affected projects.
 *
 * This is the same strategy used by `nx affected` and `turbo run --filter=[base...]`.
 */
const getAffectedProjects = async (options: AffectedOptions): Promise<AffectedResult> => {
    const {
        additionalChangedFiles,
        base = "main",
        downstream = "deep",
        externalInputs,
        fileOwners,
        head = "HEAD",
        ignoredFiles: ignoredPatterns,
        previousExternalInputHashes,
        projectGraph,
        projects,
        upstream = "none",
        workspaceRoot,
    } = options;

    // Get changed files from git, then fold in any caller-supplied paths
    // (e.g. the uncommitted working tree) that the ref-to-ref diff cannot
    // see. Deduped so a path present in both is only mapped once.
    const diffedFiles = await getChangedFiles(workspaceRoot, base, head);
    const changedFiles
        = additionalChangedFiles && additionalChangedFiles.length > 0 ? [...new Set([...diffedFiles, ...additionalChangedFiles])] : diffedFiles;

    // Map changed files to projects
    const rootProject = Object.entries(projects).find(([, config]) => isWorkspaceRoot(config.root))?.[0];
    const changedProjects = new Set<string>();
    const ignoredFiles: string[] = [];
    let globalChange = false;

    // Which project owns each file: a `fileOwners` entry first, otherwise the most specific project root the file is
    // in. A workspace-root project (`root: "."`) never owns a file here: a file outside every other project (a root
    // `tsconfig.json`, the lockfile) is shared by the whole workspace and stays a global change.
    const listedOwners = Object.entries(fileOwners ?? {}).filter(([, owners]) => Boolean(owners));
    const projectRoots = Object.entries(projects);
    const fileOwnership = (loadNativeBindings() as NativeBindings).classifyChangedFiles(
        changedFiles,
        projectRoots.map(([name]) => name),
        projectRoots.map(([, config]) => config.root),
        listedOwners.map(([file]) => file),
        listedOwners.map(([, owners]) => owners),
    );

    for (const [index, file] of changedFiles.entries()) {
        const ownership = fileOwnership[index] as { kind: string; projects: string[] };

        if (ownership.kind !== "nobody") {
            for (const owner of ownership.projects) {
                changedProjects.add(owner);
            }
        } else if (ignoredPatterns?.some((pattern) => matchesGlob(file, pattern))) {
            ignoredFiles.push(file);

            if (rootProject !== undefined) {
                changedProjects.add(rootProject);
            }
        } else {
            // File is outside all projects (e.g., root tsconfig.json, package.json)
            // This is a global change — mark all projects as affected
            globalChange = true;
        }
    }

    // External inputs live outside the git work tree, so `git diff` cannot
    // see them. Compare their content hashes with the previous run's snapshot
    // and attribute a change to the same projects the hasher credits with the
    // input. When there is no snapshot, every external input counts as
    // changed — reporting "nothing changed" for state we have never observed
    // would silently skip the owning projects.
    const externalInputHashes = externalInputs && externalInputs.length > 0 ? await computeExternalInputHashes(externalInputs) : {};
    const changedExternalInputs = externalInputs ? findChangedExternalInputs(externalInputs, externalInputHashes, previousExternalInputHashes) : [];

    if (globalChange) {
        return {
            affectedProjects: Object.keys(projects),
            changedExternalInputs,
            changedFiles,
            changedProjects: [...changedProjects],
            downstreamProjects: [],
            externalInputHashes,
            ignoredFiles,
            upstreamProjects: [],
        };
    }

    for (const project of projectsForExternalPatterns(externalInputs ?? [], changedExternalInputs)) {
        changedProjects.add(project);
    }

    // Walk the dependency graph with scope control
    const result = expandAffected(changedProjects, projectGraph, { downstream, upstream });

    return {
        affectedProjects: [...result.affected],
        changedExternalInputs,
        changedFiles,
        changedProjects: [...changedProjects],
        downstreamProjects: [...result.downstream],
        externalInputHashes,
        ignoredFiles,
        upstreamProjects: [...result.upstream],
    };
};

/**
 * Filters tasks to only include those that are affected by changes.
 */
const filterAffectedTasks = (taskIds: string[], affectedProjects: Set<string>): string[] =>
    taskIds.filter((taskId) => {
        const parts = taskId.split(":");
        const project = parts[0] as string;

        return affectedProjects.has(project);
    });

export type { AffectedOptions, AffectedResult };
export { buildForwardDependencyMap, buildReverseDependencyMap, expandAffected, filterAffectedTasks, getAffectedProjects, getChangedFiles };
