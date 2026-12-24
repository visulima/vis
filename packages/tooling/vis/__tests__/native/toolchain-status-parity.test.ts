import { existsSync } from "node:fs";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Fixture, Side } from "./destructive-parity-harness";
import { DestructiveSuite } from "./destructive-parity-harness";
import { config, onPath, pkg, PLAIN_COLOUR_ENVIRONMENTS, StubDirectories, tool, workspace } from "./toolchain-fixtures";
import { binary, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis toolchain status` exists twice: the Node handler (`src/commands/toolchain/handler.ts`, with `src/runtime/toolchain.ts`) and the
 * native path (`native/cli/src/toolchain_status.rs`). It reads the environment and the files of the workspace root and writes nothing: the
 * pins of `engines`, `packageManager`, `.nvmrc` and `.node-version`, the managers on `PATH` (each asked for `--version`), and the version
 * each pinned tool reports. Every case runs both sides on identical throwaway workspaces, with a `PATH` that holds only the stubs of the
 * case, and compares stdout (the clock of pail's header is the one thing that differs between two runs, and is masked by the harness),
 * stderr, the exit status and the whole state left on disk. A shape the binary hands to Node must decline before it prints anything,
 * and the delegated run must match Node.
 */

const suite = new DestructiveSuite(["toolchain", "status"]);
const stubs = new StubDirectories();

const decline = (fixture: Fixture, args: string[], extra: Record<string, string> = {}, options: { ci?: boolean; prepare?: (side: Side) => void } = {}): void => {
    suite.expectDelegation(fixture, args, extra, options);
};

const status = (files: Record<string, string>, extra: Record<string, string>, args: string[] = [], options: { cwd?: string } = {}) => suite.expectParity(workspace(files), args, extra, options);

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis toolchain status: native vs Node", () => {
    beforeAll(() => {
        suite.setup("vis-toolchain-status-parity-");
        stubs.setup();
    });

    afterAll(() => {
        suite.teardown();
        stubs.teardown();
    });

    describe("answered natively", () => {
        it("reports a workspace with nothing in it", () => {
            expect.hasAssertions();

            const result = status({}, onPath(stubs.directory()));

            expect(result.stdout).toContain("No version manager detected");
            expect(result.stdout).toContain("No tool pins found");
            expect(status({}, { PATH: "" }).status).toBe(0);
        });

        it("lists the managers with their version and config files", () => {
            expect.hasAssertions();

            const managers = onPath(stubs.directory({ asdf: tool("0.14.1"), fnm: tool("1.38.1"), mise: tool("2024.5.1"), proto: tool("0.40.0") }));

            expect(status({ ".node-version": "22\n", ".nvmrc": "22\n" }, { ...managers, ...onPath(stubs.directory({ node: tool("v22.1.0") })) })).toBeDefined();
            expect(status({}, managers).stdout).toContain("proto v0.40.0");
        });

        it("names a manager that only a config file refers to, and nvm for NVM_DIR", () => {
            expect.hasAssertions();

            const empty = onPath(stubs.directory({ node: tool("v22.1.0") }));

            expect(status({ ".nvmrc": "22\n" }, { ...empty, NVM_DIR: "/nonexistent" }).stdout).toContain("nvm");
            expect(status({ ".nvmrc": "22\n" }, empty).stdout).toContain("referenced by .nvmrc but not installed");
            expect(status({ "package.json": pkg({ packageManager: "pnpm@10.0.0" }) }, empty).stdout).toContain("corepack");
        });

        it("leaves a version out when the manager fails or prints nothing", () => {
            expect.hasAssertions();

            const failing = stubs.directory({ mise: "#!/bin/sh\nexit 1\n", proto: "#!/bin/sh\n:\n", volta: { mode: 0o644, text: "#!/bin/sh\necho 1.0.0\n" } });

            expect(status({}, onPath(failing)).stdout).not.toContain("v1.0.0");
        });

        it("takes the version of a manager from the first number it prints", () => {
            expect.hasAssertions();

            expect(status({}, onPath(stubs.directory({ mise: "#!/bin/sh\necho 'mise 2024.5.1 macos-arm64 (2024-05-01)'\n", proto: tool("v0.40") }))).stdout).toContain("mise v2024.5.1");
        });

        it("marks a pin that is met, drifted or missing", () => {
            expect.hasAssertions();

            const files = { "package.json": pkg({ engines: { node: ">=18", npm: "^10", pnpm: "9.1.0", yarn: "4" }, packageManager: "pnpm@10.0.0" }) };
            const found = onPath(stubs.directory({ node: tool("v22.1.0"), npm: tool("10.5.0"), pnpm: tool("9.9.9") }));
            const result = status(files, found);

            expect(result.stdout).toContain("not installed");
            expect(result.stdout).toContain("actual 9.9.9");
        });

        it("sends each pin to the manager of its source", () => {
            expect.hasAssertions();

            const tools = { node: tool("v18.0.0"), pnpm: tool("9.0.0") };
            const files = { ".nvmrc": "22\n", "package.json": pkg({ engines: { pnpm: "10" }, packageManager: "yarn@4.0.0" }) };

            for (const managers of [{}, { fnm: tool() }, { volta: tool() }, { mise: tool(), proto: tool() }, { asdf: tool(), corepack: tool() }, { corepack: tool(), nvm: tool() }]) {
                status(files, onPath(stubs.directory({ ...tools, ...managers })));
            }
        });

        it("reads the pins of every tool it knows", () => {
            expect.hasAssertions();

            const engines = { aube: "1", bun: "1.1", go: "1.22", nodejs: ">=20", npm: "10", pnpm: "10", python: "3.12", ruby: "3.3", rust: "1.80", yarn: "4" };
            const all = stubs.directory({
                aube: tool("1.0.0"),
                bun: tool("1.1.20"),
                go: "#!/bin/sh\necho 'go version go1.22.3 darwin/arm64'\n",
                node: tool("v22.1.0"),
                npm: tool("10.8.0"),
                pnpm: tool("10.1.0"),
                python3: tool("Python 3.12.3"),
                ruby: tool("ruby 3.3.1p55 (2024-04-23 revision c56cd86388) [arm64-darwin23]"),
                rustc: tool("rustc 1.80.0 (051478957 2024-07-21)"),
                yarn: tool("4.3.1"),
            });

            expect(status({ "package.json": pkg({ engines }) }, onPath(all)).stdout).toContain("python 3.12");
            expect(status({ "package.json": pkg({ engines }) }, onPath(stubs.directory({ node: tool("v22.1.0") }), stubs.directory({ python: tool("Python 3.11.9") }))).stdout).toContain("actual 3.11.9");
            expect(status({ "package.json": pkg({ engines: { Node: "22", RUSTC: "1" } }) }, onPath(all)).stdout).toContain("rust 1");
        });

        it("keeps the place of the first pin of a tool and the value of the last", () => {
            expect.hasAssertions();

            const files = { ".node-version": "v20.1.0\n", "package.json": pkg({ engines: { node: "v20.1.0", nodejs: "^22", npm: "9" }, packageManager: "npm@10.0.0+sha1.0123456789012345678901234567890123456789" }) };

            status(files, onPath(stubs.directory({ node: tool("v20.1.0"), npm: tool("9.0.0") })));
        });

        it("reads .nvmrc before .node-version, and skips an empty one", () => {
            expect.hasAssertions();

            const found = onPath(stubs.directory({ node: tool("v20.1.0") }));

            status({ ".node-version": "v20\n", ".nvmrc": "v20\n" }, found);
            status({ ".node-version": "20\n", ".nvmrc": "  \n" }, found);
            status({ ".nvmrc": "lts/iron\n" }, found);
        });

        it("compares with the small range matcher of the toolchain module", () => {
            expect.hasAssertions();

            for (const range of [">=20", ">=20 <23", "^20 || ^22", "~22.1", "22", "22.1.0", "latest", "*", "lts/*", "20.x", "=22", ">99999"]) {
                status({ "package.json": pkg({ engines: { node: range } }) }, onPath(stubs.directory({ node: tool("v22.1.0") })));
            }
        });

        it("reads a root whose package.json is missing, and runs from a project directory", () => {
            expect.hasAssertions();

            status({ ".nvmrc": "22\n" }, onPath(stubs.directory({ node: tool("v22.1.0") })), [], { cwd: "packages/app" });
        });

        it("prints the preferred manager of the config as the one a pin goes to", () => {
            expect.hasAssertions();

            const found = onPath(stubs.directory({ mise: tool(), node: tool("v18.0.0"), volta: tool() }));

            for (const toolchain of ['{ preferredManager: "volta" }', '{ preferredManager: "asdf" }', '{ preferredManager: "none" }', '{ preferredManager: "fnm", autoInstall: false, tools: {} }']) {
                status({ ".nvmrc": "22\n", ...config(toolchain) }, found);
            }
        });

        it("does not mind a mismatch or the order of the flags", () => {
            expect.hasAssertions();

            const found = onPath(stubs.directory({ node: tool("v18.0.0") }));
            const files = { ".nvmrc": "22\n" };

            expect(status(files, found, ["--exit-code"]).status).toBe(1);
            expect(status(files, found, ["--json"]).status).toBe(0);
            expect(status(files, found, ["--json", "--exit-code"]).status).toBe(0);
            expect(status(files, found, ["--exit-code", "--json"]).status).toBe(0);
            expect(status({ ".nvmrc": "18\n" }, found, ["--exit-code"]).status).toBe(0);
        });

        it.each(COLOUR_ENVIRONMENTS.filter((environment) => PLAIN_COLOUR_ENVIRONMENTS.has(JSON.stringify(environment))))("prints the same in the plain environment %j", (environment) => {
            expect.hasAssertions();

            status({ ".nvmrc": "22\n" }, { ...onPath(stubs.directory({ mise: tool(), node: tool("v18.0.0") })), ...environment });
        });

        it("wraps a line the way pail does, whatever symbol it starts with", () => {
            expect.hasAssertions();

            const found = onPath(stubs.directory({ node: tool("v22.1.0") }));

            // The line is a few columns short of the width, at it, and past it; the symbol that leads it is one or two columns wide for pail.
            for (let words = 8; words <= 22; words += 1) {
                const version = `>=99${" x".repeat(words)}`;

                status({ "package.json": pkg({ engines: { go: version, node: version, ruby: "x" } }) }, found);
                status({ "package.json": pkg({ engines: { node: `>=1${" x".repeat(words)}` } }) }, found);
            }
        });

        it("lays the report out for every width pail takes from COLUMNS and LINES", () => {
            expect.hasAssertions();

            const found = onPath(stubs.directory({ node: tool("v22.1.0"), pnpm: tool("9.9.9") }));
            const files = { ".nvmrc": "22\n", "package.json": pkg({ engines: { go: "1.22" }, packageManager: "pnpm@10.0.0" }) };

            // The headers, the manager and tool lines and the notes are each wider than the narrowest of these widths or narrower than the widest.
            for (const columns of ["40", "41", "50", "60", "64", "67", "68", "80", "100", "200"]) {
                status(files, { ...found, COLUMNS: columns, LINES: "24" });
                status({}, { ...found, COLUMNS: columns, LINES: "24" });
            }
        });

        it("prints the report as JSON", () => {
            expect.hasAssertions();

            const found = onPath(stubs.directory({ mise: tool("2024.5.1"), node: tool("v18.0.0"), pnpm: tool("9.0.0") }));
            const result = status({ ".nvmrc": "22\n", "package.json": pkg({ packageManager: "pnpm@10.0.0" }) }, found, ["--json"]);
            const report = JSON.parse(result.stdout) as { declarationWarnings: unknown[]; detected: unknown[]; tools: unknown[] };

            expect(report.declarationWarnings).toStrictEqual([]);
            expect(report.detected.length).toBeGreaterThan(0);
            expect(report.tools).toHaveLength(2);
            expect(status({}, onPath(stubs.directory()), ["--json"]).stdout).toContain('"detected": []');
        });

        it("prints the path of a manager as Node builds it from the PATH entry", () => {
            expect.hasAssertions();

            const first = stubs.directory({ mise: tool() });

            for (const path of [`${first}/`, `  ${first}  `, `'${first}'`, `:${first}:`]) {
                expect(status({}, { PATH: path }, ["--json"]).stdout).toContain("mise");
            }
        });

        it("accepts a declaration that is the same text in two places", () => {
            expect.hasAssertions();

            status({ ".nvmrc": "22\n", "package.json": pkg({ engines: { node: "22" } }) }, onPath(stubs.directory({ node: tool("v22.1.0") })));
            status({ ".node-version": "22\n", ".nvmrc": "22\n" }, onPath(stubs.directory({ node: tool("v22.1.0") })));
        });

        it("asks a binary that is a link, and one that fails, as Node does", () => {
            expect.hasAssertions();

            const real = stubs.directory({ real: tool("v22.1.0") });

            status({ ".nvmrc": "22\n" }, onPath(stubs.directory({ node: { link: `${real}/real` } })));
            status({ "package.json": pkg({ engines: { pnpm: "9" } }) }, onPath(stubs.directory({ node: tool("v22.1.0"), pnpm: "#!/bin/sh\nexit 3\n" })));
        });
    });

    describe("handed to Node", () => {
        const empty = (): Record<string, string> => onPath(stubs.directory({ node: tool("v22.1.0") }));

        it("outside CI", () => {
            expect.hasAssertions();

            decline(workspace(), [], empty(), { ci: false });
        });

        it.each([{ DEBUG: "1" }, { CEREBRO_OUTPUT_LEVEL: "16" }, { NODE_ENV: "test" }, { PAIL_LOG_LEVEL: "error" }, { FORCE_COLOR: "1", NO_COLOR: "1" }])("with %j", (environment) => {
            expect.hasAssertions();

            decline(workspace(), [], { ...empty(), ...environment });
        });

        it.each(COLOUR_ENVIRONMENTS.filter((environment) => !PLAIN_COLOUR_ENVIRONMENTS.has(JSON.stringify(environment))))("with the colour environment %j in text, which carries colour codes", (environment) => {
            expect.hasAssertions();

            decline(workspace(), [], { ...empty(), ...environment });
        });

        it("with a flag or an argument it does not read", () => {
            expect.hasAssertions();

            for (const args of [["--json", "--json"], ["--exit-code", "--exit-code"], ["--json=true"], ["--no-json"], ["extra"], ["--bogus"], ["--"], ["-v"], ["--cwd", "."]]) {
                decline(workspace(), args, empty());
            }
        });

        it("with a node that reports no version, which Node answers with its own", () => {
            expect.hasAssertions();

            decline(workspace({ ".nvmrc": "22\n" }), [], onPath(stubs.directory()));
            decline(workspace({ ".nvmrc": "22\n" }), [], onPath(stubs.directory({ node: "#!/bin/sh\nexit 1\n" })));
            decline(workspace({ ".nvmrc": "22\n" }), ["--json"], onPath(stubs.directory({ node: "#!/bin/sh\n:\n" })));
            // Only the first `node` on PATH is asked; a later one that would answer is not.
            decline(workspace({ ".nvmrc": "22\n" }), [], onPath(stubs.directory({ node: "#!/bin/sh\nexit 3\n" }), stubs.directory({ node: tool("v22.1.0") })));
        });

        it("with a source of pins it does not read", () => {
            expect.hasAssertions();

            for (const files of [
                { "package.json": pkg({ volta: { node: "22.0.0" } }) },
                { ".tool-versions": "nodejs 22.0.0\n" },
                { ".mise.toml": '[tools]\nnode = "22"\n' },
                { "mise.toml": "[tools]\n" },
                { ".config/mise.toml": "[tools]\n" },
                { ".prototools": 'node = "22"\n' },
                config('{ tools: { node: "22" } }'),
            ]) {
                decline(workspace(files), [], empty());
                decline(workspace(files), ["--json"], empty());
            }
        });

        it("with declarations that may warn", () => {
            expect.hasAssertions();

            for (const files of [
                { ".nvmrc": "20\n", "package.json": pkg({ engines: { node: ">=22" } }) },
                { ".node-version": "22\n", ".nvmrc": "20\n" },
                // The same text twice is no agreement when no version satisfies it: semver's `intersects` is false for a range and itself.
                { ".nvmrc": ">=22 <20\n", "package.json": pkg({ engines: { node: ">=22 <20" } }) },
                { ".node-version": ">*\n", ".nvmrc": ">*\n" },
                { ".node-version": "22 - 20\n", ".nvmrc": "22 - 20\n" },
                { "package.json": pkg({ devEngines: { packageManager: { name: "pnpm", version: "10" } } }) },
                { "package.json": pkg({ devEngines: { runtime: { name: "node", version: "22" } } }) },
                { "package.json": pkg({ packageManager: "pnpm@10.0.0+sha512.abc" }) },
                { "package.json": pkg({ packageManager: "pnpm@10.0.0+md5.abcd" }) },
            ]) {
                decline(workspace(files), [], empty());
                decline(workspace(files), ["--json"], empty());
            }
        });

        it("with a package.json or a pin file the binary does not read as Node does", () => {
            expect.hasAssertions();

            decline(workspace({ "package.json": `\uFEFF${pkg()}` }), [], empty());
            decline(workspace({ "package.json": '{"name":"root","x":1.5}\n' }), [], empty());
            decline(workspace({ "package.json": '{"name":"root","engines":{"node":"22","node":"20"}}\n' }), [], empty());
            decline(workspace({ "package.json": pkg({ engines: "node" }) }), [], empty());
            decline(workspace({ "package.json": pkg({ packageManager: 3 }) }), [], empty());
            decline(workspace({ "package.json": pkg({ packageManager: "pnpm@10\n" }) }), [], empty());
            decline(workspace({ ".nvmrc": "22\u00E9\n" }), [], empty());
        });

        it("with a tool or manager whose answer the binary does not reproduce", () => {
            expect.hasAssertions();

            // The stubs use shell builtins only: `PATH` holds nothing else.
            const noisy = "#!/bin/sh\ni=0\nwhile [ $i -lt 600 ]; do printf 'aaaaaaaaaa'; i=$((i+1)); done\n";
            const files = { "package.json": pkg({ engines: { pnpm: "9" } }) };

            decline(workspace(files), [], onPath(stubs.directory({ node: tool("v22.1.0"), pnpm: noisy })));
            decline(workspace(files), [], onPath(stubs.directory({ node: tool("v22.1.0"), pnpm: tool("pnpm is great") })));
            decline(workspace(files), [], onPath(stubs.directory({ node: tool("v22.1.0"), pnpm: "#!/bin/sh\nprintf '\\377\\376 1.2.3'\n" })));
            decline(workspace({}), [], onPath(stubs.directory({ mise: noisy })));
            decline(workspace({}), [], onPath(stubs.directory({ mise: tool("mise is great") })));
            decline(workspace(files), [], onPath(stubs.directory({ node: tool("v22.1.0"), pnpm: "case \"$1\" in --version) echo 9.0.0 ;; esac\n" })));
        });

        it("with a manager that does not answer in time", () => {
            expect.hasAssertions();

            decline(workspace({}), [], onPath(stubs.directory({ mise: "#!/bin/sh\nwhile :; do :; done\n" })));
        });

        it("with a vis.config that is not a literal, or that holds a key the binary does not read", () => {
            expect.hasAssertions();

            for (const text of ["export default { ...process.env.X };\n", "export default { plugins: [] };\n", "export default { toolchain: { other: true } };\n", 'export default { toolchain: { preferredManager: "self-activate" } };\n']) {
                decline(workspace({ "vis.config.ts": text }), [], empty());
            }
        });
    });
});
