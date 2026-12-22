/**
 * Benchmark: Task graph operations
 *
 * Measures the performance of graph algorithms:
 * - Topological walk (scheduling order)
 * - Cycle detection
 * - Graph visualization (DOT, JSON, ASCII)
 * - Affected filtering
 *
 * These operations run once per invocation so they need to be
 * fast even on large graphs. Nx and Turborepo use similar
 * topological scheduling.
 */
import { describe, test } from "vitest";

import { filterAffectedTasks } from "../src/affected";
import { toGraphAscii, toGraphJson, toGraphvizDot } from "../src/graph-visualizer";
import { findCycle, findCycles, getDependentTasks, getLeafTasks, makeAcyclic, walkTaskGraph } from "../src/task-graph-utils";
import type { TaskGraph } from "../src/types";
import { buildTaskGraph } from "./setup";

// ─── Topological walk ───────────────────────────────────────────────

describe("walkTaskGraph - linear chain", () => {
    const small = buildTaskGraph(10);
    const medium = buildTaskGraph(50);
    const large = buildTaskGraph(200);

    test("10 tasks", async ({ bench }) => {
        await bench("10 tasks", () => {
            walkTaskGraph(small, () => {});
        }).run();
    });

    test("50 tasks", async ({ bench }) => {
        await bench("50 tasks", () => {
            walkTaskGraph(medium, () => {});
        }).run();
    });

    test("200 tasks", async ({ bench }) => {
        await bench("200 tasks", () => {
            walkTaskGraph(large, () => {});
        }).run();
    });
});

// ─── Diamond graph (more realistic) ────────────────────────────────

const buildDiamondGraph = (layers: number, breadth: number): TaskGraph => {
    const tasks: TaskGraph["tasks"] = {};
    const dependencies: TaskGraph["dependencies"] = {};

    // Layer 0: leaf tasks
    for (let b = 0; b < breadth; b++) {
        const id = `L0-${b}:build`;

        tasks[id] = {
            id,
            outputs: [],
            overrides: {},
            target: { project: `L0-${b}`, target: "build" },
        };
        dependencies[id] = [];
    }

    // Layers 1..N: each task depends on all tasks in the previous layer
    for (let layer = 1; layer < layers; layer++) {
        for (let b = 0; b < breadth; b++) {
            const id = `L${layer}-${b}:build`;

            tasks[id] = {
                id,
                outputs: [],
                overrides: {},
                target: { project: `L${layer}-${b}`, target: "build" },
            };

            const deps: string[] = [];

            for (let prevB = 0; prevB < breadth; prevB++) {
                deps.push(`L${layer - 1}-${prevB}:build`);
            }

            dependencies[id] = deps;
        }
    }

    const roots = Object.keys(tasks).filter((id) => !Object.values(dependencies).some((deps) => deps.includes(id)));

    return { dependencies, roots, tasks };
};

describe("walkTaskGraph - diamond graph", () => {
    const small = buildDiamondGraph(3, 5); // 15 tasks
    const medium = buildDiamondGraph(5, 10); // 50 tasks
    const large = buildDiamondGraph(5, 40); // 200 tasks

    test("15 tasks (3×5)", async ({ bench }) => {
        await bench("15 tasks (3×5)", () => {
            walkTaskGraph(small, () => {});
        }).run();
    });

    test("50 tasks (5×10)", async ({ bench }) => {
        await bench("50 tasks (5×10)", () => {
            walkTaskGraph(medium, () => {});
        }).run();
    });

    test("200 tasks (5×40)", async ({ bench }) => {
        await bench("200 tasks (5×40)", () => {
            walkTaskGraph(large, () => {});
        }).run();
    });
});

// ─── Cycle detection ────────────────────────────────────────────────

describe("findCycle", () => {
    const acyclic50 = buildTaskGraph(50);
    const acyclic200 = buildTaskGraph(200);

    // Create a cyclic graph
    const cyclic: TaskGraph = {
        dependencies: {
            "a:build": ["b:build"],
            "b:build": ["c:build"],
            "c:build": ["a:build"],
        },
        roots: [],
        tasks: {
            "a:build": { id: "a:build", outputs: [], overrides: {}, target: { project: "a", target: "build" } },
            "b:build": { id: "b:build", outputs: [], overrides: {}, target: { project: "b", target: "build" } },
            "c:build": { id: "c:build", outputs: [], overrides: {}, target: { project: "c", target: "build" } },
        },
    };

    test("acyclic 50 tasks (no cycle)", async ({ bench }) => {
        await bench("acyclic 50 tasks (no cycle)", () => {
            findCycle(acyclic50);
        }).run();
    });

    test("acyclic 200 tasks (no cycle)", async ({ bench }) => {
        await bench("acyclic 200 tasks (no cycle)", () => {
            findCycle(acyclic200);
        }).run();
    });

    test("cyclic 3 tasks", async ({ bench }) => {
        await bench("cyclic 3 tasks", () => {
            findCycle(cyclic);
        }).run();
    });
});

describe("findCycles (find all)", () => {
    const acyclic200 = buildTaskGraph(200);

    test("acyclic 200 tasks", async ({ bench }) => {
        await bench("acyclic 200 tasks", () => {
            findCycles(acyclic200);
        }).run();
    });
});

// ─── Graph utility operations ───────────────────────────────────────

describe("graph utilities - 200 task graph", () => {
    const graph = buildTaskGraph(200);

    test("getLeafTasks", async ({ bench }) => {
        await bench("getLeafTasks", () => {
            getLeafTasks(graph);
        }).run();
    });

    test("getDependentTasks (middle node)", async ({ bench }) => {
        await bench("getDependentTasks (middle node)", () => {
            getDependentTasks(graph, "pkg-100:build");
        }).run();
    });

    test("makeAcyclic", async ({ bench }) => {
        await bench("makeAcyclic", () => {
            makeAcyclic(graph);
        }).run();
    });
});

// ─── Graph visualization ────────────────────────────────────────────

describe("graph visualization - 50 tasks", () => {
    const graph = buildTaskGraph(50);

    test("toGraphvizDot", async ({ bench }) => {
        await bench("toGraphvizDot", () => {
            toGraphvizDot(graph);
        }).run();
    });

    test("toGraphvizDot (grouped by project)", async ({ bench }) => {
        await bench("toGraphvizDot (grouped by project)", () => {
            toGraphvizDot(graph, { groupByProject: true });
        }).run();
    });

    test("toGraphJson", async ({ bench }) => {
        await bench("toGraphJson", () => {
            toGraphJson(graph);
        }).run();
    });

    test("toGraphAscii", async ({ bench }) => {
        await bench("toGraphAscii", () => {
            toGraphAscii(graph);
        }).run();
    });
});

// ─── Affected filtering ────────────────────────────────────────────

describe("filterAffectedTasks", () => {
    const taskIds200 = Array.from({ length: 200 }, (_, i) => `pkg-${i}:build`);
    const affected10 = new Set(Array.from({ length: 10 }, (_, i) => `pkg-${i * 20}`));
    const affected100 = new Set(Array.from({ length: 100 }, (_, i) => `pkg-${i * 2}`));
    const affectedAll = new Set(Array.from({ length: 200 }, (_, i) => `pkg-${i}`));

    test("200 tasks, 10 affected", async ({ bench }) => {
        await bench("200 tasks, 10 affected", () => {
            filterAffectedTasks(taskIds200, affected10);
        }).run();
    });

    test("200 tasks, 100 affected", async ({ bench }) => {
        await bench("200 tasks, 100 affected", () => {
            filterAffectedTasks(taskIds200, affected100);
        }).run();
    });

    test("200 tasks, all affected", async ({ bench }) => {
        await bench("200 tasks, all affected", () => {
            filterAffectedTasks(taskIds200, affectedAll);
        }).run();
    });
});
