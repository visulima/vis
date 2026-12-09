import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, describe, expect, it } from "vitest";

import type { ActionResult, CasDigest } from "../../src/backends/types";
import { readActionEntry, readTaskHashIndex, writeActionEntry, writeTaskHashIndex } from "../../src/cas/action-cache";
import { digestBuffer, digestFile } from "../../src/cas/digest";
import { casBlobPath, taskHashIndexPath, tmpDirectory } from "../../src/cas/paths";
import { containsBlob, fetchBlobToFile, putBlobFromBytes, putBlobFromFile, touchBlob, verifyBlob } from "../../src/cas/store";
import {
    containsBlob as legacyContainsBlob,
    digestFile as legacyDigestFile,
    fetchBlobToFile as legacyFetchBlobToFile,
    putBlobFromBytes as legacyPutBlobFromBytes,
    putBlobFromFile as legacyPutBlobFromFile,
    readActionEntry as legacyReadActionEntry,
    readTaskHashIndex as legacyReadTaskHashIndex,
    touchBlob as legacyTouchBlob,
    verifyBlob as legacyVerifyBlob,
    writeActionEntry as legacyWriteActionEntry,
    writeTaskHashIndex as legacyWriteTaskHashIndex,
} from "./fixtures/legacy-cas";

const bases: string[] = [];

const scratch = (): string => {
    const base = mkdtempSync(join(tmpdir(), "cas-parity-"));

    bases.push(base);

    return base;
};

/** Park–Miller, so every run sees the same inputs. */
const random = (seed: number): (() => number) => {
    let state = (seed * 7919 + 104_729) % 2_147_483_647;

    return () => {
        state = (state * 16_807) % 2_147_483_647;

        return state / 2_147_483_647;
    };
};

const bytes = (next: () => number, length: number): Buffer => Buffer.from(Array.from({ length }, () => Math.floor(next() * 256)));

/** Every file below `directory` with its content, as a sorted list. */
const tree = (directory: string): string[] =>
    readdirSync(directory, { recursive: true })
        .map(String)
        .filter((path) => statSync(join(directory, path)).isFile())
        .map((path) => `${path.replaceAll("\\", "/")}=${readFileSync(join(directory, path)).toString("base64")}`)
        .toSorted();

const native = { containsBlob, digestFile, fetchBlobToFile, putBlobFromBytes, putBlobFromFile, readActionEntry, readTaskHashIndex, touchBlob, verifyBlob, writeActionEntry, writeTaskHashIndex };
const legacy = {
    containsBlob: legacyContainsBlob,
    digestFile: legacyDigestFile,
    fetchBlobToFile: legacyFetchBlobToFile,
    putBlobFromBytes: legacyPutBlobFromBytes,
    putBlobFromFile: legacyPutBlobFromFile,
    readActionEntry: legacyReadActionEntry,
    readTaskHashIndex: legacyReadTaskHashIndex,
    touchBlob: legacyTouchBlob,
    verifyBlob: legacyVerifyBlob,
    writeActionEntry: legacyWriteActionEntry,
    writeTaskHashIndex: legacyWriteTaskHashIndex,
};

type Store = typeof native;

const stores: [string, Store][] = [
    ["TypeScript", legacy],
    ["native", native],
];

describe("cas parity with the TypeScript CAS", () => {
    afterAll(() => {
        for (const base of bases) {
            rmSync(base, { force: true, recursive: true });
        }
    });

    it("digests files the same way", async () => {
        expect.hasAssertions();

        const base = scratch();
        const next = random(1);
        const sizes = [0, 1, 2, 63, 64 * 1024 - 1, 64 * 1024, 64 * 1024 + 1, 1024 * 1024 + 7];
        const files = sizes.map((size, index) => {
            const path = join(base, `f${index}`);

            writeFileSync(path, bytes(next, size));

            return path;
        });

        for (const path of [...files, join(base, "missing"), base]) {
            // eslint-disable-next-line no-await-in-loop -- one file at a time keeps the failure readable
            const [expected, actual] = await Promise.all([legacy.digestFile(path), digestFile(path)]);

            expect(actual, path).toStrictEqual(expected);
        }

        const [first] = files as [string];
        const digest = digestBuffer(readFileSync(first));

        await expect(verifyBlob(first, digest)).resolves.toBe(await legacy.verifyBlob(first, digest));
        await expect(verifyBlob(first, { ...digest, sizeBytes: 1 })).resolves.toBe(false);
    });

    it.each(stores.flatMap(([writer, write]) => stores.map(([reader, read]) => [writer, reader, write, read] as const)))(
        "a blob %s stores is found and fetched by %s",
        async (_writer, _reader, write, read) => {
            expect.hasAssertions();

            const root = scratch();
            const next = random(2);
            const content = bytes(next, 5000);
            const source = join(root, "source.bin");

            writeFileSync(source, content);

            const fromFile = digestBuffer(content);
            const small = Buffer.from("tiny payload");
            const fromBytes = digestBuffer(small);

            await write.putBlobFromFile(root, fromFile, source);
            await write.putBlobFromBytes(root, fromBytes, small);
            // A second put of the same blob only touches it.
            await write.putBlobFromBytes(root, fromBytes, small);

            await expect(read.containsBlob(root, fromFile)).resolves.toBe(true);
            await expect(read.containsBlob(root, { ...fromFile, sizeBytes: 1 })).resolves.toBe(false);
            await expect(read.containsBlob(root, digestBuffer(Buffer.from("absent")))).resolves.toBe(false);
            await expect(read.fetchBlobToFile(root, fromFile, join(root, "out", "deep", "a.bin"))).resolves.toBe(true);
            await expect(read.fetchBlobToFile(root, digestBuffer(Buffer.from("absent")), join(root, "out", "b.bin"))).resolves.toBe(false);

            expect(readFileSync(join(root, "out", "deep", "a.bin"))).toStrictEqual(content);
            expect(readdirSync(tmpDirectory(root))).toStrictEqual([]);
            expect(tree(join(root, "v2", "cas"))).toStrictEqual([
                `${fromBytes.hash.slice(0, 2)}/${fromBytes.hash}=${small.toString("base64")}`,
                `${fromFile.hash.slice(0, 2)}/${fromFile.hash}=${content.toString("base64")}`,
            ].toSorted());
        },
    );

    it.each(stores)("%s rejects a blob whose source is missing and leaves nothing staged", async (_name, store) => {
        expect.hasAssertions();

        const root = scratch();
        const digest: CasDigest = { hash: "ab".repeat(32), sizeBytes: 3 };

        await expect(store.putBlobFromFile(root, digest, join(root, "missing"))).rejects.toThrow();
        await expect(store.touchBlob(root, digest)).rejects.toThrow();

        expect(readdirSync(tmpDirectory(root))).toStrictEqual([]);
    });

    it.each(stores)("%s touches a blob on fetch", async (_name, store) => {
        expect.hasAssertions();

        const root = scratch();
        const payload = Buffer.from("touched");
        const digest = digestBuffer(payload);

        await store.putBlobFromBytes(root, digest, payload);

        const blob = casBlobPath(root, digest.hash);

        utimesSync(blob, new Date(1_000_000), new Date(1_000_000));
        await store.fetchBlobToFile(root, digest, join(root, "out"));

        expect(statSync(blob).mtimeMs).toBeGreaterThan(Date.now() - 60_000);
    });

    it.each(stores.flatMap(([writer, write]) => stores.map(([reader, read]) => [writer, reader, write, read] as const)))(
        "an action entry and a task-hash bridge %s writes are read by %s",
        async (_writer, _reader, write, read) => {
            expect.hasAssertions();

            const root = scratch();
            const result = {
                exitCode: 0,
                outputFiles: [{ digest: { hash: "cd".repeat(32), sizeBytes: 9 }, isExecutable: false, path: "dist/ü ✓.js" }],
            } as unknown as ActionResult;
            const action = "ef".repeat(32);

            await write.writeActionEntry(root, action, result);
            await write.writeTaskHashIndex(root, "12".repeat(16), action);

            await expect(read.readActionEntry(root, action)).resolves.toStrictEqual(result);
            await expect(read.readActionEntry(root, "00".repeat(32))).resolves.toBeNull();
            await expect(read.readTaskHashIndex(root, "12".repeat(16))).resolves.toBe(action);
            await expect(read.readTaskHashIndex(root, "fe".repeat(16))).resolves.toBeNull();
        },
    );

    it("writes the same action-cache bytes and reads damaged files the same way", async () => {
        expect.hasAssertions();

        const trees: string[][] = [];
        const reads: unknown[][] = [];

        for (const [, store] of stores) {
            const root = scratch();
            const result = { exitCode: 3, outputFiles: [], stdoutDigest: { hash: "aa".repeat(32), sizeBytes: 1 } } as unknown as ActionResult;

            // eslint-disable-next-line no-await-in-loop -- one store at a time
            await store.writeActionEntry(root, "11".repeat(32), result);
            // eslint-disable-next-line no-await-in-loop -- one store at a time
            await store.writeTaskHashIndex(root, "22".repeat(16), "33".repeat(32));

            trees.push(tree(join(root, "v2")));

            writeFileSync(join(root, "v2", "ac", "11", `${"11".repeat(32)}.json`), "{ not json");
            mkdirSync(join(root, "v2", "task-hash-index", "44"), { recursive: true });
            writeFileSync(taskHashIndexPath(root, "44".repeat(16)), " \n\t ");
            writeFileSync(taskHashIndexPath(root, "22".repeat(16)), `\uFEFF ${"33".repeat(32)}\n`);

            // eslint-disable-next-line no-await-in-loop -- one store at a time
            reads.push(await Promise.all([store.readActionEntry(root, "11".repeat(32)), store.readTaskHashIndex(root, "44".repeat(16)), store.readTaskHashIndex(root, "22".repeat(16))]));
        }

        expect(trees[1]).toStrictEqual(trees[0]);
        expect(reads[1]).toStrictEqual(reads[0]);
    });
});
