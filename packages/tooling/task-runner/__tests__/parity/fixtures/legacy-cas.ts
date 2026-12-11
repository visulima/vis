/* eslint-disable */
// The TypeScript CAS (`src/cas/digest.ts`, `store.ts`, `action-cache.ts`) before it moved to `native/core/src/cas.rs`,
// kept as the oracle of `cas-parity.test.ts`.
import { createHash } from "node:crypto";
import { createReadStream, createWriteStream } from "node:fs";
import { mkdir, readFile, rename, rm, stat, utimes, writeFile } from "node:fs/promises";
import { pipeline } from "node:stream/promises";

import { dirname } from "@visulima/path";

import type { ActionResult, CasDigest } from "../../../src/backends/types";
import { acEntryPath, casBlobPath, taskHashIndexPath, tmpDirectory } from "../../../src/cas/paths";
import { uniqueId } from "../../../src/utils";


/**
 * Compute the sha256 digest of a buffer's bytes. Lowercase hex, matching
 * REAPI's `Digest.hash` format. Used for synchronous payloads (small
 * AC metadata, action proto bytes) where streaming isn't worth it.
 */
export const digestBuffer = (bytes: Buffer): CasDigest => {
    const hash = createHash("sha256").update(bytes).digest("hex");

    return { hash, sizeBytes: bytes.byteLength };
};

/**
 * Compute the sha256 digest of a file's contents by streaming. Avoids
 * loading multi-hundred-MB outputs into memory. Returns `undefined`
 * when the file can't be opened (caller decides whether that's fatal).
 */
export const digestFile = async (filePath: string): Promise<CasDigest | undefined> => {
    try {
        const { size } = await stat(filePath);
        const hasher = createHash("sha256");
        const source = createReadStream(filePath);

        for await (const chunk of source) {
            hasher.update(chunk as Buffer);
        }

        return { hash: hasher.digest("hex"), sizeBytes: size };
    } catch {
        return undefined;
    }
};



/**
 * Returns `true` if the CAS blob already exists on disk for the given
 * digest. Caller uses this for `FindMissingBlobs`-style elision and to
 * avoid re-uploading bytes the local cache already holds.
 */
export const containsBlob = async (root: string, digest: CasDigest): Promise<boolean> => {
    try {
        const stats = await stat(casBlobPath(root, digest.hash));

        return stats.isFile() && stats.size === digest.sizeBytes;
    } catch {
        return false;
    }
};

/**
 * Stream a CAS blob from a source path into the store. The blob is
 * staged under `v2/tmp/` and renamed into `v2/cas/&lt;aa>/&lt;digest>` after
 * the bytes land. Idempotent: a concurrent writer racing on the same
 * digest results in two POSIX renames over byte-identical content,
 * which is atomic per POSIX. On Windows we treat `EEXIST` as success.
 *
 * `digest.hash` is trusted — the caller is responsible for computing
 * the sha256 of the source file first. Re-hashing here would double
 * the IO on every put.
 */
export const putBlobFromFile = async (root: string, digest: CasDigest, sourcePath: string): Promise<void> => {
    const finalPath = casBlobPath(root, digest.hash);

    if (await containsBlob(root, digest)) {
        await touchBlob(root, digest).catch(() => {});

        return;
    }

    const stagingPath = await stageBlob(root, sourcePath);

    try {
        await mkdir(dirname(finalPath), { recursive: true });
        await rename(stagingPath, finalPath);
    } catch (error) {
        await rm(stagingPath, { force: true }).catch(() => {});

        if (!isAlreadyExistsError(error)) {
            throw error;
        }
    }
};

/**
 * Same as {@link putBlobFromFile} but for in-memory bytes. Used for
 * tiny payloads (the AC entry's stdout digest, tree protos) where
 * streaming would be more code than it's worth.
 */
export const putBlobFromBytes = async (root: string, digest: CasDigest, bytes: Buffer): Promise<void> => {
    const finalPath = casBlobPath(root, digest.hash);

    if (await containsBlob(root, digest)) {
        await touchBlob(root, digest).catch(() => {});

        return;
    }

    const tmpDirectoryPath = tmpDirectory(root);
    const stagingPath = `${tmpDirectoryPath}/${uniqueId()}`;

    await mkdir(tmpDirectoryPath, { recursive: true });
    await writeFile(stagingPath, bytes);

    try {
        await mkdir(dirname(finalPath), { recursive: true });
        await rename(stagingPath, finalPath);
    } catch (error) {
        await rm(stagingPath, { force: true }).catch(() => {});

        if (!isAlreadyExistsError(error)) {
            throw error;
        }
    }
};

/**
 * Materialize a CAS blob to a destination path. Streams; safe for
 * large outputs. Returns `false` if the blob isn't in the local store.
 */
export const fetchBlobToFile = async (root: string, digest: CasDigest, destinationPath: string): Promise<boolean> => {
    const sourcePath = casBlobPath(root, digest.hash);

    try {
        await stat(sourcePath);
    } catch {
        return false;
    }

    await mkdir(dirname(destinationPath), { recursive: true });
    await pipeline(createReadStream(sourcePath), createWriteStream(destinationPath));
    await touchBlob(root, digest).catch(() => {});

    return true;
};

/**
 * Verify a blob's bytes match its expected digest. Used during legacy
 * → v2 migration where we trust nothing — sha256 every staged file
 * before the rename so a bit-flipped legacy artifact doesn't poison
 * the new CAS.
 */
export const verifyBlob = async (filePath: string, expected: CasDigest): Promise<boolean> => {
    const computed = await digestFile(filePath);

    return computed?.hash === expected.hash && computed.sizeBytes === expected.sizeBytes;
};

/**
 * Bump mtime/atime on a blob. Drives mark-and-sweep GC: the sweeper
 * evicts blobs whose mtime is older than `maxCacheAge` AND not
 * referenced by any AC entry. Touching on hit means LRU tracks real
 * usage rather than write-time.
 */
export const touchBlob = async (root: string, digest: CasDigest): Promise<void> => {
    const now = new Date();

    await utimes(casBlobPath(root, digest.hash), now, now);
};

const stageBlob = async (root: string, sourcePath: string): Promise<string> => {
    const tmpDirectoryPath = tmpDirectory(root);
    const stagingPath = `${tmpDirectoryPath}/${uniqueId()}`;

    await mkdir(tmpDirectoryPath, { recursive: true });

    try {
        await pipeline(createReadStream(sourcePath), createWriteStream(stagingPath));
    } catch (error) {
        // Pipeline failure (ENOSPC, source vanished mid-copy, write
        // stream error) used to leak the half-written staging file
        // in `v2/tmp/` because the cleanup lived in
        // `putBlobFromFile`'s try/catch, which never runs if
        // `stageBlob` itself throws.
        await rm(stagingPath, { force: true }).catch(() => {});

        throw error;
    }

    return stagingPath;
};

const isAlreadyExistsError = (error: unknown): boolean => {
    if (typeof error !== "object" || error === null) {
        return false;
    }

    const { code } = error as { code?: string };

    return code === "EEXIST" || code === "ENOTEMPTY";
};



/**
 * Atomically write an `ActionResult` JSON entry. Existence of the
 * final file = commit, replacing the legacy `.commit` marker for v2
 * entries. tmp + rename means concurrent writers either both produce
 * the same logical entry (rename overwrite) or one wins cleanly.
 *
 * The serialised JSON is human-readable: easier to inspect when
 * something goes sideways during local cache debugging.
 */
export const writeActionEntry = async (root: string, actionHash: string, result: ActionResult): Promise<void> => {
    const finalPath = acEntryPath(root, actionHash);
    const tmpDirectoryPath = tmpDirectory(root);
    const stagingPath = `${tmpDirectoryPath}/${uniqueId()}`;

    await mkdir(tmpDirectoryPath, { recursive: true });
    await mkdir(dirname(finalPath), { recursive: true });

    const payload = `${JSON.stringify(result, null, 2)}\n`;

    await writeFile(stagingPath, payload);

    try {
        await rename(stagingPath, finalPath);
    } catch (error) {
        await rm(stagingPath, { force: true }).catch(() => {});

        throw error;
    }
};

/**
 * Read an `ActionResult` JSON entry. Returns `null` on miss or any
 * parse failure — the caller treats both as a cache miss and falls
 * back to executing the task. Touches the entry on hit so age-based
 * GC reflects real usage.
 */
export const readActionEntry = async (root: string, actionHash: string): Promise<ActionResult | null> => {
    const path = acEntryPath(root, actionHash);

    try {
        const content = await readFile(path, "utf8");
        const parsed = JSON.parse(content) as ActionResult;
        const now = new Date();

        await utimes(path, now, now).catch(() => {});

        return parsed;
    } catch {
        return null;
    }
};

/**
 * Persist the bridge from a task hash (xxh3-128) to an action digest
 * (sha256). Lets `Cache.get(taskHash)` jump straight to an AC entry
 * without recomputing the action proto. The bridge is a 64-byte plain
 * text file so it's trivial to read by hand and impossible to confuse
 * with a JSON payload.
 */
export const writeTaskHashIndex = async (root: string, taskHash: string, actionHash: string): Promise<void> => {
    const finalPath = taskHashIndexPath(root, taskHash);
    const tmpDirectoryPath = tmpDirectory(root);
    const stagingPath = `${tmpDirectoryPath}/${uniqueId()}`;

    await mkdir(tmpDirectoryPath, { recursive: true });
    await mkdir(dirname(finalPath), { recursive: true });
    await writeFile(stagingPath, actionHash);

    try {
        await rename(stagingPath, finalPath);
    } catch (error) {
        await rm(stagingPath, { force: true }).catch(() => {});

        throw error;
    }
};

/**
 * Resolve a task hash to its action digest via the bridge file.
 * Returns `null` when the bridge doesn't exist — caller falls through
 * to legacy lookup or executes the task.
 */
export const readTaskHashIndex = async (root: string, taskHash: string): Promise<string | null> => {
    try {
        const content = await readFile(taskHashIndexPath(root, taskHash), "utf8");
        const trimmed = content.trim();

        return trimmed.length > 0 ? trimmed : null;
    } catch {
        return null;
    }
};
