import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";

import { join } from "@visulima/path";

/** Git exports these into a hook's environment; they would point the temp repos at the wrong place. */
const GIT_ENV_VARS = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_COMMON_DIR", "GIT_NAMESPACE", "GIT_PREFIX", "GIT_CEILING_DIRECTORIES"] as const;

export const git = (args: string[], cwd: string): string => execFileSync("git", args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();

/** Strips the git hook environment and returns a function that puts it back. */
export const isolateGitEnvironment = (): (() => void) => {
    const saved: Record<string, string | undefined> = {};

    for (const key of GIT_ENV_VARS) {
        saved[key] = process.env[key];
        Reflect.deleteProperty(process.env, key);
    }

    return () => {
        for (const key of GIT_ENV_VARS) {
            if (saved[key] === undefined) {
                Reflect.deleteProperty(process.env, key);
            } else {
                process.env[key] = saved[key];
            }
        }
    };
};

/** A temp git repo with one commit of `a.txt` and `b.txt`, both then modified and staged. */
export const createRepoWithStagedFiles = (): string => {
    // eslint-disable-next-line sonarjs/pseudo-random -- temp-dir suffix in tests, not security-sensitive
    const directory = join(tmpdir(), `vis-staged-kill-tree-${process.pid}-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`);

    mkdirSync(directory, { recursive: true });

    const root = realpathSync.native(directory);

    git(["init", "-q", "-b", "main"], root);
    git(["config", "user.email", "test@example.com"], root);
    git(["config", "user.name", "Vis Test"], root);
    git(["config", "commit.gpgsign", "false"], root);
    git(["config", "core.autocrlf", "false"], root);

    writeFileSync(join(root, "a.txt"), "seed\n");
    writeFileSync(join(root, "b.txt"), "seed\n");
    git(["add", "a.txt", "b.txt"], root);
    git(["commit", "-q", "-m", "chore: init"], root);

    writeFileSync(join(root, "a.txt"), "touched\n");
    writeFileSync(join(root, "b.txt"), "touched\n");
    git(["add", "a.txt", "b.txt"], root);

    return root;
};

export const quote = (value: string): string => `"${value.replaceAll("\\", String.raw`\\`).replaceAll("\"", String.raw`\"`)}"`;

export const sleep = async (ms: number): Promise<void> =>
    new Promise((resolve) => {
        setTimeout(resolve, ms);
    });

export const waitFor = async (predicate: () => boolean, timeoutMs = 5000): Promise<void> => {
    const deadline = Date.now() + timeoutMs;

    while (Date.now() < deadline) {
        if (predicate()) {
            return;
        }

        await sleep(20);
    }

    throw new Error("Timed out waiting for condition.");
};

export const isAlive = (pid: number): boolean => {
    try {
        process.kill(pid, 0);

        return true;
    } catch {
        return false;
    }
};

export const readPid = (file: string): number => Number(readFileSync(file, "utf8"));

/**
 * The task under test: `leader.mjs DIR MODE` starts a grandchild (a plain, non-detached child, as a package-manager
 * wrapper or `sh -c` would) and writes `leader.pid` / `grandchild.pid` into `DIR`. Modes:
 *
 * - `wait`: stays running until it is killed.
 * - `stubborn`: leader and grandchild ignore SIGTERM and SIGINT, and record a SIGTERM they received in `sigterm.txt`.
 * - `leave-ok` / `leave-fail`: exits 0 / 1 right after starting the grandchild, which keeps running.
 * - `leave-writer`: exits 1 and leaves a grandchild that keeps overwriting `a.txt` in the repo.
 *
 * A leader that is killed by SIGINT records it in `signal.txt` first, which shows what was forwarded to it.
 */
export const writeTaskScripts = (root: string): { fail: string; leader: string } => {
    const leader = join(root, "leader.mjs");
    const fail = join(root, "fail-after.mjs");

    writeFileSync(
        leader,
        [
            "import { spawn } from \"node:child_process\";",
            "import { existsSync, writeFileSync } from \"node:fs\";",
            "import { join } from \"node:path\";",
            "",
            "const [, , dir, mode, repo] = process.argv;",
            "const stubborn = mode === \"stubborn\";",
            "",
            "const ready = `require('fs').writeFileSync(${JSON.stringify(join(dir, 'grandchild.ready'))}, '1');`;",
            "",
            "const grandchildSource = mode === \"leave-writer\"",
            "  ? `${ready} setInterval(() => require('fs').writeFileSync(${JSON.stringify(join(repo, 'a.txt'))}, 'garbage\\\\n'), 20)`",
            "  : stubborn",
            "    ? `process.on('SIGTERM', () => {}); process.on('SIGINT', () => {}); ${ready} setInterval(() => {}, 1000)`",
            "    : `${ready} setInterval(() => {}, 1000)`;",
            "",
            "const grandchild = spawn(process.execPath, [\"-e\", grandchildSource], { stdio: \"ignore\" });",
            "",
            "writeFileSync(join(dir, \"grandchild.pid\"), String(grandchild.pid));",
            "writeFileSync(join(dir, \"leader.pid\"), String(process.pid));",
            "",
            "if (mode === \"leave-ok\" || mode === \"leave-fail\" || mode === \"leave-writer\") {",
            "  grandchild.unref();",
            "",
            "  // Leave only once the grandchild is up, so it is a real survivor of its leader.",
            "  const wait = setInterval(() => {",
            "    if (existsSync(join(dir, \"grandchild.ready\"))) {",
            "      process.exit(mode === \"leave-ok\" ? 0 : 1);",
            "    }",
            "  }, 10);",
            "",
            "  wait.ref();",
            "} else {",
            "  setInterval(() => {}, 1000);",
            "}",
            "",
            "process.on(\"SIGTERM\", () => {",
            "  writeFileSync(join(dir, \"sigterm.txt\"), \"SIGTERM\");",
            "",
            "  if (!stubborn) {",
            "    process.exit(0);",
            "  }",
            "});",
            "process.on(\"SIGHUP\", () => {",
            "  writeFileSync(join(dir, \"signal.txt\"), \"SIGHUP\");",
            "  process.exit(0);",
            "});",
            "process.on(\"SIGINT\", () => {",
            "  writeFileSync(join(dir, \"signal.txt\"), \"SIGINT\");",
            "",
            "  if (!stubborn) {",
            "    process.exit(0);",
            "  }",
            "});",
        ].join("\n"),
    );

    // Fails once the leader of the other task has started its grandchild.
    writeFileSync(
        fail,
        [
            "import { existsSync } from \"node:fs\";",
            "",
            "const [, , marker] = process.argv;",
            "",
            "const timer = setInterval(() => {",
            "  if (existsSync(marker)) {",
            "    process.exit(1);",
            "  }",
            "}, 10);",
            "",
            "setTimeout(() => clearInterval(timer), 10000);",
        ].join("\n"),
    );

    return { fail, leader };
};

/** The command line that runs the leader script in `dir` with the given mode. */
export const leaderCommand = (leader: string, dir: string, mode: string, repo: string): string =>
    `${quote(process.execPath)} ${quote(leader)} ${quote(dir)} ${mode} ${quote(repo)}`;

export const failAfterCommand = (fail: string, marker: string): string => `${quote(process.execPath)} ${quote(fail)} ${quote(marker)}`;
