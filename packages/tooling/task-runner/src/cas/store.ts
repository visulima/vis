import type { CasDigest } from "../backends/types";
import type { NativeBindings } from "../native-binding";
import { loadNativeBindings } from "../native-binding";
import { digestFile } from "./digest";
import { casBlobPath, tmpDirectory } from "./paths";

const native = (): NativeBindings => loadNativeBindings() as NativeBindings;

/**
 * Returns `true` if the CAS blob already exists on disk for the given
 * digest. Caller uses this for `FindMissingBlobs`-style elision and to
 * avoid re-uploading bytes the local cache already holds.
 */
export const containsBlob = (root: string, digest: CasDigest): Promise<boolean> => native().casContainsBlob(casBlobPath(root, digest.hash), digest.sizeBytes);

/**
 * Copy a CAS blob from a source path into the store. The blob is
 * staged under `v2/tmp/` and renamed into `v2/cas/&lt;aa>/&lt;digest>` after
 * the bytes land. Idempotent: a concurrent writer racing on the same
 * digest results in two renames over byte-identical content; one that
 * finds the blob already there (`EEXIST` on Windows) counts as a success.
 * A blob already in the store is touched instead.
 *
 * `digest.hash` is trusted — the caller is responsible for computing
 * the sha256 of the source file first. Re-hashing here would double
 * the IO on every put.
 */
export const putBlobFromFile = (root: string, digest: CasDigest, sourcePath: string): Promise<void> =>
    native().casPutBlobFromFile(casBlobPath(root, digest.hash), tmpDirectory(root), digest.sizeBytes, sourcePath);

/**
 * Same as {@link putBlobFromFile} but for in-memory bytes. Used for
 * tiny payloads (the AC entry's stdout digest, tree protos).
 */
export const putBlobFromBytes = (root: string, digest: CasDigest, bytes: Buffer): Promise<void> =>
    native().casPutBlobFromBytes(casBlobPath(root, digest.hash), tmpDirectory(root), digest.sizeBytes, bytes);

/**
 * Materialize a CAS blob to a destination path, copied natively, so it is safe for
 * large outputs. Returns `false` if the blob isn't in the local store.
 */
export const fetchBlobToFile = (root: string, digest: CasDigest, destinationPath: string): Promise<boolean> =>
    native().casFetchBlob(casBlobPath(root, digest.hash), destinationPath);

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
export const touchBlob = (root: string, digest: CasDigest): Promise<void> => native().casTouch(casBlobPath(root, digest.hash));
