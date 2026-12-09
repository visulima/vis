import { createWriteStream } from "node:fs";
import { mkdir, open, readdir, readFile, rename, rm, stat, writeFile } from "node:fs/promises";
import { pipeline } from "node:stream/promises";

import { formatBytes, parseBytes } from "@visulima/humanizer";
import { dirname, join, relative, resolve } from "@visulima/path";

import type { ExtractOptions } from "./archive";
import type { ActionResult, BlobSource, CasDigest } from "./backends/types";
import { readActionEntry, readTaskHashIndex, writeActionEntry, writeTaskHashIndex } from "./cas/action-cache";
import { V2_ROOT } from "./cas/paths";
import { containsBlob, fetchBlobToFile, putBlobFromFile } from "./cas/store";
import type { TaskFingerprint } from "./fingerprint";
import type { NativeBindings } from "./native-binding";
import { loadNativeBindings } from "./native-binding";
import { resolveOutputs } from "./output-resolver";
import type { OutputSpec } from "./types";
import { uniqueId } from "./utils";

/**
 * Represents a cached task result.
 */
interface CachedResult {
    /** The exit code of the original task execution */
    code: number;
    /** The auto-fingerprint data, if auto-fingerprinting was used */
    fingerprint?: TaskFingerprint;
    /** The hash that was used as the cache key */
    hash: string;
    /** The terminal output of the original task execution */
    terminalOutput: string;
}

/**
 * Options for creating a Cache instance.
 */
interface CacheOptions {
    /** The cache directory (defaults to `{workspaceRoot}/.task-runner-cache`) */
    cacheDirectory?: string;

    /**
     * Optional isolation namespace appended to the cache directory
     * as `&lt;cacheDir>/ns/&lt;namespace>`. When the caller derives the
     * namespace from the resolved global-env fingerprint, flipping an
     * env var sends writes into a new namespace while keeping the old
     * namespace intact — rolling the env back restores the old hits.
     *
     * Filesystem-safe segment; callers are responsible for sanitising
     * (slashes/colons would break path resolution).
     */
    cacheNamespace?: string;
    /** Maximum age of cache entries in milliseconds (default: 7 days) */
    maxCacheAge?: number;
    /** Maximum cache size (e.g., "500MB", "1GB") */
    maxCacheSize?: string;

    /**
     * Called when the cache directory cannot be created (EACCES, EROFS,
     * ENOSPC, …). The instance disables itself for the rest of the run:
     * reads miss, writes are no-ops, and tasks execute normally. Setup
     * therefore never crashes the run. The callback receives the directory
     * that failed and the underlying error so the caller can name both in a
     * warning.
     */
    onSetupError?: (directory: string, error: unknown) => void;

    /**
     * Diagnostic sink for best-effort cache writes that fail (ENOSPC,
     * EACCES, EROFS, …). {@link Cache.put} stays non-throwing so a
     * broken cache never fails a build, but a full disk or read-only
     * cache mount otherwise makes every task silently re-execute forever
     * with no signal. When provided, the failure is surfaced here instead
     * of being swallowed. `hash` is the entry that failed to store.
     */
    onWriteError?: (hash: string, error: unknown) => void;
    /** The workspace root directory */
    workspaceRoot: string;
}

const DEFAULT_MAX_CACHE_AGE = 7 * 24 * 60 * 60 * 1000; // 7 days

/**
 * Directory name (relative to `workspaceRoot`) where the task runner writes
 * its cache by default. Exported so callers that manage the cache from the
 * outside — e.g. a CLI `cache clean` command — can reach the same default
 * without hard-coding the literal.
 */
const DEFAULT_CACHE_DIRECTORY_NAME = ".task-runner-cache";

/**
 * Validates that a `cacheNamespace` segment can't escape the cache
 * subtree. Rejects path separators (`/`, `\`), the `..` parent-traversal
 * token as a whole component, and null bytes. `join()` alone isn't
 * enough — a namespace of `"../../etc"` would happily resolve above
 * the cache root.
 *
 * Throws on rejection so misconfiguration surfaces loudly instead of
 * silently writing to the wrong directory.
 */
const assertSafeNamespace = (namespace: string): void => {
    if (namespace.includes("\0")) {
        throw new Error("cacheNamespace: null bytes are not allowed.");
    }

    if (namespace.includes("/") || namespace.includes("\\")) {
        throw new Error(`cacheNamespace: path separators are not allowed (received ${JSON.stringify(namespace)}).`);
    }

    if (namespace === "." || namespace === "..") {
        throw new Error(`cacheNamespace: "${namespace}" would escape the cache subtree.`);
    }
};

/**
 * Removes a cache entry directory.
 */
const removeEntry = async (entryPath: string): Promise<void> => {
    try {
        await rm(entryPath, { force: true, recursive: true });
    } catch {
        // Ignore removal errors
    }
};

/**
 * Calculates the total size of a directory in bytes.
 */
const getDirectorySize = async (directoryPath: string): Promise<number> => {
    let totalSize = 0;

    try {
        const entries = await readdir(directoryPath, { withFileTypes: true });

        for (const entry of entries) {
            const fullPath = join(directoryPath, entry.name);

            if (entry.isDirectory()) {
                // eslint-disable-next-line no-await-in-loop
                totalSize += await getDirectorySize(fullPath);
            } else if (entry.isFile()) {
                // eslint-disable-next-line no-await-in-loop
                const fileStat = await stat(fullPath);

                totalSize += fileStat.size;
            }
        }
    } catch {
        // Ignore errors
    }

    return totalSize;
};

/**
 * Parses a human-readable cache size string into bytes.
 * Delegates to @visulima/humanizer's parseBytes with base-2 (1024) multipliers.
 */
const parseCacheSize = (sizeString: string): number => {
    const result = parseBytes(sizeString.trim());

    if (Number.isNaN(result)) {
        throw new TypeError(`Invalid cache size format: "${sizeString}". Expected format like "500MB" or "1GB".`);
    }

    return result;
};

/**
 * Formats a byte count into a human-readable string.
 * Delegates to @visulima/humanizer's formatBytes with base-2 (1024) multipliers.
 */
const formatCacheSize = (bytes: number): string => formatBytes(bytes, { decimals: 1, space: false });

/**
 * Local file-based cache for task results.
 *
 * Cache structure:
 * ```
 * .task-runner-cache/
 *   &lt;hash&gt;/
 *     outputs/          (Archived build outputs)
 *     code              (Exit code)
 *     terminalOutput    (Captured terminal output)
 *     fingerprint.json  (Auto-fingerprint data, optional)
 *     .commit           (Marker indicating complete cache entry)
 *   .task-index.json    (Task ID -> hash mapping for auto-fingerprint)
 * ```
 *
 * Atomicity: Cache entries are written to a temporary directory first,
 * then renamed into place. The `.commit` marker ensures readers only
 * see complete entries.
 */
class Cache {
    readonly #workspaceRoot: string;

    readonly #cacheDirectory: string;

    readonly #maxCacheAge: number;

    readonly #maxCacheSize: number | undefined;

    readonly #onWriteError: ((hash: string, error: unknown) => void) | undefined;

    readonly #onSetupError: ((directory: string, error: unknown) => void) | undefined;

    /** Set when the cache directory could not be created; every operation degrades to a miss/no-op. */
    #disabled = false;

    /** Memoized setup so concurrent callers share one mkdir and one error report. */
    #readyPromise: Promise<void> | undefined;

    /** Serializes concurrent setTaskIndex writes to prevent lost updates */
    #indexWriteQueue: Promise<void> = Promise.resolve();

    public constructor(options: CacheOptions) {
        this.#workspaceRoot = options.workspaceRoot;
        this.#onWriteError = options.onWriteError;
        this.#onSetupError = options.onSetupError;

        const baseDirectory = options.cacheDirectory ?? join(options.workspaceRoot, DEFAULT_CACHE_DIRECTORY_NAME);

        // Namespacing lets callers partition the cache by an external
        // fingerprint (e.g. globalEnv hash) without disturbing the task
        // hash format. Reject path separators + null bytes: a stray
        // `..` or slash in the namespace would escape the cache subtree
        // and either leak state across callers or let a remote value
        // poison paths outside the cache directory.
        if (options.cacheNamespace !== undefined && options.cacheNamespace.length > 0) {
            assertSafeNamespace(options.cacheNamespace);
        }

        this.#cacheDirectory = options.cacheNamespace && options.cacheNamespace.length > 0 ? join(baseDirectory, "ns", options.cacheNamespace) : baseDirectory;
        this.#maxCacheAge = options.maxCacheAge ?? DEFAULT_MAX_CACHE_AGE;
        this.#maxCacheSize = options.maxCacheSize ? parseCacheSize(options.maxCacheSize) : undefined;
    }

    /**
     * Creates the cache directory once, before the run starts. Callers that
     * route through this method get a clear degraded mode instead of an
     * EACCES surfacing later from a per-task write or crashing setup.
     *
     * Kept asynchronous (rather than creating the directory in the
     * constructor) so read-only users — cache inspection, `cache clean` —
     * do not materialise a directory as a side effect of constructing Cache.
     * Calling it more than once is safe.
     */
    public ensureReady(): Promise<void> {
        this.#readyPromise ??= (async () => {
            try {
                await mkdir(this.#cacheDirectory, { recursive: true });
            } catch (error) {
                this.#disabled = true;
                this.#onSetupError?.(this.#cacheDirectory, error);
            }
        })();

        return this.#readyPromise;
    }

    /**
     * True when the cache directory could not be created and the instance is
     * running in degraded mode for this process.
     */
    public get disabled(): boolean {
        return this.#disabled;
    }

    /**
     * Gets the cache directory path.
     */
    public get cacheDirectory(): string {
        return this.#cacheDirectory;
    }

    /**
     * Root for v2 CAS-shaped reads/writes. Backend implementations
     * (HTTP today, REAPI gRPC next) take this path so they can
     * hydrate fetched blobs into the same CAS the local cache reads
     * from. Equal to {@link cacheDirectory} — `v2/` lives under that.
     */
    public get casRoot(): string {
        return this.#cacheDirectory;
    }

    /**
     * Read a v2 {@link ActionResult} by action digest. Resolves to
     * `null` on miss. The orchestrator is expected to follow up with
     * {@link materializeOutputs} to place the referenced blobs into
     * the workspace.
     */
    public async getActionResult(actionDigest: CasDigest): Promise<ActionResult | null> {
        if (this.#disabled) {
            return null;
        }

        return readActionEntry(this.#cacheDirectory, actionDigest.hash);
    }

    /**
     * Look up an action digest by the legacy task hash. Returns
     * `null` when the bridge file isn't present — caller falls
     * through to the legacy `&lt;hash>/` layout (or executes the task).
     */
    public async resolveActionDigestForTaskHash(taskHash: string): Promise<string | null> {
        if (this.#disabled) {
            return null;
        }

        return readTaskHashIndex(this.#cacheDirectory, taskHash);
    }

    /**
     * Persist a v2 entry: writes the AC JSON, copies referenced
     * blobs into the CAS via the lazy {@link BlobSource} handles,
     * and binds the task hash → action digest redirect last so a
     * partial failure can't surface a half-written entry.
     */
    public async putActionResult(taskHash: string, actionDigest: CasDigest, result: ActionResult, blobs: ReadonlyArray<BlobSource>): Promise<void> {
        if (this.#disabled) {
            return;
        }

        await this.#ensureBlobs(blobs);
        await writeActionEntry(this.#cacheDirectory, actionDigest.hash, result);
        await writeTaskHashIndex(this.#cacheDirectory, taskHash, actionDigest.hash);
    }

    /**
     * Materialize an action's outputs into the workspace. Streams
     * each referenced blob from the local CAS to its workspace path.
     * Returns `false` when any blob is missing — caller treats that
     * as a cache miss and re-executes.
     */
    public async materializeOutputs(result: ActionResult, workspaceRoot: string): Promise<boolean> {
        if (this.#disabled) {
            return false;
        }

        for (const file of result.outputFiles) {
            const destination = resolve(workspaceRoot, file.path);

            // `file.path` comes from a cached ActionResult (local CAS or a
            // remote REAPI backend) and is otherwise untrusted. An absolute
            // path, a `..` escape, or an empty string would make
            // `fetchBlobToFile` overwrite a file OUTSIDE the workspace
            // (e.g. `/etc/hosts`). Reject anything that doesn't resolve to a
            // path strictly inside the workspace and treat it as a miss.
            const rel = relative(workspaceRoot, destination);

            if (rel.length === 0 || rel.startsWith("..")) {
                return false;
            }

            // eslint-disable-next-line no-await-in-loop -- streaming each blob serially keeps fd usage flat
            const ok = await fetchBlobToFile(this.#cacheDirectory, file.digest, destination);

            if (!ok) {
                return false;
            }
        }

        return true;
    }

    /**
     * Sequentially materializes each {@link BlobSource} into the local
     * CAS. Serial on purpose: a single Action typically references a
     * handful of blobs, and parallelizing would multiply RSS by the
     * largest payload's size while gaining nothing on disk-bound IO.
     * The small per-blob loop also keeps tmp-file naming and rename
     * pressure predictable instead of fanning out a burst of writers.
     */
    async #ensureBlobs(blobs: ReadonlyArray<BlobSource>): Promise<void> {
        for (const blob of blobs) {
            // eslint-disable-next-line no-await-in-loop -- existence probe gates the rest of the loop body; running it ahead of the put would force us to buffer the open() stream
            const present = await containsBlob(this.#cacheDirectory, blob.digest);

            if (present) {
                continue;
            }

            // Stream the blob into a tmp file under the CAS root so
            // putBlobFromFile can rename it into place atomically.
            const tmpPath = join(this.#cacheDirectory, V2_ROOT, "tmp", `.put-${uniqueId()}`);

            // eslint-disable-next-line no-await-in-loop -- serial mkdir matches the serial blob walk
            await mkdir(dirname(tmpPath), { recursive: true });

            // eslint-disable-next-line no-await-in-loop -- open() may fetch from the wire; serial avoids parallel network spikes
            const source = await blob.open();

            // eslint-disable-next-line no-await-in-loop -- pipeline backpressure dictates the natural order
            await pipeline(source, createWriteStream(tmpPath));

            // eslint-disable-next-line no-await-in-loop -- rename happens before the next blob's open() to keep tmp pressure low
            await putBlobFromFile(this.#cacheDirectory, blob.digest, tmpPath);

            // eslint-disable-next-line no-await-in-loop -- best-effort tmp cleanup completes before the next iteration so failed rename never leaves a visible orphan for the next put
            await rm(tmpPath, { force: true }).catch(() => {});
        }
    }

    /**
     * Retrieves a cached result for the given task hash.
     * Returns undefined if no valid cache entry exists.
     */
    public async get(hash: string): Promise<CachedResult | undefined> {
        if (this.#disabled) {
            return undefined;
        }

        const cacheEntryDirectory = join(this.#cacheDirectory, hash);

        try {
            // Reading .commit first verifies the entry is complete (atomic write guarantee)
            await readFile(join(cacheEntryDirectory, ".commit"));

            const codeString = await readFile(join(cacheEntryDirectory, "code"), "utf8");
            const code = Number.parseInt(codeString.trim(), 10);

            if (Number.isNaN(code)) {
                return undefined;
            }

            let terminalOutput = "";

            try {
                terminalOutput = await readFile(join(cacheEntryDirectory, "terminalOutput"), "utf8");
            } catch {
                // Terminal output may not exist
            }

            let fingerprint: TaskFingerprint | undefined;

            try {
                const fingerprintContent = await readFile(join(cacheEntryDirectory, "fingerprint.json"), "utf8");

                fingerprint = JSON.parse(fingerprintContent) as TaskFingerprint;
            } catch {
                // Fingerprint may not exist (non-auto-fingerprinted entry)
            }

            return { code, fingerprint, hash, terminalOutput };
        } catch {
            return undefined;
        }
    }

    /**
     * Stores a task result in the cache.
     *
     * Uses atomic write: builds the entry in a temporary directory,
     * then renames into place to avoid partial reads by concurrent processes.
     *
     * `outputs` accepts the richer `OutputSpec[]` shape — glob
     * patterns, negative globs, and `{ auto: true }` entries. Pass
     * `autoWrites` alongside `{ auto: true }` so the resolver knows
     * which files the task actually wrote; otherwise auto entries
     * contribute nothing.
     */
    public async put(
        hash: string,
        terminalOutput: string,
        outputs: OutputSpec[],
        code: number,
        fingerprint?: TaskFingerprint,
        autoWrites?: ReadonlyArray<string>,
    ): Promise<void> {
        if (this.#disabled) {
            return;
        }

        // Staged in a temporary directory with the `.commit` marker last, then swapped into place: the existing entry
        // is renamed aside first and put back if the second rename fails, so a concurrent reader never sees a
        // missing or partial entry. The replaced entry is removed in the background; a leftover `.trash-*` is reaped
        // by `removeOldEntries`. Globs, negative globs and `{ auto: true }` are resolved here; the archive
        // (`outputs.tar.br` and `outputs-manifest.json`) is `write_outputs` in `native/core/src/outputs.rs`.
        try {
            const outputPaths = outputs.length > 0 ? await resolveOutputs(this.#workspaceRoot, outputs, autoWrites) : [];
            const failure = await (loadNativeBindings() as NativeBindings).cachePut(
                this.#cacheDirectory,
                hash,
                code,
                terminalOutput,
                fingerprint ? JSON.stringify(fingerprint) : undefined,
                this.#workspaceRoot,
                outputPaths,
            );

            if (failure !== null) {
                throw new Error(failure);
            }
        } catch (error) {
            // Best-effort caching stays non-throwing, but surface the
            // failure so a full disk / read-only cache mount / permission
            // problem is diagnosable instead of silently re-running every
            // task forever.
            this.#onWriteError?.(hash, error);
        }
    }

    /**
     * Restores cached outputs from the compressed `outputs.tar.br`
     * archive. Returns `true` either when the archive was extracted
     * successfully OR when the entry simply has no outputs to restore.
     *
     * The archive is extracted into a staging directory inside the entry, then each path of
     * `outputs-manifest.json` (the exact output paths, not the archive's shared top directory) is
     * swapped into place with the existing tree moved aside and every step undone on a failure,
     * so a mid-restore failure never destroys the user's working tree. That is
     * `restore_outputs` in `native/core/src/outputs.rs`. The `outputs` parameter is not
     * consulted: the manifest is authoritative. Still accepted for backward compat.
     */
    public async restoreOutputs(hash: string, _outputs?: OutputSpec[], options?: ExtractOptions): Promise<boolean> {
        if (this.#disabled) {
            return false;
        }

        return (loadNativeBindings() as NativeBindings).cacheRestoreOutputs(this.#workspaceRoot, join(this.#cacheDirectory, hash), options?.preserveMtime, options?.preservePerms);
    }

    /**
     * Retrieves the most recent cached result for a task by its ID.
     * Used in auto-fingerprint mode where the hash is derived from
     * tracked file accesses rather than computed upfront.
     */
    public async getByTaskId(taskId: string): Promise<CachedResult | undefined> {
        if (this.#disabled) {
            return undefined;
        }

        const indexFile = join(this.#cacheDirectory, ".task-index.json");

        try {
            const indexContent = await readFile(indexFile, "utf8");
            const index = JSON.parse(indexContent) as Record<string, string>;
            const hash = index[taskId];

            if (!hash) {
                return undefined;
            }

            return this.get(hash);
        } catch {
            return undefined;
        }
    }

    /**
     * Stores the mapping from task ID to cache hash.
     * Uses a write queue to serialize concurrent writes and prevent lost updates.
     * Each write is atomic (temp file + rename).
     */
    public async setTaskIndex(taskId: string, hash: string): Promise<void> {
        if (this.#disabled) {
            return;
        }

        // Serialize writes through a queue to prevent concurrent
        // read-modify-write races. Two promises here: one for THIS
        // caller (must reject if the write actually fails) and one
        // for the chain (must NOT reject so the next caller's `then`
        // still fires). Previously a single `.catch(() => {})` on
        // the chain was also handed back as the return value, so
        // disk-write failures (ENOSPC, EACCES, EROFS) silently
        // reported success to the caller and the auto-fingerprint
        // path missed cache forever for that task id.
        const writePromise = this.#indexWriteQueue.then(() => this.#writeTaskIndex(taskId, hash));

        this.#indexWriteQueue = writePromise.catch(() => {});

        // Await rather than return the promise so this async method has a
        // single (void) return shape; rejection still reaches the caller.
        await writePromise;
    }

    async #writeTaskIndex(taskId: string, hash: string): Promise<void> {
        const indexFile = join(this.#cacheDirectory, ".task-index.json");
        const temporaryFile = join(this.#cacheDirectory, `.task-index-${uniqueId()}.tmp`);

        await mkdir(this.#cacheDirectory, { recursive: true });

        // Cross-process lock around the read-modify-write. The in-
        // process queue only serializes within one Node — two parallel
        // `vis run` invocations on the same cache directory used to
        // interleave their RMW cycles, with the second `rename`
        // overwriting the first process's task→hash mappings. Lock
        // file is taken via `O_CREAT | O_EXCL`; stale locks (>30 s
        // old) are reclaimed so an abandoned process doesn't wedge
        // the cache permanently.
        await this.#withTaskIndexLock(async () => {
            let index: Record<string, string> = {};

            try {
                const indexContent = await readFile(indexFile, "utf8");

                index = JSON.parse(indexContent) as Record<string, string>;
            } catch {
                // Index doesn't exist yet
            }

            index[taskId] = hash;

            await writeFile(temporaryFile, JSON.stringify(index));

            try {
                await rename(temporaryFile, indexFile);
            } catch {
                // Fallback: direct write if rename fails (cross-device)
                await writeFile(indexFile, JSON.stringify(index));
                await rm(temporaryFile, { force: true });
            }
        });
    }

    /**
     * Acquires an exclusive cross-process lock on the task-index
     * file via `O_CREAT | O_EXCL`. Spins with a short delay until
     * the lock is obtained or until the existing lock is judged
     * stale (>30 s old) and reclaimed. A timeout aborts after ~10 s
     * so a buggy peer can't wedge the cache forever.
     */
    async #withTaskIndexLock<T>(function_: () => Promise<T>): Promise<T> {
        const lockPath = join(this.#cacheDirectory, ".task-index.lock");
        const STALE_LOCK_MS = 30_000;
        const ACQUIRE_TIMEOUT_MS = 10_000;
        const start = Date.now();

        while (true) {
            let handle: Awaited<ReturnType<typeof open>> | undefined;

            try {
                // eslint-disable-next-line no-await-in-loop
                handle = await open(lockPath, "wx");
            } catch (error) {
                if ((error as NodeJS.ErrnoException).code !== "EEXIST") {
                    throw error;
                }

                // eslint-disable-next-line no-await-in-loop
                const existing = await stat(lockPath).catch(() => undefined);

                if (existing && Date.now() - existing.mtimeMs > STALE_LOCK_MS) {
                    // eslint-disable-next-line no-await-in-loop
                    await rm(lockPath, { force: true }).catch(() => {});

                    continue;
                }

                if (Date.now() - start > ACQUIRE_TIMEOUT_MS) {
                    throw new Error(`Timed out waiting for task-index lock at ${lockPath}`, { cause: error });
                }

                // eslint-disable-next-line no-await-in-loop
                await new Promise((r) => {
                    setTimeout(r, 50);
                });

                continue;
            }

            try {
                // eslint-disable-next-line no-await-in-loop -- sequential by design: the locked function must complete while the lock is held
                return await function_();
            } finally {
                // eslint-disable-next-line no-await-in-loop -- sequential by design: ordered lock teardown (close handle before removing the lock file)
                await handle.close().catch(() => {});
                // eslint-disable-next-line no-await-in-loop -- sequential by design: ordered lock teardown (remove lock file after closing the handle)
                await rm(lockPath, { force: true }).catch(() => {});
            }
        }
    }

    /**
     * Removes old cache entries that exceed the maximum age,
     * and enforces the maximum cache size by evicting oldest entries.
     *
     * NOTE: `maxCacheSize` only bounds the *legacy* `&lt;hash>/` entry
     * layout. The v2 CAS subtree (rooted at {@link V2_ROOT}) is skipped
     * here — it manages its own lifetime via blob-level touch + reference
     * accounting (see `cas/store.ts`) and is deliberately excluded from
     * both age and size accounting below. Consequently a cache dominated
     * by v2 blobs reports a small measured size and may exceed
     * `maxCacheSize`; size-based eviction is not driven from the CAS GC.
     */

    public async removeOldEntries(): Promise<void> {
        if (this.#disabled) {
            return;
        }

        try {
            const entries = await readdir(this.#cacheDirectory);
            const now = Date.now();

            // Collect entry metadata for age and size eviction
            const entryInfos: { mtimeMs: number; name: string; path: string; size: number }[] = [];

            for (const entry of entries) {
                // Skip index files and temp dirs
                if (entry.startsWith(".")) {
                    continue;
                }

                // Carve out the v2 CAS root. The CAS / AC / index
                // subtree manages its own lifetime via blob-level
                // touch + reference accounting; reaping it as a single
                // legacy-style entry would wipe out every cached
                // action on the first quiet-run-then-GC cycle.
                if (entry === V2_ROOT) {
                    continue;
                }

                const entryPath = join(this.#cacheDirectory, entry);

                try {
                    // eslint-disable-next-line no-await-in-loop
                    const entryStat = await stat(entryPath);

                    if (now - entryStat.mtimeMs > this.#maxCacheAge) {
                        // Remove expired entries immediately
                        // eslint-disable-next-line no-await-in-loop
                        await removeEntry(entryPath);
                    } else {
                        // eslint-disable-next-line no-await-in-loop
                        const size = await getDirectorySize(entryPath);

                        entryInfos.push({
                            mtimeMs: entryStat.mtimeMs,
                            name: entry,
                            path: entryPath,
                            size,
                        });
                    }
                } catch {
                    // Entry may have been removed already
                }
            }

            // Enforce max cache size by evicting oldest entries first
            if (this.#maxCacheSize !== undefined) {
                // Sort by modification time (oldest first)
                const sortedEntries = entryInfos.toSorted((a, b) => a.mtimeMs - b.mtimeMs);

                let totalSize = 0;

                for (const info of sortedEntries) {
                    totalSize += info.size;
                }

                // Evict oldest entries until under the limit
                for (const info of sortedEntries) {
                    if (totalSize <= this.#maxCacheSize) {
                        break;
                    }

                    // eslint-disable-next-line no-await-in-loop
                    await removeEntry(info.path);
                    totalSize -= info.size;
                }
            }
        } catch {
            // Cache directory may not exist yet
        }
    }

    /**
     * Clears the entire cache.
     */
    public async clear(): Promise<void> {
        if (this.#disabled) {
            return;
        }

        const directory = resolve(this.#cacheDirectory);

        // Never recursively delete the workspace root or the filesystem root —
        // a misconfigured `cacheDirectory` (e.g. `/` or the project root passed
        // by accident or via an env var) must not take the whole tree with it.
        if (directory === resolve(this.#workspaceRoot) || dirname(directory) === directory) {
            return;
        }

        try {
            await rm(this.#cacheDirectory, { force: true, recursive: true });
        } catch {
            // Cache directory may not exist
        }
    }
}

export type { CachedResult, CacheOptions };
export { Cache, DEFAULT_CACHE_DIRECTORY_NAME, formatCacheSize, parseCacheSize };
