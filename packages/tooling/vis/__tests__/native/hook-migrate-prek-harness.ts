import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, relative } from "node:path";

import { nativeTarget } from "../../bin/resolve-binary.mjs";
import type { PrekCase } from "../../scripts/hook-migrate-prek-corpus";
import { contentOf, DEFAULT_FILE, PREK_STUBS } from "../../scripts/hook-migrate-prek-corpus";
import { ISOLATED_GIT } from "./hook-git-harness";
import type { Files } from "./workspace-parity-harness";
import { Harness, nodeEntry, workspaceFiles } from "./workspace-parity-harness";

/**
 * What the prek corpus suites share (`hook-migrate-prek-corpus.test.ts` records Node's answers,
 * `hook-migrate-prek-parity.test.ts` replays them against the binary): the workspace a case describes, the
 * environment it runs in, and the outcome that is compared — what the command printed, its exit status, `core.hooksPath`
 * and every file it changed, with the permission bits and the bytes.
 */

export interface RecordedFile {
    b64?: string;
    mode: string;
    /** The content is the config file the run started from (the backup of it). */
    sameAsInput?: true;
    /** The dispatcher files `installHooks` writes below `.vis/hooks/_/` are long and the same for every case: their digest. */
    sha256?: string;
    text?: string;
}

export interface RecordedOutcome {
    /** Every file the run added or changed. */
    changed: Record<string, RecordedFile>;
    hooksPath: string | null;
    /** Every file the run removed. */
    removed: string[];
    status: number | null;
    stderr: string;
    stdout: string;
}

/** The directory every stub `prek` of a suite lives in, one subdirectory per behaviour. */
export const stubDirectories = (): Record<string, string> => {
    const base = mkdtempSync(join(tmpdir(), "vis-prek-stubs-"));
    const directories: Record<string, string> = {};

    for (const [name, source] of Object.entries(PREK_STUBS)) {
        if (source === undefined) {
            continue;
        }

        const directory = join(base, name);

        mkdirSync(directory);
        writeFileSync(join(directory, "prek"), source);
        chmodSync(join(directory, "prek"), 0o755);
        directories[name] = directory;
    }

    return directories;
};

/** The files of the workspace of a case. */
export const filesOf = (item: PrekCase): Files => {
    const files = workspaceFiles({ ...item.extra, ...(item.omit ? {} : { [item.file ?? DEFAULT_FILE]: contentOf(item) }) });

    for (const name of item.drop ?? []) {
        delete files[name];
    }

    return files;
};

/** The environment of a case: a `PATH` that holds git and, when the case asks for one, a stub `prek`. */
export const environmentOf = (item: PrekCase, stubs: Record<string, string>): Record<string, string> => {
    const stub = item.prek === undefined ? undefined : stubs[item.prek];

    return { ...ISOLATED_GIT, ...item.env, PATH: [...(stub ? [stub] : []), "/usr/bin", "/bin"].join(delimiter) };
};

/** `git init` in `root` and the repository setting of the case. */
export const prepareRepository = (root: string, item: PrekCase): void => {
    const run = (...args: string[]): void => {
        const result = spawnSync("git", args, { cwd: root, encoding: "utf8", env: { ...Harness.environment(), ...ISOLATED_GIT } });

        if (result.status !== 0) {
            throw new Error(`git ${args.join(" ")}: ${result.stderr}`);
        }
    };

    if (item.notRepository) {
        return;
    }

    run("init", "-q");

    if (item.hooksPath !== undefined) {
        run("config", "--local", "core.hooksPath", item.hooksPath);
    }
};

/** Every file below `root` but `.git`, by relative path. */
const files = (root: string): Record<string, RecordedFile & { content: Buffer }> => {
    const found: Record<string, RecordedFile & { content: Buffer }> = {};

    for (const entry of readdirSync(root, { recursive: true, withFileTypes: true })) {
        const path = join(entry.parentPath, entry.name);
        const name = relative(root, path);

        if (name === ".git" || name.startsWith(".git/")) {
            continue;
        }

        const stat = lstatSync(path);

        if (stat.isSymbolicLink()) {
            found[name] = { content: Buffer.from(`link`), mode: "link" };
        } else if (entry.isFile()) {
            // eslint-disable-next-line no-bitwise -- permission bits need bit-level masking.
            found[name] = { content: readFileSync(path), mode: (stat.mode & 0o7777).toString(8) };
        }
    }

    return found;
};

export const snapshotOf = (root: string): ReturnType<typeof files> => files(root);

const hooksPathOf = (root: string): string | null => {
    const result = spawnSync("git", ["config", "--local", "core.hooksPath"], { cwd: root, encoding: "utf8", env: { ...Harness.environment(), ...ISOLATED_GIT } });

    return result.status === 0 ? result.stdout.trim() : null;
};

/** The binding-package slug the committed record was made on: the dispatcher script bakes in the platform's slug (`nativeTarget`), which a hash must not depend on. */
const RECORDED_TARGET = "darwin-arm64";

const hostTarget = nativeTarget();

// Only this host's own slug is read as the recorded one, so a binary that bakes in any other slug still differs from the record.
// Read as latin1 so a file that is not UTF-8 text goes through byte for byte.
const forTheRecordedPlatform = (content: Buffer): Buffer => {
    if (hostTarget === undefined) {
        return content;
    }

    return Buffer.from(content.toString("latin1").replaceAll(`vis-binding-${hostTarget}/`, `vis-binding-${RECORDED_TARGET}/`), "latin1");
};

const recorded = (name: string, file: RecordedFile & { content: Buffer }, input: Buffer): RecordedFile => {
    if (file.content.equals(input) && input.length > 0) {
        return { mode: file.mode, sameAsInput: true };
    }

    const content = forTheRecordedPlatform(file.content);

    if (name.startsWith(".vis/hooks/_/")) {
        return { mode: file.mode, sha256: createHash("sha256").update(content).digest("hex") };
    }

    const text = content.toString("utf8");

    return Buffer.from(text, "utf8").equals(content) ? { mode: file.mode, text } : { b64: content.toString("base64"), mode: file.mode };
};

/**
 * An exception Node does not catch prints its stack, which names the bundle and the machine's paths. The native binary never
 * answers such a run (it hands it to Node), so only the fact that there was one is recorded.
 */
const uncaught = (stderr: string): string => (/\n {4}at /.test(stderr) ? "<uncaught exception with a stack trace>\n" : stderr);

/** The outcome of a run on `root`, against the files it started from. */
export const outcomeOf = (result: { status: number | null; stderr: string; stdout: string }, root: string, before: ReturnType<typeof files>, input: Buffer): RecordedOutcome => {
    const after = files(root);
    const changed: Record<string, RecordedFile> = {};

    for (const [name, file] of Object.entries(after)) {
        const old = before[name];

        if (old?.mode !== file.mode || !old.content.equals(file.content)) {
            changed[name] = recorded(name, file, input);
        }
    }

    return {
        changed,
        hooksPath: hooksPathOf(root),
        removed: Object.keys(before).filter((name) => !(name in after)),
        status: result.status,
        stderr: uncaught(Harness.normalize(result.stderr, root)),
        stdout: Harness.normalize(result.stdout, root),
    };
};

/** Runs the Node CLI on `root`. */
export const runNodeIn = (root: string, args: string[], environment: Record<string, string>) =>
    spawnSync(process.execPath, [nodeEntry, "hook", "migrate", ...args], { cwd: root, encoding: "utf8", env: Harness.environment(environment) });
