import type { LockFileEntry } from "@visulima/package";
import { describe, expect, it } from "vitest";

import type { LockfileGraph } from "../../src/security/dependency-paths";
import { buildDependencyPaths } from "../../src/security/dependency-paths";

const entry = (name: string, version: string, dependencies?: Record<string, string[]>): LockFileEntry => {
    return { dependencies, name, version };
};

const graph = (entries: LockFileEntry[], roots: { name: string; version: string }[]): LockfileGraph => {
    return { entries, roots };
};

describe(buildDependencyPaths, () => {
    it("should return the direct edge for a root dependency", () => {
        expect.assertions(1);

        const g = graph([entry("lodash", "4.17.20"), entry("app", "1.0.0", { lodash: ["^4.17.0"] })], [{ name: "app", version: "1.0.0" }]);

        const paths = buildDependencyPaths(g, { name: "lodash", version: "4.17.20" });

        expect(paths).toStrictEqual([
            [
                { name: "app", version: "1.0.0" },
                { name: "lodash", version: "4.17.20" },
            ],
        ]);
    });

    it("should walk a multi-level transitive chain", () => {
        expect.assertions(2);

        const g = graph(
            [
                entry("app", "1.0.0", { express: ["4.18.0"] }),
                entry("express", "4.18.0", { qs: ["6.10.0"] }),
                entry("qs", "6.10.0", { "side-channel": ["1.0.4"] }),
                entry("side-channel", "1.0.4"),
            ],
            [{ name: "app", version: "1.0.0" }],
        );

        const paths = buildDependencyPaths(g, { name: "side-channel", version: "1.0.4" });

        expect(paths).toHaveLength(1);
        expect(paths[0]?.map((n) => `${n.name}@${n.version}`)).toStrictEqual(["app@1.0.0", "express@4.18.0", "qs@6.10.0", "side-channel@1.0.4"]);
    });

    it("should return multiple paths when the target is reachable through several roots", () => {
        expect.assertions(2);

        const g = graph(
            [entry("app-a", "1.0.0", { lodash: ["4.17.20"] }), entry("app-b", "1.0.0", { lodash: ["4.17.20"] }), entry("lodash", "4.17.20")],
            [
                { name: "app-a", version: "1.0.0" },
                { name: "app-b", version: "1.0.0" },
            ],
        );

        const paths = buildDependencyPaths(g, { name: "lodash", version: "4.17.20" });

        expect(paths).toHaveLength(2);
        expect(paths.map((p) => p[0]?.name).sort()).toStrictEqual(["app-a", "app-b"]);
    });

    it("should resolve a semver-range specifier to an installed version", () => {
        expect.assertions(2);

        const g = graph([entry("app", "1.0.0", { axios: ["^0.21.0"] }), entry("axios", "0.21.4")], [{ name: "app", version: "1.0.0" }]);

        const paths = buildDependencyPaths(g, { name: "axios", version: "0.21.4" });

        expect(paths).toHaveLength(1);
        expect(paths[0]?.[1]).toStrictEqual({ name: "axios", version: "0.21.4" });
    });

    it("should handle pnpm-style multi-edge dep maps", () => {
        expect.assertions(2);

        // Same dep name resolved to two versions under different peer contexts.
        const g = graph(
            [entry("app", "1.0.0", { react: ["18.2.0", "17.0.2"] }), entry("react", "17.0.2"), entry("react", "18.2.0")],
            [{ name: "app", version: "1.0.0" }],
        );

        const paths17 = buildDependencyPaths(g, { name: "react", version: "17.0.2" });
        const paths18 = buildDependencyPaths(g, { name: "react", version: "18.2.0" });

        expect(paths17).toHaveLength(1);
        expect(paths18).toHaveLength(1);
    });

    it("should skip a cycle without infinite looping", () => {
        expect.assertions(1);

        // a → b → a → b … must terminate; only the a→b path is yielded.
        const g = graph([entry("a", "1.0.0", { b: ["1.0.0"] }), entry("b", "1.0.0", { a: ["1.0.0"] })], [{ name: "a", version: "1.0.0" }]);

        const paths = buildDependencyPaths(g, { name: "b", version: "1.0.0" });

        expect(paths.map((p) => p.map((n) => n.name).join("→"))).toStrictEqual(["a→b"]);
    });

    it("should cap results at maxPathsPerTarget", () => {
        expect.assertions(1);

        const g = graph(
            [
                entry("r1", "1.0.0", { leaf: ["1.0.0"] }),
                entry("r2", "1.0.0", { leaf: ["1.0.0"] }),
                entry("r3", "1.0.0", { leaf: ["1.0.0"] }),
                entry("leaf", "1.0.0"),
            ],
            [
                { name: "r1", version: "1.0.0" },
                { name: "r2", version: "1.0.0" },
                { name: "r3", version: "1.0.0" },
            ],
        );

        const paths = buildDependencyPaths(g, { name: "leaf", version: "1.0.0" }, { maxPathsPerTarget: 2 });

        expect(paths).toHaveLength(2);
    });

    it("should order paths by length (shortest first)", () => {
        expect.assertions(2);

        const g = graph(
            [
                entry("app", "1.0.0", { direct: ["1.0.0"], indirect: ["1.0.0"] }),
                entry("direct", "1.0.0", { target: ["1.0.0"] }),
                entry("indirect", "1.0.0", { mid: ["1.0.0"] }),
                entry("mid", "1.0.0", { target: ["1.0.0"] }),
                entry("target", "1.0.0"),
            ],
            [{ name: "app", version: "1.0.0" }],
        );

        const paths = buildDependencyPaths(g, { name: "target", version: "1.0.0" });

        // Direct path (length 3: app→direct→target) before indirect (length 4).
        expect(paths[0]?.length).toBe(3);
        expect(paths[1]?.length).toBe(4);
    });

    it("should return an empty array when the target is unreachable", () => {
        expect.assertions(1);

        const g = graph([entry("app", "1.0.0"), entry("orphan", "1.0.0")], [{ name: "app", version: "1.0.0" }]);

        const paths = buildDependencyPaths(g, { name: "orphan", version: "1.0.0" });

        expect(paths).toStrictEqual([]);
    });

    it("should union edges across peer-context variants sharing one name@version key", () => {
        expect.assertions(3);

        // pnpm v9+ emits one LockFileEntry per peer-context variant. Two
        // entries with identical `name@version` but different `dependencies`
        // maps must both contribute to the adjacency — the second must NOT
        // overwrite the first.
        const g = graph(
            [
                entry("app", "1.0.0", { shared: ["1.0.0"] }),
                // Two variants of shared@1.0.0 with disjoint dep maps:
                entry("shared", "1.0.0", { "leaf-a": ["1.0.0"] }),
                entry("shared", "1.0.0", { "leaf-b": ["1.0.0"] }),
                entry("leaf-a", "1.0.0"),
                entry("leaf-b", "1.0.0"),
            ],
            [{ name: "app", version: "1.0.0" }],
        );

        const pathsToA = buildDependencyPaths(g, { name: "leaf-a", version: "1.0.0" });
        const pathsToB = buildDependencyPaths(g, { name: "leaf-b", version: "1.0.0" });

        expect(pathsToA).toHaveLength(1);
        expect(pathsToB).toHaveLength(1);
        // Both leaves must be reachable through `shared@1.0.0`.
        expect([pathsToA[0]?.map((n) => n.name).join("→"), pathsToB[0]?.map((n) => n.name).join("→")]).toStrictEqual([
            "app→shared→leaf-a",
            "app→shared→leaf-b",
        ]);
    });

    it("should yield the shortest path first even when a long root is enumerated before a short one", () => {
        expect.assertions(2);

        // Catch the regression where DFS exhausted maxPaths via the first
        // root before reaching a shorter path under the second.
        const g = graph(
            [
                // Long root: depth-4 path to target via a chain.
                entry("long-root", "1.0.0", { mid1: ["1.0.0"] }),
                entry("mid1", "1.0.0", { mid2: ["1.0.0"] }),
                entry("mid2", "1.0.0", { mid3: ["1.0.0"] }),
                entry("mid3", "1.0.0", { target: ["1.0.0"] }),
                // Short root: length-2 direct edge.
                entry("short-root", "1.0.0", { target: ["1.0.0"] }),
                entry("target", "1.0.0"),
            ],
            [
                { name: "long-root", version: "1.0.0" },
                { name: "short-root", version: "1.0.0" },
            ],
        );

        const paths = buildDependencyPaths(g, { name: "target", version: "1.0.0" }, { maxPathsPerTarget: 1 });

        expect(paths).toHaveLength(1);
        // Shortest path is `short-root → target` (length 2); must be picked
        // even though long-root is enumerated first.
        expect(paths[0]?.length).toBe(2);
    });

    it("should ignore an unknown root with no installed candidate", () => {
        expect.assertions(1);

        const g = graph([entry("lodash", "4.17.20")], [{ name: "ghost", version: "1.0.0" }]);

        const paths = buildDependencyPaths(g, { name: "lodash", version: "4.17.20" });

        expect(paths).toStrictEqual([]);
    });

    describe("search order and memory", () => {
        type Node = { name: string; version: string };

        const key = (node: Node): string => `${node.name}@${node.version}`;

        /** The breadth-first search this module used before: a queue of partial paths, each with its own visited set. */
        const referencePaths = (g: LockfileGraph, target: Node, maxPaths: number, maxDepth: number): Node[][] => {
            const children = new Map<string, Node[]>();

            for (const item of g.entries) {
                const list = children.get(`${item.name}@${item.version}`) ?? [];

                for (const [depName, specifiers] of Object.entries(item.dependencies ?? {})) {
                    for (const specifier of specifiers) {
                        const match = g.entries.find((candidate) => candidate.name === depName && candidate.version === specifier);

                        if (match && !list.some((node) => key(node) === key(match))) {
                            list.push({ name: match.name, version: match.version });
                        }
                    }
                }

                children.set(`${item.name}@${item.version}`, list);
            }

            const found: Node[][] = [];
            const queue: { path: Node[]; visited: Set<string> }[] = [];
            const seen = new Set<string>();

            for (const root of g.roots) {
                if (seen.has(key(root)) || !g.entries.some((item) => item.name === root.name && item.version === root.version)) {
                    continue;
                }

                seen.add(key(root));

                if (key(root) === key(target)) {
                    found.push([root]);
                } else {
                    queue.push({ path: [root], visited: new Set([key(root)]) });
                }
            }

            for (let head = 0; head < queue.length && found.length < maxPaths; head += 1) {
                const frame = queue[head]!;

                if (frame.path.length >= maxDepth) {
                    continue;
                }

                for (const child of children.get(key(frame.path.at(-1)!)) ?? []) {
                    if (frame.visited.has(key(child))) {
                        continue;
                    }

                    if (key(child) === key(target)) {
                        found.push([...frame.path, child]);
                    } else {
                        queue.push({ path: [...frame.path, child], visited: new Set([...frame.visited, key(child)]) });
                    }
                }
            }

            return found.slice(0, maxPaths);
        };

        it("should give the paths of the breadth-first search, in its order, on random graphs", () => {
            expect.assertions(1);

            let seed = 20_261_129;
            const random = (): number => {
                seed = (seed * 1_103_515_245 + 12_345) % 2_147_483_648;

                return seed / 2_147_483_648;
            };

            const mismatches: string[] = [];

            for (let index = 0; index < 400; index += 1) {
                const size = 3 + Math.floor(random() * 9);
                const entries: LockFileEntry[] = [];

                for (let node = 0; node < size; node += 1) {
                    const dependencies: Record<string, string[]> = {};

                    for (let other = 0; other < size; other += 1) {
                        if (other !== node && random() < 0.3) {
                            dependencies[`p${other}`] = ["1.0.0"];
                        }
                    }

                    entries.push(entry(`p${node}`, "1.0.0", dependencies));
                }

                const roots = [0, 1, 2].filter(() => random() < 0.7).map((node) => { return { name: `p${node}`, version: "1.0.0" }; });
                const g = graph(entries, roots);
                const targetNode = { name: `p${Math.floor(random() * size)}`, version: "1.0.0" };
                const maxPaths = 1 + Math.floor(random() * 6);
                const maxDepth = 2 + Math.floor(random() * 7);
                const actual = buildDependencyPaths(g, targetNode, { maxDepth, maxPathsPerTarget: maxPaths });
                const expected = referencePaths(g, targetNode, maxPaths, maxDepth);

                if (JSON.stringify(actual) !== JSON.stringify(expected)) {
                    mismatches.push(`graph ${index}: ${JSON.stringify(actual)} != ${JSON.stringify(expected)}`);
                }
            }

            expect(mismatches).toStrictEqual([]);
        });

        it("should find paths through a densely linked graph without queueing every partial path", () => {
            expect.assertions(3);

            // 14 layers of 4 entries, each linked to all 4 of the next layer: 4^13 paths to the target.
            const layers = 14;
            const width = 4;
            const entries: LockFileEntry[] = [];

            for (let layer = 0; layer < layers; layer += 1) {
                for (let column = 0; column < width; column += 1) {
                    const dependencies: Record<string, string[]> = {};

                    if (layer + 1 < layers) {
                        for (let next = 0; next < width; next += 1) {
                            dependencies[`l${layer + 1}c${next}`] = ["1.0.0"];
                        }
                    }

                    entries.push(entry(`l${layer}c${column}`, "1.0.0", dependencies));
                }
            }

            const g = graph(entries, [{ name: "l0c0", version: "1.0.0" }]);
            const paths = buildDependencyPaths(g, { name: `l${layers - 1}c3`, version: "1.0.0" });

            expect(paths).toHaveLength(5);
            expect(paths.every((path) => path.length === layers)).toBe(true);
            expect(paths[0]?.map((node) => node.name).join(">")).toBe(Array.from({ length: layers }, (_, layer) => `l${layer}c${layer === layers - 1 ? 3 : 0}`).join(">"));
        });

        it("should return nothing for a target no root reaches, in a dense graph", () => {
            expect.assertions(1);

            const entries: LockFileEntry[] = [];

            for (let node = 0; node < 40; node += 1) {
                const dependencies: Record<string, string[]> = {};

                for (let other = 0; other < 40; other += 1) {
                    if (other !== node) {
                        dependencies[`p${other}`] = ["1.0.0"];
                    }
                }

                entries.push(entry(`p${node}`, "1.0.0", dependencies));
            }

            entries.push(entry("island", "1.0.0"));

            expect(buildDependencyPaths(graph(entries, [{ name: "p0", version: "1.0.0" }]), { name: "island", version: "1.0.0" })).toStrictEqual([]);
        });

        it("should not walk the dead ends of a clique that only the path rule blocks", () => {
            expect.assertions(2);

            // root -> b -> target, where b also links a 30-entry clique whose entries link b and each other:
            // every clique entry is two steps from the target until the path already holds b.
            const size = 30;
            const entries: LockFileEntry[] = [entry("root", "1.0.0", { b: ["1.0.0"] })];
            const bDependencies: Record<string, string[]> = { target: ["1.0.0"] };

            for (let node = 0; node < size; node += 1) {
                bDependencies[`c${node}`] = ["1.0.0"];
            }

            entries.push(entry("b", "1.0.0", bDependencies));

            for (let node = 0; node < size; node += 1) {
                const dependencies: Record<string, string[]> = { b: ["1.0.0"] };

                for (let other = 0; other < size; other += 1) {
                    if (other !== node) {
                        dependencies[`c${other}`] = ["1.0.0"];
                    }
                }

                entries.push(entry(`c${node}`, "1.0.0", dependencies));
            }

            entries.push(entry("target", "1.0.0"));

            const paths = buildDependencyPaths(graph(entries, [{ name: "root", version: "1.0.0" }]), { name: "target", version: "1.0.0" });

            expect(paths).toHaveLength(1);
            expect(paths[0]?.map((node) => node.name)).toStrictEqual(["root", "b", "target"]);
        });
    });
});
