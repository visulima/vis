import type { ActionResult } from "../backends/types";
import type { NativeBindings } from "../native-binding";
import { loadNativeBindings } from "../native-binding";
import { acEntryPath, taskHashIndexPath, tmpDirectory } from "./paths";

const native = (): NativeBindings => loadNativeBindings() as NativeBindings;

/**
 * Atomically write an `ActionResult` JSON entry. Existence of the
 * final file = commit, replacing the legacy `.commit` marker for v2
 * entries. tmp + rename means concurrent writers either both produce
 * the same logical entry (rename overwrite) or one wins cleanly.
 *
 * The serialised JSON is human-readable: easier to inspect when
 * something goes sideways during local cache debugging.
 */
export const writeActionEntry = (root: string, actionHash: string, result: ActionResult): Promise<void> =>
    native().casWriteAtomic(acEntryPath(root, actionHash), tmpDirectory(root), `${JSON.stringify(result, null, 2)}\n`);

/**
 * Read an `ActionResult` JSON entry. Returns `null` on miss or any
 * parse failure — the caller treats both as a cache miss and falls
 * back to executing the task. Touches the entry on hit so age-based
 * GC reflects real usage.
 */
export const readActionEntry = async (root: string, actionHash: string): Promise<ActionResult | null> => {
    const path = acEntryPath(root, actionHash);
    const content = await native().casReadText(path);

    if (content === null) {
        return null;
    }

    try {
        const parsed = JSON.parse(content) as ActionResult;

        await native()
            .casTouch(path)
            .catch(() => {});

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
export const writeTaskHashIndex = (root: string, taskHash: string, actionHash: string): Promise<void> =>
    native().casWriteAtomic(taskHashIndexPath(root, taskHash), tmpDirectory(root), actionHash);

/**
 * Resolve a task hash to its action digest via the bridge file.
 * Returns `null` when the bridge doesn't exist — caller falls through
 * to legacy lookup or executes the task.
 */
export const readTaskHashIndex = async (root: string, taskHash: string): Promise<string | null> => {
    const content = await native().casReadText(taskHashIndexPath(root, taskHash));

    return content?.trim() || null;
};
