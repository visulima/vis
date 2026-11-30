import { existsSync } from "node:fs";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS, DELEGATED_COLOUR_ENVIRONMENTS } from "./colour-environments";
import { fixture, isRoot, rawManifest, ToolSuite, unlock, VIS_CONFIG_MODULE, workspace } from "./migrate-tool-parity-harness";
import type { Files } from "./workspace-parity-harness";
import { binary, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis migrate lint-staged` exists twice: the Node handler (`src/commands/migrate/lint-staged.ts`) and the native one
 * (`native/cli/src/migrate/staged.rs` with `lint_staged.rs`), the dry run and the apply together. The flow inlines a JSON
 * lint-staged configuration as a `staged` block of the `vis.config.*` of the root, removes the key, the dependency and the config
 * files, and rewrites the first line of a pre-commit hook that runs the tool. It writes `package.json`, the config and the hook
 * with `node:fs`, so those files keep their inode and their mode, and it takes their `.bak` without telling the report, so only
 * the config files it removes are counted in the summary. Every run compares the output, the exit status, every file with its
 * bytes and its mode, and the directories. What the native side cannot reproduce exactly is handed to Node before anything is
 * written.
 */

const suite = new ToolSuite("lint-staged");
const { expectDelegation, expectParity } = { expectDelegation: suite.expectDelegation.bind(suite), expectParity: suite.expectParity.bind(suite) };

const APPLY = ["--yes"];
const DRY = ["--dry-run"];

/** The shapes of a run that every case is checked in: the dry run, and the apply with and without `--yes`. */
const RUNS: [string[]][] = [[DRY], [APPLY], [[]]];

const CONFIG = { "*.md": "prettier --write", "*.ts": ["eslint --fix", "prettier --write"] };

/** A workspace whose root `package.json` carries a lint-staged block. */
const configured = (extra: Files = {}, manifest: Record<string, unknown> = {}, config: unknown = CONFIG): Files => workspace(extra, { "lint-staged": config, ...manifest });

/** A hook file with the standard shebang. */
const hook = (body: string): string => `#!/bin/sh\n${body}`;

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis migrate lint-staged: native vs Node", () => {
    beforeAll(() => {
        suite.harness.setup("vis-migrate-lint-staged-parity-");
    });

    afterAll(() => {
        unlock();
        suite.harness.teardown();
    });

    describe("a workspace with nothing to migrate", () => {
        it.each(RUNS)("says so and writes nothing (%j)", (args: string[]) => {
            expect.hasAssertions();

            const result = expectParity(workspace(), args);

            expect(result.stdout).toContain("No lint-staged configuration found");
            expect(Object.keys(result.modes).filter((name) => name.endsWith(".bak"))).toStrictEqual([]);
        });

        it("accepts a workspace with no package.json at all", () => {
            expect.hasAssertions();

            expectParity({ "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n' }, APPLY);
        });

        it.each([[false], [null], [0], [""]])("finds nothing in a falsy block (%j), and leaves the dependency alone", (block: unknown) => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, { devDependencies: { "lint-staged": "1" }, "lint-staged": block }), APPLY);

            expect(result.stdout).toContain("No lint-staged configuration found");
        });

        it("finds nothing in a hook that names the tool and a dependency that is not the config", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".husky/pre-commit": hook("npx lint-staged\n") }, { devDependencies: { "lint-staged": "1" } }), APPLY);
        });

        it("accepts both spellings of the confirmation flag and either order", () => {
            expect.hasAssertions();

            for (const args of [["-y"], ["--yes", "--dry-run"], ["--dry-run", "-y"]]) {
                expectParity(configured(), args);
            }
        });
    });

    describe("a configuration in package.json", () => {
        it("previews the block in a dry run and writes nothing", () => {
            expect.hasAssertions();

            const result = expectParity(configured({}, { devDependencies: { "lint-staged": "^15.0.0", typescript: "5" } }), DRY);

            expect(result.stdout).toContain("[dry-run] Would insert staged config into vis.config.ts:");
            expect(Object.keys(result.modes)).not.toContain("vis.config.ts");
        });

        it.each([[APPLY], [[]]])("inlines it into a new vis.config.ts (%j)", (args: string[]) => {
            expect.hasAssertions();

            const result = expectParity(configured({}, { devDependencies: { "lint-staged": "^15.0.0", typescript: "5" } }), args);

            expect(result.stdout).toContain("with staged config");
            expect(result.stdout).toContain("Staged configs merged into vis.config.ts: 1");
            expect(result.stdout).toContain("Lint-staged configs inlined: 1");
            expect(result.stdout).toContain("Packages removed: 1");
        });

        it("removes the dependency from both buckets and counts it once", () => {
            expect.hasAssertions();

            const result = expectParity(configured({}, { dependencies: { "lint-staged": "1", react: "1" }, devDependencies: { "lint-staged": "1" } }), APPLY);

            expect(result.stdout).toContain("Packages removed: 1");
        });

        it.each([[{ devDependencies: "x" }], [{ devDependencies: ["lint-staged"] }], [{ dependencies: 1 }], [{ devDependencies: { "lint-staged": "" } }], [{ devDependencies: null }]])("treats %j as holding no dependency", (manifest: Record<string, unknown>) => {
            expect.hasAssertions();

            const result = expectParity(configured({}, manifest), APPLY);

            expect(result.stdout).not.toContain("Packages removed");
        });

        it("keeps every other key in its place", () => {
            expect.hasAssertions();

            expectParity(
                configured({}, { author: "a", devDependencies: { husky: "1", "lint-staged": "1" }, scripts: { a: "y", b: "x" }, version: "1.0.0" }),
                APPLY,
            );
        });

        it.each([
            ["a string", "eslint"],
            ["a list", ["eslint"]],
            ["a number", 1],
            ["true", true],
        ])("hands over a configuration that is %s", (_label: string, config: unknown) => {
            expect.hasAssertions();

            expectDelegation(configured({}, {}, config), APPLY);
            expectDelegation(configured({}, {}, config), DRY);
        });

        it("warns about an empty configuration and removes nothing", () => {
            expect.hasAssertions();

            const result = expectParity(configured({ ".husky/pre-commit": hook("npx lint-staged\n") }, { devDependencies: { "lint-staged": "1" } }, {}), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.stderr).toContain("lint-staged config is empty — skipping");
            expect(Object.keys(result.modes).filter((name) => name.endsWith(".bak"))).toStrictEqual([]);
        });

        it.each([
            ["commands that need escaping", { "*.ts": ['echo "a b"', "tab\there", String.raw`back\slash`, "café \u{1F600}", "line\nbreak"] }],
            ["values of other types", { "*.js": null, "*.json": { a: [1, true, null, "s"] }, "*.md": false, "*.ts": 1 }],
            ["a list that holds other lists", { "*.ts": [1, ["nested", 2], { k: "v" }] }],
            ["an empty list and an empty key", { "": [], "*.ts": [] }],
            ["keys in a given order", { "*.z": "4", a: "2", b: "1", c: "3" }],
            ["the separators of a line", { "*.ts": "\u007F", [String.fromCodePoint(0x20_28)]: String.fromCodePoint(0x20_29) }],
        ])("renders %s as the handler does", (_label: string, config: Record<string, unknown>) => {
            expect.hasAssertions();

            for (const args of RUNS) {
                expectParity(configured({}, {}, config), args[0]);
            }
        });

        it("hands over a key JavaScript would reorder or treat as the prototype", () => {
            expect.hasAssertions();

            expectDelegation(rawManifest('{"name":"root","lint-staged":{"b":"1","2":"x","1":"y"}}'), APPLY);
            expectDelegation(rawManifest('{"name":"root","lint-staged":{"__proto__":"x"}}'), APPLY);
            expectDelegation(rawManifest('{"name":"root","lint-staged":{"*":"x","*":"y"}}'), APPLY);
        });

        it("writes a package.json that had Windows line endings with Unix ones, and keeps a file with no final newline in the same shape", () => {
            expect.hasAssertions();

            expectParity(rawManifest('{\r\n  "name": "root",\r\n  "lint-staged": {"*": "x"}\r\n}\r\n'), APPLY);
            expectParity(rawManifest('{"name":"root","lint-staged":{"*":"x"},"devDependencies":{"lint-staged":"1"}}'), APPLY);
        });

        it("takes the indent from .editorconfig, unless the config says editorconfig: false", () => {
            expect.hasAssertions();

            expectParity(configured({ ".editorconfig": "root = true\n[*]\nindent_style = tab\n" }, { devDependencies: { "lint-staged": "1" } }), APPLY);
            expectParity(configured({ ".editorconfig": "root = true\n[*]\nindent_style = tab\n", "vis.config.ts": "export default { editorconfig: false };\n" }, { devDependencies: { "lint-staged": "1" } }), APPLY);
            expectParity(configured({ ".editorconfig": "root = true\n[*]\nindent_size = 3\nindent_style = space\n" }, { devDependencies: { "lint-staged": "1" } }), APPLY);
        });

        it.each([[0o644], [0o600], [0o664], [0o640]])("rewrites package.json in place, so it keeps its mode %o, and its backup has the mode too", (mode: number) => {
            expect.hasAssertions();

            const result = expectParity(configured({}, { devDependencies: { "lint-staged": "1" } }), APPLY, { modes: { "package.json": mode } });

            expect(result.modes["package.json"]).toBe(mode);
            expect(result.modes["package.json.bak"]).toBe(mode);
        });

        it("rewrites package.json in place, so a hard link to it sees the new content", () => {
            expect.hasAssertions();

            const result = expectParity(configured({}, { devDependencies: { "lint-staged": "1" } }), APPLY, { links: { "package.linked.json": "package.json" } });

            expect(result.tree["package.linked.json"]).toBe(result.tree["package.json"]);
        });

        it("does not count the backups of package.json, the config and the hook in the summary", () => {
            expect.hasAssertions();

            const result = expectParity(configured({ ".husky/pre-commit": hook("lint-staged\n"), "vis.config.ts": "export default {};\n" }, { devDependencies: { "lint-staged": "1" } }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.stdout).not.toContain(".bak file(s)");
            expect(Object.keys(result.modes).filter((name) => name.endsWith(".bak")).toSorted()).toStrictEqual([".husky/pre-commit.bak", "package.json.bak", "vis.config.ts.bak"]);
        });
    });

    describe("the vis.config of the workspace", () => {
        it.each([
            ["export default {};\n"],
            ["export default {\n    cache: true,\n};\n"],
            ['import { defineConfig } from "@visulima/vis/config";\n\nexport default defineConfig({\n    cache: true,\n});\n'],
            ['import { defineConfig } from "@visulima/vis/config";\nexport default defineConfig({});\n'],
            ["export  default\n{ cache: false }\n"],
            ["export default { cache: true };\n"],
            ["export default {\r\n    cache: true,\r\n};\r\n"],
            ["export default {}"],
            ["// café\nexport default {};\n"],
            ["// defineConfig({ in a comment\nexport default { cache: true };\n"],
            ["export default { x: 1 }; // export default {\n"],
            ['export default { "staged": 1 };\n'],
            ["export default {\n    unstaged: 1,\n    stagedFiles: 2,\n    _staged: 3,\n    éstaged_: 4,\n};\n"],
        ])("inlines the block into %j", (text: string) => {
            expect.hasAssertions();

            for (const args of RUNS) {
                expectParity(configured({ ...VIS_CONFIG_MODULE, "vis.config.ts": text }, { devDependencies: { "lint-staged": "1" } }), args[0]);
            }
        });

        it.each([
            ["export default { staged: {} };\n"],
            ["export default {\n    staged : { '*.ts': 'eslint' },\n};\n"],
            ["// the staged: block comes later\nexport default {};\n"],
            ["export default { staged : 1 };\n"],
            ["export default { éstaged: 1 };\n"],
            ["export default { $staged: 1 };\n"],
        ])("warns and goes on with the cleanup when the config already has a staged key (%j)", (text: string) => {
            expect.hasAssertions();

            for (const args of RUNS) {
                const result = expectParity(configured({ ".husky/pre-commit": hook("lint-staged\n"), "vis.config.ts": text }, { devDependencies: { "lint-staged": "1" } }), args[0], { modes: { ".husky/pre-commit": 0o755 } });

                expect(result.stderr).toContain('vis.config.ts already has a "staged" config — skipping');
            }
        });

        it("cleans up only on a real run, and leaves the hook alone, when the config has a staged key", () => {
            expect.hasAssertions();

            const files = configured({ ".husky/pre-commit": hook("lint-staged\n"), "vis.config.ts": "export default { staged: {} };\n" }, { devDependencies: { "lint-staged": "1" } });
            const dry = expectParity(files, DRY, { modes: { ".husky/pre-commit": 0o755 } });
            const real = expectParity(files, APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(Object.keys(dry.modes).filter((name) => name.endsWith(".bak"))).toStrictEqual([]);
            expect(Object.keys(real.modes)).not.toContain(".husky/pre-commit.bak");
            expect(Object.keys(real.modes)).toContain("package.json.bak");
        });

        it.each([
            ['import { defineConfig } from "@visulima/vis/config";\n\nexport default defineConfig(\n{ a: 1 });\n'],
            ['import { defineConfig } from "@visulima/vis/config";\n\nexport default defineConfig( { a: 1 } );\n'],
            ["export default /* the config */ { a: 1 };\n"],
        ])("warns that it cannot insert into %j, and still removes the old configuration", (text: string) => {
            expect.hasAssertions();

            const result = expectParity(configured({ ...VIS_CONFIG_MODULE, ".husky/pre-commit": hook("lint-staged\n"), "vis.config.ts": text }, { devDependencies: { "lint-staged": "1" } }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.stderr).toContain("Could not auto-insert staged config into");
            expect(result.stdout).not.toContain("Staged configs merged");
            expect(result.stdout).toContain("Lint-staged configs inlined: 1");
        });

        it("takes the first config file of the loader's order when two exist", () => {
            expect.hasAssertions();

            for (const args of RUNS) {
                expectParity(configured({ ...VIS_CONFIG_MODULE, "vis.config.mjs": "export default { b: 2 };\n", "vis.config.mts": "export default { a: 1 };\n" }), args[0]);
            }
        });

        it("splices the block into the first of two defineConfig calls", () => {
            expect.hasAssertions();

            expectParity(configured({ ...VIS_CONFIG_MODULE, "vis.config.ts": 'import { defineConfig } from "@visulima/vis/config";\n// a note on defineConfig({ and the like\nexport default defineConfig({ y: 2 });\n' }), APPLY);
        });

        it.each([[0o644], [0o600], [0o664]])("rewrites the config in place, so it keeps its mode %o, and its backup has the mode too", (mode: number) => {
            expect.hasAssertions();

            const result = expectParity(configured({ "vis.config.ts": "export default {};\n" }), APPLY, { modes: { "vis.config.ts": mode } });

            expect(result.modes["vis.config.ts"]).toBe(mode);
            expect(result.modes["vis.config.ts.bak"]).toBe(mode);
        });

        it("rewrites the config in place, so a hard link to it sees the new content", () => {
            expect.hasAssertions();

            const result = expectParity(configured({ "vis.config.ts": "export default {};\n" }), APPLY, { links: { "vis.linked.ts": "vis.config.ts" } });

            expect(result.tree["vis.linked.ts"]).toBe(result.tree["vis.config.ts"]);
        });

        it("creates a new config with the default mode, and no backup", () => {
            expect.hasAssertions();

            const result = expectParity(configured(), APPLY);

            expect(result.modes["vis.config.ts"]).toBe(0o644);
            expect(Object.keys(result.modes)).not.toContain("vis.config.ts.bak");
        });

        it("hands over a block that holds a dollar where it is spliced into a file, and answers it in a new file", () => {
            expect.hasAssertions();

            const config = { "*.ts": "echo $$" };

            expectDelegation(configured({ "vis.config.ts": "export default {};\n" }, {}, config), APPLY);
            expectParity(configured({}, {}, config), APPLY);
            expectParity(configured({ "vis.config.ts": "export default {};\n" }, {}, config), DRY);
            expectParity(configured({ "vis.config.ts": "export default /* the config */ {};\n" }, {}, config), APPLY);
        });

        it.each([
            ["a config that is a directory", { "vis.config.ts/x": "" }],
            ["a config that is a link", { "real.ts": "export default {};\n", "vis.config.ts": { link: "real.ts" } }],
            ["a config that is a dangling link", { "vis.config.ts": { link: "missing.ts" } }],
            ["a config that is not UTF-8 text", { "vis.config.ts": Buffer.from([0x65, 0xff, 0x0a]) }],
            ["a config only Node can evaluate", { "vis.config.ts": "export default { x: process.env.CI };\n" }],
            ["a config key only Node reads", { "vis.config.ts": 'export default { runtime: "bun" };\n' }],
            ["a removed key that makes Node print an error block", { "vis.config.ts": "export default { targetDefaults: {} };\n" }],
            ["a .json config, which Node does not load", { "vis.config.json": "{}" }],
            ["a Deno file, which makes Node warn", { "deno.json": "{}" }],
        ])("hands over %s", (_label: string, files: Files) => {
            expect.hasAssertions();

            expectDelegation(configured(files), APPLY);
        });

        it("answers a literal config wrapped in defineConfig, and one with only a security block", () => {
            expect.hasAssertions();

            expectParity(configured({ ...VIS_CONFIG_MODULE, "vis.config.ts": 'import { defineConfig } from "@visulima/vis/config";\n\nexport default defineConfig({ security: { policies: { firstSeen: { minutes: 2880 } } } });\n' }), APPLY);
        });
    });

    describe("a standalone configuration file", () => {
        const rc = JSON.stringify(CONFIG);

        it.each([[".lintstagedrc.json"], [".lintstagedrc"]])("inlines %s and removes it, with a backup the summary counts", (name: string) => {
            expect.hasAssertions();

            const files = workspace({ [name]: rc }, { devDependencies: { "lint-staged": "1" } });
            const dry = expectParity(files, DRY);

            expectParity(files, []);

            const result = expectParity(files, APPLY);

            expect(Object.keys(dry.modes)).toContain(name);
            expect(result.stdout).toContain("Config files removed: 1");
            expect(result.stdout).toContain("Created 1 .bak file(s) for rollback");
            expect(Object.keys(result.modes)).not.toContain(name);
            expect(Object.keys(result.modes)).toContain(`${name}.bak`);
        });

        it("inlines .lintstagedrc.json first and removes every config file that exists, in order, with a backup each", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".lintstagedrc": rc, ".lintstagedrc.json": rc, ".lintstagedrc.yaml": "x: y\n", "lint-staged.config.js": "export default {};\n" }), APPLY, { modes: { ".lintstagedrc.json": 0o600 } });

            expect(result.stdout).toContain("Config files removed: 4");
            expect(result.stdout).toContain("Created 4 .bak file(s) for rollback");
            expect(result.stderr).toContain("Non-JSON lint-staged config found");
            expect(result.modes[".lintstagedrc.json.bak"]).toBe(0o600);
        });

        it("prefers the key of package.json and still removes the files", () => {
            expect.hasAssertions();

            expectParity(configured({ ".lintstagedrc.json": '{"*.css":"stylelint"}' }, { devDependencies: { "lint-staged": "1" } }), APPLY);
        });

        it.each([[".lintstagedrc.yaml"], [".lintstagedrc.yml"], [".lintstagedrc.mjs"], ["lint-staged.config.js"], [".lintstagedrc.cts"], ["lint-staged.config.mts"]])("names %s as one that cannot be auto-migrated, and removes nothing", (name: string) => {
            expect.hasAssertions();

            for (const args of RUNS) {
                const result = expectParity(workspace({ [name]: "x: y\n" }), args[0]);

                expect(result.stderr).toContain(`${name} cannot be auto-migrated`);
                expect(result.stdout).toContain("Manually convert");
                expect(Object.keys(result.modes)).toContain(name);
            }
        });

        it("warns about an empty file and removes nothing", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".lintstagedrc.json": "{}\n" }, { devDependencies: { "lint-staged": "1" } }), APPLY);

            expect(result.stderr).toContain("lint-staged config is empty — skipping");
            expect(Object.keys(result.modes)).toContain(".lintstagedrc.json");
        });

        it("names the non-JSON file next to a JSON one, and inlines the JSON one", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".lintstagedrc.json": rc, "lint-staged.config.cjs": "module.exports = {};\n" }), APPLY);

            expect(result.stderr).toContain("Non-JSON lint-staged config found");
            expect(result.stdout).toContain("Convert your lint-staged config file to JSON format");
        });

        it.each([
            ["an array", "[1]"],
            ["a string", '"x"'],
            ["null", "null"],
            ["a number", "1"],
        ])("hands over a JSON file that is %s", (_label: string, text: string) => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".lintstagedrc.json": text }), APPLY);
        });

        it.each([
            ["a .lintstagedrc.json that is not valid JSON", { ".lintstagedrc.json": "{" }],
            ["a .lintstagedrc that is YAML", { ".lintstagedrc": "'*.ts': eslint\n" }],
            ["a .lintstagedrc.json with a fraction", { ".lintstagedrc.json": '{"*":1.5}' }],
            ["a .lintstagedrc.json with a byte order mark", { ".lintstagedrc.json": '﻿{"*":"x"}' }],
            ["a .lintstagedrc.json that is a directory", { ".lintstagedrc.json/x": "" }],
            ["a .lintstagedrc.json that is a link", { ".lintstagedrc.json": { link: "real.json" }, "real.json": '{"*":"x"}' }],
            ["a .lintstagedrc.json that is not UTF-8 text", { ".lintstagedrc.json": Buffer.from([0x7b, 0x22, 0xff, 0x22, 0x3a, 0x31, 0x7d]) }],
            ["a .lintstagedrc that is YAML next to a package.json key", { ".lintstagedrc": "x: 1\n" }],
        ])("hands over %s", (_label: string, files: Files) => {
            expect.hasAssertions();

            expectDelegation(workspace(files), APPLY);
            expectDelegation(workspace(files), DRY);
        });

        it("hands over a .lintstagedrc that is YAML next to a package.json key, where Node warns and goes on", () => {
            expect.hasAssertions();

            expectDelegation(configured({ ".lintstagedrc": "x: 1\n" }), APPLY);
            expectDelegation(configured({ ".lintstagedrc": "x: 1\n" }), DRY);
        });

        it("keeps a .bak of a config file that is already there when it has the same content", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".lintstagedrc.json": rc, ".lintstagedrc.json.bak": rc }), APPLY);
        });

        it("hands over a config file whose .bak differs", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".lintstagedrc.json": rc, ".lintstagedrc.json.bak": "old" }), APPLY);
        });
    });

    describe("the pre-commit hook", () => {
        const configuredHook = (path: string, body: string): Files => configured({ [path]: hook(body) }, { devDependencies: { "lint-staged": "1" } });

        it.each([".husky/pre-commit", ".vis/hooks/pre-commit"])("rewrites the first line that runs the tool in %s, in place", (name: string) => {
            expect.hasAssertions();

            const result = expectParity(configuredHook(name, "npx lint-staged\n"), APPLY, { modes: { [name]: 0o755 } });

            expect(result.stdout).toContain(`Rewrote pre-commit hook in ${name.replace("pre-commit", "")}`);
            expect(result.stdout).toContain("Pre-commit hook updated to use vis staged");
            expect(result.modes[name]).toBe(0o755);
            expect(result.modes[`${name}.bak`]).toBe(0o755);
        });

        it.each([
            ["a runner and the tool", "pnpm exec lint-staged\n"],
            ["every runner", "yarn run lint-staged --quiet\nnpm exec lint-staged\nbunx lint-staged\nbun x lint-staged\n"],
            ["an environment prefix", "CI=1 NODE_OPTIONS=--max-old-space-size=4096 npx lint-staged --relative\n"],
            ["a bare uppercase word as the prefix", "CI lint-staged\n"],
            ["the tool alone", "lint-staged\n"],
            ["indentation", "    \tnpx lint-staged -c x.json\n"],
            ["two runs, of which only the first is rewritten", "npx lint-staged\nnpx lint-staged --second\n"],
            ["Windows line endings", "npx lint-staged\r\nnpm test\r\n"],
            ["a trailing carriage return on the line", "pnpm exec lint-staged --quiet \r\n"],
            ["a line that is not a command position", "echo lint-staged\nnpx lint-staged-extra\npnpm  exec lint-staged\n"],
            ["no final newline", "npx lint-staged"],
            ["a hook that already runs vis staged", "vis staged\nnpx lint-staged\n"],
            ["a hook that does not mention the tool", "npm test\n"],
            ["a comment", "# lint-staged\n"],
            ["a word that merely contains the tool", "npx lint-staged2\nlint_staged\n"],
        ])("rewrites a hook with %s as the handler does", (_label: string, body: string) => {
            expect.hasAssertions();

            for (const args of RUNS) {
                expectParity(configuredHook(".husky/pre-commit", body), args[0], { modes: { ".husky/pre-commit": 0o755 } });
            }
        });

        it.each(["pnpm", "pnpm exec", "npx", "yarn", "yarn run", "npm exec", "npm run", "bunx", "bun run", "bun x", "pnpm  exec"])("rewrites a hook whose first line runs the tool through `%s`", (runner: string) => {
            expect.hasAssertions();

            for (const args of [DRY, APPLY]) {
                expectParity(
                    configuredHook(".husky/pre-commit", `${runner} lint-staged\n`),
                    args,
                    { modes: { ".husky/pre-commit": 0o755 } },
                );
            }
        });

        it("rewrites both hook directories, in the order .vis/hooks then .husky", () => {
            expect.hasAssertions();

            const result = expectParity(
                configured({ ".husky/pre-commit": hook("npx lint-staged\n"), ".vis/hooks/pre-commit": hook("pnpm lint-staged\n") }, { devDependencies: { "lint-staged": "1" } }),
                APPLY,
                { modes: { ".husky/pre-commit": 0o755, ".vis/hooks/pre-commit": 0o700 } },
            );

            expect(result.stdout.indexOf(".vis/hooks/")).toBeLessThan(result.stdout.indexOf(".husky/"));
            expect(result.modes[".vis/hooks/pre-commit"]).toBe(0o700);
        });

        it("rewrites a hook that is not executable and keeps it that way", () => {
            expect.hasAssertions();

            const result = expectParity(configuredHook(".husky/pre-commit", "lint-staged\n"), APPLY, { modes: { ".husky/pre-commit": 0o644 } });

            expect(result.modes[".husky/pre-commit"]).toBe(0o644);
        });

        it("rewrites the hook in place, so a hard link to it sees the new content", () => {
            expect.hasAssertions();

            const result = expectParity(configuredHook(".husky/pre-commit", "lint-staged\n"), APPLY, { links: { "hook.linked": ".husky/pre-commit" }, modes: { ".husky/pre-commit": 0o755 } });

            expect(result.tree["hook.linked"]).toBe(result.tree[".husky/pre-commit"]);
        });

        it("leaves a hook alone in a dry run, and when it holds no match", () => {
            expect.hasAssertions();

            const dry = expectParity(configuredHook(".husky/pre-commit", "npx lint-staged\n"), DRY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(Object.keys(dry.modes).filter((name) => name.endsWith(".bak"))).toStrictEqual([]);
        });

        it("reads a hook with non-ASCII text that does not name the tool, and one with only a NUL", () => {
            expect.hasAssertions();

            expectParity(configuredHook(".husky/pre-commit", "echo café\n"), APPLY);
            expectParity(configured({ ".husky/pre-commit": Buffer.from("#!/bin/sh\u0000\n") }, { devDependencies: { "lint-staged": "1" } }), APPLY);
        });

        it("reads a hook that holds the tool next to non-ASCII text once the hook already runs vis staged", () => {
            expect.hasAssertions();

            expectParity(configuredHook(".husky/pre-commit", "vis staged # café lint-staged\n"), APPLY);
        });

        it.each([
            ["a hook that names the tool next to non-ASCII text", "echo café\nnpx lint-staged\n"],
            ["a hook with a no-break space before the tool", " npx lint-staged\n"],
            ["a hook with a byte order mark", "﻿npx lint-staged\n"],
        ])("hands over %s", (_label: string, body: string) => {
            expect.hasAssertions();

            expectDelegation(configuredHook(".husky/pre-commit", body), APPLY);
        });

        it("hands over a hook that is a directory, a link, or not UTF-8 text", () => {
            expect.hasAssertions();

            expectDelegation(configured({ ".husky/pre-commit/x": "" }), APPLY);
            expectDelegation(configured({ ".husky/pre-commit": { link: "real-hook" }, ".husky/real-hook": hook("npx lint-staged\n") }), APPLY);
            expectDelegation(configured({ ".husky/pre-commit": Buffer.from([0x23, 0x21, 0x0a, 0xff, 0x0a]) }), APPLY);
        });

        it("hands over two hook directories that name one file", () => {
            expect.hasAssertions();

            expectDelegation(configured({ ".husky/pre-commit": hook("npx lint-staged\n"), ".vis/hooks": { link: "../.husky" } }), APPLY);
        });

        it("treats a .husky that is a file as holding no hook", () => {
            expect.hasAssertions();

            expectParity(configured({ ".husky": "x" }), APPLY);
        });

        it("keeps a .bak of the hook that is already there when it has the same content", () => {
            expect.hasAssertions();

            const original = hook("npx lint-staged\n");

            expectParity(configured({ ".husky/pre-commit": original, ".husky/pre-commit.bak": original }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });
        });

        it.each([
            ["a .bak that differs", { "package.json.bak": "old\n" }],
            ["a .bak of the config that differs", { "vis.config.ts": "export default {};\n", "vis.config.ts.bak": "old\n" }],
            ["a .bak of the hook that differs", { ".husky/pre-commit": hook("npx lint-staged\n"), ".husky/pre-commit.bak": "old\n" }],
            ["a .bak that is a link", { other: "x", "package.json.bak": { link: "other" } }],
            ["a .bak that is a directory", { "package.json.bak/x": "" }],
        ])("hands over %s", (_label: string, extra: Files) => {
            expect.hasAssertions();

            expectDelegation(configured(extra, { devDependencies: { "lint-staged": "1" } }), APPLY);
        });

        it("does not look at a backup in a dry run", () => {
            expect.hasAssertions();

            expectParity(configured({ "package.json.bak": "old" }), DRY);
        });
    });

    describe("what is handed to Node", () => {
        it.each([["--force"], ["--dry-run", "--dry-run"], ["--yes", "-y"], ["--dry-run=true"], ["--no-dry-run"], ["extra"], ["--"], ["--cwd", "packages/a"], ["--debug"]])("hands over `vis migrate lint-staged %s`", (...args: string[]) => {
            expect.hasAssertions();

            expectDelegation(configured(), args);
        });

        it.each([
            ["a duplicate key", '{"name":"root","lint-staged":{"*":"x"},"lint-staged":{}}'],
            ["a fraction", '{"name":"root","version":1.5,"lint-staged":{"*":"x"}}'],
            ["an exponent", '{"name":"root","n":1e3,"lint-staged":{"*":"x"}}'],
            ["a __proto__ key", '{"name":"root","__proto__":{},"lint-staged":{"*":"x"}}'],
            ["a trailing comma", '{"name":"root","lint-staged":{"*":"x"},}'],
            ["a byte order mark", '﻿{"name":"root","lint-staged":{"*":"x"}}'],
            ["invalid JSON", '{"name":"root","lint-staged":{"*":"x"}'],
        ])("hands over a package.json with %s", (_label: string, text: string) => {
            expect.hasAssertions();

            expectDelegation(rawManifest(text), APPLY);
            expectDelegation(rawManifest(text), DRY);
        });

        it("hands over a package.json that is a link, a directory or not UTF-8 text, and one that is not an object", () => {
            expect.hasAssertions();

            expectDelegation({ "package.json": { link: "real.json" }, "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": "packages: []\n", "real.json": '{"lint-staged":{"*":"x"}}' }, APPLY);
            expectDelegation({ "package.json/x": "", "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": "packages: []\n" }, APPLY);
            expectDelegation(workspace({ "package.json": Buffer.from([0x7b, 0x22, 0xff, 0x22, 0x3a, 0x31, 0x7d]) }), APPLY);
            expectDelegation(workspace({ ".lintstagedrc.json": '{"*":"x"}', "package.json": "[1]" }), APPLY);
        });

        it.skipIf(isRoot)("hands over a package.json that cannot be opened for writing", () => {
            expect.hasAssertions();

            expectDelegation(configured({}, { devDependencies: { "lint-staged": "1" } }), APPLY, { modes: { "package.json": 0o444 } });
        });

        it.skipIf(isRoot)("hands over a config and a hook that cannot be opened for writing", () => {
            expect.hasAssertions();

            expectDelegation(configured({ "vis.config.ts": "export default {};\n" }), APPLY, { modes: { "vis.config.ts": 0o444 } });
            expectDelegation(configured({ ".husky/pre-commit": hook("npx lint-staged\n") }), APPLY, { modes: { ".husky/pre-commit": 0o555 } });
        });

        it.skipIf(isRoot)("hands over a directory that takes no new file", () => {
            expect.hasAssertions();

            expectDelegation(configured(), APPLY, { modes: { ".": 0o555 } });
            unlock();
        });
    });

    describe("the environment", () => {
        it.each(COLOUR_ENVIRONMENTS)("prints the same bytes with %j", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectParity(configured({}, { devDependencies: { "lint-staged": "1" } }), APPLY, {}, environment);
        });

        it.each([{ COLUMNS: "20" }, { COLUMNS: "200" }, { TERM: "dumb" }, { NODE_ENV: "production" }, { LANG: "C" }, { LC_ALL: "C" }, { TZ: "Asia/Tokyo" }])("prints the same bytes with %j", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectParity(configured(), DRY, {}, environment);
        });

        it.each(DELEGATED_COLOUR_ENVIRONMENTS)("hands %j to Node, which warns about the colour variables", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectDelegation(configured(), APPLY, {}, environment);
        });

        it.each([{ NODE_ENV: "test" }, { NODE_ENV: "debug" }, { PAIL_LOG_LEVEL: "debug" }, { DEBUG: "*" }, { CEREBRO_OUTPUT_LEVEL: "8" }])("hands %j to Node", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectDelegation(configured(), APPLY, {}, environment);
        });

        it("hands a run outside CI to Node", () => {
            expect.hasAssertions();

            expectDelegation(configured(), APPLY, {}, {}, false);
        });

        it("hands over a workspace that is not a pnpm one", () => {
            expect.hasAssertions();

            expectDelegation({ "package-lock.json": "{}", "package.json": '{"name":"x","lint-staged":{"*":"x"}}' }, APPLY);
        });
    });

    describe("a copy of this monorepo's own files and the synthetic fixtures", () => {
        const tooled = (text: string): string => {
            const document = JSON.parse(text) as { devDependencies?: Record<string, string>; "lint-staged"?: unknown };

            document.devDependencies = { ...document.devDependencies, "lint-staged": "15.2.0" };
            document["lint-staged"] = { "*.md": "prettier --write", "*.{ts,tsx}": ["eslint --fix"] };

            const indent = /\n([ \t]+)/.exec(text)?.[1] ?? "    ";

            return `${JSON.stringify(document, null, indent)}\n`;
        };

        it.each([["monorepo-root.package.json"], ["monorepo-vis.package.json"]])("rewrites %s with a lint-staged block and package added", (name: string) => {
            expect.hasAssertions();

            const result = expectParity(
                {
                    ".editorconfig": fixture("monorepo.editorconfig"),
                    "package.json": tooled(fixture(name)),
                    "pnpm-lock.yaml": "lockfileVersion: 9\n",
                    "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n',
                },
                APPLY,
            );

            expect(result.stdout).toContain("Lint-staged configs inlined: 1");
        });

        it("leaves the package.json of this monorepo alone when it names no lint-staged", () => {
            expect.hasAssertions();

            const result = expectParity({ "package.json": fixture("monorepo-vis.package.json"), "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": 'packages: ["packages/*"]\n' }, APPLY);

            expect(Object.keys(result.modes)).not.toContain("package.json.bak");
        });

        it.each([[DRY], [APPLY]])("rewrites a synthetic package.json, hook and config file kept as fixtures (%j)", (args: string[]) => {
            expect.hasAssertions();

            expectParity(
                {
                    ".editorconfig": fixture("monorepo.editorconfig"),
                    ".husky/pre-commit": fixture("husky-pre-commit-lint-staged.sh"),
                    ".lintstagedrc.json": fixture("lintstagedrc.json"),
                    "package.json": fixture("synthetic-lint-staged.package.json"),
                    "pnpm-lock.yaml": "lockfileVersion: 9\n",
                    "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n',
                    "vis.config.ts": 'export default {\n    cache: true,\n    tasks: { build: { dependsOn: ["^build"] } },\n};\n',
                },
                args,
                { modes: { ".husky/pre-commit": 0o755 } },
            );
        });
    });

    describe("what it leaves alone", () => {
        it("creates no directory and leaves no temporary file behind", () => {
            expect.hasAssertions();

            const result = expectParity(configured({ ".husky/pre-commit": hook("npx lint-staged\n"), ".lintstagedrc.json": "{}" }, { devDependencies: { "lint-staged": "1" } }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.directories).toStrictEqual([".husky"]);
            expect(Object.keys(result.modes).filter((name) => name.endsWith(".tmp"))).toStrictEqual([]);
            expect(result.modes[".husky/pre-commit"]).toBe(0o755);
        });
    });
});
