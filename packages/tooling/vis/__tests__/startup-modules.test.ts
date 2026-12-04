import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const entry = join(packageRoot, "dist", "bin.js");

/**
 * What `vis --version` pays to start.
 *
 * Every run the native binary hands to Node, and every command that stays in Node, starts through
 * `dist/bin.js`. Startup time there is the cost of loading and running module top levels, so this counts
 * the modules the ES module loader reads for `--version` instead of asserting a wall-clock time (which
 * depends on the machine). A command's own code, the table renderer behind `--help`, the React/TUI stack,
 * the task runner, the security providers and the native addon are all loaded when a command needs them,
 * never to print a version; one static import of any of them from the entry path brings them back.
 *
 * Needs the built CLI (`dist/bin.js`); skipped otherwise.
 */
describe.skipIf(!existsSync(entry))("vis --version startup", () => {
    let scratch: string;
    let loaded: string[];

    beforeAll(() => {
        scratch = mkdtempSync(join(tmpdir(), "vis-startup-"));

        const log = join(scratch, "modules.log");
        const hooks = join(scratch, "hooks.mjs");
        const register = join(scratch, "register.mjs");

        writeFileSync(hooks, `import { appendFileSync } from "node:fs";\nexport async function load(url, context, next) {\n    appendFileSync(${JSON.stringify(log)}, url + "\\n");\n    return next(url, context);\n}\n`);
        writeFileSync(register, `import { register } from "node:module";\nregister(${JSON.stringify(pathToFileURL(hooks).href)});\n`);

        const result = spawnSync(process.execPath, ["--no-warnings", "--import", pathToFileURL(register).href, entry, "--version"], {
            cwd: scratch,
            encoding: "utf8",
            // Keep the run offline and quiet: no upgrade check, no hints, no config prompt.
            env: { ...process.env, CI: "1", VIS_CLI_TEST: "1", VIS_NO_UPDATE_CHECK: "1" },
        });

        if (result.status !== 0) {
            throw new Error(`vis --version exited with ${String(result.status)}: ${result.stderr}`);
        }

        loaded = readFileSync(log, "utf8").split("\n").filter(Boolean);
    });

    afterAll(() => {
        rmSync(scratch, { force: true, recursive: true });
    });

    it("should load a handful of modules, not the command graph", () => {
        expect.assertions(1);

        // 18 in a production build when this was written. The ceiling leaves room for a few new startup
        // modules and for a development build, and is far below the ~110 the full eager graph loaded.
        expect(loaded.length).toBeLessThan(40);
    });

    it.each([
        ["the task runner", /\/task-runner\//],
        ["the native addon", /\/vis\/index\.js$/],
        ["the TS config loader", /\/ts-loader[^/]*\.js$/],
        ["the help renderer", /\/(?:help-command|Table-[^/]*)\.js$/],
        ["the logger and its terminal renderer", /\/logger\.js$/],
        ["the React reconciler", /\/reconciler-[^/]*\.js$/],
        ["a command handler", /\/handler\d*\.js$/],
    ])("should not load %s", (_name, pattern) => {
        expect.assertions(1);

        expect(loaded.filter((url) => pattern.test(url))).toStrictEqual([]);
    });
});
