import { chmodSync, existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import type { Case, Expected, GoldenCase } from "./bloom-sync-fixture";
import { BloomServer, CASES, sha256 } from "./bloom-sync-fixture";
import type { Files } from "./workspace-parity-harness";
import { binary, Harness, nodeEntry, workspaceFiles } from "./workspace-parity-harness";

/**
 * `vis advisories bloom sync --format json --cache-dir &lt;dir>` exists twice: the Node command (`src/commands/advisories/bloom-sync.ts`
 * with `syncOsvBloom`) and the native path (`native/cli/src/advisories_bloom_sync/`).
 *
 * The mirror is an `https` host on an allowlist (`endevco.github.io`), and the binary trusts the bundled roots only and hands over a
 * run with a proxy or a CA file in the environment, so no process test can point the binary at a local server. The proof is in
 * three parts instead:
 *
 * 1. `golden`: every case of `bloom-sync-fixture.ts` runs through the built Node CLI, whose `fetch` a preloaded shim sends to a local
 *    fixture server, and what it printed and wrote (and which requests it made) must equal `native/cli/tests/fixtures/advisories-bloom-sync.json`
 *    (`UPDATE_BLOOM_GOLDEN=1` rewrites the file). The Rust tests of the native path replay the same routes against its own code and compare
 *    with the same file, so both sides answer to one record.
 * 2. `binary vs Node`: the shapes that make no request (a `--source` the validation refuses) run through both, and the binary must answer
 *    itself: same stdout, stderr, exit status, files, and the cache directory both leave behind.
 * 3. `hand-over`: every other shape that reaches the binary is declined before it writes or requests anything (exit 70 under
 *    `VIS_PARITY_DECLINE`, the tree untouched).
 *
 * The clock decides `durationMs`, the time of the progress row and `fetchedAtIso`; they are masked in the record.
 */

const UPDATE = Boolean(process.env["UPDATE_BLOOM_GOLDEN"]);
const harness = new Harness(["advisories", "bloom", "sync"]);
const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const goldenPath = join(packageRoot, "native", "cli", "tests", "fixtures", "advisories-bloom-sync.json");
const shim = join(dirname(fileURLToPath(import.meta.url)), "__fixtures__", "bloom-sync-fetch-shim.mjs");

/**
 * The cases whose answer the native path leaves to Node, after a request or before: the manifest is not JSON Node's parser words the same way,
 * `toLocaleString` formats the count another way, the request redirects, the body is cut short, `fetch` refuses a header or the cache
 * is not shaped as expected, or the `--source` is a URL the binary does not read.
 */
const HANDOVER = new Set([
    "a filter.bin that is a directory",
    "a filter cut short",
    "a filter in a content coding the client leaves alone",
    "a hexadecimal address",
    "a manifest answered 204",
    "a manifest cut short",
    "a manifest in a content coding the client leaves alone",
    "a manifest that is empty",
    "a manifest that is HTML",
    "a manifest that is not UTF-8",
    "a manifest that is null",
    "a manifest with a byte order mark",
    "a manifest with a number that overflows",
    "an ftp source",
    "an IPv6 address",
    "an upper-case host",
    "a redirect of the filter",
    "a redirect of the manifest",
    "a source with a fragment on the allowed host",
    "a source with a non-ASCII host",
    "a source with a query on the allowed host",
    "a source with a space in the path",
    "a source with dot segments",
    "a source without slashes",
    "a source with user information",
    "a state.json that is a directory",
    "a state file that is not JSON",
    "a state file with a lone surrogate",
    "a state file with a number past the range",
    "a stored etag with a control character",
    "a stored etag with padding",
    "fresh sync with a fractional entry count",
    "fresh sync with a negative entry count",
    "fresh sync with an entry count past 2^53",
]);

const MASK_DURATION = /"durationMs": \d+/g;
const MASK_ROW = /(\u00B7 )(?:\d+ms|\d+\.\ds)$/gm;
const MASK_TEMPORARY = /\.\d+\.[\da-f]{8}-[\da-f]{4}-[\da-f]{4}-[\da-f]{4}-[\da-f]{12}\.tmp/g;
const MASK_TIME = /"fetchedAtIso": "[^"]*"/g;

/** The content of a file as the record keeps it: whole (with the time of a sync masked) when short, its hash and length otherwise. */
const fileRecord = (bytes: Buffer): string => (bytes.length > 400 ? `sha256:${sha256(bytes)}:${String(bytes.length)}` : bytes.toString("utf8").replaceAll(MASK_TIME, '"fetchedAtIso": "<ISO>"'));

const filesOf = (directory: string): Record<string, string> => {
    if (!existsSync(directory)) {
        return { "<no directory>": "" };
    }

    return Object.fromEntries(readdirSync(directory, { withFileTypes: true }).map((entry) => [entry.name, entry.isDirectory() ? "<directory>" : fileRecord(readFileSync(join(directory, entry.name)))]));
};

const place = (cache: string, testCase: Case): void => {
    if (testCase.initial === undefined) {
        return;
    }

    mkdirSync(cache, { recursive: true });

    for (const [name, content] of Object.entries(testCase.initial)) {
        writeFileSync(join(cache, name), content);
    }

    for (const name of testCase.initialDirectories ?? []) {
        mkdirSync(join(cache, name));
    }
};

const server = new BloomServer();

/** What Node prints and writes for `testCase`, with the clock masked. */
const capture = async (testCase: Case): Promise<Expected> => {
    await server.reset(testCase.routes ?? {});

    const root = harness.materialize("node", workspaceFiles({}));
    const cache = join(root, "cache");

    place(cache, testCase);

    const result = harness.runNode(["--format", "json", "--cache-dir", "cache", ...(testCase.flags ?? [])], root, {
        NODE_OPTIONS: `--import=${shim}`,
        VIS_TEST_BLOOM_PORT: String(server.port),
    });
    const handover = HANDOVER.has(testCase.name);

    return {
        files: filesOf(cache),
        handover,
        requests: await server.requests(),
        status: result.status ?? -1,
        stderr: result.stderr.replaceAll(MASK_ROW, "$1<DUR>").replaceAll(MASK_TEMPORARY, ".<PID>.<UUID>.tmp"),
        stdout: result.stdout.replaceAll(MASK_DURATION, '"durationMs": "<MS>"').replaceAll(MASK_TEMPORARY, ".<PID>.<UUID>.tmp"),
    };
};

const readGolden = (): GoldenCase[] => (existsSync(goldenPath) ? (JSON.parse(readFileSync(goldenPath, "utf8")) as { cases: GoldenCase[] }).cases : []);

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis advisories bloom sync: native vs Node", () => {
    beforeAll(async () => {
        harness.setup("vis-bloom-sync-parity-");
        await server.start();
    });

    afterAll(() => {
        server.stop();
        harness.teardown();
    });

    describe.skipIf(UPDATE)("golden record of Node", () => {
        const golden = readGolden();

        it.each(CASES.map((testCase) => [testCase.name, testCase] as const))("%s", async (name, testCase) => {
            expect.hasAssertions();

            const expected = await capture(testCase);
            const recorded = golden.find((entry) => entry.name === name);

            expect(recorded, `${name} is not in the record; run with UPDATE_BLOOM_GOLDEN=1`).toBeDefined();
            expect(structuredClone({ ...testCase, expected })).toStrictEqual(recorded);
        });

        it("records every case once", () => {
            expect.hasAssertions();
            expect(new Set(CASES.map((testCase) => testCase.name)).size).toBe(CASES.length);
            expect(golden.map((entry) => entry.name)).toStrictEqual(CASES.map((testCase) => testCase.name));
        });
    });

    describe.runIf(UPDATE)("rewriting the record", () => {
        it("captures every case and writes the file", async () => {
            expect.hasAssertions();

            const captured: GoldenCase[] = [];

            for (const testCase of CASES) {
                captured.push({ ...testCase, expected: await capture(testCase) });
            }

            writeFileSync(goldenPath, `${JSON.stringify({ cases: captured }, undefined, 2)}\n`);

            expect(captured).toHaveLength(CASES.length);
        }, 300_000);
    });

    describe("binary vs Node, for the shapes that make no request", () => {
        const noRequest = CASES.filter((testCase) => testCase.name.startsWith("refuses "));

        it.each(noRequest.map((testCase) => [testCase.name, testCase] as const))("answers %s as Node does", (_name, testCase) => {
            expect.hasAssertions();

            const args = ["--format", "json", "--cache-dir", "cache", ...(testCase.flags ?? [])];
            const [nodeRoot, nativeRoot] = harness.pair(workspaceFiles({}));
            const node = harness.runNode(args, nodeRoot);
            const native = harness.runNative(args, nativeRoot);

            expect(native.status, `native stderr: ${native.stderr}`).not.toBe(70);
            expect(Harness.outcome(native, nativeRoot)).toStrictEqual(Harness.outcome(node, nodeRoot));
            // `syncOsvBloom` makes the cache directory before it looks at the source, and so does the binary.
            expect(existsSync(join(nodeRoot, "cache"))).toBe(true);
            expect(existsSync(join(nativeRoot, "cache"))).toBe(true);
            expect(native.status).toBe(1);
        });

        it("answers with the same cache directory path, relative or absolute", () => {
            expect.hasAssertions();

            const [nodeRoot, nativeRoot] = harness.pair(workspaceFiles({}));
            const node = harness.runNode(["--format=json", `--cache-dir=${join(nodeRoot, "deep", "er")}`, "--source=https://example.com", "--force"], nodeRoot);
            const native = harness.runNative(["--format=json", `--cache-dir=${join(nativeRoot, "deep", "er")}`, "--source=https://example.com", "--force"], nativeRoot);

            expect(native.status, `native stderr: ${native.stderr}`).not.toBe(70);
            expect(Harness.outcome(native, nativeRoot)).toStrictEqual(Harness.outcome(node, nodeRoot));
            expect(existsSync(join(nativeRoot, "deep", "er"))).toBe(true);
        });
    });

    describe("hand-over", () => {
        const JSON_ARGS = ["--format", "json", "--cache-dir", "cache"];

        /** The binary declines (exit 70, nothing printed) and leaves the tree, the cache directory included, as it was. */
        const declines = (args: string[], extra: Record<string, string> = {}, files: Files = {}, prepare?: (root: string) => void, ci = true): void => {
            const root = harness.materialize("native", workspaceFiles(files));

            prepare?.(root);

            const before = { directories: readdirSync(root, { recursive: true }).map(String).toSorted(), files: Harness.snapshot(root) };
            const result = harness.runNative(args, root, extra, ci);

            expect(result.status, `stdout: ${result.stdout} stderr: ${result.stderr}`).toBe(70);
            expect(result.stdout).toBe("");
            expect({ directories: readdirSync(root, { recursive: true }).map(String).toSorted(), files: Harness.snapshot(root) }).toStrictEqual(before);
        };

        it.each([
            ["the table output", ["--cache-dir", "cache"]],
            ["the table output, spelled out", ["--format", "table", "--cache-dir", "cache"]],
            ["no cache directory", ["--format", "json"]],
            ["a cache directory without a value", ["--format", "json", "--cache-dir"]],
            ["an empty cache directory", ["--format", "json", "--cache-dir="]],
            ["a cache directory that looks like a flag", ["--format", "json", "--cache-dir", "-x"]],
            ["a cache directory twice", [...JSON_ARGS, "--cache-dir", "other"]],
            ["an unknown flag", [...JSON_ARGS, "--unknown"]],
            ["a positional word", [...JSON_ARGS, "extra"]],
            ["--force with a value", [...JSON_ARGS, "--force=false"]],
            ["--force twice", [...JSON_ARGS, "--force", "--force"]],
            ["--no-force", [...JSON_ARGS, "--no-force"]],
            ["an empty source", [...JSON_ARGS, "--source="]],
            ["a source twice", [...JSON_ARGS, "--source", "https://example.com", "--source", "https://example.org"]],
            ["a format of json twice", [...JSON_ARGS, "--format", "json"]],
            ["a global option", ["--cwd", ".", ...JSON_ARGS]],
            ["a source with a query on the allowed host", [...JSON_ARGS, "--source", "https://endevco.github.io/osv-bloom?x=1"]],
            ["an upper-case host", [...JSON_ARGS, "--source", "https://EndEvCo.github.io/osv-bloom"]],
            ["an http source with an upper-case host", [...JSON_ARGS, "--source", "http://Example.com"]],
            ["a source with a port the parser may drop", [...JSON_ARGS, "--source", "https://example.com:0443"]],
            ["a numeric host", [...JSON_ARGS, "--source", "https://1.2.3/x"]],
            ["a source with a space", [...JSON_ARGS, "--source", "https://example.com/a b"]],
            ["an ftp source", [...JSON_ARGS, "--source", "ftp://example.com/x"]],
            ["a colour flag", [...JSON_ARGS, "--no-color"]],
            ["a cache directory with a parent part", ["--format", "json", "--cache-dir", "link/../cache"]],
            ["a cache directory that is a parent part", ["--format", "json", "--cache-dir=.."]],
        ])("declines %s before it touches anything", (_name, args) => {
            expect.hasAssertions();

            declines(args);
        });

        it.each([
            ["a proxy", { HTTPS_PROXY: "http://127.0.0.1:9" }],
            ["a lower-case proxy", { https_proxy: "http://127.0.0.1:9" }],
            ["a CA file", { NODE_EXTRA_CA_CERTS: "/nonexistent.pem" }],
            ["a Node option", { NODE_OPTIONS: "--no-warnings" }],
            ["debug output", { DEBUG: "vis" }],
            ["a cerebro output level", { CEREBRO_OUTPUT_LEVEL: "16" }],
            ["a forced colour", { FORCE_COLOR: "1" }],
            ["a colour provider", { GITHUB_ACTIONS: "true" }],
            ["a Linux console", { TERM: "linux" }],
            ["another locale", { LANG: "de_DE.UTF-8" }],
            ["another locale in LC_ALL", { LC_ALL: "fr_FR.UTF-8" }],
            ["an inherited workspace root", { VIS_MONOREPO_ROOT: "/elsewhere" }],
        ])("declines with %s in the environment", (_name, extra) => {
            expect.hasAssertions();

            declines(JSON_ARGS, extra);
        });

        it("declines outside CI", () => {
            expect.hasAssertions();

            declines(JSON_ARGS, {}, {}, undefined, false);
        });

        it.each([
            ["a config file", { "vis.config.ts": "export default {};\n" }],
            ["a Deno file", { "deno.json": "{}\n" }],
        ])("declines with %s in the workspace", (_name, files) => {
            expect.hasAssertions();

            declines(JSON_ARGS, {}, files);
        });

        it("declines from a directory that is not the workspace root", () => {
            expect.hasAssertions();

            const root = harness.materialize("native", workspaceFiles({ "packages/a/package.json": "{}\n" }));
            const result = harness.runNative(JSON_ARGS, join(root, "packages", "a"));

            expect(result.status).toBe(70);
            expect(existsSync(join(root, "packages", "a", "cache"))).toBe(false);
        });

        it("declines a cache path that is a file, without a request", () => {
            expect.hasAssertions();

            declines(JSON_ARGS, {}, { cache: "in the way" });
        });

        // Root can write into any directory, so the run would go on to the network.
        it.skipIf(process.getuid?.() === 0)("declines a cache directory this process cannot write into, without a request", () => {
            expect.hasAssertions();

            declines(JSON_ARGS, {}, {}, (root) => {
                mkdirSync(join(root, "cache"));
                chmodSync(join(root, "cache"), 0o555);
            });
        });

        it("declines a cache file that is a directory, without a request", () => {
            expect.hasAssertions();

            declines(JSON_ARGS, {}, {}, (root) => {
                mkdirSync(join(root, "cache", "filter.bin"), { recursive: true });
            });
        });
    });
});
