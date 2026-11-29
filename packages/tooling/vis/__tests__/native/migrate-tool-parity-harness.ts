/* eslint-disable vitest/no-standalone-expect -- the helpers are called from the tests that import them */
import { chmodSync, linkSync, lstatSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { expect } from "vitest";

import type { Files, Outcome, Result } from "./workspace-parity-harness";
import { Harness, json, nodeEntry, workspaceFiles } from "./workspace-parity-harness";

/**
 * What the suites of the `vis migrate &lt;tool>` flows (gitleaks, secretlint, sherif, kingfisher) share. Each flow exists twice, the
 * Node handler under `src/commands/migrate/` and the native one under `native/cli/src/migrate/`, and rewrites the user's own
 * files, so the outcome compared is everything a run leaves behind: stdout, stderr, the exit status, every file with its bytes and
 * its permission bits, and the directories. A shape the native side cannot reproduce exactly is handed to Node before anything is
 * printed or written, which {@link ToolSuite.expectDelegation} proves: exit 70 without the Node entry, nothing printed, nothing
 * touched, and the delegated run equal to Node's.
 */

export const fixturePath = (name: string): string => resolve(dirname(fileURLToPath(import.meta.url)), "fixtures", "migrate", name);

/** The text of a fixture copied from this monorepo or written for the suites. */
export const fixture = (name: string): string => readFileSync(fixturePath(name), "utf8");

/** Permission bits to set on files after they are written, in every workspace of a case. */
export interface Setup {
    /** Hard links to make, name to the file it links to, so a writer that replaces the inode can be told from one that rewrites it. */
    links?: Record<string, string>;
    modes?: Record<string, number>;
}

export interface State extends Outcome {
    directories: string[];
    modes: Record<string, number>;
}

const modeOf = (path: string): number => lstatSync(path).mode % 0o1_0000;

export const stateOf = (result: Result, root: string): State => {
    const modes: Record<string, number> = {};
    const directories: string[] = [];

    for (const entry of readdirSync(root, { recursive: true, withFileTypes: true })) {
        const path = join(entry.parentPath, entry.name);

        if (entry.isDirectory()) {
            directories.push(relative(root, path));
        } else if (entry.isFile()) {
            modes[relative(root, path)] = modeOf(path);
        }
    }

    return { ...Harness.outcome(result, root), directories: directories.toSorted(), modes };
};

/** Directories a case made unwritable, to be opened again before the workspaces are removed. */
const locked: string[] = [];

const prepare = (root: string, setup: Setup): void => {
    for (const [name, target] of Object.entries(setup.links ?? {})) {
        linkSync(join(root, target), join(root, name));
    }

    for (const [name, mode] of Object.entries(setup.modes ?? {})) {
        const path = join(root, name);

        chmodSync(path, mode);

        // eslint-disable-next-line no-bitwise -- permission bits
        if (lstatSync(path).isDirectory() && (mode & 0o200) === 0) {
            locked.push(path);
        }
    }
};

/** Makes every directory a case locked writable again. */
export const unlock = (): void => {
    for (const path of locked.splice(0)) {
        chmodSync(path, 0o755);
    }
};

export const isRoot = typeof process.getuid === "function" && process.getuid() === 0;

/** `@visulima/vis/config` resolvable from the workspace, so a config that wraps itself in `defineConfig` loads in Node. */
export const VIS_CONFIG_MODULE: Files = {
    "node_modules/@visulima/vis/config.mjs": "export const defineConfig = (config) => config;\n",
    "node_modules/@visulima/vis/package.json": json({ exports: { "./config": "./config.mjs" }, name: "@visulima/vis", type: "module", version: "0.0.0" }),
};

/** A workspace whose root `package.json` is `manifest` (a name and the private flag come first). */
export const workspace = (extra: Files = {}, manifest: Record<string, unknown> = {}): Files => workspaceFiles(extra, manifest);

/** The same with a `package.json` written verbatim. */
export const rawManifest = (text: string, extra: Files = {}): Files => workspaceFiles({ ...extra, "package.json": text });

/** The runners of one flow's suite. */
export class ToolSuite {
    public readonly harness: Harness;

    public constructor(tool: string) {
        this.harness = new Harness(["migrate", tool]);
    }

    /** Both sides on identical workspaces; the native one must answer, and everything must match. */
    public expectParity(files: Files, args: string[], setup: Setup = {}, extra: Record<string, string> = {}): State {
        const [nodeRoot, nativeRoot] = this.harness.pair(files);

        prepare(nodeRoot, setup);
        prepare(nativeRoot, setup);

        const node = this.harness.runNode(args, nodeRoot, extra);
        const native = this.harness.runNative(args, nativeRoot, extra);

        expect(native.status, `native stderr: ${native.stderr}`).not.toBe(70);
        expect(stateOf(native, nativeRoot)).toStrictEqual(stateOf(node, nodeRoot));

        return stateOf(native, nativeRoot);
    }

    /** The native side declines (exit 70, nothing printed, nothing touched) and the delegated run matches Node. */
    public expectDelegation(files: Files, args: string[], setup: Setup = {}, extra: Record<string, string> = {}, ci = true): State {
        const [nodeRoot, nativeRoot] = this.harness.pair(files);
        const probe = this.harness.materialize("native", files);

        for (const root of [nodeRoot, nativeRoot, probe]) {
            prepare(root, setup);
        }

        const node = this.harness.runNode(args, nodeRoot, extra, ci);
        const before = stateOf({ status: 0, stderr: "", stdout: "" }, probe);
        const declined = this.harness.runNative(args, probe, extra, ci);

        expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
        expect(declined.stdout, "a declined run prints nothing").toBe("");
        expect(stateOf({ status: 0, stderr: "", stdout: "" }, probe), "a declined run must not touch the files").toStrictEqual(before);

        const native = this.harness.runNative(args, nativeRoot, { ...extra, VIS_FALLBACK_ENTRY: nodeEntry, VIS_NODE: process.execPath }, ci);

        expect(stateOf(native, nativeRoot)).toStrictEqual(stateOf(node, nodeRoot));

        return stateOf(native, nativeRoot);
    }
}
