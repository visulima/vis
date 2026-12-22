import { existsSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Files } from "./workspace-parity-harness";
import { binary, Harness, nodeEntry, workspaceFiles } from "./workspace-parity-harness";

/**
 * `vis import --dry-run` exists twice: the Node handler (`src/commands/import/handler.ts`, with the git checks of
 * `src/util/git/subtree.ts`) and the native path (`native/cli/src/import.rs`). The dry run prints the `git subtree add` it would
 * run and changes nothing; the four mistakes a user can make (no source, no prefix, no git working tree, a target that exists) are
 * `VisUserError`s, which Node prints as the message alone with exit status 1. The binary answers those too.
 *
 * The not-a-repository message names the workspace root, so every answered case runs both sides in the very same directory, one
 * after the other, with the fixture written again in between (`expectParityInPlace`): the paths agree byte for byte. A run the binary
 * hands to Node must do it before it prints or changes anything, which the delegation cases check on a third, untouched copy of the
 * tree; a run that would really import (no `--dry-run`) is not run through Node at all, because `git subtree add` must not run twice.
 */

/** A workspace in a git repository (one commit of everything), and one in a plain directory. */
const repository = new Harness(["import"], { branch: "main" });
const plain = new Harness(["import"]);

const FILES: Files = workspaceFiles({ "packages/app/package.json": '{"name":"app"}\n' });

const PLAN = ["--prefix", "packages/foo", "--dry-run"];

const REGISTER_LINE = "  register packages/foo into the workspace config (skipped if already covered by an existing glob)\n";

/** Every file of `root` (the repository left out), so a changed or added file shows. */
const tree = (root: string): Record<string, string> => Harness.snapshot(root, true);

/** The files before the first run; a run of the dry run must leave exactly these. */
const untouched = (run: (prepare: (root: string) => void) => { root: string }, prepare?: (root: string) => void): void => {
    let before: Record<string, string> = {};
    const { root } = run((directory) => {
        prepare?.(directory);
        before = tree(directory);
    });

    expect(tree(root), "a dry run must not change the tree").toStrictEqual(before);
};

const parity = (
    suite: Harness,
    args: string[],
    options: { directory?: string; env?: Record<string, string>; files?: Files; prepare?: (root: string) => void } = {},
): ReturnType<Harness["expectParityInPlace"]> => {
    let answer: ReturnType<Harness["expectParityInPlace"]> | undefined;

    untouched((prepare) => {
        answer = suite.expectParityInPlace(options.files ?? FILES, args, options.env ?? {}, options.directory ?? "", prepare);

        return answer;
    }, options.prepare);

    return answer as ReturnType<Harness["expectParityInPlace"]>;
};

/** The native side declines before it prints or changes anything, and the hand-off matches Node. */
const decline = (suite: Harness, args: string[], options: { ci?: boolean; directory?: string; env?: Record<string, string>; files?: Files } = {}): void => {
    suite.expectDelegation(options.files ?? FILES, args, options.env ?? {}, options.ci ?? true, options.directory ?? "");
};

/** The native side declines before it prints or changes anything. Node is not run: the call is one that must not run twice. */
const declineOnly = (suite: Harness, args: string[], extra: Record<string, string> = {}): void => {
    const root = suite.materialize("native", FILES);
    const before = tree(root);
    const declined = suite.runNative(args, root, extra);

    expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
    expect(declined.stdout, "a declined run prints nothing").toBe("");
    expect(tree(root), "a declined run must not touch the files").toStrictEqual(before);
};

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis import --dry-run: native vs Node", () => {
    beforeAll(() => {
        repository.setup("vis-import-parity-");
        plain.setup("vis-import-plain-parity-");
    });

    afterAll(() => {
        repository.teardown();
        plain.teardown();
    });

    describe("prints the plan", () => {
        it("with the git line and the registration line", () => {
            expect.hasAssertions();

            const result = parity(repository, ["../upstream", ...PLAN]);

            expect(result.stdout).toBe(`Dry run \u2014 no changes will be made. Planned steps:\n  git subtree add --prefix=packages/foo ../upstream HEAD\n${REGISTER_LINE}`);
            expect(result.stderr).toBe("");
            expect(result.status).toBe(0);
        });

        it("without the registration line under --no-register", () => {
            expect.hasAssertions();

            const result = parity(repository, ["../upstream", ...PLAN, "--no-register"]);

            expect(result.stdout).toBe("Dry run \u2014 no changes will be made. Planned steps:\n  git subtree add --prefix=packages/foo ../upstream HEAD\n");
        });

        it("with --squash, a message and a ref", () => {
            expect.hasAssertions();

            const result = parity(repository, ["git@github.com:me/foo.git", ...PLAN, "--squash", "--message", "import foo", "--ref", "v1.2.0"]);

            expect(result.stdout).toContain('git subtree add --prefix=packages/foo --squash -m "import foo" git@github.com:me/foo.git v1.2.0\n');
        });

        it.each([
            [["-p", "packages/foo", "-r", "main", "-m", "hi", "--dry-run", "src"]],
            [["--prefix=packages/foo", "--ref=main", "--message=hi", "--dry-run", "src"]],
            [["src", "--dry-run", "--prefix", "packages/foo", "--squash", "--no-register"]],
            [["--dry-run", "--squash", "--prefix=packages/foo", "src"]],
            [["--dry-run", "src", "-p", "packages/foo", "-m", "a message with spaces", "-r", "refs/heads/feature/x"]],
            [["--dry-run", "--message=a=b", "--ref=x=y", "--prefix=libs/a=b", "src"]],
        ])("for the flags %j in any spelling and order", (args) => {
            expect.hasAssertions();

            parity(repository, args);
        });

        it.each([
            ["https://github.com/me/foo.git"],
            ["git@github.com:me/foo.git"],
            ["/abs/path/to/repo"],
            ["../repo"],
            ["./repo"],
            ["repo"],
            ["@scope/repo"],
            ["123"],
            ["0123"],
            ["1e3"],
            ["0x10"],
            [".5"],
            ["true"],
            ["null"],
            ["with space"],
            [" padded "],
            ["a=b"],
            ["repo#fragment"],
            ["100%"],
            ["%s%d"],
            ["caf\u00E9/repo"],
            ["\u65E5\u672C/repo"],
            ["it's"],
            ['say "hi"'],
            [String.raw`back\slash`],
        ])("for the source %j", (source) => {
            expect.hasAssertions();

            const result = parity(repository, [source, ...PLAN]);

            expect(result.stdout).toContain(` ${source} HEAD\n`);
        });

        it.each([["1"], ["true"], ["fix: a thing"], ['a "quoted" word'], ["100%"], ["%s"], [String.raw`a\nb`], ["caf\u00E9"], ["  spaced  "], ["a'b"], ["x".repeat(2000)]])("for the message %j", (message) => {
            expect.hasAssertions();

            const result = parity(repository, ["src", ...PLAN, "-m", message]);

            expect(result.stdout).toContain(` -m "${message}" src HEAD\n`);
        });

        it.each([["123"], ["0123"], ["1e3"], ["true"], ["HEAD~2"], ["v1.0.0"], ["abc1234"], ["refs/tags/v1"], ["feature/x"], ["a b"], ["100%"]])("for the ref %j", (reference) => {
            expect.hasAssertions();

            const result = parity(repository, ["src", ...PLAN, "--ref", reference]);

            expect(result.stdout).toContain(` src ${reference}\n`);
        });

        it.each([
            ["packages/foo", "packages/foo"],
            ["./packages/foo", "packages/foo"],
            ["packages/foo/", "packages/foo"],
            ["packages/foo///", "packages/foo"],
            ["./packages/foo/", "packages/foo"],
            ["foo", "foo"],
            ["a/b/c/d/e", "a/b/c/d/e"],
            ["libs/my lib", "libs/my lib"],
            ["libs/caf\u00E9", "libs/caf\u00E9"],
            ["libs/a.b", "libs/a.b"],
            ["libs/.hidden", "libs/.hidden"],
            ["libs/a..b", "libs/a..b"],
            ["123", "123"],
            ["libs/100%", "libs/100%"],
            ["@scope/pkg", "@scope/pkg"],
        ])("for the prefix %j, shown as %j", (prefix, shown) => {
            expect.hasAssertions();

            const result = parity(repository, ["src", "--prefix", prefix, "--dry-run"]);

            expect(result.stdout).toContain(`--prefix=${shown} src HEAD\n`);
            expect(result.stdout).toContain(`  register ${shown} into the workspace config`);
        });

        it("for a prefix whose parent is a directory that exists", () => {
            expect.hasAssertions();

            const result = parity(repository, ["src", "--prefix", "packages/new", "--dry-run"]);

            expect(result.status).toBe(0);
        });

        it("while the working tree has uncommitted and untracked changes", () => {
            expect.hasAssertions();

            const result = parity(repository, ["src", ...PLAN], {
                prepare: (root) => {
                    writeFileSync(join(root, "package.json"), '{"name":"changed"}\n');
                    writeFileSync(join(root, "untracked.txt"), "x\n");
                },
            });

            expect(result.stdout).toContain("Planned steps:");
        });

        it("from a project directory below the root, which is still where the import goes", () => {
            expect.hasAssertions();

            const result = parity(repository, ["src", ...PLAN], { directory: "packages/app" });

            expect(result.stdout).toContain("--prefix=packages/foo src HEAD");
        });

        it("with a literal vis.config", () => {
            expect.hasAssertions();

            parity(repository, ["src", ...PLAN], { files: { ...FILES, "vis.config.ts": "export default { sponsor: { enabled: false } };\n" } });
        });

        it("when the target is a dangling link, which `access` reads as missing", () => {
            expect.hasAssertions();

            const result = parity(repository, ["src", ...PLAN], { files: { ...FILES, "packages/foo": { link: "../nowhere" } } });

            expect(result.status).toBe(0);
        });

        it("when the parent of the target is a file", () => {
            expect.hasAssertions();

            const result = parity(repository, ["src", "--prefix", "packages/app/package.json/x", "--dry-run"]);

            expect(result.status).toBe(0);
        });

        it.each(COLOUR_ENVIRONMENTS.map((environment) => [JSON.stringify(environment), environment] as const))("in the colour environment %s", (_name, environment) => {
            expect.hasAssertions();

            parity(repository, ["src", ...PLAN, "-m", "colour"], { env: environment });
        });
    });

    describe("answers the mistakes of the user", () => {
        it("for a missing source", () => {
            expect.hasAssertions();

            const result = parity(repository, ["--dry-run", "--prefix", "packages/foo"]);

            expect(result.stderr).toBe("Missing <source>. Pass a git repository URL or local path to import.\n");
            expect(result.stdout).toBe("");
            expect(result.status).toBe(1);
        });

        it("for a missing prefix", () => {
            expect.hasAssertions();

            const result = parity(repository, ["src", "--dry-run"]);

            expect(result.stderr).toBe("Missing --prefix <dir>. Pass the target directory in the monorepo (e.g. packages/tooling/foo).\n");
            expect(result.status).toBe(1);
        });

        it("for neither, naming the source first", () => {
            expect.hasAssertions();

            const result = parity(repository, ["--dry-run"]);

            expect(result.stderr).toContain("Missing <source>.");
        });

        it("for a missing source or prefix before it asks git, outside a repository too", () => {
            expect.hasAssertions();

            expect(parity(plain, ["--dry-run", "--prefix", "packages/foo"]).stderr).toContain("Missing <source>.");
            expect(parity(plain, ["src", "--dry-run"]).stderr).toContain("Missing --prefix");
        });

        it("for a root that is not a git working tree, naming the root", () => {
            expect.hasAssertions();

            const result = parity(plain, ["src", ...PLAN]);

            expect(result.stderr).toMatch(/^Not a git repository: \/.+\. Run inside a git working tree\.\n$/);
            expect(result.stderr).toContain(result.root);
            expect(result.stdout).toBe("");
            expect(result.status).toBe(1);
        });

        it("for a .git that is not a repository", () => {
            expect.hasAssertions();

            const result = parity(plain, ["src", ...PLAN], { files: { ...FILES, ".git/HEAD": "" } });

            expect(result.stderr).toContain("Not a git repository: ");
        });

        it("for a GIT_DIR that git cannot open", () => {
            expect.hasAssertions();

            const result = parity(repository, ["src", ...PLAN], { env: { GIT_DIR: "/nonexistent/vis-import-parity" } });

            expect(result.stderr).toContain("Not a git repository: ");
        });

        it("from a project directory, naming the workspace root and not the directory", () => {
            expect.hasAssertions();

            const result = parity(plain, ["src", ...PLAN], { directory: "packages/app" });

            expect(result.stderr).toBe(`Not a git repository: ${result.root}. Run inside a git working tree.\n`);
        });

        it.each([
            ["a directory", { "packages/foo/package.json": '{"name":"foo"}\n' }],
            ["a file", { "packages/foo": "x" }],
            ["an empty directory's marker", { "packages/foo/.keep": "" }],
            ["a link to a file", { "packages/foo": { link: "app/package.json" } }],
            ["a link to a directory", { "packages/foo": { link: "app" } }],
        ])("for a target that is %s", (_name, extra) => {
            expect.hasAssertions();

            const result = parity(repository, ["src", ...PLAN], { files: { ...FILES, ...extra } });

            expect(result.stderr).toBe('Target "packages/foo" already exists. git subtree add requires a non-existent prefix.\n');
            expect(result.stdout).toBe("");
            expect(result.status).toBe(1);
        });

        it("for a target given with a leading ./ and a trailing slash, shown as it is normalised", () => {
            expect.hasAssertions();

            const result = parity(repository, ["src", "--prefix", "./packages/app/", "--dry-run"]);

            expect(result.stderr).toBe('Target "packages/app" already exists. git subtree add requires a non-existent prefix.\n');
        });

        it("for a target in the registration glob that exists, before the plan is printed", () => {
            expect.hasAssertions();

            const result = parity(repository, ["src", "--prefix", "packages/app", "--dry-run", "--no-register"]);

            expect(result.stdout).toBe("");
        });

        it("asking git before it looks at the target", () => {
            expect.hasAssertions();

            const result = parity(plain, ["src", "--prefix", "packages/app", "--dry-run"]);

            expect(result.stderr).toContain("Not a git repository");
        });
    });

    describe("hands the run to Node before it prints or changes anything", () => {
        it.each([
            ["a repeated --dry-run", ["src", ...PLAN, "--dry-run"]],
            ["a repeated --squash", ["src", ...PLAN, "--squash", "--squash"]],
            ["a repeated --no-register", ["src", ...PLAN, "--no-register", "--no-register"]],
            ["a repeated --prefix", ["src", ...PLAN, "--prefix", "other"]],
            ["the prefix twice, as the flag and its alias", ["src", ...PLAN, "-p", "other"]],
            ["a repeated --ref", ["src", ...PLAN, "--ref", "a", "--ref", "b"]],
            ["the ref twice, as the flag and its alias", ["src", ...PLAN, "--ref", "a", "-r", "b"]],
            ["a repeated --message", ["src", ...PLAN, "-m", "a", "--message", "b"]],
            ["a missing value", ["src", "--dry-run", "--prefix"]],
            ["an empty inline value", ["src", "--dry-run", "--prefix="]],
            ["an empty message", ["src", ...PLAN, "-m", ""]],
            ["a value that starts with a dash", ["src", "--dry-run", "--prefix", "-x"]],
            ["a flag as the value", ["src", "--prefix", "--dry-run"]],
            ["an inline short alias", ["src", "--dry-run", "-p=packages/foo"]],
            ["a glued short alias", ["src", "--dry-run", "-ppackages/foo"]],
            ["a value for a boolean flag", ["src", ...PLAN, "--squash=true"]],
            ["--dry-run=false", ["src", "--prefix", "packages/foo", "--dry-run=false"]],
            ["--no-dry-run", ["src", ...PLAN, "--no-dry-run"]],
            ["--register", ["src", ...PLAN, "--register"]],
            ["a flag the command does not have", ["src", ...PLAN, "--force"]],
            ["a global flag", ["src", ...PLAN, "--cwd", "packages/app"]],
            ["a second positional", ["src", "other", ...PLAN]],
            ["a source that is a lone dash", ["-", ...PLAN]],
            ["a word that --squash takes as its value", ["src", ...PLAN, "--squash", "false"]],
            ["a word that --squash takes as the only source", ["--prefix", "packages/foo", "--squash", "true", "--dry-run"]],
            ["the number 1 after --squash", ["--prefix", "packages/foo", "--dry-run", "--squash", "1"]],
            ["the number 0 after --squash", ["src", "--prefix", "packages/foo", "--squash", "0", "--dry-run"]],
            ["a word after --dry-run", ["--prefix", "packages/foo", "--dry-run", "false"]],
            ["a word after --no-register", ["--prefix", "packages/foo", "--dry-run", "--no-register", "true"]],
            ["an empty source", ["", ...PLAN]],
            ["an empty source after the flags", [...PLAN, ""]],
            ["an empty source and a second one", ["", "src", ...PLAN]],
            ["an end-of-flags marker", ["src", ...PLAN, "--", "other"]],
            ["a control character in the message", ["src", ...PLAN, "-m", "a\nb"]],
            ["a control character in the source", ["a\tb", ...PLAN]],
            ["a prefix with a .. segment", ["src", "--prefix", "../x", "--dry-run"]],
            ["a prefix with a . segment", ["src", "--prefix", "a/./b", "--dry-run"]],
            ["a prefix with an empty segment", ["src", "--prefix", "a//b", "--dry-run"]],
            ["an absolute prefix", ["src", "--prefix", "/abs/x", "--dry-run"]],
            ["a prefix with a backslash", ["src", "--prefix", String.raw`a\b`, "--dry-run"]],
            ["a prefix that normalises to nothing", ["src", "--prefix", "./", "--dry-run"]],
            ["the root as the prefix", ["src", "--prefix", ".", "--dry-run"]],
        ])("for %s", (_name, args) => {
            expect.hasAssertions();

            decline(repository, args);
        });

        it.each([
            ["DEBUG", { DEBUG: "1" }],
            ["CEREBRO_OUTPUT_LEVEL", { CEREBRO_OUTPUT_LEVEL: "16" }],
            ["NODE_ENV=test", { NODE_ENV: "test" }],
            ["PAIL_LOG_LEVEL", { PAIL_LOG_LEVEL: "error" }],
            ["an inherited VIS_MONOREPO_ROOT", { VIS_MONOREPO_ROOT: "/nonexistent" }],
        ])("under %s", (_name, env) => {
            expect.hasAssertions();

            decline(repository, ["src", ...PLAN], { env });
        });

        it("outside CI", () => {
            expect.hasAssertions();

            decline(repository, ["src", ...PLAN], { ci: false });
        });

        it("for a vis.config that is code", () => {
            expect.hasAssertions();

            decline(repository, ["src", ...PLAN], { files: { ...FILES, "vis.config.ts": "export default { ...process.env.X };\n" } });
        });

        it("for a vis.config with a key that can change what Node does", () => {
            expect.hasAssertions();

            decline(repository, ["src", ...PLAN], { files: { ...FILES, "vis.config.ts": 'export default { versionConstraint: ">=0" };\n' } });
        });

        it("for a directory that is not a pnpm workspace", () => {
            expect.hasAssertions();

            decline(repository, ["src", ...PLAN], { files: { "package.json": '{"name":"solo"}\n' } });
        });

        it("when git cannot be started, which Node reports as an error of its own", () => {
            expect.hasAssertions();

            // Neither the Node CLI nor the binary is looked up on `PATH`, but `git` is.
            decline(repository, ["src", ...PLAN], { env: { PATH: "/nonexistent-vis-import-parity" } });
        });

        it("for a message too long for Node to deliver whole", () => {
            expect.hasAssertions();

            declineOnly(repository, ["src", ...PLAN, "-m", "x".repeat(70_000)]);
        });
    });

    describe("leaves the import itself to Node", () => {
        it.each([
            ["an import", ["src", "--prefix", "packages/foo"]],
            ["an import with every option", ["src", "--prefix", "packages/foo", "--squash", "-m", "x", "-r", "main", "--no-register"]],
            ["an import with no prefix", ["src"]],
            ["an import with no source", ["--prefix", "packages/foo"]],
            ["a bare import", []],
        ])("for %s: no dry run, no native answer", (_name, args) => {
            expect.hasAssertions();

            declineOnly(repository, args);
        });
    });
});
