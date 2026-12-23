import { existsSync, mkdirSync, rmSync } from "node:fs";

import { join } from "@visulima/path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Renderer } from "../../src/staged/types";
import { createRepoWithStagedFiles, failAfterCommand, isAlive, isolateGitEnvironment, leaderCommand, readPid, waitFor, writeTaskScripts } from "./helpers/process-tree";

// The runner can only throw (as opposed to report a failed task) when something around the tasks does, so the
// renderer is the way in: it throws when the failing task ends, while the other task is still running.
vi.mock(import("../../src/staged/renderer"), async (importOriginal) => {
    const original = await importOriginal();

    return {
        ...original,
        pickRenderer: async (options) => {
            const real: Renderer = await original.pickRenderer(options);

            return {
                ...real,
                commandEnd: (event) => {
                    if (event.status === "failed") {
                        throw new Error("renderer blew up");
                    }

                    real.commandEnd(event);
                },
            };
        },
    };
});

const { runStaged } = await import("../../src/staged");

const isWindows = process.platform === "win32";

describe.skipIf(isWindows)("runStaged — a throw out of the runner", () => {
    let root: string;
    let restoreGitEnvironment: () => void;
    let grandchild: number | undefined;

    beforeEach(() => {
        restoreGitEnvironment = isolateGitEnvironment();
        root = createRepoWithStagedFiles();
    });

    afterEach(() => {
        if (grandchild !== undefined) {
            try {
                process.kill(grandchild, "SIGKILL");
            } catch {
                // Already gone.
            }
        }

        rmSync(root, { force: true, recursive: true });
        restoreGitEnvironment();
    });

    it("still ends the groups of the tasks that were running, before cleanup", async () => {
        expect.assertions(2);

        const { fail, leader } = writeTaskScripts(root);
        const directory = join(root, "a");

        mkdirSync(directory, { recursive: true });

        // The renderer's throw rejects the runner while the first task is in flight and nothing has aborted it.
        await expect(
            runStaged({
                config: {
                    "a.txt": leaderCommand(leader, directory, "wait", root),
                    "b.txt": failAfterCommand(fail, join(directory, "grandchild.ready")),
                },
                cwd: root,
                stash: false,
            }),
        ).rejects.toThrow("renderer blew up");

        await waitFor(() => existsSync(join(directory, "grandchild.ready")));
        grandchild = readPid(join(directory, "grandchild.pid"));

        expect(isAlive(grandchild)).toBe(false);
    });
});
