/**
 * The corpus the native default changelog formatter (`native/cli/src/release/changelog/`) is proved against: inputs and the
 * answers the TypeScript implementation gives, in `native/cli/src/release-changelog-corpus.json`.
 *
 * Two kinds of case:
 *
 * - `unit`: every call the existing unit tests make to the default formatter, `renderGroupedEntries`, `buildCompareUrl`,
 *   `renderReleaseHeading` and the header parser, captured while those tests run inside
 *   `__tests__/native/release-changelog-corpus.test.ts`. Only the inputs are captured; the answers are computed here, so
 *   the file does not depend on what a test asserted.
 * - `generated`: seeded, so the file is the same on every run (fixed seed `SEED`): random change-file bodies, release
 *   flags, headings, compare-URL inputs, section tables, plus a table of UTC dates and the set `/\s/` matches.
 *
 * A case the native side must hand over carries the reason (`handOver`), decided here from the input alone, in the order
 * the Rust code meets them: an option it does not take, a `{date}` tag pattern that builds a URL, a provider it does not
 * know, a non-ASCII rule type, an emoji-prefix candidate. A case whose Node answer depends on the clock (the `{date}` token
 * of a tag pattern) records `{ clock: true }` instead of an answer.
 *
 * Do not hand-edit the output: `VIS_UPDATE_RELEASE_CHANGELOG_CORPUS=1 pnpm exec vitest run __tests__/native/release-changelog-corpus.test.ts`
 * rewrites it, and that test fails when the file drifts from the TypeScript implementation.
 */

import type { ChangelogContext } from "../src/release/core/changelog/api";
import { hasBulletMarker, parseConventionalHeader, stripBulletMarker } from "../src/release/core/changelog/conventional-header";
import { createDefaultFormatter } from "../src/release/core/changelog/default";
import { buildCompareUrl, renderReleaseHeading } from "../src/release/core/changelog/release-heading";
import { renderGroupedEntries } from "../src/release/core/changelog/sections";
import type { CaseContext, CaseOptions, CaseRule, CompareUrlCase, CompareUrlInput, Corpus, DateCase, FormatCase, GroupedCase, GroupedOptions, HeadingCase, LineCase } from "./release-changelog-capture";
import { codeOf, optionsConform } from "./release-changelog-capture";

/** Fixed seed of the generated cases. Changing it rewrites every generated case. */
export const SEED = 20_261_129;

export type { Corpus } from "./release-changelog-capture";

const DEFAULT_TAG_PATTERN = "{name}@{version}";

// ── Running the TypeScript implementation on a case input ────────────

const toContext = (context: CaseContext): ChangelogContext => {
    return {
        changeFiles: context.changeFiles.map((file, index) => {
            return {
                body: file.body,
                id: `f${index}`,
                ...(file.author === undefined ? {} : { meta: { author: file.author } }),
                path: `f${index}.md`,
                payload: { bumps: {} },
            };
        }),
        date: context.date,
        release: {
            changeFiles: [],
            isCascadeBump: context.release.cascade,
            isDependencyBump: context.release.dependency,
            isGroupBump: context.release.group,
            name: context.release.name,
            newVersion: context.release.new,
            oldVersion: context.release.old,
            reasons: [],
            sources: context.release.sources.map(([name, newVersion]) => {
                return { bumpType: "patch", name, newVersion };
            }),
            type: "patch",
        },
        target: context.target,
    };
};

/** The lines of every change file, the way the default formatter derives them. */
const entryLines = (context: CaseContext): string[] => {
    const lines: string[] = [];

    for (const file of context.changeFiles) {
        const body = file.body.trim();

        if (!body) {
            continue;
        }

        for (const raw of body.split(/\r?\n/)) {
            const line = raw.trim();

            if (line) {
                lines.push(line);
            }
        }
    }

    return lines;
};

const nonAscii = (text: string): boolean => /\P{ASCII}/u.test(text);

/** Whether the text of a line, past its list marker, starts with a character that may open an emoji prefix. */
const startsNonAscii = (text: string): boolean => text !== "" && text.codePointAt(0)! > 0x7F;

const optionString = (options: CaseOptions, key: string): string | undefined => (typeof options[key] === "string" ? (options[key]) : undefined);

/** Whether Node builds a compare URL from a tag pattern that has a `{date}` token: it then reads the clock. */
const readsClock = (input: CompareUrlInput): boolean => Boolean(input.oldVersion) && (input.tagPattern ?? DEFAULT_TAG_PATTERN).includes("{date}") && Boolean(input.compareUrlPrefix || input.repo);

/** The hand-over `buildCompareUrl` owes, in the order the Rust code meets them. */
const compareHandOver = (input: CompareUrlInput): string | undefined => {
    if (!input.oldVersion) {
        return undefined;
    }

    const pattern = input.tagPattern ?? DEFAULT_TAG_PATTERN;

    if (input.compareUrlPrefix) {
        return pattern.includes("{date}") ? "tag-date" : undefined;
    }

    if (!input.repo) {
        return undefined;
    }

    if ((input.provider ?? "github") !== "github" && (input.provider ?? "github") !== "gitlab") {
        return "provider";
    }

    return pattern.includes("{date}") ? "tag-date" : undefined;
};

const formatHandOver = (context: CaseContext, options: CaseOptions): string | undefined => {
    if (!optionsConform(options)) {
        return "option";
    }

    const heading = optionString(options, "heading");

    if (context.target !== "github-release" && heading !== undefined) {
        const reason = compareHandOver({
            compareUrlPrefix: optionString(options, "compareUrlPrefix"),
            name: context.release.name,
            newVersion: context.release.new,
            oldVersion: context.release.old,
            repo: optionString(options, "repo"),
            tagPattern: optionString(options, "tagPattern"),
        });

        if (reason) {
            return reason;
        }
    }

    const sections = options["sections"] as CaseRule[] | undefined;

    if (sections === undefined) {
        return undefined;
    }

    if (sections.some((rule) => nonAscii(rule.type))) {
        return "non-ascii-type";
    }

    return entryLines(context).some((line) => startsNonAscii(stripBulletMarker(line))) ? "emoji-prefix" : undefined;
};

export const makeFormatCase = (context: CaseContext, options: CaseOptions, name: string, source: FormatCase["source"]): FormatCase => {
    const handOver = formatHandOver(context, options);
    const clock = handOver === "tag-date";
    const out: FormatCase = { expected: { ok: "" }, input: { context, options }, name, source };

    if (clock) {
        // Node answers with the date of the day the corpus was built, which has no place in a file that is compared byte for byte.
        out.expected = { clock: true };
        out.handOver = handOver;

        return out;
    }

    try {
        out.expected = { ok: createDefaultFormatter(options)(toContext(context)) as string };
    } catch (error) {
        out.expected = { threw: codeOf(error) };
    }

    if (handOver) {
        out.handOver = handOver;
    }

    return out;
};

export const makeHeadingCase = (template: string, tokens: HeadingCase["tokens"], name: string): HeadingCase => {
    return { expected: renderReleaseHeading(template, tokens), name, template, tokens };
};

export const makeCompareUrlCase = (input: CompareUrlInput, name: string, source: CompareUrlCase["source"]): CompareUrlCase => {
    const handOver = compareHandOver(input);
    const out: CompareUrlCase = { expected: null, input, name, source };

    if (readsClock(input)) {
        out.expected = { clock: true };
        out.handOver = handOver;

        return out;
    }

    out.expected = buildCompareUrl(input as never) ?? null;

    if (handOver) {
        out.handOver = handOver;
    }

    return out;
};

export const makeLineCase = (line: string, name: string, source: LineCase["source"]): LineCase => {
    const parsed = parseConventionalHeader(line);
    const out: LineCase = {
        expected: {
            bullet: hasBulletMarker(line),
            parsed: parsed ? { breakingMarker: parsed.breakingMarker, breakingNote: parsed.breakingNote, scope: parsed.scope ?? null, subject: parsed.subject, type: parsed.type } : null,
            stripped: stripBulletMarker(line),
        },
        line,
        name,
        source,
    };

    if (startsNonAscii(stripBulletMarker(line))) {
        out.handOver = "emoji-prefix";
    }

    return out;
};

export const makeGroupedCase = (entries: GroupedCase["entries"], options: GroupedOptions, name: string, source: GroupedCase["source"]): GroupedCase => {
    const handOver = ((): string | undefined => {
        if ((options.types ?? []).some((rule) => nonAscii(rule.type)) || (options.breakingType !== undefined && nonAscii(options.breakingType))) {
            return "non-ascii-type";
        }

        return entries.some((entry) => startsNonAscii(stripBulletMarker(entry.line))) ? "emoji-prefix" : undefined;
    })();

    return { entries, expected: renderGroupedEntries(entries, options), ...(handOver ? { handOver } : {}), name, options, source };
};

// ── Seeded generation ───────────────────────────────────────────────

/* eslint-disable no-bitwise, unicorn/prefer-math-trunc, operator-assignment -- a 32-bit generator is bit arithmetic */
const mulberry32 = (seed: number): (() => number) => {
    let state = seed;

    return () => {
        state = (state + 0x6d_2b_79_f5) | 0;
        let t = Math.imul(state ^ (state >>> 15), 1 | state);

        t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;

        return ((t ^ (t >>> 14)) >>> 0) / 4_294_967_296;
    };
};
/* eslint-enable no-bitwise, unicorn/prefer-math-trunc, operator-assignment */

/** Header lines: every branch of the grammar, valid and not. */
const HEADERS = [
    "feat: add tab completion",
    "fix: handle empty input",
    "feat!: drop legacy API",
    "fix(cli): handle empty input",
    "fix(client,react): encode SSR payloads",
    "perf(core)!: faster lookups",
    "chore: bump linter",
    "docs: tweak readme",
    "style: spacing",
    "refactor(core): split module",
    "test: more cases",
    "build: bundle",
    "ci: matrix",
    "revert: undo it",
    "deps: bump a",
    "dx: nicer errors",
    "types: narrow",
    "wip: half done",
    "release: v1",
    "workflow: new job",
    "feature: another name",
    "FEAT: shouting type",
    "Feat(Scope): mixed case",
    "FIX!: loud breaking",
    "fix( spaced ): padded scope",
    "fix(): empty scope",
    "fix( ): blank scope",
    "fix(a(b)): nested parens",
    "fix(a)(b): two scopes",
    "fix(a: unclosed",
    "fix a): stray close",
    "foo-bar: dashed type",
    "a_b1: underscore and digit",
    "9lives: starts with a digit",
    "x:y",
    "x:\ty tab separator",
    "x:  two spaces",
    "x: ",
    "x:",
    "x:\u00A0nbsp separator",
    "banana: peel it",
    "Untagged note here.",
    "other: the catch-all name",
    "OTHER: loud catch-all",
    "breaking: a type of its own",
    "BREAKING CHANGE: spaced",
    "feat: BREAKING CHANGE inside",
    "fix: BREAKING-CHANGE inside",
    "feat!: BREAKING CHANGE too",
    "feat: breaking change lowercase",
    "feat: a\rb interior return",
    "feat: a\u2028b separator",
    "feat: a\u2029b separator",
    "feat: trailing space \t",
    "feat: trailing nbsp\u00A0",
    "feat: \u00A0leading nbsp",
    "feat: \uFEFFbom",
    "feat: \u0085nel",
    "ſix: long s type",
    "\u212Aelvin: kelvin type",
    "fix(scöpe): umlaut scope",
    "fix: ünïcode subject ✓",
    "feat(a\nb): newline scope",
    "{name} and {version}: braces",
    "- - nested marker",
    "feat(a) : space before colon",
    " ",
];

const PREFIXES = ["", "", "", "", "- ", "* ", "+ ", "-\t", "-  ", "-", "*x ", "+ + ", "  ", ":rocket: ", ":a_1: ", "::x: ", ":rocket:", ":rocket:  ", ":ro cket: ", "- :bug: ", "-\u00A0", "-\u2028", "-\u0085", "\uFEFF", "\u3000"];

/** Prefixes with a leading non-ASCII character: the emoji candidates. */
const EMOJI_PREFIXES = ["🚀 ", "✨ ", "🏗️ ", "👍🏽 ", "👨‍💻 ", "© ", "é ", "— ", "- 🚀 "];

const CONTEXT_NAMES = ["@scope/pkg", "pkg", "@a/b/c", "@/x", "@scope", "a:b", "@s:x/y", "Core", "", "pkg-1", "@x/y z"];
const VERSIONS = ["1.1.0", "2.0.0", "0.1.1", "1.0.0-alpha.1", "1.0.0-rc.2+build.5", "10.20.30", "1", "1.2", "", "3.0.0-0"];
const OLD_VERSIONS = ["1.0.0", "0.1.0", "1.0.0-alpha.0", "1.2.3-rc.1+b", "9.9.9", "", "1", "1.2", "2.0.0+meta"];
const DATES = ["2026-05-02", "2024-02-29", "2099-12-31", "", "{name}", "{version}", "[x]({compareUrl})", "d"];
const AUTHORS = [undefined, undefined, "@alice", "bob", "", "@", "a b", "@carol\n"];

const HEADING_TEMPLATES = [
    "## {name} [{version}]({compareUrl}) ({date})",
    "## [{version}]({compareUrl}) ({date})",
    "{name}@{version}",
    "[{version}]({compareUrl})",
    "{compareUrl}",
    "{version} {version} {name} {date}",
    "## [{version}]({compareUrl}) and [{name}]({compareUrl})",
    "[[x]({compareUrl})]({compareUrl})",
    "[a[b]({compareUrl})]({compareUrl})",
    "]({compare[]({compareUrl})Url})",
    "]({compareUrl})",
    "x]({compareUrl}) y",
    "[a]({compareUrl}",
    "[a]({compareUrl)",
    "{unknown} {Name} {compareurl}",
    "{{name}} {name}} {{version}",
    "{",
    "}",
    "",
    "## {date}",
    "[ {name} ]({compareUrl}) [{version}]({compareUrl}) [{date}]({compareUrl})",
    "[é]({compareUrl}) ✓ {name}",
    "[]({compareUrl})",
    "[](x) [a]({compareUrl}) ({compareUrl})",
    "{name}{name}{name}",
];

const TAG_PATTERNS = [undefined, undefined, "{name}@{version}", "v{version}", "{unscopedName}-v{major}.{minor}.{patch}", "{channel}-{version}", "{date}", "{name}-{date}", "{name}", "", "{major}", "{Name}", "{version}{version}", "release/{version}"];
const REPOS = [undefined, undefined, "owner/name", "", "group/sub/project", "a/b"];
const PREFIXES_URL = [undefined, undefined, undefined, "https://git.example.com/o/r", "https://x/y///", "///", "", "https://h/p/"];
const PROVIDERS = [undefined, undefined, "github", "gitlab", "bitbucket", "", "GitHub"];

const TYPE_POOL = ["feat", "fix", "feature", "Feat", "FIX", "chore", "other", "Other", "breaking", "docs", "perf", "deps", "x", "banana"];
const SECTION_POOL = ["Features", "Bug Fixes", "Misc", "Features", "Other Changes", "Docs", "Breaking Changes", "A ### b"];

export const generateCorpusSections = (): Omit<Corpus, "dates" | "whitespace"> & { dates: DateCase[]; whitespace: number[] } => {
    const rng = mulberry32(SEED);
    const int = (n: number): number => Math.floor(rng() * n);
    const pick = <T>(items: ReadonlyArray<T>): T => items[int(items.length)]!;
    const chance = (p: number): boolean => rng() < p;

    const line = (emoji: number): string => `${chance(emoji) ? pick(EMOJI_PREFIXES) : pick(PREFIXES)}${pick(HEADERS)}`;

    const body = (emoji: number): string => {
        const count = int(7);
        let text = "";

        for (let index = 0; index < count; index += 1) {
            text += `${line(emoji)}${pick(["\n", "\n", "\n", "\r\n", "\n\n", "\n\n\n\n", "\r\n\r\n", "\n \n", "\n\u00A0\n"])}`;
        }

        const whole = `${pick(["", "", " ", "\n", "\t", "\u00A0", "\uFEFF", "\u2028", "\u0085", "\r\n"])}${text}${pick(["", "", "\n", " ", "\u3000"])}`;

        // Cut by code point: a half surrogate pair cannot be written to JSON.
        return chance(0.9) ? whole : (whole.match(/./gsu) ?? []).slice(0, int(40)).join("");
    };

    const randomRules = (): CaseRule[] => {
        const rules: CaseRule[] = [];

        for (let count = int(9), index = 0; index < count; index += 1) {
            const type = chance(0.015) ? pick(["ſ", "\u212A", "Feät", "fé"]) : pick(TYPE_POOL);

            rules.push({ ...(chance(0.35) ? { hidden: chance(0.6) } : {}), section: pick(SECTION_POOL), type });
        }

        return rules;
    };

    const randomOptions = (): CaseOptions => {
        const options: CaseOptions = {};

        if (chance(0.3)) {
            options["authorCredit"] = true;
        }

        if (chance(0.5)) {
            options["heading"] = pick(HEADING_TEMPLATES);
        }

        if (chance(0.45)) {
            const repo = pick(REPOS);

            if (repo !== undefined) {
                options["repo"] = repo;
            }
        }

        if (chance(0.3)) {
            const prefix = pick(PREFIXES_URL);

            if (prefix !== undefined) {
                options["compareUrlPrefix"] = prefix;
            }
        }

        if (chance(0.4)) {
            const pattern = pick(TAG_PATTERNS);

            if (pattern !== undefined) {
                options["tagPattern"] = pattern;
            }
        }

        if (chance(0.45)) {
            options["sections"] = chance(0.45) ? [] : randomRules();
        }

        return options;
    };

    const randomContext = (): CaseContext => {
        const files = int(4);

        return {
            changeFiles: Array.from({ length: files }, () => {
                const author = pick(AUTHORS);

                return { ...(author === undefined ? {} : { author }), body: body(0.04) };
            }),
            date: pick(DATES),
            release: {
                cascade: chance(0.2),
                dependency: chance(0.3),
                group: chance(0.2),
                name: pick(CONTEXT_NAMES),
                new: pick(VERSIONS),
                old: pick(OLD_VERSIONS),
                sources: Array.from({ length: int(4) }, (): [string, string] => [pick(CONTEXT_NAMES), pick(VERSIONS)]),
            },
            target: chance(0.15) ? "github-release" : "changelog",
        };
    };

    const format: FormatCase[] = [];

    for (let index = 0; index < 1600; index += 1) {
        format.push(makeFormatCase(randomContext(), randomOptions(), `generated #${index}`, "generated"));
    }

    // Shapes the random draw reaches too rarely: each default-formatter branch once, with exact input.
    const fixed = (changeFiles: CaseContext["changeFiles"], options: CaseOptions, release: Partial<CaseContext["release"]> = {}, target: CaseContext["target"] = "changelog"): FormatCase => makeFormatCase(
        { changeFiles, date: "2026-05-02", release: { cascade: false, dependency: false, group: false, name: "@scope/pkg", new: "1.1.0", old: "1.0.0", sources: [], ...release }, target },
        options,
        `generated fixed #${format.length}`,
        "generated",
    );

    format.push(
        fixed([], {}),
        fixed([], {}, {}, "github-release"),
        fixed([{ body: "Added a feature\nFixed a bug" }], {}),
        fixed([{ body: "feat: a\nfix(x): b\nchore: c\nplain" }], { sections: [] }),
        fixed([{ body: "feat: a\nfix(x): b\nchore: c\nplain" }], { heading: "## {name} [{version}]({compareUrl}) ({date})", repo: "o/r", sections: [] }),
        fixed([{ body: "feat: a" }], { heading: "## [{version}]({compareUrl})" }),
        fixed([{ body: "feat: a" }], { compareUrlPrefix: "https://h/p//", heading: "## [{version}]({compareUrl})", tagPattern: "v{version}" }),
        fixed([{ body: "feat: a" }], { heading: "## [{version}]({compareUrl}) {date}", repo: "o/r", tagPattern: "{date}" }),
        fixed([{ body: "" }, { body: " \n " }], {}, { dependency: true, sources: [["@a/b", "2.0.0"], ["@a/c", ""]] }),
        fixed([{ body: "x" }], {}, { dependency: true, sources: [["@a/b", "2.0.0"]] }),
        fixed([], {}, { cascade: true, dependency: true, group: true, sources: [["@a/b", "2.0.0"]] }),
        fixed([], {}, { group: true, sources: [["@a/b", "2.0.0"]] }),
        fixed([{ author: "alice", body: "one\ntwo" }, { author: "@bob", body: "three" }], { authorCredit: true }),
        fixed([{ body: "- a\n* b\n+ c\n-d\n- - e" }], {}),
        fixed([{ body: "a\n\n\n\n\nb" }], { heading: "x\n\n\n\ny" }),
        fixed([{ body: "feat: a" }], { sections: [{ section: "S", type: "ſ" }] }),
        fixed([{ body: "🚀 feat: a" }], { sections: [] }),
        fixed([{ body: "🚀 feat: a" }], {}),
        fixed([{ body: "feat: a" }], { colour: true }),
        fixed([{ body: "feat: a" }], { authorCredit: "yes" }),
        fixed([{ body: "feat: a" }], { sections: [{ section: "S" }] }),
        fixed([{ body: "feat: a" }], { sections: [{ hidden: "yes", section: "S", type: "feat" }] }),
        fixed([{ body: "feat: a" }], { heading: 3 }),
        // A character inside a type that a case-insensitive match could fold onto an ASCII letter (it does not, without the `u` flag).
        fixed([{ body: "fi\u017F: a\nfi\u212A: b\nfi\u0131: c\nf\u0130x: d\nfix: e" }], { sections: [] }),
        fixed([{ body: "fi\u017F: a\nfi\u212A: b\nfi\u0131: c\nf\u0130x: d\nfix: e" }], { sections: [{ section: "Fixes", type: "fix" }, { section: "Misc", type: "fik" }, { section: "Misc", type: "fis" }] }),
    );

    const heading: HeadingCase[] = [];

    for (let index = 0; index < 360; index += 1) {
        const compareUrl = pick([undefined, undefined, "", "https://github.com/o/r/compare/a...b", "{name}", "[x]({compareUrl})"]);

        heading.push(
            makeHeadingCase(
                index < HEADING_TEMPLATES.length ? HEADING_TEMPLATES[index]! : pick(HEADING_TEMPLATES),
                { ...(compareUrl === undefined ? {} : { compareUrl }), date: pick(DATES), name: pick(CONTEXT_NAMES), version: pick(VERSIONS) },
                `generated #${index}`,
            ),
        );
    }

    const compareUrl: CompareUrlCase[] = [];

    for (let index = 0; index < 480; index += 1) {
        const input: CompareUrlInput = { name: pick(CONTEXT_NAMES), newVersion: pick(VERSIONS) };
        const old = pick([...OLD_VERSIONS, "1.0.0", "1.0.0"]);

        if (chance(0.95)) {
            input.oldVersion = old;
        }

        for (const [key, value] of [
            ["compareUrlPrefix", pick(PREFIXES_URL)],
            ["provider", pick(PROVIDERS)],
            ["repo", pick(REPOS)],
            ["tagPattern", pick(TAG_PATTERNS)],
        ] as const) {
            if (value !== undefined) {
                input[key] = value;
            }
        }

        compareUrl.push(makeCompareUrlCase(input, `generated #${index}`, "generated"));
    }

    const lines: LineCase[] = [];

    for (let index = 0; index < 700; index += 1) {
        lines.push(makeLineCase(`${chance(0.1) ? pick(EMOJI_PREFIXES) : pick(PREFIXES)}${pick(HEADERS)}`, `generated #${index}`, "generated"));
    }

    for (const [index, sample] of ["fi\u017F: x", "fi\u212A: x", "fi\u0131: x", "f\u0130x: x", "FI\u017F: x", "- fi\u212A: x", "fik: x", "FIK: x"].entries()) {
        lines.push(makeLineCase(sample, `generated fixed #${index}`, "generated"));
    }

    const grouped: GroupedCase[] = [];

    for (let index = 0; index < 420; index += 1) {
        const options: GroupedOptions = {};

        if (chance(0.5)) {
            options.breakingSection = chance(0.4) ? false : pick(["Breaking", "⚠ BREAKING CHANGES", ""]);
        }

        if (chance(0.4)) {
            options.breakingType = pick(["breaking", "BREAKING", "feat", "other", "x"]);
        }

        if (chance(0.5)) {
            options.bullet = pick(["-", "*", "•", "1.", ""]);
        }

        if (chance(0.6)) {
            options.entryStyle = pick(["scope", "verbatim"] as const);
        }

        if (chance(0.7)) {
            options.types = randomRules();
        }

        if (chance(0.4)) {
            options.uncategorizedSection = pick(["Misc", "Other", ""]);
        }

        const entries: GroupedCase["entries"] = Array.from({ length: int(9) }, () => {
            return { line: line(0.03), ...(chance(0.3) ? { suffix: pick([" (@alice)", " (#12)", ""]) } : {}) };
        });

        grouped.push(makeGroupedCase(entries, options, `generated #${index}`, "generated"));
    }

    grouped.push(
        makeGroupedCase(
            ["fi\u017F: a", "fi\u212A: b", "fi\u0131: c", "f\u0130x: d", "fix: e", "fik: f", "fis: g"].map((sample) => {
                return { line: sample };
            }),
            { types: [{ section: "Fixes", type: "fix" }, { section: "K", type: "fik" }, { section: "S", type: "fis" }] },
            "generated fixed #0",
            "generated",
        ),
    );

    const dates: DateCase[] = [];
    const dateAt = (seconds: number): void => {
        const iso = new Date(seconds * 1000).toISOString();

        dates.push({ expected: /^\d{4}-/.test(iso) ? iso.slice(0, 10) : null, seconds });
    };

    for (const seconds of [0, 1, 86_399, 86_400, -1, -86_400, 951_782_399, 951_782_400, 1_709_164_799, 1_709_164_800, 1_704_067_199, 1_704_067_200, 4_107_542_399, 4_107_542_400, -62_167_219_201, -62_167_219_200, 253_402_300_799, 253_402_300_800]) {
        dateAt(seconds);
    }

    // Around the leap day and the year end of years that are, and are not, leap years.
    for (const year of [1600, 1900, 1970, 1999, 2000, 2023, 2024, 2100, 2400, 9996, 9999]) {
        for (const [month, day] of [[1, 28], [1, 29], [2, 1], [11, 31], [0, 1], [11, 30]] as const) {
            const start = new Date(0);

            start.setUTCFullYear(year, month, day);
            start.setUTCHours(0, 0, 0, 0);

            const seconds = Math.floor(start.getTime() / 1000);

            for (const offset of [-1, 0, 43_200, 86_399]) {
                dateAt(seconds + offset);
            }
        }
    }

    for (let index = 0; index < 400; index += 1) {
        dateAt(Math.floor(-62_167_219_200 - 90_000 + rng() * (253_402_300_800 + 90_000 + 62_167_219_200 + 90_000)));
    }

    const whitespace: number[] = [];

    for (let unit = 0; unit <= 0xff_ff; unit += 1) {
        const character = String.fromCodePoint(unit);

        if (/\s/.test(character) !== (character.trim() === "")) {
            throw new Error(String.raw`\s and trim() disagree on U+${unit.toString(16)}`);
        }

        if (/\s/.test(character) && !(unit >= 0xd8_00 && unit <= 0xdf_ff)) {
            whitespace.push(unit);
        }
    }

    return { compareUrl, dates, format, grouped, heading, lines, whitespace };
};

/** One element per line, so a change to one case shows as one changed line. */
export const renderCorpus = (corpus: Corpus): string => {
    const sections = Object.entries(corpus).map(([key, value]) => `  ${JSON.stringify(key)}: [\n${(value as unknown[]).map((entry) => `    ${JSON.stringify(entry)}`).join(",\n")}\n  ]`);

    return `{\n  "version": 1,\n${sections.join(",\n")}\n}\n`;
};
