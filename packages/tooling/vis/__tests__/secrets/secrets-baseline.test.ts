import { chmodSync, existsSync, readFileSync, statSync, writeFileSync } from "node:fs";

import { join } from "@visulima/path";
import { fingerprint, maskFinding } from "@visulima/secret-scanner";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { diffBaseline, toRelativeFinding, writeBaseline } from "../../src/secrets/baseline";
import { cleanupTemporaryDirectory, createTemporaryDirectory } from "../test-helpers";

describe("secrets-baseline", () => {
    let tmpDir: string;

    beforeEach(() => {
        tmpDir = createTemporaryDirectory("vis-secrets-baseline-");
    });

    afterEach(() => {
        cleanupTemporaryDirectory(tmpDir);
    });

    const makeFinding = (overrides: Partial<ReturnType<typeof baseFinding>> = {}): ReturnType<typeof baseFinding> => {
        return {
            ...baseFinding(),
            ...overrides,
        };
    };

    const baseFinding = (): {
        description: string;
        endColumn: number;
        endLine: number;
        entropy: number;
        file: string;
        match: string;
        root?: string;
        ruleId: string;
        secret: string;
        startColumn: number;
        startLine: number;
        tags: string[];
    } => {
        return {
            description: "",
            endColumn: 10,
            endLine: 1,
            entropy: 0,
            file: "",
            match: "",
            ruleId: "",
            secret: "",
            startColumn: 1,
            startLine: 1,
            tags: [],
        };
    };

    describe(toRelativeFinding, () => {
        it("converts absolute paths to root-relative", () => {
            expect.assertions(1);

            const finding = makeFinding({ file: join(tmpDir, "src/a.env"), ruleId: "aws" });
            const result = toRelativeFinding(finding, tmpDir);

            expect(result.file).toBe("src/a.env");
        });

        it("keeps already-relative paths unchanged", () => {
            expect.assertions(1);

            const finding = makeFinding({ file: "src/a.env", ruleId: "aws" });
            const result = toRelativeFinding(finding, tmpDir);

            expect(result.file).toBe("src/a.env");
        });
    });

    describe(writeBaseline, () => {
        it("leaves the scan-time root out of the persisted entries", () => {
            expect.assertions(2);

            const baselinePath = join(tmpDir, "baseline.json");

            writeBaseline([makeFinding({ file: "a.env", root: tmpDir, ruleId: "aws" })], baselinePath, tmpDir);

            const [entry] = JSON.parse(readFileSync(baselinePath, "utf8")) as { file: string }[];

            expect(entry?.file).toBe("a.env");
            expect(entry).not.toHaveProperty("root");
        });

        it("creates a new baseline when none exists", () => {
            expect.assertions(3);

            const baselinePath = join(tmpDir, "baseline.json");
            const findings = [makeFinding({ file: join(tmpDir, "a.env"), ruleId: "aws", startLine: 1 })];

            const count = writeBaseline(findings, baselinePath, tmpDir);

            expect(count).toBe(1);
            expect(existsSync(baselinePath)).toBe(true);

            const parsed = JSON.parse(readFileSync(baselinePath, "utf8")) as { file: string }[];

            expect(parsed[0]!.file).toBe("a.env");
        });

        it("merges with an existing baseline by default", () => {
            expect.assertions(2);

            const baselinePath = join(tmpDir, "baseline.json");
            const existing = [makeFinding({ file: "a.env", ruleId: "old-rule", startLine: 10 })];

            writeFileSync(baselinePath, JSON.stringify(existing));

            const incoming = [makeFinding({ file: join(tmpDir, "b.env"), ruleId: "new-rule", startLine: 20 })];
            const count = writeBaseline(incoming, baselinePath, tmpDir);

            expect(count).toBe(2);

            const parsed = JSON.parse(readFileSync(baselinePath, "utf8")) as { ruleId: string }[];
            const ids = parsed.map((f) => f.ruleId);

            expect(ids).toStrictEqual(expect.arrayContaining(["old-rule", "new-rule"]));
        });

        it("replaces rather than merges when replace: true", () => {
            expect.assertions(2);

            const baselinePath = join(tmpDir, "baseline.json");

            writeFileSync(baselinePath, JSON.stringify([makeFinding({ file: "x", ruleId: "stale" })]));

            const count = writeBaseline([makeFinding({ file: "y", ruleId: "fresh" })], baselinePath, tmpDir, { replace: true });

            expect(count).toBe(1);

            const parsed = JSON.parse(readFileSync(baselinePath, "utf8")) as { ruleId: string }[];

            expect(parsed[0]!.ruleId).toBe("fresh");
        });
    });

    describe("baselines holding real values (written before masking was the default)", () => {
        const real = (): ReturnType<typeof baseFinding> =>
            makeFinding({ file: "a.env", match: "TOKEN=TESTTOKEN_abcdefghij0123456789", ruleId: "tok", secret: "TESTTOKEN_abcdefghij0123456789" });

        it("keeps one existing entry when the same finding is merged in again, and rewrites it hashed", () => {
            expect.assertions(4);

            const baselinePath = join(tmpDir, "baseline.json");

            writeFileSync(baselinePath, JSON.stringify([real()]));

            const count = writeBaseline([real()], baselinePath, tmpDir);
            const parsed = JSON.parse(readFileSync(baselinePath, "utf8")) as Record<string, unknown>[];

            expect(count).toBe(1);
            expect(parsed).toHaveLength(1);
            expect(parsed[0]).not.toHaveProperty("secret");
            expect(parsed[0]).toHaveProperty("fingerprint", fingerprint(real()));
        });

        it.skipIf(process.platform === "win32")("tightens an existing baseline to owner-only on every write", () => {
            expect.assertions(2);

            const baselinePath = join(tmpDir, "baseline.json");

            writeFileSync(baselinePath, JSON.stringify([real()]));
            chmodSync(baselinePath, 0o644);
            writeBaseline([maskFinding(real())], baselinePath, tmpDir);

            expect(statSync(baselinePath).mode % 0o1000).toBe(0o600);

            writeBaseline([maskFinding(real())], baselinePath, tmpDir, { replace: true });
            chmodSync(baselinePath, 0o644);
            writeBaseline([maskFinding(real())], baselinePath, tmpDir);

            expect(statSync(baselinePath).mode % 0o1000).toBe(0o600);
        });

        it("keeps distinct real secrets whose masks collide", () => {
            expect.assertions(2);

            const baselinePath = join(tmpDir, "baseline.json");
            const short = (secret: string, line: number): ReturnType<typeof baseFinding> =>
                makeFinding({ endLine: line, file: "a.env", match: `PW=${secret}`, ruleId: "pw", secret, startLine: line });

            writeFileSync(baselinePath, JSON.stringify([short("abcdef", 1)]));

            const count = writeBaseline([short("ghijkl", 2), short("mnopqr", 3)], baselinePath, tmpDir);
            const parsed = JSON.parse(readFileSync(baselinePath, "utf8")) as { fingerprint: string }[];

            expect(count).toBe(3);
            expect(new Set(parsed.map((entry) => entry.fingerprint)).size).toBe(3);
        });

        it("accepts hand-written entries that carry only ruleId, file and startLine", () => {
            expect.assertions(3);

            const baselinePath = join(tmpDir, "baseline.json");

            writeFileSync(baselinePath, JSON.stringify([{ file: "a.env", requiredFindings: [{ ruleId: "dep" }], ruleId: "tok", startLine: 1 }]));

            const diff = diffBaseline([maskFinding({ ...real(), endLine: 1, startLine: 1 })], baselinePath, tmpDir);

            expect(diff.surviving).toHaveLength(1);
            expect(diff.fresh).toStrictEqual([]);
            expect(writeBaseline([maskFinding(real())], baselinePath, tmpDir)).toBeGreaterThan(0);
        });

        it("diffs a moved finding against a real-value entry as unchanged", () => {
            expect.assertions(3);

            const baselinePath = join(tmpDir, "baseline.json");

            writeFileSync(baselinePath, JSON.stringify([real()]));

            const diff = diffBaseline([{ ...real(), endLine: 9, startLine: 9 }], baselinePath, tmpDir);

            expect(diff.fresh).toStrictEqual([]);
            expect(diff.resolved).toStrictEqual([]);
            expect(diff.surviving).toHaveLength(1);
        });
    });

    describe(diffBaseline, () => {
        it("matches entries that recorded the whole match as the secret", () => {
            expect.assertions(3);

            const baselinePath = join(tmpDir, "baseline.json");
            const old = makeFinding({ file: "a", match: `token = "abc123"`, ruleId: "tok", secret: `token = "abc123"` });

            writeFileSync(baselinePath, JSON.stringify([old]));

            const diff = diffBaseline([{ ...old, secret: "abc123" }], baselinePath, tmpDir);

            expect(diff.fresh).toStrictEqual([]);
            expect(diff.surviving).toHaveLength(1);
            expect(diff.resolved).toStrictEqual([]);
        });

        it("matches entries by file, rule and line, as the scanner's legacy fingerprint does", () => {
            expect.assertions(3);

            const baselinePath = join(tmpDir, "baseline.json");
            const old = makeFinding({ file: "a", ruleId: "tok", secret: "rotated-away", startLine: 4 });

            writeFileSync(baselinePath, JSON.stringify([old]));

            const diff = diffBaseline([{ ...old, match: "new-value", secret: "new-value" }], baselinePath, tmpDir);

            expect(diff.fresh).toStrictEqual([]);
            expect(diff.surviving).toHaveLength(1);
            expect(diff.resolved).toStrictEqual([]);
        });

        it("replaces whole-match entries when merging", () => {
            expect.assertions(1);

            const baselinePath = join(tmpDir, "baseline.json");
            const old = makeFinding({ file: "a", match: `token = "abc123"`, ruleId: "tok", secret: `token = "abc123"` });

            writeFileSync(baselinePath, JSON.stringify([old]));
            writeBaseline([{ ...old, secret: "abc123" }], baselinePath, tmpDir);

            expect((JSON.parse(readFileSync(baselinePath, "utf8")) as { fingerprint: string }[]).map((f) => f.fingerprint)).toStrictEqual([
                fingerprint({ ...old, secret: "abc123" }),
            ]);
        });

        it("writes the hash of each secret and no value", () => {
            expect.assertions(3);

            const baselinePath = join(tmpDir, "baseline.json");
            const leaked = makeFinding({
                alternateMatches: ["alternate-value"],
                decoded: ["decoded-value"],
                file: "a.env",
                match: "TOKEN=TESTTOKEN_abcdefghij0123456789",
                ruleId: "tok",
                secret: "TESTTOKEN_abcdefghij0123456789",
            } as never);

            writeBaseline([leaked], baselinePath, tmpDir);

            const text = readFileSync(baselinePath, "utf8");

            expect(text).not.toContain("TESTTOKEN_abcdefghij0123456789");
            expect(text).not.toMatch(/alternate-value|decoded-value|TOKEN=/);
            expect(text).toContain(fingerprint(leaked));
        });

        it("writes no value even when handed a masked finding", () => {
            expect.assertions(1);

            const baselinePath = join(tmpDir, "baseline.json");

            writeBaseline(
                [maskFinding(makeFinding({ file: "a.env", match: "TOKEN=TESTTOKEN_abcdefghij0123456789", ruleId: "tok", secret: "TESTTOKEN_abcdefghij0123456789" }))],
                baselinePath,
                tmpDir,
            );

            expect(readFileSync(baselinePath, "utf8")).not.toContain("TESTTOKEN");
        });

        it("counts a finding the scan suppressed by the baseline as unchanged, not resolved", () => {
            expect.assertions(3);

            const baselinePath = join(tmpDir, "baseline.json");
            const known = makeFinding({ file: "a", match: "k-1", ruleId: "known", secret: "k-1", startLine: 1 });

            writeFileSync(baselinePath, JSON.stringify([known]));

            // An unchanged tree: the baseline hides the finding, so it is in the suppressed list.
            const diff = diffBaseline([], baselinePath, tmpDir, [known]);

            expect(diff.fresh).toStrictEqual([]);
            expect(diff.surviving).toHaveLength(1);
            expect(diff.resolved).toStrictEqual([]);
        });

        it("reports a baseline entry as resolved only when its finding is gone from the tree", () => {
            expect.assertions(1);

            const baselinePath = join(tmpDir, "baseline.json");
            const known = makeFinding({ file: "a", match: "k-1", ruleId: "known", secret: "k-1", startLine: 1 });

            writeFileSync(baselinePath, JSON.stringify([known]));

            expect(diffBaseline([], baselinePath, tmpDir).resolved).toHaveLength(1);
        });

        it("splits findings into fresh / surviving / resolved", () => {
            expect.assertions(3);

            const baselinePath = join(tmpDir, "baseline.json");

            writeFileSync(
                baselinePath,
                JSON.stringify([makeFinding({ file: "a", ruleId: "known", startLine: 1 }), makeFinding({ file: "b", ruleId: "gone", startLine: 5 })]),
            );

            const current = [
                makeFinding({ file: "a", ruleId: "known", startLine: 1 }), // surviving
                makeFinding({ file: "c", ruleId: "new", startLine: 9 }), // fresh
            ];

            const diff = diffBaseline(current, baselinePath, tmpDir);

            expect(diff.fresh).toHaveLength(1);
            expect(diff.surviving).toHaveLength(1);
            expect(diff.resolved).toHaveLength(1);
        });
    });
});
