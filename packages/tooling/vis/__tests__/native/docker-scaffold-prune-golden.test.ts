import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import { LOCKFILES } from "../../scripts/docker-scaffold-prune-corpus";
import { nodeEntry } from "./workspace-parity-harness";

/**
 * The whole-run golden of `vis docker scaffold` with the lockfile pruned: `native/cli/tests/fixtures/docker-scaffold-golden.json`
 * holds the workspaces below and what the built Node CLI did for each: the exit status, both streams (the path of the workspace masked) and the files it wrote. `native/cli/tests/docker_scaffold_golden.rs` runs the native binary on the same workspaces with
 * no Node at hand: a case marked `native` must end as the capture did, and any other must be handed to Node before the binary
 * prints or writes a thing. This file records the captures again and fails when the committed file differs:
 * `VIS_UPDATE_SCAFFOLD_GOLDEN=1 pnpm exec vitest run __tests__/native/docker-scaffold-prune-golden.test.ts`.
 */

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const goldenPath = join(root, "native", "cli", "tests", "fixtures", "docker-scaffold-golden.json");

const json = (value: unknown): string => `${JSON.stringify(value, null, 2)}\n`;

/** `app` uses `lib`, `lib` has `util` as a development dependency, nothing reaches `other`; `web` and `p` are the importers of the other lockfiles. */
const PROJECTS: Record<string, string> = {
    "apps/web/package.json": json({ dependencies: { next: "^14.2.0", react: "^18.3.0" }, name: "web" }),
    "package.json": json({ name: "root", private: true }),
    "packages/app/package.json": json({ dependencies: { lib: "workspace:*", react: "^18.3.0" }, name: "app" }),
    "packages/app/src/index.ts": "export {};\n",
    "packages/lib/package.json": json({ devDependencies: { util: "workspace:*" }, name: "lib" }),
    "packages/other/package.json": json({ name: "other" }),
    "packages/p/package.json": json({ dependencies: { a: "^1.0.0" }, name: "p" }),
    "packages/util/package.json": json({ name: "util" }),
    "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n  - "apps/*"\n',
};

/** The files a run may write that the capture records. */
const WRITTEN = [".vis/docker/workspace/pnpm-lock.yaml", ".vis/docker/workspace/yarn.lock", ".vis/docker/vis-docker-manifest.json", "ctx/workspace/pnpm-lock.yaml", ".vis/docker/sources/packages/app/src/index.ts"];

interface Case {
    args: string[];
    expected?: { files: Record<string, string | null>; status: number; stderr: string; stdout: string };
    files: Record<string, string>;
    name: string;
    native: boolean;
}

const COMMENTED = `# written by hand\n${LOCKFILES.workspace}`;

const input: Omit<Case, "expected">[] = [
    { args: ["--focus=app"], files: {}, name: "the lockfile of a bare workspace", native: true },
    { args: ["--focus=app"], files: { "pnpm-lock.yaml": LOCKFILES.workspace }, name: "app and what it reaches", native: true },
    { args: ["--focus=lib"], files: { "pnpm-lock.yaml": LOCKFILES.workspace }, name: "lib, whose development dependency has no importer", native: true },
    { args: ["--focus=other"], files: { "pnpm-lock.yaml": LOCKFILES.workspace }, name: "other", native: true },
    { args: ["--focus=util"], files: { "pnpm-lock.yaml": LOCKFILES.workspace }, name: "util, which the lockfile does not know", native: true },
    { args: ["--focus=app,other", "--out=ctx", "--include-sources"], files: { "pnpm-lock.yaml": LOCKFILES.workspace }, name: "two focus projects, sources and an output directory", native: true },
    { args: ["--focus=app", "--no-prune-lockfile"], files: { "pnpm-lock.yaml": LOCKFILES.workspace }, name: "the same lockfile copied as it is", native: true },
    { args: ["--focus=web"], files: { "pnpm-lock.yaml": LOCKFILES.peers }, name: "peer suffixes, aliases, a git resolution and platform lists", native: true },
    { args: ["--focus=app"], files: { "pnpm-lock.yaml": LOCKFILES.single }, name: "a lockfile of one package", native: true },
    { args: ["--focus=p"], files: { "pnpm-lock.yaml": LOCKFILES.v6 }, name: "version 6.0", native: true },
    { args: ["--focus=p"], files: { "pnpm-lock.yaml": LOCKFILES.v5 }, name: "version 5.4", native: true },
    { args: ["--focus=web"], files: { "pnpm-lock.yaml": LOCKFILES.long }, name: "explicit keys of more than 1024 characters", native: true },
    { args: ["--focus=app"], files: { ".vis/docker/workspace/pnpm-lock.yaml": "old\n", ".vis/docker/workspace/yarn.lock": "old\n", "pnpm-lock.yaml": LOCKFILES.workspace }, name: "what an earlier scaffold left is replaced", native: true },
    { args: ["--focus=app"], files: { "pnpm-lock.yaml": COMMENTED }, name: "a comment in the lockfile", native: false },
    { args: ["--focus=app"], files: { ".vis/docker/sources/packages/app/src/index.ts": "old\n", ".vis/docker/vis-docker-manifest.json": "old\n", ".vis/docker/workspace/pnpm-lock.yaml": "old\n", "pnpm-lock.yaml": COMMENTED }, name: "an earlier scaffold stays where the lockfile is Node's", native: false },
    { args: ["--focus=app"], files: { "pnpm-lock.yaml": `---\n${LOCKFILES.workspace}\n---\n${LOCKFILES.workspace}` }, name: "a lockfile of two documents", native: false },
    { args: ["--focus=app"], files: { "pnpm-lock.yaml": "lockfileVersion: '9.0\n" }, name: "a lockfile that is not YAML", native: false },
    { args: ["--focus=app"], files: { "pnpm-lock.yaml": LOCKFILES.workspace, "yarn.lock": "# yarn lockfile v1\n" }, name: "a second lockfile", native: false },
    { args: ["--focus=app", "--prune-lockfile"], files: { "pnpm-lock.yaml": LOCKFILES.workspace }, name: "pruning asked for", native: false },
];

const mask = (text: string, base: string): string => text.replaceAll(base, "<ROOT>");

const capture = (item: Omit<Case, "expected">): Case => {
    const base = realpathSync(mkdtempSync("/tmp/vsg-"));
    const workspace = join(base, "w");

    try {
        mkdirSync(workspace);

        for (const [name, content] of Object.entries({ "pnpm-lock.yaml": "lockfileVersion: 9\n", ...PROJECTS, ...item.files })) {
            mkdirSync(dirname(join(workspace, name)), { recursive: true });
            writeFileSync(join(workspace, name), content);
        }

        const result = spawnSync(process.execPath, [nodeEntry, "docker", "scaffold", ...item.args], {
            cwd: workspace,
            encoding: "utf8",
            env: { CI: "1", HOME: join(base, "h"), PATH: "", VIS_NO_UPDATE_CHECK: "1" },
        });
        const files: Record<string, string | null> = {};

        for (const name of WRITTEN) {
            files[name] = existsSync(join(workspace, name)) ? mask(readFileSync(join(workspace, name), "utf8"), base) : null;
        }

        return { ...item, expected: { files, status: result.status ?? -1, stderr: mask(result.stderr, base), stdout: mask(result.stdout, base) } };
    } finally {
        rmSync(base, { force: true, recursive: true });
    }
};

describe.skipIf(!existsSync(nodeEntry))("the whole-run golden of `vis docker scaffold` with the lockfile pruned", () => {
    it("has distinct case names", () => {
        expect.hasAssertions();
        expect(new Set(input.map((item) => item.name)).size).toBe(input.length);
    });

    it.runIf(process.env["VIS_UPDATE_SCAFFOLD_GOLDEN"] === "1")("regenerates the file when asked to", () => {
        expect.hasAssertions();

        writeFileSync(goldenPath, json({ cases: input.map((item) => capture(item)), workspace: PROJECTS, written: WRITTEN }));

        expect(existsSync(goldenPath)).toBe(true);
    }, 600_000);

    it("matches what the Node CLI does today", () => {
        expect.hasAssertions();

        const committed = JSON.parse(readFileSync(goldenPath, "utf8")) as { cases: Case[]; workspace: Record<string, string>; written: string[] };

        expect(committed.workspace).toStrictEqual(PROJECTS);
        expect(committed.written).toStrictEqual(WRITTEN);

        for (const [index, item] of input.entries()) {
            expect(capture(item), item.name).toStrictEqual(committed.cases[index]);
        }

        expect(committed.cases).toHaveLength(input.length);
    }, 600_000);
});
