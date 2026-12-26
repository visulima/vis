import type { SpawnSyncReturns } from "node:child_process";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

import { join } from "@visulima/path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { runStaged } from "../../src/staged";
import { GitWorkflow } from "../../src/staged/git";
import { createBackup } from "../../src/staged/git/stash";
import { recoverLeftover } from "../../src/staged/recover";
import type { RecoveryState } from "../../src/staged/recovery-state";
import { describeLeftover, findLeftovers, parseRecoveryState, recoveryStatePath, removeRecoveryState, writeRecoveryState } from "../../src/staged/recovery-state";
import { acquireRunLock } from "../../src/staged/run-lock";

/**
 * A `vis staged` run with a backup writes a record of itself before it touches a file and removes it with the backup.
 * A run that is killed leaves it behind, and the next run that holds the lock recovers it (`src/staged/recover.ts`):
 * it puts back a hidden edit only into a file that still holds exactly the staged content, never overwrites any other
 * file, and deletes the backup after two clean looks in two runs.
 */

const GIT_ENV_VARS = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_COMMON_DIR", "GIT_NAMESPACE", "GIT_PREFIX", "GIT_CEILING_DIRECTORIES"] as const;

const packageRoot = fileURLToPath(new URL("../..", import.meta.url));

let root: string;
let scratch: string;
let savedEnvironment: Record<string, string | undefined>;

const sh = (args: string[], cwd: string = root): string => execFileSync("git", args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();

const write = (name: string, content: string): void => {
    mkdirSync(join(root, name, ".."), { recursive: true });
    writeFileSync(join(root, name), content);
};

const gitDirectory = (): string => sh(["rev-parse", "--absolute-git-dir"]);

const stateFiles = (directory: string = gitDirectory()): string[] => readdirSync(directory).filter((name) => name.startsWith("vis-staged.state-")).toSorted();

/** The process group a task named in `marker`: the file exists before its content is written, so wait for a number, never act on 0. */
const groupOf = async (marker: string): Promise<number> => {
    for (let waited = 0; waited < 5000; waited += 25) {
        const group = Number(readFileSync(marker, "utf8").trim());

        if (group > 1) {
            return group;
        }

        await new Promise((resolve) => {
            setTimeout(resolve, 25);
        });
    }

    throw new Error("the task did not name its process group");
};

const backupRefs = (): string[] => sh(["for-each-ref", "--format=%(refname)", "refs/worktree/vis-staged/"]).split("\n").filter(Boolean);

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
const stateOf = (): { files: Record<string, string>; index: string; status: string } => {
    return { files: filesOf(root), index: sh(["ls-files", "-s", "-t"]), status: sh(["status", "--porcelain=v1", "-uall"]) };
};

/** One file staged in part: `a.txt` has a staged and an unstaged change, `b.txt` an unstaged one, and `u.txt` is untracked. */
const dirtyRepository = (): void => {
    write("a.txt", "base\n");
    write("b.txt", "base\n");
    sh(["add", "-A"]);
    sh(["commit", "-q", "-m", "init"]);
    write("a.txt", "staged\n");
    sh(["add", "a.txt"]);
    write("a.txt", "staged\nunstaged\n");
    write("b.txt", "base\nvisible\n");
    write("u.txt", "untracked\n");
};

const sample = (overrides: Partial<RecoveryState> = {}): RecoveryState => {
    return {
        backupCommit: "a".repeat(40),
        backupRef: "refs/worktree/vis-staged/1-2-abcdef",
        cleanLooks: 0,
        foreignIndex: false,
        hiddenPaths: ["a.txt"],
        hideAll: false,
        indexTree: "b".repeat(40),
        pid: 4242,
        restoredPaths: [],
        startedAt: 1_766_487_600_123,
        taskGroups: [],
        unborn: false,
        unstagedPaths: ["b.txt"],
        version: 1,
        ...overrides,
    };
};

/** Whether the native addon that holds the run lock is built: without it a run goes on without a lock, and without a record. */
const lockAvailable = await (async (): Promise<boolean> => {
    const directory = mkdtempSync(join(tmpdir(), "vis-staged-lock-probe-"));

    try {
        const lock = await acquireRunLock(directory);

        lock.release();

        return lock.held;
    } finally {
        rmSync(directory, { force: true, recursive: true });
    }
})();

beforeEach(() => {
    savedEnvironment = Object.fromEntries(GIT_ENV_VARS.map((name) => [name, process.env[name]]));

    for (const name of GIT_ENV_VARS) {
        Reflect.deleteProperty(process.env, name);
    }

    root = realpathSync.native(mkdtempSync(join(tmpdir(), "vis-staged-recovery-")));
    scratch = mkdtempSync(join(tmpdir(), "vis-staged-recovery-scratch-"));
    sh(["init", "-q", "-b", "main"]);
    sh(["config", "user.email", "test@example.com"]);
    sh(["config", "user.name", "Vis Test"]);
    sh(["config", "commit.gpgsign", "false"]);
    sh(["config", "core.autocrlf", "false"]);
});

afterEach(() => {
    for (const [name, value] of Object.entries(savedEnvironment)) {
        if (value === undefined) {
            Reflect.deleteProperty(process.env, name);
        } else {
            process.env[name] = value;
        }
    }

    vi.restoreAllMocks();
    rmSync(root, { force: true, recursive: true });
    rmSync(scratch, { force: true, recursive: true });
});

describe("the state file", () => {
    it("is written whole, read back as it was, and leaves no temporary file", () => {
        expect.assertions(4);

        const directory = scratch;
        const path = writeRecoveryState(directory, sample());

        expect(path).toBe(join(directory, "vis-staged.state-1-2-abcdef.json"));
        expect(readdirSync(directory)).toStrictEqual(["vis-staged.state-1-2-abcdef.json"]);
        expect(parseRecoveryState(readFileSync(path, "utf8"))).toStrictEqual({ state: sample() });

        removeRecoveryState(path);
        removeRecoveryState(path);

        expect(readdirSync(directory)).toStrictEqual([]);
    });

    it("fails with the error of the file system, and leaves nothing, when it cannot be written", () => {
        expect.assertions(2);

        expect(() => writeRecoveryState(join(scratch, "missing"), sample())).toThrow(/ENOENT/);
        expect(readdirSync(scratch)).toStrictEqual([]);
    });

    it("tells a corrupt file from a format it does not know", () => {
        expect.assertions(12);

        expect(parseRecoveryState("not json")).toStrictEqual({ problem: "corrupt" });
        expect(parseRecoveryState("[]")).toStrictEqual({ problem: "corrupt" });
        expect(parseRecoveryState("{}")).toStrictEqual({ problem: "corrupt" });
        expect(parseRecoveryState(JSON.stringify({ ...sample(), version: "1" }))).toStrictEqual({ problem: "corrupt" });
        expect(parseRecoveryState(JSON.stringify({ ...sample(), hiddenPaths: [1] }))).toStrictEqual({ problem: "corrupt" });
        expect(parseRecoveryState(JSON.stringify({ ...sample(), startedAt: -1 }))).toStrictEqual({ problem: "corrupt" });
        expect(parseRecoveryState(JSON.stringify({ anything: true, version: 2 }))).toStrictEqual({ problem: "version", version: 2 });

        // A file from before the restore rules has no count of looks; a count that is not a whole number is not one.
        const older: Record<string, unknown> = { ...sample() };

        for (const key of ["cleanLooks", "restoredPaths", "taskGroups"]) {
            Reflect.deleteProperty(older, key);
        }

        expect(parseRecoveryState(JSON.stringify(older))).toStrictEqual({ state: sample() });
        expect(parseRecoveryState(JSON.stringify({ ...sample(), cleanLooks: -1 }))).toStrictEqual({ problem: "corrupt" });
        expect(parseRecoveryState(JSON.stringify({ ...sample(), cleanLooks: "1" }))).toStrictEqual({ problem: "corrupt" });
        expect(parseRecoveryState(JSON.stringify({ ...sample(), taskGroups: [1] }))).toStrictEqual({ problem: "corrupt" });
        expect(parseRecoveryState(JSON.stringify({ ...sample(), restoredPaths: [1] }))).toStrictEqual({ problem: "corrupt" });
    });

    it("is found by name under the lock, never deleted when it is bad, and the half-written files of dead runs are swept", () => {
        expect.assertions(5);

        writeFileSync(join(scratch, "vis-staged.state-1-1-aaaaaa.json"), "garbage");
        writeFileSync(join(scratch, "vis-staged.state-1-1-aaaaaa.json.tmp"), "{");
        writeFileSync(join(scratch, "vis-staged.lock"), "");
        writeRecoveryState(scratch, sample());

        const found = findLeftovers(scratch);

        // The state first (newest run first), then what holds none.
        expect(found.map((leftover) => leftover.problem)).toStrictEqual([undefined, "corrupt"]);
        expect(found[0]?.state).toStrictEqual(sample());
        expect(existsSync(join(scratch, "vis-staged.state-1-1-aaaaaa.json"))).toBe(true);
        expect(existsSync(join(scratch, "vis-staged.state-1-1-aaaaaa.json.tmp"))).toBe(false);
        expect(existsSync(join(scratch, "vis-staged.lock"))).toBe(true);
    });

    it("says what was left, which ref, the command that applies it and how to delete it, in one stable text", () => {
        expect.assertions(4);

        const path = "/repo/.git/vis-staged.state-1-2-abcdef.json";
        const message = describeLeftover({ path, state: sample({ hiddenPaths: ["a b.txt"], unstagedPaths: Array.from({ length: 12 }, (_, index) => `f${index}.txt`) }) });

        expect(message).toBe(
            "A previous `vis staged` run in this worktree did not finish (pid 4242, started 2025-12-23T11:00:00.123Z).\n"
            + `Backup is preserved under refs/worktree/vis-staged/1-2-abcdef (commit aaaaaaa). Restore with: git reset --hard && git stash apply --index ${"a".repeat(40)} (the reset discards uncommitted changes). Delete it with: git update-ref -d refs/worktree/vis-staged/1-2-abcdef\n`
            + "It took the unstaged changes of these files out of the working tree: a b.txt.\n"
            + "Unstaged changes it left in the working tree: f0.txt, f1.txt, f2.txt, f3.txt, f4.txt, f5.txt, f6.txt, f7.txt, f8.txt, f9.txt and 2 more.\n"
            + `Nothing was restored automatically. Delete this record with: rm ${path}`,
        );
        expect(describeLeftover({ path: "/a b/x.json", problem: "corrupt" })).toBe("The `vis staged` recovery state /a b/x.json is corrupt, so it was left in place. Look at it, and delete it with: rm '/a b/x.json'");
        expect(describeLeftover({ path, problem: "version", version: 7 })).toContain("has format version 7, which this vis does not know");
        expect(describeLeftover({ path, state: sample({ hiddenPaths: [], hideAll: true }) })).toContain("It ran with --hide-all");
    });

    it("says what was put back, what was left and what the look found, and does not call a deleted backup preserved", () => {
        expect.assertions(11);

        const path = "/repo/.git/vis-staged.state-1-2-abcdef.json";
        const leftover = { path, state: sample({ hiddenPaths: ["a.txt", "b.txt"] }) };
        const recovery = { left: ["b.txt"], restored: ["a.txt"] } as const;

        const first = describeLeftover(leftover, { ...recovery, look: { dropped: false, kind: "clean", looks: 1 } });

        expect(first).toContain("Put back the unstaged changes of: a.txt.\n");
        expect(first).toContain("Not put back: the file is not what the run left behind, cannot be written back byte for byte, or was already settled (a task, a filter or you changed it, it is deleted or no plain file, or an earlier look or a newer leftover dealt with it): b.txt. The backup holds their content from before the run.\n");
        expect(first).toContain("Backup is preserved under");
        expect(first.endsWith("Clean look 1 of 2: the working tree and the index match the backup. The next run that holds the lock looks again, and deletes the backup and this record if both still match.")).toBe(true);

        const second = describeLeftover(leftover, { left: [], look: { dropped: true, kind: "clean", looks: 2 }, restored: [] });

        expect(second).not.toContain("Backup is preserved");
        expect(second.endsWith("Clean look 2 of 2: the working tree and the index match the backup. Deleted the backup ref refs/worktree/vis-staged/1-2-abcdef and this record.")).toBe(true);
        expect(describeLeftover(leftover, { left: [], look: { kind: "dirty", paths: ["x.txt", "y.txt"] }, restored: [] })).toContain(`differs from the backup in: x.txt, y.txt. The backup and this record were kept. Delete this record with: rm ${path}`);
        expect(describeLeftover(leftover, { left: [], look: { kind: "missing" }, restored: [] })).toContain("is gone or names another commit, so nothing was restored.");
        expect(describeLeftover(leftover, { left: [], look: { groups: [41, 42], kind: "busy", records: [path] }, restored: [] })).toContain(`may still be writing (process group 41, 42), so nothing was put back and nothing was deleted. The next run that holds the lock tries again. To stop waiting for them, delete the record that lists them: rm ${path}`);
        expect(describeLeftover(leftover, { left: [], look: { kind: "failed", message: "boom" }, restored: ["a.txt"] })).toContain(`Could not look at the working tree and the index (boom). The backup and this record were kept. Delete this record with: rm ${path}`);
        expect(describeLeftover(leftover, { left: [], look: { dropped: true, kind: "clean", looks: 2, refError: "locked" }, restored: [] })).toContain("Deleted this record, but not the backup ref refs/worktree/vis-staged/1-2-abcdef (locked). Delete it with: git update-ref -d refs/worktree/vis-staged/1-2-abcdef");
    });
});

describe("the workflow", () => {
    const prepared = async (configure: (workflow: GitWorkflow) => void = () => {}): Promise<GitWorkflow> => {
        dirtyRepository();
        sh(["add", "b.txt"]);
        write("b.txt", "base\nvisible\nunstaged\n");

        const workflow = new GitWorkflow({ cwd: root, hidePartiallyStaged: true, stash: true });

        workflow.recordRecoveryState = true;
        configure(workflow);
        await workflow.prepare();

        return workflow;
    };

    it("writes the state after the backup and before the first change to the index or a file", async () => {
        expect.assertions(7);

        const seen: { files: Record<string, string>; index: string; refs: string[] }[] = [];
        const workflow = await prepared((target) => {
            // Everything the user has stands exactly as the user left it at the moment the record is written.
            const original = target.writeRecoveryState;

            target.writeRecoveryState = (directory, state) => {
                seen.push({ files: filesOf(root), index: sh(["ls-files", "-s", "-t"]), refs: backupRefs() });

                return original(directory, state);
            };
        });

        expect(seen).toHaveLength(1);
        expect(seen[0]?.refs).toHaveLength(1);
        expect(seen[0]?.files["a.txt"]).toBe("staged\nunstaged\n");
        expect(seen[0]?.files["b.txt"]).toBe("base\nvisible\nunstaged\n");
        expect(seen[0]?.files["u.txt"]).toBe("untracked\n");

        // Once prepared, the hunks are out of the working tree: a.txt is hidden, and the file that says so is there.
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\n");

        const [name] = stateFiles();

        expect(name).toBe(`vis-staged.state-${backupRefs()[0]?.split("/").pop()}.json`);

        await workflow.cleanup(true);
    });

    it("records the backup, the index tree, the hidden paths and the unstaged paths that stay visible", async () => {
        expect.assertions(1);

        const workflow = await prepared();
        const [ref] = backupRefs();
        const parsed = parseRecoveryState(readFileSync(recoveryStatePath(gitDirectory(), ref ?? ""), "utf8"));

        // `b.txt` is staged in part too, so both hide; nothing unstaged is left visible beside them.
        expect(parsed).toStrictEqual({
            state: expect.objectContaining({
                backupCommit: sh(["rev-parse", ref ?? ""]),
                backupRef: ref,
                foreignIndex: false,
                hiddenPaths: ["a.txt", "b.txt"],
                hideAll: false,
                indexTree: sh(["rev-parse", `${ref}^2^{tree}`]),
                pid: process.pid,
                unborn: false,
                unstagedPaths: [],
            }),
        });

        await workflow.cleanup(true);
    });

    it("lists an unstaged change that stays in the working tree as visible", async () => {
        expect.assertions(1);

        dirtyRepository();

        const workflow = new GitWorkflow({ cwd: root, stash: true });

        workflow.recordRecoveryState = true;
        await workflow.prepare();

        const [ref] = backupRefs();
        const parsed = parseRecoveryState(readFileSync(recoveryStatePath(gitDirectory(), ref ?? ""), "utf8"));

        expect(parsed).toStrictEqual({ state: expect.objectContaining({ hiddenPaths: ["a.txt"], unstagedPaths: ["b.txt"] }) });

        await workflow.cleanup(true);
    });

    it("removes the state with the backup on a clean finish and on a successful rollback", async () => {
        expect.assertions(6);

        const first = await prepared();

        expect(stateFiles()).toHaveLength(1);

        await first.cleanup(true);

        expect(stateFiles()).toStrictEqual([]);
        expect(backupRefs()).toStrictEqual([]);

        const second = new GitWorkflow({ cwd: root, hidePartiallyStaged: true, stash: true });

        second.recordRecoveryState = true;
        write("a.txt", "staged\nunstaged\nagain\n");
        await second.prepare();

        expect(stateFiles()).toHaveLength(1);

        await second.revert();

        expect(stateFiles()).toStrictEqual([]);
        expect(backupRefs()).toStrictEqual([]);
    });

    it("writes nothing for a run that does not hold the lock, or that made no backup", async () => {
        expect.assertions(2);

        dirtyRepository();

        const withoutLock = new GitWorkflow({ cwd: root, stash: true });

        await withoutLock.prepare();
        await withoutLock.cleanup(true);

        const withoutBackup = new GitWorkflow({ cwd: root, stash: false });

        withoutBackup.recordRecoveryState = true;
        await withoutBackup.prepare();
        await withoutBackup.cleanup(true);

        expect(stateFiles()).toStrictEqual([]);
        expect(withoutBackup.warnings.filter((message) => message.startsWith("Cannot record"))).toStrictEqual([]);
    });

    it("goes on with one warning and without a state when the state cannot be written, and the backup is there", async () => {
        expect.assertions(6);

        const workflow = await prepared((target) => {
            target.writeRecoveryState = () => {
                throw Object.assign(new Error("EACCES: permission denied, open 'state'"), { code: "EACCES" });
            };
        });

        expect(workflow.warnings).toHaveLength(1);
        expect(workflow.warnings[0]).toMatch(/^Cannot record the recovery state in .+ \(EACCES: permission denied, open 'state'\); continuing without it\.$/);
        expect(stateFiles()).toStrictEqual([]);
        expect(backupRefs()).toHaveLength(1);
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\n");

        await workflow.cleanup(true);

        expect(backupRefs()).toStrictEqual([]);
    });

    // The superuser writes anywhere.
    it.skipIf(process.getuid?.() === 0)("goes on when the git directory takes no new file", async () => {
        expect.assertions(3);

        dirtyRepository();

        const workflow = new GitWorkflow({ cwd: root, stash: true });

        workflow.recordRecoveryState = true;
        // The backup itself needs the git directory to take its private index copy, so the state is what fails here.
        workflow.writeRecoveryState = (directory, state) => {
            chmodSync(directory, 0o555);

            try {
                return writeRecoveryState(directory, state);
            } finally {
                chmodSync(directory, 0o755);
            }
        };

        await workflow.prepare();

        expect(workflow.warnings.filter((message) => message.startsWith("Cannot record the recovery state"))).toHaveLength(1);
        expect(stateFiles()).toStrictEqual([]);

        await workflow.cleanup(true);

        expect(backupRefs()).toStrictEqual([]);
    });
});

describe.skipIf(!lockAvailable)("a run", () => {
    const output = async (options: Record<string, unknown>): Promise<{ stderr: string; success: boolean }> => {
        const chunks: string[] = [];

        vi.spyOn(process.stderr, "write").mockImplementation((chunk: string | Uint8Array) => {
            chunks.push(String(chunk));

            return true;
        });

        const result = await runStaged({ cwd: root, stash: true, ...options });

        vi.restoreAllMocks();

        return { stderr: chunks.join(""), success: result.success };
    };

    it("that finishes well leaves no state file and reports nothing", async () => {
        expect.assertions(4);

        dirtyRepository();

        const before = stateOf();
        const { stderr, success } = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(success).toBe(true);
        expect(stderr).not.toContain("did not finish");
        expect(stateFiles()).toStrictEqual([]);
        expect(stateOf()).toStrictEqual(before);
    });

    it("that ends early because no staged file matches a pattern leaves no state file", async () => {
        expect.assertions(3);

        write("a.txt", "base\n");
        sh(["add", "-A"]);
        sh(["commit", "-q", "-m", "init"]);
        write("a.txt", "staged\n");
        sh(["add", "a.txt"]);

        const { stderr, success } = await output({ config: { "*.nomatch": { task: () => {}, title: "task" } } });

        expect(success).toBe(true);
        expect(stderr).toContain("No staged files matched any pattern.");
        expect(stateFiles()).toStrictEqual([]);
    });

    it("whose tasks emptied the commit puts everything back from the backup and leaves no state file", async () => {
        expect.assertions(3);

        dirtyRepository();

        const { success } = await output({
            config: {
                "a.txt": {
                    task: () => {
                        write("a.txt", "base\n");
                    },
                    title: "undo",
                },
            },
            hidePartiallyStaged: false,
        });

        expect(success).toBe(false);
        expect(stateFiles()).toStrictEqual([]);
        expect(backupRefs()).toStrictEqual([]);
    });

    it("that fails and rolls back (--revert) leaves no state file", async () => {
        expect.assertions(3);

        dirtyRepository();

        const { success } = await output({
            config: {
                "*.txt": {
                    task: () => {
                        throw new Error("task failed");
                    },
                    title: "task",
                },
            },
            revert: true,
        });

        expect(success).toBe(false);
        expect(stateFiles()).toStrictEqual([]);
        expect(backupRefs()).toStrictEqual([]);
    });

    it("reports a leftover of a dead run once, counts the first clean look in its record, keeps the backup, and changes no file of the user's", async () => {
        expect.assertions(9);

        dirtyRepository();
        sh(["add", "b.txt"]);

        const dead = await createBackup(root, gitDirectory());
        const path = writeRecoveryState(gitDirectory(), sample({ backupCommit: dead?.sha ?? "", backupRef: dead?.ref ?? "", indexTree: dead?.indexTree ?? "", pid: 999_999 }));
        const before = stateOf();
        const { stderr, success } = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(success).toBe(true);
        expect(stderr.match(/did not finish/g)).toHaveLength(1);
        expect(stderr).toContain(`Backup is preserved under ${dead?.ref}`);
        expect(stderr).toContain(`git stash apply --index ${dead?.sha}`);
        expect(stderr).toContain("Clean look 1 of 2: the working tree and the index match the backup.");

        // The record keeps the count, and nothing else of it changes.
        expect(parseRecoveryState(readFileSync(path, "utf8"))).toStrictEqual({ state: sample({ backupCommit: dead?.sha ?? "", backupRef: dead?.ref ?? "", cleanLooks: 1, indexTree: dead?.indexTree ?? "", pid: 999_999, restoredPaths: ["a.txt"] }) });
        expect(backupRefs()).toStrictEqual([dead?.ref]);
        expect(stateOf()).toStrictEqual(before);

        // The second run is the second look: it deletes the backup and the record, and no file of the user's changes.
        const again = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(again.stderr).toContain(`Clean look 2 of 2: the working tree and the index match the backup. Deleted the backup ref ${dead?.ref} and this record.`);
    });

    it("goes on with one warning when a leftover cannot be recovered, and keeps it as it is", async () => {
        expect.assertions(6);

        dirtyRepository();
        sh(["add", "b.txt"]);

        // A ref to a commit that is no backup (it has no index parent): git fails when the trees are read.
        const head = sh(["rev-parse", "HEAD"]);

        sh(["update-ref", "refs/worktree/vis-staged/1-2-abcdef", head]);

        const path = writeRecoveryState(gitDirectory(), sample({ backupCommit: head, indexTree: sh(["rev-parse", "HEAD^{tree}"]) }));
        const bytes = readFileSync(path, "utf8");
        const before = stateOf();
        const { stderr, success } = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(success).toBe(true);
        expect(stderr.match(/Cannot recover from the recovery state /g)).toHaveLength(1);
        expect(stderr).not.toContain("did not finish");
        expect(readFileSync(path, "utf8")).toBe(bytes);
        expect(backupRefs()).toStrictEqual(["refs/worktree/vis-staged/1-2-abcdef"]);
        expect(stateOf()).toStrictEqual(before);
    });

    it("only reports a leftover of --hide-all, whose changes are in a stash entry, and a backup whose ref is gone", async () => {
        expect.assertions(5);

        dirtyRepository();
        sh(["add", "b.txt"]);

        const dead = await createBackup(root, gitDirectory());
        const hideAll = writeRecoveryState(gitDirectory(), sample({ backupCommit: dead?.sha ?? "", backupRef: dead?.ref ?? "", hiddenPaths: [], hideAll: true, indexTree: dead?.indexTree ?? "" }));
        const gone = writeRecoveryState(gitDirectory(), sample({ backupCommit: "c".repeat(40), backupRef: "refs/worktree/vis-staged/9-9-999999", indexTree: "d".repeat(40) }));
        const bytes = [readFileSync(hideAll, "utf8"), readFileSync(gone, "utf8")];
        const { stderr } = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(stderr).toContain("Nothing was restored automatically.");
        expect(stderr).toContain("is gone or names another commit, so nothing was restored.");
        expect([readFileSync(hideAll, "utf8"), readFileSync(gone, "utf8")]).toStrictEqual(bytes);
        expect(backupRefs()).toStrictEqual([dead?.ref]);
        expect(stateFiles()).toHaveLength(2);
    });

    /** A backup of what the repository holds now and its record, as a run that hid `a.txt` and died leaves them, with the hide done. */
    const hidden = async (overrides: Partial<RecoveryState> = {}): Promise<{ path: string; ref: string }> => {
        const backup = await createBackup(root, gitDirectory());
        const path = writeRecoveryState(gitDirectory(), sample({ backupCommit: backup?.sha ?? "", backupRef: backup?.ref ?? "", indexTree: backup?.indexTree ?? "", pid: 999_999, unstagedPaths: [], ...overrides }));

        sh(["checkout", "--force", "--", "a.txt"]);

        return { path, ref: backup?.ref ?? "" };
    };

    it("waits while a task process group of the dead run exists: nothing is put back or deleted, and the next run does it", async () => {
        expect.assertions(10);

        dirtyRepository();
        sh(["add", "b.txt"]);

        // A task of the dead run that outlived it, in a process group of its own.
        const orphan = spawn("sleep", ["60"], { detached: true, stdio: "ignore" });

        orphan.unref();

        const group = orphan.pid as number;

        expect(group).toBeGreaterThan(1);

        const { path } = await hidden({ taskGroups: [group] });
        const bytes = readFileSync(path, "utf8");
        const before = stateOf();
        const first = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(first.success).toBe(true);
        expect(first.stderr).toContain(`Task processes of a run that did not finish may still be writing (process group ${group}), so nothing was put back and nothing was deleted.`);
        expect(first.stderr).not.toContain("Put back");
        expect(readFileSync(path, "utf8")).toBe(bytes);
        expect(stateOf()).toStrictEqual(before);

        // The group ends; a run only waits for processes that exist.
        process.kill(-group, "SIGKILL");

        for (let waited = 0; waited < 5000; waited += 25) {
            try {
                process.kill(-group, 0);
            } catch (error) {
                // A zombie that nobody reaped yet answers EPERM: still a member.
                if ((error as NodeJS.ErrnoException).code === "ESRCH") {
                    break;
                }
            }

            await new Promise((resolve) => {
                setTimeout(resolve, 25);
            });
        }

        const second = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(second.stderr).toContain("Put back the unstaged changes of: a.txt.");
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\nunstaged\n");
        expect(parseRecoveryState(readFileSync(path, "utf8"))).toStrictEqual({ state: expect.objectContaining({ cleanLooks: 1, restoredPaths: ["a.txt"] }) });
        expect(stateFiles()).toHaveLength(1);
    });

    it("recovers the newest leftover first, so an older one never puts a stale edit over a newer one", async () => {
        expect.assertions(6);

        write("a.txt", "base\n");
        sh(["add", "-A"]);
        sh(["commit", "-q", "-m", "init"]);
        write("a.txt", "staged\n");
        sh(["add", "a.txt"]);
        write("a.txt", "staged\nolder edit\n");

        // The older run hid its edit and died; the user then typed a newer one, and a second run hid that and died.
        const older = await hidden({ startedAt: 1_000_000, unstagedPaths: [] });

        write("a.txt", "staged\nnewer edit\n");

        const newer = await hidden({ startedAt: 2_000_000, unstagedPaths: [] });
        const { stderr, success } = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(success).toBe(true);
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\nnewer edit\n");
        // The report of the newer leftover comes first.
        expect(stderr.indexOf(newer.ref.split("/").pop() ?? "")).toBeLessThan(stderr.indexOf(older.ref.split("/").pop() ?? ""));
        expect(stderr).toContain("Put back the unstaged changes of: a.txt.");
        expect(stderr).toContain("Not put back: the file is not what the run left behind");
        expect(backupRefs().toSorted()).toStrictEqual([newer.ref, older.ref].toSorted());
    });

    it("puts a path back once: a hunk the user removed again is not put back at the next run", async () => {
        expect.assertions(6);

        dirtyRepository();
        sh(["add", "b.txt"]);

        const { path } = await hidden();
        const first = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(first.stderr).toContain("Put back the unstaged changes of: a.txt.");
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\nunstaged\n");

        // The user does not want the hunk after all.
        sh(["checkout", "--", "a.txt"]);

        const second = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(second.stderr).not.toContain("Put back");
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\n");
        expect(parseRecoveryState(readFileSync(path, "utf8"))).toStrictEqual({ state: expect.objectContaining({ cleanLooks: 0, restoredPaths: ["a.txt"] }) });
        expect(stateFiles()).toHaveLength(1);
    });

    it("reports what it did when the look fails after the files came back", async () => {
        expect.assertions(6);

        dirtyRepository();
        sh(["add", "b.txt"]);

        const { path } = await hidden();
        const state = parseRecoveryState(readFileSync(path, "utf8"));
        // The git directory the look builds its private index in does not exist, so the look fails once the file is back.
        const recovery = await recoverLeftover(root, join(scratch, "missing"), { path, state: "state" in state ? state.state : sample() }, { blockAll: false, blockedBy: [], blockedRecords: [], claimed: new Set() });

        expect(recovery.restored).toStrictEqual(["a.txt"]);
        expect(recovery.look.kind).toBe("failed");
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\nunstaged\n");
        // The hunk is on record as dealt with before the look: a look that fails does not let it come back later.
        expect(parseRecoveryState(readFileSync(path, "utf8"))).toStrictEqual({ state: expect.objectContaining({ restoredPaths: ["a.txt"] }) });

        const text = describeLeftover({ path, state: "state" in state ? state.state : undefined }, recovery);

        expect(text).toContain("Put back the unstaged changes of: a.txt.");
        expect(text).toContain("Could not look at the working tree and the index (");
    });

    it("puts nothing back once a clean look is on record: a file that holds the staged content again was changed back on purpose", async () => {
        expect.assertions(3);

        dirtyRepository();
        sh(["add", "b.txt"]);
        await hidden({ cleanLooks: 1 });

        const { stderr } = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(stderr).not.toContain("Put back");
        expect(stderr).toContain("Not put back: the file is not what the run left behind");
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\n");
    });

    it("leaves a truthful record when a run fails and keeps its backup: its hunks are back, so no later run puts them back over a change of the user's", async () => {
        expect.assertions(5);

        dirtyRepository();
        sh(["add", "b.txt"]);

        // A task that changes a file and fails: the backup stays, and the hidden hunk of a.txt is back by the time the run ends.
        const failed = await output({
            config: {
                "*.txt": {
                    task: () => {
                        write("b.txt", "changed by the task\n");

                        throw new Error("task failed");
                    },
                    title: "task",
                },
            },
        });
        const [name] = stateFiles();
        const record = parseRecoveryState(readFileSync(join(gitDirectory(), name ?? ""), "utf8"));

        expect(failed.success).toBe(false);
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\nunstaged\n");
        expect(record).toStrictEqual({ state: expect.objectContaining({ restoredPaths: ["a.txt"], taskGroups: [] }) });

        // The user does not want the hunk after all; a later run does not bring it back.
        sh(["checkout", "--", "a.txt"]);

        const later = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(later.stderr).not.toContain("Put back");
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\n");
    });

    it("touches no leftover while a task process of any of them is still writing, the older ones included", async () => {
        expect.assertions(4);

        write("a.txt", "base\n");
        sh(["add", "-A"]);
        sh(["commit", "-q", "-m", "init"]);
        write("a.txt", "staged\n");
        sh(["add", "a.txt"]);
        write("a.txt", "staged\nolder edit\n");

        const older = await hidden({ startedAt: 1_000_000, unstagedPaths: [] });

        write("a.txt", "staged\nnewer edit\n");

        const orphan = spawn("sleep", ["60"], { detached: true, stdio: "ignore" });

        orphan.unref();

        const group = orphan.pid as number;

        try {
            await hidden({ startedAt: 2_000_000, taskGroups: [group], unstagedPaths: [] });

            const bytes = readFileSync(older.path, "utf8");
            const { stderr } = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

            expect(stderr.match(/may still be writing/g)).toHaveLength(2);
            expect(stderr).not.toContain("Put back");
            expect(readFileSync(older.path, "utf8")).toBe(bytes);
            expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\n");
        } finally {
            process.kill(-group, "SIGKILL");
        }
    });

    it("never puts a path back from an older leftover when a newer one hid it, not even after the newer record is gone", async () => {
        expect.assertions(4);

        write("a.txt", "base\n");
        sh(["add", "-A"]);
        sh(["commit", "-q", "-m", "init"]);
        write("a.txt", "staged\n");
        sh(["add", "a.txt"]);
        write("a.txt", "staged\nolder edit\n");
        await hidden({ startedAt: 1_000_000, unstagedPaths: [] });
        write("a.txt", "staged\nnewer edit\n");
        await hidden({ startedAt: 2_000_000, unstagedPaths: [] });

        const run = async (): Promise<string> => {
            const { stderr } = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

            return stderr;
        };
        const first = await run();

        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\nnewer edit\n");

        // The newer record has had its two looks and is gone; the user does not want the newer edit after all.
        const second = await run();

        expect(second).toContain("Clean look 2 of 2");

        sh(["checkout", "--", "a.txt"]);

        const third = await run();

        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\n");
        expect(`${first}${second}${third}`.match(/Put back the unstaged changes of: a\.txt\./g)).toHaveLength(1);
    });

    it("settles a path it reported as not put back: the file holding the staged content later is not given an old hunk", async () => {
        expect.assertions(3);

        dirtyRepository();
        sh(["add", "b.txt"]);
        await hidden();
        // The user rewrote the file after the kill.
        write("a.txt", "staged\nsomething else\n");

        const first = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(first.stderr).toContain("Not put back");

        // Later the file holds the staged content again (the rewrite was committed elsewhere, say).
        sh(["checkout", "--", "a.txt"]);

        const second = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(second.stderr).not.toContain("Put back");
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\n");
    });

    it("writes the new file next to the target under a name of its own and leaves nothing behind", async () => {
        expect.assertions(4);

        dirtyRepository();
        sh(["add", "b.txt"]);
        await hidden();
        write("a.txt.vis-staged-restore", "the user's own file\n");

        const { stderr } = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(stderr).toContain("Put back the unstaged changes of: a.txt.");
        expect(readFileSync(join(root, "a.txt.vis-staged-restore"), "utf8")).toBe("the user's own file\n");
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\nunstaged\n");
        expect(readdirSync(root).filter((name) => name.startsWith("a.txt.vis-staged-restore-"))).toStrictEqual([]);
    });

    it("reports a corrupt state and one of an unknown version as such, and deletes neither", async () => {
        expect.assertions(6);

        dirtyRepository();
        sh(["add", "b.txt"]);

        const corrupt = join(gitDirectory(), "vis-staged.state-1-1-aaaaaa.json");
        const future = join(gitDirectory(), "vis-staged.state-1-1-bbbbbb.json");

        writeFileSync(corrupt, "{ not json");
        writeFileSync(future, JSON.stringify({ version: 9 }));

        const { stderr, success } = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(success).toBe(true);
        expect(stderr).toContain(`recovery state ${corrupt} is corrupt, so it was left in place`);
        expect(stderr).toContain(`recovery state ${future} has format version 9, which this vis does not know`);
        expect(readFileSync(corrupt, "utf8")).toBe("{ not json");
        expect(readFileSync(future, "utf8")).toBe(JSON.stringify({ version: 9 }));
        expect(stateFiles()).toHaveLength(2);
    });

    it("that does not get the lock neither reports nor touches a state file", async () => {
        expect.assertions(5);

        dirtyRepository();
        sh(["add", "b.txt"]);

        const dead = await createBackup(root, gitDirectory());
        const path = writeRecoveryState(gitDirectory(), sample({ backupCommit: dead?.sha ?? "", backupRef: dead?.ref ?? "", indexTree: dead?.indexTree ?? "" }));
        const bytes = readFileSync(path, "utf8");
        const holder = await acquireRunLock(gitDirectory());

        try {
            const { stderr, success } = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

            expect(success).toBe(false);
            expect(stderr).toContain("Another `vis staged` is running in this worktree");
            expect(stderr).not.toContain("did not finish");
        } finally {
            holder.release();
        }

        expect(readFileSync(path, "utf8")).toBe(bytes);
        expect(stateFiles()).toStrictEqual([`vis-staged.state-${dead?.ref.split("/").pop()}.json`]);
    });
});

/**
 * The run killed with SIGKILL, which runs no cleanup at all, at several points; then the next run. A shim in front of
 * `git` kills the run at a chosen git command, so the point is exact: after the state is written, after the hidden
 * hunks left the file, and after the rollback restored the files and before it fixed the index.
 */
describe.skipIf(!lockAvailable || process.platform === "win32")("a run that is killed", () => {
    interface KillPoint {
        /** Where the shim kills: before or after the git command ran. */
        readonly kill?: { readonly after: boolean; readonly needsState?: boolean; readonly subcommand: string };
        /** What the run is given. */
        readonly options: Record<string, unknown>;
        /** What the rerun puts back: the hunk of `a.txt` is only out of the file when the kill came after the hide. */
        readonly restores: boolean;
        /** The task process groups the killed run had recorded: none, or the one of the task it was running. */
        readonly taskGroups: unknown[];
        readonly title: string;
    }

    const killPoints: KillPoint[] = [
        { kill: { after: false, needsState: true, subcommand: "diff" }, options: { config: { "*.txt": "true" } }, restores: false, taskGroups: [], title: "right after the state write" },
        { kill: { after: true, subcommand: "checkout" }, options: { config: { "*.txt": "true" } }, restores: true, taskGroups: [], title: "in the hide, after the hunks left the file" },
        { options: { config: { "*.txt": "SLEEPER" } }, restores: true, taskGroups: [expect.any(Number)], title: "in a task" },
    ];

    let directory: string;
    let environment: Record<string, string>;

    const bundle = (): void => {
        // Not below node_modules: Node finds the `#native` import of the package.json that owns the file, and stops looking at a node_modules directory.
        directory = join(packageRoot, `.tmp-vis-staged-recovery-${process.pid}`);
        mkdirSync(directory, { recursive: true });
        execFileSync(join(packageRoot, "node_modules", ".bin", "esbuild"), [join(packageRoot, "src", "staged", "index.ts"), "--bundle", "--platform=node", "--format=esm", "--packages=external", "--external:#native", "--jsx=automatic", `--outfile=${join(directory, "staged.mjs")}`, "--log-level=error"]);
        writeFileSync(
            join(directory, "run.mjs"),
            "import { runStaged } from \"./staged.mjs\";\nconst [cwd, marker, json] = process.argv.slice(2);\nconst options = JSON.parse(json);\nfor (const [pattern, task] of Object.entries(options.config ?? {})) if (task === \"SLEEPER\") options.config[pattern] = `sh -c 'echo $$ > \"$1\"; sleep 60' sh ${marker}`;\nconst result = await runStaged({ ...options, cwd, stash: true });\nprocess.exit(result.success ? 0 : 1);\n",
        );
    };

    const shim = (point: KillPoint["kill"]): Record<string, string> => {
        if (point === undefined) {
            return {};
        }

        const bin = join(scratch, "bin");

        mkdirSync(bin, { recursive: true });
        writeFileSync(
            join(bin, "git"),
            [
                "#!/bin/sh",
                "sub=\"\"; skip=0",
                "for a in \"$@\"; do if [ $skip = 1 ]; then skip=0; continue; fi; case \"$a\" in -c) skip=1;; -*) ;; *) sub=\"$a\"; break;; esac; done",
                "if [ \"$sub\" = \"$VIS_KILL_SUB\" ]; then",
                "  if [ -z \"$VIS_KILL_NEEDS_STATE\" ] || ls \"$VIS_GIT_DIR\"/vis-staged.state-*.json >/dev/null 2>&1; then",
                "    if [ \"$VIS_KILL_AFTER\" != 1 ]; then kill -9 $PPID; exit 1; fi",
                "    \"$VIS_REAL_GIT\" \"$@\"; code=$?; kill -9 $PPID; exit $code",
                "  fi",
                "fi",
                "exec \"$VIS_REAL_GIT\" \"$@\"",
                "",
            ].join("\n"),
        );
        chmodSync(join(bin, "git"), 0o755);

        return {
            PATH: `${bin}:${process.env.PATH}`,
            VIS_GIT_DIR: gitDirectory(),
            VIS_KILL_AFTER: point.after ? "1" : "0",
            VIS_KILL_NEEDS_STATE: point.needsState === true ? "1" : "",
            VIS_KILL_SUB: point.subcommand,
            VIS_REAL_GIT: execFileSync("sh", ["-c", "command -v git"], { encoding: "utf8" }).trim(),
        };
    };

    beforeEach(() => {
        bundle();
        environment = { ...process.env, CI: "1" };
    });

    afterEach(() => {
        rmSync(directory, { force: true, recursive: true });
    });

    const rerunOnce = (marker: string): SpawnSyncReturns<string> =>
        spawnSync(process.execPath, [join(directory, "run.mjs"), root, marker, JSON.stringify({ config: { "*.txt": "true" } })], { encoding: "utf8", env: environment });

    /** Runs the first process until it is killed at `kill`, or until its task runs and is killed from outside. */
    const killedRun = async ({ kill, options }: Pick<KillPoint, "kill" | "options">, marker: string): Promise<void> => {
        const child = spawn(process.execPath, [join(directory, "run.mjs"), root, marker, JSON.stringify(options)], { env: { ...environment, ...shim(kill) }, stdio: "ignore" });
        const ended = new Promise<number | null>((resolve) => {
            child.on("close", (code, signal) => {
                resolve(signal === "SIGKILL" ? -9 : code);
            });
        });

        if (kill === undefined) {
            for (let waited = 0; !existsSync(marker) && waited < 20_000; waited += 50) {
                await new Promise((resolve) => {
                    setTimeout(resolve, 50);
                });
            }

            // The run writes the group of the task into its record (a temporary file, then a rename) right after it started the
            // task: a kill that lands in the middle of that write leaves the temporary file behind, which is a different case
            // from the one this test is about, so the kill waits until the record names the group.
            for (let waited = 0; waited < 10_000 && !stateFiles().some((name) => name.endsWith(".json") && /"taskGroups":\s*\[\s*\d/u.test(readFileSync(join(gitDirectory(), name), "utf8"))); waited += 25) {
                await new Promise((resolve) => {
                    setTimeout(resolve, 25);
                });
            }

            // The task is running: kill the run, and the process group of the task it started, which SIGKILL leaves behind.
            child.kill("SIGKILL");
            const group = await groupOf(marker);

            process.kill(-group, "SIGKILL");

            // A killed process counts as a member of its group until it is reaped.
            for (let waited = 0; waited < 5000; waited += 25) {
                try {
                    process.kill(-group, 0);
                } catch (error) {
                    // A zombie that nobody reaped yet answers EPERM: still a member.
                    if ((error as NodeJS.ErrnoException).code === "ESRCH") {
                        break;
                    }
                }

                await new Promise((resolve) => {
                    setTimeout(resolve, 25);
                });
            }
        }

        await expect(ended).resolves.toBe(-9);
    };

    it.each(killPoints)("$title: the next run puts back only what still holds the staged content, and the backup goes after two clean looks", { timeout: 60_000 }, async ({ kill, options, restores, taskGroups }) => {
        expect.assertions(21);

        dirtyRepository();

        const marker = join(scratch, "task-pid");
        const original = stateOf();

        await killedRun({ kill, options }, marker);

        const [name, ...others] = stateFiles();
        const dead = join(gitDirectory(), name ?? "");
        const [ref] = backupRefs();

        // The run died with its state on disk, and a backup that holds everything.
        expect(others).toStrictEqual([]);
        expect(parseRecoveryState(readFileSync(dead, "utf8"))).toStrictEqual({ state: expect.objectContaining({ backupCommit: sh(["rev-parse", ref ?? ""]), backupRef: ref, cleanLooks: 0, version: 1 }) });
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe(restores ? "staged\n" : "staged\nunstaged\n");

        // A task that was running is on record by its process group, from the moment it was spawned.
        expect(parseRecoveryState(readFileSync(dead, "utf8"))).toStrictEqual({ state: expect.objectContaining({ taskGroups }) });

        // The next run takes the lock the kernel released, recovers, and goes on.
        const first = rerunOnce(marker);

        expect(first.status).toBe(0);
        expect(first.stderr.match(/did not finish/g)).toHaveLength(1);
        expect(first.stderr).toContain("out of the working tree: a.txt");
        expect(first.stderr.includes("Put back the unstaged changes of: a.txt.")).toBe(restores);
        expect(stateFiles()).toStrictEqual([name]);
        expect(backupRefs()).toStrictEqual([ref]);

        // Every file and the index are the user's again, and the first look is on record.
        expect(first.stderr).toContain("Clean look 1 of 2: the working tree and the index match the backup.");
        expect(parseRecoveryState(readFileSync(dead, "utf8"))).toStrictEqual({ state: expect.objectContaining({ cleanLooks: 1 }) });
        expect(stateOf()).toStrictEqual(original);

        // The second run is the second look, and the last: the backup and the record go, and no file changes.
        const second = rerunOnce(marker);

        expect(second.status).toBe(0);
        expect(second.stderr).toContain(`Clean look 2 of 2: the working tree and the index match the backup. Deleted the backup ref ${ref} and this record.`);
        expect(second.stderr).not.toContain("Backup is preserved");
        expect(stateFiles()).toStrictEqual([]);
        expect(backupRefs()).toStrictEqual([]);
        expect(stateOf()).toStrictEqual(original);

        // Nothing is left to report.
        expect(rerunOnce(marker).stderr).not.toContain("did not finish");
    });

    it("in the rollback, after the files came back and before the index did, is reported as it is: the look is not clean, nothing is deleted, and the printed command brings everything back", { timeout: 60_000 }, async () => {
        expect.assertions(14);

        dirtyRepository();

        const marker = join(scratch, "task-pid");
        const original = stateOf();

        await killedRun({ kill: { after: true, subcommand: "read-tree" }, options: { config: { "*.txt": "false" }, revert: true } }, marker);

        const [name, ...others] = stateFiles();
        const dead = join(gitDirectory(), name ?? "");
        const [ref] = backupRefs();

        expect(others).toStrictEqual([]);
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\nunstaged\n");

        const first = rerunOnce(marker);

        expect(first.status).toBe(0);
        expect(first.stderr.match(/did not finish/g)).toHaveLength(1);
        expect(first.stderr).not.toContain("Put back");
        // The files are the user's, the index is not: the look is not clean and nothing is deleted.
        expect(first.stderr).toMatch(/The working tree or the index differs from the backup in: a\.txt, b\.txt\. The backup and this record were kept\./);
        expect(stateFiles()).toStrictEqual([name]);
        expect(backupRefs()).toStrictEqual([ref]);
        expect(parseRecoveryState(readFileSync(dead, "utf8"))).toStrictEqual({ state: expect.objectContaining({ cleanLooks: 0 }) });

        // Run after run, the same: only a clean look counts.
        expect(rerunOnce(marker).stderr).toContain("The backup and this record were kept.");
        expect(backupRefs()).toStrictEqual([ref]);

        const restore = /Restore with: (git reset --hard && git stash apply --index \S+)/.exec(first.stderr)?.[1] ?? "";

        execFileSync("sh", ["-c", restore], { cwd: root });

        expect(stateOf()).toStrictEqual(original);
        expect(sh(["show", `${ref}:a.txt`])).toBe("staged\nunstaged");
    });

    it("never overwrites a file that is not what the run left: it is reported, and the backup is kept through every run", { timeout: 60_000 }, async () => {
        expect.assertions(12);

        dirtyRepository();

        const marker = join(scratch, "task-pid");

        await killedRun({ kill: { after: true, subcommand: "checkout" }, options: { config: { "*.txt": "true" } } }, marker);

        const [name] = stateFiles();
        const dead = join(gitDirectory(), name ?? "");
        const [ref] = backupRefs();

        // The user (or a task that outlived the run) wrote the file after the hide.
        write("a.txt", "staged\nthe user's own edit\n");

        const first = rerunOnce(marker);

        expect(first.status).toBe(0);
        expect(first.stderr).toContain("Not put back: the file is not what the run left behind");
        expect(first.stderr).not.toContain("Put back");
        expect(first.stderr).toContain("The working tree or the index differs from the backup in: a.txt.");
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\nthe user's own edit\n");

        // Run after run, the record and the backup stay, and the count never starts.
        const second = rerunOnce(marker);

        expect(second.stderr).toContain("The backup and this record were kept.");
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("staged\nthe user's own edit\n");
        expect(stateFiles()).toStrictEqual([name]);
        expect(backupRefs()).toStrictEqual([ref]);
        expect(parseRecoveryState(readFileSync(dead, "utf8"))).toStrictEqual({ state: expect.objectContaining({ cleanLooks: 0 }) });

        // The backup still holds the file as it was before the run.
        expect(sh(["show", `${ref}:a.txt`])).toBe("staged\nunstaged");
    });

    it("leaves no state file after a clean run, and the run that follows reports nothing", { timeout: 60_000 }, () => {
        expect.assertions(4);

        dirtyRepository();

        const marker = join(scratch, "unused");
        const first = spawnSync(process.execPath, [join(directory, "run.mjs"), root, marker, JSON.stringify({ config: { "*.txt": "true" } })], { encoding: "utf8", env: environment });

        expect(first.status).toBe(0);
        expect(stateFiles()).toStrictEqual([]);

        const second = spawnSync(process.execPath, [join(directory, "run.mjs"), root, marker, JSON.stringify({ config: { "*.txt": "true" } })], { encoding: "utf8", env: environment });

        expect(second.stderr).not.toContain("did not finish");
        expect(backupRefs()).toStrictEqual([]);
    });
});
