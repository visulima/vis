import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";

import { join } from "@visulima/path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { writeHiddenPatch } from "../../src/staged/recovery-state";
import { ScratchRepo } from "./helpers/scratch-repo";

/**
 * A run without a backup (`--no-stash`, or `--diff`) takes the unstaged hunks of a partially staged file out of the
 * working tree and puts them back after the tasks. Nothing but the run's memory holds them in between, so they are
 * written to a patch file in the git directory first, deleted once they are back, and kept (and named) when they are not.
 */

// The real writer, until a test makes it fail.
vi.mock(import("../../src/staged/recovery-state"), async (importOriginal) => {
    const actual = await importOriginal();

    return { ...actual, writeHiddenPatch: vi.fn(actual.writeHiddenPatch) };
});

let repo: ScratchRepo;

const stateFiles = (): string[] => readdirSync(join(repo.root, ".git")).filter((name) => name.startsWith("vis-staged.state-")).toSorted();

const MODES = [
    ["--no-stash", { stash: false }],
    ["--diff", { diff: "HEAD", stash: true }],
] as const;

describe("the unstaged hunks of a run without a backup", () => {
    beforeEach(() => {
        repo = new ScratchRepo();
    });

    afterEach(() => {
        repo.dispose();
    });

    describe.each(MODES)("%s", (_name, options) => {
        it("holds them in a patch file of the git directory while the tasks run, and deletes it once they are back", async () => {
            expect.assertions(6);

            repo.partiallyStage("a.txt", { head: "a\nb\n", staged: "a1\nb\n", unstaged: "a1\nb\nuser\n" });

            let during: string[] = [];
            let held = "";
            const { success } = await repo.run(() => {
                during = stateFiles();
                held = during.length === 1 ? readFileSync(join(repo.root, ".git", during[0] ?? ""), "utf8") : "";
            }, options);

            expect(success).toBe(true);
            expect(during).toHaveLength(1);
            expect(during[0]).toMatch(/\.patch$/);
            expect(held).toContain("+user\n");
            expect(repo.read("a.txt")).toBe("a1\nb\nuser\n");
            expect(stateFiles()).toStrictEqual([]);
        });

        it("keeps the file, names it with the command that puts them back, and leaves the tree as the tasks left it when the restore fails", async () => {
            expect.assertions(8);

            repo.partiallyStage("a.txt", { head: "a\nb\nc\n", staged: "a1\nb\nc\n", unstaged: "a1\nB\nc\n" });

            // The task rewrites the line the user changed, so the hunk neither applies nor merges.
            const { output, success } = await repo.run((files) => {
                writeFileSync(files[0] ?? "", "a1\nZ\nc\n");
            }, options);
            const [name] = stateFiles();
            const path = join(repo.root, ".git", name ?? "");

            expect(success).toBe(false);
            expect(stateFiles()).toHaveLength(1);
            expect(output).toContain(path);
            expect(output).toContain(`git -C ${repo.root} apply --whitespace=nowarn --recount ${path}`);
            expect(readFileSync(path, "utf8")).toContain("+B\n");
            expect(repo.read("a.txt")).toBe("a1\nZ\nc\n");
            expect(repo.git(["ls-files", "-u"])).toBe("");
            expect(repo.backupRefs()).toStrictEqual([]);
        });

        it("gives the user a command that puts the hunks back when git could not", async () => {
            expect.assertions(4);

            repo.partiallyStage("a.txt", { head: "a\nb\n", staged: "a1\nb\n", unstaged: "a1\nb\nuser\n" });

            // `git apply` fails for the run (a lock, a full disk), and works again for the user.
            const failing = repo.failingGit(["apply"]);
            const { output, success } = await repo.run(() => {}, options, failing);
            const command = /Put them back with: (git -C .+? apply \S+ \S+ \S+)/.exec(output)?.[1];

            expect(success).toBe(false);
            expect(command).toBeDefined();
            expect(repo.read("a.txt")).toBe("a1\nb\n");

            execFileSync("sh", ["-c", command ?? "false"], { cwd: repo.root });

            expect(repo.read("a.txt")).toBe("a1\nb\nuser\n");
        });

        it("reports a leftover patch file in the next run, and neither overwrites nor deletes it", async () => {
            expect.assertions(6);

            repo.partiallyStage("a.txt", { head: "a\nb\nc\n", staged: "a1\nb\nc\n", unstaged: "a1\nB\nc\n" });
            await repo.run((files) => {
                writeFileSync(files[0] ?? "", "a1\nZ\nc\n");
            }, options);

            const [name] = stateFiles();
            const path = join(repo.root, ".git", name ?? "");
            const kept = readFileSync(path);

            // The next run hides and restores hunks of its own.
            repo.write("a.txt", "a1\nZ\nc\nmore\n");

            const next = await repo.run(() => {}, options);

            expect(next.success).toBe(true);
            expect(next.output).toContain(path);
            expect(next.output).toContain("did not put them back");
            expect(next.output).toContain("rm ");
            expect(stateFiles()).toStrictEqual([name]);
            expect(readFileSync(path).equals(kept)).toBe(true);
        });

        it("puts a hidden deletion back when the step that hides it reported a failure after it did, though the file has lines like it", async () => {
            expect.assertions(3);

            // Taking the deleted line out of a run of identical lines looks the same as the hunk being there: only the file's
            // difference to the index tells the two apart.
            repo.partiallyStage("a.txt", { head: "a\n", staged: "x\n".repeat(7), unstaged: "x\n".repeat(6) });

            const path = repo.failingGit(["checkout"], { afterwards: true });
            const { success } = await repo.run(() => {}, options, path);

            expect(success).toBe(false);
            expect(repo.read("a.txt")).toBe("x\n".repeat(6));
            expect(stateFiles()).toStrictEqual([]);
        });

        it("hands the bytes of a file in another encoding back as they were", async () => {
            expect.assertions(2);

            repo.write("a.txt", "a\n");
            repo.commitAll();
            writeFileSync(join(repo.root, "a.txt"), Buffer.from("caf\u00E9\n", "latin1"));
            repo.git(["add", "a.txt"]);

            const unstaged = Buffer.from("caf\u00E9\nuser \u00E9\n", "latin1");

            writeFileSync(join(repo.root, "a.txt"), unstaged);

            const { success } = await repo.run(() => {}, options);

            expect(success).toBe(true);
            expect(readFileSync(join(repo.root, "a.txt")).equals(unstaged)).toBe(true);
        });

        it("hands back the file as it was written, not as a textconv driver shows it", async () => {
            expect.assertions(2);

            repo.write(".gitattributes", "*.txt diff=upper\n");
            repo.git(["config", "diff.upper.textconv", "tr a-z A-Z <"]);
            repo.partiallyStage("a.txt", { head: "a\nb\n", staged: "a1\nb\n", unstaged: "a1\nb\nuser\n" });

            const { success } = await repo.run(() => {}, options);

            expect(success).toBe(true);
            expect(repo.read("a.txt")).toBe("a1\nb\nuser\n");
        });

        it("refuses to take anything out of the files when the patch cannot be written, and leaves everything as it was", async () => {
            expect.assertions(4);

            repo.partiallyStage("a.txt", { head: "a\nb\n", staged: "a1\nb\n", unstaged: "a1\nb\nuser\n" });
            vi.mocked(writeHiddenPatch).mockImplementationOnce(() => {
                throw new Error("no space left on device");
            });

            const before = repo.snapshot();
            let ran = false;
            const result = await repo.run(() => {
                ran = true;
            }, options);

            expect(result.success).toBe(false);
            expect(ran).toBe(false);
            expect(result.output).toContain("no space left on device");
            expect(repo.snapshot()).toStrictEqual(before);
        });
    });

    it("leaves no file in the git directory when a run with nothing to hide succeeds", async () => {
        expect.assertions(2);

        repo.write("a.txt", "a\n");
        repo.commitAll();
        repo.write("a.txt", "a1\n");
        repo.git(["add", "a.txt"]);

        const { success } = await repo.run(() => {}, { stash: false });

        expect(success).toBe(true);
        expect(stateFiles()).toStrictEqual([]);
    });

    it("keeps the backup, and no patch file, in a run that has one", async () => {
        expect.assertions(3);

        repo.partiallyStage("a.txt", { head: "a\nb\nc\n", staged: "a1\nb\nc\n", unstaged: "a1\nB\nc\n" });

        const { output, success } = await repo.run((files) => {
            writeFileSync(files[0] ?? "", "a1\nZ\nc\n");
        });

        expect(success).toBe(false);
        expect(output).toContain("Original changes remain in the backup.");
        expect(stateFiles().filter((name) => name.endsWith(".patch"))).toStrictEqual([]);
    });
});
