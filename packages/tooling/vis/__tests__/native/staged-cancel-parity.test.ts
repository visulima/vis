import type { ChildProcess } from "node:child_process";
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";

import { isAlive, readPid, sleep, waitFor } from "../staged/helpers/process-tree";
import { tree } from "./destructive-parity-harness";
import { ISOLATED_GIT } from "./hook-git-harness";
import type { Files } from "./workspace-parity-harness";
import { binary, Harness, nodeEntry, workspaceFiles } from "./workspace-parity-harness";

/**
 * Cancelling `vis staged`, on the native side and on the Node side, on identical repositories.
 *
 * Every task is the leader of a process group of its own, and every way out of a run that did not succeed ends the
 * groups before it rolls the working tree back. The cases below start a task that leaves a grandchild behind (`sh` with a
 * `sleep` that it does not wait for or does), cancel the run in each way there is, and prove on both sides that the
 * grandchild is dead, that the exit status and the output are Node's, and that the repository is in the state Node
 * leaves it in. A grandchild that calls `setsid` leaves the group on both sides and is out of reach; there is no case for it.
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
};

const git = (cwd: string, ...args: string[]): string => execFileSync("git", args, { cwd, encoding: "utf8", env: { ...Harness.environment(), ...PINNED }, stdio: ["ignore", "pipe", "pipe"] });

/**
 * The task. It reads where to put its pid files and what to do from the environment, so both sides run the same
 * command line. `hang` waits on a `sleep` that holds the output pipes; the `leave-` modes close the pipes of what they
 * leave behind, so the leader can close while it is still running. A writer rewrites `a.txt` until it is killed; the
 * two modes that must reach the end of the run before it matters let it wait a moment first.
 */
const TASK = `
record() { echo "$!" > "$PIDDIR/grandchild.pid"; echo "$$" > "$PIDDIR/leader.pid"; : > "$PIDDIR/ready"; }

case "$MODE" in
hang)
  sleep 60 & record; wait ;;
modify-hang)
  echo task >> a.txt
  sleep 60 & record; wait ;;
stubborn)
  trap '' TERM INT HUP
  sleep 60 & record; wait ;;
leave-ok)
  sleep 60 >/dev/null 2>&1 </dev/null & record; exit 0 ;;
leave-fail)
  sleep 60 >/dev/null 2>&1 </dev/null & record; exit 1 ;;
leave-writer)
  sh -c 'while :; do echo garbage > a.txt; sleep 0.02; done' >/dev/null 2>&1 </dev/null & record; exit 1 ;;
empty-commit)
  git checkout -q HEAD -- a.txt
  sh -c 'sleep 0.3; while :; do echo garbage > a.txt; sleep 0.02; done' >/dev/null 2>&1 </dev/null & record; exit 0 ;;
corrupt-index)
  echo garbage > "$(git rev-parse --git-dir)/index"
  sh -c 'sleep 0.3; while :; do echo garbage > a.txt; sleep 0.02; done' >/dev/null 2>&1 </dev/null & record; exit 0 ;;
esac
`;

const CONFIG = `{ "*.txt": "sh ./task.sh" }`;

const COMMITTED: Files = { "a.txt": "a\n", "task.sh": TASK };

const STASH_MESSAGE = /vis_staged_automatic_backup-\d+-\d+-[0-9a-f]{6}/g;

const BACKUP_REF = /(?<=refs\/worktree\/vis-staged\/)\d+-\d+-[0-9a-f]{6}/g;

/** The hint names the commit of the backup, whose message holds a pid and a time. */
const BACKUP_COMMIT = /(?<=\(commit )[0-9a-f]{7}(?=\))|(?<=--index )[0-9a-f]{40}/g;

/** The backups a run left: each ref with the trees of the working tree and of the index, the parents and the message. */
const backupsOf = (root: string): string =>
    git(root, "for-each-ref", "--format=%(refname)", "refs/worktree/vis-staged/")
        .split("\n")
        .filter(Boolean)
        .map((reference) => [
            reference,
            git(root, "rev-parse", `${reference}^{tree}`).trim(),
            git(root, "rev-parse", `${reference}^2^{tree}`).trim(),
            git(root, "log", "-1", "--format=%P", reference).trim(),
            git(root, "log", "-1", "--format=%s", reference).trim(),
        ].join(" "))
        .join("\n")
        .replaceAll(BACKUP_REF, "<BACKUP>")
        .replaceAll(STASH_MESSAGE, "<BACKUP>");

const RANGE = ["--diff", "HEAD"];

/**
 * Both heap flags are given, so the CLI does not start a second Node of its own (`applyHeapTuning`): a signal sent to the
 * first one would not reach the one that runs the staged tasks.
 */
const NODE_HEAP = ["--max-old-space-size=4096", "--max-semi-space-size=16"];

type Side = "native" | "node";

interface Settled {
    signal: NodeJS.Signals | null;
    status: number | null;
    stderr: string;
}

interface Run {
    child: ChildProcess;
    directory: string;
    done: Promise<Settled>;
}

const text = (root: string, name: string): string => readFileSync(join(root, name), "utf8");

const wait = async (predicate: () => boolean): Promise<void> => waitFor(predicate, 10_000);

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis staged: cancelling a run, native vs Node", () => {
    const spawned: number[] = [];
    const directories: string[] = [];

    beforeAll(() => {
        harness.setup("vis-staged-cancel-");
    });

    afterAll(() => {
        harness.teardown();
    });

    afterEach(() => {
        // A failing assertion must not leave a `sleep` or a writer behind.
        for (const pid of spawned.splice(0)) {
            try {
                process.kill(pid, "SIGKILL");
            } catch {
                // Already gone.
            }
        }

        for (const directory of directories.splice(0)) {
            rmSync(directory, { force: true, recursive: true });
        }
    });

    const repository = (): [string, string] => {
        const pair = harness.pair(
            workspaceFiles({
                ".gitignore": "node_modules\n",
                "vis.config.ts": `export default {\n    staged: ${CONFIG},\n};\n`,
                ...COMMITTED,
            }),
        );

        for (const root of pair) {
            git(root, "init", "-q", "-b", "main");
            git(root, "add", "-A");
            git(root, "-c", "commit.gpgsign=false", "commit", "-q", "-m", "init");

            writeFileSync(join(root, "a.txt"), "a\nb\n");
            git(root, "add", "-A");
        }

        return pair;
    };

    /** Starts a run of one side; `mode` is what the task does. */
    const start = (side: Side, root: string, args: string[], mode: string): Run => {
        const directory = mkdtempSync(join(tmpdir(), "vis-staged-cancel-pids-"));

        directories.push(directory);

        const environment = Harness.environment({ ...PINNED, MODE: mode, PIDDIR: directory, VIS_NODE: process.execPath });
        const child
            = side === "native"
                ? spawn(binary as string, ["staged", ...args], { cwd: root, env: environment, stdio: ["ignore", "pipe", "pipe"] })
                : spawn(process.execPath, [...NODE_HEAP, nodeEntry, "staged", ...args], { cwd: root, env: environment, stdio: ["ignore", "pipe", "pipe"] });
        let stderr = "";

        child.stderr?.setEncoding("utf8");
        child.stderr?.on("data", (chunk: string) => {
            stderr += chunk;
        });
        child.stdout?.resume();

        if (child.pid !== undefined) {
            spawned.push(child.pid);
        }

        const done = new Promise<Settled>((resolve) => {
            child.on("close", (status, signal) => {
                resolve({ signal, status, stderr });
            });
        });

        return { child, directory, done };
    };

    /** The grandchild of a started run, once the task has made it. */
    const grandchildOf = async (run: Run): Promise<number> => {
        await wait(() => existsSync(join(run.directory, "ready")));

        const pid = readPid(join(run.directory, "grandchild.pid"));

        spawned.push(pid, readPid(join(run.directory, "leader.pid")));

        return pid;
    };

    /** A killed process is gone once whoever adopted it has reaped it, which takes a moment. */
    const dead = async (pid: number): Promise<boolean> => {
        try {
            await waitFor(() => !isAlive(pid), 3000);

            return true;
        } catch {
            return false;
        }
    };

    const outcomeOf = (settled: Settled, root: string) => {
        return {
            index: git(root, "ls-files", "-s"),
            porcelain: git(root, "status", "--porcelain=v1", "-uall"),
            refs: backupsOf(root),
            signal: settled.signal,
            stash: git(root, "stash", "list").replaceAll(STASH_MESSAGE, "<BACKUP>"),
            status: settled.status,
            // The frames of a stack trace name the async call chain of Node, whose depth differs from one run to the next.
            stderr: Harness.normalize(settled.stderr, root).replaceAll(/\(\d+ms\)/g, "(Nms)").replaceAll(/^ {4}at .*\n/gm, "").replaceAll(BACKUP_REF, "<BACKUP>").replaceAll(BACKUP_COMMIT, "<SHA>"),
            tree: tree(root),
        };
    };

    interface Scenario {
        args: string[];
        /** Sends what cancels the run, once the task is up (or waits for the run to end by itself). */
        cancel: (run: Run) => Promise<void> | void;
        mode: string;
    }

    /**
     * Runs the scenario on both sides, one after the other, and expects the same outcome and a dead grandchild on each.
     * Returns the native outcome.
     */
    const parity = async (scenario: Scenario) => {
        const [nodeRoot, nativeRoot] = repository();
        const outcomes: ReturnType<typeof outcomeOf>[] = [];

        for (const [side, root] of [
            ["node", nodeRoot],
            ["native", nativeRoot],
        ] as const) {
            const run = start(side, root, scenario.args, scenario.mode);
            const grandchild = await grandchildOf(run);

            await scenario.cancel(run);

            const settled = await run.done;

            await expect(dead(grandchild), `${side}: the grandchild is dead`).resolves.toBe(true);

            outcomes.push(outcomeOf(settled, root));
        }

        const [node, native] = outcomes as [ReturnType<typeof outcomeOf>, ReturnType<typeof outcomeOf>];

        expect(native.status, `native stderr: ${native.stderr}`).not.toBe(70);
        expect(native).toStrictEqual(node);

        return native;
    };

    const signalRun = (signal: NodeJS.Signals) => (run: Run) => {
        run.child.kill(signal);
    };

    describe("the first signal", () => {
        it.each(["SIGINT", "SIGTERM", "SIGHUP"] as const)("%s: warns, ends the tree, and exits 1", async (signal) => {
            expect.hasAssertions();

            const native = await parity({ args: RANGE, cancel: signalRun(signal), mode: "hang" });

            expect(native.status).toBe(1);
            expect(native.stderr).toContain(`Received ${signal} \u2014 cancelling staged tasks and restoring state. Press Ctrl+C again to abort.\n`);
            // A command the cancel reached is skipped, not failed.
            expect(native.stderr).toContain("  \u2014 sh ./task.sh");
        });

        it.each(["SIGINT", "SIGTERM", "SIGHUP"] as const)("%s: restores the backup with --revert, with nothing left that can write", async (signal) => {
            expect.hasAssertions();

            const native = await parity({ args: ["--quiet", "--revert"], cancel: signalRun(signal), mode: "hang" });

            expect(native.status).toBe(1);
            expect(native.refs).toBe("");
            expect(native.stash).toBe("");
            expect(native.tree["a.txt"]).toContain(Buffer.from("a\nb\n").toString("hex"));
        });

        it("keeps the backup when the run is not reverted", async () => {
            expect.hasAssertions();

            const native = await parity({ args: ["--quiet"], cancel: signalRun("SIGTERM"), mode: "modify-hang" });

            expect(native.status).toBe(1);
            expect(native.refs).toContain("<BACKUP>");
            expect(native.stash).toBe("");
        });
    });

    describe("the second signal", () => {
        const twice = (first: NodeJS.Signals, second: NodeJS.Signals) => async (run: Run) => {
            run.child.kill(first);

            // The task ignores the polite signal, so the run is still waiting out the grace period (two seconds) when
            // the second one comes. A quiet run prints nothing to wait for.
            await sleep(500);
            run.child.kill(second);
        };

        it("ends every group with SIGKILL at once and then the process with the signal", async () => {
            expect.hasAssertions();

            const native = await parity({ args: RANGE, cancel: twice("SIGINT", "SIGINT"), mode: "stubborn" });

            expect(native.signal).toBe("SIGINT");
            expect(native.status).toBeNull();
        });

        it("takes the signal that came second, and leaves the backup of a run on the index", async () => {
            expect.hasAssertions();

            const native = await parity({ args: ["--quiet", "--revert"], cancel: twice("SIGHUP", "SIGTERM"), mode: "stubborn" });

            expect(native.signal).toBe("SIGTERM");
            // The run did not get to its rollback: the backup is what is left of it.
            expect(native.refs).toContain("<BACKUP>");
            expect(native.stash).toBe("");
        });
    });

    describe("the other ways out of a run", () => {
        it("a failed task's grandchild is ended before the rollback, so it cannot write over the restored file", async () => {
            expect.hasAssertions();

            const native = await parity({
                args: ["--quiet", "--revert"],
                cancel: async (run) => {
                    // The run ends on its own: the task exits 1 and leaves a writer behind.
                    await run.done;
                },
                mode: "leave-writer",
            });

            // Long enough for a writer that survived to overwrite the restored file.
            await sleep(300);

            expect(native.status).toBe(1);
            expect(native.refs).toBe("");
            expect(native.stash).toBe("");
            expect(native.tree["a.txt"]).toContain(Buffer.from("a\nb\n").toString("hex"));
        });

        it("a failed task's grandchild is ended on a run on the index, which has a backup to drop", async () => {
            expect.hasAssertions();

            const native = await parity({ args: ["--quiet"], cancel: async (run) => run.done, mode: "leave-fail" });

            expect(native.status).toBe(1);
        });

        it("a failed task's grandchild is ended on a run on a range, which has nothing to roll back", async () => {
            expect.hasAssertions();

            const native = await parity({ args: RANGE, cancel: async (run) => run.done, mode: "leave-fail" });

            expect(native.status).toBe(1);
        });

        it("an emptied commit ends the groups before the original changes come back from the backup", async () => {
            expect.hasAssertions();

            const native = await parity({ args: ["--quiet"], cancel: async (run) => run.done, mode: "empty-commit" });

            await sleep(300);

            expect(native.status).toBe(1);
            expect(native.stderr).toBe("All staged changes were reverted by tasks. Re-stage changes or rerun with --allow-empty.\n");
            expect(native.tree["a.txt"]).toContain(Buffer.from("a\nb\n").toString("hex"));
        });

        it("an error in the middle of the run ends the groups before the cleanup", async () => {
            expect.hasAssertions();

            // Node prints a stack trace for an error it does not know, so only the binary is looked at: it exits 1, keeps the
            // backup, and the writer the task left is dead.
            const [, nativeRoot] = repository();
            const run = start("native", nativeRoot, ["--quiet"], "corrupt-index");
            const grandchild = await grandchildOf(run);
            const settled = await run.done;

            expect(settled.status).toBe(1);
            await expect(dead(grandchild)).resolves.toBe(true);

            const stopped = text(nativeRoot, "a.txt");

            await sleep(200);

            expect(text(nativeRoot, "a.txt"), "nothing writes after the run").toBe(stopped);
        });

        it("leaves what a successful task started alone", async () => {
            expect.hasAssertions();

            const [nodeRoot, nativeRoot] = repository();

            for (const [side, root] of [
                ["node", nodeRoot],
                ["native", nativeRoot],
            ] as const) {
                const run = start(side, root, RANGE, "leave-ok");
                const grandchild = await grandchildOf(run);
                const settled = await run.done;

                expect(settled.status, side).toBe(0);
                expect(isAlive(grandchild), side).toBe(true);
            }
        });
    });
});
