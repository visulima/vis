import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { applyDefaults } from "../../src/config/config";
import { DEFAULT_FIRST_SEEN_MINUTES, resolveFirstSeen } from "../../src/security/first-seen-default";

describe(resolveFirstSeen, () => {
    it("defaults to 24 hours when nothing is set", () => {
        expect.assertions(4);

        expect(DEFAULT_FIRST_SEEN_MINUTES).toBe(1440);
        expect(resolveFirstSeen(undefined)).toStrictEqual({ exclude: [], minutes: 1440, source: "default" });
        expect(resolveFirstSeen({})).toStrictEqual({ exclude: [], minutes: 1440, source: "default" });
        expect(resolveFirstSeen({ security: { policies: { firstSeen: {} } } }).source).toBe("default");
    });

    it("treats an explicit 0 as the opt-out", () => {
        expect.assertions(1);

        expect(resolveFirstSeen({ security: { policies: { firstSeen: { minutes: 0 } } } })).toStrictEqual({ exclude: [], minutes: 0, source: "config" });
    });

    it("clamps a negative cooldown to the opt-out", () => {
        expect.assertions(1);

        expect(resolveFirstSeen({ security: { policies: { firstSeen: { minutes: -10 } } } }).minutes).toBe(0);
    });

    it("keeps an explicit value as written", () => {
        expect.assertions(1);

        expect(resolveFirstSeen({ security: { policies: { firstSeen: { exclude: ["@myorg/*"], minutes: 2880 } } } })).toStrictEqual({
            exclude: ["@myorg/*"],
            minutes: 2880,
            source: "config",
        });
    });

    it("falls back to the default for a value that is not a finite number", () => {
        expect.assertions(2);

        expect(resolveFirstSeen({ security: { policies: { firstSeen: { minutes: Number.NaN } } } }).source).toBe("default");
        expect(resolveFirstSeen({ security: { policies: { firstSeen: { minutes: Number.POSITIVE_INFINITY } } } }).source).toBe("default");
    });

    it("keeps the excludes of a block that sets no cooldown", () => {
        expect.assertions(1);

        expect(resolveFirstSeen({ security: { policies: { firstSeen: { exclude: ["demo"] } } } })).toStrictEqual({ exclude: ["demo"], minutes: 1440, source: "default" });
    });
});

describe("how the defaults reach the loaded config", () => {
    it("leaves firstSeen unset, so `vis security sync` and the drift check see a project with no opinion", () => {
        expect.assertions(2);

        const config = applyDefaults({});

        expect(config.security?.policies?.firstSeen).toBeUndefined();
        expect(resolveFirstSeen(config).source).toBe("default");
    });

    it("keeps the trust policy on by default and honours an explicit off", () => {
        expect.assertions(2);

        expect(applyDefaults({}).security?.policies?.publisherChange?.mode).toBe("no-downgrade");
        expect(applyDefaults({ security: { policies: { publisherChange: { mode: "off" } } } }).security?.policies?.publisherChange?.mode).toBe("off");
    });

    it("keeps an explicit cooldown of 0", () => {
        expect.assertions(1);

        expect(resolveFirstSeen(applyDefaults({ security: { policies: { firstSeen: { minutes: 0 } } } })).minutes).toBe(0);
    });
});

describe("the package manager's own release-age exclusions", () => {
    let root: string;

    beforeEach(() => {
        root = mkdtempSync(join(tmpdir(), "vis-firstseen-native-"));
    });

    afterEach(() => {
        rmSync(root, { force: true, recursive: true });
    });

    const resolve = (config: Parameters<typeof resolveFirstSeen>[0], packageManager: string) => resolveFirstSeen(config, { packageManager, workspaceRoot: root });

    it("reads pnpm's minimumReleaseAgeExclude when firstSeen.exclude is unset", () => {
        expect.assertions(2);

        writeFileSync(join(root, "pnpm-workspace.yaml"), "minimumReleaseAge: 60\nminimumReleaseAgeExclude:\n  - '@myorg/*'\n  - left-pad@1.0.0\n");

        expect(resolve({}, "pnpm").exclude).toStrictEqual(["@myorg/*", "left-pad@1.0.0"]);
        // The cooldown itself is not borrowed: only the exclusions are.
        expect(resolve({}, "pnpm")).toMatchObject({ minutes: 1440, source: "default" });
    });

    it("reads bun's minimumReleaseAgeExcludes and yarn's npmPreapprovedPackages", () => {
        expect.assertions(2);

        writeFileSync(join(root, "bunfig.toml"), '[install]\nminimumReleaseAgeExcludes = ["a"]\n');
        writeFileSync(join(root, ".yarnrc.yml"), "npmMinimalAgeGate: 1440\nnpmPreapprovedPackages:\n  - b\n");

        expect(resolve({}, "bun").exclude).toStrictEqual(["a"]);
        expect(resolve({}, "yarn").exclude).toStrictEqual(["b"]);
    });

    it("lets an explicit firstSeen.exclude win, an empty one included", () => {
        expect.assertions(2);

        writeFileSync(join(root, "pnpm-workspace.yaml"), "minimumReleaseAgeExclude:\n  - native\n");

        expect(resolve({ security: { policies: { firstSeen: { exclude: ["mine"] } } } }, "pnpm").exclude).toStrictEqual(["mine"]);
        expect(resolve({ security: { policies: { firstSeen: { exclude: [] } } } }, "pnpm").exclude).toStrictEqual([]);
    });

    it("has no exclusions without the native file, for npm, or without a context", () => {
        expect.assertions(3);

        expect(resolve({}, "pnpm").exclude).toStrictEqual([]);

        writeFileSync(join(root, "pnpm-workspace.yaml"), "minimumReleaseAgeExclude:\n  - native\n");

        expect(resolve({}, "npm").exclude).toStrictEqual([]);
        expect(resolveFirstSeen({}).exclude).toStrictEqual([]);
    });
});
