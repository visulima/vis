import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import { expandAffected } from "../../src/affected";
import { parsePnpmLockfile, parseYarnLockfile } from "../../src/lockfile-hasher";
import type { NativeBindings } from "../../src/native-binding";
import { loadNativeBindings } from "../../src/native-binding";
import type { AffectedScope, ProjectConfiguration, ProjectGraph } from "../../src/types";
import {
    legacyExpandAffected,
    legacyExtractSpecifiers,
    legacyFindProjectForFile,
    legacyParsePnpmLockfile,
    legacyParseYarnLockfile,
} from "./fixtures/legacy-scanners";

const WORKSPACE_ROOT = fileURLToPath(new URL("../../../../../", import.meta.url));

/** A small deterministic PRNG (Park–Miller), so a failing seed reproduces. */
const random = (seed: number): (() => number) => {
    let state = (seed * 7919 + 104_729) % 2_147_483_647;

    return () => {
        state = (state * 48_271) % 2_147_483_647;

        return state / 2_147_483_647;
    };
};

/** Text made of the tokens the expressions look for, separators JavaScript and Rust could disagree on included. */
const fuzz = (seed: number, tokens: ReadonlyArray<string>): string => {
    const next = random(seed);

    return Array.from({ length: 5 + Math.floor(next() * 60) }, () => tokens[Math.floor(next() * tokens.length)]).join("");
};

const LOCKFILE_TOKENS = [
    "\n",
    "\r\n",
    "\r",
    "\u2028",
    "\uFEFF",
    "\u00A0",
    " ",
    "  ",
    "    ",
    "\t",
    "'",
    "\"",
    "@",
    "/",
    ":",
    "(",
    ")",
    "@scope",
    "lodash",
    "name",
    "1.2.3",
    "4.17.21",
    "0",
    "specifier: ^1.0.0",
    "version: ",
    "version ",
    "version:",
    "npm:^4.0.0",
    "packages:",
    "importers:",
    "dependencies:",
    "(react@18.0.0)",
    "٣",
];

const SOURCE_TOKENS = [
    "\n",
    "\r\n",
    " ",
    "\u2028",
    "\uFEFF",
    "\u00A0",
    ";",
    "'",
    "\"",
    "`",
    "(",
    ")",
    "{",
    "}",
    "import",
    "export",
    "type",
    "from",
    "require",
    "*",
    "//",
    "/*",
    "*/",
    "http:",
    "x",
    "é",
    "_import",
    "./a",
    "@s/p",
    "lodash",
    " as ",
];

const nativeExtract = async (sources: string[]): Promise<unknown[]> => {
    const directory = mkdtempSync(join(tmpdir(), "scanners-parity-"));

    try {
        const paths = sources.map((source, index) => {
            const path = join(directory, `${index}.ts`);

            writeFileSync(path, source);

            return path;
        });

        return await (loadNativeBindings() as NativeBindings).extractImportSpecifiers(paths);
    } finally {
        rmSync(directory, { force: true, recursive: true });
    }
};

const sourceFiles = (directory: string): string[] =>
    readdirSync(directory, { recursive: true, withFileTypes: true })
        .filter((entry) => entry.isFile() && /\.[cm]?tsx?$/.test(entry.name))
        .map((entry) => join(entry.parentPath, entry.name));

describe("native scanner parity with the TypeScript implementations", () => {
    const realPnpmLock = readFileSync(join(WORKSPACE_ROOT, "pnpm-lock.yaml"), "utf8");

    it("parses real and generated pnpm lockfiles the same way", () => {
        expect.hasAssertions();

        const packagesOnly = realPnpmLock.slice(realPnpmLock.indexOf("\npackages:"));
        const inputs = [realPnpmLock, realPnpmLock.replaceAll("\n", "\r\n"), packagesOnly, packagesOnly.replaceAll("\n", "\r\n")];

        for (const [index, content] of inputs.entries()) {
            const native = parsePnpmLockfile(content);

            expect({ index, versions: [...native] }).toStrictEqual({ index, versions: [...legacyParsePnpmLockfile(content)] });

            if (index < 3) {
                expect(native.size).toBeGreaterThan(100);
            }
        }

        for (let seed = 1; seed <= 3000; seed += 1) {
            const content = fuzz(seed, LOCKFILE_TOKENS);

            expect({ content, versions: [...parsePnpmLockfile(content)] }).toStrictEqual({ content, versions: [...legacyParsePnpmLockfile(content)] });
        }
    });

    it("parses real and generated yarn lockfiles the same way", () => {
        expect.hasAssertions();

        const pnpmVersions = [...legacyParsePnpmLockfile(realPnpmLock)];
        const classic = pnpmVersions.map(([name, version]) => `"${name}@^${version}":\n  version "${version}"\n  resolved "https://x/${name}"\n`).join("\n");
        const berry = pnpmVersions.map(([name, version]) => `"${name}@npm:^${version}":\n  version: ${version}\n  resolution: "${name}@npm:${version}"\n`).join("\n");
        const inputs = [classic, berry, classic.replaceAll("\n", "\r\n"), berry.replaceAll("\n", "\r\n")];

        for (const directory of ["uri-js@4.4.1/node_modules/uri-js", "combined-stream@1.0.8/node_modules/combined-stream"]) {
            try {
                inputs.push(readFileSync(join(WORKSPACE_ROOT, "node_modules", ".pnpm", directory, "yarn.lock"), "utf8"));
            } catch {
                // Not installed here; the generated lockfiles still cover both formats.
            }
        }

        for (const [index, content] of inputs.entries()) {
            const native = parseYarnLockfile(content);

            expect({ index, versions: [...native] }).toStrictEqual({ index, versions: [...legacyParseYarnLockfile(content)] });
            expect(native.size).toBeGreaterThan(0);
        }

        for (let seed = 1; seed <= 3000; seed += 1) {
            const content = fuzz(seed, LOCKFILE_TOKENS);

            expect({ content, versions: [...parseYarnLockfile(content)] }).toStrictEqual({ content, versions: [...legacyParseYarnLockfile(content)] });
        }
    });

    it("extracts the same import specifiers from real and generated sources", async () => {
        expect.hasAssertions();

        const real = [...sourceFiles(join(WORKSPACE_ROOT, "packages", "tooling", "task-runner", "src")), ...sourceFiles(join(WORKSPACE_ROOT, "packages", "tooling", "vis", "src"))].map(
            (path) => readFileSync(path, "utf8"),
        );
        const generated = Array.from({ length: 3000 }, (_, index) => fuzz(index + 1, SOURCE_TOKENS));
        const sources = [...real, ...generated];
        const native = await nativeExtract(sources);
        let specifiers = 0;

        for (const [index, source] of sources.entries()) {
            const expected = legacyExtractSpecifiers(source);

            specifiers += expected.length;

            expect({ index, source, specifiers: native[index] }).toStrictEqual({ index, source, specifiers: expected });
        }

        expect(real.length).toBeGreaterThan(100);
        expect(specifiers).toBeGreaterThan(1000);
    });

    it("maps changed files to projects and expands them the same way", () => {
        expect.hasAssertions();

        const scopes: AffectedScope[] = ["none", "direct", "deep"];
        const names = ["root", "app", "lib", "core", "nested", "tool", "x"];
        const rootChoices = ["", ".", "packages/app", "packages/lib", "packages/app/nested", "packages/app/", "tools", "packages"];

        for (let seed = 1; seed <= 500; seed += 1) {
            const next = random(seed);
            const pick = <T>(items: ReadonlyArray<T>): T => items[Math.floor(next() * items.length)] as T;
            const projects: Record<string, ProjectConfiguration> = {};

            for (const name of names) {
                if (next() < 0.8) {
                    projects[name] = { name, root: pick(rootChoices) } as ProjectConfiguration;
                }
            }

            const files = Array.from({ length: 12 }, () => [pick(["packages", "tools", "x", ""]), pick(["app", "lib", "app/nested", "", "application"]), pick(["a.ts", "", "nested/b.ts"])].filter(Boolean).join("/"));
            const dependencies: ProjectGraph["dependencies"] = {};

            for (const name of names) {
                dependencies[name] = names.filter(() => next() < 0.3).map((target) => { return { source: name, target, type: "static" }; });
            }

            const changed = new Set(names.filter(() => next() < 0.3));
            const options = { downstream: pick(scopes), upstream: pick(scopes) };
            const owners = (loadNativeBindings() as NativeBindings).classifyChangedFiles(
                files,
                Object.keys(projects),
                Object.values(projects).map((config) => config.root),
                [],
                [],
            );

            expect({ owners: owners.map((owner) => owner.projects[0]), seed }).toStrictEqual({ owners: files.map((file) => legacyFindProjectForFile(file, projects)), seed });

            const graph = { dependencies, nodes: {} };
            const toArrays = (result: ReturnType<typeof expandAffected>) => {
                return { affected: [...result.affected], downstream: [...result.downstream], upstream: [...result.upstream] };
            };

            expect({ seed, ...toArrays(expandAffected(changed, graph, options)) }).toStrictEqual({ seed, ...toArrays(legacyExpandAffected(changed, graph, options)) });
        }
    });
});
