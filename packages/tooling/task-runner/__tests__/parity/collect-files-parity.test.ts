import { mkdirSync, mkdtempSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import type { NativeBindings } from "../../src/native-binding";
import { loadNativeBindings } from "../../src/native-binding";
import { collectFiles } from "../../src/utils";
import { legacyCollectFiles } from "./fixtures/legacy-collect-files";

const IGNORED = new Set([".git", "dist", "node_modules"]);

describe("collectFiles parity with the TypeScript walker, without links", () => {
    let root: string;

    beforeAll(() => {
        root = mkdtempSync(join(tmpdir(), "collect-files-parity-plain-"));

        // Names whose order differs between a byte sort and a case-insensitive one, as Windows lists them.
        for (const directory of ["src", "Src2", "_lib", "node_modules"]) {
            mkdirSync(join(root, directory, "Nested"), { recursive: true });

            for (const name of ["b.ts", "A.ts", "_c.ts", "a10.ts", "a9.ts", "Z.ts"]) {
                writeFileSync(join(root, directory, name), name);
                writeFileSync(join(root, directory, "Nested", name), name);
            }
        }
    });

    afterAll(() => {
        rmSync(root, { force: true, recursive: true });
    });

    it("lists the same files in the same order", async () => {
        expect.hasAssertions();

        for (const ignored of [IGNORED, new Set<string>()]) {
            // eslint-disable-next-line no-await-in-loop
            const [native, legacy] = await Promise.all([collectFiles(root, ignored), legacyCollectFiles(root, ignored)]);

            expect(native).toStrictEqual(legacy);
        }
    });
});

// Symbolic links need a privilege Windows grants only in Developer Mode.
describe.skipIf(process.platform === "win32")("collectFiles parity with the TypeScript walker", () => {
    let root: string;

    beforeAll(() => {
        root = mkdtempSync(join(tmpdir(), "collect-files-parity-"));

        mkdirSync(join(root, "src", "deep", "deeper"), { recursive: true });
        mkdirSync(join(root, "node_modules", "pkg"), { recursive: true });
        mkdirSync(join(root, "dist", "out"), { recursive: true });
        writeFileSync(join(root, "src", "a.ts"), "a");
        writeFileSync(join(root, "src", "deep", "b.ts"), "b");
        writeFileSync(join(root, "src", "deep", "deeper", "c.ts"), "c");
        writeFileSync(join(root, "node_modules", "pkg", "index.js"), "x");
        writeFileSync(join(root, "dist", "out", "bundle.js"), "x");
        // A file named like an ignored directory is skipped by name too.
        writeFileSync(join(root, "src", "dist"), "a file called dist");
        symlinkSync(join(root, "src"), join(root, "linked-dir"));
        symlinkSync(join(root, "src", "a.ts"), join(root, "linked-file.ts"));
        symlinkSync(join(root, "nowhere"), join(root, "dangling"));
        // Cycles: a link to the root and a link to the parent.
        symlinkSync(root, join(root, "src", "deep", "to-root"));
        symlinkSync("..", join(root, "src", "deep", "deeper", "up"));
        symlinkSync(join(root, "node_modules"), join(root, "src", "modules-link"));
    });

    afterAll(() => {
        rmSync(root, { force: true, recursive: true });
    });

    const spellings = (): string[] => [root, `${root}/`, join(root, "src"), relative(process.cwd(), root), join(root, "src", "a.ts"), join(root, "missing"), join(root, "linked-dir")];

    it("lists the same files in the same order, whatever the root's spelling", async () => {
        expect.hasAssertions();

        for (const directory of spellings()) {
            // eslint-disable-next-line no-await-in-loop
            const [native, legacy] = await Promise.all([collectFiles(directory, IGNORED), legacyCollectFiles(directory, IGNORED)]);

            expect({ directory, files: native }).toStrictEqual({ directory, files: legacy });
        }
    });

    it("lists the same files with no ignored names", async () => {
        expect.assertions(1);

        const [native, legacy] = await Promise.all([collectFiles(root, new Set()), legacyCollectFiles(root, new Set())]);

        expect(native).toStrictEqual(legacy);
    });

    it("stats files as Node does, so a snapshot taken by either side matches the other", async () => {
        expect.hasAssertions();

        const files = await collectFiles(root, new Set());
        const stats = await (loadNativeBindings() as NativeBindings).statFiles(files);

        files.forEach((file, index) => {
            const node = statSync(file);

            expect({ file, stat: stats[index] }).toStrictEqual({ file, stat: { isFile: node.isFile(), mtimeMs: node.mtimeMs, size: node.size } });
        });
    });
});
