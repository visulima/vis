/**
 * The outputs half of a local cache entry, both ways: `outputs.tar.br` and `outputs-manifest.json`
 * written by `Cache.put` are restored by `task-runner-core`'s `restore_outputs`, and what
 * `write_outputs` writes is restored by `Cache.restoreOutputs`. Every case runs the four
 * combinations (store with TypeScript or Rust, restore with TypeScript or Rust) over a fresh
 * workspace and compares what is left on disk: names, kinds, modes, mtimes and bytes, and no
 * `.restore-`, `.restoring-`, `.old-` or `.failed-` path anywhere.
 *
 * The TypeScript side is the reference, and where it does something the source does not make
 * obvious the case says so (0-byte files, empty directories and symlinks are never restored;
 * a path over 100 bytes is stored cut short; an entry named `../x` is sanitised, not refused).
 */
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
    chmodSync,
    existsSync,
    lstatSync,
    mkdirSync,
    mkdtempSync,
    readdirSync,
    readFileSync,
    readlinkSync,
    rmSync,
    symlinkSync,
    truncateSync,
    utimesSync,
    writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { brotliCompressSync, brotliDecompressSync } from "node:zlib";

import { createTar, parseTar } from "nanotar";
import { afterAll, describe, expect, it } from "vitest";

import { nativeRunRestoreOutputs, nativeRunWriteOutputs } from "../../index.js";
import { Cache } from "../../src/cache";
import { resolveOutputs } from "../../src/output-resolver";

// A stale binary without the probes must fail this suite, not skip it.
if (typeof nativeRunWriteOutputs !== "function" || typeof nativeRunRestoreOutputs !== "function") {
    throw new TypeError("the loaded addon has no nativeRunWriteOutputs / nativeRunRestoreOutputs: rebuild it with `pnpm build:native:debug`");
}

const isWindows = process.platform === "win32";
// A superuser removes a read-only tree, so the swap paths TypeScript leaves behind for one are not left.
const isRoot = process.getuid?.() === 0;
const HASH = "0bf3560be734757197a4fee351196867";
const ARCHIVE = "outputs.tar.br";
const MANIFEST = "outputs-manifest.json";
/** Between a path and its details in a snapshot line (a name may hold a space or a tab). */
const SEPARATOR = "\u0001";
const SWAP_MARKS = [".restore-", ".restoring-", ".old-", ".failed-", ".outputs-stage-"];

const directories: string[] = [];

/** Makes everything under `directory` writable again, then removes it (a case leaves read-only trees). */
const forceRemove = (directory: string): void => {
    try {
        execFileSync("chmod", ["-R", "u+rwx", directory], { stdio: "ignore" });
    } catch {
        // already gone
    }

    rmSync(directory, { force: true, recursive: true });
};

// eslint-disable-next-line vitest/require-top-level-describe -- removes the directories every describe below creates
afterAll(() => {
    for (const directory of directories) {
        forceRemove(directory);
    }
});

const createBase = (): string => {
    const directory = mkdtempSync(join(tmpdir(), "outputs-parity-"));

    directories.push(directory);

    return directory;
};

const clock = { now: 1_700_000_000 };

interface PutOptions {
    mode?: number;
    mtime?: number;
}

/** Writes a file with a mode and an mtime of its own (distinct per call unless given). */
const put = (workspace: string, relative: string, content: Buffer | string = relative, options: PutOptions = {}): void => {
    const path = join(workspace, relative);

    clock.now += 7;

    const mtime = options.mtime ?? clock.now;

    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, content);

    if (options.mode !== undefined) {
        chmodSync(path, options.mode);
    }

    utimesSync(path, mtime, mtime);
};

const sha = (bytes: Buffer): string => createHash("sha256").update(bytes).digest("hex").slice(0, 12);

/** Every path under `root`: kind, permission bits, and for files the mtime in seconds, size and a digest. Never a directory's mtime. */
const snapshot = (root: string, relative = ""): string[] => {
    const lines: string[] = [];

    for (const name of readdirSync(join(root, relative)).toSorted()) {
        const child = relative === "" ? name : `${relative}/${name}`;
        const info = lstatSync(join(root, child));
        // eslint-disable-next-line no-bitwise -- permission bits
        const mode = (info.mode & 0o7777).toString(8);

        if (info.isDirectory()) {
            lines.push(`${child}/${SEPARATOR}d ${mode}`, ...snapshot(root, child));
        } else if (info.isSymbolicLink()) {
            lines.push(`${child}${SEPARATOR}l ${readlinkSync(join(root, child))}`);
        } else {
            lines.push(`${child}${SEPARATOR}f ${mode} ${Math.floor(info.mtimeMs / 1000)} ${info.size} ${sha(readFileSync(join(root, child)))}`);
        }
    }

    return lines;
};

/** The paths of a snapshot, without the details. */
const pathsOf = (lines: string[]): string[] => lines.map((line) => line.split(SEPARATOR)[0] as string);

/** Swap paths anywhere under `base`. */
const leftovers = (base: string, relative = ""): string[] => {
    const found: string[] = [];

    for (const name of readdirSync(join(base, relative))) {
        const child = relative === "" ? name : `${relative}/${name}`;

        if (SWAP_MARKS.some((mark) => name.includes(mark))) {
            found.push(child);
        }

        if (lstatSync(join(base, child)).isDirectory()) {
            found.push(...leftovers(base, child));
        }
    }

    return found;
};

interface ArchiveEntry {
    mode: string;
    mtime: number;
    name: string;
    sha: string;
    size: number;
}

/** The entries of an `outputs.tar.br`, read with the reader `Cache.restoreOutputs` uses. */
const archiveEntries = (entryDirectory: string): ArchiveEntry[] =>
    parseTar(new Uint8Array(brotliDecompressSync(readFileSync(join(entryDirectory, ARCHIVE))))).map((entry) => {
        return {
            mode: Number.parseInt(entry.attrs?.mode ?? "0", 8).toString(8),
            mtime: entry.attrs?.mtime ?? -1,
            name: entry.name,
            sha: sha(Buffer.from(entry.data ?? new Uint8Array())),
            size: entry.size,
        };
    });

type Kind = "rust" | "typescript";

interface Options {
    preserveMtime?: boolean;
    preservePerms?: boolean;
}

interface Case {
    /** Source workspace. */
    build: (workspace: string) => void;
    /** The restored tree has an mtime of its own and is compared without it. */
    ignoreMtime?: boolean;
    /** The manifest both writers store; `null`: nothing is stored. */
    manifest: string[] | null;
    /** Changes the stored entry before any restore. */
    mutate?: (entryDirectory: string) => void;
    options?: Options;
    /** Output specs handed to `Cache.put` (and resolved the same way for the Rust writer). */
    outputs: string[];
    /** The paths in the target after the restore (a directory has a trailing `/`). */
    paths?: string[];
    /** What the target workspace holds before the restore. */
    prepare?: (workspace: string) => void;
    /** Whether the restore answers `true`. */
    restored: boolean;
    /** TypeScript's restore leaves its `.old-` backup behind (it cannot remove a read-only old tree). */
    typescriptRestoreLeaves?: boolean;
    /** TypeScript's store leaves its `.outputs-stage-` directory behind (it cannot remove a staged read-only directory). */
    typescriptStoreLeaves?: boolean;
    /** The restore leaves the target exactly as it was. */
    untouched?: boolean;
    /** The archives of the two writers differ on purpose (a path over 100 bytes), so the restores are compared per writer. */
    writersDiffer?: boolean;
}

interface Outcome {
    leaves: string[];
    restored: boolean;
    tree: string[];
}

/** A file line without its mtime (the third detail). */
const stripMtime = (lines: string[]): string[] =>
    lines.map((line) => {
        const [path, details = ""] = line.split(SEPARATOR) as [string, string?];
        const parts = details.split(" ");

        if (parts[0] === "f") {
            parts[2] = "-";
        }

        return `${path}${SEPARATOR}${parts.join(" ")}`;
    });

interface Run {
    entries: Record<Kind, string | undefined>;
    outcomes: Record<`${Kind}/${Kind}`, Outcome>;
    stored: Record<Kind, string[] | null>;
    storeLeaves: Record<Kind, string[]>;
    untouched: string[];
}

/** Stores with both writers, restores every entry with both restorers into fresh targets. */
const run = async (case_: Case): Promise<Run> => {
    const base = createBase();
    const entries: Record<Kind, string | undefined> = { rust: undefined, typescript: undefined };
    const stored: Record<Kind, string[] | null> = { rust: null, typescript: null };
    const storeLeaves: Record<Kind, string[]> = { rust: [], typescript: [] };

    for (const kind of ["typescript", "rust"] as const) {
        const source = join(base, kind, "source");
        const cacheDirectory = join(base, kind, "cache");
        const entryDirectory = join(cacheDirectory, HASH);

        mkdirSync(source, { recursive: true });
        mkdirSync(cacheDirectory, { recursive: true });
        // The same mtimes in both source trees.
        clock.now = 1_700_000_000;
        case_.build(source);

        if (kind === "typescript") {
            // eslint-disable-next-line no-await-in-loop -- one case at a time: each step reads what the one before wrote
            await new Cache({ cacheDirectory, workspaceRoot: source }).put(HASH, "", case_.outputs, 0);

            stored[kind] = existsSync(join(entryDirectory, MANIFEST)) ? (JSON.parse(readFileSync(join(entryDirectory, MANIFEST), "utf8")) as string[]) : null;
        } else {
            mkdirSync(entryDirectory, { recursive: true });

            // eslint-disable-next-line no-await-in-loop -- one case at a time: each step reads what the one before wrote
            const written = nativeRunWriteOutputs(source, entryDirectory, await resolveOutputs(source, case_.outputs));

            expect(written.error ?? null).toBeNull();

            stored[kind] = written.manifest ?? null;

            if (stored[kind] !== null) {
                // The sidecar is what `JSON.stringify` writes, byte for byte.
                expect(readFileSync(join(entryDirectory, MANIFEST), "utf8")).toBe(JSON.stringify(stored[kind]));
            }
        }

        entries[kind] = existsSync(join(entryDirectory, ARCHIVE)) || existsSync(join(entryDirectory, MANIFEST)) ? entryDirectory : undefined;

        storeLeaves[kind] = leftovers(join(base, kind));

        case_.mutate?.(entryDirectory);
    }

    const outcomes = {} as Run["outcomes"];
    let untouched: string[] = [];

    for (const store of ["typescript", "rust"] as const) {
        for (const restorer of ["typescript", "rust"] as const) {
            const target = join(base, `${store}-${restorer}`, "target");

            mkdirSync(target, { recursive: true });
            clock.now = 1_800_000_000;
            case_.prepare?.(target);

            untouched = snapshot(target);

            const entryDirectory = join(base, store, "cache", HASH);
            let restored: boolean;

            if (restorer === "typescript") {
                // eslint-disable-next-line no-await-in-loop -- one case at a time: each step reads what the one before wrote
                restored = await new Cache({ cacheDirectory: join(base, store, "cache"), workspaceRoot: target }).restoreOutputs(HASH, [], case_.options);
            } else {
                const answer = nativeRunRestoreOutputs(target, entryDirectory, case_.options?.preserveMtime, case_.options?.preservePerms);

                restored = answer.restored;
            }

            outcomes[`${store}/${restorer}`] = {
                // What the restore left: swap paths in the target and its staging directory in the entry.
                leaves: [...leftovers(join(base, `${store}-${restorer}`)), ...readdirSync(entryDirectory).filter((name) => name.includes(".restore-"))],
                restored,
                tree: snapshot(target),
            };
        }
    }

    return { entries, outcomes, stored, storeLeaves, untouched };
};

const check = async (case_: Case): Promise<void> => {
    const { entries, outcomes, stored, storeLeaves, untouched } = await run(case_);
    // A backup TypeScript could not remove is a swap path in its tree; the trees are compared without it.
    const withoutSwaps = (lines: string[]): string[] => lines.filter((line) => !SWAP_MARKS.some((mark) => (line.split(SEPARATOR)[0] as string).includes(mark)));
    const normalise = (lines: string[]): string[] => withoutSwaps(case_.ignoreMtime ? stripMtime(lines) : lines);

    expect(stored.typescript).toStrictEqual(case_.manifest);
    expect(stored.rust).toStrictEqual(case_.manifest);
    expect(storeLeaves.rust, "the Rust writer leaves no staging directory").toStrictEqual([]);

    if (case_.typescriptStoreLeaves && !isRoot) {
        expect(storeLeaves.typescript.length, "TypeScript's writer leaves its staging directory").toBeGreaterThan(0);
    } else if (!case_.typescriptStoreLeaves) {
        expect(storeLeaves.typescript).toStrictEqual([]);
    }

    for (const [name, outcome] of Object.entries(outcomes)) {
        const restorer = name.split("/")[1];

        expect(outcome.restored, `${name} restored`).toBe(case_.restored);

        // The Rust restorer leaves no swap path; the TypeScript one leaves what the case says.
        if (restorer === "rust" || !case_.typescriptRestoreLeaves) {
            expect(outcome.leaves, `${name} leftovers`).toStrictEqual([]);
        } else if (!isRoot) {
            expect(outcome.leaves.length, `${name} leftovers`).toBeGreaterThan(0);
        }

        if (case_.untouched) {
            expect(outcome.tree, `${name} untouched`).toStrictEqual(untouched);
        }

        if (case_.paths) {
            expect(pathsOf(withoutSwaps(outcome.tree)), `${name} paths`).toStrictEqual(case_.paths);
        }
    }

    // Either restorer, same entry: the same tree.
    expect(normalise(outcomes["typescript/rust"].tree)).toStrictEqual(normalise(outcomes["typescript/typescript"].tree));
    expect(normalise(outcomes["rust/rust"].tree)).toStrictEqual(normalise(outcomes["rust/typescript"].tree));

    if (!case_.writersDiffer) {
        // Either writer, same restorer: the same tree, and the same files in the archive.
        expect(normalise(outcomes["rust/typescript"].tree)).toStrictEqual(normalise(outcomes["typescript/typescript"].tree));

        if (entries.typescript !== undefined && entries.rust !== undefined && existsSync(join(entries.typescript, ARCHIVE)) && case_.mutate === undefined) {
            expect(archiveEntries(entries.rust)).toStrictEqual(archiveEntries(entries.typescript));
        }
    }
};

/** Bytes brotli cannot shrink much, the same on every call. */
const pseudoRandomBytes = (length: number): Buffer => {
    const bytes = Buffer.allocUnsafe(length);
    let state = 0x9e_37_79_b9;

    for (let index = 0; index < length; index += 1) {
        /* eslint-disable no-bitwise -- xorshift32 */
        state ^= state << 13;
        state ^= state >>> 17;
        state ^= state << 5;
        /* eslint-enable no-bitwise */
        // eslint-disable-next-line no-bitwise -- keeps the low byte
        bytes[index] = state & 0xff;
    }

    return bytes;
};

const FULL_WIDTH_TILDE = String.fromCodePoint(0xff_5e);

const sources = {
    mixed: (workspace: string): void => {
        put(workspace, "dist/index.js", "console.log(1)\n");
        put(workspace, "dist/sub/deep/util.js", "export const a = 1;\n");
        put(workspace, "dist/sub/other.js", "other");
        put(workspace, ".hidden", "keep");
    },
};

describe.skipIf(isWindows)("outputs, stored by one side and restored by the other", () => {
    it("a plain output directory over an empty workspace", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                sources.mixed(workspace);
                put(workspace, "src/main.ts", "source");
            },
            manifest: ["dist"],
            outputs: ["dist"],
            paths: ["dist/", "dist/index.js", "dist/sub/", "dist/sub/deep/", "dist/sub/deep/util.js", "dist/sub/other.js"],
            restored: true,
        });
    });

    it("keeps mode and mtime of files, read-only and executable ones included", async () => {
        expect.hasAssertions();

        const mtime = 1_650_000_123;

        await check({
            build: (workspace) => {
                put(workspace, "dist/ro.txt", "read only", { mode: 0o444, mtime });
                put(workspace, "dist/run.sh", "#!/bin/sh\n", { mode: 0o755, mtime: mtime + 1 });
                put(workspace, "dist/private.txt", "secret", { mode: 0o600, mtime: mtime + 2 });
                put(workspace, "dist/world.txt", "w", { mode: 0o666, mtime: mtime + 3 });
            },
            manifest: ["dist"],
            outputs: ["dist"],
            paths: ["dist/", "dist/private.txt", "dist/ro.txt", "dist/run.sh", "dist/world.txt"],
            restored: true,
        });

        // The values themselves, not just the two sides agreeing.
        const { outcomes } = await run({
            build: (workspace) => {
                put(workspace, "dist/ro.txt", "read only", { mode: 0o444, mtime });
                put(workspace, "dist/run.sh", "#!/bin/sh\n", { mode: 0o755, mtime: mtime + 1 });
            },
            manifest: ["dist"],
            outputs: ["dist"],
            restored: true,
        });

        for (const outcome of Object.values(outcomes)) {
            expect(outcome.tree).toContain(`dist/ro.txt${SEPARATOR}f 444 ${mtime} 9 ${sha(Buffer.from("read only"))}`);
            expect(outcome.tree).toContain(`dist/run.sh${SEPARATOR}f 755 ${mtime + 1} 10 ${sha(Buffer.from("#!/bin/sh\n"))}`);
        }
    });

    it("sub-second mtimes land on the same second in both archives", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                // Just under, on and just over a second, and half a millisecond below one.
                for (const [name, fraction] of [["under", 0.9997], ["half", 0.5], ["over", 0.0004], ["edge", 0.9995], ["below-edge", 0.999_49], ["whole", 0]] as const) {
                    put(workspace, `dist/${name}.txt`, name, { mtime: 1_700_000_000 + fraction });
                }
            },
            manifest: ["dist"],
            outputs: ["dist"],
            restored: true,
        });
    });

    it("keeps a setuid and a sticky bit as the platform lets a created file have them", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                put(workspace, "dist/setuid", "s", { mode: 0o4755 });
                put(workspace, "dist/sticky", "t", { mode: 0o1644 });
            },
            manifest: ["dist"],
            outputs: ["dist"],
            restored: true,
        });
    });

    it("restores modes and mtimes when the options are off as the TypeScript side does", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                put(workspace, "dist/ro.txt", "r", { mode: 0o444 });
                put(workspace, "dist/run.sh", "x", { mode: 0o755 });
            },
            ignoreMtime: true,
            manifest: ["dist"],
            options: { preserveMtime: false, preservePerms: false },
            outputs: ["dist"],
            restored: true,
        });
    });

    it("nested outputs swap at their own paths and leave the siblings", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                put(workspace, "packages/x/dist/x.js", "x");
                put(workspace, "packages/x/src/x.ts", "source x");
                put(workspace, "packages/y/dist/y.js", "y");
            },
            manifest: ["packages/x/dist"],
            outputs: ["packages/x/dist"],
            paths: [
                "packages/",
                "packages/x/",
                "packages/x/dist/",
                "packages/x/dist/x.js",
                "packages/x/src/",
                "packages/x/src/x.ts",
                "packages/y/",
                "packages/y/dist/",
                "packages/y/dist/stale.js",
            ],
            prepare: (workspace) => {
                put(workspace, "packages/x/dist/stale.js", "stale");
                put(workspace, "packages/x/src/x.ts", "edited");
                put(workspace, "packages/y/dist/stale.js", "other project");
            },
            restored: true,
        });
    });

    it("several outputs that share a parent", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                put(workspace, "packages/x/dist/x.js", "x");
                put(workspace, "packages/y/dist/y.js", "y");
                put(workspace, "packages/y/types/y.d.ts", "types");
                put(workspace, "packages/y/src/y.ts", "src");
            },
            manifest: ["packages/x/dist", "packages/y/dist", "packages/y/types"],
            outputs: ["packages/x/dist", "packages/y/dist", "packages/y/types"],
            paths: [
                "packages/",
                "packages/x/",
                "packages/x/dist/",
                "packages/x/dist/x.js",
                "packages/y/",
                "packages/y/dist/",
                "packages/y/dist/y.js",
                "packages/y/src/",
                "packages/y/src/y.ts",
                "packages/y/types/",
                "packages/y/types/y.d.ts",
            ],
            prepare: (workspace) => {
                put(workspace, "packages/y/src/y.ts", "src");
                put(workspace, "packages/y/types/old.d.ts", "old");
            },
            restored: true,
        });
    });

    it("a single file as an output", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                put(workspace, "out/report.json", "{}");
                put(workspace, "out/other.json", "{}");
            },
            manifest: ["out/report.json"],
            outputs: ["out/report.json"],
            paths: ["out/", "out/other.json", "out/report.json"],
            prepare: (workspace) => {
                put(workspace, "out/report.json", "old report");
                put(workspace, "out/other.json", "kept");
            },
            restored: true,
        });
    });

    it("names with a space, a multibyte letter and an emoji, and the code unit order of the archive", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                // U+FF5E sorts after the emoji in UTF-16 code units and before it in UTF-8 bytes.
                for (const name of ["a b.txt", "ünï cödé.txt", "日本語/ファイル.txt", "😀.txt", `${FULL_WIDTH_TILDE}.txt`, "B.txt", "a/z.txt", "a.txt", "quote\".txt", "tab\tname.txt"]) {
                    put(workspace, `dist/${name}`, name);
                }
            },
            manifest: ["dist"],
            outputs: ["dist"],
            restored: true,
        });
    });

    it("an output whose own name has a space and a multibyte letter", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                put(workspace, "build out/ü日/file.txt", "x");
            },
            manifest: ["build out/ü日"],
            outputs: ["build out/ü日"],
            paths: ["build out/", "build out/ü日/", "build out/ü日/file.txt"],
            restored: true,
        });
    });

    it("dotfiles in an output are archived", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                put(workspace, "dist/.cache/entry", "c");
                put(workspace, "dist/.env", "e");
                put(workspace, "dist/visible", "v");
            },
            manifest: ["dist"],
            outputs: ["dist"],
            paths: ["dist/", "dist/.cache/", "dist/.cache/entry", "dist/.env", "dist/visible"],
            restored: true,
        });
    });

    it("a 0-byte file is archived but never restored", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                put(workspace, "dist/zero.txt", "");
                put(workspace, "dist/full.txt", "full");
            },
            manifest: ["dist"],
            outputs: ["dist"],
            paths: ["dist/", "dist/full.txt"],
            restored: true,
        });
    });

    it("an output that is only a 0-byte file fails its restore and leaves the existing file", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                put(workspace, "marker", "");
            },
            manifest: ["marker"],
            outputs: ["marker"],
            paths: ["marker"],
            prepare: (workspace) => {
                put(workspace, "marker", "existing");
            },
            restored: false,
            untouched: true,
        });
    });

    it("an empty directory is dropped, and an output that is only empty directories fails its restore", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                put(workspace, "dist/file.txt", "f");
                mkdirSync(join(workspace, "dist/empty/deeper"), { recursive: true });
            },
            manifest: ["dist"],
            outputs: ["dist"],
            paths: ["dist/", "dist/file.txt"],
            restored: true,
        });

        await check({
            build: (workspace) => {
                mkdirSync(join(workspace, "hollow/inner"), { recursive: true });
            },
            manifest: ["hollow"],
            outputs: ["hollow"],
            prepare: (workspace) => {
                put(workspace, "hollow/old.txt", "old");
            },
            restored: false,
            untouched: true,
        });
    });

    it("a symlink is skipped, and an output that is a symlink fails its restore", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                put(workspace, "dist/real.txt", "real");
                put(workspace, "elsewhere/target.txt", "t");
                symlinkSync("real.txt", join(workspace, "dist/link.txt"));
                symlinkSync("../elsewhere", join(workspace, "dist/linked-dir"));
                symlinkSync("missing", join(workspace, "dist/dangling"));
            },
            manifest: ["dist"],
            outputs: ["dist"],
            paths: ["dist/", "dist/real.txt"],
            restored: true,
        });

        await check({
            build: (workspace) => {
                put(workspace, "target.txt", "t");
                put(workspace, "dist/f", "f");
                symlinkSync("target.txt", join(workspace, "link"));
            },
            manifest: ["dist", "link"],
            outputs: ["dist", "link"],
            prepare: (workspace) => {
                put(workspace, "dist/old", "old");
            },
            restored: false,
            untouched: true,
        });
    });

    it("a directory replaces a file of the same name and the reverse", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                put(workspace, "dist/a", "file a");
            },
            manifest: ["dist"],
            outputs: ["dist"],
            paths: ["dist/", "dist/a"],
            prepare: (workspace) => {
                // `dist` is a file here; inside the archive it is a directory.
                put(workspace, "dist", "i am a file");
            },
            restored: true,
        });

        await check({
            build: (workspace) => {
                put(workspace, "out", "i am a file");
            },
            manifest: ["out"],
            outputs: ["out"],
            paths: ["out"],
            prepare: (workspace) => {
                put(workspace, "out/inner/deep.txt", "directory");
            },
            restored: true,
        });
    });

    it("an output that does not exist stores nothing and restores as a no-op", async () => {
        expect.hasAssertions();

        // Only the existing one is in the manifest.
        await check({
            build: (workspace) => {
                put(workspace, "dist/a.js", "a");
            },
            manifest: ["dist"],
            outputs: ["dist", "missing", "also/missing/dir"],
            paths: ["dist/", "dist/a.js"],
            restored: true,
        });

        // None: no archive, no manifest, and a restore of an entry without outputs succeeds.
        await check({
            build: () => {},
            manifest: null,
            outputs: ["dist", "missing"],
            paths: ["keep.txt"],
            prepare: (workspace) => {
                put(workspace, "keep.txt", "kept");
            },
            restored: true,
            untouched: true,
        });
    });

    it("a restore over an existing tree replaces it whole", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                put(workspace, "dist/new.js", "new");
                put(workspace, "dist/shared.js", "from the archive");
            },
            manifest: ["dist"],
            outputs: ["dist"],
            paths: ["dist/", "dist/new.js", "dist/shared.js"],
            prepare: (workspace) => {
                put(workspace, "dist/stale.js", "stale");
                put(workspace, "dist/shared.js", "old");
                put(workspace, "dist/old/dir/file.js", "old");
            },
            restored: true,
        });
    });

    it("a restore over a read-only tree replaces it (TypeScript leaves the old tree behind, Rust does not)", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                put(workspace, "dist/new.js", "new");
            },
            manifest: ["dist"],
            outputs: ["dist"],
            paths: ["dist/", "dist/new.js"],
            prepare: (workspace) => {
                put(workspace, "dist/locked/file.js", "locked", { mode: 0o444 });
                put(workspace, "dist/ro.js", "ro", { mode: 0o444 });
                chmodSync(join(workspace, "dist/locked"), 0o555);
                chmodSync(join(workspace, "dist"), 0o555);
            },
            restored: true,
            typescriptRestoreLeaves: true,
        });
    });

    it("a directory with a read-only file and a read-only subdirectory as the output", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                put(workspace, "dist/locked/file.js", "locked", { mode: 0o444 });
                chmodSync(join(workspace, "dist/locked"), 0o555);
                put(workspace, "dist/open.js", "open");
            },
            manifest: ["dist"],
            outputs: ["dist"],
            restored: true,
            typescriptStoreLeaves: true,
        });
    });
});

describe.skipIf(isWindows)("outputs, damaged entries", () => {
    const stored = (workspace: string): void => {
        put(workspace, "dist/a.js", "new a");
        put(workspace, "dist/b.js", "new b");
    };
    const prepare = (workspace: string): void => {
        put(workspace, "dist/a.js", "existing");
        put(workspace, "dist/stale.js", "stale");
        put(workspace, "keep/me.txt", "kept");
    };

    it.each([
        ["garbage bytes", (directory: string) => { writeFileSync(join(directory, ARCHIVE), "garbage garbage garbage garbage"); }],
        ["an empty file", (directory: string) => { writeFileSync(join(directory, ARCHIVE), ""); }],
        ["a truncated stream", (directory: string) => { truncateSync(join(directory, ARCHIVE), Math.floor(readFileSync(join(directory, ARCHIVE)).length / 2)); }],
        ["a stream that is not a tar", (directory: string) => { writeFileSync(join(directory, ARCHIVE), brotliCompressSync(Buffer.from("this is not a tar archive".repeat(60)))); }],
    ])("%s as the archive fails with the tree untouched", async (_name, mutate) => {
        expect.hasAssertions();

        await check({
            build: stored,
            manifest: ["dist"],
            mutate,
            outputs: ["dist"],
            prepare,
            restored: false,
            untouched: true,
        });
    });

    it("a missing manifest fails with the tree untouched", async () => {
        expect.hasAssertions();

        await check({
            build: stored,
            manifest: ["dist"],
            mutate: (directory) => { rmSync(join(directory, MANIFEST)); },
            outputs: ["dist"],
            prepare,
            restored: false,
            untouched: true,
        });
    });

    it("an archive without its manifest fails even when the archive is fine", async () => {
        expect.hasAssertions();

        await check({
            build: stored,
            manifest: ["dist"],
            mutate: (directory) => { writeFileSync(join(directory, MANIFEST), ""); },
            outputs: ["dist"],
            prepare,
            restored: false,
            untouched: true,
        });
    });

    it.each([
        ["`.`", ["."]],
        ["an empty path", [""]],
        ["`./`", ["./"]],
        ["`dist` and `.`", ["dist", "."]],
        ["a path above the workspace", ["../escape"]],
        ["an absolute path", ["/etc"]],
        ["a path that is not in the archive", ["dist/missing.js"]],
        ["the same path twice", ["dist", "dist"]],
        ["nothing", "not json"],
        ["an object", { dist: 1 }],
        ["a string", "dist"],
        ["a number in the array", ["dist", 5]],
        ["null", null],
    ])("a manifest naming %s fails with the tree untouched", async (_name, manifest) => {
        expect.hasAssertions();

        await check({
            build: stored,
            manifest: ["dist"],
            mutate: (directory) => { writeFileSync(join(directory, MANIFEST), typeof manifest === "string" && manifest === "not json" ? manifest : JSON.stringify(manifest)); },
            outputs: ["dist"],
            prepare,
            restored: false,
            untouched: true,
        });
    });

    it("an empty manifest array succeeds and does nothing", async () => {
        expect.hasAssertions();

        await check({
            build: stored,
            manifest: ["dist"],
            mutate: (directory) => { writeFileSync(join(directory, MANIFEST), "[]"); },
            outputs: ["dist"],
            prepare,
            restored: true,
            untouched: true,
        });
    });

    it("a trailing slash in the manifest names the same path", async () => {
        expect.hasAssertions();

        await check({
            build: stored,
            manifest: ["dist"],
            mutate: (directory) => { writeFileSync(join(directory, MANIFEST), JSON.stringify(["dist/"])); },
            outputs: ["dist"],
            paths: ["dist/", "dist/a.js", "dist/b.js", "keep/", "keep/me.txt"],
            prepare,
            restored: true,
        });
    });
});

/** An entry whose archive is built by hand, to put names in it that the writers never produce. */
const rawEntry = (files: { data: string; name: string }[], manifest: string[]): ((directory: string) => void) => (directory: string): void => {
    const tar = createTar(files.map((file) => { return { attrs: { mode: "644", mtime: 1_700_000_000_000 }, data: file.data, name: file.name }; }));

    writeFileSync(join(directory, ARCHIVE), brotliCompressSync(Buffer.from(tar)));
    writeFileSync(join(directory, MANIFEST), JSON.stringify(manifest));
};

describe.skipIf(isWindows)("outputs, archive entries with unusual names", () => {
    const prepare = (workspace: string): void => {
        put(workspace, "dist/old.txt", "old");
    };

    it.each([
        ["../x", "x"],
        ["../../x/y", "x/y"],
        ["/abs.txt", "abs.txt"],
        ["a/../../b", "b"],
        ["./dist/c.txt", "dist/c.txt"],
        [String.raw`dist\d.txt`, "dist/d.txt"],
        ["C:/e.txt", "e.txt"],
    ])("%j is sanitised to %j and never written outside the extraction", async (name, extractedAs) => {
        expect.hasAssertions();

        const entryBase = createBase();
        const results: Outcome[] = [];

        for (const restorer of ["typescript", "rust"] as const) {
            const target = join(entryBase, restorer, "target");
            const cacheDirectory = join(entryBase, restorer, "cache");
            const entryDirectory = join(cacheDirectory, HASH);

            mkdirSync(target, { recursive: true });
            mkdirSync(entryDirectory, { recursive: true });
            prepare(target);
            rawEntry([{ data: "kept", name: "dist/keep.txt" }, { data: "extra", name }], ["dist"])(entryDirectory);

            const restored
                = restorer === "typescript"
                    // eslint-disable-next-line no-await-in-loop -- one case at a time: each step reads what the one before wrote
                    ? await new Cache({ cacheDirectory, workspaceRoot: target }).restoreOutputs(HASH, [])
                    : nativeRunRestoreOutputs(target, entryDirectory, undefined, undefined).restored;

            results.push({ leaves: leftovers(join(entryBase, restorer)), restored, tree: snapshot(target) });

            // Nothing was written next to the workspace or the cache.
            expect(readdirSync(join(entryBase, restorer)).toSorted()).toStrictEqual(["cache", "target"]);
        }

        const [typescript, rust] = results as [Outcome, Outcome];

        expect(typescript.restored).toBe(true);
        expect(rust.restored).toBe(true);
        expect(rust.tree).toStrictEqual(typescript.tree);
        expect(pathsOf(rust.tree)).toStrictEqual(["dist/", "dist/keep.txt", ...(extractedAs.startsWith("dist/") ? [extractedAs] : [])].toSorted());
        expect(rust.leaves).toStrictEqual([]);
        expect(typescript.leaves).toStrictEqual([]);
    });

    it.each([[".."], ["/"], ["../"]])("%j alone is refused and the tree stays", async (name) => {
        expect.hasAssertions();

        const entryBase = createBase();

        for (const restorer of ["typescript", "rust"] as const) {
            const target = join(entryBase, restorer, "target");
            const cacheDirectory = join(entryBase, restorer, "cache");
            const entryDirectory = join(cacheDirectory, HASH);

            mkdirSync(target, { recursive: true });
            mkdirSync(entryDirectory, { recursive: true });
            prepare(target);
            rawEntry([{ data: "kept", name: "dist/keep.txt" }, { data: "extra", name }], ["dist"])(entryDirectory);

            const before = snapshot(target);
            const restored
                = restorer === "typescript"
                    // eslint-disable-next-line no-await-in-loop -- one case at a time: each step reads what the one before wrote
                    ? await new Cache({ cacheDirectory, workspaceRoot: target }).restoreOutputs(HASH, [])
                    : nativeRunRestoreOutputs(target, entryDirectory, undefined, undefined).restored;

            expect(restored).toBe(false);
            expect(snapshot(target)).toStrictEqual(before);
            expect(leftovers(join(entryBase, restorer))).toStrictEqual([]);
            expect(readdirSync(join(entryBase, restorer)).toSorted()).toStrictEqual(["cache", "target"]);
        }
    });
});

describe.skipIf(isWindows)("outputs, paths over 100 bytes", () => {
    // `dist/` + 60 + `/` + 60 + `/file.txt`: 5 + 60 + 1 + 60 + 9 = 135 bytes.
    const deep = `dist/${"d".repeat(60)}/${"e".repeat(60)}/file.txt`;

    it("a long path is stored cut to 100 bytes by TypeScript and whole by Rust, and each restorer restores what it is given", async () => {
        expect.hasAssertions();

        const { entries, outcomes } = await run({
            build: (workspace) => {
                put(workspace, deep, "long");
                put(workspace, "dist/short.txt", "short");
            },
            manifest: ["dist"],
            outputs: ["dist"],
            restored: true,
        });

        // What Node's writer put in the archive: the name cut at the 100-byte field, no long-name entry.
        const typescriptNames = archiveEntries(entries.typescript as string).map((entry) => entry.name);

        expect(typescriptNames).toStrictEqual([deep.slice(0, 100), "dist/short.txt"]);
        // What the Rust writer put in: the whole name (a GNU long-name entry the TypeScript reader understands).
        expect(archiveEntries(entries.rust as string).map((entry) => entry.name)).toStrictEqual([deep, "dist/short.txt"]);

        // TypeScript's own restore is wrong for a long path (a file with the cut name); Rust restores the same tree.
        expect(pathsOf(outcomes["typescript/typescript"].tree)).toContain(deep.slice(0, 100));
        expect(pathsOf(outcomes["typescript/typescript"].tree)).not.toContain(deep);
        expect(outcomes["typescript/rust"].tree).toStrictEqual(outcomes["typescript/typescript"].tree);

        // A Rust archive restores with the full path in both restorers.
        expect(pathsOf(outcomes["rust/typescript"].tree)).toContain(deep);
        expect(outcomes["rust/rust"].tree).toStrictEqual(outcomes["rust/typescript"].tree);
        expect(outcomes["rust/rust"].leaves).toStrictEqual([]);
        expect(outcomes["typescript/rust"].leaves).toStrictEqual([]);
    });

    it("a name of exactly 100 bytes fits and one of 101 is cut, both ways", async () => {
        expect.hasAssertions();

        const fits = `dist/${"f".repeat(95)}`;
        const cut = `dist/${"c".repeat(96)}`;

        expect(Buffer.byteLength(fits)).toBe(100);
        expect(Buffer.byteLength(cut)).toBe(101);

        const { entries, outcomes } = await run({
            build: (workspace) => {
                put(workspace, fits, "fits");
                put(workspace, cut, "cut");
            },
            manifest: ["dist"],
            outputs: ["dist"],
            restored: true,
        });

        expect(archiveEntries(entries.typescript as string).map((entry) => entry.name)).toStrictEqual([cut.slice(0, 100), fits]);
        expect(archiveEntries(entries.rust as string).map((entry) => entry.name)).toStrictEqual([cut, fits]);
        expect(pathsOf(outcomes["typescript/rust"].tree)).toStrictEqual(pathsOf(outcomes["typescript/typescript"].tree));
        expect(pathsOf(outcomes["rust/rust"].tree)).toStrictEqual(["dist/", cut, fits]);
        expect(pathsOf(outcomes["rust/typescript"].tree)).toStrictEqual(["dist/", cut, fits]);
        expect(outcomes["typescript/rust"].restored).toBe(true);
        expect(Object.values(outcomes).flatMap((outcome) => outcome.leaves)).toStrictEqual([]);
    });

    it("a name cut inside a multibyte letter is cut before it", async () => {
        expect.hasAssertions();

        // `dist/` + 94 ASCII bytes + a 3-byte letter: the letter spans bytes 99 to 101.
        const name = `dist/${"m".repeat(94)}日.txt`;

        expect(Buffer.byteLength(name)).toBeGreaterThan(100);

        const { entries, outcomes } = await run({
            build: (workspace) => {
                put(workspace, name, "multibyte");
            },
            manifest: ["dist"],
            outputs: ["dist"],
            restored: true,
        });

        const cutName = archiveEntries(entries.typescript as string)[0]?.name as string;

        expect(Buffer.byteLength(cutName)).toBeLessThanOrEqual(100);
        expect(name.startsWith(cutName)).toBe(true);
        expect(outcomes["typescript/rust"].tree).toStrictEqual(outcomes["typescript/typescript"].tree);
        expect(pathsOf(outcomes["rust/typescript"].tree)).toContain(name);
        expect(Object.values(outcomes).flatMap((outcome) => outcome.leaves)).toStrictEqual([]);
    });
});

describe.skipIf(isWindows)("outputs, a large tree", () => {
    it("3000 files across 40 directories, with binary and large files", async () => {
        expect.hasAssertions();

        await check({
            build: (workspace) => {
                for (let index = 0; index < 3000; index += 1) {
                    put(workspace, `dist/d${String(index % 40).padStart(2, "0")}/f${index}.txt`, `file ${index}\n`.repeat((index % 7) + 1), {
                        mode: index % 11 === 0 ? 0o755 : 0o644,
                    });
                }

                // Incompressible, a few MB, and past the 512-byte block boundary by a little.
                put(workspace, "dist/blob.bin", pseudoRandomBytes(2_000_003));
                put(workspace, "dist/block-512.bin", Buffer.alloc(512, 7));
                put(workspace, "dist/block-513.bin", Buffer.alloc(513, 8));
            },
            manifest: ["dist"],
            outputs: ["dist"],
            restored: true,
        });
    }, 120_000);
});

describe.skipIf(isWindows)("outputs, written entries are complete", () => {
    it("the Rust writer leaves exactly the archive and the manifest, and nothing else in the entry directory", async () => {
        expect.hasAssertions();

        const base = createBase();
        const source = join(base, "source");
        const entryDirectory = join(base, "entry");

        mkdirSync(source);
        mkdirSync(entryDirectory);
        put(source, "dist/a.js", "a");

        const written = nativeRunWriteOutputs(source, entryDirectory, ["dist"]);

        expect(written.manifest).toStrictEqual(["dist"]);
        expect(readdirSync(entryDirectory).toSorted()).toStrictEqual([MANIFEST, ARCHIVE]);
        expect(readdirSync(source).toSorted()).toStrictEqual(["dist"]);
    });

    it("the Rust writer takes only plain relative paths", () => {
        expect.hasAssertions();

        const base = createBase();
        const source = join(base, "source");
        const entryDirectory = join(base, "entry");

        mkdirSync(source);
        mkdirSync(entryDirectory);
        put(source, "dist/a.js", "a");
        put(base, "outside.txt", "outside");

        const written = nativeRunWriteOutputs(source, entryDirectory, ["", ".", "../outside.txt", "/etc/hosts", "dist/../../outside.txt"]);

        expect(written.manifest ?? null).toBeNull();
        expect(readdirSync(entryDirectory)).toStrictEqual([]);
    });

    it("the Rust writer fails with a message when the entry directory is not there", () => {
        expect.hasAssertions();

        const base = createBase();
        const source = join(base, "source");

        mkdirSync(source);
        put(source, "dist/a.js", "a");

        const written = nativeRunWriteOutputs(source, join(base, "no-such-directory"), ["dist"]);

        expect(written.error).toMatch(/^outputs write failed: /);
        expect(written.manifest ?? null).toBeNull();
    });

    it("a restore of an entry directory without an archive succeeds", () => {
        expect.hasAssertions();

        const base = createBase();
        const target = join(base, "target");
        const entryDirectory = join(base, "entry");

        mkdirSync(target);
        mkdirSync(entryDirectory);
        put(target, "keep", "k");

        expect(nativeRunRestoreOutputs(target, entryDirectory).restored).toBe(true);
        expect(snapshot(target)).toHaveLength(1);
    });
});
