import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import { nodeEntry } from "./workspace-parity-harness";

/**
 * The golden of the commands the native binary answers outside CI (plan 025, decision 1b): `native/cli/tests/fixtures/non-ci-golden.json`
 * holds the workspaces below and what the built Node CLI did for each with `CI` unset, stdin and both output streams not a terminal: the
 * exit status, both streams (the workspace path and the clock of a pail line masked) and the files a run may write.
 * `native/cli/tests/non_ci_golden.rs` runs the native binary on the same workspaces with no Node at hand: a case marked `native` must end
 * as the capture did, but for the one warning Node prints outside CI for a root with no config (`FIRST_RUN_WARNING` there), which the
 * binary leaves out; any other case must be handed to Node before the binary prints or writes a thing. This file records the captures again
 * and fails when the committed file differs: `VIS_UPDATE_NON_CI_GOLDEN=1 pnpm exec vitest run __tests__/native/non-ci-golden.test.ts`.
 */

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const goldenPath = join(root, "native", "cli", "tests", "fixtures", "non-ci-golden.json");

const json = (value: unknown): string => `${JSON.stringify(value, null, 2)}\n`;

/** A pnpm workspace root; a case's `files` come on top. */
const WORKSPACE: Record<string, string> = {
    "package.json": json({ name: "root", private: true }),
    "pnpm-lock.yaml": "lockfileVersion: 9\n",
    "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n',
};

const IMPLODE_HOME: Record<string, string> = {
    ".bashrc": "alias a=b\r\nexport PATH=$HOME/.vis/bin:$PATH\r\n",
    ".vis/bin/vis": "x",
    ".zshrc": 'export A=1\nexport PATH="$HOME/.vis/bin:$PATH"\nexport B=2\n',
};

interface Case {
    args: string[];
    env?: Record<string, string>;
    expected?: { files: Record<string, string | null>; status: number; stderr: string; stdout: string };
    files: Record<string, string>;
    /** Files of the home directory (`~/.vis`, the shell profiles). */
    home?: Record<string, string>;
    name: string;
    /** What the binary does with the case: answer it, or hand it to Node. */
    native: boolean;
    /** The files whose content after the run the capture records; a name that starts with `~/` is in the home directory. */
    written?: string[];
}

const input: Omit<Case, "expected">[] = [
    { args: ["ignore"], files: {}, name: "ignore: the preview of a root with no config", native: true },
    { args: ["ignore", "--json"], files: {}, name: "ignore: the JSON of a root with no config", native: true },
    { args: ["ignore", "--target", "npm", "--write"], files: { ".npmignore": "dist\n" }, name: "ignore: a write into an existing file", native: true, written: [".npmignore"] },
    { args: ["ignore"], env: { FORCE_COLOR: "1" }, files: {}, name: "ignore: the dimmed hint when colour is forced", native: true },
    { args: ["ignore", "--target=bogus"], files: {}, name: "ignore: a target only Node judges", native: false, written: [".dockerignore"] },
    { args: ["hook", "list"], files: {}, name: "hook list: no hooks directory", native: true },
    { args: ["hook", "list"], files: { ".vis/hooks/pre-commit": "#!/bin/sh\n# lint: Lint files\nnpx eslint .\n", ".vis/hooks/pre-push": "#!/bin/sh\nnpm test\n" }, name: "hook list: two stages", native: true },
    { args: ["hook", "list", "--hooks-dir", "hooks"], files: { "hooks/commit-msg": "#!/bin/sh\necho check\n" }, name: "hook list: another hooks directory", native: true },
    { args: ["hook", "list", "--frobnicate"], files: {}, name: "hook list: an option it does not declare", native: true },
    { args: ["hook", "uninstall"], files: {}, name: "hook uninstall: no custom hooks path", native: true },
    { args: ["replay"], files: {}, name: "replay: no run recorded", native: true },
    { args: ["replay", "--format", "json"], files: {}, name: "replay: no run recorded, as JSON", native: true },
    { args: ["replay", "--list"], files: {}, name: "replay: the list of no runs", native: true },
    { args: ["replay", "--task", "app:build"], files: {}, name: "replay: a task of no run", native: true },
    { args: ["replay", "--frobnicate"], files: {}, name: "replay: an option it does not declare", native: true },
    { args: ["cache", "list"], files: {}, name: "cache list: no cache directory (a pail block the binary leaves to Node)", native: false },
    { args: ["cache", "list", "--format", "json"], files: {}, name: "cache list: no cache directory, as JSON", native: true },
    { args: ["cache", "size"], files: {}, name: "cache size: no cache directory (a pail block the binary leaves to Node)", native: false },
    { args: ["cache", "clean", "--dry-run"], files: {}, name: "cache clean: a preview with nothing to clean", native: true },
    { args: ["cache", "clean", "--type", "task"], files: {}, name: "cache clean: no task cache", native: true },
    { args: ["cache", "prune"], files: {}, name: "cache prune: no cache directory", native: true },
    { args: ["cache", "hash", "app:build"], files: {}, name: "cache hash: no run recorded", native: true },
    { args: ["cache", "hash", "app:build", "--format", "json"], files: {}, name: "cache hash: no run recorded, as JSON", native: true },
    { args: ["cache", "why", "app:build"], files: {}, name: "cache why: no run recorded", native: true },
    { args: ["cache", "verify", "app:build"], files: {}, name: "cache verify: no cached entry", native: true },
    { args: ["cache", "clean", "--frobnicate"], files: {}, name: "cache clean: an option it does not declare", native: true },
    { args: ["implode"], files: {}, name: "implode: nothing installed", native: true },
    { args: ["implode", "--yes"], files: {}, name: "implode: nothing installed, with --yes", native: true },
    { args: ["implode", "--yes"], files: {}, home: IMPLODE_HOME, name: "implode: ~/.vis removed and a profile cleaned", native: true, written: ["~/.vis/bin/vis", "~/.zshrc", "~/.bashrc"] },
    { args: ["implode", "--frobnicate"], files: {}, home: IMPLODE_HOME, name: "implode: an option it does not declare", native: true, written: ["~/.vis/bin/vis", "~/.zshrc"] },
    { args: ["implode"], files: {}, home: IMPLODE_HOME, name: "implode: no flag, where Node asks (and fails without a terminal)", native: false, written: ["~/.vis/bin/vis", "~/.zshrc"] },
    { args: ["check"], files: {}, name: "check: a workspace with no dependencies", native: true },
    { args: ["check", "--format", "json"], files: {}, name: "check: no dependencies, as JSON", native: true },
    { args: ["check", "--format", "minimal", "--no-security"], files: {}, name: "check: no dependencies, minimal, no OSV query", native: true },
    { args: ["outdated"], files: {}, name: "check: the alias outdated", native: true },
    { args: ["c", "--exit-code"], files: {}, name: "check: the alias c, with --exit-code", native: true },
    { args: ["check"], files: { "vis.config.ts": 'export default { logger: { level: "info" } };\n' }, name: "check: a root with a config, where Node prints nothing of its own", native: true },
    { args: ["check", "--frobnicate"], files: {}, name: "check: an option it does not declare", native: false },
];

const mask = (text: string, base: string): string => text.replaceAll(base, "<ROOT>").replaceAll(/\b\d{2}:\d{2}:\d{2}\b/g, "<TIME>");

const capture = (item: Omit<Case, "expected">): Case => {
    const base = realpathSync(mkdtempSync("/tmp/vng-"));
    const workspace = join(base, "w");

    try {
        mkdirSync(workspace);
        mkdirSync(join(base, "h"));

        for (const [name, content] of Object.entries(item.home ?? {})) {
            mkdirSync(dirname(join(base, "h", name)), { recursive: true });
            writeFileSync(join(base, "h", name), content);
        }

        for (const [name, content] of Object.entries({ ...WORKSPACE, ...item.files })) {
            mkdirSync(dirname(join(workspace, name)), { recursive: true });
            writeFileSync(join(workspace, name), content);
        }

        const result = spawnSync(process.execPath, [nodeEntry, ...item.args], {
            cwd: workspace,
            encoding: "utf8",
            // A terminal size, so a pail line wraps the same whatever the length of the workspace path (`/tmp` on one system, `/private/tmp` on another).
            env: { COLUMNS: "200", HOME: join(base, "h"), LINES: "50", PATH: process.env["PATH"] ?? "", VIS_NO_UPDATE_CHECK: "1", ...item.env },
        });
        const files: Record<string, string | null> = {};

        for (const name of item.written ?? []) {
            const path = name.startsWith("~/") ? join(base, "h", name.slice(2)) : join(workspace, name);

            files[name] = existsSync(path) ? mask(readFileSync(path, "utf8"), base) : null;
        }

        // A run the binary hands to Node prints Node's output, which is not the binary's to match (and a stack trace names the checkout and the
        // hashed chunks of the build), so only its status and files are recorded.
        const streams = item.native ? { stderr: mask(result.stderr, base), stdout: mask(result.stdout, base) } : { stderr: "", stdout: "" };

        return { ...item, expected: { files, status: result.status ?? -1, ...streams } };
    } finally {
        rmSync(base, { force: true, recursive: true });
    }
};

describe.skipIf(!existsSync(nodeEntry) || process.platform === "win32")("the outside-CI golden", () => {
    it.runIf(process.env["VIS_UPDATE_NON_CI_GOLDEN"] === "1")("regenerates the file when asked to", () => {
        expect.assertions(1);

        writeFileSync(goldenPath, json({ cases: input.map((item) => capture(item)), workspace: WORKSPACE }));

        expect(existsSync(goldenPath)).toBe(true);
    }, 600_000);

    it.skipIf(process.env["VIS_UPDATE_NON_CI_GOLDEN"] === "1")("matches what the built Node CLI prints now", () => {
        expect.assertions(1);

        const committed = JSON.parse(readFileSync(goldenPath, "utf8")) as { cases: Case[] };

        expect(committed.cases).toStrictEqual(input.map((item) => capture(item)));
    }, 600_000);
});
