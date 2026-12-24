import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { resolveNativeBinary } from "../../bin/resolve-binary.mjs";
import { DELEGATED_COLOUR_ENVIRONMENTS, SHORT_COLOUR_ENVIRONMENTS, withoutColour } from "./colour-environments";

/**
 * `vis list` exists twice: the Node handler (`src/commands/list/handler.ts`) and the native
 * listing (`native/cli/src/list.rs`). Every fixture under `native/cli/tests/fixtures/list/` runs
 * through both, with the same arguments and CI context, and the stdout, stderr and exit status must
 * match. For the native cases the binary's fallback entry is a stub that prints a marker, so a run
 * that quietly delegated is caught: the marker must be absent exactly when the native path is
 * expected to answer.
 */

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const fixtureRoot = join(packageRoot, "native", "cli", "tests", "fixtures", "list");
const binary = resolveNativeBinary(packageRoot);
const nodeEntry = join(packageRoot, "dist", "bin.js");
const marker = "NATIVE-DELEGATED";
const { version } = JSON.parse(readFileSync(join(packageRoot, "package.json"), "utf8")) as { version: string };

/** The native path answers the plain listing only. Help is rendered by the binary for every fixture. */
const nativeArguments = (args: string[]): boolean =>
    args.length === 0 || (args.length === 1 && (args[0] === "--json" || args[0] === "--format=table" || args[0] === "--format=json"));

/** Fixtures the native path answers, for the CI context. Everything else must delegate. */
const nativeFixtures = new Set(["basic", "bin-null", "empty"]);

const fixtures = [
    "basic",
    "bin-null",
    "empty",
    "delegate-detector-config",
    "delegate-empty-script",
    "delegate-detector-dep",
    "delegate-index-script",
    "delegate-no-lockfile",
    "delegate-reserved-script",
    "delegate-unicode-name",
    "delegate-vis-config",
    "delegate-zero-scripts",
];

/**
 * What `vis list` is given beyond the plain listing is parsed by the binary with the tree `manifest.json` describes
 * (`native/cli/src/clap_tree`). An option or word the command does not declare is Node's error, printed by the binary
 * in Node's words (stderr, exit 1, nothing on stdout), and a shape Node reads differently from `clap` goes to Node.
 */
const rejectedArgumentSets: string[][] = [
    ["--jsn"],
    ["--frobnicate"],
    ["--JSON"],
    ["--j"],
    ["--jsn=1"],
    ["--dep"],
    ["--deps-type"],
    ["--target"],
    ["--ta"],
    ["--no-json"],
    ["extra"],
    ["-x"],
    ["-5"],
    ["-xy"],
    ["-"],
    [""],
    ["--"],
    ["--json", "--"],
    ["--", "--frobnicate", "x"],
    ["--json", "--jsn", "--format", "table"],
    ["--jsn", "--json"],
    ["extra", "--jsn"],
    ["--format", "json", "extra"],
    ["--json", "extra", "--json"],
    ["--verbos"],
    ["--jsön"],
    ["ünï"],
];

/** Shapes the binary parses and still hands to Node, because it does not reproduce the flag or reads the token differently. */
const handedOverArgumentSets: string[][] = [
    ["--deps"],
    ["--targets"],
    ["--inferred"],
    ["--query", "tag=x"],
    ["--tag", "x"],
    ["--tag=x", "y"],
    ["--format=ndjson"],
    ["--format", "yaml"],
    ["--format"],
    ["--format", "--json"],
    ["--json=1"],
    ["--json=false"],
    ["--cwd", "."],
    ["--verbose"],
    ["-q"],
    ["-vq"],
    ["--v"],
    ["--debug", "--jsn"],
    ["--jsn", "--debug"],
    ["--jsn", "--cwd", "."],
    ["extra", "-v"],
    ["--format", "-5"],
    ["--format", "-5abc"],
    // Node takes the value of a flag it declares out of the arguments, and a `--` after an unknown option replaces what it has collected.
    ["--json", "true"],
    ["--json", "0", "extra"],
    ["extra", "--json", "1"],
    ["--jsn", "--json=1"],
    ["--jsn", "--"],
    ["--jsn", "x", "--", "y"],
];

/** A repeated flag keeps its last value, in the binary as in Node. */
const repeatedArgumentSets: string[][] = [["--json", "--json"], ["--format", "json", "--format", "table"], ["--format=table", "--json"], ["--json", "--format=table"], ["--format=json", "--format=table", "--format=json"]];

/** Fixtures where the binary cannot answer anything: a config file is Node's, and a workspace without a lockfile has no root for it. */
const nodeOnlyFixtures = new Set(["delegate-no-lockfile", "delegate-vis-config"]);

const argumentSets: string[][] = [[], ["--json"], ["--format=table"], ["--format=json"], ["--format=ndjson"], ["--deps"], ["--help"]];

// The runner's own colour variables are dropped (a CI runner sets several), and a case adds the one it tests.
const contextEnvironment = (fixture: string, ci: boolean, colour: Record<string, string> = {}): Record<string, string | undefined> => {
    // The output settings are dropped: vitest sets `NODE_ENV=test`, which the native path declines (`output_settings_are_default`).
    const inherited = Object.entries(withoutColour(process.env)).filter(([name]) => !["DEBUG", "NODE_ENV", "PAIL_LOG_LEVEL"].includes(name) && !name.startsWith("CEREBRO_"));
    const env: Record<string, string | undefined> = {
        ...Object.fromEntries(inherited),
        VIS_CLI_TEST: "1",
        VIS_MONOREPO_ROOT: fixture,
        VIS_NO_UPDATE_CHECK: "1",
    };

    delete env["CI"];
    delete env["CONTINUOUS_INTEGRATION"];
    delete env["VIS_FALLBACK_ENTRY"];
    delete env["VIS_FALLBACK_ENTRY_OVERRIDE"];
    delete env["VIS_VERSION"];

    if (ci) {
        env["CI"] = "1";
    }

    return { ...env, ...colour };
};

const runNode = (fixture: string, args: string[], ci: boolean, colour: Record<string, string> = {}) =>
    spawnSync(process.execPath, [nodeEntry, "list", ...args], {
        cwd: fixture,
        encoding: "utf8",
        env: contextEnvironment(fixture, ci, colour),
    });

// `vis list` computes its root from the working directory and never reads `VIS_MONOREPO_ROOT`. The
// native runs get a stale value on purpose, so a regression that trusted it would show up as a mismatch.
// `root` is the inherited VIS_MONOREPO_ROOT. A delegated run gets the same value as its Node reference
// (Node's `list --deps` reads it), while a native answer keeps the stale parent so it is never trusted.
const runNative = (fixture: string, args: string[], ci: boolean, entry: string, root = dirname(fixture), colour: Record<string, string> = {}) =>
    spawnSync(binary as string, ["list", ...args], {
        cwd: fixture,
        encoding: "utf8",
        // A binary in a platform package (what CI runs) keeps the entry and version the launcher
        // passes; one inside the vis package (a dev copy) takes the override instead. Set both.
        env: {
            ...contextEnvironment(fixture, ci, colour),
            VIS_FALLBACK_ENTRY: entry,
            VIS_FALLBACK_ENTRY_OVERRIDE: entry,
            VIS_MONOREPO_ROOT: root,
            VIS_NODE: process.execPath,
            VIS_VERSION: version,
        },
    });

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis list: native vs Node", () => {
    const paths = { fixtures: "", scratch: "", stub: "" };

    beforeAll(() => {
        paths.scratch = mkdtempSync(join(tmpdir(), "vis-list-parity-"));
        paths.stub = join(paths.scratch, "stub.mjs");
        // A fixture without a lockfile would otherwise resolve the repository's own workspace, which
        // other test files change while this one runs, so the Node and native runs would see different trees.
        paths.fixtures = join(paths.scratch, "fixtures");

        cpSync(fixtureRoot, paths.fixtures, { recursive: true });

        writeFileSync(paths.stub, `console.log("${marker}");\nprocess.exit(99);\n`);
    });

    afterAll(() => {
        rmSync(paths.scratch, { force: true, recursive: true });
    });

    it.each(fixtures.flatMap((fixture) => argumentSets.map((args) => [fixture, args] as const)))(
        "%s %j matches Node in CI",
        (fixture, args) => {
            expect.assertions(4);

            const directory = join(paths.fixtures, fixture);
            const expectDelegated = !args.includes("--help") && !(nativeFixtures.has(fixture) && nativeArguments(args));
            const node = runNode(directory, args, true);

            // The stub probe shows which path answers: the marker appears only on delegation.
            const probe = runNative(directory, args, true, paths.stub);

            expect(probe.stdout.includes(marker)).toBe(expectDelegated);

            const native = runNative(directory, args, true, nodeEntry, expectDelegated ? directory : dirname(directory));

            expect(native.stdout).toBe(node.stdout);
            expect(native.stderr).toBe(node.stderr);
            expect(native.status).toBe(node.status);
        },
    );

    it.each(fixtures.flatMap((fixture) => rejectedArgumentSets.map((args) => [fixture, args] as const)))(
        "%s %j is rejected in Node's words",
        (fixture, args) => {
            expect.assertions(5);

            const directory = join(paths.fixtures, fixture);
            const node = runNode(directory, args, true);
            // A non-ASCII option is left to Node (its closeness test runs on UTF-16 units); so is a root the binary cannot read.
            const probe = runNative(directory, args, true, paths.stub);
            const expectDelegated = nodeOnlyFixtures.has(fixture) || args.some((argument) => argument.startsWith("--") && Buffer.byteLength(argument) !== argument.length);

            expect(probe.stdout.includes(marker)).toBe(expectDelegated);

            const native = runNative(directory, args, true, nodeEntry, expectDelegated ? directory : dirname(directory));

            expect(node.status).toBe(1);
            expect(native.stdout).toBe(node.stdout);
            expect(native.stderr).toBe(node.stderr);
            expect(native.status).toBe(node.status);
        },
    );

    it.each(["basic", "empty"].flatMap((fixture) => handedOverArgumentSets.map((args) => [fixture, args] as const)))(
        "%s %j is handed to Node before anything is printed",
        (fixture, args) => {
            expect.assertions(4);

            const directory = join(paths.fixtures, fixture);
            const node = runNode(directory, args, true);
            const probe = runNative(directory, args, true, paths.stub, directory);

            // The stub replaces Node: its marker is all that is printed, so nothing came before the hand-over.
            expect(probe.stdout).toBe(`${marker}\n`);

            const native = runNative(directory, args, true, nodeEntry, directory);

            expect(native.stdout).toBe(node.stdout);
            expect(native.stderr).toBe(node.stderr);
            expect(native.status).toBe(node.status);
        },
    );

    it.each(repeatedArgumentSets)("basic %j is answered natively and matches Node", (...args) => {
        expect.assertions(4);

        const directory = join(paths.fixtures, "basic");
        const node = runNode(directory, args, true);
        const native = runNative(directory, args, true, paths.stub, dirname(directory));

        expect(native.stdout).not.toContain(marker);
        expect(native.stdout).toBe(node.stdout);
        expect(native.stderr).toBe(node.stderr);
        expect(native.status).toBe(node.status);
    });

    // Node prints tips and notices outside CI, and traces a run whose output settings ask for it: the binary does not answer those.
    it.each([
        ["outside CI", false, {}],
        ["with NODE_ENV=test", true, { NODE_ENV: "test" }],
        ["with DEBUG", true, { DEBUG: "1" }],
        ["with PAIL_LOG_LEVEL", true, { PAIL_LOG_LEVEL: "error" }],
        ["with CEREBRO_OUTPUT_LEVEL", true, { CEREBRO_OUTPUT_LEVEL: "16" }],
    ] as const)("an unknown option %s is Node's", (_name, ci, extra) => {
        expect.assertions(2);

        const directory = join(paths.fixtures, "basic");

        expect(runNative(directory, ["--jsn"], ci, paths.stub, directory, { ...extra }).stdout).toContain(marker);
        expect(runNative(directory, ["--jsn"], ci, nodeEntry, directory, { ...extra }).stderr).toBe(runNode(directory, ["--jsn"], ci, { ...extra }).stderr);
    });

    it.each(fixtures)("%s delegates outside CI and matches Node", (fixture) => {
        expect.assertions(3);

        const directory = join(paths.fixtures, fixture);
        const node = runNode(directory, [], false);
        const native = runNative(directory, [], false, nodeEntry, directory);

        expect(native.stdout).toBe(node.stdout);
        expect(native.stderr).toBe(node.stderr);
        expect(native.status).toBe(node.status);
    });

    // The table and the JSON are plain where Node's colour detection turns colour on, so the binary answers them all natively.
    it.each(SHORT_COLOUR_ENVIRONMENTS.flatMap((colour) => ["basic", "empty"].flatMap((fixture) => [[], ["--json"]].map((args) => [colour, fixture, args] as const))))(
        "in %j, %s %j matches Node and is answered natively",
        (colour, fixture, args) => {
            expect.assertions(4);

            const directory = join(paths.fixtures, fixture);
            const node = runNode(directory, [...args], true, colour);
            const native = runNative(directory, [...args], true, paths.stub, dirname(directory), colour);

            expect(native.stdout).not.toContain(marker);
            expect(native.stdout).toBe(node.stdout);
            expect(native.stderr).toBe(node.stderr);
            expect(native.status).toBe(node.status);
        },
    );

    // The Node runtime warns on stderr, with its process id, when `FORCE_COLOR` and `NO_COLOR` are both set: Node's.
    it.each(DELEGATED_COLOUR_ENVIRONMENTS)("hands a run with %j to Node", (colour) => {
        expect.assertions(2);

        const directory = join(paths.fixtures, "basic");

        expect(runNative(directory, ["--json"], true, paths.stub, directory, colour).stdout).toContain(marker);
        expect(runNative(directory, ["--json"], true, nodeEntry, directory, colour).stdout).toBe(runNode(directory, ["--json"], true, colour).stdout);
    });

    it.each(["basic", "bin-null", "empty"])("%s answers the plain listing natively", (fixture) => {
        expect.assertions(1);

        const native = runNative(join(paths.fixtures, fixture), [], true, paths.stub);

        expect(native.stdout).not.toContain(marker);
    });
});
