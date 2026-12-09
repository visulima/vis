// The TypeScript implementations of the lockfile parsers, the import-specifier extraction and the affected-project
// mapping and expansion as they were before they moved to the native addon, kept as the oracles
// `scanners-parity.test.ts` compares the native code against. Not used at runtime.
/* eslint-disable */
import type { AffectedScope, ProjectConfiguration, ProjectGraph } from "../../../src/types";

/**
 * Parses pnpm-lock.yaml to extract resolved versions.
 * Uses a lightweight regex-based parser to avoid a YAML dependency.
 */
const parsePnpmLockfile = (content: string): Map<string, string> => {
    const versions = new Map<string, string>();

    // pnpm lockfile v6+ uses a "packages:" section with entries like:
    //   /@scope/name@1.2.3:
    //     resolution: {integrity: sha512-...}
    // or in v9+:
    //   '@scope/name@1.2.3':
    //     resolution: {integrity: sha512-...}
    //
    // We also check for the "importers:" / "dependencies:" section pattern:
    //   dependencies:
    //     pkg-name:
    //       specifier: ^1.0.0
    //       version: 1.2.3

    // Strategy 1: Parse the importers/dependencies section for version entries
    // eslint-disable-next-line sonarjs/slow-regex
    const depVersionRegex = /^\s{4,}(\S+):\n\s+specifier:.*\n\s+version:\s*'?([^'\n(]+)/gm;
    let match: RegExpExecArray | undefined;

    // eslint-disable-next-line no-cond-assign
    while ((match = depVersionRegex.exec(content) ?? undefined) !== undefined) {
        const name = (match[1] as string).replaceAll(/^['"]|['"]$/g, "");
        let version = (match[2] as string).trim();

        // pnpm may append resolution info in parentheses
        const parenIndex = version.indexOf("(");

        if (parenIndex > 0) {
            version = version.slice(0, parenIndex).trim();
        }

        if (!versions.has(name)) {
            versions.set(name, version);
        }
    }

    // Strategy 2: Parse the packages section for /@scope/name@version entries
    if (versions.size === 0) {
        // eslint-disable-next-line sonarjs/slow-regex
        const packagesRegex = /^\s{2}[/'"]?(?:@([^/@']+)\/)?([^@']+)@(\d[^:'"\s]*)/gm;

        // eslint-disable-next-line no-cond-assign
        while ((match = packagesRegex.exec(content) ?? undefined) !== undefined) {
            const scope = match[1];
            const name = scope ? `@${scope}/${match[2]}` : (match[2] as string);
            const version = match[3] as string;

            if (!versions.has(name)) {
                versions.set(name, version);
            }
        }
    }

    return versions;
};

/**
 * Parses yarn.lock to extract resolved versions.
 * Works with both Yarn Classic (v1) and Berry (v2+) formats.
 */
const parseYarnLockfile = (content: string): Map<string, string> => {
    const versions = new Map<string, string>();

    // Yarn v1 format:
    //   "package-name@^1.0.0":
    //     version "1.2.3"
    //
    // Yarn Berry format:
    //   "package-name@npm:^1.0.0":
    //     version: 1.2.3

    /* eslint-disable sonarjs/slow-regex, sonarjs/regex-complexity, regexp/no-super-linear-backtracking */
    const entryRegex
        = /^["']?(?:@([^/@"']+)\/)?([^@"']+)@[^"'\n]+["']?:?[\t\v\f\r \u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000\uFEFF]*\n\s+version:?\s+"?([^"\n]+)"?/gm;
    /* eslint-enable sonarjs/slow-regex, sonarjs/regex-complexity, regexp/no-super-linear-backtracking */
    let match: RegExpExecArray | undefined;

    // eslint-disable-next-line no-cond-assign
    while ((match = entryRegex.exec(content) ?? undefined) !== undefined) {
        const scope = match[1];
        const name = scope ? `@${scope}/${match[2]}` : (match[2] as string);
        const version = (match[3] as string).trim();

        // Keep first occurrence (highest-priority resolution)
        if (!versions.has(name)) {
            versions.set(name, version);
        }
    }

    return versions;
};


/**
 * Strips line and block comments from source so commented-out imports
 * don't get flagged. Intentionally simple — it leaves string contents
 * untouched, which is fine because we only ever match import/require
 * shapes afterwards.
 */
const stripComments = (source: string): string => source.replaceAll(/\/\*[\s\S]*?\*\//g, " ").replaceAll(/(^|[^:])\/\/[^\n]*/g, "$1");

// import ... from "x" / export ... from "x". Capture group 1 is the clause
// between the keyword and `from` (used to detect a leading `type` modifier);
// the character class excludes `;`, quotes, and braces' separators so the
// quantifiers cannot exchange characters (no super-linear backtracking).
const FROM_RE = /\b(?:import|export)(\s[^;"'`]*?)from\s+["']([^"']+)["']/g;
// side-effect import: import "x"
const BARE_IMPORT_RE = /\bimport\s+["']([^"']+)["']/g;
// dynamic import("x")
const DYNAMIC_IMPORT_RE = /\bimport\s*\(\s*["']([^"']+)["']\s*\)/g;
// require("x")
const REQUIRE_RE = /\brequire\s*\(\s*["']([^"']+)["']\s*\)/g;
// Leading `type` modifier in an import/export clause.
const TYPE_CLAUSE_RE = /^\s*type\b/;

/**
 * Extracts import/require specifiers from a single source file's text.
 * Conservative by design: it only matches the canonical static/dynamic
 * import and require shapes and skips `import type` (not a runtime dep).
 */
const extractSpecifiers = (source: string): ExtractedSpecifier[] => {
    const cleaned = stripComments(source);
    const found: ExtractedSpecifier[] = [];

    for (const match of cleaned.matchAll(FROM_RE)) {
        const clause = match[1] ?? "";

        found.push({ specifier: match[2] as string, typeOnly: TYPE_CLAUSE_RE.test(clause) });
    }

    for (const regex of [BARE_IMPORT_RE, DYNAMIC_IMPORT_RE, REQUIRE_RE]) {
        for (const match of cleaned.matchAll(regex)) {
            found.push({ specifier: match[1] as string, typeOnly: false });
        }
    }

    return found;
};


const isWorkspaceRoot = (root: string): boolean => root === "" || root === ".";

/**
 * Determines which project owns a given file path (relative to workspace root).
 * Returns undefined if the file is outside all projects (global file).
 *
 * A workspace-root project (`root: "."`) never owns a file here. A file outside
 * every other project — a root `tsconfig.json`, the lockfile — is shared by the
 * whole workspace, so it stays a global change instead of affecting only the
 * root project.
 */
const findProjectForFile = (filePath: string, projects: Record<string, ProjectConfiguration>): string | undefined => {
    let bestMatch: string | undefined;
    let bestLength = 0;

    for (const [name, config] of Object.entries(projects)) {
        const { root } = config;

        if (isWorkspaceRoot(root)) {
            continue;
        }

        // Check if file is within this project's root
        if (
            (filePath.startsWith(`${root}/`) || filePath === root) // Prefer the most specific (longest) match
            && root.length > bestLength
        ) {
            bestMatch = name;
            bestLength = root.length;
        }
    }

    return bestMatch;
};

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
 * Expands the affected set in a given direction using BFS with depth control.
 * Only seed projects (the initially changed ones) are expanded at depth 0.
 * For "direct" scope, only immediate neighbors are included.
 * For "deep" scope, all transitive neighbors are included.
 */
const expandInDirection = (affected: Set<string>, seeds: Set<string>, adjacency: Map<string, Set<string>>, scope: "deep" | "direct"): Set<string> => {
    const added = new Set<string>();
    const visited = new Set(seeds);
    const queue = [...seeds];

    while (queue.length > 0) {
        const project = queue.shift() as string;
        const neighbors = adjacency.get(project);

        if (!neighbors) {
            continue;
        }

        for (const neighbor of neighbors) {
            if (!visited.has(neighbor)) {
                visited.add(neighbor);
                affected.add(neighbor);
                added.add(neighbor);

                if (scope === "deep") {
                    queue.push(neighbor);
                }
                // "direct" → only seeds expand, so neighbors are not enqueued
            }
        }
    }

    return added;
};

/**
 * Expands a set of changed projects based on upstream/downstream scope settings.
 * Returns a new set containing all affected projects.
 */
const expandAffected = (
    changedProjects: Set<string>,
    projectGraph: ProjectGraph,
    options: { downstream: AffectedScope; upstream: AffectedScope },
): { affected: Set<string>; downstream: Set<string>; upstream: Set<string> } => {
    const affected = new Set(changedProjects);
    let downstream = new Set<string>();
    let upstream = new Set<string>();

    // Downstream: projects that depend on changed projects (dependents)
    if (options.downstream !== "none") {
        const reverseDeps = buildReverseDependencyMap(projectGraph);

        downstream = expandInDirection(affected, changedProjects, reverseDeps, options.downstream);
    }

    // Upstream: projects that changed projects depend on (dependencies)
    if (options.upstream !== "none") {
        const forwardDeps = buildForwardDependencyMap(projectGraph);

        upstream = expandInDirection(affected, changedProjects, forwardDeps, options.upstream);
    }

    return { affected, downstream, upstream };
};


export {
    expandAffected as legacyExpandAffected,
    extractSpecifiers as legacyExtractSpecifiers,
    findProjectForFile as legacyFindProjectForFile,
    parsePnpmLockfile as legacyParsePnpmLockfile,
    parseYarnLockfile as legacyParseYarnLockfile,
};
