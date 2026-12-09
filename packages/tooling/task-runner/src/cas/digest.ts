import { createHash } from "node:crypto";

import type { CasDigest } from "../backends/types";
import type { NativeBindings } from "../native-binding";
import { loadNativeBindings } from "../native-binding";

/**
 * Compute the sha256 digest of a buffer's bytes. Lowercase hex, matching
 * REAPI's `Digest.hash` format. Used for synchronous payloads (small
 * AC metadata, action proto bytes) where streaming isn't worth it; Node's
 * own hash already runs natively on bytes that are in memory.
 */
export const digestBuffer = (bytes: Buffer): CasDigest => {
    const hash = createHash("sha256").update(bytes).digest("hex");

    return { hash, sizeBytes: bytes.byteLength };
};

/**
 * Compute the sha256 digest of a file's contents, read natively in chunks off the event loop, so multi-hundred-MB
 * outputs never sit in memory. Returns `undefined` when the file can't be read (caller decides whether that's fatal).
 */
export const digestFile = async (filePath: string): Promise<CasDigest | undefined> =>
    (await (loadNativeBindings() as NativeBindings).casDigestFile(filePath)) ?? undefined;
