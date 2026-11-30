import { existsSync } from "node:fs";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS, DELEGATED_COLOUR_ENVIRONMENTS } from "./colour-environments";
import { isRoot, ToolSuite, unlock, VIS_CONFIG_MODULE } from "./migrate-tool-parity-harness";
import type { Files } from "./workspace-parity-harness";
import { binary, json, nodeEntry, workspaceFiles } from "./workspace-parity-harness";

/**
 * `vis migrate turborepo` exists twice: the Node handler (`src/commands/migrate/turborepo.ts` with `src/io/gitignore.ts`) and
 * the native one (`native/cli/src/migrate/turborepo.rs`), which answers `--dry-run`, `--yes` and `-y`. The handler prints
 * through the plain `console` of the cerebro toolbox (not through pail), so the output has no colour, width or clock in it,
 * and writes `vis.config.ts` and `.gitignore` the way `@visulima/fs`'s `writeFileSync` does (a new file with the default
 * mode). Every shape the native side cannot reproduce exactly is handed to Node before anything is printed or written (see
 * `workspace-parity-harness.ts` for how both are proved). The outcome compared is the output, the exit status, every file with
 * its bytes and its permission bits, and the directories left behind. Without a terminal on stdin the prompt answers yes,
 * so a run without `--dry-run` applies for real.
 */

const suite = new ToolSuite("turborepo");
const { harness } = suite;
const expectParity = suite.expectParity.bind(suite);
const expectDelegation = suite.expectDelegation.bind(suite);

const turbo = (document: unknown): string => json(document);

/** A workspace with a `turbo.json` of `document` (or verbatim text) and `extra` on top. */
const withTurbo = (document: unknown, extra: Files = {}): Files => workspaceFiles({ "turbo.json": typeof document === "string" ? document : turbo(document), ...extra });

const BUILD = { tasks: { build: { dependsOn: ["^build"], outputs: ["dist/**"] } } };

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis migrate turborepo: native vs Node", () => {
    beforeAll(() => {
        harness.setup("vis-migrate-turborepo-parity-");
    });

    afterAll(() => {
        unlock();
        harness.teardown();
    });

    describe("the config it writes", () => {
        it("writes vis.config.ts with the default mode and reports what is left to do", () => {
            expect.hasAssertions();

            const result = expectParity(withTurbo(BUILD), []);

            expect(result.stdout).toContain("── Migrating turborepo ──\nWrote <ROOT>/vis.config.ts\n");
            expect(result.modes["vis.config.ts"]).toBe(0o644);
            expect(result.status).toBe(0);
            expect(Object.keys(result.modes)).not.toContain("vis.config.ts.bak");
        });

        it("renders every task field, in Node's key order", () => {
            expect.hasAssertions();

            const result = expectParity(
                withTurbo({
                    globalDependencies: [".env", "tsconfig.json"],
                    globalEnv: ["NODE_ENV", "CI"],
                    globalPassThroughEnv: ["AWS_*"],
                    tasks: {
                        build: { cache: true, dependsOn: ["^build", "codegen"], env: ["API_URL"], inputs: ["src/**", "!src/**/*.test.ts"], outputs: ["dist/**", ".next/**"], passThroughEnv: ["TOKEN"] },
                        dev: { cache: false, interactive: true, persistent: true },
                        lint: {},
                        "test:unit": { dependsOn: [] },
                    },
                }),
                [],
            );

            expect(result.tree["vis.config.ts"]).toBeDefined();
        });

        it("renders an empty config when turbo.json has nothing to migrate", () => {
            expect.hasAssertions();

            expectParity(withTurbo({}), []);
            expectParity(withTurbo({ tasks: {} }), []);
            expectParity(withTurbo({ globalDependencies: [], globalEnv: [] }), []);
        });

        it.each([
            ["tasks", { tasks: { lint: { cache: false } } }],
            ["pipeline", { pipeline: { lint: { cache: false } } }],
            ["tasks over pipeline", { pipeline: { old: {} }, tasks: { fresh: {} } }],
            ["a null tasks falling to pipeline", { pipeline: { lint: {} }, tasks: null }],
            ["an empty tasks hiding pipeline", { pipeline: { lint: {} }, tasks: {} }],
            ["extends, which the handler ignores", { extends: ["//"], tasks: { lint: {} } }],
            ["a ui field, which the handler ignores", { tasks: { lint: {} }, ui: "tui" }],
        ])("reads %s", (_label: string, document: unknown) => {
            expect.hasAssertions();

            expect(expectParity(withTurbo(document), []).status).toBe(0);
        });

        it("skips project tasks but still warns about their outputLogs", () => {
            expect.hasAssertions();

            const result = expectParity(withTurbo({ tasks: { build: {}, "web#build": { outputLogs: "full" } } }), []);

            expect(result.stderr).toContain("`outputLogs` was found");
            expect(result.tree["vis.config.ts"]).not.toContain(Buffer.from("web#build").toString("hex"));
        });

        it.each([
            ["^task", ["^build"]],
            ["project#task", ["web#lint"]],
            ["a project#task#more, of which the handler keeps two parts", ["a#b#c"]],
            ["an empty project", ["#x"]],
            ["an empty task", ["a#"]],
            ["^project#task", ["^p#q"]],
            ["a plain name", ["codegen"]],
            ["all of them", ["^build", "web#lint", "codegen", "$TURBO_EXTENDS$"]],
        ])("converts dependsOn with %s", (_label: string, dependsOn: string[]) => {
            expect.hasAssertions();

            expect(expectParity(withTurbo({ tasks: { build: { dependsOn } } }), []).status).toBe(0);
        });

        it.each(["errors-only", "full", "hash-only", "new-only", "none", null])("warns about outputLogs %j", (outputLogs: string | null) => {
            expect.hasAssertions();

            const result = expectParity(withTurbo({ tasks: { build: { outputLogs } } }), []);

            expect(result.stderr).toContain("Warnings:\n  - `outputLogs` was found");
        });

        it.each([
            ["enabled", { enabled: true }],
            ["disabled", { enabled: false }],
            ["with a url and a team", { apiUrl: "https://cache.test", enabled: true, signature: true, teamId: "team_1" }],
            ["without enabled", { apiUrl: "https://cache.test" }],
            ["a string", "yes"],
            ["null", null],
        ])("mentions the remote cache only when it is %s", (_label: string, remoteCache: unknown) => {
            expect.hasAssertions();

            expectParity(withTurbo({ remoteCache, tasks: { build: {} } }), []);
        });

        it("keeps unicode and escapes in names and globs", () => {
            expect.hasAssertions();

            expectParity(withTurbo({ globalEnv: ["Ünï", "a\"b", "tab\there", "new\nline", "emoji😀"], tasks: { "build:web": { outputs: ["dist/**/ü.js", "\"k\":"] }, "kebab-case": {}, snake_case: {}, ünï: {} } }), []);
        });

        it("quotes a glob that looks like a key, as the handler's regular expression does", () => {
            expect.hasAssertions();

            expectParity(withTurbo({ tasks: { a: { inputs: ["\"word\":", "x\":y", String.raw`\"w":`] } } }), []);
        });

        it("reads a turbo.json the way JSON.parse does for whitespace and numbers it can represent", () => {
            expect.hasAssertions();

            expectParity(withTurbo('\n\t{"tasks" :\r\n{ "build":{ "dependsOn":["^build"] , "env":[ ] } } }\n\n'), []);
            expectParity(withTurbo('{"tasks":{"a":{"inputs":[1,-2,0,true,false,null,["x"],{"k":"v"}]}}}'), []);
        });
    });

    describe("the indent", () => {
        it.each([
            ["tabs", "root = true\n\n[*]\nindent_style = tab\n"],
            ["two spaces", "root = true\n\n[*]\nindent_style = space\nindent_size = 2\n"],
            ["eight spaces", "root = true\n\n[*]\nindent_size = 8\n"],
            ["an indent_size of tab", "root = true\n\n[*]\nindent_size = tab\n"],
            ["an indent_size of twelve, which JSON.stringify cuts to ten", "root = true\n\n[*]\nindent_size = 12\n"],
            ["an indent_size of zero", "root = true\n\n[*]\nindent_size = 0\n"],
            ["an absurd indent_size", "root = true\n\n[*]\nindent_size = 1000000000000000\n"],
            ["only a typescript section", "root = true\n\n[*.ts]\nindent_style = tab\n\n[*.js]\nindent_size = 2\n"],
            ["a section that does not match", "root = true\n\n[*.md]\nindent_size = 2\n"],
            ["a malformed file", "[[[\nindent_size =\n"],
        ])("follows an .editorconfig with %s", (_label: string, editorconfig: string) => {
            expect.hasAssertions();

            expectParity(withTurbo(BUILD, { ".editorconfig": editorconfig }), []);
        });

        it("ignores the .editorconfig when the config says editorconfig: false", () => {
            expect.hasAssertions();

            const result = expectParity(withTurbo(BUILD, { ".editorconfig": "root = true\n\n[*]\nindent_style = tab\n", "vis.config.ts": "export default { editorconfig: false };\n" }), ["--dry-run"]);

            expect(result.stdout).toContain("\n    tasks: {");
        });

        it("keeps using the .editorconfig for editorconfig: true and a value that is not a boolean", () => {
            expect.hasAssertions();

            for (const value of ["true", '"no"', "0", "null"]) {
                expectParity(withTurbo(BUILD, { ".editorconfig": "root = true\n\n[*]\nindent_size = 2\n", "vis.config.ts": `export default { editorconfig: ${value} };\n` }), ["--dry-run"]);
            }
        });
    });

    describe("--dry-run", () => {
        it("previews the config, writes nothing and still lists the warnings and manual steps", () => {
            expect.hasAssertions();

            const result = expectParity(withTurbo({ remoteCache: { enabled: true }, tasks: { build: { outputLogs: "full" } } }), ["--dry-run"]);

            expect(result.stdout).toContain("Running in dry-run mode — no changes will be made.\n\n── Migrating turborepo ──\n── vis.config.ts (preview) ──\n");
            expect(Object.keys(result.modes)).not.toContain("vis.config.ts");
            expect(result.stdout).toContain("Manual steps required:");
        });

        it("previews over an existing config, which the apply refuses to touch", () => {
            expect.hasAssertions();

            const result = expectParity(withTurbo(BUILD, { "vis.config.ts": "export default {};\n" }), ["--dry-run"]);

            expect(result.stdout).toContain("── end preview ──");
            expect(result.tree["vis.config.ts"]).toBe(Buffer.from("export default {};\n").toString("hex"));
        });

        it("says what it would add to .gitignore, also when there is none", () => {
            expect.hasAssertions();

            expect(expectParity(withTurbo(BUILD), ["--dry-run"]).stdout).toContain("Would add to .gitignore: .vis/last-summary.json, .vis/last-failures/, .vis/runs/.\n");
            expect(expectParity(withTurbo(BUILD, { ".gitignore": ".vis/\n" }), ["--dry-run"]).stdout).not.toContain("Would add");
        });

        it("accepts --yes and -y next to it, in either order", () => {
            expect.hasAssertions();

            for (const args of [["--dry-run", "--yes"], ["--yes", "--dry-run"], ["-y", "--dry-run"], ["--dry-run", "-y"]]) {
                expectParity(withTurbo(BUILD), args);
            }
        });
    });

    describe("apply", () => {
        it.each([[["--yes"]], [["-y"]]])("answers %j the same as no flag, with no prompt", (args: string[]) => {
            expect.hasAssertions();

            expectParity(withTurbo(BUILD), args);
        });

        it("writes vis.config.ts first and then appends to an existing .gitignore", () => {
            expect.hasAssertions();

            const result = expectParity(withTurbo(BUILD, { ".gitignore": "node_modules\ndist\n" }), []);

            expect(result.stdout).toContain("Wrote <ROOT>/vis.config.ts\nAdded to .gitignore: .vis/last-summary.json, .vis/last-failures/, .vis/runs/.\n");
            expect(result.modes[".gitignore"]).toBe(0o644);
        });

        it("does not create a .gitignore", () => {
            expect.hasAssertions();

            expect(Object.keys(expectParity(withTurbo(BUILD), []).modes)).not.toContain(".gitignore");
        });

        it("gives the rewritten .gitignore and the new config the default mode, whatever the old mode was", () => {
            expect.hasAssertions();

            const result = expectParity(withTurbo(BUILD, { ".gitignore": "dist\n" }), [], { modes: { ".gitignore": 0o600 } });

            expect(result.modes[".gitignore"]).toBe(0o644);
        });

        it("leaves a file it did not touch alone", () => {
            expect.hasAssertions();

            const result = expectParity(withTurbo(BUILD, { ".gitignore": ".vis/\n", "turbo.json.bak": "keep" }), [], { modes: { "turbo.json": 0o600 } });

            expect(result.modes["turbo.json"]).toBe(0o600);
        });
    });

    describe("an existing vis.config.ts", () => {
        it.each(["export default {};\n", "// anything\nexport default { staged: {} };\n"])("is never replaced: the warning, no write and no backup (%j)", (config: string) => {
            expect.hasAssertions();

            const result = expectParity(withTurbo(BUILD, { ".gitignore": "dist\n", "vis.config.ts": config }), []);

            expect(result.stderr).toContain("vis.config.ts already exists — refusing to overwrite.");
            expect(result.tree["vis.config.ts"]).toBe(Buffer.from(config).toString("hex"));
            expect(Object.keys(result.modes)).not.toContain("vis.config.ts.bak");
            expect(result.stdout).not.toContain("Manual steps required:");
        });

        it("still appends to .gitignore", () => {
            expect.hasAssertions();

            expect(expectParity(withTurbo(BUILD, { ".gitignore": "dist\n", "vis.config.ts": "export default {};\n" }), []).stdout).toContain("Added to .gitignore:");
        });

        it("keeps the mode of the file it leaves", () => {
            expect.hasAssertions();

            expect(expectParity(withTurbo(BUILD, { "vis.config.ts": "export default {};\n" }), [], { modes: { "vis.config.ts": 0o600 } }).modes["vis.config.ts"]).toBe(0o600);
        });

        it("does not take the indent from the existing file it previews over", () => {
            expect.hasAssertions();

            for (const config of ["export default {\n  editorconfig: false,\n};\n", "export default {\n\teditorconfig: false,\n};\n"]) {
                expectParity(withTurbo(BUILD, { "vis.config.ts": config }), ["--dry-run"]);
            }
        });

        it("accepts the config `vis init` writes, where defineConfig resolves", () => {
            expect.hasAssertions();

            const generated = `import { defineConfig } from "@visulima/vis/config";\n\nexport default defineConfig({ security: { policies: { installScripts: { allow: {} }, firstSeen: { minutes: 2880 } } } });\n`;

            expectParity(withTurbo(BUILD, { ...VIS_CONFIG_MODULE, "vis.config.ts": generated }), []);
        });

        it("writes vis.config.ts next to another config file name, as Node does", () => {
            expect.hasAssertions();

            const result = expectParity(withTurbo(BUILD, { "vis.config.mjs": "export default {};\n" }), []);

            expect(result.stdout).toContain("Wrote <ROOT>/vis.config.ts");
        });
    });

    describe("no turbo.json", () => {
        it.each([[[]], [["--dry-run"]]])("warns and still handles .gitignore for %j", (args: string[]) => {
            expect.hasAssertions();

            const result = expectParity(workspaceFiles({ ".gitignore": "dist\n" }), args);

            expect(result.stderr).toContain("No turbo.json found in workspace root — nothing to migrate.");
            expect(result.stderr).toContain("Warnings:\n  - No turbo.json at workspace root.\n");
            expect(Object.keys(result.modes)).not.toContain("vis.config.ts");
        });
    });

    describe(".gitignore", () => {
        it.each([
            ["a file without the entries", "node_modules\ndist\n"],
            ["a file without a final newline", "dist"],
            ["trailing blank lines", "dist\n\n\n\n"],
            ["CRLF line ends", "dist\r\n\r\n"],
            ["a lone carriage return", "dist\rbuild\n"],
            ["one entry already there", ".vis/last-summary.json\n"],
            ["an entry without its slash", ".vis/last-failures\nnode_modules\n"],
            ["an entry with spaces around it", "  .vis/runs/  \n"],
            ["a commented entry", "# .vis/runs/\n"],
            ["a broad .vis rule", ".vis\n"],
            ["a broad .vis/ rule", ".vis/\n"],
            ["a broad .vis/* rule", ".vis/*\n!.vis/templates\n"],
            ["a broad glob rule", "**/.vis/**\n"],
            ["a rule that only looks like .vis", ".visual\n.vis/templates\n"],
            ["every entry", ".vis/last-summary.json\n.vis/last-failures/\n.vis/runs/\n"],
            ["a byte order mark", "﻿dist\n"],
            ["an empty file", ""],
            ["only blank lines", "\n\n"],
            ["a non-ASCII line", "dïst/\n"],
        ])("matches Node for %s", (_label: string, content: string) => {
            expect.hasAssertions();

            for (const args of [[], ["--dry-run"]]) {
                expect(expectParity(withTurbo(BUILD, { ".gitignore": content }), args).status).toBe(0);
            }
        });

        it("keeps CRLF line ends on the lines it adds", () => {
            expect.hasAssertions();

            const result = expectParity(withTurbo(BUILD, { ".gitignore": "dist\r\nbuild\r\n" }), []);

            expect(Buffer.from(result.tree[".gitignore"]!, "hex").toString()).toBe("dist\r\nbuild\r\n\r\n# vis run state (.vis/templates and .vis/hooks are tracked — do not ignore .vis/ wholesale)\r\n.vis/last-summary.json\r\n.vis/last-failures/\r\n.vis/runs/\r\n");
        });

        it("replaces a symbolic link with a file, as Node does", () => {
            expect.hasAssertions();

            const result = expectParity(withTurbo(BUILD, { ".gitignore": { link: "ignore.txt" }, "ignore.txt": "dist\n" }), []);

            expect(result.stdout).toContain("Added to .gitignore:");
        });

        it("treats a link to nothing as no file", () => {
            expect.hasAssertions();

            expectParity(withTurbo(BUILD, { ".gitignore": { link: "missing.txt" } }), []);
            expectParity(withTurbo(BUILD, { ".gitignore": { link: "missing.txt" } }), ["--dry-run"]);
        });
    });

    describe("the environment", () => {
        it.each(COLOUR_ENVIRONMENTS)("prints the same bytes with %j", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectParity(withTurbo({ ...BUILD, remoteCache: { enabled: true } }), ["--dry-run"], {}, environment);
        });

        it.each([{ COLUMNS: "20" }, { COLUMNS: "200" }, { COLUMNS: "0" }, { COLUMNS: "20", TERM: "dumb" }, { TERM: "xterm" }, { NODE_ENV: "production" }, { LANG: "C" }, { LC_ALL: "C" }, { TZ: "Asia/Tokyo" }])("prints the same bytes with %j", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectParity(withTurbo(BUILD), [], {}, environment);
        });

        it.each(DELEGATED_COLOUR_ENVIRONMENTS)("hands %j to Node, which warns about the colour variables", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectDelegation(withTurbo(BUILD), ["--dry-run"], {}, environment);
        });

        it.each([{ NODE_ENV: "test" }, { NODE_ENV: "debug" }, { PAIL_LOG_LEVEL: "debug" }, { DEBUG: "*" }, { CEREBRO_OUTPUT_LEVEL: "8" }])("hands %j to Node", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectDelegation(withTurbo(BUILD), ["--dry-run"], {}, environment);
        });
    });

    describe("what the native side leaves to Node", () => {
        it.each([
            ["a comment", '{\n  // c\n  "tasks": {}\n}\n'],
            ["a block comment", '{ /* c */ "tasks": {} }'],
            ["a trailing comma", '{"tasks":{},}'],
            ["a byte order mark", '﻿{"tasks":{}}'],
            ["a duplicate key", '{"tasks":{"a":{},"a":{"cache":false}}}'],
            ["an integer-like task name", '{"tasks":{"2":{},"1":{}}}'],
            ["a fraction", '{"tasks":{"a":{"inputs":[1.5]}}}'],
            ["an exponent", '{"tasks":{"a":{"inputs":[1e3]}}}'],
            ["a __proto__ task", '{"tasks":{"__proto__":{}}}'],
            ["invalid JSON", "{"],
            ["an empty file", ""],
            ["a top level that is not an object", "[]"],
            ["a null document", "null"],
            ["a task that is null", '{"tasks":{"a":null}}'],
            ["a project task that is null", '{"tasks":{"a#b":null}}'],
            ["tasks that is a list", '{"tasks":["a"]}'],
            ["tasks that is a string", '{"tasks":"abc"}'],
            ["dependsOn that is a string", '{"tasks":{"a":{"dependsOn":"b"}}}'],
            ["a dependsOn entry that is a number", '{"tasks":{"a":{"dependsOn":[1]}}}'],
            ["outputs that is a string", '{"tasks":{"a":{"outputs":"dist"}}}'],
            ["inputs that is an object", '{"tasks":{"a":{"inputs":{"x":1}}}}'],
            ["globalEnv that is a string", '{"globalEnv":"A"}'],
            ["a number too large to print as written", '{"tasks":{"a":{"inputs":[12345678901234567]}}}'],
        ])("hands over a turbo.json with %s", (_label: string, document: string) => {
            expect.hasAssertions();

            for (const args of [[], ["--dry-run"]]) {
                expectDelegation(withTurbo(document), args);
            }
        });

        it("hands over a turbo.json that is not UTF-8", () => {
            expect.hasAssertions();

            expectDelegation(workspaceFiles({ "turbo.json": Buffer.from([0x7b, 0x22, 0x74, 0x61, 0x73, 0x6b, 0x73, 0x22, 0x3a, 0x7b, 0x22, 0xff, 0x22, 0x3a, 0x7b, 0x7d, 0x7d, 0x7d]) }), []);
        });

        it("hands over a turbo.json that is a directory", () => {
            expect.hasAssertions();

            expectDelegation(workspaceFiles({ "turbo.json/placeholder": "x" }), []);
        });

        it.each([
            ["a directory", { "vis.config.ts/index": "x" }],
            ["a symbolic link", { "other.ts": "export default {};\n", "vis.config.ts": { link: "other.ts" } }],
            ["a link to nothing", { "vis.config.ts": { link: "missing.ts" } }],
        ] as [string, Files][])("hands over an existing vis.config.ts that is %s", (_label: string, extra: Files) => {
            expect.hasAssertions();

            for (const args of [[], ["--dry-run"]]) {
                expectDelegation(withTurbo(BUILD, extra), args);
            }
        });

        it.each([
            ["an empty config file", { "vis.config.ts": "" }],
            ["a config only Node can evaluate", { "vis.config.ts": "export default { x: process.env.CI };\n" }],
            ["a .json config, which Node does not load", { "vis.config.json": "{}" }],
            ["a config key only Node reads", { "vis.config.ts": 'export default { runtime: "bun" };\n' }],
            ["a removed config key", { "vis.config.ts": "export default { targetDefaults: {} };\n" }],
            ["a Deno file", { "deno.json": "{}" }],
        ] as [string, Files][])("hands over %s", (_label: string, extra: Files) => {
            expect.hasAssertions();

            expectDelegation(withTurbo(BUILD, extra), ["--dry-run"]);
        });

        it("hands over a .gitignore that is a directory", () => {
            expect.hasAssertions();

            expectDelegation(withTurbo(BUILD, { ".gitignore/placeholder": "x" }), []);
            expectDelegation(withTurbo(BUILD, { ".gitignore/placeholder": "x" }), ["--dry-run"]);
        });

        it("hands over a .gitignore that is not UTF-8", () => {
            expect.hasAssertions();

            expectDelegation(withTurbo(BUILD, { ".gitignore": Buffer.from([0x64, 0xff, 0x0a]) }), []);
        });

        it.skipIf(isRoot)("hands over a directory that takes no new file", () => {
            expect.hasAssertions();

            expectDelegation(withTurbo(BUILD), [], { modes: { ".": 0o555 } });
            unlock();
        });

        it.skipIf(isRoot)("answers a dry run in a directory that takes no new file, which writes nothing", () => {
            expect.hasAssertions();

            expectParity(withTurbo(BUILD), ["--dry-run"], { modes: { ".": 0o555 } });
            unlock();
        });

        it.each([0o444, 0o400])("hands over a read-only .gitignore (%o)", (mode: number) => {
            expect.hasAssertions();

            for (const args of [[], ["--dry-run"]]) {
                expectDelegation(withTurbo(BUILD, { ".gitignore": "dist\n" }), args, { modes: { ".gitignore": mode } });
            }
        });

        it.each([0o444, 0o400])("hands over a read-only vis.config.ts (%o)", (mode: number) => {
            expect.hasAssertions();

            for (const args of [[], ["--dry-run"]]) {
                expectDelegation(withTurbo(BUILD, { "vis.config.ts": "export default {};\n" }), args, { modes: { "vis.config.ts": mode } });
            }
        });

        it("hands over another vis.config that is a directory", () => {
            expect.hasAssertions();

            for (const args of [[], ["--dry-run"]]) {
                expectDelegation(withTurbo(BUILD, { "vis.config.mjs/index": "x" }), args);
            }
        });

        it("hands over another vis.config that is a link to nothing, which Node's loader warns about", () => {
            expect.hasAssertions();

            for (const args of [[], ["--dry-run"]]) {
                expectDelegation(withTurbo(BUILD, { "vis.config.mjs": { link: "missing.mjs" } }), args);
            }
        });

        it("answers another vis.config that is a symbolic link to a literal config as Node does", () => {
            expect.hasAssertions();

            for (const args of [[], ["--dry-run"]]) {
                expectParity(withTurbo(BUILD, { "other.mjs": "export default {};\n", "vis.config.mjs": { link: "other.mjs" } }), args);
            }
        });

        it("hands over --force, which this command does not know, with an existing config untouched and no backup", () => {
            expect.hasAssertions();

            const result = expectDelegation(withTurbo(BUILD, { "vis.config.ts": "export default {};\n" }), ["--force"]);

            expect(result.status).toBe(1);
            expect(Object.keys(result.modes)).not.toContain("vis.config.ts.bak");
            expect(result.tree["vis.config.ts"]).toBe(Buffer.from("export default {};\n").toString("hex"));
        });

        it.each([
            [["--force"]],
            [["--dry-run", "--dry-run"]],
            [["--yes", "-y"]],
            [["--yes", "--yes"]],
            [["--dry-run=true"]],
            [["--no-dry-run"]],
            [["--aggressive"]],
            [["--no-color"]],
            [["--debug"]],
            [["--"]],
            [["extra"]],
        ])("hands over the arguments %j", (args: string[]) => {
            expect.hasAssertions();

            expectDelegation(withTurbo(BUILD), args);
        });

        it("hands over a run that is not in CI", () => {
            expect.hasAssertions();

            for (const args of [[], ["--dry-run"]]) {
                expectDelegation(withTurbo(BUILD), args, {}, {}, false);
            }
        });
    });

    describe("a workspace with a lerna.json", () => {
        it("is Node's, because lerna can name the root", () => {
            expect.hasAssertions();

            expectDelegation(withTurbo(BUILD, { "lerna.json": json({ packages: ["packages/*"] }) }), ["--dry-run"]);
        });
    });
});
