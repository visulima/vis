import type { ChildProcess } from "node:child_process";
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { deflateSync, gzipSync } from "node:zlib";

/**
 * The fixture of `vis advisories bloom sync`: a table of routes a stub server answers, and the cases both implementations are
 * run on. Node's output for each case is captured into `native/cli/tests/fixtures/advisories-bloom-sync.json` by
 * `advisories-bloom-sync-parity.test.ts` (`UPDATE_BLOOM_GOLDEN=1` rewrites it); the Rust tests of the native path
 * (`native/cli/src/advisories_bloom_sync/tests.rs`) replay the same routes against the binary's code and compare with that file. The
 * mirror is an https host on an allowlist, so the binary cannot be pointed at a local server in a process test; the golden file is
 * what ties its answers to Node's.
 */

export interface Route {
    /** The body as text, as base64 bytes, or as a unit repeated (for a long one). */
    body?: string;
    bodyBase64?: string;
    bodyRepeat?: { times: number; unit: string };
    headers?: Record<string, string | string[]>;
    /** The answer to a request whose `if-none-match` is this value: a 304 without a body. */
    onIfNoneMatch?: string;
    status?: number;
    /** Send the headers of the whole body but only this many bytes of it, then drop the connection. */
    truncate?: number;
}

export interface Case {
    /** Flags after `--format json --cache-dir cache`. */
    flags?: string[];
    /** The files the cache directory starts with (it is absent when this is). */
    initial?: Record<string, string>;
    /** Entries that start as directories of that name. */
    initialDirectories?: string[];
    name: string;
    routes?: Record<string, Route>;
}

export interface Request {
    ifNoneMatch: string | null;
    path: string;
}

export interface Expected {
    files: Record<string, string>;
    /** True when the native path must hand the run to Node (and leave the cache as it found it). */
    handover: boolean;
    requests: Request[];
    status: number;
    stderr: string;
    stdout: string;
}

export interface GoldenCase extends Case {
    expected: Expected;
}

/** The fixture server in a child process (see `bloom-sync-server.mjs` for why), controlled over HTTP. */
export class BloomServer {
    public port = 0;

    private child: ChildProcess | undefined;

    public async start(): Promise<void> {
        const script = join(dirname(fileURLToPath(import.meta.url)), "__fixtures__", "bloom-sync-server.mjs");

        this.child = spawn(process.execPath, [script], { stdio: ["ignore", "pipe", "inherit"] });
        this.port = await new Promise<number>((resolve) => {
            this.child?.stdout?.once("data", (chunk: Buffer) => {
                resolve(Number(chunk.toString().trim()));
            });
        });
    }

    public stop(): void {
        this.child?.kill();
    }

    /** Serves `routes` from now on and forgets the requests seen so far. */
    public async reset(routes: Record<string, Route>): Promise<void> {
        await fetch(`http://127.0.0.1:${String(this.port)}/__routes`, { body: JSON.stringify(routes), method: "PUT" });
    }

    public async requests(): Promise<Request[]> {
        const response = await fetch(`http://127.0.0.1:${String(this.port)}/__requests`);

        return (await response.json()) as Request[];
    }
}

export const sha256 = (bytes: Buffer | string): string => createHash("sha256").update(bytes).digest("hex");

/** The OS byte of a gzip header the committed record holds. `gzipSync` writes the one of the platform's zlib (3 on Linux, 19 on macOS), which a fixture must not depend on. */
const GZIP_OS_BYTE = 0x13;

const gzipBase64 = (text: string): string => {
    const stream = gzipSync(text);

    stream[9] = GZIP_OS_BYTE;

    return stream.toString("base64");
};

const deflateBase64 = (text: string): string => deflateSync(text).toString("base64");

/** A manifest for `filter`, with `overrides` applied (an `undefined` value drops the field). */
export const manifestFor = (filter: string, overrides: Record<string, unknown> = {}, digest = "d1"): string =>
    JSON.stringify(
        {
            advisory_count: 1234,
            bloom_byte_len: Buffer.byteLength(filter),
            bloom_k_hashes: 7,
            bloom_m_bits: 3_040_000,
            built_at_rfc3339: "2026-11-01T00:00:00Z",
            built_at_unix: 1_793_491_200,
            entry_count: 98_765,
            filter_sha256: sha256(filter),
            format_version: 1,
            set_digest_sha256: digest.padEnd(64, "0"),
            source_url: "https://endevco.github.io/osv-bloom",
            target_fpr: 0.000_000_1,
            ...overrides,
        },
        undefined,
        2,
    );

const stateFor = (digest: string, etag?: string): string => `${JSON.stringify({ fetchedAtIso: "2026-11-02T10:00:00.000Z", filterEtag: etag, setDigestSha256: digest.padEnd(64, "0") }, undefined, 2)}\n`;

const FILTER = "FILTER-BYTES-0123456789-abcdefghij";
const NEXT_FILTER = "NEXT-FILTER-BYTES-0123456789-klmnopqrstuvwxyz";
const BASE = "/osv-bloom";

const ok = (body: string, headers: Record<string, string | string[]> = {}): Route => {
    return { body, headers, status: 200 };
};

const mirror = (filter: string, manifestOverrides: Record<string, unknown> = {}, headers: Record<string, string | string[]> = {}, digest = "d1"): Record<string, Route> => {
    return {
        [`${BASE}/filter.bin`]: ok(filter, headers),
        [`${BASE}/manifest.json`]: ok(manifestFor(filter, manifestOverrides, digest)),
    };
};

const CACHED = {
    "filter.bin": FILTER,
    "manifest.json": manifestFor(FILTER),
    "state.json": stateFor("d1", '"v1"'),
};

const refused = (name: string, source: string): Case => {
    return { flags: ["--source", source], name: `refuses ${name}` };
};

const BIG = 2_359_296;

export const CASES: Case[] = [
    // A sync of an empty cache.
    { name: "fresh sync with an etag", routes: mirror(FILTER, {}, { etag: '"v1"' }) },
    { name: "fresh sync without an etag", routes: mirror(FILTER) },
    { name: "fresh sync with two etag headers", routes: mirror(FILTER, {}, { etag: ['"a"', '"b"'] }) },
    { name: "fresh sync with an empty etag", routes: mirror(FILTER, {}, { etag: "" }) },
    { initial: {}, name: "fresh sync into a cache directory that exists", routes: mirror(FILTER, {}, { etag: '"v1"' }) },
    {
        name: "fresh sync of a gzip answer",
        routes: {
            [`${BASE}/filter.bin`]: { bodyBase64: gzipBase64(FILTER), headers: { "content-encoding": "gzip", etag: '"gz"' } },
            [`${BASE}/manifest.json`]: { bodyBase64: gzipBase64(manifestFor(FILTER)), headers: { "content-encoding": "gzip" } },
        },
    },
    { name: "fresh sync of a filter of 1280 bytes", routes: mirror("f".repeat(1280)) },
    { name: "fresh sync of a filter of 1023 bytes", routes: mirror("f".repeat(1023)) },
    { name: "fresh sync of a filter of 1024 bytes", routes: mirror("f".repeat(1024)) },
    { name: "fresh sync of a filter of 2 MiB and a quarter", routes: { [`${BASE}/filter.bin`]: { bodyRepeat: { times: BIG, unit: "z" } }, [`${BASE}/manifest.json`]: ok(manifestFor("z".repeat(BIG))) } },
    { name: "fresh sync of an empty filter", routes: mirror("") },
    { name: "fresh sync with a long entry count", routes: mirror(FILTER, { entry_count: 1_234_567_890 }) },
    { name: "fresh sync with an entry count of zero", routes: mirror(FILTER, { entry_count: 0 }) },
    { name: "fresh sync with a fractional entry count", routes: mirror(FILTER, { entry_count: 1234.5678 }) },
    { name: "fresh sync with a negative entry count", routes: mirror(FILTER, { entry_count: -5 }) },
    { name: "fresh sync with an entry count past 2^53", routes: mirror(FILTER, { entry_count: 1e21 }) },
    { name: "fresh sync with other numbers in the manifest", routes: mirror(FILTER, { advisory_count: 1e21, bloom_m_bits: 1.5e-7, built_at_unix: 17, target_fpr: 0.1 }) },
    { name: "fresh sync with extra fields and a source URL with escapes", routes: mirror(FILTER, { extra: [1, 2], source_url: 'https://endevco.github.io/osv-bloom?q="é"' }) },
    { name: "fresh sync of a manifest with a trailing newline", routes: { ...mirror(FILTER), [`${BASE}/manifest.json`]: ok(`${manifestFor(FILTER)}\n`) } },
    { flags: ["--source", "https://endevco.github.io/osv-bloom/"], name: "a source with a trailing slash", routes: mirror(FILTER) },
    { flags: ["--source", "https://endevco.github.io"], name: "a source without a path", routes: { "/filter.bin": ok(FILTER), "/manifest.json": ok(manifestFor(FILTER)) } },
    { flags: ["--source", "https://endevco.github.io/a/b-c/d.e"], name: "a source with a deeper path", routes: { "/a/b-c/d.e/filter.bin": ok(FILTER), "/a/b-c/d.e/manifest.json": ok(manifestFor(FILTER)) } },
    { flags: ["--source=https://endevco.github.io:443/osv-bloom"], name: "a source with the default port", routes: mirror(FILTER) },

    // A cache that is current, and the ways it is not.
    { initial: CACHED, name: "an up-to-date cache", routes: { ...mirror(FILTER), [`${BASE}/filter.bin`]: { status: 500 } } },
    { flags: ["--force"], initial: CACHED, name: "an up-to-date cache with --force", routes: mirror(FILTER, {}, { etag: '"v2"' }) },
    { initial: { ...CACHED, "state.json": stateFor("d0", '"v1"') }, name: "a changed digest answered 304", routes: { ...mirror(FILTER), [`${BASE}/filter.bin`]: { body: "unused", onIfNoneMatch: '"v1"' } } },
    { initial: { ...CACHED, "state.json": stateFor("d0", '"v1"') }, name: "a changed digest answered 200 with a new filter", routes: mirror(NEXT_FILTER, {}, { etag: '"v2"' }) },
    { flags: ["--force"], initial: { ...CACHED, "state.json": stateFor("d0", '"v1"') }, name: "a changed digest with --force", routes: { ...mirror(NEXT_FILTER), [`${BASE}/filter.bin`]: { body: NEXT_FILTER, headers: { etag: '"v2"' }, onIfNoneMatch: '"v1"' } } },
    { initial: { ...CACHED, "state.json": stateFor("d0") }, name: "a changed digest and no stored etag", routes: mirror(NEXT_FILTER, {}, { etag: '"v2"' }) },
    { initial: { ...CACHED, "state.json": stateFor("d0") }, name: "a 304 without a stored etag", routes: { ...mirror(FILTER), [`${BASE}/filter.bin`]: { status: 304 } } },
    { initial: { "manifest.json": manifestFor(FILTER), "state.json": stateFor("d1", '"v1"') }, name: "a current digest but no filter", routes: mirror(FILTER, {}, { etag: '"v1"' }) },
    { initial: { ...CACHED, "state.json": "{ not json" }, name: "a state file that is not JSON", routes: mirror(FILTER, {}, { etag: '"v1"' }) },
    { initial: { ...CACHED, "state.json": "" }, name: "a state file that is empty", routes: mirror(FILTER) },
    { initial: { ...CACHED, "state.json": "garbage" }, name: "a state file of plain words", routes: mirror(FILTER) },
    { initial: { ...CACHED, "state.json": `{"fetchedAtIso":"t","setDigestSha256":"${"d1".padEnd(64, "0")}","x":1e999}` }, name: "a state file with a number past the range", routes: { ...mirror(FILTER), [`${BASE}/filter.bin`]: { status: 500 } } },
    { initial: { ...CACHED, "state.json": "[1,2]" }, name: "a state file that is an array", routes: mirror(FILTER) },
    { initial: { ...CACHED, "state.json": "null" }, name: "a state file that is null", routes: mirror(FILTER) },
    { initial: { ...CACHED, "state.json": JSON.stringify({ fetchedAtIso: 1, setDigestSha256: "d1".padEnd(64, "0") }) }, name: "a state file with a number for the time", routes: mirror(FILTER) },
    { initial: { ...CACHED, "state.json": JSON.stringify({ fetchedAtIso: "x", filterEtag: 5, setDigestSha256: "d0".padEnd(64, "0") }) }, name: "a state file with a number for the etag", routes: mirror(NEXT_FILTER) },
    { initial: { ...CACHED, "state.json": String.raw`{"fetchedAtIso":"\ud800","setDigestSha256":"x"}` }, name: "a state file with a lone surrogate", routes: mirror(FILTER) },
    { initial: { ...CACHED, "state.json": stateFor("d0", " padded ") }, name: "a stored etag with padding", routes: mirror(NEXT_FILTER) },
    { initial: { ...CACHED, "state.json": stateFor("d0", "tab\tinside") }, name: "a stored etag with a control character", routes: mirror(NEXT_FILTER) },
    { initial: { "state.json": stateFor("d1", '"v1"') }, name: "a state file but no filter", routes: mirror(FILTER) },
    { initial: { "filter.bin": "old" }, name: "a filter without a state", routes: mirror(FILTER) },
    { initial: {}, initialDirectories: ["filter.bin"], name: "a filter.bin that is a directory", routes: mirror(FILTER) },
    { initial: {}, initialDirectories: ["state.json"], name: "a state.json that is a directory", routes: mirror(FILTER) },

    // What the mirror can answer instead.
    { name: "a manifest that is not found", routes: { [`${BASE}/filter.bin`]: ok(FILTER) } },
    { name: "a manifest answered 500", routes: { [`${BASE}/manifest.json`]: { status: 500 } } },
    { name: "a manifest answered 304", routes: { [`${BASE}/manifest.json`]: { status: 304 } } },
    { name: "a manifest answered 302 without a location", routes: { [`${BASE}/manifest.json`]: { status: 302 } } },
    { name: "a manifest answered 204", routes: { [`${BASE}/manifest.json`]: { status: 204 } } },
    { name: "a manifest answered 403 with a body", routes: { [`${BASE}/manifest.json`]: { body: "forbidden", status: 403 } } },
    { name: "a filter that is not found", routes: { [`${BASE}/manifest.json`]: ok(manifestFor(FILTER)) } },
    { name: "a filter answered 500", routes: { ...mirror(FILTER), [`${BASE}/filter.bin`]: { status: 500 } } },
    { name: "a filter answered 204", routes: { ...mirror(FILTER), [`${BASE}/filter.bin`]: { status: 204 } } },
    { name: "a filter answered 205", routes: { ...mirror(FILTER), [`${BASE}/filter.bin`]: { status: 205 } } },
    { name: "a filter answered 206", routes: { ...mirror(FILTER), [`${BASE}/filter.bin`]: { body: FILTER, status: 206 } } },
    { name: "a filter whose hash differs", routes: { ...mirror(FILTER), [`${BASE}/filter.bin`]: ok("TAMPERED-BYTES-0123456789-abcdefghij") } },
    { name: "a filter of another length than the manifest says", routes: mirror(FILTER, { bloom_byte_len: 12.5 }) },
    { name: "a filter of another whole length than the manifest says", routes: mirror(FILTER, { bloom_byte_len: 7 }) },
    { name: "a filter hash in capitals", routes: mirror(FILTER, { filter_sha256: sha256(FILTER).toUpperCase() }) },
    { name: "a manifest answered with a wrong content type", routes: { ...mirror(FILTER), [`${BASE}/manifest.json`]: ok(manifestFor(FILTER), { "content-type": "text/html" }) } },
    { name: "a manifest that is HTML", routes: { ...mirror(FILTER), [`${BASE}/manifest.json`]: ok("<html></html>", { "content-type": "text/html" }) } },
    { name: "a manifest that is empty", routes: { ...mirror(FILTER), [`${BASE}/manifest.json`]: ok("") } },
    { name: "a manifest that is null", routes: { ...mirror(FILTER), [`${BASE}/manifest.json`]: ok("null") } },
    { name: "a manifest that is an array", routes: { ...mirror(FILTER), [`${BASE}/manifest.json`]: ok("[]") } },
    { name: "a manifest that is a string", routes: { ...mirror(FILTER), [`${BASE}/manifest.json`]: ok('"x"') } },
    { name: "a manifest with a byte order mark", routes: { ...mirror(FILTER), [`${BASE}/manifest.json`]: ok(`\uFEFF${manifestFor(FILTER)}`) } },
    { name: "a manifest that is not UTF-8", routes: { ...mirror(FILTER), [`${BASE}/manifest.json`]: { bodyBase64: Buffer.concat([Buffer.from('{"a":"'), Buffer.from([0xff]), Buffer.from('"}')]).toString("base64") } } },
    { name: "a manifest with a number that overflows", routes: { ...mirror(FILTER), [`${BASE}/manifest.json`]: ok(manifestFor(FILTER).replace('"advisory_count": 1234', '"advisory_count": 1e999')) } },
    { name: "a manifest with no format version", routes: mirror(FILTER, { format_version: undefined }) },
    { name: "a manifest of format version 2", routes: mirror(FILTER, { format_version: 2 }) },
    { name: "a manifest of format version 1.5", routes: mirror(FILTER, { format_version: 1.5 }) },
    { name: "a manifest with the format version as text", routes: mirror(FILTER, { format_version: "1" }) },
    { name: "a manifest with no advisory count", routes: mirror(FILTER, { advisory_count: undefined }) },
    { name: "a manifest with no byte length and no digest", routes: mirror(FILTER, { bloom_byte_len: undefined, set_digest_sha256: undefined }) },
    { name: "a manifest with no build time", routes: mirror(FILTER, { built_at_rfc3339: undefined }) },
    { name: "a manifest with an empty build time", routes: mirror(FILTER, { built_at_rfc3339: "" }) },
    { name: "a manifest with a numeric build time", routes: mirror(FILTER, { built_at_rfc3339: 5 }) },
    { name: "a manifest with no filter hash", routes: mirror(FILTER, { filter_sha256: undefined }) },
    { name: "a manifest with no source URL", routes: mirror(FILTER, { source_url: undefined }) },
    { name: "a manifest with no target rate", routes: mirror(FILTER, { target_fpr: null }) },
    { name: "a manifest with a text count", routes: mirror(FILTER, { entry_count: "5" }) },
    { name: "a redirect of the manifest", routes: { ...mirror(FILTER), [`${BASE}/manifest.json`]: { headers: { location: `${BASE}/other.json` }, status: 302 }, [`${BASE}/other.json`]: ok(manifestFor(FILTER)) } },
    { name: "a redirect of the filter", routes: { ...mirror(FILTER), [`${BASE}/filter.bin`]: { headers: { location: `${BASE}/other.bin` }, status: 301 }, [`${BASE}/other.bin`]: ok(FILTER) } },
    { name: "a filter in a content coding the client leaves alone", routes: { ...mirror(FILTER), [`${BASE}/filter.bin`]: { bodyBase64: deflateBase64(FILTER), headers: { "content-encoding": "deflate" } } } },
    { name: "a manifest in a content coding the client leaves alone", routes: { ...mirror(FILTER), [`${BASE}/manifest.json`]: { bodyBase64: deflateBase64(manifestFor(FILTER)), headers: { "content-encoding": "deflate" } } } },
    { name: "a filter cut short", routes: { ...mirror(FILTER), [`${BASE}/filter.bin`]: { body: FILTER, truncate: 5 } } },
    { name: "a manifest cut short", routes: { ...mirror(FILTER), [`${BASE}/manifest.json`]: { body: manifestFor(FILTER), truncate: 20 } } },

    // A source the validation refuses before any request.
    // eslint-disable-next-line sonarjs/no-clear-text-protocols -- the case is the refusal of a clear-text source
    refused("a plain http source", "http://endevco.github.io/osv-bloom"),
    refused("another host", "https://example.com/osv-bloom"),
    refused("a host with a port", "https://endevco.github.io:8443/osv-bloom"),
    refused("a loopback address", "https://127.0.0.1:4433"),
    refused("a loopback host", "https://localhost"),
    refused("a source that is no URL", "not a url"),
    refused("a source that is a bare host", "endevco.github.io/osv-bloom"),
    refused("a source with a scheme and no authority", "localhost:8080"),
    refused("a mailto source", "mailto:a@b.c"),
    refused("a source with an empty host", "https://"),
    refused("an http source on another port", "http://example.com:8080/x"),
    refused("an http source on the default port", "http://example.com:80/x"),
    refused("an https source on the default port", "https://example.com:443/x"),
    refused("a long source", `https://example.com/${"a".repeat(300)}`),
    refused("a source with a fragment", "https://example.com/x#frag"),
    refused("a source with a query", "https://example.com/x?a=b"),
    refused("an upper-case scheme", "HTTP://example.com"),

    // Shapes that are Node's by design (the native path hands them over untouched).
    { flags: ["--source", "https://EndEvCo.github.io/osv-bloom"], name: "an upper-case host", routes: mirror(FILTER) },
    { flags: ["--source", "https://endevco.github.io/osv-bloom?x=1"], name: "a source with a query on the allowed host", routes: mirror(FILTER) },
    { flags: ["--source", "https://endevco.github.io/osv-bloom#top"], name: "a source with a fragment on the allowed host", routes: mirror(FILTER) },
    { flags: ["--source", "https://endevco.github.io/osv bloom"], name: "a source with a space in the path", routes: mirror(FILTER) },
    { flags: ["--source", "https://endevco.github.io/a/../osv-bloom"], name: "a source with dot segments", routes: mirror(FILTER) },
    { flags: ["--source", "https://user@endevco.github.io/osv-bloom"], name: "a source with user information", routes: mirror(FILTER) },
    { flags: ["--source", "ftp://example.com/x"], name: "an ftp source", routes: {} },
    { flags: ["--source", "https:endevco.github.io/osv-bloom"], name: "a source without slashes", routes: mirror(FILTER) },
    { flags: ["--source", "https://0x7f.1/osv-bloom"], name: "a hexadecimal address", routes: {} },
    { flags: ["--source", "https://[::1]/osv-bloom"], name: "an IPv6 address", routes: {} },
    { flags: ["--source", "https://exämple.com"], name: "a source with a non-ASCII host", routes: {} },
];
