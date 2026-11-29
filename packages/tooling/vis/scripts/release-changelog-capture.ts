/**
 * The types and serialisers of `release-changelog-corpus.ts`, apart from it so the capture wrappers that
 * `__tests__/native/release-changelog-corpus.test.ts` puts around the formatter modules can use them without
 * importing the modules they wrap.
 *
 * A formatter case holds only what the default formatter reads: no file paths, ids or release types, so a temporary
 * directory or a generated id in a unit test cannot leak into the corpus.
 */

import type { ChangelogContext } from "../src/release/core/changelog/api";

export interface CaseContext {
    changeFiles: { author?: string; body: string }[];
    date: string;
    release: {
        cascade: boolean;
        dependency: boolean;
        group: boolean;
        name: string;
        new: string;
        old: string;
        sources: [string, string][];
    };
    target: "changelog" | "github-release";
}

export interface CaseRule {
    hidden?: boolean;
    section: string;
    type: string;
}

/** The options as the config holds them: JSON, possibly of a shape the formatter does not take. */
export type CaseOptions = Record<string, unknown>;

/** `clock`: Node's answer depends on the date of the day, so none is recorded and the native side hands over. */
export interface FormatCase {
    expected: { clock: true } | { ok: string } | { threw: string };
    /** Present when the native side must hand the input over: its code. */
    handOver?: string;
    input: { context: CaseContext; options: CaseOptions };
    name: string;
    source: "generated" | "unit";
}

export interface HeadingCase {
    expected: string;
    name: string;
    template: string;
    tokens: { compareUrl?: string; date: string; name: string; version: string };
}

export interface CompareUrlInput {
    compareUrlPrefix?: string;
    name: string;
    newVersion: string;
    oldVersion?: string;
    provider?: string;
    repo?: string;
    tagPattern?: string;
}

export interface CompareUrlCase {
    /** `null` is `undefined` in Node; `clock` as in {@link FormatCase}. */
    expected: { clock: true } | string | null;
    handOver?: string;
    input: CompareUrlInput;
    name: string;
    source: "generated" | "unit";
}

export interface LineCase {
    expected: {
        bullet: boolean;
        parsed: null | { breakingMarker: boolean; breakingNote: boolean; scope: string | null; subject: string; type: string };
        stripped: string;
    };
    handOver?: string;
    line: string;
    name: string;
    source: "generated" | "unit";
}

export interface GroupedOptions {
    breakingSection?: false | string;
    breakingType?: string;
    bullet?: string;
    entryStyle?: "scope" | "verbatim";
    types?: CaseRule[];
    uncategorizedSection?: string;
}

export interface GroupedCase {
    entries: { line: string; suffix?: string }[];
    expected: string[];
    handOver?: string;
    name: string;
    options: GroupedOptions;
    source: "generated" | "unit";
}

export interface DateCase {
    /** `null`: the year is outside 0..=9999 and the native side hands over. */
    expected: string | null;
    seconds: number;
}

export interface Corpus {
    compareUrl: CompareUrlCase[];
    dates: DateCase[];
    format: FormatCase[];
    grouped: GroupedCase[];
    heading: HeadingCase[];
    lines: LineCase[];
    /** Every UTF-16 code unit `/\s/` matches, as a number. */
    whitespace: number[];
}

export const serialiseContext = (context: ChangelogContext): CaseContext => {
    return {
        changeFiles: context.changeFiles.map((file) => {
            const author = file.meta?.author;

            return { ...(typeof author === "string" ? { author } : {}), body: file.body };
        }),
        date: context.date,
        release: {
            cascade: context.release.isCascadeBump,
            dependency: context.release.isDependencyBump,
            group: context.release.isGroupBump,
            name: context.release.name,
            new: context.release.newVersion,
            old: context.release.oldVersion,
            sources: context.release.sources.map((source) => [source.name, source.newVersion]),
        },
        target: context.target,
    };
};

export const codeOf = (error: unknown): string => {
    const { code } = error as { code?: string };

    return typeof code === "string" ? code : `error:${(error as Error).name}`;
};

const KNOWN_OPTIONS: Record<string, "boolean" | "sections" | "string"> = {
    authorCredit: "boolean",
    compareUrlPrefix: "string",
    heading: "string",
    repo: "string",
    sections: "sections",
    tagPattern: "string",
};

/** The shape the native `Options::from_value` takes: the known keys, each with exactly the declared type. */
export const optionsConform = (options: CaseOptions): boolean =>
    Object.entries(options).every(([key, value]) => {
        const kind = KNOWN_OPTIONS[key];

        if (kind === "boolean") {
            return typeof value === "boolean";
        }

        if (kind === "string") {
            return typeof value === "string";
        }

        if (kind === "sections") {
            return (
                Array.isArray(value)
                && value.every(
                    (rule: unknown) =>
                        typeof rule === "object"
                        && rule !== null
                        && Object.entries(rule).every(([name, field]) => (name === "hidden" ? typeof field === "boolean" : (name === "section" || name === "type") && typeof field === "string"))
                        && typeof (rule as CaseRule).section === "string"
                        && typeof (rule as CaseRule).type === "string",
                )
            );
        }

        return false;
    });
