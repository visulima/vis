import { execFileSync, spawn } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

import { join } from "@visulima/path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { runStaged } from "../../src/staged";
import { createBackup, describeBackup, dropBackup, readBackupTrees, snapshotTrees } from "../../src/staged/git/stash";

/**
 * The backup of a `vis staged` run is a stash-shaped commit under a private per-worktree ref, written before any file
 * is hidden or touched and deleted when the run ends well. These tests go through every way it can fail.
 */

// Git exports these into a hook's environment; they would point every temp-repo command at the outer checkout.
const GIT_ENV_VARS = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_CEILING_DIRECTORIES",
] as const;

const REF_PATTERN = /refs\/worktree\/vis-staged\/\d+-\d+-[0-9a-f]{6}/;

let root: string;
let savedEnvironment: Record<string, string | undefined>;
let scratch: string;

const sh = (args: string[], cwd: string = root): string => execFileSync("git", args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();

const write = (name: string, content: string): void => {
    mkdirSync(join(root, name, ".."), { recursive: true });
    writeFileSync(join(root, name), content);
};

const read = (name: string): string => readFileSync(join(root, name), "utf8");

const backupRefs = (cwd: string = root): string[] => sh(["for-each-ref", "--format=%(refname)", "refs/worktree/vis-staged/"], cwd).split("\n").filter(Boolean);

const filesOf = (directory: string, prefix = ""): Record<string, string> => {
    const files: Record<string, string> = {};

    for (const entry of readdirSync(join(directory, prefix), { withFileTypes: true })) {
        const name = prefix === "" ? entry.name : `${prefix}/${entry.name}`;

        if (entry.name === ".git") {
            continue;
        }

        if (entry.isDirectory()) {
            Object.assign(files, filesOf(directory, name));
        } else {
            files[name] = readFileSync(join(directory, name), "utf8");
        }
    }

    return files;
};

/** Everything a user can see of the repository: the index, `git status`, and the content of every file but `.git`. */
const stateOf = (cwd: string = root, environment: Record<string, string> = {}): { files: Record<string, string>; index: string; status: string } => {
    const run = (args: string[]): string => execFileSync("git", args, { cwd, encoding: "utf8", env: { ...process.env, ...environment }, stdio: ["ignore", "pipe", "pipe"] });

    return { files: filesOf(cwd), index: run(["ls-files", "-s", "-t"]), status: run(["status", "--porcelain=v1", "-uall"]) };
};

const initRepo = (): string => {
    const directory = realpathSync.native(mkdtempSync(join(tmpdir(), "vis-staged-backup-")));

    sh(["init", "-q", "-b", "main"], directory);
    sh(["config", "user.email", "test@example.com"], directory);
    sh(["config", "user.name", "Vis Test"], directory);
    sh(["config", "commit.gpgsign", "false"], directory);
    sh(["config", "core.autocrlf", "false"], directory);

    return directory;
};

const commitAll = (message = "init"): void => {
    sh(["add", "-A"]);
    sh(["commit", "-q", "-m", message]);
};

/** Runs the task on every `*.txt` file and collects what the plain renderer printed to stderr. */
const run = async (task: (files: string[]) => void, options: Record<string, unknown> = {}): Promise<{ output: string; success: boolean }> => {
    const chunks: string[] = [];
    const spy = vi.spyOn(process.stderr, "write").mockImplementation((chunk: string | Uint8Array) => {
        chunks.push(String(chunk));

        return true;
    });

    try {
        const result = await runStaged({ config: { "*.txt": { task, title: "task" } }, cwd: root, stash: true, ...options });

        return { output: chunks.join(""), success: result.success };
    } finally {
        spy.mockRestore();
    }
};

/** What a user does with the hint of a plain run: the two commands it prints, in order. */
const followHint = (sha: string, cwd: string = root): void => {
    sh(["reset", "--hard"], cwd);
    sh(["stash", "apply", "--index", sha], cwd);
};

const failing = (change: (files: string[]) => void) => (files: string[]): void => {
    change(files);

    throw new Error("task failed");
};

beforeEach(() => {
    savedEnvironment = Object.fromEntries(GIT_ENV_VARS.map((name) => [name, process.env[name]]));

    for (const name of GIT_ENV_VARS) {
        Reflect.deleteProperty(process.env, name);
    }

    root = initRepo();
    scratch = mkdtempSync(join(tmpdir(), "vis-staged-backup-scratch-"));
});

afterEach(() => {
    for (const [name, value] of Object.entries(savedEnvironment)) {
        if (value === undefined) {
            Reflect.deleteProperty(process.env, name);
        } else {
            process.env[name] = value;
        }
    }

    rmSync(root, { force: true, recursive: true });
    rmSync(scratch, { force: true, recursive: true });
});

describe("backup of a staged run", () => {
    describe(createBackup, () => {
        it("writes a stash-shaped commit under a private ref and leaves the index, the files and the stash list alone", async () => {
            expect.assertions(9);

            write("a.txt", "base\n");
            write("b.txt", "base\n");
            commitAll();
            write("a.txt", "staged\n");
            sh(["add", "a.txt"]);
            write("a.txt", "staged\nunstaged\n");
            write("untracked.txt", "u\n");

            const before = stateOf();
            const backup = await createBackup(root, join(root, ".git"));

            expect(backup).not.toBeNull();
            expect(backup?.ref).toMatch(REF_PATTERN);
            expect(sh(["rev-parse", backup?.ref ?? ""])).toBe(backup?.sha);
            expect(stateOf()).toStrictEqual(before);
            expect(sh(["stash", "list"])).toBe("");

            const trees = await readBackupTrees(root, backup?.sha ?? "");

            expect(sh(["ls-tree", "-r", trees.indexTree])).not.toContain("staged");
            expect(sh(["show", `${trees.indexTree}:a.txt`])).toBe("staged");
            expect(sh(["show", `${trees.worktreeTree}:a.txt`])).toBe("staged\nunstaged");
            // Stash-shaped: its first parent is HEAD, its second the index commit, and no untracked file is in it.
            expect(sh(["rev-list", "--parents", "-n", "1", backup?.sha ?? ""]).split(" ").slice(1, 2)).toStrictEqual([sh(["rev-parse", "HEAD"])]);
        });

        it("yields a commit that `git stash apply --index` restores, which is what the hint tells the user to run", async () => {
            expect.assertions(2);

            write("a.txt", "base\n");
            commitAll();
            write("a.txt", "staged\n");
            sh(["add", "a.txt"]);
            write("a.txt", "staged\nunstaged\n");

            const before = stateOf();
            const backup = await createBackup(root, join(root, ".git"));

            sh(["reset", "--hard"]);
            sh(["stash", "apply", "--index", backup?.sha ?? ""]);

            expect(stateOf()).toStrictEqual(before);
            expect(backup?.unborn).toBe(false);
        });

        it("returns null when the index and the working tree equal HEAD", async () => {
            expect.assertions(2);

            write("a.txt", "base\n");
            commitAll();

            await expect(createBackup(root, join(root, ".git"))).resolves.toBeNull();

            expect(backupRefs()).toStrictEqual([]);
        });

        it("keeps a backup of an earlier failed run when a second run takes its own", async () => {
            expect.assertions(2);

            write("a.txt", "base\n");
            commitAll();
            write("a.txt", "one\n");

            const first = await createBackup(root, join(root, ".git"));
            const second = await createBackup(root, join(root, ".git"));

            expect(first?.ref).not.toBe(second?.ref);
            expect(backupRefs()).toHaveLength(2);
        });

        it("builds both trees when HEAD is unborn instead of exiting 128", async () => {
            expect.assertions(5);

            write("a.txt", "staged\n");
            sh(["add", "a.txt"]);
            write("a.txt", "staged\nunstaged\n");

            const backup = await createBackup(root, join(root, ".git"));

            expect(backup?.unborn).toBe(true);
            expect(sh(["show", `${backup?.sha}:a.txt`])).toBe("staged\nunstaged");
            expect(sh(["show", `${backup?.sha}^2:a.txt`])).toBe("staged");
            // No commit of the repository is a parent: the base is an empty root commit.
            expect(sh(["rev-list", "--parents", "-n", "1", `${backup?.sha}^`]).split(" ")).toHaveLength(1);

            sh(["rm", "-q", "-f", "--cached", "a.txt"]);
            rmSync(join(root, "a.txt"));
            sh(["stash", "apply", "--index", backup?.sha ?? ""]);

            expect(stateOf().status).toBe("AM a.txt\n");
        });

        it("builds nothing and leaves no ref or temporary index behind when a tree cannot be built", async () => {
            expect.assertions(4);

            write("a.txt", "base\n");
            commitAll();
            sh(["checkout", "-q", "-b", "other"]);
            write("a.txt", "other\n");
            commitAll("other");
            sh(["checkout", "-q", "main"]);
            write("a.txt", "main\n");
            commitAll("main");

            try {
                sh(["merge", "other"]);
            } catch {
                // The conflict is the point: the index holds unmerged entries, which no tree can hold.
            }

            const before = stateOf();

            await expect(createBackup(root, join(root, ".git"))).rejects.toThrow(/write-tree/);

            expect(backupRefs()).toStrictEqual([]);
            expect(stateOf()).toStrictEqual(before);
            expect(readdirSync(join(root, ".git")).filter((name) => name.startsWith("vis-staged-"))).toStrictEqual([]);
        });

        it("does not take an edit made in the same second and of the same size for the staged content", async () => {
            expect.assertions(1);

            // The private copy of the index must keep the modification time of the original, or git trusts size and time
            // of an entry that is no older than the copy and never reads the file.
            write("a.txt", "base\n");
            commitAll();
            write("a.txt", "b1x\n");
            sh(["add", "a.txt"]);
            write("a.txt", "c1x\n");

            // More than a second later, a copy made now would be newer than every entry of the index.
            await new Promise((resolve) => {
                setTimeout(resolve, 1100);
            });

            const backup = await createBackup(root, join(root, ".git"));

            expect(sh(["show", `${backup?.sha}:a.txt`])).toBe("c1x");
        });
    });

    describe(snapshotTrees, () => {
        it("leaves out an intent-to-add entry and sees a deletion, a staged deletion that is back on disk, and a skipped sparse path", async () => {
            expect.assertions(4);

            write("a.txt", "a\n");
            write("b.txt", "b\n");
            write("c.txt", "c\n");
            commitAll();
            write("new.txt", "new\n");
            sh(["add", "--intent-to-add", "new.txt"]);
            rmSync(join(root, "b.txt"));
            sh(["rm", "-q", "--cached", "c.txt"]);
            write("c.txt", "c edited\n");

            const trees = await snapshotTrees(root, join(root, ".git"));
            const worktreeFiles = sh(["ls-tree", "-r", "--name-only", trees.worktreeTree]).split("\n");

            expect(worktreeFiles).toStrictEqual(["a.txt", "c.txt"]);
            expect(sh(["show", `${trees.worktreeTree}:c.txt`])).toBe("c edited");
            expect(sh(["ls-tree", "-r", "--name-only", trees.indexTree]).split("\n")).toStrictEqual(["a.txt", "b.txt"]);
            // The intent-to-add entry is still there afterwards.
            expect(sh(["status", "--porcelain=v1"]).split("\n")).toContain(" A new.txt");
        });
    });

    describe(dropBackup, () => {
        it("deletes only its own ref", async () => {
            expect.assertions(2);

            write("a.txt", "base\n");
            commitAll();
            write("a.txt", "one\n");

            const first = await createBackup(root, join(root, ".git"));
            const second = await createBackup(root, join(root, ".git"));

            await dropBackup(root, first);

            expect(backupRefs()).toStrictEqual([second?.ref]);

            await dropBackup(root, first);

            expect(backupRefs()).toStrictEqual([second?.ref]);
        });
    });

    describe("a run", () => {
        it("has written the backup before the first file is hidden, and deletes it after a successful run", async () => {
            expect.assertions(5);

            write("a.txt", "base\n");
            commitAll();
            write("a.txt", "staged\n");
            sh(["add", "a.txt"]);
            write("a.txt", "staged\nunstaged\n");

            let seen: { content: string; refs: string[]; stash: string; trees: string } | undefined;

            const { success } = await run((files) => {
                seen = {
                    content: readFileSync(files[0] ?? "", "utf8"),
                    refs: backupRefs(),
                    stash: sh(["stash", "list"]),
                    trees: sh(["show", `${backupRefs()[0]}:a.txt`]),
                };
            });

            expect(success).toBe(true);
            // The unstaged hunk was hidden from the task, and the backup of it was already there.
            expect(seen?.content).toBe("staged\n");
            expect(seen?.trees).toBe("staged\nunstaged");
            expect(seen?.refs).toHaveLength(1);
            expect([backupRefs(), read("a.txt"), seen?.stash]).toStrictEqual([[], "staged\nunstaged\n", ""]);
        });

        it("keeps the backup of a failed run, and the hint names the ref and commands that work", async () => {
            expect.assertions(5);

            write("a.txt", "base\n");
            commitAll();
            write("a.txt", "staged\n");
            sh(["add", "a.txt"]);

            const before = stateOf();
            const { output, success } = await run(failing((files) => {
                writeFileSync(files[0] ?? "", "task wrote this\n");
            }));

            expect(success).toBe(false);

            const [ref] = backupRefs();
            const sha = sh(["rev-parse", ref ?? ""]);

            expect(output).toContain(`Backup is preserved under ${ref} (commit ${sha.slice(0, 7)}).`);
            expect(output).toContain(`Restore with: git reset --hard && git stash apply --index ${sha} (the reset discards uncommitted changes)`);
            expect(output).toContain(`git update-ref -d ${ref}`);

            // Follow the hint word for word.
            followHint(sha);
            sh(["update-ref", "-d", ref ?? ""]);

            expect(stateOf()).toStrictEqual({ ...before, files: { ...before.files } });
        });

        it("restores the index and the working tree exactly with --revert: unstaged hunks, deletions, staged deletions, intent-to-add entries, untracked files", async () => {
            expect.assertions(4);

            write("a.txt", "a\n");
            write("b.txt", "b\n");
            write("c.txt", "c\n");
            write("d.txt", "d\n");
            commitAll();
            write("a.txt", "a staged\n");
            sh(["add", "a.txt"]);
            write("a.txt", "a staged\na unstaged\n");
            rmSync(join(root, "b.txt"));
            sh(["rm", "-q", "c.txt"]);
            write("new.txt", "new\n");
            sh(["add", "--intent-to-add", "new.txt"]);
            write("untracked.txt", "u\n");
            write("d.txt", "d edited\n");

            const before = stateOf();

            const { output, success } = await run(
                failing((files) => {
                    writeFileSync(files[0] ?? "", "task wrote this\n");
                    // A task that stages a file of its own, and one that puts a deleted file back.
                    writeFileSync(join(root, "stray.txt"), "stray\n");
                    sh(["add", "stray.txt"]);
                    writeFileSync(join(root, "b.txt"), "b again\n");
                }),
                { revert: true },
            );

            expect(success).toBe(false);
            expect(output).toContain("Reverting working tree from backup stash.");

            const after = stateOf();

            // A file a task staged is unstaged and left on disk: nothing that is not the backup's is deleted.
            expect(after.files["stray.txt"]).toBe("stray\n");
            expect({ ...after, files: { ...after.files, "stray.txt": undefined }, status: after.status.replace("?? stray.txt\n", "") })
                .toStrictEqual({ ...before, files: { ...before.files, "stray.txt": undefined } });
        });

        it("drops the backup after a --revert that went through", async () => {
            expect.assertions(2);

            write("a.txt", "a\n");
            commitAll();
            write("a.txt", "a staged\n");
            sh(["add", "a.txt"]);

            const { success } = await run(failing(() => {}), { revert: true });

            expect(success).toBe(false);
            expect(backupRefs()).toStrictEqual([]);
        });

        it("keeps the backup, the user's edits and an accurate hint when the rollback is cut off between the files and the index", async () => {
            expect.assertions(6);

            write("a.txt", "a\n");
            write("b.txt", "b\n");
            commitAll();
            write("a.txt", "a staged\n");
            sh(["add", "a.txt"]);
            write("a.txt", "a staged\na unstaged\n");
            rmSync(join(root, "b.txt"));

            const before = stateOf();

            // A `git` that fails on the last step of the rollback, after the files are back and before the index is.
            const shim = join(scratch, "bin");
            const realGit = execFileSync("which", ["git"], { encoding: "utf8" }).trim();

            mkdirSync(shim, { recursive: true });
            writeFileSync(join(shim, "git"), `#!/bin/sh\nfor argument in "$@"; do\n  if [ "$argument" = "--index-info" ]; then echo "simulated crash" >&2; exit 1; fi\ndone\nexec "${realGit}" "$@"\n`);
            chmodSync(join(shim, "git"), 0o755);

            const originalPath = process.env["PATH"];

            process.env["PATH"] = `${shim}:${originalPath}`;

            let result: { output: string; success: boolean };

            try {
                result = await run(failing((files) => { writeFileSync(files[0] ?? "", "task wrote this\n"); }), { revert: true });
            } finally {
                process.env["PATH"] = originalPath;
            }

            expect(result.success).toBe(false);
            expect(result.output).toContain("Revert failed while restoring the backup.");

            const [ref] = backupRefs();

            expect(ref).toMatch(REF_PATTERN);
            // Everything the user had is on disk: only the index is not yet what it was.
            expect(stateOf().files).toStrictEqual(before.files);
            expect(result.output).toContain(`git update-ref -d ${ref}`);

            const sha = sh(["rev-parse", ref ?? ""]);

            followHint(sha);

            expect(stateOf()).toStrictEqual(before);
        });

        it("keeps everything and says where the backup is when the tasks failed and the repository is not back at the backup", async () => {
            expect.assertions(3);

            write("a.txt", "a\n");
            commitAll();
            write("a.txt", "a staged\n");
            sh(["add", "a.txt"]);

            const { output, success } = await run(failing((files) => { writeFileSync(files[0] ?? "", "changed by the task\n"); }));

            expect(success).toBe(false);
            expect(backupRefs()).toHaveLength(1);
            expect(output).toContain("Backup is preserved under refs/worktree/vis-staged/");
        });

        it("runs on a repository without a commit, and a failed --revert there restores it", async () => {
            expect.assertions(4);

            write("a.txt", "staged\n");
            sh(["add", "a.txt"]);
            write("a.txt", "staged\nunstaged\n");

            const before = stateOf();
            const ok = await run(() => {});

            expect(ok.success).toBe(true);
            expect(backupRefs()).toStrictEqual([]);

            const failed = await run(failing((files) => { writeFileSync(files[0] ?? "", "task\n"); }), { revert: true });

            expect([failed.success, stateOf()]).toStrictEqual([false, before]);
            expect(backupRefs()).toStrictEqual([]);
        });

        it("tells the user about the empty base when a failed run on a repository without a commit keeps its backup", async () => {
            expect.assertions(2);

            write("a.txt", "staged\n");
            sh(["add", "a.txt"]);

            const { output } = await run(failing((files) => { writeFileSync(files[0] ?? "", "task\n"); }));

            expect(output).toContain("The repository has no commit yet");
            expect(backupRefs()).toHaveLength(1);
        });

        it("ends the run with the files and the index as they were when the tree build fails, before anything is hidden", async () => {
            expect.assertions(6);

            write("a.txt", "base\n");
            commitAll();
            sh(["checkout", "-q", "-b", "other"]);
            write("a.txt", "other\n");
            commitAll("other");
            sh(["checkout", "-q", "main"]);
            write("a.txt", "main\n");
            commitAll("main");

            try {
                sh(["merge", "other"]);
            } catch {
                // Conflict.
            }

            const before = stateOf();
            const ran: string[] = [];
            const { output, success } = await run(() => {
                ran.push("task");
            });

            expect(success).toBe(false);
            expect(output).toMatch(/write-tree/);
            expect(ran).toStrictEqual([]);
            expect(backupRefs()).toStrictEqual([]);
            expect(stateOf()).toStrictEqual(before);
            expect(sh(["stash", "list"])).toBe("");
        });

        it("rolls back a sparse checkout without bringing the files outside it back", async () => {
            expect.assertions(4);

            write("in/a.txt", "a\n");
            write("out/b.txt", "b\n");
            commitAll();
            sh(["sparse-checkout", "init", "--no-cone"]);
            sh(["sparse-checkout", "set", "in/*"]);

            expect(existsSync(join(root, "out"))).toBe(false);

            write("in/a.txt", "a staged\n");
            sh(["add", "in/a.txt"]);
            write("in/a.txt", "a staged\na unstaged\n");

            const before = stateOf();
            const { success } = await run(failing((files) => { writeFileSync(files[0] ?? "", "task\n"); }), { revert: true });

            expect(success).toBe(false);
            expect(existsSync(join(root, "out"))).toBe(false);
            expect(stateOf()).toStrictEqual(before);
        });

        it("rolls back an inherited GIT_INDEX_FILE and leaves the real index alone", async () => {
            expect.assertions(5);

            // What a `git commit <path>` hook sees: an index of its own, with more staged than the real one.
            write("a.txt", "a\n");
            write("b.txt", "b\n");
            commitAll();
            write("a.txt", "a staged\n");
            sh(["add", "a.txt"]);

            const realIndex = join(root, ".git", "index");
            const temporary = join(root, ".git", "next-index-1.lock");

            writeFileSync(temporary, readFileSync(realIndex));
            execFileSync("git", ["add", "b.txt"], { cwd: root, env: { ...process.env, GIT_INDEX_FILE: temporary } });
            write("b.txt", "b edited\n");
            execFileSync("git", ["add", "b.txt"], { cwd: root, env: { ...process.env, GIT_INDEX_FILE: temporary } });
            write("b.txt", "b edited\nb unstaged\n");

            const environment = { GIT_INDEX_FILE: temporary };
            const realBefore = readFileSync(realIndex);
            const before = stateOf(root, environment);

            process.env["GIT_INDEX_FILE"] = temporary;

            let result: { output: string; success: boolean };

            try {
                result = await run(failing((files) => { files.forEach((file) => { writeFileSync(file, "task\n"); }); }), { revert: true });
            } finally {
                Reflect.deleteProperty(process.env, "GIT_INDEX_FILE");
            }

            expect(result.success).toBe(false);
            expect(stateOf(root, environment)).toStrictEqual(before);
            // `git write-tree` and the rest of the run never wrote the real index.
            expect(readFileSync(realIndex).equals(realBefore)).toBe(true);
            expect(backupRefs()).toStrictEqual([]);
            expect(readdirSync(join(root, ".git")).filter((name) => name.startsWith("vis-staged-"))).toStrictEqual([]);
        });

        it("tells a commit hook's user not to reset when the backup came from a temporary index, and its restore command touches only the files it names", async () => {
            expect.assertions(6);

            // `git commit a.txt`: the hook's index holds a.txt only, the real one also holds a file the commit leaves out.
            write("a.txt", "a\n");
            commitAll();
            write("a.txt", "a staged\n");
            sh(["add", "a.txt"]);
            write("new.txt", "new, staged for a later commit\n");
            sh(["add", "new.txt"]);

            const temporary = join(root, ".git", "next-index-1.lock");

            writeFileSync(temporary, readFileSync(join(root, ".git", "index")));
            execFileSync("git", ["rm", "-q", "--cached", "new.txt"], { cwd: root, env: { ...process.env, GIT_INDEX_FILE: temporary } });
            write("a.txt", "a staged\na unstaged\n");

            process.env["GIT_INDEX_FILE"] = temporary;

            let result: { output: string; success: boolean };

            try {
                result = await run(failing((files) => { writeFileSync(files[0] ?? "", "task\n"); }));
            } finally {
                Reflect.deleteProperty(process.env, "GIT_INDEX_FILE");
            }

            const [ref] = backupRefs();
            const sha = sh(["rev-parse", ref ?? ""]);

            expect(result.success).toBe(false);
            expect(result.output).toContain(`Restore a file with: git restore --source=${sha} --worktree -- <path>`);
            expect(result.output).not.toContain("Restore with: git reset --hard");

            sh(["restore", `--source=${sha}`, "--worktree", "--", "a.txt"]);

            // The file comes back as it was, and what the real index holds for the other commit is still there.
            expect(read("a.txt")).toBe("a staged\na unstaged\n");
            expect(read("new.txt")).toBe("new, staged for a later commit\n");
            expect(sh(["status", "--porcelain=v1"]).split("\n")).toContain("A  new.txt");
        });

        it("keeps a skip-worktree file with a local edit, and its bit, through a failed --revert", async () => {
            expect.assertions(5);

            write("a.txt", "a\n");
            write("c.cfg", "v1\n");
            commitAll();
            write("c.cfg", "v2\n");
            sh(["add", "c.cfg"]);
            sh(["update-index", "--skip-worktree", "c.cfg"]);
            write("c.cfg", "local edit\n");
            write("a.txt", "a staged\n");
            sh(["add", "a.txt"]);

            const trees = await snapshotTrees(root, join(root, ".git"));

            // The path is not in the working tree by design, so the snapshot holds the index's version: not a deletion.
            expect(sh(["show", `${trees.worktreeTree}:c.cfg`])).toBe("v2");

            const before = stateOf();
            const { success } = await run(failing((files) => { writeFileSync(files[0] ?? "", "task\n"); }), { revert: true });

            expect(success).toBe(false);
            expect(read("c.cfg")).toBe("local edit\n");
            expect(sh(["ls-files", "-t", "c.cfg"])).toBe("S c.cfg");
            expect(stateOf()).toStrictEqual(before);
        });

        it("backs up a file that was replaced by a directory in the index instead of refusing every commit", async () => {
            expect.assertions(4);

            write("conf", "was a file\n");
            write("a.txt", "a\n");
            commitAll();
            sh(["rm", "-q", "conf"]);
            write("conf/a.txt", "now a directory\n");
            sh(["add", "conf/a.txt"]);

            const before = stateOf();
            const ok = await run(() => {});

            expect(ok.success).toBe(true);
            expect(backupRefs()).toStrictEqual([]);

            const failed = await run(failing((files) => { writeFileSync(files[0] ?? "", "task\n"); }), { revert: true });

            expect(failed.success).toBe(false);
            expect(stateOf()).toStrictEqual(before);
        });

        it("names a path that is not valid UTF-8 as git does when the backup removes it from the working tree's tree", async () => {
            expect.assertions(2);

            // The entry exists only in the index and in HEAD, so no file system has to accept the name.
            const name = Buffer.concat([Buffer.from("z"), Buffer.from([0xff]), Buffer.from(".md")]);
            const blob = execFileSync("git", ["hash-object", "-w", "--stdin"], { cwd: root, input: "x\n" }).toString().trim();

            execFileSync("git", ["update-index", "--add", "-z", "--index-info"], { cwd: root, input: Buffer.concat([Buffer.from(`100644 ${blob} 0\t`), name, Buffer.from([0])]) });
            write("a.txt", "a\n");
            sh(["add", "a.txt"]);
            sh(["commit", "-q", "-m", "init"]);

            const trees = await snapshotTrees(root, join(root, ".git"));
            const listed = (tree: string): Buffer => execFileSync("git", ["ls-tree", "-r", "--name-only", "-z", tree], { cwd: root });

            expect(listed(trees.indexTree).indexOf(Buffer.from([0x7a, 0xff]))).toBeGreaterThanOrEqual(0);
            expect(listed(trees.worktreeTree).indexOf(Buffer.from([0x7a, 0xff]))).toBe(-1);
        });

        it("puts the intent-to-add marker back when the tasks failed and nothing was reverted", async () => {
            expect.assertions(3);

            write("a.txt", "a\n");
            commitAll();
            write("a.txt", "a staged\n");
            sh(["add", "a.txt"]);
            write("new.txt", "new\n");
            sh(["add", "--intent-to-add", "new.txt"]);

            const { success } = await run(failing(() => {}));

            expect(success).toBe(false);
            expect(sh(["status", "--porcelain=v1"]).split("\n")).toContain(" A new.txt");
            expect(backupRefs()).toStrictEqual([]);
        });

        it("puts the hidden hunk back when the rollback fails before it wrote anything", async () => {
            expect.assertions(3);

            write("a.txt", "a\n");
            commitAll();
            write("a.txt", "a staged\n");
            sh(["add", "a.txt"]);
            write("a.txt", "a staged\na unstaged\n");

            // A `git` that cannot start the first write of the rollback, as when another process holds `index.lock`.
            const shim = join(scratch, "bin");
            const realGit = execFileSync("which", ["git"], { encoding: "utf8" }).trim();

            mkdirSync(shim, { recursive: true });
            writeFileSync(join(shim, "git"), `#!/bin/sh\nfor argument in "$@"; do\n  if [ "$argument" = "read-tree" ]; then echo "fatal: Unable to create index.lock" >&2; exit 128; fi\ndone\nexec "${realGit}" "$@"\n`);
            chmodSync(join(shim, "git"), 0o755);

            const originalPath = process.env["PATH"];

            process.env["PATH"] = `${shim}:${originalPath}`;

            let result: { output: string; success: boolean };

            try {
                result = await run(failing((files) => { writeFileSync(files[0] ?? "", "task\n"); }), { revert: true });
            } finally {
                process.env["PATH"] = originalPath;
            }

            expect(result.success).toBe(false);
            // The rollback never started: the task's write stays, and the hunk it hid is back.
            expect(read("a.txt")).toBe("task\na unstaged\n");
            expect(backupRefs()).toHaveLength(1);
        });

        it.each([
            ["cherry-pick", "CHERRY_PICK_HEAD", ["cherry-pick", "other"]],
            ["revert", "REVERT_HEAD", ["revert", "--no-edit", "HEAD~1"]],
            ["rebase", "REBASE_HEAD", ["rebase", "other"]],
        ] as const)("keeps %s state across a failed --revert run", async (_name, stateFile, command) => {
            expect.assertions(4);

            write("a.txt", "base\n");
            commitAll();
            sh(["checkout", "-q", "-b", "other"]);
            write("a.txt", "other\n");
            commitAll("other");
            sh(["checkout", "-q", "main"]);
            write("a.txt", "main\n");
            commitAll("main");
            write("a.txt", "main later\n");
            commitAll("later");

            try {
                sh([...command]);
            } catch {
                // The conflict leaves the operation half done, which is what a hook runs under.
            }

            expect(existsSync(join(root, ".git", stateFile))).toBe(true);

            // Resolve the conflict: this is the index a `git commit` / `git cherry-pick --continue` hands the hook.
            write("a.txt", "resolved\n");
            sh(["add", "a.txt"]);

            const stateBefore = readFileSync(join(root, ".git", stateFile), "utf8");
            const before = stateOf();

            const failed = await run(failing((files) => { writeFileSync(files[0] ?? "", "task\n"); }), { revert: true });

            expect(failed.success).toBe(false);
            expect(readFileSync(join(root, ".git", stateFile), "utf8")).toBe(stateBefore);
            expect(stateOf()).toStrictEqual(before);
        });
    });
});

describe("a run that is killed", () => {
    it("leaves the backup ref, and the commands of the hint bring the user's index and files back", { timeout: 60_000 }, async () => {
        expect.assertions(6);

        // SIGKILL runs no cleanup at all, so the run has to be a process of its own: bundle the workflow next to
        // the installed packages it imports and start it from a script.
        const packageRoot = fileURLToPath(new URL("../..", import.meta.url));
        const directory = join(packageRoot, "node_modules", ".cache", `vis-staged-kill-${process.pid}`);

        mkdirSync(directory, { recursive: true });

        try {
            execFileSync(join(packageRoot, "node_modules", ".bin", "esbuild"), [join(packageRoot, "src", "staged", "index.ts"), "--bundle", "--platform=node", "--format=esm", "--packages=external", "--jsx=automatic", `--outfile=${join(directory, "staged.mjs")}`, "--log-level=error"]);

            const marker = join(scratch, "task-pid");

            writeFileSync(
                join(directory, "run.mjs"),
                `import { runStaged } from "./staged.mjs";\nconst [cwd, marker] = process.argv.slice(2);\nawait runStaged({ config: { "*.txt": \`sh -c 'echo $$ > "$1"; sleep 60' sh \${marker}\` }, cwd, quiet: true, stash: true });\n`,
            );

            write("a.txt", "base\n");
            write("b.txt", "base\n");
            commitAll();
            write("a.txt", "staged\n");
            sh(["add", "a.txt"]);
            write("a.txt", "staged\nunstaged\n");
            rmSync(join(root, "b.txt"));
            write("untracked.txt", "u\n");

            const before = stateOf();
            const child = spawn(process.execPath, [join(directory, "run.mjs"), root, marker], { env: { ...process.env, CI: "1" }, stdio: "ignore" });

            for (let waited = 0; !existsSync(marker) && waited < 20_000; waited += 50) {
                await new Promise((resolve) => {
                    setTimeout(resolve, 50);
                });
            }

            expect(existsSync(marker)).toBe(true);

            // Mid-run: the unstaged hunk is hidden, and the backup is already there.
            expect(read("a.txt")).toBe("staged\n");

            child.kill("SIGKILL");
            process.kill(Number(readFileSync(marker, "utf8").trim()), "SIGKILL");

            const [ref] = backupRefs();

            expect(ref).toMatch(REF_PATTERN);
            expect(sh(["stash", "list"])).toBe("");

            const sha = sh(["rev-parse", ref ?? ""]);
            const hint = describeBackup({ ref: ref ?? "", sha, unborn: false });
            const restore = /Restore with: (git reset --hard && git stash apply --index \S+)/.exec(hint)?.[1] ?? "";

            expect(restore).toBe(`git reset --hard && git stash apply --index ${sha}`);

            execFileSync("sh", ["-c", restore], { cwd: root });

            expect(stateOf()).toStrictEqual(before);
        } finally {
            rmSync(directory, { force: true, recursive: true });
        }
    });
});

describe("two worktrees", () => {
    it("keep their backups apart: one's ref is not seen from the other, and neither touches the shared stash list", async () => {
        expect.assertions(4);

        write("a.txt", "base\n");
        commitAll();

        const other = join(scratch, "other");

        sh(["worktree", "add", "-q", other, "-b", "other"]);
        write("a.txt", "main side\n");
        writeFileSync(join(other, "a.txt"), "other side\n");

        const here = await createBackup(root, sh(["rev-parse", "--absolute-git-dir"], root));
        const there = await createBackup(other, sh(["rev-parse", "--absolute-git-dir"], other));

        expect(backupRefs(root)).toStrictEqual([here?.ref]);
        expect(backupRefs(other)).toStrictEqual([there?.ref]);
        expect(sh(["stash", "list"], root)).toBe("");

        await dropBackup(root, here);

        expect([backupRefs(root), backupRefs(other)]).toStrictEqual([[], [there?.ref]]);
    });
});
