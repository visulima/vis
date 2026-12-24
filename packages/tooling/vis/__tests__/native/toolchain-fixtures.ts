import { spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { expect } from "vitest";

import type { DestructiveSuite, Fixture } from "./destructive-parity-harness";
import { normalized, snapshot } from "./destructive-parity-harness";
import { binary, Harness, nodeEntry } from "./workspace-parity-harness";

/**
 * The stubs and workspaces the `vis toolchain` parity suites (`toolchain-status-parity.test.ts`, `toolchain-use-parity.test.ts`,
 * `toolchain-install-parity.test.ts`) run both sides on. `PATH` is never the machine's: every case gets stub directories, so the tools
 * and managers that are found, and the paths that are printed, do not depend on what is installed.
 *
 * A stub manager answers `--version` the way the real ones do and records every other call (its arguments, one line each)
 * in `.calls` of the directory it is run from, which is the workspace root: the log is part of the tree both sides compare,
 * so a run that started a manager with other arguments, in another place or not at all shows as a difference.
 */

/** A file of a stub directory: a script that runs, a file that does not, a directory, a link. */
export type Stub = { dir: true } | { link: string } | { mode: number; text: string } | string;

export class StubDirectories {
    private root = "";

    private counter = 0;

    public setup(): void {
        this.root = mkdtempSync(join(tmpdir(), "vis-toolchain-stubs-"));
        this.counter = 0;
    }

    public teardown(): void {
        rmSync(this.root, { force: true, recursive: true });
    }

    /** A fresh directory holding `files`. A string is a script that is made executable. */
    public directory(files: Record<string, Stub> = {}): string {
        this.counter += 1;

        const directory = join(this.root, String(this.counter));

        mkdirSync(directory);

        for (const [name, stub] of Object.entries(files)) {
            const path = join(directory, name);

            if (typeof stub === "string") {
                writeFileSync(path, stub);
                chmodSync(path, 0o755);
            } else if ("dir" in stub) {
                mkdirSync(path);
            } else if ("link" in stub) {
                symlinkSync(stub.link, path);
            } else {
                writeFileSync(path, stub.text);
                chmodSync(path, stub.mode);
            }
        }

        return directory;
    }
}

/** A tool that answers `--version`. */
export const tool = (version = "1.2.3"): string => `#!/bin/sh\necho ${version}\n`;

/**
 * A manager that answers `--version` (and records the probe in `.probes`, so a run that did not ask it, or asked it in another place,
 * shows as a difference), and for any other call records its arguments in `.calls` and ends with `status`; `extra` runs first (to make
 * noise, to write a file the way a real manager does) and may use `"$@"`.
 */
export const recording = (status = 0, extra = ""): string =>
    `#!/bin/sh\ncase "$1" in\n  --version) echo "$@" >> .probes; echo 1.2.3; exit 0 ;;\nesac\n${extra}\necho "$@" >> .calls\nexit ${status}\n`;

/** The environment that puts the directories on `PATH`, in the order given. */
export const onPath = (...directories: string[]): Record<string, string> => {
    return { PATH: directories.join(":") };
};

export const pkg = (manifest: Record<string, unknown> = {}): string => `${JSON.stringify({ name: "root", private: true, ...manifest }, null, 2)}\n`;

export const config = (toolchain: string): Record<string, string> => {
    return { "vis.config.ts": `export default { toolchain: ${toolchain} };\n` };
};

export const workspace = (files: Record<string, string> = {}): Fixture => {
    return { workspace: files };
};

/** The colour environments (of `colour-environments.ts`) in which pail, and so Node, prints no colour: the output is plain, and the binary answers. */
export const PLAIN_COLOUR_ENVIRONMENTS = new Set([
    '{"CLICOLOR_FORCE":"1"}',
    '{"COLORTERM":"truecolor"}',
    '{"FORCE_COLOR":"0"}',
    '{"FORCE_COLOR":"false","GITHUB_ACTIONS":"true"}',
    '{"GITHUB_ACTIONS":"true","NO_COLOR":"1"}',
    '{"GITHUB_ACTIONS":"true","TERM":"dumb"}',
    '{"TERM":"xterm-256color"}',
    '{"TERM_PROGRAM":"vscode"}',
]);

/**
 * Both sides run through `sh -c '&lt;prelude> "$@" 2>&amp;1'`, so stdout and stderr end in one pipe, in the order the process wrote them, and
 * a signal the prelude ignores (`trap '' INT`) is ignored by the process it starts. The merged output, the exit status and the tree
 * must be the same; the native side must have answered.
 */
export const expectMergedParity = (suite: DestructiveSuite, fixture: Fixture, words: string[], extra: Record<string, string> = {}, prelude = ""): { output: string; status: number | null } => {
    const { native, node } = suite.sides(fixture);
    const run = (side: typeof node, command: string[]): { output: string; status: number | null } => {
        const result = spawnSync("/bin/sh", ["-c", `${prelude}\n"$@" 2>&1`, "sh", ...command], { cwd: side.workspace, encoding: "utf8", env: { ...Harness.environment(extra), HOME: side.home } });

        return { output: normalized({ status: result.status, stderr: "", stdout: result.stdout }, side).stdout, status: result.status };
    };
    const nodeResult = run(node, [process.execPath, nodeEntry, "toolchain", ...words]);
    const nativeResult = run(native, [binary as string, "toolchain", ...words]);

    expect(nativeResult.status, nativeResult.output).not.toBe(70);
    expect(nativeResult).toStrictEqual(nodeResult);
    expect(snapshot(native)).toStrictEqual(snapshot(node));

    return nativeResult;
};
