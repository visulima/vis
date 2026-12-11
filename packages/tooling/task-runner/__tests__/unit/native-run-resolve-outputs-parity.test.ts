/**
 * The output resolver of the native `vis run` against Node's `resolveOutputs` (`src/output-resolver.ts`): the same
 * workspace, the same declared outputs, the same paths in the same order.
 *
 * `nativeRunResolveOutputs` answers `null` for a form it leaves to Node (a run declaring one is handed over before a
 * task starts), so the cases come in two tables: the forms that must be answered, and equal to Node's answer, and the
 * forms that must be refused. A form that is answered must be equal on every Node whose `fs.glob` the binary follows
 * (`nativeRunGlobNodeProven`, 24.22 and later 24.x, 26.12 and later 26.x). On another Node a glob can legitimately
 * differ (a `**\/*` walk through a linked directory), so only the literal forms are compared there and the globs are
 * reported: set `OUTPUTS_PARITY_REPORT=1` to print each difference instead of failing, which is how the version table
 * of the docs was measured.
 */
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

import { afterAll, describe, expect, it } from "vitest";

import { nativeRunGlobNodeProven, nativeRunOutputsForm, nativeRunResolveOutputs } from "../../index.js";
import { resolveOutputs } from "../../src/output-resolver";

if (typeof nativeRunResolveOutputs !== "function" || typeof nativeRunOutputsForm !== "function" || typeof nativeRunGlobNodeProven !== "function") {
    throw new TypeError("the loaded addon has no nativeRunResolveOutputs: rebuild it with `pnpm build:native:debug`");
}

const report = process.env.OUTPUTS_PARITY_REPORT === "1";
const proven = nativeRunGlobNodeProven(process.version);
const isWindows = process.platform === "win32";
const roots: string[] = [];

afterAll(() => {
    for (const root of roots) {
        rmSync(root, { force: true, recursive: true });
    }
});

/** `entry -> target` makes a link, a trailing `/` a directory, anything else a file whose content is its path. */
const workspace = (entries: string[]): string => {
    const root = mkdtempSync(join(tmpdir(), "resolve-outputs-"));

    roots.push(root);

    for (const entry of entries) {
        const [name, target] = entry.split(" -> ");

        if (target !== undefined) {
            mkdirSync(dirname(join(root, name)), { recursive: true });
            symlinkSync(target, join(root, name));
        } else if (name.endsWith("/")) {
            mkdirSync(join(root, name), { recursive: true });
        } else {
            mkdirSync(dirname(join(root, name)), { recursive: true });
            writeFileSync(join(root, name), name);
        }
    }

    return root;
};

/** The tree of the capture notes plus the names that stress the matcher. */
const treeEntries = [
    "dist/a.js",
    "dist/ab.js",
    "dist/abc.js",
    "dist/b.ts",
    "dist/c.js.map",
    "dist/.h",
    "dist/.d/x.js",
    "dist/.d/.y",
    "dist/sub/d.js",
    "dist/sub/deep/e.js",
    "dist/sub/deep/.f",
    "dist/sub/deep/deeper/g.ts",
    "dist/empty/",
    "dist/[x].js",
    "dist/{a}.js",
    "dist/a b.js",
    "dist/\u00E9.js",
    "dist/\u65E5\u672C.js",
    "dist/\u{1F600}.js",
    "dist/x.d.ts",
    "dist/x.min.js",
    "dist/..dots",
    "dist/-dash.js",
    "dist/a-b.js",
    "dist/a1.js",
    "dist/a2.js",
    "dist/z9.js",
    // A backslash in a name is a separator for `join` of `@visulima/path`: this one lists as `dist/gen/index.js`, which
    // exists, and `gen\\only.js` as `gen/only.js`, which does not.
    String.raw`dist/gen\index.js`,
    "dist/gen/index.js",
    "gen/a.js",
    String.raw`gen/only\x.js`,
    // Names whose lower case is another name: the Kelvin sign is `k` to `toLowerCase` and not to a case-insensitive `[k]`.
    "fold/x.k",
    "fold/y.\u212A",
    "fold/z.K",
    "dist/l.js -> a.js",
    "dist/ld -> ../linked",
    "dist/lsub -> sub",
    "dist/br.js -> nope",
    "dist/up -> ..",
    "dist/self -> .",
    "linked/t.js",
    "linked/inner/u.js",
    "out -> dist",
    "build/o.js",
    "build/nested/p.js",
    "case/lower.js",
    "case/UPPER.JS",
    "case/Mixed.Js",
    "case/sub/x.JS",
    "packages/p1/dist/a.js",
    "packages/p1/dist/sub/b.js",
    "packages/p1/src/s.ts",
    "packages/p2/dist/c.js",
    "packages/p2/lib/l.js",
    "packages/p3/nodist/z.js",
    "root.js",
    "ROOT.TXT",
    ".dot/in.js",
    ".dotfile",
    "a/b/c/d/e.js",
    "a/b/c/f.js",
    "a/b/g.js",
    "a/h.js",
    "pkg-a/dist/x.js",
    "pkg-b/dist/x.js",
    "pkg-b/dist/y.js",
    "[bracket]/f.js",
    "with space/f.js",
];

/** Forms the resolver must answer. */
const answered: string[] = [
    // literals
    "dist",
    "dist/",
    "./dist",
    "./dist/",
    "dist/a.js",
    "dist//a.js",
    "dist/./a.js",
    "packages/p1/dist",
    "packages/p1/dist/",
    "packages/p1/dist/sub",
    "dist/l.js",
    "dist/ld",
    "dist/br.js",
    "dist/missing",
    "missing",
    "out",
    "out/a.js",
    ".",
    "./",
    ".dot",
    ".dotfile",
    "dist/with space",
    "case/UPPER.JS",
    "CASE/lower.js",
    "dist/\u00E9.js",
    "dist/..dots",
    "..dots",
    // `**`
    "dist/**",
    "./dist/**",
    "dist//**",
    "dist/**/**",
    "dist/**/**/*.js",
    "packages/p1/dist/**",
    "packages/*/dist/**",
    "packages/**",
    "**",
    "**/*",
    "**/*.js",
    "**/dist/**",
    "**/dist/*.js",
    "**/x.js",
    "**/.*",
    "**/.d/**",
    "dist/**/*",
    "dist/**/*.js",
    "dist/**/.*",
    "dist/**/*.ts",
    "dist/**/deep/**",
    "dist/**/deep/*.ts",
    "dist/**/g.ts",
    "dist/**/deeper/**",
    "dist/sub/**",
    "dist/empty/**",
    "missing/**",
    "a/**/e.js",
    "a/**/c/**/e.js",
    "a/**/*.js",
    "**/a/**/*.js",
    "a/b/**",
    "a/b/**/f.js",
    "a/**/**/e.js",
    // dots
    "dist/.*",
    "dist/.d/**",
    "dist/.d/*",
    "dist/.*/*",
    "dist/*.js",
    "dist/*",
    "dist/.h",
    "dist/..*",
    "dist/*dots",
    ".*",
    ".*/*",
    ".dot/*",
    ".dot/**",
    "**/.dot/**",
    // `*`
    "dist/*.js",
    "dist/a*.js",
    "dist/a*",
    "dist/*a*",
    "dist/*.*.js",
    "dist/*.d.ts",
    "dist/*.min.js",
    "dist/**.js",
    "dist/***.js",
    "dist/*.js.map",
    "dist/a*b*.js",
    "dist/*.",
    "dist/*.*",
    "dist/*.**",
    // `?`
    "dist/?.js",
    "dist/??.js",
    "dist/???.js",
    "dist/?",
    "dist/a?.js",
    "dist/?b.js",
    "dist/?.ts",
    "dist/??",
    "dist/\u{1F600}.js",
    "dist/?.js.map",
    "dist/????.js",
    // classes
    "dist/[ab].js",
    "dist/[a-b].js",
    "dist/[a-c]*.js",
    "dist/[!a].js",
    "dist/[^a].js",
    "dist/[!a-b]*.js",
    "dist/a[0-9].js",
    "dist/[a-z][0-9].js",
    "dist/[a].js",
    "dist/[a-a].js",
    "dist/[ab][bc].js",
    "dist/[.]h",
    "dist/[.]*",
    "dist/[x].js",
    "dist/[!x].js",
    "dist/*[0-9].js",
    "[bracket]/f.js",
    // braces
    "dist/a,b}",
    "dist/[\u00E9].js",
    "dist/{a,b}.js",
    "dist/{a,ab,abc}.js",
    "dist/{a,b}.*",
    "dist/{a,b}*",
    "dist/*.{js,ts}",
    "dist/*.{js,ts,map}",
    "dist/**/*.{js,ts}",
    "dist/{sub,empty}/**",
    "dist/{sub/deep,empty}/**",
    "dist/{sub,.d}/**",
    "dist/{.h,.d}",
    "{dist,build}/**",
    "{dist,build}/*.js",
    "{dist,build}/**/*.js",
    "{packages/p1,packages/p2}/dist/**",
    "packages/{p1,p2}/dist/**",
    "packages/{p1,p2,p3}/{dist,lib}/**",
    "packages/p{1,2}/dist/*.js",
    "pkg-{a,b}/dist/*.js",
    "dist/{a,b}/**",
    "dist/{*,a}.js",
    "{*,a}/h.js",
    "{*,a}/**/*.js",
    "a/{b,c}/**",
    "a/{b/c,b}/**",
    "dist/{a,a}.js",
    "dist/{a,b}{.js,.ts}",
    "dist/{a,b}{.js,.ts}{x,y}",
    "dist/[ab].{js,ts}",
    "dist/{[ab],x}.js",
    "dist/{a?,b?}.js",
    "dist/{x,y}.{d,min}.{js,ts}",
    "{a,b,c}/*",
    "dist/{ab,a}c.js",
    "dist/{\u00E9,\u65E5\u672C}.js",
    "dist/{[x],a}.js",
    // links
    "dist/ld/**",
    "dist/ld/*.js",
    "dist/ld/*",
    "dist/ld/inner/**",
    "dist/l*",
    "dist/l*/**",
    "dist/lsub/**",
    "dist/lsub/*.js",
    "dist/lsub/**/*.ts",
    "dist/*/*.js",
    "dist/*/**",
    "dist/*/*/*.ts",
    "out/**",
    "out/*.js",
    "out/**/*.js",
    "out/sub/**",
    "out/*",
    "o*/**",
    "dist/up/**",
    "dist/up/*",
    "dist/self/**",
    "dist/self/*.js",
    "dist/**/up/**",
    "dist/**/self/*",
    "dist/up/dist/*.js",
    "dist/self/self/*.js",
    "**/ld/**",
    "**/linked/**",
    "dist/br*",
    "dist/*.js/**",
    // case
    "case/*.js",
    "case/*.JS",
    "case/*.Js",
    "case/[a-z]*.js",
    "case/[A-Z]*.JS",
    "case/?????.js",
    "case/**/*.js",
    "case/**/*.JS",
    "case/UPPER*",
    "case/u*",
    "case/M*",
    "case/m*",
    "case/*",
    "case/**",
    "CASE/**",
    "Case/*.js",
    "*.TXT",
    "R*.*",
    "r*.*",
    "root*",
    "ROOT*",
    // several at once
    "packages/p1/dist/**",
    // a backslash in a listed name, a class that reads as one character beside a plain ending
    "dist/*.js",
    "dist/*",
    "gen/*",
    "gen/*.js",
    "dist/**/*.js",
    "fold/*.k",
    "fold/*.[k]",
    "fold/*.K",
    "fold/*.[K]",
    "fold/?.k",
    "fold/?.[k]",
    "fold/*[.]k",
];

/** Forms that must stay on Node. */
const refused: string[] = [
    "/abs/dist",
    "/abs/dist/**",
    "../outside",
    "../outside/**",
    "dist/../dist",
    "dist/../dist/**",
    "dist/**/..",
    "dist/*/..",
    "**/..",
    "C:/dist",
    String.raw`C:\dist`,
    String.raw`dist\a.js`,
    String.raw`dist\**`,
    String.raw`dist/\[x\].js`,
    String.raw`dist/*\.js`,
    String.raw`dist/a\*`,
    "dist/*/",
    "dist/**/",
    "dist/sub/**/",
    "dist/{a,b}/",
    "/dist/**",
    "dist/./**",
    "dist/**/./*.js",
    "dist/./*.js",
    "dist/{a}.js",
    "dist/{a,{b,c}}.js",
    "dist/{{x}.js",
    "dist/{a,}.js",
    "dist/{,a}.js",
    "dist/{a,b",
    "dist/{a,b}}",
    "dist/}{a,b}",
    "dist/{}",
    "dist/{1..3}.js",
    "dist/{a..c}.js",
    "dist/{a,1..3}.js",
    // A `$` before a brace group is not expanded by `brace-expansion`.
    ["dist/$", "{a,b}.js"].join(""),
    ["dist/{a,b}$", "{c,d}"].join(""),
    "dist/+(a|b).js*",
    "dist/@(a|b).js*",
    "dist/!(a).js*",
    "dist/*(a)",
    "dist/?(a)*",
    "dist/(a)*",
    "dist/*(",
    "dist/*)",
    "dist/[[:alpha:]]*",
    "dist/[[:digit:]]",
    "dist/[a",
    "dist/[a-",
    "dist/[]a]",
    "dist/[!]a]",
    "dist/[a-]",
    "dist/[-a]",
    "dist/[a-c-e]",
    "dist/[z-a]",
    String.raw`dist/[a\]]`,
    "dist/[[]x]*",
    "[[]bracket]/f.js",
    "dist/[\u{1F600}]*",
    "dist/[a-\u{1F600}]*",
    // A class that reads as a path part `minimatch` removes or splits is not a name.
    "dist/[.]/a.js",
    "[.]/dist/a.js",
    "dist/[.][.]/a.js",
    "dist/a[/]b",
];

/**
 * Wildcards and classes with a letter beyond ASCII. Where the platform matches case-insensitively (macOS, Windows) the
 * engine folds case by Unicode rules the native matcher does not carry over, so there they stay on Node; elsewhere they
 * are answered.
 */
const unicodeWildcards: string[] = [
    "dist/\u00E9*",
    "dist/*\u00E9.js",
    "dist/\u65E5*",
    "dist/[\u00E9\u65E5].js",
    "dist/[\u65E5\u672C].js",
    "dist/?\u672C.js",
    "dist/\u65E5?.js",
    // An astral letter in a segment with a wildcard: a literal code unit pair for the matcher, so it is answered
    // wherever the platform does not fold case.
    "dist/\u{1F600}*",
    "dist/*\u{1F600}.js",
    "dist/?.js/\u{1F600}*",
];
const foldsCase = process.platform === "darwin" || process.platform === "win32";

/** Forms made only of names (a literal path to keep whole, or nothing). */
const isLiteral = (pattern: string): boolean => !/[*?[\]{}]/.test(pattern);

/** What a single declared output resolves to under Node, through the same function the cache uses. */
const nodeAnswer = async (root: string, outputs: string[]): Promise<string[]> => resolveOutputs(root, outputs);

const difference = (label: string, expected: unknown, actual: unknown): string => `${label}\n  node:   ${JSON.stringify(expected)}\n  native: ${JSON.stringify(actual)}`;

describe.skipIf(isWindows)("the native output resolver against resolveOutputs", () => {
    const root = workspace(treeEntries);

    it("answers every form of the table and refuses every form kept on Node", () => {
        for (const pattern of answered) {
            expect(nativeRunOutputsForm([pattern]).supported, pattern).toBe(true);
        }

        for (const pattern of refused) {
            expect(nativeRunOutputsForm([pattern]).supported, pattern).toBe(false);
            expect(nativeRunResolveOutputs(root, [pattern]), pattern).toBeNull();
        }
    });

    it("answers a wildcard with a non-ASCII letter only where the platform matches case-sensitively", async () => {
        expect.hasAssertions();

        for (const pattern of unicodeWildcards) {
            expect(nativeRunOutputsForm([pattern]).supported, pattern).toBe(!foldsCase);
        }

        if (!foldsCase && proven) {
            const answers = await Promise.all(unicodeWildcards.map(async (pattern) => [pattern, await nodeAnswer(root, [pattern])] as const));

            for (const [pattern, expected] of answers) {
                expect(nativeRunResolveOutputs(root, [pattern]), pattern).toStrictEqual(expected);
            }
        }
    });

    it("reports whether a form needs a Node whose fs.glob it follows", () => {
        for (const pattern of answered) {
            expect(nativeRunOutputsForm([pattern]).hasGlob, pattern).toBe(!isLiteral(pattern));
        }

        expect(nativeRunOutputsForm(["dist", "dist/**"])).toEqual({ hasGlob: true, supported: true });
        expect(nativeRunOutputsForm(["dist", "/abs"]).supported).toBe(false);
    });

    it("lists the Node versions it follows", () => {
        for (const version of ["v24.22.0", "v24.22.1", "v24.30.0", "v26.12.0", "v26.20.1"]) {
            expect(nativeRunGlobNodeProven(version), version).toBe(true);
        }

        for (const version of ["v22.14.0", "v22.23.4", "v23.11.1", "v24.16.0", "v24.19.0", "v24.21.0", "v25.1.0", "v26.11.0", "v27.0.0", "v24.22.1-pre", "24.22.1"]) {
            expect(nativeRunGlobNodeProven(version), version).toBe(false);
        }
    });

    it("resolves each answered form to the paths Node does, one at a time", async () => {
        expect.hasAssertions();

        const compared = answered.filter((pattern) => isLiteral(pattern) || proven || report);
        const results = await Promise.all(
            compared.map(async (pattern): Promise<string | undefined> => {
                try {
                    const expected = await nodeAnswer(root, [pattern]);
                    const actual = nativeRunResolveOutputs(root, [pattern]);

                    return JSON.stringify(actual) === JSON.stringify(expected) ? undefined : difference(pattern, expected, actual);
                } catch (error) {
                    // `fs.glob` of an old Node throws on a walk that meets a link; the native walk has no such failure.
                    return `${pattern}\n  node threw: ${(error as Error).message}`;
                }
            }),
        );
        const differences = results.filter((result): result is string => result !== undefined);

        if (report) {
            // eslint-disable-next-line no-console
            console.log(`node ${process.version} (proven: ${String(proven)}): ${differences.length} of ${answered.length} differ\n${differences.join("\n")}`);
        } else {
            expect(differences).toStrictEqual([]);
        }
    });

    it("resolves several outputs together to the union Node lists", async () => {
        expect.hasAssertions();

        const groups = [
            ["dist/**", "build/**"],
            ["dist/*.js", "dist/**/*.ts", "packages/*/dist/**"],
            ["dist", "dist/sub", "dist/sub/deep/e.js"],
            ["dist", "./dist/", "dist//", "dist/**"],
            ["packages/p1/dist/**", "packages/p2/dist/**", "root.js", "missing"],
            ["{dist,build}/**", "dist/*.{js,ts}"],
            ["case/*.js", "CASE/*.JS", "case/**/*.js"],
            [".", "dist/a.js"],
            ["dist/l.js", "dist/ld", "dist/br.js", "out/a.js"],
            ["gen/*", "dist/*.js"],
        ].filter((outputs) => outputs.every((output) => isLiteral(output)) || proven || report);
        const results = await Promise.all(
            groups.map(async (outputs) => {
                return { actual: nativeRunResolveOutputs(root, outputs), expected: await nodeAnswer(root, outputs), label: outputs.join(" + ") };
            }),
        );
        const differences = results.filter(({ actual, expected }) => JSON.stringify(actual) !== JSON.stringify(expected)).map(({ actual, expected, label }) => difference(label, expected, actual));

        if (report) {
            // eslint-disable-next-line no-console
            console.log(differences.join("\n"));
        } else {
            expect(differences).toStrictEqual([]);
        }
    });

    it("sorts the way Array#sort does for strings: by UTF-16 code unit", async () => {
        expect.hasAssertions();

        // U+FF5E sorts after the surrogate pair of U+1F600 by code unit and before it by code point.
        const sorted = workspace(["z.txt", "\u{1F600}.txt", `${String.fromCodePoint(0xff_5e)}.txt`, "B.txt", "a.txt", "\u00E9.txt", "e.txt", "10.txt", "9.txt"]);

        expect(nativeRunResolveOutputs(sorted, ["*.txt"])).toStrictEqual(await nodeAnswer(sorted, ["*.txt"]));
        expect(nativeRunResolveOutputs(sorted, ["**/*.txt", "*.txt"])).toStrictEqual(await nodeAnswer(sorted, ["**/*.txt", "*.txt"]));
    });

    it("walks a link as the first segment and a link cycle the way Node does", async () => {
        expect.hasAssertions();

        const links = workspace(["real/a.js", "real/sub/b.js", "real/.hidden/c.js", "out -> real", "real/loop -> .", "real/up -> ..", "other/x.js"]);
        const patterns = ["out/**", "out/*.js", "out/**/*.js", "out/sub/*", "out/.hidden/**", "real/**", "real/**/*", "real/loop/**", "real/up/other/**", "**/b.js", "out/loop/a.js", "*/a.js"].filter(
            (pattern) => isLiteral(pattern) || proven || report,
        );
        const results = await Promise.all(patterns.map(async (pattern) => { return { actual: nativeRunResolveOutputs(links, [pattern]), expected: await nodeAnswer(links, [pattern]), pattern }; }));
        const differences = results.filter(({ actual, expected }) => JSON.stringify(actual) !== JSON.stringify(expected)).map(({ actual, expected, pattern }) => difference(pattern, expected, actual));

        if (report) {
            // eslint-disable-next-line no-console
            console.log(differences.join("\n"));
        } else {
            expect(differences).toStrictEqual([]);
        }
    });

    it("resolves nothing from a workspace root that has no such directory", async () => {
        expect.hasAssertions();

        const empty = workspace([]);
        const patterns = ["dist", "dist/**", "**", "*", "{a,b}/**", "."];
        const answers = await Promise.all(patterns.map(async (pattern) => [pattern, await nodeAnswer(empty, [pattern])] as const));

        for (const [pattern, expected] of answers) {
            expect(nativeRunResolveOutputs(empty, [pattern]), pattern).toStrictEqual(expected);
        }
    });
});
