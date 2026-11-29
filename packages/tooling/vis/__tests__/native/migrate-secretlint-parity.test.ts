import { existsSync } from "node:fs";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS, DELEGATED_COLOUR_ENVIRONMENTS } from "./colour-environments";
import { fixture, isRoot, rawManifest, ToolSuite, unlock, VIS_CONFIG_MODULE, workspace } from "./migrate-tool-parity-harness";
import type { Files } from "./workspace-parity-harness";
import { binary, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis migrate secretlint` exists twice: the Node handler (`src/commands/migrate/secretlint.ts`) and the native one
 * (`native/cli/src/migrate/secretlint.rs`), the dry run and the apply together. The flow reports the rules of a JSON secretlint
 * config, rewrites the `secretlint` invocations of the scripts and of three hooks into `vis secrets`, drops `secretlint` and the
 * `@secretlint/*` packages, and deletes the config files and the ignore file after a `.bak` of each. It prints through the plain
 * `console` of the cerebro toolbox. Every run compares the output, the exit status, every file with its bytes and its mode, and the
 * directories; a hook keeps the mode of the file it replaces, `package.json` is a new file with the default mode, and a deleted file
 * lives on in its `.bak` with its mode. What the native side cannot reproduce exactly is handed to Node before anything is written.
 */

const suite = new ToolSuite("secretlint");
const { expectDelegation, expectParity } = { expectDelegation: suite.expectDelegation.bind(suite), expectParity: suite.expectParity.bind(suite) };

const APPLY = ["--yes"];
const DRY = ["--dry-run"];

/** The shapes of a run that every case is checked in: the dry run, and the apply with and without `--yes`. */
const RUNS: [string[]][] = [[DRY], [APPLY], [[]]];

const CONFIGS = [".secretlintrc", ".secretlintrc.json", ".secretlintrc.js", ".secretlintrc.mjs", ".secretlintrc.cjs", ".secretlintrc.yml", ".secretlintrc.yaml"];

const rules = (...ids: string[]): string => JSON.stringify({ rules: ids.map((id) => { return { id }; }) });

/** A hook file with the standard shebang. */
const hook = (body: string): string => `#!/bin/sh\n${body}`;

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis migrate secretlint: native vs Node", () => {
    beforeAll(() => {
        suite.harness.setup("vis-migrate-secretlint-parity-");
    });

    afterAll(() => {
        unlock();
        suite.harness.teardown();
    });

    describe("a workspace with nothing to migrate", () => {
        it.each(RUNS)("says so and writes nothing (%j)", (args: string[]) => {
            expect.hasAssertions();

            const result = expectParity(workspace(), args);

            expect(result.stdout).toContain("No secretlint artifacts found");
            expect(Object.keys(result.modes).filter((name) => name.endsWith(".bak"))).toStrictEqual([]);
        });

        it("leaves a script and a package that mention the tool alone when no artifact exists", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, { devDependencies: { secretlint: "1" }, scripts: { scan: "secretlint ." } }), APPLY);

            expect(result.stdout).toContain("No secretlint artifacts found");
        });

        it("accepts a workspace with no package.json at all", () => {
            expect.hasAssertions();

            expectParity({ "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n' }, APPLY);
        });

        it("accepts both spellings of the confirmation flag and either order", () => {
            expect.hasAssertions();

            for (const args of [["-y"], ["--yes", "--dry-run"], ["--dry-run", "-y"]]) {
                expectParity(workspace({ ".secretlintignore": "dist\n" }), args);
            }
        });
    });

    describe("the config files", () => {
        const content = (name: string): string => (/\.(?:js|mjs|cjs|yml|yaml)$/.test(name) ? "x\n" : rules("a", "b"));

        it.each(CONFIGS)("reports %s in a dry run and leaves it", (name: string) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ [name]: content(name) }), DRY, { modes: { [name]: 0o640 } });

            expect(result.stdout).toContain(`Found ${name}`);
            expect(result.modes[name]).toBe(0o640);
        });

        it.each(CONFIGS.flatMap((name) => [APPLY, []].map((args) => [name, args] as const)))("reports and removes %s (%j)", (name: string, args: string[]) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ [name]: content(name) }), args, { modes: { [name]: 0o640 } });

            expect(result.stdout).toContain(`Found ${name}`);
            expect(result.modes[`${name}.bak`]).toBe(0o640);
            expect(Object.keys(result.modes)).not.toContain(name);
        });

        it("names a JS config and a YAML config in a warning, and does not read them", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".secretlintrc.js": "module.exports = {", ".secretlintrc.mjs": "", ".secretlintrc.yaml": "rules: [" }), APPLY);
            expectParity(workspace({ ".secretlintrc.yml": "{{{" }), DRY);
        });

        it("examines the first config that exists and removes every one", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".secretlintrc": rules("first"), ".secretlintrc.cjs": "x", ".secretlintrc.json": rules("second"), ".secretlintrc.yml": "x" }), APPLY);

            expect(result.stdout).toContain("active rules/presets: first");
            expect(result.stdout).not.toContain("second");
        });

        it("reads a config directory as present, in a dry run only", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".secretlintrc.yml/placeholder": "" }), DRY);
        });

        it.each(RUNS)("removes a config and the ignore file with their modes kept in the backups (%j)", (args: string[]) => {
            expect.hasAssertions();

            expectParity(workspace({ ".secretlintignore": "dist\n", ".secretlintrc.json": "{}" }), args, { modes: { ".secretlintignore": 0o600, ".secretlintrc.json": 0o755 } });
        });
    });

    describe("the rule ids", () => {
        it.each([
            ["no rules", "{}"],
            ["an empty list", '{"rules":[]}'],
            ["a null list", '{"rules":null}'],
            ["a falsy list", '{"rules":0}'],
            ["an empty string for the list", '{"rules":""}'],
            ["a false list", '{"rules":false}'],
            ["a top level that is a list", "[]"],
            ["a top level that is null", "null"],
            ["a top level that is a string", '"x"'],
            ["a top level that is a number", "7"],
            ["rules with no id", '{"rules":[{"options":{}},{"rules":[]}]}'],
            ["falsy ids", '{"rules":[{"id":""},{"id":null},{"id":false},{"id":0}]}'],
            ["primitive and list rules", '{"rules":[1,"two",true,[],[{"id":"x"}]]}'],
        ])("names the missing ids for %s", (_label: string, text: string) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".secretlintrc.json": text }), APPLY);

            expect(result.stdout).not.toContain("active rules/presets");
            expect(result.stdout).toContain("Rule IDs could not be auto-extracted from .secretlintrc.json");
        });

        it("lists the ids once each, nested ones after their parent", () => {
            expect.hasAssertions();

            const result = expectParity(
                workspace({
                    ".secretlintrc.json": String.raw`{"rules":[{"id":"b","rules":[{"id":"c"},{"id":"a","rules":[{"id":"d"}]}]},{"id":"a"},{"id":"caf\u00e9 \u2028 \ud83d\ude00"},{"id":"quote\"d"}]}`,
                }),
                APPLY,
            );

            expect(result.stdout).toContain("active rules/presets: b, c, a, d, café");
        });

        it.each([".secretlintrc", ".secretlintrc.json"])("reads the ids of %s", (name: string) => {
            expect.hasAssertions();

            expectParity(workspace({ [name]: fixture("secretlintrc.json") }), DRY);
        });
    });

    describe("the ignore file", () => {
        it.each([
            ["a few patterns", "dist\ncoverage/\n"],
            ["exactly five", "a\nb\nc\nd\ne\n"],
            ["more than five", "a\nb\nc\nd\ne\nf\ng\n"],
            ["comments and blank lines", "# one\n\n  # two\ndist\n\n   \n"],
            ["only comments", "# one\n# two\n"],
            ["nothing", ""],
            ["only blank lines", "\n\n   \n\t\n"],
            ["Windows line endings", "dist\r\ncoverage/\r\n# note\r\n"],
            ["surrounding whitespace", "  dist  \n\tcoverage/\t\n"],
            ["a byte order mark", "﻿dist\nlib\n"],
            ["non-ASCII patterns", "café/\n日本語/*.md\n"],
            ["a pattern with a hash inside", "a#b\n"],
            ["a lone carriage return", "a\rb\nc\n"],
        ])("turns %s into a manual step", (_label: string, text: string) => {
            expect.hasAssertions();

            for (const args of RUNS) {
                expectParity(workspace({ ".secretlintignore": text }), args[0]);
            }
        });

        it("prints the dry-run line with the absolute path and the number of patterns", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".secretlintignore": "a\nb\n" }), DRY);

            expect(result.stdout).toContain("[dry-run] Would consume <ROOT>/.secretlintignore (2 patterns) and surface as manual step.");
        });

        it("reads the synthetic ignore file kept as a fixture", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".secretlintignore": fixture("secretlintignore"), ".secretlintrc.json": fixture("secretlintrc.json") }), APPLY);

            expect(result.stdout).toContain("7 path pattern(s)");
        });
    });

    describe("the scripts", () => {
        it.each(RUNS)("rewrites every invocation of the tool and removes its packages (%j)", (args: string[]) => {
            expect.hasAssertions();

            const result = expectParity(
                workspace(
                    { ".secretlintrc.json": "{}" },
                    {
                        devDependencies: { "@secretlint/core": "1", "@secretlint/secretlint-rule-preset-recommend": "1", oxlint: "1", secretlint: "1" },
                        scripts: { a: "secretlint .", b: "secretlint --secretlintrc x **/*", build: "tsc", c: "secretlint" },
                    },
                ),
                args,
            );

            expect(result.stdout.includes("[dry-run] Would update <ROOT>/package.json")).toBe(args.includes("--dry-run"));
        });

        it.each([
            ["chained", "secretlint . && pnpm test"],
            ["piped", "secretlint . | tee out.log"],
            ["after a semicolon", "echo x; secretlint .; echo y"],
            ["twice", "secretlint . && secretlint --staged"],
            ["with a tab", "secretlint\t**/*"],
            ["with trailing whitespace", "secretlint .  \t"],
            ["with leading whitespace", "  secretlint ."],
            ["in a path", "./node_modules/.bin/secretlint ."],
            ["through a runner", "npx secretlint **/*"],
            ["with an environment prefix", "CI=1 secretlint ."],
            ["in a package name", "pnpm dlx @secretlint/quick-start ."],
            ["after a dash", "my-secretlint ."],
            ["that is only the word", "secretlint"],
            ["with a carriage return", "secretlint .\r\necho"],
            ["with the other tools too", "gitleaks detect && secretlint ."],
            ["with a dollar sign in the arguments", "secretlint --maskSecrets $FILES"],
            ["in a quoted argument", "echo 'run secretlint .'"],
        ])("rewrites a script that runs it %s", (_label: string, script: string) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".secretlintignore": "x\n" }, { scripts: { scan: script } }), APPLY);

            expect(result.stdout).toContain("-> ");
        });

        it.each([["followed by a digit", "secretlint2"], ["after an underscore", "_secretlint ."], ["as part of a word", "xsecretlint ."], ["with the word in capitals", "SECRETLINT ."], ["followed by a dash", "secretlint-cli ."]])(
            "leaves a script that runs it %s",
            (_label: string, script: string) => {
                expect.hasAssertions();

                const result = expectParity(workspace({ ".secretlintignore": "x\n" }, { scripts: { scan: script } }), APPLY);

                // `secretlint-cli` has a dash after the word, which is a boundary, so it is rewritten like Node does.
                expect(result.stdout.includes("-> ")).toBe(script === "secretlint-cli .");
            },
        );

        it("skips scripts that are not strings", () => {
            expect.hasAssertions();

            expectParity(rawManifest('{"name":"x","scripts":{"a":1,"b":null,"c":["secretlint"],"d":{"x":"secretlint"},"e":"secretlint ."}}\n', { ".secretlintignore": "x\n" }), APPLY);
        });

        it.each([[null], [false], [0], [""]])("skips a falsy scripts value (%j)", (scripts: unknown) => {
            expect.hasAssertions();

            expectParity(workspace({ ".secretlintignore": "x\n" }, { devDependencies: { secretlint: "1" }, scripts }), APPLY);
        });

        it("removes only the packages of the tool, in the order of the file, and only from devDependencies", () => {
            expect.hasAssertions();

            const text = JSON.stringify({ dependencies: { secretlint: "1" }, name: "x", private: true });
            const manifest = `${text.slice(0, -1)},"devDependencies":{"@scope/secretlint":"1","@secretlint/b":"1","typescript":"1","@secretlint/a":"1","@secretlintx/c":"1","secretlint":"1","secretlint-rule":"1"}}\n`;
            const result = expectParity(rawManifest(manifest, { ".secretlintignore": "x\n" }), APPLY);

            expect(result.stdout).toContain("removed 3 secretlint devDependencies: @secretlint/b, @secretlint/a, secretlint");
        });

        it.each([[null], [false], [0], [""]])("skips a falsy devDependencies value (%j)", (devDependencies: unknown) => {
            expect.hasAssertions();

            expectParity(workspace({ ".secretlintignore": "x\n" }, { devDependencies, scripts: { a: "secretlint" } }), APPLY);
        });

        it("writes nothing to package.json when there is nothing to change", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".secretlintignore": "x\n" }, { scripts: { build: "tsc" } }), APPLY);

            expect(Object.keys(result.modes)).not.toContain("package.json.bak");
        });
    });

    describe("package.json", () => {
        const scripted = { devDependencies: { secretlint: "1" }, scripts: { b: "secretlint .", build: "tsc" } };

        it.each([
            ["two spaces", 2],
            ["four spaces", 4],
            ["a tab", "\t"],
            ["three spaces", 3],
            ["twelve spaces", 12],
        ])("keeps the indent of the file (%s)", (_label: string, indent: number | string) => {
            expect.hasAssertions();

            expectParity(rawManifest(`${JSON.stringify({ name: "x", ...scripted }, null, indent)}\n`, { ".secretlintignore": "x\n" }), APPLY);
        });

        it("writes a file that had Windows line endings with Unix ones", () => {
            expect.hasAssertions();

            expectParity(rawManifest(JSON.stringify({ name: "x", ...scripted }, null, 2).replaceAll("\n", "\r\n"), { ".secretlintignore": "x\n" }), APPLY);
        });

        it.each([[0o644], [0o600], [0o664], [0o755]])("writes the new package.json with the default mode and keeps a backup with the old one (%o)", (mode: number) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".secretlintignore": "x\n" }, scripted), APPLY, { modes: { "package.json": mode } });

            expect(result.modes["package.json"]).toBe(0o644);
            expect(result.modes["package.json.bak"]).toBe(mode);
        });

        it("replaces the file with a new one, so a hard link to it keeps the old content", () => {
            expect.hasAssertions();

            const original = `${JSON.stringify({ name: "root", private: true, ...scripted }, null, 2)}\n`;
            const result = expectParity({ ...workspace({ ".secretlintignore": "x\n" }), "package.json": original }, APPLY, { links: { "package.linked.json": "package.json" } });

            expect(result.tree["package.linked.json"]).toBe(Buffer.from(original).toString("hex"));
            expect(result.tree["package.json"]).not.toBe(result.tree["package.linked.json"]);
        });

        it("takes the indent from .editorconfig, unless the config says editorconfig: false", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".editorconfig": "root = true\n[*]\nindent_style = tab\n", ".secretlintignore": "x\n" }, scripted), APPLY);
            expectParity(workspace({ ".editorconfig": "root = true\n[*]\nindent_style = tab\n", ".secretlintignore": "x\n", "vis.config.ts": "export default { editorconfig: false };\n" }, scripted), APPLY);
        });
    });

    describe("the hooks", () => {
        it.each([".husky/pre-commit", ".vis/hooks/pre-commit", ".git/hooks/pre-commit"])("rewrites the invocation in %s and keeps the mode of the file", (name: string) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".secretlintignore": "x\n", [name]: hook("secretlint --staged .\nnpm test\n") }), APPLY, { modes: { [name]: 0o755 } });

            expect(result.modes[name]).toBe(0o755);
            expect(result.modes[`${name}.bak`]).toBe(0o755);
            expect(result.stdout).toContain(`Rewrote secretlint invocation in ${name}`);
        });

        it.each([[0o755], [0o700], [0o744], [0o644], [0o600], [0o775], [0o555]])("keeps the mode %o of the hook it replaces", (mode: number) => {
            expect.hasAssertions();

            const name = ".husky/pre-commit";
            const result = expectParity(workspace({ ".secretlintignore": "x\n", [name]: hook("secretlint .\n") }), APPLY, { modes: { [name]: mode } });

            expect(result.modes[name]).toBe(mode);
        });

        it("rewrites all three hooks in the order husky, vis, git", () => {
            expect.hasAssertions();

            const result = expectParity(
                workspace({
                    ".git/hooks/pre-commit": hook("secretlint .\n"),
                    ".husky/pre-commit": hook("secretlint --staged\n"),
                    ".secretlintignore": "x\n",
                    ".vis/hooks/pre-commit": hook("secretlint .\n"),
                }),
                APPLY,
                { modes: { ".git/hooks/pre-commit": 0o700, ".husky/pre-commit": 0o755, ".vis/hooks/pre-commit": 0o750 } },
            );

            expect(result.stdout.indexOf(".husky/pre-commit")).toBeLessThan(result.stdout.indexOf(".vis/hooks/pre-commit"));
            expect(result.stdout.indexOf(".vis/hooks/pre-commit")).toBeLessThan(result.stdout.indexOf(".git/hooks/pre-commit"));
        });

        it.each([
            ["Windows line endings", "#!/bin/sh\r\nsecretlint .\r\nnpm test\r\n"],
            ["no trailing newline", "#!/bin/sh\nsecretlint ."],
            ["two invocations", "#!/bin/sh\nsecretlint . && secretlint --staged || exit 1\n"],
            ["a comment that names the tool", "#!/bin/sh\n# run secretlint before commit\nsecretlint .\n"],
            ["a command substitution", "#!/bin/sh\nsecretlint $(git diff --cached --name-only)\n"],
            ["only the tool", "secretlint"],
            ["a NUL byte", "#!/bin/sh\nsecretlint .\u0000x\n"],
        ])("rewrites a hook with %s", (_label: string, content: string) => {
            expect.hasAssertions();

            expectParity(workspace({ ".husky/pre-commit": content, ".secretlintignore": "x\n" }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });
        });

        it("treats a .git that is a file, as in a linked worktree, as holding no hook", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".git": "gitdir: ../.git/worktrees/app\n", ".husky/pre-commit": hook("secretlint .\n"), ".secretlintignore": "x\n" }, { scripts: { a: "secretlint" } }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.stdout).toContain("Rewrote secretlint invocation in .husky/pre-commit");
            expect(result.stdout).not.toContain(".git/hooks");
        });

        it("leaves a hook that does not mention the tool, and takes no backup of it", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".husky/pre-commit": hook("npm test\n# secretlintx\n"), ".secretlintignore": "x\n" }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(Object.keys(result.modes)).not.toContain(".husky/pre-commit.bak");
        });

        it("reports a dry run without touching the hook", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".husky/pre-commit": hook("secretlint .\n"), ".secretlintignore": "x\n" }), DRY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.stdout).toContain("[dry-run] Would rewrite <ROOT>/.husky/pre-commit");
        });
    });

    describe("the order of the effects", () => {
        it("takes each backup before the write or the delete it protects: package.json, the hooks, then the configs", () => {
            expect.hasAssertions();

            const result = expectParity(
                workspace(
                    { ".husky/pre-commit": hook("secretlint .\n"), ".secretlintignore": "dist\n", ".secretlintrc.json": rules("a") },
                    { devDependencies: { secretlint: "1" }, scripts: { scan: "secretlint ." } },
                ),
                APPLY,
                { modes: { ".husky/pre-commit": 0o755 } },
            );

            expect(result.stdout.indexOf("scripts.scan")).toBeLessThan(result.stdout.indexOf("Rewrote secretlint invocation"));
            expect(result.stdout.indexOf("Rewrote secretlint invocation")).toBeLessThan(result.stdout.indexOf("Removed <ROOT>/.secretlintrc.json"));
            expect(result.stdout.indexOf("Removed <ROOT>/.secretlintrc.json")).toBeLessThan(result.stdout.indexOf("Removed <ROOT>/.secretlintignore"));
        });

        it("prints the summary with the counts, the backups, the warnings and the manual steps", () => {
            expect.hasAssertions();

            const result = expectParity(
                workspace({ ".husky/pre-commit": hook("secretlint .\n"), ".secretlintignore": "dist\n", ".secretlintrc.yml": "x" }, { devDependencies: { secretlint: "1" }, scripts: { scan: "secretlint ." } }),
                APPLY,
            );

            expect(result.stdout).toContain("Config files removed: 2");
            expect(result.stdout).toContain("Created 4 .bak file(s)");
            expect(result.stderr).toContain("Warnings:");
        });
    });

    describe("a .bak file that is already there", () => {
        it("keeps one with the same content, and does not count it", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".secretlintrc.json": "{}", ".secretlintrc.json.bak": "{}" }), APPLY);

            expect(result.stdout).not.toContain(".bak file(s)");
        });

        it.each([
            ["a .bak that differs", { ".secretlintrc.json.bak": "old" }],
            ["a .bak that is a link", { ".secretlintrc.json.bak": { link: "other" }, other: "{}" }],
            ["a .bak that is a dangling link", { ".secretlintrc.json.bak": { link: "missing" } }],
            ["a .bak that is a directory", { ".secretlintrc.json.bak/x": "" }],
        ])("hands over %s", (_label: string, extra: Files) => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".secretlintrc.json": "{}", ...extra }), APPLY);
        });

        it("does not look at a backup in a dry run", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".secretlintrc.json": "{}", ".secretlintrc.json.bak": "old" }), DRY);
        });
    });

    describe("what is handed to Node", () => {
        it.each([["--force"], ["--dry-run", "--dry-run"], ["--yes", "-y"], ["--dry-run=true"], ["--no-dry-run"], ["extra"], ["--"], ["--cwd", "packages/a"], ["--debug"]])("hands over `vis migrate secretlint %s`", (...args: string[]) => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".secretlintignore": "x\n" }, { scripts: { a: "secretlint" } }), args);
        });

        it.each([
            ["a script with a non-breaking space after the word", { scripts: { a: "secretlint ." } }],
            ["a script with a non-ASCII letter", { scripts: { a: "secretlint café" } }],
            ["a script with an emoji", { scripts: { a: "echo 😀 && secretlint ." } }],
        ])("hands over %s", (_label: string, manifest: Record<string, unknown>) => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".secretlintignore": "x\n" }, manifest), APPLY);
        });

        it("hands over a hook that mentions the tool and is not ASCII", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".husky/pre-commit": hook("echo café\nsecretlint .\n"), ".secretlintignore": "x\n" }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });
        });

        it("answers a script or hook that does not mention the tool whatever it holds", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".husky/pre-commit": hook("echo café\n"), ".secretlintignore": "x\n" }, { scripts: { a: "echo   café", b: "secretlint ." } }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });
        });

        it.each([
            ["scripts that are a string", '{"scripts":"secretlint ."}'],
            ["scripts that are an array", '{"scripts":["secretlint ."]}'],
            ["devDependencies that are a string", '{"devDependencies":"secretlint"}'],
            ["devDependencies that are an array", '{"devDependencies":["secretlint"]}'],
            ["devDependencies that are true", '{"devDependencies":true}'],
        ])("hands over a package.json with %s", (_label: string, text: string) => {
            expect.hasAssertions();

            expectDelegation(rawManifest(text, { ".secretlintignore": "x\n" }), APPLY);
        });

        it.each([
            ["a duplicate key", '{"scripts":{"a":"secretlint","a":"tsc"}}'],
            ["an integer-like key", '{"scripts":{"1":"secretlint"}}'],
            ["a fraction", '{"version":1.5,"scripts":{"a":"secretlint"}}'],
            ["a __proto__ key", '{"__proto__":{},"scripts":{"a":"secretlint"}}'],
            ["invalid JSON", '{"scripts":{"a":"secretlint"'],
            ["a byte order mark", '﻿{"scripts":{"a":"secretlint"}}'],
        ])("hands over a package.json with %s", (_label: string, text: string) => {
            expect.hasAssertions();

            expectDelegation(rawManifest(text, { ".secretlintignore": "x\n" }), APPLY);
        });

        it.each([
            ["a fraction", '{"rules":[{"id":"a","options":{"n":1.5}}]}'],
            ["invalid JSON", '{"rules":['],
            ["a duplicate key", '{"rules":[],"rules":[]}'],
            ["a byte order mark", '﻿{"rules":[]}'],
            ["rules that are an object", '{"rules":{"id":"a"}}'],
            ["rules that are a string", '{"rules":"abc"}'],
            ["rules that are a number", '{"rules":5}'],
            ["a null rule", '{"rules":[null]}'],
            ["an id that is a number", '{"rules":[{"id":5}]}'],
            ["an id that is a list", '{"rules":[{"id":["a"]}]}'],
            ["nested rules that are an object", '{"rules":[{"id":"a","rules":{"id":"b"}}]}'],
        ])("hands over a JSON config with %s", (_label: string, text: string) => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".secretlintrc.json": text }), APPLY);
            expectDelegation(workspace({ ".secretlintrc": text }), DRY);
        });

        it("hands over a config that is a link, in every format", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".secretlintrc.yml": { link: "real.yml" }, "real.yml": "x" }), APPLY);
            expectDelegation(workspace({ ".secretlintrc.json": { link: "real.json" }, "real.json": "{}" }), APPLY);
        });

        it("hands over a config that is a directory", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".secretlintrc.json/x": "" }), APPLY);
            expectDelegation(workspace({ ".secretlintrc.yml/x": "" }), APPLY);
        });

        it("hands over an ignore file that is a directory, a link or not UTF-8 text", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".secretlintignore/x": "" }), APPLY);
            expectDelegation(workspace({ ".secretlintignore": { link: "real" }, real: "dist\n" }), APPLY);
            expectDelegation(workspace({ ".secretlintignore": Buffer.from([0x64, 0xff, 0x0a]) }), APPLY);
        });

        it("hands over a hook that is a link, a directory or not UTF-8 text, whatever it says", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".husky/pre-commit": { link: "real-hook" }, ".husky/real-hook": hook("secretlint .\n"), ".secretlintignore": "x\n" }), APPLY);
            expectDelegation(workspace({ ".husky/pre-commit/x": "", ".secretlintignore": "x\n" }), APPLY);
            expectDelegation(workspace({ ".husky/pre-commit": Buffer.from([0xff, 0xfe, 0x00]), ".secretlintignore": "x\n" }), APPLY);
        });

        it("hands over a package.json that is a link, a directory or not UTF-8 text", () => {
            expect.hasAssertions();

            expectDelegation({ ".secretlintignore": "x", "package.json": { link: "real.json" }, "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": "packages: []\n", "real.json": '{"scripts":{"a":"secretlint"}}' }, APPLY);
            expectDelegation({ ".secretlintignore": "x\n", "package.json/x": "", "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": "packages: []\n" }, APPLY);
            expectDelegation(workspace({ ".secretlintignore": "x\n", "package.json": Buffer.from([0x7b, 0x22, 0xff, 0x22, 0x3a, 0x31, 0x7d]) }), APPLY);
        });

        it.skipIf(isRoot)("hands over a directory that takes no new file, where only a delete would happen there", () => {
            expect.hasAssertions();

            // The hook directory takes its new files, so the hook is rewritten first; the root is read-only, so neither the backup nor the delete of the config can happen
            // there. Node would fail half way with the hook already rewritten, so the binary must not start.
            expectDelegation(workspace({ ".husky/pre-commit": hook("secretlint .\n"), ".secretlintrc.json": "{}" }), APPLY, { modes: { ".": 0o555, ".husky/pre-commit": 0o755 } });
            unlock();
        });

        it.skipIf(isRoot)("hands over a read-only root when the run only deletes", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".secretlintignore": "dist\n" }), APPLY, { modes: { ".": 0o555 } });
            unlock();
        });

        it.skipIf(isRoot)("hands over a read-only hook directory when a staged file is waiting in the root", () => {
            expect.hasAssertions();

            // `package.json` changes too, so a temporary file is staged in the root before the hook directory refuses one: the root must be left clean.
            expectDelegation(workspace({ ".husky/pre-commit": hook("secretlint .\n"), ".secretlintignore": "x\n" }, { scripts: { scan: "secretlint ." } }), APPLY, { modes: { ".husky": 0o555, ".husky/pre-commit": 0o755 } });
            unlock();
        });
    });

    describe("the config of the workspace", () => {
        it("answers a literal config, one wrapped in defineConfig, and one with only a security block", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".secretlintignore": "x\n", "vis.config.ts": "export default { staged: {} };\n" }, { scripts: { a: "secretlint" } }), APPLY);
            expectParity(
                workspace({ ...VIS_CONFIG_MODULE, ".secretlintignore": "x\n", "vis.config.ts": 'import { defineConfig } from "@visulima/vis/config";\n\nexport default defineConfig({ security: { policies: { firstSeen: { minutes: 2880 } } } });\n' }, {
                    scripts: { a: "secretlint" },
                }),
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

            expectDelegation(workspace({ ".secretlintignore": "x\n", ...files }, { scripts: { a: "secretlint" } }), APPLY);
        });
    });

    describe("the environment", () => {
        it.each(COLOUR_ENVIRONMENTS)("prints the same bytes with %j", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectParity(workspace({ ".secretlintignore": "x\n" }, { scripts: { a: "secretlint" } }), APPLY, {}, environment);
        });

        it.each([{ COLUMNS: "20" }, { COLUMNS: "200" }, { TERM: "dumb" }, { NODE_ENV: "production" }, { LANG: "C" }, { LC_ALL: "C" }, { TZ: "Asia/Tokyo" }])("prints the same bytes with %j", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectParity(workspace({ ".secretlintignore": "x\n" }, { scripts: { a: "secretlint" } }), DRY, {}, environment);
        });

        it.each(DELEGATED_COLOUR_ENVIRONMENTS)("hands %j to Node, which warns about the colour variables", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".secretlintignore": "x\n" }), APPLY, {}, environment);
        });

        it.each([{ NODE_ENV: "test" }, { NODE_ENV: "debug" }, { PAIL_LOG_LEVEL: "debug" }, { DEBUG: "*" }, { CEREBRO_OUTPUT_LEVEL: "8" }])("hands %j to Node", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".secretlintignore": "x\n" }), APPLY, {}, environment);
        });

        it("hands a run outside CI to Node", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".secretlintignore": "x\n" }), APPLY, {}, {}, false);
        });

        it("hands over a workspace that is not a pnpm one", () => {
            expect.hasAssertions();

            expectDelegation({ ".secretlintignore": "x\n", "package-lock.json": "{}", "package.json": '{"name":"x","scripts":{"a":"secretlint"}}' }, APPLY);
        });
    });

    describe("a copy of this monorepo's own files and the synthetic fixtures", () => {
        it("rewrites the package.json of this monorepo, which lists secretlint and a preset, and removes both", () => {
            expect.hasAssertions();

            const result = expectParity(
                {
                    ".editorconfig": fixture("monorepo.editorconfig"),
                    ".secretlintrc.json": fixture("secretlintrc.json"),
                    "package.json": fixture("monorepo-vis.package.json"),
                    "pnpm-lock.yaml": "lockfileVersion: 9\n",
                    "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n',
                },
                APPLY,
            );

            expect(result.stdout).toContain("removed 2 secretlint devDependencies: @secretlint/secretlint-rule-preset-recommend, secretlint");
        });

        it("rewrites the root package.json of this monorepo when only a config is there", () => {
            expect.hasAssertions();

            const result = expectParity(
                { ".secretlintrc": fixture("secretlintrc.json"), "package.json": fixture("monorepo-root.package.json"), "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": 'packages: ["packages/*"]\n' },
                APPLY,
            );

            expect(Object.keys(result.modes)).not.toContain("package.json.bak");
        });

        it.each([[DRY], [APPLY]])("rewrites a synthetic package.json, config, ignore file and hook kept as fixtures (%j)", (args: string[]) => {
            expect.hasAssertions();

            expectParity(
                {
                    ".editorconfig": fixture("monorepo.editorconfig"),
                    ".husky/pre-commit": fixture("husky-pre-commit-secretlint.sh"),
                    ".secretlintignore": fixture("secretlintignore"),
                    ".secretlintrc.json": fixture("secretlintrc.json"),
                    "package.json": fixture("synthetic-secretlint.package.json"),
                    "pnpm-lock.yaml": "lockfileVersion: 9\n",
                    "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n',
                },
                args,
                { modes: { ".husky/pre-commit": 0o755 } },
            );
        });
    });

    describe("what it leaves alone", () => {
        it("creates no directory and leaves no temporary file behind, whatever it finds", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".husky/pre-commit": hook("secretlint .\n"), ".secretlintrc.json": "{}" }, { scripts: { a: "secretlint" } }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.directories).toStrictEqual([".husky"]);
            expect(Object.keys(result.modes).filter((name) => name.endsWith(".tmp"))).toStrictEqual([]);
        });

        it("a dry run writes nothing and removes nothing", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".husky/pre-commit": hook("secretlint .\n"), ".secretlintignore": "dist\n", ".secretlintrc.json": "{}" }, { devDependencies: { secretlint: "1" }, scripts: { a: "secretlint" } }), DRY, {
                modes: { ".husky/pre-commit": 0o755 },
            });

            expect(Object.keys(result.modes).filter((name) => name.endsWith(".bak"))).toStrictEqual([]);
            expect(Object.keys(result.modes)).toContain(".secretlintrc.json");
        });
    });
});
