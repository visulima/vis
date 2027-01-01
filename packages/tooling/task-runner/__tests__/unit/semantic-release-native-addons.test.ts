import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { afterEach, describe, expect, it, vi } from "vitest";

import {
    assertPackedBindings,
    findBindingRangeProblems,
    getNpmTag,
    isAlreadyPublishedError,
    patchVersionCheck,
    prepare,
    verifyConditions,
    // eslint-disable-next-line import/no-relative-packages -- workspace release script, not a package entry point
} from "../../../../../scripts/semantic-release-native-addons.mjs";

const publishError = (properties: { message?: string; stderr?: string; stdout?: string }): Error =>
    Object.assign(new Error(properties.message ?? "Command failed: pnpm publish"), properties);

describe(isAlreadyPublishedError, () => {
    it("detects the rejection when pnpm writes it to stdout", () => {
        expect.assertions(1);

        // pnpm 11 prints the registry report on stdout and leaves stderr empty,
        // so the message alone never contains the E403 text.
        const error = publishError({
            message: "Command failed: pnpm publish /repo/packages/pkg/npm/darwin-arm64 --tag latest --access public --no-git-checks\n",
            stderr: "",
            stdout: [
                "📦 @visulima/task-runner-binding-darwin-arm64@3.0.1 → https://registry.npmjs.org/",
                "[E403] 403 Forbidden - PUT https://registry.npmjs.org/@visulima%2ftask-runner-binding-darwin-arm64 - You cannot publish over the previously published versions: 3.0.1.",
            ].join("\n"),
        });

        expect(isAlreadyPublishedError(error)).toBe(true);
    });

    it("detects the rejection when it reaches the message", () => {
        expect.assertions(1);

        const error = publishError({
            message: "Command failed: npm publish\nnpm ERR! You cannot publish over the previously published versions: 3.0.1.",
        });

        expect(isAlreadyPublishedError(error)).toBe(true);
    });

    it("detects the npm legacy conflict code", () => {
        expect.assertions(1);

        expect(isAlreadyPublishedError(publishError({ message: "npm ERR! code EPUBLISHCONFLICT" }))).toBe(true);
    });

    it("does not treat an unrelated publish failure as already published", () => {
        expect.assertions(1);

        const error = publishError({
            message: "Command failed: pnpm publish",
            stderr: "[E401] 401 Unauthorized - PUT https://registry.npmjs.org/@visulima%2fvis - authentication token not found.",
            stdout: "",
        });

        expect(isAlreadyPublishedError(error)).toBe(false);
    });

    it("handles a non-Error rejection", () => {
        expect.assertions(2);

        expect(isAlreadyPublishedError("403 Forbidden: You cannot publish over the previously published versions")).toBe(true);
        expect(isAlreadyPublishedError(undefined)).toBe(false);
    });
});

describe(getNpmTag, () => {
    it.each([
        ["7.0.0-next.1", "next"],
        ["7.0.0-rc.2", "next"],
        ["7.0.0-beta.3", "beta"],
        ["7.0.0-alpha.4", "alpha"],
        ["6.8.0", "latest"],
    ])("maps %s to the %s dist-tag", (version, tag) => {
        expect(getNpmTag(version)).toBe(tag);
    });
});

describe(patchVersionCheck, () => {
    // The loader interpolates `bindingPackageVersion` at runtime; spell the placeholder out so the fixture stays a plain string.
    const versionReference = ["$", "{bindingPackageVersion}"].join("");
    const generated = [
        "if (bindingPackageVersion !== '6.7.0' && enforceVersionCheck) {",
        `  throw new Error('mismatch, expected 6.8.0 but got ${versionReference}.')`,
        "}",
    ].join("\n");

    it("rewrites the comparison literal together with the error message", () => {
        expect.assertions(3);

        const { count, patched } = patchVersionCheck(`${generated}\n${generated}`, "6.9.0");

        expect(count).toBe(2);
        expect(patched).not.toContain("6.7.0");
        expect(patched.match(/!== '6\.9\.0'/g)).toHaveLength(2);
    });

    it("fails loudly when only one of the two forms is present", () => {
        expect.assertions(1);

        expect(() => patchVersionCheck(`expected 6.8.0 but got ${versionReference}`, "6.9.0")).toThrow(/no NAPI version-check/u);
    });
});

// The four packages this plugin releases, each with the bindings under `npm/`. Their real manifests are read, not
// copied into the test: the ranges they declare are what the registry ends up with.
const repositoryRoot = fileURLToPath(new URL("../../../../../", import.meta.url));
const nativePackages = ["packages/terminal/tui", "packages/tooling/secret-scanner", "packages/tooling/task-runner", "packages/tooling/vis"];
const releasedVersion = "9.9.9-next.1";
// The fixture packs with the pnpm the repository pins, which the release uses.
const rootPackageManager = (JSON.parse(readFileSync(join(repositoryRoot, "package.json"), "utf8")) as { packageManager: string }).packageManager;

const logger = { log: vi.fn<(message: string) => void>(), warn: vi.fn<(message: string) => void>() };
const temporaryDirectories: string[] = [];

const readJson = (path: string) => JSON.parse(readFileSync(path, "utf8")) as { name: string; optionalDependencies?: Record<string, string> };

const bindingsOf = (packageDirectory: string): string[] =>
    readdirSync(join(repositoryRoot, packageDirectory, "npm"), { withFileTypes: true })
        .filter((entry) => entry.isDirectory())
        .map((entry) => entry.name);

/**
 * A pnpm workspace holding the parent's real `name` and `optionalDependencies` and its real bindings, at the version
 * `prepare` gives them; `optionalDependencies` can be replaced to stage a wrong range.
 */
const stageWorkspace = (packageDirectory: string, optionalDependencies?: Record<string, string>): string => {
    const workspace = mkdtempSync(join(tmpdir(), "native-addons-test-"));

    temporaryDirectories.push(workspace);

    const real = readJson(join(repositoryRoot, packageDirectory, "package.json"));

    writeFileSync(join(workspace, "pnpm-workspace.yaml"), 'packages:\n  - "parent"\n  - "parent/npm/*"\n');
    writeFileSync(join(workspace, "package.json"), JSON.stringify({ name: "workspace-root", packageManager: rootPackageManager, private: true }));
    mkdirSync(join(workspace, "parent", "npm"), { recursive: true });
    writeFileSync(join(workspace, "parent", "index.js"), "module.exports = {};\n");
    writeFileSync(
        join(workspace, "parent", "package.json"),
        JSON.stringify({
            files: ["index.js"],
            name: real.name,
            optionalDependencies: optionalDependencies ?? real.optionalDependencies,
            version: releasedVersion,
        }),
    );

    for (const directory of bindingsOf(packageDirectory)) {
        const binding = readJson(join(repositoryRoot, packageDirectory, "npm", directory, "package.json"));

        mkdirSync(join(workspace, "parent", "npm", directory), { recursive: true });
        writeFileSync(join(workspace, "parent", "npm", directory, "package.json"), JSON.stringify({ name: binding.name, version: releasedVersion }));
    }

    return join(workspace, "parent");
};

// `assertPackedBindings` returns nothing; a block body keeps the lint rule against returning a void expression quiet.
const packedCheck = (options: Parameters<typeof assertPackedBindings>[0]) => (): void => {
    assertPackedBindings(options);
};

const bindingNamesOf = (packageDirectory: string): string[] =>
    bindingsOf(packageDirectory).map((directory) => readJson(join(repositoryRoot, packageDirectory, "npm", directory, "package.json")).name);

const withRange = (packageDirectory: string, range: string): Record<string, string> =>
    Object.fromEntries(bindingNamesOf(packageDirectory).map((name) => [name, range]));

const packedOptionalDependencies = (parentDirectory: string): Record<string, string> => {
    const destination = mkdtempSync(join(tmpdir(), "native-addons-pack-"));

    temporaryDirectories.push(destination);
    execFileSync("pnpm", ["pack", "--ignore-scripts", "--pack-destination", destination], { cwd: parentDirectory, stdio: "pipe" });
    execFileSync("tar", ["-xzf", readdirSync(destination).find((file) => file.endsWith(".tgz")) as string, "package/package.json"], {
        cwd: destination,
        stdio: "pipe",
    });

    return readJson(join(destination, "package", "package.json")).optionalDependencies as Record<string, string>;
};

describe("binding ranges of the native parents", () => {
    afterEach(() => {
        for (const directory of temporaryDirectories.splice(0)) {
            rmSync(directory, { force: true, recursive: true });
        }
    });

    // The release runs on Linux, where `pnpm` is an executable; on Windows it is a `.cmd` shim that `execFileSync` cannot start.
    describe.skipIf(process.platform === "win32")("the packed parent", () => {
        it.each(nativePackages)("packs every binding of %s pinned to the version released with it", (packageDirectory) => {
            expect.assertions(1);

            // What `pnpm publish` sends to the registry: the manifest inside the tarball, not the one in the repository.
            expect(packedOptionalDependencies(stageWorkspace(packageDirectory))).toStrictEqual(withRange(packageDirectory, releasedVersion));
        });

        it.each(nativePackages)("lets %s through verifyConditions and the packed check", async (packageDirectory) => {
            expect.assertions(1);

            const cwd = join(repositoryRoot, packageDirectory);
            const env = { ...process.env, NPM_TOKEN: "token" };

            await verifyConditions({}, { cwd, env, logger });

            expect(
                packedCheck({
                    cwd: stageWorkspace(packageDirectory),
                    env,
                    logger,
                    platformDirs: bindingsOf(packageDirectory),
                    version: releasedVersion,
                }),
            ).not.toThrow();
        });

        it.each(nativePackages)("stops the release of %s when a binding range is a fixed one", (packageDirectory) => {
            expect.assertions(3);

            // The form the manifests had when they were published with bindings that did not match: pnpm keeps it as written.
            const cwd = stageWorkspace(packageDirectory, withRange(packageDirectory, "workspace:^0.0.1"));

            expect(packedOptionalDependencies(cwd)).toStrictEqual(withRange(packageDirectory, "^0.0.1"));

            const [first] = bindingsOf(packageDirectory);
            const manifestPath = join(cwd, "npm", first as string, "package.json");
            const before = readFileSync(manifestPath, "utf8");

            expect(packedCheck({ cwd, env: process.env, logger, platformDirs: bindingsOf(packageDirectory), version: "9.9.10-next.1" })).toThrow(
                /binding ranges do not match/u,
            );
            // The versions `prepare` publishes the bindings with are set by `prepare`, not left behind by the check.
            expect(readFileSync(manifestPath, "utf8")).toBe(before);
        });
    });

    describe.skipIf(process.platform === "win32")("a release retried after its bindings were published", () => {
        it("still checks the packed parent before it is published", async () => {
            expect.assertions(4);

            const version = "9.9.10-next.1";
            const cwd = stageWorkspace("packages/tooling/vis");
            const fakeBin = mkdtempSync(join(tmpdir(), "native-addons-bin-"));

            temporaryDirectories.push(fakeBin);

            // The loader napi-rs generates holds the version twice; `prepare` rewrites both.
            const reference = ["$", "{bindingPackageVersion}"].join("");

            writeFileSync(join(cwd, "index.js"), `if (bindingPackageVersion !== '9.9.9') { throw new Error('expected 9.9.9 but got ${reference}') }\n`);

            // `pnpm publish` is refused the way the registry refuses a version it already has; every other command is the real pnpm.
            const realPnpm = execFileSync("which", ["pnpm"], { encoding: "utf8" }).trim();
            const fakePnpm = join(fakeBin, "pnpm");

            writeFileSync(
                fakePnpm,
                `#!/bin/sh\nif [ "$1" = "publish" ]; then echo "[E403] You cannot publish over the previously published versions: ${version}."; exit 1; fi\nexec "${realPnpm}" "$@"\n`,
                { mode: 0o755 },
            );

            // No OIDC variables: the token exchange would reach the network.
            const env = { NPM_TOKEN: "token", PATH: `${fakeBin}:${process.env.PATH}` };
            const warn = vi.fn<(message: string) => void>();
            const log = vi.fn<(message: string) => void>();

            await prepare({}, { cwd, env, logger: { log, warn }, nextRelease: { version } });

            expect(warn).toHaveBeenCalledTimes(bindingsOf("packages/tooling/vis").length);
            expect(warn.mock.calls[0]?.[0]).toContain("already published, skipping");

            expect(log).toHaveBeenCalledWith(expect.stringContaining(`is pinned to ${version}`));

            expect(packedOptionalDependencies(cwd)).toStrictEqual(withRange("packages/tooling/vis", version));
        });
    });

    it("stops verifyConditions when a binding range would not follow the version", async () => {
        expect.assertions(1);

        const cwd = stageWorkspace("packages/tooling/vis", withRange("packages/tooling/vis", "workspace:^0.0.1"));

        await expect(verifyConditions({}, { cwd, env: { NPM_TOKEN: "token" }, logger })).rejects.toThrow(/"workspace:\^0\.0\.1"/u);
    });

    it("stops prepare before any binding is versioned or published", async () => {
        expect.assertions(2);

        const cwd = stageWorkspace("packages/tooling/vis", withRange("packages/tooling/vis", "workspace:^0.0.1"));
        const [first] = bindingsOf("packages/tooling/vis");
        const manifestPath = join(cwd, "npm", first as string, "package.json");
        const before = readFileSync(manifestPath, "utf8");

        // An empty PATH: reaching `pnpm publish` would fail with ENOENT instead of the range error.
        await expect(prepare({}, { cwd, env: { NPM_TOKEN: "token", PATH: "" }, logger, nextRelease: { version: "9.9.10-next.1" } })).rejects.toThrow(
            /binding ranges do not match/u,
        );

        expect(readFileSync(manifestPath, "utf8")).toBe(before);
    });
});

describe(findBindingRangeProblems, () => {
    it("reports a wrong range and a binding the parent does not list", () => {
        expect.assertions(3);

        const problems = findBindingRangeProblems({ "@scope/a": "^0.0.1", "@scope/b": "workspace:*" }, ["@scope/a", "@scope/b", "@scope/c"], ["workspace:*"]);

        expect(problems).toHaveLength(2);
        expect(problems[0]).toContain('@scope/a: "^0.0.1"');
        expect(problems[1]).toContain("@scope/c is not in optionalDependencies");
    });

    it("accepts the release version as a literal range", () => {
        expect.assertions(1);

        expect(findBindingRangeProblems({ "@scope/a": "1.2.3" }, ["@scope/a"], ["workspace:*", "1.2.3"])).toStrictEqual([]);
    });
});
