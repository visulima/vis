import { execFileSync, spawn } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { GitWorkflow } from "../../src/staged/git";
import { describeLeftover, parseRecoveryState } from "../../src/staged/recovery-state";
import { ISOLATED_GIT } from "./hook-git-harness";
import { binary, Harness, nodeEntry, workspaceFiles } from "./workspace-parity-harness";

/**
 * The recovery state of a `vis staged` run is one format for the Node command and the native binary: a run killed
 * under one is reported by the other, in the same words. The first case lets the binary write the file and Node read
 * it; the second lets Node write it and the binary read it.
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

/** A repository with `a.txt` staged (and, when asked, edited again after that: a partially staged file). */
const repository = (partial: boolean, task = "true"): string => {
    const root = harness.materialize(
        "native",
        workspaceFiles({ ".gitignore": "node_modules\n", "a.txt": "a\n", "vis.config.ts": `export default {\n    staged: { "*.txt": ${JSON.stringify(task)} },\n};\n` }),
    );

    git(root, "init", "-q", "-b", "main");
    git(root, "add", "-A");
    git(root, "-c", "commit.gpgsign=false", "commit", "-q", "-m", "init");
    execFileSync("sh", ["-c", String.raw`printf 'a\nb\n' > a.txt`], { cwd: root });
    git(root, "add", "a.txt");

    if (partial) {
        execFileSync("sh", ["-c", String.raw`printf 'a\nb\nc\n' > a.txt`], { cwd: root });
    }

    return root;
};

/** What a rerun prints: the normalised stderr. */
const report = (stderr: string, root: string): string => Harness.normalize(stderr, root).replaceAll(/\(\d+ms\)/g, "(Nms)");

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("the recovery state is read by the other implementation", () => {
    beforeAll(() => {
        harness.setup("vis-staged-recovery-cross-");
    });

    afterAll(() => {
        harness.teardown();
    });

    it("a run of the binary that is killed leaves a state that Node reads, and both report it in the same words", async () => {
        expect.hasAssertions();

        const marker = join(harness.materialize("node", { keep: "" }), "task-pid");
        // A task that names its process and then waits to be killed.
        const root = repository(false, `sh -c 'echo $$ > "$1"; sleep 60' sh ${marker}`);

        const child = spawn(binary as string, ["staged", "--quiet"], { cwd: root, env: Harness.environment(PINNED, true), stdio: "ignore" });

        for (let waited = 0; !existsSync(marker) && waited < 20_000; waited += 50) {
            await new Promise((resolve) => {
                setTimeout(resolve, 50);
            });
        }

        expect(existsSync(marker), "the binary answered the run and started the task").toBe(true);

        const taskPid = Number(readFileSync(marker, "utf8").trim());

        child.kill("SIGKILL");
        process.kill(taskPid, "SIGKILL");

        const [name, ...others] = stateNames(root);
        const path = join(root, ".git", name ?? "");
        const bytes = readFileSync(path, "utf8");
        const parsed = parseRecoveryState(bytes);

        expect(others).toStrictEqual([]);
        expect(parsed).toStrictEqual({
            state: expect.objectContaining({
                backupCommit: git(root, "rev-parse", git(root, "for-each-ref", "--format=%(refname)", "refs/worktree/vis-staged/")),
                hiddenPaths: [],
                hideAll: false,
                pid: child.pid,
                unborn: false,
                version: 1,
            }),
        });

        // The reruns must not start the task that waits: the config is a file of the working tree, and says `true` now.
        writeFileSync(join(root, "vis.config.ts"), `export default {\n    staged: { "*.txt": "true" },\n};\n`);

        const node = harness.runNode(["--diff", "HEAD"], root, PINNED);
        const native = harness.runNative(["--diff", "HEAD"], root, PINNED);

        expect(native.status, `native stderr: ${native.stderr}`).not.toBe(70);
        expect(node.status).toBe(0);
        expect(report(native.stderr, root)).toBe(report(node.stderr, root));
        expect(report(node.stderr, root)).toContain(Harness.normalize(describeLeftover({ path, state: "state" in parsed ? parsed.state : undefined }), root));
        expect(readFileSync(path, "utf8")).toBe(bytes);
        expect(stateNames(root)).toStrictEqual([name]);
    });

    it("a run of Node that is cut off leaves a state that the binary reads, and both report it in the same words", async () => {
        expect.hasAssertions();

        const root = repository(true);

        // The workflow of a run that holds the lock, and never reaches its cleanup: the process died.
        const workflow = new GitWorkflow({ cwd: root, hidePartiallyStaged: true, stash: true });

        workflow.recordRecoveryState = true;
        await workflow.prepare();

        const [name] = stateNames(root);
        const path = join(root, ".git", name ?? "");
        const bytes = readFileSync(path, "utf8");
        const parsed = parseRecoveryState(bytes);

        expect(parsed).toStrictEqual({ state: expect.objectContaining({ hiddenPaths: ["a.txt"], hideAll: false, pid: process.pid, version: 1 }) });

        const native = harness.runNative(["--diff", "HEAD"], root, PINNED);
        const node = harness.runNode(["--diff", "HEAD"], root, PINNED);

        expect(native.status, `native stderr: ${native.stderr}`).not.toBe(70);
        expect(report(native.stderr, root)).toBe(report(node.stderr, root));
        expect(report(native.stderr, root)).toContain("It took the unstaged changes of these files out of the working tree: a.txt.");
        expect(readFileSync(path, "utf8")).toBe(bytes);
    });
});
