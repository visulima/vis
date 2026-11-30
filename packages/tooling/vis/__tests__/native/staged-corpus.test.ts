import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import { CONFIG_CASES, generateCorpus, HOOK_CASES, renderCorpus } from "../../scripts/staged-corpus";

/**
 * The native `vis migrate lint-staged` and `vis migrate nano-staged` (`native/cli/src/migrate/staged.rs`) are checked against
 * `native/cli/src/staged-corpus.json`: the hooks and `vis.config` files, and the text the TypeScript handlers leave for them
 * (see `scripts/staged-corpus.ts`). This file rebuilds the corpus and fails when the committed file differs. A change to the
 * stale-invocation patterns, `rewritePreCommitHook`, `insertStagedIntoVisConfig` or the `staged` key test fails here until the
 * file is regenerated: `VIS_UPDATE_STAGED_CORPUS=1 pnpm exec vitest run __tests__/native/staged-corpus.test.ts`.
 */

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const corpusPath = join(packageRoot, "native", "cli", "src", "staged-corpus.json");

describe("native staged corpus", () => {
    it.runIf(process.env["VIS_UPDATE_STAGED_CORPUS"] === "1")("regenerates the file when asked to", () => {
        expect.assertions(1);

        writeFileSync(corpusPath, renderCorpus(generateCorpus()));

        expect(readFileSync(corpusPath, "utf8")).toBe(renderCorpus(generateCorpus()));
    });

    it("matches the TypeScript implementation byte for byte", () => {
        expect.assertions(1);

        expect(readFileSync(corpusPath, "utf8")).toBe(renderCorpus(generateCorpus()));
    });

    it("holds the cases of every shape the native side answers or hands over", () => {
        expect.assertions(13);

        const { configs, hooks } = generateCorpus();

        expect(hooks).toHaveLength(HOOK_CASES);
        expect(configs).toHaveLength(CONFIG_CASES);
        expect(hooks.filter((entry) => entry.output !== null && !entry.odd).length).toBeGreaterThan(300);
        expect(hooks.filter((entry) => entry.output === null && !entry.odd).length).toBeGreaterThan(300);
        expect(hooks.filter((entry) => entry.odd).length).toBeGreaterThan(10);
        expect(hooks.filter((entry) => entry.tool === "nano-staged" && entry.output !== null).length).toBeGreaterThan(100);
        expect(hooks.filter((entry) => entry.input.includes("\r\n") && entry.output !== null).length).toBeGreaterThan(10);
        expect(configs.filter((entry) => entry.output !== null && !entry.odd).length).toBeGreaterThan(200);
        expect(configs.filter((entry) => entry.output === null).length).toBeGreaterThan(20);
        expect(configs.filter((entry) => entry.hasStaged).length).toBeGreaterThan(20);
        expect(configs.filter((entry) => entry.odd).length).toBeGreaterThan(10);
        expect(configs.filter((entry) => entry.input.includes("defineConfig({") && entry.output !== null).length).toBeGreaterThan(50);
        expect(configs.filter((entry) => entry.input.includes("export") && !entry.input.includes("defineConfig({") && entry.output !== null).length).toBeGreaterThan(50);
    });
});
