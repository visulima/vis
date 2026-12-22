import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, existsSync, symlinkSync } from "node:fs";
import { join } from "node:path";

import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";

import { SHORT_COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Fixture, Side } from "./destructive-parity-harness";
import { DestructiveSuite, normalized, tree } from "./destructive-parity-harness";
import { binary, Harness, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis advisories prune --db` exists twice: the Node handler (`src/commands/advisories/prune.ts`) and the native
 * path (`native/cli/src/advisories_prune.rs`). Without `--force` it removes nothing; with it, it removes the database file
 * and its `-wal`, `-shm` and `-journal` companions. So every case runs both sides on identical throwaway workspaces and
 * compares stdout, stderr, the exit status AND the whole state left on disk (see `destructive-parity-harness.ts`). A shape
 * the binary hands to Node (every run without `--db`, which creates the cache directory, and the paths and files it cannot
 * reproduce) must decline before it prints or removes anything, and the delegated run must match Node.
 */

const suite = new DestructiveSuite(["advisories", "prune"]);

const DB = "cache/db.sqlite";
const COMPANIONS = ["-wal", "-shm", "-journal"];

/** The database and the companions named, as files of the workspace. */
const files = (base = DB, which: string[] = ["", ...COMPANIONS]): Record<string, string> => Object.fromEntries(which.map((suffix) => [`${base}${suffix}`, `data${suffix}`]));

const withAll = (): Fixture => {
    return { workspace: files() };
};

/** `--db` with the absolute path of the database of the side, then `rest`. */
const absolute
    = (rest: string[] = [], base = DB) =>
        (side: Side): string[] => ["--db", join(side.root, base), ...rest];

const relative = (rest: string[] = [], base = DB): string[] => ["--db", base, ...rest];

const locked: string[] = [];

/** Files made immutable (macOS `chflags uchg`), which `access(2)` does not report and a removal fails on. */
const pinned: string[] = [];

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis advisories prune: native vs Node", () => {
    beforeAll(() => {
        suite.setup("vis-advisories-prune-parity-");
    });

    afterEach(() => {
        for (const file of pinned.splice(0)) {
            execFileSync("chflags", ["nouchg", file]);
        }

        for (const directory of locked.splice(0)) {
            if (existsSync(directory)) {
                chmodSync(directory, 0o755);
            }
        }
    });

    afterAll(() => {
        suite.teardown();
    });

    describe("without --force: removes nothing", () => {
        it.each([
            ["text", []],
            ["json", ["--format", "json"]],
            ["table", ["--format", "table"]],
            ["inline flags", ["--format=json"]],
        ])("prints the warning and the hint (%s)", (_name, rest) => {
            expect.hasAssertions();

            const result = suite.expectParity(withAll(), absolute(rest));

            expect(result.status).toBe(0);
            expect(result.stderr).toContain("Prune is destructive. Will remove:");
            expect(result.stdout).toContain("Re-run with --force to proceed.");
        });

        it("leaves every file in place", () => {
            expect.hasAssertions();

            const { native } = suite.sides(withAll());
            const before = tree(native.root);

            const result = suite.harness.runNative(absolute([])(native), native.workspace, { HOME: native.home });

            expect(result.status).toBe(0);
            expect(tree(native.root)).toStrictEqual(before);
        });

        it("prints the path as it was typed when it is relative", () => {
            expect.hasAssertions();

            const result = suite.expectParity(withAll(), relative(["--format", "json"]));

            expect(result.stdout).toContain(`"dbPath":"${DB}"`);
        });

        it("answers for a database that is not there", () => {
            expect.hasAssertions();

            suite.expectParity({}, absolute(["--format", "json"]));
        });
    });

    describe("with --force: removes the database and its companions", () => {
        it.each([
            ["text", []],
            ["json", ["--format", "json"]],
            ["table", ["--format", "table"]],
        ])("removes all four files (%s)", (_name, rest) => {
            expect.hasAssertions();

            const result = suite.expectParity(withAll(), absolute(["--force", ...rest]));

            expect(result.status).toBe(0);
        });

        it("lists the four files for JSON even when only the database is there", () => {
            expect.hasAssertions();

            const result = suite.expectParity({ workspace: files(DB, [""]) }, absolute(["--force", "--format", "json"]));

            expect(result.stdout).toContain('"removed":true');
            expect(result.stdout.match(/db\.sqlite/g)).toHaveLength(5);
        });

        it.each([[[""]], [["-wal"]], [["-shm", "-journal"]], [[]]])("removes what is there: %j", (which) => {
            expect.hasAssertions();

            suite.expectParity({ workspace: { ...files(DB, which), "cache/other": "keep" } }, absolute(["--force", "--format", "json"]));
            suite.expectParity({ workspace: { ...files(DB, which), "cache/other": "keep" } }, absolute(["--force"]));
        });

        it("keeps every other file, among them a similar name", () => {
            expect.hasAssertions();

            suite.expectParity(
                { workspace: { ...files(), "cache/db.sqlite-old": "keep", "cache/db.sqlite-wal-x": "keep", "cache/db.sqlite.bak": "keep", "cache/keep": "keep" } },
                absolute(["--force", "--format", "json"]),
            );
        });

        it.each([
            [["--force", "--format", "json"]],
            [["--format", "json", "--force"]],
            [["--format=json", "--force"]],
        ])("takes the flags in any order and form: %j", (rest) => {
            expect.hasAssertions();

            suite.expectParity(withAll(), absolute(rest));
        });

        it("takes `--db=<path>`", () => {
            expect.hasAssertions();

            suite.expectParity(withAll(), (side) => [`--db=${join(side.root, DB)}`, "--force"]);
        });

        it("takes a relative path", () => {
            expect.hasAssertions();

            suite.expectParity(withAll(), relative(["--force"]));
            suite.expectParity(withAll(), relative(["--force", "--format", "json"], "./cache/db.sqlite"));
            suite.expectParity({ workspace: files("db.sqlite") }, relative(["--force"], "db.sqlite"));
        });

        it.each(["123", "true", "null", "1e3", "0x10", "Infinity", ".hidden", "_x", "~/db", "a=b", "a'b", 'a"b', String.raw`a\b`, "a:b"])("keeps %s as the path it is", (name) => {
            expect.hasAssertions();

            suite.expectParity({ workspace: files(name) }, relative(["--force", "--format", "json"], name));
            suite.expectParity({ workspace: files(name) }, relative(["--force"], name));
            suite.expectParity({ workspace: files(name) }, relative(["--format", "json"], name));
            suite.expectParity({ workspace: files(name) }, relative([], name));
        });

        it("removes a symbolic link, not what it points to", () => {
            expect.hasAssertions();

            const prepare = (side: Side): void => {
                symlinkSync(join(side.root, "target"), join(side.root, "cache", "db.sqlite"));
                symlinkSync("missing", join(side.root, "cache", "db.sqlite-wal"));
            };

            suite.expectParity({ workspace: { "cache/db.sqlite-shm": "x", target: "keep" } }, absolute(["--force", "--format", "json"]), {}, { prepare });
        });

        it("answers when the directory of the database is not there", () => {
            expect.hasAssertions();

            suite.expectParity({}, absolute(["--force", "--format", "json"], "no/such/dir/db.sqlite"));
            suite.expectParity({}, absolute(["--force"], "no/such/dir/db.sqlite"));
        });

        it("answers a path that is long enough for pail to wrap", () => {
            expect.hasAssertions();

            const base = `${"a-long-directory-name/".repeat(5)}db.sqlite`;

            suite.expectParity({ workspace: files(base) }, absolute(["--force"], base));
            suite.expectParity({ workspace: files(base) }, absolute([], base));
            suite.expectParity({ workspace: files(base) }, relative([], base));
        });
    });

    // A log that merges the two streams (`2>&1`) shows the order the lines were written in: the warning (stderr) comes first.
    describe("writes the two streams in Node's order", () => {
        const merged = (command: string, args: string[], side: Side) => {
            const result = spawnSync("/bin/sh", ["-c", 'exec "$@" 2>&1', "sh", command, ...args], { cwd: side.workspace, encoding: "utf8", env: Harness.environment({ HOME: side.home }) });

            return normalized({ status: result.status, stderr: "", stdout: result.stdout }, side);
        };

        it.each([[[]], [["--format", "json"]], [["--force"]], [["--force", "--format", "json"]]])("prints the same merged output for %j", (rest) => {
            expect.hasAssertions();

            const { native, node } = suite.sides(withAll());
            const nodeOutput = merged(process.execPath, [nodeEntry, "advisories", "prune", ...absolute(rest)(node)], node);
            const nativeOutput = merged(binary as string, ["advisories", "prune", ...absolute(rest)(native)], native);

            expect(nativeOutput.status).toBe(0);
            expect(nativeOutput).toStrictEqual(nodeOutput);
        });
    });

    describe("prints what pail prints", () => {
        it.each([{ COLUMNS: "40" }, { COLUMNS: "200" }, ...SHORT_COLOUR_ENVIRONMENTS])("prints the same in %j", (environment) => {
            expect.hasAssertions();

            suite.expectParity(withAll(), absolute([], DB), environment);
            suite.expectParity(withAll(), absolute(["--force"], DB), environment);
            suite.expectParity(withAll(), absolute(["--format", "json"], DB), environment);
        });
    });

    describe("hands over before it prints or removes anything", () => {
        // Without `--db` the handler creates the cache directory (`findCacheDirSync` with `create`) and reads it.
        it.each([[[]], [["--force"]], [["--format", "json"]], [["--force", "--format", "json"]], [["--format", "table"]]])("runs %j in Node", (args) => {
            expect.hasAssertions();

            suite.expectDelegation({}, args);
        });

        it.each([
            [["--db", "-x", "--force"]],
            [["--db=-x"]],
            [["--db", "", "--force"]],
            [["--db"]],
            [["--db", DB, "--db", "cache/other"]],
            [["--db", DB, "--force", "--force"]],
            [["--db", DB, "--force=false"]],
            [["--db", DB, "--force=true"]],
            [["--db", DB, "--force", "yes"]],
            [["--db", DB, "--format", "yaml"]],
            [["--db", DB, "--format", "JSON"]],
            [["--db", DB, "--format"]],
            [["--db", DB, "--format", "json", "--format", "table"]],
            [["--db", DB, "--cwd", "."]],
            [["--db", DB, "--quiet"]],
            [["--db", DB, "extra"]],
            [["--db", DB, "--no-color"]],
            [["--db", DB, "--force", "--color"]],
            [["--db", "a b", "--force"]],
            [["--db", "caf\u00E9", "--force"]],
        ])("runs %j in Node", (args) => {
            expect.hasAssertions();

            suite.expectDelegation({ workspace: { ...files(), ...files("a b"), ...files("caf\u00E9") } }, args);
        });

        it("hands over when a companion is a directory, with the database still in place", () => {
            expect.hasAssertions();

            for (const companion of COMPANIONS) {
                const fixture = { workspace: { ...files(DB, [""]), [`${DB}${companion}/inner`]: "x" } };

                suite.expectDelegation(fixture, absolute(["--force", "--format", "json"]));
                suite.expectDelegation(fixture, absolute(["--force"]));
            }
        });

        it("hands over when the database is a directory", () => {
            expect.hasAssertions();

            suite.expectDelegation({ workspace: { [`${DB}/inner`]: "x", ...files(DB, COMPANIONS) } }, absolute(["--force", "--format", "json"]));
        });

        it("answers without --force even when the database is a directory", () => {
            expect.hasAssertions();

            suite.expectParity({ workspace: { [`${DB}/inner`]: "x" } }, absolute(["--format", "json"]));
        });

        it("hands over a path below a file", () => {
            expect.hasAssertions();

            suite.expectDelegation({ workspace: { cache: "a file" } }, absolute(["--force", "--format", "json"]));
        });

        it("hands over a trailing slash", () => {
            expect.hasAssertions();

            suite.expectDelegation(withAll(), (side) => ["--db", `${join(side.root, DB)}/`, "--force"]);
        });

        it("hands over when the directory of the database cannot be written to, with every file in place", () => {
            expect.hasAssertions();

            suite.expectDelegation(withAll(), absolute(["--force", "--format", "json"]), {}, {
                prepare: (side) => {
                    locked.push(join(side.root, "cache"));
                    chmodSync(join(side.root, "cache"), 0o555);
                },
            });
        });

        // `chflags` is macOS's: a locked file passes `access(2)` and still fails the removal.
        it.skipIf(process.platform !== "darwin")("hands over a file that is locked, with the others in place", () => {
            expect.hasAssertions();

            suite.expectDelegation(withAll(), absolute(["--force", "--format", "json"]), {}, {
                prepare: (side) => {
                    const file = join(side.root, `${DB}-journal`);

                    execFileSync("chflags", ["uchg", file]);
                    pinned.push(file);
                },
            });
        });

        it("hands over a workspace with a vis.config", () => {
            expect.hasAssertions();

            suite.expectDelegation({ workspace: { ...files(), "vis.config.ts": "export default {};\n" } }, absolute(["--force"]));
        });

        it("hands over outside CI", () => {
            expect.hasAssertions();

            suite.expectDelegation(withAll(), absolute(["--force"]), { VIS_CLI_TEST: "1" }, { ci: false });
        });

        it.each([{ NODE_ENV: "test" }, { NODE_ENV: "debug" }, { PAIL_LOG_LEVEL: "error" }, { TERM: "vt320" }, { FORCE_COLOR: "1", NO_COLOR: "1" }, { COLUMNS: "0120" }, { COLUMNS: "100 " }, { COLUMNS: " 100" }, { COLUMNS: "70000" }])("hands over with %j", (environment) => {
            expect.hasAssertions();

            suite.expectDelegation(withAll(), absolute(["--force"]), environment);
            suite.expectDelegation(withAll(), absolute([]), environment);
        });
    });
});
