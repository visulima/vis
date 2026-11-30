import { existsSync } from "node:fs";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS } from "./colour-environments";
import { ToolSuite, unlock, VIS_CONFIG_MODULE, workspace } from "./migrate-tool-parity-harness";
import type { Files } from "./workspace-parity-harness";
import { binary, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis migrate nano-staged` shares its flow with `vis migrate lint-staged` (`native/cli/src/migrate/staged.rs`), and
 * `migrate-lint-staged-parity.test.ts` pins every shape of that flow. This suite pins what is the tool's own: the key of
 * `package.json`, the names of the config files, the `.nanostagedrc` that is JSON only when it parses, the hook pattern and
 * the messages, each against the Node handler (`src/commands/migrate/nano-staged.ts`).
 */

const suite = new ToolSuite("nano-staged");
const { expectDelegation, expectParity } = { expectDelegation: suite.expectDelegation.bind(suite), expectParity: suite.expectParity.bind(suite) };

const APPLY = ["--yes"];
const DRY = ["--dry-run"];
const RUNS: string[][] = [DRY, APPLY, []];

const CONFIG = { "*.md": "prettier --write", "*.ts": ["eslint --fix", "prettier --write"] };

const configured = (extra: Files = {}, manifest: Record<string, unknown> = {}, config: unknown = CONFIG): Files => workspace(extra, { "nano-staged": config, ...manifest });

const hook = (body: string): string => `#!/bin/sh\n${body}`;

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis migrate nano-staged: native vs Node", () => {
    beforeAll(() => {
        suite.harness.setup("vis-migrate-nano-staged-parity-");
    });

    afterAll(() => {
        unlock();
        suite.harness.teardown();
    });

    it.each(RUNS)("says so and writes nothing in a workspace with nothing to migrate (%j)", (...args: string[]) => {
        expect.hasAssertions();

        const result = expectParity(workspace({}, { "lint-staged": { "*": "x" } }), args);

        expect(result.stdout).toContain("No nano-staged configuration found");
    });

    it.each(RUNS)("inlines the package.json block into a new vis.config.ts (%j)", (...args: string[]) => {
        expect.hasAssertions();

        const result = expectParity(configured({}, { devDependencies: { "lint-staged": "1", "nano-staged": "^0.8.0" } }), args);

        expect(result.stdout).toContain("Migrating nano-staged");
    });

    it("removes the dependency from both buckets and counts it once", () => {
        expect.hasAssertions();

        const result = expectParity(configured({}, { dependencies: { "nano-staged": "1" }, devDependencies: { "nano-staged": "1" } }), APPLY);

        expect(result.stdout).toContain("Packages removed: 1");
        expect(result.stdout).toContain("Lint-staged configs inlined: 1");
        expect(result.stdout).toContain("Staged configs merged into vis.config.ts: 1");
    });

    it.each([[".nano-staged.json"], [".nanostagedrc"]])("inlines %s, removes it and counts its backup", (name: string) => {
        expect.hasAssertions();

        const files = workspace({ [name]: JSON.stringify(CONFIG) }, { devDependencies: { "nano-staged": "1" } });

        for (const args of RUNS) {
            expectParity(files, args);
        }

        const result = expectParity(files, APPLY);

        expect(result.stdout).toContain("Config files removed: 1");
        expect(Object.keys(result.modes)).toContain(`${name}.bak`);
    });

    it.each([[".nano-staged.mjs"], [".nano-staged.cjs"], [".nano-staged.js"], ["nano-staged.config.mjs"], ["nano-staged.config.cjs"], ["nano-staged.config.js"], ["nano-staged.config.mts"], ["nano-staged.config.cts"], ["nano-staged.config.ts"]])("names %s as one that cannot be auto-migrated", (name: string) => {
        expect.hasAssertions();

        for (const args of RUNS) {
            const result = expectParity(workspace({ [name]: "export default {};\n" }), args);

            expect(result.stderr).toContain(`${name} cannot be auto-migrated`);
        }
    });

    it("removes every config file that exists, in order, and names the non-JSON one", () => {
        expect.hasAssertions();

        const rc = JSON.stringify(CONFIG);
        const result = expectParity(workspace({ ".nano-staged.cjs": "module.exports = {};\n", ".nano-staged.json": rc, ".nanostagedrc": rc, "nano-staged.config.ts": "export default {};\n" }), APPLY);

        expect(result.stdout).toContain("Config files removed: 4");
        expect(result.stderr).toContain("Non-JSON nano-staged config found");
    });

    it("does not read the config files of lint-staged", () => {
        expect.hasAssertions();

        const result = expectParity(workspace({ ".lintstagedrc.json": JSON.stringify(CONFIG) }), APPLY);

        expect(result.stdout).toContain("No nano-staged configuration found");
    });

    it("hands over a .nanostagedrc that is not JSON, and a JSON file that is no object", () => {
        expect.hasAssertions();

        expectDelegation(workspace({ ".nanostagedrc": "'*.ts': eslint\n" }), APPLY);
        expectDelegation(workspace({ ".nano-staged.json": "[1]" }), APPLY);
        expectDelegation(configured({}, {}, "eslint"), APPLY);
        expectDelegation(configured({}, {}, ["eslint"]), DRY);
    });

    it("hands over a .nanostagedrc that is YAML next to a package.json key, where Node warns and goes on", () => {
        expect.hasAssertions();

        expectDelegation(configured({ ".nanostagedrc": "x: 1\n" }), APPLY);
        expectDelegation(configured({ ".nanostagedrc": "x: 1\n" }), DRY);
    });

    it("takes the first config file of the loader's order when two exist", () => {
        expect.hasAssertions();

        for (const args of RUNS) {
            expectParity(configured({ ...VIS_CONFIG_MODULE, "vis.config.mjs": "export default { b: 2 };\n", "vis.config.mts": "export default { a: 1 };\n" }), args);
        }
    });

    it("warns about an empty configuration and removes nothing", () => {
        expect.hasAssertions();

        const result = expectParity(configured({}, { devDependencies: { "nano-staged": "1" } }, {}), APPLY);

        expect(result.stderr).toContain("nano-staged config is empty — skipping");
    });

    it("skips the merge and still cleans up when vis.config.ts has a staged key", () => {
        expect.hasAssertions();

        for (const args of RUNS) {
            const result = expectParity(configured({ ".husky/pre-commit": hook("nano-staged\n"), "vis.config.ts": "export default { staged: {} };\n" }, { devDependencies: { "nano-staged": "1" } }), args, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.stderr).toContain("skipping nano-staged merge");
        }
    });

    it.each([
        ["export default {};\n"],
        ["export default {\n    cache: true,\n};\n"],
        ['import { defineConfig } from "@visulima/vis/config";\n\nexport default defineConfig({\n    cache: true,\n});\n'],
        ["export default /* the config */ { a: 1 };\n"],
    ])("splices the block into %j", (text: string) => {
        expect.hasAssertions();

        for (const args of RUNS) {
            expectParity(configured({ ...VIS_CONFIG_MODULE, "vis.config.ts": text }, { devDependencies: { "nano-staged": "1" } }), args);
        }
    });

    it("hands over a block with a dollar where it is spliced into a file", () => {
        expect.hasAssertions();

        expectDelegation(configured({ "vis.config.ts": "export default {};\n" }, {}, { "*.ts": "echo $$" }), APPLY);
    });

    it.each([
        ["a runner and the tool", "pnpm exec nano-staged\n"],
        ["every runner", "yarn run nano-staged --quiet\nnpm exec nano-staged\nbunx nano-staged\nbun x nano-staged\n"],
        ["an environment prefix", "CI=1 NODE_OPTIONS=--max-old-space-size=4096 npx nano-staged --diff\n"],
        ["the tool alone", "nano-staged\n"],
        ["indentation and Windows line endings", "    \tnpx nano-staged\r\nnpm test\r\n"],
        ["two runs, of which only the first is rewritten", "npx nano-staged\nnpx nano-staged --second\n"],
        ["a word that merely contains the tool", "npx nano-staged2\nnano_staged\nnpx lint-staged\n"],
        ["a hook that already runs vis staged", "vis staged\nnpx nano-staged\n"],
    ])("rewrites a hook with %s as the handler does", (_label: string, body: string) => {
        expect.hasAssertions();

        for (const name of [".husky/pre-commit", ".vis/hooks/pre-commit"]) {
            for (const args of RUNS) {
                expectParity(configured({ [name]: hook(body) }, { devDependencies: { "nano-staged": "1" } }), args, { modes: { [name]: 0o755 } });
            }
        }
    });

    it.each(["pnpm", "pnpm exec", "npx", "yarn", "yarn run", "npm exec", "npm run", "bunx", "bun run", "bun x", "pnpm  exec"])("rewrites a hook whose first line runs the tool through `%s`", (runner: string) => {
        expect.hasAssertions();

        for (const args of [DRY, APPLY]) {
            expectParity(
                configured({ ".husky/pre-commit": hook(`${runner} nano-staged\n`) }, { devDependencies: { "nano-staged": "1" } }),
                args,
                { modes: { ".husky/pre-commit": 0o755 } },
            );
        }
    });

    it("hands over a hook that names the tool next to non-ASCII text", () => {
        expect.hasAssertions();

        expectDelegation(configured({ ".husky/pre-commit": hook("echo café\nnpx nano-staged\n") }), APPLY);
    });

    it.each([["--force"], ["--dry-run", "--dry-run"], ["--yes", "-y"], ["extra"], ["--"]])("hands over `vis migrate nano-staged %s`", (...args: string[]) => {
        expect.hasAssertions();

        expectDelegation(configured(), args);
    });

    it.each(COLOUR_ENVIRONMENTS)("prints the same bytes with %j", (environment: Record<string, string>) => {
        expect.hasAssertions();

        expectParity(configured({ ".husky/pre-commit": hook("nano-staged\n") }, { devDependencies: { "nano-staged": "1" } }), APPLY, { modes: { ".husky/pre-commit": 0o755 } }, environment);
    });

    it("hands a run outside CI to Node", () => {
        expect.hasAssertions();

        expectDelegation(configured(), APPLY, {}, {}, false);
    });
});
