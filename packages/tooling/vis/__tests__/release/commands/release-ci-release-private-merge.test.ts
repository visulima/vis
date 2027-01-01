/**
 * The push that merges a release pull request leaves no change file, so `ci release` has no plan to publish.
 * What the release commit versioned is found by its manifest version instead, which no tag follows yet. For
 * private packages with `privatePackages.tag` that is a tag (and nothing sent to a registry).
 *
 * Real git: a work clone and a local bare remote. Nothing here can reach a registry.
 */

import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { access, mkdir, readdir, readFile, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";

import { afterEach, describe, expect, it } from "vitest";

import execute from "../../../src/commands/release/ci/release/handler";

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

/** A private package at 0.0.0 (tagged `v0.0.0` unless `seedTag` is off), then versioned to 0.1.0 by a release commit (the merged release PR). */
const setupMergedRelease = (release: Record<string, unknown>, options: { seedTag?: boolean; versionSubject?: string } = {}): Fixture => {
    const { seedTag = true, versionSubject = "release: version packages [skip ci]" } = options;
    const root = mkdtempSync(join(tmpdir(), "vis-private-merge-"));
    const remote = join(root, "remote.git");
    const cwd = join(root, "work");

    execFileSync("git", ["init", "-q", "--bare", "--initial-branch", "main", remote]);
    mkdirSync(join(cwd, "packages", "app"), { recursive: true });
    mkdirSync(join(cwd, ".vis", "release"), { recursive: true });
    writeFileSync(join(cwd, ".vis", "release", ".gitkeep"), "");
    writeFileSync(join(cwd, ".gitignore"), "node_modules\n");
    writeFileSync(join(cwd, "pnpm-workspace.yaml"), "packages:\n  - 'packages/*'\n");
    writeJson(join(cwd, "package.json"), { name: "fixture-root", packageManager: "pnpm@10.32.1", private: true, version: "0.0.0" });
    writeJson(join(cwd, "packages", "app", "package.json"), { name: "@scope/app", private: true, version: "0.0.0" });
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

    writeJson(join(cwd, "packages", "app", "package.json"), { name: "@scope/app", private: true, version: "0.1.0" });
    git(cwd, "add", ".");
    git(cwd, "commit", "-q", "-m", versionSubject);
    git(cwd, "push", "-q", "origin", "main");

    return { cwd, remote, root };
};

const run = async (fixture: Fixture, options: Record<string, unknown> = {}): Promise<string> => {
    const lines: string[] = [];
    const log = (prefix: string) => (message: string) => lines.push(`${prefix}${message}`);

    await execute({
        fs: testFs,
        logger: { error: log("E "), info: log(""), warn: log("W ") },
        options: { channel: "main", publishMissing: true, ...options },
        workspaceRoot: fixture.cwd,
    } as never);

    return lines.join("\n");
};

/** An `npm` first on PATH that records every call and fails it, so any registry access shows up. */
const trapNpm = (fixture: Fixture): { calls: () => string; restore: () => void } => {
    const bin = join(fixture.root, "bin");
    const log = join(fixture.root, "npm-calls.log");
    const previous = process.env["PATH"];

    mkdirSync(bin);
    writeFileSync(join(bin, "npm"), `#!/bin/sh\necho "$@" >> "${log}"\nexit 1\n`);
    chmodSync(join(bin, "npm"), 0o755);
    process.env["PATH"] = `${bin}${delimiter}${previous ?? ""}`;

    return {
        calls: () => (existsSync(log) ? execFileSync("cat", [log], { encoding: "utf8" }) : ""),
        restore: () => {
            process.env["PATH"] = previous;
        },
    };
};

const remoteTags = (fixture: Fixture): string[] =>
    git(fixture.remote, "tag", "--list")
        .split("\n")
        .filter(Boolean)
        .toSorted();

// The sibling ci-release suites skip Windows for the same reason: their git and shell children hang there. The `npm` trap is `sh`.
describe.skipIf(process.platform === "win32")("ci release on the push that merges a release PR of private packages", () => {
    let fixture: Fixture | undefined;

    afterEach(async () => {
        if (fixture) {
            await rm(fixture.root, { force: true, maxRetries: 10, recursive: true, retryDelay: 100 });
            fixture = undefined;
        }

        process.exitCode = undefined;
    });

    it("tags the versioned release on the release commit and pushes the tag", async () => {
        expect.hasAssertions();

        fixture = setupMergedRelease({ privatePackages: { tag: true, version: true } });

        const npm = trapNpm(fixture);
        let output: string;

        try {
            output = await run(fixture);
        } finally {
            npm.restore();
        }

        expect(npm.calls()).toBe("");
        expect(output).toContain("Recovered @scope/app@0.1.0");
        expect(output).toContain("private, tagged and nothing published");
        expect(output).not.toContain("dist-tag");
        expect(remoteTags(fixture)).toContain("v0.1.0");
        expect(git(fixture.remote, "rev-parse", "v0.1.0^{commit}").trim()).toBe(git(fixture.cwd, "rev-parse", "HEAD").trim());
        expect(process.exitCode ?? 0).toBe(0);
    });

    it("tags a release of a repo that was never tagged, when the release commit is the push", async () => {
        expect.hasAssertions();

        fixture = setupMergedRelease({ privatePackages: { tag: true, version: true } }, { seedTag: false });

        await run(fixture);

        expect(remoteTags(fixture)).toStrictEqual(["v0.1.0"]);
    });

    it("leaves an untagged version alone when its release commit is older than the push", async () => {
        expect.hasAssertions();

        fixture = setupMergedRelease({ privatePackages: { tag: true, version: true } }, { seedTag: false });
        writeFileSync(join(fixture.cwd, "notes.txt"), "later\n");
        git(fixture.cwd, "add", ".");
        git(fixture.cwd, "commit", "-q", "-m", "docs: a later commit");
        git(fixture.cwd, "push", "-q", "origin", "main");

        const output = await run(fixture);

        expect(remoteTags(fixture)).toStrictEqual([]);
        expect(output).toContain("is not part of this push");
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
