import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, symlinkSync, writeFileSync } from "node:fs";
import { rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { pushBranchWithRebase } from "../../../src/release/core/git";
import type { CommandRunner } from "../../../src/release/core/package-managers/interface";
import { createShellRunner } from "../../../src/release/core/shell-runner";

const IDENTITY = ["-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false"];

const git = (cwd: string, ...args: string[]): string => execFileSync("git", [...IDENTITY, ...args], { cwd, encoding: "utf8", stdio: "pipe" }).trim();

const commitFile = (cwd: string, file: string, content: string, message: string): string => {
    writeFileSync(join(cwd, file), content);
    git(cwd, "add", "--", file);
    git(cwd, "commit", "-qm", message);

    return git(cwd, "rev-parse", "HEAD");
};

/**
 * A bare `origin`, the release checkout at `source` (already on origin) with a
 * version commit on top, and a second clone that moves the branch.
 */
const setup = (root: string): { other: string; remote: string; source: string; work: string } => {
    const remote = join(root, "remote.git");
    const work = join(root, "work");
    const other = join(root, "other");

    execFileSync("git", ["init", "-q", "--bare", "--initial-branch", "main", remote]);
    execFileSync("git", ["clone", "-q", remote, work], { stdio: "pipe" });
    // CI runners have no global identity; the rebase needs one.
    git(work, "config", "user.name", "Test");
    git(work, "config", "user.email", "test@example.com");
    commitFile(work, "pnpm-lock.yaml", "lockfileVersion: 1\n", "chore: init");
    const source = commitFile(work, "a.txt", "a\n", "feat: a");

    git(work, "push", "-q", "origin", "HEAD:refs/heads/main");
    execFileSync("git", ["clone", "-q", remote, other], { stdio: "pipe" });
    commitFile(work, "version.txt", "1.1.0\n", "release(main): a@1.1.0 [skip ci]");

    return { other, remote, source, work };
};

const moveBranch = (other: string, file: string, content: string): string => {
    git(other, "pull", "-q", "--rebase", "origin", "main");
    const sha = commitFile(other, file, content, `fix: ${file}`);

    git(other, "push", "-q", "origin", "HEAD:refs/heads/main");

    return sha;
};

describe.skipIf(process.platform === "win32")(pushBranchWithRebase, () => {
    let root: string;
    let repo: ReturnType<typeof setup>;

    beforeEach(() => {
        root = mkdtempSync(join(tmpdir(), "vis-push-rebase-"));
        repo = setup(root);
    });

    afterEach(async () => {
        await rm(root, { force: true, recursive: true });
    });

    it("rebases the version commit onto a moved branch and pushes it", async () => {
        expect.hasAssertions();

        const concurrent = moveBranch(repo.other, "b.txt", "b\n");
        const rebases = await pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", { retries: 3, source: repo.source });

        expect(rebases).toBe(1);
        expect(git(repo.remote, "log", "-1", "--format=%s", "main")).toBe("release(main): a@1.1.0 [skip ci]");
        expect(git(repo.remote, "rev-parse", "main~1")).toBe(concurrent);
    });

    it("refuses to rebase with no retries and leaves the branch alone", async () => {
        expect.hasAssertions();

        const concurrent = moveBranch(repo.other, "b.txt", "b\n");

        await expect(pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", { retries: 0, source: repo.source })).rejects.toMatchObject({
            hint: expect.stringContaining(`tagTarget: "source"`),
        });
        expect(git(repo.remote, "rev-parse", "main")).toBe(concurrent);
        expect(git(repo.work, "rev-parse", "HEAD~1")).toBe(repo.source);
    });

    it("gives up after the configured retries while the branch keeps moving", async () => {
        expect.hasAssertions();

        const real = createShellRunner();
        let moves = 0;
        // Every push attempt races one more commit onto the branch.
        const racing: CommandRunner = {
            ...real,
            run: async (command, args, options) => {
                if (command === "git" && args[0] === "push") {
                    moves += 1;
                    moveBranch(repo.other, `race-${moves}.txt`, `${moves}\n`);
                }

                return real.run(command, args, options);
            },
        };

        await expect(pushBranchWithRebase({ cwd: repo.work, runner: racing }, "main", { retries: 2, source: repo.source })).rejects.toThrow(
            /kept moving through 2 rebase/,
        );
        expect(moves).toBe(3);
        expect(git(repo.remote, "log", "-1", "--format=%s", "main")).toBe("fix: race-3.txt");
    });

    it("takes the branch's lockfile on a lockfile conflict and amends the regenerated one", async () => {
        expect.hasAssertions();

        git(repo.work, "reset", "-q", "--hard", repo.source);
        writeFileSync(join(repo.work, "pnpm-lock.yaml"), "lockfileVersion: release\n");
        writeFileSync(join(repo.work, "version.txt"), "1.1.0\n");
        git(repo.work, "add", "--", "pnpm-lock.yaml", "version.txt");
        git(repo.work, "commit", "-qm", "release(main): a@1.1.0 [skip ci]");
        moveBranch(repo.other, "pnpm-lock.yaml", "lockfileVersion: upstream\n");

        let lockfileSeenBySync = "";

        await pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", {
            retries: 1,
            source: repo.source,
            syncLockfile: async () => {
                lockfileSeenBySync = git(repo.work, "show", "HEAD:pnpm-lock.yaml");
                writeFileSync(join(repo.work, "pnpm-lock.yaml"), "lockfileVersion: regenerated\n");
            },
        });

        expect(lockfileSeenBySync).toBe("lockfileVersion: upstream");
        expect(git(repo.remote, "show", "main:pnpm-lock.yaml")).toBe("lockfileVersion: regenerated");
        expect(git(repo.remote, "show", "main:version.txt")).toBe("1.1.0");
        expect(git(repo.remote, "log", "-1", "--format=%s", "main")).toBe("release(main): a@1.1.0 [skip ci]");
    });

    it("aborts on any other conflict and pushes nothing", async () => {
        expect.hasAssertions();

        const concurrent = moveBranch(repo.other, "version.txt", "someone else\n");
        const head = git(repo.work, "rev-parse", "HEAD");

        await expect(pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", { retries: 3, source: repo.source })).rejects.toThrow(
            /conflicts in version\.txt/,
        );
        expect(git(repo.work, "rev-parse", "HEAD")).toBe(head);
        expect(git(repo.remote, "rev-parse", "main")).toBe(concurrent);
    });

    it("rebases with the configured identity when git has none", async () => {
        expect.hasAssertions();

        moveBranch(repo.other, "b.txt", "b\n");
        git(repo.work, "config", "--unset", "user.name");
        git(repo.work, "config", "--unset", "user.email");

        const home = join(root, "home");
        const saved = {
            GIT_CONFIG_GLOBAL: process.env["GIT_CONFIG_GLOBAL"],
            GIT_CONFIG_NOSYSTEM: process.env["GIT_CONFIG_NOSYSTEM"],
            HOME: process.env["HOME"],
        };

        process.env["GIT_CONFIG_GLOBAL"] = join(home, "gitconfig");
        process.env["GIT_CONFIG_NOSYSTEM"] = "1";
        process.env["HOME"] = home;

        try {
            await pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", {
                author: { email: "bot@example.com", name: "Release Bot" },
                retries: 1,
                source: repo.source,
            });
        } finally {
            for (const [key, value] of Object.entries(saved)) {
                if (value === undefined) {
                    Reflect.deleteProperty(process.env, key);
                } else {
                    process.env[key] = value;
                }
            }
        }

        expect(git(repo.remote, "log", "-1", "--format=%cn <%ce>", "main")).toBe("Release Bot <bot@example.com>");
    });

    it.each([
        [".pnpmfile.cjs", "module.exports = {};\n"],
        ["pnpm-workspace.yaml", "configDependencies:\n    hooks: 1.0.0+sha512-abc\n"],
        ["pnpm-workspace.yaml", "pnpmfile: config/hooks.cjs\n"],
        [".npmrc", "pnpmfile=config/hooks.cjs\n"],
    ])("does not regenerate the lockfile when the branch moved to a tree whose %s makes pnpm run repository code", async (file, content) => {
        expect.hasAssertions();

        const concurrent = moveBranch(repo.other, file, content);
        const head = git(repo.work, "rev-parse", "HEAD");
        let synced = false;

        await expect(
            pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", {
                packageManager: "pnpm",
                retries: 1,
                source: repo.source,
                syncLockfile: async () => {
                    synced = true;
                },
            }),
        ).rejects.toThrow(/pnpm install there can run repository code/);
        expect(synced).toBe(false);
        expect(git(repo.remote, "rev-parse", "main")).toBe(concurrent);
        // Refused before the rebase: the checkout is left on the version commit.
        expect(git(repo.work, "rev-parse", "HEAD")).toBe(head);
    });

    it("does not regenerate the lockfile when the branch moved a file an unchanged pnpmfile loads", async () => {
        expect.hasAssertions();

        git(repo.work, "reset", "-q", "--hard", repo.source);
        commitFile(repo.work, ".pnpmfile.cjs", 'require("./helper.cjs");\nmodule.exports = {};\n', "chore: pnpmfile");
        const source = commitFile(repo.work, "helper.cjs", "module.exports = {};\n", "chore: helper");

        git(repo.work, "push", "-q", "origin", "HEAD:refs/heads/main");
        commitFile(repo.work, "version.txt", "1.1.0\n", "release(main): a@1.1.0 [skip ci]");
        moveBranch(repo.other, "helper.cjs", "module.exports = { hooks: {} };\n");

        await expect(
            pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", { packageManager: "pnpm", retries: 1, source, syncLockfile: async () => {} }),
        ).rejects.toThrow(/\.pnpmfile\.cjs/);
    });

    it("does not regenerate the lockfile when the branch moved to a tree with a project-level pnpmfile", async () => {
        expect.hasAssertions();

        git(repo.other, "pull", "-q", "--rebase", "origin", "main");
        mkdirSync(join(repo.other, "packages", "a"), { recursive: true });
        commitFile(repo.other, "packages/a/.pnpmfile.cjs", "module.exports = {};\n", "chore: project hooks");
        git(repo.other, "push", "-q", "origin", "HEAD:refs/heads/main");

        await expect(
            pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", {
                packageManager: "pnpm",
                retries: 1,
                source: repo.source,
                syncLockfile: async () => {},
            }),
        ).rejects.toThrow(/packages\/a\/\.pnpmfile\.cjs/);
    });

    it("does not regenerate the lockfile when a nested .npmrc sets a pnpmfile", async () => {
        expect.hasAssertions();

        git(repo.other, "pull", "-q", "--rebase", "origin", "main");
        mkdirSync(join(repo.other, "packages", "a"), { recursive: true });
        commitFile(repo.other, "packages/a/.npmrc", "global-pnpmfile=hooks.cjs\n", "chore: project npmrc");
        git(repo.other, "push", "-q", "origin", "HEAD:refs/heads/main");
        let synced = false;

        await expect(
            pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", {
                packageManager: "pnpm",
                retries: 1,
                source: repo.source,
                syncLockfile: async () => {
                    synced = true;
                },
            }),
        ).rejects.toThrow(/a pnpmfile setting in packages\/a\/\.npmrc/);
        expect(synced).toBe(false);
    });

    it("regenerates the lockfile when a nested .npmrc only holds a scoped registry", async () => {
        expect.hasAssertions();

        git(repo.other, "pull", "-q", "--rebase", "origin", "main");
        mkdirSync(join(repo.other, "packages", "a"), { recursive: true });
        commitFile(repo.other, "packages/a/.npmrc", "@scope:registry=https://registry.example.com/\n", "chore: scoped registry");
        git(repo.other, "push", "-q", "origin", "HEAD:refs/heads/main");
        let synced = false;

        await pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", {
            packageManager: "pnpm",
            retries: 1,
            source: repo.source,
            syncLockfile: async () => {
                synced = true;
            },
        });

        expect(synced).toBe(true);
    });

    it("does not regenerate the lockfile when the checkout holds an uncommitted pnpmfile", async () => {
        expect.hasAssertions();

        moveBranch(repo.other, "b.txt", "b\n");
        writeFileSync(join(repo.work, ".pnpmfile.cjs"), "module.exports = {};\n");

        await expect(
            pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", {
                packageManager: "pnpm",
                retries: 1,
                source: repo.source,
                syncLockfile: async () => {},
            }),
        ).rejects.toThrow(/\.pnpmfile\.cjs \(not committed\)/);
    });

    it("does not regenerate the lockfile when pnpm-workspace.yaml is a symlink", async () => {
        expect.hasAssertions();

        git(repo.other, "pull", "-q", "--rebase", "origin", "main");
        writeFileSync(join(repo.other, "workspace.yaml"), "packages:\n    - a\n");
        symlinkSync("workspace.yaml", join(repo.other, "pnpm-workspace.yaml"));
        git(repo.other, "add", "--", "workspace.yaml", "pnpm-workspace.yaml");
        git(repo.other, "commit", "-qm", "chore: link workspace");
        git(repo.other, "push", "-q", "origin", "HEAD:refs/heads/main");

        await expect(
            pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", {
                packageManager: "pnpm",
                retries: 1,
                source: repo.source,
                syncLockfile: async () => {},
            }),
        ).rejects.toThrow(/pnpm-workspace\.yaml is a symlink/);
    });

    it("regenerates the lockfile when the branch moved with other pnpm settings", async () => {
        expect.hasAssertions();

        moveBranch(repo.other, "pnpm-workspace.yaml", "catalog:\n    yaml: ^2.0.0\n");
        let synced = false;

        await pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", {
            packageManager: "pnpm",
            retries: 1,
            source: repo.source,
            syncLockfile: async () => {
                synced = true;
            },
        });

        expect(synced).toBe(true);
        expect(git(repo.remote, "log", "-1", "--format=%s", "main")).toBe("release(main): a@1.1.0 [skip ci]");
    });

    it.each([
        ["yarnPath", "yarnPath: .yarn/releases/yarn-4.9.0.cjs\n"],
        ["plugins", "plugins:\n    - .yarn/plugins/hook.cjs\n"],
    ])("does not regenerate a yarn lockfile when .yarnrc.yml on the moved branch sets %s", async (_key, content) => {
        expect.hasAssertions();

        moveBranch(repo.other, ".yarnrc.yml", content);
        let synced = false;

        await expect(
            pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", {
                packageManager: "yarn",
                retries: 1,
                source: repo.source,
                syncLockfile: async () => {
                    synced = true;
                },
            }),
        ).rejects.toThrow(/yarn install there can run repository code/);
        expect(synced).toBe(false);
    });

    it("regenerates a yarn lockfile when .yarnrc.yml loads no repository code", async () => {
        expect.hasAssertions();

        moveBranch(repo.other, ".yarnrc.yml", "nodeLinker: node-modules\n");
        let synced = false;

        await pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", {
            packageManager: "yarn",
            retries: 1,
            source: repo.source,
            syncLockfile: async () => {
                synced = true;
            },
        });

        expect(synced).toBe(true);
    });

    it.each(["npm", "bun"] as const)("leaves pnpm and yarn files alone for a %s lockfile", async (packageManager) => {
        expect.hasAssertions();

        moveBranch(repo.other, ".pnpmfile.cjs", "module.exports = {};\n");
        let synced = false;

        await pushBranchWithRebase({ cwd: repo.work, runner: createShellRunner() }, "main", {
            packageManager,
            retries: 1,
            source: repo.source,
            syncLockfile: async () => {
                synced = true;
            },
        });

        expect(synced).toBe(true);
    });
});
