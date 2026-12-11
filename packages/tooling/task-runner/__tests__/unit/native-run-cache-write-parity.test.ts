/**
 * The byte format of a local cache entry, both ways: what `task-runner-core`'s `write_entry` (the
 * Rust writer the native `vis` will store a missed run with) writes is what `Cache.get` reads, and
 * what `Cache.put` writes is what `lookup_entry` reads. For the same inputs the two writers must
 * also leave the same files: names, bytes and modes, and no `.tmp-*` or `.trash-*` beside them.
 */
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, describe, expect, it } from "vitest";

import { nativeRunLookupEntry, nativeRunWriteEntry } from "../../index.js";
import { LegacyCache } from "../parity/fixtures/legacy-cache";

// A stale binary without the probes must fail this suite, not skip it.
if (typeof nativeRunWriteEntry !== "function" || typeof nativeRunLookupEntry !== "function") {
    throw new TypeError("the loaded addon has no nativeRunWriteEntry / nativeRunLookupEntry: rebuild it with `pnpm build:native:debug`");
}

const HASH = "0bf3560be734757197a4fee351196867";

const directories: string[] = [];

// eslint-disable-next-line vitest/require-top-level-describe -- removes the directories every describe below creates
afterAll(() => {
    for (const directory of directories) {
        rmSync(directory, { force: true, recursive: true });
    }
});

const createCacheDirectory = (): string => {
    const directory = mkdtempSync(join(tmpdir(), "cache-write-parity-"));

    directories.push(directory);

    return directory;
};

interface Case {
    code: number;
    name: string;
    output: string;
}

const cases: Case[] = [
    { code: 0, name: "an empty output", output: "" },
    { code: 0, name: "a plain output", output: "hello\nwarn\n" },
    { code: 0, name: "an output without a trailing newline", output: "no trailing newline" },
    { code: 0, name: "CRLF line ends", output: "line\r\nline\r\n\r\n" },
    { code: 0, name: "a lone carriage return and NUL", output: "a\rb\0c" },
    { code: 0, name: "multibyte text", output: "ünïcödé ✓ 日本語 🚀\n" },
    { code: 0, name: "a byte order mark", output: "﻿bom first" },
    // A lone surrogate cannot be UTF-8: `writeFile` and the NAPI string conversion both turn it into U+FFFD.
    { code: 0, name: "a lone surrogate", output: "a\uD800b" },
    // eslint-disable-next-line no-secrets/no-secrets -- filler text, not a secret
    { code: 0, name: "a 300 KB output", output: "0123456789abcdef é 日本\n".repeat(12_000) },
    { code: 1, name: "exit code 1", output: "failed\n" },
    { code: 130, name: "exit code 130", output: "" },
];

const cacheOf = (cacheDirectory: string, onWriteError?: (hash: string, error: unknown) => void): Cache =>
    new LegacyCache({ cacheDirectory, onWriteError, workspaceRoot: cacheDirectory });

interface FileState {
    bytes: string;
    mode: number;
}

/** The permission bits of a path: what `umask` leaves of `0666` for a file and of `0777` for a directory. */
const permissions = (path: string): number =>
    // eslint-disable-next-line no-bitwise -- a mode is a bit set
    statSync(path).mode & 0o777;

/** Names, bytes and permission bits of the entry's files, and what else sits in the cache directory. Never the mtime. */
const snapshot = (cacheDirectory: string): { entry: Record<string, FileState>; siblings: string[] } => {
    const entryDirectory = join(cacheDirectory, HASH);
    const entry: Record<string, FileState> = {};

    for (const name of readdirSync(entryDirectory).toSorted()) {
        entry[name] = { bytes: readFileSync(join(entryDirectory, name)).toString("base64"), mode: permissions(join(entryDirectory, name)) };
    }

    return { entry, siblings: readdirSync(cacheDirectory).toSorted() };
};

const directoryMode = (cacheDirectory: string): number => permissions(join(cacheDirectory, HASH));

describe("cache entry byte format, Rust writer and TypeScript reader", () => {
    it.each(cases)("reads $name written by the Rust writer", async ({ code, output }) => {
        expect.assertions(4);

        const directory = createCacheDirectory();

        expect(nativeRunWriteEntry(directory, HASH, code, output)).toBeNull();

        const expectedOutput = output.toWellFormed();

        await expect(cacheOf(directory).get(HASH)).resolves.toStrictEqual({ code, fingerprint: undefined, hash: HASH, terminalOutput: expectedOutput });
        expect(nativeRunLookupEntry(directory, HASH)).toMatchObject({ code, status: "hit", terminalOutput: expectedOutput });
        expect(readdirSync(join(directory, HASH)).toSorted()).toStrictEqual([".commit", "code", "terminalOutput"]);
    });
});

describe("cache entry byte format, TypeScript writer and Rust reader", () => {
    it.each(cases)("reads $name written by Cache.put", async ({ code, output }) => {
        expect.assertions(2);

        const directory = createCacheDirectory();

        await cacheOf(directory).put(HASH, output, [], code);

        expect(nativeRunLookupEntry(directory, HASH)).toMatchObject({ code, status: "hit", terminalOutput: output.toWellFormed() });
        expect(readdirSync(join(directory, HASH)).toSorted()).toStrictEqual([".commit", "code", "terminalOutput"]);
    });
});

describe("cache entry byte format, both writers for the same inputs", () => {
    it.each(cases)("leaves the same files for $name", async ({ code, output }) => {
        expect.assertions(4);

        const written = createCacheDirectory();
        const stored = createCacheDirectory();

        expect(nativeRunWriteEntry(written, HASH, code, output)).toBeNull();

        await cacheOf(stored).put(HASH, output, [], code);

        const fromRust = snapshot(written);
        const fromTypeScript = snapshot(stored);

        // Entry file names, bytes and modes, and nothing but the entry in the cache directory.
        expect(fromRust).toStrictEqual(fromTypeScript);
        expect(fromRust.siblings).toStrictEqual([HASH]);
        // The entry directory itself.
        expect(directoryMode(written)).toBe(directoryMode(stored));
    });

    it("replaces an entry the other writer stored, leaving the same files and no staging or trash directories", async () => {
        expect.assertions(9);

        const output = "second\r\nrun ✓\n";
        const written = createCacheDirectory();
        const stored = createCacheDirectory();

        // Rust over TypeScript, TypeScript over Rust, each twice-written to the same hash.
        await cacheOf(written).put(HASH, "first run\n", [], 1);

        expect(nativeRunWriteEntry(written, HASH, 0, output)).toBeNull();

        nativeRunWriteEntry(stored, HASH, 1, "first run\n");

        await cacheOf(stored).put(HASH, output, [], 0);

        // `Cache.put` removes the replaced entry in the background; the Rust probe waits for its own removal.
        await expect.poll(() => readdirSync(stored).toSorted()).toStrictEqual([HASH]);

        expect(readdirSync(written).toSorted()).toStrictEqual([HASH]);
        expect(snapshot(written)).toStrictEqual(snapshot(stored));
        expect(nativeRunLookupEntry(written, HASH)).toMatchObject({ code: 0, status: "hit", terminalOutput: output });
        expect(nativeRunLookupEntry(stored, HASH)).toMatchObject({ code: 0, status: "hit", terminalOutput: output });
        await expect(cacheOf(written).get(HASH)).resolves.toMatchObject({ code: 0, terminalOutput: output });
        await expect(cacheOf(stored).get(HASH)).resolves.toMatchObject({ code: 0, terminalOutput: output });
        expect(snapshot(written).entry.code?.bytes).toBe(Buffer.from("0").toString("base64"));
    });

    it("drops the files a replaced entry had besides the three", async () => {
        expect.assertions(2);

        const written = createCacheDirectory();
        const stored = createCacheDirectory();

        for (const directory of [written, stored]) {
            mkdirSync(join(directory, HASH), { recursive: true });
            writeFileSync(join(directory, HASH, ".commit"), "");
            writeFileSync(join(directory, HASH, "code"), "0");
            writeFileSync(join(directory, HASH, "outputs.tar.br"), "archive");
        }

        nativeRunWriteEntry(written, HASH, 0, "x");

        await cacheOf(stored).put(HASH, "x", [], 0);

        await expect.poll(() => readdirSync(stored).toSorted()).toStrictEqual([HASH]);

        expect(snapshot(written)).toStrictEqual(snapshot(stored));
    });
});

describe("cache entry sizes", () => {
    it("covers an output of at least 300 KB", () => {
        expect.assertions(1);

        const large = cases.find((case_) => case_.name === "a 300 KB output");

        expect(Buffer.byteLength(large?.output ?? "")).toBeGreaterThanOrEqual(300 * 1024);
    });
});

describe("cache entry write failures", () => {
    it.each(["", "..", "../escape", "0BF3560BE734757197A4FEE351196867", "0bf3560be734757197a4fee35119686", "a/".repeat(16)])(
        "refuses %j as a hash and creates nothing",
        (hash) => {
            expect.assertions(2);

            const directory = createCacheDirectory();

            expect(nativeRunWriteEntry(directory, hash, 0, "x")).toMatch(/^cache write failed: /);
            expect(readdirSync(directory)).toStrictEqual([]);
        },
    );

    it("fails like Cache.put when the cache directory cannot be created, and leaves what is there", async () => {
        expect.assertions(4);

        const directory = createCacheDirectory();
        const blocker = join(directory, "blocker");
        const reported: string[] = [];

        writeFileSync(blocker, "a file");

        expect(nativeRunWriteEntry(blocker, HASH, 0, "x")).toMatch(/^cache write failed: /);

        await cacheOf(blocker, (_hash, error) => reported.push(`cache write failed: ${error instanceof Error ? error.message : String(error)}`)).put(HASH, "x", [], 0);

        // Both report through the same `cache write failed: <message>` form (the messages differ by platform).
        expect(reported).toHaveLength(1);
        expect(readdirSync(directory)).toStrictEqual(["blocker"]);
        expect(readFileSync(blocker, "utf8")).toBe("a file");
    });
});
