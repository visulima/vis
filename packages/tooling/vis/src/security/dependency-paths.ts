/**
 * Root → vulnerable-package path construction.
 *
 * `@visulima/package`'s lockfile parsers already preserve `Record&lt;string, string[]>`
 * multi-edge dep maps (a single dep can resolve to multiple versions under
 * different peer contexts in pnpm v9+). This module consumes those entries
 * and emits the actual paths a maintainer would walk from a declared root
 * (a workspace `package.json`) down to the vulnerable resolution.
 *
 * Used by the HTML audit report (#232) and any future surface that wants
 * "why is this installed?" context per finding.
 *
 * Algorithm — iterative DFS from each root, recording paths that reach
 * the target `(name, version)`. The traversal:
 *   - resolves a `dependencies[name]` specifier to a concrete entry version
 *     via exact match → semver.satisfies → single-candidate fallback;
 *   - skips nodes already on the current path stack (cycle guard);
 *   - stops collecting once `maxPathsPerTarget` paths have been recorded;
 *   - bounds recursion via `maxDepth` (defensive against pathological
 *     lockfiles, not a realistic ceiling).
 */

import type { LockFileEntry } from "@visulima/package";
import { satisfies } from "semver";

export interface DependencyPathNode {
    name: string;
    version: string;
}

export type DependencyPath = ReadonlyArray<DependencyPathNode>;

export interface LockfileGraph {
    /**
     * Parsed lockfile entries. Each entry carries `dependencies`,
     * `peerDependencies`, and `optionalDependencies` as `Record&lt;name, specifiers[]>`.
     */
    entries: ReadonlyArray<LockFileEntry>;

    /**
     * The declared root packages — workspace `package.json` deps. Edges
     * from these into the graph kick off the DFS.
     */
    roots: ReadonlyArray<DependencyPathNode>;
}

export interface BuildDependencyPathsOptions {
    /** Hard ceiling on traversal depth. Defaults to 64. */
    maxDepth?: number;
    /** Number of paths to return per target. Defaults to 5 (shortest first). */
    maxPathsPerTarget?: number;
}

const DEFAULT_MAX_PATHS = 5;
const DEFAULT_MAX_DEPTH = 64;

/**
 * Resolve a `dependencies[name]` specifier list to concrete entry versions
 * present in the lockfile. Preference order:
 *   1. exact version match (specifier IS an installed version)
 *   2. semver-range match (specifier satisfies an installed version)
 *   3. single-candidate fallback (only one version present — must be it)
 *
 * Returns every matching version so callers can enumerate multi-edge cases
 * (pnpm v9+ peer-context variants), not just the first.
 */
const resolveSpecifierVersions = (specifiers: ReadonlyArray<string>, candidateVersions: ReadonlyArray<string>): string[] => {
    if (candidateVersions.length === 0) {
        return [];
    }

    const resolved = new Set<string>();

    for (const specifier of specifiers) {
        if (candidateVersions.includes(specifier)) {
            resolved.add(specifier);
            continue;
        }

        let matched = false;

        for (const candidate of candidateVersions) {
            try {
                if (satisfies(candidate, specifier)) {
                    resolved.add(candidate);
                    matched = true;
                }
            } catch {
                // Non-semver specifier (a tarball URL, a git ref, …) — fall
                // through to the single-candidate fallback below.
            }
        }

        if (!matched && candidateVersions.length === 1) {
            resolved.add(candidateVersions[0]!);
        }
    }

    return [...resolved];
};

interface ResolvedEdges {
    /** Concrete child nodes (name + version) declared by this entry. */
    children: DependencyPathNode[];
}

interface ResolvedGraph {
    adjacency: Map<string, ResolvedEdges>;
    versionsByName: Map<string, string[]>;
}

/**
 * Pre-resolves the forward adjacency `entry → child nodes` once so the BFS
 * pass below doesn't re-run semver matching at every node visit.
 *
 * pnpm v9+ lockfiles emit one `LockFileEntry` per peer-context variant of a
 * package (e.g. `react-dom@18.2.0` resolved against `react@17.0.2` and again
 * against `react@18.2.0`). Each variant carries its OWN `dependencies` map,
 * so we UNION edges across every entry sharing the same `name@version` key —
 * the same approach `computeProdReachable` uses in `dependency-scan.ts`.
 * `versionsByName` is computed once and returned alongside the adjacency so
 * the caller (`buildDependencyPaths`) does not rebuild it.
 */
const buildAdjacency = (graph: LockfileGraph): ResolvedGraph => {
    const versionsByName = new Map<string, string[]>();

    for (const entry of graph.entries) {
        let bucket = versionsByName.get(entry.name);

        if (!bucket) {
            bucket = [];
            versionsByName.set(entry.name, bucket);
        }

        if (!bucket.includes(entry.version)) {
            bucket.push(entry.version);
        }
    }

    // `childrenByKey[key][childKey] = node` accumulates the union of edges
    // across every peer-context variant of `name@version`.
    const childrenByKey = new Map<string, Map<string, DependencyPathNode>>();

    for (const entry of graph.entries) {
        const key = `${entry.name}@${entry.version}`;
        let merged = childrenByKey.get(key);

        if (!merged) {
            merged = new Map<string, DependencyPathNode>();
            childrenByKey.set(key, merged);
        }

        for (const depMap of [entry.dependencies, entry.peerDependencies, entry.optionalDependencies]) {
            if (!depMap) {
                continue;
            }

            for (const [depName, specifiers] of Object.entries(depMap)) {
                const candidates = versionsByName.get(depName) ?? [];
                const versions = resolveSpecifierVersions(specifiers, candidates);

                for (const version of versions) {
                    const childKey = `${depName}@${version}`;

                    if (!merged.has(childKey)) {
                        merged.set(childKey, { name: depName, version });
                    }
                }
            }
        }
    }

    const adjacency = new Map<string, ResolvedEdges>();

    for (const [key, merged] of childrenByKey) {
        adjacency.set(key, { children: [...merged.values()] });
    }

    return { adjacency, versionsByName };
};

/**
 * Resolve a root edge (workspace declaration) to a concrete entry. Workspace
 * specifiers may be ranges (`^1.0.0`) — pick the lowest installed version
 * that satisfies, or fall back to a single candidate when there's only one.
 */
const resolveRootNode = (root: DependencyPathNode, versionsByName: Map<string, string[]>): DependencyPathNode | undefined => {
    const candidates = versionsByName.get(root.name);

    if (!candidates || candidates.length === 0) {
        return undefined;
    }

    if (candidates.includes(root.version)) {
        return { name: root.name, version: root.version };
    }

    for (const candidate of candidates) {
        try {
            if (satisfies(candidate, root.version)) {
                return { name: root.name, version: candidate };
            }
        } catch {
            // Non-semver — keep trying others, fall back to single-candidate below.
        }
    }

    if (candidates.length === 1) {
        return { name: root.name, version: candidates[0]! };
    }

    return undefined;
};

/** `child key → keys of the entries that list it`, the adjacency read backwards. */
const buildParents = (adjacency: Map<string, ResolvedEdges>): Map<string, string[]> => {
    const parents = new Map<string, string[]>();

    for (const [key, edges] of adjacency) {
        for (const child of edges.children) {
            const childKey = `${child.name}@${child.version}`;
            const bucket = parents.get(childKey);

            if (bucket) {
                bucket.push(key);
            } else {
                parents.set(childKey, [key]);
            }
        }
    }

    return parents;
};

/**
 * The fewest edges from every node to `targetKey` that do not touch `blocked`,
 * found by walking the adjacency backwards from the target and not going further
 * than `limit` edges. A node missing from the result has no such route.
 */
const distancesToTarget = (parents: Map<string, string[]>, targetKey: string, blocked: ReadonlySet<string>, limit: number): Map<string, number> => {
    const distances = new Map<string, number>([[targetKey, 0]]);
    const queue = [targetKey];

    for (let head = 0; head < queue.length; head += 1) {
        const key = queue[head]!;
        const next = distances.get(key)! + 1;

        if (next > limit) {
            continue;
        }

        for (const parent of parents.get(key) ?? []) {
            if (!distances.has(parent) && !blocked.has(parent)) {
                distances.set(parent, next);
                queue.push(parent);
            }
        }
    }

    return distances;
};

/**
 * Enumerate up to `maxPathsPerTarget` paths from `graph.roots` to `target`.
 *
 * Paths come out in non-decreasing length order, so the first `maxPaths`
 * records are the shortest available; paths of one length come out in the order
 * of the roots and of each entry's children. Cycles are skipped: a node already
 * on the current path will not be re-entered, and a path ends at the target.
 * `maxDepth` caps the longest path length.
 *
 * Each length is searched on its own, depth first, and a branch is dropped as
 * soon as the target cannot be reached from it in the steps that remain without
 * touching a node of the current path. Memory therefore stays at one path, where
 * a queue of partial paths grows with every path of the graph and ran a worker out
 * of memory on a graph of a few dozen densely linked entries, and no branch is
 * walked that has no way out.
 */
export const buildDependencyPaths = (graph: LockfileGraph, target: DependencyPathNode, options: BuildDependencyPathsOptions = {}): DependencyPath[] => {
    const maxPaths = options.maxPathsPerTarget ?? DEFAULT_MAX_PATHS;
    const maxDepth = options.maxDepth ?? DEFAULT_MAX_DEPTH;

    if (maxPaths <= 0) {
        return [];
    }

    const { adjacency, versionsByName } = buildAdjacency(graph);
    const targetKey = `${target.name}@${target.version}`;
    const found: DependencyPath[] = [];

    const startNodes: DependencyPathNode[] = [];
    const startSeen = new Set<string>();

    for (const root of graph.roots) {
        const resolved = resolveRootNode(root, versionsByName);

        if (!resolved) {
            continue;
        }

        const key = `${resolved.name}@${resolved.version}`;

        if (startSeen.has(key)) {
            continue;
        }

        startSeen.add(key);
        startNodes.push(resolved);
    }

    // A root that IS the target is a length-1 path; every other root is searched.
    const searchRoots: DependencyPathNode[] = [];

    for (const start of startNodes) {
        if (`${start.name}@${start.version}` === targetKey) {
            found.push([start]);

            if (found.length >= maxPaths) {
                return found;
            }

            continue;
        }

        searchRoots.push(start);
    }

    const parents = buildParents(adjacency);
    const reachable = distancesToTarget(parents, targetKey, new Set<string>(), maxDepth);

    for (let length = 2; length <= maxDepth && found.length < maxPaths; length += 1) {
        // Set when some branch could still reach the target with a longer path:
        // only then can a longer length add paths.
        let cutOff = false;
        const path: DependencyPathNode[] = [];
        const onPath = new Set<string>();

        // `path` holds the nodes so far, `node` is the last of them.
        const walk = (node: DependencyPathNode, key: string): void => {
            path.push(node);
            onPath.add(key);

            // How far each node is from the target without touching the path.
            const distances = distancesToTarget(parents, targetKey, onPath, maxDepth - path.length);

            for (const child of adjacency.get(key)?.children ?? []) {
                if (found.length >= maxPaths) {
                    break;
                }

                const childKey = `${child.name}@${child.version}`;

                if (onPath.has(childKey)) {
                    continue;
                }

                const childLength = path.length + 1;

                if (childKey === targetKey) {
                    if (childLength === length) {
                        found.push([...path, child]);
                    }

                    continue;
                }

                const toTarget = distances.get(childKey);

                if (toTarget === undefined) {
                    continue;
                }

                if (childLength + toTarget > length) {
                    // Too far for this length; a longer one may reach it.
                    cutOff = true;

                    continue;
                }

                walk(child, childKey);
            }

            path.pop();
            onPath.delete(key);
        };

        for (const start of searchRoots) {
            const startKey = `${start.name}@${start.version}`;

            if (found.length >= maxPaths) {
                break;
            }

            if (reachable.has(startKey)) {
                walk(start, startKey);
            }
        }

        if (!cutOff) {
            break;
        }
    }

    return found;
};
