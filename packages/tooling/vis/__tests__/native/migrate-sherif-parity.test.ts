import { existsSync } from "node:fs";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS, DELEGATED_COLOUR_ENVIRONMENTS } from "./colour-environments";
import { fixture, isRoot, rawManifest, ToolSuite, unlock, VIS_CONFIG_MODULE, workspace } from "./migrate-tool-parity-harness";
import type { Files } from "./workspace-parity-harness";
import { binary, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis migrate sherif` exists twice: the Node handler (`src/commands/migrate/sherif.ts`) and the native one
 * (`native/cli/src/migrate/sherif.rs`), the dry run and the apply together. The flow maps the `ignore-rules` of a `sherif` block to
 * `vis lint` names, turns the other settings into warnings and manual steps, names the hooks and CI files that still run `sherif`,
 * and removes the block, the dependency and the scripts from `package.json`. It writes `package.json` in place with `node:fs`, so the
 * file keeps its inode, its mode and its hard links, and it takes its `.bak` without telling the report, so the summary does not
 * count it. It prints through the plain `console` of the cerebro toolbox. Every run compares the output, the exit status, every file
 * with its bytes and its mode, and the directories. What the native side cannot reproduce exactly is handed to Node before anything
 * is written.
 */

const suite = new ToolSuite("sherif");
const { expectDelegation, expectParity } = { expectDelegation: suite.expectDelegation.bind(suite), expectParity: suite.expectParity.bind(suite) };

const APPLY = ["--yes"];
const DRY = ["--dry-run"];

/** The shapes of a run that every case is checked in: the dry run, and the apply with and without `--yes`. */
const RUNS: [string[]][] = [[DRY], [APPLY], [[]]];

/** A manifest text with the keys in the order given and the indent of a typical file. */
const manifestText = (value: Record<string, unknown>, indent: number | string = 2): string => `${JSON.stringify({ name: "root", private: true, ...value }, null, indent)}\n`;

/** A hook file with the standard shebang. */
const hook = (body: string): string => `#!/bin/sh\n${body}`;

const ALL_RULES = [
    "empty-dependencies",
    "multiple-dependency-versions",
    "non-existant-packages",
    "packages-without-package-json",
    "root-package-dependencies",
    "root-package-manager-field",
    "root-package-private-field",
    "types-in-dependencies",
    "unsync-similar-dependencies",
];

/** Mixed case, digits, a dot file, a non-ASCII name and two files no workflow rule takes. */
const WORKFLOW_NAMES = ["b.yml", "Ab.yml", "a.yml", "B.yaml", "10.yml", "2.yml", "1.yml", "Z.yml", "_x.yml", "é.yml", "ci.YML", "aa.yml", "zz.yml", "release.yaml", "Lint.yml", ".hidden.yml", "notes.txt"];

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis migrate sherif: native vs Node", () => {
    beforeAll(() => {
        suite.harness.setup("vis-migrate-sherif-parity-");
    });

    afterAll(() => {
        unlock();
        suite.harness.teardown();
    });

    describe("a workspace with nothing to migrate", () => {
        it.each(RUNS)("says so and writes nothing (%j)", (args: string[]) => {
            expect.hasAssertions();

            const result = expectParity(workspace(), args);

            expect(result.stdout).toContain("No sherif configuration or installation found");
            expect(Object.keys(result.modes).filter((name) => name.endsWith(".bak"))).toStrictEqual([]);
        });

        it("accepts a workspace with no package.json at all", () => {
            expect.hasAssertions();

            expectParity({ "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n' }, APPLY);
        });

        it("leaves a hook and a CI file that mention the tool alone when nothing else does", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".github/workflows/ci.yml": "run: sherif\n", ".husky/pre-commit": hook("sherif\n") }), APPLY);

            expect(result.stdout).toContain("No sherif configuration or installation found");
        });

        it("accepts both spellings of the confirmation flag and either order", () => {
            expect.hasAssertions();

            for (const args of [["-y"], ["--yes", "--dry-run"], ["--dry-run", "-y"]]) {
                expectParity(workspace({}, { sherif: {} }), args);
            }
        });
    });

    describe("what counts as a configuration or an installation", () => {
        it.each([
            ["a block", { sherif: {} }],
            ["a block with settings", { sherif: { "ignore-rules": ["empty-dependencies"] } }],
            ["a block that is only truthy", { sherif: true }],
            ["a block that is a string", { sherif: "yes" }],
            ["a block that is a list", { sherif: [] }],
            ["a block that is a number", { sherif: 1 }],
            ["a devDependency", { devDependencies: { sherif: "1" } }],
            ["a dependency", { dependencies: { sherif: "1" } }],
            ["a script", { scripts: { lint: "sherif" } }],
            ["a script with a runner and a version", { scripts: { lint: "npx sherif@latest -r x" } }],
            ["a script that is chained", { scripts: { lint: "pnpm build && sherif" } }],
        ])("migrates %s", (_label: string, manifest: Record<string, unknown>) => {
            expect.hasAssertions();

            for (const args of RUNS) {
                expectParity(workspace({}, manifest), args[0]);
            }
        });

        it.each([
            ["a falsy block", { sherif: false }],
            ["a null block", { sherif: null }],
            ["a zero block", { sherif: 0 }],
            ["an empty string block", { sherif: "" }],
            ["a devDependency with an empty version", { devDependencies: { sherif: "" } }],
            ["a script that only resembles the tool", { scripts: { a: "sherifx", b: "xsherif", c: "sherif2", d: "_sherif", e: "SHERIF" } }],
            ["scripts that are not strings", { scripts: { a: 1, b: null, c: ["sherif"], d: { x: "sherif" } } }],
            ["a package of another name", { devDependencies: { "@scope/sherif": "1", "sherif-config": "1" } }],
        ])("finds nothing in %s", (_label: string, manifest: Record<string, unknown>) => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, manifest), APPLY);

            expect(result.stdout).toContain("No sherif configuration or installation found");
        });

        it.each([[false], [null], [0], [""]])("still removes the dependency next to a falsy block (%j)", (block: unknown) => {
            expect.hasAssertions();

            expectParity(workspace({}, { devDependencies: { sherif: "1" }, sherif: block }), APPLY);
        });

        it.each([["devDependencies"], ["dependencies"]])("treats %s that are not an object as having no tool", (bucket: string) => {
            expect.hasAssertions();

            for (const value of ["sherif", ["sherif"], 5, true]) {
                expectParity(workspace({}, { [bucket]: value }), APPLY);
            }
        });
    });

    describe("the rules a block ignores", () => {
        it.each(ALL_RULES.map((rule) => [rule]))("maps %s to its vis lint name", (rule: string) => {
            expect.hasAssertions();

            for (const args of RUNS) {
                expectParity(workspace({}, { sherif: { "ignore-rules": [rule] } }), args[0]);
            }
        });

        it("suggests the list of what is left when some rules are ignored", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, { sherif: { "ignore-rules": ["empty-dependencies", "root-package-private-field"] } }), DRY);

            expect(result.stdout).toContain("[dry-run] Suggested replacement script: vis lint --workspace-versions");
        });

        it("suggests plain `vis lint` when every rule is ignored", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, { sherif: { "ignore-rules": ALL_RULES } }), DRY);

            expect(result.stdout).toContain("[dry-run] Suggested replacement script: vis lint\n");
        });

        it("lists a rule twice when the file lists it twice, and in the order of the file", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, { sherif: { "ignore-rules": ["types-in-dependencies", "empty-dependencies", "types-in-dependencies"] } }), APPLY);

            expect(result.stderr + result.stdout).toContain('["types-in-deps", "empty-deps", "types-in-deps"]');
        });

        it("warns about a rule vis does not map and about one it does not know", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, { sherif: { "ignore-rules": ["unordered-dependencies", "not-a-rule", "café \"quoted\"", "unordered-dependencies"] } }), APPLY);

            expect(result.stderr).toContain("`unordered-dependencies` has no `vis lint` equivalent");
            expect(result.stderr).toContain("`not-a-rule` is unknown");
        });

        it.each([
            ["empty strings and other kinds of value", ["", 1, null, true, ["x"], { a: 1 }, "empty-dependencies"]],
            ["an empty list", []],
            ["rules that are not a list", "empty-dependencies"],
            ["rules that are an object", { "empty-dependencies": true }],
            ["rules that are null", null],
        ])("skips %s", (_label: string, rules: unknown) => {
            expect.hasAssertions();

            expectParity(workspace({}, { sherif: { "ignore-rules": rules } }), APPLY);
        });
    });

    describe("the other settings of a block", () => {
        it.each([
            ["ignore-dependencies", ["react", "@types/node"]],
            ["ignore-dependencies", ["café", 'q"uote', String.raw`back\slash`, "tab\t", String.fromCodePoint(0x20_28), "😀"]],
            ["ignore-dependencies", [1, null, true, ["x", ["y"]], { a: { b: [1, 2] } }]],
            ["ignore-packages", ["docs", "@scope/legacy-*"]],
            ["ignore-packages", [1, null, { a: 1 }]],
            ["ignore-paths", ["examples/**"]],
            ["ignore-paths", ["a", "b", "c", "d", "e", "f"]],
        ])("explains %s (%j)", (key: string, value: unknown) => {
            expect.hasAssertions();

            for (const args of RUNS) {
                expectParity(workspace({}, { sherif: { [key]: value } }), args[0]);
            }
        });

        it.each([["ignore-dependencies"], ["ignore-packages"], ["ignore-paths"]])("says nothing about %s when it is empty, or no list", (key: string) => {
            expect.hasAssertions();

            for (const value of [[], "x", null, 3, { a: 1 }, true]) {
                expectParity(workspace({}, { sherif: { [key]: value } }), APPLY);
            }
        });

        it("explains every setting of the synthetic block kept as a fixture", () => {
            expect.hasAssertions();

            const result = expectParity(rawManifest(fixture("synthetic-sherif.package.json")), APPLY);

            expect(result.stdout).toContain("Removed 2 script(s) referencing `sherif`");
            expect(result.stderr).toContain("`ignore-packages` was set to");
        });

        it("ignores the settings of a block in a dry run, which only suggests a script", () => {
            expect.hasAssertions();

            const result = expectParity(rawManifest(fixture("synthetic-sherif.package.json")), DRY);

            expect(result.stdout).not.toContain("Manual steps required");
        });
    });

    describe("the scripts and packages that go", () => {
        it("removes every script that runs the tool and keeps the order of the others", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, { scripts: { a: "tsc", b: "sherif", c: "vitest", d: "pnpm x && sherif --fix", e: "oxlint" } }), APPLY);

            expect(result.stdout).toContain("Removed 2 script(s) referencing `sherif`");
        });

        it("drops the scripts key when no script is left", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, { scripts: { a: "sherif", b: "sherif -r x" } }), APPLY);

            expect(result.tree["package.json"]).not.toContain(Buffer.from('"scripts"').toString("hex"));
        });

        it("keeps scripts that are not strings next to the ones it removes", () => {
            expect.hasAssertions();

            expectParity(workspace({}, { scripts: { a: 1, b: "sherif", c: null, d: ["sherif"], e: { x: "sherif" } } }), APPLY);
        });

        it("keeps a script key where it is when nothing in it runs the tool", () => {
            expect.hasAssertions();

            expectParity(rawManifest('{"scripts":{"a":"tsc"},"sherif":{},"name":"x"}\n'), APPLY);
        });

        it("names each removed script in a manual step, with its text as it was", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, { scripts: { "lint:deps": String.raw`sherif --fix café "x" \ ${String.fromCodePoint(0x20_28)} 😀` } }), APPLY);

            expect(result.stdout).toContain("Recreate script `lint:deps` (removed; was `sherif --fix café");
        });

        it("removes the dependency from both buckets", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, { dependencies: { sherif: "1", x: "1" }, devDependencies: { sherif: "1", y: "1" } }), APPLY);

            expect(result.stdout).toContain("Packages removed: 1");
        });

        it("leaves a package that only resembles the tool", () => {
            expect.hasAssertions();

            expectParity(workspace({}, { devDependencies: { sherif: "1", "sherif-cli": "1" } }), APPLY);
        });

        it("keeps a bucket that is empty afterwards, and the keys around it", () => {
            expect.hasAssertions();

            expectParity(rawManifest('{"b":1,"devDependencies":{"sherif":"1"},"a":2,"sherif":{"ignore-rules":[]}}\n'), APPLY);
        });

        it("says nothing about an empty block that is the only thing there", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, { sherif: {} }), APPLY);

            expect(result.stdout).toContain("Removed `sherif` block from package.json");
        });
    });

    describe("package.json", () => {
        const scripted = { devDependencies: { sherif: "1" }, scripts: { b: "sherif", build: "tsc" } };

        it.each([
            ["two spaces", 2],
            ["four spaces", 4],
            ["a tab", "\t"],
            ["three spaces", 3],
            ["twelve spaces", 12],
        ])("keeps the indent of the file (%s)", (_label: string, indent: number | string) => {
            expect.hasAssertions();

            expectParity(rawManifest(manifestText(scripted, indent)), APPLY);
        });

        it("uses four spaces for a file with no indented line", () => {
            expect.hasAssertions();

            expectParity(rawManifest(`${JSON.stringify({ name: "x", ...scripted })}\n`), APPLY);
        });

        it("writes a file that had Windows line endings with Unix ones", () => {
            expect.hasAssertions();

            expectParity(rawManifest(manifestText(scripted).replaceAll("\n", "\r\n")), APPLY);
        });

        it("takes the indent from .editorconfig, unless the config says editorconfig: false", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".editorconfig": "root = true\n[*]\nindent_style = tab\n" }, scripted), APPLY);
            expectParity(workspace({ ".editorconfig": "root = true\n[*]\nindent_style = tab\n", "vis.config.ts": "export default { editorconfig: false };\n" }, scripted), APPLY);
        });

        it.each([[0o644], [0o600], [0o664], [0o640]])("rewrites the file in place, so it keeps its mode %o, and its backup has the mode too", (mode: number) => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, scripted), APPLY, { modes: { "package.json": mode } });

            expect(result.modes["package.json"]).toBe(mode);
            expect(result.modes["package.json.bak"]).toBe(mode);
        });

        it("rewrites the file in place, so a hard link to it sees the new content", () => {
            expect.hasAssertions();

            const original = manifestText(scripted);
            const result = expectParity({ ...workspace({}), "package.json": original }, APPLY, { links: { "package.linked.json": "package.json" } });

            expect(result.tree["package.linked.json"]).toBe(result.tree["package.json"]);
            expect(result.tree["package.json"]).not.toBe(Buffer.from(original).toString("hex"));
        });

        it("does not count its own backup in the summary", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, scripted), APPLY);

            expect(result.stdout).not.toContain(".bak file(s)");
            expect(Object.keys(result.modes)).toContain("package.json.bak");
        });

        it("writes nothing when the dry run finds the tool", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, scripted), DRY);

            expect(Object.keys(result.modes)).not.toContain("package.json.bak");
        });

        it("keeps a .bak that is already there when it has the same content", () => {
            expect.hasAssertions();

            const original = manifestText(scripted);

            expectParity({ ...workspace({}), "package.json": original, "package.json.bak": original }, APPLY);
        });

        it.each([
            ["a .bak that differs", { "package.json.bak": "old\n" }],
            ["a .bak that is a link", { other: "x", "package.json.bak": { link: "other" } }],
            ["a .bak that is a dangling link", { "package.json.bak": { link: "missing" } }],
            ["a .bak that is a directory", { "package.json.bak/x": "" }],
        ])("hands over %s", (_label: string, extra: Files) => {
            expect.hasAssertions();

            expectDelegation(workspace(extra, scripted), APPLY);
        });

        it("does not look at a backup in a dry run", () => {
            expect.hasAssertions();

            expectParity(workspace({ "package.json.bak": "old" }, scripted), DRY);
        });
    });

    describe("the hooks and CI files that still run the tool", () => {
        it.each([".husky/pre-commit", ".vis/hooks/pre-commit", ".git/hooks/pre-commit"])("names %s in a manual step and a warning", (name: string) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ [name]: hook("sherif\n") }, { sherif: {} }), APPLY, { modes: { [name]: 0o755 } });

            expect(result.stderr).toContain("Found sherif reference in 1 hook file(s)");
            expect(result.stdout).toContain(`Update ${name} — replace \`sherif\` invocation with \`vis lint\`.`);
        });

        it.each([".gitlab-ci.yml", ".circleci/config.yml", ".woodpecker.yml", ".drone.yml", ".github/workflows/ci.yml", ".github/workflows/ci.yaml"])("names %s in a manual step and a warning", (name: string) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ [name]: "run: pnpm dlx sherif@latest\n" }, { sherif: {} }), APPLY);

            expect(result.stderr).toContain("Found sherif reference in 1 CI file(s)");
        });

        it("treats a .git that is a file, as in a linked worktree, as holding no hook", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".git": "gitdir: ../.git/worktrees/app\n", ".husky/pre-commit": hook("sherif\n") }, { sherif: {} }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.stderr).toContain("Found sherif reference in 1 hook file(s)");
        });

        it("leaves the hooks and CI files alone, whatever they say, in a dry run too", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".github/workflows/ci.yml": "run: sherif\n", ".husky/pre-commit": hook("sherif\n") }, { sherif: {} }), DRY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.stdout).toContain("[dry-run] Would remove `sherif` block from package.json");
        });

        it("names all three hooks in the order husky, vis, git, and each reference once", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".git/hooks/pre-commit": hook("sherif\n"), ".husky/pre-commit": hook("sherif && sherif\n"), ".vis/hooks/pre-commit": hook("sherif\n") }, { sherif: {} }), APPLY);

            expect(result.stderr).toContain("Found sherif reference in 3 hook file(s)");
        });

        it("lists the workflow files in byte order, then the single files", () => {
            expect.hasAssertions();

            const files: Files = Object.fromEntries(WORKFLOW_NAMES.map((name) => [`.github/workflows/${name}`, "run: sherif\n"]));
            const result = expectParity(workspace({ ...files, ".drone.yml": "sherif\n", ".gitlab-ci.yml": "sherif\n" }, { sherif: {} }), APPLY);

            expect(result.stderr).toContain("CI file(s)");
        });

        it.each([{ LANG: "en_US.UTF-8" }, { LC_ALL: "en_US.UTF-8" }, { LC_ALL: "de_DE.UTF-8" }, { LC_COLLATE: "en_US.UTF-8" }])("lists the workflow files in byte order under %j", (locale: Record<string, string>) => {
            expect.hasAssertions();

            const files: Files = Object.fromEntries(WORKFLOW_NAMES.map((name) => [`.github/workflows/${name}`, "run: sherif\n"]));

            expectParity(workspace(files, { sherif: {} }), APPLY, {}, locale);
        });

        it("ignores a workflow file with another extension, and a workflows directory that is a file", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".github/workflows/notes.txt": "sherif" }, { sherif: {} }), APPLY);
            expectParity(workspace({ ".github/workflows": "sherif" }, { sherif: {} }), APPLY);
        });

        it("follows a hook, a workflow and a CI file that are links, and skips a broken one", () => {
            expect.hasAssertions();

            expectParity(
                workspace(
                    {
                        ".drone.yml": { link: "missing.yml" },
                        ".github/workflows/a.yml": { link: "../../real.yml" },
                        ".github/workflows/b.yml": { link: "missing.yml" },
                        ".gitlab-ci.yml": { link: "real.yml" },
                        ".husky/pre-commit": { link: "real-hook" },
                        ".husky/real-hook": hook("sherif\n"),
                        "real.yml": "run: sherif\n",
                    },
                    { sherif: {} },
                ),
                APPLY,
            );
        });

        it("reads a hook and a CI file that are not UTF-8 text, and one with a byte order mark and a NUL", () => {
            expect.hasAssertions();

            expectParity(
                workspace(
                    {
                        ".gitlab-ci.yml": Buffer.from("﻿sherif\u0000\n"),
                        ".husky/pre-commit": Buffer.from([0x23, 0x21, 0x0a, 0xff, 0x20, 0x73, 0x68, 0x65, 0x72, 0x69, 0x66, 0x0a]),
                    },
                    { sherif: {} },
                ),
                APPLY,
                { modes: { ".husky/pre-commit": 0o755 } },
            );
        });

        it("reads a hook that mentions the tool next to non-ASCII text, and a workflow with a non-ASCII name", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".github/workflows/é.yml": "run: sherif # café\n", ".husky/pre-commit": hook("echo café   sherif\n") }, { sherif: {} }), APPLY);
        });

        it("hands over a hook that is a directory, and a CI file that is a directory", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".husky/pre-commit/x": "" }, { sherif: {} }), APPLY);
            expectDelegation(workspace({ ".gitlab-ci.yml/x": "" }, { sherif: {} }), APPLY);
            expectDelegation(workspace({ ".github/workflows/ci.yml/x": "" }, { sherif: {} }), APPLY);
        });
    });

    describe("what is handed to Node", () => {
        it.each([["--force"], ["--dry-run", "--dry-run"], ["--yes", "-y"], ["--dry-run=true"], ["--no-dry-run"], ["extra"], ["--"], ["--cwd", "packages/a"], ["--debug"]])("hands over `vis migrate sherif %s`", (...args: string[]) => {
            expect.hasAssertions();

            expectDelegation(workspace({}, { sherif: {} }), args);
        });

        it.each([
            ["a rule that names a member of Object.prototype", { sherif: { "ignore-rules": ["constructor"] } }],
            ["the prototype itself", { sherif: { "ignore-rules": ["__proto__"] } }],
            ["a rule named toString", { sherif: { "ignore-rules": ["empty-dependencies", "toString"] } }],
        ])("hands over %s", (_label: string, manifest: Record<string, unknown>) => {
            expect.hasAssertions();

            expectDelegation(workspace({}, manifest), APPLY);
            expectDelegation(workspace({}, manifest), DRY);
        });

        it.each([
            ["scripts that are a string", '{"scripts":"sherif","devDependencies":{"sherif":"1"}}'],
            ["scripts that are an array", '{"scripts":["sherif"],"devDependencies":{"sherif":"1"}}'],
            ["scripts that are a number", '{"scripts":1,"sherif":{}}'],
            ["scripts that are a string, found only by the scripts", '{"scripts":"sherif"}'],
        ])("hands over a package.json with %s", (_label: string, text: string) => {
            expect.hasAssertions();

            expectDelegation(rawManifest(text), APPLY);
        });

        it.each([
            ["a duplicate key", '{"sherif":{},"sherif":{}}'],
            ["an integer-like key", '{"sherif":{},"scripts":{"1":"sherif"}}'],
            ["a fraction", '{"version":1.5,"sherif":{}}'],
            ["an exponent", '{"n":1e3,"sherif":{}}'],
            ["a __proto__ key", '{"__proto__":{},"sherif":{}}'],
            ["invalid JSON", '{"sherif":{}'],
            ["a trailing comma", '{"sherif":{},}'],
            ["a byte order mark", '﻿{"sherif":{}}'],
        ])("hands over a package.json with %s", (_label: string, text: string) => {
            expect.hasAssertions();

            expectDelegation(rawManifest(text), APPLY);
            expectDelegation(rawManifest(text), DRY);
        });

        it("hands over a package.json that is a link, a directory or not UTF-8 text", () => {
            expect.hasAssertions();

            expectDelegation({ "package.json": { link: "real.json" }, "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": "packages: []\n", "real.json": '{"sherif":{}}' }, APPLY);
            expectDelegation({ "package.json/x": "", "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": "packages: []\n" }, APPLY);
            expectDelegation(workspace({ "package.json": Buffer.from([0x7b, 0x22, 0xff, 0x22, 0x3a, 0x31, 0x7d]) }), APPLY);
        });

        it.skipIf(isRoot)("hands over a package.json that cannot be opened for writing", () => {
            expect.hasAssertions();

            // Node takes the backup and then fails to write, so the binary must not start.
            expectDelegation(workspace({}, { sherif: {} }), APPLY, { modes: { "package.json": 0o444 } });
        });

        it.skipIf(isRoot)("hands over a directory that takes no new file", () => {
            expect.hasAssertions();

            expectDelegation(workspace({}, { sherif: {} }), APPLY, { modes: { ".": 0o555 } });
            unlock();
        });
    });

    describe("the config of the workspace", () => {
        it("answers a literal config, one wrapped in defineConfig, and one with only a security block", () => {
            expect.hasAssertions();

            expectParity(workspace({ "vis.config.ts": "export default { staged: {} };\n" }, { sherif: {} }), APPLY);
            expectParity(
                workspace({ ...VIS_CONFIG_MODULE, "vis.config.ts": 'import { defineConfig } from "@visulima/vis/config";\n\nexport default defineConfig({ security: { policies: { firstSeen: { minutes: 2880 } } } });\n' }, { sherif: {} }),
                APPLY,
            );
        });

        it.each([
            ["a config only Node can evaluate", { "vis.config.ts": "export default { x: process.env.CI };\n" }],
            ["a config key only Node reads", { "vis.config.ts": 'export default { runtime: "bun" };\n' }],
            ["a removed key that makes Node print an error block", { "vis.config.ts": "export default { targetDefaults: {} };\n" }],
            ["a .json config, which Node does not load", { "vis.config.json": "{}" }],
            ["a Deno file, which makes Node warn", { "deno.json": "{}" }],
        ])("hands over %s", (_label: string, files: Files) => {
            expect.hasAssertions();

            expectDelegation(workspace(files, { sherif: {} }), APPLY);
        });
    });

    describe("the environment", () => {
        it.each(COLOUR_ENVIRONMENTS)("prints the same bytes with %j", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectParity(workspace({}, { scripts: { a: "sherif" }, sherif: {} }), APPLY, {}, environment);
        });

        it.each([{ COLUMNS: "20" }, { COLUMNS: "200" }, { TERM: "dumb" }, { NODE_ENV: "production" }, { LANG: "C" }, { LC_ALL: "C" }, { TZ: "Asia/Tokyo" }])("prints the same bytes with %j", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectParity(workspace({}, { sherif: {} }), DRY, {}, environment);
        });

        it.each(DELEGATED_COLOUR_ENVIRONMENTS)("hands %j to Node, which warns about the colour variables", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectDelegation(workspace({}, { sherif: {} }), APPLY, {}, environment);
        });

        it.each([{ NODE_ENV: "test" }, { NODE_ENV: "debug" }, { PAIL_LOG_LEVEL: "debug" }, { DEBUG: "*" }, { CEREBRO_OUTPUT_LEVEL: "8" }])("hands %j to Node", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectDelegation(workspace({}, { sherif: {} }), APPLY, {}, environment);
        });

        it("hands a run outside CI to Node", () => {
            expect.hasAssertions();

            expectDelegation(workspace({}, { sherif: {} }), APPLY, {}, {}, false);
        });

        it("hands over a workspace that is not a pnpm one", () => {
            expect.hasAssertions();

            expectDelegation({ "package-lock.json": "{}", "package.json": '{"name":"x","sherif":{}}' }, APPLY);
        });
    });

    describe("a copy of this monorepo's own files and the synthetic fixtures", () => {
        const tooled = (text: string): string => {
            const document = JSON.parse(text) as { devDependencies?: Record<string, string>; scripts?: Record<string, string>; sherif?: unknown };

            document.scripts = { ...document.scripts, "lint:deps": "sherif --fix" };
            document.devDependencies = { ...document.devDependencies, sherif: "1.0.0" };
            document.sherif = { "ignore-packages": ["docs"], "ignore-rules": ["unordered-dependencies"] };

            const indent = /\n([ \t]+)/.exec(text)?.[1] ?? "    ";

            return `${JSON.stringify(document, null, indent)}\n`;
        };

        it.each([["monorepo-root.package.json"], ["monorepo-vis.package.json"]])("rewrites %s with a sherif block, script and package added", (name: string) => {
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

            expect(result.stdout).toContain("Removed `sherif` block from package.json");
        });

        it("leaves the package.json of this monorepo alone when it names no sherif", () => {
            expect.hasAssertions();

            const result = expectParity({ "package.json": fixture("monorepo-vis.package.json"), "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": 'packages: ["packages/*"]\n' }, APPLY);

            expect(Object.keys(result.modes)).not.toContain("package.json.bak");
        });

        it.each([[DRY], [APPLY]])("rewrites a synthetic package.json, hook and workflow kept as fixtures (%j)", (args: string[]) => {
            expect.hasAssertions();

            expectParity(
                {
                    ".editorconfig": fixture("monorepo.editorconfig"),
                    ".github/workflows/ci.yml": fixture("ci-sherif-workflow.yml.txt"),
                    ".husky/pre-commit": fixture("husky-pre-commit-sherif.sh"),
                    "package.json": fixture("synthetic-sherif.package.json"),
                    "pnpm-lock.yaml": "lockfileVersion: 9\n",
                    "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n',
                },
                args,
                { modes: { ".husky/pre-commit": 0o755 } },
            );
        });
    });

    describe("what it leaves alone", () => {
        it("creates no directory and leaves no temporary file behind", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".husky/pre-commit": hook("sherif\n") }, { scripts: { a: "sherif" }, sherif: {} }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.directories).toStrictEqual([".husky"]);
            expect(Object.keys(result.modes).filter((name) => name.endsWith(".tmp"))).toStrictEqual([]);
            expect(result.modes[".husky/pre-commit"]).toBe(0o755);
        });
    });
});
