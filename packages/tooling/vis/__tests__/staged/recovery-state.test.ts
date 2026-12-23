import { execFileSync, spawn, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";

import { join } from "@visulima/path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { runStaged } from "../../src/staged";
import { GitWorkflow } from "../../src/staged/git";
import { createBackup } from "../../src/staged/git/stash";
import type { RecoveryState } from "../../src/staged/recovery-state";
import { describeLeftover, findLeftovers, parseRecoveryState, recoveryStatePath, removeRecoveryState, writeRecoveryState } from "../../src/staged/recovery-state";
import { acquireRunLock } from "../../src/staged/run-lock";

/**
 * A `vis staged` run with a backup writes a record of itself before it touches a file and removes it with the backup.
 * A run that is killed leaves it behind, and the next run that holds the lock reports it. Nothing is restored for the
 * user: these tests also pin that.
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
        foreignIndex: false,
        hiddenPaths: ["a.txt"],
        hideAll: false,
        indexTree: "b".repeat(40),
        pid: 4242,
        startedAt: 1_766_487_600_123,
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
        expect.assertions(7);

        expect(parseRecoveryState("not json")).toStrictEqual({ problem: "corrupt" });
        expect(parseRecoveryState("[]")).toStrictEqual({ problem: "corrupt" });
        expect(parseRecoveryState("{}")).toStrictEqual({ problem: "corrupt" });
        expect(parseRecoveryState(JSON.stringify({ ...sample(), version: "1" }))).toStrictEqual({ problem: "corrupt" });
        expect(parseRecoveryState(JSON.stringify({ ...sample(), hiddenPaths: [1] }))).toStrictEqual({ problem: "corrupt" });
        expect(parseRecoveryState(JSON.stringify({ ...sample(), startedAt: -1 }))).toStrictEqual({ problem: "corrupt" });
        expect(parseRecoveryState(JSON.stringify({ anything: true, version: 2 }))).toStrictEqual({ problem: "version", version: 2 });
    });

    it("is found by name under the lock, never deleted when it is bad, and the half-written files of dead runs are swept", () => {
        expect.assertions(5);

        writeFileSync(join(scratch, "vis-staged.state-1-1-aaaaaa.json"), "garbage");
        writeFileSync(join(scratch, "vis-staged.state-1-1-aaaaaa.json.tmp"), "{");
        writeFileSync(join(scratch, "vis-staged.lock"), "");
        writeRecoveryState(scratch, sample());

        const found = findLeftovers(scratch);

        expect(found.map((leftover) => leftover.problem)).toStrictEqual(["corrupt", undefined]);
        expect(found[1]?.state).toStrictEqual(sample());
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
        expect.assertions(8);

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
        expect(seen[0]?.index).not.toBe("");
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

    it("reports a leftover of a dead run once, keeps it, and changes no file of the user's", async () => {
        expect.assertions(8);

        dirtyRepository();
        sh(["add", "b.txt"]);

        const dead = await createBackup(root, gitDirectory());
        const path = writeRecoveryState(gitDirectory(), sample({ backupCommit: dead?.sha ?? "", backupRef: dead?.ref ?? "", indexTree: dead?.indexTree ?? "", pid: 999_999 }));
        const bytes = readFileSync(path, "utf8");
        const before = stateOf();
        const { stderr, success } = await output({ config: { "*.txt": { task: () => {}, title: "task" } } });

        expect(success).toBe(true);
        expect(stderr.match(/did not finish/g)).toHaveLength(1);
        expect(stderr).toContain(`Backup is preserved under ${dead?.ref}`);
        expect(stderr).toContain(`git stash apply --index ${dead?.sha}`);
        expect(stderr).toContain(`rm ${path}`);
        expect(readFileSync(path, "utf8")).toBe(bytes);
        expect(backupRefs()).toStrictEqual([dead?.ref]);
        expect(stateOf()).toStrictEqual(before);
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
        readonly title: string;
    }

    const killPoints: KillPoint[] = [
        { kill: { after: false, needsState: true, subcommand: "diff" }, options: { config: { "*.txt": "true" } }, title: "right after the state write" },
        { kill: { after: true, subcommand: "checkout" }, options: { config: { "*.txt": "true" } }, title: "in the hide, after the hunks left the file" },
        { options: { config: { "*.txt": "SLEEPER" } }, title: "in a task" },
        { kill: { after: true, subcommand: "read-tree" }, options: { config: { "*.txt": "false" }, revert: true }, title: "in the rollback, after the files came back and before the index did" },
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

    it.each(killPoints)("$title: the next run reports the leftover, alters no file, and the printed command brings everything back", { timeout: 60_000 }, async ({ kill, options }) => {
        expect.assertions(11);

        dirtyRepository();

        const marker = join(scratch, "task-pid");
        const original = stateOf();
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

            // The task is running: kill the run, and the task it started, which SIGKILL leaves behind.
            child.kill("SIGKILL");
            process.kill(Number(readFileSync(marker, "utf8").trim()), "SIGKILL");
        }

        await expect(ended).resolves.toBe(-9);

        const [name, ...others] = stateFiles();
        const dead = join(gitDirectory(), name ?? "");
        const bytes = readFileSync(dead, "utf8");
        const [ref] = backupRefs();

        // The run died with its state on disk, and a backup that holds everything.
        expect(others).toStrictEqual([]);
        expect(parseRecoveryState(bytes)).toStrictEqual({ state: expect.objectContaining({ backupCommit: sh(["rev-parse", ref ?? ""]), backupRef: ref, version: 1 }) });

        // The next run takes the lock the kernel released, reports, and goes on; its task changes nothing, so a clean run leaves the repository as the killed one did.
        const rerun = spawnSync(process.execPath, [join(directory, "run.mjs"), root, marker, JSON.stringify({ config: { "*.txt": "true" } })], { encoding: "utf8", env: environment });

        expect(rerun.status).toBe(0);
        expect(rerun.stderr.match(/did not finish/g)).toHaveLength(1);
        expect(rerun.stderr).toContain(`rm ${dead}`);
        expect(rerun.stderr).toContain("out of the working tree: a.txt");

        // The report changed no file; the dead run's record and backup are still there, byte for byte, and the rerun's own are gone.
        expect(readFileSync(dead, "utf8")).toBe(bytes);
        expect(stateFiles()).toStrictEqual([name]);
        expect(backupRefs()).toStrictEqual([ref]);

        // Nothing was restored for the user, and the printed command does it.
        const restore = /Restore with: (git reset --hard && git stash apply --index \S+)/.exec(rerun.stderr)?.[1] ?? "";

        execFileSync("sh", ["-c", restore], { cwd: root });

        expect(stateOf()).toStrictEqual(original);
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
