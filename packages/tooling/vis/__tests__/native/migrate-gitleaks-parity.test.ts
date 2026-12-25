import { existsSync } from "node:fs";
import { join } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS, DELEGATED_COLOUR_ENVIRONMENTS } from "./colour-environments";
import { fixture, isRoot, rawManifest, ToolSuite, unlock, VIS_CONFIG_MODULE, workspace } from "./migrate-tool-parity-harness";
import type { Files } from "./workspace-parity-harness";
import { binary, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis migrate gitleaks` exists twice: the Node handler (`src/commands/migrate/gitleaks.ts`) and the native one
 * (`native/cli/src/migrate/gitleaks.rs`), the dry run and the apply together. The flow keeps the gitleaks config and ignore file,
 * converts a gitleaks report into `.secrets-baseline.json`, rewrites the `gitleaks` invocations of the scripts and of three hooks
 * into `vis secrets`, and drops the gitleaks packages. It prints through the plain `console` of the cerebro toolbox, so the output
 * has no colour, width or clock in it. Every run compares the output, the exit status, every file with its bytes and its mode,
 * and the directories; a hook keeps the mode of the file it replaces, and `package.json` and the baseline are new files with the
 * default mode. What the native side cannot reproduce exactly is handed to Node before anything is written.
 */

const suite = new ToolSuite("gitleaks");
const { expectDelegation, expectParity } = { expectDelegation: suite.expectDelegation.bind(suite), expectParity: suite.expectParity.bind(suite) };

const APPLY = ["--yes"];
const DRY = ["--dry-run"];

/** The shapes of a run that every case is checked in: the dry run, and the apply with and without `--yes`. */
const RUNS: [string[]][] = [[DRY], [APPLY], [[]]];

const report = (...findings: Record<string, unknown>[]): string => `${JSON.stringify(findings, null, 4)}\n`;

const FINDING = { Description: "AWS key", EndColumn: 30, EndLine: 4, Entropy: 3, File: "src/a.ts", Match: "AKIA...", RuleID: "aws-access-token", Secret: "AKIA...", StartColumn: 10, StartLine: 4, Tags: ["aws", "key"] };

/** A hook file with the standard shebang. */
const hook = (body: string): string => `#!/bin/sh\n${body}`;

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis migrate gitleaks: native vs Node", () => {
    beforeAll(() => {
        suite.harness.setup("vis-migrate-gitleaks-parity-");
    });

    afterAll(() => {
        unlock();
        suite.harness.teardown();
    });

    describe("a workspace with nothing to migrate", () => {
        it.each(RUNS)("says so and writes nothing (%j)", (args: string[]) => {
            expect.hasAssertions();

            const result = expectParity(workspace(), args);

            expect(result.stdout).toContain("No gitleaks artifacts found");
            expect(Object.keys(result.modes).filter((name) => name.endsWith(".bak"))).toStrictEqual([]);
        });

        it("leaves a script that mentions the tool alone when no artifact exists", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, { scripts: { scan: "gitleaks detect" } }), APPLY);

            expect(result.stdout).toContain("No gitleaks artifacts found");
        });

        it("accepts a workspace with no package.json at all", () => {
            expect.hasAssertions();

            expectParity({ "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n' }, APPLY);
        });

        it("accepts both spellings of the confirmation flag and either order", () => {
            expect.hasAssertions();

            for (const args of [["-y"], ["--yes", "--dry-run"], ["--dry-run", "-y"]]) {
                expectParity(workspace({ ".gitleaksignore": "abc\n" }), args);
            }
        });
    });

    describe("the config and the ignore file", () => {
        it.each(["gitleaks.toml", ".gitleaks.toml"])("keeps %s and threads it through the scripts and the hook", (name: string) => {
            expect.hasAssertions();

            const result = expectParity(
                workspace({ ".husky/pre-commit": hook("gitleaks protect --staged\n"), [name]: "title = 'x'\n" }, { scripts: { scan: "gitleaks detect --source ." } }),
                APPLY,
            );

            expect(result.stdout).toContain(`Keeping ${name} as-is`);
            expect(result.stdout).toContain(`vis secrets --rules-config ${name}`);
        });

        it("prefers gitleaks.toml when both exist", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".gitleaks.toml": "", "gitleaks.toml": "" }, { scripts: { scan: "gitleaks" } }), APPLY);

            expect(result.stdout).toContain("--rules-config gitleaks.toml");
        });

        it("keeps the ignore file and names it with its absolute path", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".gitleaksignore": "fingerprint\n" }), APPLY);

            expect(result.stdout).toContain("Keeping <ROOT>/.gitleaksignore as-is");
        });

        it.each(RUNS)("reads a config that is a directory as present (%j)", (args: string[]) => {
            expect.hasAssertions();

            expectParity(workspace({ "gitleaks.toml/placeholder": "" }, { scripts: { scan: "gitleaks" } }), args);
        });
    });

    describe("the scripts", () => {
        it.each(RUNS)("rewrites every invocation of the tool and removes both devDependencies (%j)", (args: string[]) => {
            expect.hasAssertions();

            const result = expectParity(
                workspace(
                    { ".gitleaksignore": "x\n" },
                    {
                        devDependencies: { "@gitleaks/cli": "1.0.0", gitleaks: "1.0.0", oxlint: "1.0.0" },
                        scripts: { a: "gitleaks detect --source . -v", b: "gitleaks protect --staged", build: "tsc", c: "gitleaks", d: "gitleaks version" },
                    },
                ),
                args,
            );

            expect(result.stdout.includes("[dry-run] Would update <ROOT>/package.json")).toBe(args.includes("--dry-run"));
        });

        it.each([
            ["chained", "gitleaks detect && pnpm test"],
            ["piped", "gitleaks protect | tee out.log"],
            ["after a semicolon", "echo x; gitleaks detect; echo y"],
            ["twice", "gitleaks detect && gitleaks protect --staged"],
            ["with a tab before the subcommand", "gitleaks\tprotect --staged"],
            ["with a newline before the subcommand", "gitleaks\ndetect x"],
            ["with trailing whitespace", "gitleaks detect  \t"],
            ["with leading whitespace", "  gitleaks detect"],
            ["with a subcommand that is longer", "gitleaks detectx --source ."],
            ["with a subcommand that is shorter", "gitleaks detec --source ."],
            ["in a path", "./node_modules/.bin/gitleaks detect"],
            ["after a dash", "my-gitleaks detect"],
            ["in a quoted argument", "echo 'run gitleaks detect'"],
            ["with an environment prefix", "CI=1 gitleaks detect --redact"],
            ["after a subshell", "(gitleaks detect) && echo"],
            ["with the flags of a redirect", "gitleaks detect > out.txt 2>&1"],
            ["that is only the word", "gitleaks"],
            ["with a carriage return", "gitleaks detect\r\necho"],
            ["with the other tools too", "secretlint . && gitleaks detect"],
            ["with a dollar sign in the arguments", "gitleaks detect --report $REPORT"],
        ])("rewrites a script that runs it %s", (_label: string, script: string) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".gitleaksignore": "x\n" }, { scripts: { scan: script } }), APPLY);

            expect(result.stdout).toContain("-> ");
        });

        it.each([["after an underscore", "_gitleaks detect"], ["followed by an underscore", "gitleaks_x detect"], ["followed by a digit", "gitleaks2"], ["as part of a word", "xgitleaks detect"], ["with the word in capitals", "GITLEAKS detect"]])(
            "leaves a script that runs it %s",
            (_label: string, script: string) => {
                expect.hasAssertions();

                const result = expectParity(workspace({ ".gitleaksignore": "x\n" }, { scripts: { scan: script } }), APPLY);

                expect(result.stdout).not.toContain("-> ");
            },
        );

        it("leaves a script that merely resembles the tool, and counts nothing", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".gitleaksignore": "x\n" }, { scripts: { a: "gitleaksx", b: "xgitleaks", c: "gitleaks2 run", d: "echo gitleak" } }), APPLY);

            expect(result.stdout).not.toContain("scripts.");
            expect(Object.keys(result.modes)).not.toContain("package.json.bak");
        });

        it("skips scripts that are not strings", () => {
            expect.hasAssertions();

            expectParity(rawManifest('{"name":"x","scripts":{"a":1,"b":null,"c":["gitleaks"],"d":{"x":"gitleaks"},"e":"gitleaks detect"}}\n', { ".gitleaksignore": "x\n" }), APPLY);
        });

        it.each([[null], [false], [0], [""]])("skips a falsy scripts value (%j)", (scripts: unknown) => {
            expect.hasAssertions();

            expectParity(workspace({ ".gitleaksignore": "x\n" }, { devDependencies: { gitleaks: "1" }, scripts }), APPLY);
        });

        it("removes only the devDependencies, and not the same names under dependencies", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".gitleaksignore": "x\n" }, { dependencies: { gitleaks: "1" }, devDependencies: { "@gitleaks/cli": "1" } }), APPLY);
        });

        it.each([[null], [false], [0], [""]])("skips a falsy devDependencies value (%j)", (devDependencies: unknown) => {
            expect.hasAssertions();

            expectParity(workspace({ ".gitleaksignore": "x\n" }, { devDependencies, scripts: { a: "gitleaks" } }), APPLY);
        });

        it("writes nothing when the scripts hold no invocation and no package is installed", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".gitleaksignore": "x\n" }, { scripts: { build: "tsc" } }), APPLY);

            expect(Object.keys(result.modes)).not.toContain("package.json.bak");
        });
    });

    describe("package.json", () => {
        const scripted = { devDependencies: { gitleaks: "1" }, scripts: { b: "gitleaks detect", build: "tsc" } };

        it.each([
            ["two spaces", 2],
            ["four spaces", 4],
            ["a tab", "\t"],
            ["three spaces", 3],
            ["ten spaces", 10],
            ["twelve spaces", 12],
        ])("keeps the indent of the file (%s)", (_label: string, indent: number | string) => {
            expect.hasAssertions();

            expectParity(rawManifest(`${JSON.stringify({ name: "x", ...scripted }, null, indent)}\n`, { ".gitleaksignore": "x\n" }), APPLY);
        });

        it("uses four spaces for a file with no indented line", () => {
            expect.hasAssertions();

            expectParity(rawManifest(`${JSON.stringify({ name: "x", ...scripted })}\n`, { ".gitleaksignore": "x\n" }), APPLY);
        });

        it("writes a file that had Windows line endings with Unix ones, and ends it with a newline", () => {
            expect.hasAssertions();

            expectParity(rawManifest(JSON.stringify({ name: "x", ...scripted }, null, 2).replaceAll("\n", "\r\n"), { ".gitleaksignore": "x\n" }), APPLY);
        });

        it("keeps the order of the keys and the text of the other values", () => {
            expect.hasAssertions();

            expectParity(
                rawManifest(
                    `{\n  "z": [1, 2, {"a": null}],\n  "name": "caf\\u00e9 \\"quoted\\" \\u2028 \\ud83d\\ude00",\n  "scripts": {"b": "gitleaks detect", "a": "tsc"},\n  "devDependencies": {"gitleaks": "1", "b": "2"},\n  "empty": {},\n  "list": [],\n  "n": -12,\n  "t": true,\n  "path": "a\\/b"\n}`,
                    { ".gitleaksignore": "x\n" },
                ),
                APPLY,
            );
        });

        it.each([[0o644], [0o600], [0o664], [0o755]])("writes the new package.json with the default mode and keeps a backup with the old one (%o)", (mode: number) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".gitleaksignore": "x\n" }, scripted), APPLY, { modes: { "package.json": mode } });

            expect(result.modes["package.json"]).toBe(0o644);
            expect(result.modes["package.json.bak"]).toBe(mode);
        });

        it("replaces the file with a new one, so a hard link to it keeps the old content", () => {
            expect.hasAssertions();

            const original = `${JSON.stringify({ name: "root", private: true, ...scripted }, null, 2)}\n`;
            const result = expectParity({ ...workspace({ ".gitleaksignore": "x\n" }), "package.json": original }, APPLY, { links: { "package.linked.json": "package.json" } });

            expect(result.tree["package.linked.json"]).toBe(Buffer.from(original).toString("hex"));
            expect(result.tree["package.json"]).not.toBe(result.tree["package.linked.json"]);
        });

        it("reads indent from .editorconfig first", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".editorconfig": "root = true\n[*]\nindent_style = tab\n", ".gitleaksignore": "x\n" }, scripted), APPLY);
            expectParity(workspace({ ".editorconfig": "root = true\n[*]\nindent_style = space\nindent_size = 3\n", ".gitleaksignore": "x\n" }, scripted), APPLY);
        });

        it("skips .editorconfig when the config says editorconfig: false", () => {
            expect.hasAssertions();

            expectParity(
                workspace({ ".editorconfig": "root = true\n[*]\nindent_style = tab\n", ".gitleaksignore": "x\n", "vis.config.ts": "export default { editorconfig: false };\n" }, scripted),
                APPLY,
            );
        });

        it("rewrites a package.json that is exactly what a minimal project has", () => {
            expect.hasAssertions();

            expectParity(rawManifest('{"scripts":{"a":"gitleaks"}}', { ".gitleaksignore": "x" }), APPLY);
        });
    });

    describe("the hooks", () => {
        it.each([".husky/pre-commit", ".vis/hooks/pre-commit", ".git/hooks/pre-commit"])("rewrites the invocation in %s and keeps the mode of the file", (name: string) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".gitleaksignore": "x\n", [name]: hook("gitleaks protect --staged -v\nnpm test\n") }), APPLY, { modes: { [name]: 0o755 } });

            expect(result.modes[name]).toBe(0o755);
            expect(result.modes[`${name}.bak`]).toBe(0o755);
            expect(result.stdout).toContain(`Rewrote gitleaks invocation in ${name}`);
        });

        it.each([[0o755], [0o700], [0o744], [0o644], [0o600], [0o775], [0o555]])("keeps the mode %o of the hook it replaces", (mode: number) => {
            expect.hasAssertions();

            const name = ".husky/pre-commit";
            const result = expectParity(workspace({ ".gitleaksignore": "x\n", [name]: hook("gitleaks protect\n") }), APPLY, { modes: { [name]: mode } });

            expect(result.modes[name]).toBe(mode);
        });

        // Some systems drop the set-id bits when the group of the file is not the user's, so only the parity of the two sides is asserted for them.
        it.each([[0o4755], [0o2755]])("treats the set-id mode %o of the hook as Node does", (mode: number) => {
            expect.hasAssertions();

            const name = ".husky/pre-commit";

            expectParity(workspace({ ".gitleaksignore": "x\n", [name]: hook("gitleaks protect\n") }), APPLY, { modes: { [name]: mode } });
        });

        it("rewrites all three hooks in the order husky, vis, git", () => {
            expect.hasAssertions();

            const result = expectParity(
                workspace({
                    ".git/hooks/pre-commit": hook("gitleaks protect\n"),
                    ".gitleaksignore": "x\n",
                    ".husky/pre-commit": hook("gitleaks protect --staged\n"),
                    ".vis/hooks/pre-commit": hook("gitleaks detect\n"),
                }),
                APPLY,
                { modes: { ".git/hooks/pre-commit": 0o700, ".husky/pre-commit": 0o755, ".vis/hooks/pre-commit": 0o750 } },
            );

            expect(result.stdout.indexOf(".husky/pre-commit")).toBeLessThan(result.stdout.indexOf(".vis/hooks/pre-commit"));
            expect(result.stdout.indexOf(".vis/hooks/pre-commit")).toBeLessThan(result.stdout.indexOf(".git/hooks/pre-commit"));
        });

        it.each([
            ["Windows line endings", "#!/bin/sh\r\ngitleaks protect --staged\r\nnpm test\r\n"],
            ["no trailing newline", "#!/bin/sh\ngitleaks protect --staged"],
            ["two invocations", "#!/bin/sh\ngitleaks protect && gitleaks detect --source . || exit 1\n"],
            ["a comment that names the tool", "#!/bin/sh\n# run gitleaks protect before commit\ngitleaks protect --staged\n"],
            ["the husky bootstrap", '#!/usr/bin/env sh\n. "$(dirname -- "$0")/_/husky.sh"\n\ngitleaks protect --staged --verbose\nnpx lint-staged\n'],
            ["a path", "#!/bin/sh\n$HOME/bin/gitleaks protect --staged\n"],
            ["an empty line and trailing spaces", "#!/bin/sh\n\ngitleaks protect --staged   \n\n"],
            ["only the tool", "gitleaks"],
            ["a NUL byte", "#!/bin/sh\ngitleaks protect\u0000x\n"],
            ["a form feed after the word", "gitleaks\fprotect --staged\n"],
        ])("rewrites a hook with %s", (_label: string, content: string) => {
            expect.hasAssertions();

            expectParity(workspace({ ".gitleaksignore": "x\n", ".husky/pre-commit": content }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });
        });

        it("treats a .git that is a file, as in a linked worktree, as holding no hook", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".git": "gitdir: ../.git/worktrees/app\n", ".gitleaksignore": "x\n", ".husky/pre-commit": hook("gitleaks protect\n") }, { scripts: { a: "gitleaks" } }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.stdout).toContain("Rewrote gitleaks invocation in .husky/pre-commit");
            expect(result.stdout).not.toContain(".git/hooks");
        });

        it("leaves a hook that does not mention the tool, and takes no backup of it", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".gitleaksignore": "x\n", ".husky/pre-commit": hook("npm test\n# gitleaksx\n") }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(Object.keys(result.modes)).not.toContain(".husky/pre-commit.bak");
        });

        it("reports a dry run without touching the hook", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".gitleaksignore": "x\n", ".husky/pre-commit": hook("gitleaks protect\n") }), DRY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.stdout).toContain("[dry-run] Would rewrite <ROOT>/.husky/pre-commit");
        });

        it("reads a hook that is not UTF-8 text as Node does: by handing it over", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".gitleaksignore": "x\n", ".husky/pre-commit": Buffer.from([0x23, 0x21, 0x0a, 0x67, 0x69, 0x74, 0x6c, 0x65, 0x61, 0x6b, 0x73, 0x0a, 0xff, 0x0a]) }), APPLY);
        });

        it("hands over any hook that is not UTF-8 text, whether it mentions the tool or not, because the flow reads every hook that exists", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".gitleaksignore": "x\n", ".husky/pre-commit": Buffer.from([0xff, 0xfe, 0x00]) }), APPLY);
        });
    });

    describe("the report", () => {
        it.each(RUNS)("converts a gitleaks report into .secrets-baseline.json (%j)", (args: string[]) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ "baseline.json": report({ ...FINDING, Entropy: 3 }, { RuleID: "x" }) }), args);

            expect(result.stdout).toContain("2 findings");
        });

        it.each(["gitleaks-report.json", ".gitleaks-report.json", "baseline.json"])("reads the report candidate %s", (name: string) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ [name]: report({ ...FINDING, Entropy: 0 }) }), APPLY);

            expect(result.stdout).toContain(`Converted <ROOT>/${name} -> <ROOT>/.secrets-baseline.json`);
            expect(Object.keys(result.modes)).toContain(`${name}.bak`);
        });

        it("takes the first candidate that is a gitleaks report", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".gitleaks-report.json": '[{"a":1}]', "baseline.json": report({ ...FINDING, Entropy: 0 }), "gitleaks-report.json": "[]\n" }), APPLY);
        });

        it.each([
            ["an empty array", "[]"],
            ["an object", '{"RuleID":"x"}'],
            ["an array of numbers", "[1,2]"],
            ["an array whose first entry has no RuleID", '[{"ruleId":"x"}]'],
            ["an array whose first entry is an array", "[[]]"],
            ["an array whose first entry is null", "[null]"],
        ])("does not take %s for a report", (_label: string, text: string) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ "baseline.json": text }), APPLY);

            expect(result.stdout).toContain("No gitleaks artifacts found");
        });

        it("fills in what a finding lacks and keeps what it has", () => {
            expect.hasAssertions();

            expectParity(
                workspace({
                    "baseline.json": report(
                        { RuleID: "a", StartLine: 7 },
                        { Description: null, EndLine: 9, File: "x", RuleID: "b", StartLine: 7, Tags: null },
                        { Description: { nested: [1, 2] }, RuleID: "c", Secret: 12, Tags: ["a", { b: 1 }] },
                        { EndLine: 0, Entropy: 0, RuleID: "d", StartLine: 0 },
                    ),
                }),
                APPLY,
            );
        });

        it("converts the entries that are not objects as findings with no fields", () => {
            expect.hasAssertions();

            expectParity(workspace({ "baseline.json": '[{"RuleID":"a"},1,"two",[3],true]' }), APPLY);
        });

        it("indents the baseline with .editorconfig, and with four spaces otherwise", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".editorconfig": "root = true\n[*]\nindent_style = tab\n", "baseline.json": report({ RuleID: "a" }) }), APPLY);
            expectParity(workspace({ ".editorconfig": "root = true\n[*]\nindent_size = 2\n", "baseline.json": report({ RuleID: "a" }) }), APPLY);
            expectParity(workspace({ "baseline.json": '[{"RuleID":"a"}]' }), APPLY);
        });

        it("leaves an existing .secrets-baseline.json alone and says so on stderr", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".secrets-baseline.json": "[]\n", "baseline.json": report({ RuleID: "a" }) }), APPLY);

            expect(result.stderr).toContain(".secrets-baseline.json already exists");
            expect(Object.keys(result.modes)).not.toContain("baseline.json.bak");
        });

        it("writes the baseline with the default mode and keeps the report's mode in the backup", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ "baseline.json": report({ RuleID: "a" }) }), APPLY, { modes: { "baseline.json": 0o600 } });

            expect(result.modes[".secrets-baseline.json"]).toBe(0o644);
            expect(result.modes["baseline.json.bak"]).toBe(0o600);
            expect(result.modes["baseline.json"]).toBe(0o600);
        });

        it("replaces a dangling link where the baseline goes, as Node does", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".secrets-baseline.json": { link: "missing.json" }, "baseline.json": report({ RuleID: "a" }) }), APPLY);
        });
    });

    describe("the order of the effects", () => {
        it("takes each backup before the write it protects, report, package.json and then the hooks", () => {
            expect.hasAssertions();

            const result = expectParity(
                workspace(
                    { ".husky/pre-commit": hook("gitleaks protect\n"), "baseline.json": report({ RuleID: "a" }), "gitleaks.toml": "" },
                    { devDependencies: { gitleaks: "1" }, scripts: { scan: "gitleaks detect" } },
                ),
                APPLY,
                { modes: { ".husky/pre-commit": 0o755 } },
            );

            expect(result.stdout.indexOf("Converted")).toBeLessThan(result.stdout.indexOf("scripts.scan"));
            expect(result.stdout.indexOf("removed devDependency")).toBeLessThan(result.stdout.indexOf("Rewrote gitleaks invocation"));
        });

        it("prints the summary with the counts, the backups and the manual steps", () => {
            expect.hasAssertions();

            const result = expectParity(
                workspace(
                    { ".gitleaks.toml": "", ".husky/pre-commit": hook("gitleaks protect\n"), ".secrets-baseline.json": "[]", "baseline.json": report({ RuleID: "a" }) },
                    { devDependencies: { "@gitleaks/cli": "1", gitleaks: "1" }, scripts: { scan: "gitleaks detect" } },
                ),
                APPLY,
            );

            expect(result.stdout).toContain("Created 2 .bak file(s)");
            expect(result.stdout).toContain("Manual steps required:");
            expect(result.stderr).toContain("Warnings:");
        });
    });

    describe("a .bak file that is already there", () => {
        it("keeps one with the same content and does not count it", () => {
            expect.hasAssertions();

            const manifest = `${JSON.stringify({ name: "root", private: true, scripts: { a: "gitleaks" } }, null, 2)}\n`;
            const result = expectParity({ ...workspace({ ".gitleaksignore": "x\n" }), "package.json": manifest, "package.json.bak": manifest }, APPLY);

            expect(result.stdout).not.toContain(".bak file(s)");
        });

        it.each([
            ["a .bak that differs", { "package.json.bak": "old\n" }],
            ["a .bak that is a link to something else", { other: "x", "package.json.bak": { link: "other" } }],
            ["a .bak that is a dangling link", { "package.json.bak": { link: "missing" } }],
            ["a .bak that is a directory", { "package.json.bak/x": "" }],
        ])("hands over %s", (_label: string, extra: Files) => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".gitleaksignore": "x\n", ...extra }, { scripts: { a: "gitleaks" } }), APPLY);
        });

        it("hands over a hook backup that differs", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".gitleaksignore": "x\n", ".husky/pre-commit": hook("gitleaks\n"), ".husky/pre-commit.bak": "old" }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });
        });

        it("does not look at a backup in a dry run", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".gitleaksignore": "x\n", "package.json.bak": "old" }, { scripts: { a: "gitleaks" } }), DRY);
        });
    });

    describe("what is handed to Node", () => {
        it.each([["--force"], ["--dry-run", "--dry-run"], ["--yes", "--yes"], ["--yes", "-y"], ["--dry-run=true"], ["--no-dry-run"], ["extra"], ["--"], ["--cwd", "packages/a"], ["--debug"], ["--json"]])(
            "hands over `vis migrate gitleaks %s`",
            (...args: string[]) => {
                expect.hasAssertions();

                expectDelegation(workspace({ ".gitleaksignore": "x\n" }, { scripts: { a: "gitleaks" } }), args);
            },
        );

        it.each([
            ["a script with a non-breaking space after the word", { scripts: { a: "gitleaks detect" } }],
            ["a script with a non-ASCII letter next to the word", { scripts: { a: "gitleaks detect --label café" } }],
            ["a script with an emoji", { scripts: { a: "echo 😀 && gitleaks detect" } }],
        ])("hands over %s", (_label: string, manifest: Record<string, unknown>) => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".gitleaksignore": "x\n" }, manifest), APPLY);
        });

        it("hands over a hook that mentions the tool and is not ASCII", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".gitleaksignore": "x\n", ".husky/pre-commit": hook("echo café\ngitleaks protect\n") }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });
        });

        it("answers a script or hook that does not mention the tool whatever it holds", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".gitleaksignore": "x\n", ".husky/pre-commit": hook("echo café\n") }, { scripts: { a: "echo   café", b: "gitleaks detect" } }), APPLY, {
                modes: { ".husky/pre-commit": 0o755 },
            });
        });

        it.each([
            ["scripts that are a string", '{"scripts":"gitleaks detect"}'],
            ["scripts that are an array", '{"scripts":["gitleaks detect"]}'],
            ["scripts that are a number", '{"scripts":1}'],
            ["devDependencies that are a string", '{"devDependencies":"gitleaks"}'],
            ["devDependencies that are an array", '{"devDependencies":["gitleaks"]}'],
            ["devDependencies that are true", '{"devDependencies":true}'],
        ])("hands over a package.json with %s", (_label: string, text: string) => {
            expect.hasAssertions();

            expectDelegation(rawManifest(text, { ".gitleaksignore": "x\n" }), APPLY);
        });

        it.each([
            ["a duplicate key", '{"scripts":{"a":"gitleaks","a":"tsc"}}'],
            ["an integer-like key", '{"scripts":{"1":"gitleaks"}}'],
            ["a fraction", '{"version":1.5,"scripts":{"a":"gitleaks"}}'],
            ["an exponent", '{"n":1e3,"scripts":{"a":"gitleaks"}}'],
            ["a __proto__ key", '{"__proto__":{},"scripts":{"a":"gitleaks"}}'],
            ["invalid JSON", '{"scripts":{"a":"gitleaks"'],
            ["a trailing comma", '{"scripts":{"a":"gitleaks"},}'],
            ["a byte order mark", '﻿{"scripts":{"a":"gitleaks"}}'],
            ["comments", '{/* c */"scripts":{"a":"gitleaks"}}'],
        ])("hands over a package.json with %s", (_label: string, text: string) => {
            expect.hasAssertions();

            expectDelegation(rawManifest(text, { ".gitleaksignore": "x\n" }), APPLY);
        });

        it("hands over a package.json that is not UTF-8 text", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".gitleaksignore": "x\n", "package.json": Buffer.from([0x7b, 0x22, 0xff, 0x22, 0x3a, 0x31, 0x7d]) }), APPLY);
        });

        it("hands over a package.json that is a directory", () => {
            expect.hasAssertions();

            expectDelegation({ ".gitleaksignore": "x\n", "package.json/x": "", "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": "packages: []\n" }, APPLY);
        });

        it.each([
            ["a report with a fractional entropy", { "baseline.json": report({ ...FINDING, Entropy: 3.52 }) }],
            ["a report with an exponent", { "baseline.json": '[{"RuleID":"a","Entropy":1e2}]' }],
            ["a report with a null entry after the first", { "baseline.json": '[{"RuleID":"a"},null]' }],
            ["a report with a duplicate key", { "baseline.json": '[{"RuleID":"a","RuleID":"b"}]' }],
            ["a report candidate that is not JSON", { "gitleaks-report.json": "not json" }],
            ["a report candidate that is a directory", { "gitleaks-report.json/x": "" }],
        ])("hands over %s", (_label: string, files: Files) => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".gitleaksignore": "x\n", ...files }), APPLY);
        });

        it("hands over a hook that is a link", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".gitleaksignore": "x\n", ".husky/pre-commit": { link: "real-hook" }, ".husky/real-hook": hook("gitleaks protect\n") }), APPLY);
        });

        it("hands over a package.json that is a link", () => {
            expect.hasAssertions();

            expectDelegation({ ".gitleaksignore": "x", "package.json": { link: "real.json" }, "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": "packages: []\n", "real.json": '{"scripts":{"a":"gitleaks"}}' }, APPLY);
        });

        it("hands over a hook that is a directory", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".gitleaksignore": "x\n", ".husky/pre-commit/x": "" }), APPLY);
        });

        it.skipIf(isRoot)("hands over a directory that takes no new file", () => {
            expect.hasAssertions();

            // Neither the backup nor the hook can be written into a read-only hook directory: Node fails half way, so the binary must not start.
            // `package.json` changes too, so a temporary file is staged in the root before the hook directory refuses one: the root must be left clean.
            expectDelegation(workspace({ ".gitleaksignore": "x\n", ".husky/pre-commit": hook("gitleaks protect\n") }, { scripts: { scan: "gitleaks detect" } }), APPLY, { modes: { ".husky": 0o555, ".husky/pre-commit": 0o755 } });
            unlock();
        });

        it.skipIf(isRoot)("hands over a root that takes no new file", () => {
            expect.hasAssertions();

            // The workspace root itself is read-only, so neither package.json.bak nor the new package.json can be written.
            expectDelegation(workspace({ ".gitleaksignore": "x\n" }, { scripts: { a: "gitleaks" } }), APPLY, { modes: { ".": 0o555 } });
            unlock();
        });
    });

    describe("the config of the workspace", () => {
        it("answers a literal config, one wrapped in defineConfig, and one with only a security block", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".gitleaksignore": "x\n", "vis.config.ts": "export default { staged: {} };\n" }, { scripts: { a: "gitleaks" } }), APPLY);
            expectParity(
                workspace({ ...VIS_CONFIG_MODULE, ".gitleaksignore": "x\n", "vis.config.ts": 'import { defineConfig } from "@visulima/vis/config";\n\nexport default defineConfig({ security: { policies: { firstSeen: { minutes: 2880 } } } });\n' }, {
                    scripts: { a: "gitleaks" },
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

            expectDelegation(workspace({ ".gitleaksignore": "x\n", ...files }, { scripts: { a: "gitleaks" } }), APPLY);
        });
    });

    describe("the environment", () => {
        it.each(COLOUR_ENVIRONMENTS)("prints the same bytes with %j", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectParity(workspace({ ".gitleaksignore": "x\n" }, { scripts: { a: "gitleaks" } }), APPLY, {}, environment);
        });

        it.each([{ COLUMNS: "20" }, { COLUMNS: "200" }, { TERM: "dumb" }, { TERM: "xterm" }, { NODE_ENV: "production" }, { LANG: "C" }, { LC_ALL: "C" }, { TZ: "Asia/Tokyo" }])("prints the same bytes with %j", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectParity(workspace({ ".gitleaksignore": "x\n" }, { scripts: { a: "gitleaks" } }), DRY, {}, environment);
        });

        it.each(DELEGATED_COLOUR_ENVIRONMENTS)("hands %j to Node, which warns about the colour variables", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".gitleaksignore": "x\n" }), APPLY, {}, environment);
        });

        it.each([{ NODE_ENV: "test" }, { NODE_ENV: "debug" }, { PAIL_LOG_LEVEL: "debug" }, { DEBUG: "*" }, { CEREBRO_OUTPUT_LEVEL: "8" }])("hands %j to Node", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".gitleaksignore": "x\n" }), APPLY, {}, environment);
        });

        it("hands a run outside CI to Node", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".gitleaksignore": "x\n" }), APPLY, {}, {}, false);
        });
    });

    describe("a workspace the binary does not answer from", () => {
        it("hands over a workspace that is not a pnpm one", () => {
            expect.hasAssertions();

            expectDelegation({ ".gitleaksignore": "x\n", "package-lock.json": "{}", "package.json": '{"name":"x","scripts":{"a":"gitleaks"}}' }, APPLY);
        });

        it("hands over a run in a project below the root", () => {
            expect.hasAssertions();

            const files = workspace({ ".gitleaksignore": "x\n", "packages/a/package.json": '{"name":"a"}' });
            const [nodeRoot, nativeRoot] = suite.harness.pair(files);

            const node = suite.harness.runNode(APPLY, join(nodeRoot, "packages/a"));
            const declined = suite.harness.runNative(APPLY, join(nativeRoot, "packages/a"));

            expect(declined.status).toBe(70);
            expect(node.status).toBe(0);
        });
    });

    describe("a copy of this monorepo's own files", () => {
        const tooled = (text: string): string => {
            const document = JSON.parse(text) as { devDependencies?: Record<string, string>; scripts?: Record<string, string> };

            document.scripts = { ...document.scripts, "secrets:scan": "gitleaks detect --source . --no-banner && echo ok" };
            document.devDependencies = { ...document.devDependencies, gitleaks: "8.0.0" };

            const indent = /\n([ \t]+)/.exec(text)?.[1] ?? "    ";

            return `${JSON.stringify(document, null, indent)}\n`;
        };

        it.each([["monorepo-root.package.json"], ["monorepo-vis.package.json"]])("rewrites %s with a gitleaks script and package added", (name: string) => {
            expect.hasAssertions();

            const result = expectParity(
                {
                    ".editorconfig": fixture("monorepo.editorconfig"),
                    ".gitleaksignore": fixture("monorepo.gitleaksignore"),
                    ".husky/pre-commit": hook("gitleaks protect --staged\npnpm lint-staged\n"),
                    "package.json": tooled(fixture(name)),
                    "pnpm-lock.yaml": "lockfileVersion: 9\n",
                    "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n',
                },
                APPLY,
                { modes: { ".husky/pre-commit": 0o755 } },
            );

            expect(result.stdout).toContain("removed devDependency: gitleaks");
        });

        it("rewrites a synthetic package.json, report and hook kept as fixtures", () => {
            expect.hasAssertions();

            const result = expectParity(
                {
                    ".editorconfig": fixture("monorepo.editorconfig"),
                    ".gitleaks.toml": "title = 'synthetic'\n",
                    ".husky/pre-commit": fixture("husky-pre-commit.sh"),
                    "gitleaks-report.json": fixture("gitleaks-report.json"),
                    "package.json": fixture("synthetic-gitleaks.package.json"),
                    "pnpm-lock.yaml": "lockfileVersion: 9\n",
                    "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n',
                },
                APPLY,
                { modes: { ".husky/pre-commit": 0o755 } },
            );

            expect(result.stdout).toContain("2 findings");
            expect(result.stdout).toContain('"gitleaks protect --staged" -> "vis secrets --rules-config .gitleaks.toml"');
        });

        it.each([[DRY], [APPLY]])("answers the synthetic fixtures with %j as well", (args: string[]) => {
            expect.hasAssertions();

            expectParity(
                {
                    ".gitleaksignore": fixture("monorepo.gitleaksignore"),
                    ".vis/hooks/pre-commit": fixture("husky-pre-commit.sh"),
                    "package.json": fixture("synthetic-gitleaks.package.json"),
                    "pnpm-lock.yaml": "lockfileVersion: 9\n",
                    "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n',
                },
                args,
                { modes: { ".vis/hooks/pre-commit": 0o750 } },
            );
        });

        it("leaves the package.json of this monorepo alone when it names no gitleaks", () => {
            expect.hasAssertions();

            const result = expectParity({ ".gitleaksignore": fixture("monorepo.gitleaksignore"), "package.json": fixture("monorepo-vis.package.json"), "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": 'packages: ["packages/*"]\n' }, APPLY);

            expect(Object.keys(result.modes)).not.toContain("package.json.bak");
        });
    });

    describe("what it leaves alone", () => {
        it("creates no directory, whatever it finds", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".husky/pre-commit": hook("gitleaks protect\n"), "baseline.json": report({ RuleID: "a" }) }, { scripts: { a: "gitleaks" } }), APPLY, {
                modes: { ".husky/pre-commit": 0o755 },
            });

            expect(result.directories).toStrictEqual([".husky"]);
        });

        it("a dry run writes nothing and creates nothing", () => {
            expect.hasAssertions();

            const files = workspace({ ".gitleaks.toml": "", ".husky/pre-commit": hook("gitleaks protect\n"), "baseline.json": report({ RuleID: "a" }) }, { devDependencies: { gitleaks: "1" }, scripts: { a: "gitleaks" } });
            const result = expectParity(files, DRY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(Object.keys(result.modes).filter((name) => name.endsWith(".bak"))).toStrictEqual([]);
            expect(result.modes[".secrets-baseline.json"]).toBeUndefined();
        });

        it("never leaves a temporary file behind", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".husky/pre-commit": hook("gitleaks protect\n") }, { devDependencies: { gitleaks: "1" }, scripts: { a: "gitleaks" } }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(Object.keys(result.modes).filter((name) => name.endsWith(".tmp"))).toStrictEqual([]);
        });
    });
});
