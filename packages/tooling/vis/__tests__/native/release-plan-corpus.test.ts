import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it, vi } from "vitest";

import type { Corpus, ParseCase, PlanCase } from "../../scripts/release-plan-capture";
import { codeOf, serialiseChangeFile, serialiseInput, serialisePlan } from "../../scripts/release-plan-capture";
import { expectedHandOver, generateCorpusSections, renderCorpus } from "../../scripts/release-plan-corpus";

/**
 * The native release plan engine (`native/cli/src/release/`) is checked against `native/cli/src/release-plan-corpus.json`:
 * answers the TypeScript implementation gives, for the calls the existing unit tests make and for generated inputs
 * (see `scripts/release-plan-corpus.ts`). This file captures the unit tests' calls by running them under a recording
 * wrapper, rebuilds the corpus and fails when the committed file differs. A change to the plan, the version rules,
 * the change-file reader or the channel rules fails here until the file is regenerated:
 * `VIS_UPDATE_RELEASE_PLAN_CORPUS=1 pnpm exec vitest run __tests__/native/release-plan-corpus.test.ts`.
 */

const recorded = vi.hoisted(() => {
    return {
        parses: [] as { content: string; name: string; result: { ok: unknown } | { threw: string } }[],
        plans: [] as { input: unknown; name: string; result: { ok: unknown } | { threw: string } }[],
        recording: true,
    };
});

vi.mock(import("../../src/release/core/release-plan"), async (importOriginal) => {
    const original = await importOriginal();

    return {
        ...original,
        assembleReleasePlan: (...args: Parameters<typeof original.assembleReleasePlan>) => {
            if (!recorded.recording) {
                return original.assembleReleasePlan(...args);
            }

            const [files, graph, config, options] = args;
            const input = serialiseInput(files, graph, config, options ?? {});
            const name = expect.getState().currentTestName ?? "unit";

            try {
                const plan = original.assembleReleasePlan(...args);

                recorded.plans.push({ input, name, result: { ok: serialisePlan(plan) } });

                return plan;
            } catch (error) {
                recorded.plans.push({ input, name, result: { threw: codeOf(error) } });

                throw error;
            }
        },
    };
});

vi.mock(import("../../src/release/core/change-file"), async (importOriginal) => {
    const original = await importOriginal();

    return {
        ...original,
        parseChangeFile: (...args: Parameters<typeof original.parseChangeFile>) => {
            if (!recorded.recording) {
                return original.parseChangeFile(...args);
            }

            const [content] = args;
            const name = expect.getState().currentTestName ?? "unit";

            try {
                const parsed = original.parseChangeFile(...args);
                const { payload } = serialiseChangeFile(parsed);

                recorded.parses.push({ content, name, result: { ok: payload } });

                return parsed;
            } catch (error) {
                recorded.parses.push({ content, name, result: { threw: codeOf(error) } });

                throw error;
            }
        },
    };
});

// The unit tests register themselves here and run, in order, before the comparison below.
await import("../release/core/release-plan.test");
await import("../release/core/change-file.test");
await import("../release/core/change-file-empty-release-as.test");
await import("../release/core/change-file-reader.test");

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const corpusPath = join(packageRoot, "native", "cli", "src", "release-plan-corpus.json");

const buildCorpus = (): Corpus => {
    recorded.recording = false;

    const sections = generateCorpusSections();

    // A unit case is named by its position: the tests' own titles may name tools this file should not.
    const unitPlans: PlanCase[] = recorded.plans.map(({ input, result }, index) => {
        const typed = input as PlanCase["input"];
        const handOver = expectedHandOver(typed);

        return { expected: result as PlanCase["expected"], ...(handOver ? { handOver } : {}), input: typed, name: `unit plan #${index}`, source: "unit" };
    });

    // The reader tests start their parses concurrently, so the order they arrive in is not stable: the cases are
    // ordered by content, in plain code-unit order (`localeCompare` would make the file depend on the machine's locale).
    const byContent = new Map<string, ParseCase["expected"]>();

    for (const { content, result } of recorded.parses) {
        byContent.set(content, result as ParseCase["expected"]);
    }

    const unitParses: ParseCase[] = [...byContent.entries()]
        .toSorted(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
        .map(([content, expected], index) => {
            return { content, expected, name: `unit parse #${index}`, source: "unit" };
        });

    return {
        bump: sections.bump,
        channels: sections.channels,
        globs: sections.globs,
        parse: [...unitParses, ...sections.generatedParse],
        plans: [...unitPlans, ...sections.generatedPlans],
        preMode: sections.preMode,
        satisfies: sections.satisfies,
    };
};

describe("native release plan corpus", () => {
    // Built on first use: by then the unit tests imported above have run and recorded their calls.
    let built: Corpus | undefined;
    const corpus = (): Corpus => {
        built ??= buildCorpus();

        return built;
    };

    it.runIf(process.env["VIS_UPDATE_RELEASE_PLAN_CORPUS"] === "1")("regenerates the file when asked to", () => {
        expect.assertions(1);

        writeFileSync(corpusPath, renderCorpus(corpus()));

        expect(readFileSync(corpusPath, "utf8")).toBe(renderCorpus(corpus()));
    });

    it("matches the TypeScript implementation byte for byte", () => {
        expect.assertions(1);

        expect(readFileSync(corpusPath, "utf8")).toBe(renderCorpus(corpus()));
    });

    it("holds at least 2,000 generated plan cases and every case the unit tests make", () => {
        expect.assertions(4);

        const generated = corpus().plans.filter((entry) => entry.source === "generated");
        const unit = corpus().plans.filter((entry) => entry.source === "unit");

        expect(generated.length).toBeGreaterThanOrEqual(2000);
        expect(unit).toHaveLength(recorded.plans.length);
        expect(unit.length).toBeGreaterThan(40);
        expect(corpus().parse.filter((entry) => entry.source === "unit").length).toBeGreaterThan(50);
    });

    it("has both outcomes: plans the engine answers and inputs on which the implementation throws", () => {
        expect.assertions(3);

        expect(corpus().plans.filter((entry) => "ok" in entry.expected && entry.handOver === undefined).length).toBeGreaterThan(1400);
        expect(corpus().plans.filter((entry) => "threw" in entry.expected).length).toBeGreaterThan(5);
        expect(corpus().plans.filter((entry) => entry.handOver !== undefined).length).toBeGreaterThan(5);
    });
});
