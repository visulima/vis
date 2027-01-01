import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";

import { join } from "@visulima/path";
import { scanGitStaged } from "@visulima/secret-scanner";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { getStagedMergeScope, isMergeOwnFile } from "../../src/secrets/staged-scope";
import { mergeIncomingNotice } from "../../src/staged/git/diff";

// Git exports these into a hook's environment; strip them so temp-repo commands never touch the outer checkout.
const GIT_ENV_VARS = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_COMMON_DIR", "GIT_NAMESPACE", "GIT_PREFIX"] as const;

const git = (arguments_: string[], cwd: string): string =>
    execFileSync("git", arguments_, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();

describe("vis secrets --staged merge scope", () => {
    let savedGitEnvironment: Record<string, string | undefined>;
    let root: string;

    beforeEach(() => {
        savedGitEnvironment = Object.fromEntries(GIT_ENV_VARS.map((name) => [name, process.env[name]]));

        for (const name of GIT_ENV_VARS) {
            Reflect.deleteProperty(process.env, name);
        }

        root = mkdtempSync(join(tmpdir(), "vis-secrets-merge-scope-"));

        git(["init", "-q"], root);
        git(["config", "user.email", "vis@example.com"], root);
        git(["config", "user.name", "vis"], root);
        git(["config", "commit.gpgsign", "false"], root);
        git(["config", "core.autocrlf", "false"], root);

        writeFileSync(join(root, "a.txt"), "base a\n");
        writeFileSync(join(root, "b.txt"), "base b\n");
        git(["add", "-A"], root);
        git(["commit", "-q", "-m", "base"], root);
        const base = git(["rev-parse", "HEAD"], root);

        // The default branch changes a.txt and adds d.txt.
        git(["checkout", "-q", "-b", "incoming"], root);
        writeFileSync(join(root, "a.txt"), "incoming a\n");
        writeFileSync(join(root, "d.txt"), "incoming d\n");
        git(["add", "-A"], root);
        git(["commit", "-q", "-m", "incoming"], root);

        // The feature branch changes b.txt only.
        git(["checkout", "-q", "-b", "feature", base], root);
        writeFileSync(join(root, "b.txt"), "feature b\n");
        git(["add", "-A"], root);
        git(["commit", "-q", "-m", "feature"], root);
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

    it("returns null outside a merge, so every staged file is scanned", async () => {
        expect.assertions(1);

        await expect(getStagedMergeScope(root)).resolves.toBeNull();
    });

    it("limits the scope to the merge's own changes and counts the files the merged branch brought in", async () => {
        expect.assertions(3);

        // Merge the incoming branch without committing, then resolve a.txt by hand.
        git(["merge", "--no-ff", "--no-commit", "incoming"], root);
        writeFileSync(join(root, "a.txt"), "resolved a\n");
        git(["add", "-A"], root);

        const scope = await getStagedMergeScope(root);

        expect(scope).not.toBeNull();
        expect([...(scope?.own ?? [])]).toStrictEqual(["a.txt"]);
        // d.txt came in with the merged branch; a.txt is the merge's own resolution.
        expect(scope?.skipped).toBe(1);
    });

    it("keeps a finding in a file the merge resolved", async () => {
        expect.assertions(2);

        git(["merge", "--no-ff", "--no-commit", "incoming"], root);
        writeFileSync(join(root, "a.txt"), "resolved a\n");
        git(["add", "-A"], root);

        const scope = await getStagedMergeScope(root);

        expect(scope).not.toBeNull();

        if (scope === null) {
            return;
        }

        expect(isMergeOwnFile(scope, "a.txt", root)).toBe(true);
    });

    it("drops a finding in a file the merged branch brought in", async () => {
        expect.assertions(2);

        git(["merge", "--no-ff", "--no-commit", "incoming"], root);
        writeFileSync(join(root, "a.txt"), "resolved a\n");
        git(["add", "-A"], root);

        const scope = await getStagedMergeScope(root);

        expect(scope).not.toBeNull();
        expect(scope && isMergeOwnFile(scope, "d.txt", root)).toBe(false);
    });

    it("does not read the blobs the merged branch brought in, from a subdirectory of the repository", async () => {
        expect.assertions(4);

        // A fake GitHub PAT, built from two parts so push protection does not flag the fixture.
        const token = ["ghp_aB3dE4fG5hI6jK7l", "M8nO9pQ0rS1tU2vW3xY4"].join("");

        git(["merge", "--no-ff", "--no-commit", "incoming"], root);
        writeFileSync(join(root, "a.txt"), `resolved = "${token}"\n`);
        git(["add", "-A"], root);

        // A blob that cannot be read fails or is skipped in the scan; the incoming d.txt must never be requested.
        const incoming = git(["rev-parse", ":d.txt"], root);

        rmSync(join(root, ".git", "objects", incoming.slice(0, 2), incoming.slice(2)));

        const subdirectory = join(root, "sub");

        mkdirSync(subdirectory);

        const scope = await getStagedMergeScope(subdirectory);
        const result = await scanGitStaged({ cwd: subdirectory, onlyPaths: scope?.own, redact: false });

        expect(scope?.own.has("a.txt")).toBe(true);
        expect(result.skipped).toHaveLength(0);
        expect(result.findings.map((finding) => finding.secret)).toStrictEqual([token]);
        expect(result.findings[0]?.file).toMatch(/a\.txt$/);
    });

    it("prints the same one-line notice vis staged prints", () => {
        expect.assertions(2);

        expect(mergeIncomingNotice(1)).toBe("Merge in progress: skipped 1 file brought in from the merged branch; checking only the merge's own changes.");
        expect(mergeIncomingNotice(3)).toBe("Merge in progress: skipped 3 files brought in from the merged branch; checking only the merge's own changes.");
    });
});
