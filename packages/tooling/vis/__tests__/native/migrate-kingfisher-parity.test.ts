import { existsSync } from "node:fs";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS, DELEGATED_COLOUR_ENVIRONMENTS } from "./colour-environments";
import { fixture, isRoot, rawManifest, ToolSuite, unlock, VIS_CONFIG_MODULE, workspace } from "./migrate-tool-parity-harness";
import type { Files } from "./workspace-parity-harness";
import { binary, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis migrate kingfisher` exists twice: the Node handler (`src/commands/migrate/kingfisher.ts`) and the native one
 * (`native/cli/src/migrate/kingfisher.rs`), the dry run and the apply together. The flow keeps a Kingfisher rules file and threads
 * it through the rewritten commands, converts a Kingfisher baseline into placeholder findings in `.secrets-baseline.json`,
 * rewrites the `kingfisher` invocations of the scripts and of three hooks into `vis secrets`, and drops the Kingfisher packages. It
 * reads the baseline line by line with regular expressions, not as YAML, and the native side reproduces those expressions by hand:
 * the suite proves it on hand-written cases that pin each quirk, and on generated baselines that run the same noisy lines through
 * both. It prints through the plain `console` of the cerebro toolbox. Every run compares the output, the exit status, every file with
 * its bytes and its mode, and the directories. What the native side cannot prove it reads the same way is handed to Node before
 * anything is written.
 */

const suite = new ToolSuite("kingfisher");
const { expectDelegation, expectParity } = { expectDelegation: suite.expectDelegation.bind(suite), expectParity: suite.expectParity.bind(suite) };

const APPLY = ["--yes"];
const DRY = ["--dry-run"];

/** The shapes of a run that every case is checked in: the dry run, and the apply with and without `--yes`. */
const RUNS: [string[]][] = [[DRY], [APPLY], [[]]];

const BASELINES = ["kingfisher-baseline.yaml", ".kingfisher-baseline.yaml", "kingfisher-baseline.yml", ".kingfisher-baseline.yml"];
const RULES = ["kingfisher-rules.yml", "kingfisher-rules.yaml", ".kingfisher-rules.yml", ".kingfisher-rules.yaml"];

/** One complete record in the shape Kingfisher writes. */
const record = (filepath: string, fingerprint: string, linenum: number | string): string => `    - filepath: ${filepath}\n      fingerprint: ${fingerprint}\n      linenum: ${linenum}\n`;

const baselineOf = (...records: string[]): string => `ExactFindings:\n  matches:\n${records.join("")}`;

/** A hook file with the standard shebang. */
const hook = (body: string): string => `#!/bin/sh\n${body}`;

/** A small seeded generator (a linear congruential one, whose products stay below 2^53), so a failing baseline can be reproduced from its seed. */
const generator = (seed: number): (() => number) => {
    let state = seed;

    return () => {
        state = (state * 1_664_525 + 1_013_904_223) % 4_294_967_296;

        return state / 4_294_967_296;
    };
};

/**
 * A baseline of about `blocks` blocks of records and noise: keys in any order and spelling, separators with and without whitespace,
 * quotes, comments, repeated keys, keys inside other text, dashes alone, tabs, and a mix of Unix and Windows line endings. Most blocks are
 * three lines that make a complete record, so that the converted file says something about how the fields are read. Everything is ASCII, and
 * no carriage return comes without its line feed, which are the texts the native side answers.
 */
const generatedBaseline = (seed: number, blocks: number): string => {
    const next = generator(seed);
    const pick = <T>(items: ReadonlyArray<T>): T => items[Math.floor(next() * items.length)] as T;
    const indent = (): string => pick(["", "  ", "    ", "      ", "\t", " \t", "  \u000B"]);
    const colon = (): string => pick([": ", ": ", ": ", ":", " : ", ":\t", ":  ", " :", ": \t ", ":\u000C"]);
    const word = (): string => pick(["a.ts", "src/b.ts", "x y", "q\"r", "it's", "#frag", "a#b", "0007", "007", "12", "deadbeef", "A_b-c", "a:b", "key: value", "filepath: inner", "linenum: 9", "fingerprint: z", "tab\there"]);
    const value = (): string => {
        const text = word();

        return pick([text, text, text, `"${text}"`, `'${text}'`, `"${text}`, `${text}'`, "", " ", "  ", "\t", `${text}  `, `${text} # c`, '""', "''", '"', "'"]);
    };
    const digits = (): string => pick(["12", "12", "007", "5 # n", "x", "", " 3", "3x", "'4'", "99999999999999", "0", "123456789012345"]);
    const noise = (): string =>
        pick([
            "",
            "   ",
            "-",
            "- ",
            "  -",
            "  - \t",
            "---",
            "ExactFindings:",
            "  matches:",
            "# a comment line",
            `${indent()}see filepath: ${word()}`,
            `${indent()}note about linenum: 5`,
            `${indent()}filepath ${word()}`,
            `${indent()}filepath:`,
            `${indent()}fingerprint:`,
            `${indent()}linenum:`,
            `${indent()}linenum : \t8`,
            `${indent()}- filepath: ${word()} fingerprint: ${word()}`,
            `${indent()}filepath: a linenum: 2`,
            `${indent()}lastupdated: 2025-01-01T00:00:00Z`,
            `${indent()}${pick(["xfilepath", "fingerprintx", "filepaths", "linenumber", "other"])}${colon()}${value()}`,
        ]);
    const start = (): string => `${indent()}${pick(["- ", "- ", "- ", "-  ", "", "-"])}filepath${colon()}${value()}`;
    const fields = (): string[] => {
        const lines = [`${indent()}fingerprint${colon()}${value()}`, `${indent()}linenum${colon()}${digits()}`];

        return next() < 0.3 ? lines.toReversed() : lines;
    };

    const out: string[] = [];

    for (let block = 0; block < blocks; block += 1) {
        const roll = next();

        if (roll < 0.7) {
            out.push(start(), ...fields());
        } else if (roll < 0.8) {
            out.push(...fields(), start());
        } else {
            out.push(noise());
        }
    }

    return `${out.map((line) => `${line}${next() < 0.15 ? "\r\n" : "\n"}`).join("")}${next() < 0.5 ? "" : "- filepath: last.ts\n  fingerprint: ff\n  linenum: 1"}`;
};

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis migrate kingfisher: native vs Node", () => {
    beforeAll(() => {
        suite.harness.setup("vis-migrate-kingfisher-parity-");
    });

    afterAll(() => {
        unlock();
        suite.harness.teardown();
    });

    describe("a workspace with nothing to migrate", () => {
        it.each(RUNS)("says so and writes nothing (%j)", (args: string[]) => {
            expect.hasAssertions();

            const result = expectParity(workspace(), args);

            expect(result.stdout).toContain("No Kingfisher artifacts found");
            expect(Object.keys(result.modes).filter((name) => name.endsWith(".bak"))).toStrictEqual([]);
        });

        it("accepts a workspace with no package.json at all", () => {
            expect.hasAssertions();

            expectParity({ "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n' }, APPLY);
        });

        it("accepts both spellings of the confirmation flag and either order", () => {
            expect.hasAssertions();

            for (const args of [["-y"], ["--yes", "--dry-run"], ["--dry-run", "-y"]]) {
                expectParity(workspace({ "kingfisher-rules.yml": "" }), args);
            }
        });
    });

    describe("what counts as an artifact", () => {
        it.each(BASELINES)("takes %s for an artifact", (name: string) => {
            expect.hasAssertions();

            for (const args of RUNS) {
                expectParity(workspace({ [name]: baselineOf(record("a.ts", "abc", 3)) }), args[0]);
            }
        });

        it.each(RULES)("keeps %s and threads it through the scripts and the hooks", (name: string) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".husky/pre-commit": hook("kingfisher scan --staged\n"), [name]: "rules: []\n" }, { scripts: { scan: "kingfisher scan ." } }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.stdout).toContain(`Found custom Kingfisher ruleset at ${name}`);
            expect(result.stdout).toContain(`vis secrets --rules-config ${name}`);
        });

        it("takes the first baseline and the first rules file that exist", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".kingfisher-baseline.yml": baselineOf(record("b.ts", "b", 2)), ".kingfisher-rules.yaml": "x", "kingfisher-baseline.yaml": baselineOf(record("a.ts", "a", 1)), "kingfisher-rules.yml": "x" }), APPLY);
        });

        it.each([
            ["a script", { scripts: { scan: "kingfisher scan ." } }],
            ["a devDependency name in the file", { devDependencies: { kingfisher: "1" } }],
            ["a description that names the tool", { description: "scans with kingfisher" }],
            ["a key that names the tool", { "kingfisher-config": {} }],
        ])("takes %s in package.json for an artifact", (_label: string, manifest: Record<string, unknown>) => {
            expect.hasAssertions();

            for (const args of RUNS) {
                expectParity(workspace({}, manifest), args[0]);
            }
        });

        it("takes a hook that names the tool for an artifact", () => {
            expect.hasAssertions();

            for (const name of [".husky/pre-commit", ".vis/hooks/pre-commit", ".git/hooks/pre-commit"]) {
                expectParity(workspace({ [name]: hook("kingfisher scan\n") }), APPLY, { modes: { [name]: 0o755 } });
            }
        });

        it("finds no artifact in a word that only resembles the tool", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, { scripts: { a: "kingfishers", b: "xkingfisher", c: "_kingfisher", d: "kingfisher2" } }), APPLY);

            expect(result.stdout).toContain("No Kingfisher artifacts found");
        });

        it("finds no artifact in a package.json that spells the tool with an escape, because the detection reads the raw text", () => {
            expect.hasAssertions();

            const result = expectParity(rawManifest('{"scripts":{"a":"\\u006bingfisher scan"}}\n'), APPLY);

            expect(result.stdout).toContain("No Kingfisher artifacts found");
        });

        it("reads a hook and a package.json that cannot be read as no mention, as Node does", () => {
            expect.hasAssertions();

            // A directory where the hook goes, and a hook that is not text: the detection only asks whether the file names the tool.
            expectParity(workspace({ ".husky/pre-commit/x": "", ".vis/hooks/pre-commit": Buffer.from([0xff, 0xfe, 0x00]) }), APPLY);
        });

        it("names the tool in a hook that is not UTF-8 text, which the detection counts and the rewrite hands over", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".husky/pre-commit": Buffer.from([0x6b, 0x69, 0x6e, 0x67, 0x66, 0x69, 0x73, 0x68, 0x65, 0x72, 0x20, 0xff, 0x0a]) }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });
        });
    });

    describe("the baseline", () => {
        it.each(RUNS)("converts a baseline in the shape Kingfisher writes (%j)", (args: string[]) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ "kingfisher-baseline.yaml": fixture("kingfisher-baseline.yaml.txt") }), args);

            expect(result.stdout).toContain("3 placeholder finding(s)");
        });

        it("indents the baseline with .editorconfig, and with four spaces otherwise", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".editorconfig": "root = true\n[*]\nindent_style = tab\n", "kingfisher-baseline.yaml": baselineOf(record("a", "b", 1)) }), APPLY);
            expectParity(workspace({ ".editorconfig": "root = true\n[*]\nindent_size = 2\n", "kingfisher-baseline.yaml": baselineOf(record("a", "b", 1)) }), APPLY);
            expectParity(workspace({ "kingfisher-baseline.yaml": baselineOf(record("a", "b", 1)) }), APPLY);
            expectParity(workspace({ ".editorconfig": "root = true\n[*]\nindent_style = tab\n", "kingfisher-baseline.yaml": baselineOf(record("a", "b", 1)), "vis.config.ts": "export default { editorconfig: false };\n" }), APPLY);
        });

        it("writes the baseline with the default mode and keeps the mode of the original in the backup", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ "kingfisher-baseline.yaml": baselineOf(record("a", "b", 1)) }), APPLY, { modes: { "kingfisher-baseline.yaml": 0o600 } });

            expect(result.modes[".secrets-baseline.json"]).toBe(0o644);
            expect(result.modes["kingfisher-baseline.yaml.bak"]).toBe(0o600);
            expect(result.modes["kingfisher-baseline.yaml"]).toBe(0o600);
        });

        it("leaves an existing .secrets-baseline.json alone and says so", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".secrets-baseline.json": "[]\n", "kingfisher-baseline.yaml": baselineOf(record("a", "b", 1)) }), APPLY);

            expect(result.stderr).toContain(".secrets-baseline.json already exists");
            expect(Object.keys(result.modes)).not.toContain("kingfisher-baseline.yaml.bak");
        });

        it("replaces a dangling link where the baseline goes, as Node does", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".secrets-baseline.json": { link: "missing.json" }, "kingfisher-baseline.yaml": baselineOf(record("a", "b", 1)) }), APPLY);
        });

        it.each([
            ["an empty file", ""],
            ["a file with no record", "ExactFindings:\n  matches: []\n"],
            ["a record with no linenum", "- filepath: a\n  fingerprint: b\n"],
            ["a record with no fingerprint", "- filepath: a\n  linenum: 1\n"],
            ["a record with no filepath", "- fingerprint: b\n  linenum: 1\n"],
            ["a record whose filepath is only a quote", '- filepath: "\n  fingerprint: b\n  linenum: 1\n'],
            ["a record whose fingerprint is empty", '- filepath: a\n  fingerprint: ""\n  linenum: 1\n'],
        ])("warns that it holds no recognisable records: %s", (_label: string, text: string) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ "kingfisher-baseline.yaml": text }), APPLY);

            expect(result.stderr).toContain("contained no recognisable records");
            expect(Object.keys(result.modes)).not.toContain(".secrets-baseline.json");
        });

        it("says nothing about an existing target when the baseline has no record, but about the records first", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".secrets-baseline.json": "[]", "kingfisher-baseline.yaml": "x: 1\n" }), APPLY);

            expect(result.stderr).toContain("contained no recognisable records");
            expect(result.stderr).not.toContain("already exists");
        });
    });

    describe("how the lines are read", () => {
        const converted = (text: string, args: string[] = APPLY): string => expectParity(workspace({ "kingfisher-baseline.yaml": text }), args).stdout;

        it.each([
            ["values with whitespace around them", "- filepath:   a.ts   \n  fingerprint:\tb\t\n  linenum:   4  \n"],
            ["double and single quotes", "- filepath: \"a.ts\"\n  fingerprint: 'b'\n  linenum: 4\n"],
            ["a quote on one side only", "- filepath: \"a.ts\n  fingerprint: b'\n  linenum: 4\n"],
            ["doubled quotes", "- filepath: \"\"a\"\"\n  fingerprint: ''b''\n  linenum: 4\n"],
            ["comments after a value, and a hash inside a value", "- filepath: a#b.ts # moved\n  fingerprint: b # c\n  linenum: 4 # d\n"],
            ["a comment line between the fields", "- filepath: a\n# note\n  fingerprint: b\n  # note\n  linenum: 4\n"],
            ["the fields in another order", "- filepath: a\n  linenum: 4\n  fingerprint: b\n"],
            ["the record start on its own line", "-\n  filepath: a\n  fingerprint: b\n  linenum: 4\n"],
            ["a dash with trailing whitespace as the record start", "- \t\n  filepath: a\n  fingerprint: b\n  linenum: 4\n-  \n  filepath: c\n  fingerprint: d\n  linenum: 5\n"],
            ["fields with no dash at all", "filepath: a\nfingerprint: b\nlinenum: 4\n"],
            ["two records after one another", "- filepath: a\n  fingerprint: b\n  linenum: 1\n- filepath: c\n  fingerprint: d\n  linenum: 2\n"],
            ["a field repeated, where the last wins", "- filepath: a\n  filepath: z\n  fingerprint: b\n  fingerprint: y\n  linenum: 1\n  linenum: 9\n"],
            ["a key inside another text", "  note: see filepath: x.ts\n  fingerprint: b\n  linenum: 4\n"],
            ["a key that appears without a colon before it appears with one", "- note: filepath is below; filepath: a\n  fingerprint: b\n  linenum: 4\n"],
            ["a fingerprint key that appears without a colon first", "- filepath: a\n  fingerprint is next fingerprint: b\n  linenum: 4\n"],
            ["a linenum key that appears without a colon first", "- filepath: a\n  fingerprint: b\n  note linenum is 3 and linenum: 4\n"],
            ["a key as the end of another word", "- filepath: a\n  myfingerprint: b\n  linenum: 4\n"],
            ["a colon with whitespace on either side", "- filepath : a\n  fingerprint\t: b\n  linenum  :  4\n"],
            ["two keys on one line, where the first field takes the whole line", "- filepath: a fingerprint: b linenum: 4\n  fingerprint: c\n  linenum: 5\n"],
            ["a value that is only whitespace, which is its last character", "- filepath:  \n  fingerprint: b\n  linenum: 4\n"],
            ["a value that is one space", "- filepath: \n  fingerprint: b\n  linenum: 4\n"],
            ["a value that is only a tab", "- filepath:\t\n  fingerprint: b\n  linenum: 4\n"],
            ["a key with nothing after the colon", "- filepath:\n  fingerprint: b\n  linenum: 4\n"],
            ["a key with nothing after the colon, and the key again on the line", "- filepath:\n  filepath: a filepath: b\n  fingerprint: c\n  linenum: 4\n"],
            ["a line number with leading zeros", "- filepath: a\n  fingerprint: b\n  linenum: 0007\n"],
            ["a line number of zero", "- filepath: a\n  fingerprint: b\n  linenum: 0\n"],
            ["a line number of fifteen digits", "- filepath: a\n  fingerprint: b\n  linenum: 123456789012345\n"],
            ["a line number with text after it", "- filepath: a\n  fingerprint: b\n  linenum: 12abc\n"],
            ["a line number that is not one, then one", "- filepath: a\n  fingerprint: b\n  linenum: x\n  linenum: 9\n"],
            ["a line number with no whitespace", "- filepath: a\n  fingerprint: b\n  linenum:7\n"],
            ["a line number a field after the colon", "- filepath: a\n  fingerprint: b\n  linenum: -4\n"],
            ["Windows line endings", "- filepath: a\r\n  fingerprint: b\r\n  linenum: 4\r\n"],
            ["Windows line endings and no final newline", "- filepath: a\r\n  fingerprint: b\r\n  linenum: 4"],
            ["no final newline", "- filepath: a\n  fingerprint: b\n  linenum: 4"],
            ["a form feed and a vertical tab as whitespace", "- filepath:\u000Ca\n  fingerprint:\u000Bb\n  linenum:\u000C4\n"],
            ["a NUL byte in a value", "- filepath: a\u0000b\n  fingerprint: b\n  linenum: 4\n"],
            ["an incomplete record in front of a complete one", "- filepath: a\n  fingerprint: b\n- filepath: c\n  fingerprint: d\n  linenum: 5\n"],
            ["a line that starts a record only with a dash and filepath", "  -   filepath   :   a\n  fingerprint: b\n  linenum: 4\n"],
            ["a nested dash that is no record start", "- - filepath: a\n  fingerprint: b\n  linenum: 4\n"],
        ])("reads %s as Node does", (_label: string, text: string) => {
            expect.hasAssertions();

            // The same text is checked as a dry run and as an apply: the count and the converted file must match Node's.
            converted(text, DRY);
            converted(text);
        });

        it.each(Array.from({ length: 14 }, (_, index) => [index + 1]))("reads a generated baseline of noisy lines the way Node does (seed %i)", (seed: number) => {
            expect.hasAssertions();

            const text = generatedBaseline(seed, 120);

            // A generated baseline must hold records, or the run says nothing about how the fields are read.
            expect(converted(text)).toContain("placeholder finding(s)");
        });
    });

    describe("the scripts", () => {
        it.each(RUNS)("rewrites every invocation of the tool and removes its packages (%j)", (args: string[]) => {
            expect.hasAssertions();

            const result = expectParity(
                workspace(
                    { "kingfisher-rules.yml": "x" },
                    {
                        devDependencies: { "@mongodb/kingfisher": "1", kingfisher: "1", "kingfisher-scanner": "1", oxlint: "1" },
                        scripts: { a: "kingfisher scan .", b: "kingfisher validate .", build: "tsc", c: "kingfisher" },
                    },
                ),
                args,
            );

            expect(result.stdout.includes("[dry-run] Would update <ROOT>/package.json")).toBe(args.includes("--dry-run"));
        });

        it.each([
            ["scan", "kingfisher scan ."],
            ["validate", "kingfisher validate ."],
            ["rules", "kingfisher rules list"],
            ["update", "kingfisher update"],
            ["manage-baseline", "kingfisher manage-baseline --baseline-file b.yaml"],
            ["report", "kingfisher report ."],
            ["github", "kingfisher github --org x"],
            ["gitlab", "kingfisher gitlab --group x"],
            ["bitbucket", "kingfisher bitbucket x"],
            ["a flag that names validate", "kingfisher scan --validate ."],
            ["validate in a later argument", "kingfisher scan . --only-valid --validate-all"],
            ["validate in the path", "kingfisher scan ./validate/"],
            ["a chained command after validate", "kingfisher scan . && echo validate"],
            ["a subcommand that is longer", "kingfisher scanner ."],
            ["a subcommand that is shorter", "kingfisher sca ."],
            ["a tab before the subcommand", "kingfisher\tscan ."],
            ["a newline before the subcommand", "kingfisher\nscan x"],
            ["twice", "kingfisher scan . && kingfisher validate ."],
            ["a package name", "pnpm dlx kingfisher-scanner scan"],
            ["a path", "./bin/kingfisher scan"],
            ["an environment prefix", "KF=1 kingfisher scan ."],
            ["the word alone", "kingfisher"],
            ["trailing whitespace", "kingfisher scan  \t"],
            ["leading whitespace", "  kingfisher scan"],
            ["a carriage return", "kingfisher scan .\r\necho"],
            ["a dollar sign in an argument", "kingfisher scan --path $DIR"],
        ])("rewrites a script that runs it with %s", (_label: string, script: string) => {
            expect.hasAssertions();

            const result = expectParity(workspace({}, { scripts: { scan: script } }), APPLY);

            expect(result.stdout).toContain("-> ");
        });

        it.each([["with a validate subcommand and without rules"], ["with rules"]])("adds --validate to a validate command only in scripts, %s", (label: string) => {
            expect.hasAssertions();

            const files: Files = label.endsWith("with rules") ? { "kingfisher-rules.yaml": "x" } : {};
            const result = expectParity(workspace({ ...files, ".husky/pre-commit": hook("kingfisher validate .\n") }, { scripts: { v: "kingfisher validate ." } }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.stdout).toContain("--validate");
        });

        it.each([["after an underscore", "_kingfisher scan"], ["followed by a digit", "kingfisher2"], ["as part of a word", "xkingfisher scan"], ["with the word in capitals", "KINGFISHER scan"], ["followed by an s", "kingfishers scan"]])(
            "leaves a script that runs it %s",
            (_label: string, script: string) => {
                expect.hasAssertions();

                const result = expectParity(workspace({ "kingfisher-rules.yml": "x" }, { scripts: { scan: script } }), APPLY);

                expect(result.stdout).not.toContain("-> ");
            },
        );

        it("skips scripts that are not strings, and falsy scripts or devDependencies", () => {
            expect.hasAssertions();

            expectParity(rawManifest('{"name":"x","scripts":{"a":1,"b":null,"c":["kingfisher"],"d":{"x":"kingfisher"},"e":"kingfisher scan"}}\n'), APPLY);

            for (const value of [null, false, 0, ""]) {
                expectParity(workspace({ "kingfisher-rules.yml": "x" }, { devDependencies: { kingfisher: "1" }, scripts: value }), APPLY);
                expectParity(workspace({ "kingfisher-rules.yml": "x" }, { devDependencies: value, scripts: { a: "kingfisher" } }), APPLY);
            }
        });

        it("removes only the packages on its list, in the order of the list, from devDependencies", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ "kingfisher-rules.yml": "x" }, { dependencies: { kingfisher: "1" }, devDependencies: { "@mongodb/kingfisher": "1", kingfisher: "1", "kingfisher-cli": "1", "kingfisher-scanner": "1" } }), APPLY);

            expect(result.stdout.indexOf("removed devDependency: kingfisher\n")).toBeLessThan(result.stdout.indexOf("removed devDependency: @mongodb/kingfisher"));
            expect(result.stdout.indexOf("removed devDependency: @mongodb/kingfisher")).toBeLessThan(result.stdout.indexOf("removed devDependency: kingfisher-scanner"));
        });

        it("writes nothing to package.json when there is nothing to change", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ "kingfisher-rules.yml": "x" }, { scripts: { build: "tsc" } }), APPLY);

            expect(Object.keys(result.modes)).not.toContain("package.json.bak");
        });
    });

    describe("package.json", () => {
        const scripted = { devDependencies: { kingfisher: "1" }, scripts: { b: "kingfisher scan .", build: "tsc" } };

        it.each([
            ["two spaces", 2],
            ["four spaces", 4],
            ["a tab", "\t"],
            ["three spaces", 3],
            ["twelve spaces", 12],
        ])("keeps the indent of the file (%s)", (_label: string, indent: number | string) => {
            expect.hasAssertions();

            expectParity(rawManifest(`${JSON.stringify({ name: "x", ...scripted }, null, indent)}\n`, { "kingfisher-rules.yml": "x" }), APPLY);
        });

        it("writes a file that had Windows line endings with Unix ones", () => {
            expect.hasAssertions();

            expectParity(rawManifest(JSON.stringify({ name: "x", ...scripted }, null, 2).replaceAll("\n", "\r\n"), { "kingfisher-rules.yml": "x" }), APPLY);
        });

        it.each([[0o644], [0o600], [0o664], [0o755]])("writes the new package.json with the default mode and keeps a backup with the old one (%o)", (mode: number) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ "kingfisher-rules.yml": "x" }, scripted), APPLY, { modes: { "package.json": mode } });

            expect(result.modes["package.json"]).toBe(0o644);
            expect(result.modes["package.json.bak"]).toBe(mode);
        });

        it("replaces the file with a new one, so a hard link to it keeps the old content", () => {
            expect.hasAssertions();

            const original = `${JSON.stringify({ name: "root", private: true, ...scripted }, null, 2)}\n`;
            const result = expectParity({ ...workspace({ "kingfisher-rules.yml": "x" }), "package.json": original }, APPLY, { links: { "package.linked.json": "package.json" } });

            expect(result.tree["package.linked.json"]).toBe(Buffer.from(original).toString("hex"));
            expect(result.tree["package.json"]).not.toBe(result.tree["package.linked.json"]);
        });

        it("takes the indent from .editorconfig, unless the config says editorconfig: false", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".editorconfig": "root = true\n[*]\nindent_style = tab\n", "kingfisher-rules.yml": "x" }, scripted), APPLY);
            expectParity(workspace({ ".editorconfig": "root = true\n[*]\nindent_style = tab\n", "kingfisher-rules.yml": "x", "vis.config.ts": "export default { editorconfig: false };\n" }, scripted), APPLY);
        });
    });

    describe("the hooks", () => {
        it.each([".husky/pre-commit", ".vis/hooks/pre-commit", ".git/hooks/pre-commit"])("rewrites the invocation in %s and keeps the mode of the file", (name: string) => {
            expect.hasAssertions();

            const result = expectParity(workspace({ [name]: hook("kingfisher scan --staged .\nnpm test\n") }), APPLY, { modes: { [name]: 0o755 } });

            expect(result.modes[name]).toBe(0o755);
            expect(result.modes[`${name}.bak`]).toBe(0o755);
            expect(result.stdout).toContain(`Rewrote kingfisher invocation in ${name}`);
        });

        it.each([[0o755], [0o700], [0o744], [0o644], [0o600], [0o775], [0o555]])("keeps the mode %o of the hook it replaces", (mode: number) => {
            expect.hasAssertions();

            const name = ".husky/pre-commit";
            const result = expectParity(workspace({ [name]: hook("kingfisher scan\n") }), APPLY, { modes: { [name]: mode } });

            expect(result.modes[name]).toBe(mode);
        });

        it("rewrites all three hooks in the order husky, vis, git", () => {
            expect.hasAssertions();

            const result = expectParity(
                workspace({ ".git/hooks/pre-commit": hook("kingfisher scan\n"), ".husky/pre-commit": hook("kingfisher validate\n"), ".vis/hooks/pre-commit": hook("kingfisher scan\n") }),
                APPLY,
                { modes: { ".git/hooks/pre-commit": 0o700, ".husky/pre-commit": 0o755, ".vis/hooks/pre-commit": 0o750 } },
            );

            expect(result.stdout.indexOf(".husky/pre-commit")).toBeLessThan(result.stdout.indexOf(".vis/hooks/pre-commit"));
            expect(result.stdout.indexOf(".vis/hooks/pre-commit")).toBeLessThan(result.stdout.indexOf(".git/hooks/pre-commit"));
        });

        it.each([
            ["Windows line endings", "#!/bin/sh\r\nkingfisher scan --staged\r\nnpm test\r\n"],
            ["no trailing newline", "#!/bin/sh\nkingfisher scan"],
            ["two invocations", "#!/bin/sh\nkingfisher scan && kingfisher validate || exit 1\n"],
            ["a comment that names the tool", "#!/bin/sh\n# run kingfisher before commit\nkingfisher scan\n"],
            ["a validate command, which gets no flag in a hook", "#!/bin/sh\nkingfisher validate --all\n"],
            ["only the tool", "kingfisher"],
            ["a NUL byte", "#!/bin/sh\nkingfisher scan\u0000x\n"],
        ])("rewrites a hook with %s", (_label: string, content: string) => {
            expect.hasAssertions();

            expectParity(workspace({ ".husky/pre-commit": content, "kingfisher-rules.yml": "x" }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });
        });

        it("treats a .git that is a file, as in a linked worktree, as holding no hook", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".git": "gitdir: ../.git/worktrees/app\n", ".husky/pre-commit": hook("kingfisher scan\n"), "kingfisher-rules.yml": "x" }, { scripts: { a: "kingfisher" } }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.stdout).toContain("Rewrote kingfisher invocation in .husky/pre-commit");
            expect(result.stdout).not.toContain(".git/hooks");
        });

        it("leaves a hook that does not name the tool, and takes no backup of it", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".husky/pre-commit": hook("npm test\n# kingfishers\n"), "kingfisher-rules.yml": "x" }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(Object.keys(result.modes)).not.toContain(".husky/pre-commit.bak");
        });

        it("reports a dry run without touching the hook", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".husky/pre-commit": hook("kingfisher scan\n") }), DRY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.stdout).toContain("[dry-run] Would rewrite <ROOT>/.husky/pre-commit");
        });
    });

    describe("the order of the effects and the summary", () => {
        it("takes each backup before the write it protects: the baseline, package.json, then the hooks", () => {
            expect.hasAssertions();

            const result = expectParity(
                workspace(
                    { ".husky/pre-commit": hook("kingfisher scan\n"), "kingfisher-baseline.yaml": baselineOf(record("a", "b", 1)), "kingfisher-rules.yml": "x" },
                    { devDependencies: { kingfisher: "1" }, scripts: { scan: "kingfisher scan ." } },
                ),
                APPLY,
                { modes: { ".husky/pre-commit": 0o755 } },
            );

            expect(result.stdout.indexOf("Converted")).toBeLessThan(result.stdout.indexOf("scripts.scan"));
            expect(result.stdout.indexOf("removed devDependency")).toBeLessThan(result.stdout.indexOf("Rewrote kingfisher invocation"));
            expect(result.stdout).toContain("Created 3 .bak file(s)");
            expect(result.stdout).toContain("Manual steps required:");
        });

        it("prints the manual steps of a dry run, a converted baseline and an existing target", () => {
            expect.hasAssertions();

            for (const args of RUNS) {
                expectParity(workspace({ "kingfisher-baseline.yaml": baselineOf(record("a", "b", 1)) }), args[0]);
                expectParity(workspace({ ".secrets-baseline.json": "[]", "kingfisher-baseline.yaml": baselineOf(record("a", "b", 1)) }), args[0]);
            }
        });
    });

    describe("a .bak file that is already there", () => {
        it("keeps one with the same content, and does not count it", () => {
            expect.hasAssertions();

            const text = baselineOf(record("a", "b", 1));
            const result = expectParity(workspace({ "kingfisher-baseline.yaml": text, "kingfisher-baseline.yaml.bak": text }), APPLY);

            expect(result.stdout).not.toContain(".bak file(s)");
        });

        it.each([
            ["a .bak that differs", { "package.json.bak": "old" }],
            ["a .bak that is a link", { other: "x", "package.json.bak": { link: "other" } }],
            ["a .bak that is a dangling link", { "package.json.bak": { link: "missing" } }],
            ["a .bak that is a directory", { "package.json.bak/x": "" }],
        ])("hands over %s", (_label: string, extra: Files) => {
            expect.hasAssertions();

            expectDelegation(workspace({ "kingfisher-rules.yml": "x", ...extra }, { scripts: { a: "kingfisher" } }), APPLY);
        });

        it("hands over a baseline backup that differs", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ "kingfisher-baseline.yaml": baselineOf(record("a", "b", 1)), "kingfisher-baseline.yaml.bak": "old" }), APPLY);
        });

        it("does not look at a backup in a dry run", () => {
            expect.hasAssertions();

            expectParity(workspace({ "kingfisher-rules.yml": "x", "package.json.bak": "old" }, { scripts: { a: "kingfisher" } }), DRY);
        });
    });

    describe("what is handed to Node", () => {
        it.each([["--force"], ["--dry-run", "--dry-run"], ["--yes", "-y"], ["--dry-run=true"], ["--no-dry-run"], ["extra"], ["--"], ["--cwd", "packages/a"], ["--debug"]])("hands over `vis migrate kingfisher %s`", (...args: string[]) => {
            expect.hasAssertions();

            expectDelegation(workspace({ "kingfisher-rules.yml": "x" }, { scripts: { a: "kingfisher" } }), args);
        });

        it.each([
            ["a baseline that is not ASCII", "- filepath: café.ts\n  fingerprint: b\n  linenum: 4\n"],
            ["a baseline with a byte order mark", "﻿- filepath: a\n  fingerprint: b\n  linenum: 4\n"],
            ["a baseline with a lone carriage return", "- filepath: a.ts\r  fingerprint: b\n  linenum: 4\n"],
            ["a baseline with a carriage return before a carriage return", "- filepath: a\r\r\n  fingerprint: b\n  linenum: 4\n"],
            ["a baseline that ends in a carriage return", "- filepath: a\n  fingerprint: b\n  linenum: 4\r"],
            ["a line number of sixteen digits", "- filepath: a\n  fingerprint: b\n  linenum: 1234567890123456\n"],
            ["a line number too large for a JSON number", "- filepath: a\n  fingerprint: b\n  linenum: 12345678901234567890123\n"],
            ["a non-ASCII comment", "- filepath: a # café\n  fingerprint: b\n  linenum: 4\n"],
            ["an emoji", "- filepath: a\n  fingerprint: 😀\n  linenum: 4\n"],
        ])("hands over %s", (_label: string, text: string) => {
            expect.hasAssertions();

            expectDelegation(workspace({ "kingfisher-baseline.yaml": text }), APPLY);
            expectDelegation(workspace({ "kingfisher-baseline.yaml": text }), DRY);
        });

        it("hands over a baseline that is not UTF-8 text, a link or a directory", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ "kingfisher-baseline.yaml": Buffer.from([0x2d, 0x20, 0xff, 0x0a]) }), APPLY);
            expectDelegation(workspace({ "kingfisher-baseline.yaml": { link: "real.yaml" }, "real.yaml": baselineOf(record("a", "b", 1)) }), APPLY);
            expectDelegation(workspace({ "kingfisher-baseline.yaml/x": "" }), APPLY);
        });

        it("answers a baseline whose text this module reads the same way even with the markers of a Windows file", () => {
            expect.hasAssertions();

            expectParity(workspace({ "kingfisher-baseline.yaml": "- filepath: a\r\n  fingerprint: b\r\n  linenum: 123456789012345\r\n" }), APPLY);
        });

        it.each([
            ["a script with a non-breaking space after the word", { scripts: { a: "kingfisher scan" } }],
            ["a script with a non-ASCII letter", { scripts: { a: "kingfisher scan café" } }],
            ["a script with an emoji", { scripts: { a: "echo 😀 && kingfisher scan" } }],
        ])("hands over %s", (_label: string, manifest: Record<string, unknown>) => {
            expect.hasAssertions();

            expectDelegation(workspace({ "kingfisher-rules.yml": "x" }, manifest), APPLY);
        });

        it("hands over a hook that names the tool and is not ASCII", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ ".husky/pre-commit": hook("echo café\nkingfisher scan\n"), "kingfisher-rules.yml": "x" }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });
        });

        it("answers a script or hook that does not name the tool whatever it holds", () => {
            expect.hasAssertions();

            expectParity(workspace({ ".husky/pre-commit": hook("echo café\n"), "kingfisher-rules.yml": "x" }, { scripts: { a: "echo   café", b: "kingfisher scan" } }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });
        });

        it.each([
            ["scripts that are a string", '{"scripts":"kingfisher scan"}'],
            ["scripts that are an array", '{"scripts":["kingfisher scan"]}'],
            ["devDependencies that are a string", '{"devDependencies":"kingfisher"}'],
            ["devDependencies that are an array", '{"devDependencies":["kingfisher"]}'],
            ["devDependencies that are true", '{"devDependencies":true}'],
        ])("hands over a package.json with %s", (_label: string, text: string) => {
            expect.hasAssertions();

            expectDelegation(rawManifest(text, { "kingfisher-rules.yml": "x" }), APPLY);
        });

        it.each([
            ["a duplicate key", '{"scripts":{"a":"kingfisher","a":"tsc"}}'],
            ["an integer-like key", '{"scripts":{"1":"kingfisher"}}'],
            ["a fraction", '{"version":1.5,"scripts":{"a":"kingfisher"}}'],
            ["a __proto__ key", '{"__proto__":{},"scripts":{"a":"kingfisher"}}'],
            ["invalid JSON", '{"scripts":{"a":"kingfisher"'],
            ["a byte order mark", '﻿{"scripts":{"a":"kingfisher"}}'],
        ])("hands over a package.json with %s", (_label: string, text: string) => {
            expect.hasAssertions();

            expectDelegation(rawManifest(text, { "kingfisher-rules.yml": "x" }), APPLY);
        });

        it("hands over a package.json that is a link, a directory or not UTF-8 text, and a hook that is a link or a directory", () => {
            expect.hasAssertions();

            expectDelegation({ "kingfisher-rules.yml": "x", "package.json": { link: "real.json" }, "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": "packages: []\n", "real.json": '{"scripts":{"a":"kingfisher"}}' }, APPLY);
            expectDelegation({ "kingfisher-rules.yml": "x", "package.json/x": "", "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": "packages: []\n" }, APPLY);
            expectDelegation(workspace({ "kingfisher-rules.yml": "x", "package.json": Buffer.from([0x7b, 0x22, 0xff, 0x22, 0x3a, 0x31, 0x7d]) }), APPLY);
            expectDelegation(workspace({ ".husky/pre-commit": { link: "real-hook" }, ".husky/real-hook": hook("kingfisher scan\n"), "kingfisher-rules.yml": "x" }), APPLY);
            expectDelegation(workspace({ ".husky/pre-commit/x": "", "kingfisher-rules.yml": "x" }), APPLY);
        });

        it.skipIf(isRoot)("hands over a directory that takes no new file", () => {
            expect.hasAssertions();

            // `package.json` changes too, so a temporary file is staged in the root before the hook directory refuses one: the root must be left clean.
            expectDelegation(workspace({ ".husky/pre-commit": hook("kingfisher scan\n"), "kingfisher-rules.yml": "x" }, { scripts: { scan: "kingfisher scan ." } }), APPLY, { modes: { ".husky": 0o555, ".husky/pre-commit": 0o755 } });
            unlock();
            expectDelegation(workspace({ "kingfisher-baseline.yaml": baselineOf(record("a", "b", 1)) }), APPLY, { modes: { ".": 0o555 } });
            unlock();
        });
    });

    describe("the config of the workspace", () => {
        it("answers a literal config, one wrapped in defineConfig, and one with only a security block", () => {
            expect.hasAssertions();

            expectParity(workspace({ "kingfisher-rules.yml": "x", "vis.config.ts": "export default { staged: {} };\n" }, { scripts: { a: "kingfisher" } }), APPLY);
            expectParity(
                workspace({ ...VIS_CONFIG_MODULE, "kingfisher-rules.yml": "x", "vis.config.ts": 'import { defineConfig } from "@visulima/vis/config";\n\nexport default defineConfig({ security: { policies: { firstSeen: { minutes: 2880 } } } });\n' }, {
                    scripts: { a: "kingfisher" },
                }),
                APPLY,
            );
        });

        it.each([
            ["a config only Node can evaluate", { "vis.config.ts": "export default { x: process.env.CI };\n" }],
            ["a config key only Node reads", { "vis.config.ts": 'export default { runtime: "bun" };\n' }],
            ["a removed key that makes Node print an error block", { "vis.config.ts": "export default { targetDefaults: {} };\n" }],
            ["a .json config, which Node does not load", { "vis.config.json": "{}" }],
            ["a Deno file, which makes Node warn", { "deno.json": "{}" }],
        ])("hands over %s", (_label: string, files: Files) => {
            expect.hasAssertions();

            expectDelegation(workspace({ "kingfisher-rules.yml": "x", ...files }, { scripts: { a: "kingfisher" } }), APPLY);
        });
    });

    describe("the environment", () => {
        it.each(COLOUR_ENVIRONMENTS)("prints the same bytes with %j", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectParity(workspace({ "kingfisher-rules.yml": "x" }, { scripts: { a: "kingfisher" } }), APPLY, {}, environment);
        });

        it.each([{ COLUMNS: "20" }, { COLUMNS: "200" }, { TERM: "dumb" }, { NODE_ENV: "production" }, { LANG: "C" }, { LC_ALL: "C" }, { TZ: "Asia/Tokyo" }])("prints the same bytes with %j", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectParity(workspace({ "kingfisher-rules.yml": "x" }, { scripts: { a: "kingfisher" } }), DRY, {}, environment);
        });

        it.each(DELEGATED_COLOUR_ENVIRONMENTS)("hands %j to Node, which warns about the colour variables", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectDelegation(workspace({ "kingfisher-rules.yml": "x" }), APPLY, {}, environment);
        });

        it.each([{ NODE_ENV: "test" }, { NODE_ENV: "debug" }, { PAIL_LOG_LEVEL: "debug" }, { DEBUG: "*" }, { CEREBRO_OUTPUT_LEVEL: "8" }])("hands %j to Node", (environment: Record<string, string>) => {
            expect.hasAssertions();

            expectDelegation(workspace({ "kingfisher-rules.yml": "x" }), APPLY, {}, environment);
        });

        it("hands a run outside CI to Node", () => {
            expect.hasAssertions();

            expectDelegation(workspace({ "kingfisher-rules.yml": "x" }), APPLY, {}, {}, false);
        });

        it("hands over a workspace that is not a pnpm one", () => {
            expect.hasAssertions();

            expectDelegation({ "kingfisher-rules.yml": "x", "package-lock.json": "{}", "package.json": '{"name":"x","scripts":{"a":"kingfisher"}}' }, APPLY);
        });
    });

    describe("a copy of this monorepo's own files and the synthetic fixtures", () => {
        const tooled = (text: string): string => {
            const document = JSON.parse(text) as { devDependencies?: Record<string, string>; scripts?: Record<string, string> };

            document.scripts = { ...document.scripts, "secrets:scan": "kingfisher scan . --no-update-check" };
            document.devDependencies = { ...document.devDependencies, "kingfisher-scanner": "1.0.0" };

            const indent = /\n([ \t]+)/.exec(text)?.[1] ?? "    ";

            return `${JSON.stringify(document, null, indent)}\n`;
        };

        it.each([["monorepo-root.package.json"], ["monorepo-vis.package.json"]])("rewrites %s with a kingfisher script and package added", (name: string) => {
            expect.hasAssertions();

            const result = expectParity(
                {
                    ".editorconfig": fixture("monorepo.editorconfig"),
                    "package.json": tooled(fixture(name)),
                    "pnpm-lock.yaml": "lockfileVersion: 9\n",
                    "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n',
                },
                APPLY,
            );

            expect(result.stdout).toContain("removed devDependency: kingfisher-scanner");
        });

        it("leaves the package.json of this monorepo alone when it names no kingfisher", () => {
            expect.hasAssertions();

            const result = expectParity({ "kingfisher-rules.yml": "x", "package.json": fixture("monorepo-vis.package.json"), "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": 'packages: ["packages/*"]\n' }, APPLY);

            expect(Object.keys(result.modes)).not.toContain("package.json.bak");
        });

        it.each([[DRY], [APPLY]])("rewrites a synthetic package.json, baseline, rules and hook kept as fixtures (%j)", (args: string[]) => {
            expect.hasAssertions();

            expectParity(
                {
                    ".editorconfig": fixture("monorepo.editorconfig"),
                    ".husky/pre-commit": fixture("husky-pre-commit-kingfisher.sh"),
                    "kingfisher-baseline.yaml": fixture("kingfisher-baseline.yaml.txt"),
                    "kingfisher-rules.yml": fixture("kingfisher-rules.yml.txt"),
                    "package.json": fixture("synthetic-kingfisher.package.json"),
                    "pnpm-lock.yaml": "lockfileVersion: 9\n",
                    "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n',
                },
                args,
                { modes: { ".husky/pre-commit": 0o755 } },
            );
        });
    });

    describe("what it leaves alone", () => {
        it("creates no directory and leaves no temporary file behind, whatever it finds", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".husky/pre-commit": hook("kingfisher scan\n"), "kingfisher-baseline.yaml": baselineOf(record("a", "b", 1)) }, { scripts: { a: "kingfisher" } }), APPLY, { modes: { ".husky/pre-commit": 0o755 } });

            expect(result.directories).toStrictEqual([".husky"]);
            expect(Object.keys(result.modes).filter((name) => name.endsWith(".tmp"))).toStrictEqual([]);
        });

        it("a dry run writes nothing and creates nothing", () => {
            expect.hasAssertions();

            const result = expectParity(workspace({ ".husky/pre-commit": hook("kingfisher scan\n"), "kingfisher-baseline.yaml": baselineOf(record("a", "b", 1)), "kingfisher-rules.yml": "x" }, { devDependencies: { kingfisher: "1" }, scripts: { a: "kingfisher" } }), DRY, {
                modes: { ".husky/pre-commit": 0o755 },
            });

            expect(Object.keys(result.modes).filter((name) => name.endsWith(".bak"))).toStrictEqual([]);
            expect(Object.keys(result.modes)).not.toContain(".secrets-baseline.json");
        });
    });
});
