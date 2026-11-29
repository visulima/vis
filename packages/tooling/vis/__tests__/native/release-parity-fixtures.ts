/* eslint-disable perfectionist/sort-objects -- the key order of the fixtures is what the tests are about */
import { describe, expect, it } from "vitest";

import type { Files, Harness } from "./workspace-parity-harness";
import { json, workspaceFiles } from "./workspace-parity-harness";

/**
 * The fixtures and the hand-over rows the native `vis release` plan commands share (`status --json`, `plan`, `ci plan`; their
 * context is `native/cli/src/release/context.rs`, the one `next-version` was built on first). Every hand-over case is one change
 * away from an answered baseline, so a missing prerequisite (the `packageManager` pin, the Node version) cannot make all of them
 * pass for the same wrong reason.
 */

export const PIN = "pnpm@10.4.1";

/** Whether the Node that runs the suite has `module.registerHooks`: without it Node prints a notice while it loads a script config. */
export const hasRegisterHooks = ((): boolean => {
    const [major = 0, minor = 0] = process.versions.node.split(".").map(Number);

    return major >= 24 || (major === 22 && minor >= 15) || (major === 23 && minor >= 5);
})();

export const config = (release: string): string => `export default { release: { acknowledgeUnstable: true, ${release} } };\n`;

export const MANAGED = config("defaultManaged: true");

export const manifest = (name: string, version: string, extra: Record<string, unknown> = {}): string => json({ name, version, ...extra });

export const change = (levels: Record<string, string>, body = "A change.\n"): string => `---\n${Object.entries(levels).map(([name, level]) => `"${name}": ${level}`).join("\n")}\n---\n\n${body}`;

/** A pinned pnpm workspace: `packages/*`, the given packages, the config and the change files. */
export const workspace = (packages: Record<string, string>, extra: Files = {}, pin: string | null = PIN, configText: string | null = MANAGED): Files =>
    workspaceFiles(
        {
            ...(configText === null ? {} : { "vis.config.ts": configText }),
            ...Object.fromEntries(Object.entries(packages).map(([directory, content]) => [`packages/${directory}/package.json`, content])),
            ...extra,
        },
        pin === null ? {} : { packageManager: pin },
    );

export const CHAIN: Record<string, string> = {
    a: manifest("@ws/a", "1.2.3"),
    b: manifest("@ws/b", "0.4.0", { dependencies: { "@ws/a": "^1.0.0" } }),
    c: manifest("c", "2.0.0", { dependencies: { "@ws/b": "workspace:^" }, devDependencies: { "@ws/a": "^1.2.0" } }),
    d: manifest("d", "1.0.0", { peerDependencies: { "@ws/a": "^1.0.0" } }),
    e: manifest("e", "3.1.4"),
};

export const changes = (levels: Record<string, string>, name = "x.md"): Files => {
    return { [`.vis/release/${name}`]: change(levels) };
};

/** The baseline of the delegation cases: Node answers it and so does the binary. */
export const baseline = (extra: Files = {}, configText: string | null = MANAGED): Files => workspace(CHAIN, { ...changes({ "@ws/a": "major" }), ...extra }, PIN, configText);

/** Both sides run in the same directory and print the same bytes; the native side must have answered. Needs a Node with `module.registerHooks` (see `hasRegisterHooks`). */
export const expectAnswerInPlace = (harness: Harness, files: Files, args: string[] = [], extra: Record<string, string> | ((root: string) => Record<string, string>) = {}, directory = "") =>
    harness.expectParityInPlace(files, args, extra, directory);

/**
 * The hand-over rows of the context: each one declines what `next-version` declines, before any output. `flags` are the flags of the
 * command that make the baseline an answered shape (`--json` for `status`); `channel` says whether the command takes `--channel`.
 */
export const defineContextHandOvers = (harness: Harness, flags: string[], options: { channel: boolean }): void => {
    const handedOver = (files: Files, args: string[] = [], extra: Record<string, string> = {}, directory = "") => harness.expectDelegation(files, [...flags, ...args], extra, true, directory);

    describe("what the shared context hands to Node before printing", () => {
        it("an integer-like package name", () => {
            expect.hasAssertions();

            handedOver(workspace({ ...CHAIN, n: manifest("123", "1.0.0") }, changes({ "@ws/a": "major" })));
        });

        it("a duplicate package name, also when the second one is not managed", () => {
            expect.hasAssertions();

            handedOver(baseline({ "packages/a2/package.json": manifest("@ws/a", "1.0.0") }));
            handedOver(baseline({ "packages/z/package.json": manifest("e", "9.9.9", { private: true }) }));
        });

        it("a package name Node rejects", () => {
            expect.hasAssertions();

            handedOver(baseline({ "packages/u/package.json": manifest("Upper", "1.0.0") }));
            handedOver(baseline({ "packages/u/package.json": manifest("_hidden", "1.0.0") }));
            handedOver(baseline({ "packages/u/package.json": manifest("@a/b:c", "1.0.0") }));
        });

        it("a vis.config.json next to the config, or in place of it", () => {
            expect.hasAssertions();

            handedOver(baseline({ "vis.config.json": json({ release: { defaultManaged: false } }) }));
            handedOver(baseline({ "vis.config.json": json({ release: { defaultManaged: true } }) }, null));
            handedOver(baseline({ "vis.config.json": "{}\n" }, "export default {};\n"));
        });

        it("a config Node has to evaluate, or reads keys the plan does not reproduce", () => {
            expect.hasAssertions();

            const answered = (text: string) => harness.expectDelegation(baseline({}, text), flags, {}, true);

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
                handedOver(workspace(CHAIN, { ".vis/release/bad.md": content }));
            }
        });

        it("a change file that names an integer-like key", () => {
            expect.hasAssertions();

            handedOver(workspace(CHAIN, { ".vis/release/x.md": "---\n\"7\": minor\n---\n" }));
        });

        it("a `pre.json` Node rejects or reads in another way", () => {
            expect.hasAssertions();

            for (const content of ["{", json({ version: 2, mode: "pre", tag: "beta" }), json({ version: 1, mode: "other", tag: "beta" }), json({ version: 1, mode: "pre" }), "[]", '{"version": 1.0, "mode": "pre", "tag": "beta"}']) {
                handedOver(baseline({ ".vis/release/pre.json": content }));
            }
        });

        it("a workspace that is not a pnpm one, or has no pin the file listing can use", () => {
            expect.hasAssertions();

            handedOver(workspace(CHAIN, changes({ "@ws/a": "major" }), null));

            for (const pin of ["pnpm@9.4.0", "pnpm@12.1.0", "pnpm@12.24.0", "pnpm@13.0.0", "pnpm@10.0.0-rc.1", "pnpm"]) {
                handedOver(workspace(CHAIN, changes({ "@ws/a": "major" }), pin));
            }

            handedOver({
                "package.json": json({ name: "root", private: true, packageManager: "npm@11.0.0", workspaces: ["packages/*"] }),
                "package-lock.json": json({ lockfileVersion: 3, name: "root", packages: {} }),
                "vis.config.ts": MANAGED,
                ...Object.fromEntries(Object.entries(CHAIN).map(([directory, content]) => [`packages/${directory}/package.json`, content])),
                ...changes({ "@ws/a": "major" }),
            });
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
                handedOver({ ...baseline(), "pnpm-workspace.yaml": yaml });
            }
        });

        it("a manifest or a directory the file listing cannot reproduce", () => {
            expect.hasAssertions();

            handedOver(baseline({ "packages/a/package.json5": "{}\n" }));
            handedOver(baseline({ "packages/y/package.yaml": "name: y\n" }));
            handedOver(baseline({ "packages/x/package.json": '{"name":"x","name":"y","version":"1.0.0"}' }));
            handedOver(baseline({ "packages/x/package.json": '{"name":"x","version":"1.0.0"' }));
            handedOver(baseline({ "packages/link": { link: "a" } }));
            handedOver(baseline({ "packages/x/package.json": manifest("x", "1.0.0", { dependencies: { "@ws/a": 1 } }) }));
            handedOver(baseline({ "packages/x/package.json": manifest("x", "1.0.0", { dependencies: { 7: "1.0.0" } }) }));
        });

        it("a package Node treats specially: a napi field, or more than `managed` in vis-release", () => {
            expect.hasAssertions();

            handedOver(baseline({ "packages/n/package.json": manifest("n", "1.0.0", { napi: { name: "n" } }) }));
            handedOver(baseline({ "packages/n/package.json": manifest("n", "1.0.0", { "vis-release": { versionActions: "private" } }) }));
            handedOver(baseline({ "packages/n/package.json": manifest("n", "1.0.0", { "vis-release": { cascadeTo: {} } }) }));
            handedOver(baseline({ "packages/n/package.json": manifest("n", "1.0.0", { "vis-release": { managed: "yes" } }) }));
        });

        it("a version Node's semver rejects", () => {
            expect.hasAssertions();

            handedOver(workspace({ ...CHAIN, a: manifest("@ws/a", "one") }, changes({ "@ws/a": "major" })));
            handedOver(workspace({ ...CHAIN, a: manifest("@ws/a", "1.2") }, changes({ "@ws/a": "major" })));
        });

        it("a channel whose branch only Node can sort, and a git that is not the one on PATH", () => {
            expect.hasAssertions();

            const channels = baseline({}, config('defaultManaged: true, channels: { "*": { tag: "any", prerelease: "any" } }'));

            harness.branch = "feature/é";

            try {
                handedOver(channels);
            } finally {
                harness.branch = "main";
            }

            handedOver({ ...channels, "node_modules/.bin/git": "#!/bin/sh\necho next\n" });
        });

        it.skipIf(!options.channel)("a --channel glob outside the supported subset", () => {
            expect.hasAssertions();

            handedOver(baseline({}, config('defaultManaged: true, channels: { "feature/{a..c}": { tag: "x" } }')), ["--channel", "feature/b"]);
        });

        it("a collation that is not the root one", () => {
            expect.hasAssertions();

            for (const locale of [{ LC_ALL: "da_DK.UTF-8" }, { LANG: "cs_CZ.UTF-8" }, { LC_COLLATE: "sv_SE" }]) {
                handedOver(baseline(), [], locale);
            }
        });

        it("a changesDir that is an absolute path outside the workspace", () => {
            expect.hasAssertions();

            handedOver(workspace(CHAIN, {}, PIN, config('defaultManaged: true, changesDir: "/vis-no-such-directory"')));
        });

        it("a run outside CI", () => {
            expect.hasAssertions();

            harness.expectDelegation(baseline(), flags, {}, false);
        });

        it("an output setting Node traces", () => {
            expect.hasAssertions();

            for (const extra of [{ NODE_ENV: "test" }, { DEBUG: "vis" }, { PAIL_LOG_LEVEL: "debug" }, { CEREBRO_OUTPUT_LEVEL: "16" }]) {
                handedOver(baseline(), [], extra);
            }
        });
    });
};
