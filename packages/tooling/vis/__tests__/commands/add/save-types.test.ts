import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Packument } from "../../../src/security/marshalls/packument";

const mocks = vi.hoisted(() => {
    return {
        findInstalledPackage: vi.fn(),
        getPackument: vi.fn(),
        info: vi.fn(),
    };
});

vi.mock(import("../../../src/io/logger"), () => ({ pail: { debug: vi.fn(), info: mocks.info } } as never));

vi.mock(import("../../../src/pm/pm-runner"), () => ({ findInstalledPackage: mocks.findInstalledPackage } as never));

vi.mock(import("../../../src/security/marshalls/packument"), () => ({ getPackument: mocks.getPackument } as never));

const { isRegistrySpec, pickTypesVersion, saveTypes, shipsTypes, typesPackageName } = await import("../../../src/commands/add/save-types");

const packumentOf = (versions: Record<string, { deprecated?: string }>, time: Record<string, string> = {}): Packument => {
    return {
        name: "@types/x",
        time,
        versions: Object.fromEntries(Object.entries(versions).map(([version, entry]) => [version, { version, ...entry }])),
    };
};

describe(typesPackageName, () => {
    it.each([
        ["react", "@types/react"],
        ["@scope/name", "@types/scope__name"],
        ["@babel/core", "@types/babel__core"],
        ["lodash.merge", "@types/lodash.merge"],
    ])("maps %s to %s", (name, expected) => {
        expect.assertions(1);

        expect(typesPackageName(name)).toBe(expected);
    });

    it("has no typings package for an @types package or a bare scope", () => {
        expect.assertions(3);

        expect(typesPackageName("@types/react")).toBeUndefined();
        expect(typesPackageName("@types/scope__name")).toBeUndefined();
        expect(typesPackageName("@scope")).toBeUndefined();
    });
});

describe(isRegistrySpec, () => {
    it.each([undefined, "latest", "^4.18.0", "4", ">=1 <2", "1.x || 2.x", "catalog:", "catalog:react18"])("treats %s as a registry spec", (spec) => {
        expect.assertions(1);

        expect(isRegistrySpec(spec)).toBe(true);
    });

    it.each(["npm:other@1", "github:user/repo", "git+https://example.test/a.git", "file:../a", "link:../a", "workspace:*", "https://example.test/a.tgz", "user/repo"])(
        "treats %s as another source",
        (spec) => {
            expect.assertions(1);

            expect(isRegistrySpec(spec)).toBe(false);
        },
    );
});

describe(shipsTypes, () => {
    const none = (): boolean => false;

    it("sees the types and typings fields", () => {
        expect.assertions(2);

        expect(shipsTypes({ types: "./index.d.ts" }, none)).toBe(true);
        expect(shipsTypes({ typings: "./index.d.ts" }, none)).toBe(true);
    });

    it("sees a types condition anywhere in exports", () => {
        expect.assertions(3);

        expect(shipsTypes({ exports: { ".": { import: { default: "./a.mjs", types: "./a.d.mts" }, require: "./a.cjs" } } }, none)).toBe(true);
        expect(shipsTypes({ exports: { ".": [{ "types@>=5": "./a.d.ts" }] } }, none)).toBe(true);
        expect(shipsTypes({ exports: { ".": { import: "./a.mjs", require: "./a.cjs" } } }, none)).toBe(false);
    });

    it("sees a declaration file next to main, which defaults to index.js", () => {
        expect.assertions(4);

        expect(shipsTypes({ main: "lib/main.js" }, (path) => path === "lib/main.d.ts")).toBe(true);
        expect(shipsTypes({ main: "lib/main" }, (path) => path === "lib/main.d.cts")).toBe(true);
        expect(shipsTypes({}, (path) => path === "index.d.ts")).toBe(true);
        expect(shipsTypes({ main: "lib/main.js" }, (path) => path === "index.d.ts")).toBe(false);
    });

    it("sees a declaration file next to an exports entry", () => {
        expect.assertions(2);

        expect(shipsTypes({ exports: { ".": "./dist/entry.mjs" }, main: "./dist/entry.cjs" }, (path) => path === "./dist/entry.d.mts")).toBe(true);
        expect(shipsTypes({ exports: { ".": "./dist/entry.mjs" }, main: "./dist/entry.cjs" }, none)).toBe(false);
    });

    it("treats an exports entry that already is a declaration file as present only when it exists", () => {
        expect.assertions(2);

        expect(shipsTypes({ exports: "./a.d.ts" }, (path) => path === "./a.d.ts")).toBe(true);
        expect(shipsTypes({ exports: "./a.d.ts" }, none)).toBe(false);
    });

    it("sees the index declaration of a main that names a directory", () => {
        expect.assertions(4);

        expect(shipsTypes({ main: "lib" }, (path) => path === "lib/index.d.ts")).toBe(true);
        expect(shipsTypes({ main: "./lib/" }, (path) => path === "./lib/index.d.mts")).toBe(true);
        expect(shipsTypes({ main: "lib" }, none)).toBe(false);
        expect(shipsTypes({ main: "lib/main.js" }, (path) => path === "lib/main.js/index.d.ts")).toBe(false);
    });

    it("finds no types in a plain JavaScript package", () => {
        expect.assertions(1);

        expect(shipsTypes({ main: "index.js" }, none)).toBe(false);
    });
});

describe(pickTypesVersion, () => {
    const now = Date.parse("2026-12-01T00:00:00Z");

    it("picks the newest stable release on the installed major", () => {
        expect.assertions(1);

        const packument = packumentOf({ "4.17.20": {}, "4.17.21": {}, "5.0.0": {}, "5.0.1-beta.1": {} });

        expect(pickTypesVersion("@types/x", packument, { major: 4, minor: 0 })).toStrictEqual({ version: "4.17.21" });
    });

    it("keeps to the same minor on major 0, where every minor is a breaking line", () => {
        expect.assertions(2);

        const packument = packumentOf({ "0.3.1": {}, "0.3.7": {}, "0.9.0": {}, "1.0.0": {} });

        expect(pickTypesVersion("@types/x", packument, { major: 0, minor: 3 })).toStrictEqual({ version: "0.3.7" });
        expect(pickTypesVersion("@types/x", packument, { major: 0, minor: 5 })).toStrictEqual({ reason: "no stable release on 0.5" });
    });

    it("never picks a prerelease", () => {
        expect.assertions(1);

        expect(pickTypesVersion("@types/x", packumentOf({ "4.0.0-beta.1": {} }), { major: 4, minor: 0 })).toStrictEqual({ reason: "no stable release on major 4" });
    });

    it("names the major when the package has none for it", () => {
        expect.assertions(1);

        expect(pickTypesVersion("@types/x", packumentOf({ "3.0.0": {} }), { major: 4, minor: 0 })).toStrictEqual({ reason: "no stable release on major 4" });
    });

    it("skips when the newest release on the major is a deprecated stub, even if an older one is not deprecated", () => {
        expect.assertions(1);

        const packument = packumentOf({ "4.0.0": {}, "4.0.1": { deprecated: "This is a stub types definition.\n x provides its own types." } });

        expect(pickTypesVersion("@types/x", packument, { major: 4, minor: 0 })).toStrictEqual({
            reason: "@types/x@4.0.1 is deprecated (This is a stub types definition. x provides its own types.)",
        });
    });

    it("passes over releases younger than the release-age window", () => {
        expect.assertions(2);

        const packument = packumentOf(
            { "4.0.0": {}, "4.0.1": {} },
            { "4.0.0": "2026-10-01T00:00:00Z", "4.0.1": "2026-11-30T12:00:00Z" },
        );

        expect(pickTypesVersion("@types/x", packument, { major: 4, minor: 0 }, { minutes: 2880 }, now)).toStrictEqual({ version: "4.0.0" });
        expect(pickTypesVersion("@types/x", packument, { major: 4, minor: 0 }, { minutes: 100_000 }, now)).toStrictEqual({
            reason: "every release on major 4 is younger than the 100000-minute release-age window",
        });
    });

    it("does not hold back a release whose publish time is missing or unreadable", () => {
        expect.assertions(2);

        expect(pickTypesVersion("@types/x", packumentOf({ "4.0.1": {} }), { major: 4, minor: 0 }, { minutes: 2880 }, now)).toStrictEqual({ version: "4.0.1" });
        expect(pickTypesVersion("@types/x", packumentOf({ "4.0.1": {} }, { "4.0.1": "not a date" }), { major: 4, minor: 0 }, { minutes: 2880 }, now)).toStrictEqual({ version: "4.0.1" });
    });

    it("lets an excluded package ignore the release-age window", () => {
        expect.assertions(1);

        const packument = packumentOf({ "4.0.1": {} }, { "4.0.1": "2026-11-30T12:00:00Z" });

        expect(pickTypesVersion("@types/x", packument, { major: 4, minor: 0 }, { excludes: ["@types/*"], minutes: 2880 }, now)).toStrictEqual({ version: "4.0.1" });
    });
});

describe(saveTypes, () => {
    let directory: string;

    const install = (name: string, manifest: Record<string, unknown>): void => {
        const packageDirectory = join(directory, "node_modules", name);

        mkdirSync(packageDirectory, { recursive: true });
        writeFileSync(join(packageDirectory, "package.json"), JSON.stringify(manifest));
        mocks.findInstalledPackage.mockImplementation((_from: string, wanted: string) => (wanted === name ? { directory: packageDirectory, manifest } : undefined));
    };

    const run = async (packages: string[], overrides: Partial<Parameters<typeof saveTypes>[0]> = {}) => {
        const installer = vi.fn(() => 0);
        const checks = vi.fn(async (specs: string[]) => specs);

        await saveTypes({ checks, install: installer, packages, targetDirectory: directory, workspaceRoot: directory, ...overrides });

        return { checks, installer };
    };

    beforeEach(() => {
        directory = mkdtempSync(join(tmpdir(), "vis-save-types-"));
        writeFileSync(join(directory, "package.json"), JSON.stringify({ name: "app" }));
        mocks.findInstalledPackage.mockReset();
        mocks.getPackument.mockReset();
        mocks.info.mockReset();
    });

    afterEach(() => {
        rmSync(directory, { force: true, recursive: true });
    });

    it("saves the newest release on the installed major of a package that ships no types", async () => {
        expect.assertions(3);

        install("express", { main: "index.js", version: "4.19.2" });
        mocks.getPackument.mockResolvedValue(packumentOf({ "4.17.21": {}, "5.0.0": {} }));

        const { checks, installer } = await run(["express"]);

        expect(mocks.getPackument).toHaveBeenCalledWith("@types/express", { workspaceRoot: directory });
        expect(checks).toHaveBeenCalledWith(["@types/express@4.17.21"]);
        expect(installer).toHaveBeenCalledWith(["@types/express@4.17.21"]);
    });

    it("does not let a manifest entry that leaves the package hide a missing declaration file", async () => {
        expect.assertions(2);

        // `node_modules/foo/../../escape.d.ts` is a file of the consuming project, not of the package.
        writeFileSync(join(directory, "escape.d.ts"), "export {};");
        install("foo", { main: "../../escape.js", version: "1.0.0" });
        mocks.getPackument.mockResolvedValue(packumentOf({ "1.0.0": {} }));

        const { installer } = await run(["foo"]);

        expect(mocks.getPackument).toHaveBeenCalledWith("@types/foo", expect.anything());
        expect(installer).toHaveBeenCalledWith(["@types/foo@1.0.0"]);
    });

    it("skips a package that is linked from outside node_modules, such as a workspace package", async () => {
        expect.assertions(3);

        const local = join(directory, "packages", "shared");
        const linked = join(directory, "node_modules", "@acme", "shared");

        mkdirSync(local, { recursive: true });
        writeFileSync(join(local, "package.json"), JSON.stringify({ name: "@acme/shared", version: "1.0.0" }));
        mkdirSync(join(directory, "node_modules", "@acme"), { recursive: true });
        symlinkSync(local, linked, "dir");
        mocks.findInstalledPackage.mockImplementation(() => { return { directory: linked, manifest: { version: "1.0.0" } }; });

        const { installer } = await run(["@acme/shared"]);

        expect(mocks.getPackument).not.toHaveBeenCalled();
        expect(installer).not.toHaveBeenCalled();
        expect(mocks.info).toHaveBeenCalledWith("skipped @types/acme__shared: @acme/shared is a local package, not a registry release");
    });

    it("maps a scoped package to its double-underscore types name", async () => {
        expect.assertions(2);

        install("@scope/name", { version: "2.1.0" });
        mocks.getPackument.mockResolvedValue(packumentOf({ "2.0.5": {} }));

        const { installer } = await run(["@scope/name@^2"]);

        expect(installer).toHaveBeenCalledWith(["@types/scope__name@2.0.5"]);
        expect(mocks.getPackument).toHaveBeenCalledWith("@types/scope__name", expect.anything());
    });

    it("does nothing for a package that ships its own types", async () => {
        expect.assertions(3);

        install("zod", { types: "./index.d.ts", version: "3.0.0" });

        const { installer } = await run(["zod"]);

        expect(mocks.getPackument).not.toHaveBeenCalled();
        expect(installer).not.toHaveBeenCalled();
        expect(mocks.info).not.toHaveBeenCalled();
    });

    it("keeps an @types package the project already lists in any dependency field", async () => {
        expect.assertions(2);

        writeFileSync(join(directory, "package.json"), JSON.stringify({ optionalDependencies: { "@types/express": "^4" } }));
        install("express", { version: "4.19.2" });

        const { installer } = await run(["express"]);

        expect(mocks.getPackument).not.toHaveBeenCalled();
        expect(installer).not.toHaveBeenCalled();
    });

    it("ignores an @types package typed on the command line and sources that are not on the registry", async () => {
        expect.assertions(2);

        const { installer } = await run(["@types/node", "x@github:user/repo", "y@npm:z@1", "w@file:../w"]);

        expect(mocks.findInstalledPackage).not.toHaveBeenCalled();
        expect(installer).not.toHaveBeenCalled();
    });

    it("skips with a reason when there is no @types package", async () => {
        expect.assertions(2);

        install("tiny", { version: "1.0.0" });
        mocks.getPackument.mockResolvedValue(undefined);

        const { installer } = await run(["tiny"]);

        expect(mocks.info).toHaveBeenCalledWith("skipped @types/tiny: no such package on the registry");
        expect(installer).not.toHaveBeenCalled();
    });

    it("skips with a reason when only a deprecated stub exists", async () => {
        expect.assertions(1);

        install("chalk", { version: "2.4.0" });
        mocks.getPackument.mockResolvedValue(packumentOf({ "2.2.0": { deprecated: "stub" } }));

        await run(["chalk"]);

        expect(mocks.info).toHaveBeenCalledWith("skipped @types/chalk: @types/chalk@2.2.0 is deprecated (stub)");
    });

    it("skips instead of throwing when the registry lookup fails", async () => {
        expect.assertions(2);

        install("express", { version: "4.19.2" });
        mocks.getPackument.mockRejectedValue(new Error("Registry returned 503 for @types/express"));

        const { installer } = await run(["express"]);

        expect(mocks.info).toHaveBeenCalledWith("skipped @types/express: lookup failed (Registry returned 503 for @types/express)");
        expect(installer).not.toHaveBeenCalled();
    });

    it("skips when the package is not installed", async () => {
        expect.assertions(1);

        mocks.findInstalledPackage.mockReturnValue(undefined);

        await run(["express"]);

        expect(mocks.info).toHaveBeenCalledWith("skipped @types/express: express is not installed under node_modules, so its typings cannot be checked");
    });

    it("skips when a pre-add check stops the @types package", async () => {
        expect.assertions(2);

        install("express", { version: "4.19.2" });
        mocks.getPackument.mockResolvedValue(packumentOf({ "4.17.21": {} }));

        const { installer } = await run(["express"], { checks: vi.fn(async () => undefined) });

        expect(mocks.info).toHaveBeenCalledWith("skipped @types/express: a pre-add check did not let it through");
        expect(installer).not.toHaveBeenCalled();
    });

    it("skips every planned package when the package manager fails", async () => {
        expect.assertions(1);

        install("express", { version: "4.19.2" });
        mocks.getPackument.mockResolvedValue(packumentOf({ "4.17.21": {} }));

        await run(["express"], { install: () => 7 });

        expect(mocks.info).toHaveBeenCalledWith("skipped @types/express: the package manager exited with code 7");
    });

    it("treats a package manager that throws as a failed run", async () => {
        expect.assertions(1);

        install("express", { version: "4.19.2" });
        mocks.getPackument.mockResolvedValue(packumentOf({ "4.17.21": {} }));

        await run(["express"], {
            install: () => {
                throw new Error("spawn failed");
            },
        });

        expect(mocks.info).toHaveBeenCalledWith("skipped @types/express: the package manager exited with code 1");
    });
});
