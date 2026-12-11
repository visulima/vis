import { describe, expect, it } from "vitest";

import { createTaskGraph } from "../../src/task-graph";
import {
    findCycle,
    findCycles,
    getDependentTasks,
    getTransitiveDependencies,
    makeAcyclic,
    walkTaskGraph,
} from "../../src/task-graph-utils";
import type { ProjectGraph, TargetConfiguration, TargetDependencyConfig, Task, TaskGraph, WorkspaceConfiguration } from "../../src/types";
import {
    findCycle as legacyFindCycle,
    findCycles as legacyFindCycles,
    getDependentTasks as legacyGetDependentTasks,
    getTransitiveDependencies as legacyGetTransitiveDependencies,
    legacyCreateTaskGraph,
    makeAcyclic as legacyMakeAcyclic,
    walkTaskGraph as legacyWalkTaskGraph,
} from "./fixtures/legacy-task-graph";

/** A small deterministic PRNG (Park–Miller), so a failing seed reproduces. */
const random = (seed: number): (() => number) => {
    let state = (seed * 7919 + 104_729) % 2_147_483_647;

    return () => {
        state = (state * 48_271) % 2_147_483_647;

        return state / 2_147_483_647;
    };
};

const PROJECTS = ["a", "b", "c", "@s/d", "@s/e", "f"];
const TARGETS = ["build", "test", "lint", "check"];
const SELECTORS = ["a", "@s/*", "*", "?", "nope", "constructor", "f"];
const EDGE_TYPES = ["static", "devDependency", "peerDependency"] as const;

interface Fixture {
    options: { projectGraph: ProjectGraph; targetDefaults: Record<string, Partial<TargetConfiguration>>; workspace: WorkspaceConfiguration };
    seeds: Task[];
}

const generate = (seed: number): Fixture => {
    const next = random(seed);
    // Half the fixtures link projects through devDependency edges only, the ones whose cycles are broken.
    const devOnly = next() < 0.5;
    const pick = <T>(items: ReadonlyArray<T>): T => items[Math.floor(next() * items.length)] as T;
    const dependsOn = (): (string | TargetDependencyConfig)[] =>
        Array.from({ length: Math.floor(next() * 3) }, () => {
            const roll = next();
            const target = pick(TARGETS);

            if (roll < 0.3) {
                return target;
            }

            if (roll < 0.55) {
                return `^${target}`;
            }

            const params = next() < 0.5 ? "forward" : undefined;

            if (roll < 0.7) {
                return { dependencies: true, params, target };
            }

            if (roll < 0.9) {
                return { params, projects: next() < 0.5 ? pick(SELECTORS) : [pick(SELECTORS), pick(SELECTORS)], target };
            }

            return { params, projects: next() < 0.5 ? "" : [], target };
        });
    const projects: WorkspaceConfiguration["projects"] = {};
    const dependencies: ProjectGraph["dependencies"] = {};

    for (const name of PROJECTS) {
        const targets: Record<string, TargetConfiguration> = {};

        for (const target of TARGETS) {
            if (next() < 0.6) {
                targets[target] = { cache: next() < 0.5, command: `run ${target}`, ...(next() < 0.6 ? { dependsOn: dependsOn() } : {}), outputs: ["{projectRoot}/dist"] };
            }
        }

        projects[name] = { name, root: next() < 0.2 ? "" : `packages/${name}`, targets };
        dependencies[name] = PROJECTS.filter(() => next() < 0.35).map((target) => { return { source: name, target, type: devOnly ? "devDependency" : pick(EDGE_TYPES) }; });
    }

    if (next() < 0.3) {
        dependencies.a?.push({ source: "a", target: "ghost", type: "static" });
    }

    const targetDefaults: Record<string, Partial<TargetConfiguration>> = {};

    for (const target of TARGETS) {
        if (next() < 0.5) {
            targetDefaults[target] = { dependsOn: dependsOn(), ...(next() < 0.2 ? { command: "default" } : {}) };
        }
    }

    const seedTarget = pick(TARGETS);
    const seeds = PROJECTS.filter(() => next() < 0.5).map((project) => ({ id: `${project}:${seedTarget}`, overrides: { __overrides_unparsed__: [String(seed)] }, projectRoot: `packages/${project}`, target: { project, target: seedTarget } } as Task));

    if (next() < 0.2 && seeds[0]) {
        seeds.push(seeds[0]);
    }

    return { options: { projectGraph: { dependencies, nodes: {} }, targetDefaults, workspace: { projects, version: 2 } as WorkspaceConfiguration }, seeds };
};

const build = (create: typeof createTaskGraph, fixture: Fixture) => {
    const broken: string[][] = [];
    const unmatched: string[] = [];
    const graph = create(fixture.seeds, {
        ...fixture.options,
        onCycleBroken: (cycle) => broken.push(cycle),
        onUnmatchedProjectSelector: (selector) => unmatched.push(selector),
    });

    return { broken, graph, taskOrder: Object.keys(graph.tasks), unmatched };
};

const queries = (graph: TaskGraph) => {
    const walked: string[] = [];

    walkTaskGraph(graph, (id) => walked.push(id));

    return {
        acyclic: makeAcyclic(graph),
        cycle: findCycle(graph),
        cycles: findCycles(graph),
        dependents: Object.keys(graph.tasks).map((id) => getDependentTasks(graph, id)),
        transitive: Object.keys(graph.tasks).map((id) => getTransitiveDependencies(graph, id)),
        walked,
    };
};

const legacyQueries = (graph: TaskGraph) => {
    const walked: string[] = [];

    legacyWalkTaskGraph(graph, (id) => walked.push(id));

    return {
        acyclic: legacyMakeAcyclic(graph),
        cycle: legacyFindCycle(graph),
        cycles: legacyFindCycles(graph),
        dependents: Object.keys(graph.tasks).map((id) => legacyGetDependentTasks(graph, id)),
        transitive: Object.keys(graph.tasks).map((id) => legacyGetTransitiveDependencies(graph, id)),
        walked,
    };
};

describe("task graph parity with the TypeScript implementation", () => {
    it("builds the same graph, in the same order, with the same callbacks", () => {
        expect.hasAssertions();

        const seen = { broken: 0, forwarded: 0, unmatched: 0 };

        for (let seed = 1; seed <= 400; seed += 1) {
            const fixture = generate(seed);
            const native = build(createTaskGraph, fixture);

            expect({ seed, ...native }).toStrictEqual({ seed, ...build(legacyCreateTaskGraph, fixture) });

            seen.broken += native.broken.length;
            seen.unmatched += native.unmatched.length;
            seen.forwarded += Object.values(native.graph.tasks).filter((task) => !fixture.seeds.includes(task) && Object.keys(task.overrides).length > 0).length;
        }

        // The generator reaches every path it is meant to cover.
        expect(seen.broken).toBeGreaterThan(0);
        expect(seen.unmatched).toBeGreaterThan(0);
        expect(seen.forwarded).toBeGreaterThan(0);
    });

    it("finds the targets a project only answers through a prototype or a non-enumerable property", () => {
        expect.hasAssertions();

        const inherited = Object.create({ build: { command: "inherited", dependsOn: ["prepare-b"] } }) as Record<string, TargetConfiguration>;
        const hidden: Record<string, TargetConfiguration> = { "prepare-b": { command: "prepare" } };

        Object.defineProperty(hidden, "build", { enumerable: false, value: { command: "hidden", dependsOn: ["prepare-b", "^build"] } });

        const workspace = {
            projects: {
                a: { name: "a", root: "packages/a", targets: { build: { command: "build", dependsOn: ["prepare-a", "^build", { projects: "*", target: "toString" }] }, "prepare-a": { command: "prepare" } } },
                b: { name: "b", root: "packages/b", targets: hidden },
                c: { name: "c", root: "packages/c", targets: inherited },
                d: { name: "d", root: "packages/d", targets: Object.create(null) as Record<string, TargetConfiguration> },
            },
            version: 2,
        } as WorkspaceConfiguration;
        const dependencies: ProjectGraph["dependencies"] = {
            a: [{ source: "a", target: "b", type: "static" }, { source: "a", target: "c", type: "static" }],
            b: [{ source: "b", target: "d", type: "static" }],
        };
        const fixture: Fixture = {
            options: { projectGraph: { dependencies, nodes: {} }, targetDefaults: Object.create(null) as Fixture["options"]["targetDefaults"], workspace },
            seeds: ["build", "constructor"].map((target) => ({ id: `a:${target}`, overrides: {}, projectRoot: "packages/a", target: { project: "a", target } } as Task)),
        };
        const native = build(createTaskGraph, fixture);

        expect(native).toStrictEqual(build(legacyCreateTaskGraph, fixture));
        expect(native.taskOrder).toStrictEqual(expect.arrayContaining(["b:build", "b:prepare-b", "c:build"]));
    });

    it("matches a glob against a project name outside the basic plane by UTF-16 code unit", () => {
        expect.hasAssertions();

        const workspace = {
            projects: {
                a: { name: "a", root: "packages/a", targets: { build: { command: "build", dependsOn: [{ projects: ["p?", "p??", "p???"], target: "build" }] } } },
                "p\u{1F600}": { name: "p\u{1F600}", root: "packages/p", targets: { build: { command: "build" } } },
            },
            version: 2,
        } as WorkspaceConfiguration;
        const fixture: Fixture = {
            options: { projectGraph: { dependencies: {}, nodes: {} }, targetDefaults: {}, workspace },
            seeds: [{ id: "a:build", overrides: {}, projectRoot: "packages/a", target: { project: "a", target: "build" } } as Task],
        };
        const native = build(createTaskGraph, fixture);

        expect(native).toStrictEqual(build(legacyCreateTaskGraph, fixture));
        expect(native.unmatched).toStrictEqual(["p?", "p???"]);
    });

    it("answers the graph queries the same way", () => {
        expect.hasAssertions();

        let cyclic = 0;

        for (let seed = 1; seed <= 400; seed += 1) {
            const { graph } = build(legacyCreateTaskGraph, generate(seed));

            // A dependency on an id that is no task, as a hand-built graph can have.
            if (seed % 7 === 0) {
                graph.dependencies[Object.keys(graph.tasks)[0] ?? "x"]?.push("ghost:build");
            }

            expect({ seed, ...queries(graph) }).toStrictEqual({ seed, ...legacyQueries(graph) });

            cyclic += legacyFindCycle(graph) ? 1 : 0;
        }

        expect(cyclic).toBeGreaterThan(0);
    });
});
