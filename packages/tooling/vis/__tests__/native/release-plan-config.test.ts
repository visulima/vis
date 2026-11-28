import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import ts from "typescript";
import { afterAll, describe, expect, it, vi } from "vitest";

import type { CaseInput } from "../../scripts/release-plan-capture";
import { runPlan } from "../../scripts/release-plan-corpus";
import { RELEASE_KEY_CLASSES, renderReleasePlanConfig } from "../../scripts/release-plan-tables";

/**
 * The native release plan reads a fixed set of `release` keys (`native/cli/src/release-plan-config.json`, generated from
 * `scripts/release-plan-tables.ts`). Two tests guard it: a key of `VisReleaseConfig` that is in no class fails the build
 * until someone classifies it, and so does a key the TypeScript plan is seen reading that is classified as never read.
 * `VIS_UPDATE_RELEASE_PLAN_CONFIG=1 pnpm exec vitest run __tests__/native/release-plan-config.test.ts` rewrites the file.
 */

const read = vi.hoisted(() => {
    return { config: {}, keys: new Set<string>() };
});

/** The merged config of `buildContext`, behind a Proxy that records the keys read. */
vi.mock(import("../../src/release/core/orchestrator/context-config"), async () => {
    const { DEFAULT_CONFIG } = await import("../../src/release/config");

    return {
        loadReleaseConfig: async () =>
            new Proxy(
                { ...DEFAULT_CONFIG, ...read.config },
                {
                    get: (target, key, receiver) => {
                        if (typeof key === "string") {
                            read.keys.add(key);
                        }

                        return Reflect.get(target, key, receiver);
                    },
                },
            ),
    };
});

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const configPath = join(packageRoot, "native", "cli", "src", "release-plan-config.json");
const corpusPath = join(packageRoot, "native", "cli", "src", "release-plan-corpus.json");

const classOf = (key: string): string[] => [
    ...(key in RELEASE_KEY_CLASSES.implemented ? ["implemented"] : []),
    ...(key in RELEASE_KEY_CLASSES.notImplemented ? ["notImplemented"] : []),
    ...(RELEASE_KEY_CLASSES.neverRead.includes(key) ? ["neverRead"] : []),
];

/** The property names of `interface VisReleaseConfig`, read from the source so a new key shows up here by itself. */
const releaseConfigKeys = (): string[] => {
    const path = join(packageRoot, "src", "release", "types.ts");
    const source = ts.createSourceFile(path, readFileSync(path, "utf8"), ts.ScriptTarget.Latest, true);
    const keys: string[] = [];

    source.forEachChild((node) => {
        if (ts.isInterfaceDeclaration(node) && node.name.text === "VisReleaseConfig") {
            expect(node.heritageClauses).toBeUndefined();

            for (const member of node.members) {
                if (ts.isPropertySignature(member)) {
                    keys.push(member.name.getText(source).replaceAll(/^["']|["']$/g, ""));
                }
            }
        }
    });

    return keys;
};

describe("native release plan key rule", () => {
    it.runIf(process.env["VIS_UPDATE_RELEASE_PLAN_CONFIG"] === "1")("regenerates the file when asked to", () => {
        expect.assertions(1);

        writeFileSync(configPath, renderReleasePlanConfig());

        expect(readFileSync(configPath, "utf8")).toBe(renderReleasePlanConfig());
    });

    it("matches the table in scripts/release-plan-tables.ts byte for byte", () => {
        expect.assertions(1);

        expect(readFileSync(configPath, "utf8")).toBe(renderReleasePlanConfig());
    });

    it("puts every key of VisReleaseConfig in exactly one class, and names no key that does not exist", () => {
        expect.assertions(4);

        const keys = releaseConfigKeys();

        expect(keys.length).toBeGreaterThan(60);
        expect(keys.filter((key) => classOf(key).length !== 1)).toStrictEqual([]);

        const classified = [...Object.keys(RELEASE_KEY_CLASSES.implemented), ...Object.keys(RELEASE_KEY_CLASSES.notImplemented), ...RELEASE_KEY_CLASSES.neverRead];

        expect(classified.filter((key) => !keys.includes(key))).toStrictEqual([]);
    });

    describe("keys the TypeScript plan reads", () => {
        const seen = new Set<string>();
        const roots: string[] = [];

        afterAll(() => {
            for (const root of roots) {
                rmSync(root, { force: true, recursive: true });
            }
        });

        it("are never in class 3 or in no class, over the corpus and the unit-test cases", () => {
            expect.assertions(3);

            const corpus = JSON.parse(readFileSync(corpusPath, "utf8")) as { plans: { input: CaseInput }[] };

            for (const { input } of corpus.plans) {
                runPlan(
                    input,
                    (config) =>
                        new Proxy(config, {
                            get: (target, key, receiver) => {
                                if (typeof key === "string") {
                                    seen.add(key);
                                }

                                return Reflect.get(target, key, receiver);
                            },
                        }),
                );
            }

            // `fixed` and `linked` are only read when set, `bumpDevDependencies` on a devDependency edge: the corpus reaches them.
            expect([...seen].toSorted()).toStrictEqual(["bumpDevDependencies", "dependencyBumpRules", "fixed", "linked", "updateInternalDependencies"]);
            expect([...seen].filter((key) => classOf(key)[0] !== "implemented")).toStrictEqual([]);
            expect(corpus.plans.length).toBeGreaterThan(2000);
        });

        it("are never in class 3 or in no class, over the context the plan commands build", async () => {
            expect.assertions(3);

            const { buildContext } = await import("../../src/release/core/orchestrator/context");
            const cwd = mkdtempSync(join(tmpdir(), "vis-release-keys-"));

            roots.push(cwd);
            writeFileSync(join(cwd, "package.json"), JSON.stringify({ name: "root", packageManager: "pnpm@11.28.2", private: true }));
            writeFileSync(join(cwd, "pnpm-workspace.yaml"), "packages:\n  - packages/*\n");

            for (const name of ["a", "b"]) {
                mkdirSync(join(cwd, "packages", name), { recursive: true });
                writeFileSync(join(cwd, "packages", name, "package.json"), JSON.stringify({ dependencies: name === "b" ? { a: "^1.0.0" } : {}, name, version: "1.0.0" }));
            }

            mkdirSync(join(cwd, ".vis", "release"), { recursive: true });
            writeFileSync(join(cwd, ".vis", "release", "x.md"), "---\na: minor\n---\nBody\n");

            const git = (...args: string[]): void => {
                execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", ...args], { cwd, stdio: "ignore" });
            };

            git("init", "-q", "-b", "main");
            git("add", "-A");
            git("commit", "-q", "-m", "init");

            // The values that switch on the reads that depend on a value: a channel, a resolver, a catalog, every ecosystem.
            const discoverAll = { cargo: { discover: true }, composer: { discover: true }, dart: { discover: true }, gem: { discover: true }, go: { discover: true }, gradle: { discover: true }, hex: { discover: true }, maven: { discover: true }, nuget: { discover: true }, python: { discover: true }, swift: { discover: true }, zig: { discover: true } };
            const variants: [Record<string, unknown>, { skipRegistryLookup: boolean }][] = [
                [{ defaultManaged: true }, { skipRegistryLookup: true }],
                [{ channels: { main: { prerelease: "alpha", tag: "latest" } }, defaultManaged: true }, { skipRegistryLookup: true }],
                [{ defaultManaged: true }, { skipRegistryLookup: false }],
                [{ currentVersionResolver: "git-tag", defaultManaged: true }, { skipRegistryLookup: false }],
                [{ currentVersionResolver: "registry", defaultManaged: true }, { skipRegistryLookup: false }],
                [{ defaultManaged: true, detectCatalogChanges: true }, { skipRegistryLookup: true }],
                [{ defaultManaged: true, ...discoverAll }, { skipRegistryLookup: true }],
            ];

            const context = new Set<string>();

            for (const [config, options] of variants) {
                read.config = { acknowledgeUnstable: true, ...config };
                read.keys.clear();

                try {
                    await buildContext({ cwd, readOnly: true, ...options });
                } catch {
                    // A variant that fails after reading its keys has still read them.
                }

                for (const key of read.keys) {
                    context.add(key);
                }
            }

            // `then` is the `await` of a Proxy; everything else is a key.
            context.delete("then");

            expect(context.size).toBeGreaterThan(20);
            expect([...context].filter((key) => classOf(key)[0] === "neverRead" || classOf(key).length === 0)).toStrictEqual([]);
            expect(["channels", "publish", "releaseTagPattern"].filter((key) => !context.has(key))).toStrictEqual([]);
        });
    });
});
