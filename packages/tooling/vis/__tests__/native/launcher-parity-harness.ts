/* eslint-disable vitest/no-standalone-expect -- the helpers are called from the tests that import them */
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { expect } from "vitest";

import { routesToNative } from "../../bin/route.mjs";
import type { Files, Result } from "./workspace-parity-harness";
import { binary, Harness, nodeEntry, packageRoot, workspaceFiles } from "./workspace-parity-harness";

/**
 * The harness of the parity suites for the commands that answer from the environment alone (`vis version`, `vis completion`).
 *
 * The native side is run THROUGH THE LAUNCHER (`bin/vis.mjs`), as a user starts `vis`: the launcher is what sets `VIS_VERSION` for the binary
 * (run on its own the binary prints the version of its crate), and the launcher's routing is half of what is under test. The binary is the one
 * `VIS_NATIVE_BIN` names, and the Node side is `dist/bin.js` in a workspace of the same shape.
 *
 * The launcher always gives the binary a Node entry to hand a run to, which would make a declined run indistinguishable from a native answer (both
 * are Node's output). So a run that has to be native points `VIS_FALLBACK_ENTRY_OVERRIDE` at a stub that exits 70 and prints nothing: whatever
 * hands the run to Node, the launcher (not routing it to the binary) or the binary (declining it), shows as exit status 70. An answer must also be
 * a call `routesToNative` sends to the binary.
 */
export const launcher = join(packageRoot, "bin", "vis.mjs");

export { binary, nodeEntry } from "./workspace-parity-harness";

export interface Setting {
    /** Run without `CI` (true by default). */
    ci?: boolean;
    /** The directory below the workspace root to run in. */
    directory?: string;
    extra?: Record<string, string>;
    /** Files on top of the pnpm workspace every run gets. */
    files?: Files;
}

export class LauncherSuite {
    /** Whether the launcher sends the run to the binary. */
    public static routed(args: string[], root: string, setting: Setting = {}): boolean {
        return routesToNative(args, process.platform, Harness.environment(setting.extra, setting.ci ?? true), join(root, setting.directory ?? ""), false);
    }

    public static runNode(args: string[], root: string, setting: Setting = {}): Result {
        return spawnSync(process.execPath, [nodeEntry, ...args], { cwd: join(root, setting.directory ?? ""), encoding: "utf8", env: Harness.environment(setting.extra, setting.ci ?? true) });
    }

    private readonly harness = new Harness([]);

    private stubDirectory = "";

    private stub = "";

    public setup(prefix: string): void {
        this.harness.setup(prefix);
        this.stubDirectory = mkdtempSync(join(tmpdir(), `${prefix}stub-`));
        this.stub = join(this.stubDirectory, "decline.mjs");
        writeFileSync(this.stub, "process.exit(70);\n");
    }

    public teardown(): void {
        this.harness.teardown();
        rmSync(this.stubDirectory, { force: true, recursive: true });
    }

    /** The root of a fresh workspace for each side (paths of the same length). */
    public workspaces(files: Files = {}): [string, string] {
        return this.harness.pair(workspaceFiles(files, { name: "root" }));
    }

    /** `node bin/vis.mjs`; `declines` replaces the Node entry with a stub that exits 70 (see above), so only a native answer can print. */
    public runLauncher(args: string[], root: string, setting: Setting = {}, declines = true): Result {
        const environment: Record<string, string> = { ...Harness.environment(setting.extra, setting.ci ?? true), VIS_NATIVE_BIN: binary as string };

        if (declines) {
            environment["VIS_FALLBACK_ENTRY_OVERRIDE"] = this.stub;
        }

        return spawnSync(process.execPath, [launcher, ...args], { cwd: join(root, setting.directory ?? ""), encoding: "utf8", env: environment });
    }

    /** The native answer (through the launcher) is Node's, byte for byte: stdout, stderr and the exit status. Returns it. */
    public expectParity(args: string[], setting: Setting = {}): Result {
        const [nodeRoot, nativeRoot] = this.workspaces(setting.files);
        const node = LauncherSuite.runNode(args, nodeRoot, setting);
        const native = this.runLauncher(args, nativeRoot, setting);

        expect(LauncherSuite.routed(args, nativeRoot, setting), "the launcher routes the run to the binary").toBe(true);
        expect(native.status, `the binary declined; stderr: ${native.stderr}`).not.toBe(70);
        expect({ status: native.status, stderr: native.stderr, stdout: native.stdout }).toStrictEqual({ status: node.status, stderr: node.stderr, stdout: node.stdout });

        return native;
    }

    /**
     * The run is Node's: the binary hands it over (alone it exits 70 and prints nothing), and the whole launcher run, with the hand-over
     * allowed, is Node's answer. Returns that answer.
     */
    public expectDelegation(args: string[], setting: Setting = {}): Result {
        const [nodeRoot, nativeRoot] = this.workspaces(setting.files);
        const node = LauncherSuite.runNode(args, nodeRoot, setting);
        // Without `VIS_FALLBACK_ENTRY`, which is what turns a hand-over into the silent exit 70.
        const alone = spawnSync(binary as string, args, { cwd: join(nativeRoot, setting.directory ?? ""), encoding: "utf8", env: Harness.environment(setting.extra, setting.ci ?? true) });

        expect(alone.status, `stdout: ${alone.stdout}`).toBe(70);
        expect(alone.stdout, "a declined run prints nothing").toBe("");
        expect(alone.stderr, "a declined run prints nothing").toBe("");

        const delegated = this.runLauncher(args, nativeRoot, setting, false);

        // A `DEBUG` run prints `process.argv`, which names the entry the process was started with: the launcher's, or `dist/bin.js`.
        const entry = (text: string): string => text.replaceAll(launcher, nodeEntry);

        expect({ status: delegated.status, stderr: entry(delegated.stderr), stdout: entry(delegated.stdout) }).toStrictEqual({ status: node.status, stderr: node.stderr, stdout: node.stdout });

        return delegated;
    }

    /**
     * The launcher itself keeps the run in Node (`routesToNative` says no, and the binary could not tell the run from one it answers): the launcher
     * run is Node's answer. Returns it.
     */
    public expectLauncherStaysInNode(args: string[], setting: Setting = {}): Result {
        const [nodeRoot, nativeRoot] = this.workspaces(setting.files);
        const node = LauncherSuite.runNode(args, nodeRoot, setting);
        const kept = this.runLauncher(args, nativeRoot, setting, false);

        expect(LauncherSuite.routed(args, nativeRoot, setting), "the launcher keeps the run in Node").toBe(false);
        expect({ status: kept.status, stderr: kept.stderr, stdout: kept.stdout }).toStrictEqual({ status: node.status, stderr: node.stderr, stdout: node.stdout });

        return kept;
    }
}
