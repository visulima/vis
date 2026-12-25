import { writeFileSync } from "node:fs";

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { ScratchRepo } from "./helpers/scratch-repo";

/**
 * The unstaged hunks a run hides are put back after the tasks. They must land next to the lines they were written
 * next to, whatever the tasks did to the file in between, and a rollback that was cut off must tell a hunk that is
 * back from one that is not by its content.
 */

let repo: ScratchRepo;

describe("putting the hidden unstaged hunks back", () => {
    beforeEach(() => {
        repo = new ScratchRepo();
    });

    afterEach(() => {
        repo.dispose();
    });

    describe("where the hidden unstaged hunks are put back", () => {
        it("puts an inserted line after the line it followed when a task removed a line above it", async () => {
            expect.assertions(5);

            repo.partiallyStage("a.txt", { head: "a\nb\nc\nd\ne\n", staged: "a1\nb\nc\nd\ne\n", unstaged: "a1\nb\nc\nd\nX\ne\n" });

            // A formatter that takes the first line out: the lines below it move up by one.
            const { success } = await repo.run((files) => {
                writeFileSync(files[0] ?? "", "b\nc\nd\ne\n");
            });

            expect(success).toBe(true);
            expect(repo.read("a.txt")).toBe("b\nc\nd\nX\ne\n");
            expect(repo.staged("a.txt")).toBe("b\nc\nd\ne\n");
            expect(repo.git(["status", "--porcelain=v1"])).toBe("MM a.txt");
            expect(repo.backupRefs()).toStrictEqual([]);
        });

        it("puts an inserted line after the line it followed when a task added lines above it", async () => {
            expect.assertions(3);

            repo.partiallyStage("a.txt", { head: "a\nb\nc\nd\ne\n", staged: "a1\nb\nc\nd\ne\n", unstaged: "a1\nb\nc\nX\nd\ne\n" });

            const { success } = await repo.run((files) => {
                writeFileSync(files[0] ?? "", "h1\nh2\na1\nb\nc\nd\ne\n");
            });

            expect(success).toBe(true);
            expect(repo.read("a.txt")).toBe("h1\nh2\na1\nb\nc\nX\nd\ne\n");
            expect(repo.staged("a.txt")).toBe("h1\nh2\na1\nb\nc\nd\ne\n");
        });

        it("still puts the hunk back when a task changed a line next to it, as long as they do not touch", async () => {
            expect.assertions(3);

            repo.partiallyStage("a.txt", { head: "a\nb\nc\nd\ne\nf\ng\n", staged: "a1\nb\nc\nd\ne\nf\ng\n", unstaged: "a1\nb\nc\nd\ne\nf\ng\nX\n" });

            const { success } = await repo.run((files) => {
                writeFileSync(files[0] ?? "", "a1\nb\nc\nd\ne\nF\ng\n");
            });

            expect(success).toBe(true);
            expect(repo.read("a.txt")).toBe("a1\nb\nc\nd\ne\nF\ng\nX\n");
            expect(repo.staged("a.txt")).toBe("a1\nb\nc\nd\ne\nF\ng\n");
        });
    });

    describe("a rollback that fails before it wrote anything", () => {
        it("puts a hidden deletion back instead of taking it for a hunk that is already there", async () => {
            expect.assertions(4);

            repo.partiallyStage("a.txt", { head: "a\nb\nc\nd\ne\n", staged: "a1\nb\nc\nd\ne\n", unstaged: "a1\nb\nd\ne\n" });

            // The rollback cannot start (as when another process holds `index.lock`): the file is the task's, and the hunk is still hidden.
            const path = repo.failingGit(["read-tree"]);
            const result = await repo.run(
                (files) => {
                    writeFileSync(files[0] ?? "", "a1\nb\nc\nd\ne\nT\n");

                    throw new Error("task failed");
                },
                { revert: true },
                path,
            );

            expect(result.success).toBe(false);
            expect(result.output).toContain("Revert failed while restoring the backup.");
            // The line the user deleted is deleted again, and the task's own write stays.
            expect(repo.read("a.txt")).toBe("a1\nb\nd\ne\nT\n");
            expect(repo.backupRefs()).toHaveLength(1);
        });

        it("does not put a deletion back twice when the rollback already restored the files", async () => {
            expect.assertions(3);

            repo.partiallyStage("a.txt", { head: "a\nb\nc\nd\ne\n", staged: "a1\nb\nc\nd\ne\n", unstaged: "a1\nb\nd\ne\n" });

            const before = repo.snapshot();

            // A `git` that fails on the last step of the rollback, after the files are back and before the index is.
            const path = repo.failingGit(["--index-info"]);
            const result = await repo.run(
                (files) => {
                    writeFileSync(files[0] ?? "", "task wrote this\n");

                    throw new Error("task failed");
                },
                { revert: true },
                path,
            );

            expect(result.success).toBe(false);
            expect(repo.snapshot().files).toStrictEqual(before.files);
            expect(repo.read("a.txt")).toBe("a1\nb\nd\ne\n");
        });
    });

    describe("at the edges of a file", () => {
        it.each([
            ["the last line", { after: "a1\nb\nc\nd\nT\n", head: "a\nb\nc\nd\nlast\n", staged: "a1\nb\nc\nd\nlast\n", task: "a1\nb\nc\nd\nlast\nT\n", unstaged: "a1\nb\nc\nd\n" }],
            ["the first line", { after: "T\nb\nc\nd\ne1\n", head: "first\nb\nc\nd\ne\n", staged: "first\nb\nc\nd\ne1\n", task: "T\nfirst\nb\nc\nd\ne1\n", unstaged: "b\nc\nd\ne1\n" }],
        ])("puts a hidden deletion of %s back when the rollback cannot start", async (_name, content) => {
            expect.assertions(2);

            repo.partiallyStage("a.txt", content);

            const path = repo.failingGit(["read-tree"]);
            const result = await repo.run(
                (files) => {
                    writeFileSync(files[0] ?? "", content.task);

                    throw new Error("task failed");
                },
                { revert: true },
                path,
            );

            expect(result.success).toBe(false);
            expect(repo.read("a.txt")).toBe(content.after);
        });

        it("puts an appended block after the last one, though the file has several like it and a task added lines above", async () => {
            expect.assertions(2);

            const block = "it(\n  body\n)\n";

            repo.partiallyStage("a.txt", { head: `s\n${block.repeat(3)}`, staged: `s1\n${block.repeat(3)}`, unstaged: `s1\n${block.repeat(4)}` });

            const { success } = await repo.run((files) => {
                writeFileSync(files[0] ?? "", `h1\nh2\nh3\ns1\n${block.repeat(3)}`);
            });

            expect(success).toBe(true);
            expect(repo.read("a.txt")).toBe(`h1\nh2\nh3\ns1\n${block.repeat(4)}`);
        });

        it("puts every file's hunks back exactly once when the step that hides them failed after some of the files were done", async () => {
            expect.assertions(3);

            repo.write("a.txt", "a\n");
            repo.write("b.txt", "b\n");
            repo.commitAll();
            repo.write("a.txt", "a1\n");
            repo.write("b.txt", "b1\n");
            repo.git(["add", "a.txt", "b.txt"]);
            repo.write("a.txt", "a1\nmore a\n");
            repo.write("b.txt", "b1\nmore b\n");

            const before = repo.snapshot();
            // Takes b.txt out only, as a checkout that is cut off after its first file does.
            const path = repo.shimGit(
                'for a in "$@"; do if [ "$a" = checkout ]; then "$REAL_GIT" checkout --force -- b.txt >/dev/null 2>&1; echo "fatal: simulated failure" >&2; exit 128; fi; done',
            );
            const result = await repo.run(() => {}, { stash: false }, path);

            expect(result.success).toBe(false);
            expect(repo.read("a.txt")).toBe("a1\nmore a\n");
            expect(repo.snapshot()).toStrictEqual(before);
        });
    });
});
