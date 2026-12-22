import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";

import { join } from "@visulima/path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { getMergeOwnPaths, splitMergeIncoming } from "../../src/staged/git/diff";
import { GitWorkflow } from "../../src/staged/git/index";

// Git exports these into a hook's environment; strip them so temp-repo commands never touch the outer checkout.
const GIT_ENV_VARS = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_COMMON_DIR", "GIT_NAMESPACE", "GIT_PREFIX"] as const;

const git = (arguments_: string[], cwd: string): string =>
    execFileSync("git", arguments_, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();

describe("staged merge handling", () => {
    let savedGitEnvironment: Record<string, string | undefined>;
    let root: string;

    const commitAll = (message: string): string => {
        git(["add", "-A"], root);
        git(["commit", "-q", "-m", message], root);

        return git(["rev-parse", "HEAD"], root);
    };

    beforeEach(() => {
        savedGitEnvironment = Object.fromEntries(GIT_ENV_VARS.map((name) => [name, process.env[name]]));

        for (const name of GIT_ENV_VARS) {
            Reflect.deleteProperty(process.env, name);
        }

        root = mkdtempSync(join(tmpdir(), "vis-merge-incoming-"));

        git(["init", "-q"], root);
        git(["config", "user.email", "vis@example.com"], root);
        git(["config", "user.name", "vis"], root);
        git(["config", "commit.gpgsign", "false"], root);
        git(["config", "core.autocrlf", "false"], root);

        writeFileSync(join(root, "a.txt"), "base a\n");
        writeFileSync(join(root, "b.txt"), "base b\n");

        const base = commitAll("base");

        // `incoming` plays the default branch: it changes a.txt and adds d.txt.
        git(["checkout", "-q", "-b", "incoming"], root);
        writeFileSync(join(root, "a.txt"), "incoming a\n");
        writeFileSync(join(root, "d.txt"), "incoming d\n");
        commitAll("incoming");

        // `feature` changes b.txt only.
        git(["checkout", "-q", "-b", "feature", base], root);
        writeFileSync(join(root, "b.txt"), "feature b\n");
        commitAll("feature");
    });

    afterEach(() => {
        rmSync(root, { force: true, recursive: true });

        for (const name of GIT_ENV_VARS) {
            if (savedGitEnvironment[name] === undefined) {
                Reflect.deleteProperty(process.env, name);
            } else {
                process.env[name] = savedGitEnvironment[name];
            }
        }
    });

    it("returns null outside a merge", async () => {
        expect.assertions(1);

        await expect(getMergeOwnPaths(root)).resolves.toBeNull();
    });

    it("lists only the merge's own changes, not the incoming diff", async () => {
        expect.assertions(2);

        git(["merge", "--no-commit", "--no-ff", "-q", "incoming"], root);

        // a.txt and d.txt come from the merged branch untouched; b.txt is HEAD's own change and is not in the staged diff.
        const own = await getMergeOwnPaths(root);

        expect([...(own ?? [])]).toEqual([]);

        const split = splitMergeIncoming([join(root, "a.txt"), join(root, "d.txt")], own ?? new Set(), root);

        expect(split).toEqual({ kept: [], skipped: 2 });
    });

    it("keeps a conflict resolution and a manual edit, and skips the rest of the incoming diff", async () => {
        expect.assertions(3);

        git(["merge", "--no-commit", "--no-ff", "-q", "incoming"], root);
        // Resolve a.txt by hand: the result differs from HEAD and from the merged branch.
        writeFileSync(join(root, "a.txt"), "resolved a\n");
        git(["add", "a.txt"], root);

        const own = await getMergeOwnPaths(root);

        expect([...(own ?? [])]).toEqual(["a.txt"]);

        const staged = [join(root, "a.txt"), join(root, "d.txt")];
        const split = splitMergeIncoming(staged, own ?? new Set(), root);

        expect(split.kept).toEqual([join(root, "a.txt")]);
        expect(split.skipped).toBe(1);
    });

    it("gitWorkflow.prepare stages only the merge's own files and counts the skipped ones", async () => {
        expect.assertions(3);

        git(["merge", "--no-commit", "--no-ff", "-q", "incoming"], root);
        writeFileSync(join(root, "a.txt"), "resolved a\n");
        git(["add", "a.txt"], root);

        const workflow = new GitWorkflow({ cwd: root, stash: false });

        try {
            await workflow.prepare();

            // git reports the realpath of the work tree (`/private/var/...` on macOS), so relativise against that.
            expect(workflow.stagedFiles.map((path) => path.slice(workflow.workTree.length + 1))).toEqual(["a.txt"]);
            expect(workflow.mergeIncomingSkipped).toBe(1);
            expect(workflow.partiallyStaged).toEqual([]);
        } finally {
            await workflow.cleanup(true);
        }
    });
});
