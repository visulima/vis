/* eslint-disable perfectionist/sort-objects -- the key order of the fixtures is what the tests are about */
import { existsSync } from "node:fs";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS, DELEGATED_COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Files } from "./release-parity-fixtures";
import { baseline, CHAIN, change, changes, config, defineContextHandOvers, expectAnswerInPlace, hasRegisterHooks, manifest, PIN, workspace } from "./release-parity-fixtures";
import { binary, Harness, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis release check` without `--strict` exists twice: the Node handler (`src/commands/release/check/handler.ts`, over
 * `buildContext` without `skipRegistryLookup`) and the native printer (`native/cli/src/release/check.rs`, over
 * `release/context.rs`). For every shape the native side accepts it must print what Node prints (stdout, stderr and exit status),
 * and every other shape must be handed to Node before a byte is written (see `workspace-parity-harness.ts` for how both are
 * proved).
 *
 * Unlike `status`, `check` does not skip the registry lookup, so Node runs the configured current-version resolver and the npm
 * OIDC gate of `buildContext`: the binary answers only where neither can do anything (the resolver absent or `disk`, the catalog
 * detection off, no `publish` block, none of `ACTIONS_ID_TOKEN_REQUEST_URL` and `NPM_ID_TOKEN` set), and the cases below put
 * each of those one change away from an answered baseline.
 */

const harness = new Harness(["release", "check"], { branch: "main" });

const answer = (files: Files, args: string[] = [], extra: Record<string, string> = {}, directory = "") => expectAnswerInPlace(harness, files, args, extra, directory);

const handedOver = (files: Files, args: string[] = [], extra: Record<string, string> = {}) => harness.expectDelegation(files, args, extra, true);

/**
 * `handedOver` for a run where Node fails with an error: the message is compared, the stack frames are not (which asynchronous
 * frames Node prints between the two runs varies, e.g. `process.processTicksAndRejections`). The binary must decline without
 * printing or touching a file, and the delegated run must end as Node's own does.
 */
const handedOverToAFailure = (files: Files, args: string[] = [], extra: Record<string, string> = {}) => {
    const withoutFrames = (text: string) => text.replaceAll(/\n\s+at [^\n]*/g, "");
    const [nodeRoot, nativeRoot] = harness.pair(files);
    const node = Harness.outcome(harness.runNode(args, nodeRoot, extra), nodeRoot, true);
    const probe = harness.materialize("native", files);
    const before = Harness.snapshot(probe, true);
    const declined = harness.runNative(args, probe, extra);

    expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
    expect(declined.stdout, "a declined run prints nothing").toBe("");
    expect(Harness.snapshot(probe, true), "a declined run must not touch the files").toStrictEqual(before);

    const native = Harness.outcome(harness.runNative(args, nativeRoot, { ...extra, VIS_FALLBACK_ENTRY: nodeEntry, VIS_NODE: process.execPath }), nativeRoot, true);

    expect({ ...native, stderr: withoutFrames(native.stderr) }).toStrictEqual({ ...node, stderr: withoutFrames(node.stderr) });
};

const withConfig = (release: string, extra: Files = {}) => baseline(extra, config(`defaultManaged: true, ${release}`));

describe.skipIf(!binary || !existsSync(nodeEntry))("release check parity (native vs Node)", () => {
    beforeAll(() => {
        harness.setup("vis-release-check-");
    });

    afterAll(() => {
        harness.teardown();
    });

    // Without `module.registerHooks` Node prints a notice while it loads a script config, and the binary hands such a config to it.
    describe.skipIf(!hasRegisterHooks)("what it answers", () => {
        it("counts the change files and prints a check mark on stdout", () => {
            expect.hasAssertions();

            const result = answer(baseline());

            expect(result.status).toBe(0);
            expect(result.stdout).toBe("1 change file(s) present. ✓\n");
            expect(result.stderr).toBe("");
        });

        it("counts several change files, and leaves the files that are not change files out", () => {
            expect.hasAssertions();

            const files = workspace(CHAIN, {
                ...changes({ "@ws/a": "patch" }, "a.md"),
                ...changes({ c: "minor" }, "b.md"),
                ...changes({ e: "patch" }, "c.md"),
                ".vis/release/README.md": "# Change files\n",
                ".vis/release/notes.txt": "not a change file\n",
            });

            answer(files);
        });

        it("counts a change file whose package is not in the workspace, and one that is `none`", () => {
            expect.hasAssertions();

            answer(workspace(CHAIN, changes({ "@ws/ghost": "major" })));
            answer(workspace(CHAIN, changes({ c: "none" })));
        });

        it("warns on stderr and exits 0 when there are no change files", () => {
            expect.hasAssertions();

            const result = answer(workspace(CHAIN));

            expect(result.status).toBe(0);
            expect(result.stdout).toBe("");
            expect(result.stderr).toBe("No change files present. PR will not produce a release.\n");
        });

        it("warns when the change directory does not exist or holds only other files", () => {
            expect.hasAssertions();

            answer(workspace(CHAIN, { ".vis/release/README.md": "# nothing\n" }));
            answer(workspace(CHAIN, {}, PIN, null));
        });

        it("takes a single `--no-fail`, which changes nothing without `--strict`", () => {
            expect.hasAssertions();

            answer(baseline(), ["--no-fail"]);
            answer(workspace(CHAIN), ["--no-fail"]);
        });

        it("reads the change files of a `changesDir` written in other ways", () => {
            expect.hasAssertions();

            for (const dir of ["./changes/", "changes/../changes", "changes//"]) {
                answer(workspace(CHAIN, { "changes/x.md": change({ "@ws/a": "minor" }) }, PIN, config(`defaultManaged: true, changesDir: ${JSON.stringify(dir)}`)));
            }
        });

        it("works from a directory below the workspace root, and with no repository at all", () => {
            expect.hasAssertions();

            answer(baseline(), [], {}, "packages/a");

            harness.branch = undefined;

            try {
                answer(baseline());
            } finally {
                harness.branch = "main";
            }
        });

        it("prints the notice of an unacknowledged release block before the warning, and not under VIS_RELEASE_SUPPRESS_UNSTABLE", () => {
            expect.hasAssertions();

            const files = workspace(CHAIN, {}, PIN, "export default { release: { defaultManaged: true } };\n");

            expect(answer(files).stderr).toMatch(/^\[vis release\] .*flagged unstable[^\n]*\nNo change files present/);
            expect(answer(files, [], { VIS_RELEASE_SUPPRESS_UNSTABLE: "1" }).stderr).toBe("No change files present. PR will not produce a release.\n");
            expect(answer(baseline({}, "export default { release: { defaultManaged: true } };\n")).stderr).toContain("flagged unstable");
        });

        it("reads a release block whose Node-only keys hold the values that are inert for `check`", () => {
            expect.hasAssertions();

            for (const release of [
                'currentVersionResolver: "disk"',
                "detectCatalogChanges: false",
                "publish: {}",
                "plugins: []",
                "packages: {}",
                "cargo: { discover: false }",
                'notifications: {}, successWalk: false, signing: "none", pushRetries: 3, access: "public"',
                // `baseBranch` and `changedFilePatterns` are read by `--strict` only.
                'baseBranch: "develop", changedFilePatterns: ["src/**"]',
                'channels: { main: { tag: "latest" }, next: { tag: "next", prerelease: "next" } }',
            ]) {
                answer(withConfig(release));
            }

            answer(baseline({}, "export default {};\n"));
            answer(baseline({}, "export default { release: false };\n"));
            answer(workspace(CHAIN, changes({ "@ws/a": "major" }), PIN, null));
        });

        it("prints the same with the static npm token set, which never makes `npmUsesOidc` true on its own", () => {
            expect.hasAssertions();

            answer(baseline(), [], { NPM_TOKEN: "secret" });
            answer(workspace(CHAIN), [], { NPM_TOKEN: "secret" });
        });

        it("prints the same on a channel branch and with the channel's pre-release plan", () => {
            expect.hasAssertions();

            const release = 'channels: { "feature/*": { tag: "one", prerelease: "one" }, main: { tag: "latest" } }';

            for (const branch of ["main", "feature/x", "other"]) {
                harness.branch = branch;

                try {
                    answer(withConfig(release));
                } finally {
                    harness.branch = "main";
                }
            }
        });

        it.each([{ COLUMNS: "10" }, { COLUMNS: "40" }, { COLUMNS: "200" }, { COLUMNS: "wide" }, ...COLOUR_ENVIRONMENTS])("prints the same lines in the environment %j", (environment: Record<string, string>) => {
            expect.hasAssertions();

            answer(baseline(), [], environment);
            answer(workspace(CHAIN), [], environment);
        });
    });

    describe("what it hands to Node before printing", () => {
        it.each([
            ["--strict", ["--strict"]],
            ["--strict with --no-fail", ["--strict", "--no-fail"]],
            ["--no-fail with --strict", ["--no-fail", "--strict"]],
            ["--strict=true", ["--strict=true"]],
            ["--print-config", ["--print-config"]],
            ["--print-config=debug", ["--print-config=debug"]],
            ["--hook pre-commit", ["--hook", "pre-commit"]],
            ["--hook=pre-push", ["--hook=pre-push"]],
            ["a repeated --no-fail", ["--no-fail", "--no-fail"]],
            ["--fail", ["--fail"]],
            ["an unknown flag", ["--bogus"]],
            ["a positional argument", ["extra"]],
            ["a colour flag", ["--color"]],
            ["a no-colour flag", ["--no-color"]],
        ])("%s", (_label: string, flags: string[]) => {
            expect.hasAssertions();

            handedOver(baseline(), flags);
            handedOver(workspace(CHAIN), flags);
        });

        it("a resolver that asks git or the registry, set for the workspace or for one package", () => {
            expect.hasAssertions();

            for (const resolver of ["git-tag", "registry"]) {
                handedOver(withConfig(`currentVersionResolver: "${resolver}"`));
                handedOver(baseline({ "packages/n/package.json": manifest("n", "1.0.0", { "vis-release": { currentVersionResolver: resolver } }) }));
            }

            handedOver(withConfig("currentVersionResolver: 1"));
        });

        it("a catalog the plan would read", () => {
            expect.hasAssertions();

            handedOver(withConfig("detectCatalogChanges: true"));
            handedOver(withConfig("detectCatalogChanges: 1"));
        });

        it("a `publish` block, whatever it holds, since the OIDC decision reads it", () => {
            expect.hasAssertions();

            for (const publish of ["{ preferStaticToken: true }", "{ preferStaticToken: false }", '{ publishStrategy: "native" }', '{ publishStrategy: "npm" }', '{ access: "public" }']) {
                handedOver(withConfig(`publish: ${publish}`));
                handedOverToAFailure(withConfig(`publish: ${publish}`), [], { NPM_TOKEN: "secret", ACTIONS_ID_TOKEN_REQUEST_URL: "https://token.example.test/" });
            }
        });

        it.each([
            ["ACTIONS_ID_TOKEN_REQUEST_URL", { ACTIONS_ID_TOKEN_REQUEST_URL: "https://token.example.test/" }],
            ["ACTIONS_ID_TOKEN_REQUEST_URL and the request token", { ACTIONS_ID_TOKEN_REQUEST_URL: "https://token.example.test/", ACTIONS_ID_TOKEN_REQUEST_TOKEN: "t" }],
            ["ACTIONS_ID_TOKEN_REQUEST_URL with NPM_TOKEN", { ACTIONS_ID_TOKEN_REQUEST_URL: "https://token.example.test/", NPM_TOKEN: "secret" }],
            ["ACTIONS_ID_TOKEN_REQUEST_URL, empty", { ACTIONS_ID_TOKEN_REQUEST_URL: "" }],
            ["NPM_ID_TOKEN", { NPM_ID_TOKEN: "id-token" }],
            ["NPM_ID_TOKEN with NPM_TOKEN", { NPM_ID_TOKEN: "id-token", NPM_TOKEN: "secret" }],
            ["NPM_ID_TOKEN, empty", { NPM_ID_TOKEN: "" }],
            ["both variables", { ACTIONS_ID_TOKEN_REQUEST_URL: "https://token.example.test/", NPM_ID_TOKEN: "id-token" }],
        ])("an OIDC variable: %s", (_label: string, environment: Record<string, string>) => {
            expect.hasAssertions();

            // With a change file the plan holds releases published through npm, so Node asks `npm --version` and may fail.
            handedOverToAFailure(baseline(), [], environment);
            handedOverToAFailure(workspace(CHAIN), [], environment);
            handedOverToAFailure(baseline(), ["--no-fail"], environment);
        });

        it("an unreadable plan Node reports as an error", () => {
            expect.hasAssertions();

            handedOver(workspace(CHAIN, { ".vis/release/bad.md": "---\n\"@ws/a\": huge\n---\n" }));
            handedOver(workspace({ ...CHAIN, a: manifest("@ws/a", "one") }, changes({ "@ws/a": "major" })));
        });

        it.each(DELEGATED_COLOUR_ENVIRONMENTS.map((environment) => [JSON.stringify(environment), environment] as const))("the colour environment %s", (_name, environment) => {
            expect.hasAssertions();

            handedOver(baseline(), [], environment);
        });

        it("an output setting Node traces", () => {
            expect.hasAssertions();

            for (const extra of [{ NODE_ENV: "test" }, { DEBUG: "vis" }, { PAIL_LOG_LEVEL: "debug" }, { CEREBRO_OUTPUT_LEVEL: "16" }]) {
                handedOver(baseline(), [], extra);
            }
        });
    });

    // eslint-disable-next-line vitest/require-hook -- registers the hand-over rows the plan commands share
    defineContextHandOvers(harness, [], { channel: false });
});
