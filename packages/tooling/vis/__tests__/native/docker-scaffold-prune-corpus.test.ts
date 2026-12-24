import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import type { PruneCase } from "../../scripts/docker-scaffold-prune-corpus";
import { CASES, generator, MUTANT_BASES, MUTANT_ROOTS, mutate, readCase } from "../../scripts/docker-scaffold-prune-corpus";
import { LockfilePruneError, pruneLockfile } from "../../src/util/docker-lockfile";

/**
 * The golden corpus of the pnpm lockfile pruner of `vis docker scaffold`: `native/cli/tests/fixtures/docker-scaffold-prune-corpus.json`
 * holds, for each input of `scripts/docker-scaffold-prune-corpus.ts`, what `prunePnpmLockfile` (the function
 * `scaffoldDockerContext` calls) returned: the text it writes in place of the lockfile and the line it logs, or the error it
 * threw. The native pruner (`native/cli/src/docker_lockfile.rs`) is replayed against it without Node. This file records the
 * corpus again and fails when the committed file differs, so a change to the pruner or to the YAML library fails here until it is
 * regenerated: `VIS_UPDATE_PRUNE_CORPUS=1 pnpm exec vitest run __tests__/native/docker-scaffold-prune-corpus.test.ts`.
 */

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const corpusPath = join(root, "native", "cli", "tests", "fixtures", "docker-scaffold-prune-corpus.json");

type Recorded = { content: string; message: string } | { failed: string } | { threw: string };

interface Entry extends Omit<PruneCase, "text"> {
    node: Recorded;
    text?: string;
}

const nodeAnswer = (text: string, roots: string[]): Recorded => {
    try {
        const result = pruneLockfile({
            closure: [{ name: undefined, relativeRoot: "" }, ...roots.map((relativeRoot) => { return { name: undefined, relativeRoot }; })],
            displayName: "pnpm-lock.yaml",
            lockfileContent: text,
            packageManager: "pnpm",
        });

        return { content: result.content ?? "", message: result.message };
    } catch (error) {
        if (error instanceof LockfilePruneError) {
            return { failed: error.message };
        }

        return { threw: (error as Error).name };
    }
};

const record = (item: PruneCase): Entry => {
    const { text, ...rest } = item;
    const entry: Entry = { ...rest, node: nodeAnswer(readCase(item), item.roots) };

    if (text !== undefined) {
        entry.text = text;
    }

    return entry;
};

const render = (entries: Entry[]): string => `[\n${entries.map((entry) => JSON.stringify(entry)).join(",\n")}\n]\n`;

describe("the golden corpus of the pnpm lockfile pruner of `vis docker scaffold`", () => {
    it("has distinct case names", () => {
        expect.hasAssertions();
        expect(new Set(CASES.map((item) => item.name)).size).toBe(CASES.length);
    });

    it("has inputs that are plain text, and no case that Node fails to answer where the native pruner must", () => {
        expect.hasAssertions();

        for (const item of CASES.filter((candidate) => candidate.native === true)) {
            expect(nodeAnswer(readCase(item), item.roots), item.name).toHaveProperty("content");
        }
    });

    it.runIf(process.env["VIS_UPDATE_PRUNE_CORPUS"] === "1")("regenerates the file when asked to", () => {
        expect.hasAssertions();

        writeFileSync(corpusPath, render(CASES.map((item) => record(item))));

        expect(existsSync(corpusPath)).toBe(true);
    }, 600_000);

    it("matches what Node answers today", () => {
        expect.hasAssertions();

        const committed = JSON.parse(readFileSync(corpusPath, "utf8")) as Entry[];

        expect(committed.map((entry) => entry.name)).toStrictEqual(CASES.map((item) => item.name));

        for (const [index, item] of CASES.entries()) {
            expect(record(item), item.name).toStrictEqual(committed[index]);
        }
    }, 600_000);
});

describe("a large sample for the native replay", () => {
    /**
     * `VIS_PRUNE_FUZZ_OUT=/tmp/sample.jsonl pnpm exec vitest run __tests__/native/docker-scaffold-prune-corpus.test.ts` writes mutants of the
     * hand-written lockfiles with what Node answers for each, and `VIS_PRUNE_FUZZ=/tmp/sample.jsonl cargo test -p vis-cli -- --ignored
     * the_pruner_answers_as_node_does_on_a_large_sample` replays them. The sample is far larger than the committed corpus, which
     * keeps what a reviewer can read.
     */
    it.runIf(process.env["VIS_PRUNE_FUZZ_OUT"] !== undefined)("writes the sample", () => {
        expect.hasAssertions();

        const random = generator(Number(process.env["VIS_PRUNE_FUZZ_SEED"] ?? "7"));
        const count = Number(process.env["VIS_PRUNE_FUZZ_COUNT"] ?? "20000");
        const lines: string[] = [];

        for (let index = 0; index < count; index += 1) {
            const text = mutate(random.pick(MUTANT_BASES), random, 1 + random.below(5));
            const roots = MUTANT_ROOTS;

            lines.push(JSON.stringify({ node: nodeAnswer(text, roots), roots, text }));
        }

        writeFileSync(process.env["VIS_PRUNE_FUZZ_OUT"] as string, `${lines.join("\n")}\n`);

        expect(lines).toHaveLength(count);
    }, 600_000);
});
