/* eslint-disable perfectionist/sort-objects -- the key order of the fixtures is what the tests are about */
import { existsSync } from "node:fs";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS, DELEGATED_COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Files } from "./release-parity-fixtures";
import { baseline, CHAIN, changes, config, defineContextHandOvers, expectAnswerInPlace, hasRegisterHooks, manifest, PIN, workspace } from "./release-parity-fixtures";
import { binary, Harness, json, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis release status` without `--json` (and with `--bump` and `--filter`) exists twice: the Node handler
 * (`src/commands/release/status/handler.ts`, `logger.info` and `logger.warn` lines through pail) and the native printer
 * (`native/cli/src/release/status.rs`, `render_human`, over `release/context.rs`). For every shape the native side accepts it must
 * print what Node prints (stdout, stderr and exit status) in every colour and width environment, and every other shape must be
 * handed to Node before a byte is written (see `workspace-parity-harness.ts` for how both are proved).
 *
 * The handler prints through the toolbox logger, and what a non-terminal run writes is the plain message and a line break on
 * `stdout` (`info`) or `stderr` (`warn`): no header, no colour and no wrapping, in every environment below (the handler is not
 * the pail layout the other native ports reproduce). The environments are here to prove exactly that.
 */

const harness = new Harness(["release", "status"], { branch: "main" });

const answer = (files: Files, args: string[] = [], extra: Record<string, string> = {}, directory = "") => expectAnswerInPlace(harness, files, args, extra, directory);

const handedOver = (files: Files, args: string[] = [], extra: Record<string, string> = {}) => harness.expectDelegation(files, args, extra, true);

const channels = (first: string, second: string) => `defaultManaged: true, channels: { ${first}: { tag: "one", prerelease: "one" }, ${second}: { tag: "two", prerelease: "two" }, main: { tag: "latest" } }`;

/** Every kind of line: a major, a minor and patches by cascade, group and dependency, plus a warning (a change file naming a package the workspace lacks). */
const everything = (): Files =>
    workspace(CHAIN, changes({ "@ws/a": "major", e: "minor", "@ws/ghost": "patch" }), PIN, config('defaultManaged: true, fixed: [["@ws/a", "d"]]'));

/** The same, with a long package name so a line wraps at a narrow width. */
const longNames = (): Files => {
    const long = `@ws/${"a-very-long-package-name-".repeat(3)}x`;

    return workspace({ ...CHAIN, l: manifest(long, "10.20.30", { dependencies: { "@ws/a": "^1.0.0" } }) }, changes({ "@ws/a": "major", [long]: "patch" }));
};

describe.skipIf(!binary || !existsSync(nodeEntry))("release status (human) parity (native vs Node)", () => {
    beforeAll(() => {
        harness.setup("vis-release-status-human-");
    });

    afterAll(() => {
        harness.teardown();
    });

    // Without `module.registerHooks` Node prints a notice while it loads a script config, and the binary hands such a config to it.
    describe.skipIf(!hasRegisterHooks)("what it answers", () => {
        it("prints the count, the releases grouped by level and the flags", () => {
            expect.hasAssertions();

            const result = answer(baseline());

            expect(result.status).toBe(0);
            expect(result.stdout).toContain("package(s) pending release:");
            expect(result.stdout).toContain("MAJOR:");
            expect(result.stdout).toContain("→");
        });

        it("prints every kind of release line and a warning on stderr", () => {
            expect.hasAssertions();

            const result = answer(everything());

            expect(result.stdout).toContain("MINOR:");
            expect(result.stdout).toContain("PATCH:");
            expect(result.stdout).toMatch(/\[(cascade|group|dep-bump)/);
            expect(result.stderr).toContain("warning(s):");
        });

        it("prints `No pending releases.` and exits 1 on an empty plan", () => {
            expect.hasAssertions();

            const result = answer(workspace(CHAIN));

            expect(result.status).toBe(1);
            expect(result.stdout).toContain("No pending releases.");
            expect(result.stderr).toBe("");
        });

        it("prints the warnings after `No pending releases.` on an empty plan", () => {
            expect.hasAssertions();

            const result = answer(workspace(CHAIN, changes({ "@ws/ghost": "major" })));

            expect(result.status).toBe(1);
            expect(result.stdout).toContain("No pending releases.");
            expect(result.stderr).toContain("1 warning(s):");
        });

        it("prints a plan with a fixed group, a linked group and dev dependency bumps", () => {
            expect.hasAssertions();

            const files = workspace(CHAIN, changes({ "@ws/a": "minor", e: "patch" }), PIN, config('defaultManaged: true, fixed: [["@ws/a", "@ws/b"]], linked: [["c", "d"]], bumpDevDependencies: true'));

            answer(files);
        });

        it("keeps the lines of every kind of reason", () => {
            expect.hasAssertions();

            const files = (release: string) => workspace(CHAIN, changes({ "@ws/a": "major", e: "patch" }), PIN, config(`defaultManaged: true, ${release}`));

            for (const release of [
                'fixed: [["@ws/a", "e"]]',
                'linked: [["@ws/*", "c"]]',
                'updateInternalDependencies: "patch"',
                'updateInternalDependencies: "minor"',
                'dependencyBumpRules: { dependencies: { trigger: "minor", bumpAs: "minor" }, peerDependencies: false }',
                "bumpDevDependencies: true",
            ]) {
                answer(files(release));
            }
        });

        it("prints a level that has no release only when something is in it, and counts a `none` release", () => {
            expect.hasAssertions();

            // A change file with `none` is in the plan but not in a group; the count includes it.
            answer(workspace(CHAIN, changes({ "@ws/a": "patch", c: "none" })));
            answer(workspace(CHAIN, changes({ c: "none" })));
        });

        it.each([
            [["--bump", "major"]],
            [["--bump", "minor,patch"]],
            [["--bump=patch"]],
            [["--bump", " major , huge"]],
            [["--bump", "huge"]],
            [["--bump", "none"]],
            [["--bump", ",,"]],
        ])("filters by bump level with %j", (flags: string[]) => {
            expect.hasAssertions();

            answer(everything(), flags);
            answer(baseline(), flags);
        });

        it.each([
            [["--filter", "@ws/*"]],
            [["--filter=@ws/?"]],
            [["--filter", "{@ws/a,d}"]],
            [["--filter", "[cd]"]],
            [["--filter", "+(@ws/a)"]],
            [["--filter", "nothing-matches"]],
            [["--bump", "major", "--filter", "@ws/*"]],
            [["--filter", "d", "--bump", "patch"]],
        ])("filters by name glob with %j", (flags: string[]) => {
            expect.hasAssertions();

            answer(everything(), flags);
            answer(baseline(), flags);
        });

        it("exits 1 and keeps the warnings when the filters leave nothing", () => {
            expect.hasAssertions();

            const result = answer(everything(), ["--filter", "nothing-matches"]);

            expect(result.status).toBe(1);
            expect(result.stdout).toContain("No pending releases.");
            expect(result.stderr).toContain("warning(s):");
        });

        it("prints the notice of an unacknowledged release block before the warning lines on stderr", () => {
            expect.hasAssertions();

            const files = workspace(CHAIN, changes({ "@ws/a": "major", "@ws/ghost": "patch" }), PIN, "export default { release: { defaultManaged: true } };\n");
            const result = answer(files);

            expect(result.stderr.startsWith("[vis release]")).toBe(true);
            expect(result.stderr).toContain("warning(s):");
            expect(answer(files, [], { VIS_RELEASE_SUPPRESS_UNSTABLE: "1" }).stderr.startsWith("[vis release]")).toBe(false);
        });

        it("prints the channel line with and without a prerelease, for every mode", () => {
            expect.hasAssertions();

            const modes = [
                'main: { tag: "latest" }',
                'main: { tag: "latest", mode: "version-pr" }',
                'main: { tag: "next", prerelease: "rc" }',
                '"*": { tag: "branch-name", range: "match", prerelease: "pre" }',
            ];

            for (const channel of modes) {
                answer(baseline({}, config(`defaultManaged: true, channels: { ${channel} }`)));
            }

            answer(baseline({}, config(`defaultManaged: true, channels: { main: { tag: "latest" } }`)), ["--channel", "main"]);
            answer(baseline({}, config(`defaultManaged: true, channels: { next: { tag: "next", prerelease: "next" } }`)), ["--channel=next"]);
        });

        it("prints the channel the real branch selects and the overlap warning", () => {
            expect.hasAssertions();

            for (const branch of ["main", "next", "feature/x", "release/1.x"]) {
                harness.branch = branch;

                try {
                    for (const release of [channels('"feature/*"', '"*/x"'), channels('"*/x"', '"feature/*"'), channels("next", '"release/*"')]) {
                        answer(baseline({}, config(release)));
                    }
                } finally {
                    harness.branch = "main";
                }
            }
        });

        it("prints the pre-mode warnings", () => {
            expect.hasAssertions();

            const pre = (mode: string) => workspace(CHAIN, { ...changes({ "@ws/a": "minor" }), ".vis/release/pre.json": json({ version: 1, mode, tag: "beta", initialVersions: {}, changesets: [], enteredAt: "2026-01-01T00:00:00Z" }) });

            expect(answer(pre("pre")).stderr).toContain("1 warning(s):");
            expect(answer(pre("exit-pending")).stderr).toContain("1 warning(s):");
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

        it("prints a package whose version has a prerelease and a long name", () => {
            expect.hasAssertions();

            answer(workspace({ ...CHAIN, a: manifest("@ws/a", "1.0.0-beta.3") }, changes({ "@ws/a": "minor" })));
            answer(longNames());
        });

        it("prints the same lines at every width, a long one included, and at widths no pail layout takes", () => {
            expect.hasAssertions();

            for (const columns of ["10", "39", "40", "41", "47", "60", "80", "100", "200", "wide", ""]) {
                answer(longNames(), [], { COLUMNS: columns, LINES: "30" });
                answer(everything(), [], { COLUMNS: columns });
                answer(everything(), [], { COLUMNS: columns, TERM: "xterm-256color-w" });
            }
        });

        it.each(COLOUR_ENVIRONMENTS.map((environment) => [JSON.stringify(environment), environment] as const))("prints the same lines in the colour environment %s", (_name, environment) => {
            expect.hasAssertions();

            answer(everything(), [], environment);
            answer(workspace(CHAIN, changes({ "@ws/ghost": "major" })), [], environment);
        });
    });

    describe("what it hands to Node before printing", () => {
        it.each([
            ["--print-config", ["--print-config"]],
            ["--print-config=debug", ["--print-config=debug"]],
            ["--json and --print-config", ["--json", "--print-config"]],
            ["a repeated --json", ["--json", "--json"]],
            ["a repeated --bump", ["--bump", "major", "--bump", "minor"]],
            ["a repeated --filter", ["--filter", "a", "--filter", "b"]],
            ["a --bump with no value", ["--bump"]],
            ["a --filter with no value", ["--filter"]],
            ["a --channel with no value", ["--channel"]],
            ["a --bump that looks like a flag", ["--bump", "--filter"]],
            ["an unknown flag", ["--bogus"]],
            ["a positional argument", ["extra"]],
            ["a --filter outside the supported glob subset", ["--filter", "**"]],
            ["a negated --filter", ["--filter", "!@ws/*"]],
            ["a --filter with a range", ["--filter", "{1..3}"]],
        ])("%s", (_label: string, flags: string[]) => {
            expect.hasAssertions();

            handedOver(baseline(), flags);
        });

        it("a filter outside the subset, also over an empty plan", () => {
            expect.hasAssertions();

            handedOver(workspace(CHAIN), ["--filter", "**"]);
        });

        it("a line with a character the plain output is not proved for", () => {
            expect.hasAssertions();

            // The channel tag is printed in a line of its own; the arrow, the em dash and the check mark are the only symbols proved.
            handedOver(baseline({}, config('defaultManaged: true, channels: { main: { tag: "café" } }')));
            // An empty prerelease is not one the engine reproduces, so the channel line never prints `(preid: )`.
            handedOver(baseline({}, config('defaultManaged: true, channels: { main: { tag: "next", prerelease: "" } }')));
            handedOver(baseline({}, config(String.raw`defaultManaged: true, channels: { main: { tag: "tab\tname" } }`)));
        });

        it.each([
            ["a colour flag", ["--color"], {}],
            ["a no-colour flag", ["--no-color"], {}],
            ["the colour variables the runtime warns about", [], { FORCE_COLOR: "1", NO_COLOR: "1" }],
        ])("%s", (_label: string, flags: string[], extra: Record<string, string>) => {
            expect.hasAssertions();

            handedOver(baseline(), flags, extra);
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
    defineContextHandOvers(harness, [], { channel: true });
});
