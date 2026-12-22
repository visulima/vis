import type { InferOptions } from "@visulima/cerebro";
import { defineCommand } from "@visulima/cerebro";

const graphOptionDefinitions = {
    depth: {
        alias: "d",
        description: "Maximum dependency tree depth for ASCII output (default: unlimited)",
        type: Number,
    },
    format: {
        alias: "f",
        defaultValue: undefined,
        description: "Output format: tui, ascii, dot, json, html (default: tui in TTY, ascii otherwise)",
        type: String,
    },
    output: {
        alias: "o",
        description: "Write output to file instead of stdout",
        type: String,
    },
    why: {
        description:
            "Explain why <project> depends on what it does: each edge with its origin (manifest dependency, implicitDependencies, inferred import). Use <project>:<target> to also list that target's dependsOn entries.",
        type: String,
    },
} as const;

const graph = defineCommand({
    description: "Visualize the project dependency graph",
    examples: [
        ["vis graph", "Show colored dependency graph (TUI in TTY, ASCII otherwise)"],
        ["vis graph --format=ascii", "Force ASCII tree output"],
        ["vis graph --format=dot", "Output in Graphviz DOT format"],
        ["vis graph --format=html --output=graph.html", "Generate interactive HTML graph"],
        ["vis graph --format=json --output=graph.json", "Save JSON graph to file"],
        ["vis graph --why web:build", "Explain each edge of web and the dependsOn entries of its build target"],
    ],
    group: "Workspace",
    loader: () => import("./handler"),
    name: "graph",
    options: graphOptionDefinitions,
});

export default graph;

export type GraphOptions = InferOptions<typeof graphOptionDefinitions>;
