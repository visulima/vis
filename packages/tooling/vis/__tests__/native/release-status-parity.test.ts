/* eslint-disable perfectionist/sort-objects -- the key order of the fixtures is what the tests are about */
import { existsSync } from "node:fs";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import type { Files } from "./release-parity-fixtures";
import { baseline, CHAIN, change, changes, config, defineContextHandOvers, expectAnswerInPlace, hasRegisterHooks, manifest, PIN, workspace } from "./release-parity-fixtures";
import { binary, Harness, json, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis release status --json` and `vis release plan` exist twice: the Node handlers (`src/commands/release/status/handler.ts` and
 * `plan/handler.ts`, over `buildContext`) and the native printer (`native/cli/src/release/status.rs`, over `release/context.rs`).
 * For every shape the native side accepts it must print what Node prints (stdout, stderr and exit status), and every other shape
 * must be handed to Node before a byte is written (see `workspace-parity-harness.ts` for how both are proved).
 *
 * The document carries absolute paths (`consumedChangeFiles`), so the two sides run in the same directory one after the other
 * (`expectParityInPlace`), and a few cases assert that the literal root is in the output, so no placeholder makes the paths agree.
 * Each fixture is a real git repository (`git init -b main`, one commit), so the branch is the real `git rev-parse`.
 */

const harness = new Harness(["release", "status"], { branch: "main" });
const planHarness = new Harness(["release", "plan"], { branch: "main" });

const answer = (files: Files, args: string[] = ["--json"], extra: Record<string, string> = {}, directory = "") => expectAnswerInPlace(harness, files, args, extra, directory);
const answerPlan = (files: Files, args: string[] = [], extra: Record<string, string> = {}, directory = "") => expectAnswerInPlace(planHarness, files, args, extra, directory);

const handedOver = (files: Files, args: string[] = ["--json"], extra: Record<string, string> = {}) => harness.expectDelegation(files, args, extra, true);
const planHandedOver = (files: Files, args: string[] = [], extra: Record<string, string> = {}) => planHarness.expectDelegation(files, args, extra, true);

const channels = (first: string, second: string) => `defaultManaged: true, channels: { ${first}: { tag: "one", prerelease: "one" }, ${second}: { tag: "two", prerelease: "two" }, main: { tag: "latest" } }`;

const parsed = (stdout: string) => JSON.parse(stdout) as { branch?: string; channel?: Record<string, string>; consumedChangeFiles: string[]; releases: { name: string; reasons: string[]; type: string }[]; warnings: string[] };

describe.skipIf(!binary || !existsSync(nodeEntry))("release status --json and release plan parity (native vs Node)", () => {
    beforeAll(() => {
        harness.setup("vis-release-status-");
        planHarness.setup("vis-release-plan-");
    });

    afterAll(() => {
        harness.teardown();
        planHarness.teardown();
    });

    // Without `module.registerHooks` Node prints a notice while it loads a script config, and the binary hands such a config to it.
    describe.skipIf(!hasRegisterHooks)("what it answers", () => {
        it("prints the branch, the consumed change files with their absolute paths, the releases and the warnings", () => {
            expect.hasAssertions();

            const result = answer(baseline());
            const document = parsed(result.stdout);

            expect(Object.keys(document)).toStrictEqual(["branch", "consumedChangeFiles", "releases", "warnings"]);
            expect(document.branch).toBe("main");
            // The root itself, not a placeholder, is what makes the two sides agree.
            expect(result.stdout).toContain(`"${result.root}/.vis/release/x.md"`);
            expect(document.releases.map((release) => release.name)).toStrictEqual(["@ws/a", "@ws/b", "d"]);
            expect(result.status).toBe(0);
        });

        it("prints the same document for `release plan` as for `status --json`", () => {
            expect.hasAssertions();

            const files = baseline();
            const plan = answerPlan(files);
            const status = answer(files);

            expect(plan.stdout.replaceAll(plan.root, "<ROOT>")).toBe(status.stdout.replaceAll(status.root, "<ROOT>"));
        });

        it("prints an empty plan and exits 1, with the lists empty and no channel", () => {
            expect.hasAssertions();

            const result = answer(workspace(CHAIN));

            expect(result.status).toBe(1);
            expect(parsed(result.stdout)).toStrictEqual({ branch: "main", consumedChangeFiles: [], releases: [], warnings: [] });

            const plan = answerPlan(workspace(CHAIN));

            expect(plan.status).toBe(1);
        });

        it("prints the reasons of a release in the order the plan met them, and the flags", () => {
            expect.hasAssertions();

            const files = workspace(CHAIN, changes({ "@ws/a": "minor", e: "patch" }), PIN, config('defaultManaged: true, fixed: [["@ws/a", "@ws/b"]], linked: [["c", "d"]], bumpDevDependencies: true'));
            const document = parsed(answer(files).stdout);

            expect(document.releases.some((release) => release.reasons.length > 1)).toBe(true);
        });

        it("keeps the key order of the plan for every kind of reason", () => {
            expect.hasAssertions();

            const files = (release: string) => workspace(CHAIN, changes({ "@ws/a": "major", e: "patch" }), PIN, config(`defaultManaged: true, ${release}`));

            for (const release of [
                'fixed: [["@ws/a", "e"]]',
                'linked: [["@ws/*", "c"]]',
                'fixed: [{ packages: ["@ws/*"] }], linked: [["c", "d"]]',
                'updateInternalDependencies: "patch"',
                'updateInternalDependencies: "minor"',
                'dependencyBumpRules: { dependencies: { trigger: "minor", bumpAs: "minor" }, peerDependencies: false }',
                "bumpDevDependencies: true",
                'bumpDevDependencies: ["@ws/a"]',
            ]) {
                answer(files(release));
                answerPlan(files(release));
            }
        });

        it("prints several change files in the order the directory lists them, and leaves the other files out", () => {
            expect.hasAssertions();

            const files = workspace(CHAIN, {
                ".vis/release/b-second.md": change({ "@ws/a": "patch" }),
                ".vis/release/a-first.md": change({ c: "minor" }),
                ".vis/release/README.md": "# Change files\n",
                ".vis/release/notes.txt": "not a change file\n",
            });
            const result = answer(files);

            expect(parsed(result.stdout).consumedChangeFiles).toStrictEqual([`${result.root}/.vis/release/a-first.md`, `${result.root}/.vis/release/b-second.md`]);
        });

        it("prints the path of a `changesDir` written with dots and a trailing slash like Node resolves it", () => {
            expect.hasAssertions();

            for (const dir of ["./changes/", "changes/../changes", "changes//"]) {
                const files = workspace(CHAIN, { "changes/x.md": change({ "@ws/a": "minor" }) }, PIN, config(`defaultManaged: true, changesDir: ${JSON.stringify(dir)}`));
                const result = answer(files);

                expect(parsed(result.stdout).consumedChangeFiles).toStrictEqual([`${result.root}/changes/x.md`]);

                answerPlan(files);
            }
        });

        it("works from a directory below the workspace root", () => {
            expect.hasAssertions();

            const result = answer(baseline(), ["--json"], {}, "packages/a");

            expect(result.stdout).toContain(`"${result.root}/.vis/release/x.md"`);

            answerPlan(baseline(), [], {}, "packages/b");
        });

        it("names a package the workspace does not have in a warning, and keeps the warnings whole under the filters", () => {
            expect.hasAssertions();

            const files = workspace(CHAIN, changes({ "@ws/a": "patch", "@ws/ghost": "major" }));
            const result = answer(files);

            expect(parsed(result.stdout).warnings.length).toBeGreaterThan(0);

            const filtered = answer(files, ["--json", "--filter", "nothing-matches"]);

            expect(filtered.status).toBe(1);
            expect(parsed(filtered.stdout).warnings).toStrictEqual(parsed(result.stdout).warnings);
        });

        it.each([
            [["--json", "--bump", "major"]],
            [["--json", "--bump", "minor,patch"]],
            [["--json", "--bump=patch"]],
            [["--json", "--bump", " major , huge"]],
            [["--json", "--bump", "huge"]],
            [["--json", "--bump", "none"]],
            [["--json", "--bump", ",,"]],
            [["--bump", "major", "--json"]],
        ])("filters by bump level with %j", (flags: string[]) => {
            expect.hasAssertions();

            answer(baseline(), flags);
        });

        it.each([
            [["--json", "--filter", "@ws/*"]],
            [["--json", "--filter=@ws/?"]],
            [["--json", "--filter", "{@ws/a,d}"]],
            [["--json", "--filter", "[cd]"]],
            [["--json", "--filter", "nothing-matches"]],
            [["--json", "--bump", "major", "--filter", "@ws/*"]],
            [["--json", "--bump", "patch", "--filter", "d"]],
        ])("filters by name glob with %j", (flags: string[]) => {
            expect.hasAssertions();

            answer(baseline(), flags);
        });

        it.each([[["--filter", "@ws/*"]], [["--filter=d"]], [["--filter", "nothing-matches"]]])("takes `--filter` on plan with %j", (flags: string[]) => {
            expect.hasAssertions();

            answerPlan(baseline(), flags);
        });

        it("a filter that leaves nothing exits 1 after printing the whole document", () => {
            expect.hasAssertions();

            const result = answer(baseline(), ["--json", "--bump", "none"]);

            expect(result.status).toBe(1);
            expect(parsed(result.stdout).releases).toStrictEqual([]);
            expect(parsed(result.stdout).consumedChangeFiles).toHaveLength(1);
        });

        it("prints the notice of an unacknowledged release block on stderr, and not under VIS_RELEASE_SUPPRESS_UNSTABLE", () => {
            expect.hasAssertions();

            const files = baseline({}, "export default { release: { defaultManaged: true } };\n");

            expect(answer(files).stderr).toContain("flagged unstable");
            expect(answer(files, ["--json"], { VIS_RELEASE_SUPPRESS_UNSTABLE: "1" }).stderr).toBe("");
            expect(answerPlan(files).stderr).toContain("flagged unstable");
        });

        it("prints the channel the real branch selects, the first glob of the file winning", () => {
            expect.hasAssertions();

            const files = (release: string) => baseline({}, config(release));

            for (const branch of ["main", "next", "feature/x", "release/1.x"]) {
                harness.branch = branch;
                planHarness.branch = branch;

                try {
                    for (const release of [channels('"feature/*"', '"*/x"'), channels('"*/x"', '"feature/*"'), channels("next", '"release/*"')]) {
                        answer(files(release));
                        answerPlan(files(release));
                    }
                } finally {
                    harness.branch = "main";
                    planHarness.branch = "main";
                }
            }
        });

        it("prints the channel of the matching branch with its prerelease and versions", () => {
            expect.hasAssertions();

            harness.branch = "feature/x";

            try {
                const result = answer(baseline({}, config(channels('"feature/*"', '"*/x"'))));
                const document = parsed(result.stdout);

                expect(document.channel).toStrictEqual({ mode: "auto-publish", prerelease: "one", tag: "one" });
                expect(result.stdout).toContain("-one.0");
            } finally {
                harness.branch = "main";
            }
        });

        it("prints the overlap of two channels that match as a warning", () => {
            expect.hasAssertions();

            harness.branch = "feature/x";

            try {
                const result = answer(baseline({}, config(channels('"feature/*"', '"*/x"'))));

                expect(parsed(result.stdout).warnings.join("\n")).toContain('Branch "feature/x" matches multiple channel patterns');
            } finally {
                harness.branch = "main";
            }
        });

        it("prints a channel with a mode, a range and a branch-name tag", () => {
            expect.hasAssertions();

            const release = 'defaultManaged: true, channels: { main: { tag: "latest", mode: "version-pr" }, "release/*": { tag: "branch-name", range: "match", prerelease: "rc" } }';

            for (const branch of ["main", "release/1.x", "other"]) {
                harness.branch = branch;

                try {
                    answer(baseline({}, config(release)));
                } finally {
                    harness.branch = "main";
                }
            }
        });

        it("takes the branch from --channel instead of git, and leaves it out with no repository at all", () => {
            expect.hasAssertions();

            const files = baseline({}, config('defaultManaged: true, channels: { next: { tag: "next", prerelease: "next" } }'));

            expect(parsed(answer(files, ["--json", "--channel", "next"]).stdout).branch).toBe("next");

            answer(files, ["--json", "--channel=main"]);
            answerPlan(files, ["--channel", "next"]);

            harness.branch = undefined;
            planHarness.branch = undefined;

            try {
                expect(Object.keys(parsed(answer(files).stdout))).toStrictEqual(["consumedChangeFiles", "releases", "warnings"]);

                answer(files, ["--json", "--channel", "next"]);
                answerPlan(files);
            } finally {
                harness.branch = "main";
                planHarness.branch = "main";
            }
        });

        it("escapes a branch name like JSON.stringify does", () => {
            expect.hasAssertions();

            for (const branch of ['we"ird', String.raw`back\slash`, "tab\tname", "quote'd and spaced"]) {
                answer(baseline(), ["--json", "--channel", branch]);
            }
        });

        it("reads `pre.json`: a pre-release tag, an exit that waits, and the warning that says so", () => {
            expect.hasAssertions();

            const pre = (mode: string) => workspace(CHAIN, { ...changes({ "@ws/a": "minor" }), ".vis/release/pre.json": json({ version: 1, mode, tag: "beta", initialVersions: {}, changesets: [], enteredAt: "2026-01-01T00:00:00Z" }) });
            const active = parsed(answer(pre("pre")).stdout);
            const waiting = parsed(answer(pre("exit-pending")).stdout);

            expect(active.warnings.join("\n")).toContain("Pre-mode is ACTIVE");
            expect(waiting.warnings.join("\n")).toContain("Pre-mode is EXIT-PENDING");
        });

        it("prints the pre-mode warning and then the channel overlap warning", () => {
            expect.hasAssertions();

            harness.branch = "feature/x";

            try {
                const files = baseline({ ".vis/release/pre.json": json({ version: 1, mode: "pre", tag: "beta" }) }, config(channels('"feature/*"', '"*/x"')));
                const { warnings } = parsed(answer(files).stdout);

                expect(warnings.findIndex((text) => text.startsWith("Pre-mode"))).toBeLessThan(warnings.findIndex((text) => text.startsWith("Branch")));
            } finally {
                harness.branch = "main";
            }
        });

        it("bumps by the level, and demotes a major below 1.0.0 only when asked", () => {
            expect.hasAssertions();

            const packages = { a: manifest("a", "0.3.0"), b: manifest("b", "0.3.0"), c: manifest("c", "1.0.0"), d: manifest("d", "0.0.5") };
            const levels = { a: "major", b: "minor", c: "minor", d: "major" };

            for (const release of ["defaultManaged: true", "defaultManaged: true, bumpMinorPreMajor: true", "defaultManaged: true, bumpMinorPreMajor: true, bumpPatchForMinorPreMajor: true"]) {
                answer(workspace(packages, changes(levels), PIN, config(release)));
            }
        });

        it("applies ignore, include, defaultManaged and the private-package rules, and `vis-release.managed`", () => {
            expect.hasAssertions();

            const packages = {
                a: manifest("@ws/a", "1.0.0"),
                b: manifest("@ws/b", "1.0.0", { private: true }),
                c: manifest("c", "1.0.0"),
                d: manifest("d", "1.0.0", { "vis-release": { managed: true }, private: true }),
                e: manifest("e", "1.0.0", { "vis-release": { managed: false } }),
            };
            const levels = { "@ws/a": "patch", "@ws/b": "patch", c: "patch", d: "patch", e: "patch" };

            for (const release of ["defaultManaged: true", 'defaultManaged: true, ignore: ["@ws/*"]', 'defaultManaged: false, include: ["c", "@ws/?"]', "defaultManaged: true, privatePackages: { version: true }", "defaultManaged: false"]) {
                answer(workspace(packages, changes(levels), PIN, config(release)));
            }
        });

        it("reads a release block that holds keys no plan command reads, and an empty or absent one", () => {
            expect.hasAssertions();

            answer(baseline({}, config('defaultManaged: true, notifications: {}, successWalk: false, signing: "none", pushRetries: 3, access: "public"')));
            answer(baseline({}, "export default {};\n"));
            answer(baseline({}, "export default { release: false };\n"));
            answer(workspace(CHAIN, changes({ "@ws/a": "major" }), PIN, null));
        });

        it("reads a `release` block whose Node-only keys hold their inert values", () => {
            expect.hasAssertions();

            for (const release of ['detectCatalogChanges: false, currentVersionResolver: "git-tag"', "cargo: { discover: false }", 'publish: { publishStrategy: "native" }, plugins: [], releaseTagPattern: "v{version}"']) {
                answer(baseline({}, config(`defaultManaged: true, ${release}`)));
                answerPlan(baseline({}, config(`defaultManaged: true, ${release}`)));
            }
        });

        it("sorts the names like `localeCompare`", () => {
            expect.hasAssertions();

            const names = ["a-b", "a.b", "a_b", "a1", "b", "@z/a", "@a/z", "aa", "a", "b-a", "ab"];
            const packages = Object.fromEntries(names.map((name, index) => [`p${index}`, manifest(name, "1.0.0")]));

            answer(workspace(packages, changes(Object.fromEntries(names.map((name) => [name, "patch"])))));
        });
    });

    describe("what it hands to Node before printing", () => {
        it.each([
            ["the human output (no --json)", []],
            ["a --bump with no --json", ["--bump", "major"]],
            ["--print-config", ["--json", "--print-config"]],
            ["--print-config=debug", ["--json", "--print-config=debug"]],
            ["a repeated --json", ["--json", "--json"]],
            ["a repeated --bump", ["--json", "--bump", "major", "--bump", "minor"]],
            ["a repeated --filter", ["--json", "--filter", "a", "--filter", "b"]],
            ["a --bump with no value", ["--json", "--bump"]],
            ["a --filter with no value", ["--json", "--filter"]],
            ["a --channel with no value", ["--json", "--channel"]],
            ["an unknown flag", ["--json", "--bogus"]],
            ["a positional argument", ["--json", "extra"]],
            ["a --filter outside the supported glob subset", ["--json", "--filter", "**"]],
            ["a negated --filter", ["--json", "--filter", "!@ws/*"]],
            ["a --filter with a range", ["--json", "--filter", "{1..3}"]],
        ])("status: %s", (_label: string, flags: string[]) => {
            expect.hasAssertions();

            handedOver(baseline(), flags);
        });

        it.each([
            ["--json", ["--json"]],
            ["--bump", ["--bump", "major"]],
            ["--interactive", ["--interactive"]],
            ["-i", ["-i"]],
            ["--write", ["--write"]],
            ["-i --write", ["-i", "--write"]],
            ["--print-config", ["--print-config"]],
            ["--print-config=debug", ["--print-config=debug"]],
            ["a repeated --channel", ["--channel", "a", "--channel", "b"]],
            ["a --filter outside the supported glob subset", ["--filter", "**"]],
            ["a positional argument", ["extra"]],
        ])("plan: %s", (_label: string, flags: string[]) => {
            expect.hasAssertions();

            planHandedOver(baseline(), flags);
        });

        it("a filter outside the subset, also over an empty plan", () => {
            expect.hasAssertions();

            // Node never runs the matcher over an empty list; the binary does not rely on that.
            handedOver(workspace(CHAIN), ["--json", "--filter", "**"]);
        });
    });

    // eslint-disable-next-line vitest/require-hook -- registers the hand-over rows the plan commands share
    defineContextHandOvers(harness, ["--json"], { channel: true });
});
