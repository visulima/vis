import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import type { PrekCase } from "../../scripts/hook-migrate-prek-corpus";
import { contentOf } from "../../scripts/hook-migrate-prek-corpus";
import { NODE_FALLBACK } from "./hook-git-harness";
import type { RecordedOutcome } from "./hook-migrate-prek-harness";
import { environmentOf, filesOf, outcomeOf, prepareRepository, snapshotOf, stubDirectories } from "./hook-migrate-prek-harness";
import { binary, Harness, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis hook migrate` on a prek config exists twice: the Node handler (`src/commands/hook/prek.ts`) and the native one
 * (`native/cli/src/hook/prek/`). The golden corpus (`hook-migrate-prek-corpus.json`, recorded from the Node CLI by
 * `hook-migrate-prek-corpus.test.ts`) holds an answer for every input, and this suite runs the binary on the same
 * workspaces: a shape marked `native` must answer with the recorded text, exit status, `core.hooksPath` and files (paths,
 * permission bits, bytes); every other shape must be handed to Node before the binary prints or writes anything, and the
 * handed-over run must end as the recorded one. Nothing here reaches the network: `prek` is a stub on `PATH` where a case wants one.
 */

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const corpusPath = join(root, "native", "cli", "tests", "fixtures", "hook-migrate-prek-corpus.json");

type Entry = Omit<PrekCase, "bytes" | "text"> & { hex?: string; node: RecordedOutcome; text?: string };

/** The entries that ran through the command (the generated texts are for the readers only). */
const entries = (): Entry[] => (existsSync(corpusPath) ? (JSON.parse(readFileSync(corpusPath, "utf8")) as Entry[]).filter((entry) => !entry.parseOnly) : []);

/** The case an entry was recorded from. */
const caseOf = (entry: Entry): PrekCase => {
    const { args, drop, env, extra, file, hex, hooksPath, name, native, notRepository, omit, prek, repeat, text } = entry;

    return { args, bytes: hex ? [...Buffer.from(hex, "hex")] : undefined, drop, env, extra, file, hooksPath, name, native, notRepository, omit, prek, repeat, text };
};

const harness = new Harness(["hook", "migrate"]);
let stubs: Record<string, string> = {};

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis hook migrate (prek): native vs the recorded Node answers", () => {
    beforeAll(() => {
        harness.setup("vis-prek-parity-");
        stubs = stubDirectories();
    });

    afterAll(() => {
        harness.teardown();

        for (const directory of Object.values(stubs)) {
            rmSync(join(directory, ".."), { force: true, recursive: true });
        }
    });

    const workspace = (item: PrekCase, side: "native" | "node") => {
        const directory = harness.materialize(side, filesOf(item));

        prepareRepository(directory, item);

        return { before: snapshotOf(directory), directory };
    };

    // Node prints its warnings between the lines of stdout, so a run that merges the two streams (`2>&1`, as a CI log does) sees them
    // before the closing line; each stream alone cannot tell.
    it("writes the warnings before the closing line when both streams are one pipe", () => {
        expect.hasAssertions();

        const entry = entries().find((candidate) => candidate.name === "full-config") as Entry;
        const item = caseOf(entry);
        const merged = (command: string, args: string[], directory: string): string =>
            Harness.normalize(spawnSync("sh", ["-c", 'exec "$@" 2>&1', "sh", command, ...args], { cwd: directory, encoding: "utf8", env: Harness.environment(environmentOf(item, stubs)) }).stdout, directory);
        const node = workspace(item, "node");
        const native = workspace(item, "native");
        const expected = merged(process.execPath, [nodeEntry, "hook", "migrate"], node.directory);

        expect(expected.indexOf("Skipped 2 hooks")).toBeLessThan(expected.indexOf("Migration complete"));
        expect(merged(binary as string, ["hook", "migrate"], native.directory)).toBe(expected);
    });

    it("has a corpus", () => {
        expect.hasAssertions();
        expect(entries().length).toBeGreaterThan(300);
    });

    describe.each(entries().filter((entry) => entry.native))("answered natively: $name", (entry) => {
        it("prints and writes what Node does", () => {
            expect.hasAssertions();

            const item = caseOf(entry);
            const { before, directory } = workspace(item, "native");
            const result = harness.runNative(item.args ?? [], directory, environmentOf(item, stubs));

            expect(result.status, `native stderr: ${result.stderr}`).not.toBe(70);
            expect(outcomeOf(result, directory, before, contentOf(item))).toStrictEqual(entry.node);
        });
    });

    describe.each(entries().filter((entry) => !entry.native))("handed to Node: $name", (entry) => {
        it("declines before it prints or writes, and the run ends as Node's", () => {
            expect.hasAssertions();

            const item = caseOf(entry);
            const environment = environmentOf(item, stubs);
            const probe = workspace(item, "native");
            const declined = harness.runNative(item.args ?? [], probe.directory, environment);

            expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
            expect(declined.stdout, "a declined run prints nothing").toBe("");

            const after = outcomeOf(declined, probe.directory, probe.before, contentOf(item));

            expect(after.changed, "a declined run must not change a file").toStrictEqual({});
            expect(after.removed, "a declined run must not remove a file").toStrictEqual([]);
            expect(after.hooksPath, "a declined run must not change core.hooksPath").toBe(item.hooksPath ?? null);

            const delegated = workspace(item, "native");
            const result = harness.runNative(item.args ?? [], delegated.directory, { ...environment, ...NODE_FALLBACK });

            expect(outcomeOf(result, delegated.directory, delegated.before, contentOf(item))).toStrictEqual(entry.node);
        });
    });
});
