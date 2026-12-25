import { readdirSync, readFileSync } from "node:fs";

import { join } from "@visulima/path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { ScratchRepo } from "./helpers/scratch-repo";

/**
 * `prepare()` hides the unstaged hunks of a partially staged file before it ends. A failure after that point must not
 * leave them hidden, with or without a backup that could bring them back.
 */

let repo: ScratchRepo;

describe("a preparation that fails after the unstaged hunks were hidden", () => {
    beforeEach(() => {
        repo = new ScratchRepo();
    });

    afterEach(() => {
        repo.dispose();
    });

    it.each([
        ["without a backup (--no-stash)", { stash: false }],
        ["with a backup", { stash: true }],
    ])("puts the hunks back %s", async (_name, options) => {
        expect.assertions(3);

        repo.partiallyStage("a.txt", { head: "a\n", staged: "a staged\n", unstaged: "a staged\na unstaged\n" });
        repo.write("u.txt", "untracked\n");

        const before = repo.snapshot();
        // The last step of the preparation (it lists the untracked files) cannot run.
        const path = repo.failingGit(["ls-files", "--others"]);
        const result = await repo.run(() => {}, options, path);

        expect(result.success).toBe(false);
        expect(result.output).toContain("simulated failure");
        expect(repo.snapshot()).toStrictEqual(before);
    });

    it.each([
        ["without a backup (--no-stash)", { stash: false }],
        ["with a backup", { stash: true }],
    ])("puts the hunks back %s when the step that hides them reports a failure after it took them out", async (_name, options) => {
        expect.assertions(3);

        repo.partiallyStage("a.txt", { head: "a\n", staged: "a staged\n", unstaged: "a staged\na unstaged\n" });

        const before = repo.snapshot();
        const path = repo.failingGit(["checkout"], { afterwards: true });
        const result = await repo.run(() => {}, options, path);

        expect(result.success).toBe(false);
        expect(result.output).toContain("simulated failure");
        expect(repo.snapshot()).toStrictEqual(before);
    });

    it("records the hunks as back, so that the next run does not put them back over a later change of the user's", async () => {
        expect.assertions(2);

        repo.partiallyStage("a.txt", { head: "a\n", staged: "a staged\n", unstaged: "a staged\na unstaged\n" });

        const path = repo.failingGit(["ls-files", "--others"]);

        await repo.run(() => {}, { stash: true }, path);

        const name = readdirSync(join(repo.root, ".git")).find((entry) => entry.startsWith("vis-staged.state-"));
        const state = JSON.parse(readFileSync(join(repo.root, ".git", name ?? ""), "utf8")) as { hiddenPaths: string[]; restoredPaths: string[] };

        expect(state.hiddenPaths).toStrictEqual(["a.txt"]);
        expect(state.restoredPaths).toStrictEqual(["a.txt"]);
    });
});
