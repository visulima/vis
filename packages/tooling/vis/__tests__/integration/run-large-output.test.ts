import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

const packageRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const entry = join(packageRoot, "dist", "bin.js");

/** A task that prints about 300 KB: more than a pipe holds (64 KB) and more than the CI output chunk. */
const PRINT_300_KB = "node -e \"for (let i = 0; i < 30000; i++) console.log('line-' + i)\"";

const write = (root: string, file: string, content: string): void => {
    mkdirSync(dirname(join(root, file)), { recursive: true });
    writeFileSync(join(root, file), content);
};

/**
 * What the end of `vis run` looks like when the run is complete: the last line of the task, then the
 * status block and the timing summary that are printed after it.
 */
const isComplete = (stdout: string): boolean => stdout.includes("line-29999\n") && stdout.includes("Successfully ran target build for project p1") && /1 succeeded/.test(stdout);

/**
 * `vis run` of a task with a large output, with stdout a pipe. The CLI used to end with `process.exit()`
 * while writes to the pipe were still pending, which drops the end of the output: the status block and the
 * timing summary. Needs the built CLI (`dist/bin.js`); skipped otherwise, and on Windows, where the
 * neighbouring `vis run` suites skip too and a pipe is not written the way the race needs.
 */
describe.skipIf(!existsSync(entry) || process.platform === "win32")("vis run with a large output into a pipe", () => {
    let root: string;
    let home: string;

    const environment = (): NodeJS.ProcessEnv => {
        return { ...process.env, CI: "1", HOME: home, VIS_NO_UPDATE_CHECK: "1" };
    };

    beforeAll(() => {
        root = mkdtempSync(join(tmpdir(), "vis-large-output-"));
        home = join(root, "home");

        write(root, "package.json", JSON.stringify({ name: "root", private: true }));
        write(root, "pnpm-workspace.yaml", 'packages:\n  - "packages/*"\n');
        write(root, "pnpm-lock.yaml", "lockfileVersion: '9.0'\n");
        write(root, "node_modules/.modules.yaml", "layoutVersion: 5\n");
        write(root, "packages/p1/package.json", JSON.stringify({ name: "p1", scripts: { build: PRINT_300_KB }, version: "1.0.0" }));
        write(root, "packages/p1/src/index.ts", "export const value = 1;\n");
    });

    afterAll(() => {
        rmSync(root, { force: true, recursive: true });
    });

    it("should deliver the status block and the summary on every run", { timeout: 120_000 }, () => {
        expect.assertions(1);

        const incomplete: string[] = [];

        // The loss is a race with the reader, so one run proves little: repeat it.
        for (let run = 0; run < 20; run += 1) {
            const result = spawnSync(process.execPath, [entry, "run", "build", "--no-cache"], {
                cwd: root,
                encoding: "utf8",
                env: environment(),
                stdio: ["ignore", "pipe", "pipe"],
                timeout: 30_000,
            });

            if (result.status !== 0 || !isComplete(result.stdout)) {
                incomplete.push(`run ${String(run)}: status ${String(result.status)}, ${String(result.stdout.length)} characters, ends with ${JSON.stringify(result.stdout.slice(-60))}`);
            }
        }

        expect(incomplete).toStrictEqual([]);
    });

    // A reader that starts late keeps the pipe full when the command ends, which is what a loaded CI runner does
    // to the race above: without the wait for the pending writes the output stops at the pipe's capacity.
    it("should deliver the whole output to a reader that starts after the command has finished", { timeout: 60_000 }, async () => {
        expect.assertions(2);

        const child = spawn(process.execPath, [entry, "run", "build", "--no-cache"], { cwd: root, env: environment(), stdio: ["ignore", "pipe", "ignore"] });
        const chunks: Buffer[] = [];
        const closed = new Promise<void>((resolve) => {
            child.on("close", () => {
                resolve();
            });
        });

        // Nothing reads the pipe for three seconds, so the command ends with its output still waiting in it.
        await new Promise<void>((resolve) => {
            setTimeout(resolve, 3000);
        });

        child.stdout.on("data", (chunk: Buffer) => {
            chunks.push(chunk);
        });

        await closed;

        const stdout = Buffer.concat(chunks).toString("utf8");

        // The task output is cut to its last 256 KB; a pipe holds 64 KB of it.
        expect(stdout.length).toBeGreaterThan(256_000);
        expect(isComplete(stdout)).toBe(true);
    });
});
