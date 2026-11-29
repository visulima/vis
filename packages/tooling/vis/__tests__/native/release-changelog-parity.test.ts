/* eslint-disable perfectionist/sort-objects -- the key order of the fixtures is what the tests are about */
import { existsSync } from "node:fs";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS, DELEGATED_COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Files } from "./release-parity-fixtures";
import { baseline, CHAIN, change, changes, config, defineContextHandOvers, expectAnswerInPlace, hasRegisterHooks, manifest, PIN, workspace } from "./release-parity-fixtures";
import type { Result } from "./workspace-parity-harness";
import { binary, Harness, json, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis release changelog` exists twice: the Node handler (`src/commands/release/changelog/handler.ts`, over `releaseChangelog`) and
 * the native printer (`native/cli/src/release/changelog/command.rs`, over `release/context.rs` and the default formatter of
 * `release/changelog/default.rs`). For every shape the native side accepts it must print what Node prints (stdout, stderr and exit
 * status), and every other shape must be handed to Node before a byte is written (see `workspace-parity-harness.ts` for how both
 * are proved). The command writes no file, and the suite proves that too (the harness compares the whole tree).
 *
 * The one thing the two sides cannot print alike is the day: each reads the clock (`new Date().toISOString().slice(0, 10)` against
 * `changelog::date::today`). The answered cases therefore run with `harness.mask`, which replaces every `YYYY-MM-DD` in both outputs
 * with a placeholder, and nothing else is hidden by it: no fixture holds text of that shape, so a date in an output is the
 * formatter's. What proves the hidden part is, here, that every date the native side printed is the UTC day of the run (the test
 * "prints the UTC day of the run"), and in Rust the unit tests of `changelog::date` (fixed instants, and a table of 682 instants
 * taken from `toISOString`). A run that straddles UTC midnight is run once more.
 */

const harness = new Harness(["release", "changelog"], { branch: "main" });

const DATE = /\d{4}-\d{2}-\d{2}/g;

const today = (): string => new Date().toISOString().slice(0, 10);

/** Runs `run`; when the UTC day changed while it ran (the two sides may have printed different days) runs it once more. */
const acrossMidnight = <T>(run: () => T): { after: string; before: string; result: T } => {
    let before = today();

    try {
        const result = run();

        return { after: today(), before, result };
    } catch (error) {
        if (today() === before) {
            throw error;
        }

        before = today();

        const result = run();

        return { after: today(), before, result };
    }
};

/** Both sides print the same bytes (the day masked) and the native side answered; every day in the output is the day of the run. */
const answer = (files: Files, args: string[] = [], extra: Record<string, string> = {}, directory = ""): Result => {
    const { after, before, result } = acrossMidnight(() => expectAnswerInPlace(harness, files, args, extra, directory));

    for (const day of result.stdout.match(DATE) ?? []) {
        expect([before, after], "a date that is not the UTC day of the run").toContain(day);
    }

    return result;
};

const handedOver = (files: Files, args: string[] = [], extra: Record<string, string> = {}) => {
    acrossMidnight(() => harness.expectDelegation(files, args, extra, true));
};

/**
 * `handedOver` for a run where Node fails with an error: the message is compared, the stack frames are not (which asynchronous
 * frames Node prints between the two runs varies, e.g. `process.processTicksAndRejections`). The binary must decline without
 * printing or touching a file, and the delegated run must end as Node's own does.
 */
const handedOverToAFailure = (files: Files, args: string[] = [], extra: Record<string, string> = {}) => {
    const withoutFrames = (text: string) => text.replaceAll(/\n\s+at [^\n]*/g, "");
    const [nodeRoot, nativeRoot] = harness.pair(files);
    const node = Harness.outcome(harness.runNode(args, nodeRoot, extra), nodeRoot, true);
    const probe = harness.materialize("native", files);
    const before = Harness.snapshot(probe, true);
    const declined = harness.runNative(args, probe, extra);

    expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
    expect(declined.stdout, "a declined run prints nothing").toBe("");
    expect(Harness.snapshot(probe, true), "a declined run must not touch the files").toStrictEqual(before);

    const native = Harness.outcome(harness.runNative(args, nativeRoot, { ...extra, VIS_FALLBACK_ENTRY: nodeEntry, VIS_NODE: process.execPath }), nativeRoot, true);
    const normalise = (outcome: typeof node) => { return { ...outcome, stderr: withoutFrames(outcome.stderr).replaceAll(DATE, "<DATE>"), stdout: outcome.stdout.replaceAll(DATE, "<DATE>") }; };

    expect(normalise(native)).toStrictEqual(normalise(node));
};

const withConfig = (release: string, extra: Files = {}) => baseline(extra, config(`defaultManaged: true, ${release}`));

const withFormatter = (changelog: unknown, extra: Files = {}) => withConfig(`changelog: ${JSON.stringify(changelog)}`, extra);

/** The change files of the plan, `name.md` to its text. */
const files = (entries: Record<string, string>): Files => Object.fromEntries(Object.entries(entries).map(([name, text]) => [`.vis/release/${name}`, text]));

describe.skipIf(!binary || !existsSync(nodeEntry))("release changelog parity (native vs Node)", () => {
    beforeAll(() => {
        harness.setup("vis-release-changelog-");
        harness.mask = { pattern: DATE, replacement: "<DATE>" };
    });

    afterAll(() => {
        harness.mask = undefined;
        harness.teardown();
    });

    // Without `module.registerHooks` Node prints a notice while it loads a script config, and the binary hands such a config to it.
    describe.skipIf(!hasRegisterHooks)("what it answers", () => {
        it("prints the entry of every planned release, a cascade and a dependency bump included", () => {
            expect.hasAssertions();

            const result = answer(baseline());

            expect(result.status).toBe(0);
            expect(result.stderr).toBe("");
            expect(result.stdout).toMatch(/^# @ws\/a → \S+\/packages\/a\/CHANGELOG\.md\n\n## 2\.0\.0\n<sub>\d{4}-\d{2}-\d{2}<\/sub>\n\n- A change\.\n\n/);
            expect(result.stdout).toContain("Updated dependency @ws/a@2.0.0");
        });

        it("prints the UTC day of the run, in the entry and as the heading's `{date}`", () => {
            expect.hasAssertions();

            const { after, before, result } = acrossMidnight(() => answer(withConfig('changelog: ["default", { heading: "## {version} ({date})" }]')));

            expect(result.stdout.match(DATE) ?? []).not.toHaveLength(0);

            for (const day of result.stdout.match(DATE) ?? []) {
                expect([before, after]).toContain(day);
            }
        });

        it("prints `{ projectChangelogs }` as JSON, each entry as content, file and package", () => {
            expect.hasAssertions();

            const result = answer(baseline(), ["--json"]);
            const document = JSON.parse(result.stdout) as { projectChangelogs: { content: string; file: string; package: string }[] };

            expect(result.status).toBe(0);
            expect(Object.keys(document)).toStrictEqual(["projectChangelogs"]);
            expect(Object.keys(document.projectChangelogs[0] ?? {})).toStrictEqual(["content", "file", "package"]);
            expect(document.projectChangelogs[0]?.file).toMatch(/^\/.*\/packages\/a\/CHANGELOG\.md$/);
        });

        it("renders each shape of change file", () => {
            expect.hasAssertions();

            // One file for several packages, a body of several lines, list markers of every kind, a nested list, a heading and blank lines.
            answer(
                workspace(
                    CHAIN,
                    files({
                        "multi.md": change({ "@ws/a": "minor", c: "patch", e: "major" }, "First line.\n\n- a dash item\n* a star item\n+ a plus item\n1. a numbered item\n  - nested\n\n## A heading\n\n\n\nLast line.\n"),
                    }),
                ),
            );
            // `none`, an empty frontmatter, a file with no body and one whose body is blank, a package that is not in the workspace.
            answer(workspace(CHAIN, files({ "none.md": change({ c: "none" }, "Ignored.\n"), "empty.md": "---\n\n---\nBody of an empty change file.\n", "nobody.md": "---\n\"@ws/a\": patch\n---\n", "blank.md": "---\n\"@ws/a\": patch\n---\n\n   \n\t\n", "ghost.md": change({ "@ws/ghost": "major" }, "Nobody.\n") })));
            // Several files for one package are listed in the order of their names.
            answer(workspace(CHAIN, files({ "b.md": change({ "@ws/a": "patch" }, "From b.\n"), "a.md": change({ "@ws/a": "minor" }, "From a.\n"), "c.md": change({ "@ws/a": "patch", d: "patch" }, "From c.\n") })));
            // Windows line breaks in the frontmatter and in the body, a closing marker with no line break after it.
            answer(workspace(CHAIN, files({ "crlf.md": "---\r\n\"@ws/a\": minor\r\n---\r\n\r\nOne.\r\nTwo.\r\n\r\n\r\nThree.\r\n", "bare.md": "---\n\"@ws/b\": patch\n---" })));
            // Other files of the directory are not change files.
            answer(workspace(CHAIN, { ...changes({ "@ws/a": "minor" }), ".vis/release/README.md": "# Change files\n", ".vis/release/notes.txt": "not a change file\n" }));
        });

        it("takes the meta lines out of the body, with and without author credit", () => {
            expect.hasAssertions();

            const body = "pr: 42\nCOMMIT: abc1234\n  Author : bob\n\nThe change.\nauthor: not-meta-any-more\n";
            const plain = workspace(CHAIN, files({ "x.md": change({ "@ws/a": "minor" }, body) }));

            answer(plain);
            answer(plain, ["--json"]);

            for (const options of ["{ authorCredit: true }", "{ authorCredit: false }", "{ authorCredit: true, sections: [] }"]) {
                answer(workspace(CHAIN, files({ "x.md": change({ "@ws/a": "minor" }, body) }), PIN, config(`defaultManaged: true, changelog: ["default", ${options}]`)));
            }

            // `@` kept when given, added when not; the last author wins; a value with inner spaces; a line with a lone carriage return is text.
            for (const text of ["author: @ann\nText.\n", "author: ann\nauthor: @bob\nText.\n", "author: a b  \nText.\n", "author: a\rb\nText.\n", "author:\nText.\n", "authors: ann\nText.\n", "pr: 1\n\n\nauthor: ann\n\nText.\n", "pr 1\nauthor: ann\n"]) {
                answer(workspace(CHAIN, files({ "x.md": change({ "@ws/a": "minor" }, text) }), PIN, config('defaultManaged: true, changelog: ["default", { authorCredit: true }]')));
            }
        });

        it("renders the cascade, group and dependency bump notes from the sources", () => {
            expect.hasAssertions();

            answer(baseline());
            answer(workspace(CHAIN, changes({ "@ws/b": "minor" })));
            answer(workspace(CHAIN, changes({ "@ws/a": "patch" }), PIN, config('defaultManaged: true, fixed: [["@ws/a", "e"]]')));
            answer(workspace(CHAIN, changes({ "@ws/a": "minor" }), PIN, config('defaultManaged: true, linked: [["@ws/a", "d"]]')));
            answer(workspace(CHAIN, changes({ "@ws/a": "major" }), PIN, config('defaultManaged: true, updateInternalDependencies: "patch"')));
            answer(workspace(CHAIN, changes({ "@ws/a": "major" }), PIN, config("defaultManaged: true, bumpDevDependencies: true")));
        });

        it("groups the entries under sections, breaking changes first", () => {
            expect.hasAssertions();

            const body = [
                "feat: add a thing",
                "feat(core): add a scoped thing",
                "feat!: drop the old thing",
                "fix(parser)!: change what it returns",
                "BREAKING CHANGE: the config moved",
                "fix: repair a thing",
                "perf: speed a thing up",
                "revert: undo a thing",
                "docs: describe a thing",
                "chore: tidy",
                "refactor(core): rearrange",
                "style: reformat",
                "- fix: a bulleted fix",
                "* feat: a starred feature",
                "a line with no type",
                "Feat: a capitalised type",
                "fix : a space before the colon",
            ].join("\n");
            const withBody = (changelog: string, text = body) => workspace(CHAIN, files({ "x.md": change({ "@ws/a": "minor", c: "patch" }, `${text}\n`) }), PIN, config(`defaultManaged: true, changelog: ${changelog}`));

            answer(withBody('["default", { sections: [] }]'));
            answer(withBody('["default", { sections: [] }]'), ["--json"]);
            answer(withBody('["default", { sections: [{ section: "New", type: "feat" }, { section: "Fixed", type: "fix" }, { section: "Hidden", type: "docs", hidden: true }] }]'));
            answer(withBody('["default", { sections: [{ section: "Breaking", type: "breaking" }, { section: "Chores", type: "chore" }], authorCredit: true }]'), ["--filter", "c"]);
            // Entries that are all hidden, or that are none at all.
            answer(withBody('["default", { sections: [] }]', "chore: only noise\nstyle: only noise"));
            answer(withBody('["default", { sections: [] }]', ""));
            // The flat list never parses a header, so a non-ASCII start is no problem there.
            answer(withBody('["default", {}]', "✨ feat: sparkles\n🐛 fix: a bug"));
        });

        it("renders a heading template with its compare link", () => {
            expect.hasAssertions();

            for (const options of [
                '{ heading: "## [{version}]({compareUrl}) ({date})", repo: "acme/widgets" }',
                '{ heading: "## [{version}]({compareUrl})", repo: "acme/widgets", tagPattern: "v{version}" }',
                '{ heading: "## [{version}]({compareUrl})", repo: "acme/widgets", tagPattern: "{name}-{version}" }',
                '{ heading: "## [{version}]({compareUrl})", compareUrlPrefix: "https://git.example.test/acme/widgets" }',
                '{ heading: "## [{version}]({compareUrl})", compareUrlPrefix: "https://git.example.test/acme/widgets/", repo: "ignored/here" }',
                '{ heading: "## [{version}]({compareUrl}) - {date}" }',
                '{ heading: "# {name} {version}" }',
                '{ heading: "{compareUrl} {compareUrl}", repo: "acme/widgets" }',
                '{ heading: "", repo: "acme/widgets" }',
                '{ heading: "{version} {{version}} {unknown} {date}" }',
            ]) {
                answer(withConfig(`changelog: ["default", ${options}]`));
            }

            // A first release has nothing to compare against.
            answer(workspace({ ...CHAIN, a: manifest("@ws/a", "0.0.0") }, changes({ "@ws/a": "minor" }), PIN, config('defaultManaged: true, changelog: ["default", { heading: "## [{version}]({compareUrl})", repo: "acme/widgets" }]')));
        });

        it("prints nothing for the entries when `changelog` is false, and the same layout otherwise", () => {
            expect.hasAssertions();

            const human = answer(withConfig("changelog: false"));
            const document = answer(withConfig("changelog: false"), ["--json"]);

            expect(human.stdout).toMatch(/^# @ws\/a → \S+\/CHANGELOG\.md\n\n\n\n# /);

            const contents = (JSON.parse(document.stdout) as { projectChangelogs: { content: string }[] }).projectChangelogs.map((entry) => entry.content);

            expect(contents.length).toBeGreaterThan(1);
            expect(new Set(contents)).toStrictEqual(new Set([""]));
        });

        it("takes `default`, `[\"default\"]` and a tuple with no or empty options as the default formatter", () => {
            expect.hasAssertions();

            for (const changelog of ["default", ["default"], ["default", {}]]) {
                answer(withFormatter(changelog));
            }
        });

        it.each(["@ws/a", "c", "@ws/*", "@ws/a,c", " @ws/a , c ,, ", "@ws/?", "[ce]", "@ws/a,@ws/*", "nothing", "@ws/nothing,still-nothing", ",", " "])("keeps the releases `--filter` names: %j", (filter: string) => {
            expect.hasAssertions();

            answer(baseline(), ["--filter", filter]);
            answer(baseline(), [`--filter=${filter}`, "--json"]);
        });

        it("prints a line and exits 1 when no release is planned, with the document as an empty list for `--json`", () => {
            expect.hasAssertions();

            const human = answer(workspace(CHAIN));
            const document = answer(workspace(CHAIN), ["--json"]);

            expect(human.status).toBe(1);
            expect(human.stdout).toBe("No pending releases — no changelog entries to render.\n");
            expect(document.status).toBe(1);
            expect(document.stdout).toBe('{\n  "projectChangelogs": []\n}\n');

            // Only `none` levels, a filter that keeps nothing, a package that is not in the workspace.
            answer(workspace(CHAIN, changes({ c: "none" })));
            answer(baseline(), ["--filter", "nothing"]);
            answer(workspace(CHAIN, changes({ "@ws/ghost": "major" })), ["--json"]);
        });

        it("works from a directory below the workspace root, and with no repository at all", () => {
            expect.hasAssertions();

            answer(baseline(), [], {}, "packages/a");
            answer(baseline(), ["--json"], {}, "packages/a");

            harness.branch = undefined;

            try {
                answer(baseline());
            } finally {
                harness.branch = "main";
            }
        });

        it("prints the notice of an unacknowledged release block first, and not under VIS_RELEASE_SUPPRESS_UNSTABLE", () => {
            expect.hasAssertions();

            const unacknowledged = workspace(CHAIN, changes({ "@ws/a": "minor" }), PIN, "export default { release: { defaultManaged: true } };\n");

            expect(answer(unacknowledged).stderr).toMatch(/^\[vis release\] .*flagged unstable/);
            expect(answer(unacknowledged, [], { VIS_RELEASE_SUPPRESS_UNSTABLE: "1" }).stderr).toBe("");
            expect(answer(workspace(CHAIN, {}, PIN, "export default { release: { defaultManaged: true } };\n")).stderr).toContain("flagged unstable");
            expect(answer(baseline({}, "export default {};\n")).stderr).toContain("flagged unstable");
        });

        it("reads a release block whose Node-only keys hold the values that are inert here", () => {
            expect.hasAssertions();

            for (const release of [
                'currentVersionResolver: "disk"',
                "detectCatalogChanges: false",
                "publish: {}",
                "plugins: []",
                "packages: {}",
                "cargo: { discover: false }",
                'notifications: {}, successWalk: false, signing: "none", pushRetries: 3, access: "public"',
                'baseBranch: "develop", changedFilePatterns: ["src/**"]',
            ]) {
                answer(withConfig(release));
            }

            answer(baseline({}, "export default {};\n"));
            answer(baseline({}, "export default { release: false };\n"));
            answer(workspace(CHAIN, changes({ "@ws/a": "major" }), PIN, null));
        });

        it("prints the same on a channel branch, with `--channel`, and with the pre-release plan of pre-mode", () => {
            expect.hasAssertions();

            const release = 'channels: { "feature/*": { tag: "one", prerelease: "one" }, main: { tag: "latest" } }';

            for (const branch of ["main", "feature/x", "other"]) {
                harness.branch = branch;

                try {
                    answer(withConfig(release));
                    answer(withConfig(release), ["--channel", "feature/y", "--json"]);
                } finally {
                    harness.branch = "main";
                }
            }

            answer(baseline({ ".vis/release/pre.json": json({ version: 1, mode: "pre", tag: "beta" }) }));
        });

        it("prints text the plain logger carries as it is: percent signs, non-ASCII, a tab, a carriage return, U+2028", () => {
            expect.hasAssertions();

            for (const body of ["100% done, %s and %d and %%\n", "café 日本語 ünï ✓\n", "a\ttab\n", "a\u2028line separator\n", "keeps a\rlone carriage return\n", "%s\n%o\n%j\n"]) {
                const text = workspace(CHAIN, files({ "x.md": change({ "@ws/a": "minor" }, body) }));

                answer(text);
                answer(text, ["--json"]);
            }
        });

        it("prints the control characters it hands over for the plain output in the JSON document, escaped", () => {
            expect.hasAssertions();

            for (const body of ["a\u0000b\n", "\u001B[31mred\u001B[0m\n", "bell\u0007\n"]) {
                answer(workspace(CHAIN, files({ "x.md": change({ "@ws/a": "minor" }, body) })), ["--json"]);
            }
        });

        it("prints the same with the static npm token set, which never makes `npmUsesOidc` true on its own", () => {
            expect.hasAssertions();

            answer(baseline(), [], { NPM_TOKEN: "secret" });
            answer(workspace(CHAIN), [], { NPM_TOKEN: "secret" });
        });

        it.each([{ COLUMNS: "10" }, { COLUMNS: "40" }, { COLUMNS: "200" }, { COLUMNS: "wide" }, ...COLOUR_ENVIRONMENTS])("prints the same lines in the environment %j", (environment: Record<string, string>) => {
            expect.hasAssertions();

            answer(baseline(), [], environment);
            answer(workspace(CHAIN), [], environment);
        });
    });

    describe("what it hands to Node before printing", () => {
        it.each([
            ["--print-config", ["--print-config"]],
            ["--print-config=debug", ["--print-config=debug"]],
            ["a repeated --json", ["--json", "--json"]],
            ["--json=true", ["--json=true"]],
            ["--filter without a value", ["--filter"]],
            ["a repeated --filter", ["--filter", "a", "--filter", "b"]],
            ["--channel without a value", ["--channel"]],
            ["a repeated --channel", ["--channel", "a", "--channel=b"]],
            ["a flag of another command", ["--bump", "major"]],
            ["an unknown flag", ["--bogus"]],
            ["a positional argument", ["extra"]],
            ["a colour flag", ["--color"]],
            ["a no-colour flag", ["--no-color"]],
        ])("%s", (_label: string, flags: string[]) => {
            expect.hasAssertions();

            handedOver(baseline(), flags);
            handedOver(workspace(CHAIN), flags);
        });

        // A comma ends a pattern before the matcher sees it, so an alternation cannot be written here: `{c` and `e}` are the patterns.
        it.each(["**", "@ws/**", "!c", "@ws/{a..c}", "[a-]", "a,**", "{c,e}", "@ws/{a,b}"])("a `--filter` glob outside the subset: %j", (filter: string) => {
            expect.hasAssertions();

            handedOver(baseline(), ["--filter", filter]);
            handedOver(workspace(CHAIN), ["--filter", filter]);
        });

        it.each([["github"], ["conventional"], ["conventionalcommits"], ["keep-a-changelog"], ["keepachangelog"]])("the built-in formatter %s", (name: string) => {
            expect.hasAssertions();

            handedOver(withFormatter(name));
            handedOver(withFormatter([name, {}]));
            handedOver(withFormatter([name, { sections: [] }]), ["--json"]);
        });

        it("a custom formatter, by path or in a tuple", () => {
            expect.hasAssertions();

            const formatter = { "formatter.mjs": "export default (context) => `custom ${context.release.name}`;\n" };

            handedOver(withFormatter("./formatter.mjs", formatter));
            handedOver(withFormatter(["./formatter.mjs", { any: true }], formatter), ["--json"]);
        });

        it("options the default formatter does not take exactly", () => {
            expect.hasAssertions();

            for (const options of [
                { unknown: 1 },
                { authorCredit: "yes" },
                { heading: 1 },
                { repo: 1 },
                { sections: {} },
                { sections: [{ section: "A" }] },
                { sections: [{ type: "feat" }] },
                { sections: [{ section: "A", type: "feat", extra: 1 }] },
                { sections: ["feat"] },
                { sections: [{ section: "Ü", type: "ünï" }] },
                { sections: [{ section: "K", type: "K" }] },
                { tagPattern: 1 },
            ]) {
                handedOver(withFormatter(["default", options]));
            }
        });

        it("a `{date}` in the tag pattern, where Node reads the clock on its own", () => {
            expect.hasAssertions();

            handedOver(withFormatter(["default", { heading: "## [{version}]({compareUrl})", repo: "acme/widgets", tagPattern: "{name}@{date}" }]));
        });

        it("a grouped line that may start with an emoji prefix", () => {
            expect.hasAssertions();

            handedOver(workspace(CHAIN, files({ "x.md": change({ "@ws/a": "minor" }, "✨ feat: sparkles\n") }), PIN, config('defaultManaged: true, changelog: ["default", { sections: [] }]')));
            handedOver(workspace(CHAIN, files({ "x.md": change({ "@ws/a": "minor" }, "fix: ok\n- 🐛 fix: a bug\n") }), PIN, config('defaultManaged: true, changelog: ["default", { sections: [] }]')));
        });

        it("a meta line whose value is only white space", () => {
            expect.hasAssertions();

            handedOver(workspace(CHAIN, files({ "x.md": change({ "@ws/a": "minor" }, "author:   \nText.\n") })));
            handedOver(workspace(CHAIN, files({ "x.md": change({ "@ws/a": "minor" }, "pr: 1\ncommit:  \t\nText.\n") })));
        });

        it("a control character the plain logger output is not proved for", () => {
            expect.hasAssertions();

            for (const body of ["a\u0000b\n", "\u001B[31mred\u001B[0m\n", "bell\u0007\n", "form\u000Cfeed\n", "next\u0085line\n"]) {
                handedOver(workspace(CHAIN, files({ "x.md": change({ "@ws/a": "minor" }, body) })));
            }
        });

        it("a resolver that asks git or the registry, set for the workspace or for one package", () => {
            expect.hasAssertions();

            for (const resolver of ["git-tag", "registry"]) {
                handedOver(withConfig(`currentVersionResolver: "${resolver}"`));
                handedOver(baseline({ "packages/n/package.json": manifest("n", "1.0.0", { "vis-release": { currentVersionResolver: resolver } }) }));
            }
        });

        it("a catalog the plan would read", () => {
            expect.hasAssertions();

            handedOver(withConfig("detectCatalogChanges: true"));
        });

        it("a `publish` block, whatever it holds, since the OIDC decision reads it", () => {
            expect.hasAssertions();

            for (const publish of ["{ preferStaticToken: true }", '{ publishStrategy: "native" }', '{ access: "public" }']) {
                handedOver(withConfig(`publish: ${publish}`));
                handedOverToAFailure(withConfig(`publish: ${publish}`), [], { NPM_TOKEN: "secret", ACTIONS_ID_TOKEN_REQUEST_URL: "https://token.example.test/" });
            }
        });

        it.each([
            ["ACTIONS_ID_TOKEN_REQUEST_URL", { ACTIONS_ID_TOKEN_REQUEST_URL: "https://token.example.test/" }],
            ["ACTIONS_ID_TOKEN_REQUEST_URL with NPM_TOKEN", { ACTIONS_ID_TOKEN_REQUEST_URL: "https://token.example.test/", NPM_TOKEN: "secret" }],
            ["ACTIONS_ID_TOKEN_REQUEST_URL, empty", { ACTIONS_ID_TOKEN_REQUEST_URL: "" }],
            ["NPM_ID_TOKEN", { NPM_ID_TOKEN: "id-token" }],
            ["NPM_ID_TOKEN, empty", { NPM_ID_TOKEN: "" }],
            ["both variables", { ACTIONS_ID_TOKEN_REQUEST_URL: "https://token.example.test/", NPM_ID_TOKEN: "id-token" }],
        ])("an OIDC variable: %s", (_label: string, environment: Record<string, string>) => {
            expect.hasAssertions();

            // With a change file the plan holds releases published through npm, so Node asks `npm --version` and may fail.
            handedOverToAFailure(baseline(), [], environment);
            handedOverToAFailure(workspace(CHAIN), ["--json"], environment);
        });

        it("an unreadable plan Node reports as an error", () => {
            expect.hasAssertions();

            handedOver(workspace(CHAIN, { ".vis/release/bad.md": "---\n\"@ws/a\": huge\n---\n" }));
            handedOver(workspace({ ...CHAIN, a: manifest("@ws/a", "one") }, changes({ "@ws/a": "major" })));
        });

        it.each(DELEGATED_COLOUR_ENVIRONMENTS.map((environment) => [JSON.stringify(environment), environment] as const))("the colour environment %s", (_name, environment) => {
            expect.hasAssertions();

            handedOver(baseline(), [], environment);
        });

        it("an output setting Node traces", () => {
            expect.hasAssertions();

            for (const extra of [{ NODE_ENV: "test" }, { DEBUG: "vis" }, { PAIL_LOG_LEVEL: "debug" }, { CEREBRO_OUTPUT_LEVEL: "16" }]) {
                handedOver(baseline(), [], extra);
            }
        });
    });

    // eslint-disable-next-line vitest/require-hook -- registers the hand-over rows the plan commands share
    defineContextHandOvers(harness, [], { channel: true });
});
