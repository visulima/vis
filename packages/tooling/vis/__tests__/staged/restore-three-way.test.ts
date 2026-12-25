import { writeFileSync } from "node:fs";

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { ScratchRepo } from "./helpers/scratch-repo";

/**
 * When the tasks changed a file so much that the hidden unstaged hunks no longer apply as they are, they are merged
 * back three ways. That merge belongs to the working tree: what is staged stays what the tasks left there.
 */

let repo: ScratchRepo;

describe("a three-way merge of the hidden unstaged hunks", () => {
    beforeEach(() => {
        repo = new ScratchRepo();
    });

    afterEach(() => {
        repo.dispose();
    });

    it("leaves the unstaged edit unstaged", async () => {
        expect.assertions(5);

        repo.partiallyStage("a.txt", {
            head: "a\nb\nc\nd\ne\nf\n",
            staged: "a1\nb\nc\nd\ne\nf\n",
            unstaged: "a1\nb\nc1\nd\ne\nf\ng\n",
        });

        // The task makes the same change to line 3 as the user did, so that hunk no longer applies as it is, and the merge takes over.
        const { success } = await repo.run((files) => {
            writeFileSync(files[0] ?? "", "a1\nb\nc1\nd\ne\nf\n");
        });

        expect(success).toBe(true);
        expect(repo.read("a.txt")).toBe("a1\nb\nc1\nd\ne\nf\ng\n");
        // What is staged is what the tasks made of the staged content: not a line more.
        expect(repo.staged("a.txt")).toBe("a1\nb\nc1\nd\ne\nf\n");
        expect(repo.git(["status", "--porcelain=v1"])).toBe("MM a.txt");
        expect(repo.backupRefs()).toStrictEqual([]);
    });

    it("leaves the index as it was when the merge conflicts, and keeps the backup", async () => {
        expect.assertions(5);

        repo.partiallyStage("a.txt", { head: "a\nb\nc\n", staged: "a1\nb\nc\n", unstaged: "a1\nB\nc\n" });

        const { output, success } = await repo.run((files) => {
            writeFileSync(files[0] ?? "", "a1\nZ\nc\n");
        });

        expect(success).toBe(false);
        expect(output).toContain("Failed to re-apply unstaged changes after running tasks.");
        // No entry of the index is a conflict, and the file is as the task left it: no conflict markers in a file git does not flag.
        expect(repo.git(["ls-files", "-u"])).toBe("");
        expect(repo.read("a.txt")).toBe("a1\nZ\nc\n");
        expect(repo.backupRefs()).toHaveLength(1);
    });
});
