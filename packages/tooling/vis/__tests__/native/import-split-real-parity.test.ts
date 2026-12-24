import { spawnSync } from "node:child_process";
import { existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, readlinkSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import type { Files, Result } from "./workspace-parity-harness";
import { binary, Harness, json, nodeEntry, workspaceFiles } from "./workspace-parity-harness";

/**
 * A real run of `vis import` and `vis split` ends in git: `git subtree add` and `git subtree split` merge, commit and (for `split`) make a
 * new repository, with the identity and the clock of the user's git configuration. That part stays in Node. The binary answers the shapes
 * the handlers refuse before they start git (`src/commands/import/handler.ts`, `src/commands/split/handler.ts`) and the one directory a
 * refused `split --remove` leaves behind, in `native/cli/src/import.rs` and `native/cli/src/split.rs`.
 *
 * Every answered case runs Node and the binary on identical copies of a workspace (a real git repository) and compares the exit status,
 * stdout, stderr and the tree each run ended in: every file with its bytes and mode, every directory with its mode, the workspace and the
 * directory beside it that the case names with `--output`. The shapes the binary hands over must do it before it writes anything (exit 70
 * without a Node entry, the tree, `HEAD` and the refs unchanged, no output directory made): Node is not run on those, because a clean tree would really import or split.
 */

const repository = new Harness(["import"], { branch: "main" });
const splitRepository = new Harness(["split"], { branch: "main" });
const plain = new Harness(["import"]);
const splitPlain = new Harness(["split"]);

const FILES: Files = workspaceFiles({ "packages/app/package.json": json({ name: "@s/app" }), "packages/lib/package.json": json({ name: "lib" }) });

/** Every file, link and directory below `root` but the repository, with its mode: a difference in a byte, a mode or an empty directory shows. */
const tree = (root: string): Record<string, string> => {
    const entries: Record<string, string> = {};

    if (!existsSync(root)) {
        return entries;
    }

    if (!lstatSync(root).isDirectory()) {
        return { "": `file ${(lstatSync(root).mode % 0o1000).toString(8)} ${readFileSync(root).toString("hex")}` };
    }

    for (const entry of readdirSync(root, { recursive: true, withFileTypes: true })) {
        const path = join(entry.parentPath, entry.name);
        const name = relative(root, path);

        if (name.split("/").includes(".git")) {
            continue;
        }

        const stat = lstatSync(path);
        const mode = (stat.mode % 0o1000).toString(8);

        if (stat.isSymbolicLink()) {
            entries[name] = `link ${readlinkSync(path)}`;
        } else if (stat.isDirectory()) {
            entries[name] = `dir ${mode}`;
        } else {
            entries[name] = `file ${mode} ${readFileSync(path).toString("hex")}`;
        }
    }

    return entries;
};

// eslint-disable-next-line vitest/require-hook -- a counter the helpers below share, so every case gets a directory of its own
let counter = 0;

interface Setup {
    /** Paths beside the workspace (`out/keep.txt`), made on both sides before the run. */
    beside?: Files;
    /** Directories beside the workspace, made on both sides before the run. */
    directories?: string[];
    /** Written after the commit, so the tree is dirty. */
    dirty?: Files;
    files?: Files;
    /** Records a submodule at this path in the index of both workspaces, after the commit. */
    gitlink?: string;
}

/** The directories of a case share their parent with the other cases of a suite, so each case's `out` is named after the case. */
interface Prepared {
    args: string[];
    native: string;
    node: string;
    output: string;
    sides: [string, string];
}

const prepare = (suite: Harness, args: string[], setup: Setup): Prepared => {
    counter += 1;

    const output = `out${counter}`;
    const renamed = (name: string): string => name.replace(/^out(?=\/|$)/, output);
    const [node, native] = suite.pair({ ...FILES, ...setup.files });
    const sides: [string, string] = [dirname(node), dirname(native)];

    for (const [root, side] of [
        [node, sides[0]],
        [native, sides[1]],
    ] as const) {
        for (const [name, content] of Object.entries(setup.dirty ?? {})) {
            mkdirSync(dirname(join(root, name)), { recursive: true });
            writeFileSync(join(root, name), content as string);
        }

        for (const [name, content] of Object.entries(setup.beside ?? {})) {
            mkdirSync(dirname(join(side, renamed(name))), { recursive: true });
            writeFileSync(join(side, renamed(name)), content as string);
        }

        for (const name of setup.directories ?? []) {
            mkdirSync(join(side, renamed(name)), { recursive: true });
        }

        if (setup.gitlink !== undefined) {
            const result = spawnSync("git", ["update-index", "--add", "--cacheinfo", `160000,${"a".repeat(40)},${setup.gitlink}`], { cwd: root, encoding: "utf8" });

            expect(result.status, result.stderr).toBe(0);
        }
    }

    // `<SIDE>/<OUT>` names the case's directory beside the native workspace, for an absolute output: only a hand-over (which runs the native side alone) uses it.
    return { args: args.map((argument) => argument.replace("../out", `../${output}`).replace("<SIDE>", sides[1]).replace("<OUT>", output)), native, node, output, sides };
};

/** The outcome of a run with the workspace and the directory it names beside it: no path of the case left in the text. */
const outcome = (result: Result, root: string, side: string, output: string): Record<string, unknown> => {
    const mask = (text: string): string => Harness.normalize(text, root).replaceAll(side, "<SIDE>").replaceAll(output, "out");

    return { beside: tree(join(side, output)), status: result.status, stderr: mask(result.stderr), stdout: mask(result.stdout), tree: tree(root) };
};

/** Runs Node and the binary on identical workspaces; the binary must have answered and the outcomes must be the same. */
const parity = (suite: Harness, args: string[], setup: Setup = {}, directory = ""): Result => {
    const prepared = prepare(suite, args, setup);
    const nodeRun = suite.runNode(prepared.args, join(prepared.node, directory));
    const nativeRun = suite.runNative(prepared.args, join(prepared.native, directory));

    expect(nativeRun.status, `native stderr: ${nativeRun.stderr}`).not.toBe(70);
    expect(outcome(nativeRun, prepared.native, prepared.sides[1], prepared.output)).toStrictEqual(outcome(nodeRun, prepared.node, prepared.sides[0], prepared.output));

    return nativeRun;
};

/** The binary hands the run over before it writes anything. Node is not run: a clean tree would really import or split. */
const handedOver = (suite: Harness, args: string[], setup: Setup = {}, environment: Record<string, string> = {}): void => {
    const prepared = prepare(suite, args, setup);
    const nothing: Result = { status: 0, stderr: "", stdout: "" };
    const before = outcome(nothing, prepared.native, prepared.sides[1], prepared.output);
    const refsBefore = refs(prepared.native);
    const declined = suite.runNative(prepared.args, prepared.native, environment);

    expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
    expect(declined.stdout, "a declined run prints nothing").toBe("");
    expect(outcome(nothing, prepared.native, prepared.sides[1], prepared.output), "a declined run must not write anything").toStrictEqual(before);
    expect(refs(prepared.native), "a declined run must not commit or move a ref").toBe(refsBefore);
};

/** `HEAD` and every ref of the repository, so a commit or a branch made before a hand-over shows although the files are the same. */
const refs = (root: string): string => {
    const run = (...args: string[]): string => spawnSync("git", args, { cwd: root, encoding: "utf8" }).stdout;

    return `${run("rev-parse", "HEAD")}${run("for-each-ref")}${run("stash", "list")}`;
};

const DIRTY: Files = { "notes.txt": "x\n" };

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis import and vis split, real runs: native vs Node", () => {
    beforeAll(() => {
        repository.setup("vis-real-import-");
        splitRepository.setup("vis-real-split-");
        plain.setup("vis-real-import-plain-");
        splitPlain.setup("vis-real-split-plain-");
    });

    afterAll(() => {
        for (const suite of [repository, splitRepository, plain, splitPlain]) {
            suite.teardown();
        }
    });

    describe("import: the mistakes before git", () => {
        it("answers a missing source, a missing prefix, and neither", () => {
            expect.hasAssertions();

            expect(parity(repository, []).stderr).toBe("Missing <source>. Pass a git repository URL or local path to import.\n");
            expect(parity(repository, ["../up"]).stderr).toBe("Missing --prefix <dir>. Pass the target directory in the monorepo (e.g. packages/tooling/foo).\n");
            expect(parity(repository, ["--prefix", "packages/foo"]).stderr).toContain("Missing <source>");
            expect(parity(repository, ["--squash", "-m", "x"]).stderr).toContain("Missing <source>");
            expect(parity(plain, ["--prefix", "packages/foo"]).stderr).toContain("Missing <source>");
            expect(parity(plain, ["../up"]).stderr).toContain("Missing --prefix");
        });

        it("answers a root that is not a git working tree, naming the root", () => {
            expect.hasAssertions();

            const result = parity(plain, ["../up", "--prefix", "packages/foo"]);

            expect(result.stderr).toMatch(/^Not a git repository: \/.+\. Run inside a git working tree\.\n$/);
            expect(result.status).toBe(1);
        });

        it("answers a target that exists, before it looks at the tree", () => {
            expect.hasAssertions();

            const message = 'Target "packages/app" already exists. git subtree add requires a non-existent prefix.\n';

            expect(parity(repository, ["../up", "--prefix", "packages/app"]).stderr).toBe(message);
            expect(parity(repository, ["../up", "--prefix", "./packages/app/"]).stderr).toBe(message);
            expect(parity(repository, ["../up", "--prefix", "packages/app"], { dirty: DIRTY }).stderr).toBe(message);
            expect(parity(plain, ["../up", "--prefix", "packages/app"]).stderr).toContain("Not a git repository");
        });

        it.each([
            ["a modified file", { "packages/app/package.json": '{"name":"@s/app","changed":true}\n' }],
            ["an untracked file", DIRTY],
            ["an untracked file in a new directory", { "new/dir/file.txt": "x\n" }],
            ["an empty file", { "empty.txt": "" }],
        ])("answers a working tree with %s", (_name, dirty) => {
            expect.hasAssertions();

            const result = parity(repository, ["../up", "--prefix", "packages/foo"], { dirty });

            expect(result.stderr).toBe("Working tree has uncommitted changes. Commit or stash them before running this command.\n");
            expect(result.stdout).toBe("");
            expect(result.status).toBe(1);
        });

        it("answers a dirty tree for every option, in any spelling", () => {
            expect.hasAssertions();

            parity(repository, ["../up", "-p", "libs/foo", "-r", "v1", "-m", "msg", "--squash", "--no-register"], { dirty: DIRTY });
            parity(repository, ["--prefix=libs/foo", "--ref=v1", "--message=hi", "../up"], { dirty: DIRTY });
            parity(repository, ["../up", "--prefix", "libs/foo"], { dirty: DIRTY }, "packages/app");
        });

        it("reads a file git ignores as no change, which leaves the import to Node", () => {
            expect.hasAssertions();

            handedOver(repository, ["../up", "--prefix", "packages/foo"], { dirty: { "ignored.txt": "x\n" }, files: { ".gitignore": "ignored.txt\n" } });
        });
    });

    describe("import: hands the run to Node before it writes anything", () => {
        it.each([
            ["a clean tree", ["../up", "--prefix", "packages/foo"]],
            ["a clean tree and every option", ["../up", "--prefix", "packages/foo", "--squash", "-m", "x", "-r", "main", "--no-register"]],
            ["a source that is a URL", ["https://example.invalid/x.git", "--prefix", "packages/foo"]],
        ])("for %s", (_name, args) => {
            expect.hasAssertions();

            handedOver(repository, args);
        });

        it.each([
            ["a repeated --squash", ["../up", "--prefix", "p", "--squash", "--squash"]],
            ["a word a flag without a value may take", ["--prefix", "p", "--squash", "false"]],
            ["a repeated --prefix", ["../up", "--prefix", "p", "-p", "q"]],
            ["an empty message", ["../up", "--prefix", "p", "-m", ""]],
            ["a missing value", ["../up", "--prefix"]],
            ["a second positional", ["../up", "other", "--prefix", "p"]],
            ["an empty source", ["", "--prefix", "p"]],
            ["a prefix with a .. segment", ["../up", "--prefix", "../x"]],
            ["a control character in the message", ["../up", "--prefix", "p", "-m", "a\nb"]],
            ["a flag the command does not have", ["../up", "--prefix", "p", "--force"]],
        ])("for %s", (_name, args) => {
            expect.hasAssertions();

            handedOver(repository, args, { dirty: DIRTY });
        });

        it("when git cannot be started", () => {
            expect.hasAssertions();

            handedOver(repository, ["../up", "--prefix", "packages/foo"], { dirty: DIRTY }, { PATH: "/nonexistent-vis-real-import" });
        });

        it("when git cannot read the index, which Node reports with an error of its own", () => {
            expect.hasAssertions();

            handedOver(repository, ["../up", "--prefix", "packages/foo"], { dirty: { ".git/index": "not an index" } });
        });

        it("for a config that is code, and under the settings that change Node's output", () => {
            expect.hasAssertions();

            handedOver(repository, ["../up", "--prefix", "p"], { dirty: DIRTY, files: { "vis.config.ts": "export default { ...process.env.X };\n" } });
            handedOver(repository, ["../up", "--prefix", "p"], { dirty: DIRTY }, { DEBUG: "1" });
            handedOver(repository, ["../up", "--prefix", "p"], { dirty: DIRTY }, { CEREBRO_OUTPUT_LEVEL: "16" });
        });
    });

    describe("split: the mistakes before git", () => {
        it("answers a missing package, and a missing --output", () => {
            expect.hasAssertions();

            expect(parity(splitRepository, []).stderr).toBe("Missing <package>. Pass a project name or a workspace-relative path.\n");
            expect(parity(splitRepository, ["--output", "../out"]).stderr).toContain("Missing <package>");
            expect(parity(splitRepository, ["lib"]).stderr).toBe("Missing --output <dir>. Pass the destination directory for the new repo (or use --dry-run).\n");
            expect(parity(splitPlain, ["lib"]).stderr).toContain("Missing --output");
            expect(parity(splitPlain, []).stderr).toContain("Missing <package>");
        });

        it("answers a root that is not a git working tree, naming the root", () => {
            expect.hasAssertions();

            const result = parity(splitPlain, ["lib", "--output", "../out"]);

            expect(result.stderr).toMatch(/^Not a git repository: \/.+\. Run inside a git working tree\.\n$/);
        });

        it("answers an unknown package, with the projects it knows", () => {
            expect.hasAssertions();

            expect(parity(splitRepository, ["nope", "--output", "../out"]).stderr).toBe('Unknown package "nope". Known projects: @s/app, lib.\n');
            expect(parity(splitRepository, ["packages/none", "-o", "../out"]).stderr).toContain('Unknown package "packages/none"');
            expect(parity(splitRepository, ["nope", "--output", "../out", "--remove"], { dirty: DIRTY }).stderr).toContain("Unknown package");
        });
    });

    describe("split: the output directory", () => {
        it.each([
            ["a file", { "out/keep.txt": "k\n" }, []],
            ["a directory", {}, ["out/inner"]],
            ["a hidden file", { "out/.hidden": "" }, []],
        ])("answers an --output that holds %s, and makes nothing", (_name, beside, directories) => {
            expect.hasAssertions();

            const result = parity(splitRepository, ["lib", "--output", "../out"], { beside, directories });

            expect(result.stderr).toMatch(/^\/.+\/out\d+ is not empty\. Re-run with --force to use it anyway\.\n$/);
            expect(result.status).toBe(1);
        });

        it("answers an --output with a trailing slash, and one below the root", () => {
            expect.hasAssertions();

            expect(parity(splitRepository, ["lib", "--output", "../out/"], { beside: { "out/keep.txt": "k\n" } }).stderr).toMatch(/\/out\d+\/ is not empty/);
            expect(parity(splitRepository, ["lib", "--output", "out"], { files: { "out/keep.txt": "k\n" } }).stderr).toMatch(/\/\d+\/out is not empty/);
        });

        it("checks the output before the tree", () => {
            expect.hasAssertions();

            expect(parity(splitRepository, ["lib", "--output", "../out", "--remove"], { beside: { "out/keep.txt": "k\n" }, dirty: DIRTY }).stderr).toContain("is not empty");
        });

        it("hands a run over that is not refused: an empty or forced output, or no --remove", () => {
            expect.hasAssertions();

            handedOver(splitRepository, ["lib", "--output", "../out"]);
            handedOver(splitRepository, ["lib", "--output", "../out"], { directories: ["out"] });
            handedOver(splitRepository, ["lib", "--output", "../out", "--force"], { beside: { "out/keep.txt": "k\n" } });
            handedOver(splitRepository, ["lib", "--output", "../out"], { dirty: DIRTY });
            handedOver(splitRepository, ["lib", "--output", "../out", "--remove"]);
            handedOver(splitRepository, ["lib", "--output", "../out", "--remove", "--push", "--remote", "x"]);
        });

        it("hands over an --output that is a file, which Node reports with an error of its own", () => {
            expect.hasAssertions();

            handedOver(splitRepository, ["lib", "--output", "../out", "--remove"], { beside: { out: "a file\n" }, dirty: DIRTY });
        });
    });

    describe("split --remove on a dirty tree", () => {
        it("answers it, and leaves the output directory made, as Node does", () => {
            expect.hasAssertions();

            const result = parity(splitRepository, ["@s/app", "--output", "../out", "--remove"], { dirty: DIRTY });

            expect(result.stderr).toBe("Working tree has uncommitted changes. Commit or stash them before running this command.\n");
            expect(result.status).toBe(1);
        });

        it("makes every missing directory of a nested output", () => {
            expect.hasAssertions();

            parity(splitRepository, ["lib", "--output", "../out/a/b/c", "--remove"], { dirty: DIRTY });
        });

        it("leaves an existing empty output as it is", () => {
            expect.hasAssertions();

            parity(splitRepository, ["lib", "--output", "../out", "--remove"], { directories: ["out"], dirty: DIRTY });
        });

        it("accepts a non-empty output under --force", () => {
            expect.hasAssertions();

            parity(splitRepository, ["lib", "--output", "../out", "--force", "--remove"], { beside: { "out/keep.txt": "k\n" }, dirty: DIRTY });
        });

        it("makes an output below the root, which git reads as nothing", () => {
            expect.hasAssertions();

            parity(splitRepository, ["lib", "-o", "out/dir", "--remove"], { dirty: DIRTY });
        });

        it("for every other flag, a modified file, and from a project directory", () => {
            expect.hasAssertions();

            parity(splitRepository, ["lib", "--output", "../out", "--remote", "git@h:x/y.git", "--push", "--annotate", "--branch", "dev", "--remove"], { dirty: DIRTY });
            parity(splitRepository, ["lib", "--output", "../out", "--remove"], { dirty: { "packages/lib/package.json": '{"name":"lib","x":1}\n' } });
            parity(splitRepository, ["lib", "--output", "../out", "--remove"], { dirty: DIRTY }, "packages/app");
        });

        it("hands over a repository with a submodule, where the directory itself changes what git status says", () => {
            expect.hasAssertions();

            handedOver(splitRepository, ["lib", "--output", "vendor/sub", "--remove"], { dirty: DIRTY, gitlink: "vendor/sub" });
            handedOver(splitRepository, ["lib", "--output", "../out", "--remove"], { dirty: DIRTY, gitlink: "vendor/sub" });
        });

        it("takes away the directories it made when a later one cannot be made, before it hands over", () => {
            expect.hasAssertions();

            handedOver(splitRepository, ["lib", "--output", "<SIDE>/<OUT>/new/.", "--remove"], { dirty: DIRTY });
            handedOver(splitRepository, ["lib", "--output", `<SIDE>/<OUT>/new/${"x".repeat(300)}`, "--remove"], { dirty: DIRTY });
        });

        it("makes no directory when the output cannot be made, which Node reports with an error of its own", () => {
            expect.hasAssertions();

            handedOver(splitRepository, ["lib", "--output", "../out/file/sub", "--remove"], { beside: { "out/file": "a file\n" }, dirty: DIRTY });
        });
    });

    describe("split: hands the run to Node before it writes anything", () => {
        it.each([
            ["a repeated --output", ["lib", "--output", "../out", "-o", "../x", "--remove"]],
            ["an inline short alias", ["lib", "-o=../out", "--remove"]],
            ["a value that starts with a dash", ["lib", "--output", "-x", "--remove"]],
            ["a missing value", ["lib", "--output", "../out", "--remote"]],
            ["a second positional", ["lib", "app", "--output", "../out", "--remove"]],
            ["a flag the command does not have", ["lib", "--output", "../out", "--remove", "--frobnicate"]],
            ["a value that holds a space", ["lib", "--output", "../out dir", "--remove"]],
        ])("for %s", (_name, args) => {
            expect.hasAssertions();

            handedOver(splitRepository, args, { dirty: DIRTY });
        });

        it("when git cannot be started, and outside CI's settings", () => {
            expect.hasAssertions();

            handedOver(splitRepository, ["lib", "--output", "../out", "--remove"], { dirty: DIRTY }, { PATH: "/nonexistent-vis-real-split" });
            handedOver(splitRepository, ["lib", "--output", "../out", "--remove"], { dirty: DIRTY }, { DEBUG: "1" });
        });
    });
});
