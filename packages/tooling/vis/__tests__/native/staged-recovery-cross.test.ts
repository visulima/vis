import { execFileSync, spawn } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { GitWorkflow } from "../../src/staged/git";
import { parseRecoveryState } from "../../src/staged/recovery-state";
import { ISOLATED_GIT } from "./hook-git-harness";
import type { Result } from "./workspace-parity-harness";
import { binary, Harness, nodeEntry, workspaceFiles } from "./workspace-parity-harness";

/**
 * A run of `vis staged` that was killed leaves a recovery state, and the next run that holds the lock recovers it: it puts
 * back a hidden edit only into a file that still holds exactly the staged content, never overwrites any other file, and
 * deletes the backup after two clean looks in two runs. The state is one format for the Node command and the native
 * binary, and so are the rules and the words of the report: a run killed under one is recovered by the other.
 *
 * Each case leaves one leftover, copies the repository, and lets Node recover one copy and the binary the other, run
 * after run, on the same command line. Everything a user can see must match: the report, the status, the files, the index,
 * `git status`, the state file and the backup refs.
 */

const harness = new Harness(["staged"]);

const PINNED = {
    ...ISOLATED_GIT,
    GIT_AUTHOR_DATE: "2020-01-01T00:00:00Z",
    GIT_AUTHOR_EMAIL: "t@example.com",
    GIT_AUTHOR_NAME: "t",
    GIT_COMMITTER_DATE: "2020-01-01T00:00:00Z",
    GIT_COMMITTER_EMAIL: "t@example.com",
    GIT_COMMITTER_NAME: "t",
    VIS_NODE: process.execPath,
};

const git = (cwd: string, ...args: string[]): string => execFileSync("git", args, { cwd, encoding: "utf8", env: { ...Harness.environment(), ...PINNED }, stdio: ["ignore", "pipe", "pipe"] }).trim();

const stateNames = (root: string): string[] => readdirSync(join(root, ".git")).filter((name) => name.startsWith("vis-staged.state-")).toSorted();

const write = (root: string, name: string, content: string): void => {
    writeFileSync(join(root, name), content);
};

/** A task that hangs when `HANG` is set, and is a no-op otherwise, so the same committed config serves the killed run and the reruns. */
const hanging = (marker: string): string => `sh -c 'if [ -n "$HANG" ]; then echo $$ > "$1"; sleep 60; fi' sh ${marker}`;

/**
 * A repository with `a.txt` staged and, when asked, edited again after that: a partially staged file. `unstaged` adds
 * `b.txt`, a tracked file with an edit that is not staged and that no run touches.
 */
const repository = (partial: boolean, task = "true", unstaged = false): string => {
    const root = harness.materialize(
        "native",
        workspaceFiles({ ".gitignore": "node_modules\n", "a.txt": "a\n", "b.txt": "b\n", "vis.config.ts": `export default {\n    staged: { "*.txt": ${JSON.stringify(task)} },\n};\n` }),
    );

    git(root, "init", "-q", "-b", "main");
    git(root, "add", "-A");
    git(root, "-c", "commit.gpgsign=false", "commit", "-q", "-m", "init");
    write(root, "a.txt", "a\nb\n");
    git(root, "add", "a.txt");

    if (partial) {
        write(root, "a.txt", "a\nb\nc\n");
    }

    if (unstaged) {
        write(root, "b.txt", "b\nunstaged\n");
    }

    return root;
};

/** The same repository in a directory of its own. */
const copyOf = (root: string): string => {
    const copy = join(harness.materialize("node", { keep: "" }), "repository");

    cpSync(root, copy, { recursive: true, verbatimSymlinks: true });

    return copy;
};

/** Everything a user can see of a run and of the repository it ran in, with the root and the clock masked. */
const view = (root: string, result: Result) => {
    return {
        files: Harness.snapshot(root, true),
        index: git(root, "ls-files", "-s", "-t"),
        refs: git(root, "for-each-ref", "--format=%(refname) %(objectname)", "refs/worktree/vis-staged/"),
        states: Object.fromEntries(stateNames(root).map((name) => [name, Harness.normalize(readFileSync(join(root, ".git", name), "utf8"), root)])),
        status: result.status,
        stderr: Harness.normalize(result.stderr, root).replaceAll(/\(\d+ms\)/g, "(Nms)"),
        tree: git(root, "status", "--porcelain=v1", "-uall"),
    };
};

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

/** Ends a process group and waits until it is gone: a killed process counts as a member until it is reaped. */
const endGroup = async (group: number): Promise<void> => {
    try {
        process.kill(-group, "SIGKILL");
    } catch {
        return;
    }

    for (let waited = 0; waited < 15_000; waited += 25) {
        try {
            process.kill(-group, 0);
        } catch (error) {
            // A zombie that nobody reaped yet answers EPERM: still a member.
            if ((error as NodeJS.ErrnoException).code === "ESRCH") {
                return;
            }
        }

        await new Promise((resolve) => {
            setTimeout(resolve, 25);
        });
    }
};

const ARGS = ["--diff", "HEAD"];

type Side = "native" | "node";

/** Runs the same command on both copies, once each, and expects the same everything; the binary must have answered. */
const both = (nodeRoot: string, nativeRoot: string, args: string[]) => {
    const node = harness.runNode(args, nodeRoot, PINNED);
    const native = harness.runNative(args, nativeRoot, PINNED);

    expect(native.status, `native stderr: ${native.stderr}`).not.toBe(70);
    expect(view(nativeRoot, native)).toStrictEqual(view(nodeRoot, node));

    return view(nodeRoot, node);
};

const cleanLooks = (root: string): number | undefined => {
    const [name] = stateNames(root);
    const parsed = parseRecoveryState(name === undefined ? "" : readFileSync(join(root, ".git", name), "utf8"));

    return "state" in parsed ? parsed.state.cleanLooks : undefined;
};

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("the recovery of a killed run, Node and native on the same leftover", () => {
    beforeAll(() => {
        harness.setup("vis-staged-recovery-cross-");
    });

    afterAll(() => {
        harness.teardown();
    });

    it("a run of the binary that is killed in a task is recovered by Node and by the binary alike: one look a run, the backup goes with the second", async () => {
        expect.hasAssertions();

        const marker = join(harness.materialize("node", { keep: "" }), "task-pid");
        const root = repository(false, hanging(marker));
        const child = spawn(binary as string, ["staged", "--quiet"], { cwd: root, env: Harness.environment({ ...PINNED, HANG: "1" }, true), stdio: "ignore" });

        for (let waited = 0; !existsSync(marker) && waited < 20_000; waited += 50) {
            await new Promise((resolve) => {
                setTimeout(resolve, 50);
            });
        }

        expect(existsSync(marker), "the binary answered the run and started the task").toBe(true);

        // SIGKILL runs no cleanup, and leaves the task behind: end its process group too, which is recorded in the state.
        child.kill("SIGKILL");
        await endGroup(await groupOf(marker));

        const [name, ...others] = stateNames(root);

        expect(others).toStrictEqual([]);
        expect(parseRecoveryState(readFileSync(join(root, ".git", name ?? ""), "utf8"))).toStrictEqual({
            state: expect.objectContaining({ backupCommit: git(root, "rev-parse", git(root, "for-each-ref", "--format=%(refname)", "refs/worktree/vis-staged/")), cleanLooks: 0, hiddenPaths: [], pid: child.pid, taskGroups: [expect.any(Number)], version: 1 }),
        });

        const nativeRoot = copyOf(root);
        const first = both(root, nativeRoot, ARGS);

        expect(first.stderr).toContain("Clean look 1 of 2: the working tree and the index match the backup.");
        expect(cleanLooks(root)).toBe(1);
        expect(cleanLooks(nativeRoot)).toBe(1);

        const second = both(root, nativeRoot, ARGS);

        expect(second.stderr).toContain("Clean look 2 of 2: the working tree and the index match the backup. Deleted the backup ref");
        expect(stateNames(root)).toStrictEqual([]);
        expect(stateNames(nativeRoot)).toStrictEqual([]);
        expect(second.refs).toBe("");
        expect(both(root, nativeRoot, ARGS).stderr).not.toContain("did not finish");
    });

    it("a task of the killed run that is still running is waited for by Node and by the binary alike: nothing is touched until its process group is gone", async () => {
        expect.hasAssertions();

        const marker = join(harness.materialize("node", { keep: "" }), "task-pid");
        const root = repository(false, hanging(marker));
        const child = spawn(binary as string, ["staged", "--quiet"], { cwd: root, env: Harness.environment({ ...PINNED, HANG: "1" }, true), stdio: "ignore" });

        for (let waited = 0; !existsSync(marker) && waited < 20_000; waited += 50) {
            await new Promise((resolve) => {
                setTimeout(resolve, 50);
            });
        }

        const group = await groupOf(marker);

        // Only the run dies: its task, and the process group it leads, goes on.
        child.kill("SIGKILL");

        try {
            const nativeRoot = copyOf(root);
            const before = view(root, { status: null, stderr: "", stdout: "" });
            const waiting = both(root, nativeRoot, ARGS);

            expect(waiting.stderr).toContain(`Task processes of a run that did not finish may still be writing (process group ${group}), so nothing was put back and nothing was deleted.`);
            expect({ ...waiting, status: null, stderr: "" }).toStrictEqual(before);
            expect(cleanLooks(nativeRoot)).toBe(0);

            await endGroup(group);

            expect(both(root, nativeRoot, ARGS).stderr).toContain("Clean look 1 of 2");
        } finally {
            try {
                process.kill(-group, "SIGKILL");
            } catch {
                // Already gone.
            }
        }
    });

    /** A run of Node cut off after it hid the unstaged hunk of `a.txt`, and the user committed the staged part without the hook. */
    const killedInTheHide = async (): Promise<string> => {
        const root = repository(true);
        // The workflow of a run that holds the lock, and never reaches its cleanup: the process died.
        const workflow = new GitWorkflow({ cwd: root, hidePartiallyStaged: true, stash: true });

        workflow.recordRecoveryState = true;
        await workflow.prepare();

        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("a\nb\n");
        expect(parseRecoveryState(readFileSync(join(root, ".git", stateNames(root)[0] ?? ""), "utf8"))).toStrictEqual({
            state: expect.objectContaining({ cleanLooks: 0, hiddenPaths: ["a.txt"], hideAll: false, pid: process.pid, version: 1 }),
        });

        return root;
    };

    it("a run of Node killed in the hide, after the user committed the staged part, is recovered by the binary as by Node: the hunk comes back, the backup goes with the second look", async () => {
        expect.hasAssertions();

        const root = await killedInTheHide();

        git(root, "-c", "commit.gpgsign=false", "commit", "-q", "--no-verify", "-m", "staged part");

        const nativeRoot = copyOf(root);

        // A quiet run prints no report, and a run on a range would read the files before it put the hunk back, which the binary leaves to Node.
        const first = both(root, nativeRoot, ["--quiet"]);

        expect(first.stderr).toBe("");
        expect(readFileSync(join(nativeRoot, "a.txt"), "utf8")).toBe("a\nb\nc\n");
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("a\nb\nc\n");
        expect(cleanLooks(nativeRoot)).toBe(1);
        expect(cleanLooks(root)).toBe(1);

        const second = both(root, nativeRoot, ARGS);

        expect(second.stderr).toContain("Clean look 2 of 2: the working tree and the index match the backup. Deleted the backup ref");
        expect(second.refs).toBe("");
        expect(second.states).toStrictEqual({});
        expect(readFileSync(join(nativeRoot, "a.txt"), "utf8")).toBe("a\nb\nc\n");
    });

    it("a file that is not what the run left is reported and never touched, by both, run after run, and the backup stays", async () => {
        expect.hasAssertions();

        const root = await killedInTheHide();

        git(root, "-c", "commit.gpgsign=false", "commit", "-q", "--no-verify", "-m", "staged part");
        // A task that outlived the run, or the user: any difference at all.
        write(root, "a.txt", "a\nb\nsomething else\n");

        const nativeRoot = copyOf(root);
        const first = both(root, nativeRoot, ARGS);

        expect(first.stderr).toContain("Not put back: the file is not what the run left behind");
        expect(first.stderr).toContain("The working tree or the index differs from the backup in: a.txt. The backup and this record were kept.");
        expect(first.stderr).not.toContain("Put back");
        expect(readFileSync(join(nativeRoot, "a.txt"), "utf8")).toBe("a\nb\nsomething else\n");

        const second = both(root, nativeRoot, ARGS);

        expect(second.stderr).toContain("The backup and this record were kept.");
        expect(readFileSync(join(nativeRoot, "a.txt"), "utf8")).toBe("a\nb\nsomething else\n");
        expect(cleanLooks(nativeRoot)).toBe(0);
        expect(second.refs).not.toBe("");
    });

    it.each([
        ["a run on the index, which would see the file partially staged again", ["--quiet"], ""],
        ["a run on a range, which reads the files before the hunks are back", ARGS, "Put back the unstaged changes of: a.txt."],
    ])("a leftover whose hunks would have to be put back goes to Node untouched, and Node puts them back: %s", async (_name, args, report) => {
        expect.hasAssertions();

        const root = await killedInTheHide();
        const before = view(root, { status: null, stderr: "", stdout: "" });

        const declined = harness.runNative(args, root, PINNED);

        expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
        expect(declined.stdout).toBe("");
        expect(view(root, { status: null, stderr: "", stdout: "" }), "the binary declined before it wrote anything").toStrictEqual(before);

        const node = harness.runNode(args, root, PINNED);

        expect(node.status).toBe(0);
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("a\nb\nc\n");

        // A quiet run prints no report at all.
        expect(Harness.normalize(node.stderr, root)).toContain(report);
    });

    it.each([
        ["a run on the index", ["--quiet"]],
        ["a run on a range", ARGS],
    ])("a patch file left by a Node run without a backup goes to Node untouched, and Node reports it and keeps it: %s", async (_name, args) => {
        expect.hasAssertions();

        const root = repository(true);
        // A run without a backup (`--no-stash`) that hid the unstaged hunk and died before it put the hunk back.
        const workflow = new GitWorkflow({ cwd: root, hidePartiallyStaged: true, stash: false });

        await workflow.prepare();

        const [name, ...others] = stateNames(root);
        const patch = join(root, ".git", name ?? "");
        const kept = readFileSync(patch);

        expect(others).toStrictEqual([]);
        expect(name).toMatch(/\.patch$/);
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("a\nb\n");

        const before = view(root, { status: null, stderr: "", stdout: "" });
        const declined = harness.runNative(args, root, PINNED);

        expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
        expect(view(root, { status: null, stderr: "", stdout: "" }), "the binary declined before it wrote anything").toStrictEqual(before);

        const node = harness.runNode(args, root, PINNED);

        expect(node.status).toBe(0);
        expect(node.stderr).toContain(patch);
        expect(node.stderr).toContain("did not put them back");
        expect(readFileSync(patch).equals(kept), "the file is neither overwritten nor deleted").toBe(true);
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("a\nb\n");
    });

    it("a leftover with a task of its run still alive goes to Node too when it could restore something: the task may be gone by the time the binary got to it", async () => {
        expect.hasAssertions();

        const root = await killedInTheHide();
        const orphan = spawn("sleep", ["60"], { detached: true, stdio: "ignore" });

        orphan.unref();

        const group = orphan.pid as number;

        try {
            const path = join(root, ".git", stateNames(root)[0] ?? "");
            const record = JSON.parse(readFileSync(path, "utf8")) as Record<string, unknown>;

            writeFileSync(path, `${JSON.stringify({ ...record, taskGroups: [group] }, undefined, 2)}\n`);

            const before = view(root, { status: null, stderr: "", stdout: "" });
            const declined = harness.runNative(["--quiet"], root, PINNED);

            expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
            expect(view(root, { status: null, stderr: "", stdout: "" }), "the binary declined before it wrote anything").toStrictEqual(before);

            const node = harness.runNode(ARGS, root, PINNED);

            expect(Harness.normalize(node.stderr, root)).toContain(`may still be writing (process group ${group})`);
            expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("a\nb\n");
        } finally {
            await endGroup(group);
        }
    });

    /** Two runs of Node cut off in the hide of `a.txt`, the second after the user typed a newer edit; the staged part is committed. */
    const twoLeftovers = async (): Promise<string> => {
        const root = repository(true);
        const first = new GitWorkflow({ cwd: root, hidePartiallyStaged: true, stash: true });

        first.recordRecoveryState = true;
        await first.prepare();

        // The user types a newer edit into the file the first run hid, and a second run hides it too, and dies.
        write(root, "a.txt", "a\nb\nnewer edit\n");

        const second = new GitWorkflow({ cwd: root, hidePartiallyStaged: true, stash: true });

        second.recordRecoveryState = true;
        await second.prepare();

        expect(stateNames(root)).toHaveLength(2);

        git(root, "-c", "commit.gpgsign=false", "commit", "-q", "--no-verify", "-m", "staged part");

        return root;
    };

    it("two leftovers that hid one file are recovered newest first by both: the newer edit comes back, the older one never does, run after run", async () => {
        expect.hasAssertions();

        const root = await twoLeftovers();
        const nativeRoot = copyOf(root);
        const first = both(root, nativeRoot, ["--quiet"]);

        expect(readFileSync(join(nativeRoot, "a.txt"), "utf8")).toBe("a\nb\nnewer edit\n");
        expect(first.stderr).toBe("");

        // The newer edit is not wanted after all: nothing brings the older one back.
        git(root, "checkout", "--", "a.txt");
        git(nativeRoot, "checkout", "--", "a.txt");

        const second = both(root, nativeRoot, ARGS);

        expect(readFileSync(join(nativeRoot, "a.txt"), "utf8")).toBe("a\nb\n");
        expect(second.stderr).not.toContain("Put back");
    });

    it("a leftover of --hide-all holds every restore back, in both", async () => {
        expect.hasAssertions();

        const root = await killedInTheHide();

        git(root, "-c", "commit.gpgsign=false", "commit", "-q", "--no-verify", "-m", "staged part");

        // A second record, of a run that moved everything into a stash entry.
        const [name] = stateNames(root);
        const record = JSON.parse(readFileSync(join(root, ".git", name ?? ""), "utf8")) as Record<string, unknown>;

        writeFileSync(join(root, ".git", "vis-staged.state-1-1-aaaaaa.json"), `${JSON.stringify({ ...record, backupRef: "refs/worktree/vis-staged/1-1-aaaaaa", hiddenPaths: [], hideAll: true, startedAt: 1 }, undefined, 2)}\n`);

        const nativeRoot = copyOf(root);
        const first = both(root, nativeRoot, ARGS);

        expect(first.stderr).toContain("It ran with --hide-all");
        expect(readFileSync(join(nativeRoot, "a.txt"), "utf8")).toBe("a\nb\n");
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("a\nb\n");
    });

    it.each<[string, Side, Side]>([
        ["Node", "node", "native"],
        ["the binary", "native", "node"],
    ])("the count of looks that %s wrote is read and carried on by the other side", async (_name, first, second) => {
        expect.hasAssertions();

        const root = await killedInTheHide();

        git(root, "-c", "commit.gpgsign=false", "commit", "-q", "--no-verify", "-m", "staged part");

        const run = (side: Side, args: string[]): Result => (side === "node" ? harness.runNode(args, root, PINNED) : harness.runNative(args, root, PINNED));

        // One look by one implementation, and the second by the other one: the backup goes at the second, whoever made the first.
        expect(run(first, ["--quiet"]).status).toBe(0);
        expect(cleanLooks(root)).toBe(1);

        const final = run(second, ARGS);

        expect(final.status).toBe(0);
        expect(final.stderr).toContain("Clean look 2 of 2");
        expect(stateNames(root)).toStrictEqual([]);
        expect(git(root, "for-each-ref", "refs/worktree/vis-staged/")).toBe("");
    });

    interface KillPoint {
        readonly kill?: { readonly after: boolean; readonly needsState?: boolean; readonly subcommand: string };
        readonly options?: string[];
        /** True when `a.txt` is staged in part, so that the run hides a hunk. */
        readonly partial?: boolean;
        readonly task: string;
        readonly title: string;
    }

    /**
     * Runs the binary on the index until it is killed. A shim in front of `git` ends it with SIGKILL at a chosen git
     * command, so the point is exact: right after the state is written, or after the rollback restored the files and
     * before it fixed the index. A kill in a task is the task that hangs, killed from outside. SIGKILL runs no cleanup.
     */
    const killedBinary = async (point: KillPoint): Promise<string> => {
        const marker = join(harness.materialize("node", { keep: "" }), "task-pid");
        const root = repository(point.partial === true, point.task === "HANG" ? hanging(marker) : point.task, true);
        let shimmed: Record<string, string> = {};

        if (point.kill !== undefined) {
            const bin = join(harness.materialize("node", { keep: "" }), "bin");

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
            shimmed = {
                PATH: `${bin}:${process.env["PATH"]}`,
                VIS_GIT_DIR: join(root, ".git"),
                VIS_KILL_AFTER: point.kill.after ? "1" : "0",
                VIS_KILL_NEEDS_STATE: point.kill.needsState === true ? "1" : "",
                VIS_KILL_SUB: point.kill.subcommand,
                VIS_REAL_GIT: execFileSync("sh", ["-c", "command -v git"], { encoding: "utf8" }).trim(),
            };
        }

        const child = spawn(binary as string, ["staged", "--quiet", ...(point.options ?? [])], {
            cwd: root,
            env: Harness.environment({ ...PINNED, ...shimmed, ...(point.task === "HANG" ? { HANG: "1" } : {}) }, true),
            stdio: "ignore",
        });
        const ended = new Promise<number | null>((resolve) => {
            child.on("close", (code, signal) => {
                resolve(signal === "SIGKILL" ? -9 : code);
            });
        });

        if (point.kill === undefined) {
            for (let waited = 0; !existsSync(marker) && waited < 20_000; waited += 50) {
                await new Promise((resolve) => {
                    setTimeout(resolve, 50);
                });
            }

            child.kill("SIGKILL");
            await endGroup(await groupOf(marker));
        }

        await expect(ended, "the binary answered the run and died of the kill").resolves.toBe(-9);
        expect(stateNames(root)).toHaveLength(1);

        return root;
    };

    it.each<KillPoint>([
        { kill: { after: false, needsState: true, subcommand: "rev-parse" }, task: "true", title: "right after the state write" },
        { task: "HANG", title: "in a task" },
    ])("a run of the binary killed $title is recovered by Node and by the binary alike, and the backup goes only after two clean looks", { timeout: 60_000 }, async (point) => {
        expect.hasAssertions();

        const root = await killedBinary(point);
        const nativeRoot = copyOf(root);

        expect(both(root, nativeRoot, ARGS).stderr).toContain("Clean look 1 of 2: the working tree and the index match the backup.");
        expect(cleanLooks(nativeRoot)).toBe(1);

        const second = both(root, nativeRoot, ARGS);

        expect(second.stderr).toContain("Clean look 2 of 2");
        expect(second.refs).toBe("");
        expect(second.states).toStrictEqual({});
        expect(both(root, nativeRoot, ARGS).stderr).not.toContain("did not finish");
    });

    it("a run of the binary killed in a task, with a hunk hidden, goes to Node while the file is staged, and is recovered by both alike once the staged part is committed", { timeout: 60_000 }, async () => {
        expect.hasAssertions();

        const root = await killedBinary({ partial: true, task: "HANG", title: "" });

        expect(parseRecoveryState(readFileSync(join(root, ".git", stateNames(root)[0] ?? ""), "utf8"))).toStrictEqual({
            state: expect.objectContaining({ hiddenPaths: ["a.txt"], taskGroups: [expect.any(Number)], unstagedPaths: ["b.txt"] }),
        });
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("a\nb\n");

        // The file is staged: putting the hunk back makes it partially staged again, which is Node's.
        const before = view(root, { status: null, stderr: "", stdout: "" });
        const declined = harness.runNative(["--quiet"], root, PINNED);

        expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
        expect(view(root, { status: null, stderr: "", stdout: "" })).toStrictEqual(before);

        // Committed without the hook: nothing is staged in part any more, and either side puts the hunk back.
        git(root, "-c", "commit.gpgsign=false", "commit", "-q", "--no-verify", "-m", "staged part");

        const nativeRoot = copyOf(root);
        const first = both(root, nativeRoot, ["--quiet"]);

        expect(first.stderr).toBe("");
        expect(readFileSync(join(nativeRoot, "a.txt"), "utf8")).toBe("a\nb\nc\n");
        expect(readFileSync(join(root, "a.txt"), "utf8")).toBe("a\nb\nc\n");

        const second = both(root, nativeRoot, ARGS);

        expect(second.stderr).toContain("Clean look 2 of 2");
        expect(second.refs).toBe("");
    });

    it("a run of the binary killed in the rollback, after the files came back and before the index did, is reported as it is by both: not clean, nothing deleted", { timeout: 60_000 }, async () => {
        expect.hasAssertions();

        const root = await killedBinary({ kill: { after: true, subcommand: "read-tree" }, options: ["--revert"], task: "false", title: "" });
        const nativeRoot = copyOf(root);
        const first = both(root, nativeRoot, ARGS);

        // The files are back and the index is not: nothing is deleted, nothing is put back, and both say so in the same words.
        expect(first.stderr).toMatch(/The working tree or the index differs from the backup in: b\.txt\. The backup and this record were kept\./);
        expect(cleanLooks(nativeRoot)).toBe(0);
        expect(first.refs).not.toBe("");
        expect(both(root, nativeRoot, ARGS).stderr).toContain("The backup and this record were kept.");
    });
});
