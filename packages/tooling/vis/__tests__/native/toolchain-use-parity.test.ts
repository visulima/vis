import { chmodSync, existsSync, mkdirSync, readFileSync, renameSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Fixture, Side } from "./destructive-parity-harness";
import { DestructiveSuite, snapshot } from "./destructive-parity-harness";
import { config, expectMergedParity, onPath, pkg, PLAIN_COLOUR_ENVIRONMENTS, recording, StubDirectories, workspace } from "./toolchain-fixtures";
import { binary, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis toolchain use &lt;tool>@&lt;version>` exists twice: the Node handler (`src/commands/toolchain/handler.ts`, with `src/runtime/toolchain.ts`) and
 * the native path (`native/cli/src/toolchain_use.rs`). It starts the manager that serves the tool (`proto pin`, `volta pin`, ...) in the workspace
 * root, writes `.nvmrc` for nvm, and mirrors the pin into `engines.&lt;tool>` of the root `package.json`. The stub managers record their arguments in
 * `.calls` of the directory they run in and the names of the variables they were started with in `.env`, so that what each side started, where,
 * and with which environment is part of the tree both sides are compared on, with stdout, stderr and the exit status. A shape the binary hands to
 * Node must decline before it prints, starts or writes anything, and the delegated run must match Node.
 *
 * No manager is a real one: nothing is downloaded, so there is no network, checksum or partial install to reproduce on either side. What a real
 * manager does on a failure (an offline run, a checksum mismatch, a lock held by another run, a read-only home) is its exit status and its own
 * output, which a stub reproduces with `exit 3` and a line on each stream.
 */

const suite = new DestructiveSuite(["toolchain", "use"]);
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

const use = (files: Record<string, string>, extra: Record<string, string>, args: string[], options: { cwd?: string; prepare?: (side: Side) => void } = {}) => suite.expectParity(workspace(files), args, extra, options);

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis toolchain use: native vs Node", () => {
    beforeAll(() => {
        suite.setup("vis-toolchain-use-parity-");
        stubs.setup();
    });

    afterAll(() => {
        suite.teardown();
        stubs.teardown();
    });

    describe("answered natively", () => {
        it.each([
            ["proto", "node@22.13.0"],
            ["mise", "node@22.13.0"],
            ["volta", "node@22.13.0"],
            ["volta", "pnpm@10.32.1"],
            ["asdf", "python@3.12.3"],
            ["fnm", "node@22.13.0"],
            ["corepack", "yarn@4.3.1"],
            ["mise", "rust@1.80.0"],
            ["proto", "RUSTC@1.80.0"],
            ["mise", "nodejs@22"],
        ])("starts %s for %s in the workspace root", (name, spec) => {
            expect.hasAssertions();

            const result = use({}, onPath(stubs.directory({ [name]: manager() })), [spec]);

            expect(result.stdout).toContain("Pinned");
            expect(result.status).toBe(0);
        });

        it("prints the command and the file it changes, and starts nothing with --dry-run", () => {
            expect.hasAssertions();

            for (const name of ["proto", "mise", "volta", "asdf", "fnm", "corepack"]) {
                const result = use({}, onPath(stubs.directory({ [name]: manager() })), [name === "corepack" ? "pnpm@10.1.0" : "node@22.13.0", "--dry-run"]);

                expect(result.stdout).toContain(`$ ${name} `);
            }
        });

        it("takes the manager the config prefers, and the first of the order otherwise", () => {
            expect.hasAssertions();

            const managers = onPath(stubs.directory({ mise: manager(), proto: manager(), volta: manager() }));

            use({}, managers, ["node@22"]);
            use(config('{ preferredManager: "volta" }'), managers, ["node@22"]);
            use(config('{ preferredManager: "mise", tools: { node: "20" } }'), managers, ["node@22", "--dry-run"]);
            use(config('{ preferredManager: "none" }'), managers, ["pnpm@10"]);
        });

        it("reports a manager that is not on PATH, and a workspace with none", () => {
            expect.hasAssertions();

            const empty = onPath(stubs.directory());
            const first = use({}, empty, ["node@22"]);
            const preferred = use(config('{ preferredManager: "volta" }'), empty, ["node@22"]);
            const aube = use({}, empty, ["aube@1.0.0"]);

            expect(first.status).toBe(1);
            expect(first.stderr).toContain("is not on PATH");
            expect(preferred.stderr.replaceAll(/\s+/g, " ")).toContain("(volta) is not on PATH. volta is the preferred manager but isn't on PATH");
            expect(aube.stderr).toContain("(mise)");
            expect(use({}, { PATH: "" }, ["node@22", "--no-engines"]).status).toBe(1);
        });

        it("ends with the status of the manager, and mirrors nothing then", () => {
            expect.hasAssertions();

            const files = { "package.json": pkg({ engines: { node: ">=18" } }) };

            expect(use(files, onPath(stubs.directory({ proto: manager(3) })), ["node@22.13.0"]).status).toBe(3);
            expect(use(files, onPath(stubs.directory({ proto: manager(255) })), ["node@22.13.0"]).status).toBe(255);
            // A manager that is ended by a signal has no status, which Node reads as 1.
            expect(use(files, onPath(stubs.directory({ proto: manager(0, "kill -9 $$\n") })), ["node@22.13.0"]).status).toBe(1);
            // A manager that cannot be started at all (no execute bit) has none either.
            expect(use(files, onPath(stubs.directory({ proto: { mode: 0o644, text: "#!/bin/sh\nexit 0\n" } })), ["node@22.13.0"]).status).toBe(1);
        });

        it("lets the manager print on both streams, in order with the lines of the command", () => {
            expect.hasAssertions();

            const noisy = manager(0, 'echo "out line"\necho "err line" >&2\n');
            const result = use({}, onPath(stubs.directory({ proto: noisy })), ["node@22.13.0"]);

            expect(result.stdout).toContain("out line");
            expect(result.stderr).toBe("err line\n");
        });

        it("writes its lines and the manager's in one order when both streams end in one place", () => {
            expect.hasAssertions();

            const noisy = manager(0, 'echo "out line"\necho "err line" >&2\necho "out again"\n');

            expectMergedParity(suite, workspace({ "package.json": pkg({ engines: { node: ">=18" } }) }), ["use", "node@22.13.0"], onPath(stubs.directory({ proto: noisy })));
            expectMergedParity(suite, workspace(), ["use", "node@22.13.0"], onPath(stubs.directory()));
        });

        it("brings engines.<tool> to the version when the field is there", () => {
            expect.hasAssertions();

            const found = onPath(stubs.directory({ proto: manager() }));

            for (const raw of [
                pkg({ engines: { node: ">=18" } }),
                pkg({ engines: { node: ">=18", npm: "10" }, name: "x" }),
                pkg({ engines: { npm: "10" } }),
                pkg({ engines: { node: "22.13.0" } }),
                pkg({ engines: { node: null } }),
                pkg({ engines: { node: 22 } }),
                pkg({ engines: "node" }),
                pkg({ engines: ["node"] }),
                pkg({ name: "x" }),
                `${JSON.stringify({ engines: { node: ">=18" } }, undefined, 4)}\n`,
                JSON.stringify({ engines: { node: ">=18" } }, undefined, "\t"),
                JSON.stringify({ engines: { node: ">=18" } }),
                `${JSON.stringify({ engines: { node: ">=18" }, name: "é" }, undefined, 2).replaceAll("\n", "\r\n")}\r\n`,
                '{\n\n    "engines": {\n  "node": ">=18"}\n}\n',
            ]) {
                use({ "package.json": raw }, found, ["node@22.13.0"]);
            }
        });

        it("leaves engines alone with --no-engines, and for a dry run", () => {
            expect.hasAssertions();

            const found = onPath(stubs.directory({ proto: manager() }));
            const files = { "package.json": pkg({ engines: { node: ">=18" } }) };

            use(files, found, ["node@22.13.0", "--no-engines"]);
            use(files, found, ["--no-engines", "--dry-run", "node@22.13.0"]);
            use(files, found, ["--dry-run", "node@22.13.0"]);
        });

        it("writes package.json whole and with the default mode", () => {
            expect.hasAssertions();

            use({ "package.json": pkg({ engines: { node: ">=18" } }) }, onPath(stubs.directory({ proto: manager() })), ["node@22.13.0"], {
                prepare: (side) => {
                    chmodSync(join(side.root, "package.json"), 0o600);
                },
            });
        });

        it("reads the package.json a manager has just written", () => {
            expect.hasAssertions();

            const volta = manager(0, `printf '{\\n  "name": "root",\\n  "volta": { "node": "22.13.0" },\\n  "engines": { "node": ">=18" }\\n}\\n' > package.json\n`);
            const result = use({ "package.json": pkg({ engines: { node: ">=18" } }) }, onPath(stubs.directory({ volta })), ["node@22.13.0"]);

            expect(result.stdout).toContain("Updated package.json engines.node");
        });

        it("replaces a package.json that is a link with a file, as the rename does", () => {
            expect.hasAssertions();

            use({ "package.json": pkg({ engines: { node: ">=18" } }) }, onPath(stubs.directory({ proto: manager() })), ["node@22.13.0"], {
                prepare: (side) => {
                    renameSync(join(side.root, "package.json"), join(side.root, "real.json"));
                    symlinkSync("real.json", join(side.root, "package.json"));
                },
            });
        });

        it("says nothing of a package.json a manager leaves without the field it would rewrite", () => {
            expect.hasAssertions();

            const found = (document: string) => onPath(stubs.directory({ volta: manager(0, `printf '%s' '${document}' > package.json\n`) }));

            for (const document of ["[]", "null", '{"version":1.5}', '{"engines":{"npm":"10"},"x":1e3}', '{"engines":"node"}', '{"engines":{"node":"22.13.0"},"x":1.5}']) {
                use({ "package.json": pkg({ engines: { node: ">=18" } }) }, found(document), ["node@22.13.0"]);
            }
        });

        it("warns of a package.json a manager leaves that is not JSON", () => {
            expect.hasAssertions();

            const result = suite.harness.runNative(["node@22.13.0"], suite.sides(workspace({ "package.json": pkg({ engines: { node: ">=18" } }) })).native.workspace, {
                ...onPath(stubs.directory({ volta: manager(0, "printf '{' > package.json\n") })),
                HOME: "/nonexistent",
            });

            expect(result.status).toBe(0);
            expect(result.stderr).toContain("is not valid JSON");
            expect(result.stdout).toContain("Pinned node to 22.13.0.");
        });

        it("writes .nvmrc for nvm", () => {
            expect.hasAssertions();

            const found = { ...onPath(stubs.directory()), NVM_DIR: "/nonexistent" };

            use({}, found, ["node@22.13.0"]);
            use({ ".nvmrc": "18\n" }, found, ["node@22.13.0"]);
            use({ ".nvmrc": "18\n", "package.json": pkg({ engines: { node: ">=18" } }) }, found, ["node@22.13.0"]);
            use({}, found, ["node@22.13.0", "--dry-run"]);
            use({ ".nvmrc": "18\n" }, found, ["--dry-run", "node@22.13.0"]);
            use({}, found, ["Node@v22"]);
        });

        it("writes .nvmrc in place, as writeFile does", () => {
            expect.hasAssertions();

            use({ ".nvmrc": "18\n" }, { ...onPath(stubs.directory()), NVM_DIR: "/nonexistent" }, ["node@22.13.0"], {
                prepare: (side) => {
                    chmodSync(join(side.root, ".nvmrc"), 0o640);
                    writeFileSync(join(side.root, "other"), "x");
                },
            });
            use({ "real.txt": "18\n" }, { ...onPath(stubs.directory()), NVM_DIR: "/nonexistent" }, ["node@22.13.0"], {
                prepare: (side) => {
                    symlinkSync("real.txt", join(side.root, ".nvmrc"));
                },
            });
        });

        it("does not ask nvm for anything but node", () => {
            expect.hasAssertions();

            const result = use({}, { ...onPath(stubs.directory()), NVM_DIR: "/nonexistent" }, ["pnpm@10"]);

            expect(result.status).toBe(1);
        });

        it("runs from a project directory, with the manager and the files of the workspace root", () => {
            expect.hasAssertions();

            use({ "package.json": pkg({ engines: { node: ">=18" } }) }, onPath(stubs.directory({ proto: manager() })), ["node@22"], { cwd: "packages/app" });
        });

        it.each(COLOUR_ENVIRONMENTS.filter((environment) => PLAIN_COLOUR_ENVIRONMENTS.has(JSON.stringify(environment))))("prints the same in the plain environment %j", (environment) => {
            expect.hasAssertions();

            use({}, { ...onPath(stubs.directory({ proto: manager() })), ...environment }, ["node@22"]);
        });

        it("wraps a line the way pail does", () => {
            expect.hasAssertions();

            const empty = onPath(stubs.directory());

            for (let length = 1; length <= 50; length += 7) {
                use({}, empty, [`node@${"1".repeat(length)}`]);
                use({}, { ...empty, NVM_DIR: "/nonexistent" }, [`node@${"1".repeat(length)}`, "--dry-run"]);
            }
        });
    });

    describe("handed to Node", () => {
        const found = (): Record<string, string> => onPath(stubs.directory({ proto: manager() }));

        it("outside CI", () => {
            expect.hasAssertions();

            decline(workspace(), ["node@22", "--dry-run"], found(), { ci: false });
        });

        it.each([{ DEBUG: "1" }, { CEREBRO_OUTPUT_LEVEL: "16" }, { NODE_ENV: "test" }, { PAIL_LOG_LEVEL: "error" }, { FORCE_COLOR: "1", NO_COLOR: "1" }])("with %j", (environment) => {
            expect.hasAssertions();

            decline(workspace(), ["node@22", "--dry-run"], { ...found(), ...environment });
        });

        it.each(COLOUR_ENVIRONMENTS.filter((environment) => !PLAIN_COLOUR_ENVIRONMENTS.has(JSON.stringify(environment))))("with the colour environment %j, which carries colour codes", (environment) => {
            expect.hasAssertions();

            decline(workspace(), ["node@22", "--dry-run"], { ...found(), ...environment });
        });

        it("with a spec that is missing, unknown or not plain", () => {
            expect.hasAssertions();

            for (const args of [[], ["node"], ["node@"], ["@22"], ["unknown@22"], ["22@22"], ["node@22", "pnpm@10"], ["node@^22"], ["node@22 x"], ["node@>=22"], ["--", "node@22"], ["nodé@22"], ["node@22", "--engines"], ["node@22", "--dry-run", "--dry-run"], ["node@22", "--no-engines=false"], ["node@22", "--bogus"], ["-v", "node@22"]]) {
                decline(workspace(), args, found());
            }
        });

        it("with a manager that is a script without an interpreter line", () => {
            expect.hasAssertions();

            decline(workspace(), ["node@22"], onPath(stubs.directory({ proto: 'case "$1" in --version) echo 1.2.3 ;; *) echo "$@" >> .calls ;; esac\n' })));
        });

        it("with a manager that is the preferred one but cannot pin through a command", () => {
            expect.hasAssertions();

            decline(workspace(config('{ preferredManager: "self-activate" }')), ["node@22"], found());
        });

        it("with a package.json the strict reader does not read as Node does, when it would be rewritten", () => {
            expect.hasAssertions();

            for (const raw of [`\uFEFF${pkg({ engines: { node: ">=18" } })}`, '{"name":"root","version":1.5,"engines":{"node":">=18"}}\n', '{"engines":{"node":">=18","node":"20"}}\n', '{"engines":{"node":">=18"}']) {
                decline(workspace({ "package.json": raw }), ["node@22.13.0"], found());
            }
        });

        it("with a workspace root that cannot be written, when package.json would be", () => {
            expect.hasAssertions();

            const { native } = suite.sides(workspace({ "package.json": pkg({ engines: { node: ">=18" } }) }));
            const before = readFileSync(join(native.root, "package.json"), "utf8");

            chmodSync(native.root, 0o555);

            try {
                const declined = suite.harness.runNative(["node@22.13.0"], native.workspace, { HOME: native.home, ...found() });

                expect(declined.status).toBe(70);
                expect(readFileSync(join(native.root, "package.json"), "utf8")).toBe(before);
                expect(existsSync(join(native.root, ".calls"))).toBe(false);
            } finally {
                chmodSync(native.root, 0o755);
            }
        });

        it("with a .nvmrc that is a directory, a dangling link or read-only", () => {
            expect.hasAssertions();

            const nvm = { ...onPath(stubs.directory()), NVM_DIR: "/nonexistent" };

            for (const prepare of [
                (side: Side): void => {
                    mkdirSync(join(side.root, ".nvmrc"));
                },
                (side: Side): void => {
                    symlinkSync("missing.txt", join(side.root, ".nvmrc"));
                },
                (side: Side): void => {
                    writeFileSync(join(side.root, ".nvmrc"), "18\n");
                    chmodSync(join(side.root, ".nvmrc"), 0o444);
                },
            ]) {
                const { native } = suite.sides(workspace());

                prepare(native);

                const before = snapshot(native);
                const declined = suite.harness.runNative(["node@22.13.0"], native.workspace, { HOME: native.home, ...nvm });

                expect(declined.status).toBe(70);
                expect(declined.stdout).toBe("");
                expect(snapshot(native)).toStrictEqual(before);
            }
        });
    });
});
