import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS, DELEGATED_COLOUR_ENVIRONMENTS } from "./colour-environments";
import { binary, LauncherSuite, nodeEntry } from "./launcher-parity-harness";
import { packageRoot } from "./workspace-parity-harness";

/**
 * `vis version` (and its aliases `v` and `V`) exists twice: cerebro's built-in command in the Node CLI, and the native path
 * (`native/cli/src/version_command.rs`, routed by `bin/route.mjs`). The native side runs through the launcher, which is what gives the
 * binary the version (see `launcher-parity-harness.ts`). The aliases are tested by their own spelling: `v` and `V` are two commands,
 * and a case-insensitive file system must not merge them, so nothing here is named after either.
 */

const suite = new LauncherSuite();
const { version } = JSON.parse(readFileSync(join(packageRoot, "package.json"), "utf8")) as { version: string };

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis version: native vs Node", () => {
    beforeAll(() => {
        suite.setup("vis-version-parity-");
    });

    afterAll(() => {
        suite.teardown();
    });

    describe("answered natively", () => {
        it.each([["version"], ["v"], ["V"]])("prints the package version and a newline (%s)", (word) => {
            expect.hasAssertions();

            const result = suite.expectParity([word]);

            expect(result.stdout).toBe(`${version}\n`);
            expect(result.stderr).toBe("");
            expect(result.status).toBe(0);
        });

        it.each([["--version"], ["-V"]])("prints the same for the flag %s", (flag) => {
            expect.hasAssertions();

            expect(suite.expectParity([flag]).stdout).toBe(`${version}\n`);
        });

        it.each([...COLOUR_ENVIRONMENTS.map((extra) => [JSON.stringify(extra), extra] as const), ["NODE_ENV=production", { NODE_ENV: "production" }] as const, ["a CI provider without CI", { GITHUB_ACTIONS: "true" }] as const])(
            "prints the same in %s",
            (_name, extra) => {
                expect.hasAssertions();

                expect(suite.expectParity(["version"], { extra }).stdout).toBe(`${version}\n`);
            },
        );

        it("prints the same when CONTINUOUS_INTEGRATION is the CI marker", () => {
            expect.hasAssertions();

            suite.expectParity(["version"], { ci: false, extra: { CONTINUOUS_INTEGRATION: "true" } });
        });
    });

    describe("handed to Node", () => {
        it.each([["version"], ["v"], ["V"]])("an argument after %s is Node's rejection", (word) => {
            expect.hasAssertions();

            const result = suite.expectDelegation([word, "extra"]);

            expect(result.status).toBe(1);
            expect(result.stderr).toContain('Found unknown argument "extra"');
        });

        it.each([[["version", "--json"]], [["v", "-x"]], [["version", "--cwd", "."]], [["V", "--runtime", "bun"]]])("%j", (args) => {
            expect.hasAssertions();

            suite.expectDelegation(args);
        });

        it("outside CI, where Node may print notices of its own", () => {
            expect.hasAssertions();

            suite.expectDelegation(["version"], { ci: false });
        });

        it.each([["DEBUG", "1"], ["CEREBRO_OUTPUT_LEVEL", "16"], ["PAIL_LOG_LEVEL", "debug"], ["NODE_ENV", "test"]])("with %s set", (name, value) => {
            expect.hasAssertions();

            suite.expectDelegation(["version"], { extra: { [name]: value } });
        });

        it.each(DELEGATED_COLOUR_ENVIRONMENTS.map((extra) => [JSON.stringify(extra), extra] as const))("where the Node runtime warns about the colour variables (%s)", (_name, extra) => {
            expect.hasAssertions();

            suite.expectDelegation(["version"], { extra });
        });

        it("below the workspace root", () => {
            expect.hasAssertions();

            suite.expectDelegation(["version"], { directory: "packages/a", files: { "packages/a/package.json": '{"name":"a"}\n' } });
        });

        it("in a workspace with a vis.config", () => {
            expect.hasAssertions();

            const result = suite.expectDelegation(["version"], { files: { "vis.config.ts": "export default {};\n" } });

            expect(result.stdout).toBe(`${version}\n`);
        });

        it("in a workspace whose config requires a newer vis, which Node refuses to run", () => {
            expect.hasAssertions();

            const result = suite.expectDelegation(["version"], { files: { "vis.config.ts": 'export default { versionConstraint: ">=999.0.0" };\n' } });

            expect(result.status).not.toBe(0);
        });
    });

    describe("a VIS_VERSION in the environment", () => {
        it("is what Node prints, so the launcher keeps the run in Node", () => {
            expect.hasAssertions();

            const result = suite.expectLauncherStaysInNode(["version"], { extra: { VIS_VERSION: "9.9.9" } });

            expect(result.stdout).toBe("9.9.9\n");
        });
    });
});
