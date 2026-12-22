import { existsSync, mkdirSync } from "node:fs";
import { join } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import type { Files } from "./workspace-parity-harness";
import { binary, Harness, json, nodeEntry, workspaceFiles } from "./workspace-parity-harness";

/**
 * `vis split --dry-run` exists twice: the Node handler (`src/commands/split/handler.ts`, with `assertGitRepo` of
 * `src/util/git/subtree.ts`) and the native path (`native/cli/src/split.rs`). The dry run prints the git commands a real run would
 * execute and changes nothing, so every case runs Node and then the binary from the very same absolute directory (`expectParityInPlace`:
 * the output names the workspace root and the output directory, so no placeholder may hide a difference) and compares stdout, stderr,
 * the exit status and every file left behind. Each fixture is a real git repository, which `assertGitRepo` asks.
 *
 * Every shape the binary does not answer must be handed to Node before it prints or changes anything (exit 70 without a Node
 * entry, files untouched), and the hand-over must match Node. The real run (`git subtree split`, the new repository, the push and the
 * removal) is Node's, so those shapes are only checked for the decline: Node is not run on them.
 */

const harness = new Harness(["split"], { branch: "main" });
const withoutRepository = new Harness(["split"]);

const APP = '{"name":"@s/app"}\n';
const LIB = '{"name":"lib"}\n';

/** A pnpm workspace with the projects `@s/app` (`packages/app`) and `lib` (`packages/lib`). */
const files = (extra: Files = {}): Files => workspaceFiles({ "packages/app/package.json": APP, "packages/lib/package.json": LIB, ...extra });

const answer = (extra: Files, args: string[], directory = "") => harness.expectParityInPlace(files(extra), args, {}, directory);

const handedOver = (extra: Files, args: string[], environment: Record<string, string> = {}, ci = true, directory = "") => harness.expectDelegation(files(extra), args, environment, ci, directory);

/** The native side declines (exit 70, nothing printed, files untouched); Node is not run, for a call that would write. */
const declined = (extra: Files, args: string[], environment: Record<string, string> = {}): void => {
    const root = harness.materialize("native", files(extra));
    const before = Harness.snapshot(root, true);
    const result = harness.runNative(args, root, environment);

    expect(result.status, `stdout: ${result.stdout}`).toBe(70);
    expect(result.stdout, "a declined run prints nothing").toBe("");
    expect(Harness.snapshot(root, true), "a declined run must not touch the files").toStrictEqual(before);
};

const PREFIX = "Dry run \u2014 no changes will be made. Planned git commands:\n";

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis split --dry-run: native vs Node", () => {
    beforeAll(() => {
        harness.setup("vis-split-parity-");
        withoutRepository.setup("vis-split-norepo-");
    });

    afterAll(() => {
        harness.teardown();
        withoutRepository.teardown();
    });

    describe("answered natively", () => {
        it("prints the split command for a project named on the command line", () => {
            expect.hasAssertions();

            const result = answer({}, ["@s/app", "--dry-run"]);

            expect(result.stdout).toBe(`${PREFIX}  git subtree split --prefix=packages/app -b vis/split/packages-app\n`);
            expect(result.stderr).toBe("");
            expect(result.status).toBe(0);
        });

        it("prints the same for a workspace-relative path, with or without a trailing slash", () => {
            expect.hasAssertions();

            expect(answer({}, ["packages/lib", "--dry-run"]).stdout).toBe(`${PREFIX}  git subtree split --prefix=packages/lib -b vis/split/packages-lib\n`);
            expect(answer({}, ["packages/lib/", "--dry-run"]).stdout).toContain("--prefix=packages/lib -b");
            expect(answer({}, ["packages/lib///", "--dry-run"]).stdout).toContain("--prefix=packages/lib -b");
            expect(answer({}, ["./packages/lib/", "--dry-run"]).stdout).toContain("--prefix=packages/lib -b");
        });

        it("names the package in the annotation with a space on each side of it, as Node does", () => {
            expect.hasAssertions();

            // The name is the project name for a project and the last path segment for a path.
            expect(answer({}, ["@s/app", "--dry-run", "--annotate"]).stdout).toContain("--prefix=packages/app --annotate=(@s/app)  -b vis/split/packages-app\n");
            expect(answer({}, ["packages/app", "--dry-run", "--annotate"]).stdout).toContain("--annotate=(app)  -b ");
        });

        it("prints every planned command for the full set of options", () => {
            expect.hasAssertions();

            const result = answer({}, ["lib", "--dry-run", "-o", "../out", "--branch", "dev", "--remote", "git@example.test:me/lib.git", "--push", "--remove", "--annotate", "--force"]);
            const lines = result.stdout.split("\n");

            expect(lines).toHaveLength(8);
            expect(lines[2]).toMatch(/^ {2}git -C \/.*\/out init -b dev$/);
            expect(lines[4]).toMatch(/\/out remote add origin git@example\.test:me\/lib\.git$/);
            expect(lines[5]).toMatch(/\/out push -u origin dev$/);
            expect(lines[6]).toBe(`  git rm -r packages/lib && git commit (in ${result.root})`);
        });

        it("keeps <output> for the remote and the push when there is no output directory", () => {
            expect.hasAssertions();

            const result = answer({}, ["lib", "--dry-run", "--remote=origin.test:x", "--push"]);

            expect(result.stdout).toContain("  git -C <output> remote add origin origin.test:x\n");
            expect(result.stdout).toContain("  git -C <output> push -u origin main\n");
        });

        it("accepts the options in any order and in both spellings", () => {
            expect.hasAssertions();

            answer({}, ["--dry-run", "-o", "out", "-b", "x", "lib"]);
            answer({}, ["--output=out", "--branch=x", "--remote=r", "--dry-run", "lib"]);
            answer({}, ["--remove", "lib", "--dry-run", "--push"]);
        });

        it.each([
            ["../out"],
            ["out"],
            ["out/"],
            ["./out"],
            ["."],
            ["./"],
            [".."],
            ["../"],
            ["a/../b"],
            ["a/.."],
            ["./a/../b//c/"],
            ["a//b"],
            ["../../../../../../../../x"],
            ["../../../../../../../../../../../../"],
            [".../x"],
            ["..a"],
            ["/abs/x"],
            ["/abs//x/"],
            ["/x/../y"],
            ["/"],
            ["123"],
            ["true"],
            [".5"],
            ["a=b"],
            ["~/x"],
            ["a:b"],
            ["c:x"],
        ])("joins the output directory %j to the workspace root as Node does", (output) => {
            expect.hasAssertions();

            const result = answer({}, ["lib", "--dry-run", "--output", output]);

            expect(result.stdout).toContain(" init -b main\n");
        });

        it.each([["123"], ["true"], ["1e3"], ["null"], [".5"], ["a=b"], ["develop/x"], ["@s"]])("prints the branch %j as written", (branch) => {
            expect.hasAssertions();

            expect(answer({}, ["lib", "--dry-run", "-o", "out", "-b", branch]).stdout).toContain(` init -b ${branch}\n`);
        });

        it("reads the base branch from a literal vis.config when --branch is not given", () => {
            expect.hasAssertions();

            const config = { "vis.config.ts": 'export default { defaultBase: "develop" };\n' };

            expect(answer(config, ["lib", "--dry-run", "-o", "out"]).stdout).toContain(" init -b develop\n");
            expect(answer(config, ["lib", "--dry-run", "-o", "out", "-b", "release"]).stdout).toContain(" init -b release\n");
            expect(answer(config, ["lib", "--dry-run", "--push"]).stdout).toContain("push -u origin develop\n");
            expect(answer({ "vis.config.ts": "export default { defaultBase: null };\n" }, ["lib", "--dry-run", "-o", "out"]).stdout).toContain(" init -b main\n");
            expect(answer({ "vis.config.ts": "export default { sponsor: { enabled: false } };\n" }, ["lib", "--dry-run", "-o", "out"]).stdout).toContain(" init -b main\n");
        });

        it("resolves a project by its name when the name differs from its directory", () => {
            expect.hasAssertions();

            answer({ "packages/x/package.json": '{"name":"renamed"}\n' }, ["renamed", "--dry-run", "--annotate"]);
            // The directory is not a project name, so it is a path: the annotation is the last segment.
            answer({ "packages/x/package.json": '{"name":"renamed"}\n' }, ["packages/x", "--dry-run", "--annotate"]);
        });

        it("lets the last of two projects with one name win", () => {
            expect.hasAssertions();

            const result = answer({ "packages/a/package.json": '{"name":"dup"}\n', "packages/b/package.json": '{"name":"dup"}\n' }, ["dup", "--dry-run"]);

            expect(result.stdout).toContain("--prefix=packages/b -b");
        });

        it("splits a directory with a package.json that is not a workspace project", () => {
            expect.hasAssertions();

            const result = answer({ "tools/gen/package.json": '{"name":"gen-tool"}\n' }, ["tools/gen", "--dry-run", "--annotate"]);

            expect(result.stdout).toContain("--prefix=tools/gen --annotate=(gen)  -b vis/split/tools-gen\n");
        });

        it("makes the temporary branch name a valid refname component", () => {
            expect.hasAssertions();

            const names = {
                "packages/-lead/package.json": '{"name":"lead"}\n',
                "packages/a..b/package.json": '{"name":"dots"}\n',
                "packages/sp ace/package.json": '{"name":"spaced"}\n',
                "packages/UP.LOCK/package.json": '{"name":"up-lock"}\n',
                "packages/x.lock/package.json": '{"name":"locked"}\n',
            };

            for (const name of ["up-lock", "lead", "dots", "spaced", "locked"]) {
                answer(names, [name, "--dry-run"]);
            }

            expect(answer(names, ["locked", "--dry-run"]).stdout).toContain("-b vis/split/packages-x\n");
            expect(answer(names, ["spaced", "--dry-run"]).stdout).toContain("--prefix=packages/sp ace -b vis/split/packages-sp-ace\n");
        });

        it("splits a nested project of a deeper pattern", () => {
            expect.hasAssertions();

            const result = answer({ "packages/lib/inner/package.json": '{"name":"inner"}\n', "pnpm-workspace.yaml": 'packages:\n  - "packages/**"\n' }, ["inner", "--dry-run"]);

            expect(result.stdout).toContain("--prefix=packages/lib/inner -b vis/split/packages-lib-inner\n");
        });

        it("does not mistake the properties every object has for projects", () => {
            expect.hasAssertions();

            for (const word of ["constructor", "toString", "hasOwnProperty", "valueOf", "length"]) {
                expect(answer({}, [word, "--dry-run"]).stderr).toBe(`Unknown package "${word}". Known projects: @s/app, lib.\n`);
            }
        });

        it("runs from a directory below the workspace root", () => {
            expect.hasAssertions();

            answer({}, ["lib", "--dry-run", "-o", "../out"], "packages/app");
        });

        it("finds a project whose name is an integer, which JavaScript keeps first among the keys of an object", () => {
            expect.hasAssertions();

            answer({ "packages/m/package.json": '{"name":"9"}\n', "packages/n/package.json": '{"name":"10"}\n' }, ["10", "--dry-run"]);
        });

        it("prints the user mistakes on stderr with exit status 1", () => {
            expect.hasAssertions();

            const missing = answer({}, ["--dry-run"]);

            expect(missing.stdout).toBe("");
            expect(missing.stderr).toBe("Missing <package>. Pass a project name or a workspace-relative path.\n");
            expect(missing.status).toBe(1);

            const unknown = answer({}, ["nope", "--dry-run"]);

            expect(unknown.stderr).toBe('Unknown package "nope". Known projects: @s/app, lib.\n');
            expect(unknown.status).toBe(1);
        });

        it("lists the known projects in the order of a JavaScript sort", () => {
            expect.hasAssertions();

            const result = answer({ "packages/b/package.json": '{"name":"B"}\n', "packages/c/package.json": '{"name":"_c"}\n', "packages/d/package.json": '{"name":"10"}\n' }, ["nope", "--dry-run"]);

            expect(result.stderr).toBe('Unknown package "nope". Known projects: 10, @s/app, B, _c, lib.\n');
        });

        it("prints a very long list on one line", () => {
            expect.hasAssertions();

            const projects: Files = {};

            for (let index = 0; index < 20; index += 1) {
                projects[`packages/p${index}/package.json`] = `{"name":"@a-very-long-scope-name/a-very-long-package-name-number-${index}"}\n`;
            }

            expect(answer(projects, ["nope", "--dry-run"]).stderr.split("\n")).toHaveLength(2);
        });

        it("says there are no projects when the workspace has none", () => {
            expect.hasAssertions();

            const result = harness.expectParityInPlace(workspaceFiles({}), ["nope", "--dry-run"]);

            expect(result.stderr).toBe('Unknown package "nope". Known projects: (none).\n');
            expect(result.status).toBe(1);
        });

        it("does not know a directory without a package.json", () => {
            expect.hasAssertions();

            expect(answer({ "tools/empty/readme.md": "x\n" }, ["tools/empty", "--dry-run"]).status).toBe(1);
        });

        it("says so when the directory is not a git working tree, before it reads the workspace", () => {
            expect.hasAssertions();

            const result = withoutRepository.expectParityInPlace(files(), ["lib", "--dry-run"]);

            expect(result.stderr).toBe(`Not a git repository: ${result.root}. Run inside a git working tree.\n`);
            expect(result.stdout).toBe("");
            expect(result.status).toBe(1);

            // The check comes first: an unknown package is not reported.
            expect(withoutRepository.expectParityInPlace(files(), ["nope", "--dry-run"]).stderr).toContain("Not a git repository");
            // The missing package is reported before any git command runs.
            expect(withoutRepository.expectParityInPlace(files(), ["--dry-run"]).stderr).toContain("Missing <package>");
        });
    });

    describe("handed to Node before anything is printed or changed", () => {
        it("a real run, which writes: nothing is run natively and nothing is touched", () => {
            expect.hasAssertions();

            declined({}, ["lib", "-o", "../out"]);
            declined({}, ["lib", "--output", "../out", "--remove", "--push", "--remote", "x"]);
            declined({}, ["lib", "--dry-run=false", "-o", "../out"]);
            declined({}, ["lib", "--dry-run=true", "-o", "out"]);
            declined({}, ["lib", "--no-dry-run", "-o", "out"]);
        });

        it("a real run that Node refuses before it runs git", () => {
            expect.hasAssertions();

            handedOver({}, ["lib"]);
            handedOver({}, []);
        });

        it("a flag given twice, in a form the parser reads differently, or that the command does not read", () => {
            expect.hasAssertions();

            handedOver({}, ["lib", "--dry-run", "--dry-run"]);
            handedOver({}, ["lib", "--dry-run", "-o", "a", "-o", "b"]);
            handedOver({}, ["lib", "--dry-run", "-o", "a", "--output", "b"]);
            handedOver({}, ["lib", "--dry-run", "--annotate", "--annotate"]);
            handedOver({}, ["lib", "--dry-run", "-o=out"]);
            handedOver({}, ["lib", "--dry-run", "-oout"]);
            handedOver({}, ["lib", "--dry-run", "--frobnicate"]);
            handedOver({}, ["lib", "--dry-run", "--annotate=false"]);
            handedOver({}, ["lib", "--dry-run", "--push=true"]);
            handedOver({}, ["lib", "--dry-run", "--"]);
            handedOver({}, ["lib", "--dry-run", "--cwd", "."]);
        });

        it("a missing, empty or dash-led value", () => {
            expect.hasAssertions();

            handedOver({}, ["lib", "--dry-run", "-o"]);
            handedOver({}, ["lib", "--dry-run", "--output="]);
            handedOver({}, ["lib", "--dry-run", "-o", ""]);
            handedOver({}, ["lib", "--dry-run", "-b", "-x"]);
            handedOver({}, ["lib", "--dry-run", "--remote"]);
        });

        it("a second package word, and a package that is not a plain workspace path", () => {
            expect.hasAssertions();

            handedOver({}, ["lib", "app", "--dry-run"]);
            handedOver({}, ["././packages/lib", "--dry-run"]);
            handedOver({}, ["packages/../packages/lib", "--dry-run"]);
            handedOver({}, ["packages//lib", "--dry-run"]);
            handedOver({}, [".", "--dry-run"]);
            handedOver({}, ["/abs/lib", "--dry-run"]);
            handedOver({}, [String.raw`packages\lib`, "--dry-run"]);
            handedOver({}, ["-lib", "--dry-run"]);
        });

        it("an output path whose handling the binary does not reproduce", () => {
            expect.hasAssertions();

            for (const output of [String.raw`a\b`, "//host/share", "C:/x", "c:/x"]) {
                handedOver({}, ["lib", "--dry-run", "-o", output]);
            }

            // Node answers this one with a directory outside the workspace, which differs between the two scratch roots.
            declined({}, ["lib", "--dry-run", "-o", String.raw`..\x`]);
        });

        it("text that does not print as it is", () => {
            expect.hasAssertions();

            handedOver({}, ["lib", "--dry-run", "--remote", "a%sb"]);
            handedOver({}, ["lib", "--dry-run", "-o", "a b"]);
            handedOver({}, ["lib", "--dry-run", "-b", "d\u00E9v", "-o", "out"]);
            handedOver({}, ["lib", "--dry-run", "-o", "d\u00E9"]);
            handedOver({}, ["p\u00E9", "--dry-run"]);
            handedOver({ "packages/\u00E9/package.json": '{"name":"accent"}\n' }, ["accent", "--dry-run"]);
            handedOver({ "packages/\u00E9/package.json": '{"name":"accent"}\n' }, ["nope", "--dry-run"]);
            handedOver({ "packages/p/package.json": '{"name":"100%"}\n' }, ["nope", "--dry-run"]);
        });

        it("a workspace the binary does not read", () => {
            expect.hasAssertions();

            handedOver({ "packages/lib/project.json": json({ name: "lib" }) }, ["lib", "--dry-run"]);
            handedOver({ "pnpm-workspace.yaml": 'packages:\n  - "packages/{app,lib}"\n' }, ["lib", "--dry-run"]);
            handedOver({ "packages/x/package.json": "{}\n" }, ["lib", "--dry-run"]);
            handedOver({ "packages/x/package.json": '{"name":"__proto__"}\n' }, ["lib", "--dry-run"]);
            handedOver({ "packages/x/package.json": '{"name":' }, ["lib", "--dry-run"]);
            handedOver({ "Cargo.toml": "[package]\n" }, ["lib", "--dry-run"]);
        });

        it("a config the binary does not read as data, and a base branch it cannot print", () => {
            expect.hasAssertions();

            handedOver({ "vis.config.ts": "export default { defaultBase: process.env.X };\n" }, ["lib", "--dry-run", "-o", "out"]);
            handedOver({ "vis.config.ts": 'export default { runtime: "node" };\n' }, ["lib", "--dry-run"]);
            handedOver({ "vis.config.ts": "export default { defaultBase: 5 };\n" }, ["lib", "--dry-run", "-o", "out"]);
            handedOver({ "vis.config.ts": 'export default { defaultBase: "a b" };\n' }, ["lib", "--dry-run", "-o", "out"]);
            handedOver({ "vis.config.ts": 'export default { defaultBase: "" };\n' }, ["lib", "--dry-run", "-o", "out"]);
            handedOver({ "vis.config.json": "{}\n", "vis.config.ts": 'export default { defaultBase: "main" };\n' }, ["lib", "--dry-run", "-o", "out"]);
        });

        it("a config, from a directory below the workspace root, which Node loads from the root only", () => {
            expect.hasAssertions();

            handedOver({ "vis.config.ts": 'export default { defaultBase: "develop" };\n' }, ["lib", "--dry-run", "-o", "out"], {}, true, "packages/app");
        });

        it("a run outside CI", () => {
            expect.hasAssertions();

            handedOver({}, ["lib", "--dry-run"], {}, false);
        });

        it("a machine without git, which Node reports with an error of its own", () => {
            expect.hasAssertions();

            const empty = join(harness.materialize("native", { ".keep": "" }), "no-git");

            mkdirSync(empty);

            declined({}, ["lib", "--dry-run"], { PATH: empty });
            declined({}, ["nope", "--dry-run"], { PATH: empty });
        });
    });
});
