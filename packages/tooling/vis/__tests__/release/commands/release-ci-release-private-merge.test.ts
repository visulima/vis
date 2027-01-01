/**
 * The push that merges a release pull request leaves no change file, so `ci release` has no plan to publish.
 * What the release commit versioned is found by its manifest version instead, which no tag follows yet. For
 * private packages with `privatePackages.tag` that is a tag (and nothing sent to a registry).
 *
 * Real git: a work clone and a local bare remote. The publishing actions that talk to npm are replaced by spies
 * that throw, so a call to one fails the run instead of reaching a registry.
 */

import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { access, mkdir, readdir, readFile, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import execute from "../../../src/commands/release/ci/release/handler";
import { NativeAddonVersionActions } from "../../../src/release/core/version-actions/native-addon";
import { NpmVersionActions } from "../../../src/release/core/version-actions/npm";

const testFs = { access, mkdir, readdir, readFile, rm, stat, writeFile } as never;

const git = (cwd: string, ...args: string[]): string => execFileSync("git", args, { cwd, encoding: "utf8", stdio: "pipe" });

const writeJson = (path: string, value: unknown): void => {
    writeFileSync(path, `${JSON.stringify(value, null, 4)}\n`);
};

interface Fixture {
    cwd: string;
    remote: string;
    root: string;
}

interface SetupOptions {
    /** The release PR lands as a merge commit, after `main` changed the package meanwhile. */
    mergeCommit?: boolean;
    /** The package manifest carries a `napi` field, which selects the npm publisher for a native addon. */
    napi?: boolean;
    /** Tag the initial commit `v0.0.0`. Default: yes. */
    seedTag?: boolean;
    versionSubject?: string;
}

/** A private package at 0.0.0, then versioned to 0.1.0 by a release commit: the merged release PR. */
const setupMergedRelease = (release: Record<string, unknown>, options: SetupOptions = {}): Fixture => {
    const { mergeCommit = false, napi = false, seedTag = true, versionSubject = "release: version packages [skip ci]" } = options;
    const root = mkdtempSync(join(tmpdir(), "vis-private-merge-"));
    const remote = join(root, "remote.git");
    const cwd = join(root, "work");
    const manifest = (version: string): unknown => {
        return { name: "@scope/app", private: true, version, ...(napi ? { napi: { name: "app" } } : {}) };
    };

    execFileSync("git", ["init", "-q", "--bare", "--initial-branch", "main", remote]);
    mkdirSync(join(cwd, "packages", "app"), { recursive: true });
    mkdirSync(join(cwd, ".vis", "release"), { recursive: true });
    writeFileSync(join(cwd, ".vis", "release", ".gitkeep"), "");
    writeFileSync(join(cwd, ".gitignore"), "node_modules\n");
    writeFileSync(join(cwd, "pnpm-workspace.yaml"), "packages:\n  - 'packages/*'\n");
    writeJson(join(cwd, "package.json"), { name: "fixture-root", packageManager: "pnpm@10.32.1", private: true, version: "0.0.0" });
    writeJson(join(cwd, "packages", "app", "package.json"), manifest("0.0.0"));
    writeFileSync(
        join(cwd, "vis.config.cjs"),
        `module.exports = ${JSON.stringify({
            release: {
                acknowledgeUnstable: true,
                channels: { main: { mode: "version-pr", tag: "latest" } },
                defaultManaged: true,
                packages: { "@scope/app": { releaseTagPattern: "v{version}" } },
                ...release,
            },
        })};\n`,
    );

    git(cwd, "init", "-q", "--initial-branch", "main");
    git(cwd, "config", "user.email", "test@test");
    git(cwd, "config", "user.name", "Test");
    git(cwd, "config", "commit.gpgsign", "false");
    git(cwd, "config", "tag.gpgsign", "false");
    git(cwd, "remote", "add", "origin", remote);
    git(cwd, "add", ".");
    git(cwd, "commit", "-q", "-m", "chore: initial");

    if (seedTag) {
        git(cwd, "tag", "-a", "-m", "v0.0.0", "v0.0.0");
    }

    git(cwd, "push", "-q", "origin", "main", "--tags");

    if (mergeCommit) {
        git(cwd, "switch", "-q", "-c", "release-branch");
    }

    writeJson(join(cwd, "packages", "app", "package.json"), manifest("0.1.0"));
    git(cwd, "add", ".");
    git(cwd, "commit", "-q", "-m", versionSubject);

    if (mergeCommit) {
        git(cwd, "switch", "-q", "main");
        writeFileSync(join(cwd, "packages", "app", "index.ts"), "export {};\n");
        git(cwd, "add", ".");
        git(cwd, "commit", "-q", "-m", "fix(app): changed while the release PR was open");
        git(cwd, "merge", "-q", "--no-ff", "-m", "Merge pull request #1 from release-branch", "release-branch");
    }

    git(cwd, "push", "-q", "origin", "main");

    return { cwd, remote, root };
};

const run = async (fixture: Fixture, options: Record<string, unknown> = {}, cwd = fixture.cwd): Promise<string> => {
    const lines: string[] = [];
    const log = (prefix: string) => (message: string) => lines.push(`${prefix}${message}`);

    await execute({
        fs: testFs,
        logger: { error: log("E "), info: log(""), warn: log("W ") },
        options: { channel: "main", publishMissing: true, ...options },
        workspaceRoot: cwd,
    } as never);

    return lines.join("\n");
};

const remoteTags = (fixture: Fixture): string[] =>
    git(fixture.remote, "tag", "--list")
        .split("\n")
        .filter(Boolean)
        .toSorted();

// The sibling ci-release suites skip Windows for the same reason: their git children hang there.
describe.skipIf(process.platform === "win32")("ci release on the push that merges a release PR of private packages", () => {
    let fixture: Fixture | undefined;
    const npmPublish = vi.spyOn(NpmVersionActions.prototype, "publish");
    const addonPublish = vi.spyOn(NativeAddonVersionActions.prototype, "publish");

    beforeEach(() => {
        npmPublish.mockRejectedValue(new Error("npm publish must not run for a private package"));
        addonPublish.mockRejectedValue(new Error("native-addon publish must not run for a private package"));
    });

    afterEach(async () => {
        npmPublish.mockReset();
        addonPublish.mockReset();

        if (fixture) {
            await rm(fixture.root, { force: true, maxRetries: 10, recursive: true, retryDelay: 100 });
            fixture = undefined;
        }

        process.exitCode = undefined;
    });

    it("tags the versioned release on the release commit and pushes the tag", async () => {
        expect.hasAssertions();

        fixture = setupMergedRelease({ privatePackages: { tag: true, version: true } });

        const output = await run(fixture);

        expect(output).toContain("Recovered @scope/app@0.1.0");
        expect(output).toContain("private, tagged and nothing published");
        expect(output).not.toContain("dist-tag");
        expect(remoteTags(fixture)).toContain("v0.1.0");
        expect(git(fixture.remote, "rev-parse", "v0.1.0^{commit}").trim()).toBe(git(fixture.cwd, "rev-parse", "HEAD").trim());
        expect(process.exitCode ?? 0).toBe(0);
        expect(npmPublish).not.toHaveBeenCalled();
        expect(addonPublish).not.toHaveBeenCalled();
    });

    it("never hands a private package with a napi field to the npm publisher", async () => {
        expect.hasAssertions();

        fixture = setupMergedRelease({ privatePackages: { tag: true, version: true } }, { napi: true });

        await run(fixture);

        expect(remoteTags(fixture)).toContain("v0.1.0");
        expect(npmPublish).not.toHaveBeenCalled();
        expect(addonPublish).not.toHaveBeenCalled();
    });

    it("never hands a private package to the npm publisher when the config asks for it", async () => {
        expect.hasAssertions();

        fixture = setupMergedRelease({ packages: { "@scope/app": { releaseTagPattern: "v{version}", versionActions: "npm" } }, privatePackages: { tag: true, version: true } });

        await run(fixture);

        expect(remoteTags(fixture)).toContain("v0.1.0");
        expect(npmPublish).not.toHaveBeenCalled();
    });

    it("tags a release of a repo that was never tagged, when the release commit is the push", async () => {
        expect.hasAssertions();

        fixture = setupMergedRelease({ privatePackages: { tag: true, version: true } }, { seedTag: false });

        await run(fixture);

        expect(remoteTags(fixture)).toStrictEqual(["v0.1.0"]);
    });

    it("tags the release when the PR landed as a merge commit after the package changed on main", async () => {
        expect.hasAssertions();

        fixture = setupMergedRelease({ privatePackages: { tag: true, version: true } }, { mergeCommit: true });

        const output = await run(fixture);

        expect(remoteTags(fixture)).toContain("v0.1.0");
        expect(output).not.toContain("E ");
    });

    it("leaves an untagged version alone when its release commit is older than the push, without noise", async () => {
        expect.hasAssertions();

        fixture = setupMergedRelease({ privatePackages: { tag: true, version: true } }, { seedTag: false });
        writeFileSync(join(fixture.cwd, "notes.txt"), "later\n");
        git(fixture.cwd, "add", ".");
        git(fixture.cwd, "commit", "-q", "-m", "docs: a later commit");
        git(fixture.cwd, "push", "-q", "origin", "main");

        const output = await run(fixture);

        expect(remoteTags(fixture)).toStrictEqual([]);
        expect(output).not.toContain("Not recovering");
    });

    it("recovers nothing from a shallow clone, where every package looks untagged", async () => {
        expect.hasAssertions();

        fixture = setupMergedRelease({ privatePackages: { tag: true, version: true } }, { seedTag: false });

        const shallow = join(fixture.root, "shallow");

        execFileSync("git", ["clone", "-q", "--depth", "1", `file://${fixture.remote}`, shallow]);
        git(shallow, "config", "user.email", "test@test");
        git(shallow, "config", "user.name", "Test");
        git(shallow, "config", "commit.gpgsign", "false");
        git(shallow, "config", "tag.gpgsign", "false");

        const output = await run(fixture, {}, shallow);

        expect(remoteTags(fixture)).toStrictEqual([]);
        expect(output).toContain("shallow clone");
    });

    it("recovers the merged release before --generate would derive the same bumps again", async () => {
        expect.hasAssertions();

        fixture = setupMergedRelease({ privatePackages: { tag: true, version: true } });

        const output = await run(fixture, { generate: true });

        expect(remoteTags(fixture)).toContain("v0.1.0");
        expect(output).not.toContain("maintaining release PR");
    });

    it("tags nothing when privatePackages.tag is off", async () => {
        expect.hasAssertions();

        fixture = setupMergedRelease({ privatePackages: { tag: false, version: true } });

        await run(fixture);

        expect(remoteTags(fixture)).toStrictEqual(["v0.0.0"]);
    });

    it("tags nothing with --no-publish-missing", async () => {
        expect.hasAssertions();

        fixture = setupMergedRelease({ privatePackages: { tag: true, version: true } });

        await run(fixture, { publishMissing: false });

        expect(remoteTags(fixture)).toStrictEqual(["v0.0.0"]);
    });

    it("finds the untagged version with `publish --missing` too", async () => {
        expect.hasAssertions();

        fixture = setupMergedRelease({ privatePackages: { tag: true, version: true } });

        const { buildContext, findMissingReleases } = await import("../../../src/release/core/orchestrator");
        const found = await findMissingReleases(await buildContext({ channel: "main", cwd: fixture.cwd }), {
            registryProbe: async () => {
                throw new Error("a private package must never be looked up on the registry");
            },
        });

        expect(found.missing.map((entry) => `${entry.name}@${entry.version}`)).toStrictEqual(["@scope/app@0.1.0"]);
    });
});
