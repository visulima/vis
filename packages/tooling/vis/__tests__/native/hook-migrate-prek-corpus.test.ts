import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { readTomlSync } from "@visulima/fs/toml";
import { parse as parseYaml } from "@visulima/yaml";
import { afterAll, beforeAll, describe, expect, it } from "vitest";

import type { PrekCase } from "../../scripts/hook-migrate-prek-corpus";
import { CASES, contentOf, DEFAULT_FILE, serialise } from "../../scripts/hook-migrate-prek-corpus";
import type { RecordedOutcome } from "./hook-migrate-prek-harness";
import { environmentOf, filesOf, outcomeOf, prepareRepository, runNodeIn, snapshotOf, stubDirectories } from "./hook-migrate-prek-harness";
import { Harness, nodeEntry } from "./workspace-parity-harness";

/**
 * The golden corpus of the prek branch of `vis hook migrate`: `native/cli/tests/fixtures/hook-migrate-prek-corpus.json`
 * holds, for each input of `scripts/hook-migrate-prek-corpus.ts`, what the built Node CLI answers (the text of both streams, the
 * exit status, `core.hooksPath` and every file written with its permission bits and bytes) and what Node's parser
 * (`@visulima/yaml`, `smol-toml` through `@visulima/fs/toml`) made of the text. The native parsers are replayed against the
 * parsed data (`native/cli/src/hook/prek/corpus.rs`) and the native command against the answers
 * (`hook-migrate-prek-parity.test.ts`). This file records the corpus again and fails when the committed file differs, so a
 * change to the Node handler or either parser fails here until it is regenerated:
 * `VIS_UPDATE_PREK_CORPUS=1 pnpm exec vitest run __tests__/native/hook-migrate-prek-corpus.test.ts`.
 */

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const corpusPath = join(root, "native", "cli", "tests", "fixtures", "hook-migrate-prek-corpus.json");

export interface Entry extends Omit<PrekCase, "bytes" | "text"> {
    hex?: string;
    node?: RecordedOutcome;
    parsed?: { error: string } | { large: true } | { value: unknown };
    text?: string;
}

/** A parse result too long to keep (an alias bomb, a huge file) is recorded by its size: the native parsers must not take it. */
const larger = (parsed: { value: unknown }): Entry["parsed"] => (JSON.stringify(parsed).length > 200_000 ? { large: true } : parsed);

const parsedOf = (item: PrekCase, scratch: string): Entry["parsed"] => {
    if (item.parse === false) {
        return undefined;
    }

    const file = item.file ?? DEFAULT_FILE;
    const bytes = contentOf(item);

    try {
        if (file.endsWith(".toml")) {
            const path = join(scratch, "prek.toml");

            writeFileSync(path, bytes);

            return larger({ value: serialise(readTomlSync(path)) });
        }

        return larger({ value: serialise(parseYaml(bytes.toString("utf8"))) });
    } catch (error) {
        return { error: (error as Error).name };
    }
};

const harness = new Harness(["hook", "migrate"]);
let stubs: Record<string, string> = {};
let scratch = "";

const record = (item: PrekCase): Entry => {
    const { bytes, repeat, text, ...rest } = item;
    const parsed = parsedOf(item, scratch);
    const entry: Entry = { ...rest, ...(parsed ? { parsed } : {}) };

    if (!item.parseOnly) {
        const directory = harness.materialize("node", filesOf(item));

        prepareRepository(directory, item);

        const before = snapshotOf(directory);
        const result = runNodeIn(directory, item.args ?? [], environmentOf(item, stubs));

        entry.node = outcomeOf(result, directory, before, contentOf(item));
    }

    if (bytes) {
        entry.hex = Buffer.from(bytes).toString("hex");
    } else if (!repeat && text !== undefined) {
        entry.text = text;
    }

    if (repeat) {
        entry.repeat = repeat;
    }

    return entry;
};

const render = (entries: Entry[]): string => `[\n${entries.map((entry) => JSON.stringify(entry)).join(",\n")}\n]\n`;

describe.skipIf(!existsSync(nodeEntry))("the golden corpus of the prek branch of `vis hook migrate`", () => {
    beforeAll(() => {
        harness.setup("vis-prek-corpus-");
        scratch = mkdtempSync(join(tmpdir(), "vis-prek-parse-"));
        stubs = stubDirectories();
    }, 60_000);

    afterAll(() => {
        harness.teardown();
        rmSync(scratch, { force: true, recursive: true });
    });

    it("has distinct case names", () => {
        expect.hasAssertions();
        expect(new Set(CASES.map((item) => item.name)).size).toBe(CASES.length);
    });

    it.runIf(process.env["VIS_UPDATE_PREK_CORPUS"] === "1")("regenerates the file when asked to", () => {
        expect.hasAssertions();

        writeFileSync(corpusPath, render(CASES.map((item) => record(item))));

        expect(existsSync(corpusPath)).toBe(true);
    }, 600_000);

    it("matches what the Node CLI answers today", () => {
        expect.hasAssertions();

        const committed = JSON.parse(readFileSync(corpusPath, "utf8")) as Entry[];

        expect(committed.map((entry) => entry.name)).toStrictEqual(CASES.map((item) => item.name));

        for (const [index, item] of CASES.entries()) {
            expect(record(item), item.name).toStrictEqual(committed[index]);
        }
    }, 600_000);
});
