import { chmodSync, existsSync, lstatSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isMainThread } from "node:worker_threads";

import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Fixture, Side } from "./destructive-parity-harness";
import { DestructiveSuite, snapshot } from "./destructive-parity-harness";
import { binary, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis hook add secrets` exists twice: the Node handler (`executeAdd` in `src/commands/hook/handler.ts`) and the native path
 * (`native/cli/src/hook/add.rs`). It creates or rewrites the `pre-commit` file of the hooks directory, so every case runs both sides on
 * identical throwaway workspaces and compares stdout, stderr, the exit status and the whole state left on disk, modes included (see
 * `destructive-parity-harness.ts`). The two mistakes a user can make (an unknown target, a missing hooks directory) are `VisUserError`s,
 * which Node prints as the message alone with exit status 1; the binary answers those too. A run the binary declines must hand the call to
 * Node before it prints or writes anything, which the delegation cases check on a third, untouched copy of the tree.
 */

const suite = new DestructiveSuite(["hook", "add"]);

const MARKER = "# vis:secrets-hook";
const KEEP: Fixture = { workspace: { ".vis/hooks/.keep": "" } };

const withHook = (content: string, directory = ".vis/hooks"): Fixture => {
    return { workspace: { [`${directory}/pre-commit`]: content } };
};

const modeOf = (side: Side, path: string): string => (lstatSync(join(side.root, path)).mode % 0o1_0000).toString(8);

const decline = (fixture: Fixture, args: string[], extra: Record<string, string> = {}, options: { ci?: boolean; prepare?: (side: Side) => void } = {}): void => {
    suite.expectDelegation(fixture, args, extra, options);
};

/** Directories made read-only by a case; they are made writable again so the scratch directory can be removed. */
const locked: string[] = [];

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis hook add secrets: native vs Node", () => {
    beforeAll(() => {
        suite.setup("vis-hook-add-parity-");
    });

    afterEach(() => {
        for (const directory of locked.splice(0)) {
            if (existsSync(directory)) {
                chmodSync(directory, 0o755);
            }
        }
    });

    afterAll(() => {
        suite.teardown();
    });

    describe("creates the hook", () => {
        it("in the default directory, at mode 755", () => {
            expect.hasAssertions();

            const result = suite.expectParity(KEEP, ["secrets"]);

            expect(result.stdout).toMatch(/^Created .*\/\.vis\/hooks\/pre-commit with a secrets-scan pre-commit check\.\n$/);
            expect(result.stderr).toBe("");
            expect(result.status).toBe(0);
        });

        it("with the script of the handler", () => {
            expect.hasAssertions();

            const { native } = suite.sides(KEEP);

            suite.harness.runNative(["secrets"], native.workspace, { HOME: native.home });

            expect(readFileSync(join(native.root, ".vis/hooks/pre-commit"), "utf8")).toBe(
                `#!/usr/bin/env sh\n${MARKER}\n# Scan staged files for secrets before each commit. Remove this block or the whole file to disable.\npnpm exec vis secrets --staged --quiet || exit 1\n`,
            );
            expect(modeOf(native, ".vis/hooks/pre-commit")).toBe("755");
        });

        it.each([
            [["secrets", "--hooks-dir", ".githooks"], ".githooks"],
            [["secrets", "--hooks-dir=ci/hooks"], "ci/hooks"],
            [["--hooks-dir", "a/b/c/d", "secrets"], "a/b/c/d"],
            [["--hooks-dir=_hooks.d", "secrets"], "_hooks.d"],
            [["secrets", "--hooks-dir=a..b"], "a..b"],
        ])("in the directory given as %j", (args, directory) => {
            expect.hasAssertions();

            suite.expectParity({ workspace: { [`${directory}/.keep`]: "" } }, args);
        });

        it("with the pnpm line whatever other lockfile the workspace has", () => {
            expect.hasAssertions();

            const result = suite.expectParity({ workspace: { ".vis/hooks/.keep": "", "yarn.lock": "" } }, ["secrets"]);

            expect(result.stdout).toContain("Created ");
        });

        it("from a directory that is a link to a directory", () => {
            expect.hasAssertions();

            suite.expectParity({ workspace: { ".vis/hooks": { link: "../real" }, "real/.keep": "" } }, ["secrets"]);
        });

        it("with a literal vis.config", () => {
            expect.hasAssertions();

            suite.expectParity({ workspace: { ".vis/hooks/.keep": "", "vis.config.ts": "export default { sponsor: { enabled: false } };\n" } }, ["secrets"]);
        });

        // `process.umask(mask)` is not available in a worker thread; the suite then skips it.
        it.skipIf(!isMainThread)("under a restrictive umask, which both sides apply to the new file", () => {
            expect.hasAssertions();

            const before = process.umask(0o077);

            try {
                const result = suite.expectParity(KEEP, ["secrets"]);

                expect(result.status).toBe(0);
            } finally {
                process.umask(before);
            }
        });
    });

    describe("appends to a hook", () => {
        it.each([
            ["a script with a trailing newline", "#!/bin/sh\necho hi\n"],
            ["a script with no trailing newline", "#!/bin/sh\necho hi"],
            ["a script with trailing blank lines and spaces", "#!/bin/sh\necho hi\n\n \t\n\n"],
            ["a script with CRLF line ends", "#!/bin/sh\r\necho hi\r\n\r\n"],
            ["an empty file", ""],
            ["a file of white space only", " \n\t\n"],
            ["a script with an invisible trailing character JavaScript trims", "#!/bin/sh\necho hi\u00A0\u2028\uFEFF\n"],
            ["a script with a trailing U+0085, which JavaScript keeps", "#!/bin/sh\necho hi\u0085\n"],
            ["a script with a byte order mark", "\uFEFF#!/bin/sh\necho hi\n"],
            ["text with characters outside ASCII", "#!/bin/sh\necho 'héllo wörld \u{1F600}'\n"],
            ["a mention that is part of a longer word", "#!/bin/sh\necho revis secrets\n"],
            ["a mention with a word character after it", "#!/bin/sh\necho vis secretsx\n"],
            ["a mention with an underscore", "#!/bin/sh\necho vis_secrets\n"],
            ["a mention with two spaces", "#!/bin/sh\necho vis  secrets\n"],
            ["a mention in another case", "#!/bin/sh\necho Vis Secrets\n"],
            ["a marker that is not the whole one", "#!/bin/sh\n# vis:secrets\n"],
        ])("to %s", (_name, content) => {
            expect.hasAssertions();

            const result = suite.expectParity(withHook(content), ["secrets"]);

            expect(result.stdout).toMatch(/^Appended secrets scan to .*\/\.vis\/hooks\/pre-commit\.\n$/);
            expect(result.stderr).toBe("");
        });

        it.each([["644"], ["600"], ["700"], ["755"], ["664"]])("makes a hook of mode %s mode 755, as chmod does", (mode) => {
            expect.hasAssertions();

            suite.expectParity(withHook("#!/bin/sh\necho hi\n"), ["secrets"], {}, { prepare: (side) => { chmodSync(join(side.root, ".vis/hooks/pre-commit"), Number.parseInt(mode, 8)); } });
        });

        it("through a link to the hook", () => {
            expect.hasAssertions();

            suite.expectParity({ workspace: { ".vis/hooks/pre-commit": { link: "../../real-hook" }, "real-hook": "#!/bin/sh\necho hi\n" } }, ["secrets"]);
        });

        it("in the directory given with --hooks-dir", () => {
            expect.hasAssertions();

            suite.expectParity(withHook("#!/bin/sh\n", ".githooks"), ["secrets", "--hooks-dir", ".githooks"]);
            suite.expectParity(withHook("#!/bin/sh\n", "ci/hooks"), ["--hooks-dir=ci/hooks", "secrets"]);
        });

        it("a second time, which finds the block it wrote", () => {
            expect.hasAssertions();

            const { native, node } = suite.sides(withHook("#!/bin/sh\necho hi\n"));
            const first = [suite.harness.runNode(["secrets"], node.workspace, { HOME: node.home }), suite.harness.runNative(["secrets"], native.workspace, { HOME: native.home })];

            expect(first.map((result) => result.stdout.split(" ")[0])).toStrictEqual(["Appended", "Appended"]);

            const nodeSecond = suite.harness.runNode(["secrets"], node.workspace, { HOME: node.home });
            const nativeSecond = suite.harness.runNative(["secrets"], native.workspace, { HOME: native.home });

            expect(nativeSecond.status, `native stderr: ${nativeSecond.stderr}`).not.toBe(70);
            expect(nativeSecond.stdout.replaceAll(native.root, "<ROOT>")).toBe(nodeSecond.stdout.replaceAll(node.root, "<ROOT>"));
            expect(nativeSecond.stdout).toContain("already present");
            expect(snapshot(native)).toStrictEqual(snapshot(node));
        });
    });

    describe("reports that the hook is already there", () => {
        it.each([
            ["the block of the handler", `#!/usr/bin/env sh\n${MARKER}\npnpm exec vis secrets --staged --quiet || exit 1\n`],
            ["the marker alone", `${MARKER}\n`],
            ["the marker inside a longer line", `echo ${MARKER}-x\n`],
            ["the marker and a `vis secrets` line the marker does not cover", `${MARKER}\nnpx vis secrets\n`],
            ["the marker in a file with no trailing newline", `echo hi\n${MARKER}`],
        ])("for %s", (_name, content) => {
            expect.hasAssertions();

            const result = suite.expectParity(withHook(content), ["secrets"], {}, { prepare: (side) => { chmodSync(join(side.root, ".vis/hooks/pre-commit"), 0o644); } });

            expect(result.stdout).toMatch(/^Secrets hook already present in .*\/\.vis\/hooks\/pre-commit\.\n$/);
            expect(result.stderr).toBe("");
            expect(result.status).toBe(0);
        });

        it("and leaves the mode of the file alone", () => {
            expect.hasAssertions();

            const { native } = suite.sides(withHook(`${MARKER}\n`));

            chmodSync(join(native.root, ".vis/hooks/pre-commit"), 0o600);
            suite.harness.runNative(["secrets"], native.workspace, { HOME: native.home });

            expect(modeOf(native, ".vis/hooks/pre-commit")).toBe("600");
        });
    });

    describe("warns about a `vis secrets` line it did not write", () => {
        it.each([
            ["a pnpm line", "#!/bin/sh\npnpm exec vis secrets --staged\n"],
            ["a bare mention", "vis secrets"],
            ["a mention in a comment", "# TODO: run vis secrets here\n"],
            ["a mention after a character outside ASCII", "\u00E9vis secrets\n"],
            ["a mention before a character outside ASCII", "vis secrets\u00E9\n"],
            ["a mention before punctuation", "vis secrets.\n"],
            ["a mention after a dash", "a-vis secrets-b\n"],
        ])("for %s", (_name, content) => {
            expect.hasAssertions();

            const result = suite.expectParity(withHook(content), ["secrets"], {}, { prepare: (side) => { chmodSync(join(side.root, ".vis/hooks/pre-commit"), 0o644); } });

            expect(result.stdout).toBe("");
            expect(result.stderr).toMatch(/^Found a `vis secrets` invocation in .*\/\.vis\/hooks\/pre-commit without the managed marker \u2014 leaving it untouched\.\n$/);
            expect(result.status).toBe(0);
        });
    });

    describe("prints the message of a user mistake", () => {
        it.each([
            [[]],
            [["unknown"]],
            [["Secrets"]],
            [["secret"]],
            [["a-b_1"]],
            [["unknown", "--hooks-dir", "elsewhere"]],
            [["--hooks-dir", "elsewhere"]],
            [["--hooks-dir=elsewhere", "unknown"]],
            [["--hooks-dir", "secrets"]],
        ])("for the target in %j", (args) => {
            expect.hasAssertions();

            const result = suite.expectParity(KEEP, args);

            expect(result.stdout).toBe("");
            expect(result.stderr).toMatch(/^Unknown hook add target "[^"]*"\. Currently supported: "secrets"\.\n$/);
            expect(result.status).toBe(1);
        });

        it("which names the missing target as undefined", () => {
            expect.hasAssertions();

            expect(suite.expectParity(KEEP, []).stderr).toBe('Unknown hook add target "undefined". Currently supported: "secrets".\n');
        });

        it("before it looks at the hooks directory", () => {
            expect.hasAssertions();

            expect(suite.expectParity({}, ["unknown"]).stderr).toContain("Unknown hook add target");
        });

        it.each([
            [["secrets"], {}],
            [["secrets", "--hooks-dir", "missing/dir"], {}],
            [["secrets", "--hooks-dir=nowhere"], {}],
            [["secrets"], { workspace: { ".vis": "a file" } }],
            [["secrets", "--hooks-dir", "file/below"], { workspace: { file: "a file" } }],
            [["secrets", "--hooks-dir", "gone"], { workspace: { gone: { link: "nowhere" } } }],
        ] as [string[], Fixture][])("for a hooks directory that does not exist: %j", (args, fixture) => {
            expect.hasAssertions();

            const result = suite.expectParity(fixture, args);

            expect(result.stdout).toBe("");
            expect(result.stderr).toMatch(/^Hooks directory \S+\/ does not exist\. Run `vis hook install` first\.\n$/);
            expect(result.status).toBe(1);
        });

        it("and writes nothing", () => {
            expect.hasAssertions();

            const { native } = suite.sides({});

            suite.harness.runNative(["secrets"], native.workspace, { HOME: native.home });

            expect(existsSync(join(native.root, ".vis"))).toBe(false);
        });
    });

    describe("prints the same in every environment", () => {
        it.each([...COLOUR_ENVIRONMENTS, { NODE_ENV: "production" }, { COLUMNS: "20" }, { VIS_GIT_HOOKS: "0" }])("in %j", (environment) => {
            expect.hasAssertions();

            suite.expectParity(KEEP, ["secrets"], environment);
            suite.expectParity(withHook("#!/bin/sh\n"), ["secrets"], environment);
            suite.expectParity(withHook(`${MARKER}\n`), ["secrets"], environment);
            suite.expectParity(withHook("vis secrets\n"), ["secrets"], environment);
            suite.expectParity(KEEP, ["unknown"], environment);
            suite.expectParity({}, ["secrets"], environment);
        });
    });

    describe("handed to Node, before anything is printed or written", () => {
        it("outside CI", () => {
            expect.hasAssertions();

            decline(KEEP, ["secrets"], {}, { ci: false });
            decline(withHook("#!/bin/sh\n"), ["secrets"], {}, { ci: false });
            decline(KEEP, ["unknown"], {}, { ci: false });
        });

        // Node's output here is plain, but the binary keeps the gate of the commands next to it: any of these settings is Node's.
        it.each([{ DEBUG: "1" }, { CEREBRO_OUTPUT_LEVEL: "16" }, { NODE_ENV: "test" }, { NODE_ENV: "debug" }, { PAIL_LOG_LEVEL: "error" }])("with %j", (environment) => {
            expect.hasAssertions();

            decline(KEEP, ["secrets"], environment);
            decline(withHook("#!/bin/sh\n"), ["secrets"], environment);
            decline(KEEP, ["unknown"], environment);
        });

        it("with a vis.config that is not a literal", () => {
            expect.hasAssertions();

            decline({ workspace: { ".vis/hooks/.keep": "", "vis.config.ts": "export default { ...process.env.X };\n" } }, ["secrets"]);
        });

        it("from a directory that is not the workspace root", () => {
            expect.hasAssertions();

            for (const args of [["secrets"], ["unknown"]]) {
                const { native } = suite.sides({ workspace: { "packages/app/.vis/hooks/.keep": "" } }, "packages/app");
                const before = snapshot(native);
                const declined = suite.harness.runNative(args, native.workspace, { HOME: native.home });

                expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
                expect(declined.stdout, "a declined run prints nothing").toBe("");
                expect(snapshot(native), "a declined run must not touch the disk").toStrictEqual(before);
            }
        });

        it("with a flag, a target or a value the binary does not read", () => {
            expect.hasAssertions();

            for (const args of [
                ["secrets", "extra"],
                ["secrets", "--hooks-dir"],
                ["secrets", "--hooks-dir="],
                ["secrets", "--hooks-dir", "a", "--hooks-dir", "b"],
                ["secrets", "--hooks-dir", "../x"],
                ["secrets", "--hooks-dir", "a/../b"],
                ["secrets", "--hooks-dir", "hooks/"],
                ["secrets", "--hooks-dir", "./hooks"],
                ["secrets", "--hooks-dir", "/abs"],
                ["secrets", "--hooks-dir", "1"],
                ["secrets", "--force"],
                ["123"],
                ["true"],
                ["a b"],
                ["-secrets"],
            ]) {
                decline(KEEP, args);
            }
        });

        it("for a hook that is a directory", () => {
            expect.hasAssertions();

            decline({ workspace: { ".vis/hooks/pre-commit/.keep": "" } }, ["secrets"]);
        });

        it("for a hook that is a link to nowhere, which Node writes through", () => {
            expect.hasAssertions();

            decline({ workspace: { ".vis/hooks/.keep": "", ".vis/hooks/pre-commit": { link: "target" } } }, ["secrets"]);
        });

        it("for a hooks directory that is a file", () => {
            expect.hasAssertions();

            decline({ workspace: { ".vis/hooks": "a file" } }, ["secrets", "--hooks-dir", ".vis/hooks"]);
        });

        it("for a hook that is not UTF-8 text, which Node decodes lossily", () => {
            expect.hasAssertions();

            const invalid = (side: Side): void => {
                const path = join(side.root, ".vis/hooks/pre-commit");

                writeFileSync(path, Buffer.from([0x23, 0x21, 0x2F, 0x62, 0x69, 0x6E, 0x2F, 0x73, 0x68, 0x0A, 0xFF, 0xFE, 0x0A]));
            };

            decline(withHook("x"), ["secrets"], {}, { prepare: invalid });
        });

        it("for a hook it may not write", () => {
            expect.hasAssertions();

            decline(withHook("#!/bin/sh\n"), ["secrets"], {}, { prepare: (side) => { chmodSync(join(side.root, ".vis/hooks/pre-commit"), 0o444); } });
        });

        it("for a hook it may not read", () => {
            expect.hasAssertions();

            // The tree walk of the harness cannot read the file either, so the mode is restored around each snapshot.
            const { native } = suite.sides(withHook("#!/bin/sh\n"));
            const hook = join(native.root, ".vis/hooks/pre-commit");
            const before = snapshot(native);

            chmodSync(hook, 0o200);

            const declined = suite.harness.runNative(["secrets"], native.workspace, { HOME: native.home });

            chmodSync(hook, 0o644);

            expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
            expect(declined.stdout, "a declined run prints nothing").toBe("");
            expect(snapshot(native), "a declined run must not touch the disk").toStrictEqual(before);
        });

        it("for a directory it may not write into", () => {
            expect.hasAssertions();

            decline(KEEP, ["secrets"], {}, {
                prepare: (side) => {
                    locked.push(join(side.root, ".vis/hooks"));
                    chmodSync(join(side.root, ".vis/hooks"), 0o555);
                },
            });
        });
    });
});
