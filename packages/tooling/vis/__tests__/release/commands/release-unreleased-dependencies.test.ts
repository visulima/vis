/**
 * `release.unreleasedDependencies` as `ci release` and `release generate` run it, on a real git repository.
 * Publishing and applying the plan are stubbed; what is checked is what each command reports and writes.
 */

import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { access, mkdir, readdir, readFile, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const testFs = { access, mkdir, readdir, readFile, rm, stat, writeFile } as never;

vi.mock(import("../../../src/release/core/orchestrator"), async (importOriginal) => {
    const actual = await importOriginal<typeof import("../../../src/release/core/orchestrator")>();

    return {
        ...actual,
        applyContext: vi.fn(async () => {
            return { changedFiles: [], deletedFiles: [], plan: { consumedChangeFiles: [], releases: [], warnings: [] } };
        }),
        publishContext: vi.fn(async () => {
            return { failed: [], published: [], skipped: [], tags: [], tagsPushed: false };
        }),
    };
});

vi.mock(import("../../../src/release/core/git"), async (importOriginal) => {
    const actual = await importOriginal<typeof import("../../../src/release/core/git")>();

    return { ...actual, pushBranchWithRebase: vi.fn(async () => 0) };
});

const git = (cwd: string, ...args: string[]): string => execFileSync("git", args, { cwd, encoding: "utf8", stdio: "pipe" });

const write = (cwd: string, file: string, content: string): void => {
    mkdirSync(dirname(join(cwd, file)), { recursive: true });
    writeFileSync(join(cwd, file), content);
};

/** `@scope/a` depends on `@scope/b`; both tagged at 1.0.0, then a change to each. */
const setup = (release: Record<string, unknown>): string => {
    const cwd = mkdtempSync(join(tmpdir(), "vis-unreleased-cmd-"));

    write(cwd, "package.json", `${JSON.stringify({ name: "fixture-root", packageManager: "pnpm@10.32.1", private: true, version: "0.0.0" })}\n`);
    write(cwd, "pnpm-workspace.yaml", "packages:\n  - 'packages/*'\n");
    write(cwd, ".gitignore", "node_modules\n");
    write(cwd, "packages/a/package.json", `${JSON.stringify({ dependencies: { "@scope/b": "workspace:^" }, name: "@scope/a", version: "1.0.0" })}\n`);
    write(cwd, "packages/b/package.json", `${JSON.stringify({ name: "@scope/b", version: "1.0.0" })}\n`);
    write(cwd, ".vis/release/.gitkeep", "");
    write(
        cwd,
        "vis.config.cjs",
        `module.exports = ${JSON.stringify({
            release: { acknowledgeUnstable: true, channels: { main: { mode: "auto-publish", tag: "latest" } }, defaultManaged: true, ...release },
        })};\n`,
    );

    git(cwd, "init", "-q", "--initial-branch", "main");
    git(cwd, "config", "user.email", "test@test");
    git(cwd, "config", "user.name", "Test");
    git(cwd, "config", "commit.gpgsign", "false");
    git(cwd, "config", "tag.gpgsign", "false");
    git(cwd, "add", ".");
    git(cwd, "commit", "-q", "-m", "chore: initial");
    git(cwd, "tag", "@scope/a@1.0.0");
    git(cwd, "tag", "@scope/b@1.0.0");
    write(cwd, "packages/b/src/index.ts", "export const b = 1;\n");
    git(cwd, "add", ".");
    git(cwd, "commit", "-q", "-m", "refactor(b): add an export");
    write(cwd, "packages/a/src/index.ts", "export const a = 1;\n");
    git(cwd, "add", ".");
    git(cwd, "commit", "-q", "-m", "fix(a): use it");

    return cwd;
};

const logger = (lines: string[]) => {
    return { error: (message: string) => lines.push(`E ${message}`), info: (message: string) => lines.push(message), warn: (message: string) => lines.push(`W ${message}`) };
};

describe.skipIf(process.platform === "win32")("release.unreleasedDependencies in the commands", () => {
    let cwd: string | undefined;

    beforeEach(() => {
        process.exitCode = undefined;
    });

    afterEach(async () => {
        if (cwd) {
            await rm(cwd, { force: true, maxRetries: 10, recursive: true, retryDelay: 100 });
            cwd = undefined;
        }

        process.exitCode = undefined;
    });

    const generate = async (options: Record<string, unknown>): Promise<string> => {
        const lines: string[] = [];
        const { default: execute } = await import("../../../src/commands/release/generate/handler");

        await execute({ fs: testFs, logger: logger(lines), options: { from: "@scope/a@1.0.0", name: "gen", ...options }, workspaceRoot: cwd } as never);

        return lines.join("\n");
    };

    it("generate warns by default, and names the commit the release ignores", async () => {
        expect.hasAssertions();

        cwd = setup({ ignoreCommitPattern: ["^refactor"] });

        const output = await generate({});

        expect(output).toContain("W @scope/b is not in this release but has 1 commit(s) since @scope/b@1.0.0, and @scope/a depends on it.");
        expect(output).toContain("- refactor(b): add an export");
    });

    it("generate in release mode writes the change file for the dependency next to the generated one", async () => {
        expect.hasAssertions();

        cwd = setup({ ignoreCommitPattern: ["^refactor"], unreleasedDependencies: "release" });

        const output = await generate({});
        const entries = await readdir(join(cwd, ".vis", "release"));
        const written = entries.filter((name) => name.endsWith(".md")).toSorted();

        expect(written).toStrictEqual(["gen.md", "unreleased-scope-b.md"]);
        await expect(readFile(join(cwd, ".vis", "release", "unreleased-scope-b.md"), "utf8")).resolves.toContain("- refactor(b): add an export");
        expect(output).toContain("Created .vis/release/unreleased-scope-b.md (unreleased dependency: patch)");
    });

    it("generate --dry-run writes nothing and says what it would add", async () => {
        expect.hasAssertions();

        cwd = setup({ ignoreCommitPattern: ["^refactor"], unreleasedDependencies: "release" });

        const output = await generate({ dryRun: true });

        const entries = await readdir(join(cwd, ".vis", "release"));

        expect(entries.filter((name) => name.endsWith(".md"))).toStrictEqual([]);
        expect(output).toContain("[dry-run] would also add a patch release here:");
    });

    it("generate with the mode off says nothing about it", async () => {
        expect.hasAssertions();

        cwd = setup({ unreleasedDependencies: "off" });

        await expect(generate({})).resolves.not.toContain("is not in this release");
    });

    it("ci release --generate in release mode releases the dependency with the dependent", async () => {
        expect.hasAssertions();

        cwd = setup({ ignoreCommitPattern: ["^refactor"], unreleasedDependencies: "release" });

        const lines: string[] = [];
        const { default: execute } = await import("../../../src/commands/release/ci/release/handler");

        await execute({
            fs: testFs,
            logger: logger(lines),
            options: { autoPublish: true, channel: "main", generate: true, generateFrom: "@scope/a@1.0.0", publishMissing: false },
            workspaceRoot: cwd,
        } as never);

        const output = lines.join("\n");

        expect(output).toContain("Added 1 change file(s) for dependencies with unreleased changes.");
        expect(output).toContain("Auto-publish mode — versioning + publishing 2 package(s).");
        expect(git(cwd, "diff", "--cached", "--name-only").trim().split("\n").toSorted()).toStrictEqual([
            expect.stringMatching(/^\.vis\/release\/ci-[\da-f]+-unreleased-scope-b\.md$/),
            expect.stringMatching(/^\.vis\/release\/ci-[\da-f]+\.md$/),
        ]);
    });
});
