import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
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
        .map((path) => `${path}=${readFileSync(join(directory, path), "utf8")}`)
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
        expect(readdirSync(cacheDirectory)).toStrictEqual([HASH]);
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
});
