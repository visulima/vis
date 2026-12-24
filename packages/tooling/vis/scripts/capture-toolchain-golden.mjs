#!/usr/bin/env node
/**
 * Captures what the Node CLI (`dist/bin.js`) does for the `vis toolchain status|install|use` cases of
 * `native/cli/tests/fixtures/toolchain-golden.json`, and writes it back as each case's `expected`: the exit status, stdout and
 * stderr (the clock of pail's header masked as `HH:MM:SS`, the workspace as `<ROOT>`) and the files a case names in `files_after`.
 * `native/cli/tests/toolchain_golden.rs` runs the native binary on the same cases and compares, so the Node behaviour is pinned
 * without a Node run.
 *
 * Each case runs in a fresh workspace under `/tmp` with a `PATH` that holds only the stubs of the case: a tool prints the version
 * its entry of `tools` names, a manager answers `--version` and records any other call (its arguments) in `.calls` of the working
 * directory and ends with its entry of `managers`. Nothing is downloaded: the managers are stubs, and what a real one does on a
 * failure (an offline run, a checksum mismatch, a lock held elsewhere, a read-only home) is its exit status.
 *
 * Usage: node scripts/capture-toolchain-golden.mjs            (after `pnpm build`)
 */

import { spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const fixturePath = join(packageRoot, "native", "cli", "tests", "fixtures", "toolchain-golden.json");
const entry = join(packageRoot, "dist", "bin.js");

const BASE = {
    "package.json": '{\n  "name": "root",\n  "private": true\n}\n',
    "pnpm-lock.yaml": "lockfileVersion: 9\n",
    "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n',
};

const tool = (version) => `#!/bin/sh\necho ${version}\n`;
const manager = (status) => `#!/bin/sh\ncase "$1" in\n  --version) echo 1.2.3; exit 0 ;;\nesac\necho "$@" >> .calls\nexit ${status}\n`;

/** The workspace and the stub directory of a case, under a path of the same length everywhere. */
const materialise = (testCase) => {
    const base = realpathSync(mkdtempSync("/tmp/vtg-"));
    const root = join(base, "w");
    const stubs = join(base, "s");

    mkdirSync(root);
    mkdirSync(stubs);

    for (const [name, content] of Object.entries({ ...BASE, ...testCase.files })) {
        mkdirSync(dirname(join(root, name)), { recursive: true });
        writeFileSync(join(root, name), content);
    }

    for (const [name, version] of Object.entries(testCase.tools ?? {})) {
        writeFileSync(join(stubs, name), tool(version));
        chmodSync(join(stubs, name), 0o755);
    }

    for (const [name, status] of Object.entries(testCase.managers ?? {})) {
        writeFileSync(join(stubs, name), manager(status));
        chmodSync(join(stubs, name), 0o755);
    }

    return { base, root, stubs };
};

const mask = (text, base) => text.replaceAll(base, "<ROOT>").replaceAll(/\d{2}:\d{2}:\d{2}/g, "HH:MM:SS");

const fixture = JSON.parse(readFileSync(fixturePath, "utf8"));

for (const testCase of fixture.cases) {
    const { base, root, stubs } = materialise(testCase);
    const result = spawnSync(process.execPath, [entry, "toolchain", ...testCase.args], {
        cwd: join(root, testCase.directory ?? ""),
        encoding: "utf8",
        env: { CI: "1", HOME: join(base, "h"), PATH: stubs, VIS_NO_UPDATE_CHECK: "1", ...testCase.env },
    });
    const files = {};

    for (const name of testCase.files_after ?? []) {
        try {
            files[name] = mask(readFileSync(join(root, name), "utf8"), base);
        } catch {
            files[name] = null;
        }
    }

    testCase.expected = { files, status: result.status, stderr: mask(result.stderr, base), stdout: mask(result.stdout, base) };

    rmSync(base, { force: true, recursive: true });
}

writeFileSync(fixturePath, `${JSON.stringify(fixture, undefined, 4)}\n`);
process.stdout.write(`captured ${fixture.cases.length} cases\n`);
