/**
 * `release generate` attributes a commit to a package three ways: the directory that holds the file, a
 * `packages.&lt;name>.additionalPaths` claim (the same matcher `release check` uses), and, for a file nothing else
 * holds, the package at the workspace root.
 */

import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { access, mkdir, readdir, readFile, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, describe, expect, it } from "vitest";

import { runGenerate } from "../../../src/release/core/generate/run";
import { createShellRunner } from "../../../src/release/core/shell-runner";
import type { PerPackageReleaseConfig, WorkspacePackage } from "../../../src/release/types";

const testFs = { access, mkdir, readdir, readFile, rm, stat, writeFile } as never;

const git = (cwd: string, ...args: string[]): void => {
    execFileSync("git", args, { cwd, stdio: "pipe" });
};

const makePackage = (cwd: string, name: string, directory: string): WorkspacePackage => {
    const dir = directory === "" ? cwd : join(cwd, directory);

    return { dir, manifest: { name, version: "1.0.0" }, manifestPath: join(dir, "package.json"), name, private: false, version: "1.0.0" };
};

const write = (cwd: string, file: string, content: string): void => {
    mkdirSync(join(cwd, file, ".."), { recursive: true });
    writeFileSync(join(cwd, file), content);
};

/** A root package plus `packages/cli` and `packages/cli/plugin` (nested), with docs and an app folder outside both. */
const setupFixture = (): { cwd: string; packages: WorkspacePackage[]; rootSha: string } => {
    const cwd = mkdtempSync(join(tmpdir(), "vis-generate-owners-"));

    write(cwd, "package.json", `${JSON.stringify({ name: "root-app", version: "1.0.0" })}\n`);
    write(cwd, "packages/cli/package.json", `${JSON.stringify({ name: "@scope/cli", version: "1.0.0" })}\n`);
    write(cwd, "packages/cli/plugin/package.json", `${JSON.stringify({ name: "@scope/plugin", version: "1.0.0" })}\n`);
    write(cwd, "packages/cli/plugin/index.ts", "export {};\n");
    write(cwd, "docs/cli/intro.md", "intro\n");
    write(cwd, "app/index.ts", "export {};\n");

    git(cwd, "init", "-q", "--initial-branch", "main");
    git(cwd, "config", "user.email", "test@test");
    git(cwd, "config", "user.name", "Test");
    git(cwd, "config", "commit.gpgsign", "false");
    git(cwd, "add", ".");
    git(cwd, "commit", "-q", "-m", "chore: initial");

    const rootSha = execFileSync("git", ["rev-parse", "HEAD"], { cwd, encoding: "utf8" }).trim();

    return {
        cwd,
        packages: [makePackage(cwd, "root-app", ""), makePackage(cwd, "@scope/cli", "packages/cli"), makePackage(cwd, "@scope/plugin", "packages/cli/plugin")],
        rootSha,
    };
};

const commitFile = (cwd: string, file: string, subject: string): void => {
    write(cwd, file, `${subject}\n`);
    git(cwd, "add", ".");
    git(cwd, "commit", "-q", "-m", subject);
};

const bumped = async (
    fixture: { cwd: string; packages: WorkspacePackage[]; rootSha: string },
    options: { additionalPaths?: Record<string, string[]>; packages?: WorkspacePackage[]; workspaceDirs?: string[] } = {},
): Promise<string[]> => {
    const perPackageConfig = new Map<string, PerPackageReleaseConfig>(Object.entries(options.additionalPaths ?? {}).map(([name, additionalPaths]) => [name, { additionalPaths }]));
    const result = await runGenerate({
        config: {},
        cwd: fixture.cwd,
        dryRun: true,
        from: fixture.rootSha,
        fs: testFs,
        packages: options.packages ?? fixture.packages,
        perPackageConfig,
        runner: createShellRunner(),
        workspaceDirs: options.workspaceDirs,
    });

    if (result.status === "failed") {
        throw new Error(result.error);
    }

    return result.status === "no-changes" ? [] : [...result.bumps.keys()].toSorted();
};

describe("generate: which package a file belongs to", () => {
    let cwd: string | undefined;

    afterEach(async () => {
        if (cwd) {
            await rm(cwd, { force: true, recursive: true });
            cwd = undefined;
        }
    });

    it("assigns a commit that only touches an additionalPaths glob to the package that lists it", async () => {
        expect.hasAssertions();

        const fixture = setupFixture();

        cwd = fixture.cwd;
        commitFile(cwd, "docs/cli/intro.md", "docs: reword the intro");

        // The root package is left out: this is about the claim, not the fallback.
        const packages = fixture.packages.slice(1);

        await expect(bumped(fixture, { packages })).resolves.toStrictEqual([]);
        await expect(bumped(fixture, { additionalPaths: { "@scope/cli": ["docs/cli/**"] }, packages })).resolves.toStrictEqual(["@scope/cli"]);
    });

    it("counts a claim on top of the directory's own package", async () => {
        expect.hasAssertions();

        const fixture = setupFixture();

        cwd = fixture.cwd;
        commitFile(cwd, "packages/cli/plugin/index.ts", "fix: plugin");

        await expect(bumped(fixture, { additionalPaths: { "@scope/cli": ["packages/cli/plugin/**"] } })).resolves.toStrictEqual(["@scope/cli", "@scope/plugin"]);
    });

    it("assigns a file outside every other package to the workspace-root package", async () => {
        expect.hasAssertions();

        const fixture = setupFixture();

        cwd = fixture.cwd;
        commitFile(cwd, "app/index.ts", "feat: change the app");

        await expect(bumped(fixture)).resolves.toStrictEqual(["root-app"]);
    });

    it("leaves the root package out when it is not part of the release", async () => {
        expect.hasAssertions();

        const fixture = setupFixture();

        cwd = fixture.cwd;
        commitFile(cwd, "app/index.ts", "feat: change the app");

        await expect(bumped(fixture, { packages: fixture.packages.slice(1) })).resolves.toStrictEqual([]);
    });

    it("does not give the root package a file a package holds or claims", async () => {
        expect.hasAssertions();

        const fixture = setupFixture();

        cwd = fixture.cwd;
        commitFile(cwd, "packages/cli/plugin/index.ts", "fix: plugin");
        commitFile(cwd, "docs/cli/intro.md", "docs: reword the intro");

        await expect(bumped(fixture, { additionalPaths: { "@scope/cli": ["docs/cli/**"] } })).resolves.toStrictEqual(["@scope/cli", "@scope/plugin"]);
    });

    it("gives a nested package its own files, not the package around it", async () => {
        expect.hasAssertions();

        const fixture = setupFixture();

        cwd = fixture.cwd;
        commitFile(cwd, "packages/cli/plugin/index.ts", "fix: plugin");

        await expect(bumped(fixture)).resolves.toStrictEqual(["@scope/plugin"]);
    });

    it("does not give the root package a file of a workspace package that is not released", async () => {
        expect.hasAssertions();

        const fixture = setupFixture();

        cwd = fixture.cwd;
        commitFile(cwd, "app/index.ts", "feat: change the app");

        await expect(bumped(fixture, { workspaceDirs: [fixture.cwd, join(fixture.cwd, "app")] })).resolves.toStrictEqual([]);
    });

    it("does not count the change files themselves as a change to the root package", async () => {
        expect.hasAssertions();

        const fixture = setupFixture();

        cwd = fixture.cwd;
        commitFile(cwd, ".vis/release/brave-fox.md", "chore: add a change file");

        await expect(bumped(fixture)).resolves.toStrictEqual([]);
    });
});

describe("generate: a workspace that is a subdirectory of the git repository", () => {
    let repo: string | undefined;

    afterEach(async () => {
        if (repo) {
            await rm(repo, { force: true, recursive: true });
            repo = undefined;
        }
    });

    it("judges files by their path in the workspace, and ignores what lies outside it", async () => {
        expect.hasAssertions();

        repo = mkdtempSync(join(tmpdir(), "vis-generate-subdir-"));

        const cwd = join(repo, "js");

        write(cwd, "package.json", `${JSON.stringify({ name: "root-app", version: "1.0.0" })}\n`);
        write(cwd, "packages/app/package.json", `${JSON.stringify({ name: "@scope/app", version: "1.0.0" })}\n`);
        write(repo, "other/x.py", "print()\n");
        git(repo, "init", "-q", "--initial-branch", "main");
        git(repo, "config", "user.email", "test@test");
        git(repo, "config", "user.name", "Test");
        git(repo, "config", "commit.gpgsign", "false");
        git(repo, "add", ".");
        git(repo, "commit", "-q", "-m", "chore: initial");

        const rootSha = execFileSync("git", ["rev-parse", "HEAD"], { cwd: repo, encoding: "utf8" }).trim();

        commitFile(repo, "other/x.py", "feat!: change the python side");
        commitFile(repo, "js/packages/app/index.ts", "fix: app");

        const result = await runGenerate({
            config: {},
            cwd,
            dryRun: true,
            from: rootSha,
            fs: testFs,
            packages: [makePackage(cwd, "root-app", ""), makePackage(cwd, "@scope/app", "packages/app")],
            runner: createShellRunner(),
        });

        expect(result.status === "dry-run" ? [...result.bumps] : result).toStrictEqual([["@scope/app", "patch"]]);
    });
});
