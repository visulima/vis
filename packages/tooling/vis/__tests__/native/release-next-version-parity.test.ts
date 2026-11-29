/* eslint-disable perfectionist/sort-objects -- the key order of the fixtures is what the tests are about */
import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import type { Files } from "./workspace-parity-harness";
import { binary, Harness, json, nodeEntry, workspaceFiles } from "./workspace-parity-harness";

/**
 * `vis release next-version` exists twice: the Node handler (`src/commands/release/next-version/handler.ts`, over
 * `buildContext`) and the native printer (`native/cli/src/release/next_version.rs`, over `release/context.rs`). For every
 * shape the native side accepts it must print what Node prints (stdout, stderr and exit status), and every other shape must
 * be handed to Node before a byte is written, the unstable notice included (see `workspace-parity-harness.ts` for how both are
 * proved). Each fixture is a real git repository (`git init -b main`, one commit), so the branch is the real `git rev-parse`.
 *
 * The delegation cases are one change away from an answered baseline, so a missing prerequisite (the `packageManager` pin, the
 * Node version) cannot make them all pass for the same wrong reason.
 */

const harness = new Harness(["release", "next-version"], { branch: "main" });

const PIN = "pnpm@10.4.1";

/** Whether a Node of this version has `module.registerHooks`: without it Node prints a notice while it loads a script config. */
const supportsRegisterHooks = (version: string): boolean => {
    const [major = 0, minor = 0] = version.replace(/^v/u, "").split(".").map(Number);

    return major >= 24 || (major === 22 && minor >= 15) || (major === 23 && minor >= 5);
};

const hasRegisterHooks = supportsRegisterHooks(process.versions.node);

/**
 * The binary asks the `node` on `PATH` for its version, the Node side of the harness runs `process.execPath`. When the two
 * straddle the `registerHooks` boundary they would take different routes for a script config, so the suite does not run.
 */
const nodesAgree = ((): boolean => {
    try {
        return supportsRegisterHooks(execFileSync("node", ["--version"], { encoding: "utf8" }).trim()) === hasRegisterHooks;
    } catch {
        return false;
    }
})();

const holdsScriptConfig = (files: Files): boolean => Object.keys(files).some((name) => /^vis\.config\.[cm]?[jt]s$/u.test(name));

/** The binary answers like Node does, or on a Node without `registerHooks` hands a script config to it. */
const expectAnswer = (files: Files, args: string[] = [], extra: Record<string, string> = {}, directory = "") => {
    if (holdsScriptConfig(files) && !hasRegisterHooks) {
        return harness.expectDelegation(files, args, extra, true, directory);
    }

    return harness.expectParity(files, args, extra, directory);
};

const expectHandedOver = (files: Files, args: string[] = [], extra: Record<string, string> = {}, directory = "") => harness.expectDelegation(files, args, extra, true, directory);

const config = (release: string): string => `export default { release: { acknowledgeUnstable: true, ${release} } };\n`;

const MANAGED = config("defaultManaged: true");

const manifest = (name: string, version: string, extra: Record<string, unknown> = {}): string => json({ name, version, ...extra });

const change = (levels: Record<string, string>, body = "A change.\n"): string => `---\n${Object.entries(levels).map(([name, level]) => `"${name}": ${level}`).join("\n")}\n---\n\n${body}`;

/** A pinned pnpm workspace: `packages/*`, the given packages, the config and the change files. */
const workspace = (packages: Record<string, string>, extra: Files = {}, pin: string | null = PIN, configText: string | null = MANAGED): Files =>
    workspaceFiles(
        {
            ...(configText === null ? {} : { "vis.config.ts": configText }),
            ...Object.fromEntries(Object.entries(packages).map(([directory, content]) => [`packages/${directory}/package.json`, content])),
            ...extra,
        },
        pin === null ? {} : { packageManager: pin },
    );

const CHAIN: Record<string, string> = {
    a: manifest("@ws/a", "1.2.3"),
    b: manifest("@ws/b", "0.4.0", { dependencies: { "@ws/a": "^1.0.0" } }),
    c: manifest("c", "2.0.0", { dependencies: { "@ws/b": "workspace:^" }, devDependencies: { "@ws/a": "^1.2.0" } }),
    d: manifest("d", "1.0.0", { peerDependencies: { "@ws/a": "^1.0.0" } }),
    e: manifest("e", "3.1.4"),
};

const changes = (levels: Record<string, string>, name = "x.md"): Files => {
    return { [`.vis/release/${name}`]: change(levels) };
};

/** The baseline of the delegation cases: Node answers it and so does the binary. */
const baseline = (extra: Files = {}, configText: string | null = MANAGED): Files => workspace(CHAIN, { ...changes({ "@ws/a": "major" }), ...extra }, PIN, configText);

// Windows hands every release command to Node (`release/next_version.rs` answers on unix only), as `optimize` does.
describe.skipIf(!binary || process.platform === "win32" || !nodesAgree || !existsSync(nodeEntry))("release next-version parity (native vs Node)", () => {
    beforeAll(() => {
        harness.setup("vis-release-next-version-");
    });

    afterAll(() => {
        harness.teardown();
    });

    describe("what it answers", () => {
        it("prints the versions the change files give, with the dependents the ranges pull in", () => {
            expect.hasAssertions();

            const result = expectAnswer(baseline(), []);

            expect(result.stdout).toBe("@ws/a 1.2.3 -> 2.0.0\n@ws/b 0.4.0 -> 0.4.1\nd 1.0.0 -> 2.0.0\n");
        });

        it("prints a JSON map in the order of the plan", () => {
            expect.hasAssertions();

            const result = expectAnswer(baseline(), ["--json"]);

            expect(JSON.parse(result.stdout)).toStrictEqual({
                "@ws/a": { from: "1.2.3", to: "2.0.0" },
                "@ws/b": { from: "0.4.0", to: "0.4.1" },
                d: { from: "1.0.0", to: "2.0.0" },
            });
        });

        it.each([[["--package", "@ws/a"]], [["--package=@ws/b"]], [["--package", "d", "--json"]], [["--json", "--package=@ws/b"]]])("filters with %j", (flags: string[]) => {
            expect.hasAssertions();

            expectAnswer(baseline(), flags);
        });

        it("says nothing for an empty plan, and `{}` with --json", () => {
            expect.hasAssertions();

            const empty = workspace(CHAIN);

            expect(expectAnswer(empty, []).stdout).toBe("");
            expect(expectAnswer(empty, ["--json"]).stdout).toBe("{}\n");
        });

        it("leaves a workspace with no config, and so no managed package, alone", () => {
            expect.hasAssertions();

            const result = harness.expectParity(workspace(CHAIN, changes({ "@ws/a": "major" }), PIN, null), []);

            expect(result.stdout).toBe("");
            expect(result.stderr).toContain("flagged unstable");
        });

        it("prints the notice of an unacknowledged release block on stderr, and not under VIS_RELEASE_SUPPRESS_UNSTABLE", () => {
            expect.hasAssertions();

            const files = baseline({}, "export default { release: { defaultManaged: true } };\n");

            expect(expectAnswer(files, []).stderr).toContain("flagged unstable");
            expect(expectAnswer(files, [], { VIS_RELEASE_SUPPRESS_UNSTABLE: "1" }).stderr).toBe("");
            expect(expectAnswer(files, [], { VIS_RELEASE_SUPPRESS_UNSTABLE: "0" }).stderr).toContain("flagged unstable");
        });

        it("works from a directory below the workspace root", () => {
            expect.hasAssertions();

            expectAnswer(baseline(), [], {}, "packages/a");
            expectAnswer(baseline(), ["--json"], {}, "packages/b");
        });

        it("sorts the names like `localeCompare`", () => {
            expect.hasAssertions();

            const names = ["a-b", "a.b", "a_b", "a1", "b", "@z/a", "@a/z", "aa", "a", "b-a", "ab"];
            const packages = Object.fromEntries(names.map((name, index) => [`p${index}`, manifest(name, "1.0.0")]));
            const result = expectAnswer(workspace(packages, changes(Object.fromEntries(names.map((name) => [name, "patch"])))), []);

            expect(result.stdout.split("\n")).toHaveLength(names.length + 1);
        });

        it("bumps by the level, and demotes a major below 1.0.0 only when asked", () => {
            expect.hasAssertions();

            const packages = { a: manifest("a", "0.3.0"), b: manifest("b", "0.3.0"), c: manifest("c", "1.0.0"), d: manifest("d", "0.0.5") };
            const levels = { a: "major", b: "minor", c: "minor", d: "major" };

            for (const release of ["defaultManaged: true", "defaultManaged: true, bumpMinorPreMajor: true", "defaultManaged: true, bumpMinorPreMajor: true, bumpPatchForMinorPreMajor: true"]) {
                expectAnswer(workspace(packages, changes(levels), PIN, config(release)), []);
            }
        });

        it("reads fixed and linked groups, dependency rules and the dev-dependency switches", () => {
            expect.hasAssertions();

            const files = (release: string) => workspace(CHAIN, changes({ "@ws/a": "minor", e: "patch" }), PIN, config(`defaultManaged: true, ${release}`));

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
                expectAnswer(files(release), []);
                expectAnswer(files(release), ["--json"]);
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

            for (const release of [
                "defaultManaged: true",
                'defaultManaged: true, ignore: ["@ws/*"]',
                'defaultManaged: true, ignore: ["@ws/*"], include: ["@ws/a"]',
                'defaultManaged: false, include: ["c", "@ws/?"]',
                "defaultManaged: true, privatePackages: { version: true }",
                "defaultManaged: true, privatePackages: { tag: true }",
                "defaultManaged: false",
            ]) {
                expectAnswer(workspace(packages, changes(levels), PIN, config(release)), []);
            }
        });

        it("reads the quoted and plain forms of a change file, a body and several files", () => {
            expect.hasAssertions();

            const files = workspace(CHAIN, {
                ".vis/release/one.md": "---\n'@ws/a': minor\nc: \"patch\"\n# a comment\n\ne: none\n---\n\nText.\n",
                ".vis/release/two.md": "---\n\"@ws/a\": patch\n---\n",
                ".vis/release/README.md": "# Change files\n",
                ".vis/release/notes.txt": "not a change file\n",
            });

            expectAnswer(files, []);
            expectAnswer(files, ["--json"]);
        });

        it("names a package the workspace does not have only in a warning, which this command does not print", () => {
            expect.hasAssertions();

            expectAnswer(workspace(CHAIN, changes({ "@ws/a": "patch", "@ws/ghost": "major" })), []);
        });

        it("reads `pre.json`: a pre-release tag and an exit that waits", () => {
            expect.hasAssertions();

            const pre = (mode: string) => workspace(CHAIN, { ...changes({ "@ws/a": "minor" }), ".vis/release/pre.json": json({ version: 1, mode, tag: "beta", initialVersions: {}, changesets: [], enteredAt: "2026-01-01T00:00:00Z" }) });

            expect(expectAnswer(pre("pre"), []).stdout).toContain("-beta.0");
            expect(expectAnswer(pre("exit-pending"), []).stdout).not.toContain("-beta");
        });

        it("honours a different `changesDir`", () => {
            expect.hasAssertions();

            expectAnswer(workspace(CHAIN, { "changes/x.md": change({ "@ws/a": "minor" }) }, PIN, config('defaultManaged: true, changesDir: "changes"')), []);
        });

        it("lists the workspace in the order of the pnpm version the root pins, whichever it is", () => {
            expect.hasAssertions();

            for (const pin of ["pnpm@9.5.0", "pnpm@10.4.1+sha512.abc", "pnpm@11.28.2", "pnpm@12.2.0", "pnpm@12.23.1"]) {
                expectAnswer(workspace(CHAIN, changes({ "@ws/a": "major" }), pin), []);
            }
        });

        it("reads nested patterns and `!dir/**` negations, and leaves node_modules and dot directories out", () => {
            expect.hasAssertions();

            const files = workspaceFiles(
                {
                    "vis.config.ts": MANAGED,
                    "packages/a/package.json": manifest("a", "1.0.0"),
                    "packages/legacy/old/package.json": manifest("old", "1.0.0"),
                    "packages/group/deep/b/package.json": manifest("b", "1.0.0"),
                    "packages/c/node_modules/dep/package.json": manifest("dep", "1.0.0"),
                    "packages/.hidden/package.json": manifest("hidden", "1.0.0"),
                    "tools/t/package.json": manifest("t", "1.0.0"),
                    ".vis/release/x.md": change({ a: "patch", old: "patch", b: "patch", dep: "patch", hidden: "patch", t: "patch" }),
                    "pnpm-workspace.yaml": "# the workspace\ncatalog:\n  react: ^19.0.0\npackages:\n  - 'packages/**'\n  - \"tools/*\"\n  - '!packages/legacy/**'\nonlyBuiltDependencies:\n  - esbuild\n",
                },
                { packageManager: PIN },
            );

            expectAnswer(files, []);
        });

        it("resolves channels from the real branch, the first glob of the file winning", () => {
            expect.hasAssertions();

            const channels = (first: string, second: string) =>
                `defaultManaged: true, channels: { ${first}: { tag: "one", prerelease: "one" }, ${second}: { tag: "two", prerelease: "two" }, main: { tag: "latest" } }`;
            const files = (release: string) => baseline({}, config(release));

            for (const branch of ["main", "next", "feature/x", "release/1.x"]) {
                harness.branch = branch;

                try {
                    expectAnswer(files(channels('"feature/*"', '"*/x"')), []);
                    expectAnswer(files(channels('"*/x"', '"feature/*"')), []);
                    expectAnswer(files(channels("next", '"release/*"')), ["--json"]);
                } finally {
                    harness.branch = "main";
                }
            }
        });

        it("takes the branch from --channel instead of git, and from no repository at all", () => {
            expect.hasAssertions();

            const files = baseline({}, config('defaultManaged: true, channels: { next: { tag: "next", prerelease: "next" } }'));

            expectAnswer(files, ["--channel", "next"]);
            expectAnswer(files, ["--channel=main", "--json"]);

            harness.branch = undefined;

            try {
                expectAnswer(files, []);
                expectAnswer(files, ["--channel", "next"]);
            } finally {
                harness.branch = "main";
            }
        });

        it("reads a release block that holds keys no plan command reads", () => {
            expect.hasAssertions();

            expectAnswer(baseline({}, config('defaultManaged: true, notifications: {}, successWalk: false, signing: "none", pushRetries: 3, access: "public"')), []);
        });

        it("reads an empty config, a `release: false` and a config with other keys", () => {
            expect.hasAssertions();

            expectAnswer(baseline({}, "export default {};\n"), []);
            expectAnswer(baseline({}, "export default { release: false };\n"), []);
            expectAnswer(baseline({}, "export default { cache: { enabled: true }, release: { defaultManaged: true } };\n"), []);
        });
    });

    describe("what it hands to Node before printing", () => {
        it.each([
            ["--print-config", ["--print-config"]],
            ["--print-config=debug", ["--print-config=debug"]],
            ["--first-release", ["--first-release"]],
            ["an unknown flag", ["--bogus"]],
            ["a repeated --json", ["--json", "--json"]],
            ["a repeated --package", ["--package", "@ws/a", "--package", "c"]],
            ["a --package with no value", ["--package"]],
            ["a --channel with no value", ["--channel"]],
            ["a positional argument", ["extra"]],
            ["--package matching nothing, with a plan", ["--package", "@ws/ghost"]],
            ["--package matching a package that has no release", ["--package", "e"]],
            ["--package matching nothing, with --json", ["--json", "--package", "nope"]],
        ])("%s", (_label: string, flags: string[]) => {
            expect.hasAssertions();

            expectHandedOver(baseline(), flags);
        });

        it("a --package that matches nothing in an empty plan", () => {
            expect.hasAssertions();

            expectHandedOver(workspace(CHAIN), ["--package", "@ws/a"]);
        });

        it("an integer-like package name", () => {
            expect.hasAssertions();

            expectHandedOver(workspace({ ...CHAIN, n: manifest("123", "1.0.0") }, changes({ "@ws/a": "major" })), []);
        });

        it("a duplicate package name, also when the second one is not managed", () => {
            expect.hasAssertions();

            expectHandedOver(baseline({ "packages/a2/package.json": manifest("@ws/a", "1.0.0") }), []);
            expectHandedOver(baseline({ "packages/z/package.json": manifest("e", "9.9.9", { private: true }) }), []);
        });

        it("a package name Node rejects", () => {
            expect.hasAssertions();

            expectHandedOver(baseline({ "packages/u/package.json": manifest("Upper", "1.0.0") }), []);
            expectHandedOver(baseline({ "packages/u/package.json": manifest("_hidden", "1.0.0") }), []);
            expectHandedOver(baseline({ "packages/u/package.json": manifest("@a/b:c", "1.0.0") }), []);
        });

        it("a vis.config.json next to the config, or in place of it", () => {
            expect.hasAssertions();

            expectHandedOver(baseline({ "vis.config.json": json({ release: { defaultManaged: false } }) }), []);
            expectHandedOver(baseline({ "vis.config.json": json({ release: { defaultManaged: true } }) }, null), []);
            expectHandedOver(baseline({ "vis.config.json": "{}\n" }, "export default {};\n"), []);
        });

        it("a config Node has to evaluate, or reads keys the plan does not reproduce", () => {
            expect.hasAssertions();

            const answered = (text: string) => harness.expectDelegation(baseline({}, text), [], {}, true);

            answered("export default { release: { defaultManaged: process.env.CI === '1' } };\n");
            answered("export default { release: { defaultManaged: true, ...{} } };\n");
            answered(config("defaultManaged: true, detectCatalogChanges: true"));
            answered(config("defaultManaged: true, cargo: { discover: true }"));
            answered(config('defaultManaged: true, preVersionCommand: "echo"'));
            answered(config('defaultManaged: true, changelog: "./formatter.js"'));
            answered(config("defaultManaged: true, frobnicate: 1"));
            answered(config('defaultManaged: true, runtime: "bun"'));
            answered(config("defaultManaged: 1"));
            answered(config('defaultManaged: true, channels: { next: { tag: "next", bogus: 1 } }'));
            answered(config("defaultManaged: true, channels: { 7: { tag: 'seven' } }"));
            answered("export default { release: [] };\n");
        });

        it("a `release` key that is only inert", () => {
            expect.hasAssertions();

            // The shapes where a class 2 key holds its inert value are answered: the key rule delegates on a value, not a name.
            expectAnswer(baseline({}, config('defaultManaged: true, detectCatalogChanges: false, currentVersionResolver: "git-tag"')), []);
            expectAnswer(baseline({}, config("defaultManaged: true, cargo: { discover: false }")), []);
            // Keys Node does not read on this path: `publish` (the registry lookup is skipped) and an empty `plugins` list.
            expectAnswer(baseline({}, config('defaultManaged: true, publish: { publishStrategy: "native" }, plugins: [], releaseTagPattern: "v{version}"')), []);
        });

        it("an invalid or unsupported change file", () => {
            expect.hasAssertions();

            for (const content of [
                "---\n\"@ws/a\": huge\n---\n",
                "no frontmatter\n",
                "---\n\"@ws/a\":\n  bump: major\n---\n",
                "---\n\"@ws/a\": minor # because\n---\n",
                "---\n\"@ws/a\": minor\n\"@ws/a\": major\n---\n",
                "---\nnull: minor\n---\n",
                "---\n\"@ws/a\"\t: minor\n---\n",
                "---\n\"@ws/a\": minor\n",
            ]) {
                expectHandedOver(workspace(CHAIN, { ".vis/release/bad.md": content }), []);
            }
        });

        it("a change file that names an integer-like key", () => {
            expect.hasAssertions();

            expectHandedOver(workspace(CHAIN, { ".vis/release/x.md": "---\n\"7\": minor\n---\n" }), []);
        });

        it("a `pre.json` Node rejects or reads in another way", () => {
            expect.hasAssertions();

            for (const content of ["{", json({ version: 2, mode: "pre", tag: "beta" }), json({ version: 1, mode: "other", tag: "beta" }), json({ version: 1, mode: "pre" }), "[]", '{"version": 1.0, "mode": "pre", "tag": "beta"}']) {
                expectHandedOver(baseline({ ".vis/release/pre.json": content }), []);
            }
        });

        it("a workspace that is not a pnpm one, or has no pin the file listing can use", () => {
            expect.hasAssertions();

            expectHandedOver(workspace(CHAIN, changes({ "@ws/a": "major" }), null), []);

            for (const pin of ["pnpm@9.4.0", "pnpm@12.1.0", "pnpm@12.24.0", "pnpm@13.0.0", "pnpm@10.0.0-rc.1", "pnpm"]) {
                expectHandedOver(workspace(CHAIN, changes({ "@ws/a": "major" }), pin), []);
            }

            expectHandedOver(
                {
                    "package.json": json({ name: "root", private: true, packageManager: "npm@11.0.0", workspaces: ["packages/*"] }),
                    "package-lock.json": json({ lockfileVersion: 3, name: "root", packages: {} }),
                    "vis.config.ts": MANAGED,
                    ...Object.fromEntries(Object.entries(CHAIN).map(([directory, content]) => [`packages/${directory}/package.json`, content])),
                    ...changes({ "@ws/a": "major" }),
                },
                [],
            );
        });

        it("a workspace file the reader does not take", () => {
            expect.hasAssertions();

            for (const yaml of [
                'packages: ["packages/*"]\n',
                "packages:\n  - packages/*\n  - !packages/b\n",
                'packages:\n  - "packages/*"\n  - "!packages/b"\n',
                'packages:\n  - "packages/{a,b}"\n',
                "packages:\n  - packages/*\n  - true\n",
                "packages:\n  - packages/*\n  - 123\n",
                "packages:\n  - packages/*\n  - null\n",
                'packages:\n  - "packages/a*"\n',
                "packages: &p\n  - packages/*\n",
                '---\npackages:\n  - "packages/*"\n',
                'packages:\n  - "packages/*"\npackages:\n  - "tools/*"\n',
            ]) {
                expectHandedOver({ ...baseline(), "pnpm-workspace.yaml": yaml }, []);
            }
        });

        it("a manifest or a directory the file listing cannot reproduce", () => {
            expect.hasAssertions();

            expectHandedOver(baseline({ "packages/a/package.json5": "{}\n" }), []);
            expectHandedOver(baseline({ "packages/y/package.yaml": "name: y\n" }), []);
            expectHandedOver(baseline({ "packages/x/package.json": '{"name":"x","name":"y","version":"1.0.0"}' }), []);
            expectHandedOver(baseline({ "packages/x/package.json": '{"name":"x","version":"1.0.0"' }), []);
            expectHandedOver(baseline({ "packages/link": { link: "a" } }), []);
            expectHandedOver(baseline({ "packages/x/package.json": manifest("x", "1.0.0", { dependencies: { "@ws/a": 1 } }) }), []);
            expectHandedOver(baseline({ "packages/x/package.json": manifest("x", "1.0.0", { dependencies: { 7: "1.0.0" } }) }), []);
        });

        it("a package Node treats specially: a napi field, or more than `managed` in vis-release", () => {
            expect.hasAssertions();

            expectHandedOver(baseline({ "packages/n/package.json": manifest("n", "1.0.0", { napi: { name: "n" } }) }), []);
            expectHandedOver(baseline({ "packages/n/package.json": manifest("n", "1.0.0", { "vis-release": { versionActions: "private" } }) }), []);
            expectHandedOver(baseline({ "packages/n/package.json": manifest("n", "1.0.0", { "vis-release": { cascadeTo: {} } }) }), []);
            expectHandedOver(baseline({ "packages/n/package.json": manifest("n", "1.0.0", { "vis-release": { managed: "yes" } }) }), []);
        });

        it("a version Node's semver rejects", () => {
            expect.hasAssertions();

            expectHandedOver(workspace({ ...CHAIN, a: manifest("@ws/a", "one") }, changes({ "@ws/a": "major" })), []);
            expectHandedOver(workspace({ ...CHAIN, a: manifest("@ws/a", "1.2") }, changes({ "@ws/a": "major" })), []);
        });

        it("a channel whose branch only Node can sort, and a git that is not the one on PATH", () => {
            expect.hasAssertions();

            const channels = baseline({}, config('defaultManaged: true, channels: { "*": { tag: "any", prerelease: "any" } }'));

            harness.branch = "feature/é";

            try {
                expectHandedOver(channels, []);
            } finally {
                harness.branch = "main";
            }

            expectHandedOver({ ...channels, "node_modules/.bin/git": "#!/bin/sh\necho next\n" }, []);
            expectHandedOver(baseline({}, config('defaultManaged: true, channels: { "feature/{a..c}": { tag: "x" } }')), ["--channel", "feature/b"]);
        });

        it("a collation that is not the root one", () => {
            expect.hasAssertions();

            for (const locale of [{ LC_ALL: "da_DK.UTF-8" }, { LANG: "cs_CZ.UTF-8" }, { LC_COLLATE: "sv_SE" }]) {
                expectHandedOver(baseline(), [], locale);
            }
        });

        it("a changesDir that is an absolute path outside the workspace", () => {
            expect.hasAssertions();

            expectHandedOver(workspace(CHAIN, {}, PIN, config('defaultManaged: true, changesDir: "/vis-no-such-directory"')), []);
        });

        it("a run outside CI", () => {
            expect.hasAssertions();

            harness.expectDelegation(baseline(), [], {}, false);
        });

        it("an output setting Node traces", () => {
            expect.hasAssertions();

            for (const extra of [{ NODE_ENV: "test" }, { DEBUG: "vis" }, { PAIL_LOG_LEVEL: "debug" }, { CEREBRO_OUTPUT_LEVEL: "16" }]) {
                expectHandedOver(baseline(), [], extra);
            }
        });
    });
});
