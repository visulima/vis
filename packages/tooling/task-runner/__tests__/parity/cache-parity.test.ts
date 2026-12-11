import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, describe, expect, it } from "vitest";

import { Cache } from "../../src/cache";
import type { TaskFingerprint } from "../../src/fingerprint";
import { LegacyCache } from "./fixtures/legacy-cache";

const HASH = "ab".repeat(16);
const FINGERPRINT: TaskFingerprint = {
    commandHash: "c",
    directoryListings: { src: ["a.ts"] },
    envHashes: { NODE_ENV: "e" },
    fileHashes: { "src/a.ts": "f" },
    missingFiles: ["missing.ts"],
};

const bases: string[] = [];

const workspace = (): { cacheDirectory: string; root: string } => {
    const base = mkdtempSync(join(tmpdir(), "cache-parity-"));

    bases.push(base);
    mkdirSync(join(base, "root", "packages", "a", "dist", "nested"), { recursive: true });
    writeFileSync(join(base, "root", "packages", "a", "dist", "index.js"), "export {};\n");
    writeFileSync(join(base, "root", "packages", "a", "dist", "nested", "chunk.js"), "chunk\n");
    writeFileSync(join(base, "root", "packages", "a", "dist", "skip.map"), "map\n");

    return { cacheDirectory: join(base, "cache"), root: join(base, "root") };
};

const tree = (directory: string): string[] =>
    readdirSync(directory, { recursive: true })
        .map(String)
        .filter((path) => statSync(join(directory, path)).isFile())
        .map((path) => `${path.replaceAll("\\", "/")}=${readFileSync(join(directory, path), "utf8")}`)
        .toSorted();

type Store = Cache | LegacyCache;

describe("cache parity with the TypeScript Cache", () => {
    afterAll(() => {
        for (const base of bases) {
            rmSync(base, { force: true, recursive: true });
        }
    });

    it.each([
        ["TypeScript", "native"],
        ["native", "TypeScript"],
        ["native", "native"],
    ] as const)("an entry %s writes is read and restored by %s", async (writer, reader) => {
        expect.hasAssertions();

        const { cacheDirectory, root } = workspace();
        const open = (kind: "native" | "TypeScript", workspaceRoot: string): Store =>
            kind === "native" ? new Cache({ cacheDirectory, workspaceRoot }) : new LegacyCache({ cacheDirectory, workspaceRoot });

        await open(writer, root).put(HASH, "line one\nline two ✓\n", ["packages/a/dist", "!packages/a/dist/*.map"], 3, FINGERPRINT);

        const target = join(root, "..", "target");

        mkdirSync(target);

        const store = open(reader, target);

        await expect(store.get(HASH)).resolves.toStrictEqual({ code: 3, fingerprint: FINGERPRINT, hash: HASH, terminalOutput: "line one\nline two ✓\n" });
        await expect(store.restoreOutputs(HASH, [])).resolves.toBe(true);
        expect(tree(target)).toStrictEqual(["packages/a/dist/index.js=export {};\n", "packages/a/dist/nested/chunk.js=chunk\n"]);
        // The restore keeps its lock files in `.outputs-locks` beside the entries; nothing else is left.
        expect(readdirSync(cacheDirectory).filter((name) => name !== ".outputs-locks")).toStrictEqual([HASH]);
    });

    it("writes the same entry files as the TypeScript Cache", async () => {
        expect.hasAssertions();

        const entries: string[][] = [];

        for (const kind of ["TypeScript", "native"] as const) {
            const { cacheDirectory, root } = workspace();
            const store = kind === "native" ? new Cache({ cacheDirectory, workspaceRoot: root }) : new LegacyCache({ cacheDirectory, workspaceRoot: root });

            // eslint-disable-next-line no-await-in-loop -- one store at a time
            await store.put(HASH, "out", [], 0, FINGERPRINT);
            // A second put replaces the entry.
            // eslint-disable-next-line no-await-in-loop -- one store at a time
            await store.put(HASH, "again", [], 1);

            entries.push(tree(join(cacheDirectory, HASH)));
        }

        expect(entries[1]).toStrictEqual(entries[0]);
        expect(entries[1]).toStrictEqual([".commit=", "code=1", "terminalOutput=again"]);
    });

    it("reads every shape of entry as the TypeScript Cache reads it", async () => {
        expect.hasAssertions();

        const { cacheDirectory, root } = workspace();
        const shapes: Record<string, Record<string, Buffer | string> | undefined> = {
            badCode: { ".commit": "", code: "abc", terminalOutput: "x" },
            badFingerprint: { ".commit": "", code: "0", "fingerprint.json": "{ nope", terminalOutput: "x" },
            bom: { ".commit": "", code: "\uFEFF 7 \n", terminalOutput: "\uFEFFhead" },
            complete: { ".commit": "", code: "0", "fingerprint.json": JSON.stringify(FINGERPRINT), terminalOutput: "out ✓\n" },
            emptyCode: { ".commit": "", code: "" },
            invalidUtf8: { ".commit": "", code: "1", terminalOutput: Buffer.from([0x61, 0xff, 0xc3, 0x28, 0xe2, 0x82, 0x62]) },
            negative: { ".commit": "", code: "-12abc" },
            noCommit: { code: "0", terminalOutput: "x" },
            noOutput: { ".commit": "", code: " 3\n" },
        };

        for (const [name, files] of Object.entries(shapes)) {
            mkdirSync(join(cacheDirectory, name), { recursive: true });

            for (const [file, content] of Object.entries(files ?? {})) {
                writeFileSync(join(cacheDirectory, name, file), content);
            }
        }

        mkdirSync(join(cacheDirectory, "commitIsADirectory", ".commit"), { recursive: true });
        writeFileSync(join(cacheDirectory, "commitIsADirectory", "code"), "0");

        const legacyCache = new LegacyCache({ cacheDirectory, workspaceRoot: root });
        const nativeCache = new Cache({ cacheDirectory, workspaceRoot: root });

        for (const name of [...Object.keys(shapes), "commitIsADirectory", "missing"]) {
            // eslint-disable-next-line no-await-in-loop -- one entry at a time keeps the failure readable
            const [expected, actual] = await Promise.all([legacyCache.get(name), nativeCache.get(name)]);

            expect(actual, name).toStrictEqual(expected);
        }
    });

    it("keeps the task index as the TypeScript Cache keeps it", async () => {
        expect.hasAssertions();

        const indexes: string[] = [];
        const lookups: unknown[][] = [];
        const ids = ["b:build", "10", "a:test", "2", "01", "-1", "4294967295", "4294967294", "__proto__", "ü ✓", "b:build"];

        for (const kind of ["TypeScript", "native"] as const) {
            const { cacheDirectory, root } = workspace();

            mkdirSync(cacheDirectory, { recursive: true });
            // A duplicate key keeps its first position and its last value.
            writeFileSync(join(cacheDirectory, ".task-index.json"), '{"z":"old","3":"three","z":"new","nested":{"b":1,"a":2},"n":1.5}');

            const store = kind === "native" ? new Cache({ cacheDirectory, workspaceRoot: root }) : new LegacyCache({ cacheDirectory, workspaceRoot: root });

            // Concurrent writers go through the queue and the lock.
            // eslint-disable-next-line no-await-in-loop -- one store at a time
            await Promise.all(ids.map((id, index) => store.setTaskIndex(id, `${String(index).padStart(2, "0")}${"ab".repeat(15)}`)));
            // eslint-disable-next-line no-await-in-loop -- one store at a time
            await store.put(`10${"ab".repeat(15)}`, "the out", [], 4);

            indexes.push(readFileSync(join(cacheDirectory, ".task-index.json"), "utf8"));
            // eslint-disable-next-line no-await-in-loop -- one store at a time
            lookups.push(await Promise.all(["4294967294", "missing", "z", "nested", "toString"].map((id) => store.getByTaskId(id))));

            expect(readdirSync(cacheDirectory).filter((name) => name.startsWith(".task-index-") || name.endsWith(".lock"))).toStrictEqual([]);
        }

        expect(indexes[1]).toStrictEqual(indexes[0]);
        expect(lookups[1]).toStrictEqual(lookups[0]);
    });

    // Links in the cache directory need a privilege Windows grants only in Developer Mode, so only the other platforms
    // add them; the eviction by age and size is compared everywhere.
    it.each([
        ["age only", undefined, false],
        ["age and size", "3KB", false],
        ["size that keeps nothing", "1B", false],
        ...(process.platform === "win32"
            ? []
            : ([
                ["age only, with links", undefined, true],
                ["age and size, with links", "3KB", true],
                ["size that keeps nothing, with links", "1B", true],
            ] as const)),
    ])("evicts the same entries as the TypeScript Cache (%s)", async (_name, maxCacheSize, links) => {
        expect.hasAssertions();

        const now = Date.now();
        const day = 24 * 60 * 60 * 1000;

        const build = (cacheDirectory: string): void => {
            const entry = (name: string, ageMs: number, sizes: number[]): void => {
                const directory = join(cacheDirectory, name);

                mkdirSync(join(directory, "nested"), { recursive: true });

                for (const [index, size] of sizes.entries()) {
                    writeFileSync(join(directory, index % 2 === 0 ? "nested" : "", `f${index}`), Buffer.alloc(size));
                }

                utimesSync(directory, new Date(now - ageMs), new Date(now - ageMs));
            };

            entry("expired", 8 * day, [100]);
            entry("oldest", 6 * day, [1000, 200]);
            entry("tie-b", 5 * day, [700]);
            entry("tie-a", 5 * day, [700]);
            entry("newest", 1000, [1500]);
            entry(".hidden", 30 * day, [10]);
            entry("v2", 30 * day, [10]);
            writeFileSync(join(cacheDirectory, "loose-file"), Buffer.alloc(50));
            utimesSync(join(cacheDirectory, "loose-file"), new Date(now - 2000), new Date(now - 2000));

            if (links) {
                symlinkSync(join(cacheDirectory, "newest"), join(cacheDirectory, "link"));
                symlinkSync(join(cacheDirectory, "gone"), join(cacheDirectory, "dangling"));
            }
        };

        const legacyDirectory = workspace().cacheDirectory;
        const nativeDirectory = workspace().cacheDirectory;

        build(legacyDirectory);
        build(nativeDirectory);

        await new LegacyCache({ cacheDirectory: legacyDirectory, maxCacheSize, workspaceRoot: legacyDirectory }).removeOldEntries();
        await new Cache({ cacheDirectory: nativeDirectory, maxCacheSize, workspaceRoot: nativeDirectory }).removeOldEntries();

        expect(readdirSync(nativeDirectory).toSorted()).toStrictEqual(readdirSync(legacyDirectory).toSorted());
    });

    it("reports a failed write through onWriteError and leaves no temporary directory", async () => {
        expect.hasAssertions();

        const { cacheDirectory, root } = workspace();

        // A file where the cache directory should be: nothing can be created inside it.
        writeFileSync(cacheDirectory, "not a directory");

        const reported: string[] = [];

        await new Cache({ cacheDirectory, onWriteError: (hash, error) => reported.push(`${hash}: ${(error as Error).message}`), workspaceRoot: root }).put(HASH, "x", [], 0);

        expect(reported).toHaveLength(1);
        expect(reported[0]).toMatch(new RegExp(`^${HASH}: .*mkdir`));
    });

    it.skipIf(process.platform === "win32")("reports a failed write with the properties of the Node error, as the TypeScript Cache did", async () => {
        expect.hasAssertions();

        const reported: { cacheDirectory: string; error: unknown }[] = [];

        for (const CacheClass of [LegacyCache, Cache]) {
            const { cacheDirectory, root } = workspace();

            writeFileSync(cacheDirectory, "not a directory");

            // eslint-disable-next-line no-await-in-loop
            await new CacheClass({ cacheDirectory, onWriteError: (_hash, error) => reported.push({ cacheDirectory, error }), workspaceRoot: root }).put(HASH, "x", [], 0);
        }

        const [legacy, native] = reported.map(({ cacheDirectory, error }) => {
            const { code, dest, errno, path, syscall } = error as NodeJS.ErrnoException & { dest?: string };

            return { code, dest, errno, path: path?.replace(cacheDirectory, "<cache>").replace(/\.tmp-[^/]*$/, ".tmp-*"), syscall };
        });

        expect(native).toStrictEqual(legacy);
        expect(native?.code).toBe("ENOTDIR");
    });
});
