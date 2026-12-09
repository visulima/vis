// `collectFiles` as it was in TypeScript before the walk moved to the native addon, kept as the oracle
// `collect-files-parity.test.ts` compares the native walk against. Not used at runtime.
/* eslint-disable */
import { readdir, realpath, stat } from "node:fs/promises";

import { join } from "@visulima/path";

/**
 * Recursively collects all file paths in a directory,
 * skipping directories in the ignored set.
 *
 * Follows symlinks (files and directories) and lists their files under the spelling of the link, the way the
 * native walk does (`native/core/src/file_hasher.rs`). A directory is not entered again while it is one of its own
 * ancestors, which ends a symlink cycle. Only the ancestors of the current branch are tracked, not every directory
 * seen so far: two links to one directory are both listed, whichever of them the concurrent walk reaches first.
 */
const collectFiles = async (directory: string, ignoredDirectories: Set<string>, ancestorRealPaths: ReadonlySet<string> = new Set()): Promise<string[]> => {
    const results: string[] = [];

    try {
        const directoryStat = await stat(directory);

        if (directoryStat.isFile()) {
            return [directory];
        }

        // Resolve real path to detect symlink cycles
        const resolvedPath = await realpath(directory);

        if (ancestorRealPaths.has(resolvedPath)) {
            return [];
        }

        const ancestors = new Set(ancestorRealPaths).add(resolvedPath);

        const entries = await readdir(directory, { withFileTypes: true });

        const promises = entries.map(async (entry) => {
            if (ignoredDirectories.has(entry.name)) {
                return [];
            }

            const fullPath = join(directory, entry.name);

            if (entry.isDirectory()) {
                return collectFiles(fullPath, ignoredDirectories, ancestors);
            }

            if (entry.isFile()) {
                return [fullPath];
            }

            // Follow symlinks with cycle detection
            if (entry.isSymbolicLink()) {
                try {
                    const linkStat = await stat(fullPath);

                    if (linkStat.isFile()) {
                        return [fullPath];
                    }

                    if (linkStat.isDirectory()) {
                        return collectFiles(fullPath, ignoredDirectories, ancestors);
                    }
                } catch {
                    // Broken symlink
                }
            }

            return [];
        });

        const nested = await Promise.all(promises);

        for (const files of nested) {
            results.push(...files);
        }
    } catch {
        // Directory doesn't exist or can't be read
    }

    return results;
};

export { collectFiles as legacyCollectFiles };
