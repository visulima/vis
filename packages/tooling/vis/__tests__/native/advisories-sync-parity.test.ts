import { spawn } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import { gzipSync } from "node:zlib";

import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";

import type { Answer, DatabaseOptions, Handler, MirrorServer } from "./advisories-fixtures";
import { advisoryJson, dumpAdvisoryDatabase, freshTls, holdLock, startMirror, storedZip, testTls, writeAdvisoryDatabase } from "./advisories-fixtures";
import type { Files, Result } from "./workspace-parity-harness";
import { binary, Harness, nodeEntry, workspaceFiles } from "./workspace-parity-harness";

/**
 * `vis advisories sync --db &lt;path> --format json` exists twice: the Node handler (`src/commands/advisories/sync.ts` over
 * `syncAdvisories`, which ingests through the addon) and the native path (`native/cli/src/advisories_sync.rs`, which
 * requests with the native HTTP client and ingests through the same `vis-core` code). Both run from identical trees against
 * a TLS server standing in for the OSV mirror, and must send the same requests, print the same bytes, end with the same
 * exit status and leave the same files, the database compared by a logical dump (it carries the time of the sync). A run
 * the binary declines must do it before it has written anything, and the delegated run must then match Node. The golden
 * capture of the Node CLI for these cases is `native/cli/tests/fixtures/advisories/sync-golden.json`.
 *
 * What the tests mask: the milliseconds a run took (`durationMs`, `· 25ms`, `1.2s`) and the time of a sync inside the
 * database, because they come from the clock; the random names of the temporary zip in a message. The text output is
 * Node's alone: it drives a live renderer whose number of spinner frames depends on timing, so no byte comparison of it
 * can be exact; its hand-over is tested.
 */

const harness = new Harness(["advisories", "sync"]);
const tls = testTls();
const ETAG = '"etag-1"';
const DB = "cache/db.sqlite";

let scratch: string | undefined;
let counter = 0;
const unlock: string[] = [];
const mirrors: MirrorServer[] = [];

const run = (command: string, args: string[], cwd: string, environment: Record<string, string>): Promise<Result> =>
    new Promise((resolve) => {
        const child = spawn(command, args, { cwd, env: environment, stdio: ["ignore", "pipe", "pipe"] });
        let stdout = "";
        let stderr = "";

        child.stdout.on("data", (chunk: Buffer) => {
            stdout += chunk.toString();
        });
        child.stderr.on("data", (chunk: Buffer) => {
            stderr += chunk.toString();
        });
        child.on("close", (status) => {
            resolve({ status, stderr, stdout });
        });
    });

const environmentOf = (extra: Record<string, string>, ci = true): Record<string, string> => Harness.environment({ NODE_EXTRA_CA_CERTS: tls?.cert ?? "", ...extra }, ci);
const runNode = (args: string[], cwd: string, extra: Record<string, string> = {}, ci = true): Promise<Result> => run(process.execPath, [nodeEntry, "advisories", "sync", ...args], cwd, environmentOf(extra, ci));
const runNative = (args: string[], cwd: string, extra: Record<string, string> = {}, ci = true): Promise<Result> => run(binary as string, ["advisories", "sync", ...args], cwd, environmentOf(extra, ci));
const runDelegated = (args: string[], cwd: string, extra: Record<string, string> = {}, ci = true): Promise<Result> => runNative(args, cwd, { ...extra, VIS_FALLBACK_ENTRY: nodeEntry, VIS_NODE: process.execPath }, ci);

/** The zip of an ecosystem: two advisories for the first, one for the others. */
const zipFor = (ecosystem: string): Buffer => storedZip(Object.fromEntries((ecosystem === "npm" ? ["GHSA-1111", "GHSA-2222"] : ["GHSA-3333"]).map((id) => [`${id}.json`, advisoryJson(id, "left-pad", ecosystem)])));

/** The mirror's standard answers: every `/&lt;ecosystem>/all.zip` has a zip and an ETag; `extra` answers first. */
const standard = (extra?: Handler): Handler => (request) => {
    const given = extra?.(request);

    if (given) {
        return given;
    }

    const match = /^\/([^/]+)\/all\.zip$/.exec(request.path);

    return match ? { body: zipFor(match[1] ?? ""), headers: { etag: ETAG } } : undefined;
};

/** The same, whatever the method: the answer for a GET of `/npm/all.zip`, and `undefined` for any other request. */
const only = (method: string, answer: Answer): Handler => (request) => (request.method === method && request.path === "/npm/all.zip" ? answer : undefined);

const configFor = (hosts: string[]): string => `export default { security: { audit: { advisories: { allowedHosts: ${JSON.stringify(hosts)} } } } };\n`;

/** One workspace tree, with the config that allows `mirror` and the directory the database goes in (the binary makes none). */
const treeOf = (mirror: MirrorServer, spec: Case): Files =>
    workspaceFiles({
        "cache/.keep": "",
        ...(spec.config ?? true ? { "vis.config.ts": configFor([mirror.host, ...(spec.allow?.(mirror) ?? [])]) } : {}),
        ...(typeof spec.files === "function" ? spec.files(mirror) : spec.files),
    });

const database = (options: DatabaseOptions): Buffer => {
    scratch ??= mkdtempSync(join(tmpdir(), "vis-advisories-sync-parity-"));
    counter += 1;

    const path = join(scratch, `db-${counter}.sqlite`);

    writeAdvisoryDatabase(path, options);

    return readFileSync(path);
};

const ecosystemRows = (etag = ETAG) => [{ count: "9", etag, last: "2024-01-01T00:00:00Z", name: "npm" }];
const baseArgs = (mirror: MirrorServer, rest: string[] = []): string[] => ["--db", DB, "--source", mirror.url, "--format", "json", ...rest];

/** The clock out of a text: the milliseconds a run took, and the random name of a temporary zip. */
const masked = (text: string, mirror: MirrorServer): string =>
    text
        .replaceAll(mirror.host, "<HOST>")
        .replaceAll(/"durationMs": \d+/g, '"durationMs": <N>')
        .replaceAll(/\b\d+(?:\.\d)?m?s\b/g, "<N>ms")
        .replaceAll(/\.\d+\.[0-9a-f-]{36}\.zip\.tmp/g, ".<PID>.<UUID>.zip.tmp");

/** What a run left in `root`: every file by content, except the databases (a logical dump) and their sidecars (the size). */
const left = (root: string): Record<string, string> => {
    const out: Record<string, string> = {};

    for (const entry of readdirSync(root, { recursive: true, withFileTypes: true })) {
        const path = join(entry.parentPath, entry.name);
        const name = relative(root, path);

        if (!entry.isFile()) {
            continue;
        }

        if (name.endsWith(".sqlite")) {
            try {
                out[name] = dumpAdvisoryDatabase(path);
            } catch (error) {
                // A file that is not a database (a corrupt one) is compared by its content.
                out[name] = `not a database (${(error as Error).message}): ${Harness.snapshot(root)[name] ?? ""}`;
            }
        } else if (/\.sqlite-(?:wal|shm|journal)$/.test(name)) {
            out[name] = `size ${statSync(path).size}`;
        } else {
            out[name] = Harness.snapshot(root)[name] ?? "";
        }
    }

    return out;
};

interface Observed {
    requests: string[];
    status: number | null;
    stderr: string;
    stdout: string;
    tree: Record<string, string>;
}

const observe = (result: Result, root: string, mirror: MirrorServer, requests: string[]): Observed => {
    return {
        requests,
        status: result.status,
        stderr: masked(Harness.normalize(result.stderr, root), mirror),
        stdout: masked(Harness.normalize(result.stdout, root), mirror),
        tree: left(root),
    };
};

interface Case {
    /** Hosts the config allows besides the mirror's. */
    allow?: (mirror: MirrorServer) => string[];
    args?: (mirror: MirrorServer) => string[];
    config?: boolean;
    extra?: Record<string, string>;
    files?: ((mirror: MirrorServer) => Files) | Files;
    handler?: Handler;
}

/** Runs Node and the binary on identical trees against the same mirror; the binary must have answered. */
const expectParity = async (spec: Case = {}): Promise<{ headers: Record<string, string>[]; native: Observed; node: Observed }> => {
    const mirror = await start(standard(spec.handler));
    const tree = treeOf(mirror, spec);
    const [nodeRoot, nativeRoot] = harness.pair(tree);
    const args = spec.args?.(mirror) ?? baseArgs(mirror);

    mirror.requests.length = 0;
    mirror.headers.length = 0;

    const nodeResult = await runNode(args, nodeRoot, spec.extra);
    const nodeRequests = mirror.requests.splice(0);
    const nodeHeaders = mirror.headers.splice(0);
    const nativeResult = await runNative(args, nativeRoot, spec.extra);
    const nativeRequests = mirror.requests.splice(0);
    const nativeHeaders = mirror.headers.splice(0);

    expect(nativeResult.status, `native stderr: ${nativeResult.stderr}`).not.toBe(70);

    const node = observe(nodeResult, nodeRoot, mirror, nodeRequests);
    const native = observe(nativeResult, nativeRoot, mirror, nativeRequests);

    expect(native).toStrictEqual(node);

    // The headers `fetch` sends are the ones the binary sends, except `accept-encoding`: the CLI's own `fetch` offers the
    // encodings of the undici it runs on (brotli and zstd among them), which the binary cannot decode and so does not offer.
    const withoutEncoding = (list: Record<string, string>[]): Record<string, string>[] => list.map(({ "accept-encoding": _encoding, ...rest }) => rest);

    expect(withoutEncoding(nativeHeaders)).toStrictEqual(withoutEncoding(nodeHeaders));
    expect(nativeHeaders.map((entry) => entry["accept-encoding"])).toStrictEqual(nativeHeaders.map(() => "gzip, deflate"));

    return { headers: nativeHeaders, native, node };
};

/** The binary declines before it writes anything, and the delegated run matches Node. */
const expectDelegation = async (spec: Case = {}, ci = true, compareOutput = true): Promise<Observed> => {
    const mirror = await start(standard(spec.handler));
    const tree = treeOf(mirror, spec);
    const [nodeRoot, nativeRoot] = harness.pair(tree);
    const probe = harness.materialize("native", tree);
    const args = spec.args?.(mirror) ?? baseArgs(mirror);
    const nodeResult = await runNode(args, nodeRoot, spec.extra, ci);
    const nodeRequests = mirror.requests.splice(0);
    const before = left(probe);
    const declined = await runNative(args, probe, spec.extra, ci);

    expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
    expect(declined.stdout, "a declined run prints nothing").toBe("");
    expect(left(probe), "a declined run must not leave the files changed").toStrictEqual(before);

    mirror.requests.length = 0;

    const delegated = await runDelegated(args, nativeRoot, spec.extra, ci);
    const delegatedRequests = mirror.requests.splice(0);
    const observed = observe(delegated, nativeRoot, mirror, delegatedRequests);
    const expected = observe(nodeResult, nodeRoot, mirror, nodeRequests);

    // A run handed over after a request repeats it in Node (the requests are the one thing a hand-over may duplicate), so
    // the delegated run's requests end with the ones of Node's own run.
    expect(delegatedRequests.slice(delegatedRequests.length - nodeRequests.length)).toStrictEqual(nodeRequests);

    // The text output animates a spinner whose number of frames depends on timing: only the result is compared.
    expect({ ...observed, requests: [], ...(compareOutput ? {} : { stderr: "", stdout: "" }) }).toStrictEqual({ ...expected, requests: [], ...(compareOutput ? {} : { stderr: "", stdout: "" }) });

    return observed;
};

const start = async (handler: Handler): Promise<MirrorServer> => {
    const mirror = await startMirror(tls as NonNullable<typeof tls>, handler);

    mirrors.push(mirror);

    return mirror;
};

describe.skipIf(!binary || !tls || process.platform === "win32" || !existsSync(nodeEntry))("vis advisories sync: native vs Node", () => {
    beforeAll(() => {
        harness.setup("vis-advisories-sync-parity-run-");
    });

    afterEach(async () => {
        for (const directory of unlock.splice(0)) {
            if (existsSync(directory)) {
                chmodSync(directory, 0o755);
            }
        }

        await Promise.all(mirrors.splice(0).map(async (mirror) => mirror.close()));
    });

    afterAll(() => {
        harness.teardown();
        rmSync(scratch ?? "", { force: true, recursive: true });
    });

    describe("a run the binary answers", () => {
        it("downloads and ingests into a database that is not there", async () => {
            expect.hasAssertions();

            const { native } = await expectParity();

            expect(native.requests).toStrictEqual(["HEAD /npm/all.zip", "GET /npm/all.zip"]);
            expect(native.stderr).toContain("✓ Sync npm advisories");
            expect(native.status).toBe(0);
        });

        it("sends the headers fetch sends", async () => {
            expect.hasAssertions();

            const { headers } = await expectParity();

            expect(headers).toHaveLength(2);
            expect(headers[0]).toMatchObject({ accept: "*/*", "accept-encoding": "gzip, deflate", "user-agent": "node" });
        });

        it("skips the HEAD with --force", async () => {
            expect.hasAssertions();

            const { native } = await expectParity({ args: (mirror) => baseArgs(mirror, ["--force"]) });

            expect(native.requests).toStrictEqual(["GET /npm/all.zip"]);
        });

        it("reports up to date when the stored ETag is the one of the dump", async () => {
            expect.hasAssertions();

            const { native } = await expectParity({ files: { [DB]: database({ ecosystems: ecosystemRows() }) } });

            expect(native.requests).toStrictEqual(["HEAD /npm/all.zip"]);
            expect(native.stdout).toContain('"upToDate": true');
        });

        it("downloads again for --force whatever the stored ETag", async () => {
            expect.hasAssertions();

            await expectParity({ args: (mirror) => baseArgs(mirror, ["--force"]), files: { [DB]: database({ ecosystems: ecosystemRows() }) } });
        });

        it("ingests over a database whose ETag differs, and keeps the other ecosystems", async () => {
            expect.hasAssertions();

            await expectParity({
                files: {
                    [DB]: database({
                        ecosystems: [
                            { count: "9", etag: '"old"', last: "2024-01-01T00:00:00Z", name: "npm" },
                            { count: "4", etag: '"py"', last: "2024-01-01T00:00:00Z", name: "PyPI" },
                        ],
                    }),
                },
            });
        });

        it("ingests over a database in WAL mode", async () => {
            expect.hasAssertions();

            await expectParity({ files: { [DB]: database({ ecosystems: ecosystemRows('"old"'), wal: true }) } });
        });

        it("goes on to the GET when the HEAD is not ok", async () => {
            expect.hasAssertions();

            for (const status of [404, 500]) {
                const { native } = await expectParity({ handler: (request) => (request.method === "HEAD" ? { status } : undefined) });

                expect(native.requests).toStrictEqual(["HEAD /npm/all.zip", "GET /npm/all.zip"]);
            }
        });

        it("stores no ETag when the server sends none, and an empty one as it is", async () => {
            expect.hasAssertions();

            await expectParity({ handler: only("GET", { body: zipFor("npm") }) });
            await expectParity({ handler: only("GET", { body: zipFor("npm"), headers: { etag: "" } }) });
        });

        it("takes the ETag of the GET when the HEAD has none", async () => {
            expect.hasAssertions();

            await expectParity({ handler: (request) => (request.method === "HEAD" ? { status: 200 } : undefined) });
        });

        it("decodes a gzip body", async () => {
            expect.hasAssertions();

            await expectParity({ handler: only("GET", { body: gzipSync(zipFor("npm")), headers: { "content-encoding": "gzip", etag: ETAG } }) });
        });

        it("ingests an empty zip", async () => {
            expect.hasAssertions();

            await expectParity({ handler: only("GET", { body: storedZip({}), headers: { etag: ETAG } }) });
        });

        it.each([
            ["cargo", "crates.io"],
            ["Composer", "Packagist"],
            ["crates.io", "crates.io"],
            ["dart", "Pub"],
            ["go", "Go"],
            ["Gradle", "Maven"],
            ["hex", "Hex"],
            ["maven", "Maven"],
            ["npm", "npm"],
            ["nuget", "NuGet"],
            ["packagist", "Packagist"],
            ["pub", "Pub"],
            ["PYPI", "PyPI"],
            ["rubygems", "RubyGems"],
            ["swift", "SwiftURL"],
            ["swifturl", "SwiftURL"],
        ])("maps the ecosystem %s to %s", async (name, canonical) => {
            expect.hasAssertions();

            const { native } = await expectParity({ args: (mirror) => baseArgs(mirror, ["--ecosystem", name]) });

            expect(native.requests[0]).toBe(`HEAD /${canonical}/all.zip`);
        });

        it("reads a source with a path, with and without the closing slash", async () => {
            expect.hasAssertions();

            for (const suffix of ["/mirror/", "/mirror", "/a/b.c_d~e-f/"]) {
                const { native } = await expectParity({
                    args: (mirror) => ["--db", DB, "--source", `${mirror.url}${suffix}`, "--format", "json"],
                    handler: (request) => (request.path.endsWith("/npm/all.zip") ? { body: zipFor("npm"), headers: { etag: ETAG } } : undefined),
                });

                expect(native.requests[0]).toMatch(/^HEAD \/.+\/npm\/all\.zip$/);
            }
        });

        it("reads the source and the allowed hosts from a literal config", async () => {
            expect.hasAssertions();

            const mirror = await start(standard());
            const files = workspaceFiles({ "cache/.keep": "", "vis.config.ts": `export default { security: { audit: { advisories: { source: ${JSON.stringify(mirror.url)}, allowedHosts: [${JSON.stringify(mirror.host)}] } } } };\n` });
            const [nodeRoot, nativeRoot] = harness.pair(files);
            const args = ["--db", DB, "--format", "json"];
            const node = await runNode(args, nodeRoot);
            const native = await runNative(args, nativeRoot);

            expect(native.status, native.stderr).toBe(0);
            expect(observe(native, nativeRoot, mirror, [])).toStrictEqual(observe(node, nodeRoot, mirror, []));
        });

        it("answers with a relative path next to the workspace root", async () => {
            expect.hasAssertions();

            await expectParity({ args: (mirror) => ["--db", "db.sqlite", "--source", mirror.url, "--format", "json"] });
        });

        it("reports a zip that does not parse, as the ingest does", async () => {
            expect.hasAssertions();

            const { native } = await expectParity({ handler: only("GET", { body: "not a zip", headers: { etag: ETAG } }) });

            expect(native.status).toBe(1);
            expect(native.stdout).toContain("zip error");
        });

        it("reports an entry that is not JSON, as the ingest does", async () => {
            expect.hasAssertions();

            const { native } = await expectParity({ handler: only("GET", { body: storedZip({ "a.json": "{nope" }), headers: { etag: ETAG } }) });

            expect(native.status).toBe(1);
            expect(native.stdout).toContain("failed JSON parse");
        });

        it("accepts a CA file with several certificates, the server's among them", async () => {
            expect.hasAssertions();

            scratch ??= mkdtempSync(join(tmpdir(), "vis-advisories-sync-parity-"));
            counter += 1;

            const bundle = join(scratch, `bundle-${counter}.pem`);

            writeFileSync(bundle, `${readFileSync(freshTls()?.cert ?? "", "utf8")}\n${readFileSync(tls?.cert ?? "", "utf8")}`);
            await expectParity({ extra: { NODE_EXTRA_CA_CERTS: bundle } });
        });

        it("counts a thousand advisories with the digits of the row", async () => {
            expect.hasAssertions();

            const entries = Object.fromEntries(Array.from({ length: 1001 }, (_unused, index) => [`GHSA-${index}.json`, advisoryJson(`GHSA-${index}`, "left-pad")]));
            const { native } = await expectParity({ handler: only("GET", { body: storedZip(entries), headers: { etag: ETAG } }) });

            expect(native.stderr).toContain("1,001 advisories");
        });
    });

    describe("what the binary hands to Node before it has written anything", () => {
        it.each([
            ["the text output", (mirror: MirrorServer) => ["--db", DB, "--source", mirror.url]],
            ["the table output", (mirror: MirrorServer) => ["--db", DB, "--source", mirror.url, "--format", "table"]],
            ["no --db", (mirror: MirrorServer) => ["--source", mirror.url, "--format", "json"]],
            ["several ecosystems", (mirror: MirrorServer) => baseArgs(mirror, ["--ecosystem", "npm,PyPI"])],
            ["an unknown ecosystem", (mirror: MirrorServer) => baseArgs(mirror, ["--ecosystem", "Foo"])],
            ["a name of the alias table's prototype", (mirror: MirrorServer) => baseArgs(mirror, ["--ecosystem", "constructor"])],
            ["an invalid ecosystem name", (mirror: MirrorServer) => baseArgs(mirror, ["--ecosystem", "../x"])],
            ["an ecosystem with a space", (mirror: MirrorServer) => baseArgs(mirror, ["--ecosystem", " npm"])],
            ["a repeated flag", (mirror: MirrorServer) => baseArgs(mirror, ["--force", "--force"])],
            ["a boolean flag with a value", (mirror: MirrorServer) => baseArgs(mirror, ["--force=false"])],
            ["an empty source", (mirror: MirrorServer) => ["--db", DB, "--source", "", "--format", "json", mirror.url]],
            ["an unknown flag", (mirror: MirrorServer) => baseArgs(mirror, ["--bogus"])],
            ["a positional word", (mirror: MirrorServer) => baseArgs(mirror, ["extra"])],
        ])("%s", async (name, args) => {
            expect.hasAssertions();

            await expectDelegation({ args }, true, !name.startsWith("the text") && !name.startsWith("the table"));
        });

        it.each([
            ["a source that is not https", (mirror: MirrorServer) => mirror.url.replace("https", "http")],
            ["a host that is not allowed", () => "https://example.test"],
            ["an upper-case host", (mirror: MirrorServer) => mirror.url.replace("127.0.0.1", "LOCALHOST")],
            ["a short IPv4 address", (mirror: MirrorServer) => mirror.url.replace("127.0.0.1", "127.1")],
            ["a host with a user name", (mirror: MirrorServer) => mirror.url.replace("//", "//user@")],
            ["a query", (mirror: MirrorServer) => `${mirror.url}/?q=1`],
            ["dot segments", (mirror: MirrorServer) => `${mirror.url}/a/../b`],
            ["a percent sign", (mirror: MirrorServer) => `${mirror.url}/a%41`],
            ["an empty segment", (mirror: MirrorServer) => `${mirror.url}/a//b`],
            ["an explicit default port", () => "https://127.0.0.1:443"],
            ["a port that fetch blocks", () => "https://127.0.0.1:6667"],
        ])("%s", async (_name, source) => {
            expect.hasAssertions();

            // The config allows every host the source names, so that only the shape of the URL can decide.
            await expectDelegation({
                allow: (mirror) => ["127.0.0.1", `localhost:${mirror.host.split(":")[1]}`, "example.test"],
                args: (mirror) => ["--db", DB, "--source", source(mirror), "--format", "json"],
            });
        });

        it("a database at an older schema, which Node rebuilds", async () => {
            expect.hasAssertions();

            await expectDelegation({ files: { [DB]: database({ ecosystems: ecosystemRows('"old"'), version: "1" }) } });
        });

        it("a database at a newer schema", async () => {
            expect.hasAssertions();

            await expectDelegation({ files: { [DB]: database({ ecosystems: ecosystemRows('"old"'), version: "999" }) } });
        });

        it("a database with no schema row", async () => {
            expect.hasAssertions();

            await expectDelegation({ files: { [DB]: database({ ecosystems: ecosystemRows('"old"'), version: null }) } });
        });

        it.each([
            ["a corrupt file", "junk".repeat(500)],
            ["an empty file", ""],
        ])("%s", async (_name, content) => {
            expect.hasAssertions();

            await expectDelegation({ files: { [DB]: content } });
        });

        it("a database in a directory that does not exist", async () => {
            expect.hasAssertions();

            await expectDelegation({ args: (mirror) => ["--db", "missing/dir/db.sqlite", "--source", mirror.url, "--format", "json"] });
        });

        it("a directory that takes no new file", async () => {
            expect.hasAssertions();

            const mirror = await start(standard());
            const tree = treeOf(mirror, { files: { [DB]: database({ ecosystems: ecosystemRows('"old"') }) } });
            const [nodeRoot, nativeRoot] = harness.pair(tree);
            const probe = harness.materialize("native", tree);

            for (const root of [nodeRoot, nativeRoot, probe]) {
                chmodSync(join(root, "cache"), 0o555);
                unlock.push(join(root, "cache"));
            }

            const args = baseArgs(mirror);
            const node = await runNode(args, nodeRoot);
            const before = left(probe);

            mirror.requests.length = 0;

            const declined = await runNative(args, probe);

            expect(declined.status).toBe(70);
            expect(declined.stdout).toBe("");
            expect(mirror.requests, "no request before the temporary zip exists").toStrictEqual([]);
            expect(left(probe)).toStrictEqual(before);

            const delegated = await runDelegated(args, nativeRoot);

            expect(observe(delegated, nativeRoot, mirror, [])).toStrictEqual(observe(node, nodeRoot, mirror, []));
        });

        it("a database another process holds locked", async () => {
            expect.hasAssertions();

            const mirror = await start(standard());
            const [root] = harness.pair(treeOf(mirror, { files: { [DB]: database({ ecosystems: ecosystemRows('"old"') }) } }));
            const holder = await holdLock(join(root, DB));

            try {
                const args = baseArgs(mirror);
                const node = await runNode(args, root);
                const started = Date.now();

                mirror.requests.length = 0;

                const declined = await runNative(args, root);

                expect(declined.status).toBe(70);
                expect(declined.stdout).toBe("");
                expect(mirror.requests).toStrictEqual([]);
                expect(Date.now() - started, "the probe must not wait for the lock").toBeLessThan(2000);

                const delegated = await runDelegated(args, root);

                expect(masked(delegated.stdout, mirror)).toBe(masked(node.stdout, mirror));
                expect(delegated.status).toBe(node.status);
            } finally {
                await holder.release();
            }
        }, 60_000);

        it.each([
            ["a failing GET", { handler: only("GET", { status: 404 }) }],
            ["a server error for the GET", { handler: only("GET", { status: 500 }) }],
            ["a GET without a body", { handler: only("GET", { status: 204 }) }],
            ["a connection that is closed", { handler: () => { return { hangUp: true }; } }],
            ["a redirect", { handler: (request: { path: string }) => (request.path === "/npm/all.zip" ? { headers: { location: "/elsewhere.zip" }, status: 302 } : request.path === "/elsewhere.zip" ? { body: zipFor("npm"), headers: { etag: ETAG } } : undefined) }],
            ["a body in an encoding the binary does not decode", { handler: only("GET", { body: zipFor("npm"), headers: { "content-encoding": "br", etag: ETAG } }) }],
            ["a gzip body named x-gzip", { handler: only("GET", { body: gzipSync(zipFor("npm")), headers: { "content-encoding": "x-gzip", etag: ETAG } }) }],
            ["a response with two etag headers", { handler: only("GET", { body: zipFor("npm"), headers: { etag: ['"a"', '"b"'] } }) }],
            ["a body shorter than its content-length", { handler: only("GET", { body: zipFor("npm").subarray(0, 50), headers: { "content-length": "100000", etag: ETAG } }) }],
            ["an ETag that is not ASCII", { handler: only("GET", { body: zipFor("npm"), headers: { etag: Buffer.from('"é"', "latin1").toString("latin1") } }) }],
        ] satisfies [string, Case][])("%s", async (_name, spec) => {
            expect.hasAssertions();

            await expectDelegation(spec);
        });

        it("a server that Node does not trust either", async () => {
            expect.hasAssertions();

            // The CA file is a valid root that did not sign the server's certificate: both sides fail to verify it.
            await expectDelegation({ extra: { NODE_EXTRA_CA_CERTS: freshTls()?.cert ?? "" } });
        });

        it.each([
            [{ HTTPS_PROXY: "http://127.0.0.1:9" }],
            [{ ALL_PROXY: "http://127.0.0.1:9" }],
            [{ HTTP_PROXY: "http://127.0.0.1:9" }],
            [{ NODE_USE_ENV_PROXY: "1" }],
            [{ SSL_CERT_FILE: "/nonexistent/ca.pem" }],
            [{ SSL_CERT_DIR: "/nonexistent" }],
            [{ NODE_TLS_REJECT_UNAUTHORIZED: "0" }],
            [{ NODE_OPTIONS: "--no-warnings" }],
            [{ NODE_EXTRA_CA_CERTS: "/nonexistent/ca.pem" }],
            [{ LANG: "de_DE.UTF-8" }],
            [{ LC_ALL: "ar_EG.UTF-8" }],
            [{ TERM: "linux" }],
            [{ DEBUG: "1" }],
            [{ NODE_ENV: "test" }],
            [{ PAIL_LOG_LEVEL: "error" }],
            [{ CEREBRO_OUTPUT_LEVEL: "16" }],
            [{ FORCE_COLOR: "1" }],
            [{ FORCE_COLOR: "1", NO_COLOR: "1" }],
        ])("a run with %j", async (extra) => {
            expect.hasAssertions();

            await expectDelegation({ extra });
        });

        it("a CA file that holds a private key", async () => {
            expect.hasAssertions();

            await expectDelegation({ extra: { NODE_EXTRA_CA_CERTS: tls?.key ?? "" } });
        });

        it("a run that is not in CI", async () => {
            expect.hasAssertions();

            await expectDelegation({}, false);
        });

        it.each([
            ["a config Node must evaluate", "export default { security: Object.fromEntries([[\"audit\", { advisories: { allowedHosts: [HOST] } }]]) };\n"],
            ["a config with another key beside the settings", "export default { security: { audit: { advisories: { allowedHosts: [HOST], verify: true } } } };\n"],
            ["a source that is not a string", "export default { security: { audit: { advisories: { allowedHosts: [HOST], source: 1 } } } };\n"],
            ["allowed hosts that are not strings", "export default { security: { audit: { advisories: { allowedHosts: [HOST, 1] } } } };\n"],
            ["a config that names no security block but a Node-only key", "export default { runtime: { name: \"node\" }, security: { audit: { advisories: { allowedHosts: [HOST] } } } };\n"],
        ])("%s", async (_name, config) => {
            expect.hasAssertions();

            await expectDelegation({ config: false, files: (mirror) => { return { "vis.config.ts": config.replaceAll("HOST", JSON.stringify(mirror.host)) }; } });
        });

        it("a run below the workspace root", async () => {
            expect.hasAssertions();

            const mirror = await start(standard());
            const tree = treeOf(mirror, { files: { "packages/a/package.json": '{"name":"a"}\n' } });
            const [nodeRoot, nativeRoot] = harness.pair(tree);
            const args = ["--db", "../../cache/db.sqlite", "--source", mirror.url, "--format", "json"];
            const node = await runNode(args, join(nodeRoot, "packages/a"));
            const declined = await runNative(args, join(nativeRoot, "packages/a"));

            expect(declined.status).toBe(70);

            const delegated = await runDelegated(args, join(nativeRoot, "packages/a"));

            expect(masked(Harness.normalize(delegated.stdout, nativeRoot), mirror)).toBe(masked(Harness.normalize(node.stdout, nodeRoot), mirror));
        });
    });

    it("leaves no temporary zip behind, whichever way a run ends", async () => {
        expect.hasAssertions();

        for (const handler of [undefined, only("GET", { body: "not a zip", headers: { etag: ETAG } }), only("GET", { status: 404 })]) {
            const mirror = await start(standard(handler));
            const [, nativeRoot] = harness.pair(treeOf(mirror, {}));

            await runNative(baseArgs(mirror), nativeRoot);
            mkdirSync(join(nativeRoot, "cache"), { recursive: true });
            writeFileSync(join(nativeRoot, "cache", ".keep"), "");

            expect(Object.keys(left(nativeRoot)).filter((name) => name.endsWith(".tmp"))).toStrictEqual([]);
        }
    });
});
