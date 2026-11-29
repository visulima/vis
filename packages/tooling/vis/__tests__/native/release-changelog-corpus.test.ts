import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it, vi } from "vitest";

import type { CaseContext, CaseOptions, CompareUrlInput, Corpus, GroupedOptions, HeadingCase } from "../../scripts/release-changelog-capture";
import { serialiseContext } from "../../scripts/release-changelog-capture";
import { generateCorpusSections, makeCompareUrlCase, makeFormatCase, makeGroupedCase, makeHeadingCase, makeLineCase, renderCorpus } from "../../scripts/release-changelog-corpus";

/**
 * The native default changelog formatter (`native/cli/src/release/changelog/`) is checked against
 * `native/cli/src/release-changelog-corpus.json`: answers the TypeScript implementation gives, for the calls the existing
 * unit tests make and for generated inputs (see `scripts/release-changelog-corpus.ts`). This file captures the inputs of
 * the unit tests' calls by running them under recording wrappers, rebuilds the corpus and fails when the committed file
 * differs. A change to the default formatter, the heading, the section renderer or the header grammar fails here until the
 * file is regenerated:
 * `VIS_UPDATE_RELEASE_CHANGELOG_CORPUS=1 pnpm exec vitest run __tests__/native/release-changelog-corpus.test.ts`.
 */

// Forge detection reads these variables, and a few of the unit tests below rely on them being unset. Pinning them keeps
// the corpus the same on a developer machine and on any CI provider.
vi.hoisted(() => {
    for (const key of ["CI_MERGE_REQUEST_IID", "CI_PROJECT_PATH", "CI_SERVER_HOST", "CI_SERVER_URL", "GH_HOST", "GITHUB_ACTIONS", "GITHUB_REF", "GITHUB_REPOSITORY", "GITHUB_SERVER_URL", "GITLAB_CI", "GITLAB_HOST", "PR_NUMBER", "VIS_MR_NUMBER", "VIS_PR_NUMBER"]) {
        // eslint-disable-next-line @typescript-eslint/no-dynamic-delete -- the key list is fixed above
        delete process.env[key];
    }
});

const recorded = vi.hoisted(() => {
    return {
        compareUrls: [] as CompareUrlInput[],
        formats: [] as { context: CaseContext; options: CaseOptions }[],
        groups: [] as { entries: { line: string; suffix?: string }[]; options: GroupedOptions }[],
        headings: [] as { template: string; tokens: HeadingCase["tokens"] }[],
        lines: [] as string[],
        recording: true,
    };
});

/** What a JSON file would hold of a value: no `undefined`, no functions. */
// eslint-disable-next-line unicorn/prefer-structured-clone -- a JSON round trip is the point: it drops `undefined` and functions like a file would
const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value ?? {})) as T;

vi.mock(import("../../src/release/core/changelog/default"), async (importOriginal) => {
    const original = await importOriginal();
    const record = (options: unknown, formatter: ReturnType<typeof original.createDefaultFormatter>): ReturnType<typeof original.createDefaultFormatter> => (context) => {
        if (recorded.recording) {
            recorded.formats.push({ context: serialiseContext(context), options: clone(options) as CaseOptions });
        }

        return formatter(context);
    };

    return {
        ...original,
        createDefaultFormatter: (options: Parameters<typeof original.createDefaultFormatter>[0]) => record(options, original.createDefaultFormatter(options)),
        defaultFormatter: record({}, original.defaultFormatter),
    };
});

vi.mock(import("../../src/release/core/changelog/release-heading"), async (importOriginal) => {
    const original = await importOriginal();

    return {
        ...original,
        buildCompareUrl: (...args: Parameters<typeof original.buildCompareUrl>) => {
            if (recorded.recording) {
                recorded.compareUrls.push(clone(args[0]));
            }

            return original.buildCompareUrl(...args);
        },
        renderReleaseHeading: (...args: Parameters<typeof original.renderReleaseHeading>) => {
            if (recorded.recording) {
                recorded.headings.push({ template: args[0], tokens: clone(args[1]) });
            }

            return original.renderReleaseHeading(...args);
        },
    };
});

vi.mock(import("../../src/release/core/changelog/sections"), async (importOriginal) => {
    const original = await importOriginal();

    return {
        ...original,
        renderGroupedEntries: (...args: Parameters<typeof original.renderGroupedEntries>) => {
            if (recorded.recording) {
                recorded.groups.push({ entries: clone(args[0]) as never, options: clone(args[1]) as GroupedOptions });
            }

            return original.renderGroupedEntries(...args);
        },
    };
});

vi.mock(import("../../src/release/core/changelog/conventional-header"), async (importOriginal) => {
    const original = await importOriginal();

    return {
        ...original,
        parseConventionalHeader: (...args: Parameters<typeof original.parseConventionalHeader>) => {
            if (recorded.recording) {
                recorded.lines.push(args[0]);
            }

            return original.parseConventionalHeader(...args);
        },
    };
});

// The unit tests register themselves here and run, in order, before the comparison below. Tests of the other built-in
// formatters are in the list too: where they build on the default formatter, its calls are captured as well.
await import("../release/core/changelog-default.test");
await import("../release/core/changelog-conventional.test");
await import("../release/core/changelog-workspace.test");
await import("../release/core/changelog-github.test");
await import("../release/core/generate-multi-scope.test");
// Not imported: `changelog-resolve.test` (its formatters detect the repository through a real `git` in `/tmp`, so the
// `{compareUrl}` inputs it records follow the machine's git configuration: CI recorded `visulima/vis`, a sandbox none),
// `changelog-keep-a-changelog.test` (that formatter calls none of the recorded functions) and
// `generate-per-package-changelog.test` (it plans releases in temporary repositories, and the package names in its
// fixtures belong to a downstream project that has no place in this file; its default-formatter calls are the same
// shapes the files above make).

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const corpusPath = join(packageRoot, "native", "cli", "src", "release-changelog-corpus.json");

/** Distinct inputs, in plain code-unit order of their JSON (`localeCompare` would make the file depend on the machine's locale). */
const distinct = <T>(inputs: T[]): T[] => {
    const byKey = new Map<string, T>();

    for (const input of inputs) {
        byKey.set(JSON.stringify(input), input);
    }

    return [...byKey.entries()].toSorted(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)).map(([, input]) => input);
};

const buildCorpus = (): Corpus => {
    recorded.recording = false;

    const generated = generateCorpusSections();

    // A unit case is named by its position: the tests' own titles may name tools this file should not.
    return {
        compareUrl: [...distinct(recorded.compareUrls).map((input, index) => makeCompareUrlCase(input, `unit #${index}`, "unit")), ...generated.compareUrl],
        dates: generated.dates,
        format: [...distinct(recorded.formats).map((input, index) => makeFormatCase(input.context, input.options, `unit #${index}`, "unit")), ...generated.format],
        grouped: [...distinct(recorded.groups).map((input, index) => makeGroupedCase(input.entries, input.options, `unit #${index}`, "unit")), ...generated.grouped],
        heading: [...distinct(recorded.headings).map((input, index) => makeHeadingCase(input.template, input.tokens, `unit #${index}`)), ...generated.heading],
        lines: [...distinct(recorded.lines).map((line, index) => makeLineCase(line, `unit #${index}`, "unit")), ...generated.lines],
        whitespace: generated.whitespace,
    };
};

describe("native release changelog corpus", () => {
    // Built on first use: by then the unit tests imported above have run and recorded their calls.
    let built: Corpus | undefined;
    const corpus = (): Corpus => {
        built ??= buildCorpus();

        return built;
    };

    it.runIf(process.env["VIS_UPDATE_RELEASE_CHANGELOG_CORPUS"] === "1")("regenerates the file when asked to", () => {
        expect.assertions(1);

        writeFileSync(corpusPath, renderCorpus(corpus()));

        expect(readFileSync(corpusPath, "utf8")).toBe(renderCorpus(corpus()));
    });

    it("matches the TypeScript implementation byte for byte", () => {
        expect.assertions(1);

        expect(readFileSync(corpusPath, "utf8")).toBe(renderCorpus(corpus()));
    });

    it("holds at least 1,000 generated formatter cases and the calls the unit tests make", () => {
        expect.assertions(5);

        expect(corpus().format.filter((entry) => entry.source === "generated").length).toBeGreaterThanOrEqual(1000);
        expect(corpus().format.filter((entry) => entry.source === "unit").length).toBeGreaterThan(20);
        expect(corpus().grouped.filter((entry) => entry.source === "unit").length).toBeGreaterThan(10);
        expect(corpus().compareUrl.filter((entry) => entry.source === "unit").length).toBeGreaterThan(3);
        expect(corpus().lines.filter((entry) => entry.source === "unit").length).toBeGreaterThan(20);
    });

    it("has both outcomes: answers the native side must give and inputs it must hand over", () => {
        expect.assertions(4);

        expect(corpus().format.filter((entry) => entry.handOver === undefined && "ok" in entry.expected).length).toBeGreaterThan(1000);
        expect(new Set(corpus().format.flatMap((entry) => (entry.handOver === undefined ? [] : [entry.handOver])))).toStrictEqual(new Set(["emoji-prefix", "non-ascii-type", "option", "tag-date"]));
        expect(corpus().compareUrl.some((entry) => entry.handOver === "provider")).toBe(true);
        expect(corpus().dates.some((entry) => entry.expected === null)).toBe(true);
    });
});
