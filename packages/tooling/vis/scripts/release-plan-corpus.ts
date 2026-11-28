/**
 * The corpus the native release plan engine (`native/cli/src/release/`) is proved against: inputs and the answers
 * the TypeScript implementation gives, in `native/cli/src/release-plan-corpus.json`.
 *
 * Two kinds of case:
 *
 * - `unit`: every call the existing unit tests (`__tests__/release/core/release-plan.test.ts`, `change-file*.test.ts`)
 *   make to `assembleReleasePlan` and `parseChangeFile`, captured while those tests run inside
 *   `__tests__/native/release-plan-corpus.test.ts`.
 * - `generated`: seeded, so the file is the same on every run (fixed seed `SEED`): random workspaces, change files, groups,
 *   pre-1.0 and prerelease combinations, plus the exhaustive tables of `bumpVersion`, range satisfaction, channels and globs.
 *
 * Objects whose key order JavaScript decides are recorded as `[key, value]` pairs in `Object.entries` order, so the
 * native side is fed the order Node iterates in.
 *
 * Do not hand-edit the output: `VIS_UPDATE_RELEASE_PLAN_CORPUS=1 pnpm exec vitest run __tests__/native/release-plan-corpus.test.ts`
 * rewrites it, and that test fails when the file drifts from the TypeScript implementation.
 */

import zeptomatch from "zeptomatch";

import { parseChangeFile } from "../src/release/core/change-file";
import { resolveChannel } from "../src/release/core/channels";
import { DependencyGraph } from "../src/release/core/dep-graph";
import type { AssembleReleasePlanOptions } from "../src/release/core/release-plan";
import { assembleReleasePlan } from "../src/release/core/release-plan";
import { bumpVersion, satisfiesRange } from "../src/release/core/semver";
import type { BumpLevel, ChangeFile, ChannelConfig, PerPackageReleaseConfig, VisReleaseConfig, WorkspacePackage } from "../src/release/types";
import type { CaseChangeFile, CaseInput, CasePackage, CaseRule, Corpus, Pairs, ParseCase, PlanCase } from "./release-plan-capture";
import { codeOf, KINDS, serialisePlan } from "./release-plan-capture";

/** Fixed seed of the generated cases. Changing it rewrites every generated case. */
export const SEED = 20_261_128;

export type { Corpus, ParseCase, PlanCase } from "./release-plan-capture";

/** The hand-over the engine owes for an input the TypeScript plan answers, when it is certain from the input alone. */
export const expectedHandOver = (input: CaseInput): string | undefined => {
    if (input.changeFiles.some((file) => "replay" in file.payload && Array.isArray(file.payload.replay) && file.payload.replay.length > 0)) {
        return "replay";
    }

    if (input.packages.some((pkg) => /[^\u0020-\u007E]/.test(pkg.name))) {
        return "non-ascii";
    }

    const indexLike = (key: string): boolean => key === "__proto__" || (/^\d+$/.test(key) && (key === "0" || !key.startsWith("0")));
    const keysOf = (entries: Pairs<unknown> | undefined): string[] => (entries ?? []).map(([key]) => key);

    const keys = [
        ...input.packages.flatMap((pkg) => KINDS.flatMap((kind) => keysOf(pkg[kind]))),
        ...input.changeFiles.flatMap((file) => ("bumps" in file.payload ? keysOf(file.payload.bumps) : keysOf(file.payload.cascade))),
        ...(input.options.perPackageConfig ?? []).flatMap(([, cfg]) => keysOf(cfg.cascadeTo)),
    ];

    return keys.some((key) => indexLike(key)) ? "integer-key" : undefined;
};

/** The TypeScript answer for one case input. */
export const runPlan = (input: CaseInput, wrapConfig: (config: VisReleaseConfig) => VisReleaseConfig = (config) => config): PlanCase["expected"] => {
    try {
        const packages: WorkspacePackage[] = input.packages.map((pkg) => {
            const manifest: WorkspacePackage["manifest"] = { name: pkg.name, version: pkg.version };

            for (const kind of KINDS) {
                if (pkg[kind] !== undefined) {
                    manifest[kind] = Object.fromEntries(pkg[kind]);
                }
            }

            return { dir: `/repo/${pkg.name}`, manifest, manifestPath: `/repo/${pkg.name}/package.json`, name: pkg.name, private: false, version: pkg.version };
        });
        const files: ChangeFile[] = input.changeFiles.map((file) => {
            const { payload } = file;

            return {
                body: "",
                id: file.path,
                path: file.path,
                payload:
                    "bumps" in payload
                        ? { bumps: Object.fromEntries(payload.bumps) }
                        : {
                            bump: payload.bump,
                            ...(payload.cascade ? { cascade: Object.fromEntries(payload.cascade) } : {}),
                            package: payload.package,
                            ...(payload.releaseAs === undefined ? {} : { releaseAs: payload.releaseAs }),
                            ...(payload.replay === undefined ? {} : { replay: payload.replay as never }),
                        },
            };
        });
        const config: VisReleaseConfig = { ...input.config } as VisReleaseConfig;
        const options: AssembleReleasePlanOptions = { ...input.options } as AssembleReleasePlanOptions;

        if (input.options.currentVersions) {
            options.currentVersions = new Map(input.options.currentVersions);
        }

        if (input.options.perPackageConfig) {
            options.perPackageConfig = new Map(input.options.perPackageConfig.map(([name, cfg]) => [name, { ...cfg, cascadeTo: cfg.cascadeTo ? Object.fromEntries(cfg.cascadeTo) : undefined } as PerPackageReleaseConfig]));
        }

        return { ok: serialisePlan(assembleReleasePlan(files, new DependencyGraph(packages), wrapConfig(config), options)) };
    } catch (error) {
        return { threw: codeOf(error) };
    }
};

// ── Generated plan cases ─────────────────────────────────────────────

/* eslint-disable no-bitwise, unicorn/prefer-math-trunc, operator-assignment -- a 32-bit generator is bit arithmetic */
const mulberry32 = (seed: number): (() => number) => {
    let state = seed;

    return () => {
        state = (state + 0x6d_2b_79_f5) | 0;
        let t = Math.imul(state ^ (state >>> 15), 1 | state);

        t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;

        return ((t ^ (t >>> 14)) >>> 0) / 4_294_967_296;
    };
};
/* eslint-enable no-bitwise, unicorn/prefer-math-trunc, operator-assignment */

const NAME_SETS = [
    ["a", "b", "c", "d", "e", "f", "g", "h"],
    ["@s/core", "@s/plugin-a", "@s/plugin-b", "@s/util", "@s/cli", "@s/types", "tool"],
    ["pkg-1", "pkg_2", "Core", "core", "app.web", "ui", "Ui", "a1"],
];

const VERSIONS = [
    "1.0.0",
    "1.0.0",
    "1.0.0",
    "1.2.3",
    "0.1.0",
    "0.1.0",
    "0.0.5",
    "0.5.0",
    "2.3.4",
    "10.20.30",
    "1.2.3-alpha.0",
    "1.0.0-rc.1",
    "0.5.0-beta.2",
    "1.0.0-alpha",
    "1.0.0-0",
    "1.0.0-alpha.canary.4",
    "1.0.0-42.3",
    "1.0.0+build.1",
    "1.3.0-alpha.5",
    "0.0.0",
];

const RANGES = [
    "^1.0.0",
    "^1.0.0",
    "~1.0.0",
    "~1.0.0",
    "^0.1.0",
    "^0.0.5",
    "1.0.0",
    ">=1.0.0 <2",
    "workspace:*",
    "workspace:^",
    "workspace:~",
    "workspace:^1.0.0",
    "workspace:~1.0.0",
    "workspace:1.2.3",
    "catalog:",
    "catalog:dev",
    "*",
    "^1.0.0 || ^2.0.0",
    "1.x",
    "latest",
    "npm:foo@^1.0.0",
    "^0.5.0",
    "~0.1.0",
    "<2",
    "2.x",
    ">1.0.0",
    "1.2.3-alpha.0",
    "^1.0.0-alpha.0",
    "",
    "^2.3.4",
    "~1.2.3",
    ">=0.1.0",
    "^1",
    "1",
    "^10.0.0",
    "x",
    "1.0.0 - 2.0.0",
];

const GLOBS = ["@s/*", "@s/plugin-*", "p?", "[ab]", "{a,b}", "*", "pkg-*", "[a-c]", "core", "@s/{core,util}", "?", "a*", "*b", "{a,}", "[!a]", "Co*", "app.*", "**", "!a"];

const LEVELS: BumpLevel[] = ["major", "minor", "patch", "patch", "minor", "none"];

const generatePlans = (count: number): PlanCase[] => {
    const rng = mulberry32(SEED);
    const int = (n: number): number => Math.floor(rng() * n);
    const pick = <T>(items: ReadonlyArray<T>): T => items[int(items.length)]!;
    const chance = (p: number): boolean => rng() < p;
    const cases: PlanCase[] = [];

    for (let index = 0; index < count; index += 1) {
        const names = pick(NAME_SETS).slice(0, 2 + int(5));

        if (chance(0.01)) {
            names[names.length - 1] = String(1 + int(9));
        }

        const packages: CasePackage[] = names.map((name) => {
            const pkg: CasePackage = { name, version: chance(0.01) ? pick(["nope", "v1.0.0", "1.0"]) : pick(VERSIONS) };

            for (const kind of KINDS) {
                const entries: Pairs<string> = [];

                for (const other of names) {
                    if ((other !== name || chance(0.03)) && chance(kind === "dependencies" ? 0.22 : 0.1)) {
                        entries.push([other, pick(RANGES)]);
                    }
                }

                if (chance(0.15)) {
                    entries.push(["external-dep", "^1.0.0"]);
                }

                if (entries.length > 0) {
                    pkg[kind] = entries;
                }
            }

            return pkg;
        });

        const changeFiles: CaseChangeFile[] = [];

        for (let file = 0, files = 1 + int(2); file < files; file += 1) {
            const kind = rng();
            const path = `/ws/.vis/release/c${index}-${file}.md`;

            if (kind < 0.72) {
                const bumps: Pairs<BumpLevel> = [];

                for (const name of [...names, "outsider"]) {
                    if (chance(name === "outsider" ? 0.05 : 0.3)) {
                        bumps.push([name, pick(LEVELS)]);
                    }
                }

                changeFiles.push({ path, payload: { bumps } });
            } else if (kind < 0.99) {
                const payload: Extract<CaseChangeFile["payload"], { package: string }> = { bump: pick(LEVELS), package: pick(names) };

                if (chance(0.5)) {
                    payload.cascade = [[pick(GLOBS), pick(LEVELS)], ...(chance(0.3) ? [[pick(names), pick(LEVELS)] as [string, BumpLevel]] : [])];
                }

                if (chance(0.15)) {
                    payload.releaseAs = pick(["2.0.0", "1.5.0", "3.0.0-rc.1", "0.9.0"]);
                }

                changeFiles.push({ path, payload });
            } else {
                changeFiles.push({ path, payload: { bump: "none", package: pick(names), replay: [{ kind: "version", package: pick(names), version: "9.9.9" }] } });
            }
        }

        const group = (): string[] => {
            const members: string[] = [];

            for (let member = 0; member < 1 + int(3); member += 1) {
                members.push(chance(0.6) ? pick(names) : pick(GLOBS));
            }

            return members;
        };
        const config: CaseInput["config"] = {};

        if (chance(0.35)) {
            config.fixed = Array.from({ length: 1 + int(2) }, () => group());
        }

        if (chance(0.35)) {
            config.linked = Array.from({ length: 1 + int(2) }, () => group());
        }

        if (chance(0.3)) {
            config.updateInternalDependencies = pick(["patch", "minor", "out-of-range", "patch"]);
        }

        if (chance(0.3)) {
            config.bumpDevDependencies = pick([true, false, [pick(names)], [pick(names), pick(names)]] as (boolean | string[])[]);
        }

        const rule = (): CaseRule | false => (chance(0.2) ? false : { bumpAs: pick(["match", "patch", "minor", "major", "none"]), trigger: pick(["patch", "minor", "major", "none"]) });

        if (chance(0.25)) {
            config.dependencyBumpRules = {};

            for (const kind of KINDS) {
                if (chance(0.6)) {
                    config.dependencyBumpRules[kind] = rule();
                }
            }
        }

        const options: CaseInput["options"] = {};

        if (chance(0.4)) {
            options.prerelease = pick(["alpha", "beta", "rc"]);
        }

        if (chance(0.3)) {
            options.bumpMinorPreMajor = chance(0.8);
        }

        if (chance(0.25)) {
            options.bumpPatchForMinorPreMajor = chance(0.7);
        }

        if (chance(0.12)) {
            options.currentVersions = names.filter(() => chance(0.5)).map((name): [string, string] => [name, pick(VERSIONS.filter((version) => !version.includes("+")))]);
        }

        if (chance(0.15)) {
            options.perPackageConfig = names
                .filter(() => chance(0.4))
                .map((name): [string, NonNullable<CaseInput["options"]["perPackageConfig"]>[number][1]] => [
                    name,
                    {
                        ...(chance(0.6) ? { cascadeTo: [[pick(GLOBS), { bumpAs: pick(["match", "patch", "minor", "major"]), trigger: pick(["patch", "minor", "major"]) }]] as Pairs<CaseRule> } : {}),
                        ...(chance(0.3) ? { dependencyBumpRules: { dependencies: rule(), peerDependencies: rule() } } : {}),
                    },
                ]);
        }

        if (chance(0.06)) {
            options.catalogConsumers = [{ catalog: pick(["", "dev"]), dep: "react", newVersion: pick(["19.0.0", undefined as unknown as string]), packageName: pick([...names, "ghost"]) }];
        }

        const input: CaseInput = { changeFiles, config, options, packages };
        const handOver = expectedHandOver(input);

        cases.push({ expected: runPlan(input), ...(handOver ? { handOver } : {}), input, name: `generated #${index}`, source: "generated" });
    }

    return cases;
};

/** Shapes picked by hand: the traps of the fixed-point loop that a random workspace rarely reaches. */
const specialPlans = (): PlanCase[] => {
    const pkg = (name: string, extra: Partial<CasePackage> = {}): CasePackage => {
        return { name, version: "1.0.0", ...extra };
    };
    const bumps = (...entries: [string, BumpLevel][]): CaseChangeFile => {
        return { path: "/ws/.vis/release/x.md", payload: { bumps: entries } };
    };
    const named = (name: string, input: CaseInput): PlanCase => {
        const handOver = expectedHandOver(input);

        return { expected: runPlan(input), ...(handOver ? { handOver } : {}), input, name, source: "generated" };
    };

    // 102 packages in a chain of pairwise fixed groups listed against the chain order: one member joins per iteration.
    const chain = Array.from({ length: 102 }, (_, index) => `p${String(index).padStart(3, "0")}`);
    const capGroups = chain.slice(0, -1).map((name, index) => [name, chain[index + 1]!]).toReversed();

    return [
        named("iteration cap: 101 fixed pairs against the chain order", {
            changeFiles: [bumps(["p000", "minor"])],
            config: { fixed: capGroups },
            options: {},
            packages: chain.map((name) => pkg(name)),
        }),
        named("self dependency raises its own bump before the next dependent is read", {
            changeFiles: [bumps(["a", "patch"])],
            config: { dependencyBumpRules: { dependencies: { bumpAs: "major", trigger: "patch" } }, updateInternalDependencies: "patch" },
            options: {},
            packages: [pkg("a", { dependencies: [["a", "^1.0.0"]] }), pkg("b", { dependencies: [["a", "^1.0.0"]] })],
        }),
        named("cascadeTo glob matches its own source", {
            changeFiles: [bumps(["a", "patch"])],
            config: {},
            options: { perPackageConfig: [["a", { cascadeTo: [["{a,b}", { bumpAs: "major", trigger: "patch" }]] }]] },
            packages: [pkg("a"), pkg("b")],
        }),
        named("entries added while phase C iterates are visited in the same pass", {
            changeFiles: [bumps(["a", "minor"])],
            config: { updateInternalDependencies: "patch" },
            options: {},
            packages: [pkg("a"), pkg("b", { dependencies: [["a", "^1.0.0"]] }), pkg("c", { dependencies: [["b", "^1.0.0"]] }), pkg("d", { dependencies: [["c", "^1.0.0"]] })],
        }),
        named("integer-like dependency names", {
            changeFiles: [bumps(["a", "major"])],
            config: {},
            options: {},
            packages: [pkg("a"), pkg("b", { dependencies: [["2", "^1.0.0"], ["a", "^1.0.0"]] }), pkg("2", { dependencies: [["a", "^1.0.0"]] })],
        }),
        named("a prerelease channel moves a caret range out of range", {
            changeFiles: [bumps(["a", "minor"])],
            config: {},
            options: { prerelease: "alpha" },
            packages: [pkg("a"), pkg("b", { dependencies: [["a", "^1.0.0"]] }), pkg("c", { dependencies: [["a", "~1.0.0"]] })],
        }),
    ];
};

// ── The other sections ───────────────────────────────────────────────

const bumpCases = (): Corpus["bump"] => {
    const out: Corpus["bump"] = [];
    const currents = [
        "1.2.3",
        "0.1.0",
        "0.0.5",
        "0.5.3",
        "1.0.0",
        "1.2.3-alpha.0",
        "1.2.3-alpha.5",
        "1.0.0-alpha",
        "1.0.0-alpha.canary.4",
        "1.0.0-42.3",
        "1.0.0-0",
        "0.3.0-alpha.1",
        "0.0.1-rc.0",
        "1.3.0-rc.5",
        "2.0.0-beta.2",
        "1.2.0-beta.1",
        "1.0.0+build.5",
        "1.0.0-alpha.76",
        "1.2.1-rc.0",
        "10.0.0",
        "bogus",
        "v1.0.0",
        "1.0",
    ];

    for (const current of currents) {
        for (const bump of ["major", "minor", "patch", "none"]) {
            for (const prerelease of [undefined, "alpha", "beta", "rc"]) {
                for (const flags of [[false, false], [true, false], [true, true], [false, true]] as const) {
                    const input: Corpus["bump"][number]["input"] = {
                        bump,
                        ...(flags[0] ? { bumpMinorPreMajor: true } : {}),
                        ...(flags[1] ? { bumpPatchForMinorPreMajor: true } : {}),
                        current,
                        ...(prerelease === undefined ? {} : { prerelease }),
                    };

                    try {
                        out.push({ expected: { ok: bumpVersion({ ...input, bump: bump as BumpLevel }) }, input });
                    } catch (error) {
                        out.push({ expected: { threw: codeOf(error) }, input });
                    }
                }
            }
        }
    }

    return out;
};

const satisfiesCases = (): Corpus["satisfies"] => {
    const versions = ["1.0.0", "1.1.0", "1.2.3", "2.0.0", "0.1.0", "0.1.1", "0.2.0", "0.0.5", "0.0.6", "1.0.0-alpha.0", "1.1.0-alpha.0", "2.0.0-rc.1", "0.5.0-beta.2", "1.2.3-alpha.0", "10.20.30", "1.0.0+build.1"];
    const ranges = [...RANGES, "workspace:workspace:*", "npm:a@npm:b@^1", "npm:", "npm:x@", "^1.0.0-alpha.0", ">=1.0.0-alpha.0 <1.0.0", ">=1.0.0 <1.2.0", "~1", "^0", "^0.0", "0.x", "<=1.1", ">=1.1.0-0", "=1.0.0"];
    const out: Corpus["satisfies"] = [];

    for (const version of versions) {
        for (const range of ranges) {
            out.push({ expected: satisfiesRange(version, range), range, version });
        }
    }

    return out;
};

const CHANNEL_PATTERNS: [string, ChannelConfig][] = [
    ["main", { tag: "latest" }],
    ["next", { mode: "version-pr", prerelease: "rc", tag: "next" }],
    ["alpha", { prerelease: "alpha", tag: "alpha" }],
    ["[0-9]*.x", { range: "match", tag: "branch-name" }],
    ["release/*", { tag: "release" }],
    ["feature/*", { prerelease: "beta", tag: "branch-name" }],
    ["*", { tag: "any" }],
    ["v?.x", { range: "1.x", tag: "legacy" }],
    ["{beta,gamma}", { prerelease: "beta", tag: "bg" }],
    ["hot*", { tag: "hot" }],
    ["1.x", { range: "match", tag: "1.x" }],
];

const channelCases = (): Corpus["channels"] => {
    const rng = mulberry32(SEED + 1);
    const branches = ["main", "next", "alpha", "beta", "1.x", "2.x", "10.4.x", "release/1.0", "feature/New_Thing", "feature/UPPER case", "hotfix", "v1.x", "gamma", "develop", "", "release/", "feature/a/b"];
    const out: Corpus["channels"] = [];

    for (let index = 0; index < 160; index += 1) {
        const chosen = CHANNEL_PATTERNS.filter(() => rng() < 0.5);

        if (index % 4 === 0) {
            chosen.reverse();
        }

        const branch = branches[index % branches.length]!;
        const channels = Object.fromEntries(chosen);
        let expected: Record<string, unknown> | null;

        try {
            const resolved = resolveChannel(branch, channels);

            expected = resolved === undefined ? null : { ...resolved };
        } catch (error) {
            expected = { threw: codeOf(error) };
        }

        out.push({ branch, channels: Object.entries(channels), expected });
    }

    return out;
};

const globCases = (): Corpus["globs"] => {
    const patterns = [
        "a",
        "@s/*",
        "@s/plugin-*",
        "p?",
        "[ab]",
        "{a,b}",
        "*",
        "pkg-*",
        "[a-c]",
        "@s/{core,util}",
        "?",
        "a*",
        "*b",
        "{a,}",
        "[!a]",
        "[^a]",
        "Co*",
        "app.*",
        "app.web",
        "@s/?ore",
        "*/*",
        "@*/*",
        "a/b",
        "a/*",
        "*/a",
        "{a,b}*",
        "{@s/core,tool}",
        "[0-9]*.x",
        "v?.x",
        "?.x",
        "*-*",
        "a-b",
        "a.b",
        "[a-z]*",
        "[A-Z]*",
        "{a,b,c}x",
        "x{a,b}",
        "{a,*}",
        "{?,ab}",
        "[ab][cd]",
        "a[b]c",
        "a+",
        "a|b",
        "a(b)",
        "@",
        "",
        "**",
        "a**",
        "**/a",
        "!a",
        "a!b",
        "{a}",
        "{}",
        "[]",
        "[a",
        "a]",
        "a}",
        "{a",
        String.raw`a\b`,
        "a?b?",
        "?*",
        "*?",
        "[a-]",
        "[-a]",
        "[a-c-e]",
        "{1..3}",
        "{a..c}",
        "a{b,c}d",
        "a{b,{c,d}}",
        "[!]",
        "[a-Z]",
        "[a.]",
        "[_a]",
        "[@s]",
        "[A-C]",
        "[0-9a]",
        "{a/b,c}",
        "{[ab],c}",
        "{a,b}{c,d}",
        "a,b",
        "a b",
        "a$",
        "^a",
        "a#b",
    ];
    const names = ["a", "b", "c", "ab", "abc", "ba", "@s/core", "@s/util", "@s/plugin-a", "@s/plugin-b", "tool", "pkg-1", "pkg_2", "Core", "core", "app.web", "app.", "a/b", "a/b/c", "a-b", "a.b", "a+", "a|b", "a(b)", "@", "1.x", "10.x", "v1.x", "x.x", "a1c", "aBc", "ax", "xa", "", "a/", "A", "B", "ac", "bd", "1.5", "a1", "@s/", "@s/x/y", "s", "_", "C", "0", "5", "a$", "^a", "a#b", "a,b", "a b", "ad", "bc", "c/b", "a."];
    const out: Corpus["globs"] = [];

    for (const pattern of patterns) {
        for (const name of names) {
            let expected: boolean | "threw";

            try {
                expected = zeptomatch(pattern, name);
            } catch {
                expected = "threw";
            }

            out.push({ expected, name, pattern });
        }
    }

    return out;
};

const preModeCases = (): Corpus["preMode"] => {
    const documents = [
        { mode: "pre", tag: "alpha", version: 1 },
        { enteredAt: "2026-05-22T14:00:00Z", initialVersions: { a: "1.0.0" }, mode: "pre", tag: "beta", version: 1 },
        { mode: "exit-pending", tag: "rc", version: 1 },
        { mode: "pre", tag: "", version: 1 },
        { mode: "pre", version: 1 },
        { mode: "pre", tag: 5, version: 1 },
        { mode: "other", tag: "alpha", version: 1 },
        { mode: "pre", tag: "alpha", version: 2 },
        { mode: "pre", tag: "alpha" },
        { mode: "pre", tag: "alpha.canary", version: 1 },
        { mode: "pre", tag: "alpha", version: "1" },
    ];
    const contents = [...documents.map((document) => JSON.stringify(document)), "", "{", "[]", "null", "1", "\"x\"", "{\"version\":1,\"mode\":\"pre\",\"tag\":\"alpha\"}\n", " {\"mode\":\"pre\",\"tag\":\"alpha\",\"version\":1} ", "{\"mode\":\"pre\",\"tag\":\"alpha\",\"version\":1.0}", "{\"mode\":\"pre\",\"tag\":\"alpha\",\"version\":1,\"version\":2}", "{\"mode\":\"pre\",\"tag\":\"alpha\",\"version\":1,\"1\":2}"];

    return contents.map((content) => {
        const expected = ((): Corpus["preMode"][number]["expected"] => {
            try {
                const parsed = JSON.parse(content) as { mode?: unknown; tag?: unknown; version?: unknown };

                if (parsed.version !== 1) {
                    return { threw: "STATE_FILE_CORRUPT" };
                }

                if (parsed.mode !== "pre" && parsed.mode !== "exit-pending") {
                    return { threw: "STATE_FILE_CORRUPT" };
                }

                if (typeof parsed.tag !== "string" || parsed.tag.length === 0) {
                    return { threw: "STATE_FILE_CORRUPT" };
                }

                return { ok: { mode: parsed.mode, tag: parsed.tag } };
            } catch (error) {
                return { threw: (error as Error).name === "SyntaxError" ? "STATE_FILE_CORRUPT" : `error:${(error as Error).name}` };
            }
        })();

        return { content, expected };
    });
};

/** Frontmatter variants around the edge of what the native reader accepts, answered by the real parser. */
const parseCases = (): ParseCase[] => {
    const keys = ["a", "pkg-a", "pkg_a", "@s/core", "\"@s/core\"", "'@s/core'", "\"a\"", "'a'", "Core", "a.b", "a/b", "g:a", "1", "\"1\"", "true", "null", "~", "-a", "_a", "\"_a\"", "@s/core", "a b", "\"a b\"", "a#b", "__proto__", "\"__proto__\"", "a'b", String.raw`"a\"b"`, "\"\"", "?", "? a", "a\tb", "é", "\"é\"", "<<", "*a", "&a", "!a", "%a", "|", ">", "{a}", "[a]", "a,b", "a:b", "yes", "No", "on", "off", "y", "n", "NaN", "a-", "a.", "a/"];
    const values = ["minor", "major", "patch", "none", "\"minor\"", "'patch'", "", "~", "null", "Minor", "minor # note", "minor#note", "minor ", " minor", "minor\t", "mino", "1", "true", "[minor]", "{bump: minor}", "|", ">", "&x minor", "*x", "!!str minor", String.raw`"min\u006For"`];
    const wrappers: [string, (frontmatter: string, body: string) => string][] = [
        ["lf", (frontmatter, body) => `---\n${frontmatter}\n---\n${body}`],
        ["crlf", (frontmatter, body) => `---\r\n${frontmatter.replaceAll("\n", "\r\n")}\r\n---\r\n${body}`],
        ["no trailing newline", (frontmatter, body) => `---\n${frontmatter}\n---${body}`],
        ["leading blank", (frontmatter, body) => `\n---\n${frontmatter}\n---\n${body}`],
        ["bom", (frontmatter, body) => `\uFEFF---\n${frontmatter}\n---\n${body}`],
        ["trailing spaces on the fence", (frontmatter, body) => `---  \n${frontmatter}\n---\n${body}`],
    ];
    const out: ParseCase[] = [];
    const add = (name: string, content: string): void => {
        let expected: ParseCase["expected"];

        try {
            const file = parseChangeFile(content, "x.md");
            const { payload } = file;

            expected = {
                ok:
                    "bumps" in payload
                        ? { bumps: Object.entries(payload.bumps) }
                        : { bump: payload.bump, ...(payload.cascade ? { cascade: Object.entries(payload.cascade) } : {}), package: payload.package, ...(payload.releaseAs === undefined ? {} : { releaseAs: payload.releaseAs }), ...(payload.replay === undefined ? {} : { replay: payload.replay }) },
            };
        } catch (error) {
            expected = { threw: codeOf(error) };
        }

        out.push({ content, expected, name, source: "generated" });
    };

    for (const key of keys) {
        add(`key ${JSON.stringify(key)}`, `---\n${key}: minor\n---\nBody\n`);
    }

    for (const value of values) {
        add(`value ${JSON.stringify(value)}`, `---\na: ${value}\n---\nBody\n`);
    }

    for (const [label, wrap] of wrappers) {
        add(`wrapper ${label}`, wrap("a: minor\nb: patch", "Body\n"));
        add(`wrapper ${label}, empty`, wrap("", "Body\n"));
        add(`wrapper ${label}, nested`, wrap("a:\n  bump: minor", "Body\n"));
    }

    const documents = [
        "",
        " ",
        "\n\n",
        "# only a comment",
        "a: minor\n# trailing comment",
        "# lead\na: minor",
        "a: minor\n\nb: patch",
        "a: minor\n  \nb: patch",
        "a: minor\na: patch",
        "a: minor\nb: patch\nc: major\nd: none",
        "b: patch\na: minor",
        "  a: minor",
        "a:  minor",
        "a :minor",
        "a : minor",
        "a:minor",
        "a: minor\n b: patch",
        "- a",
        "[a]",
        "a",
        "{}",
        "{a: minor}",
        "a: minor\n---\nb: patch",
        "---",
        "a: minor\n...",
        "%YAML 1.2\n---\na: minor",
        "\"a\": minor\n'b': patch",
        "a: minor\n\tb: patch",
        "\ta: minor",
        "a: minor\r\nb: patch",
        "a: minor # why",
        "a: \"minor\" # why",
        "? a\n: minor",
        "a: !!str minor",
        "a: &x minor\nb: *x",
        "<<: {a: minor}",
        "a: minor\nb:",
        "a:\nb: minor",
        "a:\n  bump: minor\n  cascade:\n    \"@s/*\": patch",
        "a:\n  bump: major\n  releaseAs: 2.0.0",
        "a:\n  replay:\n    - \"b@2.0.0\"",
        "a:\n  bump: minor\n  replay:\n    - \"b@2.0.0\"",
        "a:\n  bump: wrong",
        "a:\n  bump: minor\nb: patch",
        "a: minor\nb:\n  bump: patch",
    ];

    for (const [index, document] of documents.entries()) {
        add(`document #${index}: ${JSON.stringify(document)}`, `---\n${document}\n---\nBody\n`);
    }

    for (const body of ["", "text", "## heading\n", "# H\n### h", "pr: 42\ncommit: abc\nauthor: me\n\nBody", "```\n# no\n```\n## yes"]) {
        add(`implicit with body ${JSON.stringify(body)}`, `---\na:\n---\n${body}`);
        add(`explicit with body ${JSON.stringify(body)}`, `---\na: minor\n---\n${body}`);
    }

    for (const content of ["", "no frontmatter", "---\na: minor", "--\na: minor\n--\n", "---a: minor\n---\n", "---\n---\nBody", "---\n\n---\nBody", "---\na: minor\n---\n---\nb: patch\n---\n", "----\na: minor\n----\n", "---\na: minor\n----\nbody", "---\na: minor\n---body"]) {
        add(`shape ${JSON.stringify(content)}`, content);
    }

    return out;
};

export const generateCorpusSections = (): Pick<Corpus, "bump" | "channels" | "globs" | "preMode" | "satisfies"> & { generatedParse: ParseCase[]; generatedPlans: PlanCase[] } => {
    return {
        bump: bumpCases(),
        channels: channelCases(),
        generatedParse: parseCases(),
        generatedPlans: [...specialPlans(), ...generatePlans(2000)],
        globs: globCases(),
        preMode: preModeCases(),
        satisfies: satisfiesCases(),
    };
};

/** One element per line, so a change to one case shows as one changed line. */
export const renderCorpus = (corpus: Corpus): string => {
    const sections = Object.entries(corpus).map(([key, value]) => `  ${JSON.stringify(key)}: [\n${(value as unknown[]).map((entry) => `    ${JSON.stringify(entry)}`).join(",\n")}\n  ]`);

    return `{\n  "version": 1,\n${sections.join(",\n")}\n}\n`;
};
