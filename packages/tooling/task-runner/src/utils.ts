import { randomUUID } from "node:crypto";
import { realpathSync } from "node:fs";
import { readFile } from "node:fs/promises";

// eslint-disable-next-line import/no-extraneous-dependencies -- bundled inline by packem from workspace devDependency
import { createXxh3Hasher } from "@shared/xxh3";
import { basename, dirname, isAbsolute, join, normalize, relative, resolve } from "@visulima/path";

import type { NativeBindings } from "./native-binding";
import { loadNativeBindings } from "./native-binding";
import type { Task, TaskResult } from "./types";

/**
 * Hashes a file's content using xxh3-128.
 * Returns undefined if the file cannot be read.
 */
const hashFile = async (filePath: string): Promise<string | undefined> => {
    const [hash] = await (loadNativeBindings() as NativeBindings).hashFileContents([filePath]);

    return hash ?? undefined;
};

/**
 * Hashes the content of each file in parallel; an entry is undefined when its file cannot be read.
 */
const hashFiles = async (filePaths: string[]): Promise<(string | undefined)[]> => {
    if (filePaths.length === 0) {
        return [];
    }

    const hashes = await (loadNativeBindings() as NativeBindings).hashFileContents(filePaths);

    return hashes.map((hash) => hash ?? undefined);
};

/**
 * Hashes one or more string values using xxh3-128.
 */
const hashStrings = (...values: string[]): string => {
    const hash = createXxh3Hasher();

    for (const v of values) {
        hash.update(v);
        hash.update("\0");
    }

    return hash.digest();
};

/**
 * Sorts an object's keys for deterministic serialization.
 */
const sortObjectKeys = (object: Record<string, unknown>): Record<string, unknown> => {
    const sorted: Record<string, unknown> = {};

    for (const key of Object.keys(object).toSorted()) {
        const value = object[key];

        sorted[key]
            = value !== undefined && value !== null && typeof value === "object" && !Array.isArray(value)
                ? sortObjectKeys(value as Record<string, unknown>)
                : value;
    }

    return sorted;
};

/**
 * Recursively collects all file paths in a directory,
 * skipping entries whose name is in the ignored set (directories, files and links alike).
 *
 * Follows symlinks (files and directories) and lists their files under the spelling of the link, the way the
 * native task-hasher walk does (`native/core/src/file_hasher.rs`). A directory is not entered again while it is one
 * of its own ancestors, which ends a symlink cycle; a dangling link is left out. The walk is
 * `list_files` in `native/core/src/file_batch.rs`; paths are spelled as `join(directory, …)` spells them.
 */
const collectFiles = async (directory: string, ignoredDirectories: Set<string>): Promise<string[]> => {
    const spelling = join(directory).replace(/(.)\/$/, "$1");
    const listing = await (loadNativeBindings() as NativeBindings).listFiles(directory, spelling, [...ignoredDirectories]);

    return listing.rootIsFile ? [directory] : listing.files;
};

/**
 * Resolves the working directory for a task.
 */

const resolveTaskCwd = (workspaceRoot: string, task: Task): string => (task.projectRoot ? join(workspaceRoot, task.projectRoot) : workspaceRoot);

/**
 * Creates a failure TaskResult from an error.
 */
const createFailureResult = (task: Task, error: unknown, startTime: number): TaskResult => {
    return {
        code: 1,
        endTime: Date.now(),
        startTime,
        status: "failure",
        task,
        terminalOutput: error instanceof Error ? error.message : String(error),
    };
};

/**
 * Reads and parses a package.json, returning dependency names.
 */
const READ_PACKAGE_DEPS_DEFAULTS = { optional: true, peer: true } as const;

const readPackageDeps = async (
    packageJsonPath: string,
    options: { optional?: boolean; peer?: boolean } = READ_PACKAGE_DEPS_DEFAULTS,
): Promise<Set<string> | undefined> => {
    try {
        const content = await readFile(packageJsonPath, "utf8");
        const pkg = JSON.parse(content) as {
            dependencies?: Record<string, string>;
            devDependencies?: Record<string, string>;
            optionalDependencies?: Record<string, string>;
            peerDependencies?: Record<string, string>;
        };

        const deps = new Set<string>();
        const maps = [pkg.dependencies, pkg.devDependencies];

        if (options.peer !== false) {
            maps.push(pkg.peerDependencies);
        }

        if (options.optional !== false) {
            maps.push(pkg.optionalDependencies);
        }

        for (const depMap of maps) {
            if (depMap) {
                for (const name of Object.keys(depMap)) {
                    deps.add(name);
                }
            }
        }

        return deps;
    } catch {
        return undefined;
    }
};

/**
 * Resolves symlinks in `absolutePath` even when its tail does not exist yet:
 * the deepest existing ancestor is realpath'd and the missing segments are
 * re-appended, so a missing-file probe under a symlinked root still lands in
 * the same spelling as the real directory.
 */
const canonicalPath = (absolutePath: string): string => {
    let existing = absolutePath;
    const missing: string[] = [];

    for (;;) {
        try {
            const real = realpathSync.native(existing);

            return missing.length === 0 ? normalize(real) : join(normalize(real), ...missing.toReversed());
        } catch {
            const parent = dirname(existing);

            if (parent === existing) {
                return absolutePath;
            }

            missing.push(basename(existing));
            existing = parent;
        }
    }
};

/**
 * Maps an absolute path to its workspace-relative location, or `undefined` if
 * it lies outside the workspace. Returned paths are in the workspace root's
 * spelling, so fingerprint keys stay stable across machines.
 */
type WorkspaceContainment = (absolutePath: string) => string | undefined;

const isInsideRelative = (rel: string): boolean => rel.length > 0 && !rel.startsWith("..") && !isAbsolute(rel);

/**
 * Builds a containment check for `workspaceRoot`. Both the root and each path
 * are compared in canonical (symlink-resolved) form, so a workspace reached
 * through a symlink (macOS `/var` -> `/private/var`, a `/tmp` alias) still
 * matches the canonical paths a child process reports via `process.cwd()`.
 * A symlink that resolves outside the root is outside, even when its own
 * spelling is inside. The root's realpath is resolved once, here.
 *
 * A bare `startsWith(workspaceRoot)` is wrong: a root of `/repo` also
 * prefix-matches sibling trees like `/repo-cache`, so comparison goes through
 * `relative()`. The root itself is not "inside".
 */
const createWorkspaceContainment = (workspaceRoot: string): WorkspaceContainment => {
    const root = normalize(resolve(workspaceRoot));
    const canonicalRoot = canonicalPath(root);

    return (absolutePath: string): string | undefined => {
        const canonicalRel = relative(canonicalRoot, canonicalPath(absolutePath));

        if (!isInsideRelative(canonicalRel)) {
            return undefined;
        }

        // Keep the caller's spelling when it already sits under the root (the
        // common case, and every pnpm-linked node_modules read), so only
        // canonical-only spellings get rewritten.
        return isInsideRelative(relative(root, absolutePath)) ? absolutePath : join(root, canonicalRel);
    };
};

/**
 * Generates a unique ID for temporary files/directories using
 * `crypto.randomUUID()`. Used for staging-path names that briefly
 * coexist on disk during atomic writes — collisions would clobber a
 * concurrent writer's staging directory, so the extra entropy over
 * `Date.now() + Math.random()` is worth the cycles. UUID v4 from
 * Node's crypto module is itself uniformly random, making this
 * cheaper than the previous string concat.
 */
const uniqueId = (): string => randomUUID();

export { collectFiles, createFailureResult, createWorkspaceContainment, hashFile, hashFiles, hashStrings, readPackageDeps, resolveTaskCwd, sortObjectKeys, uniqueId };
export type { WorkspaceContainment };
