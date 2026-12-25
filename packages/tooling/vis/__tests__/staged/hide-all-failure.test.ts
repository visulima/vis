import { writeFileSync } from "node:fs";

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { ScratchRepo } from "./helpers/scratch-repo";

/**
 * `hideAll` (the programmatic option; the command has no flag for it) moves every unstaged change and every untracked
 * file into a stash entry for the run. Neither half of that may fail without the run saying so.
 */

let repo: ScratchRepo;

describe("--hide-all", () => {
    beforeEach(() => {
        repo = new ScratchRepo();
    });

    afterEach(() => {
        repo.dispose();
    });

    it("refuses to run the tasks when the stash cannot be made, and leaves everything as it was", async () => {
        expect.assertions(4);

        repo.partiallyStage("a.txt", { head: "a\n", staged: "a staged\n", unstaged: "a staged\na unstaged\n" });
        repo.write("u.txt", "untracked\n");

        const before = repo.snapshot();
        let ran = false;
        const path = repo.failingGit(["stash", "push"]);
        const result = await repo.run(
            () => {
                ran = true;
            },
            { hideAll: true },
            path,
        );

        expect(result.success).toBe(false);
        expect(ran).toBe(false);
        expect(result.output).toContain("simulated failure");
        expect(repo.snapshot()).toStrictEqual(before);
    });

    it("fails the run, names the stash and leaves the tree as the tasks left it when the stash cannot be put back", async () => {
        expect.assertions(7);

        repo.partiallyStage("a.txt", { head: "a\nb\n", staged: "a1\nb\n", unstaged: "a1\nb\nuser\n" });
        repo.write("u.txt", "untracked\n");

        // The task changes the line the stash changed too, so the stash does not apply on top of it.
        const result = await repo.run(
            (files) => {
                writeFileSync(files[0] ?? "", "a2\nb\n");
            },
            { hideAll: true },
        );
        const [entry] = repo.git(["stash", "list", "--format=%H"]).split("\n");

        expect(result.success).toBe(false);
        expect(entry).toMatch(/^[0-9a-f]{40}$/);
        expect(result.output).toContain(entry ?? "");
        expect(result.output).toContain("git stash apply");
        // The failed apply left no conflict behind: not in the index, not in the file.
        expect(repo.git(["ls-files", "-u"])).toBe("");
        expect(repo.read("a.txt")).toBe("a2\nb\n");
        expect(repo.backupRefs()).toHaveLength(1);
    });

    it("keeps the stash and says so when --revert had already put the files back, so that the stash no longer applies", async () => {
        expect.assertions(8);

        repo.partiallyStage("a.txt", { head: "a\nb\n", staged: "a1\nb\n", unstaged: "a1\nb\nuser\n" });
        repo.write("u.txt", "untracked\n");

        const before = repo.snapshot();
        const result = await repo.run(
            (files) => {
                writeFileSync(files[0] ?? "", "zzz\n");

                throw new Error("task failed");
            },
            { hideAll: true, revert: true },
        );
        const [entry] = repo.git(["stash", "list", "--format=%H"]).split("\n");

        expect(result.success).toBe(false);
        expect(entry).toMatch(/^[0-9a-f]{40}$/);
        // The entry is named and kept, and the advice is not one that cannot work: the revert came first.
        expect(result.output).toContain(entry ?? "");
        expect(result.output).toContain("is kept, not dropped");
        expect(result.output).toContain("--revert had already put your tracked files and the index back");
        expect(result.output).not.toContain("as the tasks left them");
        // Everything the user had is where it was: the files, the index and the status.
        expect(repo.snapshot()).toStrictEqual(before);
        expect(repo.backupRefs()).toStrictEqual([]);
    });
});
