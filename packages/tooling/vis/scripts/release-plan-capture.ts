/**
 * The serialisers of `release-plan-corpus.ts`, apart from it so the capture wrapper that
 * `__tests__/native/release-plan-corpus.test.ts` puts around `assembleReleasePlan` and `parseChangeFile` can use them
 * without importing the modules it wraps.
 */

import type { DependencyGraph } from "../src/release/core/dep-graph";
import type { AssembleReleasePlanOptions } from "../src/release/core/release-plan";
import type { BumpLevel, ChangeFile, ChannelConfig, DependencyKind, PerPackageReleaseConfig, ReleasePlan, VisReleaseConfig, WorkspacePackage } from "../src/release/types";
import { normaliseGroup } from "../src/release/types";

export const KINDS: DependencyKind[] = ["dependencies", "devDependencies", "peerDependencies", "optionalDependencies"];

export type Pairs<V> = [string, V][];

export interface CasePackage {
    dependencies?: Pairs<string>;
    devDependencies?: Pairs<string>;
    name: string;
    optionalDependencies?: Pairs<string>;
    peerDependencies?: Pairs<string>;
    version: string;
}

export interface CaseChangeFile {
    path: string;
    payload: { bumps: Pairs<BumpLevel> } | { bump: BumpLevel; cascade?: Pairs<BumpLevel>; package: string; releaseAs?: string; replay?: unknown };
}

export interface CaseRule {
    bumpAs: string;
    trigger: string;
}

export interface CaseInput {
    changeFiles: CaseChangeFile[];
    config: {
        bumpDevDependencies?: boolean | string[];
        dependencyBumpRules?: Partial<Record<DependencyKind, CaseRule | false>>;
        fixed?: string[][];
        linked?: string[][];
        updateInternalDependencies?: string;
    };
    options: {
        bumpMinorPreMajor?: boolean;
        bumpPatchForMinorPreMajor?: boolean;
        catalogConsumers?: { catalog: string; dep: string; newVersion?: string; oldVersion?: string; packageName: string }[];
        currentVersions?: Pairs<string>;
        perPackageConfig?: Pairs<{ cascadeTo?: Pairs<CaseRule>; dependencyBumpRules?: Partial<Record<DependencyKind, CaseRule | false>> }>;
        prerelease?: string;
    };
    packages: CasePackage[];
}

export interface CasePlan {
    consumed: string[];
    releases: {
        cascade: boolean;
        dependency: boolean;
        files: string[];
        group: boolean;
        name: string;
        new: string;
        old: string;
        reasons: string[];
        sources: [string, string, string][];
        type: string;
    }[];
    warnings: string[];
}

export interface PlanCase {
    expected: { ok: CasePlan } | { threw: string };
    /** Present when the engine must hand the input over: `replay`, `integer-key` or `non-ascii`. */
    handOver?: string;
    input: CaseInput;
    name: string;
    source: "generated" | "unit";
}

export interface ParseCase {
    content: string;
    expected: { ok: { bumps: Pairs<BumpLevel> } | { bump: BumpLevel; cascade?: Pairs<BumpLevel>; package: string; releaseAs?: string; replay?: unknown } } | { threw: string };
    name: string;
    source: "generated" | "unit";
}

export interface Corpus {
    bump: { expected: { ok: string } | { threw: string }; input: { bump: string; bumpMinorPreMajor?: boolean; bumpPatchForMinorPreMajor?: boolean; current: string; prerelease?: string } }[];
    channels: { branch: string; channels: Pairs<ChannelConfig>; expected: Record<string, unknown> | null }[];
    globs: { expected: boolean | "threw"; name: string; pattern: string }[];
    parse: ParseCase[];
    plans: PlanCase[];
    preMode: { content: string; expected: { ok: { mode: string; tag: string } } | { threw: string } }[];
    satisfies: { expected: boolean; range: string; version: string }[];
}

// ── Serialisation of the implementation's inputs and outputs ───────────

export const codeOf = (error: unknown): string => {
    const { code } = error as { code?: string };

    return typeof code === "string" ? code : `error:${(error as Error).name}`;
};

export const serialisePackage = (pkg: WorkspacePackage): CasePackage => {
    const out: CasePackage = { name: pkg.name, version: pkg.version };

    for (const kind of KINDS) {
        const block = pkg.manifest[kind];

        if (block && typeof block === "object") {
            out[kind] = Object.entries(block);
        }
    }

    return out;
};

export const serialiseChangeFile = (file: ChangeFile): CaseChangeFile => {
    const { payload } = file;

    if ("bumps" in payload) {
        return { path: file.path, payload: { bumps: Object.entries(payload.bumps) } };
    }

    return {
        path: file.path,
        payload: {
            bump: payload.bump,
            ...(payload.cascade ? { cascade: Object.entries(payload.cascade) } : {}),
            package: payload.package,
            ...(payload.releaseAs === undefined ? {} : { releaseAs: payload.releaseAs }),
            ...(payload.replay === undefined ? {} : { replay: payload.replay }),
        },
    };
};

const serialiseRules = (rules: VisReleaseConfig["dependencyBumpRules"]): CaseInput["config"]["dependencyBumpRules"] => {
    if (rules === undefined) {
        return undefined;
    }

    return Object.fromEntries(Object.entries(rules).map(([kind, rule]) => [kind, rule === false ? false : { bumpAs: rule.bumpAs, trigger: rule.trigger }]));
};

export const serialiseInput = (files: ChangeFile[], graph: DependencyGraph, config: VisReleaseConfig, options: AssembleReleasePlanOptions): CaseInput => {
    const groups = (raw: VisReleaseConfig["fixed"]): string[][] | undefined => (raw === undefined ? undefined : raw.map((group) => [...normaliseGroup(group).packages]));
    const outConfig: CaseInput["config"] = {};

    if (config.bumpDevDependencies !== undefined) {
        outConfig.bumpDevDependencies = config.bumpDevDependencies;
    }

    if (config.dependencyBumpRules !== undefined) {
        outConfig.dependencyBumpRules = serialiseRules(config.dependencyBumpRules);
    }

    if (config.fixed !== undefined) {
        outConfig.fixed = groups(config.fixed);
    }

    if (config.linked !== undefined) {
        outConfig.linked = groups(config.linked);
    }

    if (config.updateInternalDependencies !== undefined) {
        outConfig.updateInternalDependencies = config.updateInternalDependencies;
    }

    const outOptions: CaseInput["options"] = {};

    for (const key of ["bumpMinorPreMajor", "bumpPatchForMinorPreMajor", "prerelease"] as const) {
        if (options[key] !== undefined) {
            (outOptions as Record<string, unknown>)[key] = options[key];
        }
    }

    if (options.catalogConsumers !== undefined) {
        outOptions.catalogConsumers = options.catalogConsumers.map((entry) => {
            return {
                catalog: entry.catalog,
                dep: entry.dep,
                ...(entry.newVersion === undefined ? {} : { newVersion: entry.newVersion }),
                ...(entry.oldVersion === undefined ? {} : { oldVersion: entry.oldVersion }),
                packageName: entry.packageName,
            };
        });
    }

    if (options.currentVersions !== undefined) {
        outOptions.currentVersions = [...options.currentVersions.entries()];
    }

    if (options.perPackageConfig !== undefined) {
        outOptions.perPackageConfig = [...options.perPackageConfig.entries()].map(([name, cfg]: [string, PerPackageReleaseConfig]) => [
            name,
            {
                ...(cfg.cascadeTo === undefined
                    ? {}
                    : { cascadeTo: Object.entries(cfg.cascadeTo).map(([glob, rule]): [string, CaseRule] => [glob, { bumpAs: rule.bumpAs, trigger: rule.trigger }]) }),
                ...(cfg.dependencyBumpRules === undefined ? {} : { dependencyBumpRules: serialiseRules(cfg.dependencyBumpRules) }),
            },
        ]);
    }

    return { changeFiles: files.map((file) => serialiseChangeFile(file)), config: outConfig, options: outOptions, packages: graph.allPackages().map((pkg) => serialisePackage(pkg)) };
};

export const serialisePlan = (plan: ReleasePlan): CasePlan => {
    return {
        consumed: plan.consumedChangeFiles.map((file) => file.path),
        releases: plan.releases.map((release) => {
            return {
                cascade: release.isCascadeBump,
                dependency: release.isDependencyBump,
                files: release.changeFiles.map((file) => file.path),
                group: release.isGroupBump,
                name: release.name,
                new: release.newVersion,
                old: release.oldVersion,
                reasons: [...release.reasons],
                sources: release.sources.map((source) => [source.name, source.bumpType, source.newVersion]),
                type: (release as unknown as { type: string }).type,
            };
        }),
        warnings: plan.warnings,
    };
};
