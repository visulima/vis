import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";

import type { DatabaseOptions } from "./advisories-fixtures";
import { holdLock, writeAdvisoryDatabase } from "./advisories-fixtures";
import type { Files } from "./workspace-parity-harness";
import { binary, Harness, nodeEntry, workspaceFiles } from "./workspace-parity-harness";

/**
 * `vis advisories status --db &lt;path>` exists twice: the Node handler (`src/commands/advisories/status.ts`, which reads the
 * database through the addon) and the native path (`native/cli/src/advisories_status.rs`, which reads it through the same
 * `vis-core` code). For every database the native path accepts it must print the same bytes, end with the same exit status
 * and leave the same files as Node, WAL sidecars included; every database or invocation it declines must be handed to Node
 * before anything is printed (see `workspace-parity-harness.ts` for how both are proved). The golden capture of the Node
 * CLI for each case is `native/cli/tests/fixtures/advisories/status-golden.json`.
 *
 * The databases are written with `node:sqlite` (`advisories-fixtures.ts`), so they do not depend on the ingest. What
 * depends on the clock is the age column: the times here are years back, or hours and days from a fixed offset to now, so a
 * run on either side reads the same unit.
 */

const harness = new Harness(["advisories", "status"]);
const DB = "cache/db.sqlite";
const NOW = Date.now();

const ecosystems = [
    { count: "5", etag: '"abc"', last: "2024-01-01T00:00:00Z", name: "PyPI" },
    { count: "123456", etag: '"0123456789abcdef0123456789abcdef"', last: "2024-06-01T12:34:56Z", name: "npm" },
];

/** The directory the databases are written to; made on first use, because the tables of cases below build their trees while the file loads. */
let scratch: string | undefined;
let counter = 0;
const locked: string[] = [];

/** The bytes of a database written with `options`. */
const database = (given?: DatabaseOptions): Buffer => {
    const options = given ?? { ecosystems };

    counter += 1;

    scratch ??= mkdtempSync(join(tmpdir(), "vis-advisories-status-parity-"));

    const path = join(scratch, `db-${counter}.sqlite`);

    writeAdvisoryDatabase(path, options);

    return readFileSync(path);
};

const files = (options?: DatabaseOptions): Files => workspaceFiles({ [DB]: database(options) });

const ago = (milliseconds: number): string => new Date(NOW - milliseconds).toISOString().replace(/\.\d{3}Z$/, "Z");

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis advisories status: native vs Node", () => {
    beforeAll(() => {
        harness.setup("vis-advisories-status-parity-run-");
    });

    afterEach(() => {
        for (const directory of locked.splice(0)) {
            if (existsSync(directory)) {
                chmodSync(directory, 0o755);
            }
        }
    });

    afterAll(() => {
        harness.teardown();
        rmSync(scratch ?? "", { force: true, recursive: true });
    });

    describe("a database the binary reads", () => {
        it.each([
            ["table", []],
            ["json", ["--format", "json"]],
            ["table, named", ["--format", "table"]],
            ["inline flags", ["--format=json"]],
            ["any order of the flags", ["--format", "json", "--db", DB]],
        ])("prints what Node prints (%s)", (name, rest) => {
            expect.hasAssertions();

            const args = name === "any order of the flags" ? rest : ["--db", DB, ...rest];

            harness.expectParity(files(), args);
        });

        it("prints the path as it was typed, absolute or relative", () => {
            expect.hasAssertions();

            const [nodeRoot, nativeRoot] = harness.pair(files());
            const node = harness.runNode(["--db", join(nodeRoot, DB), "--format", "json"], nodeRoot);
            const native = harness.runNative(["--db", join(nativeRoot, DB), "--format", "json"], nativeRoot);

            expect(native.status).toBe(0);
            expect(Harness.outcome(native, nativeRoot)).toStrictEqual(Harness.outcome(node, nodeRoot));
        });

        it("breaks a long path onto its own line the way pail does", () => {
            expect.hasAssertions();

            const long = `${"deep/".repeat(20)}db.sqlite`;

            harness.expectParity(workspaceFiles({ [long]: database() }), ["--db", long]);
        });

        it.each([["40"], ["60"], ["100"], ["200"]])("lays the table out for %s columns", (columns) => {
            expect.hasAssertions();

            harness.expectParity(files({ ecosystems: [{ count: "1234", etag: `"${"e".repeat(40)}"`, last: "2024-06-01T12:34:56Z", name: "npm" }] }), ["--db", DB], { COLUMNS: columns });
        });

        it.each([
            ["a missing database", workspaceFiles({}), []],
            ["a missing database, JSON", workspaceFiles({}), ["--format", "json"]],
            ["no ecosystem rows", files({}), []],
            ["no ecosystem rows, JSON", files({}), ["--format", "json"]],
        ])("answers %s", (_name, tree, rest) => {
            expect.hasAssertions();

            harness.expectParity(tree, ["--db", DB, ...rest]);
        });

        it.each([
            ["an older schema", { ecosystems, version: "1" }],
            ["a newer schema", { ecosystems, version: "999" }],
            ["no schema row", { ecosystems, version: null }],
            ["a schema row that is not a number", { ecosystems, version: "garbage" }],
            ["an ecosystem with no ETag", { ecosystems: [{ count: "10", last: "2024-06-01T12:34:56Z", name: "npm" }] }],
            ["an ecosystem never synced", { ecosystems: [{ count: "10", last: "", name: "npm" }] }],
            ["an ecosystem with only an unrelated row", { ecosystems: [{ name: "npm" }] }],
            ["an empty ETag", { ecosystems: [{ count: "10", etag: "", last: "2024-06-01T12:34:56Z", name: "npm" }] }],
            ["a count that is not a number", { ecosystems: [{ count: "abc", last: "2024-06-01T12:34:56Z", name: "npm" }] }],
            ["a count past what the addon hands to JavaScript", { ecosystems: [{ count: "5000000000", last: "2024-06-01T12:34:56Z", name: "npm" }] }],
            ["a long ecosystem name", { ecosystems: [{ count: "1", last: "2024-06-01T12:34:56Z", name: "a-very-long-ecosystem-name" }] }],
            ["a time in the future", { ecosystems: [{ count: "10", last: "2999-01-01T00:00:00Z", name: "npm" }] }],
            ["a long ETag that wraps", { ecosystems: [{ count: "1234", etag: `"${"e".repeat(70)}"`, last: "2024-06-01T12:34:56Z", name: "npm" }] }],
            ["a time just now", { ecosystems: [{ count: "10", last: ago(5000), name: "npm" }] }],
            ["a time 90 minutes ago", { ecosystems: [{ count: "10", last: ago(90 * 60_000), name: "npm" }] }],
            ["a time 2.5 days ago", { ecosystems: [{ count: "10", last: ago(60 * 3_600_000), name: "npm" }] }],
        ] satisfies [string, DatabaseOptions][])("prints %s", (_name, options) => {
            expect.hasAssertions();

            harness.expectParity(files(options), ["--db", DB]);
            harness.expectParity(files(options), ["--db", DB, "--format", "json"]);
        });

        it("leaves the -wal and -shm files a read-only open of a WAL database makes, as Node does", () => {
            expect.hasAssertions();

            const result = harness.expectParity(files({ ecosystems, wal: true }), ["--db", DB]);

            expect(result.status).toBe(0);
        });

        it("reads a database in a directory it cannot write to", () => {
            expect.hasAssertions();

            const [nodeRoot, nativeRoot] = harness.pair(files());

            for (const root of [nodeRoot, nativeRoot]) {
                chmodSync(join(root, "cache"), 0o555);
                locked.push(join(root, "cache"));
            }

            const node = harness.runNode(["--db", DB], nodeRoot);
            const native = harness.runNative(["--db", DB], nativeRoot);

            expect(native.status, native.stderr).toBe(0);
            expect(Harness.outcome(native, nativeRoot)).toStrictEqual(Harness.outcome(node, nodeRoot));
        });
    });

    describe("the locale of the counts", () => {
        it.each([
            [{ LANG: "en_US.UTF-8" }],
            [{ LC_ALL: "C" }],
            [{ LANG: "de_DE.UTF-8", LC_ALL: "en_US.UTF-8" }],
        ])("groups digits with commas under %j", (extra) => {
            expect.hasAssertions();

            const result = harness.expectParity(files(), ["--db", DB], extra);

            expect(result.stdout).toContain("123,456");
        });

        it.each([[{ LANG: "de_DE.UTF-8" }], [{ LC_ALL: "en_IN" }], [{ LC_MESSAGES: "fr_FR.UTF-8" }], [{ LANG: "ar_EG.UTF-8" }]])("hands every count to Node under %j", (extra) => {
            expect.hasAssertions();

            // The locale decides the digits of a small count as well (`ar_EG` writes its own).
            harness.expectDelegation(files(), ["--db", DB], extra);
            harness.expectDelegation(files({ ecosystems: [{ count: "999", last: "2024-06-01T12:34:56Z", name: "npm" }] }), ["--db", DB], extra);
        });

        it("does not need the locale for JSON", () => {
            expect.hasAssertions();

            harness.expectParity(files(), ["--db", DB, "--format", "json"], { LANG: "de_DE.UTF-8" });
        });
    });

    describe("what the binary hands to Node before it prints anything", () => {
        it.each([
            ["a corrupt file", workspaceFiles({ [DB]: "this is not a database ".repeat(100) })],
            ["an empty file", workspaceFiles({ [DB]: "" })],
            ["a database with no tables", workspaceFiles({ [DB]: database({ extra: (handle) => { handle.exec("DROP TABLE meta"); } }) })],
            ["a time only JavaScript can read", files({ ecosystems: [{ count: "10", last: "yesterday", name: "npm" }] })],
            ["a time with a day the calendar does not have", files({ ecosystems: [{ count: "10", last: "2024-02-30T00:00:00Z", name: "npm" }] })],
            ["an ETag that is not ASCII", files({ ecosystems: [{ count: "10", etag: '"é"', last: "2024-06-01T12:34:56Z", name: "npm" }] })],
            ["an ETag of wide symbols", files({ ecosystems: [{ count: "10", etag: "——→→", last: "2024-06-01T12:34:56Z", name: "npm" }] })],
        ] satisfies [string, Files][])("%s", (_name, tree) => {
            expect.hasAssertions();

            const [nodeRoot, nativeRoot] = harness.pair(tree);
            const probe = harness.materialize("native", tree);

            const node = harness.runNode(["--db", DB], nodeRoot);
            const before = Harness.snapshot(probe);
            const declined = harness.runNative(["--db", DB], probe);

            expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
            expect(declined.stdout, "a declined run prints nothing").toBe("");
            expect(Harness.snapshot(probe), "a declined run must not touch the files").toStrictEqual(before);

            const delegated = harness.runNative(["--db", DB], nativeRoot, { VIS_FALLBACK_ENTRY: nodeEntry, VIS_NODE: process.execPath });

            expect(Harness.outcome(delegated, nativeRoot)).toStrictEqual(Harness.outcome(node, nodeRoot));
        });

        it("a database in WAL mode in a read-only directory", () => {
            expect.hasAssertions();

            const tree = files({ ecosystems, wal: true });
            const [nodeRoot, nativeRoot] = harness.pair(tree);
            const probe = harness.materialize("native", tree);

            for (const root of [nodeRoot, nativeRoot, probe]) {
                chmodSync(join(root, "cache"), 0o555);
                locked.push(join(root, "cache"));
            }

            const node = harness.runNode(["--db", DB], nodeRoot);
            const before = Harness.snapshot(probe);
            const declined = harness.runNative(["--db", DB], probe);

            expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
            expect(declined.stdout).toBe("");
            expect(Harness.snapshot(probe)).toStrictEqual(before);

            const delegated = harness.runNative(["--db", DB], nativeRoot, { VIS_FALLBACK_ENTRY: nodeEntry, VIS_NODE: process.execPath });

            expect(Harness.outcome(delegated, nativeRoot)).toStrictEqual(Harness.outcome(node, nodeRoot));
        });

        it("a run declined after it read a WAL database leaves the files Node's own read leaves", () => {
            expect.hasAssertions();

            const tree = files({ ecosystems: [{ count: "10", last: "yesterday", name: "npm" }], wal: true });
            const [nodeRoot] = harness.pair(tree);
            const probe = harness.materialize("native", tree);
            const node = harness.runNode(["--db", DB], nodeRoot);
            const declined = harness.runNative(["--db", DB], probe);

            expect(declined.status).toBe(70);
            expect(declined.stdout).toBe("");
            expect(Harness.snapshot(probe)).toStrictEqual(Harness.outcome(node, nodeRoot).tree);
        });

        it("a database whose size sits on a power of 1024", () => {
            expect.hasAssertions();

            const tree = files({
                ecosystems,
                extra: (handle) => {
                    handle.exec("CREATE TABLE padding (data BLOB)");

                    const insert = handle.prepare("INSERT INTO padding VALUES (zeroblob(3000))");
                    const pages = () => (handle.prepare("PRAGMA page_count").get() as { page_count: number }).page_count;

                    while (pages() < 256) {
                        insert.run();
                    }
                },
            });

            expect((tree[DB] as Buffer)).toHaveLength(1_048_576);

            harness.expectDelegation(tree, ["--db", DB]);
            harness.expectParity(tree, ["--db", DB, "--format", "json"]);
        });

        it("a directory where the database is", () => {
            expect.hasAssertions();

            const tree = workspaceFiles({ [`${DB}/keep`]: "x" });

            harness.expectDelegation(tree, ["--db", DB]);
        });

        it.skipIf(process.getuid?.() === 0)("a database the user may not read", () => {
            expect.hasAssertions();

            const [nodeRoot] = harness.pair(files());
            const path = join(nodeRoot, DB);

            chmodSync(path, 0o000);

            let results: ReturnType<typeof harness.runNode>[];

            try {
                const node = harness.runNode(["--db", DB], nodeRoot);
                const declined = harness.runNative(["--db", DB], nodeRoot);
                const delegated = harness.runNative(["--db", DB], nodeRoot, { VIS_FALLBACK_ENTRY: nodeEntry, VIS_NODE: process.execPath });

                results = [node, declined, delegated];
            } finally {
                chmodSync(path, 0o644);
            }

            const [node, declined, delegated] = results as [(typeof results)[0], (typeof results)[0], (typeof results)[0]];

            expect(declined.status).toBe(70);
            expect(declined.stdout).toBe("");
            expect(Harness.outcome(delegated, nodeRoot)).toStrictEqual(Harness.outcome(node, nodeRoot));
        });

        it("a database another process holds locked: the binary waits for nothing and Node waits once", async () => {
            expect.hasAssertions();

            const [root] = harness.pair(files());
            const holder = await holdLock(join(root, DB));

            try {
                const node = harness.runNode(["--db", DB], root);

                expect(node.status).toBe(1);

                const started = Date.now();
                const declined = harness.runNative(["--db", DB], root);

                expect(declined.status).toBe(70);
                expect(declined.stdout).toBe("");
                expect(Date.now() - started, "the probe must not wait for the lock").toBeLessThan(2000);

                const delegated = harness.runNative(["--db", DB], root, { VIS_FALLBACK_ENTRY: nodeEntry, VIS_NODE: process.execPath });

                expect(Harness.outcome(delegated, root)).toStrictEqual(Harness.outcome(node, root));
            } finally {
                await holder.release();
            }
        }, 60_000);

        it.each([
            ["no --db", []],
            ["no --db, JSON", ["--format", "json"]],
            ["an empty --db", ["--db", ""]],
            ["a missing value", ["--db"]],
            ["a dash-led value", ["--db", "-x"]],
            ["a repeated --db", ["--db", DB, "--db", "other"]],
            ["a repeated --format", ["--db", DB, "--format", "json", "--format", "json"]],
            ["an unknown format", ["--db", DB, "--format", "yaml"]],
            ["an empty format", ["--db", DB, "--format", ""]],
            ["a format in capitals", ["--db", DB, "--format", "JSON"]],
            ["a flag of another command", ["--db", DB, "--force"]],
            ["an unknown flag", ["--db", DB, "--bogus"]],
            ["a positional word", ["--db", DB, "extra"]],
            ["a path with a space", ["--db", "a b/db.sqlite"]],
            ["a path that is not ASCII", ["--db", "café/db.sqlite"]],
        ])("%s", (_name, args) => {
            expect.hasAssertions();

            harness.expectDelegation(files(), args);
        });

        it.each([
            [{ DEBUG: "1" }],
            [{ NODE_ENV: "test" }],
            [{ PAIL_LOG_LEVEL: "error" }],
            [{ CEREBRO_OUTPUT_LEVEL: "16" }],
            [{ FORCE_COLOR: "1" }],
            [{ FORCE_COLOR: "1", NO_COLOR: "1" }],
        ])("a run with %j", (extra) => {
            expect.hasAssertions();

            harness.expectDelegation(files(), ["--db", DB], extra);
        });

        it("a JSON run with both colour variables, which the runtime warns about", () => {
            expect.hasAssertions();

            harness.expectDelegation(files(), ["--db", DB, "--format", "json"], { FORCE_COLOR: "1", NO_COLOR: "1" });
        });

        it("a run that is not in CI", () => {
            expect.hasAssertions();

            harness.expectDelegation(files(), ["--db", DB], {}, false);
        });

        it("a run below the workspace root", () => {
            expect.hasAssertions();

            const tree = workspaceFiles({ [DB]: database(), "packages/a/package.json": '{"name":"a"}\n' });

            harness.expectDelegation(tree, ["--db", join("..", "..", DB)], {}, true, "packages/a");
        });

        it("a vis.config that Node must evaluate", () => {
            expect.hasAssertions();

            const tree = workspaceFiles({ [DB]: database(), "vis.config.ts": "export default { tasks: Object.fromEntries([]) };\n" });

            harness.expectDelegation(tree, ["--db", DB]);
        });

        it("answers with a literal vis.config beside it", () => {
            expect.hasAssertions();

            harness.expectParity(workspaceFiles({ [DB]: database(), "vis.config.ts": "export default { };\n" }), ["--db", DB]);
        });
    });
});
