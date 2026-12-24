import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { transformHookScript } from "../../src/commands/hook/migrate";
import { rewriteHuskyScript } from "../../src/commands/migrate/constants";
import { DELEGATED_COLOUR_ENVIRONMENTS, SHORT_COLOUR_ENVIRONMENTS } from "./colour-environments";
import { packageManagerStubSource } from "./corepack-stub";
import type { HookOutcome, Setup } from "./hook-git-harness";
import { commitAll, git, hookOutcome, hooksPath, ISOLATED_GIT, modeOf, NODE_FALLBACK, prepare, state } from "./hook-git-harness";
import type { Files, Result } from "./workspace-parity-harness";
import { binary, Harness, nodeEntry, workspaceFiles } from "./workspace-parity-harness";

/**
 * `vis hook migrate` exists twice: the Node handler (`src/commands/hook/{handler,migrate,install}.ts`) and the native one
 * (`native/cli/src/hook/migrate.rs`), which answers the husky branch. Both run on identical repositories with a stub package
 * manager on `PATH`, and the outcome compared is what the command prints, its exit status, every file with its permission
 * bits, `core.hooksPath`, and what the stub logged: the arguments, working directory and environment the package
 * manager was started with (the launcher's own variables, which every native command that runs a child leaves in, are not dumped). A shape the binary does not answer must be handed to Node before the package manager runs and
 * before it prints or changes anything (`delegation`).
 */

const harness = new Harness(["hook", "migrate"]);

const HUSKY_DIRECTORY = {
    ".husky/_/.gitignore": "*",
    ".husky/_/husky.sh": "# husky\n",
    ".husky/pre-commit": "npx lint-staged\n",
};

const HOOK_NAMES = [
    "applypatch-msg",
    "commit-msg",
    "post-applypatch",
    "post-checkout",
    "post-commit",
    "post-merge",
    "post-rewrite",
    "pre-applypatch",
    "pre-auto-gc",
    "pre-commit",
    "pre-merge-commit",
    "pre-push",
    "pre-rebase",
    "prepare-commit-msg",
];

const SOURCE = '. "$(dirname "$0")/_/husky.sh"';
const COMMON = '. "$(dirname "$0")/common.sh"';

interface Case extends Setup {
    /** Changes both trees after the repository is set up. */
    arrange?: (root: string) => void;
    /** Undoes what `arrange` made unremovable (a read-only directory), once the run is over. */
    restore?: (root: string) => void;
    /** The `STUB_*` variables of the stub package manager. */
    stub?: Record<string, string>;
}

interface Outcome extends HookOutcome {
    /** What the stub package manager logged, with the workspace root masked. */
    stubLog: string;
}

let bindir = "";
let logs = "";
let counter = 0;

const readLog = (file: string, root: string): string => (existsSync(file) ? readFileSync(file, "utf8").replaceAll(root, "<ROOT>") : "");

const outcomeOf = (result: Result, root: string, log: string): Outcome => {
    return { ...hookOutcome(result, root), stubLog: readLog(log, root) };
};

const newLog = (): string => {
    counter += 1;

    return join(logs, `stub-${counter}.log`);
};

const run = (files: Files, args: string[], setup: Case, environment: Record<string, string>, delegated: "declined" | "partial" | false) => {
    const [nodeRoot, nativeRoot] = harness.pair(files);
    const roots = [nodeRoot, nativeRoot];
    const base = { ...ISOLATED_GIT, PATH: `${bindir}${delimiter}${process.env["PATH"]}`, ...setup.stub, ...environment };
    const nodeLog = newLog();
    const nativeLog = newLog();

    for (const root of [nodeRoot, nativeRoot]) {
        prepare(root, setup);
        setup.arrange?.(root);
    }

    try {
        return runPair(files, args, setup, base, delegated, [nodeRoot, nativeRoot], [nodeLog, nativeLog]);
    } finally {
        for (const root of roots) {
            setup.restore?.(root);
        }
    }
};

const runPair = (files: Files, args: string[], setup: Case, base: Record<string, string>, delegated: "declined" | "partial" | false, [nodeRoot, nativeRoot]: [string, string], [nodeLog, nativeLog]: [string, string]) => {
    const node = harness.runNode(args, nodeRoot, { ...base, STUB_LOG: nodeLog });

    if (delegated) {
        const probe = harness.materialize("native", files);
        const probeLog = newLog();

        prepare(probe, setup);
        setup.arrange?.(probe);

        try {
            const before = state(probe);
            const declined = harness.runNative(args, probe, { ...base, STUB_LOG: probeLog });

            expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
            expect(declined.stdout, "a declined run prints nothing").toBe("");
            expect(existsSync(probeLog), "a declined run starts no package manager").toBe(false);

            if (delegated === "declined") {
                expect(state(probe), "a declined run must not change core.hooksPath or a file").toStrictEqual(before);
            }
        } finally {
            setup.restore?.(probe);
        }
    }

    const native = harness.runNative(args, nativeRoot, { ...base, ...(delegated ? NODE_FALLBACK : {}), STUB_LOG: nativeLog });

    if (!delegated) {
        expect(native.status, `native stderr: ${native.stderr}`).not.toBe(70);
    }

    const nativeOutcome = outcomeOf(native, nativeRoot, nativeLog);
    const nodeOutcome = outcomeOf(node, nodeRoot, nodeLog);

    expect(nativeOutcome).toStrictEqual(nodeOutcome);

    return { native, nativeRoot, node: nodeOutcome, nodeRoot };
};

/** The directory of `git`: a `PATH` with no package manager in it that a run still finds git on. */
const gitPath = (): string => dirname(execFileSync("sh", ["-c", "command -v git"], { encoding: "utf8" }).trim());

const isRoot = typeof process.getuid === "function" && process.getuid() === 0;

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis hook migrate (husky): native vs Node", () => {
    beforeAll(() => {
        harness.setup("vis-hook-migrate-parity-");
        bindir = mkdtempSync(join(tmpdir(), "vis-hook-migrate-stubs-"));
        logs = mkdtempSync(join(tmpdir(), "vis-hook-migrate-logs-"));

        for (const name of ["pnpm", "npm", "yarn", "bun"]) {
            writeFileSync(join(bindir, name), packageManagerStubSource(name), { mode: 0o755 });
        }
    });

    afterAll(() => {
        harness.teardown();
        rmSync(bindir, { force: true, recursive: true });
        rmSync(logs, { force: true, recursive: true });
    });

    const parity = (files: Files = workspaceFiles(HUSKY_DIRECTORY), args: string[] = [], setup: Case = {}, environment: Record<string, string> = {}) => run(files, args, setup, environment, false);

    const delegation = (files: Files = workspaceFiles(HUSKY_DIRECTORY), args: string[] = [], setup: Case = {}, environment: Record<string, string> = {}, mode: "declined" | "partial" = "declined") =>
        run(files, args, setup, environment, mode);

    describe("accepted shapes", () => {
        it("migrates a hook, installs the dispatcher and removes husky", () => {
            expect.hasAssertions();

            const { native, nativeRoot } = parity();

            expect(native.stdout).toBe(
                "Found husky at .husky/\n  Migrated pre-commit\nRemoving husky package via pnpm...\nRemoved .husky/\nMigration complete: 1 hook migrated from .husky/ to .vis/hooks/\n",
            );
            expect(native.status).toBe(0);
            expect(hooksPath(nativeRoot)).toBe(".vis/hooks/_");
            expect(modeOf(nativeRoot, ".vis/hooks/pre-commit")).toBe("755");
            expect(modeOf(nativeRoot, ".vis/hooks/_/h")).toBe("755");
            expect(existsSync(join(nativeRoot, ".husky"))).toBe(false);
        });

        it("starts the package manager as Node does: the arguments, the working directory and the environment", () => {
            expect.hasAssertions();

            const { node } = parity();

            expect(node.stubLog).toContain("pnpm:remove husky\ncwd:");
            expect(node.stubLog).toContain("CEREBRO_OUTPUT_LEVEL=32\n");
            expect(node.stubLog).toContain("VIS_MONOREPO_ROOT=<ROOT>\n");
        });

        it("migrates the husky 8 layout, which sources husky.sh from every hook", () => {
            expect.hasAssertions();

            parity(
                workspaceFiles({
                    ".husky/.gitignore": "_\n",
                    ".husky/_/husky.sh": "x",
                    ".husky/commit-msg": `#!/usr/bin/env sh\n. "$(dirname -- "$0")/_/husky.sh"\n\nnpx --no -- commitlint --edit "$1"\n`,
                    ".husky/pre-commit": `#!/usr/bin/env sh\n${SOURCE}\n\nnpx lint-staged\n`,
                }),
            );
        });

        it("migrates every hook name, in the order Node lists them", () => {
            expect.hasAssertions();

            parity(workspaceFiles(Object.fromEntries(HOOK_NAMES.map((name) => [`.husky/${name}`, `echo ${name}\n`]))));
        });

        it("copies common.sh and keeps the line that sources it", () => {
            expect.hasAssertions();

            parity(
                workspaceFiles({
                    ".husky/common.sh": "echo common\n",
                    ".husky/pre-commit": `${SOURCE}\n${COMMON}\nnpx lint\n`,
                    ".husky/pre-push": "npx test\n",
                }),
            );
        });

        it("drops the line that sources common.sh when there is no common.sh", () => {
            expect.hasAssertions();

            parity(workspaceFiles({ ".husky/pre-commit": `${SOURCE}\n${COMMON}\nnpx lint\n` }));
        });

        it("migrates hooks that hold no command", () => {
            expect.hasAssertions();

            parity(workspaceFiles({ ".husky/commit-msg": "", ".husky/pre-commit": "#!/usr/bin/env sh\n", ".husky/pre-push": SOURCE }));
        });

        it("reports a husky directory with no hook in it", () => {
            expect.hasAssertions();

            const { native } = parity(workspaceFiles({ ".husky/_/husky.sh": "x" }));

            expect(native.stdout).toContain("No user-defined hooks found in husky directory.\n");
            expect(native.stdout).toContain("Migration complete: 0 hooks migrated from .husky/ to .vis/hooks/\n");
        });

        it("migrates from .config/husky", () => {
            expect.hasAssertions();

            parity(workspaceFiles({ ".config/husky/pre-commit": "x\n" }));
        });

        it("takes .husky when both directories exist and leaves the other alone", () => {
            expect.hasAssertions();

            const { nativeRoot } = parity(workspaceFiles({ ".config/husky/pre-push": "b\n", ".husky/pre-commit": "a\n" }));

            expect(existsSync(join(nativeRoot, ".config/husky/pre-push"))).toBe(true);
        });

        it("skips the files that are not hooks", () => {
            expect.hasAssertions();

            parity(workspaceFiles({ ".husky/.hidden": "h", ".husky/custom": "c", ".husky/pre-commit": "x\n", ".husky/README.md": "r", ".husky/sub/pre-push": "n" }));
        });

        it("keeps the mode and the content of a hook the hooks directory already has, and its other files", () => {
            expect.hasAssertions();

            parity(workspaceFiles({ ".husky/commit-msg": "new\n", ".husky/pre-commit": "npx lint\n", ".vis/hooks/commit-msg": "old\n", ".vis/hooks/pre-commit": "#!/usr/bin/env sh\n", ".vis/hooks/pre-push": "keep\n" }), [], {
                arrange: (root) => { chmodSync(join(root, ".vis/hooks/pre-commit"), 0o644); },
            });
        });

        it("bakes skipInCI of config.json into the dispatcher it writes", () => {
            expect.hasAssertions();

            parity(workspaceFiles({ ...HUSKY_DIRECTORY, ".vis/hooks/config.json": `${JSON.stringify({ skipInCI: true, stages: {}, version: 1 })}\n` }));
        });

        it.each([[["--hooks-dir", ".githooks"]], [["--hooks-dir=ci/hooks"]], [["--hooks-dir", "a/b/c"]]])("migrates into the directory given as %j", (args) => {
            expect.hasAssertions();

            const { node } = parity(workspaceFiles({ ...HUSKY_DIRECTORY, "package.json": `${JSON.stringify({ name: "root", scripts: { prepare: "husky" } }, null, 2)}\n` }), args);

            expect(node.tree["package.json"]).toBeDefined();
        });

        it("migrates again over a directory a first run migrated into", () => {
            expect.hasAssertions();

            const files = workspaceFiles({ ".vis/hooks/_/h": "stale", ".vis/hooks/pre-commit": "stale\n", ...HUSKY_DIRECTORY });

            parity(files);
        });

        it("says there is nothing to migrate when it runs a second time", () => {
            expect.hasAssertions();

            const [nodeRoot, nativeRoot] = harness.pair(workspaceFiles(HUSKY_DIRECTORY));
            const env = { ...ISOLATED_GIT, PATH: `${bindir}${delimiter}${process.env["PATH"]}`, STUB_LOG: newLog() };

            for (const root of [nodeRoot, nativeRoot]) {
                prepare(root, {});
                harness.runNode([], root, env);
            }

            const node = harness.runNode([], nodeRoot, env);
            const native = harness.runNative([], nativeRoot, env);

            expect(native.status).toBe(1);
            expect(native.stderr).toBe("No husky (.husky/) or prek (.pre-commit-config.yaml / prek.toml) configuration found to migrate.\n");
            expect(hookOutcome(native, nativeRoot)).toStrictEqual(hookOutcome(node, nodeRoot));
        });

        it("reports a directory that is not a git repository and migrates the hooks", () => {
            expect.hasAssertions();

            const { native } = parity(workspaceFiles(HUSKY_DIRECTORY), [], { repository: false });

            expect(native.stdout).toBe(
                "Found husky at .husky/\n.git directory not found (not a git repository)\n  Migrated pre-commit\nRemoving husky package via pnpm...\nRemoved .husky/\nMigration complete: 1 hook migrated from .husky/ to .vis/hooks/\n",
            );
        });

        it("skips the dispatcher under VIS_GIT_HOOKS=0 and still migrates", () => {
            expect.hasAssertions();

            const { native, nativeRoot } = parity(workspaceFiles(HUSKY_DIRECTORY), [], {}, { VIS_GIT_HOOKS: "0" });

            expect(native.stdout).toContain("skip install (git hooks disabled via VIS_GIT_HOOKS=0)\n");
            expect(existsSync(join(nativeRoot, ".vis/hooks/_"))).toBe(false);
        });

        it.each(["1", "2", "false"])("installs under VIS_GIT_HOOKS=%s", (value) => {
            expect.hasAssertions();

            parity(workspaceFiles(HUSKY_DIRECTORY), [], {}, { VIS_GIT_HOOKS: value });
        });

        it.each(SHORT_COLOUR_ENVIRONMENTS)("prints what Node does under %j", (...[environment]: Record<string, string>[]) => {
            expect.hasAssertions();

            parity(workspaceFiles(HUSKY_DIRECTORY), [], {}, environment);
        });
    });

    describe("core.hooksPath", () => {
        it.each([[".husky/_"], [".husky"], [".husky/custom"]])("unsets the value %s that husky set", (value) => {
            expect.hasAssertions();

            const { nativeRoot } = parity(workspaceFiles(HUSKY_DIRECTORY), [], { config: { "core.hooksPath": value } });

            expect(hooksPath(nativeRoot)).toBe(".vis/hooks/_");
        });

        it("unsets a husky value under VIS_GIT_HOOKS=0 as well, before it skips the install", () => {
            expect.hasAssertions();

            const { nativeRoot } = parity(workspaceFiles(HUSKY_DIRECTORY), [], { config: { "core.hooksPath": ".husky/_" } }, { VIS_GIT_HOOKS: "0" });

            expect(hooksPath(nativeRoot)).toBeUndefined();
        });

        it("keeps a value that already names the dispatcher", () => {
            expect.hasAssertions();

            parity(workspaceFiles(HUSKY_DIRECTORY), [], { config: { "core.hooksPath": ".vis/hooks/_" } });
        });

        it("leaves another tool's value alone under VIS_GIT_HOOKS=0, which skips before it looks", () => {
            expect.hasAssertions();

            const { nativeRoot } = parity(workspaceFiles(HUSKY_DIRECTORY), [], { config: { "core.hooksPath": ".githooks" } }, { VIS_GIT_HOOKS: "0" });

            expect(hooksPath(nativeRoot)).toBe(".githooks");
        });

        it("reads a value husky's directory name merely starts with as husky's (--hooks-dir .husky-vis)", () => {
            expect.hasAssertions();

            parity(workspaceFiles(HUSKY_DIRECTORY), ["--hooks-dir", ".husky-vis"], { config: { "core.hooksPath": ".husky-vis/_" } }, { VIS_GIT_HOOKS: "0" });
        });

        it("replaces a value that only the user's global configuration set", () => {
            expect.hasAssertions();

            const directory = mkdtempSync(join(tmpdir(), "vis-hook-migrate-global-"));
            const file = join(directory, "gitconfig");

            writeFileSync(file, "[core]\n\thooksPath = /nowhere/else\n");

            try {
                const { nativeRoot } = parity(workspaceFiles(HUSKY_DIRECTORY), [], {}, { GIT_CONFIG_GLOBAL: file });

                expect(hooksPath(nativeRoot)).toBe(".vis/hooks/_");
            } finally {
                rmSync(directory, { force: true, recursive: true });
            }
        });
    });

    describe("package.json", () => {
        const scripts = {
            keep: "echo husky",
            n: 1,
            postinstall: "husky install",
            pre: "npx husky install .config/husky && echo x",
            prepare: "husky",
            remove: "rm -rf husky",
            two: "husky; husky install",
            viz: "vis hook install",
            viz2: "husky install && vis hook install ",
            viz3: "vis hook install ",
        };

        it("replaces the husky calls of the scripts and reports each", () => {
            expect.hasAssertions();

            const { native, nativeRoot } = parity(workspaceFiles(HUSKY_DIRECTORY, { scripts: { ...scripts, viz2: undefined } }));

            expect(native.stdout).toContain("Updated package.json scripts:\n");
            expect(native.stdout).toContain('  replaced husky with "vis hook install" in "prepare" script\n');
            expect(native.stdout).toContain('  updated "viz3" script\n');
            expect(readFileSync(join(nativeRoot, "package.json"), "utf8")).toContain('"prepare": "vis hook install"');
        });

        it("names a custom hooks directory in the replacement", () => {
            expect.hasAssertions();

            const { native } = parity(workspaceFiles(HUSKY_DIRECTORY, { scripts: { prepare: "husky install" } }), ["--hooks-dir", ".githooks"]);

            expect(native.stdout).toContain('replaced husky with "vis hook install --hooks-dir .githooks" in "prepare" script');
        });

        it.each([
            ['{\n\t"name": "r",\n\t"scripts": {\n\t\t"prepare": "husky"\n\t}\n}\n', "tabs"],
            ['{"name":"r","scripts":{"prepare":"husky install"}}', "compact, which Node writes with four spaces"],
            ['{\n  "name": "r",\n  "scripts": {"prepare": "husky"}\n}', "no final newline"],
            ['{\r\n  "name": "r",\r\n  "scripts": {"prepare": "husky"}\r\n}\r\n', "CRLF"],
            ['{\n      "name": "r",\n      "scripts": {"prepare": "husky"}\n}\n', "six spaces"],
            ['{\n            "name": "r",\n            "scripts": {"prepare": "husky"}\n}\n', "twelve spaces, which JSON.stringify cuts to ten"],
            ['{\n  "name": "r",\n  "scripts": {"prepare": "husky"},\n  "nested": {"a": [1, 2, {"b": null}], "empty": {}, "list": [], "text": "caf\u00E9 \\u0001 \\" \\\\ / \u2028"}\n}\n', "values of every kind"],
        ])("rewrites package.json written as %# (%s)", (text) => {
            expect.hasAssertions();

            parity({ ...workspaceFiles(HUSKY_DIRECTORY), "package.json": text });
        });

        it("takes the indent of .editorconfig first", () => {
            expect.hasAssertions();

            const { nativeRoot } = parity({
                ...workspaceFiles(HUSKY_DIRECTORY),
                ".editorconfig": "root = true\n[*]\nindent_style = tab\n",
                "package.json": '{\n  "name": "r",\n  "scripts": {"prepare": "husky"}\n}\n',
            });

            expect(readFileSync(join(nativeRoot, "package.json"), "utf8")).toContain('\n\t"scripts"');
        });

        it("ignores .editorconfig when vis.config says editorconfig: false", () => {
            expect.hasAssertions();

            const { nativeRoot } = parity({
                ...workspaceFiles(HUSKY_DIRECTORY),
                ".editorconfig": "[*]\nindent_style = tab\n",
                "package.json": '{\n  "name": "r",\n  "scripts": {"prepare": "husky"}\n}\n',
                "vis.config.ts": "export default { editorconfig: false };\n",
            });

            expect(readFileSync(join(nativeRoot, "package.json"), "utf8")).toContain('\n  "scripts"');
        });

        it("runs with a literal vis.config that holds nothing Node acts on", () => {
            expect.hasAssertions();

            parity({ ...workspaceFiles(HUSKY_DIRECTORY), "vis.config.ts": "export default { };\n" });
        });

        it.each([[{}], [{ scripts: {} }], [{ scripts: { build: "tsc" } }], [{ scripts: "" }], [{ scripts: null }], [{ scripts: { a: ["husky"] } }]])("leaves a package.json of %j alone", (manifest) => {
            expect.hasAssertions();

            const { nativeRoot } = parity(workspaceFiles(HUSKY_DIRECTORY, manifest));

            expect(readFileSync(join(nativeRoot, "package.json"), "utf8")).not.toContain("vis hook");
        });

        it("rewrites a husky call that is not the first command of a script", () => {
            expect.hasAssertions();

            parity(workspaceFiles(HUSKY_DIRECTORY, { scripts: { a: "echo x && husky install", b: "(husky)", c: "cd x; npx husky" } }));
        });

        it("runs without a package.json", () => {
            expect.hasAssertions();

            const files = workspaceFiles(HUSKY_DIRECTORY);

            delete files["package.json"];

            parity(files);
        });

        it("reads package.json again after the package manager has edited it", () => {
            expect.hasAssertions();

            const edited = `${JSON.stringify({ name: "edited", scripts: { prepare: "husky install" } }, null, 4)}\n`;
            const { native, nativeRoot } = parity(workspaceFiles(HUSKY_DIRECTORY), [], { stub: { STUB_WRITE_PACKAGE: edited } });

            expect(native.stdout).toContain('in "prepare" script');
            expect(readFileSync(join(nativeRoot, "package.json"), "utf8")).toContain('"name": "edited"');
        });

        it("keeps the mode of package.json", () => {
            expect.hasAssertions();

            const { nativeRoot } = parity(workspaceFiles(HUSKY_DIRECTORY, { scripts: { prepare: "husky" } }), [], { arrange: (root) => { chmodSync(join(root, "package.json"), 0o600); } });

            expect(modeOf(nativeRoot, "package.json")).toBe("600");
        });
    });

    describe("the package manager", () => {
        it.each([
            ["exits non-zero with a message", { STUB_EXIT: "1", STUB_STDERR: "boom" }],
            ["exits non-zero with nothing on stderr", { STUB_EXIT: "3" }],
            ["exits non-zero with only stdout", { STUB_EXIT: "1", STUB_STDOUT: "out" }],
            ["prints format characters", { STUB_EXIT: "1", STUB_STDERR: "100% %s %d %% done" }],
            ["prints several lines and spaces around them", { STUB_EXIT: "1", STUB_STDERR: "  first\n\n  second  \n\n" }],
            ["prints text that is not ASCII", { STUB_EXIT: "1", STUB_STDERR: "caf\u00E9 \u2713 \u{1F600}" }],
            ["prints bytes that are not UTF-8", { STUB_EXIT: "1", STUB_STDERR_PRINTF: String.raw`bad \377\376 and \342\202 end` }],
            ["prints white space only JavaScript trims", { STUB_EXIT: "1", STUB_STDERR_PRINTF: String.raw`\357\273\277x\302\205` }],
            ["succeeds and prints on stderr", { STUB_STDERR: "warn: deprecated" }],
            ["prints more than a MiB and is ended", { STUB_FLOOD: "1" }],
            ["leaves a process running that prints on stderr later", { STUB_EXIT: "1", STUB_RUN: "(sleep 1; echo late >&2) &", STUB_STDERR: "early" }],
            ["replaces the husky directory with a file", { STUB_RUN: "rm -rf .husky; echo x > .husky" }],
        ])("a package manager that %s", (_title, stub) => {
            expect.hasAssertions();

            const { native } = parity(workspaceFiles(HUSKY_DIRECTORY), [], { stub });

            expect(native.status).toBe(0);
        });

        it("a package manager that is not on PATH is reported as an unknown error", () => {
            expect.hasAssertions();

            const { native } = parity(workspaceFiles(HUSKY_DIRECTORY), [], {}, { PATH: gitPath() });

            expect(native.stdout).toContain("Warning: failed to remove husky via pnpm (unknown error)\n");
        });

        it("still removes the husky directory when the package manager fails", () => {
            expect.hasAssertions();

            const { nativeRoot } = parity(workspaceFiles(HUSKY_DIRECTORY), [], { stub: { STUB_EXIT: "1" } });

            expect(existsSync(join(nativeRoot, ".husky"))).toBe(false);
        });
    });

    describe("a package manager that fills stderr", () => {
        it("is ended past a MiB, and what it printed is kept up to there", () => {
            expect.hasAssertions();

            // Where Node's captured text ends depends on the size of its reads, so only the bound is compared.
            const [, nativeRoot] = harness.pair(workspaceFiles(HUSKY_DIRECTORY));

            prepare(nativeRoot, {});

            // The warning holds more than a MiB, which the harness's own `spawnSync` would cut off.
            const native = spawnSync(binary as string, ["hook", "migrate"], {
                cwd: nativeRoot,
                encoding: "utf8",
                env: Harness.environment({ ...ISOLATED_GIT, PATH: `${bindir}${delimiter}${process.env["PATH"]}`, STUB_EXIT: "1", STUB_LOG: newLog(), STUB_RUN: "yes x | head -c 3000000 >&2" }),
                maxBuffer: 16 * 1024 * 1024,
            });

            expect(native.status).toBe(0);
            expect(native.stdout).toContain("Warning: failed to remove husky via pnpm (x\nx");
            expect(native.stdout.length).toBeGreaterThan(1_000_000);
            expect(native.stdout.length).toBeLessThan(1_300_000);
        });
    });

    describe("what the user can get wrong", () => {
        it("a directory with neither husky nor prek", () => {
            expect.hasAssertions();

            const { native } = parity(workspaceFiles({}));

            expect(native.status).toBe(1);
            expect(native.stderr).toBe("No husky (.husky/) or prek (.pre-commit-config.yaml / prek.toml) configuration found to migrate.\n");
        });

        it.each([[".pre-commit-config.yaml"], [".pre-commit-config.yml"], ["prek.toml"]])("husky and prek (%s) side by side", (file) => {
            expect.hasAssertions();

            const { native } = parity(workspaceFiles({ ...HUSKY_DIRECTORY, [file]: "repos: []\n" }));

            expect(native.stderr).toBe(`Found both husky (.husky/) and prek (${file}). Migrate one at a time \u2014 rename or remove one before retrying.\n`);
            expect(native.status).toBe(1);
        });

        it("names the first prek file when there are several", () => {
            expect.hasAssertions();

            const { native } = parity(workspaceFiles({ ...HUSKY_DIRECTORY, ".pre-commit-config.yml": "", "prek.toml": "" }));

            expect(native.stderr).toContain("(.pre-commit-config.yml)");
        });

        it("a husky entry that is a file is no husky directory", () => {
            expect.hasAssertions();

            parity(workspaceFiles({ ".husky": "file" }));
            parity(workspaceFiles({ ".config/husky/pre-commit": "x\n", ".husky": "file" }));
        });

        it("refuses both, even for a dry run", () => {
            expect.hasAssertions();

            parity(workspaceFiles({ ...HUSKY_DIRECTORY, "prek.toml": "" }), ["--dry-run"]);
            parity(workspaceFiles({}), ["--dry-run"]);
        });
    });

    describe("--dry-run", () => {
        it("lists what it would do and writes nothing", () => {
            expect.hasAssertions();

            const { native, nativeRoot } = parity(workspaceFiles({ ...HUSKY_DIRECTORY, ".husky/commit-msg": "y", ".husky/common.sh": "c" }), ["--dry-run"]);

            expect(native.stdout).toBe(
                '(dry-run) no files will be written\nFound husky at .husky/\n  (would migrate) commit-msg\n  (would copy) common.sh\n  (would migrate) pre-commit\n  (would remove) husky npm package\n  (would replace) husky install calls in package.json scripts with "vis hook install"\n  (would remove) .husky/ directory\nwould migrate 2 hooks from .husky/ to .vis/hooks/\n',
            );
            expect(existsSync(join(nativeRoot, ".vis"))).toBe(false);
            expect(existsSync(join(nativeRoot, ".husky"))).toBe(true);
        });

        it.each([[["--dry-run", "--hooks-dir", ".githooks"]], [["--hooks-dir=x/y", "--dry-run"]]])("with a hooks directory (%j)", (args) => {
            expect.hasAssertions();

            parity(workspaceFiles(HUSKY_DIRECTORY), args);
        });

        it("with no hook, one hook, and outside a repository", () => {
            expect.hasAssertions();

            parity(workspaceFiles({ ".husky/_/husky.sh": "x" }), ["--dry-run"]);
            parity(workspaceFiles({ ".husky/pre-commit": "x" }), ["--dry-run"], { repository: false });
        });

        it("starts no package manager", () => {
            expect.hasAssertions();

            const { node } = parity(workspaceFiles(HUSKY_DIRECTORY), ["--dry-run"]);

            expect(node.stubLog).toBe("");
        });
    });

    describe("outcomes handed to Node", () => {
        // The prek branch is answered by the binary's own readers (`hook-migrate-prek-parity.test.ts` holds its corpus); a config the reader
        // does not take is handed to Node, as this YAML is for TOML.
        it.each([[".pre-commit-config.yaml"], [".pre-commit-config.yml"]])("a prek configuration (%s) with no husky is the prek branch, which the binary answers", (file) => {
            expect.hasAssertions();

            parity(workspaceFiles({ [file]: "repos: []\n" }));
        });

        it("a prek.toml the binary's reader does not take is the prek branch of Node", () => {
            expect.hasAssertions();

            delegation(workspaceFiles({ "prek.toml": "repos: []\n" }));
        });

        it.each([["{ not json"], ["null"], ["[]"], ["1.0"], ['{"v":1.5,"scripts":{"prepare":"husky"}}'], ['{"2":"b","scripts":{"prepare":"husky"}}'], ['{"a":1,"a":2}'], ['{"scripts":"husky"}'], ['{"scripts":["husky"]}'], ['{"scripts":{"prepare":"husky && vis hook install"}}'], ['{"scripts":{"a":"vis hook install && husky"}}']])(
            "a package.json of %s",
            (text) => {
                expect.hasAssertions();

                delegation({ ...workspaceFiles(HUSKY_DIRECTORY), "package.json": text });
            },
        );

        it("a package.json that is a symbolic link", () => {
            expect.hasAssertions();

            delegation({ ...workspaceFiles(HUSKY_DIRECTORY), "package.json": { link: "real.json" }, "real.json": '{"scripts":{"prepare":"husky"}}\n' });
        });

        it.skipIf(isRoot)("a package.json that cannot be written", () => {
            expect.hasAssertions();

            delegation(workspaceFiles(HUSKY_DIRECTORY, { scripts: { prepare: "husky" } }), [], { arrange: (root) => { chmodSync(join(root, "package.json"), 0o444); } }, {}, "declined");
        });

        it("a dangling link in the husky directory is an exception in Node", () => {
            expect.hasAssertions();

            delegation(workspaceFiles({ ...HUSKY_DIRECTORY, ".husky/bad": { link: "missing" } }));
        });

        it("a hook that is a link", () => {
            expect.hasAssertions();

            delegation(workspaceFiles({ ".husky/pre-commit": { link: "real" }, ".husky/real": "x\n" }));
        });

        it("a husky directory that is a link", () => {
            expect.hasAssertions();

            delegation(workspaceFiles({ ".husky": { link: "other" }, "other/pre-commit": "x\n" }));
        });

        it("a hook that is not UTF-8", () => {
            expect.hasAssertions();

            delegation(workspaceFiles({ ".husky/pre-commit": Buffer.from([0x65, 0x63, 0x68, 0x6f, 0x20, 0xff, 0x0a]) }));
        });

        it.skipIf(isRoot)("a hook that cannot be read is an exception in Node", () => {
            expect.hasAssertions();

            const [nodeRoot, nativeRoot] = harness.pair(workspaceFiles(HUSKY_DIRECTORY));
            const probe = harness.materialize("native", workspaceFiles(HUSKY_DIRECTORY));
            const base = { ...ISOLATED_GIT, PATH: `${bindir}${delimiter}${process.env["PATH"]}` };
            const [nodeLog, nativeLog, probeLog] = [newLog(), newLog(), newLog()];

            for (const directory of [nodeRoot, nativeRoot, probe]) {
                prepare(directory, {});
                chmodSync(join(directory, ".husky/pre-commit"), 0);
            }

            try {
                const node = harness.runNode([], nodeRoot, { ...base, STUB_LOG: nodeLog });
                const declined = harness.runNative([], probe, { ...base, STUB_LOG: probeLog });

                expect(declined.status).toBe(70);
                expect(declined.stdout).toBe("");
                expect(existsSync(probeLog)).toBe(false);
                expect(existsSync(join(probe, ".vis"))).toBe(false);

                const native = harness.runNative([], nativeRoot, { ...base, ...NODE_FALLBACK, STUB_LOG: nativeLog });

                expect(node.status).toBe(1);
                expect(native.status).toBe(1);
            } finally {
                for (const directory of [nodeRoot, nativeRoot, probe]) {
                    chmodSync(join(directory, ".husky/pre-commit"), 0o644);
                }
            }
        });

        it.skipIf(isRoot)("a husky directory this process cannot remove", () => {
            expect.hasAssertions();

            delegation(workspaceFiles({ ...HUSKY_DIRECTORY, ".husky/sub/keep": "x" }), [], {
                arrange: (root) => { chmodSync(join(root, ".husky/sub"), 0o555); },
                restore: (root) => { chmodSync(join(root, ".husky/sub"), 0o755); },
            });
        });

        it("a hooks directory under a file", () => {
            expect.hasAssertions();

            delegation(workspaceFiles({ ...HUSKY_DIRECTORY, ".vis": "file" }));
        });

        it("a hook of the hooks directory that is a directory", () => {
            expect.hasAssertions();

            delegation(workspaceFiles({ ...HUSKY_DIRECTORY, ".vis/hooks/pre-commit/keep": "x" }));
        });

        it.each([[".husky"], [".husky/inner"], [".git/hooks"]])("a hooks directory (%s) that overlaps the husky directory or the repository", (directory) => {
            expect.hasAssertions();

            delegation(workspaceFiles(HUSKY_DIRECTORY), ["--hooks-dir", directory]);
        });

        it.each([[".config"], [".config/husky"]])("a hooks directory (%s) that holds the husky directory", (directory) => {
            expect.hasAssertions();

            delegation(workspaceFiles({ ".config/husky/pre-commit": "x\n" }), ["--hooks-dir", directory]);
        });

        it("a dispatcher directory that is a link: Node refuses it, and writing through it would put the dispatcher elsewhere", () => {
            expect.hasAssertions();

            const result = delegation(workspaceFiles({ ...HUSKY_DIRECTORY, ".vis/hooks/_": { link: "../../elsewhere" }, "elsewhere/keep": "x\n" }));

            expect(result.node.status).toBe(1);
            expect(result.node.stderr).toContain("expected 'dir', got 'symlink'");
        });

        it("a dispatcher directory that is a file", () => {
            expect.hasAssertions();

            delegation(workspaceFiles({ ...HUSKY_DIRECTORY, ".vis/hooks/_": "file" }));
        });

        it("a pre-1.0 .vis-hooks directory is moved by Node", () => {
            expect.hasAssertions();

            delegation(workspaceFiles({ ...HUSKY_DIRECTORY, ".vis-hooks/pre-commit": "#!/bin/sh\n" }));
        });

        it.each([[".githooks"], [".config/husky/_"], ["sub/.vis/hooks/_"], [".vis/hooks"], [".git/hooks"]])("a core.hooksPath of %s is arbitrated by Node", (value) => {
            expect.hasAssertions();

            delegation(workspaceFiles(HUSKY_DIRECTORY), [], { config: { "core.hooksPath": value } });
        });

        it("a core.hooksPath that an included file sets", () => {
            expect.hasAssertions();

            delegation(workspaceFiles(HUSKY_DIRECTORY), [], {
                arrange: (root) => {
                    writeFileSync(join(root, ".git/included"), "[core]\n\thooksPath = .husky/_\n");
                    git(root, "config", "--local", "include.path", "included");
                },
            });
        });

        it("a repository with a linked worktree needs a dispatcher in each checkout", () => {
            expect.hasAssertions();

            delegation(workspaceFiles(HUSKY_DIRECTORY), [], {
                arrange: (root) => {
                    commitAll(root);
                    git(root, "worktree", "add", "-q", `${root}-wt`);
                },
            });
        });

        it("a working directory below the top level of the repository", () => {
            expect.hasAssertions();

            const files: Files = Object.fromEntries(Object.entries(workspaceFiles(HUSKY_DIRECTORY)).map(([name, content]) => [`ws/${name}`, content]));
            const [nodeRoot, nativeRoot] = harness.pair(files);
            const env = { ...ISOLATED_GIT, PATH: `${bindir}${delimiter}${process.env["PATH"]}` };

            for (const root of [nodeRoot, nativeRoot]) {
                git(root, "init", "-q");
            }

            const nodeLog = newLog();
            const nativeLog = newLog();
            const node = harness.runNode([], join(nodeRoot, "ws"), { ...env, STUB_LOG: nodeLog });
            const probe = harness.materialize("native", files);

            git(probe, "init", "-q");

            const declined = harness.runNative([], join(probe, "ws"), { ...env, STUB_LOG: newLog() });

            expect(declined.status).toBe(70);
            expect(existsSync(join(probe, "ws/.vis"))).toBe(false);

            const native = harness.runNative([], join(nativeRoot, "ws"), { ...env, ...NODE_FALLBACK, STUB_LOG: nativeLog });

            expect(outcomeOf(native, nativeRoot, nativeLog)).toStrictEqual(outcomeOf(node, nodeRoot, nodeLog));
            expect(hooksPath(nativeRoot)).toBe("ws/.vis/hooks/_");
        });

        it("a dispatcher that cannot be written is finished by Node, which ends in the same tree", () => {
            expect.hasAssertions();

            // `h` is a directory, so the dispatcher is written up to `.gitignore` and then fails.
            const result = delegation(workspaceFiles({ ...HUSKY_DIRECTORY, ".vis/hooks/_/h/keep": "x\n" }), [], {}, {}, "partial");

            expect(result.node.status).toBe(1);
            expect(result.node.stderr).toContain("failed to write");
            expect(result.node.hooksPath, "core.hooksPath is only set once the dispatcher is written").toBeUndefined();
        });

        it.each([["a..b"], ["x/y..z"], ["..a"]])("a hooks directory with `..` in it (%s)", (directory) => {
            expect.hasAssertions();

            delegation(workspaceFiles(HUSKY_DIRECTORY), ["--hooks-dir", directory]);
            delegation(workspaceFiles(HUSKY_DIRECTORY), ["--hooks-dir", directory, "--dry-run"]);
        });

        it.each([
            [["--bogus"]],
            [["--force"]],
            [["extra"]],
            [["--hooks-dir"]],
            [["--hooks-dir", "/abs"]],
            [["--hooks-dir", "a/../b"]],
            [["--hooks-dir", "123"]],
            [["--hooks-dir", "a", "--hooks-dir", "b"]],
            [["--dry-run", "--dry-run"]],
            [["--dry-run=true"]],
            [["--no-dry-run"]],
            [["--quiet"]],
            [["--cwd", "."]],
            [["-v"]],
        ])("`hook migrate %j` is declined", (args) => {
            expect.hasAssertions();

            delegation(workspaceFiles(HUSKY_DIRECTORY), args);
        });

        it("a run outside CI is declined", () => {
            expect.hasAssertions();

            const [, nativeRoot] = harness.pair(workspaceFiles(HUSKY_DIRECTORY));

            prepare(nativeRoot, {});

            const before = state(nativeRoot);
            const declined = harness.runNative([], nativeRoot, { ...ISOLATED_GIT, PATH: `${bindir}${delimiter}${process.env["PATH"]}`, STUB_LOG: newLog(), VIS_CLI_TEST: "1" }, false);

            expect(declined.status).toBe(70);
            expect(state(nativeRoot)).toStrictEqual(before);
        });

        it.each(DELEGATED_COLOUR_ENVIRONMENTS)("%j is declined", (environment) => {
            expect.hasAssertions();

            delegation(workspaceFiles(HUSKY_DIRECTORY), [], {}, environment);
        });

        it.each([{ NODE_ENV: "test" }, { DEBUG: "vis" }, { PAIL_LOG_LEVEL: "debug" }, { CEREBRO_OUTPUT_LEVEL: "4" }])("the output setting %j is declined", (environment) => {
            expect.hasAssertions();

            delegation(workspaceFiles(HUSKY_DIRECTORY), [], {}, environment);
        });

        it("a vis.config that is not a literal is declined", () => {
            expect.hasAssertions();

            delegation({ ...workspaceFiles(HUSKY_DIRECTORY), "vis.config.ts": "export default Object.assign({}, { a: 1 });\n" });
        });

        it("a Deno file is declined", () => {
            expect.hasAssertions();

            delegation({ ...workspaceFiles(HUSKY_DIRECTORY), "deno.json": "{}\n" });
        });
    });

    describe("a failure after the package manager has run", () => {
        it("is reported with the lines printed so far, and nothing is handed to Node", () => {
            expect.hasAssertions();

            const [, nativeRoot] = harness.pair(workspaceFiles(HUSKY_DIRECTORY));
            const log = newLog();

            prepare(nativeRoot, {});

            // The manager leaves a package.json that is not JSON, which Node reads with an exception.
            const native = harness.runNative([], nativeRoot, { ...ISOLATED_GIT, PATH: `${bindir}${delimiter}${process.env["PATH"]}`, STUB_LOG: log, STUB_WRITE_PACKAGE: "{ not json" });

            expect(native.status).toBe(1);
            expect(native.stdout).toBe("Found husky at .husky/\n  Migrated pre-commit\nRemoving husky package via pnpm...\n");
            expect(native.stderr).toContain("vis hook migrate: failed to write the migration");
            expect(readFileSync(log, "utf8").match(/^pnpm:/gm)).toHaveLength(1);
            expect(existsSync(join(nativeRoot, ".husky/pre-commit"))).toBe(true);
        });
    });
});

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis hook migrate under a path that is not ASCII", () => {
    const unicode = new Harness(["hook", "migrate"]);
    let stubs = "";

    beforeAll(() => {
        unicode.setup("vis-hook-migrate-\u00E4-");
        stubs = mkdtempSync(join(tmpdir(), "vis-hook-migrate-\u00E4-stubs-"));
        writeFileSync(join(stubs, "pnpm"), packageManagerStubSource("pnpm"), { mode: 0o755 });
    });

    afterAll(() => {
        unicode.teardown();
        rmSync(stubs, { force: true, recursive: true });
    });

    it("hands over in a repository, because git prints the top level as UTF-8 text", () => {
        expect.hasAssertions();

        const [nodeRoot, nativeRoot] = unicode.pair(workspaceFiles(HUSKY_DIRECTORY));
        const env = { ...ISOLATED_GIT, PATH: `${stubs}${delimiter}${process.env["PATH"]}`, STUB_LOG: join(stubs, "log") };

        for (const root of [nodeRoot, nativeRoot]) {
            prepare(root, {});
        }

        const node = unicode.runNode([], nodeRoot, env);
        const declined = unicode.runNative([], nativeRoot, env);

        expect(node.status).toBe(0);
        expect(declined.status).toBe(70);
        expect(existsSync(join(nativeRoot, ".vis"))).toBe(false);
    });

    it("answers outside a repository, where nothing prints the path", () => {
        expect.hasAssertions();

        const [nodeRoot, nativeRoot] = unicode.pair(workspaceFiles(HUSKY_DIRECTORY));
        const env = { ...ISOLATED_GIT, PATH: `${stubs}${delimiter}${process.env["PATH"]}`, STUB_LOG: join(stubs, "log2") };
        const node = unicode.runNode([], nodeRoot, env);
        const native = unicode.runNative([], nativeRoot, env);

        expect(native.status, native.stderr).toBe(0);
        expect(hookOutcome(native, nativeRoot)).toStrictEqual(hookOutcome(node, nodeRoot));
    });
});

describe("the script rewrites the binary reproduces", () => {
    const fixture = JSON.parse(readFileSync(join(__dirname, "../../native/cli/tests/fixtures/hook-migrate-scripts.json"), "utf8")) as {
        rewrites: { customDirectory: string; default: string; input: string }[];
        transforms: { dropCommon: string; input: string; keepCommon: string }[];
    };

    it("rewriteHuskyScript still returns what native/cli/tests/fixtures/hook-migrate-scripts.json records", () => {
        expect.hasAssertions();

        for (const { customDirectory, default: standard, input } of fixture.rewrites) {
            expect(rewriteHuskyScript(input)).toBe(standard);
            expect(rewriteHuskyScript(input, "vis hook install --hooks-dir .githooks")).toBe(customDirectory);
        }
    });

    it("transformHookScript still returns what the fixture records", () => {
        expect.hasAssertions();

        for (const { dropCommon, input, keepCommon } of fixture.transforms) {
            expect(transformHookScript(input, false)).toBe(dropCommon);
            expect(transformHookScript(input, true)).toBe(keepCommon);
        }
    });
});
