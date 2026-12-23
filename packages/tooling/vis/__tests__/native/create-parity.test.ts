import { chmodSync, existsSync } from "node:fs";
import { join } from "node:path";

import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Fixture, Side } from "./destructive-parity-harness";
import { DestructiveSuite } from "./destructive-parity-harness";
import { binary, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis create` exists twice: the Node handler (`src/commands/create/handler.ts` with the templates of
 * `src/commands/create/templates/`) and the native path (`native/cli/src/create/`). It answers the shapes that need no network,
 * no prompt and no install: `--list`, and `vis:library`, `vis:lib`, `vis:monorepo` and `vis:generator` in a project whose
 * config says `create.install: false`. It writes files, so every case runs both sides on identical throwaway workspaces and
 * compares stdout, stderr, the exit status and the whole state left on disk: every path with its type, mode and content (see
 * `destructive-parity-harness.ts`; the clock in pail's header is masked there). A run the binary declines must hand the call to
 * Node before it prints or writes anything.
 *
 * What Node does with `create` that a test cannot run: `vis:app` and remote templates start `dlx`, a download or the registry; a
 * scaffold with no `create.install: false` runs the package manager's install. Those shapes are only asserted to be declined,
 * with Node not run (`expectDeclined`).
 */

const suite = new DestructiveSuite(["create"]);

const INSTALL_OFF = "export default { create: { install: false } };\n";
const installOff: Fixture = { workspace: { "vis.config.ts": INSTALL_OFF } };

const decline = (fixture: Fixture, args: string[], extra: Record<string, string> = {}, options: { ci?: boolean; prepare?: (side: Side) => void } = {}): void => {
    suite.expectDelegation(fixture, args, extra, options);
};

const withConfig = (config: string, files: Record<string, string> = {}): Fixture => {
    return { workspace: { "vis.config.ts": config, ...files } };
};

/** Directories made read-only by a case; they are made writable again so the scratch directory can be removed. */
const locked: string[] = [];

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis create: native vs Node", () => {
    beforeAll(() => {
        suite.setup("vis-create-parity-");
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

    describe("answered natively", () => {
        it("scaffolds from a config named .mts or .mjs", () => {
            expect.hasAssertions();

            suite.expectParity({ workspace: { "vis.config.mts": INSTALL_OFF } }, ["vis:library", "x"]);
            suite.expectParity({ workspace: { "vis.config.mjs": INSTALL_OFF } }, ["vis:generator", "x"]);
        });

        it("lists the templates", () => {
            expect.hasAssertions();

            const result = suite.expectParity({}, ["--list"]);

            expect(result.status).toBe(0);
            expect(result.stdout).toContain("vis:generator");
            expect(result.stdout).toContain("Template args after --:");
        });

        it.each([
            ["a literal config", "export default { create: { install: false } };\n"],
            ["keys the loader leaves alone", "export default { sponsor: { enabled: false }, create: { templates: {}, install: true } };\n"],
        ])("lists the templates with %s", (_name, config) => {
            expect.hasAssertions();

            suite.expectParity(withConfig(config), ["--list"]);
        });

        it.each([
            [["vis:library", "my-lib"]],
            [["vis:library"]],
            [["vis:lib"]],
            [["vis:lib", "tiny"]],
            [["vis:monorepo", "my-ws"]],
            [["vis:monorepo"]],
            [["vis:generator", "gen"]],
            [["vis:generator"]],
            [["vis:library", "a-b-c-1"]],
        ])("scaffolds %j", (args) => {
            expect.hasAssertions();

            const result = suite.expectParity(installOff, args);

            expect(result.status).toBe(0);
            expect(result.stdout).toContain("Project created successfully!");
        });

        it.each([
            [["vis:library", "x", "--no-agent"]],
            [["--no-agent", "vis:library", "x"]],
            [["vis:monorepo", "x", "--agent"]],
            [["vis:generator", "x", "--no-interactive"]],
            [["--no-interactive", "--no-agent", "vis:generator", "x"]],
            [["vis:library", "--no-agent", "x"]],
        ])("takes the flags of %j", (args) => {
            expect.hasAssertions();

            suite.expectParity(installOff, args);
        });

        it("leaves out .ai/instructions with --no-agent", () => {
            expect.hasAssertions();

            const result = suite.expectParity(installOff, ["vis:library", "x", "--no-agent"]);

            expect(result.stdout).not.toContain(".ai/instructions");
        });

        it("makes the generator's bin executable", () => {
            expect.hasAssertions();

            const result = suite.expectParity(installOff, ["vis:generator", "gen"]);

            expect(result.stdout).toContain("Created bin/index.js (executable)");
        });

        it("scaffolds beside the projects that are there", () => {
            expect.hasAssertions();

            suite.expectParity(withConfig(INSTALL_OFF, { "apps/web/package.json": "{\"name\":\"web\"}\n", "packages/other/package.json": "{\"name\":\"other\"}\n" }), ["vis:library", "next-lib"]);
        });

        it("scaffolds with other keys the loader leaves alone", () => {
            expect.hasAssertions();

            suite.expectParity(withConfig("export default { sponsor: { enabled: false }, defaultBase: \"main\", create: { install: false, templates: {} } };\n"), ["vis:generator", "gen"]);
        });

        it("wraps a long target the way pail does", () => {
            expect.hasAssertions();

            const name = `${"long".repeat(13)}-name`;

            suite.expectParity(installOff, ["vis:library", name]);
            suite.expectParity(installOff, ["vis:monorepo", name]);
        });

        it.each([{}, { NODE_ENV: "production" }, { COLUMNS: "60" }, { COLUMNS: "200" }, { COLUMNS: "40" }])("prints the same in %j", (environment) => {
            expect.hasAssertions();

            suite.expectParity(installOff, ["vis:library", "x"], environment);
            suite.expectParity(installOff, ["vis:monorepo", "other"], environment);
            suite.expectParity({}, ["--list"], environment);
        });
    });

    describe("handed to Node", () => {
        it("outside CI", () => {
            expect.hasAssertions();

            decline(installOff, ["vis:library", "x"], {}, { ci: false });
            decline({}, ["--list"], {}, { ci: false });
        });

        // The binary keeps the gate of the commands next to it: any of these settings is Node's, and a colour setting paints what the handler prints.
        it.each([{ DEBUG: "1" }, { CEREBRO_OUTPUT_LEVEL: "16" }, { NODE_ENV: "test" }, { NODE_ENV: "debug" }, { PAIL_LOG_LEVEL: "error" }, { COLUMNS: "30" }, { FORCE_COLOR: "1" }, { FORCE_COLOR: "3" }])("with %j", (environment) => {
            expect.hasAssertions();

            decline(installOff, ["vis:library", "x"], environment);
            decline({}, ["--list"], environment);
        });

        // The binary answers where pail's colour is off and hands over where it is on (the handler paints the template name, the path
        // and the listing then); either way the run is Node's, byte for byte.
        it.each(COLOUR_ENVIRONMENTS)("with the colour setting %j", (environment) => {
            expect.hasAssertions();

            for (const [fixture, args] of [[installOff, ["vis:monorepo", "x"]], [{}, ["--list"]]] as [Fixture, string[]][]) {
                const probe = suite.sides(fixture).native;
                const answered = suite.harness.runNative(args, probe.workspace, { HOME: probe.home, ...environment }).status !== 70;

                if (answered) {
                    suite.expectParity(fixture, args, environment);
                } else {
                    decline(fixture, args, environment);
                }
            }
        });

        it("answers where the colour is off", () => {
            expect.hasAssertions();

            const probe = suite.sides({}).native;

            for (const environment of [{ FORCE_COLOR: "0" }, { GITHUB_ACTIONS: "true", NO_COLOR: "1" }]) {
                expect(suite.harness.runNative(["--list"], probe.workspace, { HOME: probe.home, ...environment }).status).toBe(0);
            }
        });

        describe("with a config the binary does not read", () => {
            it("that is not a literal", () => {
                expect.hasAssertions();

                decline(withConfig("export default { create: { install: process.env.CREATE_INSTALL !== undefined } };\n"), ["vis:library", "x"]);
                decline(withConfig("const off = false;\nexport default { create: { install: off } };\n"), ["vis:library", "x"]);
            });

            it("that names an alias", () => {
                expect.hasAssertions();

                decline(withConfig("export default { create: { install: false, templates: { mine: \"vis:monorepo\" } } };\n"), ["vis:library", "x"]);
                decline(withConfig("export default { create: { install: false, templates: { \"vis:library\": \"vis:monorepo\" } } };\n"), ["vis:library", "x"]);
                decline(withConfig("export default { create: { templates: { b: \"github:a/b\", a: \"gh:c/d\", \"10\": \"x/y\" } } };\n"), ["--list"]);
            });

            it("that sets an editor, a git init or a default template", () => {
                expect.hasAssertions();

                decline(withConfig("export default { create: { install: false, defaultEditor: \"vscode\" } };\n"), ["vis:library", "x"]);
                decline(withConfig("export default { create: { install: false, gitInit: true } };\n"), ["vis:library", "x"]);
                decline(withConfig("export default { create: { install: false, defaultTemplate: \"vis:monorepo\" } };\n"), ["vis:library", "x"]);
            });

            it("with a key the loader acts on", () => {
                expect.hasAssertions();

                decline(withConfig("export default { create: { install: false }, tasks: { build: { dependsOn: [\"^build\"] } } };\n"), ["vis:library", "x"]);
            });

            it("in a file whose loading depends on the package", () => {
                expect.hasAssertions();

                decline({ workspace: { "vis.config.js": INSTALL_OFF } }, ["--list"]);
                decline({ workspace: { "vis.config.mjs": INSTALL_OFF, "vis.config.ts": INSTALL_OFF } }, ["--list"]);
            });
        });

        it("with a root package.json that Node refuses while it loads the config", () => {
            expect.hasAssertions();

            // Node drops the config with a notice then, so the install would run: only the listing is run on both sides.
            for (const manifest of ["{\"name\":\"r\",}\n", "[]\n", "null\n", "", "{\"name\":5}\n", "{\"type\":5}\n"]) {
                decline(withConfig(INSTALL_OFF, { "package.json": manifest }), ["--list"]);
                suite.expectDeclined(withConfig(INSTALL_OFF, { "package.json": manifest }), ["vis:library", "x"]);
            }
        });

        it("with a config that is a link to nothing", () => {
            expect.hasAssertions();

            decline({ workspace: { "vis.config.ts": { link: "missing.ts" } } }, ["--list"]);
            suite.expectDeclined({ workspace: { "vis.config.ts": { link: "missing.ts" } } }, ["vis:library", "x"]);
        });

        it("that would install the dependencies", () => {
            expect.hasAssertions();

            // Node runs the package manager's install here, which a test cannot: only the binary's refusal is asserted, and it leaves the tree alone.
            suite.expectDeclined({}, ["vis:library", "x"]);
            suite.expectDeclined(withConfig("export default { create: { install: true } };\n"), ["vis:monorepo", "x"]);
            suite.expectDeclined(withConfig("export default { create: {} };\n"), ["vis:generator", "x"]);
            suite.expectDeclined(withConfig("export default { sponsor: { enabled: false } };\n"), ["vis:library", "x"]);
        });

        it("for the templates that need the network or a prompt", () => {
            expect.hasAssertions();

            for (const args of [["vis:app", "x"], ["vis:application", "x"], ["vite", "x"], ["user/repo"], ["gitlab:a/b"], ["@org"], ["@org:tpl", "x"], ["create-vue", "x"], []]) {
                suite.expectDeclined(installOff, args);
            }
        });

        it("that stay Node's because Node reads the spelling differently", () => {
            expect.hasAssertions();

            decline(installOff, ["vis:LIBRARY", "x"]);
            decline(installOff, ["VIS:library", "x"]);
            decline(installOff, ["vis:monorepo", "X"]);
        });

        it("with a flag the binary does not read", () => {
            expect.hasAssertions();

            for (const args of [
                ["vis:library", "x", "--editor", "vscode"],
                ["vis:library", "x", "--git-init"],
                ["vis:monorepo", "x", "--git-init"],
                ["vis:library", "x", "--interactive"],
                ["vis:library", "x", "--dry-run"],
                ["vis:library", "x", "--agent=false"],
                ["vis:library", "x", "--quiet"],
                ["vis:library", "x", "--verbose"],
                ["vis:library", "x", "--no-color"],
                ["--list", "--no-agent"],
                ["--list", "vis:library"],
                ["--list", "--list"],
            ]) {
                decline(installOff, args);
            }
        });

        it("with a repeated or conflicting flag", () => {
            expect.hasAssertions();

            decline(installOff, ["vis:library", "x", "--no-agent", "--no-agent"]);
            decline(installOff, ["vis:library", "x", "--agent", "--no-agent"]);
        });

        it("with words after the project name, or a separator", () => {
            expect.hasAssertions();

            decline(installOff, ["vis:library", "x", "y"]);
            decline(installOff, ["vis:library", "x", "--", "--template", "y"]);
            decline(installOff, ["vis:library", "--", "x"]);
        });

        it("with a project name the handler changes or refuses", () => {
            expect.hasAssertions();

            for (const name of ["My-Lib", "my_lib", "my.lib", "1lib", "a--b", "a-", "group/lib", "../x", "fs", "http", "node_modules", "test", "on", "Bad Name!"]) {
                decline(installOff, ["vis:library", name]);
            }
        });

        it("into a target that exists", () => {
            expect.hasAssertions();

            decline(withConfig(INSTALL_OFF, { "packages/taken/a.txt": "x" }), ["vis:library", "taken"]);
            decline(withConfig(INSTALL_OFF, { "taken/a.txt": "x" }), ["vis:monorepo", "taken"]);
            decline(withConfig(INSTALL_OFF, { "packages/taken/.DS_Store": "" }), ["vis:library", "taken"]);
            decline(withConfig(INSTALL_OFF, { "packages/taken/.keep": "" }), ["vis:generator", "taken"]);
            decline(withConfig(INSTALL_OFF, { "packages/app/.keep": "" }), ["vis:library", "app"]);
            decline(withConfig(INSTALL_OFF, { "packages/taken": "a file" }), ["vis:library", "taken"]);
            decline(withConfig(INSTALL_OFF, { "packages/linked": { link: "app" } }), ["vis:library", "linked"]);
        });

        it("with a Deno file at the root", () => {
            expect.hasAssertions();

            decline(withConfig(INSTALL_OFF, { "deno.json": "{}\n" }), ["vis:library", "x"]);
            decline({ workspace: { "deno.json": "{}\n" } }, ["--list"]);
        });

        // A superuser writes where a mode says no.
        it.skipIf(process.getuid?.() === 0)("into a directory it may not write", () => {
            expect.hasAssertions();

            decline(installOff, ["vis:library", "x"], {}, {
                prepare: (side) => {
                    locked.push(join(side.root, "packages"));
                    chmodSync(join(side.root, "packages"), 0o555);
                },
            });
            decline(installOff, ["vis:monorepo", "x"], {}, {
                prepare: (side) => {
                    locked.push(side.root);
                    chmodSync(side.root, 0o555);
                },
            });
        });
    });
});
