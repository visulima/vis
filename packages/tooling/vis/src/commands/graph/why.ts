import type { DependencyType, ProjectGraph, WorkspaceConfiguration } from "@visulima/task-runner";

import { VisUserError } from "../../errors/vis-user-error";

/** Where a project-level edge comes from, as `vis graph --why` words it. */
export const EDGE_ORIGIN: Record<DependencyType, string> = {
    devDependency: "manifest dependency (package.json devDependencies)",
    dynamic: "inferred import",
    implicit: "implicitDependencies (project.json)",
    peerDependency: "manifest dependency (package.json peerDependencies)",
    static: "manifest dependency (package.json dependencies, or a Cargo path dependency)",
};

/** Splits `project` or `project:target` (the `--why` argument). */
export const parseWhyArgument = (value: string): { project: string; target: string | undefined } => {
    const separator = value.indexOf(":");

    if (separator === -1) {
        return { project: value, target: undefined };
    }

    const project = value.slice(0, separator);
    const target = value.slice(separator + 1);

    if (project.length === 0 || target.length === 0) {
        throw new VisUserError(`--why expects "<project>" or "<project>:<target>", got "${value}".`);
    }

    return { project, target };
};

const describeDependsOnEntry = (entry: unknown, project: string, directDependencies: string[]): string => {
    if (typeof entry !== "string") {
        // Object form: `{ projects, target, dependencies }`.
        const config = entry as { dependencies?: boolean; projects?: string | string[]; target?: string };
        const projects = config.projects === undefined ? "(this project)" : [config.projects].flat().join(", ");

        return `${config.target ?? "?"} on ${projects}${config.dependencies === true ? " (and its dependencies)" : ""}`;
    }

    if (entry.startsWith("^")) {
        const name = entry.slice(1);
        const targets = directDependencies.length === 0 ? "no direct dependencies, so nothing runs" : `${name} of ${directDependencies.join(", ")}`;

        return `${name} of each direct dependency: ${targets}`;
    }

    const separator = entry.indexOf(":");

    if (separator !== -1) {
        return `${entry.slice(separator + 1)} of ${entry.slice(0, separator)}`;
    }

    return `${entry} of ${project} itself`;
};

/**
 * Explains why a project depends on what it depends on: one line per outgoing project edge, with its origin.
 * With a target, also lists that target's `dependsOn` entries as the task graph expands them.
 */
export const explainWhy = ({
    project,
    projectGraph,
    target,
    workspace,
}: {
    project: string;
    projectGraph: ProjectGraph;
    target: string | undefined;
    workspace: WorkspaceConfiguration;
}): string => {
    if (projectGraph.nodes[project] === undefined) {
        throw new VisUserError(`Unknown project "${project}". Run "vis graph --format=ascii" to list the projects.`);
    }

    const edges = projectGraph.dependencies[project] ?? [];
    const lines: string[] = [`Project "${project}" dependency edges:`];

    if (edges.length === 0) {
        lines.push("  (none)");
    } else {
        const width = Math.max(...edges.map((edge) => edge.target.length));

        for (const edge of edges) {
            lines.push(`  ${edge.target.padEnd(width)}  ${EDGE_ORIGIN[edge.type]}`);
        }
    }

    if (target !== undefined) {
        const dependsOn = (workspace.projects[project]?.targets?.[target] as { dependsOn?: unknown[] } | undefined)?.dependsOn ?? [];
        const directDependencies = edges.map((edge) => edge.target);

        lines.push("");
        lines.push(`Target "${project}:${target}" dependsOn (from the project's own target config; targetDefaults are not expanded):`);

        if (dependsOn.length === 0) {
            lines.push(`  (none) "${project}:${target}" has no dependsOn entries and runs in parallel with other projects' targets`);
        } else {
            for (const entry of dependsOn) {
                const label = typeof entry === "string" ? entry : JSON.stringify(entry);

                lines.push(`  ${label}  ->  ${describeDependsOnEntry(entry, project, directDependencies)}`);
            }
        }
    }

    return lines.join("\n");
};
