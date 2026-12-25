import { execFileSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";

import { join } from "@visulima/path";
import { vi } from "vitest";

import { runStaged } from "../../../src/staged";

/** Git exports these into a hook's environment; they would point every temp-repo command at the outer checkout. */
const GIT_ENV_VARS = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_COMMON_DIR", "GIT_NAMESPACE", "GIT_PREFIX", "GIT_CEILING_DIRECTORIES"] as const;

/** What a user can see of a repository: the index, `git status`, and the bytes of every file but `.git`. */
export interface Snapshot {
    readonly files: Record<string, string>;
    readonly index: string;
    readonly status: string;
}

const filesOf = (directory: string, prefix = ""): Record<string, string> => {
    const files: Record<string, string> = {};

    for (const entry of readdirSync(join(directory, prefix), { withFileTypes: true })) {
        const name = prefix === "" ? entry.name : `${prefix}/${entry.name}`;

        if (entry.name === ".git") {
            continue;
        }

        if (entry.isDirectory()) {
            Object.assign(files, filesOf(directory, name));
        } else {
            files[name] = readFileSync(join(directory, name), "latin1");
        }
    }

    return files;
};

/** A scratch git repository for the runs that must not lose an unstaged edit, with the tools to look at it byte for byte. */
export class ScratchRepo {
    public readonly root: string;

    private readonly scratch: string;

    private readonly savedEnvironment: Record<string, string | undefined>;

    public constructor() {
        this.savedEnvironment = Object.fromEntries(GIT_ENV_VARS.map((name) => [name, process.env[name]]));

        for (const name of GIT_ENV_VARS) {
            Reflect.deleteProperty(process.env, name);
        }

        this.root = realpathSync.native(mkdtempSync(join(tmpdir(), "vis-staged-loss-")));
        this.scratch = mkdtempSync(join(tmpdir(), "vis-staged-loss-scratch-"));

        this.git(["init", "-q", "-b", "main"]);
        this.git(["config", "user.email", "test@example.com"]);
        this.git(["config", "user.name", "Vis Test"]);
        this.git(["config", "commit.gpgsign", "false"]);
        this.git(["config", "core.autocrlf", "false"]);
    }

    public dispose(): void {
        for (const [name, value] of Object.entries(this.savedEnvironment)) {
            if (value === undefined) {
                Reflect.deleteProperty(process.env, name);
            } else {
                process.env[name] = value;
            }
        }

        rmSync(this.root, { force: true, recursive: true });
        rmSync(this.scratch, { force: true, recursive: true });
    }

    public git(args: string[]): string {
        return execFileSync("git", args, { cwd: this.root, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
    }

    public write(name: string, content: string): void {
        mkdirSync(join(this.root, name, ".."), { recursive: true });
        writeFileSync(join(this.root, name), content);
    }

    public read(name: string): string {
        return readFileSync(join(this.root, name), "utf8");
    }

    /** The staged content of a file. */
    public staged(name: string): string {
        return execFileSync("git", ["show", `:${name}`], { cwd: this.root, encoding: "utf8" });
    }

    public commitAll(): void {
        this.git(["add", "-A"]);
        this.git(["commit", "-q", "-m", "init"]);
    }

    /** One commit with `head`, then `staged` in the index, then `unstaged` in the working tree. */
    public partiallyStage(name: string, content: { head: string; staged: string; unstaged: string }): void {
        this.write(name, content.head);
        this.commitAll();
        this.write(name, content.staged);
        this.git(["add", name]);
        this.write(name, content.unstaged);
    }

    public backupRefs(): string[] {
        return this.git(["for-each-ref", "--format=%(refname)", "refs/worktree/vis-staged/"]).split("\n").filter(Boolean);
    }

    public snapshot(): Snapshot {
        const run = (args: string[]): string => execFileSync("git", args, { cwd: this.root, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });

        return { files: filesOf(this.root), index: run(["ls-files", "-s", "-t"]), status: run(["status", "--porcelain=v1", "-uall"]) };
    }

    /**
     * Puts a `git` in front of the real one that fails, with `fatal: simulated failure`, when every word of `words` is one of
     * its arguments (`["stash", "push"]` is a failing `git stash push`). With `afterwards` the real command runs first, so the
     * failure it reports is one that came too late. Returns the `PATH` to run under.
     */
    public failingGit(words: string[], options: { readonly afterwards?: boolean } = {}): string {
        const shim = join(this.scratch, "bin");
        const realGit = execFileSync("which", ["git"], { encoding: "utf8" }).trim();
        const checks = words.map((word) => `found=0; for a in "$@"; do [ "$a" = "${word}" ] && found=1; done; [ $found = 1 ] || exec "${realGit}" "$@"`).join("\n");

        mkdirSync(shim, { recursive: true });
        const run = options.afterwards === true ? `"${realGit}" "$@" >/dev/null 2>&1\n` : "";

        writeFileSync(join(shim, "git"), `#!/bin/sh\n${checks}\n${run}echo "fatal: simulated failure" >&2\nexit 128\n`);
        chmodSync(join(shim, "git"), 0o755);

        return `${shim}:${process.env["PATH"] ?? ""}`;
    }

    /** Puts a `git` in front of the real one that runs `script` first (the real one is `$REAL_GIT`, and the script `exec`s it to go on). Returns the `PATH` to run under. */
    public shimGit(script: string): string {
        const shim = join(this.scratch, "bin");
        const realGit = execFileSync("which", ["git"], { encoding: "utf8" }).trim();

        mkdirSync(shim, { recursive: true });
        writeFileSync(join(shim, "git"), `#!/bin/sh\nREAL_GIT="${realGit}"\n${script}\nexec "$REAL_GIT" "$@"\n`);
        chmodSync(join(shim, "git"), 0o755);

        return `${shim}:${process.env["PATH"] ?? ""}`;
    }

    /** Runs the task on every `*.txt` file under `path` and collects what the plain renderer printed. */
    public async run(task: (files: string[]) => void, options: Record<string, unknown> = {}, path?: string): Promise<{ error: unknown; output: string; success: boolean }> {
        const chunks: string[] = [];
        const spy = vi.spyOn(process.stderr, "write").mockImplementation((chunk: string | Uint8Array) => {
            chunks.push(String(chunk));

            return true;
        });
        const originalPath = process.env["PATH"];

        if (path !== undefined) {
            process.env["PATH"] = path;
        }

        try {
            const result = await runStaged({ config: { "*.txt": { task, title: "task" } }, cwd: this.root, stash: true, ...options });

            return { error: undefined, output: chunks.join(""), success: result.success };
        } catch (error) {
            return { error, output: chunks.join(""), success: false };
        } finally {
            process.env["PATH"] = originalPath;
            spy.mockRestore();
        }
    }
}
