import { strip } from "@visulima/colorize";

/** Project fields the hint needs: where the project lives, relative to the workspace root. */
interface HintProject {
    root?: string;
}

/** A failure that says a file is missing (ENOENT, module or package not found, unresolved entry). */
const MISSING_PATH = /ENOENT|no such file|Cannot find (?:module|package)|Failed to resolve|does not exist/i;

/** Path-like tokens that contain a `dist/` segment. */
const DIST_PATH = /[^\s'"`(),:]*\/dist\/[^\s'"`(),:]*/g;

const toWorkspaceRelative = (path: string, workspaceRoot: string): string => {
    const normalized = path.replaceAll("\\", "/");
    const root = workspaceRoot.replaceAll("\\", "/").replace(/\/$/, "");

    return normalized.startsWith(`${root}/`) ? normalized.slice(root.length + 1) : normalized;
};

/**
 * For a failed task whose output reports a missing file inside another project's `dist/`, returns one hint line
 * per producing project naming the task that builds it. Empty when the output has no missing-path failure or the
 * path is not in another project's `dist/`. The producer is named `project:build`, the convention for `dist/`.
 */
export const distProducerHints = (
    terminalOutput: string | undefined,
    { ownProject, projects, workspaceRoot }: { ownProject: string; projects: Record<string, HintProject>; workspaceRoot: string },
): string[] => {
    if (terminalOutput === undefined || terminalOutput.length === 0) {
        return [];
    }

    const text = strip(terminalOutput);

    if (!MISSING_PATH.test(text)) {
        return [];
    }

    const hints: string[] = [];
    const seen = new Set<string>();

    for (const match of text.matchAll(DIST_PATH)) {
        const path = toWorkspaceRelative(match[0], workspaceRoot);
        let owner: string | undefined;
        let ownerRootLength = -1;

        for (const [name, project] of Object.entries(projects)) {
            const root = (project.root ?? "").replaceAll("\\", "/").replace(/\/$/, "");

            if (root.length === 0 || !path.startsWith(`${root}/dist/`) || name === ownProject) {
                continue;
            }

            if (root.length > ownerRootLength) {
                owner = name;
                ownerRootLength = root.length;
            }
        }

        if (owner !== undefined && !seen.has(owner)) {
            seen.add(owner);
            hints.push(`${path} is in the dist/ of "${owner}"; build it first: vis run ${owner}:build`);
        }
    }

    return hints;
};
