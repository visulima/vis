import { existsSync } from "node:fs";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Fixture, Side } from "./destructive-parity-harness";
import { DestructiveSuite } from "./destructive-parity-harness";
import { config, expectMergedParity, onPath, pkg, PLAIN_COLOUR_ENVIRONMENTS, recording, StubDirectories, tool, workspace } from "./toolchain-fixtures";
import { binary, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis toolchain install` exists twice: the Node handler (`src/commands/toolchain/handler.ts`, with `src/runtime/toolchain.ts`) and the native
 * path (`native/cli/src/toolchain_install.rs`). It reads the pins of the workspace (`status`), and for each tool that is missing or at another
 * version starts the manager that serves it (`proto install`, `volta install`, ...) in the workspace root. The stub managers record their
 * arguments in `.calls` of the directory they run in and the names of the variables they were started with in `.env`, so what each side started,
 * in which order, where, and with which environment is part of the tree both sides are compared on, with stdout, stderr and the exit status. A
 * shape the binary hands to Node must decline before it prints or starts anything, and the delegated run must match Node.
 *
 * No manager is a real one: nothing is downloaded, so there is no network, checksum or partial install to reproduce on either side. What a real
 * manager does on a failure (an offline run, a checksum mismatch, a lock held by another run, a read-only home) is its exit status and its own
 * output, which a stub reproduces with a status and a line on each stream.
 */

const suite = new DestructiveSuite(["toolchain", "install"]);
const stubs = new StubDirectories();

/**
 * What a manager does besides recording its call: name the variables it got (a value may hold the path of the run, so only the two the
 * Node CLI adds at startup show theirs, the root relative to the working directory). The launcher's own variables are left out: they say
 * which of the two sides started the manager.
 */
const NAMES = `export -p | while IFS="=" read -r name rest; do case "$name" in export\\ VIS_DECLINE_LOG|export\\ VIS_LAUNCHER|export\\ VIS_VERSION|export\\ VIS_NODE|export\\ VIS_FALLBACK_ENTRY|export\\ __CF_USER_TEXT_ENCODING) ;; *) echo "$name" ;; esac; done > .env
echo "level=$CEREBRO_OUTPUT_LEVEL root=\${VIS_MONOREPO_ROOT#"$PWD"}" >> .env
`;

const manager = (status = 0, extra = ""): string => recording(status, `${NAMES}${extra}`);

const decline = (fixture: Fixture, args: string[], extra: Record<string, string> = {}, options: { ci?: boolean; prepare?: (side: Side) => void } = {}): void => {
    suite.expectDelegation(fixture, args, extra, options);
};

const install = (files: Record<string, string>, extra: Record<string, string>, args: string[] = [], options: { cwd?: string } = {}) => suite.expectParity(workspace(files), args, extra, options);

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis toolchain install: native vs Node", () => {
    beforeAll(() => {
        suite.setup("vis-toolchain-install-parity-");
        stubs.setup();
    });

    afterAll(() => {
        suite.teardown();
        stubs.teardown();
    });

    describe("answered natively", () => {
        it("has nothing to do when every pin is met, or there is none", () => {
            expect.hasAssertions();

            const met = install({ ".nvmrc": "22\n" }, onPath(stubs.directory({ node: tool("v22.1.0") })));

            expect(met.stdout).toContain("Everything already matches");
            expect(install({}, onPath(stubs.directory())).stdout).toContain("Everything already matches");
            expect(install({ ".nvmrc": "22\n" }, onPath(stubs.directory({ node: tool("v22.1.0") })), ["--dry-run"]).status).toBe(0);
        });

        it.each([
            ["proto", { ".nvmrc": "22\n" }],
            ["mise", { ".nvmrc": "22\n" }],
            ["fnm", { ".nvmrc": "22\n" }],
            ["volta", { ".nvmrc": "22\n" }],
            ["asdf", { ".nvmrc": "22\n" }],
            ["proto", { "package.json": pkg({ engines: { rust: "1.80", yarn: "4" } }) }],
            ["corepack", { "package.json": pkg({ engines: { pnpm: "10" } }) }],
            ["volta", { "package.json": pkg({ engines: { npm: "10", pnpm: "10" } }) }],
        ])("starts %s once per pin that is not met", (name, files) => {
            expect.hasAssertions();

            const result = install(files, onPath(stubs.directory({ [name]: manager(), node: tool("v18.0.0") })));

            expect(result.stdout).toContain("Toolchain installed.");
        });

        it("prints the commands and starts nothing with --dry-run", () => {
            expect.hasAssertions();

            for (const name of ["proto", "mise", "fnm", "volta", "asdf"]) {
                const result = install({ ".nvmrc": "22\n" }, onPath(stubs.directory({ [name]: manager(), node: tool("v18.0.0") })), ["--dry-run"]);

                expect(result.stdout).toContain(`$ ${name} `);
            }
        });

        it("sends each pin to its own manager, in the order of the first pin of each", () => {
            expect.hasAssertions();

            const found = onPath(stubs.directory({ corepack: manager(), fnm: manager(), mise: manager(), node: tool("v18.0.0"), volta: manager() }));
            const files = { ".nvmrc": "22\n", "package.json": pkg({ engines: { npm: "10", pnpm: "10", rust: "1" } }) };

            install(files, found);
            install(files, found, ["--dry-run"]);
        });

        it("tells a pin the manager has no command for from one it has", () => {
            expect.hasAssertions();

            // fnm cannot install anything but node: a config that prefers it for pnpm is no preference.
            install({ ".nvmrc": "22\n", "package.json": pkg({ engines: { pnpm: "10" } }), ...config('{ preferredManager: "fnm" }') }, onPath(stubs.directory({ fnm: manager(), node: tool("v18.0.0"), volta: manager() })));
        });

        it("ends a manager's group at its first failure, and goes on with the next manager", () => {
            expect.hasAssertions();

            const files = { ".nvmrc": "22\n", "package.json": pkg({ engines: { npm: "10", pnpm: "10" } }) };

            // volta serves npm and pnpm, fnm serves node: the first group fails at its first tool, the second runs.
            expect(install(files, onPath(stubs.directory({ fnm: manager(), node: tool("v18.0.0"), volta: manager(3) }))).status).toBe(3);

            // The status of the last group that fails is the one of the run.
            expect(install(files, onPath(stubs.directory({ fnm: manager(4), node: tool("v18.0.0"), volta: manager(3) }))).status).toBe(4);
            expect(install(files, onPath(stubs.directory({ fnm: manager(4), node: tool("v18.0.0"), volta: manager() }))).status).toBe(4);
            expect(install(files, onPath(stubs.directory({ fnm: manager(0, "kill -9 $$\n"), node: tool("v18.0.0"), volta: manager() }))).status).toBe(1);
        });

        it("lets the manager print on both streams, in order with the lines of the command", () => {
            expect.hasAssertions();

            const noisy = manager(0, 'echo "out line"\necho "err line" >&2\n');
            const result = install({ ".nvmrc": "22\n" }, onPath(stubs.directory({ fnm: noisy, node: tool("v18.0.0") })));

            expect(result.stdout).toContain("out line");
            expect(result.stderr).toBe("err line\n");
        });

        it("reports a manager that cannot be started, and one that is not on PATH", () => {
            expect.hasAssertions();

            expect(install({ ".nvmrc": "22\n" }, onPath(stubs.directory({ fnm: { mode: 0o644, text: "#!/bin/sh\nexit 0\n" }, node: tool("v18.0.0") }))).status).toBe(1);

            const missing = install({ ".nvmrc": "22\n", ...config('{ preferredManager: "volta" }') }, onPath(stubs.directory({ node: tool("v18.0.0"), proto: manager() })));

            expect(missing.status).toBe(1);
            expect(missing.stderr).toContain("volta is referenced but not on PATH");
        });

        it("reports a workspace with pins and no manager at all", () => {
            expect.hasAssertions();

            const result = install({ "package.json": pkg({ engines: { go: "1.22" } }) }, onPath(stubs.directory({ node: tool("v18.0.0") })));

            expect(result.status).toBe(1);
            expect(result.stderr).toContain("No version manager detected");
        });

        it("asks nothing of nvm, which is a shell function", () => {
            expect.hasAssertions();

            const nvm = { ...onPath(stubs.directory({ node: tool("v18.0.0") })), NVM_DIR: "/nonexistent" };

            expect(install({ ".nvmrc": "22\n" }, nvm).status).toBe(1);
            expect(install({ ".nvmrc": "22\n" }, nvm, ["--dry-run"]).status).toBe(1);
        });

        it("leaves a pin pnpm activates itself, and writes nothing", () => {
            expect.hasAssertions();

            const files = { "package.json": pkg({ packageManager: "pnpm@10.0.0" }) };
            const result = install(files, onPath(stubs.directory({ pnpm: tool("9.9.9") })));

            expect(result.stdout).toContain("will self-activate");
            expect(result.stdout).not.toContain("Toolchain installed.");

            install({ "package.json": pkg({ packageManager: "yarn@4.0.0" }) }, onPath(stubs.directory({ yarn: tool("1.22.0") })), ["--dry-run"]);
            install({ ".nvmrc": "22\n", "package.json": pkg({ packageManager: "pnpm@10.0.0" }) }, onPath(stubs.directory({ fnm: manager(), node: tool("v18.0.0"), pnpm: tool("9.9.9") })));
        });

        it("writes its lines and the manager's in one order when both streams end in one place", () => {
            expect.hasAssertions();

            const nvm = { ...onPath(stubs.directory({ node: tool("v18.0.0") })), NVM_DIR: "/nonexistent" };

            // The error comes before the hint under it, and a manager that is missing before the one that runs.
            expectMergedParity(suite, workspace({ ".nvmrc": "22\n" }), ["install"], nvm);
            expectMergedParity(suite, workspace({ ...config('{ preferredManager: "nvm" }'), "package.json": pkg({ engines: { node: ">=99", pnpm: "10" } }) }), ["install"], onPath(stubs.directory({ node: tool("v18.0.0"), volta: manager() })));

            const noisy = manager(0, 'echo "out line"\necho "err line" >&2\necho "out again"\n');

            expectMergedParity(suite, workspace({ ".nvmrc": "22\n", "package.json": pkg({ engines: { npm: "10" } }) }), ["install"], onPath(stubs.directory({ fnm: noisy, node: tool("v18.0.0"), volta: noisy })));
        });

        it("starts a manager with the signals at their defaults, as Node does", () => {
            expect.hasAssertions();

            // A run started by `nohup` or from a script ignores some signals; Node's children do not inherit that, and a manager that is ended by one has no status.
            const killed = expectMergedParity(suite, workspace({ ".nvmrc": "22\n" }), ["install"], onPath(stubs.directory({ fnm: manager(0, "kill -INT $$\n"), node: tool("v18.0.0") })), "trap '' INT HUP");

            expect(killed.status).toBe(1);
        });

        it("runs from a project directory, with the manager and the files of the workspace root", () => {
            expect.hasAssertions();

            install({ ".nvmrc": "22\n" }, onPath(stubs.directory({ fnm: manager(), node: tool("v18.0.0") })), [], { cwd: "packages/app" });
        });

        it.each(COLOUR_ENVIRONMENTS.filter((environment) => PLAIN_COLOUR_ENVIRONMENTS.has(JSON.stringify(environment))))("prints the same in the plain environment %j", (environment) => {
            expect.hasAssertions();

            install({ ".nvmrc": "22\n" }, { ...onPath(stubs.directory({ fnm: manager(), node: tool("v18.0.0") })), ...environment });
        });
    });

    describe("handed to Node", () => {
        const found = (): Record<string, string> => onPath(stubs.directory({ fnm: manager(), node: tool("v18.0.0") }));
        const files = { ".nvmrc": "22\n" };

        it("outside CI", () => {
            expect.hasAssertions();

            decline(workspace(files), ["--dry-run"], found(), { ci: false });
        });

        it.each([{ DEBUG: "1" }, { CEREBRO_OUTPUT_LEVEL: "16" }, { NODE_ENV: "test" }, { PAIL_LOG_LEVEL: "error" }, { FORCE_COLOR: "1", NO_COLOR: "1" }])("with %j", (environment) => {
            expect.hasAssertions();

            decline(workspace(files), ["--dry-run"], { ...found(), ...environment });
        });

        it.each(COLOUR_ENVIRONMENTS.filter((environment) => !PLAIN_COLOUR_ENVIRONMENTS.has(JSON.stringify(environment))))("with the colour environment %j, which carries colour codes", (environment) => {
            expect.hasAssertions();

            decline(workspace(files), ["--dry-run"], { ...found(), ...environment });
        });

        it("with a flag or an argument it does not read", () => {
            expect.hasAssertions();

            for (const args of [["--dry-run", "--dry-run"], ["--dry-run=true"], ["--no-dry-run"], ["extra"], ["--bogus"], ["--"], ["-v"], ["--json"]]) {
                decline(workspace(files), args, found());
            }
        });

        it("with a source of pins it does not read", () => {
            expect.hasAssertions();

            for (const extra of [
                { "package.json": pkg({ volta: { node: "22.0.0" } }) },
                { ".tool-versions": "nodejs 22.0.0\n" },
                { ".mise.toml": '[tools]\nnode = "22"\n' },
                { ".prototools": 'node = "22"\n' },
                config('{ tools: { node: "22" } }'),
            ]) {
                decline(workspace({ ...files, ...extra }), ["--dry-run"], found());
            }
        });

        it("with a node that reports no version, which Node answers with its own", () => {
            expect.hasAssertions();

            decline(workspace(files), ["--dry-run"], onPath(stubs.directory({ fnm: manager() })));
        });

        it("with a pin that self-activate writes into package.json", () => {
            expect.hasAssertions();

            decline(workspace({ ...config('{ preferredManager: "self-activate" }'), "package.json": pkg({ engines: { pnpm: "10" } }) }), [], onPath(stubs.directory({ node: tool("v22.1.0"), pnpm: tool("9.0.0") })));
        });

        it("with a manager that is a script without an interpreter line", () => {
            expect.hasAssertions();

            decline(workspace(files), [], onPath(stubs.directory({ fnm: 'case "$1" in --version) echo 1.2.3 ;; *) echo "$@" >> .calls ;; esac\n', node: tool("v18.0.0") })));
        });

        it("with a manager or a tool whose answer the binary does not reproduce", () => {
            expect.hasAssertions();

            decline(workspace(files), ["--dry-run"], onPath(stubs.directory({ node: tool("node is great") })));
        });

        it("with a package.json the binary does not read as Node does", () => {
            expect.hasAssertions();

            decline(workspace({ "package.json": `\uFEFF${pkg({ engines: { node: ">=99" } })}` }), ["--dry-run"], found());
            decline(workspace({ "package.json": '{"name":"root","x":1.5,"engines":{"node":">=99"}}\n' }), ["--dry-run"], found());
        });
    });
});
