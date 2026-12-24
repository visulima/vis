#!/usr/bin/env node
/**
 * Captures what the Node CLI (`dist/bin.js`) does for the cases of `native/cli/tests/fixtures/import-split-golden.json`, the
 * mistakes `vis import` and `vis split` report before they start git and the directory a refused `split --remove` leaves behind,
 * and writes it back as each case's `expected`: the exit status, stdout and stderr (the directory of the case as `<BASE>`) and the
 * tree the run ended in (every file and directory but `.git`, with its mode). `native/cli/tests/import_split_golden.rs` runs the
 * native binary on the same cases and compares, so the Node behaviour is pinned without a Node run.
 *
 * Each case runs in a fresh directory under `/tmp`: the workspace in `w` (one commit of its files, unless the case has no
 * repository), the paths a case puts beside it in `base_files` and `dirs_base`, and a changed tree from `dirty`. The git
 * identity, the clock and the configuration are fixed, and the process runs with the umask 022 so the modes are the same
 * everywhere. `import` and `split` merge and commit in a real run, so the cases here stop before git: nothing is imported or
 * split.
 *
 * Usage: node scripts/capture-import-split-golden.mjs            (after `pnpm build`)
 */

import { spawnSync } from "node:child_process";
import { lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const fixturePath = join(packageRoot, "native", "cli", "tests", "fixtures", "import-split-golden.json");
const entry = join(packageRoot, "dist", "bin.js");

const BASE_FILES = {
    "package.json": '{\n  "name": "root",\n  "private": true\n}\n',
    "packages/app/package.json": '{"name":"@s/app"}\n',
    "packages/lib/package.json": '{"name":"lib"}\n',
    "pnpm-lock.yaml": "lockfileVersion: 9\n",
    "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n',
};

/** What the git of a case sees: no user configuration, a fixed identity and clock. */
const GIT_ENVIRONMENT = {
    GIT_AUTHOR_DATE: "2020-01-01T00:00:00Z",
    GIT_AUTHOR_EMAIL: "vis@example.test",
    GIT_AUTHOR_NAME: "vis",
    GIT_COMMITTER_DATE: "2020-01-01T00:00:00Z",
    GIT_COMMITTER_EMAIL: "vis@example.test",
    GIT_COMMITTER_NAME: "vis",
    GIT_CONFIG_GLOBAL: "/dev/null",
    GIT_CONFIG_NOSYSTEM: "1",
};

const write = (directory, files) => {
    for (const [name, content] of Object.entries(files)) {
        mkdirSync(dirname(join(directory, name)), { recursive: true });
        writeFileSync(join(directory, name), content);
    }
};

const git = (cwd, ...args) => {
    const result = spawnSync("git", args, { cwd, encoding: "utf8", env: { ...process.env, ...GIT_ENVIRONMENT } });

    if (result.status !== 0) {
        throw new Error(`git ${args.join(" ")} failed: ${result.stderr}`);
    }
};

const materialise = (testCase) => {
    const base = realpathSync(mkdtempSync("/tmp/vig-"));
    const root = join(base, "w");

    mkdirSync(root);
    write(root, { ...BASE_FILES, ...testCase.files });

    for (const directory of testCase.dirs ?? []) {
        mkdirSync(join(root, directory), { recursive: true });
    }

    if (testCase.git !== false) {
        git(root, "init", "-q", "-b", "main");
        git(root, "add", "-A", "--force");
        git(root, "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "fixture");
    }

    write(root, testCase.dirty ?? {});
    write(base, testCase.base_files ?? {});

    for (const directory of testCase.dirs_base ?? []) {
        mkdirSync(join(base, directory), { recursive: true });
    }

    return { base, root };
};

/** Every file and directory of `base` but the repository, as `kind mode`. */
const tree = (base) => {
    const entries = {};

    for (const entry of readdirSync(base, { recursive: true, withFileTypes: true })) {
        const path = join(entry.parentPath, entry.name);
        const name = relative(base, path);

        if (name.split("/").includes(".git")) {
            continue;
        }

        const stat = lstatSync(path);

        entries[name] = `${stat.isDirectory() ? "dir" : "file"} ${(stat.mode & 0o777).toString(8)}${stat.isFile() ? ` ${readFileSync(path).toString("hex")}` : ""}`;
    }

    return entries;
};

process.umask(0o022);

const fixture = JSON.parse(readFileSync(fixturePath, "utf8"));

for (const testCase of fixture.cases) {
    const { base, root } = materialise(testCase);
    const args = testCase.args.map((argument) => argument.replaceAll("<BASE>", base));
    const result = spawnSync(process.execPath, [entry, testCase.command, ...args], {
        cwd: root,
        encoding: "utf8",
        env: { ...process.env, ...GIT_ENVIRONMENT, CI: "1", HOME: join(base, "h"), VIS_NO_UPDATE_CHECK: "1" },
    });

    testCase.expected = {
        status: result.status,
        stderr: result.stderr.replaceAll(base, "<BASE>"),
        stdout: result.stdout.replaceAll(base, "<BASE>"),
        tree: tree(base),
    };

    rmSync(base, { force: true, recursive: true });
}

writeFileSync(fixturePath, `${JSON.stringify(fixture, undefined, 4)}\n`);
process.stdout.write(`captured ${fixture.cases.length} cases\n`);
