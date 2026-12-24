import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { SHORT_COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Fixture, Side } from "./destructive-parity-harness";
import { DestructiveSuite } from "./destructive-parity-harness";
import { binary, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis toolchain detect` and `vis toolchain which &lt;tool>` exist twice: the Node handlers (`src/commands/toolchain/handler.ts`,
 * with `src/runtime/toolchain.ts`) and the native path (`native/cli/src/toolchain_cmd.rs`). Both read the environment only: `PATH`,
 * `NVM_DIR`, `package.json` and the config files of the version managers. So every case runs both sides on identical throwaway
 * workspaces, with a `PATH` that holds only the stub tools of the case, and compares stdout, stderr, the exit status AND the whole
 * state left on disk (see `destructive-parity-harness.ts`). A shape the binary hands to Node (a `status`, `install` or `use` it does not answer, a
 * missing or unknown tool, a config it cannot read as data, a manager whose answer it cannot reproduce) must decline before it prints
 * anything, and the delegated run must match Node.
 *
 * `PATH` is never the machine's: a stub directory is made per case, so the tools and managers that are found, and the paths that are
 * printed, do not depend on what is installed.
 */

const suite = new DestructiveSuite(["toolchain"]);

/** A file of a stub directory: a script that runs, a file that does not, a directory, a link. */
type Stub = { dir: true } | { link: string } | { mode: number; text: string } | string;

let stubs = "";
let counter = 0;

/** A fresh directory holding `files`. A string is a script that is made executable. */
const stubDirectory = (files: Record<string, Stub> = {}): string => {
    counter += 1;

    const directory = join(stubs, String(counter));

    mkdirSync(directory);

    for (const [name, stub] of Object.entries(files)) {
        const path = join(directory, name);

        if (typeof stub === "string") {
            writeFileSync(path, stub);
            chmodSync(path, 0o755);
        } else if ("dir" in stub) {
            mkdirSync(path);
        } else if ("link" in stub) {
            symlinkSync(stub.link, path);
        } else {
            writeFileSync(path, stub.text);
            chmodSync(path, stub.mode);
        }
    }

    return directory;
};

/** A tool that answers `--version`. */
const tool = (version = "1.2.3"): string => `#!/bin/sh\necho ${version}\n`;

/** A manager: `--version` and `which &lt;alias>` for the aliases it knows (an answer of `""` prints nothing, which a manager does for an unknown tool). */
const manager = (answers: Record<string, string> = {}, extra = ""): string => {
    const cases = Object.entries(answers)
        .map(([alias, answer]) => `      ${alias}) ${answer === "" ? ":" : String.raw`printf '%s\n' '${answer}'`} ;;`)
        .join("\n");

    return `#!/bin/sh\n${extra}case "$1" in\n  --version) echo 1.2.3 ;;\n  which) case "$2" in\n${cases}\n      *) exit 1 ;;\n  esac ;;\n  *) exit 1 ;;\nesac\n`;
};

/** The environment that puts the directories on `PATH`, in the order given. */
const onPath = (...directories: string[]): Record<string, string> => {
    return { PATH: directories.join(":") };
};

const pkg = (manifest: Record<string, unknown> = {}): string => `${JSON.stringify({ name: "root", private: true, ...manifest }, null, 2)}\n`;

const config = (toolchain: string): Record<string, string> => {
    return { "vis.config.ts": `export default { toolchain: ${toolchain} };\n` };
};

const workspace = (files: Record<string, string> = {}): Fixture => {
    return { workspace: files };
};

const decline = (fixture: Fixture, args: string[], extra: Record<string, string> = {}, options: { ci?: boolean; prepare?: (side: Side) => void } = {}): void => {
    suite.expectDelegation(fixture, args, extra, options);
};

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis toolchain detect and which: native vs Node", () => {
    beforeAll(() => {
        suite.setup("vis-toolchain-parity-");
        stubs = mkdtempSync(join(tmpdir(), "vis-toolchain-stubs-"));
    });

    afterAll(() => {
        suite.teardown();
        rmSync(stubs, { force: true, recursive: true });
    });

    describe("detect: answered natively", () => {
        const detect = (files: Record<string, string>, extra: Record<string, string>, options: { cwd?: string } = {}): string => suite.expectParity(workspace(files), ["detect"], extra, options).stdout;

        it("names none when nothing is found", () => {
            expect.hasAssertions();

            expect(detect({}, onPath(stubDirectory()))).toBe("none\n");
            expect(detect({}, { PATH: "" })).toBe("none\n");
        });

        it("names the first manager that is on PATH", () => {
            expect.hasAssertions();

            expect(detect({}, onPath(stubDirectory({ mise: tool(), volta: tool() })))).toBe("mise\n");
            expect(detect({}, onPath(stubDirectory({ asdf: tool() })))).toBe("asdf\n");
            expect(detect({}, onPath(stubDirectory({ proto: tool() }), stubDirectory({ fnm: tool() })))).toBe("proto\n");
        });

        it("prefers an installed manager that has a config file here", () => {
            expect.hasAssertions();

            expect(detect({ ".tool-versions": "nodejs 22.0.0\n" }, onPath(stubDirectory({ asdf: tool(), mise: tool() })))).toBe("asdf\n");
            expect(detect({ ".mise.toml": "[tools]\n" }, onPath(stubDirectory({ asdf: tool(), mise: tool() })))).toBe("mise\n");
            expect(detect({ ".config/mise.toml": "[tools]\n" }, onPath(stubDirectory({ asdf: tool(), mise: tool() })))).toBe("mise\n");
            expect(detect({ "mise.toml": "[tools]\n" }, onPath(stubDirectory({ asdf: tool(), mise: tool() })))).toBe("mise\n");
        });

        it("names a manager only a config file refers to when none is installed", () => {
            expect.hasAssertions();

            const empty = onPath(stubDirectory());

            expect(detect({ ".prototools": 'node = "22"\n' }, empty)).toBe("proto\n");
            expect(detect({ ".nvmrc": "22\n" }, empty)).toBe("fnm\n");
            expect(detect({ ".node-version": "22\n" }, empty)).toBe("fnm\n");
            expect(detect({ ".tool-versions": "nodejs 22\n" }, empty)).toBe("asdf\n");
        });

        it("counts nvm as installed when NVM_DIR is set", () => {
            expect.hasAssertions();

            const empty = onPath(stubDirectory());

            expect(detect({}, { ...empty, NVM_DIR: "/nonexistent" })).toBe("nvm\n");
            expect(detect({ ".nvmrc": "22\n" }, { ...empty, NVM_DIR: "/nonexistent" })).toBe("nvm\n");
            expect(detect({}, { ...empty, NVM_DIR: "" })).toBe("none\n");
        });

        it("reads the volta and packageManager fields of package.json", () => {
            expect.hasAssertions();

            const empty = onPath(stubDirectory());

            expect(detect({ "package.json": pkg({ volta: { node: "22.0.0" } }) }, empty)).toBe("volta\n");
            expect(detect({ "package.json": pkg({ volta: {} }) }, empty)).toBe("none\n");
            expect(detect({ "package.json": pkg({ volta: [1] }) }, empty)).toBe("volta\n");
            expect(detect({ "package.json": pkg({ volta: "node" }) }, empty)).toBe("none\n");
            expect(detect({ "package.json": pkg({ packageManager: "pnpm@10.0.0" }) }, empty)).toBe("corepack\n");
            expect(detect({ "package.json": pkg({ packageManager: "" }) }, empty)).toBe("none\n");
        });

        it("leaves corepack out when pnpm or yarn can serve the pin", () => {
            expect.hasAssertions();

            const files = { "package.json": pkg({ packageManager: "pnpm@10.0.0" }) };

            expect(detect(files, onPath(stubDirectory({ pnpm: tool() })))).toBe("none\n");
            expect(detect(files, onPath(stubDirectory({ yarn: tool() })))).toBe("none\n");
            expect(detect(files, onPath(stubDirectory({ npm: tool() })))).toBe("corepack\n");
            expect(detect(files, onPath(stubDirectory({ corepack: tool(), pnpm: tool() })))).toBe("corepack\n");
        });

        // `isOnPath` of Node checks that a file exists (`accessSync(path, F_OK)`), and so does the binary: the executable bit is not read.
        it("finds a file on PATH whether or not it can be run", () => {
            expect.hasAssertions();

            expect(detect({}, onPath(stubDirectory({ mise: { mode: 0o644, text: "not a program\n" } })))).toBe("mise\n");
            expect(detect({}, onPath(stubDirectory({ mise: { mode: 0o000, text: "" } })))).toBe("mise\n");
            expect(detect({}, onPath(stubDirectory({ mise: { dir: true } })))).toBe("mise\n");
        });

        it("follows a link and does not find one that dangles", () => {
            expect.hasAssertions();

            const target = stubDirectory({ real: tool() });

            expect(detect({}, onPath(stubDirectory({ mise: { link: join(target, "real") } })))).toBe("mise\n");
            expect(detect({}, onPath(stubDirectory({ mise: { link: join(target, "missing") } })))).toBe("none\n");
        });

        it("reads the PATH entries as Node does", () => {
            expect.hasAssertions();

            const directory = stubDirectory({ mise: tool() });

            expect(detect({}, { PATH: `:${directory}:` })).toBe("mise\n");
            expect(detect({}, { PATH: `::${directory}` })).toBe("mise\n");
            expect(detect({}, { PATH: `"${directory}"` })).toBe("mise\n");
            expect(detect({}, { PATH: `'${directory}'` })).toBe("mise\n");
            expect(detect({}, { PATH: ` ${directory} ` })).toBe("mise\n");
            expect(detect({}, { PATH: `${directory}/` })).toBe("mise\n");
            expect(detect({}, { PATH: `/nonexistent:${directory}` })).toBe("mise\n");
            expect(detect({}, { PATH: "bin" })).toBe("none\n");
            expect(detect({ "bin/mise": tool() }, { PATH: "bin" })).toBe("mise\n");
        });

        it("names the manager the config prefers, installed or not", () => {
            expect.hasAssertions();

            const found = onPath(stubDirectory({ mise: tool() }));

            expect(detect(config('{ preferredManager: "volta" }'), found)).toBe("volta\n");
            expect(detect(config('{ preferredManager: "mise" }'), found)).toBe("mise\n");
            expect(detect(config('{ preferredManager: "corepack" }'), onPath(stubDirectory()))).toBe("corepack\n");
            expect(detect(config('{ preferredManager: "none" }'), found)).toBe("mise\n");
            expect(detect(config('{ autoInstall: false, preferredManager: "asdf", tools: { node: "22" } }'), found)).toBe("asdf\n");
            expect(detect(config("{}"), found)).toBe("mise\n");
        });

        it("answers with a literal vis.config that holds only inert keys", () => {
            expect.hasAssertions();

            const found = onPath(stubDirectory({ mise: tool() }));

            expect(detect({ "vis.config.ts": "export default { sponsor: { enabled: false } };\n" }, found)).toBe("mise\n");
            expect(detect({ "vis.config.ts": 'export default { $schema: "x", mcpPromote: false, tui: { autoExit: true } };\n' }, found)).toBe("mise\n");
        });

        it("answers from a project directory, with the manager of the workspace root", () => {
            expect.hasAssertions();

            expect(detect({ ".prototools": 'node = "22"\n' }, onPath(stubDirectory()), { cwd: "packages/app" })).toBe("proto\n");
        });

        it.each([...SHORT_COLOUR_ENVIRONMENTS, { COLUMNS: "20" }, { NODE_ENV: "production" }])("prints the same in %j", (environment) => {
            expect.hasAssertions();

            suite.expectParity(workspace({ ".nvmrc": "22\n" }), ["detect"], { ...onPath(stubDirectory({ mise: tool() })), ...environment });
        });
    });

    describe("which: answered natively", () => {
        const which = (tool_: string, files: Record<string, string>, extra: Record<string, string>, options: { cwd?: string } = {}) => suite.expectParity(workspace(files), ["which", tool_], extra, options);

        it("prints the first binary of the tool on PATH", () => {
            expect.hasAssertions();

            const first = stubDirectory({ node: tool() });
            const second = stubDirectory({ node: tool(), npm: tool() });

            expect(which("node", {}, onPath(first, second)).stdout).toBe(`${first}/node\n`);
            expect(which("node", {}, onPath(stubDirectory(), second)).stdout).toBe(`${second}/node\n`);
            expect(which("npm", {}, onPath(first, second)).stdout).toBe(`${second}/npm\n`);
        });

        it("tries each alias of a tool in turn", () => {
            expect.hasAssertions();

            const python3 = stubDirectory({ python3: tool() });
            const both = stubDirectory({ python: tool(), python3: tool() });
            const rustc = stubDirectory({ rustc: tool() });

            expect(which("python", {}, onPath(python3)).stdout).toBe(`${python3}/python3\n`);
            // Every alias is looked for on all of PATH before the next one: `python` is in the second directory, `python3` in the first.
            expect(which("python", {}, onPath(python3, both)).stdout).toBe(`${both}/python\n`);
            expect(which("python", {}, onPath(both)).stdout).toBe(`${both}/python\n`);
            expect(which("rust", {}, onPath(rustc)).stdout).toBe(`${rustc}/rustc\n`);
            expect(which("rust", {}, onPath(stubDirectory({ rust: tool() }))).status).toBe(1);
        });

        it("names every known tool", () => {
            expect.hasAssertions();

            const directory = stubDirectory({ aube: tool(), bun: tool(), go: tool(), node: tool(), npm: tool(), pnpm: tool(), python: tool(), ruby: tool(), rustc: tool(), yarn: tool() });

            for (const name of ["aube", "bun", "go", "node", "npm", "pnpm", "python", "ruby", "rust", "yarn"]) {
                expect(which(name, {}, onPath(directory)).status).toBe(0);
            }
        });

        it("reads the name without regard to case, and prints it as it was typed", () => {
            expect.hasAssertions();

            const directory = stubDirectory({ node: tool() });

            expect(which("NODE", {}, onPath(directory)).stdout).toBe(`${directory}/node\n`);
            expect(which("Pnpm", {}, onPath(stubDirectory())).stderr).toContain("Pnpm not found in PATH.");
        });

        it("prints a binary that is not executable, and one that is a directory", () => {
            expect.hasAssertions();

            const plain = stubDirectory({ node: { mode: 0o644, text: "x" } });
            const directory = stubDirectory({ node: { dir: true } });

            expect(which("node", {}, onPath(plain)).stdout).toBe(`${plain}/node\n`);
            expect(which("node", {}, onPath(directory)).stdout).toBe(`${directory}/node\n`);
        });

        it("reports a tool that is nowhere", () => {
            expect.hasAssertions();

            const result = which("node", {}, onPath(stubDirectory()));

            expect(result.status).toBe(1);
            expect(result.stdout).toBe("");
            expect(result.stderr).toContain("node not found in PATH.");
            expect(which("node", {}, { PATH: "" }).status).toBe(1);
        });

        it("asks the manager that installs the tool", () => {
            expect.hasAssertions();

            const managed = stubDirectory({ proto: manager({ node: "/managed/proto/node" }) });

            expect(which("node", {}, onPath(managed, stubDirectory({ node: tool() }))).stdout).toBe("/managed/proto/node\n");

            // The first manager that handles the tool is asked, in the order of the detection.
            const both = onPath(stubDirectory({ mise: manager({ node: "/managed/mise/node" }), volta: manager({ node: "/managed/volta/node" }) }));

            expect(which("node", {}, both).stdout).toBe("/managed/mise/node\n");
            expect(which("pnpm", {}, onPath(stubDirectory({ fnm: manager({ pnpm: "/managed/fnm/pnpm" }), volta: manager({ pnpm: "/managed/volta/pnpm" }) }))).stdout).toBe("/managed/volta/pnpm\n");
            expect(which("node", {}, onPath(stubDirectory({ asdf: manager({ node: "/managed/asdf/node" }) }))).stdout).toBe("/managed/asdf/node\n");
            expect(which("node", {}, onPath(stubDirectory({ fnm: manager({ node: "/managed/fnm/node" }) }))).stdout).toBe("/managed/fnm/node\n");
        });

        it("asks the manager for each alias of the tool", () => {
            expect.hasAssertions();

            const both = onPath(stubDirectory({ mise: manager({ rust: "", rustc: "/managed/rustc" }) }));

            expect(which("rust", {}, both).stdout).toBe("/managed/rustc\n");
            expect(which("python", {}, onPath(stubDirectory({ mise: manager({ python3: "/managed/python3" }) }))).stdout).toBe("/managed/python3\n");
        });

        it("trims what the manager prints, and ignores its standard error", () => {
            expect.hasAssertions();

            const noisy = stubDirectory({ mise: manager({ node: "  /managed/node  " }, "echo noise >&2\n") });

            expect(which("node", {}, onPath(noisy)).stdout).toBe("/managed/node\n");
        });

        it("falls back to PATH when the manager gives no answer", () => {
            expect.hasAssertions();

            const node = stubDirectory({ node: tool() });

            // An empty answer, a failure, and a manager that cannot be run (not executable) are all no answer.
            expect(which("node", {}, onPath(stubDirectory({ proto: manager({ node: "" }) }), node)).stdout).toBe(`${node}/node\n`);
            expect(which("node", {}, onPath(stubDirectory({ proto: manager({ pnpm: "/x" }) }), node)).stdout).toBe(`${node}/node\n`);
            expect(which("node", {}, onPath(stubDirectory({ proto: { mode: 0o644, text: "#!/bin/sh\necho /managed/node\n" } }), node)).stdout).toBe(`${node}/node\n`);
            expect(which("node", {}, onPath(stubDirectory({ proto: { dir: true } }), node)).stdout).toBe(`${node}/node\n`);
        });

        it("names the manager that was asked when nothing is found", () => {
            expect.hasAssertions();

            const result = which("node", {}, onPath(stubDirectory({ proto: manager({ node: "" }) })));

            expect(result.status).toBe(1);
            expect(result.stderr).toContain("node not found in PATH or via proto.");
        });

        it("does not ask a manager that cannot install the tool", () => {
            expect.hasAssertions();

            const node = stubDirectory({ node: tool() });

            // fnm handles node only, so for `bun` no manager is asked; the answer is the PATH lookup or the plain error.
            expect(which("bun", {}, onPath(stubDirectory({ fnm: manager({ bun: "/managed/bun" }) }))).stderr).toContain("bun not found in PATH.");
            expect(which("node", {}, onPath(stubDirectory({ corepack: manager({ node: "/managed/node" }) }), node)).stdout).toBe(`${node}/node\n`);
        });

        it("does not ask corepack or nvm, and names them when nothing is found", () => {
            expect.hasAssertions();

            const corepack = stubDirectory({ corepack: manager({ npm: "/managed/npm" }) });

            expect(which("npm", {}, onPath(corepack)).stderr).toContain("npm not found in PATH or via corepack.");
            expect(which("node", {}, { ...onPath(stubDirectory()), NVM_DIR: "/nonexistent" }).stderr).toContain("node not found in PATH or via nvm.");
        });

        it("asks the manager of the config first, when it handles the tool", () => {
            expect.hasAssertions();

            const managers = stubDirectory({ mise: manager({ node: "/managed/mise/node" }), volta: manager({ node: "/managed/volta/node" }) });

            expect(which("node", config('{ preferredManager: "volta" }'), onPath(managers)).stdout).toBe("/managed/volta/node\n");
            expect(which("node", config('{ preferredManager: "mise" }'), onPath(managers)).stdout).toBe("/managed/mise/node\n");
            expect(which("node", config('{ preferredManager: "none" }'), onPath(managers)).stdout).toBe("/managed/mise/node\n");

            // A manager that is not installed is not asked, and the others are not either; one that cannot handle the tool is no preference.
            expect(which("node", config('{ preferredManager: "asdf" }'), onPath(managers, stubDirectory({ node: tool() }))).stdout).toMatch(/\/node\n$/);
            expect(which("node", config('{ preferredManager: "asdf" }'), onPath(managers)).stderr).toContain("node not found in PATH.");
            expect(which("pnpm", config('{ preferredManager: "fnm" }'), onPath(stubDirectory({ fnm: manager({ pnpm: "/managed/fnm/pnpm" }), volta: manager({ pnpm: "/managed/volta/pnpm" }) }))).stdout).toBe("/managed/volta/pnpm\n");
        });

        it("answers from a project directory", () => {
            expect.hasAssertions();

            const directory = stubDirectory({ node: tool() });

            expect(which("node", {}, onPath(directory), { cwd: "packages/app" }).stdout).toBe(`${directory}/node\n`);
            expect(which("node", { ".prototools": 'node = "22"\n' }, onPath(stubDirectory()), { cwd: "packages/app" }).status).toBe(1);
        });

        // pail reads `COLUMNS` as the width only with `LINES` beside it; alone it asks `tput`, which a run may not have or may not get an answer from.
        it.each([...SHORT_COLOUR_ENVIRONMENTS.filter((environment) => !("COLUMNS" in environment)), { COLUMNS: "200", LINES: "24" }, { COLUMNS: "50", LINES: "24" }, { LINES: "24" }, { NODE_ENV: "production" }])("prints the same in %j", (environment) => {
            expect.hasAssertions();

            suite.expectParity(workspace(), ["which", "node"], { ...onPath(stubDirectory()), ...environment });
            suite.expectParity(workspace(), ["which", "node"], { ...onPath(stubDirectory({ node: tool() })), ...environment });
        });
    });

    describe("handed to Node", () => {
        const empty = (): Record<string, string> => onPath(stubDirectory());

        it("for the shapes of the subcommands that run managers and write files that the binary does not answer", () => {
            expect.hasAssertions();

            // `status` and `use` are answered by `toolchain_status.rs` and `toolchain_use.rs` (see their parity suites): what they do not read stays Node's.
            decline(workspace(), ["status", "extra"], empty());
            decline(workspace(), ["status", "--bogus"], empty());
            decline(workspace(), ["install", "--json"], empty());
            decline(workspace(), ["install", "extra"], empty());
            decline(workspace(), ["use"], empty());
            decline(workspace(), ["use", "node@22.13.0", "--engines"], empty());
            decline(workspace({ "package.json": pkg() }), ["use", "pnpm@10.32.1", "--dry-run", "--dry-run"], onPath(stubDirectory({ pnpm: tool("10.0.0") })));
        });

        it("outside CI", () => {
            expect.hasAssertions();

            decline(workspace(), ["detect"], empty(), { ci: false });
            decline(workspace(), ["which", "node"], empty(), { ci: false });
        });

        it.each([{ DEBUG: "1" }, { CEREBRO_OUTPUT_LEVEL: "16" }, { NODE_ENV: "test" }, { NODE_ENV: "debug" }, { PAIL_LOG_LEVEL: "error" }])("with %j", (environment) => {
            expect.hasAssertions();

            decline(workspace(), ["detect"], { ...empty(), ...environment });
            decline(workspace(), ["which", "node"], { ...empty(), ...environment });
        });

        it("with a width Node may not read the way the binary does", () => {
            expect.hasAssertions();

            const tput = onPath(stubDirectory({ tput: "#!/bin/sh\necho 80\n" }));

            // `COLUMNS` without a `LINES` that holds a value is for `tput` to read, which may be missing or fail; below the narrowest width, or in a form `tput` reads its own way, it is Node's anyway.
            for (const environment of [{ COLUMNS: "50" }, { COLUMNS: "50", LINES: "" }, { COLUMNS: "20", LINES: "24" }, { COLUMNS: "0120", LINES: "24" }]) {
                decline(workspace(), ["which", "node"], { ...empty(), ...environment });
                decline(workspace(), ["which", "node"], { ...tput, ...environment });
            }
        });

        it("with a manager that is a script without an interpreter line", () => {
            expect.hasAssertions();

            // Whether the file runs at all depends on the platform's `exec`, which Node and the binary reach by different routes.
            decline(workspace(), ["which", "node"], onPath(stubDirectory({ mise: "case \"$1\" in --version) echo 1.2.3 ;; which) echo /managed/node ;; esac\n", node: tool() })));
        });

        it("with the colour variables that make the Node runtime warn", () => {
            expect.hasAssertions();

            decline(workspace(), ["detect"], { ...empty(), FORCE_COLOR: "1", NO_COLOR: "1" });
        });

        it("with a tool that is missing, unknown or not a plain name", () => {
            expect.hasAssertions();

            for (const args of [["which"], ["which", "unknown"], ["which", "node", "npm"], ["which", "22"], ["which", "no-de"], ["which", "--json"], ["which", "--"], ["which", "node", "--json"], ["which", "nodé"], ["which", ""]]) {
                decline(workspace(), args, empty());
            }
        });

        it("with an argument or a flag detect does not take", () => {
            expect.hasAssertions();

            for (const args of [["detect", "extra"], ["detect", "--json"], ["detect", "--cwd", "."], ["detect", "--"], ["detect", "-v"]]) {
                decline(workspace(), args, empty());
            }
        });

        it("with a vis.config that is not a literal, or that holds a key the binary does not read", () => {
            expect.hasAssertions();

            for (const text of [
                "export default { ...process.env.X };\n",
                "export default { plugins: [] };\n",
                'export default { runtime: "node" };\n',
                'export default { extends: "./base.ts" };\n',
                "export default { tasks: { build: { command: 'x' } } };\n",
                'export default { toolchain: { preferredManager: "bogus" } };\n',
                'export default { toolchain: { preferredManager: "self-activate" } };\n',
                "export default { toolchain: { preferredManager: 3 } };\n",
                "export default { toolchain: { other: true } };\n",
                "export default { toolchain: [] };\n",
            ]) {
                decline(workspace({ "vis.config.ts": text }), ["detect"], empty());
                decline(workspace({ "vis.config.ts": text }), ["which", "node"], empty());
            }
        });

        it("with a package.json the strict reader does not read as Node does", () => {
            expect.hasAssertions();

            // A byte order mark is dropped by Node's decoder; a document `JSON.parse` takes is one the binary's reader may not.
            decline(workspace({ "package.json": `\uFEFF${pkg()}` }), ["detect"], empty());
            decline(workspace({ "package.json": `\uFEFF${pkg()}` }), ["which", "node"], empty());
            decline(workspace({ "package.json": '{"name":"root","x":"\\ud800"}\n' }), ["detect"], empty());
            decline(workspace({ "package.json": '{"name":"root","x":1e999}\n' }), ["detect"], empty());
        });

        it("with a manager whose answer the binary does not reproduce", () => {
            expect.hasAssertions();

            // More than a version string, and bytes that are not text (the stubs use shell builtins only: `PATH` holds nothing else).
            const long = stubDirectory({ proto: `#!/bin/sh\ncase "$1" in --version) echo 1.2.3 ;; which) i=0; while [ $i -lt 700 ]; do printf 'aaaaaaaaa\\n'; i=$((i+1)); done ;; esac\n` });
            const bytes = stubDirectory({ proto: `#!/bin/sh\ncase "$1" in --version) echo 1.2.3 ;; which) printf '/managed/\\377' ;; esac\n` });

            decline(workspace(), ["which", "node"], onPath(long));
            decline(workspace(), ["which", "node"], onPath(bytes));
        });

        it("in a workspace of another kind", () => {
            expect.hasAssertions();

            decline(workspace({ "lerna.json": "{}\n" }), ["detect"], empty());
        });
    });
});
