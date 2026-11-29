/* eslint-disable perfectionist/sort-objects -- the key order of the fixtures is what the tests are about */
import { existsSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import type { Files } from "./release-parity-fixtures";
import { baseline, CHAIN, changes, config, defineContextHandOvers, expectAnswerInPlace, hasRegisterHooks, PIN, workspace } from "./release-parity-fixtures";
import { binary, Harness, json, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis release ci plan` exists twice: the Node handler (`src/commands/release/ci/plan/handler.ts`, over `buildContext`) and the
 * native printer (`native/cli/src/release/ci_plan.rs`, over `release/context.rs`). Besides the document on stdout it appends three
 * blocks to the file `$GITHUB_OUTPUT` names, and that file is part of the comparison: the fixture tree is snapshotted byte for byte
 * after each side, and both sides run in the same directory (`expectParityInPlace`), so the file the variable names, which lies in
 * the fixture, is the very same path. A shape the binary cannot answer exactly must be handed to Node before it prints or appends
 * a byte: an append that happened and then a hand-over would make Node append a second time.
 */

const harness = new Harness(["release", "ci", "plan"], { branch: "main" });

/** `$GITHUB_OUTPUT` naming a file at `name` inside the workspace root. */
const outputIn = (name: string) => (root: string): Record<string, string> => {
    return { GITHUB_OUTPUT: join(root, name) };
};

const answer = (files: Files, extra: Record<string, string> | ((root: string) => Record<string, string>) = {}, directory = "") => expectAnswerInPlace(harness, files, [], extra, directory);

const handedOver = (files: Files, args: string[] = [], extra: Record<string, string> = {}) => harness.expectDelegation(files, args, extra, true);

const OUTPUT = "github-output.txt";

const document = (stdout: string) => JSON.parse(stdout) as { channel?: string; mode: string; packages: string[]; plan: Record<string, unknown>[]; prerelease?: string; warnings: string[] };

describe.skipIf(!binary || !existsSync(nodeEntry))("release ci plan parity (native vs Node)", () => {
    beforeAll(() => {
        harness.setup("vis-release-ci-plan-");
    });

    afterAll(() => {
        harness.teardown();
    });

    // Without `module.registerHooks` Node prints a notice while it loads a script config, and the binary hands such a config to it.
    describe.skipIf(!hasRegisterHooks)("what it answers", () => {
        it("prints the plan and touches no file when $GITHUB_OUTPUT is unset", () => {
            expect.hasAssertions();

            const result = answer(baseline());
            const parsed = document(result.stdout);

            expect(Object.keys(parsed)).toStrictEqual(["mode", "packages", "plan", "warnings"]);
            expect(parsed.mode).toBe("publish");
            expect(parsed.packages).toStrictEqual(["@ws/a", "@ws/b", "d"]);
            expect(Object.keys(parsed.plan[0] ?? {})).toStrictEqual(["isCascadeBump", "isDependencyBump", "isGroupBump", "name", "newVersion", "oldVersion", "type"]);
            expect(result.status).toBe(0);
        });

        it("writes the three blocks to a fresh file", () => {
            expect.hasAssertions();

            const result = answer(baseline(), outputIn(OUTPUT));
            const written = readFileSync(join(result.root, OUTPUT), "utf8");

            expect(written.startsWith("mode=publish\npackages=@ws/a,@ws/b,d\njson<<__VIS_RELEASE_EOF__\n{")).toBe(true);
            expect(written.endsWith("}\n__VIS_RELEASE_EOF__\n")).toBe(true);
            // The block is the compact form of the document printed on stdout.
            expect(written).toContain(`\n${JSON.stringify(JSON.parse(result.stdout))}\n`);
        });

        it("appends to a file with content and does not overwrite it", () => {
            expect.hasAssertions();

            const result = answer(baseline({ [OUTPUT]: "earlier=1\n" }), outputIn(OUTPUT));
            const written = readFileSync(join(result.root, OUTPUT), "utf8");

            expect(written.startsWith("earlier=1\nmode=publish\n")).toBe(true);
        });

        it("appends right after existing content that has no trailing newline, as Node does", () => {
            expect.hasAssertions();

            const result = answer(baseline({ [OUTPUT]: "earlier=1" }), outputIn(OUTPUT));

            expect(readFileSync(join(result.root, OUTPUT), "utf8").startsWith("earlier=1mode=publish\n")).toBe(true);
        });

        it("appends to a file that is empty, and to one in a directory that exists", () => {
            expect.hasAssertions();

            answer(baseline({ [OUTPUT]: "" }), outputIn(OUTPUT));
            answer(baseline({ "out/keep.txt": "x" }), outputIn("out/github-output.txt"));
        });

        it("treats an empty $GITHUB_OUTPUT as unset", () => {
            expect.hasAssertions();

            const result = answer(baseline(), { GITHUB_OUTPUT: "" });

            expect(existsSync(join(result.root, OUTPUT))).toBe(false);
        });

        it("writes `mode=nothing`, an empty package list and exits 0 for an empty plan", () => {
            expect.hasAssertions();

            const result = answer(workspace(CHAIN), outputIn(OUTPUT));
            const written = readFileSync(join(result.root, OUTPUT), "utf8");

            expect(result.status).toBe(0);
            expect(document(result.stdout)).toStrictEqual({ mode: "nothing", packages: [], plan: [], warnings: [] });
            expect(written.startsWith("mode=nothing\npackages=\njson<<__VIS_RELEASE_EOF__\n")).toBe(true);
        });

        it("names the channel, its prerelease and a version-pr mode", () => {
            expect.hasAssertions();

            const release = 'defaultManaged: true, channels: { main: { tag: "latest", mode: "version-pr" }, next: { tag: "next", prerelease: "next" }, "feature/*": { tag: "branch-name", prerelease: "feat" } }';
            const files = baseline({}, config(release));
            const documents: Record<string, ReturnType<typeof document>> = {};

            for (const branch of ["main", "next", "feature/x", "other"]) {
                harness.branch = branch;

                try {
                    documents[branch] = document(answer(files, outputIn(OUTPUT)).stdout);
                } finally {
                    harness.branch = "main";
                }
            }

            expect(documents["main"]).toMatchObject({ channel: "latest", mode: "version-pr" });
            expect(documents["next"]).toMatchObject({ channel: "next", mode: "publish", prerelease: "next" });
            expect(documents["feature/x"]).toMatchObject({ channel: "feature-x", prerelease: "feat" });
            expect(Object.keys(documents["other"] ?? {})).toStrictEqual(["mode", "packages", "plan", "warnings"]);
        });

        it("prints the channel overlap and the pre-mode warnings", () => {
            expect.hasAssertions();

            harness.branch = "feature/x";

            try {
                const files = baseline({ ".vis/release/pre.json": json({ version: 1, mode: "pre", tag: "beta" }) }, config('defaultManaged: true, channels: { "feature/*": { tag: "one", prerelease: "one" }, "*/x": { tag: "two" } }'));
                const parsed = document(answer(files, outputIn(OUTPUT)).stdout);

                expect(parsed.warnings).toHaveLength(2);
                expect(parsed.prerelease).toBe("one");
            } finally {
                harness.branch = "main";
            }
        });

        it("names a package the workspace does not have in a warning", () => {
            expect.hasAssertions();

            const result = answer(workspace(CHAIN, changes({ "@ws/a": "patch", "@ws/ghost": "major" })), outputIn(OUTPUT));

            expect(document(result.stdout).warnings.length).toBeGreaterThan(0);
        });

        it("leaves the channel out when there is no repository to ask", () => {
            expect.hasAssertions();

            harness.branch = undefined;

            try {
                answer(baseline({}, config('defaultManaged: true, channels: { main: { tag: "latest" } }')), outputIn(OUTPUT));
            } finally {
                harness.branch = "main";
            }
        });

        it("reads fixed and linked groups and the dependency rules like the other plan commands", () => {
            expect.hasAssertions();

            const files = (release: string) => workspace(CHAIN, changes({ "@ws/a": "minor", e: "patch" }), PIN, config(`defaultManaged: true, ${release}`));

            for (const release of ['fixed: [["@ws/a", "e"]]', 'linked: [["@ws/*", "c"]]', 'updateInternalDependencies: "patch"', "bumpDevDependencies: true"]) {
                answer(files(release), outputIn(OUTPUT));
            }
        });

        it("reads a `release` block whose Node-only keys hold their inert values", () => {
            expect.hasAssertions();

            for (const release of ['detectCatalogChanges: false, currentVersionResolver: "git-tag"', "cargo: { discover: false }", 'publish: { publishStrategy: "native" }, plugins: [], releaseTagPattern: "v{version}"']) {
                answer(baseline({}, config(`defaultManaged: true, ${release}`)), outputIn(OUTPUT));
            }
        });

        it("works from a directory below the workspace root", () => {
            expect.hasAssertions();

            answer(baseline(), outputIn(OUTPUT), "packages/a");
        });

        it("prints the notice of an unacknowledged release block on stderr", () => {
            expect.hasAssertions();

            const files = baseline({}, "export default { release: { defaultManaged: true } };\n");

            expect(answer(files).stderr).toContain("flagged unstable");
            expect(answer(files, { VIS_RELEASE_SUPPRESS_UNSTABLE: "1" }).stderr).toBe("");
        });
    });

    describe("what it hands to Node before printing or appending", () => {
        it.each([
            ["--print-config", ["--print-config"]],
            ["--print-config=debug", ["--print-config=debug"]],
            ["a flag the command does not know", ["--json"]],
            ["a positional argument", ["extra"]],
        ])("%s", (_label: string, args: string[]) => {
            expect.hasAssertions();

            handedOver(baseline(), args);
        });

        it("a $GITHUB_OUTPUT under a directory that does not exist (Node warns)", () => {
            expect.hasAssertions();

            const result = handedOver(baseline(), [], { GITHUB_OUTPUT: "/vis-no-such-directory/nested/output" });

            expect(result.stderr).toContain("Could not write $GITHUB_OUTPUT");
        });

        it("a $GITHUB_OUTPUT that is a directory (Node warns)", () => {
            expect.hasAssertions();

            const result = handedOver(baseline(), [], { GITHUB_OUTPUT: tmpdir() });

            expect(result.stderr).toContain("Could not write $GITHUB_OUTPUT");
        });

        it("a $GITHUB_OUTPUT that is a relative path, which Node resolves against its own working directory", () => {
            expect.hasAssertions();

            handedOver(baseline(), [], { GITHUB_OUTPUT: "relative-output.txt" });
            handedOver(baseline(), [], { GITHUB_OUTPUT: "./nested/relative-output.txt" });
        });
    });

    // eslint-disable-next-line vitest/require-hook -- registers the hand-over rows the plan commands share
    defineContextHandOvers(harness, [], { channel: false });
});
